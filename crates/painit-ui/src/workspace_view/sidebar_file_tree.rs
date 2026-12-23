use super::*;

impl WorkspaceView {
    pub(super) fn render_indent_guides(&self, depth: usize) -> Vec<AnyElement> {
        let guide_color = self.theme.border.opacity(0.65);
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
                kind,
                depth,
            } => self.render_external_row(path, note, title, *kind, *depth, cx),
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
                | Overlay::Dialog(DialogMode::NewNoteIn(active))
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
            .border_1()
            .when(row_active, |row| {
                row.bg(theme.secondary_container)
                    .border_color(theme.outline.opacity(0.75))
            })
            .when(!row_active, |row| {
                row.border_color(theme.panel.opacity(0.0))
                    .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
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
                        submenu: None,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(move |this, drag: &FileDrag, _window, cx| {
                this.move_note_to_directory(&drag.note, &drop_target, cx);
            }))
            .drag_over::<FileDrag>(move |style, _drag, _window, _cx| {
                style
                    .bg(theme.secondary_container)
                    .border_color(theme.accent)
            })
            .when(row_active, |row| {
                row.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(6.0))
                        .bottom(px(6.0))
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
        let middle_target = note.clone();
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
            .border_1()
            .border_color(if menu_active || renaming {
                theme.outline.opacity(0.75)
            } else if selected {
                theme.border.opacity(0.75)
            } else {
                theme.panel.opacity(0.0)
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
                .on_aux_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if !event.is_middle_click() {
                            return;
                        }
                        cx.stop_propagation();
                        this.file_selection = Some(middle_target.clone());
                        window.focus(&this.file_tree_focus, cx);
                        this.open_note_in_new_tab(middle_target.clone(), cx);
                    }),
                )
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
                        submenu: None,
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
                    .top(px(6.0))
                    .bottom(px(6.0))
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
        kind: ExternalKind,
        depth: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon_name = match kind {
            ExternalKind::Canvas => IconName::LayoutGrid,
            ExternalKind::Bases => IconName::Table,
            ExternalKind::Pdf | ExternalKind::Unsupported => IconName::FileText,
        };
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let middle_target = note.clone();
        let menu_target = note.clone();
        let file = PathBuf::from(path);
        let middle_file = file.clone();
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
            .border_1()
            .border_color(if selected {
                theme.border.opacity(0.75)
            } else {
                theme.panel.opacity(0.0)
            })
            .cursor_pointer()
            .when(!selected, |row| {
                row.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .on_click(cx.listener(move |this, _event, window, cx| {
                this.file_selection = Some(target.clone());
                window.focus(&this.file_tree_focus, cx);
                if kind == ExternalKind::Unsupported {
                    this.open_path_in_default_app(&file.to_string_lossy(), cx);
                } else {
                    this.open_external(file.clone(), cx);
                }
            }))
            .on_aux_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if !event.is_middle_click() {
                        return;
                    }
                    cx.stop_propagation();
                    this.file_selection = Some(middle_target.clone());
                    window.focus(&this.file_tree_focus, cx);
                    this.open_external_in_new_tab(middle_file.clone(), cx);
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _window, cx| {
                    cx.stop_propagation();
                    this.file_selection = Some(menu_target.clone());
                    this.overlay = Overlay::FileMenu {
                        note: menu_target.clone(),
                        tab: None,
                        position: event.position,
                        submenu: None,
                    };
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
            )
            .children(self.render_indent_guides(depth));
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
                if self.active_is_graph() {
                    TabState::Active
                } else {
                    TabState::Inactive
                },
                cx.listener(|this, _event, _window, cx| {
                    this.open_graph(cx);
                }),
            ))
            .children(self.session.core_plugin_enabled("git").then(|| {
                self.rail_button(
                    "rail-git",
                    IconName::GitBranch,
                    if matches!(self.overlay, Overlay::Git) {
                        TabState::Active
                    } else {
                        TabState::Inactive
                    },
                    cx.listener(|this, _event, _window, cx| {
                        this.open_git(cx);
                    }),
                )
            }))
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
                        submenu: None,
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
                .track_scroll(&self.file_tree_scroll)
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
