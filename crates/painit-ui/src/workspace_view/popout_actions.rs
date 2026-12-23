use super::window_actions::window_is_open;
use super::{
    ConflictKind, ConflictNotice, Context, EditorOptions, FONT_TEXT, NoteId, PopoutWindow,
    SaveMode, SaveOutcome, Tab, ViewMode, Workspace, WorkspaceView, remap_folder_note_id,
};

use crate::popout::{PopoutEditorConfig, PopoutInit, PopoutSaveOutcome, PopoutState};

impl WorkspaceView {
    /// Returns the shared session state a popout for `note` renders.
    pub(crate) fn popout_state(&self, note: &NoteId) -> Option<PopoutState> {
        let exists = self
            .session
            .index()
            .is_some_and(|index| index.contains(note));
        if !exists {
            return None;
        }
        let title = self
            .session
            .note_title(note)
            .map_or_else(|| note.as_str().to_owned(), ToOwned::to_owned);
        let content = self
            .session
            .note_content(note)
            .or_else(|| self.session.saved_content(note))
            .map(ToOwned::to_owned);
        Some(PopoutState {
            title,
            content,
            dirty: self.session.is_dirty(note),
        })
    }

    pub(crate) fn secondary_editor_config(&self) -> PopoutEditorConfig {
        let settings = self.session.vault_settings();
        let base = settings
            .and_then(crate::backend::VaultSettings::base_font_size)
            .filter(|size| (10.0..=32.0).contains(size))
            .unwrap_or(FONT_TEXT);
        let options = EditorOptions::from_app(settings.map(|settings| &settings.app));
        PopoutEditorConfig {
            theme: self.theme,
            base_font_size: base,
            options,
            embed_source: self.live_embed_resolver(),
            clipboard: Some({
                let backend = std::sync::Arc::clone(self.session.backend());
                std::sync::Arc::new(move || backend.read_native_clipboard())
            }),
        }
    }

    fn popout_init(&mut self, note: &NoteId) -> Option<PopoutInit> {
        let exists = self
            .session
            .index()
            .is_some_and(|index| index.contains(note));
        if !exists {
            return None;
        }
        self.session.ensure_draft(note);
        let state = self.popout_state(note)?;
        Some(PopoutInit {
            note: note.clone(),
            title: state.title,
            content: state.content.unwrap_or_default(),
            dirty: state.dirty,
            vault_epoch: self.session.cache_key().vault_epoch,
            config: self.secondary_editor_config(),
        })
    }

    pub(super) fn open_popout(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to pop it out".to_owned();
            cx.notify();
            return;
        };
        // Markdown notes open in a full workspace window with tabs and
        // split panes. Non-Markdown views keep the single-note popout.
        if super::window_actions::window_note_is_markdown(&note) {
            let Some(title) = self.session.note_title(&note).map(ToOwned::to_owned) else {
                self.status = "The note is no longer in the vault".to_owned();
                cx.notify();
                return;
            };
            let view = self
                .session
                .workspace()
                .focused_tab()
                .filter(|tab| tab.note() == &note)
                .map(Tab::view)
                .unwrap_or(ViewMode::Source);
            let mut workspace = Workspace::new();
            match workspace.open_note(note.clone(), title) {
                Ok(tab_id) => {
                    if let Some(tab) = workspace.tab_mut(tab_id) {
                        tab.set_view(view);
                    }
                    self.session.ensure_draft(&note);
                    self.spawn_workspace_window(workspace, None, cx);
                    self.status = "Opened note in a new window".to_owned();
                }
                Err(error) => self.status = error.to_string(),
            }
            cx.notify();
            return;
        }
        self.prune_popouts(cx);
        if let Some(existing) = self
            .popouts
            .iter()
            .find(|popout| popout.note == note)
            .cloned()
        {
            let _ = existing
                .handle
                .update(cx, |_view, window, _cx| window.activate_window());
            cx.activate(false);
            self.status = "Note is already open in a separate window".to_owned();
            cx.notify();
            return;
        }
        if self.pending_popouts.contains_key(&note) {
            self.status = "The note is already opening in a separate window".to_owned();
            cx.notify();
            return;
        }
        self.commit_active_preedit(cx);
        let Some(init) = self.popout_init(&note) else {
            self.status = "The note is no longer in the vault".to_owned();
            cx.notify();
            return;
        };
        let vault_epoch = init.vault_epoch;
        self.pending_popouts.insert(note, vault_epoch);
        let workspace = cx.weak_entity();
        cx.defer(move |cx| crate::popout::open_note_window(cx, workspace, init));
        self.status = "Opening note in a separate window…".to_owned();
        cx.notify();
    }

    pub(super) fn prune_popouts(&mut self, cx: &mut Context<Self>) {
        self.popouts
            .retain(|popout| popout.handle.update(cx, |_view, _window, _cx| ()).is_ok());
    }

    pub(super) fn has_open_popout(&self, note: &NoteId) -> bool {
        self.popouts.iter().any(|popout| &popout.note == note)
    }

    pub(crate) fn register_popout(
        &mut self,
        note: NoteId,
        handle: gpui::WindowHandle<crate::popout::PopoutView>,
        vault_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        if self.pending_popouts.get(&note) == Some(&vault_epoch) {
            self.pending_popouts.remove(&note);
        }
        let current_epoch = self.session.cache_key().vault_epoch;
        let note_exists = self
            .session
            .index()
            .is_some_and(|index| index.contains(&note));
        if vault_epoch != current_epoch || !note_exists {
            let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            return;
        }
        self.prune_popouts(cx);
        if self.popouts.iter().any(|popout| popout.note == note) {
            let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            return;
        }
        self.popouts.push(PopoutWindow { note, handle });
        self.status = "Opened note in a separate window".to_owned();
        cx.notify();
    }

    pub(crate) fn popout_open_failed(
        &mut self,
        note: &NoteId,
        vault_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        if self.pending_popouts.get(note) == Some(&vault_epoch) {
            self.pending_popouts.remove(note);
        }
        if self.session.cache_key().vault_epoch == vault_epoch {
            self.status = "Could not open note in a separate window".to_owned();
            cx.notify();
        }
    }

    /// Mirrors an edit made in a popout into the shared draft and main editor.
    pub(crate) fn popout_content_changed(
        &mut self,
        note: &NoteId,
        content: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let modified = self.session.set_note_content(note, content.clone());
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
        self.sync_workspace_windows_from_session(cx);
        cx.notify();
        modified
    }

    pub(crate) fn sync_loaded_editor_content(&mut self, content: &str, cx: &mut Context<Self>) {
        if self.editor.read(cx).content() == content {
            return;
        }
        self.editor_generation = self.editor_generation.wrapping_add(1);
        let generation = self.editor_generation;
        self.editor.update(cx, |editor, cx| {
            editor.load_content_with_generation(content, generation, cx);
        });
    }

    /// Saves a popout note through the shared session and conflict tracker.
    pub(crate) fn popout_save(
        &mut self,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> PopoutSaveOutcome {
        self.format_note_for_save(note);
        let _snapshotted = self.session.save_recovery_snapshot(note);
        match self.session.save_note(note, SaveMode::CheckConflict) {
            Ok(SaveOutcome::Saved(_)) => {
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
                if !self.has_unsaved_changes() {
                    self.cancel_autosave();
                }
                self.sync_workspace_windows_from_session(cx);
                cx.notify();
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
                self.sync_workspace_windows_from_session(cx);
                cx.notify();
                PopoutSaveOutcome::Conflict(message.to_owned())
            }
            Err(error) => {
                let message = error.to_string();
                self.status = message.clone();
                self.sync_workspace_windows_from_session(cx);
                cx.notify();
                PopoutSaveOutcome::Error(message)
            }
        }
    }

    /// Discards a popout note's draft and refreshes the main editor.
    pub(crate) fn popout_discard(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        self.session.discard_draft(note);
        self.note_histories.remove(note);
        self.preview_cache.remove(note);
        if self.loaded_note.as_ref() == Some(note) {
            let content = self
                .session
                .note_content(note)
                .map(ToOwned::to_owned)
                .unwrap_or_default();
            self.sync_loaded_editor_content(&content, cx);
        }
        self.status = "Discarded changes".to_owned();
        self.sync_workspace_windows_from_session(cx);
        cx.notify();
    }

    pub(crate) fn popout_closed(&mut self, note: &NoteId) {
        self.popouts.retain(|popout| &popout.note != note);
    }

    /// Pushes shared draft, title, and dirty state to every popout.
    pub(super) fn sync_popouts_from_session(&mut self, cx: &mut Context<Self>) {
        self.sync_popouts_only(cx);
        self.sync_workspace_windows_from_session(cx);
    }

    /// Pushes shared state to popouts only, without touching secondary windows.
    pub(super) fn sync_popouts_only(&mut self, cx: &mut Context<Self>) {
        if self.popouts.is_empty() {
            return;
        }
        let popouts = std::mem::take(&mut self.popouts);
        let mut kept = Vec::with_capacity(popouts.len());
        let mut busy = false;
        for popout in popouts {
            let Some(state) = self.popout_state(&popout.note) else {
                let _ = popout
                    .handle
                    .update(cx, |_view, window, _cx| window.remove_window());
                continue;
            };
            let alive = popout
                .handle
                .update(cx, |view, window, cx| {
                    view.apply_workspace_state(&state, window, cx);
                })
                .is_ok();
            if alive {
                kept.push(popout);
            } else if window_is_open(popout.handle.into(), cx) {
                busy = true;
                kept.push(popout);
            }
        }
        self.popouts = kept;
        if busy {
            // A popout handling its own event takes the state once it is done.
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, Self::sync_popouts_only);
            });
        }
    }

    /// Pushes theme and editor settings to every open popout.
    pub(super) fn apply_editor_config_to_popouts(&mut self, cx: &mut Context<Self>) {
        let config = self.secondary_editor_config();
        let popouts = self.popouts.clone();
        let mut kept = Vec::with_capacity(popouts.len());
        for popout in popouts {
            let alive = popout
                .handle
                .update(cx, |view, _window, cx| {
                    view.apply_editor_config(config.clone(), cx);
                })
                .is_ok();
            if alive {
                kept.push(popout);
            }
        }
        self.popouts = kept;
        self.apply_editor_config_to_workspace_windows(cx);
    }

    /// Closes every popout without prompting.
    pub(crate) fn close_popout_windows(&mut self, cx: &mut Context<Self>) {
        let popouts = std::mem::take(&mut self.popouts);
        self.pending_popouts.clear();
        for popout in popouts {
            let _ = popout
                .handle
                .update(cx, |_view, window, _cx| window.remove_window());
        }
        self.close_workspace_windows(cx);
    }

    /// Points an open popout at a renamed note.
    pub(super) fn remap_popout_note(&mut self, old: &NoteId, new: &NoteId, cx: &mut Context<Self>) {
        for popout in &mut self.popouts {
            if &popout.note == old {
                popout.note = new.clone();
                let new_note = new.clone();
                let _ = popout.handle.update(cx, |view, _window, cx| {
                    view.set_note_id(new_note, cx);
                });
            }
        }
        self.remap_workspace_windows_note(old, new, cx);
    }

    /// Points open popouts at notes moved by a folder rename.
    pub(super) fn remap_popout_folder(
        &mut self,
        from_prefix: &str,
        to_prefix: &str,
        cx: &mut Context<Self>,
    ) {
        for popout in &mut self.popouts {
            let Some(next) = remap_folder_note_id(&popout.note, from_prefix, to_prefix) else {
                continue;
            };
            popout.note = next.clone();
            let _ = popout.handle.update(cx, |view, _window, cx| {
                view.set_note_id(next, cx);
            });
        }
        self.remap_workspace_windows_folder(from_prefix, to_prefix, cx);
    }
}
