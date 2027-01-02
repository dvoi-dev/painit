//! Tests that drive an opened base: its values, its editors, what it builds on
//! screen and how it follows the vault.

use std::path::Path;
use std::time::Duration;

use gpui::{AppContext as _, Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext};
use painit_core::bases::{CellKind, Value};

use super::BasesView;

fn vault(files: &[(&str, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = directory.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    directory
}

fn open(cx: &mut TestAppContext, root: &Path) -> Entity<BasesView> {
    let files = crate::session::test_support::files_in(root);
    let view = cx.new(|cx| BasesView::new(cx, "t.base".into(), files));
    cx.run_until_parked();
    view
}

fn open_in_window<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
) -> (Entity<BasesView>, &'a mut VisualTestContext) {
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    let files = crate::session::test_support::files_in(root);
    let (view, visual) = cx.add_window_view(|window, cx| {
        let view = BasesView::new(cx, "t.base".into(), files);
        window.focus(&view.focus, cx);
        view
    });
    draw(visual);
    (view, visual)
}

/// Draws twice: the cards layout measures its width in the first frame.
fn draw(visual: &mut VisualTestContext) {
    for _ in 0..2 {
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
    }
}

fn click_on(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual.debug_bounds(selector).expect(selector);
    visual.simulate_click(bounds.center(), Modifiers::default());
    draw(visual);
}

/// The text of every cell, row by row.
fn cells(view: &Entity<BasesView>, cx: &TestAppContext) -> Vec<Vec<String>> {
    view.read_with(cx, |view, _| {
        let table = view.table.as_ref().expect("a table");
        table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.error.clone().unwrap_or_else(|| cell.text.clone()))
                    .collect()
            })
            .collect()
    })
}

fn read(root: &Path, name: &str) -> String {
    std::fs::read_to_string(root.join(name)).unwrap()
}

#[gpui::test]
fn iso_frontmatter_strings_are_dates(cx: &mut TestAppContext) {
    let directory = vault(&[
        (
            "a.md",
            "---\ndue: 2026-05-01\nat: 2026-05-01T10:30:00\nlabel: 2026-05-01\nstamp: 2026-05-01T10:30:00Z\n---\n",
        ),
        ("b.md", "---\ndue: 2025-01-01\n---\n"),
        (".painit/types.json", r#"{"types":{"label":"text"}}"#),
        (
            "t.base",
            "filters: 'due.format(\"YYYY\") == \"2026\"'\nformulas:\n  year: due.year\n  next: due + \"1 week\"\n  gap: (due - date(\"2026-04-30\")).days\n  hour: at.hour\n  label: label + \"!\"\n  stamp: stamp.length\nviews:\n  - type: table\n    name: T\n    order: [file.name, due, formula.year, formula.next, formula.gap, formula.hour, formula.label, formula.stamp]\n",
        ),
    ]);
    let view = open(cx, directory.path());
    assert_eq!(
        cells(&view, cx),
        [[
            "a",
            "2026-05-01",
            "2026",
            "2026-05-08",
            "1",
            "10",
            "2026-05-01!",
            "20"
        ]]
    );
}

#[gpui::test]
fn file_name_has_no_md_and_the_root_folder_is_a_slash(cx: &mut TestAppContext) {
    let directory = vault(&[
        ("Alpha.md", ""),
        ("sub/Beta.md", ""),
        (
            "t.base",
            "filters:\n  and:\n    - 'file.ext == \"md\"'\nviews:\n  - type: table\n    name: Root\n    filters: 'file.name == \"Alpha\" && file.folder == \"/\"'\n    order: [file.name, file.folder]\n  - type: table\n    name: All\n    order: [file.name, file.folder]\n    sort:\n      - property: file.name\n        direction: DESC\n",
        ),
    ]);
    let view = open(cx, directory.path());
    assert_eq!(cells(&view, cx), [["Alpha", "/"]]);
    view.update(cx, |view, cx| view.select_view(1, cx));
    cx.run_until_parked();
    assert_eq!(cells(&view, cx), [["Beta", "sub"], ["Alpha", "/"]]);
}

fn layout_vault(view: &str) -> tempfile::TempDir {
    vault(&[
        ("a.md", "---\nstatus: todo\ndone: false\n---\n"),
        (
            "t.base",
            &format!(
                "filters: 'file.ext == \"md\"'\nviews:\n  - {view}\n    name: V\n    order: [file.name, status, done]\n"
            ),
        ),
    ])
}

fn edits_in_place(
    cx: &mut TestAppContext,
    layout: &str,
    cell: &'static str,
    checkbox: &'static str,
) {
    let directory = layout_vault(layout);
    let (view, visual) = open_in_window(cx, directory.path());
    let editor_focused = |view: &Entity<BasesView>, visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            let view = view.read(cx);
            view.editor.read(cx).focus_handle(cx).is_focused(window)
        })
    };

    click_on(visual, cell);
    assert!(
        view.read_with(visual, |view, _| view.editing.is_some()),
        "{layout}"
    );
    assert!(editor_focused(&view, visual), "{layout}");
    // Keys reach the view only through an editor that is on screen.
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        view.read_with(visual, |view, _| view.editing.is_none()),
        "{layout}"
    );
    assert!(!editor_focused(&view, visual), "{layout}");

    click_on(visual, cell);
    visual.simulate_input("!");
    visual.simulate_keystrokes("enter");
    draw(visual);
    let note = read(directory.path(), "a.md");
    assert!(note.contains('!'), "{layout}: {note}");
    assert!(
        view.read_with(visual, |view, _| view.editing.is_none()),
        "{layout}"
    );

    click_on(visual, checkbox);
    let note = read(directory.path(), "a.md");
    assert!(note.contains("done: true"), "{layout}: {note}");
}

#[gpui::test]
fn cards_edit_their_properties(cx: &mut TestAppContext) {
    edits_in_place(cx, "type: cards", "bases-card-0-1", "bases-card-0-2");
}

#[gpui::test]
fn a_list_edits_its_properties(cx: &mut TestAppContext) {
    edits_in_place(cx, "type: list", "bases-list-0-1", "bases-list-0-2");
}

#[gpui::test]
fn an_indented_list_edits_its_properties(cx: &mut TestAppContext) {
    edits_in_place(
        cx,
        "type: list\n    indentProperties: true",
        "bases-list-0-1",
        "bases-list-0-2",
    );
}

#[gpui::test]
fn a_kanban_board_edits_its_properties(cx: &mut TestAppContext) {
    edits_in_place(cx, "type: kanban", "bases-card-0-1", "bases-card-0-2");
}

const MANY: usize = 400;

fn large_vault(view: &str) -> tempfile::TempDir {
    let directory = vault(&[(
        "t.base",
        &format!(
            "filters: 'file.ext == \"md\"'\nviews:\n  - {view}\n    name: V\n    order: [file.name, status]\n"
        ),
    )]);
    for index in 0..MANY {
        std::fs::write(
            directory.path().join(format!("n{index:03}.md")),
            "---\nstatus: todo\n---\n",
        )
        .unwrap();
    }
    directory
}

#[gpui::test]
fn a_table_builds_only_visible_rows_and_follows_the_cursor(cx: &mut TestAppContext) {
    let directory = large_vault("type: table");
    let (view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-0-1").is_some());
    assert!(visual.debug_bounds("bases-399-1").is_none());

    view.update(visual, |view, cx| {
        view.click_cell(0, 1, false);
        for _ in 1..MANY {
            assert!(view.on_table_key("down", Modifiers::default(), cx));
        }
    });
    draw(visual);
    assert!(visual.debug_bounds("bases-399-1").is_some());
    assert!(visual.debug_bounds("bases-0-1").is_none());

    visual.write_to_clipboard(gpui::ClipboardItem::new_string("done".to_owned()));
    view.update(visual, BasesView::paste_selection);
    draw(visual);
    assert!(read(directory.path(), "n399.md").contains("status: done"));
    assert!(read(directory.path(), "n000.md").contains("status: todo"));
    assert_eq!(
        view.read_with(visual, |view, _| view.selection.cursor),
        (399, 1)
    );
}

#[gpui::test]
fn a_list_builds_only_visible_entries(cx: &mut TestAppContext) {
    let directory = large_vault("type: list");
    let (_view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-list-0-1").is_some());
    assert!(visual.debug_bounds("bases-list-399-1").is_none());
}

#[gpui::test]
fn cards_fill_each_line_and_build_only_visible_ones(cx: &mut TestAppContext) {
    let directory = large_vault("type: cards");
    let (view, visual) = open_in_window(cx, directory.path());
    let first = visual.debug_bounds("bases-card-0-1").expect("first card");
    let second = visual.debug_bounds("bases-card-1-1").expect("second card");
    assert_eq!(first.origin.y, second.origin.y);
    assert!(view.read_with(visual, |view, _| view.items.len() < MANY));
    assert!(visual.debug_bounds("bases-card-399-1").is_none());
}

#[gpui::test]
fn a_kanban_column_builds_only_visible_cards(cx: &mut TestAppContext) {
    let directory = large_vault("type: kanban");
    let (_view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-card-0-1").is_some());
    assert!(visual.debug_bounds("bases-card-399-1").is_none());
}

fn chart_vault(view: &str) -> tempfile::TempDir {
    vault(&[
        ("a.md", "---\nstatus: todo\nrating: 2\n---\n"),
        ("b.md", "---\nstatus: todo\nrating: 3\n---\n"),
        ("c.md", "---\nstatus: done\nrating: 5\n---\n"),
        (
            "t.base",
            &format!(
                "filters: 'file.ext == \"md\"'\nviews:\n  - {view}\n    name: V\n    x: status\n    y: rating\n"
            ),
        ),
    ])
}

#[gpui::test]
fn a_chart_view_draws_one_bar_per_category(cx: &mut TestAppContext) {
    let directory = chart_vault("type: chart");
    let (view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-chart").is_some());
    let first = visual.debug_bounds("bases-chart-bar-0").expect("first bar");
    let second = visual
        .debug_bounds("bases-chart-bar-1")
        .expect("second bar");
    assert_eq!(first.origin.y, second.origin.y);
    assert!(visual.debug_bounds("bases-chart-bar-2").is_none());
    let series = view
        .read_with(visual, |view, _| view.chart.clone())
        .expect("a chart series");
    let points: Vec<(&str, f64)> = series
        .points
        .iter()
        .map(|point| (point.label.as_str(), point.value))
        .collect();
    assert_eq!(points, [("todo", 5.0), ("done", 5.0)]);
}

#[gpui::test]
fn a_chart_view_renders_a_line(cx: &mut TestAppContext) {
    let directory = chart_vault("type: chart\n    chartType: line");
    let (_view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-chart").is_some());
    assert!(visual.debug_bounds("bases-chart-line").is_some());
}

#[gpui::test]
fn a_chart_view_renders_a_pie(cx: &mut TestAppContext) {
    let directory = chart_vault("type: chart\n    chartType: pie");
    let (_view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-chart").is_some());
    assert!(visual.debug_bounds("bases-chart-pie").is_some());
}

#[gpui::test]
fn a_chart_with_nothing_to_plot_says_so(cx: &mut TestAppContext) {
    let directory = vault(&[
        ("a.md", "---\nstatus: todo\n---\n"),
        (
            "t.base",
            "views:\n  - type: chart\n    name: V\n    x: status\n    y: missing\n",
        ),
    ]);
    let (_view, visual) = open_in_window(cx, directory.path());
    assert!(visual.debug_bounds("bases-chart-empty").is_some());
}

const PLAIN: &str = "filters: 'file.ext == \"md\"'\nviews:\n  - type: table\n    name: T\n    order: [file.name, status]\n";

#[gpui::test]
fn a_stale_cell_does_not_overwrite_a_newer_value(cx: &mut TestAppContext) {
    let directory = vault(&[("a.md", "---\nstatus: todo\n---\n"), ("t.base", PLAIN)]);
    let view = open(cx, directory.path());
    let newer = "---\nstatus: doing\n---\n";
    std::fs::write(directory.path().join("a.md"), newer).unwrap();
    view.update(cx, |view, cx| {
        let target = super::EditTarget {
            row: 0,
            col: 1,
            note_path: "a.md".into(),
            property: "status".into(),
            kind: CellKind::Text,
            shown: "todo".into(),
            value: Value::Str("todo".to_owned()),
        };
        view.write_property(&target, "done", cx);
        assert!(
            view.notice
                .as_ref()
                .is_some_and(|notice| notice.contains("changed"))
        );
    });
    assert_eq!(read(directory.path(), "a.md"), newer);
    cx.run_until_parked();
    assert_eq!(cells(&view, cx), [["a", "doing"]]);

    std::fs::write(directory.path().join("a.md"), "---\nstatus: later\n---\n").unwrap();
    view.update(cx, |view, cx| {
        view.click_cell(0, 1, false);
        view.delete_selection(cx);
        assert!(view.notice.is_some());
    });
    assert!(read(directory.path(), "a.md").contains("status: later"));
}

#[gpui::test]
fn a_second_edit_before_the_table_is_rebuilt_is_not_stale(cx: &mut TestAppContext) {
    let directory = vault(&[("a.md", "---\nstatus: todo\n---\n"), ("t.base", PLAIN)]);
    let view = open(cx, directory.path());
    view.update(cx, |view, cx| {
        for value in ["one", "two"] {
            view.click_cell(0, 1, false);
            view.paste_text(value, cx);
            assert_eq!(view.notice, None);
        }
    });
    assert!(read(directory.path(), "a.md").contains("status: two"));
}

#[gpui::test]
fn an_open_base_follows_its_file_and_keeps_an_open_editor(cx: &mut TestAppContext) {
    let directory = vault(&[("a.md", "---\nstatus: todo\n---\n"), ("t.base", PLAIN)]);
    let (view, visual) = open_in_window(cx, directory.path());
    click_on(visual, "bases-0-1");
    visual.simulate_input("?");
    std::fs::write(
        directory.path().join("t.base"),
        PLAIN.replace("[file.name, status]", "[status]"),
    )
    .unwrap();
    visual.executor().advance_clock(Duration::from_secs(2));
    draw(visual);
    view.read_with(visual, |view, cx| {
        assert_eq!(view.table.as_ref().unwrap().columns.len(), 2);
        assert!(view.editor.read(cx).content().contains('?'));
    });

    visual.simulate_keystrokes("escape");
    visual.executor().advance_clock(Duration::from_secs(2));
    draw(visual);
    view.read_with(visual, |view, _| {
        assert_eq!(view.table.as_ref().unwrap().columns.len(), 1);
    });
}

#[gpui::test]
fn a_refresh_reads_changed_notes(cx: &mut TestAppContext) {
    let directory = vault(&[("a.md", "---\nstatus: todo\n---\n"), ("t.base", PLAIN)]);
    let view = open(cx, directory.path());
    std::fs::write(directory.path().join("a.md"), "---\nstatus: done\n---\n").unwrap();
    view.update(cx, |view, cx| {
        view.refresh(cx);
        view.refresh(cx);
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(cells(&view, cx), [["a", "done"]]);
}

#[gpui::test]
fn probe_undo_does_not_bring_back_other_cell(cx: &mut TestAppContext) {
    let directory = vault(&[
        ("a.md", "---\nstatus: first\n---\n"),
        ("b.md", "---\nstatus: second\n---\n"),
        ("t.base", PLAIN),
    ]);
    let (view, visual) = open_in_window(cx, directory.path());
    click_on(visual, "bases-0-1");
    visual.simulate_keystrokes("escape");
    draw(visual);
    click_on(visual, "bases-1-1");
    visual.simulate_keystrokes("ctrl-z");
    draw(visual);
    view.read_with(visual, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), "second");
    });
    visual.simulate_keystrokes("enter");
    draw(visual);
    assert_eq!(read(directory.path(), "b.md"), "---\nstatus: second\n---\n");
    assert_eq!(read(directory.path(), "a.md"), "---\nstatus: first\n---\n");
}

#[gpui::test]
fn probe_title_column_shows_title(cx: &mut TestAppContext) {
    let base = "filters: 'file.ext == \"md\" && title == \"Quarterly\"'\nviews:\n  - type: table\n    name: T\n    order: [file.name, title]\n";
    let directory = vault(&[
        ("a.md", "---\ntitle: Quarterly\n---\n"),
        ("b.md", "---\ntitle: Other\n---\n"),
        ("t.base", base),
    ]);
    let view = open(cx, directory.path());
    assert_eq!(cells(&view, cx), [["a", "Quarterly"]]);
    view.update(cx, |view, cx| {
        view.click_cell(0, 1, false);
        view.paste_text("Annual", cx);
    });
    assert_eq!(
        read(directory.path(), "a.md"),
        "---\ntitle: Annual\n---\n",
        "the title is replaced, not added beside a second title key"
    );
    assert_eq!(
        read(directory.path(), "b.md"),
        "---\ntitle: Other\n---\n",
        "the other note keeps its title"
    );
}

#[gpui::test]
fn probe_base_row_is_not_written(cx: &mut TestAppContext) {
    let base = "views:\n  - type: table\n    name: T\n    order: [file.name, status]\n";
    let directory = vault(&[("t.base", base)]);
    let (view, visual) = open_in_window(cx, directory.path());
    assert_eq!(cells(&view, visual), [["t.base", ""]]);

    // Typing after a click leaves the editor closed, so nothing is submitted.
    click_on(visual, "bases-0-1");
    visual.simulate_keystrokes("x enter");
    draw(visual);
    view.read_with(visual, |view, _| {
        assert!(view.editing.is_none(), "the base row opens no editor");
    });

    // A paste and a Delete over the base row plan no write either.
    view.update(visual, |view, cx| {
        view.click_cell(0, 1, false);
        view.paste_text("x", cx);
        view.click_cell(0, 1, false);
        view.delete_selection(cx);
    });
    assert_eq!(read(directory.path(), "t.base"), base);
}

#[gpui::test]
fn probe_unparseable_frontmatter_refuses_write(cx: &mut TestAppContext) {
    let broken = "---\nstatus: done\nbad: [\n---\n";
    let directory = vault(&[("a.md", broken), ("t.base", PLAIN)]);
    let view = open(cx, directory.path());
    view.update(cx, |view, cx| {
        view.click_cell(0, 1, false);
        view.paste_text("new", cx);
        assert!(
            view.notice
                .as_ref()
                .is_some_and(|notice| notice.contains("frontmatter")),
            "expected a frontmatter notice, got {:?}",
            view.notice
        );
        view.click_cell(0, 1, false);
        view.delete_selection(cx);
        assert!(view.notice.is_some());
    });
    assert_eq!(read(directory.path(), "a.md"), broken);
}

#[gpui::test]
fn probe_declared_number_and_checkbox_are_not_quoted(cx: &mut TestAppContext) {
    let base = "views:\n  - type: table\n    name: T\n    order: [file.name, price, draft]\n";
    let directory = vault(&[
        ("a.md", "---\nstatus: todo\n---\n"),
        (
            ".painit/types.json",
            r#"{"types":{"price":"number","draft":"checkbox"}}"#,
        ),
        ("t.base", base),
    ]);
    let view = open(cx, directory.path());
    view.update(cx, |view, cx| {
        view.click_cell(0, 1, false);
        view.paste_text("5", cx);
        view.click_cell(0, 2, false);
        view.paste_text("true", cx);
    });
    let text = read(directory.path(), "a.md");
    assert!(text.contains("price: 5\n"), "{text:?}");
    assert!(text.contains("draft: true\n"), "{text:?}");
}

#[gpui::test]
fn probe_property_case(cx: &mut TestAppContext) {
    let directory = vault(&[
        ("a.md", "---\nStatus: todo\n---\n"),
        ("t.base", PLAIN),
    ]);
    let view = open(cx, directory.path());
    assert_eq!(cells(&view, cx), [["a", "todo"]]);
    view.update(cx, |view, cx| {
        view.click_cell(0, 1, false);
        view.paste_text("done", cx);
    });
    assert_eq!(read(directory.path(), "a.md"), "---\nStatus: done\n---\n");
}
