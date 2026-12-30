//! Unit tests for the Live Preview widget scan and row layout.

use super::*;

struct Probe;

impl gpui::Render for Probe {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

/// Runs `f` with a window, so text measurement uses the real text system.
fn with_window<R>(cx: &mut gpui::TestAppContext, f: impl FnOnce(&gpui::Window) -> R) -> R {
    let (_view, visual) = cx.add_window_view(|_window, _cx| Probe);
    visual.update(|window, _cx| f(window))
}

fn kinds(source: &str, active: usize) -> Vec<(WidgetKind, usize, usize)> {
    detect(source, active)
        .into_iter()
        .map(|widget| (widget.kind, widget.start, widget.end))
        .collect()
}

#[test]
fn mermaid_and_math_fences_become_widgets() {
    let source = "```mermaid\nflowchart LR\n    A --> B\n```\n\n```math\nx^2\n```\n";
    assert_eq!(
        kinds(source, 99),
        vec![(WidgetKind::Mermaid, 0, 3), (WidgetKind::Math, 5, 7),]
    );
}

#[test]
fn a_widget_is_source_on_the_caret_line() {
    let source = "```mermaid\nflowchart LR\n    A --> B\n```";
    assert_eq!(kinds(source, 4), vec![(WidgetKind::Mermaid, 0, 3)]);
    assert_eq!(kinds(source, 1), Vec::new());
    assert_eq!(kinds(source, 2), Vec::new());
    assert_eq!(kinds(source, 0), Vec::new());
}

#[test]
fn display_math_is_found_in_one_line_or_many() {
    assert_eq!(
        kinds("before\n$$x^2$$\nafter", 0),
        vec![(WidgetKind::Math, 1, 1)]
    );
    assert_eq!(
        kinds("$$\n\\frac{a}{b}\n$$", 99),
        vec![(WidgetKind::Math, 0, 2)]
    );
}

#[test]
fn callouts_tables_and_media_are_widgets() {
    let source = "> [!note] Title\n> body\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![[pic.png|300]]";
    assert_eq!(
        kinds(source, 99),
        vec![
            (WidgetKind::Callout, 0, 1),
            (WidgetKind::Table, 3, 5),
            (WidgetKind::Media, 7, 7),
        ]
    );
}

#[test]
fn a_rule_below_text_with_a_pipe_is_no_table() {
    assert_eq!(kinds("Foo | Bar\n---\ntext", 99), Vec::new());
    assert_eq!(kinds("| a | b |\n| --- |\ntext", 99), Vec::new());
}

#[test]
fn a_table_stays_a_widget_on_the_caret_line() {
    let source = "| a | b |\n| --- | --- |\n| 1 | 2 |";
    assert_eq!(kinds(source, 1), vec![(WidgetKind::Table, 0, 2)]);
    assert_eq!(kinds(source, 99), vec![(WidgetKind::Table, 0, 2)]);
}

#[gpui::test]
fn table_geometry_locates_cells_and_their_text_rects(cx: &mut gpui::TestAppContext) {
    let source = "| a | b |\n| --- | --- |\n| 1 | 2 |";
    let widget = detect(source, 99).remove(0);
    with_window(cx, |window| {
        let geometry = widget
            .table_geometry(px(400.0), 16.0, None, window)
            .expect("a table has geometry");
        assert_eq!(geometry.columns.len(), 2);
        assert_eq!(geometry.rows.len(), 2);
        let (x, y, width, height) = geometry
            .cell_text_rect(0, 0)
            .expect("the header cell has a rect");
        assert!(x > px(0.0) && y > px(0.0));
        assert!(width > px(0.0) && height > px(0.0));
        let column = *geometry
            .columns
            .get(1)
            .expect("the table has a second column");
        let row = *geometry.rows.get(1).expect("the table has a body row");
        assert_eq!(
            geometry.locate(
                px(column.x + column.width / 2.0),
                px(row.top + row.height / 2.0)
            ),
            Some((1, 1))
        );
    });
}

#[gpui::test]
fn the_active_cell_reads_its_source_text(cx: &mut gpui::TestAppContext) {
    let source = "| a | b |\n| --- | --- |\n| **bold** | y |";
    let mut widget = detect(source, 99).remove(0);
    with_window(cx, |window| {
        let parsed_width = widget
            .table_geometry(px(900.0), 16.0, None, window)
            .expect("a table has geometry")
            .columns
            .first()
            .expect("the table has a first column")
            .width;
        let cursor = source.find("bold").expect("the cell has text");
        widget.editing = Some(TableCaret {
            cursor,
            selection: None,
            cell_selection: None,
            focused: true,
        });
        assert_eq!(
            widget
                .active_table_cell()
                .map(|(row, col, range)| (row, col, &source[range])),
            Some((1, 0, "**bold**"))
        );
        let editing_width = widget
            .table_geometry(px(900.0), 16.0, None, window)
            .expect("a table has geometry")
            .columns
            .first()
            .expect("the table has a first column")
            .width;
        assert!(editing_width > parsed_width);
    });
}

#[gpui::test]
fn a_widget_collapses_its_lines_to_one_row(cx: &mut gpui::TestAppContext) {
    let source = "a\n```mermaid\nflowchart LR\nA --> B\n```\nb";
    let widgets = detect(source, 0);
    let visible: Vec<usize> = (0..6).collect();
    let theme = Theme::default();
    with_window(cx, |window| {
        let rows = layout(
            &visible,
            &widgets,
            &[],
            px(24.0),
            &|_| px(24.0),
            &|widget| {
                widgets.get(widget).map_or(px(24.0), |widget| {
                    widget.height(px(600.0), 16.0, px(24.0), &theme, None, window)
                })
            },
        );
        assert_eq!(rows.rows.len(), 3);
        let lines: Vec<usize> = rows.rows.iter().map(|row| row.line).collect();
        assert_eq!(lines, vec![0, 1, 5]);
        assert!(rows.rows.get(1).is_some_and(|row| row.widget.is_some()));
        assert!(rows.height > px(24.0));
    });
}

#[test]
fn a_folded_block_is_not_a_widget() {
    let source = "```mermaid\nflowchart LR\nA --> B\n```";
    let widgets = detect(source, 99);
    let rows = layout(
        &[0, 1, 2, 3],
        &widgets,
        &[0, 1, 2, 3],
        px(24.0),
        &|_| px(24.0),
        &|_| px(24.0),
    );
    assert_eq!(rows.rows, Vec::new());
}

#[gpui::test]
fn widget_heights_are_positive(cx: &mut gpui::TestAppContext) {
    let source = "```mermaid\nflowchart LR\n    A --> B\n```";
    let widget = detect(source, 99).remove(0);
    with_window(cx, |window| {
        assert!(
            widget.height(px(600.0), 16.0, px(24.0), &Theme::default(), None, window) > px(0.0)
        );
    });
}

#[test]
fn text_rows_keep_their_own_heights() {
    let rows = layout(
        &[0, 1, 2],
        &[],
        &[],
        px(24.0),
        &|line| if line == 1 { px(60.0) } else { px(24.0) },
        &|_| px(24.0),
    );
    let tops: Vec<Pixels> = rows.rows.iter().map(|row| row.top).collect();
    assert_eq!(tops, vec![px(0.0), px(24.0), px(84.0)]);
    assert_eq!(rows.row_at(px(70.0)), Some(1));
}

#[test]
fn a_line_is_covered_by_its_own_row_or_the_widget_over_it() {
    let source = "a\n```mermaid\nflowchart LR\n```\nb\nc";
    let rows = layout(
        &[0, 1, 2, 3, 4, 5],
        &detect(source, 0),
        &[],
        px(24.0),
        &|_| px(24.0),
        &|_| px(24.0),
    );
    let covering: Vec<Option<usize>> = (0..6).map(|line| rows.row_covering(line)).collect();
    assert_eq!(
        covering,
        vec![Some(0), Some(1), Some(1), Some(1), Some(2), Some(3)]
    );
}

#[gpui::test]
fn a_table_widget_keeps_its_natural_width_and_scrolls(cx: &mut gpui::TestAppContext) {
    let source = "| flag | meaning | default |\n| --- | --- | --- |\n| -d, --delay | Pause between video frames in ms | automatic |";
    let widget = detect(source, 99).remove(0);
    let theme = Theme::default();
    with_window(cx, |window| {
        let wide = widget.height(px(900.0), 16.0, px(24.0), &theme, None, window);
        let narrow = widget.height(px(360.0), 16.0, px(24.0), &theme, None, window);
        // Two rows with one line each: margins, borders, padding and text lines.
        let one_line = px(2.0_f32.mul_add(12.0 + 24.0, 12.0 + 2.0) + 1.0);
        assert!(wide >= one_line, "{wide:?} < {one_line:?}");
        assert!(narrow >= one_line, "{narrow:?} < {one_line:?}");
        let geometry = widget
            .table_geometry(px(360.0), 16.0, None, window)
            .expect("a table has geometry");
        let total: f32 = geometry
            .columns
            .iter()
            .map(|column| column.width)
            .sum::<f32>()
            + 2.0;
        assert!(
            total > 360.0,
            "the table keeps its natural width and scrolls: {total}"
        );
    });
}

#[gpui::test]
fn a_table_widget_is_tall_enough_for_all_its_rows_and_its_bottom_border(
    cx: &mut gpui::TestAppContext,
) {
    let mut source = String::from("| a | b |\n| --- | --- |");
    for _ in 0..20 {
        source.push_str("\n| 1 | 2 |");
    }
    let widget = detect(&source, 99).remove(0);
    with_window(cx, |window| {
        let height = widget.height(px(800.0), 16.0, px(24.0), &Theme::default(), None, window);
        // 12 margins + 2 outer border + 21 rows * (12 padding + 24 line) + 20 row borders.
        let expected = 21.0_f32.mul_add(36.0, 12.0 + 2.0) + 20.0;
        assert!(
            f32::from(height) >= expected - 0.01,
            "{height:?} < {expected}"
        );
    });
}

#[gpui::test]
fn a_cell_of_spaces_is_as_tall_as_a_cell_of_text(cx: &mut gpui::TestAppContext) {
    let source = "| a | b |\n| --- | --- |\n| 1 | 2 |\n|  |  |";
    let widget = detect(source, 99).remove(0);
    with_window(cx, |window| {
        let geometry = widget
            .table_geometry(px(400.0), 16.0, None, window)
            .expect("a table has geometry");
        let text = geometry.rows.get(1).expect("a body row");
        let blank = geometry.rows.get(2).expect("a blank row");
        assert_eq!(blank.height, text.height);
    });
}

#[test]
fn a_shorter_fence_inside_a_longer_one_does_not_close_it() {
    let source = "````markdown\n```mermaid\nflowchart LR\n```\n````\n\n![[image.png]]";
    let widgets = detect(source, 99);
    let found: Vec<(WidgetKind, usize)> = widgets
        .iter()
        .map(|widget| (widget.kind, widget.start))
        .collect();
    assert_eq!(found, [(WidgetKind::Media, 6)]);
}

#[test]
fn live_embed_resolver_matches_notes_and_attachments_like_the_index() {
    let resolver = LiveEmbedResolver::new(
        PathBuf::from("/vault"),
        vec![
            "Note.md".to_owned(),
            "Sub/Other.MD".to_owned(),
            "Sub/Double.md.md".to_owned(),
        ],
        vec!["img/Pic.PNG".to_owned()],
    );
    assert_eq!(resolver.resolve("Note").as_deref(), Some("Note.md"));
    assert_eq!(resolver.resolve("note.md").as_deref(), Some("Note.md"));
    assert_eq!(resolver.resolve("Note.MD").as_deref(), Some("Note.md"));
    assert_eq!(resolver.resolve("Other").as_deref(), Some("Sub/Other.MD"));
    assert_eq!(
        resolver.resolve("Sub/Other").as_deref(),
        Some("Sub/Other.MD")
    );
    assert_eq!(
        resolver.resolve("sub/other.md").as_deref(),
        Some("Sub/Other.MD")
    );
    assert_eq!(resolver.resolve("/Other").as_deref(), Some("Sub/Other.MD"));
    assert_eq!(
        resolver.resolve("Double.md").as_deref(),
        Some("Sub/Double.md.md")
    );
    assert_eq!(
        resolver.resolve("Sub/Double.md").as_deref(),
        Some("Sub/Double.md.md")
    );
    assert_eq!(resolver.resolve("Double").as_deref(), None);
    assert_eq!(resolver.resolve("pic.png").as_deref(), Some("img/Pic.PNG"));
    assert_eq!(
        resolver.resolve("img/pic.png").as_deref(),
        Some("img/Pic.PNG")
    );
    assert_eq!(resolver.resolve("missing").as_deref(), None);
}
