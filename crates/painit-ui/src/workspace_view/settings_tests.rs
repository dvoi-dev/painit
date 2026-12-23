//! Regression tests for settings that used to change nothing.

use gpui::{Entity, TestAppContext};
use painit_core::NoteId;
use painit_core::settings::AppConfig;

use super::save_tests::setup;
use super::{ExternalKind, FileTreeRow, Overlay, WorkspaceView};
use crate::preview::{LineBreaks, PageWidth, PropertyDisplay, ReadingOptions};
use crate::session::test_support::add_attachment;

fn note(path: &str) -> NoteId {
    NoteId::new(path).unwrap()
}

fn configure(
    view: &Entity<WorkspaceView>,
    cx: &mut TestAppContext,
    change: impl FnOnce(&mut AppConfig),
) {
    view.update(cx, |view, cx| {
        let mut app = view.session.vault_settings().unwrap().app.clone();
        change(&mut app);
        view.session.update_app(app.clone()).unwrap();
        view.apply_app_settings(&app, cx);
    });
}

fn exists(view: &Entity<WorkspaceView>, cx: &TestAppContext, path: &str) -> bool {
    view.read_with(cx, |view, _| {
        view.session.index().unwrap().note(&note(path)).is_some()
    })
}

#[gpui::test]
fn deleting_asks_first_unless_turned_off(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n"), ("b.md", "b\n"), ("Old/c.md", "c\n")]);
    view.update(cx, |view, cx| view.request_delete_note(&note("b.md"), cx));
    assert!(exists(&view, cx, "b.md"));
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::ConfirmDelete(_)));
    });

    configure(&view, cx, |app| app.prompt_delete = Some(false));
    view.update(cx, |view, cx| {
        view.request_delete_note(&note("b.md"), cx);
        view.request_delete_folder("Old", cx);
        assert!(matches!(view.overlay, Overlay::None));
    });
    assert!(!exists(&view, cx, "b.md"));
    assert!(!exists(&view, cx, "Old/c.md"));
}

#[gpui::test]
fn a_new_tab_can_open_in_the_background(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n"), ("b.md", "b\n"), ("c.md", "c\n")]);
    let active = |cx: &TestAppContext| {
        view.read_with(cx, |view, _| view.session.active_note().cloned().unwrap())
    };
    view.update(cx, |view, cx| view.open_note_in_new_tab(note("b.md"), cx));
    assert_eq!(active(cx), note("b.md"));

    configure(&view, cx, |app| app.focus_new_tab = Some(false));
    view.update(cx, |view, cx| view.open_note_in_new_tab(note("c.md"), cx));
    assert_eq!(active(cx), note("b.md"));
    view.read_with(cx, |view, cx| {
        assert_eq!(view.session.workspace().tabs().count(), 3);
        assert_eq!(view.editor.read(cx).content(), "b\n");
    });
}

#[gpui::test]
fn excluded_files_stay_out_of_search_and_mentions(cx: &mut TestAppContext) {
    let (view, _) = setup(
        cx,
        &[
            ("Topic.md", "word\n"),
            ("Archive/b.md", "word about topic\n"),
            ("Archives.md", "word\n"),
        ],
    );
    configure(&view, cx, |app| {
        app.set_ignore_filters(vec!["Archive/".to_owned()]);
    });
    view.read_with(cx, |view, _| {
        let hits = view
            .session
            .search_full_text(&painit_core::FullTextQuery::new("word"));
        let mut paths: Vec<_> = hits.iter().map(|hit| hit.path.clone()).collect();
        paths.sort();
        assert_eq!(paths, ["Archives.md", "Topic.md"]);

        let rows = view.session.quick_switch_items("b", 10);
        assert!(rows.iter().any(|row| row.path == "Archive/b.md"));
        let rows = view.session.quick_switch_items("a", 10);
        assert_eq!(rows.last().unwrap().path, "Archive/b.md");

        let index = view.session.index().unwrap();
        let mentions = crate::panes::unlinked_incoming(index, &note("Topic.md"));
        assert_eq!(mentions.count, 1);
        let mentions = mentions.without(|note| view.session.is_excluded(note.as_str()));
        assert_eq!((mentions.count, mentions.groups.len()), (0, 0));
        assert!(index.note(&note("Archive/b.md")).is_some());
    });
}

#[gpui::test]
fn the_file_tree_lists_other_files_on_request(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let external = |cx: &mut TestAppContext| {
        view.update(cx, |view, _| {
            view.left_visible = true;
            view.sidebar_tab = super::SidebarTab::Files;
            view.refresh_sidebar_cache();
            view.sidebar_cache
                .file_tree
                .rows
                .iter()
                .filter_map(|row| match row {
                    FileTreeRow::External { title, kind, .. } => Some((title.clone(), *kind)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
    };
    view.update(cx, |view, _| {
        add_attachment(&mut view.session, "data.zip");
        add_attachment(&mut view.session, "board.canvas");
    });
    assert_eq!(external(cx), [("board".to_owned(), ExternalKind::Canvas)]);
    configure(&view, cx, |app| app.show_unsupported_files = Some(true));
    assert_eq!(
        external(cx),
        [
            ("board".to_owned(), ExternalKind::Canvas),
            ("data.zip".to_owned(), ExternalKind::Unsupported),
        ]
    );
}

#[test]
fn reading_view_follows_the_settings_and_keeps_its_look_without_them() {
    assert_eq!(
        ReadingOptions::from_app(&AppConfig::default()),
        ReadingOptions::default()
    );
    let app = AppConfig {
        strict_line_breaks: Some(false),
        readable_line_length: Some(false),
        properties_in_document: Some("source".to_owned()),
        ..AppConfig::default()
    };
    assert_eq!(
        ReadingOptions::from_app(&app),
        ReadingOptions {
            line_breaks: LineBreaks::Keep,
            properties: PropertyDisplay::Source,
            width: PageWidth::Full,
        }
    );
}
