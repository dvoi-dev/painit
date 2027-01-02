use std::sync::Arc;

use super::autosave::SaveTrigger;
use super::{
    App, AppToggle, ClosedTabKind, ConflictKind, ConflictNotice, ConflictResolution, Context,
    EditorSyncMode, FocusTarget, MarkdownTransformKey, NoteId, NotePath, OpenTarget, Overlay,
    PaneId, PendingTaskToggle, SaveMode, SaveOutcome, Tab, TabId, TaskToggleTarget, TextArea,
    UnsavedAction, ViewMode, WorkspaceView, is_graph_view_note, is_update_notes_note,
    remap_folder_entry, remap_folder_note_id, remap_note_map, with_toggled_task,
};
use crate::text_area::UpdateScope;
use crate::workspace_window::PopoutSaveOutcome;

/// Local date as `YYYY-MM-DD`, used by the `updated` formatter rule.
fn current_date() -> String {
    jiff::Zoned::now().date().to_string()
}

impl WorkspaceView {
    pub(super) fn open_note(&mut self, note: NoteId, cx: &mut Context<Self>) {
        self.open_note_with_target(note, OpenTarget::ActiveTab, cx);
    }

    pub(super) fn open_note_in_new_tab(&mut self, note: NoteId, cx: &mut Context<Self>) {
        self.open_note_with_target(note, OpenTarget::NewTab, cx);
    }

    fn open_note_with_target(&mut self, note: NoteId, target: OpenTarget, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.close_page_preview(cx);
        let behind = self.tab_to_return_to(target);
        let target = self.effective_open_target(target);
        self.commit_active_preedit(cx);
        let selection = note.clone();
        let opened = match target {
            OpenTarget::ActiveTab => self.session.open_note_in_active_tab(note),
            OpenTarget::NewTab => self.session.open_note(note),
        };
        match opened {
            Ok(tab) => {
                self.apply_default_view(tab);
                self.return_to_tab(behind, tab);
                self.follow_linked_tabs(tab, &selection);
                self.file_selection = Some(selection);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                if let Some(selection) = self.file_selection.clone() {
                    self.update_graph_current(&selection, cx);
                }
            }
            Err(error) => self.status = error.to_string(),
        }
        self.sync_workspace_windows_from_session(cx);
        cx.notify();
    }

    /// The tab to show again after opening a new one in the background.
    pub(super) fn tab_to_return_to(&self, target: OpenTarget) -> Option<TabId> {
        if target != OpenTarget::NewTab || self.app_setting(AppToggle::FocusNewTab) {
            return None;
        }
        self.session.workspace().focused_tab().map(Tab::id)
    }

    pub(super) fn return_to_tab(&mut self, previous: Option<TabId>, opened: TabId) {
        if let Some(previous) = previous.filter(|tab| *tab != opened)
            && let Err(error) = self.session.workspace_mut().activate_tab(previous)
        {
            self.status = error.to_string();
        }
    }

    /// Pinned active tabs stay fixed, so a normal open falls back to a new tab.
    pub(super) fn effective_open_target(&self, target: OpenTarget) -> OpenTarget {
        let active_pinned = self
            .session
            .workspace()
            .focused_tab()
            .is_some_and(|tab| self.pinned_tabs.contains(&tab.id()));
        let pin = if active_pinned {
            super::helpers::ActiveTabPin::Pinned
        } else {
            super::helpers::ActiveTabPin::Unpinned
        };
        super::helpers::resolve_open_target(target, pin)
    }

    pub(super) fn activate_tab(&mut self, tab: TabId, note: NoteId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.close_page_preview(cx);
        let is_graph = is_graph_view_note(&note);
        let is_update_notes = is_update_notes_note(&note);
        if self.loaded_tab == Some(tab)
            && (self.loaded_note.as_ref() == Some(&note)
                || ((is_graph || is_update_notes) && self.loaded_note.is_none()))
        {
            self.overlay = Overlay::None;
            self.pending_focus = Some(self.note_focus_target());
            cx.notify();
            return;
        }
        self.commit_active_preedit(cx);
        if let Err(error) = self.session.workspace_mut().activate_tab(tab) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        if !is_graph && !is_update_notes {
            self.session.ensure_draft(&note);
            self.file_selection = Some(note.clone());
            self.update_graph_current(&note, cx);
        }
        self.overlay = Overlay::None;
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.pending_focus = Some(self.note_focus_target());
        self.status = self.session.status().to_owned();
        cx.notify();
    }

    pub(super) fn focus_pane(&mut self, pane_id: PaneId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.workspace().focused_pane_id() == pane_id {
            return;
        }
        self.commit_active_preedit(cx);
        if let Err(error) = self.session.workspace_mut().focus_pane(pane_id) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        if let Some(note) = self.session.active_note().cloned() {
            self.session.ensure_draft(&note);
        }
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.sync_file_selection();
        self.pending_focus = Some(self.note_focus_target());
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, tab: TabId, note: &NoteId, cx: &mut Context<Self>) {
        self.close_tab_with_pin(tab, note, false, cx);
    }

    /// Closes a tab from its context menu, where a pinned tab may close too.
    pub(super) fn close_tab_from_menu(
        &mut self,
        tab: TabId,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_with_pin(tab, note, true, cx);
    }

    fn close_tab_with_pin(
        &mut self,
        tab: TabId,
        note: &NoteId,
        allow_pinned: bool,
        cx: &mut Context<Self>,
    ) {
        if self.block_for_overlay(cx) {
            return;
        }
        if !allow_pinned && self.pinned_tabs.contains(&tab) {
            self.status = "Unpin the tab before closing it".to_owned();
            cx.notify();
            return;
        }
        let closed_kind = if self.loaded_tab == Some(tab) {
            self.commit_active_preedit(cx);
            ClosedTabKind::Active
        } else {
            ClosedTabKind::Background
        };
        let external_dirty = self
            .canvas_views
            .get(note)
            .is_some_and(|view| view.read(cx).is_dirty())
            || self
                .bases_views
                .get(note)
                .is_some_and(|view| view.read(cx).is_dirty());
        let open_elsewhere = self.note_open_in_windows(note);
        if (external_dirty || self.session.is_dirty(note))
            && self.session.workspace().find_tabs_by_note(note).len() <= 1
            && !open_elsewhere
        {
            let saved =
                if self.canvas_views.contains_key(note) || self.bases_views.contains_key(note) {
                    self.save_external(note, cx)
                } else if closed_kind == ClosedTabKind::Active {
                    self.save_active_unlocked(SaveTrigger::Requested, cx)
                } else {
                    self.save_note_draft(note, SaveTrigger::Requested, cx)
                };
            if !saved {
                if self.conflict.is_none() {
                    self.overlay = Overlay::ConfirmUnsaved(UnsavedAction::CloseTab {
                        tab,
                        note: note.clone(),
                    });
                    self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
                    self.status = "Save changes before closing?".to_owned();
                }
                cx.notify();
                return;
            }
        }
        let closed = if open_elsewhere {
            self.session
                .close_tab_with(tab, crate::session::DraftRetention::Keep)
        } else {
            self.session.close_tab(tab)
        };
        if let Err(error) = closed {
            self.status = error.to_string();
        } else {
            self.pinned_tabs.remove(&tab);
            self.finish_close_tab(note, closed_kind, cx);
            self.status = "Tab closed".to_owned();
        }
        cx.notify();
    }

    pub(super) fn finish_close_tab(
        &mut self,
        note: &NoteId,
        closed_kind: ClosedTabKind,
        cx: &mut Context<Self>,
    ) {
        let still_open = self
            .session
            .workspace()
            .tabs()
            .any(|candidate| candidate.note() == note);
        if !still_open {
            self.note_histories.remove(note);
            self.preview_cache.remove(note);
            self.canvas_views.remove(note);
            self.bases_views.remove(note);
            self.base_embeds
                .borrow_mut()
                .retain(|(owner, _), _| owner != note);
            self.release_audio_players(|(owner, _)| owner == note, cx);
            self.pdf_views.remove(note);
            self.external_subscriptions.remove(note);
            self.dirty_externals.remove(note);
            if is_update_notes_note(note) {
                self.update_notes = None;
                self.backend.clear_update_notes();
            }
        }
        if closed_kind == ClosedTabKind::Active {
            self.loaded_tab = None;
            if !still_open {
                self.loaded_note = None;
            }
            self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
            if self.session.active_note().is_some() {
                self.pending_focus = Some(self.note_focus_target());
            } else {
                self.prepare_file_tree_focus(cx);
            }
        }
        self.sync_file_selection();
    }

    pub(super) fn close_other_tabs(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(active) = self.session.workspace().focused_tab().map(Tab::id) else {
            self.status = "No tab is focused".to_owned();
            cx.notify();
            return;
        };
        let tabs: Vec<TabId> = self
            .session
            .workspace()
            .tabs()
            .map(Tab::id)
            .filter(|tab| *tab != active)
            .collect();
        self.request_close_tabs(tabs, None, cx);
    }

    pub(super) fn close_other_tabs_in_group(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(pane) = self.session.workspace().focused_pane() else {
            return;
        };
        let active = pane.active_tab().map(Tab::id);
        let tabs: Vec<TabId> = pane
            .tabs()
            .iter()
            .map(Tab::id)
            .filter(|tab| Some(*tab) != active)
            .collect();
        self.request_close_tabs(tabs, None, cx);
    }

    /// The pane hosting `tab`, when it is still open.
    pub(super) fn pane_of_tab(&self, tab: TabId) -> Option<PaneId> {
        self.session
            .workspace()
            .panes()
            .into_iter()
            .find(|pane| pane.tab(tab).is_some())
            .map(super::Pane::id)
    }

    /// Closes every other tab in the pane hosting `tab`, leaving pinned tabs.
    pub(super) fn close_other_tabs_for(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(pane_id) = self.pane_of_tab(tab) else {
            return;
        };
        let tabs: Vec<TabId> = self
            .session
            .workspace()
            .pane(pane_id)
            .map(|pane| {
                pane.tabs()
                    .iter()
                    .map(Tab::id)
                    .filter(|other| *other != tab)
                    .collect()
            })
            .unwrap_or_default();
        self.request_close_tabs(tabs, None, cx);
    }

    /// Closes every tab after `tab` in its pane's order, leaving pinned tabs.
    pub(super) fn close_tabs_after(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(pane_id) = self.pane_of_tab(tab) else {
            return;
        };
        let tabs: Vec<TabId> = self
            .session
            .workspace()
            .pane(pane_id)
            .map(|pane| {
                let mut after = false;
                pane.tabs()
                    .iter()
                    .map(Tab::id)
                    .filter(|other| {
                        if *other == tab {
                            after = true;
                            false
                        } else {
                            after
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.request_close_tabs(tabs, None, cx);
    }

    /// Closes every tab in the pane hosting `tab`, and the pane when split.
    pub(super) fn close_all_tabs_in(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(pane_id) = self.pane_of_tab(tab) else {
            return;
        };
        let tabs: Vec<TabId> = self
            .session
            .workspace()
            .pane(pane_id)
            .map(|pane| pane.tabs().iter().map(Tab::id).collect())
            .unwrap_or_default();
        let close_pane = (self.session.workspace().panes().len() > 1).then_some(pane_id);
        self.request_close_tabs(tabs, close_pane, cx);
    }

    pub(super) fn close_focused_tab_group(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(pane) = self.session.workspace().focused_pane() else {
            return;
        };
        let pane_id = pane.id();
        let tabs: Vec<TabId> = pane.tabs().iter().map(Tab::id).collect();
        let close_pane = (self.session.workspace().panes().len() > 1).then_some(pane_id);
        self.request_close_tabs(tabs, close_pane, cx);
    }

    fn request_close_tabs(
        &mut self,
        tabs: Vec<TabId>,
        close_pane: Option<PaneId>,
        cx: &mut Context<Self>,
    ) {
        let tabs: Vec<TabId> = tabs
            .into_iter()
            .filter(|tab| {
                !self.pinned_tabs.contains(tab) && self.session.workspace().tab(*tab).is_some()
            })
            .collect();
        if tabs.is_empty() {
            self.status = "No tabs to close".to_owned();
            cx.notify();
            return;
        }
        let close_pane = close_pane.filter(|pane_id| {
            self.session
                .workspace()
                .pane(*pane_id)
                .is_some_and(|pane| pane.tabs().iter().all(|tab| tabs.contains(&tab.id())))
        });
        self.save_and_close_tabs(tabs, close_pane, cx);
    }

    fn tabs_needing_save(&self, tabs: &[TabId], cx: &App) -> Vec<NoteId> {
        let mut notes: Vec<NoteId> = Vec::new();
        for tab in tabs {
            let Some(note) = self
                .session
                .workspace()
                .tab(*tab)
                .map(|tab| tab.note().clone())
            else {
                continue;
            };
            if notes.contains(&note) {
                continue;
            }
            let remaining = self
                .session
                .workspace()
                .tabs()
                .filter(|other| other.note() == &note && !tabs.contains(&other.id()))
                .count();
            if remaining > 0 || self.note_open_in_windows(&note) {
                continue;
            }
            let external_dirty = self
                .canvas_views
                .get(&note)
                .is_some_and(|view| view.read(cx).is_dirty())
                || self
                    .bases_views
                    .get(&note)
                    .is_some_and(|view| view.read(cx).is_dirty());
            if external_dirty || self.session.is_dirty(&note) {
                notes.push(note);
            }
        }
        notes
    }

    pub(super) fn save_and_close_tabs(
        &mut self,
        tabs: Vec<TabId>,
        close_pane: Option<PaneId>,
        cx: &mut Context<Self>,
    ) {
        if self.loaded_tab.is_some_and(|tab| tabs.contains(&tab)) {
            self.commit_active_preedit(cx);
        }
        for note in self.tabs_needing_save(&tabs, cx) {
            let saved =
                if self.canvas_views.contains_key(&note) || self.bases_views.contains_key(&note) {
                    self.save_external(&note, cx)
                } else if self.session.active_note() == Some(&note) {
                    self.save_active_unlocked(SaveTrigger::Requested, cx)
                } else {
                    self.save_note_draft(&note, SaveTrigger::Requested, cx)
                };
            if !saved {
                if self.conflict.is_none() {
                    self.overlay =
                        Overlay::ConfirmUnsaved(UnsavedAction::CloseTabs { tabs, close_pane });
                    self.pending_focus = Some(FocusTarget::ConfirmUnsaved);
                    self.status = "Save changes before closing?".to_owned();
                }
                cx.notify();
                return;
            }
        }
        self.finish_close_tabs(tabs, close_pane, cx);
    }

    pub(super) fn finish_close_tabs(
        &mut self,
        tabs: Vec<TabId>,
        close_pane: Option<PaneId>,
        cx: &mut Context<Self>,
    ) {
        let mut closed = Vec::new();
        for tab in tabs {
            let Some(note) = self
                .session
                .workspace()
                .tab(tab)
                .map(|tab| tab.note().clone())
            else {
                continue;
            };
            let closed_kind = if self.loaded_tab == Some(tab) {
                ClosedTabKind::Active
            } else {
                ClosedTabKind::Background
            };
            let open_elsewhere = self.note_open_in_windows(&note);
            let result = if open_elsewhere {
                self.session
                    .close_tab_with(tab, crate::session::DraftRetention::Keep)
            } else {
                self.session.close_tab(tab)
            };
            match result {
                Ok(()) => {
                    self.pinned_tabs.remove(&tab);
                    closed.push((note, closed_kind));
                }
                Err(error) => self.status = error.to_string(),
            }
        }
        let mut failed = false;
        for (note, closed_kind) in closed {
            self.finish_close_tab(&note, closed_kind, cx);
        }
        if let Some(pane) = close_pane
            && self.session.workspace().panes().len() > 1
            && let Err(error) = self.session.workspace_mut().close_pane(pane)
        {
            self.status = error.to_string();
            failed = true;
        }
        if !failed {
            self.status = "Tabs closed".to_owned();
        }
        cx.notify();
    }

    /// Notes whose last open copy is among `tabs`.
    pub(super) fn notes_closed_by_tabs(&self, tabs: &[TabId]) -> Vec<NoteId> {
        let mut notes: Vec<NoteId> = Vec::new();
        for tab in tabs {
            let Some(note) = self
                .session
                .workspace()
                .tab(*tab)
                .map(|tab| tab.note().clone())
            else {
                continue;
            };
            if notes.contains(&note) {
                continue;
            }
            let remaining = self
                .session
                .workspace()
                .tabs()
                .filter(|other| other.note() == &note && !tabs.contains(&other.id()))
                .count();
            if remaining == 0 && !self.note_open_in_windows(&note) {
                notes.push(note);
            }
        }
        notes
    }

    pub(super) fn save_active(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let saved = self.save_active_note(&note, SaveTrigger::Requested, cx);
        if saved && !self.has_unsaved_changes() {
            self.cancel_autosave();
        }
        cx.notify();
    }

    /// Saves the active note without the overlay guard used by user actions.
    ///
    /// Autosave, close, vault switch, and focus-loss flushes must not drop
    /// edits typed before an overlay opened.
    pub(super) fn save_active_unlocked(
        &mut self,
        trigger: SaveTrigger,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(note) = self.session.active_note().cloned() else {
            return true;
        };
        let saved = self.save_active_note(&note, trigger, cx);
        cx.notify();
        saved
    }

    fn save_active_note(
        &mut self,
        note: &NoteId,
        trigger: SaveTrigger,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.canvas_views.contains_key(note) || self.bases_views.contains_key(note) {
            return self.save_external(note, cx);
        }
        if self.pdf_views.contains_key(note) {
            self.status = "PDF is read-only".to_owned();
            return true;
        }
        let open_elsewhere = self.note_open_in_windows(note);
        // Commit any open IME composition before the draft is written.
        self.editor.update(cx, TextArea::commit_preedit);
        self.format_editor_for_save(trigger, cx);
        self.sync_active_editor_draft(cx);
        let _snapshotted = self.session.save_recovery_snapshot(note);
        let saved = match self.session.save_note(note, SaveMode::CheckConflict) {
            Ok(SaveOutcome::Saved(_digest)) => {
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
                true
            }
            Ok(SaveOutcome::Conflict {
                path,
                kind,
                expected,
                observed,
            }) => {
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
                self.status = match kind {
                    ConflictKind::Modified => "The note changed on disk".to_owned(),
                    ConflictKind::Deleted => "The note was deleted on disk".to_owned(),
                };
                false
            }
            Err(error) => {
                self.status = error.to_string();
                false
            }
        };
        if open_elsewhere {
            self.sync_workspace_windows_from_session(cx);
        }
        if saved {
            self.invalidate_canvas_previews(&[note.as_str().to_owned()], cx);
        }
        saved
    }

    /// Saves a note draft shown outside the active main editor.
    pub(super) fn save_note_draft(
        &mut self,
        note: &NoteId,
        trigger: SaveTrigger,
        cx: &mut Context<Self>,
    ) -> bool {
        // Another window's caret may be in a line that formatting changes.
        let typing = trigger == SaveTrigger::Autosave && self.note_open_in_windows(note);
        if !typing {
            self.format_note_for_save(note);
        }
        let _snapshotted = self.session.save_recovery_snapshot(note);
        let saved = match self.session.save_note(note, SaveMode::CheckConflict) {
            Ok(SaveOutcome::Saved(_)) => {
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
                true
            }
            Ok(SaveOutcome::Conflict {
                path,
                kind,
                expected,
                observed,
            }) => {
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
                self.status = match kind {
                    ConflictKind::Modified => "The note changed on disk".to_owned(),
                    ConflictKind::Deleted => "The note was deleted on disk".to_owned(),
                };
                false
            }
            Err(error) => {
                self.status = error.to_string();
                false
            }
        };
        if saved {
            self.invalidate_canvas_previews(&[note.as_str().to_owned()], cx);
        }
        self.sync_workspace_windows_from_session(cx);
        saved
    }

    /// Mirrors the active editor contents into the shared session draft.
    pub(super) fn sync_active_editor_draft(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.loaded_note.clone() else {
            return;
        };
        if self.session.active_note() != Some(&note) {
            return;
        }
        let content = self.editor.read(cx).content().to_owned();
        let _modified = self.session.set_note_content(&note, content);
    }

    /// Puts another version of a note into the editor as one undoable edit.
    /// Unsaved edits it replaces go to local history first.
    pub(super) fn restore_note_text(
        &mut self,
        note: &NoteId,
        content: String,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::session::SessionError> {
        let in_editor =
            self.loaded_note.as_ref() == Some(note) && self.session.active_note() == Some(note);
        if in_editor {
            self.commit_active_preedit(cx);
            self.sync_active_editor_draft(cx);
        }
        self.session.snapshot_before_replacing(note)?;
        let modified = self.session.set_note_content(note, content);
        if in_editor {
            let text = self
                .session
                .note_content(note)
                .unwrap_or_default()
                .to_owned();
            self.editor
                .update(cx, |editor, cx| editor.set_content(text, cx));
        } else {
            self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        }
        if modified {
            self.schedule_autosave(cx);
        }
        self.sync_workspace_windows_from_session(cx);
        Ok(())
    }

    /// Formats the active note in place with the Markdown linter rules.
    pub(super) fn format_active_note(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self.canvas_views.contains_key(&note)
            || self.bases_views.contains_key(&note)
            || self.pdf_views.contains_key(&note)
        {
            self.status = "This view is not Markdown".to_owned();
            cx.notify();
            return;
        }
        self.editor.update(cx, TextArea::commit_preedit);
        let content = self.editor.read(cx).content().to_owned();
        let options = painit_core::FormatOptions::with_today(current_date());
        let result = painit_core::format_markdown(&content, &options);
        if result.changed {
            let fixes = result.issues.len();
            self.editor.update(cx, |editor, cx| {
                editor.update_lines(&result.text, UpdateScope::Everything, cx);
            });
            self.status = format!("Formatted note ({fixes} fix(es))");
        } else {
            self.status = "Note is already formatted".to_owned();
        }
        cx.notify();
    }

    /// Formats the editor buffer when `formatOnSave` is enabled.
    fn format_editor_for_save(&mut self, trigger: SaveTrigger, cx: &mut Context<Self>) {
        let enabled = self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.format_on_save)
            .unwrap_or(false);
        if !enabled {
            return;
        }
        let content = self.editor.read(cx).content().to_owned();
        let options = painit_core::FormatOptions::with_today(current_date());
        let result = painit_core::format_markdown(&content, &options);
        if result.changed {
            let scope = match trigger {
                SaveTrigger::Autosave => UpdateScope::ExceptCaretLine,
                SaveTrigger::Requested => UpdateScope::Everything,
            };
            self.editor.update(cx, |editor, cx| {
                editor.update_lines(&result.text, scope, cx);
            });
            self.sync_active_editor_draft(cx);
        }
    }

    /// Formats a note's session draft before a secondary window saves it.
    pub(super) fn format_note_for_save(&mut self, note: &NoteId) {
        let enabled = self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.format_on_save)
            .unwrap_or(false);
        if !enabled {
            return;
        }
        let Some(content) = self.session.note_content(note).map(ToOwned::to_owned) else {
            return;
        };
        let options = painit_core::FormatOptions::with_today(current_date());
        let result = painit_core::format_markdown(&content, &options);
        if result.changed {
            let _modified = self.session.set_note_content(note, result.text);
        }
    }

    /// Flips the persisted `formatOnSave` setting.
    pub(super) fn toggle_format_on_save(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        let enabled = !app.format_on_save.unwrap_or(false);
        app.format_on_save = Some(enabled);
        match self.session.update_app(app) {
            Ok(()) => {
                self.status = if enabled {
                    "Format on save enabled".to_owned()
                } else {
                    "Format on save disabled".to_owned()
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn resolve_conflict(
        &mut self,
        resolution: ConflictResolution,
        cx: &mut Context<Self>,
    ) {
        let Some(conflict) = self.conflict.take() else {
            self.overlay = Overlay::None;
            cx.notify();
            return;
        };
        if let Some(view) = self.canvas_views.get(&conflict.note).cloned() {
            self.resolve_canvas_conflict(conflict, &view, resolution, cx);
            return;
        }
        match self
            .session
            .resolve_conflict(&conflict.note, resolution, conflict.kind)
        {
            Ok(copy) => {
                self.status = self.session.status().to_owned();
                if let Some(copy) = copy {
                    self.status = format!("Preserved conflict copy at {}", copy.as_str());
                }
                let mutating_content = !matches!(resolution, ConflictResolution::KeepLocal);
                if mutating_content {
                    self.note_histories.remove(&conflict.note);
                    self.preview_cache.remove(&conflict.note);
                }
                if mutating_content && self.loaded_note.as_ref() == Some(&conflict.note) {
                    self.loaded_note = None;
                    self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                } else if self.loaded_note.as_ref() != self.session.active_note() {
                    self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                }
                self.sync_workspace_windows_from_session(cx);
                self.schedule_index_cache_flush(cx);
                self.show_next_conflict(cx);
            }
            Err(error) => {
                self.status = error.to_string();
                self.conflict = Some(conflict);
                // Restore the overlay as well: the conflict invariant is that a
                // present notice always owns the window.
                self.overlay = Overlay::Conflict;
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.active_is_graph() {
            self.status = "Graph view has no reading or editing mode".to_owned();
            cx.notify();
            return;
        }
        let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(tab) = self.session.workspace_mut().tab_mut(tab) else {
            return;
        };
        let next = match tab.view() {
            ViewMode::Source => ViewMode::Preview,
            ViewMode::Preview => ViewMode::Source,
        };
        tab.set_view(next);
        if matches!(self.overlay, Overlay::None) {
            self.pending_focus = Some(match next {
                ViewMode::Source => FocusTarget::Editor,
                ViewMode::Preview => FocusTarget::Workspace,
            });
        }
        cx.notify();
    }

    pub(super) fn create_note(&mut self, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        let parent = path.parent().map(str::to_owned);
        match self.session.create_note(path) {
            Ok(note) => {
                if let Some(parent) = parent.as_deref() {
                    self.expand_folder_and_ancestors(parent);
                }
                if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) {
                    self.apply_default_view(tab);
                }
                self.file_selection = Some(note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn rename_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        if !self.flush_pending_edits(cx) {
            cx.notify();
            return;
        }
        match self.session.rename_note(note, path) {
            Ok(new_id) => {
                self.preview_cache.remove(note);
                self.invalidate_canvas_previews(
                    &[note.as_str().to_owned(), new_id.as_str().to_owned()],
                    cx,
                );
                self.rename_graph_current_note(note, &new_id, cx);
                if self.loaded_note.as_ref() == Some(note) {
                    self.loaded_note = Some(new_id.clone());
                } else if let Some(history) = self.note_histories.remove(note) {
                    self.note_histories.insert(new_id.clone(), history);
                }
                self.remap_workspace_windows_note(note, &new_id, cx);
                self.file_selection = Some(new_id);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.reload_rewritten_editor(cx);
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Reloads the editor when a rename rewrote links in the note it shows.
    fn reload_rewritten_editor(&mut self, cx: &mut Context<Self>) {
        let rewritten = self.loaded_note.as_ref().is_some_and(|note| {
            self.session.active_note() == Some(note)
                && self
                    .session
                    .note_content(note)
                    .is_some_and(|content| content != self.editor.read(cx).content())
        });
        if rewritten {
            self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        }
    }

    pub(super) fn duplicate_note(&mut self, note: &NoteId, path: NotePath, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        match self.session.duplicate_note(note, path) {
            Ok(copy) => {
                if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id) {
                    self.apply_default_view(tab);
                }
                self.file_selection = Some(copy);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Deletes a note, after asking when the vault wants that.
    pub(super) fn request_delete_note(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        if self.app_setting(AppToggle::PromptDelete) {
            self.overlay = Overlay::ConfirmDelete(note.clone());
            self.pending_focus = Some(FocusTarget::Workspace);
            cx.notify();
        } else {
            self.overlay = Overlay::None;
            self.delete_note(note, cx);
        }
    }

    /// Deletes a folder, after asking when the vault wants that.
    pub(super) fn request_delete_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        if self.app_setting(AppToggle::PromptDelete) {
            self.overlay = Overlay::ConfirmDeleteFolder(folder.to_owned());
            self.pending_focus = Some(FocusTarget::Workspace);
            cx.notify();
        } else {
            self.overlay = Overlay::None;
            self.delete_folder(folder, cx);
        }
    }

    pub(super) fn delete_note(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        if !self.flush_pending_edits(cx) {
            cx.notify();
            return;
        }
        match self.session.delete_note(note) {
            Ok(path) => {
                self.note_histories.remove(note);
                self.preview_cache.remove(note);
                self.invalidate_canvas_previews(&[path.as_str().to_owned()], cx);
                self.remove_graph_current(note, cx);
                if self.loaded_note.as_ref() == Some(note) {
                    self.loaded_note = None;
                    self.loaded_tab = None;
                }
                if self.file_selection.as_ref() == Some(note) {
                    self.file_selection = None;
                }
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.sync_file_selection();
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = format!("Deleted {}", path.as_str());
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn delete_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        if !self.flush_pending_edits(cx) {
            cx.notify();
            return;
        }
        let normalized = folder.trim_matches('/');
        let prefix = format!("{normalized}/");
        match self.session.delete_folder(normalized) {
            Ok(_removed) => {
                self.invalidate_canvas_previews(&[format!("{normalized}/")], cx);
                self.created_folders
                    .retain(|entry| entry != normalized && !entry.starts_with(&prefix));
                self.expanded_folders
                    .retain(|entry| entry != normalized && !entry.starts_with(&prefix));
                self.folder_state_version = self.folder_state_version.wrapping_add(1);
                self.note_histories
                    .retain(|note, _| !note.as_str().starts_with(&prefix));
                self.preview_cache
                    .retain(|note, _| !note.as_str().starts_with(&prefix));
                self.close_external_folder(&prefix, cx);
                self.remove_graph_current_folder(&prefix, cx);
                if self
                    .loaded_note
                    .as_ref()
                    .is_some_and(|note| note.as_str().starts_with(&prefix))
                {
                    self.loaded_note = None;
                    self.loaded_tab = None;
                }
                if self
                    .file_selection
                    .as_ref()
                    .is_some_and(|note| note.as_str().starts_with(&prefix))
                {
                    self.file_selection = None;
                }
                self.overlay = Overlay::None;
                self.sync_file_selection();
                self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => {
                self.status = error.to_string();
                self.overlay = Overlay::None;
            }
        }
        cx.notify();
    }

    pub(super) fn rename_folder(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        if !self.flush_pending_edits(cx) {
            cx.notify();
            return;
        }
        let from_norm = from.trim_matches('/');
        let to_norm = to.trim_matches('/');
        let from_prefix = format!("{from_norm}/");
        let to_prefix = format!("{to_norm}/");
        match self.session.rename_folder(from_norm, to_norm) {
            Ok(_moved) => {
                self.invalidate_canvas_previews(&[from_prefix.clone(), to_prefix.clone()], cx);
                self.expanded_folders = self
                    .expanded_folders
                    .iter()
                    .map(|entry| {
                        remap_folder_entry(entry, from_norm, to_norm, &from_prefix, &to_prefix)
                    })
                    .collect();
                self.created_folders = self
                    .created_folders
                    .iter()
                    .map(|entry| {
                        remap_folder_entry(entry, from_norm, to_norm, &from_prefix, &to_prefix)
                    })
                    .collect();
                if let Some((parent, _)) = to_norm.rsplit_once('/') {
                    self.expand_folder_and_ancestors(parent);
                }
                self.folder_state_version = self.folder_state_version.wrapping_add(1);
                remap_note_map(&mut self.preview_cache, &from_prefix, &to_prefix);
                remap_note_map(&mut self.note_histories, &from_prefix, &to_prefix);
                self.remap_external_folder(&from_prefix, &to_prefix, cx);
                self.remap_graph_current_folder(&from_prefix, &to_prefix, cx);
                if let Some(loaded) = self.loaded_note.as_ref()
                    && let Some(next_id) = remap_folder_note_id(loaded, &from_prefix, &to_prefix)
                {
                    self.loaded_note = Some(next_id);
                }
                if let Some(selected) = self.file_selection.as_ref()
                    && let Some(next_id) = remap_folder_note_id(selected, &from_prefix, &to_prefix)
                {
                    self.file_selection = Some(next_id);
                }
                self.overlay = Overlay::None;
                self.sync_file_selection();
                self.remap_workspace_windows_folder(&from_prefix, &to_prefix, cx);
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.sync_workspace_windows_from_session(cx);
                self.pending_focus = Some(self.note_focus_target());
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn toggle_task_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(content) = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .map(ToOwned::to_owned)
        else {
            self.status = format!("No task on line {line}");
            cx.notify();
            return;
        };
        let Some(lookup) = self.cached_or_request_markdown_transform(&note, &content, cx) else {
            self.status = format!("The task on line {line} is not in the note");
            cx.notify();
            return;
        };
        let Some(transformed) = lookup.transformed else {
            if let Err(message) = self.defer_task_toggle(
                lookup.key,
                line,
                TaskToggleTarget::Active,
                "Waiting for the preview transform".to_owned(),
                cx,
            ) {
                self.status = message;
                cx.notify();
            }
            return;
        };
        self.flip_active_task_line(&note, &content, transformed.as_str(), line, cx);
    }

    fn flip_active_task_line(
        &mut self,
        note: &NoteId,
        content: &str,
        transformed: &str,
        line: usize,
        cx: &mut Context<Self>,
    ) {
        let source_line = task_source_line(content, transformed, line);
        let toggled = source_line.and_then(|source_line| with_toggled_task(content, source_line));
        let Some(updated) = toggled else {
            self.status = if source_line.is_none() {
                format!("The task on line {line} is not in the note")
            } else {
                format!("No task on line {line}")
            };
            cx.notify();
            return;
        };
        let _modified = self.session.set_note_content(note, updated);
        self.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        self.save_active(cx);
    }

    /// Flips a task shown in a reading view of `note` that is not the active
    /// note (a hover card or another tab), and saves `note`.
    pub(super) fn toggle_preview_task(
        &mut self,
        note: &NoteId,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.session.ensure_draft(note);
        let content = self
            .session
            .note_content(note)
            .map(ToOwned::to_owned)
            .ok_or_else(|| format!("No task on line {line} of {}", note.as_str()))?;
        let Some(lookup) = self.cached_or_request_markdown_transform(note, &content, cx) else {
            return Err(format!("No task on line {line} of {}", note.as_str()));
        };
        let Some(transformed) = lookup.transformed else {
            return self.defer_task_toggle(
                lookup.key,
                line,
                TaskToggleTarget::Preview,
                "Waiting for the preview transform".to_owned(),
                cx,
            );
        };
        self.flip_preview_task_line(note, &content, transformed.as_str(), line, cx)
    }

    fn flip_preview_task_line(
        &mut self,
        note: &NoteId,
        content: &str,
        transformed: &str,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let source_line = task_source_line(content, transformed, line)
            .ok_or_else(|| format!("No task on line {line} of {}", note.as_str()))?;
        self.flip_task_in_note(note, source_line, cx)
    }

    /// Remembers a task click until the transform of the preview it came from
    /// finishes, refusing to map its line against untransformed text.
    pub(super) fn defer_task_toggle(
        &mut self,
        key: MarkdownTransformKey,
        line: usize,
        target: TaskToggleTarget,
        message: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.pending_task_toggle.is_some() {
            let message = "Wait for the preview transform to finish".to_owned();
            self.status = message.clone();
            cx.notify();
            return Err(message);
        }
        self.pending_task_toggle = Some(PendingTaskToggle { key, line, target });
        self.status = message.clone();
        cx.notify();
        Err(message)
    }

    /// Applies a deferred task click once the transform it waited for is cached.
    pub(super) fn apply_pending_task_toggle(
        &mut self,
        completed: &MarkdownTransformKey,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_task_toggle.clone() else {
            return;
        };
        if completed.note != pending.key.note {
            return;
        }
        let note = pending.key.note.clone();
        let content = self
            .session
            .note_content(&note)
            .or_else(|| self.session.saved_content(&note))
            .map(ToOwned::to_owned);
        let current_key = content
            .as_deref()
            .and_then(|content| self.markdown_transform_key(&note, Some(content)));
        if current_key.as_ref() != Some(&pending.key) {
            self.pending_task_toggle = None;
            let message = "The preview changed; click the task again".to_owned();
            if let TaskToggleTarget::Window(key) = pending.target {
                self.set_window_task_status(key, message.clone(), cx);
            }
            self.status = message;
            cx.notify();
            return;
        }
        let transformed = self
            .markdown_transforms
            .entries
            .get(&pending.key.note)
            .filter(|cached| cached.key == pending.key)
            .map(|cached| Arc::clone(&cached.transformed));
        let Some(transformed) = transformed else {
            return;
        };
        self.pending_task_toggle = None;
        let Some(content) = content else {
            return;
        };
        match pending.target {
            TaskToggleTarget::Active => {
                if self.session.active_note() != Some(&note) {
                    self.status = "The preview changed; click the task again".to_owned();
                    cx.notify();
                    return;
                }
                self.flip_active_task_line(&note, &content, transformed.as_str(), pending.line, cx);
            }
            TaskToggleTarget::Preview => {
                if let Err(message) = self.flip_preview_task_line(
                    &note,
                    &content,
                    transformed.as_str(),
                    pending.line,
                    cx,
                ) {
                    self.status = message;
                    cx.notify();
                }
            }
            TaskToggleTarget::Window(key) => {
                match self.flip_window_task_line(
                    key,
                    &note,
                    &content,
                    transformed.as_str(),
                    pending.line,
                    cx,
                ) {
                    Ok(()) => {
                        let status = self.status.clone();
                        self.set_window_task_status(key, status, cx);
                    }
                    Err(message) => {
                        self.set_window_task_status(key, message.clone(), cx);
                        self.status = message;
                        cx.notify();
                    }
                }
            }
        }
    }

    /// Flips a task shown through an embed, in the note that holds it.
    pub(super) fn toggle_embedded_task(
        &mut self,
        path: &str,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let note = NoteId::new(path).map_err(|error| error.to_string())?;
        self.flip_task_in_note(&note, line, cx)
    }

    /// Flips the task on one-based `line` of `note` and saves it.
    fn flip_task_in_note(
        &mut self,
        note: &NoteId,
        line: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.session.ensure_draft(note);
        let updated = self
            .session
            .note_content(note)
            .and_then(|content| with_toggled_task(content, line))
            .ok_or_else(|| format!("No task on line {line} of {}", note.as_str()))?;
        let _modified = self.session.set_note_content(note, updated);
        let saved = self.popout_save(note, cx);
        self.preview_cache.remove(note);
        self.sync_workspace_windows_from_session(cx);
        match saved {
            PopoutSaveOutcome::Saved => Ok(()),
            PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message) => {
                Err(message)
            }
        }
    }
}

/// One-based line of `source` that a task on one-based `line` of the reading
/// view refers to.
///
/// The reading view parses the Markdown a plugin transform produced, so its
/// line numbers can differ from the note's own. A preview line is trusted
/// only when the transform changed nothing, or when it names one task line of
/// the note word for word: a task a plugin wrote has no source line, and two
/// equal task lines cannot be told apart.
pub(super) fn task_source_line(source: &str, transformed: &str, line: usize) -> Option<usize> {
    let index = line.checked_sub(1)?;
    if source == transformed {
        return Some(line);
    }
    let text = transformed.split('\n').nth(index)?;
    if with_toggled_task(text, 1).is_none() {
        return None;
    }
    let mut matching = source
        .split('\n')
        .enumerate()
        .filter(|(_, candidate)| *candidate == text && with_toggled_task(candidate, 1).is_some());
    let (found, _) = matching.next()?;
    matching.next().is_none().then_some(found + 1)
}
