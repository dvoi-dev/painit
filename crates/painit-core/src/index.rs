//! Incremental search and backlink index.
//!
//! [`VaultIndex`] keeps parsed note metadata, full-text search data, outgoing
//! links, and incoming backlinks in memory. Edits are incremental: upserting or
//! removing a note only re-reads that note and the notes whose links can change
//! resolution, rather than rebuilding the whole vault.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::IndexError;
use crate::index_cache::{CachedNote, FileFingerprint};
use crate::markdown::{Document, WikiLink};
use crate::note::{ContentDigest, Note, NoteContent, NoteId, NotePath};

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
    /// The path part follows Obsidian's `getFirstLinkpathDest` rules: exact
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
        let mut entry = self.notes.remove(id)?;
        self.clear_outgoing_backlinks(&entry);
        self.remove_name_keys(&entry);
        self.remove_tags(&entry);
        self.path_to_id.remove(entry.path.as_str());
        self.resolver.remove(entry.path.as_str());

        let incoming = self.backlinks.remove(id).unwrap_or_default();
        let mut reindexed = BTreeSet::new();
        for edge in incoming {
            if reindexed.insert(edge.source.clone()) {
                self.reindex_source(&edge.source);
            }
        }

        entry.resolved.clear();
        Some(entry)
    }

    /// Inserts a prepared entry and re-resolves pending links that now match.
    fn insert_entry(&mut self, mut entry: IndexedNote) {
        self.add_name_keys(&entry);
        self.add_tags(&entry);
        self.path_to_id.insert(entry.id.as_arc(), entry.id.clone());
        self.resolver.insert_arc(
            entry.id.as_arc(),
            Arc::clone(&entry.path_lower),
            ResolverKind::Markdown,
        );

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

    /// Resolves a raw target using Obsidian path rules, then title/alias keys.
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

/// Read-only view of the name and path tables used to resolve links.
struct LinkLookup<'a> {
    notes: &'a BTreeMap<NoteId, IndexedNote>,
    path_to_id: &'a FxHashMap<Arc<str>, NoteId>,
    path_index: &'a FxHashMap<String, IdBucket>,
    stem_index: &'a FxHashMap<String, IdBucket>,
    title_index: &'a FxHashMap<String, IdBucket>,
    alias_index: &'a FxHashMap<String, IdBucket>,
    attachments: &'a BTreeSet<String>,
    resolver: &'a LinkPathResolver,
}

impl LinkLookup<'_> {
    fn resolve_from(&self, target: &str, source_path: &str) -> Option<ResolvedTarget> {
        let path = wikilink_target_slice(target);
        if let Some(resolved_path) = self.resolver.resolve(path, source_path) {
            if let Some(id) = self.path_to_id.get(resolved_path) {
                return Some(ResolvedTarget::Note(id.clone()));
            }
            if self.attachments.contains(resolved_path) {
                return Some(ResolvedTarget::Attachment(resolved_path.to_owned()));
            }
        }

        let explicit_path = path.starts_with('/')
            || path.starts_with("./")
            || path.starts_with("../")
            || path.contains('/');
        if explicit_path {
            return None;
        }
        let key = normalize_name_cow(path);
        if key.is_empty() {
            return None;
        }
        for index in [self.title_index, self.alias_index] {
            if let Some(ids) = index.get(key.as_ref()) {
                return ids.pick_note(self.notes).map(ResolvedTarget::Note);
            }
        }
        // Path/stem tiers remain a fallback for names the resolver rejects,
        // such as a bare `.md` target typed without its stem.
        for index in [self.path_index, self.stem_index] {
            if let Some(ids) = index.get(key.as_ref()) {
                return ids.pick_note(self.notes).map(ResolvedTarget::Note);
            }
        }
        None
    }
}

fn wikilink_target_slice(body: &str) -> &str {
    let without_alias = body
        .split_once('|')
        .map_or(body, |(target, _)| target)
        .trim();
    without_alias
        .split_once('#')
        .map_or(without_alias, |(path, _)| path.trim())
}

/// Mutable backlink and pending-link maps populated during link resolution.
struct BacklinkTargets<'a> {
    backlinks: &'a mut FxHashMap<NoteId, Vec<BacklinkEdge>>,
    pending: &'a mut FxHashMap<String, BTreeSet<NoteId>>,
    pending_by_source: &'a mut FxHashMap<NoteId, BTreeSet<String>>,
    resolved_by_key: &'a mut FxHashMap<String, BTreeSet<NoteId>>,
}

struct BulkNoteOutcome {
    id: NoteId,
    resolved: Vec<Option<ResolvedTarget>>,
    backlink_edges: Vec<(NoteId, BacklinkEdge)>,
    pending_keys: Vec<String>,
}

fn resolve_single_link(
    lookup: &LinkLookup<'_>,
    entry: &IndexedNote,
    link: &WikiLink,
) -> Option<ResolvedTarget> {
    if link.target.trim().is_empty() {
        if link.heading.is_some() {
            lookup.resolve_from("", entry.path.as_str())
        } else {
            None
        }
    } else {
        lookup.resolve_from(&link.target, entry.path.as_str())
    }
}

fn resolve_entry_bulk(lookup: &LinkLookup<'_>, entry: &IndexedNote) -> BulkNoteOutcome {
    let mut resolved = Vec::with_capacity(entry.links.len());
    let mut backlink_edges = Vec::new();
    let mut pending_keys = Vec::new();

    for (idx, link) in entry.links.iter().enumerate() {
        let target = resolve_single_link(lookup, entry, link);
        match &target {
            Some(ResolvedTarget::Note(target_id)) => {
                backlink_edges.push((
                    target_id.clone(),
                    BacklinkEdge {
                        source: entry.id.clone(),
                        line: link.line,
                        link_index: u32::try_from(idx).unwrap_or(u32::MAX),
                    },
                ));
            }
            Some(ResolvedTarget::Attachment(_)) => {}
            None => {
                pending_keys.extend(lookup_keys(&link.target, entry.path.as_str()));
            }
        }
        resolved.push(target);
    }

    BulkNoteOutcome {
        id: entry.id.clone(),
        resolved,
        backlink_edges,
        pending_keys,
    }
}

fn resolve_links_for_entry(
    lookup: &LinkLookup<'_>,
    targets: &mut BacklinkTargets<'_>,
    entry: &IndexedNote,
) -> Vec<Option<ResolvedTarget>> {
    let mut resolved = Vec::with_capacity(entry.links.len());
    for (idx, link) in entry.links.iter().enumerate() {
        let target = resolve_single_link(lookup, entry, link);
        let keys = lookup_keys(&link.target, entry.path.as_str());
        match &target {
            Some(ResolvedTarget::Note(target_id)) => {
                let edge = BacklinkEdge {
                    source: entry.id.clone(),
                    line: link.line,
                    link_index: u32::try_from(idx).unwrap_or(u32::MAX),
                };
                // Keep each target's edges sorted on insert. Re-sorting the
                // whole list per source made incremental indexing quadratic
                // for hub notes with thousands of backlinks.
                let edges = targets.backlinks.entry(target_id.clone()).or_default();
                let at = edges.partition_point(|existing| *existing <= edge);
                edges.insert(at, edge);
                for key in &keys {
                    targets
                        .resolved_by_key
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                }
            }
            Some(ResolvedTarget::Attachment(_)) => {
                for key in &keys {
                    targets
                        .resolved_by_key
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                }
            }
            None => {
                for key in &keys {
                    targets
                        .pending
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                    targets
                        .pending_by_source
                        .entry(entry.id.clone())
                        .or_default()
                        .insert(key.clone());
                }
            }
        }
        resolved.push(target);
    }
    resolved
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

#[derive(Debug, Clone)]
enum IdBucket {
    Single(NoteId),
    Multiple(BTreeSet<NoteId>),
}

impl IdBucket {
    fn insert(&mut self, id: NoteId) {
        match self {
            Self::Single(existing) => {
                if *existing != id {
                    let existing = existing.clone();
                    *self = Self::Multiple(BTreeSet::from([existing, id]));
                }
            }
            Self::Multiple(ids) => {
                ids.insert(id);
            }
        }
    }

    fn remove(&mut self, id: &NoteId) -> bool {
        match self {
            Self::Single(existing) => existing == id,
            Self::Multiple(ids) => {
                ids.remove(id);
                if ids.is_empty() {
                    return true;
                }
                if ids.len() == 1
                    && let Some(only) = ids.pop_first()
                {
                    *self = Self::Single(only);
                }
                false
            }
        }
    }

    /// Chooses the shortest path, then the smallest identifier, from this bucket.
    fn pick_note(&self, notes: &BTreeMap<NoteId, IndexedNote>) -> Option<NoteId> {
        match self {
            Self::Single(id) => Some(id.clone()),
            Self::Multiple(ids) => ids
                .iter()
                .min_by_key(|id| {
                    let (len, lower) = notes.get(*id).map_or((0, ""), |note| {
                        (note.path.as_str().len(), &*note.path_lower)
                    });
                    (len, lower, *id)
                })
                .cloned(),
        }
    }
}

struct PathAndTagTables {
    path_to_id: FxHashMap<Arc<str>, NoteId>,
    resolver: LinkPathResolver,
    tag_index: BTreeMap<String, BTreeSet<NoteId>>,
}

struct NameTables {
    paths: FxHashMap<String, IdBucket>,
    stems: FxHashMap<String, IdBucket>,
    titles: FxHashMap<String, IdBucket>,
    aliases: FxHashMap<String, IdBucket>,
}

fn build_path_and_tag_tables(
    entries: &[IndexedNote],
    attachment_count: usize,
) -> Result<PathAndTagTables, IndexError> {
    let mut path_to_id: FxHashMap<Arc<str>, NoteId> = FxHashMap::default();
    path_to_id.reserve(entries.len());
    let mut resolver = LinkPathResolver::default();
    resolver.reserve(entries.len().saturating_add(attachment_count));
    let mut tag_index = BTreeMap::new();

    for entry in entries {
        if let Some(existing) = path_to_id.get(entry.path.as_str()) {
            return Err(IndexError::PathConflict {
                path: entry.path.as_str().to_owned(),
                existing: existing.clone(),
            });
        }
        insert_entry_tags(&mut tag_index, entry);
        path_to_id.insert(entry.id.as_arc(), entry.id.clone());
        resolver.insert_arc(
            entry.id.as_arc(),
            Arc::clone(&entry.path_lower),
            ResolverKind::Markdown,
        );
    }

    Ok(PathAndTagTables {
        path_to_id,
        resolver,
        tag_index,
    })
}

fn build_name_tables(entries: &[IndexedNote]) -> NameTables {
    let mut paths = FxHashMap::default();
    paths.reserve(entries.len());
    let mut stems = FxHashMap::default();
    stems.reserve(entries.len());
    let mut titles = FxHashMap::default();
    titles.reserve(entries.len());
    let mut aliases = FxHashMap::default();

    for entry in entries {
        insert_entry_name_keys(&mut paths, &mut stems, &mut titles, &mut aliases, entry);
    }

    NameTables {
        paths,
        stems,
        titles,
        aliases,
    }
}

fn apply_bulk_outcomes(index: &mut VaultIndex, outcomes: Vec<BulkNoteOutcome>) {
    let mut backlinks: FxHashMap<NoteId, Vec<BacklinkEdge>> = FxHashMap::default();
    backlinks.reserve(index.notes.len());
    let mut pending: FxHashMap<String, BTreeSet<NoteId>> = FxHashMap::default();
    let mut pending_by_source: FxHashMap<NoteId, BTreeSet<String>> = FxHashMap::default();
    let mut mismatched: Vec<(NoteId, Vec<Option<ResolvedTarget>>)> = Vec::new();

    for (entry, outcome) in index.notes.values_mut().zip(outcomes) {
        let BulkNoteOutcome {
            id,
            resolved,
            backlink_edges,
            pending_keys,
        } = outcome;
        if entry.id == id {
            entry.resolved = resolved;
        } else {
            mismatched.push((id.clone(), resolved));
        }
        for (target_id, edge) in backlink_edges {
            backlinks.entry(target_id).or_default().push(edge);
        }
        if !pending_keys.is_empty() {
            let source_pending = pending_by_source.entry(id.clone()).or_default();
            for key in pending_keys {
                if source_pending.insert(key.clone()) {
                    pending.entry(key).or_default().insert(id.clone());
                }
            }
        }
    }

    for (id, resolved) in mismatched {
        if let Some(target_entry) = index.notes.get_mut(&id) {
            target_entry.resolved = resolved;
        }
    }

    for incoming in backlinks.values_mut() {
        incoming.sort_unstable();
    }
    index.backlinks = backlinks;
    index.pending = pending;
    index.pending_by_source = pending_by_source;
}

fn path_name_key(path_lower: &str) -> &str {
    path_lower.strip_suffix(".md").unwrap_or(path_lower).trim()
}

fn stem_name_key(path_lower: &str) -> &str {
    let stem = basename_no_ext(path_lower);
    stem.strip_suffix(".md").unwrap_or(stem).trim()
}

fn insert_entry_name_keys(
    path_index: &mut FxHashMap<String, IdBucket>,
    stem_index: &mut FxHashMap<String, IdBucket>,
    title_index: &mut FxHashMap<String, IdBucket>,
    alias_index: &mut FxHashMap<String, IdBucket>,
    entry: &IndexedNote,
) {
    insert_key_str(path_index, path_name_key(&entry.path_lower), &entry.id);
    insert_key_str(stem_index, stem_name_key(&entry.path_lower), &entry.id);
    insert_key_owned(title_index, normalize_name(&entry.title), &entry.id);
    for alias in &entry.aliases {
        insert_key_owned(alias_index, normalize_name(alias), &entry.id);
    }
}

fn insert_entry_tags(tag_index: &mut BTreeMap<String, BTreeSet<NoteId>>, entry: &IndexedNote) {
    for tag in &entry.tags_lower {
        if let Some(bucket) = tag_index.get_mut(tag) {
            bucket.insert(entry.id.clone());
        } else {
            tag_index.insert(tag.clone(), BTreeSet::from([entry.id.clone()]));
        }
    }
}

/// Inserts `id` into a name index bucket, moving an owned `key` on miss.
fn insert_key_owned(index: &mut FxHashMap<String, IdBucket>, key: String, id: &NoteId) {
    if key.is_empty() {
        return;
    }
    if let Some(bucket) = index.get_mut(&key) {
        bucket.insert(id.clone());
    } else {
        index.insert(key, IdBucket::Single(id.clone()));
    }
}

/// Inserts `id` into a name index bucket, allocating `key` only on miss.
fn insert_key_str(index: &mut FxHashMap<String, IdBucket>, key: &str, id: &NoteId) {
    if key.is_empty() {
        return;
    }
    if let Some(bucket) = index.get_mut(key) {
        bucket.insert(id.clone());
    } else {
        index.insert(key.to_owned(), IdBucket::Single(id.clone()));
    }
}

/// Removes `id` from a name index bucket, pruning empty buckets.
fn remove_bucket_key(index: &mut FxHashMap<String, IdBucket>, key: &str, id: &NoteId) {
    let empty = index.get_mut(key).is_some_and(|bucket| bucket.remove(id));
    if empty {
        index.remove(key);
    }
}

/// Removes `id` from a pending/resolved-by-key bucket, pruning empty buckets.
fn remove_key(index: &mut FxHashMap<String, BTreeSet<NoteId>>, key: &str, id: &NoteId) {
    let empty = index.get_mut(key).is_some_and(|ids| {
        ids.remove(id);
        ids.is_empty()
    });
    if empty {
        index.remove(key);
    }
}

/// Returns every normalized name key a note can be resolved by.
fn match_keys(entry: &IndexedNote) -> BTreeSet<String> {
    let mut keys = vec![
        path_name_key(&entry.path_lower).to_owned(),
        stem_name_key(&entry.path_lower).to_owned(),
        normalize_name(&entry.title),
    ];
    keys.extend(entry.aliases.iter().map(|alias| normalize_name(alias)));
    keys.retain(|key| !key.is_empty());
    keys.into_iter().collect()
}

/// Normalized name keys split by resolution tier.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TierKeys {
    path: String,
    stem: String,
    title: String,
    aliases: BTreeSet<String>,
}

impl TierKeys {
    fn from_entry(entry: &IndexedNote) -> Self {
        Self {
            path: path_name_key(&entry.path_lower).to_owned(),
            stem: stem_name_key(&entry.path_lower).to_owned(),
            title: normalize_name(&entry.title),
            aliases: entry
                .aliases
                .iter()
                .map(|alias| normalize_name(alias))
                .filter(|key| !key.is_empty())
                .collect(),
        }
    }
}

/// Moves one note between two keys in a single tier and records the change.
fn sync_name_key(
    index: &mut FxHashMap<String, IdBucket>,
    id: &NoteId,
    old_key: &str,
    new_key: &str,
    removed: &mut BTreeSet<String>,
    added: &mut BTreeSet<String>,
) {
    if old_key == new_key {
        return;
    }
    if !old_key.is_empty() {
        remove_bucket_key(index, old_key, id);
        removed.insert(old_key.to_owned());
    }
    if !new_key.is_empty() {
        insert_key_str(index, new_key, id);
        added.insert(new_key.to_owned());
    }
}

/// Diffs the alias tier so `title <-> aliases` swaps are detected.
fn sync_alias_keys(
    index: &mut FxHashMap<String, IdBucket>,
    id: &NoteId,
    old_keys: &BTreeSet<String>,
    new_keys: &BTreeSet<String>,
    removed: &mut BTreeSet<String>,
    added: &mut BTreeSet<String>,
) {
    for key in old_keys.difference(new_keys) {
        remove_bucket_key(index, key, id);
        removed.insert(key.clone());
    }
    for key in new_keys.difference(old_keys) {
        insert_key_str(index, key, id);
        added.insert(key.clone());
    }
}

/// Extensions Obsidian tries when a wikilink omits one, in resolution order.
const LINK_RESOLUTION_EXTENSIONS: &[&str] = &[
    "md", "canvas", "base", "pdf", "bmp", "png", "jpg", "jpeg", "gif", "svg", "webp", "avif",
    "mp3", "wav", "m4a", "3gp", "flac", "ogg", "oga", "opus", "mp4", "webm", "ogv", "mov", "mkv",
];

#[derive(Debug, Clone)]
struct ResolverEntry {
    path: Arc<str>,
    path_lower: Arc<str>,
    folder_len: usize,
    is_markdown: bool,
}

impl ResolverEntry {
    fn folder_lower(&self) -> &str {
        self.path_lower.get(..self.folder_len).unwrap_or("")
    }
}

#[derive(Debug, Clone)]
enum ResolverBucket {
    Single(ResolverEntry),
    Multiple(Vec<ResolverEntry>),
}

impl ResolverBucket {
    fn push(&mut self, entry: ResolverEntry) {
        match self {
            Self::Single(existing) => {
                let first = existing.clone();
                *self = Self::Multiple(vec![first, entry]);
            }
            Self::Multiple(entries) => {
                entries.push(entry);
            }
        }
    }

    fn remove(&mut self, path: &str) -> bool {
        match self {
            Self::Single(existing) => existing.path.as_ref() == path,
            Self::Multiple(entries) => {
                entries.retain(|candidate| candidate.path.as_ref() != path);
                if entries.is_empty() {
                    return true;
                }
                if entries.len() == 1
                    && let Some(only) = entries.pop()
                {
                    *self = Self::Single(only);
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolverKind {
    Markdown,
    Attachment,
}

/// Path indexes implementing Obsidian's `getFirstLinkpathDest` rules.
#[derive(Debug, Default)]
struct LinkPathResolver {
    /// Original-case vault-relative paths.
    files: FxHashSet<Arc<str>>,
    /// Lowercased path -> original path.
    by_lower: FxHashMap<Arc<str>, Arc<str>>,
    /// Lowercased basename without extension -> pre-lowercased resolver entries.
    by_basename: FxHashMap<String, ResolverBucket>,
}

impl LinkPathResolver {
    fn reserve(&mut self, additional: usize) {
        self.files.reserve(additional);
        self.by_lower.reserve(additional);
        self.by_basename.reserve(additional);
    }

    fn insert_arc(&mut self, path: Arc<str>, path_lower: Arc<str>, kind: ResolverKind) {
        if path.is_empty() || !self.files.insert(Arc::clone(&path)) {
            return;
        }
        let folder_len = path_lower.rfind('/').unwrap_or(0);
        let basename_key = basename_no_ext(&path_lower).to_owned();
        self.by_lower
            .insert(Arc::clone(&path_lower), Arc::clone(&path));
        let entry = ResolverEntry {
            path,
            path_lower,
            folder_len,
            is_markdown: matches!(kind, ResolverKind::Markdown),
        };
        if let Some(bucket) = self.by_basename.get_mut(&basename_key) {
            bucket.push(entry);
        } else {
            self.by_basename
                .insert(basename_key, ResolverBucket::Single(entry));
        }
    }

    fn insert(&mut self, path: &str) {
        let normalized = normalize_path(path);
        if normalized.is_empty() || self.files.contains(normalized.as_str()) {
            return;
        }
        let kind = if is_markdown_path(&normalized) {
            ResolverKind::Markdown
        } else {
            ResolverKind::Attachment
        };
        let lower = (!is_ascii_lowercase(&normalized)).then(|| normalized.to_lowercase());
        let path_arc: Arc<str> = Arc::from(normalized);
        let path_lower_arc = lower.map_or_else(|| Arc::clone(&path_arc), Arc::from);
        self.insert_arc(path_arc, path_lower_arc, kind);
    }

    fn remove(&mut self, path: &str) {
        let path = normalize_path_cow(path);
        if !self.files.remove(path.as_ref()) {
            return;
        }
        self.by_lower
            .remove(to_lowercase_cow(path.as_ref()).as_ref());
        let key = to_lowercase_cow(basename_no_ext(path.as_ref()));
        let empty = self
            .by_basename
            .get_mut(key.as_ref())
            .is_some_and(|bucket| bucket.remove(path.as_ref()));
        if empty {
            self.by_basename.remove(key.as_ref());
        }
    }

    fn exact(&self, path: &str) -> Option<&str> {
        let normalized = normalize_path_cow(path);
        let lowered = to_lowercase_cow(normalized.as_ref());
        self.by_lower.get(lowered.as_ref()).map(AsRef::as_ref)
    }

    fn with_extensions(&self, stem: &str) -> Option<&str> {
        let stem = normalize_path_cow(stem);
        if has_known_extension(stem.as_ref())
            && let Some(found) = self.exact(stem.as_ref())
        {
            return Some(found);
        }
        let stem_lower = to_lowercase_cow(stem.as_ref());
        let mut candidate = String::with_capacity(stem_lower.len().saturating_add(8));
        candidate.push_str(stem_lower.as_ref());
        candidate.push('.');
        let prefix_len = candidate.len();
        for extension in LINK_RESOLUTION_EXTENSIONS {
            candidate.truncate(prefix_len);
            candidate.push_str(extension);
            if let Some(found) = self.by_lower.get(candidate.as_str()) {
                return Some(found.as_ref());
            }
        }
        None
    }

    /// Resolves a link path written in `source_path`, without any subpath.
    fn resolve(&self, target: &str, source_path: &str) -> Option<&str> {
        let trimmed = target.trim();
        let raw: Cow<'_, str> = if trimmed.contains('\\') {
            Cow::Owned(trimmed.replace('\\', "/"))
        } else {
            Cow::Borrowed(trimmed)
        };
        if raw.is_empty() {
            return self.exact(source_path);
        }
        if let Some(absolute) = raw.strip_prefix('/') {
            return self.with_extensions(absolute);
        }
        if raw.starts_with("./") || raw.starts_with("../") || raw == "." || raw == ".." {
            let joined = join_relative(folder_of(source_path), &raw)?;
            return self.with_extensions(&joined);
        }
        let target = normalize_path_cow(&raw);
        if target.contains('/') {
            if let Some(found) = self.with_extensions(&target) {
                return Some(found);
            }
            let joined = join_relative(folder_of(source_path), &target)?;
            return self.with_extensions(&joined);
        }
        // `Chapter 1.1` may be a whole name, or a name with an extension.
        match target.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => {
                let file = || self.by_name(stem, Some(extension), source_path);
                let name = || self.by_name(&target, None, source_path);
                if has_known_extension(extension) {
                    file().or_else(name)
                } else {
                    name().or_else(file)
                }
            }
            _ => self.by_name(&target, None, source_path),
        }
    }

    /// Finds the best file called `name`, restricted to one extension when the
    /// link gives it.
    fn by_name(&self, name: &str, extension: Option<&str>, source_path: &str) -> Option<&str> {
        let bucket = self.by_basename.get(to_lowercase_cow(name).as_ref())?;
        let extension = extension.map(to_lowercase_cow);
        let candidates = match bucket {
            ResolverBucket::Single(only) => {
                return match extension.as_deref() {
                    Some(extension) if !matches_dot_extension(&only.path_lower, extension) => None,
                    _ => Some(&*only.path),
                };
            }
            ResolverBucket::Multiple(candidates) => candidates,
        };

        let source_norm = normalize_path_cow(source_path);
        let source_folder = to_lowercase_cow(folder_of(source_norm.as_ref()));
        candidates
            .iter()
            .filter(|entry| {
                extension
                    .as_deref()
                    .is_none_or(|extension| matches_dot_extension(&entry.path_lower, extension))
            })
            .min_by_key(|entry| {
                let markdown = u8::from(!(extension.is_none() && entry.is_markdown));
                let entry_folder = entry.folder_lower();
                let root = u8::from(!entry_folder.is_empty());
                let same_folder = u8::from(entry_folder != source_folder.as_ref());
                (
                    markdown,
                    root,
                    same_folder,
                    entry.path.len(),
                    &*entry.path_lower,
                )
            })
            .map(|entry| &*entry.path)
    }
}

fn is_ascii_lowercase(text: &str) -> bool {
    text.is_ascii() && text.bytes().all(|byte| !byte.is_ascii_uppercase())
}

fn to_lowercase_cow(text: &str) -> Cow<'_, str> {
    if is_ascii_lowercase(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.to_lowercase())
    }
}

fn normalize_path_cow(path: &str) -> Cow<'_, str> {
    if !path.contains('\\') && !path.starts_with('/') && !path.ends_with('/') {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(normalize_path(path))
    }
}

fn matches_dot_extension(path_lower: &str, ext_lower: &str) -> bool {
    path_lower
        .strip_suffix(ext_lower)
        .is_some_and(|stem| stem.ends_with('.'))
}

/// Returns whether a path or extension is one Obsidian recognizes.
fn has_known_extension(path_or_extension: &str) -> bool {
    let extension = path_or_extension
        .rsplit_once('.')
        .map_or(path_or_extension, |(_, extension)| extension);
    LINK_RESOLUTION_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Returns whether a path ends in `.md`, ignoring case.
fn is_markdown_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Normalizes a vault path for resolution: `/` separators, no outer slashes.
fn normalize_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

/// Returns whether `path` is a relative, traversal-free vault path.
fn is_safe_vault_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..")
}

/// Returns the file name without folder or extension.
fn basename_no_ext(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Returns the folder part of a vault path (`""` at the root).
fn folder_of(path: &str) -> &str {
    path.rfind('/')
        .map_or("", |index| path.get(..index).unwrap_or(""))
}

/// Removes the final extension from a path, if it has one.
fn strip_final_extension(path: &str) -> Option<&str> {
    match path.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.contains('/') => Some(stem),
        _ => None,
    }
}

/// Joins `relative` onto `folder`, resolving `.` and `..`; `None` outside the vault.
fn join_relative(folder: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for segment in relative.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Returns the lookup keys that can make a link resolve to `path`.
fn path_lookup_keys(path: &str) -> BTreeSet<String> {
    let normalized = normalize_path(path).to_lowercase();
    let mut keys = BTreeSet::new();
    if normalized.is_empty() {
        return keys;
    }
    keys.insert(normalized.clone());
    if let Some(without_extension) = strip_final_extension(&normalized) {
        keys.insert(without_extension.to_owned());
    }
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    keys.insert(name.to_owned());
    keys.insert(basename_no_ext(name).to_owned());
    keys
}

/// Returns every key a pending link can later match against an added file.
fn lookup_keys(target: &str, source_path: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let key = normalize_name(target);
    if !key.is_empty() {
        keys.insert(key);
    }
    let raw = target.trim().replace('\\', "/");
    let normalized = normalize_path(&raw);
    if !normalized.is_empty() {
        keys.extend(path_lookup_keys(&normalized));
    }
    if (raw.starts_with("./") || raw.starts_with("../") || raw == "." || raw == "..")
        && let Some(joined) = join_relative(folder_of(source_path), &raw)
    {
        keys.extend(path_lookup_keys(&joined));
    }
    keys
}

/// Normalizes a raw wikilink target or name key.
///
/// Lowercasing follows Unicode simple case mapping, not full case folding:
/// Greek final sigma (`ς`) and `σ` stay distinct, as do `ß` and `ss`. Targets
/// that differ only by such a mapping are treated as different notes.
fn normalize_name_cow(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim().trim_start_matches("./").trim_start_matches('/');
    let trimmed = trimmed.strip_suffix(".md").unwrap_or(trimmed).trim();
    if !trimmed.contains('\\')
        && !trimmed.starts_with('/')
        && trimmed.is_ascii()
        && trimmed.bytes().all(|byte| !byte.is_ascii_uppercase())
    {
        return Cow::Borrowed(trimmed);
    }
    Cow::Owned(normalize_name(raw))
}

fn normalize_name(raw: &str) -> String {
    let normalized = raw.trim().trim_start_matches("./").replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    let lowered = normalized.to_lowercase();
    let without_extension = lowered.strip_suffix(".md").unwrap_or(&lowered);
    without_extension.trim().to_owned()
}

/// Normalizes a tag for case-insensitive lookup.
///
/// Like [`normalize_name`], this uses Unicode lowercasing rather than full
/// case folding.
fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').to_lowercase()
}

/// Builds a backlink record for one resolved link.
fn make_backlink(entry: &IndexedNote, link: &WikiLink, snippet: String) -> Backlink {
    Backlink {
        source: entry.id.clone(),
        source_path: entry.path.clone(),
        line: link.line,
        snippet,
        heading: link.heading.clone(),
        block_id: link.block_id().map(str::to_owned),
        embed: link.embed,
        link_text: link.target.clone(),
    }
}

/// Scores a note for a full-text search, including the tag-filter bonus.
fn score_note(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
    tag_bonus: usize,
) -> Option<SearchHit> {
    let tag_bonus = u32::try_from(tag_bonus).map_or(u32::MAX, |count| count.saturating_mul(300));

    let mut best_score = 0;
    let mut matched_field = MatchField::Content;
    let mut content = ContentMatch {
        line: None,
        snippet: None,
    };

    if let Some(score) = title_score(note, needle, sensitivity) {
        best_score = score;
        matched_field = MatchField::Title;
    }
    if let Some(score) = alias_score(note, needle, sensitivity)
        && score > best_score
    {
        best_score = score;
        matched_field = MatchField::Alias;
    }
    let note_path_score = path_score(note, needle, sensitivity);
    if note_path_score > best_score {
        best_score = note_path_score;
        matched_field = MatchField::Path;
    }
    if let Some(found) = content_match(note, needle, sensitivity) {
        if best_score == 0 {
            best_score = 100;
            matched_field = MatchField::Content;
        }
        content = found;
    }

    if best_score == 0 {
        return None;
    }

    Some(SearchHit {
        note: note.id.clone(),
        title: note.title.clone(),
        score: best_score.saturating_add(tag_bonus),
        matched_field,
        line: content.line,
        snippet: content.snippet,
    })
}

/// Returns the score for a title match.
fn title_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> Option<u32> {
    let title = match sensitivity {
        CaseSensitivity::Sensitive => note.title.as_str(),
        CaseSensitivity::Insensitive => note.title_lower.as_str(),
    };
    if title == needle {
        Some(1000)
    } else if title.starts_with(needle) {
        Some(900)
    } else if title.contains(needle) {
        Some(800)
    } else {
        None
    }
}

/// Returns the score for an alias match.
fn alias_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> Option<u32> {
    note.aliases
        .iter()
        .zip(note.aliases_lower.iter())
        .filter_map(|(alias, alias_lower)| {
            let value = match sensitivity {
                CaseSensitivity::Sensitive => alias.as_str(),
                CaseSensitivity::Insensitive => alias_lower.as_str(),
            };
            if value == needle {
                Some(700)
            } else if value.contains(needle) {
                Some(600)
            } else {
                None
            }
        })
        .max()
}

/// Returns the score for a path match.
fn path_score(note: &IndexedNote, needle: &str, sensitivity: CaseSensitivity) -> u32 {
    let matched = match sensitivity {
        CaseSensitivity::Sensitive => note.path.as_str().contains(needle),
        CaseSensitivity::Insensitive => note.path_lower.contains(needle),
    };
    if matched { 500 } else { 0 }
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let needle_bytes = needle.as_bytes();
    if needle_bytes.is_empty() {
        return Some(0);
    }
    haystack
        .as_bytes()
        .windows(needle_bytes.len())
        .position(|window| window.eq_ignore_ascii_case(needle_bytes))
}

/// Finds the first content line matching `needle`.
fn content_match(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<ContentMatch> {
    let content = note.content.as_ref()?;
    let text = content.as_str();
    let line_offset = match sensitivity {
        CaseSensitivity::Sensitive => {
            let byte_index = text.find(needle)?;
            text.get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
        CaseSensitivity::Insensitive if text.is_ascii() && needle.is_ascii() => {
            let byte_index = find_ascii_case_insensitive(text, needle)?;
            text.get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
        CaseSensitivity::Insensitive => {
            let lowered = text.to_lowercase();
            let byte_index = lowered.find(needle)?;
            lowered
                .get(..byte_index)
                .map_or(0, |prefix| prefix.matches('\n').count())
        }
    };
    let line = u32::try_from(line_offset).map_or(u32::MAX, |offset| offset.saturating_add(1));
    Some(ContentMatch {
        line: Some(line),
        snippet: content.snippet(line, BACKLINK_SNIPPET_CHARS),
    })
}

/// Scores a note for the quick switcher.
fn quick_switch_score(note: &IndexedNote, needle: &str) -> Option<u32> {
    if needle.is_empty() {
        return Some(0);
    }
    if note.title_lower == needle {
        return Some(1000);
    }
    if note.title_lower.starts_with(needle) {
        return Some(900);
    }
    if note.title_lower.contains(needle) {
        return Some(800);
    }
    if note
        .aliases_lower
        .iter()
        .any(|alias| alias.contains(needle))
    {
        return Some(700);
    }
    if note.path_lower.contains(needle) {
        return Some(600);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{CaseSensitivity, MatchField, ResolvedTarget, SearchQuery, VaultIndex};
    use crate::error::IndexError;
    use crate::markdown::Document;
    use crate::note::{Note, NoteContent, NoteId, NotePath};

    fn parse(path: &str, source: &str) -> (Note, Document) {
        let path = NotePath::parse(path).expect("test path should parse");
        let note = Note::new(path.clone(), NoteContent::new(source));
        let document = Document::parse(source, path.title());
        (note, document)
    }

    fn insert(index: &mut VaultIndex, path: &str, source: &str) -> NoteId {
        let (note, document) = parse(path, source);
        index
            .upsert_note(&note, &document)
            .expect("note should index");
        note.id().clone()
    }

    fn resolve_target(index: &VaultIndex, target: &str, source: &str) -> Option<ResolvedTarget> {
        let source = NotePath::parse(source).expect("source path should parse");
        index.resolve_link_from(target, &source)
    }

    fn resolve_path(index: &VaultIndex, target: &str, source: &str) -> Option<String> {
        resolve_target(index, target, source).map(|target| target.path().to_owned())
    }

    #[test]
    fn links_and_backlinks_are_indexed() {
        let mut index = VaultIndex::new();
        let alpha = insert(
            &mut index,
            "alpha.md",
            "See [[beta]] and [[beta#Intro|B]].\n",
        );
        let beta = insert(&mut index, "beta.md", "# Intro\nBody\n");

        let backlinks = index.backlinks(&beta).expect("beta should exist");
        assert_eq!(backlinks.len(), 2);
        let first = backlinks.first().expect("first backlink");
        assert_eq!(first.source, alpha);
        assert_eq!(first.line, 1);
        assert!(first.snippet.contains("[[beta]]"));

        let outgoing = index.outgoing_links(&alpha).expect("alpha should exist");
        assert_eq!(outgoing.len(), 2);
        assert_eq!(outgoing.first().and_then(|entry| entry.1), Some(&beta));
        assert_eq!(
            outgoing.get(1).and_then(|entry| entry.0.heading.as_deref()),
            Some("Intro")
        );
    }

    #[test]
    fn removing_and_readding_a_target_restores_backlinks() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[beta]]\n");
        let beta = insert(&mut index, "beta.md", "body\n");
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

        index.remove_note(&beta).expect("beta should remove");
        let outgoing = index.outgoing_links(&alpha).expect("alpha");
        assert_eq!(outgoing.first().and_then(|entry| entry.1), None);

        insert(&mut index, "beta.md", "body\n");
        let backlinks = index.backlinks(&beta).expect("beta restored");
        assert_eq!(backlinks.len(), 1);
        assert_eq!(
            backlinks.first().map(|backlink| &backlink.source),
            Some(&alpha)
        );
    }

    #[test]
    fn upserting_a_source_updates_its_backlinks() {
        let mut index = VaultIndex::new();
        let beta = insert(&mut index, "beta.md", "body\n");
        let alpha = insert(&mut index, "alpha.md", "no links\n");
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);

        let (note, document) = parse("alpha.md", "now links [[beta]]\n");
        index.upsert_note(&note, &document).expect("alpha upsert");
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

        let (note, document) = parse("alpha.md", "removed\n");
        index.upsert_note(&note, &document).expect("alpha upsert");
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);
        assert_eq!(
            index
                .outgoing_links(&alpha)
                .expect("alpha")
                .first()
                .and_then(|entry| entry.1),
            None
        );
    }

    #[test]
    fn rename_moves_content_and_reresolves_links_by_new_title() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[beta]]\n");
        let beta = insert(&mut index, "beta.md", "# Beta\nbody\n");

        let target = NotePath::parse("renamed/gamma.md").expect("path");
        let renamed = index
            .rename_note(&beta, &target)
            .expect("rename should succeed");

        assert!(!index.contains(&beta));
        assert!(index.contains(&renamed));
        assert_eq!(
            index.note(&renamed).map(|note| note.path().as_str()),
            Some("renamed/gamma.md")
        );
        assert_eq!(
            index
                .outgoing_links(&alpha)
                .expect("alpha")
                .first()
                .and_then(|entry| entry.1),
            Some(&renamed)
        );
        assert_eq!(index.backlinks(&renamed).expect("renamed").len(), 1);
    }

    #[test]
    fn titles_aliases_and_stems_resolve_links() {
        let mut index = VaultIndex::new();
        let beta = insert(
            &mut index,
            "notes/beta.md",
            "---\ntitle: Secret Project\naliases: [Alias One]\n---\nbody\n",
        );

        assert_eq!(index.resolve_link("notes/beta"), Some(beta.clone()));
        assert_eq!(index.resolve_link("beta.md"), Some(beta.clone()));
        assert_eq!(index.resolve_link("Secret Project"), Some(beta.clone()));
        assert_eq!(index.resolve_link("alias one"), Some(beta));
        assert_eq!(index.resolve_link("missing"), None);
    }

    #[test]
    fn search_matches_titles_content_and_tags() {
        let mut index = VaultIndex::new();
        insert(&mut index, "alpha.md", "# Alpha Title\nRust content here\n");
        insert(
            &mut index,
            "beta.md",
            "---\ntags: [rust]\n---\nother text\n",
        );
        insert(&mut index, "gamma.md", "# Gamma\nnothing relevant\n");

        let by_title = index.search(&SearchQuery::new("alpha"));
        assert_eq!(by_title.len(), 1);
        assert_eq!(
            by_title.first().map(|hit| hit.matched_field),
            Some(MatchField::Title)
        );

        let by_content = index.search(&SearchQuery::new("relevant"));
        assert_eq!(by_content.len(), 1);
        let content_hit = by_content.first().expect("content hit");
        assert_eq!(content_hit.matched_field, MatchField::Content);
        assert_eq!(content_hit.line, Some(2));
        assert!(
            content_hit
                .snippet
                .as_deref()
                .is_some_and(|snippet| snippet.contains("relevant"))
        );

        let by_tag = index.search(&SearchQuery::new("").with_tag("rust"));
        assert_eq!(by_tag.len(), 1);
        assert_eq!(
            by_tag.first().map(|hit| hit.matched_field),
            Some(MatchField::Tag)
        );

        let limited = index.search(&SearchQuery::new("").with_limit(2));
        assert_eq!(limited.len(), 2);

        let tag_and_text = index.search(&SearchQuery::new("missing").with_tag("rust"));
        assert_eq!(tag_and_text.len(), 0);
    }

    #[test]
    fn search_honors_case_sensitivity() {
        let mut index = VaultIndex::new();
        insert(&mut index, "alpha.md", "# Exact Case\nBody\n");

        let insensitive = index.search(&SearchQuery::new("exact case"));
        assert_eq!(insensitive.len(), 1);

        let sensitive = index.search(
            &SearchQuery::new("exact case").with_case_sensitivity(CaseSensitivity::Sensitive),
        );
        assert_eq!(sensitive.len(), 0);
    }

    #[test]
    fn quick_switch_matches_titles_and_aliases_only() {
        let mut index = VaultIndex::new();
        let alpha = insert(
            &mut index,
            "alpha.md",
            "---\naliases: [First Note]\n---\nbody keyword\n",
        );
        insert(&mut index, "beta.md", "keyword in body\n");

        assert_eq!(index.quick_switch("alpha", 10), vec![alpha.clone()]);
        assert_eq!(index.quick_switch("first", 10), vec![alpha]);
        assert_eq!(index.quick_switch("keyword", 10).len(), 0);
    }

    #[test]
    fn unknown_removals_report_typed_errors() {
        let mut index = VaultIndex::new();
        let id = NoteId::new("missing.md").expect("id");
        assert!(matches!(
            index.remove_note(&id),
            Err(IndexError::NoteNotFound(_))
        ));
    }

    #[test]
    fn tag_index_tracks_notes_by_case_insensitive_tag() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "#Rust #rust\n");
        let beta = insert(&mut index, "beta.md", "---\ntags: [RUST]\n---\n");

        let tagged = index.notes_with_tag("#rust");
        assert_eq!(tagged.len(), 2);
        assert!(tagged.contains(&alpha));
        assert!(tagged.contains(&beta));
        assert_eq!(index.tags().collect::<Vec<_>>(), vec![("rust", 2)]);
    }

    #[test]
    fn changing_a_title_invalidates_incoming_title_links() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[Old Title]]\n");
        let beta = insert(&mut index, "beta.md", "---\ntitle: Old Title\n---\nbody\n");
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);

        let (note, document) = parse("beta.md", "---\ntitle: New Title\n---\nbody\n");
        index.upsert_note(&note, &document).expect("beta upsert");

        assert_eq!(
            index
                .outgoing_links(&alpha)
                .expect("alpha")
                .first()
                .and_then(|entry| entry.1),
            None
        );
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 0);
    }

    #[test]
    fn malformed_links_do_not_create_self_backlinks() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[unclosed\n");
        assert_eq!(index.backlinks(&alpha).expect("alpha").len(), 0);
        assert_eq!(
            index
                .outgoing_links(&alpha)
                .expect("alpha")
                .first()
                .and_then(|entry| entry.1),
            None
        );
    }

    #[test]
    fn self_links_count_as_backlinks() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "Jump to [[#Details]]\n## Details\n");
        let backlinks = index.backlinks(&alpha).expect("alpha");
        assert_eq!(backlinks.len(), 1);
        assert_eq!(
            backlinks.first().map(|backlink| &backlink.source),
            Some(&alpha)
        );
        assert_eq!(
            backlinks
                .first()
                .and_then(|backlink| backlink.heading.as_deref()),
            Some("Details")
        );
    }

    #[test]
    fn inserting_a_higher_priority_note_reranks_existing_links() {
        let mut index = VaultIndex::new();
        let stem_only = insert(&mut index, "notes/beta.md", "body\n");
        let source = insert(&mut index, "source.md", "See [[beta]].\n");
        assert_eq!(index.resolve_link("beta"), Some(stem_only.clone()));

        let path_note = insert(&mut index, "beta.md", "body\n");
        assert_eq!(index.resolve_link("beta"), Some(path_note.clone()));
        assert_eq!(
            index
                .outgoing_links(&source)
                .expect("source")
                .first()
                .and_then(|entry| entry.1),
            Some(&path_note)
        );
        assert_eq!(index.backlinks(&path_note).expect("path note").len(), 1);
        assert_eq!(index.backlinks(&stem_only).expect("stem note").len(), 0);
    }

    #[test]
    fn same_tier_ties_rerank_to_the_smallest_note_id() {
        let mut index = VaultIndex::new();
        let late = insert(&mut index, "notes/z/beta.md", "body\n");
        let source = insert(&mut index, "source.md", "See [[beta]].\n");
        assert_eq!(index.resolve_link("beta"), Some(late.clone()));

        let early = insert(&mut index, "notes/a/beta.md", "body\n");
        assert_eq!(index.resolve_link("beta"), Some(early.clone()));
        assert_eq!(
            index
                .outgoing_links(&source)
                .expect("source")
                .first()
                .and_then(|entry| entry.1),
            Some(&early)
        );
        assert_eq!(index.backlinks(&late).expect("late").len(), 0);
    }

    #[test]
    fn body_only_updates_do_not_reindex_incoming_sources() {
        let mut index = VaultIndex::new();
        let beta = insert(&mut index, "beta.md", "# Beta\nold body\n");
        let source = insert(&mut index, "source.md", "See [[beta]].\n");
        index.reindex_calls = 0;

        let (note, document) = parse("beta.md", "# Beta\nnew body with more text\n");
        index.upsert_note(&note, &document).expect("beta upsert");

        assert_eq!(index.reindex_calls, 0, "body edits must not re-index");
        assert_eq!(
            index
                .outgoing_links(&source)
                .expect("source")
                .first()
                .and_then(|entry| entry.1),
            Some(&beta)
        );
        assert_eq!(index.backlinks(&beta).expect("beta").len(), 1);
    }

    #[test]
    fn title_alias_swaps_rerank_against_competing_titles() {
        let mut index = VaultIndex::new();
        let alpha = insert(
            &mut index,
            "a.md",
            "---\ntitle: Beta\naliases: [Foo]\n---\nbody\n",
        );
        let beta = insert(&mut index, "b.md", "---\ntitle: Beta\n---\nbody\n");
        let source = insert(&mut index, "source.md", "See [[beta]].\n");
        assert_eq!(index.resolve_link("beta"), Some(alpha));

        let (note, document) = parse("a.md", "---\ntitle: Foo\naliases: [Beta]\n---\nbody\n");
        index.upsert_note(&note, &document).expect("alpha upsert");

        assert_eq!(index.resolve_link("beta"), Some(beta.clone()));
        assert_eq!(
            index
                .outgoing_links(&source)
                .expect("source")
                .first()
                .and_then(|entry| entry.1),
            Some(&beta)
        );
    }

    #[test]
    fn generation_tracks_every_index_mutation() {
        let mut index = VaultIndex::new();
        assert_eq!(index.generation(), 0);
        let alpha = insert(&mut index, "alpha.md", "body\n");
        assert_eq!(index.generation(), 1);
        insert(&mut index, "alpha.md", "changed\n");
        assert_eq!(index.generation(), 2);

        let beta = insert(&mut index, "beta.md", "other\n");
        assert_eq!(index.generation(), 3);

        // Failed operations must not bump the generation.
        let missing_id = NoteId::new("missing.md").unwrap();
        assert!(matches!(
            index.remove_note(&missing_id),
            Err(IndexError::NoteNotFound(_))
        ));
        assert_eq!(index.generation(), 3);

        let target = NotePath::parse("gamma.md").unwrap();
        let beta_path = NotePath::parse("beta.md").unwrap();
        assert!(matches!(
            index.rename_note(&missing_id, &target),
            Err(IndexError::NoteNotFound(_))
        ));
        assert_eq!(index.generation(), 3);

        assert!(matches!(
            index.rename_note(&alpha, &beta_path),
            Err(IndexError::PathConflict { .. })
        ));
        assert_eq!(index.generation(), 3);

        let renamed = index.rename_note(&alpha, &target).expect("rename");
        assert_eq!(index.generation(), 4);

        index.remove_note(&renamed).expect("remove renamed");
        assert_eq!(index.generation(), 5);
        index.remove_note(&beta).expect("remove beta");
        assert_eq!(index.generation(), 6);
    }

    #[test]
    fn pending_entries_are_pruned_by_source() {
        let mut index = VaultIndex::new();
        let source = insert(
            &mut index,
            "source.md",
            "See [[missing]] and [[also-missing]].\n",
        );
        assert_eq!(index.pending.len(), 2);
        assert_eq!(
            index
                .pending_by_source
                .get(&source)
                .map(std::collections::BTreeSet::len),
            Some(2)
        );

        index.remove_note(&source).expect("source should remove");
        assert!(index.pending.is_empty(), "no stale pending keys");
        assert!(
            index.pending_by_source.is_empty(),
            "no stale per-source keys"
        );
    }

    #[test]
    fn link_resolution_matches_obsidian_path_rules() {
        let mut index = VaultIndex::new();
        for path in [
            "Note.md",
            "Projects/Note.md",
            "Projects/Plan.md",
            "Deep/Nested/Plan.md",
            "Aa/Dup.md",
            "Bb/Dup.md",
            "Zz/Dup.md",
            "Zed.md",
            "Long/Way/Down/Zed.md",
            "Long/Deep.md",
            "Long/Way/Deep.md",
            "Mid/X.md",
            "Long/Way/Down/X.md",
            "Other/Z.md",
            "Long/Way/Z.md",
            "Aaaa/Bbbb/W.md",
            "Long/Way/W.md",
            "P.md",
        ] {
            insert(&mut index, path, "body\n");
        }
        assert!(index.insert_attachment("Long/Way/Down/P.png"));

        let deep = "Long/Way/Down/C.md";
        assert_eq!(
            resolve_path(&index, "Note", "Other.md"),
            Some("Note.md".into())
        );
        assert_eq!(
            resolve_path(&index, "Plan", "Other.md"),
            Some("Projects/Plan.md".into()),
            "the shorter path elsewhere wins"
        );
        assert_eq!(
            resolve_path(&index, "Plan", "Deep/Nested/C.md"),
            Some("Deep/Nested/Plan.md".into()),
            "the source folder wins"
        );
        assert_eq!(
            resolve_path(&index, "Dup", "Bb/C.md"),
            Some("Bb/Dup.md".into()),
            "the source folder breaks an ambiguous name"
        );
        assert_eq!(
            resolve_path(&index, "Dup", "Root.md"),
            Some("Aa/Dup.md".into()),
            "path order breaks a remaining tie"
        );
        assert_eq!(
            resolve_path(&index, "Zed", deep),
            Some("Zed.md".into()),
            "the vault root wins"
        );
        assert_eq!(
            resolve_path(&index, "Deep", deep),
            Some("Long/Deep.md".into()),
            "the shortest path wins"
        );
        assert_eq!(
            resolve_path(&index, "X", deep),
            Some("Long/Way/Down/X.md".into()),
            "the source folder beats a shorter path"
        );
        assert_eq!(resolve_path(&index, "Z", deep), Some("Other/Z.md".into()));
        assert_eq!(
            resolve_path(&index, "W", deep),
            Some("Long/Way/W.md".into())
        );
        assert_eq!(
            resolve_path(&index, "P", deep),
            Some("P.md".into()),
            "Markdown wins when no extension is written"
        );
        assert_eq!(
            resolve_path(&index, "P.png", deep),
            Some("Long/Way/Down/P.png".into())
        );
        assert_eq!(
            resolve_path(&index, "P.PNG", deep),
            Some("Long/Way/Down/P.png".into()),
            "resolution ignores case"
        );
        assert_eq!(resolve_path(&index, "Missing", deep), None);
    }

    #[test]
    fn relative_and_absolute_links_follow_obsidian_rules() {
        let mut index = VaultIndex::new();
        for path in [
            "Note.md",
            "Projects/Note.md",
            "Projects/Plan.md",
            "Deep/Other.md",
            "Deep/Nested/Plan.md",
        ] {
            insert(&mut index, path, "body\n");
        }

        assert_eq!(
            resolve_path(&index, "./Note.md", "Projects/Plan.md"),
            Some("Projects/Note.md".into())
        );
        assert_eq!(
            resolve_path(&index, "/Note.md", "Projects/Plan.md"),
            Some("Note.md".into())
        );
        assert_eq!(
            resolve_path(&index, "../Note", "Projects/Plan.md"),
            Some("Note.md".into())
        );
        assert_eq!(
            resolve_path(&index, "../Note", "Other.md"),
            None,
            "relative links cannot leave the vault"
        );
        assert_eq!(
            resolve_path(&index, "/Plan", "Projects/Plan.md"),
            None,
            "an absolute link never falls back to a basename lookup"
        );
        assert_eq!(
            resolve_path(&index, "./Plan.md", "Projects/Plan.md"),
            Some("Projects/Plan.md".into())
        );
        assert_eq!(
            resolve_path(&index, "Nested/Plan", "Deep/Other.md"),
            Some("Deep/Nested/Plan.md".into())
        );
        assert_eq!(
            resolve_path(&index, "projects/note", "x.md"),
            Some("Projects/Note.md".into())
        );
    }

    #[test]
    fn attachments_resolve_and_rerank_with_note_links() {
        let mut index = VaultIndex::new();
        let home = insert(
            &mut index,
            "Home.md",
            "![[pic.png]] and [[Board]] and [[missing.png]] and [[pic]]\n",
        );
        assert_eq!(
            index.unresolved_links(&home).expect("home").len(),
            4,
            "everything is unresolved before attachments are known"
        );
        assert_eq!(index.resolve_link("pic.png"), None);

        assert!(index.insert_attachment("Assets/pic.png"));
        assert!(index.insert_attachment("Board.canvas"));
        assert_eq!(index.attachments().count(), 2);
        assert!(index.contains_attachment("Assets/pic.png"));

        let targets = index.outgoing_targets(&home).expect("home");
        assert_eq!(targets.len(), 4);
        let first = targets.first().expect("first target");
        let second = targets.get(1).expect("second target");
        let third = targets.get(2).expect("third target");
        let fourth = targets.get(3).expect("fourth target");
        assert!(first.0.embed);
        assert_eq!(first.1.map(ResolvedTarget::path), Some("Assets/pic.png"));
        assert_eq!(second.1.map(ResolvedTarget::path), Some("Board.canvas"));
        assert!(third.1.is_none());
        assert_eq!(fourth.1.map(ResolvedTarget::path), Some("Assets/pic.png"));
        assert_eq!(
            resolve_path(&index, "pic.png", "Home.md"),
            Some("Assets/pic.png".into())
        );
        assert_eq!(
            resolve_path(&index, "pic", "Home.md"),
            Some("Assets/pic.png".into()),
            "extensionless attachment links resolve"
        );
        assert_eq!(index.unresolved_links(&home).expect("home").len(), 1);

        assert!(index.insert_attachment("pic.png"));
        assert_eq!(
            resolve_path(&index, "pic.png", "Home.md"),
            Some("pic.png".into()),
            "a shorter root attachment reranks existing links"
        );
        assert!(index.remove_attachment("pic.png"));
        assert_eq!(
            resolve_path(&index, "pic.png", "Home.md"),
            Some("Assets/pic.png".into())
        );
        assert!(index.remove_attachment("Assets/pic.png"));
        assert!(index.remove_attachment("Board.canvas"));
        assert_eq!(index.unresolved_links(&home).expect("home").len(), 4);
    }

    #[test]
    fn attachment_paths_are_validated_and_unique_case_insensitively() {
        let mut index = VaultIndex::new();
        insert(&mut index, "Note.md", "body\n");

        assert!(!index.insert_attachment(""));
        assert!(!index.insert_attachment("../outside.png"));
        assert!(!index.insert_attachment("/absolute.png"));
        assert!(!index.insert_attachment("not-an-attachment.md"));
        assert!(!index.insert_attachment("note.md"), "collides with a note");
        assert!(index.insert_attachment("Assets/pic.png"));
        assert!(!index.insert_attachment("Assets/pic.png"));
        assert!(
            !index.insert_attachment("assets/PIC.PNG"),
            "case-insensitive duplicate"
        );
    }

    #[test]
    fn heading_and_block_subpaths_resolve_to_notes_and_keep_backlink_context() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "Target.md", "## Intro\nBlock ^block-1\n");
        let alpha = insert(
            &mut index,
            "alpha.md",
            "[[Target#Intro]]\n[[Target#^block-1]]\n[[#Local]]\n[[#^local-1]]\n## Local\n",
        );
        assert!(index.insert_attachment("image.png"));
        let embedded = insert(&mut index, "beta.md", "![[image.png]]\n");

        let targets = index.outgoing_targets(&alpha).expect("alpha");
        assert_eq!(
            targets
                .iter()
                .take(2)
                .filter_map(|(_, target)| target.and_then(ResolvedTarget::note_id))
                .collect::<Vec<_>>(),
            [&target, &target]
        );
        assert_eq!(
            targets
                .get(2)
                .and_then(|(_, target)| target.and_then(ResolvedTarget::note_id)),
            Some(&alpha)
        );
        assert_eq!(
            targets
                .get(3)
                .and_then(|(_, target)| target.and_then(ResolvedTarget::note_id)),
            Some(&alpha)
        );
        assert_eq!(
            resolve_target(&index, "Target#Intro", "alpha.md"),
            Some(ResolvedTarget::Note(target.clone()))
        );

        let backlinks = index.backlinks(&target).expect("target");
        assert_eq!(backlinks.len(), 2);
        let heading_link = backlinks.first().expect("heading backlink");
        let block_link = backlinks.get(1).expect("block backlink");
        assert_eq!(heading_link.heading.as_deref(), Some("Intro"));
        assert_eq!(heading_link.block_id, None);
        assert_eq!(block_link.heading.as_deref(), Some("^block-1"));
        assert_eq!(block_link.block_id.as_deref(), Some("block-1"));
        assert!(!heading_link.embed);

        let embeds = index.backlinks(&alpha).expect("alpha");
        assert_eq!(embeds.len(), 2);
        assert_eq!(
            index
                .outgoing_targets(&embedded)
                .expect("beta")
                .first()
                .and_then(|(link, target)| {
                    link.embed
                        .then(|| target.map(ResolvedTarget::path))
                        .flatten()
                }),
            Some("image.png")
        );
    }

    #[test]
    fn unresolved_links_become_resolved_when_a_target_is_inserted() {
        let mut index = VaultIndex::new();
        let source = insert(&mut index, "source.md", "See [[later]].\n");
        assert_eq!(index.unresolved_links(&source).expect("source").len(), 1);

        let later = insert(&mut index, "later.md", "body\n");
        assert_eq!(index.unresolved_links(&source).expect("source").len(), 0);
        assert_eq!(
            index
                .outgoing_links(&source)
                .expect("source")
                .first()
                .and_then(|(_, target)| target.cloned()),
            Some(later)
        );
    }

    const CACHED_SAMPLES: &[(&str, &str)] = &[
        (
            "Home.md",
            "---\ntitle: Vault Home\naliases: [Start, Index]\ntags: [hub]\n---\nSee [[Alpha]], [[AliasName]], [[sub/Deep#H2]], [[#Top]], [[#^blk]], ![[Assets/pic.png]], and [[Missing]]. #inline\n# Top\nBlock ^blk\n",
        ),
        (
            "Alpha.md",
            "# Alpha Heading\nLinks to [[Home]] and [[./SameFolder]] and [[Shared]].\n",
        ),
        ("SameFolder.md", "Back to [[Start]].\n"),
        ("Shared.md", "Root shared note.\n"),
        (
            "sub/Deep.md",
            "---\naliases: [AliasName]\n---\n## H2\nRelative [[../Alpha]] and [[Shared]] and [[sub-only]].\n",
        ),
        ("sub/Shared.md", "Nested shared note.\n"),
    ];

    fn cached_fixture() -> (
        VaultIndex,
        Vec<crate::index_cache::CachedNote>,
        super::FxHashMap<NotePath, NoteContent>,
        [String; 4],
    ) {
        use crate::index_cache::{CachedNote, FileFingerprint};

        let attachments = [
            "Assets/pic.png".to_owned(),
            "Board.canvas".to_owned(),
            "../invalid.png".to_owned(),
            "Home.md".to_owned(),
        ];

        let mut incremental = VaultIndex::new();
        for attachment in &attachments {
            let _ = incremental.insert_attachment(attachment);
        }
        let mut cached_entries = Vec::new();
        let mut contents = super::FxHashMap::default();
        for (raw_path, source) in CACHED_SAMPLES {
            let (note, document) = parse(raw_path, source);
            incremental
                .upsert_note(&note, &document)
                .expect("incremental upsert");
            contents.insert(note.path().clone(), note.content().clone());
            cached_entries.push(CachedNote::from_document(
                note.path().clone(),
                FileFingerprint::unknown(u64::try_from(source.len()).expect("len")),
                note.digest(),
                u64::try_from(source.len()).expect("len"),
                &document,
            ));
        }
        (incremental, cached_entries, contents, attachments)
    }

    #[test]
    fn from_cached_lazy_backlinks_match_incremental() {
        let (incremental, cached_entries, contents, attachments) = cached_fixture();
        let lazy =
            VaultIndex::from_cached(cached_entries, &attachments).expect("from_cached lazy build");
        assert_eq!(lazy.unloaded_note_paths().len(), CACHED_SAMPLES.len());
        for (raw_path, _) in CACHED_SAMPLES {
            let id = NoteId::from_path(&NotePath::parse(raw_path).expect("path"));
            let expected_backlinks = incremental.backlinks(&id).expect("inc backlinks");
            assert_eq!(
                lazy.backlink_count(&id).expect("lazy count"),
                expected_backlinks.len()
            );
            assert_eq!(
                lazy.backlink_sources(&id).expect("lazy sources"),
                expected_backlinks
                    .iter()
                    .map(|backlink| backlink.source.clone())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                lazy.backlinks_with_reader(&id, |path| {
                    contents.get(path).cloned().ok_or("missing")
                })
                .expect("lazy backlinks_with_reader"),
                expected_backlinks
            );
        }
    }

    #[test]
    fn from_cached_matches_incremental_index_and_keeps_incremental_edits_working() {
        let (incremental, cached_entries, contents, attachments) = cached_fixture();
        let mut bulk =
            VaultIndex::from_cached_with_contents(cached_entries, &attachments, contents)
                .expect("from_cached_with_contents build");

        assert!(bulk.generation() > 0);
        assert_eq!(bulk.unloaded_note_paths(), Vec::<NotePath>::new());
        assert_eq!(bulk.len(), incremental.len());
        assert_eq!(
            bulk.attachments().collect::<Vec<_>>(),
            incremental.attachments().collect::<Vec<_>>()
        );
        assert_eq!(bulk.summaries(), incremental.summaries());
        assert_eq!(
            bulk.tags().collect::<Vec<_>>(),
            incremental.tags().collect::<Vec<_>>()
        );
        assert_eq!(
            bulk.search(&SearchQuery::new("AliasName")),
            incremental.search(&SearchQuery::new("AliasName"))
        );
        assert_eq!(
            bulk.quick_switch("deep", 10),
            incremental.quick_switch("deep", 10)
        );

        for (raw_path, _) in CACHED_SAMPLES {
            let id = NoteId::from_path(&NotePath::parse(raw_path).expect("path"));
            assert_eq!(
                bulk.backlinks(&id).expect("bulk backlinks"),
                incremental.backlinks(&id).expect("inc backlinks"),
                "backlink mismatch for {raw_path}"
            );
            assert_eq!(
                bulk.outgoing_targets(&id).expect("bulk outgoing"),
                incremental.outgoing_targets(&id).expect("inc outgoing"),
                "outgoing mismatch for {raw_path}"
            );
            assert_eq!(
                bulk.unresolved_links(&id).expect("bulk unresolved"),
                incremental.unresolved_links(&id).expect("inc unresolved"),
                "unresolved mismatch for {raw_path}"
            );
        }

        // Adding the missing note incrementally must resolve the previously pending link.
        let home = NoteId::from_path(&NotePath::parse("Home.md").expect("home"));
        assert_eq!(bulk.unresolved_links(&home).expect("home").len(), 1);
        let missing = insert(&mut bulk, "Missing.md", "# Missing now present\n");
        assert_eq!(bulk.unresolved_links(&home).expect("home").len(), 0);
        assert_eq!(bulk.backlinks(&missing).expect("missing").len(), 1);
    }

    #[test]
    fn from_cached_rejects_duplicate_paths_and_handles_empty_input() {
        use crate::index_cache::{CachedNote, FileFingerprint};

        let empty = VaultIndex::from_cached(Vec::new(), &[]).expect("empty bulk index");
        assert_eq!(empty.generation(), 0);
        assert!(empty.is_empty());

        let (note, document) = parse("alpha.md", "# Alpha\n");
        let cached = CachedNote::from_document(
            note.path().clone(),
            FileFingerprint::unknown(8),
            note.digest(),
            8,
            &document,
        );
        let error = VaultIndex::from_cached(vec![cached.clone(), cached], &[])
            .expect_err("duplicate path should fail");
        assert!(matches!(error, IndexError::PathConflict { ref path, .. } if path == "alpha.md"));
    }

    #[test]
    fn from_cached_parallel_bulk_and_deferred_mutation_match_incremental() {
        use crate::index_cache::{CachedNote, FileFingerprint};

        let mut incremental = VaultIndex::new();
        let mut cached_entries = Vec::new();
        let mut contents = super::FxHashMap::default();
        for idx in 0..270_u32 {
            let path = format!("folder_{:02}/note_{idx:03}.md", idx % 10);
            let target = (idx + 1) % 270;
            let body = format!("# Note {idx}\nSee [[note_{target:03}]] and [[LateTarget]].\n");
            let (note, document) = parse(&path, &body);
            incremental.upsert_note(&note, &document).expect("upsert");
            contents.insert(note.path().clone(), note.content().clone());
            cached_entries.push(CachedNote::from_document(
                note.path().clone(),
                FileFingerprint::unknown(u64::try_from(body.len()).expect("len")),
                note.digest(),
                u64::try_from(body.len()).expect("len"),
                &document,
            ));
        }

        let mut bulk = VaultIndex::from_cached(cached_entries, &[]).expect("parallel bulk build");
        assert_eq!(bulk.summaries(), incremental.summaries());

        let sample_target =
            NoteId::from_path(&NotePath::parse("folder_01/note_001.md").expect("path"));
        assert_eq!(
            bulk.backlinks_with_reader(&sample_target, |path| {
                contents.get(path).cloned().ok_or("missing")
            })
            .expect("reader"),
            incremental.backlinks(&sample_target).expect("inc")
        );

        let late_inc = insert(&mut incremental, "folder_00/LateTarget.md", "# Late\n");
        let late_bulk = insert(&mut bulk, "folder_00/LateTarget.md", "# Late\n");
        assert_eq!(
            bulk.backlink_sources(&late_bulk).expect("bulk late"),
            incremental.backlink_sources(&late_inc).expect("inc late")
        );
        assert_eq!(bulk.backlink_count(&late_bulk).expect("count"), 270);
    }

    #[test]
    fn wikilink_target_slice_matches_parse_wikilink_body_edge_cases() {
        use super::wikilink_target_slice;
        use crate::markdown::parse_wikilink_body;

        for body in [
            "Note#H|A",
            "Note|A",
            "#Heading",
            "  sub/Note  #H#Sub ",
            "  Note  |  Alias  ",
            "  #Heading | Alias ",
            "  |Alias",
            "Note#",
            "Plain",
            "",
        ] {
            assert_eq!(
                wikilink_target_slice(body),
                parse_wikilink_body(body).target,
                "target slice mismatch for `{body}`"
            );
        }
    }

    #[test]
    fn name_key_helpers_match_normalize_name_and_deduplicate_tags() {
        use super::{normalize_name, path_name_key, stem_name_key};

        for raw in [
            "Alpha.md",
            "Notes/Alpha.MD",
            " dir/ note.md",
            " dir/note.md",
            "a/b.md.md",
            "a/b.MD.md",
            ".hidden.md",
            "a/.md.md",
        ] {
            let path = NotePath::parse(raw).expect("valid path");
            let lower = path.as_str().to_lowercase();
            assert_eq!(path_name_key(&lower), normalize_name(path.as_str()));
            assert_eq!(stem_name_key(&lower), normalize_name(path.file_stem()));
        }

        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "#Rust #rust\n---\n---\n");
        let beta = insert(
            &mut index,
            "beta.md",
            "---\ntags: [Rust, rust, RUST]\n---\n",
        );
        let hits = index.search(&SearchQuery::new("").with_tag("rust"));
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits.iter().map(|hit| &hit.note).collect::<Vec<_>>(),
            vec![&alpha, &beta]
        );
    }

    #[test]
    fn id_bucket_and_resolver_bucket_collapse_cleanly_on_removals() {
        let mut index = VaultIndex::new();
        let a = insert(
            &mut index,
            "z/shared.md",
            "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
        );
        let b = insert(
            &mut index,
            "m/shared.md",
            "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
        );
        let c = insert(
            &mut index,
            "a/shared.md",
            "---\ntitle: SharedTitle\naliases: [SameAlias]\n---\n",
        );
        assert!(index.insert_attachment("shared.png"));
        assert_eq!(index.resolve_link("shared"), Some(c.clone()));
        assert_eq!(index.resolve_link("SharedTitle"), Some(c.clone()));
        assert_eq!(index.resolve_link("SameAlias"), Some(c.clone()));
        assert_eq!(
            resolve_path(&index, "shared.png", "z/shared.md"),
            Some("shared.png".to_owned())
        );

        index.remove_note(&c).expect("remove c");
        assert_eq!(index.resolve_link("shared"), Some(b.clone()));
        assert_eq!(index.resolve_link("SharedTitle"), Some(b.clone()));
        assert_eq!(index.resolve_link("SameAlias"), Some(b.clone()));

        index.remove_note(&b).expect("remove b");
        assert_eq!(index.resolve_link("shared"), Some(a.clone()));
        assert_eq!(index.resolve_link("SharedTitle"), Some(a.clone()));
        assert_eq!(index.resolve_link("SameAlias"), Some(a.clone()));

        assert!(index.remove_attachment("shared.png"));
        assert_eq!(resolve_path(&index, "shared.png", "z/shared.md"), None);
        assert_eq!(index.resolve_link("shared"), Some(a.clone()));

        index.remove_note(&a).expect("remove a");
        assert_eq!(index.resolve_link("shared"), None);
        assert_eq!(index.resolve_link("SharedTitle"), None);
        assert_eq!(index.resolve_link("SameAlias"), None);
    }

    #[test]
    fn unsorted_from_cached_with_contents_matches_incremental_across_threshold() {
        use crate::index_cache::{CachedNote, FileFingerprint};

        let mut incremental = VaultIndex::new();
        let mut cached_entries = Vec::new();
        let mut contents = super::FxHashMap::default();
        for idx in 0..270_u32 {
            let path = format!("Folder_{:02}/Note_{idx:03}.MD", idx % 7);
            let target = (idx + 5) % 270;
            let body = format!(
                "---\ntags: [Topic, topic]\n---\n# Note {idx}\nSee [[Note_{target:03}#H|A]] and [[#Local]].\n"
            );
            let (note, document) = parse(&path, &body);
            incremental.upsert_note(&note, &document).expect("upsert");
            contents.insert(note.path().clone(), note.content().clone());
            cached_entries.push(CachedNote::from_document(
                note.path().clone(),
                FileFingerprint::unknown(u64::try_from(body.len()).expect("len")),
                note.digest(),
                u64::try_from(body.len()).expect("len"),
                &document,
            ));
        }
        // Reverse so input to from_cached_with_contents is deliberately unsorted.
        cached_entries.reverse();

        let bulk = VaultIndex::from_cached_with_contents(cached_entries, &[], contents)
            .expect("unsorted parallel bulk build");
        assert_eq!(bulk.summaries(), incremental.summaries());
        assert_eq!(
            bulk.tags().collect::<Vec<_>>(),
            incremental.tags().collect::<Vec<_>>()
        );
        assert_eq!(
            bulk.search(&SearchQuery::new("").with_tag("topic")),
            incremental.search(&SearchQuery::new("").with_tag("topic"))
        );
        let sample = NoteId::from_path(&NotePath::parse("Folder_01/Note_001.MD").expect("path"));
        assert_eq!(
            bulk.backlinks(&sample).expect("bulk backlinks"),
            incremental.backlinks(&sample).expect("inc backlinks")
        );
    }
}
