//! Regression tests for following links, toggling tasks, and formatting.

use std::path::Path;

use gpui::{Entity, TestAppContext, VisualTestContext};
use painit_core::NoteId;

use super::save_tests::{on_disk, setup, wait_for_autosave};
use super::{Overlay, WorkspaceView};

fn active(view: &Entity<WorkspaceView>, cx: &TestAppContext) -> String {
    view.read_with(cx, |view, _| {
        view.session.active_note().unwrap().as_str().to_owned()
    })
}

fn caret_line(view: &Entity<WorkspaceView>, cx: &TestAppContext) -> usize {
    view.read_with(cx, |view, cx| {
        let editor = view.editor.read(cx);
        editor.content()[..editor.cursor_offset()]
            .matches('\n')
            .count()
    })
}

fn follow(view: &Entity<WorkspaceView>, cx: &mut TestAppContext, target: &str) {
    view.update(cx, |view, cx| view.open_link(target.to_owned(), cx));
    cx.run_until_parked();
}

fn format_on_save(view: &Entity<WorkspaceView>, cx: &mut TestAppContext) {
    view.update(cx, WorkspaceView::toggle_format_on_save);
}

#[gpui::test]
fn a_heading_link_jumps_to_the_heading(cx: &mut TestAppContext) {
    let (view, _) = setup(
        cx,
        &[
            ("a.md", "# Top\n\n[[b#Second]]\n\n# End\n"),
            ("b.md", "# First\n\ntext\n\n# Second\n\nblock ^id\n"),
        ],
    );
    follow(&view, cx, "#End");
    assert_eq!(
        (active(&view, cx).as_str(), caret_line(&view, cx)),
        ("a.md", 4)
    );
    follow(&view, cx, "b#Second");
    assert_eq!(
        (active(&view, cx).as_str(), caret_line(&view, cx)),
        ("b.md", 4)
    );
    follow(&view, cx, "a");
    follow(&view, cx, "b#^id");
    assert_eq!(
        (active(&view, cx).as_str(), caret_line(&view, cx)),
        ("b.md", 6)
    );
    follow(&view, cx, "a#Missing");
    let status = view.read_with(cx, |view, _| view.status.clone());
    assert!(status.contains("Missing"), "{status}");
}

#[gpui::test]
fn a_link_prefers_the_folder_of_its_note(cx: &mut TestAppContext) {
    let (view, _) = setup(
        cx,
        &[
            ("two/start.md", "[[plan]]\n"),
            ("one/plan.md", "one\n"),
            ("two/plan.md", "two\n"),
        ],
    );
    follow(&view, cx, "plan");
    assert_eq!(active(&view, cx), "two/plan.md");
    follow(&view, cx, "../one/plan");
    assert_eq!(active(&view, cx), "one/plan.md");
    follow(&view, cx, "nowhere");
    view.read_with(cx, |view, _| {
        assert!(matches!(&view.overlay, Overlay::CreateLink(name) if name == "nowhere"));
    });
}

#[gpui::test]
fn a_task_in_an_embed_changes_the_embedded_note(cx: &mut TestAppContext) {
    let host = "- [ ] host\n\n![[tasks]]\n";
    let (view, backend) = setup(
        cx,
        &[("a.md", host), ("tasks.md", "- [ ] one\n- [ ] two\n")],
    );
    follow(&view, cx, "painit:task-toggle:2:tasks.md");
    assert_eq!(on_disk(&backend, "tasks.md"), "- [ ] one\n- [x] two\n");
    assert_eq!(on_disk(&backend, "a.md"), host);
    follow(&view, cx, "painit:task-toggle:1");
    assert!(on_disk(&backend, "a.md").starts_with("- [x] host"));
}

#[gpui::test]
fn formatting_during_autosave_leaves_the_caret_line_alone(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "* one\n\ntext\n")]);
    format_on_save(&view, cx);
    view.update(cx, |view, cx| {
        view.editor.clone().update(cx, |editor, cx| {
            let end = editor.content().len() - 1;
            editor.set_selection(end, end, cx);
            editor.insert_text(" more ", cx);
        });
    });
    wait_for_autosave(cx);
    assert_eq!(on_disk(&backend, "a.md"), "- one\n\ntext more \n");
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("words", cx));
        view.save_active(cx);
    });
    assert_eq!(on_disk(&backend, "a.md"), "- one\n\ntext more words\n");
    let caret = view.read_with(cx, |view, cx| view.editor.read(cx).cursor_offset());
    assert_eq!(caret, "- one\n\ntext more words".len());
}

#[gpui::test]
fn a_save_during_a_rescan_is_not_reverted(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "old\n")]);
    // The scan reads the note, then the user saves, then the scan is applied.
    let snapshot =
        crate::session::load_vault(backend.as_ref(), Path::new("/mock-vault").to_path_buf());
    view.update(cx, |view, cx| {
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.set_content("new\n", cx));
        view.save_active(cx);
        view.finish_resync(snapshot, cx);
    });
    let text = view.read_with(cx, |view, cx| view.editor.read(cx).content().to_owned());
    assert_eq!(text, "new\n");
    assert_eq!(on_disk(&backend, "a.md"), "new\n");
}

#[gpui::test]
fn undo_in_a_second_window_belongs_to_the_text_it_shows(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "alpha\n"), ("b.md", "beta\n")]);
    view.update(cx, WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();
    let (key, handle) = view
        .read_with(cx, |view, _| {
            let window = view.workspace_windows.first()?;
            Some((window.key, window.handle?))
        })
        .expect("window opened");
    let show = |note: &str, cx: &mut TestAppContext| {
        let note = NoteId::new(note).unwrap();
        view.update(cx, |view, cx| {
            view.window_open_note(key, note, cx).unwrap();
            view.sync_workspace_windows_from_session(cx);
        });
        cx.run_until_parked();
    };
    let editor = handle
        .read_with(cx, |window, _| window.editor.clone())
        .unwrap();
    editor.update(cx, |editor, cx| editor.insert_text("typed ", cx));
    cx.run_until_parked();

    let mut window = VisualTestContext::from_window(handle.into(), cx);
    let mut undo = |expected: &str| {
        window.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.undo(&crate::text_area::Undo, window, cx);
                assert_eq!(editor.content(), expected);
            });
        });
        window.run_until_parked();
    };

    // Unchanged in the meantime: undo works after coming back.
    show("b.md", cx);
    show("a.md", cx);
    undo("alpha\n");

    editor.update(cx, |editor, cx| editor.insert_text("typed ", cx));
    cx.run_until_parked();
    show("b.md", cx);
    view.update(cx, |view, _| {
        let note = NoteId::new("a.md").unwrap();
        view.session
            .set_note_content(&note, "changed elsewhere".to_owned());
    });
    show("a.md", cx);
    undo("changed elsewhere");
}

/// The link handler a surface showing `note` (a hover card, a stacked tab)
/// builds, fired outside any entity update so it can borrow the app again.
fn fire_surface_link(
    view: &Entity<WorkspaceView>,
    cx: &mut TestAppContext,
    owner: &str,
    target: &str,
) {
    let owner = NoteId::new(owner).expect("owner note");
    let on_link = view.update(cx, |view, cx| view.link_handler(Some(owner), cx));
    cx.update(|app| on_link(target.to_owned(), app));
    cx.run_until_parked();
}

#[gpui::test]
fn a_task_in_a_stacked_tab_changes_that_tabs_note(cx: &mut TestAppContext) {
    let (view, backend) = setup(cx, &[("a.md", "- [ ] a\n"), ("b.md", "- [ ] b\n")]);
    view.update(cx, |view, cx| {
        view.toggle_stacked_tabs(cx);
        view.open_note_in_new_tab(NoteId::new("b.md").unwrap(), cx);
        let a = view
            .session
            .workspace()
            .find_tab_by_note(&NoteId::new("a.md").unwrap())
            .expect("a's tab");
        view.session
            .workspace_mut()
            .activate_tab(a)
            .expect("a again");
    });
    fire_surface_link(&view, cx, "b.md", "painit:task-toggle:1");
    assert_eq!(on_disk(&backend, "b.md"), "- [x] b\n");
    assert_eq!(
        on_disk(&backend, "a.md"),
        "- [ ] a\n",
        "the active note's own task stays as it was"
    );
}

#[gpui::test]
fn probe_toggle_through_transformed_preview(cx: &mut TestAppContext) {
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "- [ ] a\n- [ ] b\n")]);
    memory.set_markdown_transform(Some("\n- [ ] a\n- [ ] b\n"));
    follow(&view, cx, "painit:task-toggle:2");
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory;
    assert_eq!(on_disk(&backend, "a.md"), "- [x] a\n- [ ] b\n");
}

#[gpui::test]
fn a_task_written_by_a_plugin_transform_is_not_toggled(cx: &mut TestAppContext) {
    let source = "```q\n```\n- [ ] a\n- [ ] b\n- [ ] c\n";
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", source)]);
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory.clone();
    // A failing code block renderer banners its error above the note, which
    // shifts every task two lines down in the preview.
    memory.set_markdown_transform(Some(concat!(
        "> **Plugin error:** boom\n\n",
        "```q\n```\n- [ ] a\n- [ ] b\n- [ ] c\n",
    )));
    follow(&view, cx, "painit:task-toggle:5");
    assert_eq!(
        on_disk(&backend, "a.md"),
        "```q\n```\n- [x] a\n- [ ] b\n- [ ] c\n",
        "the box shown for a flips a, not the line that task used to be on"
    );

    // A task list the transform invented has no line in the note.
    memory.set_markdown_transform(Some("\n- [ ] ghost\n- [ ] b\n"));
    view.update(cx, |view, _| {
        view.session
            .apply_plugin_catalog(crate::backend::PluginCatalog::default());
    });
    follow(&view, cx, "painit:task-toggle:2");
    assert_eq!(
        on_disk(&backend, "a.md"),
        "```q\n```\n- [x] a\n- [ ] b\n- [ ] c\n",
        "a plugin-written task must not flip an unrelated source task"
    );
    view.read_with(cx, |view, _| {
        assert!(
            view.status.contains("not in the note"),
            "the refused toggle is reported: {}",
            view.status
        );
    });
}

#[gpui::test]
fn a_task_toggle_waits_for_the_preview_transform(cx: &mut TestAppContext) {
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "- [ ] a\n- [ ] b\n")]);
    memory.set_markdown_transform(Some("\n- [ ] a\n- [ ] b\n"));
    view.update(cx, |view, cx| {
        view.open_link("painit:task-toggle:2".to_owned(), cx);
    });
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory;
    assert_eq!(
        on_disk(&backend, "a.md"),
        "- [ ] a\n- [ ] b\n",
        "the raw line under the click must not be toggled while the transform runs"
    );
    view.read_with(cx, |view, _| {
        assert!(view.pending_task_toggle.is_some());
        assert!(
            view.status.contains("Waiting for the preview transform"),
            "{}",
            view.status
        );
    });
    cx.run_until_parked();
    assert_eq!(on_disk(&backend, "a.md"), "- [x] a\n- [ ] b\n");
    view.read_with(cx, |view, _| {
        assert!(view.pending_task_toggle.is_none());
    });
}
