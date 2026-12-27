use super::{
    ConflictKind, ConflictNotice, Context, EditorOptions, FONT_TEXT, NoteId, SaveMode, SaveOutcome,
    Tab, ViewMode, Workspace, WorkspaceView,
};
use crate::workspace_window::{PopoutEditorConfig, PopoutSaveOutcome};

impl WorkspaceView {
    /// Returns the theme and editor settings a secondary window opens with.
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
            spellcheck: self.spellcheck.checker.clone(),
            clipboard: Some({
                let backend = std::sync::Arc::clone(self.session.backend());
                std::sync::Arc::new(move || backend.read_native_clipboard())
            }),
        }
    }

    pub(super) fn open_popout(&mut self, cx: &mut Context<Self>) {
        if self.block_for_conflict(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to open in a new window".to_owned();
            cx.notify();
            return;
        };
        // Markdown notes open in a full workspace window with tabs and split
        // panes. Other views stay in the main window.
        if !super::window_actions::window_note_is_markdown(&note) {
            self.status = "Only Markdown notes can open in a separate window".to_owned();
            cx.notify();
            return;
        }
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
    }

    /// Saves a note through the shared session and conflict tracker.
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
}
