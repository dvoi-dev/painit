use super::*;

impl WorkspaceView {
    pub(super) fn render_indent_guides(&self, depth: usize) -> Vec<AnyElement> {
        let guide_color = self.theme.border.opacity(0.4);
        (0..depth)
            .map(|level| {
                let level_f32 = f32::from(u16::try_from(level).unwrap_or(u16::MAX));
                div()
                    .absolute()
                    .left(px(f32::mul_add(level_f32, TREE_INDENT, 12.0)))
                    .top_0()
                    .bottom_0()
                    .w(px(1.0))
                    .bg(guide_color)
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn file_tree_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.sidebar_cache.file_tree.rows.get(index) else {
            return div().into_any_element();
        };
        match row {
            FileTreeRow::Directory {
                path,
                name,
                depth,
                collapsed,
            } => self.render_directory_row(path, name, *depth, OnOff::from(*collapsed), cx),
            FileTreeRow::Note {
                path,
                note,
                title,
                depth,
            } => self.render_note_row(path, note, title, *depth, cx),
            FileTreeRow::External {
                path,
                note,
                title,
                canvas,
                depth,
            } => self.render_external_row(
                path,
                note,
                title,
                if *canvas {
                    IconName::LayoutGrid
                } else {
                    IconName::Table
                },
                *depth,
                cx,
            ),
        }
    }

    pub(super) fn render_directory_row(
        &self,
        path: &str,
        name: &str,
        depth: usize,
        collapsed_state: OnOff,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let toggle_target = path.to_owned();
        let menu_target = path.to_owned();
        let drop_target = path.to_owned();
        let (chevron, folder_icon) = if collapsed_state.is_on() {
            (IconName::ChevronRight, IconName::Folder)
        } else {
            (IconName::ChevronDown, IconName::FolderOpen)
        };
        let menu_active = matches!(
            &self.overlay,
            Overlay::SidebarMenu {
                folder: Some(active),
                ..
            } | Overlay::ConfirmDeleteFolder(active)
                | Overlay::Dialog(DialogMode::NewNoteIn(active) | DialogMode::NewFolderIn(active))
                if active == path
        );
        let renaming = matches!(
            &self.inline_rename,
            Some(InlineRename::Folder { path: active }) if active == path
        );
        let row_active = menu_active || renaming;
        div()
            .id(SharedString::from(format!("file-dir-{path}")))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 6.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if row_active {
                theme.foreground
            } else {
                theme.muted
            })
            .cursor_pointer()
            .when(row_active, |row| {
                row.bg(theme.secondary_container)
                    .border_1()
                    .border_color(theme.accent)
            })
            .when(!row_active, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .when(!renaming, |row| {
                row.on_click(cx.listener(move |this, _event, _window, cx| {
                    this.toggle_folder_expanded(&toggle_target, cx);
                }))
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::SidebarMenu {
                        folder: Some(menu_target.clone()),
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(move |this, drag: &FileDrag, _window, cx| {
                this.move_note_to_directory(&drag.note, &drop_target, cx);
            }))
            .drag_over::<FileDrag>(move |style, _drag, _window, _cx| style.bg(theme.hover))
            .when(row_active, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.0))
                        .bottom(px(5.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                )
            })
            .children(self.render_indent_guides(depth))
            .child(
                div()
                    .w(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(chevron, 12.0, theme.outline)),
            )
            .child(icon(
                folder_icon,
                14.0,
                if row_active {
                    theme.primary
                } else {
                    theme.muted
                },
            ))
            .child(if renaming {
                self.render_inline_rename_box(cx)
            } else {
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name.to_owned())
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(super) fn render_note_row(
        &self,
        path: &NotePath,
        note: &NoteId,
        title: &str,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let menu_target = note.clone();
        let drag_target = note.clone();
        let selected = self.file_selection.as_ref() == Some(note);
        let menu_active = matches!(
            &self.overlay,
            Overlay::FileMenu { note: active, .. }
                | Overlay::ConfirmDelete(active)
                | Overlay::Dialog(DialogMode::Move(active) | DialogMode::Duplicate(active))
                if active == note
        );
        let renaming = matches!(
            &self.inline_rename,
            Some(InlineRename::Note {
                note: active,
                location: InlineRenameLocation::FileTree,
            }) if active == note
        );
        let highlighted = selected || menu_active || renaming;
        let mut row = div()
            .id(SharedString::from(format!("file-{}", path.as_str())))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 20.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if highlighted {
                theme.foreground
            } else {
                theme.muted
            })
            .bg(if highlighted {
                theme.secondary_container
            } else {
                theme.panel
            })
            .when(menu_active || renaming, |row| {
                row.border_1().border_color(theme.accent)
            })
            .cursor_pointer()
            .when(!highlighted, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .when(!renaming, |row| {
                row.on_click(cx.listener(move |this, _event, window, cx| {
                    this.file_selection = Some(target.clone());
                    window.focus(&this.file_tree_focus, cx);
                    this.open_note(target.clone(), cx);
                }))
                .on_drag(
                    FileDrag {
                        note: drag_target,
                        label: title.to_owned().into(),
                    },
                    move |drag, _offset, _window, cx| {
                        cx.new(|_| FileDragGhost {
                            label: drag.label.clone(),
                            theme,
                        })
                    },
                )
            })
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.file_selection = Some(menu_target.clone());
                    this.overlay = Overlay::FileMenu {
                        note: menu_target.clone(),
                        tab: None,
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .children(self.render_indent_guides(depth));
        if highlighted {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(2.0))
                    .rounded(px(1.0))
                    .bg(theme.accent),
            );
        }
        row.child(if renaming {
            self.render_inline_rename_box(cx)
        } else {
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.to_owned())
                .into_any_element()
        })
        .into_any_element()
    }

    pub(super) fn render_external_row(
        &self,
        path: &str,
        note: &NoteId,
        title: &str,
        icon_name: IconName,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let file = PathBuf::from(path);
        let selected = self.file_selection.as_ref() == Some(note);
        let text_color = if selected {
            theme.foreground
        } else {
            theme.muted
        };
        let mut row = div()
            .id(SharedString::from(format!("file-{path}")))
            .relative()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .mb(px(ROW_GAP))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px(f32::mul_add(depth_f32, TREE_INDENT, 20.0)))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .bg(if selected {
                theme.secondary_container
            } else {
                theme.panel
            })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.file_selection = Some(target.clone());
                window.focus(&this.file_tree_focus, cx);
                this.open_external(file.clone(), cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| {
                    cx.stop_propagation();
                }),
            )
            .children(self.render_indent_guides(depth));
        if selected {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(2.0))
                    .rounded(px(1.0))
                    .bg(theme.accent),
            );
        }
        row.child(icon(icon_name, 13.0, text_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title.to_owned()),
            )
            .into_any_element()
    }

    /// The button that shows or hides a sidebar. Only its icon colour follows
    /// the state, because it is a switch and not a selected destination.
    pub(super) fn sidebar_toggle(
        id: &'static str,
        icon_name: IconName,
        color: gpui::Hsla,
        theme: &Theme,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let hover = theme.hover;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(6.0))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(on_click)
            .child(icon(icon_name, 15.0, color))
            .into_any_element()
    }

    pub(super) fn render_activity_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tab_state = |tab: SidebarTab| {
            if self.left_visible && self.sidebar_tab == tab {
                TabState::Active
            } else {
                TabState::Inactive
            }
        };
        div()
            .id("activity-rail")
            .flex()
            .flex_col()
            .items_center()
            .w(px(RAIL_WIDTH))
            .h_full()
            .pb(px(6.0))
            .gap(px(2.0))
            .bg(theme.surface_lowest)
            .border_r_1()
            .border_color(theme.divider)
            .child(
                div()
                    .w_full()
                    .h(px(HEADER_HEIGHT))
                    .flex_shrink_0()
                    .mb(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Self::sidebar_toggle(
                        "rail-toggle-sidebar",
                        IconName::PanelLeft,
                        if self.left_visible {
                            theme.primary
                        } else {
                            theme.muted
                        },
                        &theme,
                        cx.listener(|this, _event, window, cx| {
                            this.left_visible = !this.left_visible;
                            this.redirect_sidebar_focus(window, cx);
                            cx.notify();
                        }),
                    )),
            )
            .child(self.rail_button(
                "rail-quick-switch",
                IconName::QuickSwitch,
                if matches!(self.overlay, Overlay::Palette(PaletteMode::Notes)) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::quick_switch_clicked),
            ))
            .child(self.rail_button(
                "rail-palette",
                IconName::Terminal,
                if matches!(self.overlay, Overlay::Palette(PaletteMode::Commands)) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::palette_clicked),
            ))
            .child(self.rail_button(
                "rail-search",
                IconName::Search,
                tab_state(SidebarTab::Search),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Search, event, window, cx);
                }),
            ))
            .child(self.rail_button(
                "rail-graph",
                IconName::Graph,
                if matches!(self.overlay, Overlay::Graph) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.open_graph(cx);
                }),
            ))
            .child(self.rail_button(
                "rail-tags",
                IconName::Hash,
                tab_state(SidebarTab::Tags),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Tags, event, window, cx);
                }),
            ))
            .child(self.rail_button(
                "rail-bookmarks",
                IconName::Bookmark,
                tab_state(SidebarTab::Bookmarks),
                cx.listener(|this, event, window, cx| {
                    this.rail_sidebar_clicked(SidebarTab::Bookmarks, event, window, cx);
                }),
            ))
            .child(div().flex_1())
            .child(self.rail_button(
                "rail-help",
                IconName::HelpCircle,
                if matches!(self.overlay, Overlay::Help) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.open_help(cx);
                }),
            ))
            .child(self.rail_button(
                "rail-settings",
                IconName::Settings,
                if matches!(self.overlay, Overlay::Settings) {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(Self::settings_clicked),
            ))
            .into_any_element()
    }

    pub(super) fn render_left_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_left_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Left);
        let mut sidebar = div()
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
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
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
            .child(div().flex_1())
            .child(
                div()
                    .id("sidebar-collapse")
                    .size(px(24.0))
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
                    .child(icon(IconName::PanelLeftClose, 15.0, theme.outline)),
            )
            .into_any_element()
    }

    pub(super) fn render_explorer_strip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let collapse_icon = if self.any_folder_expanded() {
            IconName::ChevronsDownUp
        } else {
            IconName::ChevronsUpDown
        };
        div()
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
                cx.listener(|this, _event, _window, cx| {
                    this.open_dialog(DialogMode::NewNote, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-new-folder",
                IconName::FolderPlus,
                cx.listener(|this, _event, _window, cx| {
                    this.open_dialog(DialogMode::NewFolder, cx);
                }),
            ))
            .child(self.explorer_icon_button(
                "explorer-collapse-all",
                collapse_icon,
                cx.listener(|this, _event, _window, cx| {
                    this.toggle_all_folders(cx);
                }),
            ))
            .into_any_element()
    }

    pub(super) fn explorer_icon_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(handler)
            .child(icon(icon_name, 14.0, theme.muted))
            .into_any_element()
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
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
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
                    .size(px(24.0))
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

    pub(super) fn schedule_search_debounce(&mut self, query: String, cx: &mut Context<Self>) {
        if query.is_empty() {
            self.commit_search_query(query, cx);
            return;
        }
        self.search_debounce_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                this.search_query = query;
                this.search_debounce_task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn commit_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_debounce_task = None;
        if self.search_query != query {
            self.search_query = query;
            cx.notify();
        }
    }

    pub(super) fn refresh_sidebar_cache(&mut self) {
        let index_key = IndexCacheKey::from_vault_key(self.session.cache_key());
        if self.left_visible {
            match self.sidebar_tab {
                SidebarTab::Files => {
                    let tree_key = FileTreeCacheKey {
                        index: index_key,
                        collapsed_version: self.folder_state_version,
                    };
                    if self.sidebar_cache.file_tree.key != Some(tree_key) {
                        let notes = self
                            .session
                            .note_paths()
                            .into_iter()
                            .map(|path| {
                                let note = NoteId::from_path(&path);
                                let title = self
                                    .session
                                    .index()
                                    .and_then(|index| index.note(&note))
                                    .map_or_else(
                                        || path.file_stem().to_owned(),
                                        |indexed| indexed.title().to_owned(),
                                    );
                                (path, note, title)
                            })
                            .collect::<Vec<_>>();
                        let mut externals = Vec::new();
                        if let Some(index) = self.session.index() {
                            for attachment in index.attachments() {
                                let path = std::path::Path::new(attachment);
                                let Some(kind) = external_kind(path) else {
                                    continue;
                                };
                                let Ok(note) = NoteId::new(attachment.to_owned()) else {
                                    continue;
                                };
                                let title = path.file_stem().map_or_else(
                                    || attachment.to_owned(),
                                    |stem| stem.to_string_lossy().into_owned(),
                                );
                                externals.push((
                                    attachment.to_owned(),
                                    note,
                                    title,
                                    kind == ExternalKind::Canvas,
                                ));
                            }
                        }
                        self.sidebar_cache.file_tree.rows = build_file_tree_rows(
                            notes,
                            externals,
                            &self.created_folders,
                            &self.expanded_folders,
                        );
                        self.sidebar_cache.file_tree.key = Some(tree_key);
                    }
                }
                SidebarTab::Search => {
                    let search_key = SearchCacheKey {
                        index: index_key,
                        query: self.search_query.clone(),
                        tag_filter: self.tag_filter.clone(),
                    };
                    if self.sidebar_cache.search.key.as_ref() != Some(&search_key) {
                        let mut query = FullTextQuery::new(search_key.query.clone()).with_limit(50);
                        if let Some(tag) = &search_key.tag_filter {
                            query = query.with_tag(tag);
                        }
                        self.sidebar_cache.search.hits = self.session.search_full_text(&query);
                        self.sidebar_cache.search.key = Some(search_key);
                    }
                }
                SidebarTab::Tags => {
                    if self.sidebar_cache.tags.key != Some(index_key) {
                        let tags = self.session.tags();
                        self.sidebar_cache.tags.tree = tag_tree(tags.iter().cloned());
                        self.sidebar_cache.tags.tags = tags;
                        self.sidebar_cache.tags.key = Some(index_key);
                    }
                }
                SidebarTab::Bookmarks => {}
            }
        }

        let active = self.session.active_note().cloned();
        match active.as_ref() {
            Some(note) => {
                let key = BacklinkCacheKey {
                    index: index_key,
                    note: note.clone(),
                };
                if self.sidebar_cache.backlinks.key.as_ref() != Some(&key) {
                    self.sidebar_cache.backlinks.backlinks = self.session.backlinks(note);
                    self.sidebar_cache.backlinks.key = Some(key);
                }
                let revision = self.session.note_revision(note);
                let mention_key = MentionCacheKey {
                    index: index_key,
                    note: note.clone(),
                    revision,
                };
                if self.sidebar_cache.mentions.key.as_ref() != Some(&mention_key) {
                    if let Some(index) = self.session.index() {
                        self.sidebar_cache.mentions.incoming = unlinked_incoming(index, note);
                        self.sidebar_cache.mentions.outgoing = unlinked_outgoing(index, note);
                    }
                    self.sidebar_cache.mentions.key = Some(mention_key);
                }
                let stale_document = self
                    .pane_document
                    .as_ref()
                    .is_none_or(|cached| cached.note != *note || cached.revision != revision);
                if stale_document && let Some(content) = self.session.note_content(note) {
                    let title = self
                        .session
                        .note_title(note)
                        .unwrap_or_else(|| note.as_str());
                    let document = painit_core::Document::parse(content, title);
                    self.pane_document = Some(PaneDocument {
                        note: note.clone(),
                        revision,
                        rows: property_rows(&document.frontmatter),
                        outline: outline(&document),
                    });
                }
            }
            None => {
                self.sidebar_cache.backlinks.key = None;
                self.sidebar_cache.backlinks.backlinks.clear();
                self.sidebar_cache.mentions.key = None;
                self.sidebar_cache.mentions.incoming = MentionSection::default();
                self.sidebar_cache.mentions.outgoing.clear();
                self.pane_document = None;
            }
        }
    }

    pub(super) fn refresh_preview_cache(&mut self) {
        self.preview_cache
            .retain(|note, _| self.session.note_revision(note) != 0);
        let mut visible_notes = Vec::new();
        collect_preview_notes(self.session.workspace(), &mut visible_notes);
        for note in visible_notes {
            let revision = self.session.note_revision(&note);
            if revision == 0 {
                continue;
            }
            let needs_parse = self
                .preview_cache
                .get(&note)
                .is_none_or(|cached| cached.revision != revision);
            if needs_parse && let Some(content) = self.session.note_content(&note) {
                let parsed = parse_markdown(content);
                self.preview_cache
                    .insert(note, CachedPreview { revision, parsed });
            }
        }
    }

    pub(super) fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let rows = &self.sidebar_cache.file_tree.rows;
        let mut tree = div()
            .id("file-tree")
            .track_focus(&self.file_tree_focus)
            .key_context("FileTree")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .px(px(8.0))
            .py(px(6.0))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _window, cx| {
                    this.overlay = Overlay::SidebarMenu {
                        folder: None,
                        position: event.position,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            );
        if rows.is_empty() {
            tree = tree.child(
                div()
                    .p(px(8.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No Markdown notes"),
            );
        } else {
            let row_count = rows.len();
            tree = tree.child(
                uniform_list(
                    "file-tree-list",
                    row_count,
                    cx.processor(
                        |this: &mut Self, range: std::ops::Range<usize>, _window, cx| {
                            let mut items = Vec::with_capacity(range.len());
                            for index in range {
                                items.push(this.file_tree_row(index, cx));
                            }
                            items
                        },
                    ),
                )
                .flex_1()
                .min_h(px(0.0)),
            );
        }
        tree.into_any_element()
    }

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
            .child(self.recessed_input_well(self.search_input.clone()));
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
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .cursor_pointer()
                            .hover(|style| style.text_color(theme.foreground))
                            .on_click(cx.listener(|this, _event, _window, cx| {
                                this.tag_filter = None;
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
        if hits.is_empty() {
            results = results.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        if self.search_query.is_empty() && self.tag_filter.is_none() {
                            "Type to search the vault"
                        } else {
                            "No matches"
                        },
                    ),
            );
        }
        for hit in hits {
            let note = hit.id.clone();
            let title = hit.title.clone();
            let name_ranges = hit.name_ranges.clone();
            let lines = hit.lines.clone();
            let field = search_field_label(hit.matched_field);
            let mut row = div()
                .id(SharedString::from(format!("search-{}", note.as_str())))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .p(px(5.0))
                .rounded(px(RADIUS_M))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.open_note(note.clone(), cx);
                }))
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
                );
            for line in lines {
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(format!("{}:", line.line))
                        .child(highlighted_text(&line.snippet, &line.ranges, theme.link)),
                );
            }
            results = results.child(row);
        }
        panel = panel.child(results);
        panel.into_any_element()
    }

    pub(super) fn render_tags(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let tree = &self.sidebar_cache.tags.tree;
        let mut list = div()
            .id("tag-list")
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
        for node in tree {
            list = list.children(self.render_tag_node(node, 0, cx));
        }
        list.into_any_element()
    }

    /// Renders one tag tree node and its children.
    pub(super) fn render_tag_node(
        &self,
        node: &TagNode,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = self.theme;
        let full = node.full.clone();
        let mut rows = vec![
            div()
                .id(SharedString::from(format!("tag-{}", node.full)))
                .flex()
                .flex_row()
                .justify_between()
                .pl(px(f32::mul_add(
                    f32::from(u16::try_from(depth).unwrap_or(0)),
                    12.0,
                    6.0,
                )))
                .pr(px(6.0))
                .py(px(3.0))
                .rounded(px(RADIUS_M))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.tag_filter = Some(full.clone());
                    this.sidebar_tab = SidebarTab::Search;
                    this.pending_focus = Some(FocusTarget::Search);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.primary)
                        .child(format!("#{}", node.name)),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child(node.count.to_string()),
                )
                .into_any_element(),
        ];
        for child in &node.children {
            rows.extend(self.render_tag_node(child, depth.saturating_add(1), cx));
        }
        rows
    }

    pub(super) fn render_bookmarks(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let items = self
            .session
            .vault_settings()
            .map_or_else(Vec::new, |settings| settings.bookmarks.items.clone());
        let rows = bookmark_rows(&items, &self.bookmark_collapsed, "");
        let mut list = div()
            .id("bookmark-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .gap(px(1.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .pb(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child("Bookmarks"),
                    )
                    .child(self.action_button(
                        "bookmark-active",
                        "Bookmark note",
                        cx.listener(|this, _event, _window, cx| {
                            this.bookmark_active_note(cx);
                        }),
                    )),
            );
        if rows.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("Bookmark the active note to keep it here"),
            );
        }
        for row in &rows {
            list = list.child(self.render_bookmark_row(row, cx));
        }
        list.into_any_element()
    }

    /// Renders one bookmark row.
    pub(super) fn render_bookmark_row(
        &self,
        row: &BookmarkRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth = f32::from(u16::try_from(row.depth).unwrap_or(0));
        let item = row.item.clone();
        let at = row.at.clone();
        let key = row.key.clone();
        let group = item.kind() == "group";
        let label = item.display_title();
        let mut line = div()
            .id(SharedString::from(format!("bookmark-{}", row.key)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(f32::mul_add(depth, 12.0, 6.0)))
            .pr(px(4.0))
            .py(px(3.0))
            .rounded(px(RADIUS_M))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover));
        let row_icon = if group {
            if row.collapsed {
                icon(IconName::ChevronRight, 12.0, theme.muted)
            } else {
                icon(IconName::ChevronDown, 12.0, theme.muted)
            }
        } else {
            let kind_icon = match item.kind() {
                "file" => IconName::FileText,
                "folder" => IconName::Folder,
                "search" => IconName::Search,
                "graph" => IconName::Graph,
                _ => IconName::Bookmark,
            };
            icon(kind_icon, 13.0, theme.muted)
        };
        line = line.child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(row_icon),
        );
        if group {
            line = line
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    if this.bookmark_collapsed.contains(&key) {
                        this.bookmark_collapsed.remove(&key);
                    } else {
                        this.bookmark_collapsed.insert(key.clone());
                    }
                    cx.notify();
                }))
                .child(div().flex_1().text_color(theme.foreground).child(label));
        } else {
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-open-{}", row.key)))
                    .flex_1()
                    .text_color(theme.foreground)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_bookmark(&item, cx);
                    }))
                    .child(label),
            );
            line = line.child(
                div()
                    .id(SharedString::from(format!("bookmark-remove-{}", row.key)))
                    .size(px(18.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.remove_bookmark_at(&at, cx);
                    }))
                    .child(icon(IconName::X, 12.0, theme.faint)),
            );
        }
        line.into_any_element()
    }

    /// Adds the active note to `bookmarks.json`.
    pub(super) fn bookmark_active_note(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self
            .session
            .index()
            .and_then(|index| index.note(&note))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.bookmarks.has_file(&path))
        {
            self.status = "This note is already bookmarked".to_owned();
            cx.notify();
            return;
        }
        let bookmark = painit_core::Bookmark::file(&path, None, None, now_millis());
        self.mutate_bookmarks(move |bookmarks| bookmarks.push(bookmark), cx);
    }

    /// Removes the active note's bookmark.
    pub(super) fn remove_active_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .session
            .active_note()
            .and_then(|note| self.session.index().and_then(|index| index.note(note)))
            .map(|index| index.path().as_str().to_owned())
        else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_last_file(&path);
            },
            cx,
        );
    }

    /// Removes the bookmark at an index path.
    pub(super) fn remove_bookmark_at(&mut self, at: &[usize], cx: &mut Context<Self>) {
        let at = at.to_vec();
        self.mutate_bookmarks(
            move |bookmarks| {
                let _removed = bookmarks.remove_at(&at);
            },
            cx,
        );
    }

    /// Applies one bookmark change and writes `bookmarks.json`.
    pub(super) fn mutate_bookmarks(
        &mut self,
        mutate: impl FnOnce(&mut painit_core::Bookmarks),
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        mutate(&mut settings.bookmarks);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = "Saved bookmarks".to_owned(),
            Err(error) => self.status = format!("Could not save bookmarks: {error}"),
        }
        cx.notify();
    }

    /// Opens a bookmark's target.
    pub(super) fn open_bookmark(
        &mut self,
        bookmark: &painit_core::Bookmark,
        cx: &mut Context<Self>,
    ) {
        match bookmark.kind() {
            "file" => {
                let Some(path) = bookmark.path().and_then(|path| NotePath::parse(path).ok()) else {
                    self.status = "Bookmark path is invalid".to_owned();
                    cx.notify();
                    return;
                };
                self.open_note(NoteId::from_path(&path), cx);
            }
            "search" => {
                let query = bookmark.query().unwrap_or_default().to_owned();
                self.search_input
                    .update(cx, |input, cx| input.load_content(query.clone(), cx));
                self.search_query = query;
                self.sidebar_tab = SidebarTab::Search;
                self.left_visible = true;
                self.pending_focus = Some(FocusTarget::Search);
                cx.notify();
            }
            "url" => {
                self.status = format!("Bookmarked URL: {}", bookmark.url().unwrap_or_default());
                cx.notify();
            }
            "folder" => {
                self.status = format!("Bookmarked folder: {}", bookmark.path().unwrap_or_default());
                cx.notify();
            }
            "graph" => {
                self.status = "Graph view is not available yet".to_owned();
                cx.notify();
            }
            _ => {}
        }
    }

    /// Opens the right sidebar on `pane`.
    pub(super) fn show_note_pane(&mut self, pane: NotePane, cx: &mut Context<Self>) {
        self.right_visible = true;
        self.note_pane = pane;
        cx.notify();
    }

    pub(super) fn render_right_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let active_right_drag = self
            .sidebar_resize
            .is_some_and(|drag| drag.edge == SidebarEdge::Right);
        let has_plugins = !self.plugin_panels.is_empty() || !self.plugin_diagnostics.is_empty();
        let pane = if self.note_pane == NotePane::Plugins && !has_plugins {
            NotePane::Outline
        } else {
            self.note_pane
        };
        let (count, body) = match pane {
            NotePane::Outline => self.render_outline(cx),
            NotePane::Backlinks => self.render_backlinks(cx),
            NotePane::Outgoing => self.render_outgoing(cx),
            NotePane::Properties => self.render_properties(),
            NotePane::Plugins => self.render_plugins(cx),
        };
        let content = div()
            .id("right-sidebar")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .px(px(8.0))
            .py(px(8.0))
            .child(body)
            .children(self.watcher_diagnostics.iter().map(|diagnostic| {
                div()
                    .px(px(8.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(diagnostic.clone())
            }));
        let mut tabs = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .h(px(HEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(8.0))
            .border_b_1()
            .border_color(theme.divider);
        for (id, icon_name, target) in [
            ("note-pane-outline", IconName::List, NotePane::Outline),
            (
                "note-pane-backlinks",
                IconName::Backlink,
                NotePane::Backlinks,
            ),
            ("note-pane-outgoing", IconName::Outgoing, NotePane::Outgoing),
            (
                "note-pane-properties",
                IconName::Properties,
                NotePane::Properties,
            ),
            ("note-pane-plugins", IconName::Puzzle, NotePane::Plugins),
        ] {
            if target == NotePane::Plugins && !has_plugins {
                continue;
            }
            let state = if pane == target {
                TabState::Active
            } else {
                TabState::Inactive
            };
            tabs = tabs.child(self.sidebar_tab_button(
                id,
                icon_name,
                state,
                cx.listener(move |this, _event, _window, cx| this.show_note_pane(target, cx)),
            ));
        }
        let title = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(SUBHEADER_HEIGHT))
            .flex_shrink_0()
            .px(px(16.0))
            .border_b_1()
            .border_color(theme.divider)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .child(pane.title())
            .children(count.filter(|count| *count > 0).map(|count| {
                div()
                    .text_color(theme.outline)
                    .child(SharedString::from(count.to_string()))
            }));
        div()
            .relative()
            .flex()
            .flex_col()
            .w(px(self.right_sidebar_width))
            .min_w(px(MIN_SIDEBAR_WIDTH))
            .max_w(px(MAX_SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.panel)
            .border_l_1()
            .border_color(if active_right_drag {
                theme.accent
            } else {
                theme.divider
            })
            .child(tabs)
            .child(title)
            .child(content)
            .child(self.render_sidebar_resize_handle(SidebarEdge::Right, cx))
            .into_any_element()
    }

    /// The centred message of a pane with nothing to list.
    pub(super) fn empty_note_pane(&self, icon_name: IconName, message: &'static str) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .py(px(32.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(icon(icon_name, 22.0, theme.border))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .child(message),
            )
            .into_any_element()
    }

    pub(super) fn render_plugins(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let mut content = div().flex().flex_col().gap(px(10.0));
        for panel in &self.plugin_panels {
            content = content.child(self.render_plugin_panel(panel, cx));
        }
        content = content.children(self.plugin_diagnostics.iter().map(|diagnostic| {
            div()
                .px(px(8.0))
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.danger)
                .child(diagnostic.clone())
        }));
        (Some(self.plugin_panels.len()), content.into_any_element())
    }

    pub(super) fn render_properties(&self) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let rows = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.rows.as_slice());
        if rows.is_empty() {
            let empty = self.empty_note_pane(IconName::Properties, "No properties in this note");
            return (None, empty);
        }
        let mut list = div().flex().flex_col();
        for row in rows {
            let separator = if row.kind == "tags" { " " } else { ", " };
            let value = if matches!(row.kind, "tags" | "list") {
                div().flex().flex_row().flex_wrap().gap(px(4.0)).children(
                    row.value.split(separator).map(|item| {
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(theme.surface_high)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(item.trim_start_matches('#').to_owned())
                    }),
                )
            } else {
                div().text_color(theme.foreground).child(row.value.clone())
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("property-{}", row.key)))
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(8.0))
                    .min_h(px(ROW_HEIGHT))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(FONT_UI_SMALL))
                    .hover(|style| style.bg(theme.hover))
                    .child(div().flex_shrink_0().pt(px(3.0)).child(icon(
                        property_icon(row),
                        14.0,
                        theme.outline,
                    )))
                    .child(
                        div()
                            .w(px(84.0))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(theme.muted)
                            .child(row.key.clone()),
                    )
                    .child(div().flex_1().min_w(px(0.0)).overflow_hidden().child(value)),
            );
        }
        (Some(rows.len()), list.into_any_element())
    }

    pub(super) fn render_outline(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let entries = self
            .pane_document
            .as_ref()
            .map_or(&[][..], |document| document.outline.as_slice());
        let Some(top_level) = entries.iter().map(|entry| entry.level).min() else {
            return (
                None,
                self.empty_note_pane(IconName::List, "No headings in this note"),
            );
        };
        let mut list = div().flex().flex_col();
        for entry in entries {
            let line = entry.line;
            let depth = entry.level.saturating_sub(top_level);
            let active = self.active_heading == Some(line);
            list = list.child(
                div()
                    .id(SharedString::from(format!("outline-{line}")))
                    .relative()
                    .w_full()
                    .min_h(px(ROW_HEIGHT))
                    .flex()
                    .flex_row()
                    .items_center()
                    .pl(px(f32::from(depth).mul_add(TREE_INDENT, 8.0)))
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
                    .children(self.render_indent_guides(usize::from(depth)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(entry.text.clone()),
                    ),
            );
        }
        (Some(entries.len()), list.into_any_element())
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

    /// A group header that folds the rows below it.
    pub(super) fn note_pane_group(
        &self,
        group: NotePaneGroup,
        label: &'static str,
        count: usize,
        rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let collapsed = self.collapsed_groups.contains(&group);
        let header = div()
            .id(label)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .min_h(px(ROW_HEIGHT))
            .px(px(4.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .text_size(px(FONT_UI_SMALLER))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme.muted)
            .on_click(cx.listener(move |this, _event, _window, cx| {
                if !this.collapsed_groups.remove(&group) {
                    this.collapsed_groups.insert(group);
                }
                cx.notify();
            }))
            .child(icon(
                if collapsed {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                },
                12.0,
                theme.outline,
            ))
            .child(div().flex_1().child(label))
            .child(
                div()
                    .pr(px(4.0))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(theme.outline)
                    .child(SharedString::from(count.to_string())),
            );
        let mut section = div().flex().flex_col().pb(px(8.0)).child(header);
        if !collapsed {
            if rows.is_empty() {
                section = section.child(
                    div()
                        .pl(px(20.0))
                        .py(px(4.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.outline)
                        .child("None"),
                );
            }
            section = section.children(rows);
        }
        section.into_any_element()
    }

    pub(super) fn render_backlinks(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        if self.session.active_note().is_none() {
            return (
                None,
                self.empty_note_pane(IconName::Backlink, "No note is open"),
            );
        }
        let backlinks = &self.sidebar_cache.backlinks.backlinks;
        let mentions = &self.sidebar_cache.mentions.incoming;
        let mut linked = Vec::new();
        let mut previous: Option<(&NoteId, u32)> = None;
        for backlink in backlinks {
            let place = (&backlink.source, backlink.line);
            // Several links on one line share one excerpt.
            if previous == Some(place) {
                continue;
            }
            if previous.map(|(source, _)| source) != Some(&backlink.source) {
                let title = self
                    .session
                    .note_title(&backlink.source)
                    .unwrap_or_else(|| backlink.source_path.as_str())
                    .to_owned();
                let id = format!("backlink-{}", backlink.source.as_str());
                linked.push(self.linked_note_row(id, title, backlink.source.clone(), cx));
            }
            previous = Some(place);
            linked.push(self.snippet_row(
                format!("backlink-{}:{}", backlink.source.as_str(), backlink.line),
                &backlink.snippet,
                &[],
                backlink.source.clone(),
                cx,
            ));
        }
        let mut unlinked = Vec::new();
        for group in &mentions.groups {
            let id = format!("mentions-{}", group.note.as_str());
            unlinked.push(self.linked_note_row(id, group.label.clone(), group.note.clone(), cx));
            for mention in &group.matches {
                unlinked.push(self.mention_row(&group.note, mention, cx));
            }
        }
        let content = div()
            .flex()
            .flex_col()
            .child(self.note_pane_group(
                NotePaneGroup::Linked,
                "Linked mentions",
                backlinks.len(),
                linked,
                cx,
            ))
            .child(self.note_pane_group(
                NotePaneGroup::UnlinkedIncoming,
                "Unlinked mentions",
                mentions.count,
                unlinked,
                cx,
            ));
        (Some(backlinks.len()), content.into_any_element())
    }

    pub(super) fn render_outgoing(&self, cx: &mut Context<Self>) -> (Option<usize>, AnyElement) {
        let theme = self.theme;
        let Some(note) = self.session.active_note() else {
            return (
                None,
                self.empty_note_pane(IconName::Outgoing, "No note is open"),
            );
        };
        let links = self
            .session
            .index()
            .and_then(|index| index.outgoing_links(note).ok())
            .unwrap_or_default();
        let mut linked = Vec::new();
        for (link, target) in &links {
            let written = link_written(link);
            let title = target.and_then(|note| self.session.note_title(note));
            let resolved = title.is_some();
            let label = title.map_or_else(|| link.target.clone(), ToOwned::to_owned);
            let (icon_name, color) = if resolved {
                (IconName::FileText, theme.muted)
            } else {
                (IconName::FilePlus, theme.outline)
            };
            linked.push(
                self.note_pane_row(format!("outgoing-{}:{}", link.line, link.column))
                    .text_color(color)
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.open_link(written.clone(), cx);
                    }))
                    .child(icon(icon_name, 14.0, theme.outline))
                    .child(ellipsis_label(label))
                    .into_any_element(),
            );
        }
        let mentions = &self.sidebar_cache.mentions.outgoing;
        let mut unlinked = Vec::new();
        for mention in mentions {
            let Some(target) = &mention.target else {
                continue;
            };
            let title = self
                .session
                .note_title(target)
                .unwrap_or_else(|| target.as_str())
                .to_owned();
            let id = format!("unlinked-{}", mention.offset);
            unlinked.push(self.linked_note_row(id, title, target.clone(), cx));
            unlinked.push(self.mention_row(target, mention, cx));
        }
        let content = div()
            .flex()
            .flex_col()
            .child(self.note_pane_group(NotePaneGroup::Links, "Links", links.len(), linked, cx))
            .child(self.note_pane_group(
                NotePaneGroup::UnlinkedOutgoing,
                "Unlinked mentions",
                unlinked.len() / 2,
                unlinked,
                cx,
            ));
        (Some(links.len()), content.into_any_element())
    }

    /// The shared look of a clickable right sidebar row.
    pub(super) fn note_pane_row(&self, id: String) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(SharedString::from(id))
            .w_full()
            .min_w(px(0.0))
            .min_h(px(ROW_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .pl(px(20.0))
            .pr(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
    }

    /// The title row of a note other rows belong to.
    pub(super) fn linked_note_row(
        &self,
        id: String,
        title: String,
        note: NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_pane_row(id)
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(note.clone(), cx);
            }))
            .child(icon(IconName::FileText, 14.0, self.theme.outline))
            .child(ellipsis_label(title))
            .into_any_element()
    }

    /// The text around a mention, set below its note.
    pub(super) fn snippet_row(
        &self,
        id: String,
        text: &str,
        ranges: &[Range<usize>],
        note: NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(SharedString::from(id))
            .ml(px(40.0))
            .mr(px(8.0))
            .mb(px(4.0))
            .px(px(8.0))
            .py(px(5.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .rounded(px(RADIUS_S))
            .bg(theme.background)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.open_note(note.clone(), cx);
            }))
            .child(highlighted_text(text, ranges, theme.primary))
            .into_any_element()
    }

    /// One unlinked mention row.
    pub(super) fn mention_row(
        &self,
        source: &NoteId,
        mention: &MentionMatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.snippet_row(
            format!("mention-{}:{}", source.as_str(), mention.offset),
            &mention.text,
            &mention.ranges,
            source.clone(),
            cx,
        )
    }

    pub(super) fn render_plugin_panel(
        &self,
        panel: &PanelState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let weak = cx.weak_entity();
        let plugin = panel.plugin.clone();
        let on_event: Rc<dyn Fn(UiEvent, &mut App)> = Rc::new(move |event, app| {
            let plugin = plugin.clone();
            let _ = weak.update(app, move |this: &mut Self, cx| {
                this.handle_plugin_event(plugin.clone(), event.clone(), cx);
            });
        });
        let inputs = self.plugin_inputs.clone();
        let prefix = format!("{}:", panel.plugin.as_str());
        let render_input: Rc<dyn Fn(&str, &str, Option<&str>) -> AnyElement> =
            Rc::new(move |id, value, _placeholder| {
                let key = format!("{prefix}{id}");
                let inner = inputs.get(&key).map_or_else(
                    || {
                        div()
                            .child(SharedString::from(value.to_owned()))
                            .into_any_element()
                    },
                    |entity| entity.clone().into_any_element(),
                );
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .child(inner)
                    .into_any_element()
            });
        let callbacks = DeclarativeCallbacks {
            on_event,
            render_input,
        };
        div()
            .id(SharedString::from(format!(
                "plugin-panel-{}",
                panel.plugin.as_str()
            )))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.muted)
                    .child(panel.panel.title.clone()),
            )
            .child(render_node(&panel.panel.root, &theme, &callbacks))
            .into_any_element()
    }
}
