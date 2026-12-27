//! The Outline pane: filtering, folding, and moving sections.

use super::helpers::{OutlineFold, filter_outline_rows, visible_outline_rows};
use super::*;

/// A heading being dragged in the outline pane.
#[derive(Debug, Clone)]
struct OutlineDrag {
    line: u32,
    title: SharedString,
}

/// The floating card shown while an outline heading is dragged.
struct OutlineGhost {
    title: SharedString,
    theme: Theme,
}

impl Render for OutlineGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(self.theme.surface_high)
            .border_1()
            .border_color(self.theme.accent)
            .text_size(px(FONT_UI_SMALL))
            .text_color(self.theme.foreground)
            .child(self.title.clone())
    }
}

impl WorkspaceView {
    /// Shows or hides the Outline pane's search filter.
    pub(super) fn toggle_outline_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_show_search = !self.outline_show_search;
        if self.outline_show_search {
            let handle = self.outline_filter_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Empties the Outline pane's filter while keeping its field focused.
    pub(super) fn clear_outline_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.outline_filter_input
            .update(cx, |input, cx| input.load_content("", cx));
        self.outline_filter.clear();
        let handle = self.outline_filter_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// The Outline pane's in-pane search filter field.
    pub(super) fn render_outline_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.outline_filter.is_empty();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.recessed_input_well(self.outline_filter_input.clone())),
            )
            .when(has_query, |row| {
                row.child(
                    div()
                        .id("outline-filter-clear")
                        .size(px(22.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(|this, _event, window, cx| {
                            this.clear_outline_filter(window, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            })
            .into_any_element()
    }

    /// The compact toggle in the outline header that follows the caret's heading.
    pub(super) fn outline_auto_scroll_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let on = self.outline_auto_scroll;
        div()
            .id("outline-auto-scroll")
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .cursor_pointer()
            .when(on, |el| el.bg(theme.surface_high).text_color(theme.primary))
            .when(!on, |el| el.text_color(theme.outline))
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(|this, _event, _window, cx| {
                this.toggle_outline_auto_scroll(cx);
            }))
            .child("Auto-scroll")
            .into_any_element()
    }

    /// Toggles whether the outline scrolls the caret's heading into view.
    pub(super) fn toggle_outline_auto_scroll(&mut self, cx: &mut Context<Self>) {
        self.outline_auto_scroll = !self.outline_auto_scroll;
        cx.notify();
    }

    /// Collapses every outline heading by folding heading sections in the editor.
    pub(super) fn collapse_all_outline(&mut self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, crate::text_area::TextArea::fold_headings);
        cx.notify();
    }

    /// Expands every outline heading by unfolding heading sections in the editor.
    pub(super) fn expand_all_outline(&mut self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, crate::text_area::TextArea::unfold_headings);
        cx.notify();
    }

    pub(super) fn render_outline(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.outline.as_slice());
        if entries.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::List, "No headings in this note"),
            );
        }
        let headings_foldable = self.editor.read(cx).fold_options().headings;
        let rows = visible_outline_rows(entries, |line_index| {
            if !headings_foldable {
                return OutlineFold::Disabled;
            }
            if self.editor.read(cx).is_folded_at(line_index) {
                OutlineFold::Folded
            } else {
                OutlineFold::Expanded
            }
        });
        let rows = filter_outline_rows(rows, &self.outline_filter);
        if rows.is_empty() {
            return (
                None,
                self.empty_note_pane(IconName::List, "No matching headings"),
            );
        }
        let visible_count = rows.len();
        if self.outline_auto_scroll
            && let Some(index) = self
                .active_heading
                .and_then(|line| rows.iter().position(|row| row.entry.line == line))
        {
            self.outline_scroll.scroll_to_item(index);
        }
        let mut list = div()
            .id("outline-list")
            .track_scroll(&self.outline_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll();
        let preview_note = self.session.active_note().cloned();
        for row in &rows {
            let entry = row.entry;
            let line = entry.line;
            let active = self.active_heading == Some(line);
            let title: SharedString = entry.text.clone().into();
            let hover_note = preview_note.clone();
            let hover_heading = entry.text.clone();
            let mut element = div()
                .id(SharedString::from(format!("outline-{line}")))
                .relative()
                .w_full()
                .min_h(px(ROW_HEIGHT))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .pl(px(f32::from(row.depth).mul_add(TREE_INDENT, 8.0)))
                .pr(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALL))
                .text_color(if active { theme.primary } else { theme.muted })
                .when(active, |row| row.bg(theme.surface_high))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.jump_to_heading(line, cx);
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    if *hovered {
                        if let Some(note) = hover_note.clone() {
                            this.hover_heading(
                                note,
                                hover_heading.clone(),
                                true,
                                window.mouse_position(),
                                cx,
                            );
                        }
                    } else {
                        this.page_preview_leave(cx);
                    }
                }))
                .on_drag(
                    OutlineDrag {
                        line,
                        title: title.clone(),
                    },
                    move |drag, _, _, cx| {
                        cx.new(|_| OutlineGhost {
                            title: drag.title.clone(),
                            theme,
                        })
                    },
                )
                .on_drop(cx.listener(move |this, drag: &OutlineDrag, _window, cx| {
                    this.move_outline_section(drag.line, line, cx);
                }))
                .children(self.render_indent_guides(usize::from(row.depth)));
            if row.foldable {
                let chevron = if row.folded {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                element = element.child(
                    div()
                        .id(SharedString::from(format!("outline-fold-{line}")))
                        .size(px(15.0))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.toggle_outline_fold(line, cx);
                        }))
                        .child(icon(chevron, 12.0, theme.muted)),
                );
            }
            element = element.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            );
            list = list.child(element);
        }
        (Some(visible_count), list.into_any_element())
    }

    /// Toggles the editor fold starting on a one-based outline line.
    fn toggle_outline_fold(&mut self, line: u32, cx: &mut Context<Self>) {
        let Ok(index) = usize::try_from(line.saturating_sub(1)) else {
            return;
        };
        self.editor
            .update(cx, |editor, cx| editor.toggle_fold_at(index, cx));
        cx.notify();
    }

    /// Moves the section dragged from one outline heading before another.
    fn move_outline_section(&mut self, from_line: u32, target_line: u32, cx: &mut Context<Self>) {
        if from_line == target_line {
            return;
        }
        let content = self.editor.read(cx).content().to_owned();
        let Some(moved) = painit_core::move_section(
            &content,
            from_line,
            target_line,
            painit_core::SectionPlacement::Before,
        ) else {
            return;
        };
        self.editor.update(cx, |editor, cx| {
            editor.set_content(moved.text, cx);
            editor.set_cursor_position(
                painit_core::CursorPosition {
                    line: moved.heading_line,
                    column: 1,
                },
                cx,
            );
        });
        self.status = "Moved section".to_owned();
        self.track_active_heading(cx);
        cx.notify();
    }

    /// Moves the editor caret to a one-based source line.
    pub(super) fn jump_to_heading(&mut self, line: u32, cx: &mut Context<Self>) {
        if let Some(tab) = self.session.workspace().focused_tab().map(Tab::id)
            && let Some(tab) = self.session.workspace_mut().tab_mut(tab)
            && tab.view() != ViewMode::Source
        {
            tab.set_view(ViewMode::Source);
        }
        self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
        self.editor.update(cx, |editor, cx| {
            editor.set_cursor_position(painit_core::CursorPosition { line, column: 1 }, cx);
        });
        self.pending_focus = Some(FocusTarget::Editor);
        cx.notify();
    }
}
