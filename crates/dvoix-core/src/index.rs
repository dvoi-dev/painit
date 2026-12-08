//! Incremental search and backlink index.
//!
//! [`VaultIndex`] keeps parsed note metadata, full-text search data, outgoing
//! links, and incoming backlinks in memory. Edits are incremental: upserting or
//! removing a note only re-reads that note and the notes whose links can change
//! resolution, rather than rebuilding the whole vault.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::IndexError;
use crate::markdown::{Document, WikiLink};
use crate::note::{Note, NoteContent, NoteId, NotePath};

/// Maximum number of characters retained in a backlink snippet.
pub const BACKLINK_SNIPPET_CHARS: usize = 160;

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
    resolved: Vec<Option<NoteId>>,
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

    /// Returns unique tags in document order.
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
    /// re-resolved if another note matches their raw target.
    ///
    /// # Errors
    ///
    /// Returns [`IndexError::NoteNotFound`] when `from` is not indexed and
    /// [`IndexError::PathConflict`] when `to` is already occupied.
    pub fn rename_note(
        &mut self,
        from: &NoteId,
        to: &NotePath,
        document: &Document,
    ) -> Result<NoteId, IndexError> {
        let content = self
            .notes
            .get(from)
            .map(|note| note.content.clone())
            .ok_or_else(|| IndexError::NoteNotFound(from.clone()))?;

        let new_id = NoteId::from_path(to);
        if new_id == *from {
            self.upsert_note(&Note::new(to.clone(), content), document)?;
            return Ok(new_id);
        }
        if let Some(existing) = self.path_to_id.get(to.as_str()) {
            return Err(IndexError::PathConflict {
                path: to.as_str().to_owned(),
                existing: existing.clone(),
            });
        }

        self.unindex(from);
        let note = Note::new(to.clone(), content);
        self.upsert_note(&note, document)?;
        Ok(new_id)
    }

    /// Resolves a raw wikilink target to an indexed note.
    ///
    /// Resolution prefers exact paths, then file stems, titles, and aliases.
    /// Ties are broken deterministically by note identifier.
    #[must_use]
    pub fn resolve_link(&self, target: &str) -> Option<NoteId> {
        let key = normalize_name(target);
        if key.is_empty() {
            return None;
        }
        for index in [
            &self.path_index,
            &self.stem_index,
            &self.title_index,
            &self.alias_index,
        ] {
            if let Some(ids) = index.get(&key) {
                return ids.iter().next().cloned();
            }
        }
        None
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
            .zip(note.resolved.iter().map(Option::as_ref))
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

        self.resolve_outgoing(&mut entry);
        let added_keys = match_keys(&entry);
        let id = entry.id.clone();
        self.notes.insert(entry.id.clone(), entry);
        self.re_resolve_for_added_keys(&id, &added_keys);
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

        self.resolve_outgoing(&mut new);
        let id = new.id.clone();
        self.notes.insert(id.clone(), new);

        let mut sources = BTreeSet::new();
        if !removed.is_empty()
            && let Some(backlinks) = self.backlinks.get(&id)
        {
            sources.extend(backlinks.iter().map(|backlink| backlink.source.clone()));
        }
        self.collect_reresolve_sources(&id, &added, &mut sources);
        self.reindex_sources(sources);
    }

    /// Re-resolves pending and previously-resolved sources for newly added keys.
    fn re_resolve_for_added_keys(&mut self, inserted_id: &NoteId, added_keys: &BTreeSet<String>) {
        let mut sources = BTreeSet::new();
        self.collect_reresolve_sources(inserted_id, added_keys, &mut sources);
        self.reindex_sources(sources);
    }

    /// Collects sources whose links may now resolve to `inserted_id`.
    fn collect_reresolve_sources(
        &mut self,
        inserted_id: &NoteId,
        keys: &BTreeSet<String>,
        sources: &mut BTreeSet<NoteId>,
    ) {
        for key in keys {
            if let Some(pending) = self.pending.remove(key) {
                sources.extend(pending);
            }
            if self.resolve_link(key).as_ref() != Some(inserted_id) {
                continue;
            }
            let Some(previous) = self.resolved_by_key.get(key) else {
                continue;
            };
            for source_id in previous {
                if source_id == inserted_id {
                    continue;
                }
                let Some(source) = self.notes.get(source_id) else {
                    continue;
                };
                if source
                    .links
                    .iter()
                    .zip(&source.resolved)
                    .any(|(link, resolved)| {
                        normalize_name(&link.target) == *key
                            && resolved.as_ref() != Some(inserted_id)
                    })
                {
                    sources.insert(source_id.clone());
                }
            }
        }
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
            let empty = self.backlinks.get_mut(target).is_some_and(|backlinks| {
                backlinks.retain(|backlink| backlink.source != entry.id);
                backlinks.is_empty()
            });
            if empty {
                self.backlinks.remove(target);
            }
        }
        for (link, target) in entry.links.iter().zip(&entry.resolved) {
            if target.is_some() {
                remove_key(
                    &mut self.resolved_by_key,
                    &normalize_name(&link.target),
                    &entry.id,
                );
            }
        }
        self.remove_pending_source(&entry.id);
    }

    /// Recomputes link resolutions and backlinks for `entry`.
    fn resolve_outgoing(&mut self, entry: &mut IndexedNote) {
        let mut resolved = Vec::with_capacity(entry.links.len());
        for link in &entry.links {
            let target = if link.target.trim().is_empty() {
                if link.heading.is_some() {
                    Some(entry.id.clone())
                } else {
                    None
                }
            } else {
                self.resolve_link(&link.target)
            };

            if let Some(target_id) = &target {
                self.backlinks
                    .entry(target_id.clone())
                    .or_default()
                    .push(make_backlink(entry, link));
                let key = normalize_name(&link.target);
                if !key.is_empty() {
                    self.resolved_by_key
                        .entry(key)
                        .or_default()
                        .insert(entry.id.clone());
                }
            } else {
                let key = normalize_name(&link.target);
                if !key.is_empty() {
                    self.pending
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                    self.pending_by_source
                        .entry(entry.id.clone())
                        .or_default()
                        .insert(key);
                }
            }
            resolved.push(target);
        }
        let mut targets: Vec<&NoteId> = resolved.iter().flatten().collect();
        targets.sort_unstable();
        targets.dedup();
        for target in targets {
            if let Some(backlinks) = self.backlinks.get_mut(target) {
                backlinks.sort_unstable();
            }
        }
        entry.resolved = resolved;
    }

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

/// Normalizes a raw wikilink target or name key.
fn normalize_name(raw: &str) -> String {
    let normalized = raw.trim().trim_start_matches("./").replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    let lowered = normalized.to_lowercase();
    let without_extension = lowered.strip_suffix(".md").unwrap_or(&lowered);
    without_extension.trim().to_owned()
}

/// Normalizes a tag for case-insensitive lookup.
fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').to_lowercase()
}

/// Builds a backlink record for one resolved link.
fn make_backlink(entry: &IndexedNote, link: &WikiLink) -> Backlink {
    Backlink {
        source: entry.id.clone(),
        source_path: entry.path.clone(),
        line: link.line,
        snippet: entry
            .content
            .snippet(link.line, BACKLINK_SNIPPET_CHARS)
            .unwrap_or_default(),
        heading: link.heading.clone(),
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
    if path_score(note, needle, sensitivity) > best_score {
        best_score = path_score(note, needle, sensitivity);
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
    use super::{CaseSensitivity, MatchField, SearchQuery, VaultIndex};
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
    fn rename_moves_content_and_leaves_old_links_pending() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[beta]]\n");
        let beta = insert(&mut index, "beta.md", "# Beta\nbody\n");

        let target = NotePath::parse("renamed/gamma.md").expect("path");
        let document = Document::parse("# Renamed Gamma\nbody\n", "gamma");
        let renamed = index
            .rename_note(&beta, &target, &document)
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
            None
        );
        assert_eq!(index.backlinks(&renamed).expect("renamed").len(), 0);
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
        let renamed_doc = Document::parse("changed\n", "gamma");
        assert!(matches!(
            index.rename_note(&missing_id, &target, &renamed_doc),
            Err(IndexError::NoteNotFound(_))
        ));
        assert_eq!(index.generation(), 3);

        assert!(matches!(
            index.rename_note(&alpha, &beta_path, &renamed_doc),
            Err(IndexError::PathConflict { .. })
        ));
        assert_eq!(index.generation(), 3);

        let renamed = index
            .rename_note(&alpha, &target, &renamed_doc)
            .expect("rename");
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
}
