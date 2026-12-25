//! Regression tests for text that used to be lost between editor and disk.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use painit_core::{NoteId, NotePath};

use crate::backend::{UiBackend, VaultSettings};
use crate::session::test_support::{MemoryBackend, session_with};
use crate::workspace_view::{EditorSyncMode, Overlay, UnsavedAction, WorkspaceView};

pub(super) fn setup_memory(
    cx: &mut TestAppContext,
    notes: &[(&str, &str)],
) -> (Entity<WorkspaceView>, Arc<MemoryBackend>) {
    let (memory, session) = session_with(notes, VaultSettings::default());
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory.clone();
    let first = NoteId::new(notes.first().unwrap().0).unwrap();
    let view_backend = Arc::clone(&backend);
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, view_backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.session.open_note(first).unwrap();
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (view, memory)
}

pub(super) fn setup(
    cx: &mut TestAppContext,
    notes: &[(&str, &str)],
) -> (Entity<WorkspaceView>, Arc<dyn UiBackend>) {
    let (view, memory) = setup_memory(cx, notes);
    let backend: Arc<dyn UiBackend> = memory;
    (view, backend)
}

pub(super) fn on_disk(backend: &Arc<dyn UiBackend>, path: &str) -> String {
    backend
        .read_note(Path::new("/mock-vault"), &NotePath::parse(path).unwrap())
        .unwrap()
        .into_string()
}

pub(super) fn wait_for_autosave(cx: &TestAppContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
}

#[gpui::test]
fn typing_keeps_line_endings_and_the_byte_order_mark(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "\u{feff}one\r\ntwo\r\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("X", cx));
    });
    wait_for_autosave(cx);
    assert_eq!(on_disk(&backend, "a.md"), "\u{feff}Xone\r\ntwo\r\n");
}

#[gpui::test]
fn a_second_window_still_saves_after_losing_focus(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();
    let handle = view
        .read_with(cx, |view, _| {
            view.workspace_windows
                .first()
                .and_then(|window| window.handle)
        })
        .expect("window opened");
    let mut window = VisualTestContext::from_window(handle.into(), cx);
    window.update(|window, _| window.activate_window());
    window.run_until_parked();
    window.deactivate_window();
    window.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.workspace_windows.len()),
        1
    );

    window.update(|window, _| window.activate_window());
    window.run_until_parked();
    handle
        .update(cx, |window, _, cx| {
            window
                .editor
                .clone()
                .update(cx, |editor, cx| editor.insert_text("NEW ", cx));
        })
        .unwrap();
    wait_for_autosave(cx);
    assert_eq!(on_disk(&backend, "a.md"), "NEW body\n");
}

#[gpui::test]
fn opening_another_vault_clears_the_previous_vaults_pinned_tabs(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    let tab = view.read_with(cx, |view, _| {
        view.session.workspace().focused_tab().expect("a tab").id()
    });
    let snapshot = crate::session::load_vault(backend.as_ref(), "/mock-vault-2".into()).unwrap();
    view.update(cx, |view, cx| {
        view.pinned_tabs.insert(tab);
        view.finish_open_vault(Ok(snapshot), painit_core::VaultWindowState::default(), cx);
        assert!(
            view.pinned_tabs.is_empty(),
            "the new vault's tab ids restart and must not inherit pins"
        );
    });
}

#[gpui::test]
fn opening_another_vault_drops_the_old_vaults_views(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    let snapshot = crate::session::load_vault(backend.as_ref(), "/mock-vault-2".into()).unwrap();
    view.update(cx, |view, cx| {
        view.open_external("Board.canvas".into(), cx);
        assert_eq!(view.canvas_views.len(), 1);
        view.finish_open_vault(Ok(snapshot), painit_core::VaultWindowState::default(), cx);
        assert_eq!(view.canvas_views.len(), 0);
        assert!(view.dirty_externals.is_empty());
    });
}

#[gpui::test]
fn replace_all_waits_for_agreement(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "one word\n"), ("b.md", "a word\n")]);
    view.update(cx, |view, cx| {
        view.search_input
            .clone()
            .update(cx, |input, cx| input.load_content("word", cx));
        view.vault_replace_input
            .clone()
            .update(cx, |input, cx| input.load_content("term", cx));
        view.vault_replace_all(cx);
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "b.md"), "a word\n");

    view.update(cx, |view, cx| {
        let request = match view.overlay.clone() {
            Overlay::ConfirmReplaceAll(request) => Some(request),
            _ => None,
        }
        .expect("a confirmation");
        assert_eq!((request.scope.files, request.scope.occurrences), (2, 2));
        view.apply_replace_all(&request, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), "one term\n");
    });
    assert_eq!(on_disk(&backend, "b.md"), "a term\n");
}

#[gpui::test]
fn restoring_a_version_can_be_undone(cx: &mut TestAppContext) {
    let (view, _backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("unsaved ", cx));
        let note = NoteId::new("a.md").unwrap();
        view.restore_note_text(&note, "older\r\n".to_owned(), cx)
            .unwrap();
        assert_eq!(view.editor.read(cx).content(), "older\n");
        assert_eq!(view.session.note_content(&note), Some("older\n"));
    });
    let editor = view.read_with(cx, |view, _| view.editor.clone());
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.undo(&crate::text_area::Undo, window, cx);
        });
        assert_eq!(editor.read(cx).content(), "unsaved body\n");
    });
}

#[gpui::test]
fn text_typed_while_a_vault_loads_is_saved(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    let snapshot = crate::session::load_vault(backend.as_ref(), "/mock-vault-2".into()).unwrap();
    view.update(cx, |view, cx| {
        let note = NoteId::new("a.md").unwrap();
        view.session.set_note_content(&note, "typed\n".to_owned());
        view.loaded_note = None;
        view.finish_open_vault(Ok(snapshot), painit_core::VaultWindowState::default(), cx);
    });
    assert_eq!(on_disk(&backend, "a.md"), "typed\n");
}

#[gpui::test]
fn renaming_a_dirty_note_saves_it_first(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.rename_note(
            &NoteId::new("a.md").unwrap(),
            NotePath::parse("b.md").unwrap(),
            cx,
        );
        assert_eq!(view.status, "Renamed note to b.md");
    });
    assert_eq!(on_disk(&backend, "b.md"), "typed body\n");
    assert!(
        backend
            .read_note(Path::new("/mock-vault"), &NotePath::parse("a.md").unwrap())
            .is_err()
    );
}

#[gpui::test]
fn deleting_a_dirty_note_saves_it_first(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.delete_note(&NoteId::new("a.md").unwrap(), cx);
        assert_eq!(view.status, "Deleted a.md");
    });
    assert!(
        backend
            .read_note(Path::new("/mock-vault"), &NotePath::parse("a.md").unwrap())
            .is_err()
    );
}

#[gpui::test]
fn renaming_a_folder_with_a_dirty_note_saves_it_first(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("notes/a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.rename_folder("notes", "archive", cx);
        assert_eq!(view.status, "Renamed folder notes to archive");
    });
    assert_eq!(on_disk(&backend, "archive/a.md"), "typed body\n");
}

#[gpui::test]
fn folder_rename_remaps_and_folder_delete_closes_external_tabs(cx: &mut TestAppContext) {
    let (view, _backend) = setup(cx, &[("notes/a.md", "body\n")]);
    let canvas = NoteId::new("notes/Board.canvas").expect("canvas id");
    let base = NoteId::new("notes/Tasks.base").expect("base id");
    let pdf = NoteId::new("notes/Paper.pdf").expect("pdf id");
    view.update(cx, |view, cx| {
        view.open_external_in_new_tab("notes/Board.canvas".into(), cx);
        view.open_external_in_new_tab("notes/Tasks.base".into(), cx);
        view.open_external_in_new_tab("notes/Paper.pdf".into(), cx);
        assert!(view.canvas_views.contains_key(&canvas));
        assert!(view.bases_views.contains_key(&base));
        assert!(view.pdf_views.contains_key(&pdf));
        assert_eq!(view.external_subscriptions.len(), 2);
    });

    view.update(cx, |view, cx| view.rename_folder("notes", "archive", cx));
    let moved_canvas = NoteId::new("archive/Board.canvas").expect("moved canvas");
    let moved_base = NoteId::new("archive/Tasks.base").expect("moved base");
    let moved_pdf = NoteId::new("archive/Paper.pdf").expect("moved pdf");
    view.read_with(cx, |view, cx| {
        assert_eq!(view.status, "Renamed folder notes to archive");
        assert!(view.canvas_views.contains_key(&moved_canvas));
        assert!(!view.canvas_views.contains_key(&canvas));
        assert_eq!(
            view.canvas_views
                .get(&moved_canvas)
                .expect("moved canvas view")
                .read(cx)
                .path(),
            Path::new("/mock-vault/archive/Board.canvas")
        );
        assert!(view.bases_views.contains_key(&moved_base));
        assert!(!view.bases_views.contains_key(&base));
        assert_eq!(
            view.bases_views
                .get(&moved_base)
                .expect("moved bases view")
                .read(cx)
                .path(),
            Path::new("/mock-vault/archive/Tasks.base")
        );
        assert!(view.pdf_views.contains_key(&moved_pdf));
        assert!(!view.pdf_views.contains_key(&pdf));
        assert_eq!(
            view.pdf_views
                .get(&moved_pdf)
                .expect("moved pdf view")
                .read(cx)
                .path(),
            Path::new("/mock-vault/archive/Paper.pdf")
        );
        assert!(view.external_subscriptions.contains_key(&moved_canvas));
        assert!(view.external_subscriptions.contains_key(&moved_base));
        assert!(!view.external_subscriptions.contains_key(&canvas));
        assert!(!view.external_subscriptions.contains_key(&base));
        for moved in [&moved_canvas, &moved_base, &moved_pdf] {
            assert_eq!(view.session.workspace().find_tabs_by_note(moved).len(), 1);
        }
        for old in [&canvas, &base, &pdf] {
            assert_eq!(view.session.workspace().find_tabs_by_note(old).len(), 0);
        }
    });

    view.update(cx, |view, cx| view.delete_folder("archive", cx));
    view.read_with(cx, |view, _| {
        assert!(view.canvas_views.is_empty());
        assert!(view.bases_views.is_empty());
        assert!(view.pdf_views.is_empty());
        assert!(view.external_subscriptions.is_empty());
        assert!(view.dirty_externals.is_empty());
        for moved in [&moved_canvas, &moved_base, &moved_pdf] {
            assert_eq!(view.session.workspace().find_tabs_by_note(moved).len(), 0);
        }
    });
}

#[gpui::test]
fn opening_and_committing_git_flushes_pending_edits(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.open_git(cx);
        assert_eq!(view.overlay, Overlay::Git);
    });
    assert_eq!(on_disk(&backend, "a.md"), "typed body\n");

    view.update(cx, |view, cx| {
        view.editor.clone().update(cx, |editor, cx| {
            let end = editor.content().len();
            editor.set_selection(end, end, cx);
            editor.insert_text("more ", cx);
        });
        view.git_message_input
            .clone()
            .update(cx, |input, cx| input.load_content("Update", cx));
        view.submit_git_commit(cx);
    });
    assert_eq!(on_disk(&backend, "a.md"), "typed body\nmore ");
}

#[gpui::test]
fn confirming_unsaved_discard_closes_the_tab_without_writing(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "body\n")]);
    let note = NoteId::new("a.md").unwrap();
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        let tab = view.session.workspace().focused_tab().expect("a tab").id();
        view.overlay = Overlay::ConfirmUnsaved(UnsavedAction::CloseTab {
            tab,
            note: note.clone(),
        });
    });

    let window = cx.add_empty_window();
    window.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.confirm_unsaved_discard(&gpui::ClickEvent::default(), window, cx);
        });
    });

    assert_eq!(on_disk(&backend, "a.md"), "body\n");
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Discarded changes and closed tab");
        assert_eq!(view.overlay, Overlay::None);
        assert_eq!(view.session.workspace().tabs().count(), 0);
        assert_eq!(view.session.active_note(), None);
        assert!(!view.session.has_dirty_notes());
        assert_eq!(view.loaded_note, None);
        assert_eq!(view.loaded_tab, None);
    });
}

#[gpui::test]
fn confirming_unsaved_discard_for_a_vault_switch_drops_every_draft(cx: &mut TestAppContext) {
    let (view, _backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
        view.overlay = Overlay::ConfirmUnsaved(UnsavedAction::OpenVault(std::path::PathBuf::from(
            "/mock-vault-2",
        )));
    });

    let window = cx.add_empty_window();
    window.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.confirm_unsaved_discard(&gpui::ClickEvent::default(), window, cx);
        });
    });

    view.read_with(cx, |view, _| {
        assert!(!view.session.has_dirty_notes());
        assert_eq!(view.overlay, Overlay::None);
        assert!(view.loading);
        assert_eq!(view.status, "Opening /mock-vault-2…");
    });
}
