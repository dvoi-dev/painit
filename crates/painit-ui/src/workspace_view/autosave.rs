use super::{Context, Duration, NoteId, TextArea, Window, WorkspaceView};

/// What started a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveTrigger {
    /// The timer, while the user may still be typing.
    Autosave,
    /// A command, or leaving the note, window, or vault.
    Requested,
}

/// Delay after typing stops before an automatic save.
pub(super) const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(2);

impl WorkspaceView {
    /// Arms or restarts the autosave timer.
    ///
    /// Each edit restarts the two-second countdown, so the note is written
    /// only after typing pauses; keeping a key down does not save midway
    /// through a sentence.
    pub(super) fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        self.autosave_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_INTERVAL).await;
            let _ = this.update(cx, |this, cx| {
                this.autosave_task = None;
                this.autosave_tick(cx);
            });
        }));
    }

    /// Drops the pending autosave timer, if any.
    pub(super) fn cancel_autosave(&mut self) {
        self.autosave_task = None;
    }

    /// Runs one automatic save interval.
    fn autosave_tick(&mut self, cx: &mut Context<Self>) {
        if !self.has_unsaved_changes() {
            return;
        }
        let clean = self.flush_edits(SaveTrigger::Autosave, cx);
        if !clean && self.conflict.is_none() && self.has_unsaved_changes() {
            self.schedule_autosave(cx);
        }
        cx.notify();
    }

    /// Writes every pending draft and external view change.
    ///
    /// Returns whether all pending edits were saved without a conflict or
    /// write error.
    pub(crate) fn flush_pending_edits(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush_edits(SaveTrigger::Requested, cx)
    }

    fn flush_edits(&mut self, trigger: SaveTrigger, cx: &mut Context<Self>) -> bool {
        // Notes waiting for a conflict decision are left alone; every other
        // note is still written.
        let blocked: Vec<NoteId> = self
            .conflict
            .iter()
            .chain(&self.pending_conflicts)
            .map(|conflict| conflict.note.clone())
            .collect();
        // Committing text the input method is still composing would duplicate
        // it, so the timer waits for the next interval.
        if trigger == SaveTrigger::Autosave && self.editor.read(cx).is_composing() {
            return false;
        }
        self.cancel_autosave();
        if self.loaded_note.is_some() {
            self.editor.update(cx, TextArea::commit_preedit);
            self.sync_active_editor_draft(cx);
        }
        let mut failed = Vec::new();
        if let Some(active) = self.session.active_note().cloned()
            && self.session.is_dirty(&active)
            && !blocked.contains(&active)
            && !self.canvas_views.contains_key(&active)
            && !self.bases_views.contains_key(&active)
            && !self.pdf_views.contains_key(&active)
            && !self.save_active_unlocked(trigger, cx)
        {
            failed.push((active, self.status.clone()));
        }
        self.save_all_dirty_notes(trigger, &blocked, failed, cx)
    }

    /// Flushes pending edits when the app or window loses focus.
    pub(crate) fn flush_on_focus_loss(&mut self, cx: &mut Context<Self>) {
        if !self.has_unsaved_changes() {
            return;
        }
        let _clean = self.flush_pending_edits(cx);
        cx.notify();
    }

    /// Registers the window activation observer that flushes on focus loss.
    pub(crate) fn watch_window_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.main_window = Some(window.window_handle());
        let subscription = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.flush_on_focus_loss(cx);
            }
        });
        self.subscriptions.push(subscription);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use gpui::{AppContext as _, Entity, TestAppContext};
    use painit_core::{NoteContent, NoteId, NotePath};

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Context, EditorSyncMode, Overlay, WorkspaceView};

    const NOTE_PATH: &str = "notes/alpha.md";
    const BODY: &str = "# Alpha\n";
    const VAULT_ROOT: &str = "/mock-vault";

    fn build_view(
        cx: &mut Context<WorkspaceView>,
        backend: Arc<dyn UiBackend>,
        session: crate::session::Session,
    ) -> WorkspaceView {
        let open_note = NoteId::new(NOTE_PATH).expect("valid note id");
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.session.open_note(open_note).expect("open note");
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<WorkspaceView>, Arc<dyn UiBackend>) {
        let (memory, session) = session_with(&[(NOTE_PATH, BODY)], VaultSettings::default());
        let backend: Arc<dyn UiBackend> = memory;
        let view = cx.new(|cx| build_view(cx, Arc::clone(&backend), session));
        (view, backend)
    }

    fn type_text(view: &Entity<WorkspaceView>, cx: &mut impl gpui::AppContext, text: &str) {
        view.update(cx, |view, cx| {
            let editor = view.editor.clone();
            editor.update(cx, |editor, cx| editor.set_content(text, cx));
        });
    }

    fn saved_body(backend: &Arc<dyn UiBackend>) -> String {
        let path = NotePath::parse(NOTE_PATH).expect("valid note path");
        backend
            .read_note(Path::new(VAULT_ROOT), &path)
            .expect("read note")
            .as_str()
            .to_owned()
    }

    #[gpui::test]
    fn autosave_writes_two_seconds_after_typing_stops(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        type_text(&view, cx, "# Alpha\n\nEdited\n");
        cx.run_until_parked();

        assert_eq!(saved_body(&backend), BODY);
        assert!(view.read_with(cx, |view, _| view.session.has_dirty_notes()));

        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        type_text(&view, cx, "# Alpha\n\nStill typing\n");
        cx.run_until_parked();

        cx.executor().advance_clock(Duration::from_millis(1_999));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), BODY);

        cx.executor().advance_clock(Duration::from_millis(1));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "# Alpha\n\nStill typing\n");
        assert!(view.read_with(cx, |view, _| !view.session.has_dirty_notes()));
    }

    #[gpui::test]
    fn autosave_waits_for_a_pause_between_saves(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        type_text(&view, cx, "first");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "first");

        type_text(&view, cx, "second");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "first");
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "second");
    }

    #[gpui::test]
    fn manual_save_is_immediate_and_rearms_the_next_interval(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        type_text(&view, cx, "manual");
        cx.run_until_parked();
        view.update(cx, WorkspaceView::save_active);
        assert_eq!(saved_body(&backend), "manual");

        type_text(&view, cx, "after manual");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "manual");
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(saved_body(&backend), "after manual");
    }

    #[gpui::test]
    fn closing_the_window_flushes_pending_edits(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        type_text(&view, cx, "closing soon");
        cx.run_until_parked();

        let may_close = view.update(cx, WorkspaceView::request_close_window);
        assert!(may_close);
        assert_eq!(saved_body(&backend), "closing soon");
        assert!(view.read_with(cx, |view, _| !view.session.has_dirty_notes()));
    }

    #[gpui::test]
    fn switching_vaults_flushes_pending_edits(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        type_text(&view, cx, "switching soon");
        cx.run_until_parked();

        view.update(cx, |view, cx| {
            view.begin_open_vault(std::path::PathBuf::from("/mock-vault-2"), cx);
        });
        assert_eq!(saved_body(&backend), "switching soon");
        assert!(view.read_with(cx, |view, _| view.loading));
    }

    #[gpui::test]
    fn focus_loss_flushes_pending_edits(cx: &mut TestAppContext) {
        let (memory, session) = session_with(&[(NOTE_PATH, BODY)], VaultSettings::default());
        let backend: Arc<dyn UiBackend> = memory;
        let (view, visual) = cx.add_window_view(|window, cx| {
            let mut view = build_view(cx, Arc::clone(&backend), session);
            view.watch_window_focus(window, cx);
            view
        });
        visual.update(|window, _cx| window.activate_window());
        visual.run_until_parked();

        type_text(&view, &mut *visual, "blurring soon");
        visual.run_until_parked();
        assert_eq!(saved_body(&backend), BODY);

        visual.deactivate_window();
        assert_eq!(saved_body(&backend), "blurring soon");
    }

    #[gpui::test]
    fn autosave_reports_external_changes_instead_of_overwriting(cx: &mut TestAppContext) {
        let (view, backend) = setup(cx);
        let path = NotePath::parse(NOTE_PATH).expect("valid note path");
        backend
            .write_note(Path::new(VAULT_ROOT), &path, &NoteContent::new("external"))
            .expect("external write");

        type_text(&view, cx, "local edit");
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();

        assert_eq!(saved_body(&backend), "external");
        assert!(view.read_with(cx, |view, _| view.conflict.is_some()));
        assert!(view.read_with(cx, |view, _| view.session.has_dirty_notes()));
    }
}
