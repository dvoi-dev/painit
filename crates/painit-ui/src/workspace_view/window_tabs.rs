//! Tabs, panes and notes of the additional windows.

use super::tab_actions::{LinkDestination, is_web_link};
use super::window_actions::window_note_is_markdown;
use super::*;
use crate::workspace_window::{
    DirtyFlag, PopoutSaveOutcome, WindowMoveOutcome, WindowMoveTarget, WindowSwitcherRow,
    WindowTabCloseOutcome,
};

/// Closes `tab` in a secondary window and collapses its pane when the pane is
/// left empty and other panes remain.
fn close_window_tab_collapsing(workspace: &mut Workspace, tab: TabId) -> Result<Tab, String> {
    let pane = workspace
        .panes()
        .into_iter()
        .find(|pane| pane.tab(tab).is_some())
        .map(Pane::id);
    let removed = workspace
        .close_tab(tab)
        .map_err(|error| error.to_string())?;
    if let Some(pane) = pane
        && workspace
            .pane(pane)
            .is_some_and(|pane| pane.tabs().is_empty())
        && workspace.panes().len() > 1
    {
        let _ = workspace.close_pane(pane);
    }
    Ok(removed)
}

impl WorkspaceView {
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
        self.sync_workspace_windows_except(cx, Some(key));
        cx.notify();
        outcome
    }

    /// Saves several notes shown in a secondary window, trying every one and
    /// reporting the first failure.
    pub(crate) fn window_save_notes(
        &mut self,
        key: u64,
        notes: &[NoteId],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut failure = None;
        for note in notes {
            if !self.session.is_dirty(note) {
                continue;
            }
            match self.window_save_note(key, note, cx) {
                PopoutSaveOutcome::Saved => {}
                PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) => {
                    let message = format!("{}: {message}", note.as_str());
                    failure.get_or_insert(message);
                }
            }
        }
        failure.map_or(Ok(()), Err)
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
        self.window_toggle_task_for_note(key, &note, line, cx)
    }

    pub(super) fn window_toggle_task_for_note(
        &mut self,
        key: u64,
        note: &NoteId,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let content = self
            .session
            .note_content(note)
            .or_else(|| self.session.saved_content(note))
            .map(ToOwned::to_owned)
            .ok_or_else(|| "The note has no open draft".to_owned())?;
        let Some(lookup) = self.cached_or_request_markdown_transform(note, &content, cx) else {
            return Err(format!("The task on line {line} is not in the note"));
        };
        let Some(transformed) = lookup.transformed else {
            return self.defer_task_toggle(
                lookup.key,
                line,
                TaskToggleTarget::Window(key),
                "Waiting for the preview transform".to_owned(),
                cx,
            );
        };
        self.flip_window_task_line(key, note, &content, transformed.as_str(), line, cx)
    }

    pub(super) fn flip_window_task_line(
        &mut self,
        key: u64,
        note: &NoteId,
        content: &str,
        transformed: &str,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let source_line = super::note_actions::task_source_line(content, transformed, line)
            .ok_or_else(|| format!("The task on line {line} is not in the note"))?;
        let updated = with_toggled_task(content, source_line)
            .ok_or_else(|| format!("No task on line {source_line}"))?;
        let modified = self.session.set_note_content(note, updated);
        self.mark_window_tabs_dirty(note, DirtyFlag::from(modified));
        if self.loaded_note.as_ref() == Some(note)
            && let Some(content) = self.session.note_content(note).map(ToOwned::to_owned)
        {
            self.sync_loaded_editor_content(&content, cx);
        }
        match self.window_save_note(key, note, cx) {
            PopoutSaveOutcome::Saved => Ok(()),
            PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) => {
                Err(message)
            }
        }
    }

    /// Shows `message` in a secondary window's status line when it is open.
    pub(super) fn set_window_task_status(
        &mut self,
        key: u64,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let handle = self
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
            .and_then(|window| window.handle);
        if let Some(handle) = handle {
            let _ = handle.update(cx, |view, _window, cx| view.set_status(message, cx));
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
            // Secondary windows only open existing notes; unresolved targets
            // are created from the main quick switcher.
            .filter(|item| item.kind != SwitcherKind::Unresolved)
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
            let _removed = close_window_tab_collapsing(&mut window.workspace, tab)?;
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
            let _removed = close_window_tab_collapsing(&mut window.workspace, tab)?;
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
            let detached = close_window_tab_collapsing(&mut source.workspace, tab)?;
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
            let detached = close_window_tab_collapsing(&mut source.workspace, tab)?;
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
}
