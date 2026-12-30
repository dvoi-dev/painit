//! The Tags pane.

#![allow(
    clippy::wildcard_imports,
    reason = "pane modules share the workspace view imports"
)]

use super::*;

impl WorkspaceView {
    /// The rows the Tags pane shows after filtering, sorting, and nesting.
    ///
    /// With nested tags on, the rows follow the tag tree. With them off, every
    /// tag renders as a flat row showing its full path.
    pub(super) fn tag_rows(&self) -> Vec<(usize, TagNode)> {
        let query = self
            .tag_search
            .trim()
            .trim_start_matches('#')
            .to_lowercase();
        let mut tree = filter_tag_tree(&self.sidebar_cache.tags.tree, &query);
        if self.tag_show_nested {
            sort_tag_tree(&mut tree, self.tag_sort);
            flatten_tag_tree(&tree)
        } else {
            let mut flat: Vec<TagNode> = flatten_tag_tree(&tree)
                .into_iter()
                .map(|(_, mut node)| {
                    node.name.clone_from(&node.full);
                    node.children.clear();
                    node
                })
                .collect();
            sort_tag_tree(&mut flat, self.tag_sort);
            flat.into_iter().map(|node| (0, node)).collect()
        }
    }

    /// Sets the Tags pane sort order and persists it.
    fn set_tag_sort(&mut self, order: TagSortOrder, cx: &mut Context<Self>) {
        if self.tag_sort != order {
            self.tag_sort = order;
            self.tag_selection = None;
            self.schedule_workspace_state_save(cx);
            cx.notify();
        }
    }

    /// Flips the Tags pane between the nested tree and a flat list.
    fn toggle_tag_nested(&mut self, cx: &mut Context<Self>) {
        self.tag_show_nested = !self.tag_show_nested;
        self.tag_selection = None;
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// Empties the Tags pane filter while keeping its field focused.
    fn clear_tag_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tag_search_input
            .update(cx, |input, cx| input.load_content("", cx));
        self.tag_search.clear();
        self.tag_selection = None;
        let handle = self.tag_search_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.schedule_workspace_state_save(cx);
        cx.notify();
    }

    /// The Tags pane's filter field, sort chips, and nested-tags toggle.
    pub(super) fn render_tag_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.tag_search.is_empty();
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .pt(px(6.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.recessed_input_well(self.tag_search_input.clone())),
                    )
                    .when(has_query, |row| {
                        row.child(
                            div()
                                .id("tag-search-clear")
                                .size(px(22.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(RADIUS_S))
                                .cursor_pointer()
                                .hover(|style| style.bg(theme.hover))
                                .on_click(cx.listener(|this, _event, window, cx| {
                                    this.clear_tag_search(window, cx);
                                }))
                                .child(icon(IconName::X, 12.0, theme.muted)),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(8.0))
                    .pb(px(6.0))
                    .child(self.pane_chip(
                        "tags-sort-az",
                        TagSortOrder::Alphabetical.short_label(),
                        self.tag_sort == TagSortOrder::Alphabetical,
                        cx.listener(|this, _event, _window, cx| {
                            this.set_tag_sort(TagSortOrder::Alphabetical, cx);
                        }),
                    ))
                    .child(self.pane_chip(
                        "tags-sort-za",
                        TagSortOrder::AlphabeticalReverse.short_label(),
                        self.tag_sort == TagSortOrder::AlphabeticalReverse,
                        cx.listener(|this, _event, _window, cx| {
                            this.set_tag_sort(TagSortOrder::AlphabeticalReverse, cx);
                        }),
                    ))
                    .child(self.pane_chip(
                        "tags-sort-freq",
                        TagSortOrder::Frequency.short_label(),
                        self.tag_sort == TagSortOrder::Frequency,
                        cx.listener(|this, _event, _window, cx| {
                            this.set_tag_sort(TagSortOrder::Frequency, cx);
                        }),
                    ))
                    .child(self.pane_chip(
                        "tags-sort-freq-reverse",
                        TagSortOrder::FrequencyReverse.short_label(),
                        self.tag_sort == TagSortOrder::FrequencyReverse,
                        cx.listener(|this, _event, _window, cx| {
                            this.set_tag_sort(TagSortOrder::FrequencyReverse, cx);
                        }),
                    ))
                    .child(div().flex_1())
                    .child(self.pane_chip(
                        "tags-nested",
                        "Nested",
                        self.tag_show_nested,
                        cx.listener(|this, _event, _window, cx| {
                            this.toggle_tag_nested(cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let rows = self.tag_rows();
        let mut list = div()
            .id("tag-list")
            .when(self.background_controls_focusable(), |list| {
                list.track_focus(&self.tag_list_focus)
            })
            .key_context("TagList")
            .track_scroll(&self.tag_scroll)
            .on_action(cx.listener(Self::tag_list_up))
            .on_action(cx.listener(Self::tag_list_down))
            .on_action(cx.listener(Self::tag_list_open))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(2.0));
        if rows.is_empty() {
            let message = if self.tag_search.trim().is_empty() {
                "No tags yet"
            } else {
                "No matching tags"
            };
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(message),
            );
        }
        for (index, (depth, node)) in rows.iter().enumerate() {
            list = list.child(self.render_tag_node(node, *depth, index, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(self.render_tag_controls(cx))
            .child(list)
            .into_any_element()
    }

    /// Renders one row of the flattened tag tree.
    pub(super) fn render_tag_node(
        &self,
        node: &TagNode,
        depth: usize,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = self.tag_selection == Some(index);
        let full = node.full.clone();
        let mut row = div()
            .id(SharedString::from(format!("tag-{}", node.full)))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .min_h(px(ROW_HEIGHT))
            .pl(px(f32::mul_add(
                f32::from(u16::try_from(depth).unwrap_or(0)),
                12.0,
                6.0,
            )))
            .pr(px(6.0))
            .py(px(3.0))
            .rounded(px(RADIUS_M))
            .border_1()
            .cursor_pointer()
            .bg(if selected {
                theme.secondary_container
            } else {
                theme.panel
            })
            .border_color(if selected {
                theme.border.opacity(0.75)
            } else {
                theme.panel.opacity(0.0)
            });
        if selected {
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
        } else {
            row = row.hover(|style| style.bg(theme.hover).text_color(theme.foreground));
        }
        row.on_click(cx.listener(move |this, _event, window, cx| {
            this.tag_selection = Some(index);
            window.focus(&this.tag_list_focus, cx);
            this.apply_tag_filter(full.clone());
            cx.notify();
        }))
        .text_color(if selected { theme.primary } else { theme.muted })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(FONT_UI_SMALL))
                .child(format!("#{}", node.name)),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.outline)
                .child(node.count.to_string()),
        )
        .into_any_element()
    }

    /// Applies a tag filter and moves focus to the search field.
    fn apply_tag_filter(&mut self, full: String) {
        self.tag_filter = Some(full);
        self.sidebar_tab = SidebarTab::Search;
        self.pending_focus = Some(FocusTarget::Search);
    }

    fn move_tag_selection(&mut self, step: FileTreeStep, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let len = self.tag_rows().len();
        self.tag_selection = step_list_selection(self.tag_selection, len, step);
        // Each tag is a direct child of the list, so the row index is the
        // child index.
        if let Some(index) = self.tag_selection {
            self.tag_scroll.scroll_to_item(index);
        }
        cx.notify();
    }

    fn tag_list_up(&mut self, _: &SidebarListUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_tag_selection(FileTreeStep::Previous, cx);
    }

    fn tag_list_down(&mut self, _: &SidebarListDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_tag_selection(FileTreeStep::Next, cx);
    }

    fn tag_list_open(&mut self, _: &SidebarListOpen, _window: &mut Window, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let rows = self.tag_rows();
        let Some(full) = self
            .tag_selection
            .filter(|index| *index < rows.len())
            .and_then(|index| rows.get(index))
            .map(|(_, node)| node.full.clone())
        else {
            return;
        };
        self.apply_tag_filter(full);
        cx.notify();
    }
}
