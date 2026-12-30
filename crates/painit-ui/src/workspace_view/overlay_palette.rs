//! The command palette and quick switcher.

use super::*;

/// Renders palette text with matched byte ranges highlighted sharply in the
/// monochrome palette.
fn palette_highlighted_text(text: &str, ranges: &[Range<usize>], theme: &Theme) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = ranges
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
                HighlightStyle {
                    color: Some(theme.primary),
                    background_color: Some(theme.selection),
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    if highlights.is_empty() {
        return div().child(SharedString::from(text)).into_any_element();
    }
    StyledText::new(text.to_owned())
        .with_highlights(highlights)
        .into_any_element()
}

impl WorkspaceView {
    pub(super) fn render_palette(&self, mode: PaletteMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let entries = &self.palette_cache.entries;
        let selected = self.palette_selection.min(entries.len().saturating_sub(1));
        let (heading_icon, heading_title) = match mode {
            PaletteMode::Commands => (IconName::Terminal, "Command palette"),
            PaletteMode::Notes => (IconName::QuickSwitch, "Quick switcher"),
        };
        let mut list = div()
            .id("palette-list")
            .role(Role::ListBox)
            .aria_label(heading_title)
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll)
            .px(px(6.0))
            .py(px(6.0))
            .gap(px(2.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .py(px(20.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(icon(IconName::Search, 14.0, theme.outline))
                    .child("No matches"),
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            let active = index == selected;
            let action_index = index;
            let detail_is_shortcut = matches!(mode, PaletteMode::Commands)
                && !entry.detail.is_empty()
                && !entry.detail.contains(" · ");
            let mut row = div()
                .id(SharedString::from(format!("palette-entry-{index}")))
                .role(Role::ListBoxOption)
                .aria_label(entry.title.clone())
                .aria_selected(active)
                .aria_position_in_set(index.saturating_add(1))
                .aria_size_of_set(entries.len())
                .relative()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .gap(px(12.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(RADIUS_M))
                .border_1()
                .border_color(if active {
                    theme.border_focus.opacity(0.45)
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    theme.secondary_container
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.execute_palette_index(action_index, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(FONT_UI_SMALL))
                        .font_weight(if active {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if active {
                            theme.primary
                        } else {
                            theme.foreground
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .when(entry.pinned, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(11.0))
                                            .text_color(theme.outline)
                                            .child("PINNED"),
                                    )
                                })
                                .child(palette_highlighted_text(
                                    &entry.title,
                                    &entry.ranges,
                                    &theme,
                                )),
                        ),
                );
            if !entry.detail.is_empty() {
                if detail_is_shortcut {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(if active {
                                theme.border_focus
                            } else {
                                theme.border
                            })
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if active {
                                theme.foreground
                            } else {
                                theme.muted
                            })
                            .child(entry.detail.clone()),
                    );
                } else {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(240.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if active { theme.muted } else { theme.outline })
                            .child(entry.detail.clone()),
                    );
                }
            }
            if active {
                row = row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.0))
                        .bottom(px(6.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                );
            }
            list = list.child(row);
        }
        let count_label = match entries.len() {
            0 => String::new(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        };
        self.dialog_card("palette-card", heading_title, 640.0)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.muted)
                                    .child(icon(heading_icon, 13.0, theme.muted))
                                    .child(heading_title),
                            )
                            .when(!count_label.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme.outline)
                                        .child(count_label),
                                )
                            }),
                    )
                    .child(self.recessed_input_well(self.palette_input.clone())),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(7.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .bg(theme.panel_alt)
                    .rounded_b(px(RADIUS_L))
                    .text_size(px(11.0))
                    .text_color(theme.outline)
                    .child(match mode {
                        PaletteMode::Commands => "↑↓ navigate  ·  Enter select  ·  Esc close",
                        PaletteMode::Notes => {
                            "↑↓ navigate  ·  Enter open  ·  Shift+Enter create  ·  Esc close"
                        }
                    }),
            )
            .into_any_element()
    }
}
