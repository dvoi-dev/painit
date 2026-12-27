//! Window zoom, always-on-top, and per-vault window state persistence.

use super::*;

/// Debounce before writing the per-vault window state file.
const WINDOW_STATE_SAVE_DELAY: Duration = Duration::from_millis(250);

impl WorkspaceView {
    /// Zooms the vault window in by one half level.
    pub(crate) fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom_level(zoom::stepped(self.zoom_level, 1), cx);
    }

    /// Zooms the vault window out by one half level.
    pub(crate) fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom_level(zoom::stepped(self.zoom_level, -1), cx);
    }

    /// Resets the vault window zoom to 100%.
    pub(crate) fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.set_zoom_level(0.0, cx);
    }

    /// Sets the vault window zoom level, re-lays out every window, and saves it.
    pub(super) fn set_zoom_level(&mut self, level: f32, cx: &mut Context<Self>) {
        let level = level.clamp(zoom::MIN_LEVEL, zoom::MAX_LEVEL);
        if (level - self.zoom_level).abs() < f32::EPSILON {
            return;
        }
        self.zoom_level = level;
        self.apply_zoom_to_windows(cx);
        self.status = format!("Zoom {}%", (zoom::factor(level) * 100.0).round());
        if self.session.vault().is_some() {
            self.schedule_window_state_save(cx);
        }
        cx.notify();
    }

    /// Applies the vault zoom level to the main window and every secondary window.
    pub(super) fn apply_zoom_to_windows(&self, cx: &mut Context<Self>) {
        let level = self.zoom_level;
        let main = self.main_window;
        let handles: Vec<_> = self
            .workspace_windows
            .iter()
            .filter_map(|window| window.handle)
            .collect();
        cx.defer(move |cx| {
            if let Some(main) = main {
                let _ = main.update(cx, |_, window, cx| {
                    let _level = zoom::set_level(window, cx, level);
                });
            }
            for handle in handles {
                let _ = handle.update(cx, |_view, window, cx| {
                    let _level = zoom::set_level(window, cx, level);
                });
            }
        });
    }

    pub(super) fn zoom_in_action(
        &mut self,
        _: &ZoomIn,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom_in(cx);
    }

    pub(super) fn zoom_out_action(
        &mut self,
        _: &ZoomOut,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zoom_out(cx);
    }

    pub(super) fn actual_size_action(
        &mut self,
        _: &ActualSize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_zoom(cx);
    }

    pub(super) fn toggle_always_on_top_action(
        &mut self,
        _: &ToggleAlwaysOnTop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = !zoom::always_on_top(window);
        let applied = zoom::set_always_on_top(window, zoom::OnTop::from(on));
        self.status = if !applied {
            "This desktop does not let a window keep itself on top".to_owned()
        } else if on {
            "Window always on top".to_owned()
        } else {
            "Window no longer always on top".to_owned()
        };
        cx.notify();
    }

    /// Returns the state written to the per-vault window state file.
    #[must_use]
    pub(super) fn current_window_state(&self) -> VaultWindowState {
        VaultWindowState {
            zoom: self.zoom_level,
            floating: self
                .workspace_windows
                .iter()
                .map(|window| FloatingWindowState {
                    geometry: window.geometry,
                    maximized: window.maximized,
                    always_on_top: window.always_on_top,
                    layout: workspace_node_value(window.workspace.root()),
                })
                .collect(),
        }
    }

    /// Schedules a debounced write of the per-vault window state.
    pub(super) fn schedule_window_state_save(&mut self, cx: &mut Context<Self>) {
        if self.session.vault().is_none() {
            return;
        }
        self.window_state_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(WINDOW_STATE_SAVE_DELAY)
                .await;
            let _ = this.update(cx, |this, _cx| {
                this.window_state_save_task = None;
                this.save_window_state_now();
            });
        }));
    }

    /// Writes the current per-vault window state without waiting for the debounce.
    pub(super) fn flush_window_state_now(&mut self, cx: &mut Context<Self>) {
        self.window_state_save_task = None;
        self.save_window_state_now();
        let _ = cx;
    }

    /// Writes the current window state through the backend.
    pub(super) fn save_window_state_now(&mut self) {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            return;
        };
        let state = self.current_window_state();
        if let Err(error) = self.backend.save_window_state(&root, &state) {
            tracing::warn!(%error, vault = %root.display(), "could not save window state");
        }
        if !self.workspace_layout_ready {
            return;
        }
        let layout = workspace_node_value(self.session.workspace().root());
        if self.last_saved_workspace_layout.as_ref() == Some(&layout) {
            return;
        }
        let active = self
            .session
            .active_note()
            .map(|note| note.as_str().to_owned());
        match self
            .backend
            .save_workspace_layout(&root, &layout, active.as_deref())
        {
            Ok(Some(document)) => {
                self.session.sync_workspace_document(&document);
                self.last_saved_workspace_layout = Some(layout);
            }
            Ok(None) => self.last_saved_workspace_layout = Some(layout),
            Err(error) => {
                tracing::warn!(%error, vault = %root.display(), "could not save workspace layout");
            }
        }
    }

    /// Updates one secondary window's geometry and saves it.
    pub(crate) fn window_geometry_changed(
        &mut self,
        key: u64,
        geometry: WindowGeometry,
        maximized: WindowFlag,
        cx: &mut Context<Self>,
    ) {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return;
        };
        if window.geometry == Some(geometry) && window.maximized == maximized.is_on() {
            return;
        }
        window.geometry = Some(geometry);
        window.maximized = maximized.is_on();
        self.schedule_window_state_save(cx);
    }

    /// Updates one secondary window's always-on-top flag and saves it.
    pub(crate) fn window_always_on_top_changed(
        &mut self,
        key: u64,
        on: WindowFlag,
        cx: &mut Context<Self>,
    ) {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return;
        };
        if window.always_on_top == on.is_on() {
            return;
        }
        window.always_on_top = on.is_on();
        self.schedule_window_state_save(cx);
    }

    /// Reopens the floating windows recorded for the active vault.
    pub(super) fn restore_floating_windows(
        &mut self,
        floating: &[FloatingWindowState],
        cx: &mut Context<Self>,
    ) {
        for entry in floating {
            let mut workspace = Workspace::new();
            let first = workspace.focused_pane_id();
            if restore_workspace_node(&mut workspace, first, &entry.layout).is_err() {
                continue;
            }
            let had_tabs = workspace.tab_count() > 0;
            let stale: Vec<TabId> = workspace
                .tabs()
                .filter(|tab| {
                    self.session
                        .index()
                        .is_none_or(|index| !index.contains(tab.note()))
                })
                .map(Tab::id)
                .collect();
            for tab in stale {
                let _ = workspace.close_tab(tab);
            }
            let notes: Vec<NoteId> = workspace.tabs().map(|tab| tab.note().clone()).collect();
            for note in notes {
                self.session.ensure_draft(&note);
            }
            // Drop a restored window whose notes no longer exist.
            if had_tabs && workspace.tab_count() == 0 {
                continue;
            }
            self.spawn_workspace_window(
                workspace,
                Some((entry.geometry, entry.maximized, entry.always_on_top)),
                cx,
            );
        }
    }
}

impl WorkspaceView {
    /// Reloads the vault without writing pending edits or drafts.
    pub(super) fn reload_app(&mut self, cx: &mut Context<Self>) {
        if self.block_while_replacing(cx) {
            return;
        }
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            self.status = "Open a vault to reload".to_owned();
            cx.notify();
            return;
        };
        let pinned: Vec<String> = self
            .pinned_tabs
            .iter()
            .filter_map(|tab| self.session.workspace().tab(*tab))
            .map(|tab| tab.note().as_str().to_owned())
            .collect();
        let floating = self.current_window_state().floating;
        self.pending_reload = Some(PendingReload {
            layout: workspace_node_value(self.session.workspace().root()),
            stacked_tabs: self.stacked_tabs,
            pinned,
            left_visible: self.left_visible,
            right_visible: self.right_visible,
            sidebar_tab: self.sidebar_tab,
            search_query: self.search_query.clone(),
            search_folder: self.search_folder.clone(),
            search_sort: self.search_sort,
            note_pane: self.note_pane,
            floating,
            zoom: self.zoom_level,
        });
        self.cancel_autosave();
        self.conflict = None;
        self.pending_conflicts.clear();
        self.dirty_externals.clear();
        self.overlay = Overlay::None;
        self.inline_rename = None;
        self.status = "Reloading without saving…".to_owned();
        self.start_open_vault(root, cx);
        cx.notify();
    }

    pub(super) fn reload_app_action(
        &mut self,
        _: &ReloadApp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_app(cx);
    }

    /// Replaces the main workspace from a saved layout, dropping missing notes.
    pub(super) fn restore_main_workspace_layout(
        &mut self,
        root: &serde_json::Value,
        stacked: WindowFlag,
        pinned: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let mut workspace = Workspace::new();
        let first = workspace.focused_pane_id();
        if restore_workspace_node(&mut workspace, first, root).is_ok() {
            self.drop_unrestorable_tabs(&mut workspace);
            let notes: Vec<NoteId> = workspace.tabs().map(|tab| tab.note().clone()).collect();
            self.graph_views.clear();
            self.graph_source_key = None;
            self.graph_current = None;
            self.session.replace_workspace(workspace);
            for note in notes {
                if !is_graph_view_note(&note) && !is_update_notes_note(&note) {
                    self.session.ensure_draft(&note);
                }
            }
            self.restore_external_views(cx);
        }
        self.stacked_tabs = stacked.is_on();
        self.pinned_tabs.clear();
        for note in pinned {
            if let Ok(note) = NoteId::new(note) {
                self.pinned_tabs
                    .extend(self.session.workspace().find_tabs_by_note(&note));
            }
        }
        self.loaded_note = None;
        self.loaded_tab = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui::{AppContext as _, TestAppContext};
    use painit_core::settings::Hotkeys;

    use super::{CoreCommand, WorkspaceView, core_command_for};
    use crate::backend::{UiBackend, VaultSettings, VaultWindowState};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{EditorSyncMode, Overlay};

    #[test]
    fn window_commands_are_registered() {
        assert_eq!(
            core_command_for("window:zoom-in"),
            Some(CoreCommand::ZoomIn)
        );
        assert_eq!(
            core_command_for("window:zoom-out"),
            Some(CoreCommand::ZoomOut)
        );
        assert_eq!(
            core_command_for("window:reset-zoom"),
            Some(CoreCommand::ResetZoom)
        );
        assert_eq!(
            core_command_for("window:toggle-always-on-top"),
            Some(CoreCommand::ToggleAlwaysOnTop)
        );
        assert_eq!(core_command_for("app:reload"), Some(CoreCommand::ReloadApp));
        assert!(Hotkeys::new().is_empty());
    }

    #[gpui::test]
    fn zoom_commands_update_the_level_and_persist_it(cx: &mut TestAppContext) {
        let (memory, session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
        let backend: Arc<dyn UiBackend> = memory.clone();
        let view = cx.new(|cx| {
            let mut view = WorkspaceView::new(cx, backend);
            view.session = session;
            view
        });
        view.update(cx, WorkspaceView::zoom_in);
        cx.run_until_parked();
        assert!((view.read_with(cx, |view, _| view.zoom_level) - 0.5).abs() < f32::EPSILON);
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        assert!((memory.window_state().zoom - 0.5).abs() < f32::EPSILON);

        view.update(cx, WorkspaceView::zoom_out);
        assert!((view.read_with(cx, |view, _| view.zoom_level)).abs() < f32::EPSILON);

        view.update(cx, WorkspaceView::zoom_in);
        view.update(cx, WorkspaceView::reset_zoom);
        assert!((view.read_with(cx, |view, _| view.zoom_level)).abs() < f32::EPSILON);
    }

    #[gpui::test]
    fn reload_app_discards_unsaved_edits_and_keeps_the_layout(cx: &mut TestAppContext) {
        const NOTE: &str = "note.md";
        const DISK: &str = "# Disk\n";
        let (memory, session) = session_with(&[(NOTE, DISK)], VaultSettings::default());
        memory.disable_watcher();
        let backend: Arc<dyn UiBackend> = memory.clone();
        let note = painit_core::NoteId::new(NOTE).expect("note id");
        let view = cx.new(|cx| {
            let mut view = WorkspaceView::new(cx, backend);
            view.session = session;
            view.overlay = Overlay::None;
            view.pending_focus = None;
            view.session.open_note(note).expect("open note");
            view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
            view
        });
        let editor = view.read_with(cx, |view, _| view.editor.clone());
        editor.update(cx, |editor, cx| {
            editor.set_content("unsaved".to_owned(), cx);
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| view.session.has_dirty_notes()));

        view.update(cx, WorkspaceView::reload_app);
        cx.run_until_parked();
        assert_eq!(memory.note(NOTE).as_deref(), Some(DISK));
        view.read_with(cx, |view, cx| {
            assert_eq!(view.session.workspace().tab_count(), 1);
            assert_eq!(view.editor.read(cx).content(), DISK);
            assert!(!view.session.has_dirty_notes());
        });
    }

    #[gpui::test]
    fn opening_a_vault_restores_its_saved_zoom(cx: &mut TestAppContext) {
        let (memory, _session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
        memory.disable_watcher();
        memory.set_window_state(VaultWindowState {
            zoom: 1.5,
            floating: Vec::new(),
        });
        let backend: Arc<dyn UiBackend> = memory.clone();
        let view = cx.new(|cx| WorkspaceView::new(cx, backend));
        view.update(cx, |view, cx| {
            view.open_initial_vault(std::path::PathBuf::from("/mock-vault"), cx);
        });
        cx.run_until_parked();
        assert!((view.read_with(cx, |view, _| view.zoom_level) - 1.5).abs() < f32::EPSILON);
    }

    #[gpui::test]
    fn floating_window_state_saves_geometry_and_layout(cx: &mut TestAppContext) {
        let (memory, session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
        let backend: Arc<dyn UiBackend> = memory.clone();
        let note = painit_core::NoteId::new("note.md").expect("note id");
        let _view = cx.new(|cx| {
            let mut view = WorkspaceView::new(cx, backend);
            view.session = session;
            let mut workspace = painit_core::Workspace::new();
            let _tab = workspace
                .open_note(note, "Note".to_owned())
                .expect("open note");
            view.workspace_windows
                .push(crate::workspace_view::SecondaryWindow {
                    key: 3,
                    workspace,
                    handle: None,
                    geometry: Some(painit_core::WindowGeometry {
                        x: 40,
                        y: 60,
                        width: 720,
                        height: 520,
                    }),
                    maximized: true,
                    always_on_top: true,
                });
            view.schedule_window_state_save(cx);
            view
        });
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        let state = memory.window_state();
        assert_eq!(state.floating.len(), 1);
        let saved = state.floating.first().expect("a floating window");
        assert_eq!(
            saved.geometry,
            Some(painit_core::WindowGeometry {
                x: 40,
                y: 60,
                width: 720,
                height: 520,
            })
        );
        assert!(saved.maximized);
        assert!(saved.always_on_top);
        assert!(saved.layout.to_string().contains("note.md"));
    }
}
