//! Main-window management of secondary workspace windows.
//!
//! The main [`WorkspaceView`] owns every secondary window's [`Workspace`]
//! layout and the shared session. This module exposes the callbacks the
//! secondary window views use through a [`WeakEntity`], plus the sync, close,
//! rename, and tab-move operations the main window drives.

use super::tab_actions::{LinkDestination, is_web_link};
use super::*;

use crate::popout::PopoutSaveOutcome;

use crate::workspace_window::{
    DirtyFlag, WindowLayoutState, WindowMoveOutcome, WindowMoveTarget, WindowPaneState,
    WindowSwitcherRow, WindowTabCloseOutcome, WindowTabState, WindowTargetChoice,
    WorkspaceWindowPlacement, WorkspaceWindowState,
};

/// Whether `handle` still names an open window.
///
/// Updating a window also fails while that window handles an event of its own,
/// so a failed update alone does not mean it was closed.
pub(super) fn window_is_open(handle: gpui::AnyWindowHandle, cx: &gpui::App) -> bool {
    cx.windows()
        .iter()
        .any(|open| open.window_id() == handle.window_id())
}

impl WorkspaceView {
    fn note_open_in_main(&self, note: &NoteId) -> bool {
        self.session
            .workspace()
            .find_tabs_by_note(note)
            .into_iter()
            .next()
            .is_some()
    }

    /// Returns whether any secondary window shows `note`.
    pub(super) fn note_open_in_windows(&self, note: &NoteId) -> bool {
        self.workspace_windows
            .iter()
            .any(|window| !window.workspace.find_tabs_by_note(note).is_empty())
    }

    fn note_open_outside_window(&self, key: u64, note: &NoteId) -> bool {
        self.note_open_in_main(note)
            || self.has_open_popout(note)
            || self
                .workspace_windows
                .iter()
                .filter(|window| window.key != key)
                .any(|window| !window.workspace.find_tabs_by_note(note).is_empty())
    }

    fn note_open_anywhere(&self, note: &NoteId) -> bool {
        self.note_open_in_main(note)
            || self.has_open_popout(note)
            || self.note_open_in_windows(note)
    }

    fn build_pane_state(pane: &Pane, session: &Session) -> WindowPaneState {
        let tabs: Vec<WindowTabState> = pane
            .tabs()
            .iter()
            .map(|tab| WindowTabState {
                id: tab.id(),
                note: tab.note().clone(),
                title: session
                    .note_title(tab.note())
                    .map_or_else(|| tab.title().to_owned(), ToOwned::to_owned),
                dirty: session.is_dirty(tab.note()),
                view: tab.view(),
            })
            .collect();
        let active = pane.active_tab_id();
        let active_tab = pane.active_tab();
        let active_note = active_tab.map(|tab| tab.note().clone());
        let active_title = active_note.as_ref().map_or_else(String::new, |note| {
            session
                .note_title(note)
                .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned)
        });
        let active_content = active_note.as_ref().map(|note| {
            session
                .note_content(note)
                .or_else(|| session.saved_content(note))
                .unwrap_or_default()
                .to_owned()
        });
        let active_dirty = active_note
            .as_ref()
            .is_some_and(|note| session.is_dirty(note));
        let active_view = active_tab.map_or(ViewMode::Source, Tab::view);
        WindowPaneState {
            id: pane.id(),
            tabs,
            active,
            active_note,
            active_title,
            active_content,
            active_dirty,
            active_view,
        }
    }

    fn build_layout_state(node: &PaneNode, session: &Session) -> WindowLayoutState {
        match node {
            PaneNode::Leaf(pane) => WindowLayoutState::Leaf(Self::build_pane_state(pane, session)),
            PaneNode::Split(split) => WindowLayoutState::Split {
                direction: split.direction,
                ratio_basis_points: split.ratio_basis_points,
                first: Box::new(Self::build_layout_state(&split.first, session)),
                second: Box::new(Self::build_layout_state(&split.second, session)),
            },
        }
    }

    fn window_label(key: u64) -> String {
        format!("window {}", key + 1)
    }

    /// Builds the state snapshot pushed to a secondary window.
    pub(crate) fn window_state(&self, key: u64) -> Option<WorkspaceWindowState> {
        let window = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)?;
        let root = Self::build_layout_state(window.workspace.root(), &self.session);
        let focused_pane = window.workspace.focused_pane_id();
        let title = match &root {
            WindowLayoutState::Leaf(pane) => pane.active_title.clone(),
            WindowLayoutState::Split { .. } => {
                Self::find_active_title(&root, focused_pane).unwrap_or_default()
            }
        };
        let move_targets = std::iter::once(WindowTargetChoice {
            target: WindowMoveTarget::Main,
            label: "main window".to_owned(),
        })
        .chain(
            self.workspace_windows
                .iter()
                .filter(|other| other.key != key)
                .map(|other| WindowTargetChoice {
                    target: WindowMoveTarget::Secondary(other.key),
                    label: Self::window_label(other.key),
                }),
        )
        .collect();
        let mut closing_unsaved: Vec<NoteId> = Vec::new();
        let mut tabs = Vec::new();
        collect_layout_tabs(&root, &mut tabs);
        for tab in tabs {
            if tab.dirty
                && !closing_unsaved.contains(&tab.note)
                && !self.note_open_outside_window(key, &tab.note)
            {
                closing_unsaved.push(tab.note.clone());
            }
        }
        Some(WorkspaceWindowState {
            key,
            title,
            focused_pane,
            root,
            move_targets,
            closing_unsaved,
        })
    }

    fn find_active_title(node: &WindowLayoutState, focused: PaneId) -> Option<String> {
        match node {
            WindowLayoutState::Leaf(pane) => (pane.id == focused)
                .then(|| pane.active_title.clone())
                .filter(|title| !title.is_empty()),
            WindowLayoutState::Split { first, second, .. } => {
                Self::find_active_title(first, focused)
                    .or_else(|| Self::find_active_title(second, focused))
            }
        }
    }

    fn window_expects_note(&self, key: u64, note: &NoteId) -> bool {
        self.workspace_windows
            .iter()
            .find(|window| window.key == key)
            .is_some_and(|window| !window.workspace.find_tabs_by_note(note).is_empty())
    }

    fn mark_window_tabs_dirty(&mut self, note: &NoteId, dirty: DirtyFlag) {
        let modified = dirty == DirtyFlag::Modified;
        for window in &mut self.workspace_windows {
            let tabs: Vec<TabId> = window
                .workspace
                .tabs()
                .filter(|tab| tab.note() == note)
                .map(Tab::id)
                .collect();
            for tab_id in tabs {
                if let Some(tab) = window.workspace.tab_mut(tab_id) {
                    if modified {
                        tab.mark_modified();
                    } else {
                        tab.mark_clean();
                    }
                }
            }
        }
    }

    pub(super) fn spawn_workspace_window(
        &mut self,
        workspace: Workspace,
        restored: Option<(Option<WindowGeometry>, bool, bool)>,
        cx: &mut Context<Self>,
    ) {
        let key = self.next_window_key;
        self.next_window_key = self.next_window_key.wrapping_add(1).max(1);
        let (geometry, maximized, always_on_top) = restored.unwrap_or((None, false, false));
        self.workspace_windows.push(SecondaryWindow {
            key,
            workspace,
            handle: None,
            geometry,
            maximized,
            always_on_top,
        });
        let Some(state) = self.window_state(key) else {
            return;
        };
        let config = self.secondary_editor_config();
        let vault_epoch = self.session.cache_key().vault_epoch;
        let workspace = cx.weak_entity();
        let placement = WorkspaceWindowPlacement {
            geometry,
            maximized,
            always_on_top,
            zoom: self.zoom_level,
        };
        cx.defer(move |cx| {
            crate::workspace_window::open_workspace_window(
                cx,
                workspace,
                key,
                state,
                config,
                vault_epoch,
                placement,
            );
        });
        self.schedule_window_state_save(cx);
        cx.notify();
    }

    /// Opens an empty secondary workspace window.
    pub(super) fn open_new_workspace_window(&mut self, cx: &mut Context<Self>) {
        if self.session.vault().is_none() {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        }
        self.spawn_workspace_window(Workspace::new(), None, cx);
        self.status = "Opened a new window".to_owned();
        cx.notify();
    }

    pub(crate) fn register_workspace_window(
        &mut self,
        key: u64,
        vault_epoch: u64,
        handle: gpui::WindowHandle<crate::workspace_window::WorkspaceWindowView>,
        cx: &mut Context<Self>,
    ) -> Result<(), ()> {
        if self.session.cache_key().vault_epoch != vault_epoch {
            return Err(());
        }
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return Err(());
        };
        if window.handle.is_some() {
            return Err(());
        }
        window.handle = Some(handle);
        let Some(state) = self.window_state(key) else {
            return Err(());
        };
        let config = self.secondary_editor_config();
        let geometry = handle
            .update(cx, |view, window, cx| {
                view.apply_state(state, cx);
                view.apply_editor_config(config, cx);
                (
                    crate::workspace_window::window_geometry(window),
                    window.is_maximized(),
                )
            })
            .ok();
        if let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
            && let Some((geometry, maximized)) = geometry
        {
            window.geometry = Some(geometry);
            window.maximized = maximized;
        }
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_open_failed(
        &mut self,
        key: u64,
        vault_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        if self.session.cache_key().vault_epoch != vault_epoch {
            return;
        }
        self.workspace_windows.retain(|window| window.key != key);
        self.status = "Could not open the new window".to_owned();
        cx.notify();
    }

    /// Records that a secondary window closed on its own.
    pub(crate) fn window_closed(&mut self, key: u64, cx: &mut Context<Self>) {
        let found = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
            .map(|window| {
                let mut notes = Vec::new();
                for tab in window.workspace.tabs() {
                    if !notes.iter().any(|note: &NoteId| note == tab.note()) {
                        notes.push(tab.note().clone());
                    }
                }
                notes
            });
        let Some(notes) = found else {
            return;
        };
        self.workspace_windows.retain(|window| window.key != key);
        for note in notes {
            if !self.note_open_anywhere(&note) && !self.session.is_dirty(&note) {
                self.session.forget_draft(&note);
            }
        }
        self.schedule_window_state_save(cx);
        cx.notify();
    }

    /// Mirrors an edit made in a secondary window into the shared draft.
    pub(crate) fn window_content_changed(
        &mut self,
        key: u64,
        note: &NoteId,
        content: String,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !self.window_expects_note(key, note) {
            return Err("The note is no longer open in this window".to_owned());
        }
        let modified = self.session.set_note_content(note, content.clone());
        self.mark_window_tabs_dirty(note, DirtyFlag::from(modified));
        if self.loaded_note.as_ref() == Some(note) {
            self.sync_loaded_editor_content(&content, cx);
        }
        if self.session.active_note() == Some(note) {
            let next_status = if modified {
                "Unsaved changes"
            } else {
                self.session.status()
            };
            if self.status != next_status {
                self.status = next_status.to_owned();
            }
        }
        if modified {
            self.schedule_autosave(cx);
        }
        self.sync_popouts_only(cx);
        self.sync_workspace_windows_except(cx, Some(key));
        cx.notify();
        Ok(modified)
    }

    /// Saves a note shown in a secondary window through the shared session.
    pub(crate) fn window_save_note(
        &mut self,
        key: u64,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> PopoutSaveOutcome {
        if !self.window_expects_note(key, note) {
            return PopoutSaveOutcome::Error(
                "The note is no longer open in this window".to_owned(),
            );
        }
        self.format_note_for_save(note);
        if let Some(content) = self.session.note_content(note).map(ToOwned::to_owned)
            && self.loaded_note.as_ref() == Some(note)
        {
            self.sync_loaded_editor_content(&content, cx);
        }
        let _snapshotted = self.session.save_recovery_snapshot(note);
        let outcome = match self.session.save_note(note, SaveMode::CheckConflict) {
            Ok(SaveOutcome::Saved(_)) => {
                self.mark_window_tabs_dirty(note, DirtyFlag::Clean);
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
                if !self.has_unsaved_changes() {
                    self.cancel_autosave();
                }
                PopoutSaveOutcome::Saved
            }
            Ok(SaveOutcome::Conflict {
                path,
                kind,
                expected,
                observed,
            }) => {
                let already_queued = self
                    .conflict
                    .as_ref()
                    .is_some_and(|notice| notice.note == *note)
                    || self
                        .pending_conflicts
                        .iter()
                        .any(|notice| notice.note == *note);
                if !already_queued {
                    self.queue_conflict(
                        ConflictNotice {
                            note: note.clone(),
                            path: path.as_str().to_owned(),
                            kind,
                            expected,
                            observed,
                        },
                        cx,
                    );
                }
                let message = match kind {
                    ConflictKind::Modified => {
                        "The note changed on disk. Resolve the conflict in the main window."
                    }
                    ConflictKind::Deleted => {
                        "The note was deleted on disk. Resolve the conflict in the main window."
                    }
                };
                self.status = message.to_owned();
                PopoutSaveOutcome::Conflict(message.to_owned())
            }
            Err(error) => {
                let message = error.to_string();
                self.status = message.clone();
                PopoutSaveOutcome::Error(message)
            }
        };
        self.sync_popouts_only(cx);
        self.sync_workspace_windows_except(cx, Some(key));
        cx.notify();
        outcome
    }

    /// Saves several notes shown in a secondary window, stopping on the first failure.
    pub(crate) fn window_save_notes(
        &mut self,
        key: u64,
        notes: &[NoteId],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        for note in notes {
            if !self.session.is_dirty(note) {
                continue;
            }
            match self.window_save_note(key, note, cx) {
                PopoutSaveOutcome::Saved => {}
                PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) => {
                    return Err(message);
                }
            }
        }
        Ok(())
    }

    /// Discards the shared draft for a note closed from a secondary window.
    pub(crate) fn window_discard_note(&mut self, key: u64, note: &NoteId, cx: &mut Context<Self>) {
        self.session.discard_draft(note);
        self.mark_window_tabs_dirty(note, DirtyFlag::Clean);
        self.note_histories.remove(note);
        self.preview_cache.remove(note);
        let handles: Vec<_> = self
            .workspace_windows
            .iter()
            .filter(|window| window.key != key)
            .filter_map(|window| window.handle)
            .collect();
        for handle in handles {
            let _ = handle.update(cx, |view, _window, cx| {
                view.discard_history(note, cx);
            });
        }
        if self.loaded_note.as_ref() == Some(note) {
            let content = self
                .session
                .note_content(note)
                .map(ToOwned::to_owned)
                .unwrap_or_default();
            self.sync_loaded_editor_content(&content, cx);
        }
        self.sync_popouts_only(cx);
        self.sync_workspace_windows_except(cx, Some(key));
        cx.notify();
    }

    pub(crate) fn window_discard_notes(
        &mut self,
        key: u64,
        notes: &[NoteId],
        cx: &mut Context<Self>,
    ) {
        for note in notes {
            self.window_discard_note(key, note, cx);
        }
    }

    pub(crate) fn window_activate_tab(
        &mut self,
        key: u64,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        window
            .workspace
            .activate_tab(tab)
            .map_err(|error| error.to_string())?;
        self.session.ensure_draft(note);
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_focus_pane(
        &mut self,
        key: u64,
        pane: PaneId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        window
            .workspace
            .focus_pane(pane)
            .map_err(|error| error.to_string())?;
        if let Some(note) = window.workspace.focused_tab().map(|tab| tab.note().clone()) {
            self.session.ensure_draft(&note);
        }
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_toggle_preview(
        &mut self,
        key: u64,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let Some(tab) = window
            .workspace
            .focused_pane()
            .and_then(Pane::active_tab)
            .map(Tab::id)
        else {
            return Ok(());
        };
        if let Some(tab) = window.workspace.tab_mut(tab) {
            let view = match tab.view() {
                ViewMode::Source => ViewMode::Preview,
                ViewMode::Preview => ViewMode::Source,
            };
            tab.set_view(view);
        }
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_cycle_tab(
        &mut self,
        key: u64,
        direction: TabDirection,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let Some(tab) = window.workspace.adjacent_tab(direction) else {
            return Ok(());
        };
        window
            .workspace
            .activate_tab(tab)
            .map_err(|error| error.to_string())?;
        if let Some(note) = window.workspace.focused_tab().map(|tab| tab.note().clone()) {
            self.session.ensure_draft(&note);
        }
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_split(
        &mut self,
        key: u64,
        axis: SplitAxis,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(index) = self
            .workspace_windows
            .iter()
            .position(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let note = self
            .workspace_windows
            .get(index)
            .and_then(|window| window.workspace.focused_tab())
            .map(|tab| tab.note().clone());
        let note = match note {
            Some(note) if !window_note_is_markdown(&note) => {
                return Err("Only Markdown notes can be edited in another window".to_owned());
            }
            other => other,
        };
        let title = note.as_ref().map(|note| {
            self.session
                .note_title(note)
                .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned)
        });
        let Some(window) = self.workspace_windows.get_mut(index) else {
            return Err("The window is no longer open".to_owned());
        };
        let opened = window.workspace.split(axis, note.clone().zip(title));
        match opened {
            Ok(_pane) => {
                if let Some(note) = &note {
                    self.session.ensure_draft(note);
                }
                self.schedule_window_state_save(cx);
                cx.notify();
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn window_open_note(
        &mut self,
        key: u64,
        note: NoteId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let index = self
            .workspace_windows
            .iter()
            .position(|window| window.key == key)
            .ok_or_else(|| "The window is no longer open".to_owned())?;
        if self.session.index().is_none() {
            return Err("Open a vault first".to_owned());
        }
        if self
            .session
            .index()
            .is_none_or(|index| !index.contains(&note))
        {
            return Err("The note is no longer in the vault".to_owned());
        }
        if !window_note_is_markdown(&note) {
            return Err("This view opens in the main window".to_owned());
        }
        let title = self
            .session
            .note_title(&note)
            .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned);
        self.session.ensure_draft(&note);
        let Some(window) = self.workspace_windows.get_mut(index) else {
            return Err("The window is no longer open".to_owned());
        };
        let tab = window
            .workspace
            .navigate_note(note, title)
            .map_err(|error| error.to_string())?;
        let default_view = if self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.default_view_mode.as_deref())
            == Some("preview")
        {
            ViewMode::Preview
        } else {
            ViewMode::Source
        };
        if let Some(tab) = window.workspace.tab_mut(tab) {
            tab.set_view(default_view);
        }
        self.schedule_window_state_save(cx);
        cx.notify();
        Ok(())
    }

    pub(crate) fn window_open_link(
        &mut self,
        key: u64,
        target: String,
        cx: &mut Context<Self>,
    ) -> Result<Option<u32>, String> {
        let target = target.trim();
        if let Some(task) = crate::preview::task_toggle(target) {
            return match task.embedded {
                Some(path) => self.toggle_embedded_task(path, task.line, cx),
                None => self.window_toggle_task_line(key, task.line, cx),
            }
            .map(|()| None);
        }
        if is_web_link(target) {
            cx.open_url(target);
            return Ok(None);
        }
        let source = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
            .and_then(|window| window.workspace.focused_tab())
            .map(|tab| tab.note().clone());
        match self.link_destination(target, source.as_ref()) {
            LinkDestination::Nowhere => Ok(None),
            LinkDestination::Note { note, subpath } => {
                self.window_open_note(key, note.clone(), cx)?;
                let Some(subpath) = subpath else {
                    return Ok(None);
                };
                let line = self
                    .session
                    .note_content(&note)
                    .and_then(|content| subpath_line(content, &subpath))
                    .ok_or_else(|| format!("Subpath not found: {subpath}"))?;
                if let Some(tab) = self
                    .workspace_windows
                    .iter_mut()
                    .find(|window| window.key == key)
                    .and_then(|window| {
                        let tab = window.workspace.focused_tab()?.id();
                        window.workspace.tab_mut(tab)
                    })
                {
                    tab.set_view(ViewMode::Source);
                }
                Ok(Some(line))
            }
            LinkDestination::File(_) => Err("This view opens in the main window".to_owned()),
            LinkDestination::Missing(name) => Err(format!("No note matches [[{name}]]")),
        }
    }

    fn window_toggle_task_line(
        &mut self,
        key: u64,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let note = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
            .and_then(|window| window.workspace.focused_tab())
            .map(|tab| tab.note().clone())
            .ok_or_else(|| "No note is open in this window".to_owned())?;
        let content = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .map(ToOwned::to_owned)
            .ok_or_else(|| "The note has no open draft".to_owned())?;
        let updated =
            with_toggled_task(&content, line).ok_or_else(|| format!("No task on line {line}"))?;
        let modified = self.session.set_note_content(&note, updated);
        self.mark_window_tabs_dirty(&note, DirtyFlag::from(modified));
        if self.loaded_note.as_ref() == Some(&note)
            && let Some(content) = self.session.note_content(&note).map(ToOwned::to_owned)
        {
            self.sync_loaded_editor_content(&content, cx);
        }
        match self.window_save_note(key, &note, cx) {
            PopoutSaveOutcome::Saved => Ok(()),
            PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) => {
                Err(message)
            }
        }
    }

    pub(crate) fn window_switcher_rows(&self, key: u64, query: &str) -> Vec<WindowSwitcherRow> {
        let Some(window) = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
        else {
            return Vec::new();
        };
        let mut open: Vec<NoteId> = Vec::new();
        for tab in window.workspace.tabs() {
            if !open.iter().any(|note| note == tab.note()) {
                open.push(tab.note().clone());
            }
        }
        self.session
            .quick_switch_items_with_open(&open, query, 40)
            .into_iter()
            .filter_map(|item| {
                let path = NotePath::parse(item.path.as_str()).ok()?;
                let note = NoteId::from_path(&path);
                window_note_is_markdown(&note).then_some(WindowSwitcherRow {
                    note,
                    title: item.label,
                    path: item.path,
                    ranges: item.ranges,
                })
            })
            .collect()
    }

    pub(crate) fn window_close_tab(
        &mut self,
        key: u64,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> Result<WindowTabCloseOutcome, String> {
        let Some(window) = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let actual_note = window
            .workspace
            .tab(tab)
            .map(|tab| tab.note().clone())
            .unwrap_or_else(|| note.clone());
        let last_copy = window.workspace.find_tabs_by_note(&actual_note).len() <= 1;
        let dirty = self.session.is_dirty(&actual_note);
        if dirty && last_copy && !self.note_open_outside_window(key, &actual_note) {
            match self.window_save_note(key, &actual_note, cx) {
                PopoutSaveOutcome::Saved => {}
                PopoutSaveOutcome::Conflict(_) | PopoutSaveOutcome::Error(_) => {
                    return Ok(WindowTabCloseOutcome::NeedsConfirmation);
                }
            }
        }
        let index = self
            .workspace_windows
            .iter()
            .position(|window| window.key == key)
            .ok_or_else(|| "The window is no longer open".to_owned())?;
        let empty = {
            let Some(window) = self.workspace_windows.get_mut(index) else {
                return Err("The window is no longer open".to_owned());
            };
            window
                .workspace
                .close_tab(tab)
                .map_err(|error| error.to_string())?;
            window.workspace.tab_count() == 0
        };
        if empty {
            self.workspace_windows.remove(index);
            self.schedule_window_state_save(cx);
            self.push_window_states(cx, None);
            cx.notify();
            return Ok(WindowTabCloseOutcome::Closed {
                window_closed: true,
            });
        }
        if !self.note_open_anywhere(&actual_note) {
            self.session.forget_draft(&actual_note);
        }
        self.schedule_window_state_save(cx);
        self.push_window_states(cx, None);
        cx.notify();
        Ok(WindowTabCloseOutcome::Closed {
            window_closed: false,
        })
    }

    pub(crate) fn window_close_tab_force(
        &mut self,
        key: u64,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(index) = self
            .workspace_windows
            .iter()
            .position(|window| window.key == key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let actual_note = self
            .workspace_windows
            .get(index)
            .and_then(|window| window.workspace.tab(tab))
            .map(|tab| tab.note().clone())
            .unwrap_or_else(|| note.clone());
        let empty = {
            let Some(window) = self.workspace_windows.get_mut(index) else {
                return Err("The window is no longer open".to_owned());
            };
            window
                .workspace
                .close_tab(tab)
                .map_err(|error| error.to_string())?;
            window.workspace.tab_count() == 0
        };
        if empty {
            self.workspace_windows.remove(index);
            self.schedule_window_state_save(cx);
            self.push_window_states(cx, None);
            cx.notify();
            return Ok(true);
        }
        if !self.note_open_anywhere(&actual_note) {
            self.session.forget_draft(&actual_note);
        }
        self.schedule_window_state_save(cx);
        self.push_window_states(cx, None);
        cx.notify();
        Ok(false)
    }

    pub(crate) fn window_move_tab(
        &mut self,
        source_key: u64,
        tab: TabId,
        target: WindowMoveTarget,
        cx: &mut Context<Self>,
    ) -> Result<WindowMoveOutcome, String> {
        if target == WindowMoveTarget::Secondary(source_key) {
            return Err("The tab is already in this window".to_owned());
        }
        let Some(source_index) = self
            .workspace_windows
            .iter()
            .position(|window| window.key == source_key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let note = self
            .workspace_windows
            .get(source_index)
            .and_then(|window| window.workspace.tab(tab))
            .map(|tab| tab.note().clone())
            .ok_or_else(|| "The tab no longer exists".to_owned())?;
        if !window_note_is_markdown(&note) {
            return Err("Only Markdown notes can move between windows".to_owned());
        }
        if let WindowMoveTarget::Secondary(target_key) = target
            && !self
                .workspace_windows
                .iter()
                .any(|window| window.key == target_key)
        {
            return Err("The target window is no longer open".to_owned());
        }
        let (detached, source_closed) = {
            let Some(source) = self.workspace_windows.get_mut(source_index) else {
                return Err("The window is no longer open".to_owned());
            };
            let detached = source
                .workspace
                .close_tab(tab)
                .map_err(|error| error.to_string())?;
            let source_closed = source.workspace.tab_count() == 0;
            (detached, source_closed)
        };
        let attached = match target {
            WindowMoveTarget::Main => {
                self.session.ensure_draft(&note);
                let dirty = self.session.is_dirty(&note);
                let result = self
                    .session
                    .workspace_mut()
                    .attach_tab(detached.clone(), None)
                    .map_err(|error| error.to_string());
                match result {
                    Ok(tab_id) => {
                        if let Some(tab) = self.session.workspace_mut().tab_mut(tab_id) {
                            if dirty {
                                tab.mark_modified();
                            } else {
                                tab.mark_clean();
                            }
                        }
                        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            WindowMoveTarget::Secondary(target_key) => {
                self.session.ensure_draft(&note);
                let dirty = self.session.is_dirty(&note);
                let Some(target_window) = self
                    .workspace_windows
                    .iter_mut()
                    .find(|window| window.key == target_key)
                else {
                    return Err("The target window is no longer open".to_owned());
                };
                let result = target_window
                    .workspace
                    .attach_tab(detached.clone(), None)
                    .map_err(|error| error.to_string());
                match result {
                    Ok(tab_id) => {
                        if let Some(tab) = target_window.workspace.tab_mut(tab_id) {
                            if dirty {
                                tab.mark_modified();
                            } else {
                                tab.mark_clean();
                            }
                        }
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
        };
        if let Err(error) = attached {
            if let Some(source) = self.workspace_windows.get_mut(source_index) {
                let _ = source.workspace.attach_tab(detached, None);
            }
            return Err(error);
        }
        if source_closed {
            self.workspace_windows.remove(source_index);
        }
        self.schedule_window_state_save(cx);
        self.push_window_states(cx, Some(source_key));
        self.status = match target {
            WindowMoveTarget::Main => "Moved tab to the main window".to_owned(),
            WindowMoveTarget::Secondary(_) => "Moved tab to another window".to_owned(),
        };
        cx.notify();
        Ok(WindowMoveOutcome::Moved { source_closed })
    }

    pub(crate) fn window_move_tab_to_new_window(
        &mut self,
        source_key: u64,
        tab: TabId,
        cx: &mut Context<Self>,
    ) -> Result<WindowMoveOutcome, String> {
        let Some(source_index) = self
            .workspace_windows
            .iter()
            .position(|window| window.key == source_key)
        else {
            return Err("The window is no longer open".to_owned());
        };
        let note = self
            .workspace_windows
            .get(source_index)
            .and_then(|window| window.workspace.tab(tab))
            .map(|tab| tab.note().clone())
            .ok_or_else(|| "The tab no longer exists".to_owned())?;
        if !window_note_is_markdown(&note) {
            return Err("Only Markdown notes can move between windows".to_owned());
        }
        let (detached, source_closed) = {
            let Some(source) = self.workspace_windows.get_mut(source_index) else {
                return Err("The window is no longer open".to_owned());
            };
            let detached = source
                .workspace
                .close_tab(tab)
                .map_err(|error| error.to_string())?;
            let source_closed = source.workspace.tab_count() == 0;
            (detached, source_closed)
        };
        let mut workspace = Workspace::new();
        if let Err(error) = workspace.attach_tab(detached.clone(), None) {
            if let Some(source) = self.workspace_windows.get_mut(source_index) {
                let _ = source.workspace.attach_tab(detached, None);
            }
            return Err(error.to_string());
        }
        if source_closed {
            self.workspace_windows.remove(source_index);
        }
        self.spawn_workspace_window(workspace, None, cx);
        self.push_window_states(cx, Some(source_key));
        self.status = "Moved tab to a new window".to_owned();
        cx.notify();
        Ok(WindowMoveOutcome::Moved { source_closed })
    }

    fn detach_main_tab(
        &mut self,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> Result<Tab, String> {
        if !window_note_is_markdown(note) {
            return Err("Only Markdown notes can move between windows".to_owned());
        }
        let was_active = self.loaded_tab == Some(tab);
        if was_active {
            self.commit_active_preedit(cx);
        }
        let closed_kind = if was_active {
            ClosedTabKind::Active
        } else {
            ClosedTabKind::Background
        };
        let removed = self
            .session
            .workspace_mut()
            .close_tab(tab)
            .map_err(|error| error.to_string())?;
        self.pinned_tabs.remove(&tab);
        self.finish_close_tab(note, closed_kind, cx);
        Ok(removed)
    }

    pub(super) fn move_main_tab_to_new_window(
        &mut self,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) {
        let detached = match self.detach_main_tab(tab, note, cx) {
            Ok(tab) => tab,
            Err(message) => {
                self.status = message;
                cx.notify();
                return;
            }
        };
        let mut workspace = Workspace::new();
        if let Err(error) = workspace.attach_tab(detached, None) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.session.ensure_draft(note);
        self.spawn_workspace_window(workspace, None, cx);
        self.status = "Moved tab to a new window".to_owned();
        cx.notify();
    }

    pub(super) fn move_active_tab_to_new_window(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.session.workspace().focused_tab().cloned() else {
            self.status = "No tab is open".to_owned();
            cx.notify();
            return;
        };
        let note = tab.note().clone();
        self.move_main_tab_to_new_window(tab.id(), &note, cx);
    }

    pub(super) fn move_main_tab_to_window(
        &mut self,
        tab: TabId,
        note: &NoteId,
        target_key: u64,
        cx: &mut Context<Self>,
    ) {
        if !self
            .workspace_windows
            .iter()
            .any(|window| window.key == target_key)
        {
            self.status = "The target window is no longer open".to_owned();
            cx.notify();
            return;
        }
        let detached = match self.detach_main_tab(tab, note, cx) {
            Ok(tab) => tab,
            Err(message) => {
                self.status = message;
                cx.notify();
                return;
            }
        };
        let Some(target_window) = self
            .workspace_windows
            .iter_mut()
            .find(|window| window.key == target_key)
        else {
            self.status = "The target window is no longer open".to_owned();
            cx.notify();
            return;
        };
        if let Err(error) = target_window.workspace.attach_tab(detached, None) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.session.ensure_draft(note);
        self.schedule_window_state_save(cx);
        self.sync_workspace_windows_except(cx, None);
        self.status = "Moved tab to another window".to_owned();
        cx.notify();
    }

    /// Rebuilds every secondary window's layout state after a session change.
    pub(super) fn sync_workspace_windows_from_session(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<u64> = self
            .workspace_windows
            .iter()
            .map(|window| window.key)
            .collect();
        let mut remove_keys = Vec::new();
        let mut close_handles = Vec::new();
        for key in keys {
            let Some(index) = self
                .workspace_windows
                .iter()
                .position(|window| window.key == key)
            else {
                continue;
            };
            let (had_tabs, stale) = {
                let Some(window) = self.workspace_windows.get(index) else {
                    continue;
                };
                let had_tabs = window.workspace.tab_count() > 0;
                let stale: Vec<TabId> = window
                    .workspace
                    .tabs()
                    .filter(|tab| {
                        self.session
                            .index()
                            .is_none_or(|vault| !vault.contains(tab.note()))
                    })
                    .map(Tab::id)
                    .collect();
                (had_tabs, stale)
            };
            for tab in stale {
                if let Some(window) = self.workspace_windows.get_mut(index) {
                    let _ = window.workspace.close_tab(tab);
                }
            }
            let (empty, updates) = {
                let Some(window) = self.workspace_windows.get(index) else {
                    continue;
                };
                let empty = had_tabs && window.workspace.tab_count() == 0;
                let updates: Vec<(TabId, NoteId)> = window
                    .workspace
                    .tabs()
                    .map(|tab| (tab.id(), tab.note().clone()))
                    .collect();
                (empty, updates)
            };
            if empty {
                if let Some(handle) = self
                    .workspace_windows
                    .get(index)
                    .and_then(|window| window.handle)
                {
                    close_handles.push(handle);
                }
                remove_keys.push(key);
                continue;
            }
            let titled: Vec<(TabId, String, bool)> = updates
                .into_iter()
                .map(|(tab_id, note)| {
                    let title = self
                        .session
                        .note_title(&note)
                        .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned);
                    (tab_id, title, self.session.is_dirty(&note))
                })
                .collect();
            let Some(window) = self.workspace_windows.get_mut(index) else {
                continue;
            };
            for (tab_id, title, dirty) in titled {
                if let Some(tab) = window.workspace.tab_mut(tab_id) {
                    tab.set_title(title);
                    if dirty {
                        tab.mark_modified();
                    } else {
                        tab.mark_clean();
                    }
                }
            }
        }
        if !remove_keys.is_empty() {
            self.workspace_windows
                .retain(|window| !remove_keys.contains(&window.key));
            self.schedule_window_state_save(cx);
        }
        for handle in close_handles {
            let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
        }
        self.push_window_states(cx, None);
    }

    /// Pushes the current state to every secondary window, optionally skipping one.
    pub(super) fn sync_workspace_windows_except(
        &mut self,
        cx: &mut Context<Self>,
        excluded: Option<u64>,
    ) {
        self.push_window_states(cx, excluded);
    }

    fn push_window_states(&mut self, cx: &mut Context<Self>, excluded: Option<u64>) {
        let keys: Vec<u64> = self
            .workspace_windows
            .iter()
            .map(|window| window.key)
            .filter(|key| Some(*key) != excluded)
            .collect();
        self.push_states_to_windows(keys, cx);
    }

    fn push_states_to_windows(&mut self, keys: Vec<u64>, cx: &mut Context<Self>) {
        let mut dead = Vec::new();
        let mut busy = Vec::new();
        for key in keys {
            let Some(state) = self.window_state(key) else {
                continue;
            };
            let Some(handle) = self
                .workspace_windows
                .iter()
                .find(|window| window.key == key)
                .and_then(|window| window.handle)
            else {
                continue;
            };
            let alive = handle
                .update(cx, |view, _window, cx| {
                    view.apply_state(state, cx);
                })
                .is_ok();
            if alive {
                continue;
            }
            if window_is_open(handle.into(), cx) {
                busy.push(key);
            } else {
                dead.push(key);
            }
        }
        if !dead.is_empty() {
            self.workspace_windows
                .retain(|window| !dead.contains(&window.key));
        }
        if !busy.is_empty() {
            // These windows are handling an event right now, for example the
            // focus loss that led here. They take the state once it is done.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |this, cx| this.push_states_to_windows(busy, cx));
            });
        }
    }

    /// Pushes theme and editor settings to every secondary window.
    pub(super) fn apply_editor_config_to_workspace_windows(&mut self, cx: &mut Context<Self>) {
        if self.workspace_windows.is_empty() {
            return;
        }
        let config = self.secondary_editor_config();
        let handles: Vec<_> = self
            .workspace_windows
            .iter()
            .filter_map(|window| window.handle.map(|handle| (window.key, handle)))
            .collect();
        let mut dead = Vec::new();
        for (key, handle) in handles {
            let alive = handle
                .update(cx, |view, _window, cx| {
                    view.apply_editor_config(config.clone(), cx);
                })
                .is_ok();
            if !alive && !window_is_open(handle.into(), cx) {
                dead.push(key);
            }
        }
        if !dead.is_empty() {
            self.workspace_windows
                .retain(|window| !dead.contains(&window.key));
        }
    }

    /// Closes every secondary workspace window without prompting.
    pub(super) fn close_workspace_windows(&mut self, cx: &mut Context<Self>) {
        let windows = std::mem::take(&mut self.workspace_windows);
        for window in windows {
            if let Some(handle) = window.handle {
                let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            }
        }
    }

    pub(super) fn remap_workspace_windows_note(
        &mut self,
        old: &NoteId,
        new: &NoteId,
        cx: &mut Context<Self>,
    ) {
        let title = self
            .session
            .note_title(new)
            .map_or_else(|| new.as_str().to_owned(), ToOwned::to_owned);
        for window in &mut self.workspace_windows {
            let _handled = window.workspace.retarget_tabs(old, new, &title);
            if let Some(handle) = window.handle {
                let _ = handle.update(cx, |view, _window, cx| {
                    view.remap_note(old, new);
                    cx.notify();
                });
            }
        }
    }

    pub(super) fn remap_workspace_windows_folder(
        &mut self,
        from_prefix: &str,
        to_prefix: &str,
        cx: &mut Context<Self>,
    ) {
        let titles: std::collections::BTreeMap<NoteId, String> = self
            .session
            .index()
            .map(|index| {
                index
                    .notes()
                    .map(|note| {
                        (
                            note.id().clone(),
                            self.session
                                .note_title(note.id())
                                .map_or_else(|| note.id().as_str().to_owned(), ToOwned::to_owned),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        for window in &mut self.workspace_windows {
            let pairs: Vec<(NoteId, NoteId)> = window
                .workspace
                .tabs()
                .filter_map(|tab| {
                    remap_folder_note_id(tab.note(), from_prefix, to_prefix)
                        .map(|next| (tab.note().clone(), next))
                })
                .collect();
            for (old, new) in &pairs {
                let title = titles
                    .get(new)
                    .cloned()
                    .unwrap_or_else(|| new.as_str().to_owned());
                let _handled = window.workspace.retarget_tabs(old, new, &title);
            }
            if let Some(handle) = window.handle {
                let _ = handle.update(cx, |view, _window, cx| {
                    for (old, new) in &pairs {
                        view.remap_note(old, new);
                    }
                    cx.notify();
                });
            }
        }
    }
}

fn collect_layout_tabs<'a>(node: &'a WindowLayoutState, out: &mut Vec<&'a WindowTabState>) {
    match node {
        WindowLayoutState::Leaf(pane) => out.extend(pane.tabs.iter()),
        WindowLayoutState::Split { first, second, .. } => {
            collect_layout_tabs(first, out);
            collect_layout_tabs(second, out);
        }
    }
}

pub(super) fn window_note_is_markdown(note: &NoteId) -> bool {
    !is_graph_view_note(note) && external_kind(std::path::Path::new(note.as_str())).is_none()
}
