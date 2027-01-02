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
        let total = self.sidebar_cache.file_tree.rows.len();
        match row {
            FileTreeRow::Directory {
                path,
                name,
                depth,
                collapsed,
            } => self.render_directory_row(
                path,
                name,
                *depth,
                OnOff::from(*collapsed),
                index,
                total,
                cx,
            ),
            FileTreeRow::Note {
                path,
                note,
                title,
                depth,
            } => self.render_note_row(path, note, title, *depth, index, total, cx),
            FileTreeRow::External {
                path,
                note,
                title,
                kind,
                depth,
            } => self.render_external_row(path, note, title, *kind, *depth, index, total, cx),
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "row renderers take the row content, nesting, position and context together"
    )]
    pub(super) fn render_directory_row(
        &self,
        path: &str,
        name: &str,
        depth: usize,
        collapsed_state: OnOff,
        index: usize,
        total: usize,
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
        let selected = self
            .file_selection
            .as_ref()
            .is_some_and(|selection| selection.as_str() == path);
        let row_active = menu_active || renaming || selected;
        div()
            .id(SharedString::from(format!("file-dir-{path}")))
            .role(Role::TreeItem)
            .aria_label(name.to_owned())
            .aria_level(depth.saturating_add(1))
            .aria_expanded(!collapsed_state.is_on())
            .aria_selected(selected)
            .aria_position_in_set(index.saturating_add(1))
            .aria_size_of_set(total)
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

    #[allow(
        clippy::too_many_arguments,
        reason = "row renderers take the row content, nesting, position and context together"
    )]
    pub(super) fn render_note_row(
        &self,
        path: &NotePath,
        note: &NoteId,
        title: &str,
        depth: usize,
        index: usize,
        total: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let depth_f32 = f32::from(u16::try_from(depth).unwrap_or(u16::MAX));
        let target = note.clone();
        let menu_target = note.clone();
        let drag_target = note.clone();
        let middle_target = note.clone();
        let hover_note = note.clone();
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
            .role(Role::TreeItem)
            .aria_label(title.to_owned())
            .aria_level(depth.saturating_add(1))
            .aria_selected(selected)
            .aria_position_in_set(index.saturating_add(1))
            .aria_size_of_set(total)
            .when(
                selected,
                gpui::StatefulInteractiveElement::aria_active_descendant,
            )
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
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    this.hover_note(hover_note.clone(), None, true, window.mouse_position(), cx);
                } else {
                    this.page_preview_leave(cx);
                }
            }))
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

    #[allow(
        clippy::too_many_arguments,
        reason = "row renderers take the row content, nesting, position and context together"
    )]
    pub(super) fn render_external_row(
        &self,
        path: &str,
        note: &NoteId,
        title: &str,
        kind: ExternalKind,
        depth: usize,
        index: usize,
        total: usize,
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
            .role(Role::TreeItem)
            .aria_label(title.to_owned())
            .aria_level(depth.saturating_add(1))
            .aria_selected(selected)
            .aria_position_in_set(index.saturating_add(1))
            .aria_size_of_set(total)
            .when(
                selected,
                gpui::StatefulInteractiveElement::aria_active_descendant,
            )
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
        expanded: bool,
        focusable: bool,
        theme: &Theme,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let hover = theme.hover;
        let label = crate::a11y::sidebar_toggle_label(id);
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(expanded)
            .when(focusable, |button| {
                button
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(*theme))
            })
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.0))
            .flex_shrink_0()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(on_click)
            .child(icon(icon_name, 15.0, color))
            .into_any_element()
    }

    pub(super) fn render_activity_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let ribbon = self
            .session
            .vault_settings()
            .and_then(|settings| settings.workspace.as_ref())
            .map(painit_core::settings::WorkspaceConfig::ribbon_hidden_items)
            .unwrap_or_default();
        let hidden = |ids: &[&str]| ids.iter().any(|id| ribbon.contains(*id));
        let tab_state = |tab: SidebarTab| {
            if self.left_visible && self.sidebar_tab == tab {
                TabState::Active
            } else {
                TabState::Inactive
            }
        };
        div()
            .id("activity-rail")
            .role(Role::Toolbar)
            .aria_label("Activity rail")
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
                        self.left_visible,
                        self.background_controls_focusable(),
                        &theme,
                        cx.listener(|this, _event, window, cx| {
                            this.left_visible = !this.left_visible;
                            this.redirect_sidebar_focus(window, cx);
                            cx.notify();
                        }),
                    )),
            )
            .children(
                (!hidden(&["switcher:open", "quick-switcher:open"])).then(|| {
                    self.rail_button(
                        "rail-quick-switch",
                        IconName::QuickSwitch,
                        if matches!(self.overlay, Overlay::Palette(PaletteMode::Notes)) {
                            TabState::Active
                        } else {
                            TabState::Inactive
                        },
                        cx.listener(Self::quick_switch_clicked),
                    )
                }),
            )
            .children((!hidden(&["command-palette:open"])).then(|| {
                self.rail_button(
                    "rail-palette",
                    IconName::Terminal,
                    if matches!(self.overlay, Overlay::Palette(PaletteMode::Commands)) {
                        TabState::Active
                    } else {
                        TabState::Inactive
                    },
                    cx.listener(Self::palette_clicked),
                )
            }))
            .children((!hidden(&["global-search:open"])).then(|| {
                self.rail_button(
                    "rail-search",
                    IconName::Search,
                    tab_state(SidebarTab::Search),
                    cx.listener(|this, event, window, cx| {
                        this.rail_sidebar_clicked(SidebarTab::Search, event, window, cx);
                    }),
                )
            }))
            .children((!hidden(&["graph:open"])).then(|| {
                self.rail_button(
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
                )
            }))
            .children(
                (self.session.core_plugin_enabled("git") && !hidden(&["git:open"])).then(|| {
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
                }),
            )
            .children((!hidden(&["tag-pane:open"])).then(|| {
                self.rail_button(
                    "rail-tags",
                    IconName::Hash,
                    tab_state(SidebarTab::Tags),
                    cx.listener(|this, event, window, cx| {
                        this.rail_sidebar_clicked(SidebarTab::Tags, event, window, cx);
                    }),
                )
            }))
            .children((!hidden(&["bookmarks:open"])).then(|| {
                self.rail_button(
                    "rail-bookmarks",
                    IconName::Bookmark,
                    tab_state(SidebarTab::Bookmarks),
                    cx.listener(|this, event, window, cx| {
                        this.rail_sidebar_clicked(SidebarTab::Bookmarks, event, window, cx);
                    }),
                )
            }))
            .children(
                (self.session.core_plugin_enabled("daily-notes")
                    && !hidden(&["daily-notes:open-calendar"]))
                .then(|| {
                    self.rail_button(
                        "rail-calendar",
                        IconName::Calendar,
                        tab_state(SidebarTab::Calendar),
                        cx.listener(|this, event, window, cx| {
                            this.rail_sidebar_clicked(SidebarTab::Calendar, event, window, cx);
                        }),
                    )
                }),
            )
            .child(div().flex_1())
            .children((!hidden(&["app:open-help"])).then(|| {
                self.rail_button(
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
                )
            }))
            .children((!hidden(&["app:open-settings"])).then(|| {
                self.rail_button(
                    "rail-settings",
                    IconName::Settings,
                    if matches!(self.overlay, Overlay::Settings) {
                        TabState::Active
                    } else {
                        TabState::Inactive
                    },
                    cx.listener(Self::settings_clicked),
                )
            }))
            .into_any_element()
    }
    pub(super) fn render_file_tree(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let rows = &self.sidebar_cache.file_tree.rows;
        let mut tree = div()
            .id("file-tree")
            .role(Role::Tree)
            .aria_label("Files")
            .when(self.background_controls_focusable(), |tree| {
                tree.track_focus(&self.file_tree_focus)
            })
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
}
