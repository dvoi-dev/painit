//! The Tags pane.

use super::*;

impl WorkspaceView {
    pub(super) fn render_tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tree = &self.sidebar_cache.tags.tree;
        let flat = Self::flatten_tag_nodes(tree);
        let mut list = div()
            .id("tag-list")
            .track_focus(&self.tag_list_focus)
            .key_context("TagList")
            .track_scroll(&self.tag_scroll)
            .on_action(cx.listener(Self::tag_list_up))
            .on_action(cx.listener(Self::tag_list_down))
            .on_action(cx.listener(Self::tag_list_open))
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(2.0));
        if tree.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No tags yet"),
            );
        }
        for (index, (depth, node)) in flat.into_iter().enumerate() {
            list = list.child(self.render_tag_node(node, depth, index, cx));
        }
        list.into_any_element()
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

    /// Flattens the tag tree depth-first in render order.
    fn flatten_tag_nodes(nodes: &[TagNode]) -> Vec<(usize, &TagNode)> {
        fn visit<'a>(nodes: &'a [TagNode], depth: usize, out: &mut Vec<(usize, &'a TagNode)>) {
            for node in nodes {
                out.push((depth, node));
                visit(&node.children, depth.saturating_add(1), out);
            }
        }
        let mut out = Vec::new();
        visit(nodes, 0, &mut out);
        out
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
        let len = Self::flatten_tag_nodes(&self.sidebar_cache.tags.tree).len();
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
        let flat = Self::flatten_tag_nodes(&self.sidebar_cache.tags.tree);
        let Some(full) = self
            .tag_selection
            .filter(|index| *index < flat.len())
            .and_then(|index| flat.get(index))
            .map(|(_, node)| node.full.clone())
        else {
            return;
        };
        self.apply_tag_filter(full);
        cx.notify();
    }
}
