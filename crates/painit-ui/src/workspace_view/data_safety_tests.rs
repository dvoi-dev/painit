//! Regression tests for edits that used to be lost or left unsaved.

#![allow(
    clippy::assert_is_empty,
    clippy::indexing_slicing,
    reason = "tests index fixed fixtures and assert on small collections"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AppContext as _, ClickEvent, Entity, TestAppContext};
use painit_core::canvas::Point;
use painit_core::{NoteId, NotePath, SplitAxis, VaultChange, VaultChangeBatch};

use super::save_tests::{on_disk, setup, setup_memory, wait_for_autosave};
use super::{RefactorInputKind, RefactorPrompt};
use crate::backend::{UiBackend, VaultSettings};
use crate::session::test_support::{MemoryBackend, session_at};
use crate::workspace_view::{EditorSyncMode, Overlay, UnsavedAction, WorkspaceView};

const EMPTY_CANVAS: &str = "{\"nodes\":[],\"edges\":[]}";

fn id(path: &str) -> NoteId {
    NoteId::new(path).unwrap()
}

fn type_into(view: &Entity<WorkspaceView>, cx: &mut TestAppContext, text: &str) {
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text(text, cx));
    });
}

fn refuse_writes(memory: &MemoryBackend, path: &str) {
    memory
        .failing_writes
        .lock()
        .unwrap()
        .insert(path.to_owned());
}

/// A view over a real folder holding `notes/a.md` and a canvas next to it.
fn canvas_vault(cx: &mut TestAppContext) -> (tempfile::TempDir, Entity<WorkspaceView>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("notes")).unwrap();
    std::fs::write(dir.path().join("notes/Board.canvas"), EMPTY_CANVAS).unwrap();
    let (memory, session) = session_at(
        dir.path().to_path_buf(),
        &[("notes/a.md", "body\n")],
        VaultSettings::default(),
    );
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.session.open_note(id("notes/a.md")).unwrap();
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (dir, view)
}

/// Opens the canvas and adds a card without saving it.
fn dirty_canvas(view: &Entity<WorkspaceView>, cx: &mut TestAppContext) {
    view.update(cx, |view, cx| {
        view.open_external_in_new_tab("notes/Board.canvas".into(), cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        let canvas = view.canvas_views[&id("notes/Board.canvas")].clone();
        canvas.update(cx, |canvas, cx| {
            canvas.add_text_at(Point::new(0.0, 0.0), "unsaved card", cx);
        });
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| assert!(!view.dirty_externals.is_empty()));
}

fn canvas_text(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

#[gpui::test]
fn a_note_that_cannot_be_saved_does_not_stop_the_others(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "a\n"), ("z.md", "z\n")]);
    let backend: Arc<dyn UiBackend> = memory.clone();
    refuse_writes(&memory, "a.md");
    type_into(&view, cx, "typed ");
    view.update(cx, |view, _| {
        view.session.open_note(id("z.md")).unwrap();
        view.session
            .set_note_content(&id("z.md"), "edited z\n".to_owned());
        view.session.open_note(id("a.md")).unwrap();
    });

    wait_for_autosave(cx);
    assert_eq!(on_disk(&backend, "z.md"), "edited z\n");
    view.update(cx, |view, cx| {
        assert!(
            view.status.starts_with("Could not save a.md:"),
            "{}",
            view.status
        );
        assert!(!view.request_close_window(cx));
        assert_eq!(view.status, "Save changes before closing? Unsaved: a.md");
    });
}

#[gpui::test]
fn a_conflicting_note_does_not_stop_the_others(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "a\n"), ("z.md", "z\n")]);
    backend
        .write_note(
            Path::new("/mock-vault"),
            &NotePath::parse("a.md").unwrap(),
            &painit_core::NoteContent::new("outside\n"),
        )
        .unwrap();
    type_into(&view, cx, "typed ");
    view.update(cx, |view, cx| {
        assert!(!view.flush_pending_edits(cx));
        assert!(view.conflict.is_some());
        // Typed while the conflict dialog is up, as another window can.
        view.session.open_note(id("z.md")).unwrap();
        view.session
            .set_note_content(&id("z.md"), "edited z\n".to_owned());
        assert!(!view.flush_pending_edits(cx));
    });
    assert_eq!(on_disk(&backend, "z.md"), "edited z\n");
    assert_eq!(on_disk(&backend, "a.md"), "outside\n");
}

#[gpui::test]
fn moving_an_unopened_note_keeps_what_is_typed_into_it(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "a\n"), ("b.md", "b body\n")]);
    view.update(cx, |view, cx| {
        view.move_note_to_directory(&id("b.md"), "folder", cx);
        assert_eq!(view.editor.read(cx).content(), "b body\n");
    });
    type_into(&view, cx, "typed ");
    wait_for_autosave(cx);
    assert_eq!(on_disk(&backend, "folder/b.md"), "typed b body\n");
}

#[gpui::test]
fn renaming_a_folder_saves_its_dirty_canvas_first(cx: &mut TestAppContext) {
    let (dir, view) = canvas_vault(cx);
    dirty_canvas(&view, cx);
    view.update(cx, |view, cx| view.rename_folder("notes", "archive", cx));
    assert!(canvas_text(dir.path(), "notes/Board.canvas").contains("unsaved card"));
    view.read_with(cx, |view, cx| {
        let moved = &view.canvas_views[&id("archive/Board.canvas")];
        assert_eq!(
            moved.read(cx).path(),
            dir.path().join("archive/Board.canvas")
        );
        assert!(view.dirty_externals.is_empty());
    });
}

#[gpui::test]
fn a_folder_with_an_unsavable_canvas_is_neither_deleted_nor_renamed(cx: &mut TestAppContext) {
    let (dir, view) = canvas_vault(cx);
    dirty_canvas(&view, cx);
    std::fs::write(
        dir.path().join("notes/Board.canvas"),
        "{\"nodes\":[],\"edges\":[],\"other\":1}",
    )
    .unwrap();

    view.update(cx, |view, cx| {
        view.delete_folder("notes", cx);
        view.rename_folder("notes", "archive", cx);
        assert!(view.canvas_views.contains_key(&id("notes/Board.canvas")));
        assert!(view.session.index().unwrap().contains(&id("notes/a.md")));
    });
}

#[gpui::test]
fn discarding_on_vault_switch_drops_canvas_edits(cx: &mut TestAppContext) {
    let (dir, view) = canvas_vault(cx);
    dirty_canvas(&view, cx);
    let next = tempfile::tempdir().unwrap();
    let next_root = next.path().to_path_buf();
    view.update(cx, |view, _| {
        view.overlay = Overlay::ConfirmUnsaved(UnsavedAction::OpenVault(next_root));
    });
    let window = cx.add_empty_window();
    window.update(|window, cx| {
        view.update(cx, |view, cx| {
            view.confirm_unsaved_discard(&ClickEvent::default(), window, cx);
            assert!(view.dirty_externals.is_empty());
            assert!(!view.has_unsaved_changes());
        });
    });
    cx.run_until_parked();

    assert_eq!(canvas_text(dir.path(), "notes/Board.canvas"), EMPTY_CANVAS);
    view.read_with(cx, |view, _| {
        assert!(!view.loading);
        assert!(view.canvas_views.is_empty(), "{}", view.status);
    });
}

#[gpui::test]
fn saved_workspaces_bring_canvas_tabs_back_as_canvases(cx: &mut TestAppContext) {
    let (dir, view) = canvas_vault(cx);
    let canvas = id("notes/Board.canvas");
    view.update(cx, |view, cx| {
        view.open_external_in_new_tab("notes/Board.canvas".into(), cx);
        view.save_workspace_named("one", cx);
        view.canvas_views.clear();
        view.external_subscriptions.clear();
        view.load_workspace_named("one", cx);
        assert!(view.canvas_views.contains_key(&canvas));
        assert!(view.external_subscriptions.contains_key(&canvas));
    });

    view.update(cx, |view, cx| {
        let layout = super::helpers::workspace_node_value(view.session.workspace().root());
        view.canvas_views.clear();
        view.external_subscriptions.clear();
        view.restore_main_workspace_layout(&layout, super::WindowFlag::from(false), Vec::new(), cx);
        assert!(view.canvas_views.contains_key(&canvas));
        assert_eq!(view.session.workspace().find_tabs_by_note(&canvas).len(), 1);
    });

    std::fs::remove_file(dir.path().join("notes/Board.canvas")).unwrap();
    view.update(cx, |view, cx| {
        view.load_workspace_named("one", cx);
        assert!(
            view.session
                .workspace()
                .find_tabs_by_note(&canvas)
                .is_empty()
        );
        assert!(view.canvas_views.is_empty());
    });
}

fn rename_outside(
    view: &Entity<WorkspaceView>,
    memory: &MemoryBackend,
    cx: &mut TestAppContext,
    from: &str,
    to: &str,
) {
    let from = NotePath::parse(from).unwrap();
    let to = NotePath::parse(to).unwrap();
    memory
        .rename_note(&PathBuf::from("/mock-vault"), &from, &to)
        .unwrap();
    view.update(cx, |view, cx| {
        view.handle_change_batch(
            VaultChangeBatch {
                changes: vec![VaultChange::Renamed { from, to }],
                ..VaultChangeBatch::default()
            },
            cx,
        );
    });
    cx.run_until_parked();
}

#[gpui::test]
fn an_external_rename_keeps_the_note_in_its_second_window(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "body\n")]);
    view.update(cx, WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();

    rename_outside(&view, &memory, cx, "a.md", "b.md");

    view.read_with(cx, |view, _| {
        assert_eq!(view.workspace_windows.len(), 1);
        let workspace = &view.workspace_windows[0].workspace;
        assert_eq!(workspace.find_tabs_by_note(&id("b.md")).len(), 1);
        assert_eq!(workspace.tab_count(), 1);
    });
}

#[gpui::test]
fn an_external_rename_onto_the_shown_clean_note_never_leaves_stale_text(cx: &mut TestAppContext) {
    let (view, memory) = setup_memory(cx, &[("a.md", "from a\n"), ("b.md", "from b\n")]);
    view.update(cx, |view, _| {
        view.session.open_note(id("b.md")).unwrap();
        view.session
            .set_note_content(&id("b.md"), "typed in b\n".to_owned());
        view.session.open_note(id("a.md")).unwrap();
    });

    rename_outside(&view, &memory, cx, "a.md", "b.md");

    view.read_with(cx, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), "typed in b\n");
        assert!(view.conflict.is_some());
    });
}

#[gpui::test]
fn every_pane_of_a_second_window_follows_typing(cx: &mut TestAppContext) {
    let (view, _backend) = setup(cx, &[("a.md", "body\n")]);
    view.update(cx, WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();
    let (key, handle) = view.read_with(cx, |view, _| {
        let window = &view.workspace_windows[0];
        (window.key, window.handle.expect("window opened"))
    });
    view.update(cx, |view, cx| {
        view.window_split(key, SplitAxis::Horizontal, cx).unwrap();
        view.sync_workspace_windows_from_session(cx);
    });
    cx.run_until_parked();

    handle
        .update(cx, |window, _, cx| {
            window
                .editor
                .clone()
                .update(cx, |editor, cx| editor.insert_text("NEW ", cx));
        })
        .unwrap();
    cx.run_until_parked();

    let shown = handle
        .update(cx, |window, _, _| window.pane_contents())
        .unwrap();
    assert_eq!(shown, ["NEW body\n", "NEW body\n"]);
}

fn confirm_replace_all(view: &Entity<WorkspaceView>, cx: &mut TestAppContext) {
    view.update(cx, |view, cx| {
        view.search_input
            .clone()
            .update(cx, |input, cx| input.load_content("word", cx));
        view.vault_replace_input
            .clone()
            .update(cx, |input, cx| input.load_content("term", cx));
        view.vault_replace_all(cx);
        assert_eq!(view.status, "Searching 2 notes\u{2026}");
    });
    cx.run_until_parked();
}

#[gpui::test]
fn replace_all_runs_in_the_background_and_keeps_text_typed_meanwhile(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "word\n"), ("b.md", "word\n")]);
    confirm_replace_all(&view, cx);
    view.update(cx, |view, cx| {
        let Overlay::ConfirmReplaceAll(request) = view.overlay.clone() else {
            unreachable!("a confirmation");
        };
        view.apply_replace_all(&request, cx);
        assert_eq!(view.status, "Replacing in 2 notes\u{2026}");
        assert!(!view.request_close_window(cx));
    });
    assert_eq!(on_disk(&backend, "a.md"), "word\n");
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typed ", cx));
    });

    cx.run_until_parked();

    assert_eq!(on_disk(&backend, "b.md"), "term\n");
    view.read_with(cx, |view, cx| {
        assert!(view.replace_progress.is_none());
        assert_eq!(view.editor.read(cx).content(), "typed word\n");
        assert!(view.session.is_dirty(&id("a.md")));
        assert!(view.conflict.is_some());
    });
}

#[gpui::test]
fn renaming_a_tag_previews_then_applies(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "#old\n"), ("b.md", "#old\n")]);
    view.update(cx, |view, cx| {
        view.open_refactor_tag(cx);
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("old", cx));
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("new", cx));
        view.submit_refactor_input(cx);
        assert_eq!(view.status, "Checking 2 notes\u{2026}");
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "a.md"), "#old\n");
    view.update(cx, |view, cx| {
        let Overlay::Refactor(RefactorPrompt::Confirm { rule, preview }) = view.overlay.clone()
        else {
            unreachable!("a confirmation");
        };
        assert_eq!((preview.files, preview.changes), (2, 2));
        assert_eq!(preview.notes.len(), 2);
        view.apply_refactor_rule(&rule, cx);
        assert_eq!(view.status, "Applying in 2 notes\u{2026}");
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "a.md"), "#new\n");
    assert_eq!(on_disk(&backend, "b.md"), "#new\n");
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Renamed 2 tags in 2 notes");
    });
}

#[gpui::test]
fn renaming_a_heading_from_the_dialog_updates_links(cx: &mut TestAppContext) {
    let (view, backend) = setup(
        cx,
        &[
            ("a.md", "# Plan\n## Steps\n"),
            ("b.md", "See [[a#Steps]]\n"),
        ],
    );
    view.update(cx, |view, cx| {
        view.editor.clone().update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line: 2, column: 1 }, cx);
        });
        view.open_rename_heading(cx);
        assert!(matches!(
            view.overlay,
            Overlay::Refactor(RefactorPrompt::Input(RefactorInputKind::Heading { .. }))
        ));
    });
    view.read_with(cx, |view, cx| {
        let input = view.dialog_input.read(cx);
        assert_eq!(input.content(), "Steps");
        assert_eq!(input.selection_range(), 0.."Steps".len());
    });
    view.update(cx, |view, cx| {
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("Next", cx));
        view.submit_refactor_input(cx);
        assert_eq!(view.status, "Checking 2 notes\u{2026}");
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "a.md"), "# Plan\n## Steps\n");
    view.update(cx, |view, cx| {
        let Overlay::Refactor(RefactorPrompt::Confirm { rule, preview }) = view.overlay.clone()
        else {
            unreachable!("a confirmation");
        };
        assert_eq!((preview.files, preview.changes), (2, 2));
        view.apply_refactor_rule(&rule, cx);
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "a.md"), "# Plan\n## Next\n");
    assert_eq!(on_disk(&backend, "b.md"), "See [[a#Next]]\n");
}
