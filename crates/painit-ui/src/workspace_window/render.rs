//! Rendering for the secondary workspace window.
#![allow(
    clippy::wildcard_imports,
    reason = "shares the workspace window's imports"
)]

use super::*;

impl WorkspaceWindowView {
    pub(super) fn render_preview_content(
        &self,
        pane: PaneId,
        note: &NoteId,
        content: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let digest = ContentDigest::of(content.as_bytes());
        let lookup = self
            .workspace
            .update(cx, |workspace, cx| {
                workspace.cached_or_request_markdown_transform(note, content, cx)
            })
            .ok()
            .flatten();
        let has_transform = lookup
            .as_ref()
            .is_some_and(|lookup| lookup.transformed.is_some());
        let cached = self
            .preview_cache
            .borrow()
            .parsed_matching(pane, note, digest, Some(has_transform))
            .is_some();
        if !cached {
            let source = lookup
                .as_ref()
                .and_then(|lookup| lookup.transformed.as_deref())
                .map_or(content, |text| text.as_str());
            let parsed = parse_note(source, self.options.reading);
            self.preview_cache.borrow_mut().store_matching(
                pane,
                note.clone(),
                digest,
                parsed,
                has_transform,
            );
        }
        let cache = self.preview_cache.borrow();
        let Some(parsed) = cache.parsed_matching(pane, note, digest, Some(has_transform)) else {
            return div().into_any_element();
        };
        let weak = cx.weak_entity();
        let on_link: LinkHandler = Rc::new(move |target, app| {
            if ["https://", "http://", "mailto:"]
                .iter()
                .any(|scheme| target.starts_with(scheme))
            {
                app.open_url(&target);
                return;
            }
            let _ = weak.update(app, |this: &mut Self, cx| this.open_link(target, cx));
        });
        let theme = self.theme;
        let body_size = self.base_font_size;
        if let Some(resolver) = self.embed_source.as_ref() {
            render_parsed_markdown_with(parsed, &theme, body_size, &on_link, resolver.as_ref())
        } else {
            render_parsed_markdown_scaled(parsed, &theme, body_size, &on_link)
        }
    }

    pub(super) fn render_pane_node(
        &self,
        node: &WindowLayoutState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            WindowLayoutState::Leaf(pane) => self.render_pane(pane, cx),
            WindowLayoutState::Split {
                direction,
                first,
                second,
                ..
            } => {
                let theme = self.theme;
                let first = self.render_pane_node(first, cx);
                let second = self.render_pane_node(second, cx);
                let container = div()
                    .flex()
                    .flex_1()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap(px(1.0))
                    .bg(theme.divider);
                match direction {
                    SplitAxis::Horizontal => container
                        .flex_row()
                        .child(first)
                        .child(second)
                        .into_any_element(),
                    SplitAxis::Vertical => container
                        .flex_col()
                        .child(first)
                        .child(second)
                        .into_any_element(),
                }
            }
        }
    }

    pub(super) fn render_pane(&self, pane: &WindowPaneState, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let focused = pane.id == self.state.focused_pane;
        let pane_id = pane.id;
        let tabs = self.render_tab_bar(pane, cx);
        let content = if focused {
            if pane.active_note.is_none() {
                self.render_empty_pane(cx)
            } else if pane.active_view == ViewMode::Preview {
                self.render_preview_scroll(
                    pane.id,
                    pane.active_note.as_ref(),
                    pane.active_content.as_deref().unwrap_or_default(),
                    cx,
                )
            } else {
                self.render_editor_pane(cx)
            }
        } else if pane.active_note.is_none() {
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(theme.background)
                .text_color(theme.muted)
                .text_size(px(FONT_UI_SMALL))
                .child("Empty pane")
                .into_any_element()
        } else if pane.active_view == ViewMode::Preview {
            self.render_preview_scroll(
                pane.id,
                pane.active_note.as_ref(),
                pane.active_content.as_deref().unwrap_or_default(),
                cx,
            )
        } else {
            self.render_static_source(pane.active_content.as_deref().unwrap_or_default())
        };
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-pane-{pane_id}"
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(160.0))
            .min_h(px(0.0))
            .bg(theme.background)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus_pane_click(pane_id, event, window, cx);
                }),
            )
            .child(tabs)
            .child(content)
            .into_any_element()
    }

    pub(super) fn render_tab_bar(
        &self,
        pane: &WindowPaneState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let background_focusable =
            self.prompt.is_none() && !self.picker_open && self.menu.is_none();
        let mut bar = div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-tab-bar-{}",
                self.key
            )))
            .role(gpui::Role::TabList)
            .aria_label("Open tabs")
            .aria_orientation(gpui::Orientation::Horizontal)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .overflow_hidden()
            .px(px(8.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.divider);
        let tab_count = pane.tabs.len();
        for (tab_index, tab) in pane.tabs.iter().enumerate() {
            let active = pane.active == Some(tab.id);
            let tab_id = tab.id;
            let note = tab.note.clone();
            let menu_note = note.clone();
            let dirty = tab.dirty;
            let mut pill = div()
                .id(gpui::SharedString::from(format!(
                    "workspace-window-tab-{}-{}",
                    self.key,
                    tab_id.value()
                )))
                .role(gpui::Role::Tab)
                .aria_label(crate::a11y::tab_label(&tab.title, dirty))
                .aria_selected(active)
                .aria_position_in_set(tab_index.saturating_add(1))
                .aria_size_of_set(tab_count)
                .when(background_focusable, |pill| {
                    pill.focusable()
                        .tab_stop(true)
                        .focus_visible(crate::a11y::focus_ring(theme))
                })
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(TAB_HEIGHT - 4.0))
                .min_w(px(TAB_MIN_WIDTH))
                .max_w(px(TAB_MAX_WIDTH))
                .overflow_hidden()
                .px(px(10.0))
                .rounded(px(RADIUS_S))
                .text_size(px(FONT_UI_SMALL))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.activate_tab(tab_id, note.clone(), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                        this.open_tab_menu(tab_id, menu_note.clone(), event, cx);
                    }),
                );
            if active {
                pill = pill
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .text_color(theme.foreground)
                    .font_weight(gpui::FontWeight::MEDIUM);
            } else {
                pill = pill
                    .text_color(theme.muted)
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground));
            }
            if dirty {
                pill = pill.child(
                    div()
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(theme.accent),
                );
            }
            let title = div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(tab.title.clone());
            let close_note = tab.note.clone();
            pill = pill.child(title).child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "workspace-window-close-{}-{}",
                        self.key,
                        tab_id.value()
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(format!("Close {}", tab.title))
                    .when(background_focusable, |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .size(px(16.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .hover(|style| style.bg(theme.hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, window, cx| {
                        cx.stop_propagation();
                        this.begin_close_tab(tab_id, close_note.clone(), window, cx);
                    }))
                    .child(crate::icons::icon(
                        crate::icons::IconName::X,
                        12.0,
                        theme.muted,
                    )),
            );
            bar = bar.child(pill);
        }
        bar = bar
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "workspace-window-new-tab-{}",
                        self.key
                    )))
                    .role(gpui::Role::Button)
                    .aria_label("Open a note")
                    .when(background_focusable, |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.0))
                    .flex_shrink_0()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.open_picker(window, cx);
                    }))
                    .child(crate::icons::icon(
                        crate::icons::IconName::Plus,
                        14.0,
                        theme.muted,
                    )),
            )
            .child(div().flex_1());
        if pane.id == self.state.focused_pane {
            bar = bar.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "workspace-window-close-window-{}",
                        self.key
                    )))
                    .role(gpui::Role::Button)
                    .aria_label("Close window")
                    .when(background_focusable, |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                    .on_click(cx.listener(Self::close_window_click))
                    .child("Close window"),
            );
        }
        bar.into_any_element()
    }

    pub(super) fn render_empty_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let background_focusable =
            self.prompt.is_none() && !self.picker_open && self.menu.is_none();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .bg(theme.background)
            .text_color(theme.muted)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .child("No note is open in this window"),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "workspace-window-open-picker-{}",
                        self.key
                    )))
                    .role(gpui::Role::Button)
                    .aria_label("Open a note")
                    .when(background_focusable, |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel_alt)
                    .text_color(theme.foreground)
                    .text_size(px(FONT_UI_SMALL))
                    .cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(theme.secondary_container)
                            .border_color(theme.outline)
                            .text_color(theme.foreground)
                    })
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.open_picker(window, cx);
                    }))
                    .child("Open a note (Ctrl+O)"),
            )
            .into_any_element()
    }

    pub(super) fn render_editor_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let scroll = self.editor.read(cx).scroll_handle().clone();
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-editor-{}",
                self.key
            )))
            .role(gpui::Role::Region)
            .aria_label("Editor")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .bg(theme.background)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::focus_editor_click))
            .child(
                self.options
                    .reading
                    .width
                    .limit(div().w_full())
                    .mx_auto()
                    .px(px(32.0))
                    .py(px(24.0))
                    .child(self.editor.clone()),
            )
            .into_any_element()
    }

    pub(super) fn render_preview_scroll(
        &self,
        pane: PaneId,
        note: Option<&NoteId>,
        content: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let Some(note) = note else {
            return self.render_empty_pane(cx);
        };
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-preview-{}-{pane}",
                self.key
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .bg(theme.background)
            .child(
                self.options
                    .reading
                    .width
                    .limit(div().w_full())
                    .mx_auto()
                    .px(px(32.0))
                    .py(px(24.0))
                    .child(self.render_preview_content(pane, note, content, cx)),
            )
            .into_any_element()
    }

    pub(super) fn render_static_source(&self, content: &str) -> AnyElement {
        let theme = self.theme;
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-static-{}",
                self.key
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .bg(theme.background)
            .child(
                self.options
                    .reading
                    .width
                    .limit(div().w_full())
                    .mx_auto()
                    .px(px(32.0))
                    .py(px(24.0))
                    .font_family(crate::fonts::mono())
                    .text_size(px(self.base_font_size))
                    .text_color(theme.foreground)
                    .child(content.to_owned()),
            )
            .into_any_element()
    }

    pub(super) fn window_button(
        &self,
        id: &'static str,
        label: &'static str,
        tone: WindowButton,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let button = div()
            .id(id)
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .on_click(handler)
            .child(label);
        match tone {
            WindowButton::Primary => button
                .bg(theme.accent)
                .text_color(theme.on_primary)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.accent_hover).text_color(theme.on_primary)),
            WindowButton::Secondary => button
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.secondary_container)
                        .border_color(theme.outline)
                        .text_color(theme.foreground)
                }),
            WindowButton::Danger => button
                .bg(theme.danger)
                .text_color(theme.on_danger)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.danger.opacity(0.9))),
        }
        .into_any_element()
    }

    pub(super) fn render_prompt(
        &self,
        prompt: &WindowPrompt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let description = match prompt {
            WindowPrompt::CloseTab { note, .. } => {
                let title = self
                    .state
                    .tabs()
                    .into_iter()
                    .find(|tab| &tab.note == note)
                    .map_or_else(|| note.as_str().to_owned(), |tab| tab.title.clone());
                format!("{title} has unsaved changes. Save before closing this tab?")
            }
            WindowPrompt::CloseWindow { .. } => {
                "This window has unsaved changes. Save them before closing the window?".to_owned()
            }
        };
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-confirm-layer-{}",
                self.key
            )))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(70.0))
            .bg(theme.surface_lowest.opacity(0.72))
            .child(
                div()
                    .id("workspace-window-confirm-card")
                    .flex()
                    .flex_col()
                    .w(px(480.0))
                    .gap(px(10.0))
                    .p(px(20.0))
                    .rounded(px(RADIUS_L))
                    .bg(theme.surface_high)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Unsaved changes"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(description),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(self.window_button(
                                "workspace-window-unsaved-cancel",
                                "Cancel",
                                WindowButton::Secondary,
                                cx.listener(Self::confirm_cancel),
                            ))
                            .child(self.window_button(
                                "workspace-window-unsaved-discard",
                                "Discard",
                                WindowButton::Danger,
                                cx.listener(Self::confirm_discard),
                            ))
                            .child(self.window_button(
                                "workspace-window-unsaved-save",
                                "Save",
                                WindowButton::Primary,
                                cx.listener(Self::confirm_save),
                            )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("workspace-window-picker-list")
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        for (index, row) in self.picker_rows.iter().enumerate() {
            let active = index == self.picker_selection;
            let note = row.note.clone();
            let highlights: Vec<(Range<usize>, HighlightStyle)> = row
                .ranges
                .iter()
                .filter(|range| {
                    range.start < range.end
                        && range.end <= row.title.len()
                        && row.title.is_char_boundary(range.start)
                        && row.title.is_char_boundary(range.end)
                })
                .map(|range| {
                    (
                        range.clone(),
                        HighlightStyle {
                            color: Some(theme.primary),
                            ..HighlightStyle::default()
                        },
                    )
                })
                .collect();
            let title: AnyElement = if highlights.is_empty() {
                div().child(row.title.clone()).into_any_element()
            } else {
                StyledText::new(row.title.clone())
                    .with_highlights(highlights)
                    .into_any_element()
            };
            let item = div()
                .id(gpui::SharedString::from(format!(
                    "workspace-window-picker-row-{}",
                    row.note.as_str()
                )))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .when(!active, |item| item.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, event, _window, cx| {
                    this.picker_row_click(note.clone(), event, cx);
                }))
                .child(div().text_size(px(FONT_UI_SMALL)).child(title))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child(row.path.clone()),
                );
            list = list.child(item);
        }
        if self.picker_rows.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No matching notes"),
            );
        }
        div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-picker-layer-{}",
                self.key
            )))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(70.0))
            .bg(theme.surface_lowest.opacity(0.72))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_picker_click))
            .child(
                div()
                    .id("workspace-window-picker-card")
                    .flex()
                    .flex_col()
                    .w(px(560.0))
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(RADIUS_L))
                    .bg(theme.surface_high)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child("Open note in this window"),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(RADIUS_M))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(theme.border)
                            .child(self.picker_input.clone()),
                    )
                    .child(list),
            )
            .into_any_element()
    }

    pub(super) fn render_tab_menu(
        &self,
        menu: &WindowTabMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let row_count: f32 =
            5.0 + f32::from(u16::try_from(self.state.move_targets.len()).unwrap_or(0));
        let menu_height = row_count.mul_add(27.0, 16.0);
        let (menu_x, menu_y) = clamp_context_menu_position(
            menu.position,
            window.viewport_size(),
            WINDOW_MENU_WIDTH,
            menu_height,
        );
        let tab = menu.tab;
        let mut card = div()
            .id(gpui::SharedString::from(format!(
                "workspace-window-menu-{}",
                self.key
            )))
            .absolute()
            .left(px(menu_x))
            .top(px(menu_y))
            .flex()
            .flex_col()
            .w(px(WINDOW_MENU_WIDTH))
            .p(px(4.0))
            .gap(px(2.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            );
        for choice in &self.state.move_targets {
            let label = format!("Move to {}", choice.label);
            let target = choice.target;
            card = card.child(self.menu_item(
                gpui::SharedString::from(format!("workspace-window-move-{target:?}")),
                label,
                WindowMenuItemTone::Normal,
                cx.listener(move |this, _event, window, cx| {
                    this.move_tab(tab, target, window, cx);
                }),
            ));
        }
        card = card
            .child(self.menu_item(
                "workspace-window-move-new",
                "Move to new window".to_owned(),
                WindowMenuItemTone::Normal,
                cx.listener(move |this, _event, window, cx| {
                    this.move_tab_to_new_window(tab, window, cx);
                }),
            ))
            .child(div().h(px(1.0)).my(px(2.0)).bg(theme.divider))
            .child(self.menu_item(
                "workspace-window-split-right",
                "Split right".to_owned(),
                WindowMenuItemTone::Normal,
                cx.listener(|this, _event, window, cx| {
                    this.menu_split(SplitAxis::Horizontal, window, cx);
                }),
            ))
            .child(self.menu_item(
                "workspace-window-split-down",
                "Split down".to_owned(),
                WindowMenuItemTone::Normal,
                cx.listener(|this, _event, window, cx| {
                    this.menu_split(SplitAxis::Vertical, window, cx);
                }),
            ))
            .child(div().h(px(1.0)).my(px(2.0)).bg(theme.divider))
            .child(self.menu_item(
                "workspace-window-close-tab",
                "Close tab".to_owned(),
                WindowMenuItemTone::Danger,
                cx.listener(Self::menu_close_tab),
            ));
        div()
            .id("workspace-window-menu-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::close_menu_click))
            .child(card)
            .into_any_element()
    }

    pub(super) fn menu_item(
        &self,
        id: impl Into<gpui::ElementId>,
        label: String,
        tone: WindowMenuItemTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let (text_color, hover_bg) = if tone == WindowMenuItemTone::Danger {
            (theme.danger, theme.danger.opacity(0.14))
        } else {
            (theme.foreground, theme.hover)
        };
        div()
            .id(id)
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(handler)
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label),
            )
            .into_any_element()
    }
}
