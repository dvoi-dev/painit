// Adapted from Scoria (MIT, (c) 2026 ragtux).
//! Unit tests for the Live Preview widget scan and row layout.

use super::*;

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
fn a_widget_collapses_its_lines_to_one_row() {
    let source = "a\n```mermaid\nflowchart LR\nA --> B\n```\nb";
    let widgets = detect(source, 0);
    let visible: Vec<usize> = (0..6).collect();
    let theme = Theme::default();
    let rows = layout(
        &visible,
        &widgets,
        &[],
        px(24.0),
        px(600.0),
        16.0,
        &theme,
        None,
    );
    assert_eq!(rows.rows.len(), 3);
    let lines: Vec<usize> = rows.rows.iter().map(|row| row.line).collect();
    assert_eq!(lines, vec![0, 1, 5]);
    assert!(rows.rows.get(1).is_some_and(|row| row.widget.is_some()));
    assert!(rows.height > px(24.0));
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
        px(600.0),
        16.0,
        &Theme::default(),
        None,
    );
    assert_eq!(rows.rows, Vec::new());
}

#[test]
fn widget_heights_are_positive() {
    let source = "```mermaid\nflowchart LR\n    A --> B\n```";
    let widget = detect(source, 99).remove(0);
    assert!(widget.height(px(600.0), 16.0, px(24.0), &Theme::default(), None) > px(0.0));
}
