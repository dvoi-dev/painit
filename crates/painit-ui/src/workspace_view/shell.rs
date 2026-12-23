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
        if !self.focus_mode {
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

    pub(super) fn render_pane_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        self.render_pane_node(self.session.workspace().root(), cx)
    }

    pub(super) fn render_pane_node(&self, node: &PaneNode, cx: &mut Context<Self>) -> AnyElement {
        match node {
            PaneNode::Leaf(pane) => self.render_leaf_pane(pane, cx),
            PaneNode::Split(split) => {
                let theme = self.theme;
                let first = self.render_pane_node(&split.first, cx);
                let second = self.render_pane_node(&split.second, cx);
                let container = div()
                    .flex()
                    .flex_1()
                    .size_full()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .gap(px(1.0))
                    .bg(theme.divider);
                match split.direction {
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

    pub(super) fn render_leaf_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let focused = pane.id() == self.session.workspace().focused_pane_id();
        let pane_id = pane.id();
        let tabs = (!self.focus_mode).then(|| self.render_tabs(pane, cx));
        let pane_focus = if focused {
            PaneFocusState::Focused
        } else {
            PaneFocusState::Unfocused
        };
        let view_header = if self.focus_mode {
            None
        } else {
            pane.active_tab()
                .filter(|tab| !is_graph_view_note(tab.note()))
                .map(|tab| self.render_pane_view_header(tab, pane_focus, cx))
        };
        let content = if self.stacked_tabs {
            self.render_stacked_pane(pane, cx)
        } else if focused {
            self.render_editor_area(pane.id(), cx)
        } else {
            self.render_static_pane(pane, cx)
        };
        let mut container = div()
            .id(SharedString::from(format!("pane-{}", pane.id().value())))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(160.0))
            .min_h(px(0.0))
            .bg(theme.background)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _event: &gpui::MouseDownEvent, _window, cx| {
                    this.focus_pane(pane_id, cx);
                }),
            )
            .children(tabs);
        if let Some(header) = view_header {
            container = container.child(header);
        }
        container.child(content).into_any_element()
    }

    pub(super) fn render_pane_view_header(
        &self,
        tab: &Tab,
        pane_focus: PaneFocusState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let folder = self
            .session
            .note_path(tab.note())
            .and_then(|path| path.parent().map(ToOwned::to_owned))
            .or_else(|| {
                std::path::Path::new(tab.note().as_str())
                    .parent()
                    .map(|parent| parent.to_string_lossy().replace('\\', "/"))
                    .filter(|parent| !parent.is_empty())
            })
            .unwrap_or_default();
        let mut breadcrumb = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .text_size(px(FONT_UI_SMALLER));
        if !folder.is_empty() {
            breadcrumb = breadcrumb.child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(theme.outline)
                    .child(format!("{} / ", folder.replace('/', " / "))),
            );
        }
        let tab_note = tab.note().clone();
        let is_indexed = self
            .session
            .index()
            .is_some_and(|index| index.note(&tab_note).is_some());
        let renaming = pane_focus == PaneFocusState::Focused
            && matches!(
                &self.inline_rename,
                Some(InlineRename::Note {
                    note: active,
                    location: InlineRenameLocation::PaneHeader,
                }) if active == tab.note()
            );
        if renaming {
            breadcrumb = breadcrumb.child(
                div()
                    .flex_1()
                    .max_w(px(360.0))
                    .min_w(px(120.0))
                    .child(self.render_inline_rename_box(cx)),
            );
        } else {
            let mut title_pill = div()
                .id("pane-title-rename")
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(RADIUS_S))
                .overflow_hidden();
            if is_indexed {
                title_pill = title_pill
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.start_inline_rename_note(
                            tab_note.clone(),
                            InlineRenameLocation::PaneHeader,
                            cx,
                        );
                    }));
            }
            title_pill = title_pill.child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(tab.title().to_owned()),
            );
            if is_indexed {
                title_pill =
                    title_pill.child(div().flex_shrink_0().flex().items_center().child(icon(
                        IconName::Pencil,
                        12.0,
                        theme.outline.opacity(0.75),
                    )));
            }
            breadcrumb = breadcrumb.child(title_pill);
        }
        let previewing = tab.view() == ViewMode::Preview;
        let mut controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0();
        if tab.is_dirty() {
            controls = controls.child(
                div()
                    .id("tool-save")
                    .h(px(22.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(9.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.accent)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.on_primary)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.accent_hover))
                    .on_click(cx.listener(Self::save_clicked))
                    .child(icon(IconName::Save, 13.0, theme.on_primary))
                    .child("Save"),
            );
        }
        let (preview_icon, preview_label) = if previewing {
            (IconName::BookOpen, "Reading")
        } else {
            (IconName::Pencil, "Editing")
        };
        let preview_color = if previewing {
            theme.primary
        } else {
            theme.muted
        };
        controls = controls
            .child(
                div()
                    .id("tool-preview")
                    .h(px(22.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(if previewing {
                        theme.outline.opacity(0.6)
                    } else {
                        theme.divider
                    })
                    .bg(if previewing {
                        theme.secondary_container
                    } else {
                        theme.panel_alt
                    })
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(preview_color)
                    .cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(if previewing {
                                theme.surface_highest
                            } else {
                                theme.hover
                            })
                            .border_color(theme.border_focus.opacity(0.8))
                            .text_color(theme.foreground)
                    })
                    .on_click(cx.listener(Self::preview_clicked))
                    .child(icon(preview_icon, 13.0, preview_color))
                    .child(preview_label),
            )
            .child(
                div()
                    .id("tool-find")
                    .size(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(if self.find_visible {
                        theme.outline.opacity(0.6)
                    } else {
                        theme.background.opacity(0.0)
                    })
                    .bg(if self.find_visible {
                        theme.secondary_container
                    } else {
                        theme.background.opacity(0.0)
                    })
                    .cursor_pointer()
                    .hover(|style| {
                        style.bg(if self.find_visible {
                            theme.surface_highest
                        } else {
                            theme.hover
                        })
                    })
                    .on_click(cx.listener(Self::find_clicked))
                    .child(icon(
                        IconName::Search,
                        14.0,
                        if self.find_visible {
                            theme.primary
                        } else {
                            theme.muted
                        },
                    )),
            );
        div()
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(16.0))
            .bg(theme.background)
            .border_b_1()
            .border_color(theme.divider)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(breadcrumb)
            .child(controls)
            .into_any_element()
    }

    pub(super) fn render_stacked_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let focused = pane.id() == self.session.workspace().focused_pane_id();
        let theme = self.theme;
        if pane.tabs().is_empty() {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child("Empty pane")
                .into_any_element();
        }
        let active = pane.active_tab_id();
        let mut row = div()
            .id(SharedString::from(format!("stacked-{}", pane.id().value())))
            .flex()
            .flex_row()
            .flex_1()
            .min_h(px(0.0))
            .overflow_x_scroll();
        for tab in pane.tabs() {
            let is_active = active == Some(tab.id());
            let body = if focused && is_active {
                self.render_editor_area(pane.id(), cx)
            } else {
                self.render_static_tab(pane.id(), tab, cx)
            };
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "stacked-tab-{}",
                        tab.id().value()
                    )))
                    .flex()
                    .flex_col()
                    .w(px(380.0))
                    .min_w(px(260.0))
                    .min_h(px(0.0))
                    .border_r_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .relative()
                            .px(px(10.0))
                            .py(px(5.0))
                            .border_b_1()
                            .border_color(if is_active {
                                theme.accent
                            } else {
                                theme.divider
                            })
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(if is_active {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                theme.foreground
                            } else {
                                theme.muted
                            })
                            .bg(if is_active {
                                theme.secondary_container
                            } else {
                                theme.panel
                            })
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(tab.title().to_owned()),
                    )
                    .child(body),
            );
        }
        row.into_any_element()
    }

    pub(super) fn render_tabs(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let pane_focused = pane.id() == self.session.workspace().focused_pane_id();
        let mut bar = div()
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
        for tab in pane.tabs() {
            let active = pane.active_tab_id() == Some(tab.id());
            let tab_id = tab.id();
            let note = tab.note().clone();
            let is_graph_tab = is_graph_view_note(&note);
            let menu_note = note.clone();
            let close_note = note.clone();
            let pinned = self.pinned_tabs.contains(&tab_id);
            let dirty = tab.is_dirty();
            let mut pill = div()
                .id(SharedString::from(format!("tab-{}", tab_id.value())))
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
                .rounded(px(6.0))
                .text_size(px(FONT_UI_SMALL))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.activate_tab(tab_id, note.clone(), cx);
                }))
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        this.overlay = Overlay::FileMenu {
                            note: menu_note.clone(),
                            tab: Some(tab_id),
                            position: event.position,
                            submenu: None,
                        };
                        this.pending_focus = Some(FocusTarget::Workspace);
                        cx.notify();
                    }),
                );
            if active {
                pill = pill
                    .bg(theme.background)
                    .border_1()
                    .border_color(if pane_focused {
                        theme.border
                    } else {
                        theme.divider.opacity(0.75)
                    })
                    .text_color(if pane_focused {
                        theme.foreground
                    } else {
                        theme.muted
                    })
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(
                        div()
                            .absolute()
                            .left(px(8.0))
                            .right(px(8.0))
                            .bottom_0()
                            .h(px(2.0))
                            .rounded_t(px(1.0))
                            .bg(if pane_focused {
                                theme.accent
                            } else {
                                theme.outline.opacity(0.55)
                            }),
                    );
            } else {
                pill = pill
                    .border_1()
                    .border_color(theme.panel.opacity(0.0))
                    .text_color(theme.muted)
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground));
            }
            if pinned {
                pill = pill.child(
                    div()
                        .id(SharedString::from(format!("pin-{}", tab_id.value())))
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
                            this.toggle_tab_pin(tab_id, cx);
                        }))
                        .child(icon(IconName::Pin, 11.0, theme.primary)),
                );
            }
            if dirty {
                pill = pill.child(div().size(px(6.0)).flex_shrink_0().rounded_full().bg(
                    if active && pane_focused {
                        theme.accent
                    } else {
                        theme.accent.opacity(0.8)
                    },
                ));
            }
            if is_graph_tab {
                pill = pill.child(icon(
                    IconName::Graph,
                    13.0,
                    if active && pane_focused {
                        theme.primary
                    } else {
                        theme.muted
                    },
                ));
            }
            let title = div()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(tab.title().to_owned());
            pill = pill.child(title).when(!pinned, |tab| {
                tab.child(
                    div()
                        .id(SharedString::from(format!("close-{}", tab_id.value())))
                        .size(px(16.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RADIUS_S))
                        .hover(|style| style.bg(theme.surface_highest))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.close_tab(tab_id, &close_note, cx);
                        }))
                        .child(icon(IconName::X, 12.0, theme.muted)),
                )
            });
            bar = bar.child(pill);
        }
        bar = bar
            .child(
                div()
                    .id("new-tab")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(26.0))
                    .flex_shrink_0()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(Self::new_note_clicked))
                    .child(icon(IconName::Plus, 14.0, theme.muted)),
            )
            .child(div().flex_1())
            .child(Self::sidebar_toggle(
                "toggle-right-sidebar",
                IconName::PanelRight,
                if self.right_visible {
                    theme.primary
                } else {
                    theme.muted
                },
                &theme,
                cx.listener(|this, _event, window, cx| {
                    this.right_visible = !this.right_visible;
                    this.redirect_right_sidebar_focus(window, cx);
                    cx.notify();
                }),
            ));
        bar.into_any_element()
    }

    pub(super) fn render_editor_area(&self, pane_id: PaneId, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if let Some(tab) = self.session.workspace().focused_tab()
            && is_graph_view_note(tab.note())
        {
            return self.render_graph_tab(pane_id, tab.id());
        }
        let Some(note) = self.session.active_note().cloned() else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .bg(theme.background)
                .text_color(theme.muted)
                .child("Select a note or create a new one")
                .into_any_element();
        };
        if let Some(external) = self.render_external(&note) {
            return external;
        }
        let view = self
            .session
            .workspace()
            .focused_tab()
            .map_or(ViewMode::Source, Tab::view);
        let mut area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .bg(theme.background);
        if self.find_visible {
            area = area.child(self.render_find_bar(cx));
        }
        let content = match view {
            ViewMode::Source => {
                let scroll = self.editor.read(cx).scroll_handle().clone();
                div()
                    .id("editor-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .bg(theme.background)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            if this.conflict.is_some() {
                                let _blocked = this.block_for_conflict(cx);
                                return;
                            }
                            this.suggest_popover.clear();
                            this.slash_popover.clear();
                            this.overlay = Overlay::EditorMenu {
                                position: event.position,
                                link_target: None,
                                submenu: None,
                            };
                            this.pending_focus = Some(FocusTarget::Workspace);
                            cx.notify();
                        }),
                    )
                    .child(
                        self.reading_options()
                            .width
                            .limit(div().w_full())
                            .mx_auto()
                            .px(px(32.0))
                            .py(px(24.0))
                            .children(self.render_inline_title(&note, px(0.0), cx))
                            .child(self.editor.clone())
                            .child(self.render_document_backlinks(&note, cx)),
                    )
                    .into_any_element()
            }
            ViewMode::Preview => {
                let weak = cx.weak_entity();
                let on_link: LinkHandler = Rc::new(move |target, app| {
                    let _ = weak.update(app, |this: &mut Self, cx| this.open_link(target, cx));
                });
                let empty = ParsedMarkdown::default();
                let parsed = self
                    .preview_cache
                    .get(&note)
                    .map_or(&empty, |cached| &cached.parsed);
                div()
                    .id("preview-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .bg(theme.background)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                            cx.stop_propagation();
                            if this.conflict.is_some() {
                                let _blocked = this.block_for_conflict(cx);
                                return;
                            }
                            this.overlay = Overlay::PreviewMenu {
                                position: event.position,
                            };
                            this.pending_focus = Some(FocusTarget::Workspace);
                            cx.notify();
                        }),
                    )
                    .child(
                        self.reading_options()
                            .width
                            .limit(div().w_full())
                            .mx_auto()
                            .px(px(32.0))
                            .py(px(24.0))
                            .children(self.render_inline_title(&note, px(24.0), cx))
                            .child(
                                self.render_preview_markdown(parsed, &note, &theme, &on_link, cx),
                            )
                            .child(self.render_document_backlinks(&note, cx)),
                    )
                    .into_any_element()
            }
        };
        let mut viewport = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(content);
        if !self.slash_popover.is_empty() {
            viewport = viewport.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(32.0))
                    .w(px(420.0))
                    .max_w(px(420.0))
                    .rounded(px(RADIUS_M))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(self.slash_popover.render(&self.theme, {
                        let weak = cx.weak_entity();
                        Rc::new(move |index: usize, app: &mut App| {
                            let _ = weak.update(app, move |this: &mut Self, cx| {
                                this.accept_slash_at(index, cx);
                            });
                        })
                    })),
            );
        } else if !self.suggest_popover.is_empty() {
            viewport = viewport.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(32.0))
                    .w(px(380.0))
                    .max_w(px(380.0))
                    .rounded(px(RADIUS_M))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(self.suggest_popover.render(&self.theme, {
                        let weak = cx.weak_entity();
                        Rc::new(move |index: usize, app: &mut App| {
                            let _ = weak.update(app, move |this: &mut Self, cx| {
                                this.accept_suggestion_at(index, SuggestAcceptKind::Whole, cx);
                            });
                        })
                    })),
            );
        }
        area.child(viewport).into_any_element()
    }

    pub(super) fn render_static_pane(&self, pane: &Pane, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(tab) = pane.active_tab() else {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(theme.muted)
                .child("Empty pane")
                .into_any_element();
        };
        self.render_static_tab(pane.id(), tab, cx)
    }

    pub(super) fn render_static_tab(
        &self,
        pane_id: PaneId,
        tab: &Tab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        if is_graph_view_note(tab.note()) {
            return self.render_graph_tab(pane_id, tab.id());
        }
        if let Some(external) = self.render_external(tab.note()) {
            return external;
        }
        let weak = cx.weak_entity();
        let on_link: LinkHandler = Rc::new(move |target, app| {
            let _ = weak.update(app, |this: &mut Self, cx| this.open_link(target, cx));
        });
        let empty = ParsedMarkdown::default();
        let parsed = self
            .preview_cache
            .get(tab.note())
            .map_or(&empty, |cached| &cached.parsed);
        div()
            .id(SharedString::from(format!(
                "static-pane-{}",
                tab.id().value()
            )))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .bg(theme.background)
            .child(
                self.reading_options()
                    .width
                    .limit(div().w_full())
                    .mx_auto()
                    .px(px(24.0))
                    .py(px(16.0))
                    .children(self.render_inline_title(tab.note(), px(24.0), cx))
                    .child(self.render_preview_markdown(parsed, tab.note(), &theme, &on_link, cx))
                    .child(self.render_document_backlinks(tab.note(), cx)),
            )
            .into_any_element()
    }

    /// The file name above the text, `inset` as far as the text is. A click
    /// renames the note.
    fn render_inline_title(
        &self,
        note: &NoteId,
        inset: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.app_setting(AppToggle::ShowInlineTitle) {
            return None;
        }
        let title = self.session.note_path(note)?.file_stem().to_owned();
        let target = note.clone();
        let (size, weight, _) = crate::theme::heading_style_scaled(1, self.text_scale);
        Some(
            div()
                .id(SharedString::from(format!(
                    "inline-title-{}",
                    note.as_str()
                )))
                .w_full()
                .px(inset)
                .pb(px(12.0))
                .cursor_pointer()
                .text_size(px(size))
                .font_weight(weight)
                .text_color(self.theme.foreground)
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.start_inline_rename_note(
                        target.clone(),
                        InlineRenameLocation::PaneHeader,
                        cx,
                    );
                }))
                .child(title)
                .into_any_element(),
        )
    }

    pub(super) fn render_preview_markdown(
        &self,
        parsed: &ParsedMarkdown,
        note: &NoteId,
        theme: &Theme,
        on_link: &LinkHandler,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body_size = FONT_TEXT * self.text_scale;
        let (Some(index), Some(root)) = (self.session.index(), self.session.vault_root()) else {
            return render_parsed_markdown_scaled(parsed, theme, body_size, on_link);
        };
        let mut resolver = PreviewEmbedResolver {
            index,
            root,
            source: Some(note.as_str()),
            bases: HashMap::new(),
        };
        for target in parsed.base_embed_targets() {
            let Some(path) = resolver.resolve(&target) else {
                continue;
            };
            if resolver.bases.contains_key(&path) {
                continue;
            }
            let cached = self
                .base_embeds
                .borrow()
                .get(&(note.clone(), path.clone()))
                .cloned();
            let Some(full) = crate::vault_files::resolve(root, std::path::Path::new(&path)) else {
                continue;
            };
            let entity = cached.unwrap_or_else(|| {
                let files = self.vault_files(root);
                let theme = *theme;
                let entity = cx.new(|cx| {
                    let mut view = crate::bases_view::BasesView::new(cx, full, files);
                    view.set_theme(theme, cx);
                    view
                });
                self.base_embeds
                    .borrow_mut()
                    .insert((note.clone(), path.clone()), entity.clone());
                entity
            });
            resolver.bases.insert(path, entity);
        }
        render_parsed_markdown_with(parsed, theme, body_size, on_link, &resolver)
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
            .child(self.styled_button(
                "find-case",
                "Aa",
                toggle_tone(self.find_case_sensitive),
                cx.listener(Self::toggle_find_case_clicked),
            ))
            .child(self.styled_button(
                "find-regex",
                ".*",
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
        let mut bar = div()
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
