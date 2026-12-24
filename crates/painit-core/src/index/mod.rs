//! Incremental search and backlink index.
//!
//! [`VaultIndex`] keeps parsed note metadata, full-text search data, outgoing
//! links, and incoming backlinks in memory. Edits are incremental: upserting or
//! removing a note only re-reads that note and the notes whose links can change
//! resolution, rather than rebuilding the whole vault.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::error::IndexError;
use crate::index_cache::{CachedNote, FileFingerprint};
use crate::markdown::{Document, WikiLink};
use crate::note::{ContentDigest, Note, NoteContent, NoteId, NotePath};

mod resolution;
mod scoring;

use resolution::{
    BacklinkTargets, BulkNoteOutcome, IdBucket, LinkLookup, LinkPathResolver, ResolverKind,
    TierKeys, apply_bulk_outcomes, build_name_tables, build_path_and_tag_tables,
    insert_entry_name_keys, insert_entry_tags, is_ascii_lowercase, is_markdown_path,
    is_safe_vault_path, lookup_keys, make_backlink, match_keys, normalize_name, normalize_path,
    normalize_tag, path_lookup_keys, path_name_key, remove_bucket_key, remove_key,
    resolve_entry_bulk, resolve_links_for_entry, stem_name_key, sync_alias_keys, sync_name_key,
};
use scoring::{quick_switch_score, score_note};

/// Maximum number of characters retained in a backlink snippet.
pub const BACKLINK_SNIPPET_CHARS: usize = 160;

/// Minimum batch size before bulk index phases fan out across `rayon`.
const PARALLEL_BULK_THRESHOLD: usize = 256;

/// A file a wikilink can resolve to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResolvedTarget {
    /// A Markdown note tracked by the index.
    Note(NoteId),
    /// A non-note file such as an image, audio clip, or canvas.
    Attachment(String),
}

impl ResolvedTarget {
    /// Returns the note identifier when the target is a note.
    #[must_use]
    pub const fn note_id(&self) -> Option<&NoteId> {
        match self {
            Self::Note(id) => Some(id),
            Self::Attachment(_) => None,
        }
    }

    /// Returns the vault-relative path of the target.
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::Note(id) => id.as_str(),
            Self::Attachment(path) => path,
        }
    }

    /// Returns whether the target is a non-note attachment.
    #[must_use]
    pub const fn is_attachment(&self) -> bool {
        matches!(self, Self::Attachment(_))
    }
}

/// A note as stored inside [`VaultIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedNote {
    id: NoteId,
    path: NotePath,
    path_lower: Arc<str>,
    title: String,
    title_lower: String,
    aliases: Vec<String>,
    aliases_lower: Vec<String>,
    tags: BTreeSet<String>,
    tags_lower: Vec<String>,
    headings: Vec<String>,
    content: Option<NoteContent>,
    content_len: u64,
    digest: ContentDigest,
    links: Vec<WikiLink>,
    file_links: Vec<String>,
    resolved: Vec<Option<ResolvedTarget>>,
}

impl IndexedNote {
    /// Returns the note identifier.
    #[must_use]
    pub const fn id(&self) -> &NoteId {
        &self.id
    }

    /// Returns the vault-relative path.
    #[must_use]
    pub const fn path(&self) -> &NotePath {
        &self.path
    }

    /// Returns the resolved display title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns frontmatter aliases in declaration order.
    #[must_use]
    pub fn aliases(&self) -> &[String] {
        &self.aliases
    }

    /// Returns unique tags in sorted order.
    ///
    /// A [`BTreeSet`] orders lexicographically, so document order is not
    /// retained. Display casing is preserved per note; indexes key on
    /// [`Self::tags`] values after lowercasing.
    #[must_use]
    pub const fn tags(&self) -> &BTreeSet<String> {
        &self.tags
    }

    /// Returns heading text in document order.
    #[must_use]
    pub fn headings(&self) -> &[String] {
        &self.headings
    }

    /// Returns the raw Markdown source when hydrated in memory.
    #[must_use]
    pub const fn content(&self) -> Option<&NoteContent> {
        self.content.as_ref()
    }

    /// Returns the byte length of the note's raw UTF-8 source.
    #[must_use]
    pub const fn content_len(&self) -> u64 {
        self.content_len
    }

    /// Returns the SHA-256 digest recorded for this note's content.
    #[must_use]
    pub const fn content_digest(&self) -> ContentDigest {
        self.digest
    }

    /// Returns parsed outgoing links.
    #[must_use]
    pub fn links(&self) -> &[WikiLink] {
        &self.links
    }

    /// Returns the distinct paths its Markdown links name.
    #[must_use]
    pub fn file_links(&self) -> &[String] {
        &self.file_links
    }

    /// Converts this indexed entry into a metadata-only cache record.
    #[must_use]
    pub fn to_cached(&self, fingerprint: FileFingerprint) -> CachedNote {
        CachedNote {
            path: self.path.clone(),
            fingerprint,
            digest: self.digest,
            content_len: self.content_len,
            title: self.title.clone(),
            aliases: self.aliases.clone(),
            tags: self.tags.clone(),
            headings: self.headings.clone(),
            links: self.links.clone(),
            file_links: self.file_links.clone(),
        }
    }

    /// Builds an index entry from a note and its parsed document.
    fn from_note(note: &Note, document: &Document) -> Self {
        let tags: BTreeSet<String> = document.tags.iter().map(|tag| tag.name.clone()).collect();
        let tags_lower = normalized_tags_vec(&tags);
        let content_len = u64::try_from(note.content().as_str().len()).unwrap_or(u64::MAX);
        let path_lower = path_lower_arc(note.path().as_str(), note.id());
        Self {
            id: note.id().clone(),
            path: note.path().clone(),
            path_lower,
            title: document.title.clone(),
            title_lower: document.title.to_lowercase(),
            aliases: document.frontmatter.aliases.clone(),
            aliases_lower: document
                .frontmatter
                .aliases
                .iter()
                .map(|alias| alias.to_lowercase())
                .collect(),
            tags,
            tags_lower,
            headings: document
                .headings
                .iter()
                .map(|heading| heading.text.clone())
                .collect(),
            content: Some(note.content().clone()),
            content_len,
            digest: note.digest(),
            links: document.links.clone(),
            file_links: document.file_links.clone(),
            resolved: Vec::with_capacity(document.links.len()),
        }
    }

    /// Builds an index entry from a cached note record and optional body.
    fn from_cached(cached: CachedNote, content: Option<NoteContent>) -> Self {
        let id = NoteId::from_path(&cached.path);
        let path_lower = path_lower_arc(cached.path.as_str(), &id);
        let title_lower = cached.title.to_lowercase();
        let aliases_lower = cached
            .aliases
            .iter()
            .map(|alias| alias.to_lowercase())
            .collect();
        let tags_lower = normalized_tags_vec(&cached.tags);
        Self {
            id,
            path: cached.path,
            path_lower,
            title: cached.title,
            title_lower,
            aliases: cached.aliases,
            aliases_lower,
            tags: cached.tags,
            tags_lower,
            headings: cached.headings,
            content,
            content_len: cached.content_len,
            digest: cached.digest,
            links: cached.links,
            file_links: cached.file_links,
            resolved: Vec::new(),
        }
    }
}

fn normalized_tags_vec(tags: &BTreeSet<String>) -> Vec<String> {
    let mut tags_lower: Vec<String> = tags.iter().map(|tag| normalize_tag(tag)).collect();
    if tags_lower.len() > 1 {
        tags_lower.sort_unstable();
        tags_lower.dedup();
    }
    tags_lower
}

fn path_lower_arc(path: &str, id: &NoteId) -> Arc<str> {
    if id.as_str() == path && is_ascii_lowercase(path) {
        id.as_arc()
    } else {
        Arc::from(path.to_lowercase())
    }
}

/// An incoming reference to a note.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Backlink {
    /// Note that contains the link.
    pub source: NoteId,
    /// Path of the source note.
    pub source_path: NotePath,
    /// One-based line number of the link in the source note.
    pub line: u32,
    /// Trimmed source line excerpt.
    pub snippet: String,
    /// Heading fragment requested by the link, if any.
    pub heading: Option<String>,
    /// Block identifier requested by a `#^id` subpath, if any.
    pub block_id: Option<String>,
    /// Whether the reference used embed syntax (`![[...]]`).
    pub embed: bool,
    /// Raw target text as written in the source note.
    pub link_text: String,
}

/// Lightweight internal backlink reference whose excerpt is hydrated lazily.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BacklinkEdge {
    source: NoteId,
    line: u32,
    link_index: u32,
}

/// Lightweight note metadata for explorer and tab surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSummary {
    /// Note identifier.
    pub id: NoteId,
    /// Vault-relative path.
    pub path: NotePath,
    /// Resolved display title.
    pub title: String,
    /// Tags declared by the note.
    pub tags: BTreeSet<String>,
    /// Number of outgoing links.
    pub link_count: usize,
    /// Number of incoming backlinks.
    pub backlink_count: usize,
}

/// Whether searches distinguish letter case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaseSensitivity {
    /// Fold ASCII and Unicode case when matching.
    #[default]
    Insensitive,
    /// Require an exact case match.
    Sensitive,
}

/// Full-text and metadata search request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// Text matched against titles, aliases, paths, and note content.
    pub text: String,
    /// Tags that must all be present on a matching note.
    pub tags: Vec<String>,
    /// Case handling for text matching; tag filters always ignore case.
    pub case_sensitivity: CaseSensitivity,
    /// Maximum number of hits; `0` means unlimited.
    pub limit: usize,
}

impl SearchQuery {
    /// Creates a query for `text` with case-insensitive matching and no limit.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tags: Vec::new(),
            case_sensitivity: CaseSensitivity::Insensitive,
            limit: 0,
        }
    }

    /// Requires a tag to be present.
    #[must_use]
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Overrides case handling.
    #[must_use]
    pub const fn with_case_sensitivity(mut self, case_sensitivity: CaseSensitivity) -> Self {
        self.case_sensitivity = case_sensitivity;
        self
    }

    /// Caps the number of returned hits.
    #[must_use]
    pub const fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
}

/// Field that produced the strongest match for a search hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchField {
    /// Title.
    Title,
    /// Frontmatter alias.
    Alias,
    /// Tag filter.
    Tag,
    /// Vault-relative path.
    Path,
    /// Body content.
    Content,
    /// Empty query returning all notes.
    All,
}

/// A ranked search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// Matching note identifier.
    pub note: NoteId,
    /// Resolved note title.
    pub title: String,
    /// Relative score; higher is a better match.
    pub score: u32,
    /// Strongest field that matched.
    pub matched_field: MatchField,
    /// Matching line number for content matches.
    pub line: Option<u32>,
    /// Trimmed line excerpt for content matches.
    pub snippet: Option<String>,
}

/// Ranked search result plus its content location.
struct ContentMatch {
    line: Option<u32>,
    snippet: Option<String>,
}

/// In-memory incremental index for one vault.
#[derive(Debug)]
pub struct VaultIndex {
    generation: u64,
    notes: BTreeMap<NoteId, IndexedNote>,
    path_to_id: FxHashMap<Arc<str>, NoteId>,
    path_index: FxHashMap<String, IdBucket>,
    stem_index: FxHashMap<String, IdBucket>,
    title_index: FxHashMap<String, IdBucket>,
    alias_index: FxHashMap<String, IdBucket>,
    tag_index: BTreeMap<String, BTreeSet<NoteId>>,
    backlinks: FxHashMap<NoteId, Vec<BacklinkEdge>>,
    attachments: BTreeSet<String>,
    resolver: LinkPathResolver,
    pending: FxHashMap<String, BTreeSet<NoteId>>,
    pending_by_source: FxHashMap<NoteId, BTreeSet<String>>,
    resolved_by_key: FxHashMap<String, BTreeSet<NoteId>>,
    resolved_by_key_ready: bool,
    #[cfg(test)]
    reindex_calls: usize,
}

impl Default for VaultIndex {
    fn default() -> Self {
        Self {
            generation: 0,
            notes: BTreeMap::new(),
            path_to_id: FxHashMap::default(),
            path_index: FxHashMap::default(),
            stem_index: FxHashMap::default(),
            title_index: FxHashMap::default(),
            alias_index: FxHashMap::default(),
            tag_index: BTreeMap::new(),
            backlinks: FxHashMap::default(),
            attachments: BTreeSet::new(),
            resolver: LinkPathResolver::default(),
            pending: FxHashMap::default(),
            pending_by_source: FxHashMap::default(),
            resolved_by_key: FxHashMap::default(),
            resolved_by_key_ready: true,
            #[cfg(test)]
            reindex_calls: 0,
        }
    }
}

impl VaultIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a monotonic generation that changes on every index mutation.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    const fn bump_generation(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// Returns the number of indexed notes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Returns whether the index contains no notes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Returns whether `id` is indexed.
    #[must_use]
    pub fn contains(&self, id: &NoteId) -> bool {
        self.notes.contains_key(id)
    }

    /// Returns whether `path` is already indexed.
    #[must_use]
    pub fn contains_path(&self, path: &NotePath) -> bool {
        self.path_to_id.contains_key(path.as_str())
    }

    /// Returns an indexed note.
    #[must_use]
    pub fn note(&self, id: &NoteId) -> Option<&IndexedNote> {
        self.notes.get(id)
    }

    /// Iterates over indexed notes in identifier order.
    pub fn notes(&self) -> impl Iterator<Item = &IndexedNote> {
        self.notes.values()
    }

    /// Returns the raw Markdown source for a note when hydrated in memory.
    #[must_use]
    pub fn content(&self, id: &NoteId) -> Option<&str> {
        self.notes
            .get(id)
            .and_then(|note| note.content.as_ref().map(NoteContent::as_str))
    }

    /// Stores a lazily read note body on an already-indexed note entry.
    pub fn hydrate_content(&mut self, id: &NoteId, content: NoteContent) -> bool {
        let Some(entry) = self.notes.get_mut(id) else {
            return false;
        };
        entry.content_len = u64::try_from(content.as_str().len()).unwrap_or(u64::MAX);
        entry.digest = content.digest();
        entry.content = Some(content);
        true
    }

    /// Returns the paths of indexed notes whose bodies have not been hydrated yet.
    #[must_use]
    pub fn unloaded_note_paths(&self) -> Vec<NotePath> {
        self.notes
            .values()
            .filter(|note| note.content.is_none())
            .map(|note| note.path.clone())
            .collect()
    }

    /// Builds a complete index in two phases from metadata-only cache records.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::PathConflict`] when `entries` contains two notes
    /// claiming the same vault-relative path.
    pub fn from_cached(
        entries: Vec<CachedNote>,
        attachments: &[String],
    ) -> Result<Self, IndexError> {
        Self::from_cached_with_contents(entries, attachments, FxHashMap::default())
    }

    /// Builds a complete index from cache records and any already-read note bodies.
    ///
    /// Phase 1 builds entry tables and registers every note and attachment.
    /// Phase 2 resolves outgoing links and backlink edges in parallel for large vaults,
    /// deferring `resolved_by_key` map population until the first incremental mutation.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::PathConflict`] when `entries` contains two notes
    /// claiming the same vault-relative path.
    pub fn from_cached_with_contents(
        entries: Vec<CachedNote>,
        attachments: &[String],
        mut contents: FxHashMap<NotePath, NoteContent>,
    ) -> Result<Self, IndexError> {
        let pairs: Vec<(CachedNote, Option<NoteContent>)> = entries
            .into_iter()
            .map(|cached| {
                let content = contents.remove(&cached.path);
                (cached, content)
            })
            .collect();
        let built_entries: Vec<IndexedNote> = if pairs.len() >= PARALLEL_BULK_THRESHOLD {
            pairs
                .into_par_iter()
                .map(|(cached, content)| IndexedNote::from_cached(cached, content))
                .collect()
        } else {
            pairs
                .into_iter()
                .map(|(cached, content)| IndexedNote::from_cached(cached, content))
                .collect()
        };

        let (path_tables, name_tables) = if built_entries.len() >= PARALLEL_BULK_THRESHOLD {
            rayon::join(
                || build_path_and_tag_tables(&built_entries, attachments.len()),
                || build_name_tables(&built_entries),
            )
        } else {
            (
                build_path_and_tag_tables(&built_entries, attachments.len()),
                build_name_tables(&built_entries),
            )
        };
        let path_tables = path_tables?;

        let mut index = Self::new();
        index.path_to_id = path_tables.path_to_id;
        index.resolver = path_tables.resolver;
        index.tag_index = path_tables.tag_index;
        index.path_index = name_tables.paths;
        index.stem_index = name_tables.stems;
        index.title_index = name_tables.titles;
        index.alias_index = name_tables.aliases;
        index.notes = built_entries
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect();

        for raw_attachment in attachments {
            if let Some(path) = index.normalize_new_attachment(raw_attachment) {
                index.resolver.insert(&path);
                index.attachments.insert(path);
            }
        }

        let outcomes = index.resolve_bulk_outcomes();
        apply_bulk_outcomes(&mut index, outcomes);
        index.resolved_by_key_ready = false;

        if !index.notes.is_empty() || !index.attachments.is_empty() {
            index.bump_generation();
        }

        Ok(index)
    }

    fn resolve_bulk_outcomes(&self) -> Vec<BulkNoteOutcome> {
        let lookup = LinkLookup {
            notes: &self.notes,
            path_to_id: &self.path_to_id,
            path_index: &self.path_index,
            stem_index: &self.stem_index,
            title_index: &self.title_index,
            alias_index: &self.alias_index,
            attachments: &self.attachments,
            resolver: &self.resolver,
        };

        if self.notes.len() >= PARALLEL_BULK_THRESHOLD {
            let note_refs: Vec<&IndexedNote> = self.notes.values().collect();
            note_refs
                .into_par_iter()
                .map(|entry| resolve_entry_bulk(&lookup, entry))
                .collect()
        } else {
            self.notes
                .values()
                .map(|entry| resolve_entry_bulk(&lookup, entry))
                .collect()
        }
    }

    fn ensure_resolved_by_key(&mut self) {
        if self.resolved_by_key_ready {
            return;
        }
        for entry in self.notes.values() {
            for (link, target) in entry.links.iter().zip(&entry.resolved) {
                if target.is_some() {
                    for key in lookup_keys(&link.target, entry.path.as_str()) {
                        self.resolved_by_key
                            .entry(key)
                            .or_default()
                            .insert(entry.id.clone());
                    }
                }
            }
        }
        self.resolved_by_key_ready = true;
    }

    /// Inserts or replaces a note and its parsed document.
    ///
    /// Incoming backlinks are updated immediately. Links that temporarily stop
    /// resolving are parked in a pending map and re-resolved when a matching
    /// note is later inserted.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::PathConflict`] when another note already owns the
    /// same vault-relative path.
    pub fn upsert_note(&mut self, note: &Note, document: &Document) -> Result<(), IndexError> {
        if let Some(existing) = self.path_to_id.get(note.path_str())
            && existing != note.id()
        {
            return Err(IndexError::PathConflict {
                path: note.path_str().to_owned(),
                existing: existing.clone(),
            });
        }

        self.ensure_resolved_by_key();
        let entry = IndexedNote::from_note(note, document);
        if let Some(old) = self.notes.remove(note.id()) {
            self.update_existing_entry(&old, entry);
        } else {
            self.insert_entry(entry);
        }
        self.bump_generation();
        Ok(())
    }

    /// Removes a note and all index entries derived from it.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn remove_note(&mut self, id: &NoteId) -> Result<(), IndexError> {
        if !self.notes.contains_key(id) {
            return Err(IndexError::NoteNotFound(id.clone()));
        }
        self.ensure_resolved_by_key();
        if self.unindex(id).is_some() {
            self.bump_generation();
            Ok(())
        } else {
            Err(IndexError::NoteNotFound(id.clone()))
        }
    }

    /// Removes several notes at once; see [`Self::update_batch`].
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`], changing nothing, when any of
    /// `ids` is not indexed.
    pub fn remove_notes(&mut self, ids: &[NoteId]) -> Result<(), IndexError> {
        self.update_batch(ids, &[])
    }

    /// Removes `removed` and inserts or replaces `upserted`, then re-resolves
    /// each affected note once, however many of its targets changed. Use it
    /// for folder moves and deletes: one call per note would re-resolve a note
    /// linking to all of them that many times.
    ///
    /// # Errors
    ///
    /// Changes nothing and returns [`IndexError::NoteNotFound`] when a removed
    /// note is not indexed, or [`IndexError::PathConflict`] when a note that
    /// stays owns the path of an upserted one.
    pub fn update_batch(
        &mut self,
        removed: &[NoteId],
        upserted: &[(Note, Document)],
    ) -> Result<(), IndexError> {
        let mut leaving = BTreeSet::new();
        for id in removed {
            if !self.notes.contains_key(id) {
                return Err(IndexError::NoteNotFound(id.clone()));
            }
            leaving.insert(id);
        }
        let mut arriving = BTreeMap::new();
        for (note, document) in upserted {
            if let Some(existing) = self.path_to_id.get(note.path_str())
                && existing != note.id()
                && !leaving.contains(existing)
            {
                return Err(IndexError::PathConflict {
                    path: note.path_str().to_owned(),
                    existing: existing.clone(),
                });
            }
            arriving.insert(note.id(), (note, document));
        }
        if leaving.is_empty() && arriving.is_empty() {
            return Ok(());
        }

        self.ensure_resolved_by_key();
        let mut sources = BTreeSet::new();
        leaving.extend(arriving.keys().copied());
        for id in leaving {
            self.detach(id, &mut sources);
        }
        let mut added_keys = BTreeSet::new();
        for (note, document) in arriving.into_values() {
            let entry = IndexedNote::from_note(note, document);
            self.register(&entry);
            added_keys.extend(match_keys(&entry));
            added_keys.extend(path_lookup_keys(entry.path.as_str()));
            sources.insert(entry.id.clone());
            self.notes.insert(entry.id.clone(), entry);
        }
        for key in &added_keys {
            for index in [&self.pending, &self.resolved_by_key] {
                if let Some(ids) = index.get(key) {
                    sources.extend(ids.iter().cloned());
                }
            }
        }
        sources.retain(|id| self.notes.contains_key(id));
        self.reindex_sources(sources);
        self.bump_generation();
        Ok(())
    }

    /// Moves a note to a new path, preserving its content and digest when loaded.
    ///
    /// Links elsewhere that targeted the old name become unresolved and are
    /// re-resolved if another note matches their raw target.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `from` is not indexed and
    /// [`IndexError::PathConflict`] when `to` is already occupied.
    pub fn rename_note(&mut self, from: &NoteId, to: &NotePath) -> Result<NoteId, IndexError> {
        let Some(content) = self.notes.get(from).map(|note| note.content.clone()) else {
            return Err(IndexError::NoteNotFound(from.clone()));
        };

        let new_id = NoteId::from_path(to);
        if new_id == *from {
            return Ok(new_id);
        }
        if let Some(existing) = self.path_to_id.get(to.as_str()) {
            return Err(IndexError::PathConflict {
                path: to.as_str().to_owned(),
                existing: existing.clone(),
            });
        }

        self.ensure_resolved_by_key();
        if let Some(content) = content {
            let note = Note::new(to.clone(), content);
            let document = Document::parse(note.content().as_str(), to.title());
            let removed = self.unindex(from);
            if let Err(error) = self.upsert_note(&note, &document) {
                if let Some(removed) = removed {
                    self.insert_entry(removed);
                }
                return Err(error);
            }
            return Ok(new_id);
        }

        let Some(mut entry) = self.unindex(from) else {
            return Err(IndexError::NoteNotFound(from.clone()));
        };
        let old_fallback_title = entry.path.title().to_owned();
        entry.id = new_id.clone();
        entry.path = to.clone();
        entry.path_lower = path_lower_arc(to.as_str(), &new_id);
        if entry.title == old_fallback_title {
            to.title().clone_into(&mut entry.title);
            entry.title_lower = entry.title.to_lowercase();
        }
        self.insert_entry(entry);
        self.bump_generation();
        Ok(new_id)
    }

    /// Resolves a wikilink body such as `Note#Heading|Alias` to an indexed note.
    ///
    /// The path part follows the vault's link-resolution rules: exact
    /// paths first, then extensions, then the shortest matching path with the
    /// vault root and the source folder preferred. Titles and aliases are a
    /// fallback for targets that name no file path. Ambiguous notes are
    /// ordered by shortest path and then by identifier.
    ///
    /// Use [`Self::resolve_link_from`] when the source note matters (relative
    /// links and same-folder preference) or when attachments are valid targets.
    #[must_use]
    pub fn resolve_link(&self, target: &str) -> Option<NoteId> {
        self.resolve_from(target, "")
            .and_then(|target| target.note_id().cloned())
    }

    /// Resolves a wikilink body such as `Note#Heading|Alias` written in `source`.
    ///
    /// Returns a note or a registered attachment. `source` supplies the folder
    /// used by relative paths (`./`, `../`) and by same-folder preference for
    /// ambiguous basenames. An empty target resolves to `source` itself, which
    /// covers `[[#Heading]]` and `[[#^block-id]]` links.
    #[must_use]
    pub fn resolve_link_from(&self, target: &str, source: &NotePath) -> Option<ResolvedTarget> {
        self.resolve_from(target, source.as_str())
    }

    /// Resolves a link written in a vault file whose path need not be a note,
    /// such as a `.canvas` file. `source_path` supplies the folder used by
    /// relative paths and same-folder preference for ambiguous basenames.
    #[must_use]
    pub fn resolve_link_from_path(
        &self,
        target: &str,
        source_path: &str,
    ) -> Option<ResolvedTarget> {
        self.resolve_from(target, source_path)
    }

    fn normalize_new_attachment(&self, path: &str) -> Option<String> {
        let raw = path.trim().replace('\\', "/");
        let path = normalize_path(&raw);
        if raw.starts_with('/')
            || !is_safe_vault_path(&path)
            || is_markdown_path(&path)
            || self.path_to_id.contains_key(path.as_str())
            || self.attachments.contains(&path)
            || self.resolver.exact(&path).is_some()
        {
            return None;
        }
        Some(path)
    }

    /// Registers a non-note file (attachment) for link resolution.
    ///
    /// The path is normalized to `/` separators. Returns `false` for empty,
    /// absolute, traversal, or Markdown-note paths, paths already registered,
    /// and paths that collide with a note [case-insensitively](Self::resolve_link).
    pub fn insert_attachment(&mut self, path: &str) -> bool {
        let Some(path) = self.normalize_new_attachment(path) else {
            return false;
        };
        self.ensure_resolved_by_key();
        self.resolver.insert(&path);
        self.attachments.insert(path.clone());
        let keys = path_lookup_keys(&path);
        self.re_resolve_for_added_keys(None, &keys);
        self.bump_generation();
        true
    }

    /// Removes a registered attachment and reranks links that used it.
    pub fn remove_attachment(&mut self, path: &str) -> bool {
        let path = normalize_path(path);
        if !self.attachments.contains(&path) {
            return false;
        }
        self.ensure_resolved_by_key();
        self.attachments.remove(&path);
        self.resolver.remove(&path);
        let mut sources = BTreeSet::new();
        for key in path_lookup_keys(&path) {
            if let Some(previous) = self.resolved_by_key.get(&key) {
                sources.extend(previous.iter().cloned());
            }
        }
        self.reindex_sources(sources);
        self.bump_generation();
        true
    }

    /// Returns whether `path` is a registered attachment.
    #[must_use]
    pub fn contains_attachment(&self, path: &str) -> bool {
        self.attachments.contains(&normalize_path(path))
    }

    /// Iterates over registered attachments in path order.
    pub fn attachments(&self) -> impl Iterator<Item = &str> {
        self.attachments.iter().map(String::as_str)
    }

    /// Returns outgoing links paired with every resolved target.
    ///
    /// Unlike [`Self::outgoing_links`], attachment targets are included.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn outgoing_targets(
        &self,
        id: &NoteId,
    ) -> Result<Vec<(&WikiLink, Option<&ResolvedTarget>)>, IndexError> {
        let note = self
            .notes
            .get(id)
            .ok_or_else(|| IndexError::NoteNotFound(id.clone()))?;
        Ok(note
            .links
            .iter()
            .zip(note.resolved.iter().map(Option::as_ref))
            .collect())
    }

    /// Returns the outgoing links of `id` that resolve to no note or attachment.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn unresolved_links(&self, id: &NoteId) -> Result<Vec<&WikiLink>, IndexError> {
        let note = self
            .notes
            .get(id)
            .ok_or_else(|| IndexError::NoteNotFound(id.clone()))?;
        Ok(note
            .links
            .iter()
            .zip(&note.resolved)
            .filter_map(|(link, target)| target.is_none().then_some(link))
            .collect())
    }

    /// Returns outgoing links paired with their resolved targets.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn outgoing_links(
        &self,
        id: &NoteId,
    ) -> Result<Vec<(&WikiLink, Option<&NoteId>)>, IndexError> {
        let note = self
            .notes
            .get(id)
            .ok_or_else(|| IndexError::NoteNotFound(id.clone()))?;
        Ok(note
            .links
            .iter()
            .zip(
                note.resolved
                    .iter()
                    .map(|target| target.as_ref().and_then(ResolvedTarget::note_id)),
            )
            .collect())
    }

    /// Returns the number of incoming backlinks targeting `id`.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn backlink_count(&self, id: &NoteId) -> Result<usize, IndexError> {
        if !self.notes.contains_key(id) {
            return Err(IndexError::NoteNotFound(id.clone()));
        }
        Ok(self.backlinks.get(id).map_or(0, Vec::len))
    }

    /// Returns the source note identifiers linking to `id` without reading note bodies.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn backlink_sources(&self, id: &NoteId) -> Result<Vec<NoteId>, IndexError> {
        if !self.notes.contains_key(id) {
            return Err(IndexError::NoteNotFound(id.clone()));
        }
        Ok(self.backlinks.get(id).map_or_else(Vec::new, |edges| {
            edges.iter().map(|edge| edge.source.clone()).collect()
        }))
    }

    /// Returns incoming backlinks for a note, sorted by source and line.
    ///
    /// Snippets are extracted from any already-hydrated source note bodies and
    /// left empty for unloaded notes; use [`Self::backlinks_with_reader`] to
    /// hydrate snippets lazily from storage.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn backlinks(&self, id: &NoteId) -> Result<Vec<Backlink>, IndexError> {
        self.backlinks_with_reader(id, |_| Err::<NoteContent, ()>(()))
    }

    /// Returns incoming backlinks for `id`, lazily reading unloaded source note bodies via `read_note`.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn backlinks_with_reader<E, R>(
        &self,
        id: &NoteId,
        mut read_note: R,
    ) -> Result<Vec<Backlink>, IndexError>
    where
        R: FnMut(&NotePath) -> Result<NoteContent, E>,
    {
        if !self.notes.contains_key(id) {
            return Err(IndexError::NoteNotFound(id.clone()));
        }
        let Some(edges) = self.backlinks.get(id) else {
            return Ok(Vec::new());
        };

        let mut lines_by_source: FxHashMap<&NoteId, BTreeSet<u32>> = FxHashMap::default();
        for edge in edges {
            lines_by_source
                .entry(&edge.source)
                .or_default()
                .insert(edge.line);
        }

        let mut snippets_by_source: FxHashMap<&NoteId, BTreeMap<u32, String>> =
            FxHashMap::default();
        snippets_by_source.reserve(lines_by_source.len());
        for (source_id, lines) in lines_by_source {
            let Some(source_note) = self.notes.get(source_id) else {
                continue;
            };
            let snippets = source_note.content.as_ref().map_or_else(
                || {
                    read_note(&source_note.path).map_or_else(
                        |_| BTreeMap::new(),
                        |content| content.snippets_for_lines(&lines, BACKLINK_SNIPPET_CHARS),
                    )
                },
                |content| content.snippets_for_lines(&lines, BACKLINK_SNIPPET_CHARS),
            );
            snippets_by_source.insert(source_id, snippets);
        }

        let mut resolved = Vec::with_capacity(edges.len());
        for edge in edges {
            let Some(source_note) = self.notes.get(&edge.source) else {
                continue;
            };
            let Some(link) = usize::try_from(edge.link_index)
                .ok()
                .and_then(|idx| source_note.links.get(idx))
            else {
                continue;
            };
            let snippet = snippets_by_source
                .get(&edge.source)
                .and_then(|map| map.get(&edge.line))
                .cloned()
                .unwrap_or_default();
            resolved.push(make_backlink(source_note, link, snippet));
        }
        resolved.sort_unstable();
        Ok(resolved)
    }

    /// Returns notes carrying a tag, ignoring case and a leading `#`.
    #[must_use]
    pub fn notes_with_tag(&self, tag: &str) -> BTreeSet<NoteId> {
        self.tag_index
            .get(&normalize_tag(tag))
            .cloned()
            .unwrap_or_default()
    }

    /// Iterates over known tags and their note counts.
    pub fn tags(&self) -> impl Iterator<Item = (&str, usize)> {
        self.tag_index
            .iter()
            .map(|(tag, notes)| (tag.as_str(), notes.len()))
    }

    /// Builds lightweight summaries for every indexed note.
    #[must_use]
    pub fn summaries(&self) -> Vec<NoteSummary> {
        self.notes
            .values()
            .map(|note| NoteSummary {
                id: note.id.clone(),
                path: note.path.clone(),
                title: note.title.clone(),
                tags: note.tags.clone(),
                link_count: note.links.len(),
                backlink_count: self.backlinks.get(&note.id).map_or(0, Vec::len),
            })
            .collect()
    }

    /// Runs a full-text and metadata search.
    #[must_use]
    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        let needle = match query.case_sensitivity {
            CaseSensitivity::Sensitive => query.text.trim().to_owned(),
            CaseSensitivity::Insensitive => query.text.trim().to_lowercase(),
        };
        let tags: Vec<String> = query
            .tags
            .iter()
            .map(|tag| normalize_tag(tag))
            .filter(|tag| !tag.is_empty())
            .collect();

        let mut hits = Vec::new();
        for note in self.notes.values() {
            if !tags
                .iter()
                .all(|tag| note.tags_lower.iter().any(|candidate| candidate == tag))
            {
                continue;
            }

            if needle.is_empty() {
                if tags.is_empty() {
                    hits.push(SearchHit {
                        note: note.id.clone(),
                        title: note.title.clone(),
                        score: 0,
                        matched_field: MatchField::All,
                        line: None,
                        snippet: None,
                    });
                } else {
                    hits.push(SearchHit {
                        note: note.id.clone(),
                        title: note.title.clone(),
                        score: 300,
                        matched_field: MatchField::Tag,
                        line: None,
                        snippet: None,
                    });
                }
                continue;
            }

            if let Some(hit) = score_note(note, &needle, query.case_sensitivity, tags.len()) {
                hits.push(hit);
            }
        }

        hits.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.note.cmp(&right.note))
        });
        if query.limit > 0 {
            hits.truncate(query.limit);
        }
        hits
    }

    /// Returns notes whose title, alias, or path contains `query`.
    ///
    /// This is the quick-switcher path: body content is intentionally excluded.
    #[must_use]
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<NoteId> {
        let needle = query.trim().to_lowercase();
        let mut matches: Vec<(u32, &NoteId)> = self
            .notes
            .values()
            .filter_map(|note| {
                let score = quick_switch_score(note, &needle)?;
                Some((score, &note.id))
            })
            .collect();
        matches.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(right.1)));
        if limit > 0 {
            matches.truncate(limit);
        }
        matches.into_iter().map(|(_, id)| id.clone()).collect()
    }

    /// Removes a note from every index and returns its entry.
    fn unindex(&mut self, id: &NoteId) -> Option<IndexedNote> {
        let mut sources = BTreeSet::new();
        let entry = self.detach(id, &mut sources)?;
        self.reindex_sources(sources);
        Some(entry)
    }

    /// Takes a note out of every index, adding the notes that linked to it to
    /// `sources` for the caller to re-resolve.
    fn detach(&mut self, id: &NoteId, sources: &mut BTreeSet<NoteId>) -> Option<IndexedNote> {
        let mut entry = self.notes.remove(id)?;
        self.clear_outgoing_backlinks(&entry);
        self.remove_name_keys(&entry);
        self.remove_tags(&entry);
        self.path_to_id.remove(entry.path.as_str());
        self.resolver.remove(entry.path.as_str());

        let incoming = self.backlinks.remove(id).unwrap_or_default();
        sources.extend(incoming.into_iter().map(|edge| edge.source));

        entry.resolved.clear();
        Some(entry)
    }

    /// Adds a note to the name, tag and path tables.
    fn register(&mut self, entry: &IndexedNote) {
        self.add_name_keys(entry);
        self.add_tags(entry);
        self.path_to_id.insert(entry.id.as_arc(), entry.id.clone());
        self.resolver.insert_arc(
            entry.id.as_arc(),
            Arc::clone(&entry.path_lower),
            ResolverKind::Markdown,
        );
    }

    /// Inserts a prepared entry and re-resolves pending links that now match.
    fn insert_entry(&mut self, mut entry: IndexedNote) {
        self.register(&entry);

        self.resolve_outgoing(&mut entry);
        let mut added_keys = match_keys(&entry);
        added_keys.extend(path_lookup_keys(entry.path.as_str()));
        let id = entry.id.clone();
        self.notes.insert(entry.id.clone(), entry);
        self.re_resolve_for_added_keys(Some(&id), &added_keys);
    }

    /// Updates an indexed note in place without re-indexing unaffected sources.
    ///
    /// Only name tiers whose keys actually changed trigger re-resolution of
    /// incoming links, so saving a hub note's body performs no re-indexing at
    /// all while `title`/`aliases` swaps are still detected.
    fn update_existing_entry(&mut self, old: &IndexedNote, mut new: IndexedNote) {
        self.clear_outgoing_backlinks(old);
        self.remove_tags(old);
        self.add_tags(&new);

        if old.path != new.path {
            self.path_to_id.remove(old.path.as_str());
            self.path_to_id.insert(new.id.as_arc(), new.id.clone());
            self.resolver.remove(old.path.as_str());
            self.resolver.insert_arc(
                new.id.as_arc(),
                Arc::clone(&new.path_lower),
                ResolverKind::Markdown,
            );
        }

        let old_keys = TierKeys::from_entry(old);
        let new_keys = TierKeys::from_entry(&new);
        let mut removed = BTreeSet::new();
        let mut added = BTreeSet::new();
        sync_name_key(
            &mut self.path_index,
            &new.id,
            &old_keys.path,
            &new_keys.path,
            &mut removed,
            &mut added,
        );
        sync_name_key(
            &mut self.stem_index,
            &new.id,
            &old_keys.stem,
            &new_keys.stem,
            &mut removed,
            &mut added,
        );
        sync_name_key(
            &mut self.title_index,
            &new.id,
            &old_keys.title,
            &new_keys.title,
            &mut removed,
            &mut added,
        );
        sync_alias_keys(
            &mut self.alias_index,
            &new.id,
            &old_keys.aliases,
            &new_keys.aliases,
            &mut removed,
            &mut added,
        );
        if old.path != new.path {
            added.extend(path_lookup_keys(new.path.as_str()));
        }

        self.resolve_outgoing(&mut new);
        let id = new.id.clone();
        self.notes.insert(id.clone(), new);

        let mut sources = BTreeSet::new();
        if !removed.is_empty()
            && let Some(backlinks) = self.backlinks.get(&id)
        {
            sources.extend(backlinks.iter().map(|edge| edge.source.clone()));
        }
        self.collect_reresolve_sources(Some(&id), &added, &mut sources);
        self.reindex_sources(sources);
    }

    /// Re-resolves pending and previously-resolved sources for newly added keys.
    fn re_resolve_for_added_keys(
        &mut self,
        inserted_id: Option<&NoteId>,
        added_keys: &BTreeSet<String>,
    ) {
        let mut sources = BTreeSet::new();
        self.collect_reresolve_sources(inserted_id, added_keys, &mut sources);
        self.reindex_sources(sources);
    }

    /// Collects sources whose resolution can change for `keys`.
    fn collect_reresolve_sources(
        &mut self,
        inserted_id: Option<&NoteId>,
        keys: &BTreeSet<String>,
        sources: &mut BTreeSet<NoteId>,
    ) {
        for key in keys {
            if let Some(pending) = self.pending.remove(key) {
                sources.extend(pending.iter().cloned());
            }
            let Some(previous) = self.resolved_by_key.get(key) else {
                continue;
            };
            for source_id in previous {
                if inserted_id == Some(source_id) {
                    continue;
                }
                if self.link_may_change(source_id, key) {
                    sources.insert(source_id.clone());
                }
            }
        }
    }

    /// Returns whether one of `source_id`'s links keyed by `key` now resolves
    /// differently from what the index recorded.
    fn link_may_change(&self, source_id: &NoteId, key: &str) -> bool {
        let Some(source) = self.notes.get(source_id) else {
            return true;
        };
        source
            .links
            .iter()
            .zip(&source.resolved)
            .any(|(link, old)| {
                lookup_keys(&link.target, source.path.as_str()).contains(key)
                    && self.resolve_from(&link.target, source.path.as_str()) != *old
            })
    }

    /// Re-resolves the given sources, deduplicated by the caller.
    fn reindex_sources(&mut self, sources: BTreeSet<NoteId>) {
        for source in sources {
            self.reindex_source(&source);
        }
    }

    /// Re-resolves every outgoing link of an indexed note.
    fn reindex_source(&mut self, id: &NoteId) {
        #[cfg(test)]
        {
            self.reindex_calls = self.reindex_calls.saturating_add(1);
        }
        let Some(mut entry) = self.notes.remove(id) else {
            return;
        };
        self.clear_outgoing_backlinks(&entry);
        self.resolve_outgoing(&mut entry);
        self.notes.insert(entry.id.clone(), entry);
    }

    /// Removes backlinks contributed by `entry` and clears its pending entries.
    fn clear_outgoing_backlinks(&mut self, entry: &IndexedNote) {
        for target in entry.resolved.iter().flatten() {
            let Some(target_id) = target.note_id() else {
                continue;
            };
            let empty = self.backlinks.get_mut(target_id).is_some_and(|backlinks| {
                backlinks.retain(|edge| edge.source != entry.id);
                backlinks.is_empty()
            });
            if empty {
                self.backlinks.remove(target_id);
            }
        }
        for (link, target) in entry.links.iter().zip(&entry.resolved) {
            if target.is_some() {
                for key in lookup_keys(&link.target, entry.path.as_str()) {
                    remove_key(&mut self.resolved_by_key, &key, &entry.id);
                }
            }
        }
        self.remove_pending_source(&entry.id);
    }

    /// Recomputes link resolutions and backlinks for `entry`.
    fn resolve_outgoing(&mut self, entry: &mut IndexedNote) {
        let lookup = LinkLookup {
            notes: &self.notes,
            path_to_id: &self.path_to_id,
            path_index: &self.path_index,
            stem_index: &self.stem_index,
            title_index: &self.title_index,
            alias_index: &self.alias_index,
            attachments: &self.attachments,
            resolver: &self.resolver,
        };
        let mut targets_bundle = BacklinkTargets {
            backlinks: &mut self.backlinks,
            pending: &mut self.pending,
            pending_by_source: &mut self.pending_by_source,
            resolved_by_key: &mut self.resolved_by_key,
        };
        entry.resolved = resolve_links_for_entry(&lookup, &mut targets_bundle, entry);
    }

    /// Resolves a raw target using vault path rules, then title/alias keys.
    fn resolve_from(&self, target: &str, source_path: &str) -> Option<ResolvedTarget> {
        let lookup = LinkLookup {
            notes: &self.notes,
            path_to_id: &self.path_to_id,
            path_index: &self.path_index,
            stem_index: &self.stem_index,
            title_index: &self.title_index,
            alias_index: &self.alias_index,
            attachments: &self.attachments,
            resolver: &self.resolver,
        };
        lookup.resolve_from(target, source_path)
    }
}

impl VaultIndex {
    /// Removes every pending reference emitted by `id`.
    fn remove_pending_source(&mut self, id: &NoteId) {
        let Some(keys) = self.pending_by_source.remove(id) else {
            return;
        };
        for key in keys {
            remove_key(&mut self.pending, &key, id);
        }
    }

    /// Registers path, stem, title, and alias keys for a note.
    fn add_name_keys(&mut self, entry: &IndexedNote) {
        insert_entry_name_keys(
            &mut self.path_index,
            &mut self.stem_index,
            &mut self.title_index,
            &mut self.alias_index,
            entry,
        );
    }

    /// Removes path, stem, title, and alias keys for a note.
    fn remove_name_keys(&mut self, entry: &IndexedNote) {
        remove_bucket_key(
            &mut self.path_index,
            path_name_key(&entry.path_lower),
            &entry.id,
        );
        remove_bucket_key(
            &mut self.stem_index,
            stem_name_key(&entry.path_lower),
            &entry.id,
        );
        remove_bucket_key(
            &mut self.title_index,
            &normalize_name(&entry.title),
            &entry.id,
        );
        for alias in &entry.aliases {
            remove_bucket_key(&mut self.alias_index, &normalize_name(alias), &entry.id);
        }
    }

    /// Registers all tags of a note in the tag index.
    fn add_tags(&mut self, entry: &IndexedNote) {
        insert_entry_tags(&mut self.tag_index, entry);
    }

    /// Removes all tags of a note from the tag index.
    fn remove_tags(&mut self, entry: &IndexedNote) {
        for tag in &entry.tags_lower {
            let empty = self.tag_index.get_mut(tag).is_some_and(|notes| {
                notes.remove(&entry.id);
                notes.is_empty()
            });
            if empty {
                self.tag_index.remove(tag);
            }
        }
    }
}

#[cfg(test)]
mod tests;
