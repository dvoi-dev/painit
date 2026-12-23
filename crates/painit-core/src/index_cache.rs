//! Versioned binary snapshot schema, framing, and reconciliation for the vault index cache.
//!
//! Each snapshot pairs a small binary header (magic bytes, format version,
//! parser version, `xxh3_128` payload checksum, and payload length) with a
//! `postcard`-encoded payload of metadata-only parsed note records. Any mismatch
//! or corruption is surfaced as [`IndexCacheError`] so callers can discard the
//! stale cache and rebuild cleanly from the vault directory.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_128;

use crate::error::IndexCacheError;
use crate::markdown::{Document, WikiLink};
use crate::note::{ContentDigest, NoteContent, NotePath};

/// Magic bytes identifying a `painit` index cache file.
pub const INDEX_CACHE_MAGIC: [u8; 8] = *b"PNTIDX\0\0";

/// Binary framing version for [`encode_snapshot`] and [`decode_snapshot`].
pub const INDEX_CACHE_FORMAT_VERSION: u32 = 2;

/// Parser and index schema version; bumped whenever note extraction changes.
pub const INDEX_CACHE_PARSER_VERSION: u32 = 2;

/// Hard upper bound on serialized cache size (512 MiB).
pub const MAX_CACHE_BYTES: usize = 512 * 1024 * 1024;

/// Fixed byte length of the binary framing header:
/// `magic(8) + format_version(4) + parser_version(4) + checksum(16) + payload_len(8)`.
const HEADER_LEN: usize = 8 + 4 + 4 + 16 + 8;

/// Length and last-modified timestamp observed for one note on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFingerprint {
    /// File length in bytes.
    pub len: u64,
    /// Whole seconds relative to the Unix epoch (negative for pre-epoch timestamps).
    pub modified_secs: Option<i64>,
    /// Sub-second nanoseconds (`0..1_000_000_000`).
    pub modified_nanos: Option<u32>,
}

impl FileFingerprint {
    /// Converts a file length and optional modification time into a portable fingerprint.
    #[must_use]
    pub fn from_system_time(len: u64, modified: Option<SystemTime>) -> Self {
        let (modified_secs, modified_nanos) = modified.map_or((None, None), |timestamp| {
            match timestamp.duration_since(UNIX_EPOCH) {
                Ok(duration) => i64::try_from(duration.as_secs()).map_or((None, None), |secs| {
                    (Some(secs), Some(duration.subsec_nanos()))
                }),
                Err(error) => {
                    let duration = error.duration();
                    let nanos = duration.subsec_nanos();
                    if nanos == 0 {
                        i64::try_from(duration.as_secs())
                            .ok()
                            .and_then(i64::checked_neg)
                            .map_or((None, None), |secs| (Some(secs), Some(0)))
                    } else {
                        let shifted_nanos = 1_000_000_000_u32.saturating_sub(nanos);
                        duration
                            .as_secs()
                            .checked_add(1)
                            .and_then(|secs| i64::try_from(secs).ok())
                            .and_then(i64::checked_neg)
                            .map_or((None, None), |secs| (Some(secs), Some(shifted_nanos)))
                    }
                }
            }
        });
        Self {
            len,
            modified_secs,
            modified_nanos,
        }
    }

    /// Creates a fingerprint when no reliable modification timestamp is available.
    #[must_use]
    pub const fn unknown(len: u64) -> Self {
        Self {
            len,
            modified_secs: None,
            modified_nanos: None,
        }
    }

    /// Returns whether both timestamp components are present.
    #[must_use]
    pub const fn has_timestamp(self) -> bool {
        self.modified_secs.is_some() && self.modified_nanos.is_some()
    }

    /// Returns whether this fingerprint is guaranteed to match `other` without reading disk.
    ///
    /// Missing timestamps always return `false` so callers fall back to content
    /// digest verification.
    #[must_use]
    pub const fn matches_fresh(self, other: Self) -> bool {
        if self.len != other.len {
            return false;
        }
        match (
            self.modified_secs,
            other.modified_secs,
            self.modified_nanos,
            other.modified_nanos,
        ) {
            (Some(a), Some(b), Some(c), Some(d)) => a == b && c == d,
            _ => false,
        }
    }
}

/// One note path paired with its current on-disk fingerprint from a vault scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedNote {
    /// Vault-relative path of the discovered note.
    pub path: NotePath,
    /// File length and timestamp observed during scanning, when available.
    pub fingerprint: Option<FileFingerprint>,
}

/// Persisted representation of one parsed note inside an [`IndexCacheSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedNote {
    /// Vault-relative path of the note.
    pub path: NotePath,
    /// On-disk size and timestamp at the time this entry was recorded.
    pub fingerprint: FileFingerprint,
    /// SHA-256 digest of the note's raw UTF-8 bytes.
    #[serde(with = "digest_bytes")]
    pub digest: ContentDigest,
    /// Byte length of the note's raw UTF-8 source.
    pub content_len: u64,
    /// Resolved display title (frontmatter title, first H1, or stem).
    pub title: String,
    /// Frontmatter aliases in declaration order.
    pub aliases: Vec<String>,
    /// Unique tags extracted from frontmatter and body.
    pub tags: BTreeSet<String>,
    /// Heading text in document order.
    pub headings: Vec<String>,
    /// Parsed outgoing links and embeds.
    pub links: Vec<WikiLink>,
    /// Distinct paths named by Markdown links in the note.
    pub file_links: Vec<String>,
}

impl CachedNote {
    /// Builds a metadata-only cache entry from a note's parsed [`Document`].
    #[must_use]
    pub fn from_document(
        path: NotePath,
        fingerprint: FileFingerprint,
        digest: ContentDigest,
        content_len: u64,
        document: &Document,
    ) -> Self {
        Self {
            path,
            fingerprint,
            digest,
            content_len,
            title: document.title.clone(),
            aliases: document.frontmatter.aliases.clone(),
            tags: document.tags.iter().map(|tag| tag.name.clone()).collect(),
            headings: document
                .headings
                .iter()
                .map(|heading| heading.text.clone())
                .collect(),
            links: document.links.clone(),
            file_links: document.file_links.clone(),
        }
    }
}

/// Versioned in-memory snapshot ready for serialization or deserialization.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexCacheSnapshot {
    /// Cached note records in deterministic vault-relative path order.
    pub notes: Vec<CachedNote>,
}

impl IndexCacheSnapshot {
    /// Creates a snapshot with `notes` sorted deterministically by path.
    #[must_use]
    pub fn new(mut notes: Vec<CachedNote>) -> Self {
        notes.sort_by(|left, right| left.path.cmp(&right.path));
        Self { notes }
    }
}

/// Counters describing how a vault load reconciled disk state with the cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheLoadStats {
    /// Notes reused directly from `(len, mtime)` metadata without reading disk.
    pub stat_hits: usize,
    /// Notes read from disk whose SHA-256 digest matched the cache, skipping parsing.
    pub digest_hits: usize,
    /// Notes read from disk and parsed fresh.
    pub parsed: usize,
    /// Stale cache entries pruned because the note is no longer present in the scan.
    pub removed: usize,
}

impl CacheLoadStats {
    /// Returns whether reconciliation changed anything relative to the cached entries.
    #[must_use]
    pub const fn needs_persist(self) -> bool {
        self.digest_hits > 0 || self.parsed > 0 || self.removed > 0
    }
}

/// Result of reconciling a scanned vault against an optional cached snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciledVault<E> {
    /// Up-to-date note records ready for bulk index construction.
    pub entries: Vec<CachedNote>,
    /// Note bodies read from disk during cache-miss or digest reconciliation.
    pub loaded_contents: FxHashMap<NotePath, NoteContent>,
    /// Notes that failed to read from disk.
    pub read_errors: Vec<(NotePath, E)>,
    /// Hit/miss counters for observability and testing.
    pub stats: CacheLoadStats,
    /// Whether the caller should write an updated snapshot back to disk.
    pub should_persist: bool,
}

/// Whether a cache snapshot was available at reconciliation start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CachePresence {
    Present,
    Absent,
}

/// Serializes and frames `snapshot` into bytes ready for atomic disk persistence.
///
/// # Errors
///
/// Returns [`IndexCacheError::Encode`] when `postcard` serialization fails and
/// [`IndexCacheError::TooLarge`] when the framed output exceeds [`MAX_CACHE_BYTES`].
pub fn encode_snapshot(snapshot: &IndexCacheSnapshot) -> Result<Vec<u8>, IndexCacheError> {
    let payload = postcard::to_allocvec(snapshot).map_err(|error| IndexCacheError::Encode {
        message: error.to_string(),
    })?;
    let total_size = HEADER_LEN
        .checked_add(payload.len())
        .ok_or(IndexCacheError::TooLarge {
            size: usize::MAX,
            max: MAX_CACHE_BYTES,
        })?;
    if total_size > MAX_CACHE_BYTES {
        return Err(IndexCacheError::TooLarge {
            size: total_size,
            max: MAX_CACHE_BYTES,
        });
    }
    let payload_len = u64::try_from(payload.len()).map_err(|_| IndexCacheError::TooLarge {
        size: payload.len(),
        max: MAX_CACHE_BYTES,
    })?;
    let checksum = xxh3_128(&payload).to_be_bytes();

    let mut encoded = Vec::with_capacity(total_size);
    encoded.extend_from_slice(&INDEX_CACHE_MAGIC);
    encoded.extend_from_slice(&INDEX_CACHE_FORMAT_VERSION.to_le_bytes());
    encoded.extend_from_slice(&INDEX_CACHE_PARSER_VERSION.to_le_bytes());
    encoded.extend_from_slice(&checksum);
    encoded.extend_from_slice(&payload_len.to_le_bytes());
    encoded.extend_from_slice(&payload);
    Ok(encoded)
}

/// Validates framing, version, checksum, and uniqueness, then decodes a snapshot.
///
/// # Errors
///
/// Returns [`IndexCacheError`] when `bytes` is truncated, oversized, corrupt,
/// has an incompatible format or parser version, or contains duplicate paths.
pub fn decode_snapshot(bytes: &[u8]) -> Result<IndexCacheSnapshot, IndexCacheError> {
    if bytes.len() > MAX_CACHE_BYTES {
        return Err(IndexCacheError::TooLarge {
            size: bytes.len(),
            max: MAX_CACHE_BYTES,
        });
    }
    let (header, payload) = bytes
        .split_at_checked(HEADER_LEN)
        .ok_or(IndexCacheError::Truncated)?;

    let (magic, rest) = header
        .split_at_checked(INDEX_CACHE_MAGIC.len())
        .ok_or(IndexCacheError::Truncated)?;
    if magic != INDEX_CACHE_MAGIC {
        return Err(IndexCacheError::InvalidMagic);
    }

    let (format_bytes, rest) = rest.split_at_checked(4).ok_or(IndexCacheError::Truncated)?;
    let format_version = u32::from_le_bytes(
        <[u8; 4]>::try_from(format_bytes).map_err(|_| IndexCacheError::Truncated)?,
    );
    if format_version != INDEX_CACHE_FORMAT_VERSION {
        return Err(IndexCacheError::UnsupportedFormatVersion {
            found: format_version,
            supported: INDEX_CACHE_FORMAT_VERSION,
        });
    }

    let (parser_bytes, rest) = rest.split_at_checked(4).ok_or(IndexCacheError::Truncated)?;
    let parser_version = u32::from_le_bytes(
        <[u8; 4]>::try_from(parser_bytes).map_err(|_| IndexCacheError::Truncated)?,
    );
    if parser_version != INDEX_CACHE_PARSER_VERSION {
        return Err(IndexCacheError::ParserVersionMismatch {
            found: parser_version,
            supported: INDEX_CACHE_PARSER_VERSION,
        });
    }

    let (checksum_bytes, length_bytes) = rest
        .split_at_checked(16)
        .ok_or(IndexCacheError::Truncated)?;
    let expected_checksum =
        <[u8; 16]>::try_from(checksum_bytes).map_err(|_| IndexCacheError::Truncated)?;

    let declared_len = u64::from_le_bytes(
        <[u8; 8]>::try_from(length_bytes).map_err(|_| IndexCacheError::Truncated)?,
    );
    let declared_usize = usize::try_from(declared_len).map_err(|_| IndexCacheError::TooLarge {
        size: usize::MAX,
        max: MAX_CACHE_BYTES,
    })?;
    let total_declared =
        HEADER_LEN
            .checked_add(declared_usize)
            .ok_or(IndexCacheError::TooLarge {
                size: usize::MAX,
                max: MAX_CACHE_BYTES,
            })?;
    if total_declared > MAX_CACHE_BYTES {
        return Err(IndexCacheError::TooLarge {
            size: total_declared,
            max: MAX_CACHE_BYTES,
        });
    }
    if payload.len() < declared_usize {
        return Err(IndexCacheError::Truncated);
    }
    if payload.len() > declared_usize {
        return Err(IndexCacheError::Decode {
            message: "index cache contains unexpected trailing bytes".to_owned(),
        });
    }

    if xxh3_128(payload).to_be_bytes() != expected_checksum {
        return Err(IndexCacheError::ChecksumMismatch);
    }

    let snapshot: IndexCacheSnapshot =
        postcard::from_bytes(payload).map_err(|error| IndexCacheError::Decode {
            message: error.to_string(),
        })?;

    validate_unique_snapshot_paths(&snapshot.notes)?;

    Ok(snapshot)
}

fn validate_unique_snapshot_paths(notes: &[CachedNote]) -> Result<(), IndexCacheError> {
    let mut sorted = true;
    let mut prev: Option<&NotePath> = None;
    for entry in notes {
        if let Some(previous) = prev {
            match previous.cmp(&entry.path) {
                Ordering::Less => {}
                Ordering::Equal => {
                    return Err(IndexCacheError::DuplicatePath {
                        path: entry.path.as_str().to_owned(),
                    });
                }
                Ordering::Greater => {
                    sorted = false;
                    break;
                }
            }
        }
        prev = Some(&entry.path);
    }

    if !sorted {
        let mut seen = FxHashSet::default();
        seen.reserve(notes.len());
        for entry in notes {
            if !seen.insert(&entry.path) {
                return Err(IndexCacheError::DuplicatePath {
                    path: entry.path.as_str().to_owned(),
                });
            }
        }
    }

    Ok(())
}

const PARALLEL_RECONCILE_THRESHOLD: usize = 16;

enum MissKind {
    DigestHit,
    Parsed,
}

struct MissEntry {
    entry: CachedNote,
    content: NoteContent,
    kind: MissKind,
}

enum MissOutcome<E> {
    Entry(Box<MissEntry>),
    Error { path: NotePath, error: E },
}

#[derive(Clone, Copy)]
struct ReconcileMeta {
    presence: CachePresence,
    stat_hits: usize,
    removed: usize,
}

struct PreparedReconciliation<'a> {
    meta: ReconcileMeta,
    slots: Vec<Option<CachedNote>>,
    misses: Vec<(&'a ScannedNote, Option<CachedNote>)>,
}

fn is_strictly_sorted_scanned(scanned: &[ScannedNote]) -> bool {
    let mut prev: Option<&NotePath> = None;
    for item in scanned {
        if let Some(previous) = prev
            && previous >= &item.path
        {
            return false;
        }
        prev = Some(&item.path);
    }
    true
}

fn is_strictly_sorted_cached(notes: &[CachedNote]) -> bool {
    let mut prev: Option<&NotePath> = None;
    for note in notes {
        if let Some(previous) = prev
            && previous >= &note.path
        {
            return false;
        }
        prev = Some(&note.path);
    }
    true
}

fn prepare_reconciliation(
    scanned: &[ScannedNote],
    cached: Option<IndexCacheSnapshot>,
) -> PreparedReconciliation<'_> {
    match cached {
        Some(snapshot)
            if is_strictly_sorted_scanned(scanned)
                && is_strictly_sorted_cached(&snapshot.notes) =>
        {
            prepare_reconciliation_sorted(scanned, snapshot)
        }
        other => prepare_reconciliation_fallback(scanned, other),
    }
}

fn prepare_reconciliation_sorted(
    scanned: &[ScannedNote],
    snapshot: IndexCacheSnapshot,
) -> PreparedReconciliation<'_> {
    let mut cached_iter = snapshot.notes.into_iter().peekable();
    let mut slots = Vec::with_capacity(scanned.len());
    let mut misses = Vec::new();
    let mut stat_hits = 0_usize;
    let mut removed = 0_usize;

    for item in scanned {
        while cached_iter
            .next_if(|peeked| peeked.path < item.path)
            .is_some()
        {
            removed = removed.saturating_add(1);
        }
        let previous = cached_iter.next_if(|peeked| peeked.path == item.path);
        if let (Some(prev), Some(fresh)) = (previous.as_ref(), item.fingerprint)
            && prev.fingerprint.matches_fresh(fresh)
            && let Some(reused) = previous
        {
            slots.push(Some(reused));
            stat_hits = stat_hits.saturating_add(1);
        } else {
            slots.push(None);
            misses.push((item, previous));
        }
    }
    removed = removed.saturating_add(cached_iter.count());

    PreparedReconciliation {
        meta: ReconcileMeta {
            presence: CachePresence::Present,
            stat_hits,
            removed,
        },
        slots,
        misses,
    }
}

fn prepare_reconciliation_fallback(
    scanned: &[ScannedNote],
    cached: Option<IndexCacheSnapshot>,
) -> PreparedReconciliation<'_> {
    let presence = if cached.is_some() {
        CachePresence::Present
    } else {
        CachePresence::Absent
    };
    let mut cached_by_path: FxHashMap<NotePath, CachedNote> = cached.map_or_default(|snapshot| {
        let mut map = FxHashMap::default();
        map.reserve(snapshot.notes.len());
        for entry in snapshot.notes {
            map.insert(entry.path.clone(), entry);
        }
        map
    });

    let mut slots = Vec::with_capacity(scanned.len());
    let mut misses = Vec::new();
    let mut stat_hits = 0_usize;

    for item in scanned {
        let previous = cached_by_path.remove(&item.path);
        if let (Some(prev), Some(fresh)) = (previous.as_ref(), item.fingerprint)
            && prev.fingerprint.matches_fresh(fresh)
            && let Some(reused) = previous
        {
            slots.push(Some(reused));
            stat_hits = stat_hits.saturating_add(1);
        } else {
            slots.push(None);
            misses.push((item, previous));
        }
    }

    let meta = ReconcileMeta {
        presence,
        stat_hits,
        removed: cached_by_path.len(),
    };
    PreparedReconciliation {
        meta,
        slots,
        misses,
    }
}

fn reconcile_miss<E>(
    item: &ScannedNote,
    previous: Option<CachedNote>,
    read_result: Result<NoteContent, E>,
) -> MissOutcome<E> {
    match read_result {
        Ok(content) => {
            let digest = content.digest();
            let content_len = u64::try_from(content.as_str().len()).unwrap_or(u64::MAX);
            let fingerprint = item
                .fingerprint
                .unwrap_or_else(|| FileFingerprint::unknown(content_len));
            if let Some(mut prev) = previous
                && prev.digest == digest
            {
                prev.fingerprint = fingerprint;
                MissOutcome::Entry(Box::new(MissEntry {
                    entry: prev,
                    content,
                    kind: MissKind::DigestHit,
                }))
            } else {
                let document = Document::parse(content.as_str(), item.path.title());
                let entry = CachedNote::from_document(
                    item.path.clone(),
                    fingerprint,
                    digest,
                    content_len,
                    &document,
                );
                MissOutcome::Entry(Box::new(MissEntry {
                    entry,
                    content,
                    kind: MissKind::Parsed,
                }))
            }
        }
        Err(error) => MissOutcome::Error {
            path: item.path.clone(),
            error,
        },
    }
}

fn finalize_reconciliation<E>(
    meta: ReconcileMeta,
    slots: Vec<Option<CachedNote>>,
    outcomes: Vec<MissOutcome<E>>,
) -> ReconciledVault<E> {
    let mut entries = Vec::with_capacity(slots.len());
    let mut loaded_contents = FxHashMap::default();
    loaded_contents.reserve(outcomes.len());
    let mut read_errors = Vec::new();
    let mut stats = CacheLoadStats {
        stat_hits: meta.stat_hits,
        digest_hits: 0,
        parsed: 0,
        removed: meta.removed,
    };
    let mut outcome_iter = outcomes.into_iter();

    for slot in slots {
        match slot {
            Some(entry) => entries.push(entry),
            None => match outcome_iter.next() {
                Some(MissOutcome::Entry(miss)) => {
                    let MissEntry {
                        entry,
                        content,
                        kind,
                    } = *miss;
                    match kind {
                        MissKind::DigestHit => {
                            stats.digest_hits = stats.digest_hits.saturating_add(1);
                        }
                        MissKind::Parsed => {
                            stats.parsed = stats.parsed.saturating_add(1);
                        }
                    }
                    loaded_contents.insert(entry.path.clone(), content);
                    entries.push(entry);
                }
                Some(MissOutcome::Error { path, error }) => {
                    read_errors.push((path, error));
                }
                None => {}
            },
        }
    }

    let should_persist = matches!(meta.presence, CachePresence::Absent) || stats.needs_persist();
    ReconciledVault {
        entries,
        loaded_contents,
        read_errors,
        stats,
        should_persist,
    }
}

/// Reconciles `scanned` disk entries against an optional `cached` snapshot.
///
/// Matching `(len, modified)` fingerprints reuse cached entries without
/// calling `read_note`. When metadata differs or is absent, `read_note` reads
/// the note bytes and checks its SHA-256 digest before re-parsing.
#[must_use]
pub fn reconcile_notes<E, R>(
    scanned: &[ScannedNote],
    cached: Option<IndexCacheSnapshot>,
    mut read_note: R,
) -> ReconciledVault<E>
where
    R: FnMut(&NotePath) -> Result<NoteContent, E>,
{
    let prepared = prepare_reconciliation(scanned, cached);
    let outcomes: Vec<_> = prepared
        .misses
        .into_iter()
        .map(|(item, previous)| reconcile_miss(item, previous, read_note(&item.path)))
        .collect();
    finalize_reconciliation(prepared.meta, prepared.slots, outcomes)
}

/// Reconciles `scanned` disk entries in parallel when enough cache misses occur.
///
/// Identical in semantics and deterministic ordering to [`reconcile_notes`], but
/// requires `read_note` to be `Sync` so cache misses (reads, SHA-256 checks, and
/// Markdown parsing) run across `rayon` worker threads.
#[must_use]
pub fn reconcile_notes_par<E, R>(
    scanned: &[ScannedNote],
    cached: Option<IndexCacheSnapshot>,
    read_note: R,
) -> ReconciledVault<E>
where
    E: Send,
    R: Fn(&NotePath) -> Result<NoteContent, E> + Sync,
{
    let prepared = prepare_reconciliation(scanned, cached);
    let outcomes: Vec<_> = if prepared.misses.len() >= PARALLEL_RECONCILE_THRESHOLD {
        prepared
            .misses
            .into_par_iter()
            .map(|(item, previous)| reconcile_miss(item, previous, read_note(&item.path)))
            .collect()
    } else {
        prepared
            .misses
            .into_iter()
            .map(|(item, previous)| reconcile_miss(item, previous, read_note(&item.path)))
            .collect()
    };
    finalize_reconciliation(prepared.meta, prepared.slots, outcomes)
}

/// Encodes [`ContentDigest`] as a fixed 32-byte array without a varint prefix.
mod digest_bytes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use crate::note::ContentDigest;

    pub(super) fn serialize<S>(digest: &ContentDigest, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        digest.as_bytes().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D>(deserializer: D) -> Result<ContentDigest, D::Error>
    where
        D: Deserializer<'de>,
    {
        let bytes = <[u8; 32]>::deserialize(deserializer)?;
        Ok(ContentDigest::from_bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::time::{Duration, UNIX_EPOCH};

    use super::{
        CacheLoadStats, CachedNote, FileFingerprint, HEADER_LEN, INDEX_CACHE_FORMAT_VERSION,
        INDEX_CACHE_MAGIC, INDEX_CACHE_PARSER_VERSION, IndexCacheSnapshot, MAX_CACHE_BYTES,
        ScannedNote, decode_snapshot, encode_snapshot, reconcile_notes, reconcile_notes_par,
    };
    use crate::error::IndexCacheError;
    use crate::markdown::Document;
    use crate::note::{NoteContent, NotePath};

    fn note_path(raw: &str) -> NotePath {
        NotePath::parse(raw).expect("valid test path")
    }

    fn build_cached(raw_path: &str, source: &str, fingerprint: FileFingerprint) -> CachedNote {
        let path = note_path(raw_path);
        let content = NoteContent::new(source);
        let digest = content.digest();
        let content_len = u64::try_from(content.as_str().len()).unwrap_or(u64::MAX);
        let document = Document::parse(content.as_str(), path.title());
        CachedNote::from_document(path, fingerprint, digest, content_len, &document)
    }

    #[test]
    fn snapshot_round_trips_every_field() {
        let fp1 = FileFingerprint {
            len: 42,
            modified_secs: Some(1_700_000_000),
            modified_nanos: Some(123_456_789),
        };
        let fp2 = FileFingerprint::unknown(18);
        let entry1 = build_cached(
            "notes/zeta.md",
            "---\ntitle: Zeta Custom\naliases: [Z, Last]\ntags: [work]\n---\n# Ignored\nSee [[alpha#Intro|A]] and ![[img.png]] #inline\n",
            fp1,
        );
        let entry2 = build_cached("alpha.md", "# Alpha\n\nBody text.\n", fp2);

        let snapshot = IndexCacheSnapshot::new(vec![entry1.clone(), entry2.clone()]);
        assert_eq!(
            snapshot.notes.first().map(|n| &n.path),
            Some(&note_path("alpha.md"))
        );
        assert_eq!(
            snapshot.notes.get(1).map(|n| &n.path),
            Some(&note_path("notes/zeta.md"))
        );

        let encoded = encode_snapshot(&snapshot).expect("encode snapshot");
        let decoded = decode_snapshot(&encoded).expect("decode snapshot");
        assert_eq!(decoded, snapshot);
        assert_eq!(decoded.notes.get(1), Some(&entry1));
        assert_eq!(decoded.notes.first(), Some(&entry2));
    }

    #[test]
    fn fingerprint_conversion_handles_epoch_boundaries_and_unknown() {
        let post = FileFingerprint::from_system_time(
            10,
            Some(UNIX_EPOCH + Duration::new(1_700_000_000, 42)),
        );
        assert_eq!(post.len, 10);
        assert_eq!(post.modified_secs, Some(1_700_000_000));
        assert_eq!(post.modified_nanos, Some(42));
        assert!(post.has_timestamp());
        assert!(post.matches_fresh(post));

        let exact_epoch = FileFingerprint::from_system_time(10, Some(UNIX_EPOCH));
        assert_eq!(exact_epoch.modified_secs, Some(0));
        assert_eq!(exact_epoch.modified_nanos, Some(0));

        let pre_whole =
            FileFingerprint::from_system_time(10, UNIX_EPOCH.checked_sub(Duration::new(5, 0)));
        assert_eq!(pre_whole.modified_secs, Some(-5));
        assert_eq!(pre_whole.modified_nanos, Some(0));

        let pre_subsec =
            FileFingerprint::from_system_time(10, UNIX_EPOCH.checked_sub(Duration::new(5, 250)));
        assert_eq!(pre_subsec.modified_secs, Some(-6));
        assert_eq!(pre_subsec.modified_nanos, Some(999_999_750));

        let missing = FileFingerprint::from_system_time(10, None);
        assert!(!missing.has_timestamp());
        assert!(!missing.matches_fresh(missing));
        assert!(!missing.matches_fresh(FileFingerprint::unknown(10)));
    }

    #[test]
    fn decode_rejects_corrupt_and_incompatible_frames() {
        let entry = build_cached("alpha.md", "# Alpha\n", FileFingerprint::unknown(8));
        let encoded = encode_snapshot(&IndexCacheSnapshot::new(vec![entry])).expect("encode");

        assert_eq!(
            decode_snapshot(encoded.get(..HEADER_LEN - 1).expect("prefix")),
            Err(IndexCacheError::Truncated)
        );

        let mut bad_magic = encoded.clone();
        *bad_magic.first_mut().expect("magic byte") = b'X';
        assert_eq!(
            decode_snapshot(&bad_magic),
            Err(IndexCacheError::InvalidMagic)
        );

        let mut bad_format = encoded.clone();
        bad_format
            .get_mut(8..12)
            .expect("format slice")
            .copy_from_slice(&(INDEX_CACHE_FORMAT_VERSION + 1).to_le_bytes());
        assert_eq!(
            decode_snapshot(&bad_format),
            Err(IndexCacheError::UnsupportedFormatVersion {
                found: INDEX_CACHE_FORMAT_VERSION + 1,
                supported: INDEX_CACHE_FORMAT_VERSION,
            })
        );

        let mut bad_parser = encoded.clone();
        bad_parser
            .get_mut(12..16)
            .expect("parser slice")
            .copy_from_slice(&(INDEX_CACHE_PARSER_VERSION + 1).to_le_bytes());
        assert_eq!(
            decode_snapshot(&bad_parser),
            Err(IndexCacheError::ParserVersionMismatch {
                found: INDEX_CACHE_PARSER_VERSION + 1,
                supported: INDEX_CACHE_PARSER_VERSION,
            })
        );

        assert_eq!(
            decode_snapshot(encoded.get(..encoded.len() - 1).expect("truncated")),
            Err(IndexCacheError::Truncated)
        );

        let mut trailing = encoded.clone();
        trailing.push(0xAA);
        assert!(matches!(
            decode_snapshot(&trailing),
            Err(IndexCacheError::Decode { .. })
        ));

        let mut flipped_payload = encoded.clone();
        *flipped_payload.last_mut().expect("payload byte") ^= 0xFF;
        assert_eq!(
            decode_snapshot(&flipped_payload),
            Err(IndexCacheError::ChecksumMismatch)
        );

        let mut oversized_header = encoded;
        let huge_len = u64::try_from(MAX_CACHE_BYTES).expect("fits u64") + 1;
        oversized_header
            .get_mut(HEADER_LEN - 8..HEADER_LEN)
            .expect("length slice")
            .copy_from_slice(&huge_len.to_le_bytes());
        assert!(matches!(
            decode_snapshot(&oversized_header),
            Err(IndexCacheError::TooLarge { .. })
        ));

        let dup = build_cached("alpha.md", "# Alpha\n", FileFingerprint::unknown(8));
        let dup_encoded = encode_snapshot(&IndexCacheSnapshot {
            notes: vec![dup.clone(), dup],
        })
        .expect("encode");
        assert_eq!(
            decode_snapshot(&dup_encoded),
            Err(IndexCacheError::DuplicatePath {
                path: "alpha.md".to_owned(),
            })
        );

        let bad_path_payload = postcard::to_allocvec(&vec!["../escape.md"]).expect("payload");
        let mut crafted = Vec::new();
        crafted.extend_from_slice(&INDEX_CACHE_MAGIC);
        crafted.extend_from_slice(&INDEX_CACHE_FORMAT_VERSION.to_le_bytes());
        crafted.extend_from_slice(&INDEX_CACHE_PARSER_VERSION.to_le_bytes());
        crafted.extend_from_slice(&xxhash_rust::xxh3::xxh3_128(&bad_path_payload).to_be_bytes());
        crafted.extend_from_slice(
            &u64::try_from(bad_path_payload.len())
                .expect("len")
                .to_le_bytes(),
        );
        crafted.extend_from_slice(&bad_path_payload);
        assert!(matches!(
            decode_snapshot(&crafted),
            Err(IndexCacheError::Decode { .. })
        ));
    }

    fn sample_fingerprints() -> (FileFingerprint, FileFingerprint, FileFingerprint) {
        (
            FileFingerprint {
                len: 8,
                modified_secs: Some(100),
                modified_nanos: Some(0),
            },
            FileFingerprint {
                len: 7,
                modified_secs: Some(200),
                modified_nanos: Some(5),
            },
            FileFingerprint {
                len: 9,
                modified_secs: Some(300),
                modified_nanos: Some(0),
            },
        )
    }

    #[test]
    fn reconcile_notes_reuses_stat_hits_without_reading() {
        let (fp_a, fp_b, fp_c) = sample_fingerprints();
        let disk: BTreeMap<NotePath, Result<NoteContent, &'static str>> = BTreeMap::from([
            (note_path("a.md"), Ok(NoteContent::new("# Alpha\n"))),
            (note_path("b.md"), Ok(NoteContent::new("# Beta\n"))),
            (note_path("c.md"), Ok(NoteContent::new("# Gamma\n"))),
        ]);
        let scanned_cold = vec![
            ScannedNote {
                path: note_path("a.md"),
                fingerprint: Some(fp_a),
            },
            ScannedNote {
                path: note_path("b.md"),
                fingerprint: Some(fp_b),
            },
            ScannedNote {
                path: note_path("c.md"),
                fingerprint: Some(fp_c),
            },
        ];

        let cold = reconcile_notes(&scanned_cold, None, |path| {
            disk.get(path).cloned().unwrap_or(Err("missing"))
        });
        assert_eq!(
            cold.stats,
            CacheLoadStats {
                stat_hits: 0,
                digest_hits: 0,
                parsed: 3,
                removed: 0,
            }
        );
        assert_eq!(cold.loaded_contents.len(), 3);
        assert!(cold.should_persist);
        assert_eq!(cold.read_errors, Vec::new());

        let snapshot = IndexCacheSnapshot::new(cold.entries);
        let mut read_calls = 0_usize;
        let warm = reconcile_notes(&scanned_cold, Some(snapshot), |_| {
            read_calls += 1;
            Err("should not read")
        });
        assert_eq!(read_calls, 0);
        assert!(warm.loaded_contents.is_empty());
        assert_eq!(
            warm.stats,
            CacheLoadStats {
                stat_hits: 3,
                digest_hits: 0,
                parsed: 0,
                removed: 0,
            }
        );
        assert!(!warm.should_persist);
    }

    #[test]
    fn reconcile_notes_handles_touched_modified_added_deleted_and_errors() {
        let (fp_a, fp_b, fp_c) = sample_fingerprints();
        let mut disk: BTreeMap<NotePath, Result<NoteContent, &'static str>> = BTreeMap::from([
            (note_path("a.md"), Ok(NoteContent::new("# Alpha\n"))),
            (note_path("b.md"), Ok(NoteContent::new("# Beta\n"))),
            (note_path("c.md"), Ok(NoteContent::new("# Gamma\n"))),
        ]);
        let scanned_cold = vec![
            ScannedNote {
                path: note_path("a.md"),
                fingerprint: Some(fp_a),
            },
            ScannedNote {
                path: note_path("b.md"),
                fingerprint: Some(fp_b),
            },
            ScannedNote {
                path: note_path("c.md"),
                fingerprint: Some(fp_c),
            },
        ];
        let cold = reconcile_notes(&scanned_cold, None, |path| {
            disk.get(path).cloned().unwrap_or(Err("missing"))
        });
        let snapshot = IndexCacheSnapshot::new(cold.entries);

        let fp_b_touched = FileFingerprint {
            len: 7,
            modified_secs: Some(250),
            modified_nanos: Some(0),
        };
        let fp_c_modified = FileFingerprint {
            len: 12,
            modified_secs: Some(350),
            modified_nanos: Some(0),
        };
        disk.insert(note_path("c.md"), Ok(NoteContent::new("# Gamma v2\n")));
        disk.insert(note_path("d.md"), Ok(NoteContent::new("# Delta\n")));
        disk.insert(note_path("e.md"), Err("permission denied"));

        let scanned_mixed = vec![
            ScannedNote {
                path: note_path("b.md"),
                fingerprint: Some(fp_b_touched),
            },
            ScannedNote {
                path: note_path("c.md"),
                fingerprint: Some(fp_c_modified),
            },
            ScannedNote {
                path: note_path("d.md"),
                fingerprint: Some(FileFingerprint::unknown(8)),
            },
            ScannedNote {
                path: note_path("e.md"),
                fingerprint: None,
            },
        ];
        let mut read_paths = BTreeSet::new();
        let mixed = reconcile_notes(&scanned_mixed, Some(snapshot), |path| {
            read_paths.insert(path.clone());
            disk.get(path).cloned().unwrap_or(Err("missing"))
        });
        assert_eq!(
            read_paths,
            BTreeSet::from([
                note_path("b.md"),
                note_path("c.md"),
                note_path("d.md"),
                note_path("e.md"),
            ])
        );
        assert_eq!(
            mixed.stats,
            CacheLoadStats {
                stat_hits: 0,
                digest_hits: 1,
                parsed: 2,
                removed: 1,
            }
        );
        assert!(mixed.should_persist);
        assert_eq!(
            mixed.read_errors,
            vec![(note_path("e.md"), "permission denied")]
        );
        assert_eq!(mixed.entries.len(), 3);
        let b_entry = mixed
            .entries
            .iter()
            .find(|entry| entry.path == note_path("b.md"))
            .expect("b present");
        assert_eq!(b_entry.fingerprint, fp_b_touched);
    }

    #[test]
    fn reconcile_notes_par_matches_sequential_across_threshold() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut disk = BTreeMap::new();
        let mut scanned = Vec::new();
        for idx in 0..24_u32 {
            let path = note_path(&format!("folder/note_{idx:02}.md"));
            let body = format!("# Note {idx}\nLinks to [[note_{:02}]]\n", (idx + 1) % 24);
            let fp = FileFingerprint {
                len: u64::try_from(body.len()).expect("len"),
                modified_secs: Some(1_700_000_000 + i64::from(idx)),
                modified_nanos: Some(0),
            };
            disk.insert(path.clone(), Ok(NoteContent::new(body)));
            scanned.push(ScannedNote {
                path,
                fingerprint: Some(fp),
            });
        }

        let seq = reconcile_notes(&scanned, None, |path| {
            disk.get(path).cloned().unwrap_or(Err("missing"))
        });
        let par = reconcile_notes_par(&scanned, None, |path| {
            disk.get(path).cloned().unwrap_or(Err("missing"))
        });
        assert_eq!(par, seq);
        assert_eq!(par.loaded_contents.len(), 24);

        let snapshot = IndexCacheSnapshot::new(par.entries);
        let reads = AtomicUsize::new(0);
        let warm = reconcile_notes_par(&scanned, Some(snapshot), |_| {
            reads.fetch_add(1, Ordering::Relaxed);
            Err::<NoteContent, _>("should not read")
        });
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        assert!(warm.loaded_contents.is_empty());
        assert_eq!(warm.stats.stat_hits, 24);
        assert!(!warm.should_persist);
    }

    #[test]
    fn decode_rejects_unsorted_snapshot_with_duplicate_path() {
        let alpha = build_cached("alpha.md", "# Alpha\n", FileFingerprint::unknown(8));
        let beta = build_cached("beta.md", "# Beta\n", FileFingerprint::unknown(7));
        let zeta = build_cached("zeta.md", "# Zeta\n", FileFingerprint::unknown(7));

        let unsorted_unique = IndexCacheSnapshot {
            notes: vec![zeta.clone(), alpha.clone()],
        };
        let unique_encoded = encode_snapshot(&unsorted_unique).expect("encode unique");
        assert_eq!(
            decode_snapshot(&unique_encoded).expect("unsorted unique decodes"),
            unsorted_unique
        );

        let unsorted_dup = IndexCacheSnapshot {
            notes: vec![zeta, beta.clone(), alpha, beta],
        };
        let dup_encoded = encode_snapshot(&unsorted_dup).expect("encode dup");
        assert_eq!(
            decode_snapshot(&dup_encoded),
            Err(IndexCacheError::DuplicatePath {
                path: "beta.md".to_owned(),
            })
        );
    }

    #[test]
    fn unsorted_reconciliation_matches_sorted_semantics() {
        let mut disk: BTreeMap<NotePath, Result<NoteContent, &'static str>> = BTreeMap::new();
        let mut sorted_cached = Vec::new();
        let mut sorted_scanned = Vec::new();

        for idx in 0..24_u32 {
            let path = note_path(&format!("folder/note_{idx:02}.md"));
            let body = format!("# Note {idx}\nBody\n");
            let fp = FileFingerprint {
                len: u64::try_from(body.len()).expect("len"),
                modified_secs: Some(1_700_000_000 + i64::from(idx)),
                modified_nanos: Some(0),
            };
            let entry = build_cached(path.as_str(), &body, fp);
            if idx < 20 {
                sorted_cached.push(entry);
            }
            if idx == 0 || idx == 1 {
                // Deleted on disk (present in cache only)
                continue;
            }
            let scan_fp = if idx == 2 || idx == 3 {
                // Touched timestamp, unchanged bytes -> digest hit
                Some(FileFingerprint {
                    modified_secs: Some(1_800_000_000 + i64::from(idx)),
                    ..fp
                })
            } else if idx == 4 || idx == 5 {
                // Modified content -> parsed
                let updated = format!("# Note {idx}\nUpdated body\n");
                let updated_fp = FileFingerprint {
                    len: u64::try_from(updated.len()).expect("len"),
                    modified_secs: Some(1_850_000_000 + i64::from(idx)),
                    modified_nanos: Some(0),
                };
                disk.insert(path.clone(), Ok(NoteContent::new(updated)));
                sorted_scanned.push(ScannedNote {
                    path,
                    fingerprint: Some(updated_fp),
                });
                continue;
            } else if idx == 6 {
                // Read error on disk
                disk.insert(path.clone(), Err("io error"));
                sorted_scanned.push(ScannedNote {
                    path,
                    fingerprint: None,
                });
                continue;
            } else {
                Some(fp)
            };
            disk.insert(path.clone(), Ok(NoteContent::new(body)));
            sorted_scanned.push(ScannedNote {
                path,
                fingerprint: scan_fp,
            });
        }

        let sorted_snapshot = IndexCacheSnapshot {
            notes: sorted_cached.clone(),
        };
        let mut unsorted_cached = sorted_cached;
        unsorted_cached.reverse();
        let unsorted_snapshot = IndexCacheSnapshot {
            notes: unsorted_cached,
        };
        let mut unsorted_scanned = sorted_scanned.clone();
        unsorted_scanned.reverse();

        let read = |path: &NotePath| disk.get(path).cloned().unwrap_or(Err("missing"));

        let expected = reconcile_notes(&sorted_scanned, Some(sorted_snapshot.clone()), read);
        let expected_par =
            reconcile_notes_par(&sorted_scanned, Some(sorted_snapshot.clone()), read);
        assert_eq!(expected_par, expected);

        for (scan_slice, snap) in [
            (unsorted_scanned.as_slice(), sorted_snapshot),
            (sorted_scanned.as_slice(), unsorted_snapshot.clone()),
            (unsorted_scanned.as_slice(), unsorted_snapshot),
        ] {
            let mut seq = reconcile_notes(scan_slice, Some(snap.clone()), read);
            let mut par = reconcile_notes_par(scan_slice, Some(snap), read);
            seq.entries.sort_by(|a, b| a.path.cmp(&b.path));
            par.entries.sort_by(|a, b| a.path.cmp(&b.path));
            seq.read_errors.sort_by(|a, b| a.0.cmp(&b.0));
            par.read_errors.sort_by(|a, b| a.0.cmp(&b.0));

            assert_eq!(seq.stats, expected.stats);
            assert_eq!(par.stats, expected.stats);
            assert_eq!(seq.should_persist, expected.should_persist);
            assert_eq!(par.should_persist, expected.should_persist);
            assert_eq!(seq.loaded_contents, expected.loaded_contents);
            assert_eq!(par.loaded_contents, expected.loaded_contents);
            assert_eq!(seq.read_errors, expected.read_errors);
            assert_eq!(par.read_errors, expected.read_errors);
            assert_eq!(seq.entries, expected.entries);
            assert_eq!(par.entries, expected.entries);
        }
    }
}
