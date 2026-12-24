//! Regression tests for note and folder encryption actions and their wiring.

use gpui::TestAppContext;
use painit_core::NoteId;

use super::save_tests::setup_memory;
use super::{Overlay, ResyncState, WorkspaceView};

#[gpui::test]
fn encrypting_the_active_note_saves_it_first_and_reports_the_locked_file(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_encrypt_note("a.md.age");
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.sync_active_editor_draft(cx);
        view.resync_state = ResyncState::Running;
        view.encrypt_current_note(cx);
        assert_eq!(view.status, "Encrypting a.md…");
    });
    cx.run_until_parked();

    assert_eq!(memory.note("a.md").as_deref(), Some("typed body\n"));
    assert_eq!(memory.encrypt_note_calls(), vec!["a.md".to_owned()]);
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Encrypted a.md.age");
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
}

#[gpui::test]
fn failed_note_encryption_reports_the_error(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_encrypt_note_error("missing key");
    view.update(cx, WorkspaceView::encrypt_current_note);
    cx.run_until_parked();

    assert_eq!(memory.encrypt_note_calls(), vec!["a.md".to_owned()]);
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            "Could not encrypt note: encryption failed: missing key"
        );
    });
}

#[gpui::test]
fn encrypting_a_folder_normalizes_the_path_and_counts_locked_notes(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("notes/a.md", "body\n")]);
    memory.seed_encrypt_folder(&["notes/a.md.age", "notes/b.md.age"]);
    view.update(cx, |view, cx| {
        view.resync_state = ResyncState::Running;
        view.start_encrypt_folder("/notes/".to_owned(), cx);
        assert_eq!(view.status, "Encrypting notes…");
    });
    cx.run_until_parked();

    assert_eq!(memory.encrypt_folder_calls(), vec!["notes".to_owned()]);
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Encrypted 2 notes");
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
}

#[gpui::test]
fn a_failed_folder_encryption_refreshes_the_list_and_reports_the_error(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("notes/a.md", "body\n")]);
    memory.seed_encrypt_folder_error("disk full");
    memory.seed_encrypted_notes(&["notes/a.md.age"]);
    view.update(cx, |view, cx| {
        view.resync_state = ResyncState::Running;
        view.start_encrypt_folder("notes".to_owned(), cx);
    });
    cx.run_until_parked();

    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            "Could not encrypt folder: encryption failed: disk full"
        );
        assert_eq!(view.encrypted_files, vec!["notes/a.md.age".to_owned()]);
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
    assert_eq!(memory.encrypted_list_calls(), 1);
}

#[gpui::test]
fn encrypting_a_folder_waits_for_unsaved_notes(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("notes/a.md", "body\n")]);
    let note = NoteId::new("notes/a.md").expect("note id");
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.sync_active_editor_draft(cx);
        assert!(view.session.is_dirty(&note));
        view.start_encrypt_folder("notes".to_owned(), cx);
        assert_eq!(
            view.status,
            "Save or close unsaved notes before encrypting a folder"
        );
    });
    assert_eq!(memory.encrypt_folder_calls(), Vec::<String>::new());
}

#[gpui::test]
fn encrypted_file_list_and_decryption_actions_are_wired(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_encrypted_notes(&["secret.md.age", "other.md.age"]);
    memory.seed_decrypt_note("secret.md");
    memory.seed_decrypt_folder(&["secret.md", "other.md"]);

    view.update(cx, |view, cx| {
        view.resync_state = ResyncState::Running;
        view.open_encrypted_files(cx);
        assert_eq!(view.overlay, Overlay::EncryptedFiles);
        assert!(view.encrypted_loading);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.overlay, Overlay::EncryptedFiles);
        assert_eq!(
            view.encrypted_files,
            vec!["secret.md.age".to_owned(), "other.md.age".to_owned()]
        );
        assert!(!view.encrypted_loading);
    });
    assert_eq!(memory.encrypted_list_calls(), 1);

    view.update(cx, |view, cx| {
        view.decrypt_encrypted_file("secret.md.age".to_owned(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Decrypted secret.md");
        assert_eq!(view.pending_note.as_deref(), Some("secret.md"));
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
    assert_eq!(
        memory.decrypt_note_calls(),
        vec!["secret.md.age".to_owned()]
    );
    assert_eq!(memory.encrypted_list_calls(), 2);

    view.update(cx, |view, cx| {
        view.resync_state = ResyncState::Running;
        view.decrypt_all_encrypted(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Decrypted 2 notes");
        assert_eq!(
            view.encrypted_files,
            vec!["secret.md.age".to_owned(), "other.md.age".to_owned()]
        );
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
    assert_eq!(memory.decrypt_folder_calls(), vec![String::new()]);
    assert_eq!(memory.encrypted_list_calls(), 3);
}

#[gpui::test]
fn failed_listing_and_decryption_report_errors(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    memory.seed_encrypted_notes_error("denied");
    view.update(cx, WorkspaceView::open_encrypted_files);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            "Could not list encrypted notes: encryption failed: denied"
        );
        assert!(!view.encrypted_loading);
        assert_eq!(view.overlay, Overlay::EncryptedFiles);
    });

    memory.seed_decrypt_note_error("wrong key");
    view.update(cx, |view, cx| {
        view.resync_state = ResyncState::Running;
        view.decrypt_encrypted_file("secret.md.age".to_owned(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            "Could not decrypt note: encryption failed: wrong key"
        );
        assert_eq!(view.pending_note, None);
    });
    assert_eq!(memory.encrypted_list_calls(), 1);

    memory.seed_encrypted_notes(&["secret.md.age"]);
    memory.seed_decrypt_folder_error("stuck");
    view.update(cx, WorkspaceView::decrypt_all_encrypted);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.status,
            "Could not decrypt notes: encryption failed: stuck"
        );
        assert_eq!(view.encrypted_files, vec!["secret.md.age".to_owned()]);
        assert_eq!(view.resync_state, ResyncState::PendingFollowup);
    });
    assert_eq!(memory.decrypt_folder_calls(), vec![String::new()]);
    assert_eq!(memory.encrypted_list_calls(), 2);
}
