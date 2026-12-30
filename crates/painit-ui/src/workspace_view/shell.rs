use super::*;

impl WorkspaceView {
    pub(super) fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(theme.background);
        let show_ribbon = self
            .session
            .vault_settings()
            .is_none_or(|settings| settings.appearance.show_ribbon.unwrap_or(true));
        if !self.focus_mode && show_ribbon {
            body = body.child(self.render_activity_rail(cx));
        }
        if !self.focus_mode && self.left_visible {
            body = body.child(self.render_left_sidebar(cx));
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(200.0))
                .min_h(px(0.0))
                .child(self.render_pane_tree(cx)),
        );
        if !self.focus_mode && self.right_visible {
            body = body.child(self.render_right_sidebar(cx));
        }
        body.into_any_element()
    }

    pub(super) fn on_workspace_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_position = event.position;
        let Some(drag) = self.sidebar_resize else {
            return;
        };
        if event.pressed_button != Some(gpui::MouseButton::Left) {
            self.sidebar_resize = None;
            cx.notify();
            return;
        }
        let delta = f32::from(event.position.x) - drag.start_x;
        let width = resized_sidebar_width(drag.edge, drag.start_width, delta);
        match drag.edge {
            SidebarEdge::Left => self.left_sidebar_width = width,
            SidebarEdge::Right => self.right_sidebar_width = width,
        }
        cx.notify();
    }

    pub(super) fn on_workspace_mouse_down(
        &mut self,
        _event: &gpui::MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page_preview.is_some() {
            self.close_page_preview(cx);
        }
        if self.inline_rename.is_some() {
            let value = self.inline_rename_input.read(cx).content().to_owned();
            self.commit_inline_rename(&value, cx);
        }
    }

    pub(super) fn on_workspace_mouse_up(
        &mut self,
        _event: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_resize.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_sidebar_resize_handle(
        &self,
        edge: SidebarEdge,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let id = match edge {
            SidebarEdge::Left => "left-sidebar-resize",
            SidebarEdge::Right => "right-sidebar-resize",
        };
        let active = self.sidebar_resize.is_some_and(|drag| drag.edge == edge);
        let mut handle = div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(SIDEBAR_RESIZE_HANDLE_WIDTH))
            .cursor(gpui::CursorStyle::ResizeLeftRight);
        handle = match edge {
            SidebarEdge::Left => handle.right_0(),
            SidebarEdge::Right => handle.left_0(),
        };
        if active {
            handle = handle.bg(theme.accent.opacity(0.55));
        } else {
            handle = handle.hover(|style| style.bg(theme.accent.opacity(0.30)));
        }
        handle
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        match edge {
                            SidebarEdge::Left => this.left_sidebar_width = SIDEBAR_WIDTH,
                            SidebarEdge::Right => this.right_sidebar_width = SIDEBAR_WIDTH,
                        }
                        this.sidebar_resize = None;
                    } else {
                        let start_width = match edge {
                            SidebarEdge::Left => this.left_sidebar_width,
                            SidebarEdge::Right => this.right_sidebar_width,
                        };
                        this.sidebar_resize = Some(SidebarResize {
                            edge,
                            start_x: f32::from(event.position.x),
                            start_width,
                        });
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    pub(super) fn render_find_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let query = self.find_input.read(cx).content().to_owned();
        let summary = if query.is_empty() {
            String::new()
        } else {
            let summary = self
                .editor
                .read(cx)
                .find_summary(&query, self.find_options());
            if summary.error.is_some() {
                "Invalid regex".to_owned()
            } else if summary.total == 0 {
                "No matches".to_owned()
            } else if let Some(current) = summary.current {
                format!("{current} of {}", summary.total)
            } else {
                format!("{} matches", summary.total)
            }
        };
        let toggle_tone = |on: bool| {
            if on {
                ButtonTone::Active
            } else {
                ButtonTone::Secondary
            }
        };
        div()
            .id("find-bar")
            .role(Role::Toolbar)
            .aria_label("Find and replace")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .w(px(200.0))
                    .child(self.recessed_input_well(self.find_input.clone())),
            )
            .child(
                div()
                    .w(px(200.0))
                    .child(self.recessed_input_well(self.replace_input.clone())),
            )
            .child(self.styled_button_labeled(
                "find-case",
                "Aa",
                "Match case",
                toggle_tone(self.find_case_sensitive),
                cx.listener(Self::toggle_find_case_clicked),
            ))
            .child(self.styled_button_labeled(
                "find-regex",
                ".*",
                "Use regular expressions",
                toggle_tone(self.find_regex),
                cx.listener(Self::toggle_find_regex_clicked),
            ))
            .child(self.styled_button(
                "find-previous",
                "Previous",
                ButtonTone::Secondary,
                cx.listener(Self::find_previous_clicked),
            ))
            .child(self.styled_button(
                "find-next",
                "Next",
                ButtonTone::Secondary,
                cx.listener(Self::find_next_clicked),
            ))
            .child(self.styled_button(
                "find-all",
                "Find all",
                ButtonTone::Secondary,
                cx.listener(Self::find_all_clicked),
            ))
            .child(self.styled_button(
                "replace-one",
                "Replace",
                ButtonTone::Secondary,
                cx.listener(Self::replace_one_clicked),
            ))
            .child(self.styled_button(
                "replace-all",
                "All",
                ButtonTone::Secondary,
                cx.listener(Self::replace_all_clicked),
            ))
            .when(!summary.is_empty(), |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.panel_alt)
                        .border_1()
                        .border_color(if summary == "Invalid regex" {
                            theme.danger.opacity(0.6)
                        } else {
                            theme.border
                        })
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(if summary == "Invalid regex" {
                            theme.danger
                        } else {
                            theme.muted
                        })
                        .child(summary),
                )
            })
            .child(div().flex_1())
            .child(self.action_button("find-close", "Close", cx.listener(Self::close_find_clicked)))
            .into_any_element()
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        let note_count = self.session.index().map_or(0, painit_core::VaultIndex::len);
        let view = self.session.workspace().focused_tab().map_or("—", |tab| {
            if is_graph_view_note(tab.note()) {
                "Graph"
            } else if is_update_notes_note(tab.note()) {
                "Release notes"
            } else {
                match tab.view() {
                    ViewMode::Source if self.editor.read(cx).live_preview_enabled() => {
                        "Live Preview"
                    }
                    ViewMode::Source => "Source",
                    ViewMode::Preview => "Reading",
                }
            }
        });
        let statistics = if self.session.core_plugin_enabled("word-count") {
            self.status_stats
                .as_ref()
                .map(|cached| status_statistics_labels(cached.stats))
        } else {
            None
        };
        let sep_color = theme.outline.opacity(0.5);
        let status_label = if self.status.is_empty() {
            format!("{vault}, {note_count} notes, {view}")
        } else {
            self.status.clone()
        };
        let mut bar = div()
            .id("status-bar")
            .role(Role::Status)
            .aria_label(status_label)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(24.0))
            .px(px(12.0))
            .bg(theme.surface_lowest)
            .border_t_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.outline)
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme.muted)
                    .child(self.status.clone()),
            )
            .child(div().flex_1());
        if let Some((words, characters, reading)) = statistics {
            bar = bar
                .child(div().flex_shrink_0().whitespace_nowrap().child(words))
                .child(div().flex_shrink_0().text_color(sep_color).child("·"))
                .child(div().flex_shrink_0().whitespace_nowrap().child(characters))
                .child(div().flex_shrink_0().text_color(sep_color).child("·"))
                .child(div().flex_shrink_0().whitespace_nowrap().child(reading))
                .child(div().flex_shrink_0().text_color(sep_color).child("·"));
        }
        if self.focus_mode {
            bar = bar
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.secondary_container)
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.primary)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Focus"),
                )
                .child(div().flex_shrink_0().text_color(sep_color).child("·"));
        }
        if self.typewriter {
            bar = bar
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.secondary_container)
                        .border_1()
                        .border_color(theme.border)
                        .text_color(theme.primary)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child("Typewriter"),
                )
                .child(div().flex_shrink_0().text_color(sep_color).child("·"));
        }
        bar.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .child(format!("{note_count} notes")),
        )
        .child(div().flex_shrink_0().text_color(sep_color).child("·"))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(theme.foreground)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(view),
        )
        .child(div().flex_shrink_0().text_color(sep_color).child("·"))
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(vault),
        )
        .into_any_element()
    }
}
