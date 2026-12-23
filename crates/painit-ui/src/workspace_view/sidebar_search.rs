//! The Search pane.

use super::*;

impl WorkspaceView {
    pub(super) fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let hits = &self.sidebar_cache.search.hits;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .p(px(8.0))
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.recessed_input_well(self.search_input.clone())),
                    )
                    .child(self.search_icon_button(
                        "search-bookmark",
                        IconName::Bookmark,
                        cx.listener(|this, _event, _window, cx| {
                            this.bookmark_current_search(cx);
                        }),
                    ))
                    .child(self.search_icon_button(
                        "search-copy",
                        IconName::Copy,
                        cx.listener(|this, _event, _window, cx| {
                            this.open_copy_search_results(cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.recessed_input_well(self.vault_replace_input.clone())),
                    )
                    .child(self.styled_button(
                        "vault-replace-all",
                        "Replace all",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.vault_replace_all(cx);
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .child(self.search_chip(
                        "search-explain",
                        "Explain",
                        OnOff::from(self.search_explain),
                        cx.listener(|this, _event, _window, cx| {
                            this.search_explain = !this.search_explain;
                            cx.notify();
                        }),
                    ))
                    .child(self.search_chip(
                        "search-collapse-all",
                        "Fold",
                        OnOff::from(self.search_collapse_all),
                        cx.listener(|this, _event, _window, cx| {
                            this.search_collapse_all = !this.search_collapse_all;
                            cx.notify();
                        }),
                    ))
                    .child(self.search_chip(
                        "search-context",
                        "±1 context",
                        OnOff::from(self.search_extra_context),
                        cx.listener(|this, _event, _window, cx| {
                            this.search_extra_context = !this.search_extra_context;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("search-sort")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.panel_alt)
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.search_sort = this.search_sort.next();
                        this.sidebar_cache.search.key = None;
                        cx.notify();
                    }))
                    .child(format!("Sort: {}", self.search_sort.label()))
                    .child(icon(IconName::ChevronsUpDown, 12.0, theme.outline)),
            );
        if self.search_explain && !self.search_query.trim().is_empty() {
            let tree = painit_core::explain_search(&self.search_query);
            let lines = tree
                .lines()
                .map(|line| div().child(line.to_owned()))
                .collect::<Vec<_>>();
            panel = panel.child(
                div()
                    .id("search-explain-tree")
                    .flex()
                    .flex_col()
                    .p(px(6.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .children(lines),
            );
        }
        if let Some(tag) = &self.tag_filter {
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(format!("#{tag}")),
                    )
                    .child(
                        div()
                            .id("clear-tag")
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.tag_filter = None;
                                cx.notify();
                            }))
                            .child("clear"),
                    ),
            );
        }
        if let Some(folder) = &self.search_folder {
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(format!("in: {folder}")),
                    )
                    .child(
                        div()
                            .id("clear-folder-filter")
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.search_folder = None;
                                cx.notify();
                            }))
                            .child("clear"),
                    ),
            );
        }
        let mut results = div()
            .id("search-results")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        if let Some(error) = &self.sidebar_cache.search.error {
            results = results.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.warning)
                    .child(error.clone()),
            );
        } else if hits.is_empty() {
            results = results.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        if self.search_query.is_empty()
                            && self.tag_filter.is_none()
                            && self.search_folder.is_none()
                        {
                            "Type to search the vault"
                        } else {
                            "No matches"
                        },
                    ),
            );
        }
        for hit in hits {
            let note = hit.id.clone();
            let path = hit.path.clone();
            let title = hit.title.clone();
            let name_ranges = hit.name_ranges.clone();
            let lines = hit.lines.clone();
            let field = search_field_label(hit.matched_field);
            let collapsed = self.search_is_collapsed(&note);
            let external = external_kind(std::path::Path::new(&path)).is_some();
            let open_note = note.clone();
            let open_path = path.clone();
            let fold_note = note.clone();
            let header = div()
                .id(SharedString::from(format!(
                    "search-{}-title",
                    note.as_str()
                )))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .p(px(4.0))
                .rounded(px(RADIUS_M))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    if external {
                        this.open_external(PathBuf::from(open_path.clone()), cx);
                    } else {
                        this.open_note(open_note.clone(), cx);
                    }
                }))
                .child(
                    div()
                        .id(SharedString::from(format!("search-fold-{}", note.as_str())))
                        .size(px(16.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.surface_highest))
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.toggle_search_fold(fold_note.clone(), cx);
                        }))
                        .child(icon(
                            if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            },
                            12.0,
                            theme.muted,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(theme.foreground)
                                .child(highlighted_text(&title, &name_ranges, theme.primary)),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(field),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.panel_alt)
                        .border_1()
                        .border_color(theme.border.opacity(0.6))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(lines.len().to_string()),
                );
            let mut group = div()
                .id(SharedString::from(format!("search-{}", note.as_str())))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .rounded(px(RADIUS_M))
                .child(header);
            if !collapsed {
                for line in lines {
                    let before = line.before.clone();
                    let after = line.after.clone();
                    if self.search_extra_context
                        && let Some(before) = before
                    {
                        group = group.child(
                            div()
                                .pl(px(22.0))
                                .pr(px(4.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.faint)
                                .child(before),
                        );
                    }
                    let line_note = note.clone();
                    let line_path = path.clone();
                    group = group.child(
                        div()
                            .id(SharedString::from(format!(
                                "search-line-{}-{}",
                                note.as_str(),
                                line.line
                            )))
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .pl(px(22.0))
                            .pr(px(4.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                if external {
                                    this.open_external(PathBuf::from(line_path.clone()), cx);
                                } else {
                                    this.open_note(line_note.clone(), cx);
                                }
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.outline)
                                    .child(format!("{}:", line.line)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(highlighted_text(
                                        &line.snippet,
                                        &line.ranges,
                                        theme.link,
                                    )),
                            ),
                    );
                    if self.search_extra_context
                        && let Some(after) = after
                    {
                        group = group.child(
                            div()
                                .pl(px(22.0))
                                .pr(px(4.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.faint)
                                .child(after),
                        );
                    }
                }
            }
            results = results.child(group);
        }
        panel = panel.child(results);
        panel.into_any_element()
    }
}
