use super::{
    AnyElement, App, ClickEvent, Context, DialogMode, FONT_UI_SMALL, FluentBuilder, HEADER_HEIGHT,
    IconName, InteractiveElement, IntoElement, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, ParentElement,
    RADIUS_S, Role, SUBHEADER_HEIGHT, SidebarEdge, SidebarTab, StatefulInteractiveElement, Styled,
    TabState, Window, WorkspaceView, div, icon, px,
};

impl WorkspaceView {
    pub(super) fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_left_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Left);
        let mut sidebar = div()
            .id("left-sidebar")
            .role(Role::Region)
            .aria_label("Left sidebar")
            .relative()
            .flex()
            .flex_col()
            .w(px(self.left_sidebar_width))
            .min_w(px(MIN_SIDEBAR_WIDTH))
            .max_w(px(MAX_SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.panel)
            .border_r_1()
            .border_color(if active_left_drag {
                theme.accent
            } else {
                theme.divider
            })
            .child(self.render_left_sidebar_header(cx));
        if self.sidebar_tab == SidebarTab::Files {
            sidebar = sidebar.child(self.render_explorer_strip(cx));
        }
        let content = match self.sidebar_tab {
            SidebarTab::Files => self.render_file_tree(cx),
            SidebarTab::Search => self.render_search(cx),
            SidebarTab::Tags => self.render_tags(cx),
            SidebarTab::Bookmarks => self.render_bookmarks(cx),
            SidebarTab::Calendar => self.render_calendar(cx),
        };
        sidebar
            .child(content)
            .child(self.render_vault_footer(cx))
            .child(self.render_sidebar_resize_handle(SidebarEdge::Left, cx))
            .into_any_element()
    }

    pub(super) fn render_left_sidebar_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .id("left-sidebar-tabs")
            .role(Role::TabList)
            .aria_label("Sidebar tabs")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(4.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(self.sidebar_tab_button(
                "sidebar-files",
                IconName::Folder,
                if self.sidebar_tab == SidebarTab::Files {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_files_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-search",
                IconName::Search,
                if self.sidebar_tab == SidebarTab::Search {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_search_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-tags",
                IconName::Hash,
                if self.sidebar_tab == SidebarTab::Tags {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_tags_clicked),
            ))
            .child(self.sidebar_tab_button(
                "sidebar-bookmarks",
                IconName::Bookmark,
                if self.sidebar_tab == SidebarTab::Bookmarks {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::sidebar_bookmarks_clicked),
            ))
            .when(self.session.core_plugin_enabled("daily-notes"), |row| {
                row.child(self.sidebar_tab_button(
                    "sidebar-calendar",
                    IconName::Calendar,
                    if self.sidebar_tab == SidebarTab::Calendar {
                        TabState::Active
                    } else {
                        TabState::Inactive
                    },
                    cx.listener(|this, _event, window, cx| {
                        this.sidebar_calendar_clicked(window, cx);
                    }),
                ))
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("sidebar-collapse")
                    .role(Role::Button)
                    .aria_label("Collapse left sidebar")
                    .when(self.background_controls_focusable(), |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.left_visible = false;
                        this.redirect_sidebar_focus(window, cx);
                        cx.notify();
                    }))
                    .child(icon(IconName::PanelLeftClose, 15.0, theme.muted)),
            )
            .into_any_element()
    }

    pub(super) fn render_explorer_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .id("explorer-strip")
            .role(Role::Toolbar)
            .aria_label("Explorer actions")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(self.explorer_icon_button(
                "explorer-new-note",
                IconName::FilePlus,
                TabState::Inactive,
                cx.listener(|this, _event, _window, cx| {
                    this.open_dialog(DialogMode::NewNote, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-new-folder",
                IconName::FolderPlus,
                TabState::Inactive,
                cx.listener(|this, _event, _window, cx| {
                    this.create_folder_and_rename(None, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-collapse-all",
                IconName::ChevronsDownUp,
                TabState::Inactive,
                cx.listener(|this, _event, _window, cx| {
                    this.collapse_all_folders(cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-expand-all",
                IconName::ChevronsUpDown,
                TabState::Inactive,
                cx.listener(|this, _event, _window, cx| {
                    this.expand_all_folders(cx);
                }),
            ))
            .child(div().flex_1())
            .child(self.explorer_icon_button(
                "explorer-auto-reveal",
                IconName::Crosshair,
                if self.auto_reveal_active_file {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.toggle_auto_reveal(cx);
                }),
            ))
            .into_any_element()
    }

    pub(super) fn explorer_icon_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        let label = crate::a11y::explorer_label(id);
        let mut button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .when(self.background_controls_focusable(), |button| {
                button
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
            })
            .size(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .border_1()
            .cursor_pointer()
            .on_click(handler)
            .child(icon(
                icon_name,
                15.0,
                if active { theme.primary } else { theme.muted },
            ));
        if id == "explorer-auto-reveal" {
            button = button.aria_toggled(if active {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            });
        }
        if active {
            button = button
                .bg(theme.secondary_container)
                .border_color(theme.outline.opacity(0.6))
                .hover(|style| style.bg(theme.surface_highest));
        } else {
            button = button
                .border_color(theme.panel.opacity(0.0))
                .hover(|style| style.bg(theme.hover));
        }
        button.into_any_element()
    }

    pub(super) fn render_vault_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let vault = self
            .session
            .vault()
            .map_or_else(|| "No vault".to_owned(), |vault| vault.name().to_owned());
        div()
            .h(px(34.0))
            .px(px(8.0))
            .bg(theme.surface_lowest)
            .border_t_1()
            .border_color(theme.divider)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .id("vault-switcher")
                    .role(Role::Button)
                    .aria_label(format!("Switch vault: {vault}"))
                    .when(self.background_controls_focusable(), |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(theme.surface_lowest.opacity(0.0))
                    .cursor_pointer()
                    .hover(|style| {
                        style
                            .bg(theme.hover)
                            .border_color(theme.border.opacity(0.6))
                    })
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.open_welcome(cx);
                    }))
                    .child(
                        div()
                            .size(px(8.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(theme.accent),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(vault),
                    )
                    .child(icon(IconName::ChevronsUpDown, 12.0, theme.muted)),
            )
            .child(
                div()
                    .id("sidebar-settings")
                    .role(Role::Button)
                    .aria_label("Open settings")
                    .when(self.background_controls_focusable(), |button| {
                        button
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(crate::a11y::focus_ring(theme))
                    })
                    .size(px(26.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(Self::settings_clicked))
                    .child(icon(IconName::Settings, 14.0, theme.muted)),
            )
            .into_any_element()
    }
}
