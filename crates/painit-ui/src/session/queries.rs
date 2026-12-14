use super::{
    BTreeSet, Backlink, FullTextQuery, NoteId, NotePath, Ref, SearchDocument, SearchHit,
    SearchIndex, SearchQuery, SearchResult, Session, SwitcherCandidate, SwitcherItem,
    rank_switcher,
};

impl Session {
    /// Returns incoming backlinks for a note.
    #[must_use]
    pub fn backlinks(&self, note: &NoteId) -> Vec<Backlink> {
        self.vault
            .as_ref()
            .and_then(|context| context.index.backlinks(note).ok())
            .map_or_else(Vec::new, <[Backlink]>::to_vec)
    }

    /// Runs a full-text search.
    #[must_use]
    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        self.vault
            .as_ref()
            .map_or_else(Vec::new, |context| context.index.search(query))
    }

    /// Returns quick-switcher matches.
    #[must_use]
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<NoteId> {
        let mut seen = BTreeSet::new();
        self.quick_switch_items(query, limit)
            .into_iter()
            .filter_map(|item| {
                let path = NotePath::parse(item.path.as_str()).ok()?;
                let note = NoteId::from_path(&path);
                seen.insert(note.clone()).then_some(note)
            })
            .collect()
    }

    /// Returns ordered quick-switcher rows for `query`.
    ///
    /// File names and frontmatter aliases are ranked by
    /// [`painit_core::rank_switcher`]; an empty query lists the notes open in
    /// the workspace first. Each row carries the byte ranges to highlight in its
    /// label.
    #[must_use]
    pub fn quick_switch_items(&self, query: &str, limit: usize) -> Vec<SwitcherItem> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        let candidates: Vec<SwitcherCandidate> = context
            .index
            .notes()
            .flat_map(|note| {
                let path = note.path().as_str();
                let mut rows = Vec::with_capacity(note.aliases().len().saturating_add(1));
                rows.push(SwitcherCandidate::file(path));
                rows.extend(
                    note.aliases()
                        .iter()
                        .map(|alias| SwitcherCandidate::alias(path, alias.clone())),
                );
                rows
            })
            .collect();
        let mut seen = BTreeSet::new();
        let mut recent: Vec<String> = self
            .workspace
            .tabs()
            .filter(|tab| seen.insert(tab.note().clone()))
            .map(|tab| tab.note().as_str().to_owned())
            .collect();
        if query.trim().is_empty() {
            for note in context.index.notes() {
                if seen.insert(note.id().clone()) {
                    recent.push(note.path().as_str().to_owned());
                }
            }
        }
        rank_switcher(&candidates, &recent, query, limit)
    }

    /// Runs a full-text query against the prepared [`SearchIndex`].
    ///
    /// The index is rebuilt lazily when the vault index changes, so repeated
    /// keystrokes do not re-fold note bodies.
    #[must_use]
    pub fn search_full_text(&self, query: &FullTextQuery) -> Vec<SearchResult> {
        self.full_text_index()
            .map_or_else(Vec::new, |index| index.search(query))
    }

    /// Returns the prepared full-text index, rebuilding it when stale.
    pub(super) fn full_text_index(&self) -> Option<Ref<'_, SearchIndex>> {
        let context = self.vault.as_ref()?;
        let generation = context.index.generation();
        let stale = {
            let cache = context.search.borrow();
            cache.generation != generation
        };
        if stale {
            let mut prepared = SearchIndex::new();
            for note in context.index.notes() {
                prepared.upsert(
                    SearchDocument::new(
                        note.id().clone(),
                        note.title(),
                        note.path().as_str(),
                        note.content().as_str(),
                    )
                    .with_aliases(note.aliases().to_vec())
                    .with_tags(note.tags().iter().cloned()),
                );
            }
            let mut cache = context.search.borrow_mut();
            cache.index = prepared;
            cache.generation = generation;
        }
        Some(Ref::map(context.search.borrow(), |cache| &cache.index))
    }
    /// Returns known tags and their note counts.
    #[must_use]
    pub fn tags(&self) -> Vec<(String, usize)> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .tags()
                .map(|(tag, count)| (tag.to_owned(), count))
                .collect()
        })
    }

    /// Returns every note path in the active vault.
    #[must_use]
    pub fn note_paths(&self) -> Vec<NotePath> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .notes()
                .map(|note| note.path().clone())
                .collect()
        })
    }

    /// Returns note identifiers carrying a tag.
    #[must_use]
    pub fn notes_with_tag(&self, tag: &str) -> BTreeSet<NoteId> {
        self.vault
            .as_ref()
            .map_or_else(BTreeSet::new, |context| context.index.notes_with_tag(tag))
    }
}
