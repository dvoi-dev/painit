//! Regression tests for templates, note creation, properties, export,
//! recording, and history.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::audio_actions::CloseRoute;
use super::*;
use crate::backend::VaultSettings;
use crate::backend::{AudioRecording, RecordingOwner};
use crate::session::test_support::{MemoryBackend, session_with};

/// A workspace over `notes` with the first one open in the editor.
fn workspace(
    cx: &mut gpui::TestAppContext,
    notes: &[(&str, &str)],
    settings: VaultSettings,
) -> (Arc<MemoryBackend>, gpui::Entity<WorkspaceView>) {
    let (memory, mut session) = session_with(notes, settings);
    memory.disable_watcher();
    let (first, _) = notes.first().expect("a note");
    let first = NoteId::new(*first).expect("note id");
    let _tab = session.open_note(first).expect("open note");
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (memory, view)
}

#[gpui::test]
fn template_date_and_time_use_the_configured_formats(cx: &mut gpui::TestAppContext) {
    let settings = VaultSettings {
        templates: Some(painit_core::settings::TemplatesConfig {
            date_format: Some("[day] YYYY".to_owned()),
            time_format: Some("[hour] YYYY".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let (_memory, view) = workspace(cx, &[("T.md", "{{date}} / {{time}}")], settings);
    view.update(cx, |view, _| {
        let text = view.expand_template("T", "title").expect("expands");
        assert!(text.starts_with("day 2"), "{text}");
        assert!(text.contains(" / hour 2"), "{text}");
    });
}

#[gpui::test]
fn property_names_are_never_overwritten_or_duplicated(cx: &mut gpui::TestAppContext) {
    let source = "---\ntags: [work, urgent]\ntopics: [b]\n---\n";
    let (_memory, view) = workspace(cx, &[("a.md", source)], VaultSettings::default());
    for (target, typed) in [
        (PropertyEditTarget::New, "tags"),
        (PropertyEditTarget::New, "tags: other"),
        (
            PropertyEditTarget::Key {
                key: "topics".to_owned(),
            },
            "tags",
        ),
    ] {
        view.update(cx, |view, cx| {
            view.property_edit = Some(PropertyEdit {
                note: NoteId::new("a.md").expect("id"),
                target,
                initial: String::new(),
            });
            view.commit_property_edit(typed, cx);
            assert_eq!(view.status, "Property already exists: tags");
            assert_eq!(view.editor.read(cx).content(), source);
        });
    }
}

#[gpui::test]
fn clearing_all_history_asks_for_confirmation_first(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "one\n")], VaultSettings::default());
    memory
        .save_recovery_snapshot(std::path::Path::new("/mock-vault"), "b.md", "old", 7)
        .expect("snapshot");
    let visual = cx.add_empty_window();
    view.update(visual, |view, cx| {
        view.open_recovery(cx);
        view.overlay = Overlay::ConfirmClearHistory;
        assert_eq!(memory.recovery_texts("b.md"), ["old"]);
        view.clear_recovery_history(cx);
        assert_eq!(view.overlay, Overlay::Recovery);
        assert_eq!(memory.recovery_texts("b.md"), Vec::<String>::new());
    });
}

#[gpui::test]
fn pdf_export_never_replaces_an_existing_file(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("paper.md", "# Notes\n")], VaultSettings::default());
    view.update(cx, |view, _| {
        view.session
            .create_vault_file("paper.pdf", b"downloaded")
            .expect("seed pdf");
    });
    view.update(cx, WorkspaceView::export_active_pdf);
    cx.run_until_parked();
    assert_eq!(memory.attachment("paper.pdf").expect("kept"), b"downloaded");
    let export = memory.attachment("paper 1.pdf").expect("export");
    assert!(export.starts_with(b"%PDF"));
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Exported paper 1.pdf");
    });
}

/// The content of the one recording `memory` holds, with its path.
/// Its kept file has to be gone once it is in the vault.
fn recording(memory: &MemoryBackend) -> String {
    let forgotten = memory.forgotten_recordings.lock().expect("lock").clone();
    assert_eq!(forgotten, [PathBuf::from("/data/recording.wav")]);
    let paths = memory.attachment_paths();
    let [path] = paths.as_slice() else {
        unreachable!("one recording, got {paths:?}");
    };
    assert_eq!(memory.attachment(path).expect("bytes"), b"RIFF");
    path.clone()
}

#[gpui::test]
fn a_recording_follows_its_renamed_note_while_another_is_open(cx: &mut gpui::TestAppContext) {
    let notes = [("meeting.md", "# Meeting\n"), ("other.md", "# Other\n")];
    let (memory, view) = workspace(cx, &notes, VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        let note = NoteId::new("meeting.md").expect("id");
        view.rename_note(&note, NotePath::parse("2026.md").expect("path"), cx);
        view.open_note(NoteId::new("other.md").expect("id"), cx);
        view.stop_audio_recording(cx);
    });
    cx.run_until_parked();
    let path = recording(&memory);
    let renamed = memory.note("2026.md").expect("renamed note");
    assert!(renamed.contains(&path), "{renamed}");
    assert_eq!(memory.note("other.md").as_deref(), Some("# Other\n"));
}

#[gpui::test]
fn a_recording_stays_with_its_vault_after_a_switch(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        view.start_open_vault(PathBuf::from("/mock-vault-two"), cx);
    });
    cx.run_until_parked();
    view.update(cx, WorkspaceView::stop_audio_recording);
    cx.run_until_parked();
    let path = recording(&memory);
    assert_eq!(
        memory.note("a.md").expect("note"),
        format!("# A\n![[{path}]]\n")
    );
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, format!("Recorded {path} in /mock-vault"));
    });
}

#[gpui::test]
fn a_recording_is_kept_when_its_note_is_gone(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        let _update =
            view.session
                .apply_external_changes(vec![painit_core::VaultChange::Removed {
                    path: NotePath::parse("a.md").expect("path"),
                }]);
        view.stop_audio_recording(cx);
    });
    cx.run_until_parked();
    let path = recording(&memory);
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, format!("Saved recording at {path}"));
    });
}

#[gpui::test]
fn new_notes_use_the_configured_location(cx: &mut gpui::TestAppContext) {
    let mut settings = VaultSettings::default();
    settings.app.new_file_location = Some("folder".to_owned());
    settings.app.set_new_file_folder_path("Inbox");
    let notes = [("work/a.md", "# A\n"), ("root.md", "# Root\n")];
    let (memory, view) = workspace(cx, &notes, settings);
    view.update(cx, |view, cx| {
        view.open_dialog(DialogMode::NewNote, cx);
        assert_eq!(view.dialog_input.read(cx).content(), "Inbox/Untitled.md");
        view.overlay = Overlay::None;
        view.create_link_note("Linked".to_owned(), cx);
        view.create_link_note("work/Placed".to_owned(), cx);
        view.create_switcher_note("Switched", cx);
        // An existing note is opened, not copied into the folder.
        view.create_switcher_note("root", cx);
    });
    assert!(memory.note("Inbox/Linked.md").is_some());
    assert!(memory.note("work/Placed.md").is_some());
    assert!(memory.note("Inbox/Switched.md").is_some());
    assert!(memory.note("Inbox/root.md").is_none());
}

#[gpui::test]
fn smart_list_indent_follows_the_setting(cx: &mut gpui::TestAppContext) {
    for (enabled, expected) in [(true, "- a\n- "), (false, "- a\n")] {
        let mut settings = VaultSettings::default();
        settings.app.smart_indent_list = Some(enabled);
        let (_memory, view) = workspace(cx, &[("a.md", "- a")], settings);
        view.update(cx, |view, cx| {
            view.apply_vault_settings(cx);
            view.editor.update(cx, |editor, cx| {
                editor.set_selection(3, 3, cx);
                editor.insert_smart_newline(cx);
                assert_eq!(editor.content(), expected);
            });
        });
    }
}

#[gpui::test]
fn a_recording_that_misses_its_note_goes_to_a_fallback_file(cx: &mut gpui::TestAppContext) {
    let mut settings = VaultSettings::default();
    settings.app.attachment_folder_path = Some("media".to_owned());
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], settings);
    memory.set_audio_recording_data(b"RIFF");
    // The note's attachment and the attachment folder both refuse the write.
    memory.failing_attachments.store(2, Ordering::Relaxed);
    view.update(cx, WorkspaceView::start_audio_recording);
    view.update(cx, WorkspaceView::stop_audio_recording);
    cx.run_until_parked();
    let path = recording(&memory);
    assert!(!path.contains('/'), "vault root: {path}");
    view.read_with(cx, |view, _| {
        assert!(view.status.contains(&path), "{}", view.status);
    });
}

#[gpui::test]
fn closing_the_window_saves_a_running_recording(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        assert!(view.request_close_window(cx));
    });
    let path = recording(&memory);
    assert!(memory.note("a.md").expect("note").contains(&path));
}

#[gpui::test]
fn closing_saves_the_recording_of_a_deleted_note(cx: &mut gpui::TestAppContext) {
    let notes = [("a.md", "# A\n"), ("b.md", "# B\n")];
    let (memory, view) = workspace(cx, &notes, VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        view.open_note(NoteId::new("b.md").expect("id"), cx);
        view.delete_note(&NoteId::new("a.md").expect("id"), cx);
        assert!(view.request_close_window(cx));
    });
    recording(&memory);
    assert_eq!(memory.note("b.md").as_deref(), Some("# B\n"));
}

/// Records, then closes while the next `failures` attachment writes fail.
fn close_with_failing_writes(
    cx: &mut gpui::TestAppContext,
    failures: usize,
) -> (Arc<MemoryBackend>, gpui::Entity<WorkspaceView>) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    memory.set_audio_recording_data(b"RIFF");
    memory
        .failing_attachments
        .store(failures, Ordering::Relaxed);
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        assert!(!view.request_close_window(cx));
        assert_eq!(
            view.overlay,
            Overlay::ConfirmDiscardRecording(CloseRoute::Window)
        );
        assert!(view.audio.error.contains("refused"), "{}", view.audio.error);
    });
    (memory, view)
}

#[gpui::test]
fn the_window_stays_open_while_a_recording_cannot_be_written(cx: &mut gpui::TestAppContext) {
    // Two failures for the first close, two for the first retry.
    let (memory, view) = close_with_failing_writes(cx, 4);
    let visual = cx.add_empty_window();
    visual.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(!view.retry_close(CloseRoute::Window, window, cx));
            assert_eq!(
                view.overlay,
                Overlay::ConfirmDiscardRecording(CloseRoute::Window)
            );
            assert!(view.retry_close(CloseRoute::Window, window, cx));
        });
    });
    recording(&memory);
}

#[gpui::test]
fn discarding_the_recording_closes_the_window(cx: &mut gpui::TestAppContext) {
    let (memory, view) = close_with_failing_writes(cx, usize::MAX);
    let visual = cx.add_empty_window();
    visual.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(view.discard_recording_and_close(CloseRoute::Window, window, cx));
        });
    });
    assert_eq!(memory.attachment_paths(), Vec::<String>::new());
    assert_eq!(memory.forgotten_recordings.lock().expect("lock").len(), 1);
}

#[gpui::test]
fn discarding_the_recording_still_asks_about_unsaved_notes(cx: &mut gpui::TestAppContext) {
    let (memory, view) = close_with_failing_writes(cx, usize::MAX);
    memory
        .failing_writes
        .lock()
        .expect("lock")
        .insert("a.md".to_owned());
    let visual = cx.add_empty_window();
    visual.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.editor
                .update(cx, |editor, cx| editor.insert_text("typed", cx));
            view.sync_active_editor_draft(cx);
            assert!(!view.discard_recording_and_close(CloseRoute::Window, window, cx));
            assert_eq!(
                view.overlay,
                Overlay::ConfirmUnsaved(UnsavedAction::CloseWindow)
            );
        });
    });
}

#[gpui::test]
fn cancelling_the_discard_dialog_keeps_the_recording(cx: &mut gpui::TestAppContext) {
    let (memory, view) = close_with_failing_writes(cx, 2);
    view.update(cx, |view, cx| {
        // What Cancel and Escape do.
        view.overlay = Overlay::None;
        view.stop_audio_recording(cx);
    });
    cx.run_until_parked();
    recording(&memory);
}

/// Leaves a recording for `note` in the vault `root`, as a crash does.
fn lose_recording(memory: &MemoryBackend, root: &str, note: &str) {
    let owner = RecordingOwner {
        root: PathBuf::from(root),
        note: NoteId::new(note).expect("id"),
        folder: None,
    };
    let recording = AudioRecording {
        path: PathBuf::from("/data/recording.wav"),
        bytes: b"RIFF".to_vec(),
    };
    let mut lost = memory.lost_recordings.lock().expect("lock");
    lost.push((owner, recording));
}

#[gpui::test]
fn a_recording_that_was_cut_off_is_saved_to_its_note(cx: &mut gpui::TestAppContext) {
    // In the open vault, and in one that is not open.
    for root in ["/mock-vault", "/other-vault"] {
        let note = "---\ntitle: A\n---\n# A\n";
        let (memory, view) = workspace(cx, &[("a.md", note)], VaultSettings::default());
        lose_recording(&memory, root, "a.md");
        view.update(cx, |view, cx| view.recover_recordings(cx));
        cx.run_until_parked();
        let path = recording(&memory);
        let saved = memory.note("a.md").expect("note");
        assert!(saved.starts_with(note), "{saved}");
        assert!(saved[note.len()..].contains(&path), "{saved}");
        view.read_with(cx, |view, _| {
            assert!(view.status.starts_with("Recovered"), "{}", view.status);
            assert!(view.status.contains(&path), "{}", view.status);
        });
    }
}

#[gpui::test]
fn a_recording_that_was_cut_off_survives_the_loss_of_its_note(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    lose_recording(&memory, "/mock-vault", "gone.md");
    view.update(cx, |view, cx| view.recover_recordings(cx));
    cx.run_until_parked();
    recording(&memory);
    assert_eq!(memory.note("a.md").as_deref(), Some("# A\n"));
}

#[gpui::test]
fn a_recovered_recording_that_cannot_be_saved_stays_on_disk(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    memory
        .failing_attachments
        .store(usize::MAX, Ordering::Relaxed);
    lose_recording(&memory, "/mock-vault", "a.md");
    view.update(cx, |view, cx| view.recover_recordings(cx));
    cx.run_until_parked();
    assert!(memory.forgotten_recordings.lock().expect("lock").is_empty());
    view.update(cx, |view, cx| {
        assert!(
            view.status.contains("/data/recording.wav"),
            "{}",
            view.status
        );
        assert!(view.request_close_window(cx), "closing is not held up");
    });
}

#[gpui::test]
fn stopping_picks_up_what_a_recorder_that_ended_left(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "# A\n")], VaultSettings::default());
    lose_recording(&memory, "/mock-vault", "a.md");
    view.update(cx, WorkspaceView::stop_audio_recording);
    cx.run_until_parked();
    let path = recording(&memory);
    assert!(memory.note("a.md").expect("note").contains(&path));
}
