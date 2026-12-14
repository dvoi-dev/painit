//! Incremental search and backlink index.
//!
//! [`VaultIndex`] keeps parsed note metadata, full-text search data, outgoing
//! links, and incoming backlinks in memory. Edits are incremental: upserting or
//! removing a note only re-reads that note and the notes whose links can change
//! resolution, rather than rebuilding the whole vault.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::IndexError;
use crate::index_cache::{CachedNote, FileFingerprint};
use crate::markdown::{Document, WikiLink, parse_wikilink_body};
use crate::note::{ContentDigest, Note, NoteContent, NoteId, NotePath};

/// Maximum number of characters retained in a backlink snippet.
pub const BACKLINK_SNIPPET_CHARS: usize = 160;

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
    path_lower: String,
    title: String,
    title_lower: String,
    aliases: Vec<String>,
    aliases_lower: Vec<String>,
    tags: BTreeSet<String>,
    tags_lower: BTreeSet<String>,
    headings: Vec<String>,
    content: NoteContent,
    content_lower: String,
    links: Vec<WikiLink>,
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

    /// Returns the raw Markdown source.
    #[must_use]
    pub const fn content(&self) -> &NoteContent {
        &self.content
    }

    /// Returns parsed outgoing links.
    #[must_use]
    pub fn links(&self) -> &[WikiLink] {
        &self.links
    }

    /// Converts this indexed entry into a serializable cache record.
    #[must_use]
    pub fn to_cached(&self, fingerprint: FileFingerprint, digest: ContentDigest) -> CachedNote {
        CachedNote {
            path: self.path.clone(),
            fingerprint,
            digest,
            title: self.title.clone(),
            aliases: self.aliases.clone(),
            tags: self.tags.clone(),
            headings: self.headings.clone(),
            links: self.links.clone(),
            content: self.content.as_str().to_owned(),
        }
    }

    /// Builds an index entry from a note and its parsed document.
    fn from_note(note: &Note, document: &Document) -> Self {
        let tags: BTreeSet<String> = document.tags.iter().map(|tag| tag.name.clone()).collect();
        let tags_lower = tags.iter().map(|tag| normalize_tag(tag)).collect();
        Self {
            id: note.id().clone(),
            path: note.path().clone(),
            path_lower: note.path().as_str().to_lowercase(),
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
            content: note.content().clone(),
            content_lower: note.content().as_str().to_lowercase(),
            links: document.links.clone(),
            resolved: Vec::with_capacity(document.links.len()),
        }
    }

    /// Builds an index entry from a cached note record.
    fn from_cached(cached: &CachedNote) -> Self {
        let id = NoteId::from_path(&cached.path);
        let content = NoteContent::new(cached.content.clone());
        let content_lower = content.as_str().to_lowercase();
        let tags_lower = cached.tags.iter().map(|tag| normalize_tag(tag)).collect();
        Self {
            id,
            path: cached.path.clone(),
            path_lower: cached.path.as_str().to_lowercase(),
            title: cached.title.clone(),
            title_lower: cached.title.to_lowercase(),
            aliases: cached.aliases.clone(),
            aliases_lower: cached
                .aliases
                .iter()
                .map(|alias| alias.to_lowercase())
                .collect(),
            tags: cached.tags.clone(),
            tags_lower,
            headings: cached.headings.clone(),
            content,
            content_lower,
            links: cached.links.clone(),
            resolved: Vec::with_capacity(cached.links.len()),
        }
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
#[derive(Debug, Default)]
pub struct VaultIndex {
    generation: u64,
    notes: BTreeMap<NoteId, IndexedNote>,
    path_to_id: BTreeMap<String, NoteId>,
    path_index: BTreeMap<String, BTreeSet<NoteId>>,
    stem_index: BTreeMap<String, BTreeSet<NoteId>>,
    title_index: BTreeMap<String, BTreeSet<NoteId>>,
    alias_index: BTreeMap<String, BTreeSet<NoteId>>,
    tag_index: BTreeMap<String, BTreeSet<NoteId>>,
    backlinks: BTreeMap<NoteId, Vec<Backlink>>,
    attachments: BTreeSet<String>,
    resolver: LinkPathResolver,
    pending: BTreeMap<String, BTreeSet<NoteId>>,
    pending_by_source: BTreeMap<NoteId, BTreeSet<String>>,
    resolved_by_key: BTreeMap<String, BTreeSet<NoteId>>,
    #[cfg(test)]
    reindex_calls: usize,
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

    /// Returns the raw Markdown source for a note.
    #[must_use]
    pub fn content(&self, id: &NoteId) -> Option<&str> {
        self.notes.get(id).map(|note| note.content.as_str())
    }

    /// Builds a complete index in two phases from pre-parsed cache records.
    ///
    /// Phase 1 registers every note and attachment in the lookup tables.
    /// Phase 2 resolves outgoing links and backlinks once per note, avoiding
    /// the repeated link re-resolution churn of incremental startup inserts.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::PathConflict`] when `entries` contains two notes
    /// claiming the same vault-relative path.
    pub fn from_cached(entries: &[CachedNote], attachments: &[String]) -> Result<Self, IndexError> {
        let mut index = Self::new();

        for cached in entries {
            let entry = IndexedNote::from_cached(cached);
            if let Some(existing) = index.path_to_id.get(entry.path.as_str()) {
                return Err(IndexError::PathConflict {
                    path: entry.path.as_str().to_owned(),
                    existing: existing.clone(),
                });
            }
            index.add_name_keys(&entry);
            index.add_tags(&entry);
            index
                .path_to_id
                .insert(entry.path.as_str().to_owned(), entry.id.clone());
            index.resolver.insert(entry.path.as_str());
            index.notes.insert(entry.id.clone(), entry);
        }

        for raw_attachment in attachments {
            if let Some(path) = index.normalize_new_attachment(raw_attachment) {
                index.resolver.insert(&path);
                index.attachments.insert(path);
            }
        }

        let lookup = LinkLookup {
            notes: &index.notes,
            path_to_id: &index.path_to_id,
            path_index: &index.path_index,
            stem_index: &index.stem_index,
            title_index: &index.title_index,
            alias_index: &index.alias_index,
            attachments: &index.attachments,
            resolver: &index.resolver,
        };
        let mut backlinks: BTreeMap<NoteId, Vec<Backlink>> = BTreeMap::new();
        let mut pending: BTreeMap<String, BTreeSet<NoteId>> = BTreeMap::new();
        let mut pending_by_source: BTreeMap<NoteId, BTreeSet<String>> = BTreeMap::new();
        let mut resolved_by_key: BTreeMap<String, BTreeSet<NoteId>> = BTreeMap::new();
        let mut targets = BacklinkTargets {
            backlinks: &mut backlinks,
            pending: &mut pending,
            pending_by_source: &mut pending_by_source,
            resolved_by_key: &mut resolved_by_key,
        };
        let mut resolved_by_note = Vec::with_capacity(index.notes.len());
        for entry in index.notes.values() {
            let resolved = resolve_links_for_entry(&lookup, &mut targets, entry);
            resolved_by_note.push((entry.id.clone(), resolved));
        }

        for (id, resolved) in resolved_by_note {
            if let Some(entry) = index.notes.get_mut(&id) {
                entry.resolved = resolved;
            }
        }
        for incoming in backlinks.values_mut() {
            incoming.sort_unstable();
        }
        index.backlinks = backlinks;
        index.pending = pending;
        index.pending_by_source = pending_by_source;
        index.resolved_by_key = resolved_by_key;

        if !index.notes.is_empty() || !index.attachments.is_empty() {
            index.bump_generation();
        }

        Ok(index)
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
        if self.unindex(id).is_some() {
            self.bump_generation();
            Ok(())
        } else {
            Err(IndexError::NoteNotFound(id.clone()))
        }
    }

    /// Moves a note to a new path, preserving its content and digest.
    ///
    /// Links elsewhere that targeted the old name become unresolved and are
    /// re-resolved if another note matches their raw target. The note is parsed
    /// from its retained content so the index cannot disagree with the caller
    /// about the document that is being moved.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `from` is not indexed and
    /// [`IndexError::PathConflict`] when `to` is already occupied.
    pub fn rename_note(&mut self, from: &NoteId, to: &NotePath) -> Result<NoteId, IndexError> {
        let content = self
            .notes
            .get(from)
            .map(|note| note.content.clone())
            .ok_or_else(|| IndexError::NoteNotFound(from.clone()))?;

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

        let note = Note::new(to.clone(), content);
        let document = Document::parse(note.content().as_str(), to.title());
        let removed = self.unindex(from);
        if let Err(error) = self.upsert_note(&note, &document) {
            // The conflict checks above make this unreachable today, but
            // restoring the old entry keeps a future fallible upsert from
            // leaving the index without the note entirely.
            if let Some(removed) = removed {
                self.insert_entry(removed);
            }
            return Err(error);
        }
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
            || self.path_to_id.contains_key(&path)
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
        if !self.attachments.remove(&path) {
            return false;
        }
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

    /// Returns incoming backlinks for a note, sorted by source and line.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `id` is not indexed.
    pub fn backlinks(&self, id: &NoteId) -> Result<&[Backlink], IndexError> {
        if !self.notes.contains_key(id) {
            return Err(IndexError::NoteNotFound(id.clone()));
        }
        Ok(self.backlinks.get(id).map_or(&[], Vec::as_slice))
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
            if !tags.iter().all(|tag| note.tags_lower.contains(tag)) {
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
        for backlink in incoming {
            if reindexed.insert(backlink.source.clone()) {
                self.reindex_source(&backlink.source);
            }
        }

        entry.resolved.clear();
        Some(entry)
    }

    /// Inserts a prepared entry and re-resolves pending links that now match.
    fn insert_entry(&mut self, mut entry: IndexedNote) {
        self.add_name_keys(&entry);
        self.add_tags(&entry);
        self.path_to_id
            .insert(entry.path.as_str().to_owned(), entry.id.clone());
        self.resolver.insert(entry.path.as_str());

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
            self.path_to_id
                .insert(new.path.as_str().to_owned(), new.id.clone());
            self.resolver.remove(old.path.as_str());
            self.resolver.insert(new.path.as_str());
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
            sources.extend(backlinks.iter().map(|backlink| backlink.source.clone()));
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
                backlinks.retain(|backlink| backlink.source != entry.id);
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
        let resolved = resolve_links_for_entry(&lookup, &mut targets_bundle, entry);
        let mut targets: Vec<&NoteId> = resolved
            .iter()
            .flatten()
            .filter_map(ResolvedTarget::note_id)
            .collect();
        targets.sort_unstable();
        targets.dedup();
        for target in targets {
            if let Some(backlinks) = self.backlinks.get_mut(target) {
                backlinks.sort_unstable();
            }
        }
        entry.resolved = resolved;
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
    path_to_id: &'a BTreeMap<String, NoteId>,
    path_index: &'a BTreeMap<String, BTreeSet<NoteId>>,
    stem_index: &'a BTreeMap<String, BTreeSet<NoteId>>,
    title_index: &'a BTreeMap<String, BTreeSet<NoteId>>,
    alias_index: &'a BTreeMap<String, BTreeSet<NoteId>>,
    attachments: &'a BTreeSet<String>,
    resolver: &'a LinkPathResolver,
}

impl LinkLookup<'_> {
    fn resolve_from(&self, target: &str, source_path: &str) -> Option<ResolvedTarget> {
        let path = parse_wikilink_body(target).target;
        if let Some(path) = self.resolver.resolve(&path, source_path) {
            if let Some(id) = self.path_to_id.get(path) {
                return Some(ResolvedTarget::Note(id.clone()));
            }
            if self.attachments.contains(path) {
                return Some(ResolvedTarget::Attachment(path.to_owned()));
            }
        }

        let explicit_path = path.starts_with('/')
            || path.starts_with("./")
            || path.starts_with("../")
            || path.contains('/');
        if explicit_path {
            return None;
        }
        let key = normalize_name(&path);
        if key.is_empty() {
            return None;
        }
        for index in [self.title_index, self.alias_index] {
            if let Some(ids) = index.get(&key) {
                return self.pick_note(ids).map(ResolvedTarget::Note);
            }
        }
        // Path/stem tiers remain a fallback for names the resolver rejects,
        // such as a bare `.md` target typed without its stem.
        for index in [self.path_index, self.stem_index] {
            if let Some(ids) = index.get(&key) {
                return self.pick_note(ids).map(ResolvedTarget::Note);
            }
        }
        None
    }

    /// Chooses the shortest path, then the smallest identifier, from `ids`.
    fn pick_note(&self, ids: &BTreeSet<NoteId>) -> Option<NoteId> {
        ids.iter()
            .min_by_key(|id| {
                let path = self.notes.get(*id).map_or("", |note| note.path.as_str());
                (path.len(), path.to_lowercase(), (*id).clone())
            })
            .cloned()
    }
}

/// Mutable backlink and pending-link maps populated during link resolution.
struct BacklinkTargets<'a> {
    backlinks: &'a mut BTreeMap<NoteId, Vec<Backlink>>,
    pending: &'a mut BTreeMap<String, BTreeSet<NoteId>>,
    pending_by_source: &'a mut BTreeMap<NoteId, BTreeSet<String>>,
    resolved_by_key: &'a mut BTreeMap<String, BTreeSet<NoteId>>,
}

fn resolve_links_for_entry(
    lookup: &LinkLookup<'_>,
    targets: &mut BacklinkTargets<'_>,
    entry: &IndexedNote,
) -> Vec<Option<ResolvedTarget>> {
    let mut resolved = Vec::with_capacity(entry.links.len());
    let link_lines: BTreeSet<u32> = entry.links.iter().map(|link| link.line).collect();
    let snippets = entry
        .content
        .snippets_for_lines(&link_lines, BACKLINK_SNIPPET_CHARS);
    for link in &entry.links {
        let target = if link.target.trim().is_empty() {
            if link.heading.is_some() {
                lookup.resolve_from("", entry.path.as_str())
            } else {
                None
            }
        } else {
            lookup.resolve_from(&link.target, entry.path.as_str())
        };
        let keys = lookup_keys(&link.target, entry.path.as_str());
        match &target {
            Some(ResolvedTarget::Note(target_id)) => {
                targets
                    .backlinks
                    .entry(target_id.clone())
                    .or_default()
                    .push(make_backlink(
                        entry,
                        link,
                        snippets.get(&link.line).cloned().unwrap_or_default(),
                    ));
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
        insert_key(
            &mut self.path_index,
            &normalize_name(entry.path.as_str()),
            &entry.id,
        );
        insert_key(
            &mut self.stem_index,
            &normalize_name(entry.path.file_stem()),
            &entry.id,
        );
        insert_key(
            &mut self.title_index,
            &normalize_name(&entry.title),
            &entry.id,
        );
        for alias in &entry.aliases {
            insert_key(&mut self.alias_index, &normalize_name(alias), &entry.id);
        }
    }

    /// Removes path, stem, title, and alias keys for a note.
    fn remove_name_keys(&mut self, entry: &IndexedNote) {
        remove_key(
            &mut self.path_index,
            &normalize_name(entry.path.as_str()),
            &entry.id,
        );
        remove_key(
            &mut self.stem_index,
            &normalize_name(entry.path.file_stem()),
            &entry.id,
        );
        remove_key(
            &mut self.title_index,
            &normalize_name(&entry.title),
            &entry.id,
        );
        for alias in &entry.aliases {
            remove_key(&mut self.alias_index, &normalize_name(alias), &entry.id);
        }
    }

    /// Registers all tags of a note in the tag index.
    fn add_tags(&mut self, entry: &IndexedNote) {
        for tag in &entry.tags_lower {
            self.tag_index
                .entry(tag.clone())
                .or_default()
                .insert(entry.id.clone());
        }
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

/// Inserts `id` into a name index bucket.
fn insert_key(index: &mut BTreeMap<String, BTreeSet<NoteId>>, key: &str, id: &NoteId) {
    if key.is_empty() {
        return;
    }
    index.entry(key.to_owned()).or_default().insert(id.clone());
}

/// Removes `id` from a name index bucket, pruning empty buckets.
fn remove_key(index: &mut BTreeMap<String, BTreeSet<NoteId>>, key: &str, id: &NoteId) {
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
        normalize_name(entry.path.as_str()),
        normalize_name(entry.path.file_stem()),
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
            path: normalize_name(entry.path.as_str()),
            stem: normalize_name(entry.path.file_stem()),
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
    index: &mut BTreeMap<String, BTreeSet<NoteId>>,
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
        remove_key(index, old_key, id);
        removed.insert(old_key.to_owned());
    }
    if !new_key.is_empty() {
        insert_key(index, new_key, id);
        added.insert(new_key.to_owned());
    }
}

/// Diffs the alias tier so `title <-> aliases` swaps are detected.
fn sync_alias_keys(
    index: &mut BTreeMap<String, BTreeSet<NoteId>>,
    id: &NoteId,
    old_keys: &BTreeSet<String>,
    new_keys: &BTreeSet<String>,
    removed: &mut BTreeSet<String>,
    added: &mut BTreeSet<String>,
) {
    for key in old_keys.difference(new_keys) {
        remove_key(index, key, id);
        removed.insert(key.clone());
    }
    for key in new_keys.difference(old_keys) {
        insert_key(index, key, id);
        added.insert(key.clone());
    }
}

/// Extensions Obsidian tries when a wikilink omits one, in resolution order.
const LINK_RESOLUTION_EXTENSIONS: &[&str] = &[
    "md", "canvas", "base", "pdf", "bmp", "png", "jpg", "jpeg", "gif", "svg", "webp", "avif",
    "mp3", "wav", "m4a", "3gp", "flac", "ogg", "oga", "opus", "mp4", "webm", "ogv", "mov", "mkv",
];

/// Path indexes implementing Obsidian's `getFirstLinkpathDest` rules.
#[derive(Debug, Default)]
struct LinkPathResolver {
    /// Original-case vault-relative paths.
    files: BTreeSet<String>,
    /// Lowercased path -> original path.
    by_lower: BTreeMap<String, String>,
    /// Lowercased basename without extension -> original paths.
    by_basename: BTreeMap<String, Vec<String>>,
}

impl LinkPathResolver {
    fn insert(&mut self, path: &str) {
        let path = normalize_path(path);
        if path.is_empty() || !self.files.insert(path.clone()) {
            return;
        }
        self.by_lower.insert(path.to_lowercase(), path.clone());
        self.by_basename
            .entry(basename_no_ext(&path).to_lowercase())
            .or_default()
            .push(path);
    }

    fn remove(&mut self, path: &str) {
        let path = normalize_path(path);
        if !self.files.remove(&path) {
            return;
        }
        self.by_lower.remove(&path.to_lowercase());
        let key = basename_no_ext(&path).to_lowercase();
        let empty = self.by_basename.get_mut(&key).is_some_and(|candidates| {
            candidates.retain(|candidate| candidate != &path);
            candidates.is_empty()
        });
        if empty {
            self.by_basename.remove(&key);
        }
    }

    fn exact(&self, path: &str) -> Option<&str> {
        self.by_lower
            .get(&normalize_path(path).to_lowercase())
            .map(String::as_str)
    }

    fn with_extensions(&self, stem: &str) -> Option<&str> {
        let stem = normalize_path(stem);
        if has_known_extension(&stem)
            && let Some(found) = self.exact(&stem)
        {
            return Some(found);
        }
        LINK_RESOLUTION_EXTENSIONS
            .iter()
            .find_map(|extension| self.exact(&format!("{stem}.{extension}")))
    }

    /// Resolves a link path written in `source_path`, without any subpath.
    fn resolve(&self, target: &str, source_path: &str) -> Option<&str> {
        let raw = target.trim().replace('\\', "/");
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
        let target = normalize_path(&raw);
        if target.contains('/') {
            if let Some(found) = self.with_extensions(&target) {
                return Some(found);
            }
            let joined = join_relative(folder_of(source_path), &target)?;
            return self.with_extensions(&joined);
        }
        let candidates = self
            .by_basename
            .get(&basename_no_ext(&target).to_lowercase())?;
        let want_extension = target
            .rsplit_once('.')
            .map(|(_, extension)| extension.to_lowercase());
        let matching: Vec<&String> = candidates
            .iter()
            .filter(|path| match &want_extension {
                Some(extension) if has_known_extension(extension) => {
                    path.to_lowercase().ends_with(&format!(".{extension}"))
                }
                _ => true,
            })
            .collect();
        if matching.is_empty() {
            return None;
        }
        let source_folder = folder_of(&normalize_path(source_path)).to_lowercase();
        let score = |path: &&String| {
            let markdown = u8::from(!(want_extension.is_none() && is_markdown_path(path)));
            let folder = folder_of(path).to_lowercase();
            let root = u8::from(!folder.is_empty());
            let same_folder = u8::from(folder != source_folder);
            (markdown, root, same_folder, path.len(), path.to_lowercase())
        };
        matching.into_iter().min_by_key(score).map(String::as_str)
    }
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
    path.rfind('/').map_or("", |index| &path[..index])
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

/// Finds the first content line matching `needle`.
fn content_match(
    note: &IndexedNote,
    needle: &str,
    sensitivity: CaseSensitivity,
) -> Option<ContentMatch> {
    let source = match sensitivity {
        CaseSensitivity::Sensitive => note.content.as_str(),
        CaseSensitivity::Insensitive => note.content_lower.as_str(),
    };
    let byte_index = source.find(needle)?;
    let line_offset = source
        .get(..byte_index)
        .map_or(0, |prefix| prefix.matches('\n').count());
    let line = u32::try_from(line_offset).map_or(u32::MAX, |offset| offset.saturating_add(1));
    Some(ContentMatch {
        line: Some(line),
        snippet: note.content.snippet(line, BACKLINK_SNIPPET_CHARS),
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

    #[test]
    fn from_cached_matches_incremental_index_and_keeps_incremental_edits_working() {
        use crate::index_cache::{CachedNote, FileFingerprint};

        let samples = [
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
        for (raw_path, source) in &samples {
            let (note, document) = parse(raw_path, source);
            incremental
                .upsert_note(&note, &document)
                .expect("incremental upsert");
            cached_entries.push(CachedNote::from_parsed(
                note.path().clone(),
                FileFingerprint::unknown(u64::try_from(source.len()).expect("len")),
                note.digest(),
                note.content().clone(),
                &document,
            ));
        }

        let mut bulk =
            VaultIndex::from_cached(&cached_entries, &attachments).expect("from_cached build");

        assert!(bulk.generation() > 0);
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

        for (raw_path, _) in &samples {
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

        let empty = VaultIndex::from_cached(&[], &[]).expect("empty bulk index");
        assert_eq!(empty.generation(), 0);
        assert!(empty.is_empty());

        let (note, document) = parse("alpha.md", "# Alpha\n");
        let cached = CachedNote::from_parsed(
            note.path().clone(),
            FileFingerprint::unknown(8),
            note.digest(),
            note.content().clone(),
            &document,
        );
        let error = VaultIndex::from_cached(&[cached.clone(), cached], &[])
            .expect_err("duplicate path should fail");
        assert!(matches!(error, IndexError::PathConflict { ref path, .. } if path == "alpha.md"));
    }
}
