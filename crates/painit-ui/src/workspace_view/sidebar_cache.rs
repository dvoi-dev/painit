use super::*;

impl WorkspaceView {
    pub(super) fn schedule_search_debounce(&mut self, query: String, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.commit_search_query(query, cx);
            return;
        }
        self.search_debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.search_query = query;
                this.search_debounce_task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn commit_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_debounce_task = None;
        if self.search_query != query {
            self.search_query = query;
            cx.notify();
        }
    }

    pub(super) fn refresh_sidebar_cache(&mut self) {
        let index_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.left_visible {
            match self.sidebar_tab {
                SidebarTab::Files => {
                    let tree_key = FileTreeCacheKey {
                        index: index_key,
                        collapsed_version: self.folder_state_version,
                    };
                    if self.sidebar_cache.file_tree.key != Some(tree_key) {
                        let notes = self
                            .session
                            .note_paths()
                            .into_iter()
                            .map(|path| {
                                let note = NoteId::from_path(&path);
                                let title = self
                                    .session
                                    .index()
                                    .and_then(|index| index.note(&note))
                                    .map_or_else(
                                        || path.file_stem().to_owned(),
                                        |indexed| indexed.title().to_owned(),
                                    );
                                (path, note, title)
                            })
                            .collect::<Vec<_>>();
                        let mut externals = Vec::new();
                        if let Some(index) = self.session.index() {
                            for attachment in index.attachments() {
                                let path = std::path::Path::new(attachment);
                                let Some(kind) = external_kind(path) else {
                                    continue;
                                };
                                let Ok(note) = NoteId::new(attachment.to_owned()) else {
                                    continue;
                                };
                                let title = path.file_stem().map_or_else(
                                    || attachment.to_owned(),
                                    |stem| stem.to_string_lossy().into_owned(),
                                );
                                externals.push((attachment.to_owned(), note, title, kind));
                            }
                        }
                        self.sidebar_cache.file_tree.rows = build_file_tree_rows(
                            notes,
                            externals,
                            &self.created_folders,
                            &self.expanded_folders,
                        );
                        self.sidebar_cache.file_tree.key = Some(tree_key);
                    }
                }
                SidebarTab::Search => {
                    let search_key = SearchCacheKey {
                        index: index_key,
                        query: self.search_query.clone(),
                        tag_filter: self.tag_filter.clone(),
                    };
                    if self.sidebar_cache.search.key.as_ref() != Some(&search_key) {
                        let mut query = FullTextQuery::new(search_key.query.clone()).with_limit(50);
                        if let Some(tag) = &search_key.tag_filter {
                            query = query.with_tag(tag);
                        }
                        self.sidebar_cache.search.hits = self.session.search_full_text(&query);
                        self.sidebar_cache.search.key = Some(search_key);
                    }
                }
                SidebarTab::Tags => {
                    if self.sidebar_cache.tags.key != Some(index_key) {
                        let tags = self.session.tags();
                        self.sidebar_cache.tags.tree = tag_tree(tags.iter().cloned());
                        self.sidebar_cache.tags.tags = tags;
                        self.sidebar_cache.tags.key = Some(index_key);
                    }
                }
                SidebarTab::Bookmarks => {}
            }
        }

        let active = self.session.active_note().cloned();
        match active.as_ref() {
            Some(note) => {
                let key = BacklinkCacheKey {
                    index: index_key,
                    note: note.clone(),
                };
                if self.sidebar_cache.backlinks.key.as_ref() != Some(&key) {
                    if self
                        .sidebar_cache
                        .backlinks
                        .key
                        .as_ref()
                        .map(|key| &key.note)
                        != Some(note)
                    {
                        // A different note lists different rows.
                        self.backlink_selection = None;
                    }
                    self.sidebar_cache.backlinks.backlinks = self.session.backlinks(note);
                    self.sidebar_cache.backlinks.key = Some(key);
                }
                let revision = self.session.note_revision(note);
                let mention_key = MentionCacheKey {
                    index: index_key,
                    note: note.clone(),
                    revision,
                };
                if self.sidebar_cache.mentions.key.as_ref() != Some(&mention_key) {
                    if let Some(index) = self.session.index() {
                        self.sidebar_cache.mentions.incoming = unlinked_incoming(index, note);
                        self.sidebar_cache.mentions.outgoing = unlinked_outgoing(index, note);
                    }
                    self.sidebar_cache.mentions.key = Some(mention_key);
                }
                let stale_document = self
                    .pane_document
                    .as_ref()
                    .is_none_or(|cached| cached.note != *note || cached.revision != revision);
                if stale_document && let Some(content) = self.session.note_content(note) {
                    let title = self
                        .session
                        .note_title(note)
                        .unwrap_or_else(|| note.as_str());
                    let document = painit_core::Document::parse(content, title);
                    self.pane_document = Some(PaneDocument {
                        note: note.clone(),
                        revision,
                        rows: property_rows(&document.frontmatter),
                        outline: outline(&document),
                    });
                }
            }
            None => {
                self.sidebar_cache.backlinks.key = None;
                self.sidebar_cache.backlinks.backlinks.clear();
                self.sidebar_cache.mentions.key = None;
                self.sidebar_cache.mentions.incoming = MentionSection::default();
                self.sidebar_cache.mentions.outgoing.clear();
                self.pane_document = None;
            }
        }
    }

    pub(super) fn refresh_preview_cache(&mut self) {
        self.preview_cache
            .retain(|note, _| self.session.note_revision(note) != 0);
        let mut visible_notes = Vec::new();
        collect_preview_notes(self.session.workspace(), &mut visible_notes);
        for note in visible_notes {
            let revision = self.session.note_revision(&note);
            if revision == 0 {
                continue;
            }
            let needs_parse = self
                .preview_cache
                .get(&note)
                .is_none_or(|cached| cached.revision != revision);
            if needs_parse && let Some(content) = self.session.note_content(&note) {
                let parsed = parse_markdown(content);
                self.preview_cache
                    .insert(note, CachedPreview { revision, parsed });
            }
        }
    }
}
