//! The editor's slash-command menu.
//!
//! Rows are built by the workspace from [`painit_core::slash`] suggestions plus
//! any template notes; this module owns only the visible list, its selection,
//! and the highlight styling.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, ParentElement, ScrollHandle, SharedString, Styled, div,
    prelude::*, px,
};
use painit_core::NoteId;
use painit_core::slash::Command;

use crate::theme::{FONT_UI_SMALL, FONT_UI_SMALLER, RADIUS_M, RADIUS_S, Theme};

/// Maximum rows shown at once.
pub const VISIBLE_ROWS: usize = 10;

/// What accepting a slash row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashAction {
    /// Run one of the built-in slash commands.
    Command(Command),
    /// Insert the content of a template note.
    Template(NoteId),
    /// Expand a declarative snippet pack entry, carrying its trigger.
    Snippet(String),
}

/// One row of the slash menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlashRow {
    /// Action accepting the row performs.
    pub action: SlashAction,
    /// Primary label.
    pub label: String,
    /// Muted description trailing the label.
    pub detail: String,
    /// Byte ranges of `label` that matched the query.
    pub ranges: Vec<Range<usize>>,
}

/// The slash menu rows and the selected row.
#[derive(Debug, Default)]
pub struct SlashPopover {
    rows: Vec<SlashRow>,
    selected: usize,
    scroll: ScrollHandle,
}

impl SlashPopover {
    /// Creates an empty menu.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the rows, keeping the selection when the list did not change.
    pub fn set_rows(&mut self, mut rows: Vec<SlashRow>) {
        rows.truncate(VISIBLE_ROWS);
        if rows == self.rows {
            self.selected = self.selected.min(rows.len().saturating_sub(1));
            self.scroll.scroll_to_item(self.selected);
            return;
        }
        self.rows = rows;
        self.selected = 0;
        self.scroll.scroll_to_item(self.selected);
    }

    /// Removes every row.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.selected = 0;
    }

    /// Returns whether the menu has no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Returns the selected row index.
    #[must_use]
    pub const fn selected(&self) -> usize {
        self.selected
    }

    /// Returns a row by index.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<&SlashRow> {
        self.rows.get(index)
    }

    /// Moves the selection by `delta`, wrapping at both ends.
    pub fn select(&mut self, delta: i32) {
        if self.rows.is_empty() {
            return;
        }
        let len = i64::try_from(self.rows.len()).unwrap_or(1);
        let current = i64::try_from(self.selected).unwrap_or(0);
        let next = (current + i64::from(delta)).rem_euclid(len);
        self.selected = usize::try_from(next).unwrap_or(0);
        self.scroll.scroll_to_item(self.selected);
    }

    /// Renders the menu; `on_accept` receives the clicked row index.
    #[must_use]
    pub fn render(&self, theme: &Theme, on_accept: Rc<dyn Fn(usize, &mut App)>) -> AnyElement {
        let mut list = div()
            .id("editor-slash-commands")
            .flex()
            .flex_col()
            .max_h(px(240.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .rounded(px(RADIUS_M))
            .shadow_lg()
            .p(px(4.0))
            .gap(px(2.0));
        for (index, command) in self.rows.iter().enumerate() {
            let selected = index == self.selected;
            let label = command.label.clone();
            let detail = command.detail.clone();
            let ranges = command.ranges.clone();
            let handler = Rc::clone(&on_accept);
            let mut row = div()
                .id(SharedString::from(format!("editor-slash-{index}")))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .on_click(move |_event, _window, cx| handler(index, cx))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.foreground)
                        .child(highlighted(label, &ranges, theme)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(detail),
                );
            row = if selected {
                row.bg(theme.secondary_container)
            } else {
                row.hover(|style| style.bg(theme.hover))
            };
            list = list.child(row);
        }
        list.into_any_element()
    }
}

/// Renders a label with matched byte ranges highlighted.
fn highlighted(text: String, ranges: &[Range<usize>], theme: &Theme) -> AnyElement {
    let highlights: Vec<(Range<usize>, gpui::HighlightStyle)> = ranges
        .iter()
        .filter(|range| {
            range.start < range.end
                && range.end <= text.len()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
        .map(|range| {
            (
                range.clone(),
                gpui::HighlightStyle {
                    color: Some(theme.primary),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..gpui::HighlightStyle::default()
                },
            )
        })
        .collect();
    if highlights.is_empty() {
        return div().child(SharedString::from(text)).into_any_element();
    }
    gpui::StyledText::new(text)
        .with_highlights(highlights)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{SlashAction, SlashPopover, SlashRow, VISIBLE_ROWS};
    use painit_core::slash::Command;

    fn row(label: &str) -> SlashRow {
        SlashRow {
            action: SlashAction::Command(Command::Callout),
            label: label.to_owned(),
            detail: String::new(),
            ranges: Vec::new(),
        }
    }

    #[test]
    fn rows_are_truncated_and_selection_wraps() {
        let mut popover = SlashPopover::new();
        popover.set_rows((0..VISIBLE_ROWS + 3).map(|_| row("x")).collect());
        assert!(popover.row(VISIBLE_ROWS).is_none());
        popover.select(-1);
        assert_eq!(popover.selected(), VISIBLE_ROWS - 1);
        popover.select(1);
        assert_eq!(popover.selected(), 0);
        popover.clear();
        assert!(popover.is_empty());
    }

    #[gpui::test]
    fn keyboard_selection_scrolls_the_list(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, Render, Window, div, prelude::*, px};

        use crate::theme::Theme;

        struct View {
            popover: SlashPopover,
        }

        impl Render for View {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div().w(px(320.0)).h(px(600.0)).child(
                    self.popover
                        .render(&Theme::default(), std::rc::Rc::new(|_, _| {})),
                )
            }
        }

        let (view, visual) = cx.add_window_view(|_window, _cx| {
            let mut popover = SlashPopover::new();
            popover.set_rows((0..VISIBLE_ROWS).map(|_| row("row")).collect());
            View { popover }
        });
        let initial = view.read_with(&*visual, |view, _| view.popover.scroll.offset().y);
        visual.update(|_window, cx| {
            view.update(cx, |view, cx| {
                view.popover.select(-1);
                cx.notify();
            });
        });
        visual.run_until_parked();
        let scrolled = view.read_with(&*visual, |view, _| {
            assert_eq!(view.popover.selected(), VISIBLE_ROWS - 1);
            let offset = view.popover.scroll.offset().y;
            assert!(offset < initial, "the last row scrolls into view");
            offset
        });
        visual.update(|_window, cx| {
            view.update(cx, |view, cx| {
                view.popover.select(1);
                cx.notify();
            });
        });
        visual.run_until_parked();
        view.read_with(&*visual, |view, _| {
            assert_eq!(view.popover.selected(), 0);
            assert!(
                view.popover.scroll.offset().y > scrolled,
                "wrapping back scrolls up"
            );
        });
    }
}
