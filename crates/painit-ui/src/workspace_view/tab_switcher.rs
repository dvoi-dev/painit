//! The tab switcher overlay: every open tab in pane-tree order, keyboard
//! selectable and clickable.

use super::*;

/// One row of the tab switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TabSwitcherRow {
    pub(super) tab: TabId,
    pub(super) note: NoteId,
    pub(super) title: String,
    pub(super) path: String,
    pub(super) current: bool,
}

impl WorkspaceView {
    pub(super) fn open_tab_switcher(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let workspace = self.session.workspace();
        if workspace.tab_count() == 0 {
            self.status = "No tab is open".to_owned();
            cx.notify();
            return;
        }
        let current = workspace.focused_tab().map(Tab::id);
        let selection = workspace
            .tabs()
            .position(|tab| Some(tab.id()) == current)
            .unwrap_or(0);
        self.select_tab_switcher_row(selection);
        self.overlay = Overlay::TabSwitcher;
        self.pending_focus = Some(FocusTarget::TabSwitcher);
        cx.notify();
    }

    /// Selects a tab switcher row and scrolls it into view.
    pub(super) fn select_tab_switcher_row(&mut self, index: usize) {
        self.tab_switcher_selection = index;
        self.tab_switcher_scroll.scroll_to_item(index);
    }

    pub(super) fn tab_switcher_rows(&self) -> Vec<TabSwitcherRow> {
        let workspace = self.session.workspace();
        let current = workspace.focused_tab().map(Tab::id);
        workspace
            .tabs()
            .map(|tab| TabSwitcherRow {
                tab: tab.id(),
                note: tab.note().clone(),
                title: tab.title().to_owned(),
                path: tab.note().as_str().to_owned(),
                current: Some(tab.id()) == current,
            })
            .collect()
    }

    fn tab_switcher_activate(&mut self, index: usize, cx: &mut Context<Self>) {
        let rows = self.tab_switcher_rows();
        let Some(row) = rows.get(index) else {
            return;
        };
        let (tab, note) = (row.tab, row.note.clone());
        self.overlay = Overlay::None;
        self.activate_tab(tab, note, cx);
    }

    pub(super) fn tab_switcher_up(
        &mut self,
        _: &TabSwitcherUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.overlay, Overlay::TabSwitcher) {
            return;
        }
        self.select_tab_switcher_row(self.tab_switcher_selection.saturating_sub(1));
        cx.notify();
    }

    pub(super) fn tab_switcher_down(
        &mut self,
        _: &TabSwitcherDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.overlay, Overlay::TabSwitcher) {
            return;
        }
        let count = self.session.workspace().tab_count();
        if count > 0 {
            let next = self
                .tab_switcher_selection
                .saturating_add(1)
                .min(count.saturating_sub(1));
            self.select_tab_switcher_row(next);
        }
        cx.notify();
    }

    pub(super) fn tab_switcher_confirm(
        &mut self,
        _: &TabSwitcherConfirm,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.overlay, Overlay::TabSwitcher) {
            return;
        }
        let count = self.session.workspace().tab_count();
        let index = self.tab_switcher_selection.min(count.saturating_sub(1));
        self.tab_switcher_activate(index, cx);
    }

    pub(super) fn render_tab_switcher(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let rows = self.tab_switcher_rows();
        let selected = self
            .tab_switcher_selection
            .min(rows.len().saturating_sub(1));
        let mut list = div()
            .id("tab-switcher-list")
            .flex()
            .flex_col()
            .max_h(px(420.0))
            .overflow_y_scroll()
            .track_scroll(&self.tab_switcher_scroll)
            .px(px(6.0))
            .py(px(6.0))
            .gap(px(2.0));
        if rows.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .py(px(20.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No open tabs"),
            );
        }
        for (index, row) in rows.iter().enumerate() {
            let active = index == selected;
            let mut item = div()
                .id(SharedString::from(format!("tab-switcher-row-{index}")))
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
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
                .when(!active, |item| item.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.tab_switcher_activate(index, cx);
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
                        .child(row.title.clone()),
                );
            if row.current {
                item = item.child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.surface_lowest)
                        .border_1()
                        .border_color(theme.border)
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child("current"),
                );
            }
            item = item.child(
                div()
                    .flex_shrink_0()
                    .max_w(px(220.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(if active { theme.muted } else { theme.outline })
                    .child(row.path.clone()),
            );
            if active {
                item = item.child(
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
            list = list.child(item);
        }
        let count_label = match rows.len() {
            0 => String::new(),
            1 => "1 open tab".to_owned(),
            n => format!("{n} open tabs"),
        };
        self.dialog_card("tab-switcher-card", "Tab switcher", 560.0)
            .track_focus(&self.tab_switcher_focus)
            .key_context("TabSwitcher")
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.muted)
                            .child(icon(IconName::LayoutGrid, 13.0, theme.muted))
                            .child("Tab switcher"),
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
                    .child("↑↓ navigate  ·  Enter switch  ·  Esc close"),
            )
            .into_any_element()
    }
}
