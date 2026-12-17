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
        if self.graph_current.as_deref() == Some(path.as_str()) {
            return;
        }
        self.graph_current = Some(path.clone());
        for entry in self.graph_views.values() {
            entry
                .entity
                .update(cx, |view, cx| view.set_current(Some(path.clone()), cx));
        }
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
        if !source_changed && missing.is_empty() {
            return;
        }
        let Some(index) = self.session.index() else {
            return;
        };
        let source = GraphSource::capture(index);
        if source_changed {
            for entry in self.graph_views.values() {
                entry
                    .entity
                    .update(cx, |view, cx| view.set_source(source.clone(), cx));
            }
            self.graph_source_key = Some(source_key);
        }
        if missing.is_empty() {
            return;
        }
        let root = self.session.vault_root().map(std::path::Path::to_path_buf);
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
        for (pane_id, tab_id) in missing {
            let entity = cx.new(|cx| {
                crate::graph_view::GraphView::new(
                    cx,
                    source.clone(),
                    root.as_deref(),
                    current.clone(),
                    theme,
                )
            });
            let subscription = cx.subscribe(
                &entity,
                move |this: &mut Self,
                      _entity,
                      event: &crate::graph_view::GraphEvent,
                      cx: &mut Context<Self>| match event {
                    crate::graph_view::GraphEvent::OpenNote(path) => {
                        let _ = this.session.workspace_mut().focus_pane(pane_id);
                        match NotePath::parse(path) {
                            Ok(path) => this.open_note(NoteId::from_path(&path), cx),
                            Err(error) => {
                                this.status = error.to_string();
                                cx.notify();
                            }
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
    }
}
