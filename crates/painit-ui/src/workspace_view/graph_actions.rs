use super::*;

use painit_core::graph::GraphSource;

impl WorkspaceView {
    /// Opens the graph view as a regular workspace tab, or activates the
    /// existing graph tab in the focused pane.
    pub(super) fn open_graph(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.index().is_none() {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        }
        self.session.ensure_all_bodies_loaded();
        if let Some(active) = self.session.active_note().cloned() {
            self.update_graph_current(&active, cx);
        }
        let Ok(note) = NoteId::new(GRAPH_VIEW_NOTE_ID) else {
            self.status = "Graph view identifier is invalid".to_owned();
            cx.notify();
            return;
        };
        match self
            .session
            .workspace_mut()
            .open_note(note, GRAPH_VIEW_TITLE)
        {
            Ok(_tab) => {
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(FocusTarget::Graph);
                self.status = "Graph view opened".to_owned();
            }
            Err(error) => {
                self.status = error.to_string();
            }
        }
        cx.notify();
    }

    pub(super) fn open_graph_action(
        &mut self,
        _: &OpenGraph,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_graph(cx);
    }

    pub(super) fn open_local_graph(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.index().is_none() {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        }
        self.session.ensure_all_bodies_loaded();
        if let Some(active) = self.session.active_note().cloned()
            && !is_graph_view_note(&active)
        {
            self.update_graph_current(&active, cx);
        }
        self.open_graph(cx);
        self.ensure_graph_views(cx);
        if let Some(entity) = self.focused_graph_entity() {
            entity.update(cx, |view, cx| view.set_local_mode(true, cx));
            self.status = "Local graph opened".to_owned();
        } else {
            self.status = "Could not open the local graph".to_owned();
        }
        cx.notify();
    }

    pub(super) fn animate_graph(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.index().is_none() {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        }
        self.session.ensure_all_bodies_loaded();
        if !self.active_is_graph() {
            self.open_graph(cx);
        }
        self.ensure_graph_views(cx);
        if let Some(entity) = self.focused_graph_entity() {
            entity.update(cx, crate::graph_view::GraphView::start_timelapse);
            self.status = "Graph timelapse started".to_owned();
        } else {
            self.status = "Open the graph view to start the timelapse".to_owned();
        }
        cx.notify();
    }

    /// Returns whether the focused workspace tab is the graph view.
    pub(super) fn active_is_graph(&self) -> bool {
        self.session
            .workspace()
            .focused_tab()
            .is_some_and(|tab| is_graph_view_note(tab.note()))
    }

    /// Remembers the note the local graph centres on and updates every graph
    /// tab showing it.
    pub(super) fn update_graph_current(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        let Some(path) = self
            .session
            .note_path(note)
            .map(|path| path.as_str().to_owned())
        else {
            return;
        };
        self.set_graph_current_path(Some(path), cx);
    }

    /// Replaces the local-graph centre and pushes it to every graph tab.
    fn set_graph_current_path(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        if self.graph_current == path {
            return;
        }
        self.graph_current = path.clone();
        for entry in self.graph_views.values() {
            entry
                .entity
                .update(cx, |view, cx| view.set_current(path.clone(), cx));
        }
    }

    /// Follows a note rename or move, so the local graph never centres on the
    /// old path. Every note rename passes here, so a recording follows too.
    pub(super) fn rename_graph_current_note(
        &mut self,
        from: &NoteId,
        to: &NoteId,
        cx: &mut Context<Self>,
    ) {
        self.audio.rename(from, to);
        let to_path = self
            .session
            .note_path(to)
            .map_or_else(|| to.as_str().to_owned(), |path| path.as_str().to_owned());
        let next = self
            .graph_current
            .as_deref()
            .map(|path| renamed_graph_path(path, from.as_str(), &to_path));
        self.set_graph_current_path(next, cx);
    }

    /// Clears the local-graph centre when its note was deleted.
    pub(super) fn remove_graph_current(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        let next = self
            .graph_current
            .as_deref()
            .and_then(|path| cleared_graph_path(path, note.as_str()));
        self.set_graph_current_path(next, cx);
    }

    /// Clears the local-graph centre when its note's folder was deleted.
    pub(super) fn remove_graph_current_folder(&mut self, prefix: &str, cx: &mut Context<Self>) {
        let next = self
            .graph_current
            .as_deref()
            .and_then(|path| cleared_graph_folder_path(path, prefix));
        self.set_graph_current_path(next, cx);
    }

    /// Remaps the local-graph centre when its note's folder was renamed.
    pub(super) fn remap_graph_current_folder(
        &mut self,
        from_prefix: &str,
        to_prefix: &str,
        cx: &mut Context<Self>,
    ) {
        let next = self
            .graph_current
            .as_deref()
            .map(|path| remapped_graph_folder_path(path, from_prefix, to_prefix));
        self.set_graph_current_path(next, cx);
    }

    /// The open vault's file creation times, for a graph to read off the UI
    /// thread.
    fn created_lookup(&self) -> Option<crate::graph_view::CreatedLookup> {
        let root = self.session.vault_root()?.to_path_buf();
        let backend = Arc::clone(&self.backend);
        Some(Arc::new(move |path: &str| {
            backend.file_times(&root, path).map(|(_, created)| created)
        }))
    }

    /// Creates a graph entity for every graph tab and keeps its vault
    /// snapshot and theme in sync.
    pub(super) fn ensure_graph_views(&mut self, cx: &mut Context<Self>) {
        let mut wanted: Vec<(PaneId, TabId)> = Vec::new();
        for pane in self.session.workspace().panes() {
            for tab in pane.tabs() {
                if is_graph_view_note(tab.note()) {
                    wanted.push((pane.id(), tab.id()));
                }
            }
        }
        self.graph_views.retain(|key, _| wanted.contains(key));
        if wanted.is_empty() {
            self.graph_source_key = None;
            return;
        }
        let source_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        let source_changed = self.graph_source_key != Some(source_key);
        let missing: Vec<(PaneId, TabId)> = wanted
            .iter()
            .copied()
            .filter(|key| !self.graph_views.contains_key(key))
            .collect();
        self.sync_linked_graph_tabs(cx);
        if !source_changed && missing.is_empty() {
            return;
        }
        let Some(index) = self.session.index() else {
            return;
        };
        let mut source = GraphSource::capture(index);
        source.exclude(|path| self.session.is_excluded(path));
        let stale_current = self.graph_current.as_deref().is_some_and(|current| {
            !source.notes.iter().any(|note| note.path == current)
                && !source.attachments.iter().any(|path| path == current)
        });
        if stale_current {
            self.graph_current = None;
        }
        if source_changed || stale_current {
            for entry in self.graph_views.values() {
                let source = source.clone();
                let lookup = self.created_lookup();
                entry.entity.update(cx, |view, cx| {
                    if stale_current {
                        view.set_current(None, cx);
                    }
                    if source_changed {
                        view.set_source(source, cx);
                    }
                    if let Some(lookup) = lookup {
                        view.load_created_times(lookup, cx);
                    }
                });
            }
        }
        if source_changed {
            self.graph_source_key = Some(source_key);
        }
        if missing.is_empty() {
            return;
        }
        let files = self.session.vault_root().map(|root| self.vault_files(root));
        let current = self.graph_current.clone().or_else(|| {
            self.session
                .workspace()
                .tabs()
                .filter(|tab| !is_graph_view_note(tab.note()))
                .find_map(|tab| {
                    self.session
                        .note_path(tab.note())
                        .map(|path| path.as_str().to_owned())
                })
        });
        if self.graph_current.is_none() {
            self.graph_current.clone_from(&current);
        }
        let theme = self.theme;
        let lookup = self.created_lookup();
        for (pane_id, tab_id) in missing {
            let entity = cx.new(|cx| {
                crate::graph_view::GraphView::new(
                    cx,
                    source.clone(),
                    files.as_ref(),
                    current.clone(),
                    theme,
                )
            });
            if let Some(lookup) = lookup.clone() {
                entity.update(cx, |view, cx| view.load_created_times(lookup, cx));
            }
            let subscription = cx.subscribe(
                &entity,
                move |this: &mut Self,
                      _entity,
                      event: &crate::graph_view::GraphEvent,
                      cx: &mut Context<Self>| match event {
                    crate::graph_view::GraphEvent::OpenNote(path) => {
                        let _ = this.session.workspace_mut().focus_pane(pane_id);
                        match NotePath::parse(path) {
                            Ok(path) => {
                                this.open_note_in_new_tab(NoteId::from_path(&path), cx);
                            }
                            Err(error) => {
                                this.status = error.to_string();
                                cx.notify();
                            }
                        }
                    }
                    crate::graph_view::GraphEvent::HoverNote(path) => {
                        if let Some(path) = path {
                            if let Ok(note) = NoteId::new(path) {
                                this.hover_note(note, None, true, this.pointer_position, cx);
                            }
                        } else {
                            this.page_preview_leave(cx);
                        }
                    }
                    crate::graph_view::GraphEvent::Close => {
                        if let Some(tab) = this.session.workspace().tab(tab_id) {
                            let note = tab.note().clone();
                            this.close_tab(tab_id, &note, cx);
                        }
                    }
                },
            );
            self.graph_views.insert(
                (pane_id, tab_id),
                GraphTabView {
                    entity,
                    _subscription: subscription,
                },
            );
        }
        self.sync_linked_graph_tabs(cx);
    }

    /// The note path a linked graph tab should centre on: the note shown by
    /// another tab in the same link.
    fn linked_graph_note(&self, tab_id: TabId) -> Option<String> {
        let link = self
            .session
            .workspace()
            .tab(tab_id)?
            .link()
            .map(str::to_owned)?;
        for id in self.session.workspace().link_members(&link) {
            if id == tab_id {
                continue;
            }
            let Some(tab) = self.session.workspace().tab(id) else {
                continue;
            };
            if is_graph_view_note(tab.note()) {
                continue;
            }
            if let Some(path) = self.session.note_path(tab.note()) {
                return Some(path.as_str().to_owned());
            }
        }
        None
    }

    /// Pushes each linked graph tab's note to its view and keeps it local.
    fn sync_linked_graph_tabs(&mut self, cx: &mut Context<Self>) {
        let linked: Vec<(TabId, String)> = self
            .graph_views
            .keys()
            .filter_map(|(_, tab_id)| self.linked_graph_note(*tab_id).map(|path| (*tab_id, path)))
            .collect();
        for (tab_id, path) in linked {
            let Some(entry) = self
                .graph_views
                .iter()
                .find(|((_, id), _)| *id == tab_id)
                .map(|(_, entry)| entry.entity.clone())
            else {
                continue;
            };
            entry.update(cx, |view, cx| {
                view.set_current(Some(path), cx);
                view.set_local_mode(true, cx);
            });
        }
    }

    /// The graph entity rendered by the focused pane, when its active tab is
    /// the graph view.
    pub(super) fn focused_graph_entity(&self) -> Option<Entity<crate::graph_view::GraphView>> {
        let workspace = self.session.workspace();
        let pane = workspace.focused_pane()?;
        let tab = pane.active_tab()?;
        if !is_graph_view_note(tab.note()) {
            return None;
        }
        self.graph_views
            .get(&(pane.id(), tab.id()))
            .map(|entry| entry.entity.clone())
    }

    /// Renders one graph tab inside its pane.
    pub(super) fn render_graph_tab(&self, pane_id: PaneId, tab_id: TabId) -> AnyElement {
        let theme = self.theme;
        let Some(entry) = self.graph_views.get(&(pane_id, tab_id)) else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(theme.background)
                .text_color(theme.muted)
                .child("Loading graph…")
                .into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .child(entry.entity.clone())
            .into_any_element()
    }

    /// Drops every graph entity when the workspace or vault is replaced.
    pub(super) fn reset_graph_views(&mut self) {
        self.graph_views.clear();
        self.graph_source_key = None;
        self.graph_current = None;
        self.local_graph_view = None;
        self.local_graph_subscription = None;
        self.local_graph_source_key = None;
    }

    /// Creates or refreshes the right sidebar's local graph entity and keeps it
    /// centred on the active note.
    pub(super) fn ensure_sidebar_local_graph(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.session.index() else {
            return;
        };
        let source_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        let current = self
            .session
            .workspace()
            .focused_tab()
            .filter(|tab| !is_graph_view_note(tab.note()))
            .and_then(|tab| self.session.note_path(tab.note()))
            .map(|path| path.as_str().to_owned())
            .or_else(|| {
                self.session
                    .active_note()
                    .filter(|note| !is_graph_view_note(note))
                    .and_then(|note| self.session.note_path(note))
                    .map(|path| path.as_str().to_owned())
            });
        let source_changed = self.local_graph_source_key != Some(source_key);
        if self.local_graph_view.is_none() || source_changed {
            let mut source = GraphSource::capture(index);
            source.exclude(|path| self.session.is_excluded(path));
            if let Some(entity) = self.local_graph_view.clone() {
                entity.update(cx, |view, cx| view.set_source(source, cx));
            } else {
                let theme = self.theme;
                let entity = cx.new(|cx| {
                    crate::graph_view::GraphView::new(cx, source, None, current.clone(), theme)
                });
                let subscription = cx.subscribe(
                    &entity,
                    move |this: &mut Self,
                          _entity,
                          event: &crate::graph_view::GraphEvent,
                          cx: &mut Context<Self>| match event {
                        crate::graph_view::GraphEvent::OpenNote(path) => {
                            match NotePath::parse(path) {
                                Ok(path) => {
                                    this.open_note(NoteId::from_path(&path), cx);
                                }
                                Err(error) => {
                                    this.status = error.to_string();
                                    cx.notify();
                                }
                            }
                        }
                        crate::graph_view::GraphEvent::HoverNote(path) => {
                            if let Some(path) = path {
                                if let Ok(note) = NoteId::new(path) {
                                    this.hover_note(note, None, true, this.pointer_position, cx);
                                }
                            } else {
                                this.page_preview_leave(cx);
                            }
                        }
                        crate::graph_view::GraphEvent::Close => {
                            this.note_pane = NotePane::Outline;
                            cx.notify();
                        }
                    },
                );
                self.local_graph_view = Some(entity);
                self.local_graph_subscription = Some(subscription);
            }
            if let Some((entity, lookup)) = self.local_graph_view.clone().zip(self.created_lookup())
            {
                entity.update(cx, |view, cx| view.load_created_times(lookup, cx));
            }
            self.local_graph_source_key = Some(source_key);
        }
        if let (Some(path), Some(entity)) = (current, self.local_graph_view.clone()) {
            entity.update(cx, |view, cx| {
                view.set_current(Some(path), cx);
                view.set_local_mode(true, cx);
            });
        }
    }
}

/// Result of following a note rename for the local-graph centre.
pub(super) fn renamed_graph_path(path: &str, from: &str, to: &str) -> String {
    if path == from {
        to.to_owned()
    } else {
        path.to_owned()
    }
}

/// Result of deleting a note for the local-graph centre.
pub(super) fn cleared_graph_path(path: &str, deleted: &str) -> Option<String> {
    if path == deleted {
        None
    } else {
        Some(path.to_owned())
    }
}

/// Result of deleting a folder for the local-graph centre.
pub(super) fn cleared_graph_folder_path(path: &str, prefix: &str) -> Option<String> {
    if path.starts_with(prefix) {
        None
    } else {
        Some(path.to_owned())
    }
}

/// Result of renaming a folder for the local-graph centre.
pub(super) fn remapped_graph_folder_path(path: &str, from_prefix: &str, to_prefix: &str) -> String {
    match path.strip_prefix(from_prefix) {
        Some(rest) => format!("{to_prefix}{rest}"),
        None => path.to_owned(),
    }
}
