use super::*;

impl WorkspaceView {
    pub(super) fn render_overlay(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let overlay = self.overlay.clone();
        let dismiss_on_backdrop = matches!(overlay, Overlay::Settings);
        if matches!(overlay, Overlay::Slides) {
            return self.slides_view.clone().map_or_else(
                || div().into_any_element(),
                |view| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .child(view)
                        .into_any_element()
                },
            );
        }
        if let Overlay::FileMenu {
            note,
            tab,
            position,
        } = &overlay
        {
            let extra_rows = u16::try_from(self.workspace_windows.len())
                .unwrap_or(u16::MAX)
                .saturating_add(2);
            let menu_height = if tab.is_some() {
                f32::from(extra_rows).mul_add(27.0, 262.0)
            } else {
                247.0
            };
            let (menu_x, menu_y) = clamp_context_menu_position(
                *position,
                window.viewport_size(),
                CONTEXT_MENU_WIDTH,
                menu_height,
            );
            return Self::render_context_menu_layer(
                menu_x,
                menu_y,
                self.render_file_menu(note, *tab, cx),
                cx,
            );
        }
        if let Overlay::SidebarMenu { folder, position } = &overlay {
            let menu_height = if folder.is_some() { 160.0 } else { 130.0 };
            let (menu_x, menu_y) = clamp_context_menu_position(
                *position,
                window.viewport_size(),
                CONTEXT_MENU_WIDTH,
                menu_height,
            );
            return Self::render_context_menu_layer(
                menu_x,
                menu_y,
                self.render_sidebar_menu(folder.as_deref(), cx),
                cx,
            );
        }
        if let Overlay::EditorMenu {
            position,
            link_target,
            submenu,
        } = &overlay
        {
            return self.render_editor_context_menu(
                *position,
                link_target.as_deref(),
                *submenu,
                window,
                cx,
            );
        }
        if let Overlay::PreviewMenu { position } = &overlay {
            let (menu_x, menu_y) = clamp_context_menu_position(
                *position,
                window.viewport_size(),
                editor_menu::PREVIEW_MENU_WIDTH,
                editor_menu::preview_menu_height(),
            );
            return Self::render_context_menu_layer(
                menu_x,
                menu_y,
                self.render_preview_menu(cx),
                cx,
            );
        }
        let content = match overlay {
            Overlay::None => return div().into_any_element(),
            Overlay::Welcome if self.session.vault().is_none() => return div().into_any_element(),
            Overlay::Welcome => self.render_welcome(cx),
            Overlay::Palette(mode) => self.render_palette(mode, cx),
            Overlay::Settings => self.render_settings(cx),
            Overlay::Conflict => self.render_conflict(cx),
            Overlay::ConfirmUnsaved(action) => self.render_confirm_unsaved(&action, cx),
            Overlay::Dialog(mode) => self.render_dialog(&mode, cx),
            Overlay::CreateLink(target) => self.render_create_link(&target, cx),
            Overlay::Slides
            | Overlay::FileMenu { .. }
            | Overlay::SidebarMenu { .. }
            | Overlay::EditorMenu { .. }
            | Overlay::PreviewMenu { .. } => div().into_any_element(),
            Overlay::ConfirmDelete(note) => self.render_confirm_delete(&note, cx),
            Overlay::ConfirmDeleteFolder(folder) => self.render_confirm_delete_folder(&folder, cx),
            Overlay::Recovery => self.render_recovery(cx),
            Overlay::Git => self.render_git(cx),
            Overlay::Help => self.render_help(cx),
            Overlay::Diagnostics => self.render_diagnostics(cx),
            Overlay::EncryptedFiles => self.render_encrypted_files(cx),
            Overlay::Composer(prompt) => self.render_composer_prompt(&prompt, cx),
            Overlay::CopySearchResults => self.render_copy_results(cx),
        };
        let mut layer = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(70.0))
            .bg(rgba(0x180B_08B8));
        if dismiss_on_backdrop {
            layer = layer
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _event: &gpui::MouseDownEvent, _window, cx| {
                        cx.stop_propagation();
                        this.close_settings_clicked_for_backdrop(cx);
                    }),
                )
                .child(
                    div()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|_this, _event: &gpui::MouseDownEvent, _window, cx| {
                                cx.stop_propagation();
                            }),
                        )
                        .child(content),
                );
        } else {
            layer = layer.child(content);
        }
        layer.into_any_element()
    }

    pub(super) fn render_context_menu_layer(
        menu_x: f32,
        menu_y: f32,
        menu: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("context-menu-dismiss")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(menu_x))
                    .top(px(menu_y))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                    )
                    .child(menu),
            )
            .into_any_element()
    }

    pub(super) fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let current = self
            .session
            .vault()
            .map_or_else(String::new, |vault| vault.name().to_owned());
        self.style_modal_card(div().id("welcome-card"), 560.0)
            .gap(px(12.0))
            .p(px(24.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(div().size(px(10.0)).rounded_full().bg(theme.accent))
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("painit"),
                    ),
            )
            .child(div().text_size(px(FONT_UI_SMALL)).text_color(theme.muted).child(
                "Local-first Markdown notes. Open an existing vault folder or create a new one.",
            ))
            .child(div().h(px(2.0)))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(if current.is_empty() {
                        "Vault directory".to_owned()
                    } else {
                        format!("Current vault: {current}")
                    }),
            )
            .child(self.recessed_input_well(self.welcome_input.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "welcome-open",
                        "Open or Create Vault",
                        ButtonTone::Primary,
                        cx.listener(Self::open_vault_clicked),
                    ))
                    .child(self.styled_button(
                        "welcome-browse",
                        "Browse…",
                        ButtonTone::Secondary,
                        cx.listener(Self::browse_vault_clicked),
                    ))
                    .child(self.styled_button(
                        "welcome-settings",
                        "Plugins",
                        ButtonTone::Secondary,
                        cx.listener(Self::settings_clicked),
                    )),
            )
            .child(self.render_recent_vaults(cx))
            .into_any_element()
    }

    pub(super) fn render_recent_vaults(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let recent: Vec<_> = self.recent_vaults.clone();
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(4.0));
        if recent.is_empty() {
            return pane.into_any_element();
        }
        pane = pane.child(
            div()
                .pt(px(4.0))
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.outline)
                .child("Recent vaults"),
        );
        let mut list = div()
            .id("welcome-recent")
            .w_full()
            .min_w(px(0.0))
            .max_h(px(210.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (index, path) in recent.into_iter().enumerate() {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let target = path.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("welcome-recent-{index}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_high)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.begin_open_vault(target.clone(), cx);
                    }))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(name),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(path.display().to_string()),
                    ),
            );
        }
        pane.child(list).into_any_element()
    }

    pub(super) fn render_palette(&self, mode: PaletteMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let entries = &self.palette_cache.entries;
        let selected = self.palette_selection.min(entries.len().saturating_sub(1));
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .gap(px(2.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .p(px(10.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No matches"),
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            let active = index == selected;
            let action_index = index;
            let mut row = div()
                .id(SharedString::from(format!("palette-entry-{index}")))
                .relative()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_M))
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.execute_palette_index(action_index, cx);
                }))
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.foreground)
                        .child(highlighted_text(&entry.title, &entry.ranges, theme.primary)),
                )
                .child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(if active {
                            theme.foreground
                        } else {
                            theme.outline
                        })
                        .child(entry.detail.clone()),
                );
            if active {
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
            list = list.child(row);
        }
        self.style_modal_card(div().id("palette-card"), 640.0)
            .gap(px(8.0))
            .p(px(12.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(match mode {
                        PaletteMode::Commands => "Command Palette",
                        PaletteMode::Notes => "Quick Note Switcher",
                    }),
            )
            .child(self.recessed_input_well(self.palette_input.clone()))
            .child(list)
            .into_any_element()
    }

    pub(super) fn render_conflict(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(conflict) = self.conflict.clone() else {
            return div().into_any_element();
        };
        let (title, description, reload_label, keep_label) = match conflict.kind {
            ConflictKind::Modified => (
                "External modification detected",
                format!(
                    "{} changed on disk while local edits were unsaved. Choose how to preserve both versions.",
                    conflict.path.as_str()
                ),
                "Reload disk version (Ctrl+1)",
                "Keep local and overwrite (Ctrl+2)",
            ),
            ConflictKind::Deleted => (
                "External deletion detected",
                format!(
                    "{} was deleted on disk while local edits were unsaved. Choose how to preserve the local draft.",
                    conflict.path.as_str()
                ),
                "Discard local draft (Ctrl+1)",
                "Recreate local version (Ctrl+2)",
            ),
        };
        self.style_modal_card(div().id("conflict-card"), 560.0)
            .track_focus(&self.conflict_focus)
            .key_context("Conflict")
            .gap(px(10.0))
            .p(px(20.0))
            .border_color(theme.danger)
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.danger)
                    .child(title),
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
                    .flex_wrap()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "conflict-reload",
                        reload_label,
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::ReloadDisk, cx);
                        }),
                    ))
                    .child(self.styled_button(
                        "conflict-keep",
                        keep_label,
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::KeepLocal, cx);
                        }),
                    ))
                    .child(self.styled_button(
                        "conflict-copy",
                        "Save conflict copy (Ctrl+3)",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.resolve_conflict(ConflictResolution::SaveCopy, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn context_menu_card(
        &self,
        id: impl Into<ElementId>,
        header: impl Into<SharedString>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(id)
            .flex()
            .flex_col()
            .w(px(CONTEXT_MENU_WIDTH))
            .p(px(4.0))
            .gap(px(2.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .min_w(px(0.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.0))
                    .text_color(theme.outline)
                    .child(header.into()),
            )
    }

    pub(super) fn context_menu_divider(&self) -> AnyElement {
        div()
            .h(px(1.0))
            .my(px(2.0))
            .bg(self.theme.divider)
            .into_any_element()
    }

    pub(super) fn context_menu_item(
        &self,
        id: impl Into<ElementId>,
        glyph: IconName,
        label: impl Into<SharedString>,
        tone: MenuItemTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let (text_color, icon_color, hover_bg) = match tone {
            MenuItemTone::Normal => (theme.foreground, theme.muted, theme.hover),
            MenuItemTone::Danger => (theme.danger, theme.danger, theme.danger.opacity(0.14)),
        };
        div()
            .id(id)
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(handler)
            .child(icon(glyph, 14.0, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.into()),
            )
            .into_any_element()
    }

    pub(super) fn render_file_menu(
        &self,
        note: &NoteId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if is_graph_view_note(note) {
            return self.render_graph_file_menu(note, tab, cx);
        }
        let path = self
            .session
            .note_path(note)
            .map_or_else(String::new, |path| path.as_str().to_owned());
        let parent = self
            .session
            .note_path(note)
            .and_then(|note_path| note_path.parent())
            .filter(|dir| !dir.is_empty())
            .map(ToOwned::to_owned);
        let target = note.clone();
        let new_tab_target = note.clone();
        let rename = note.clone();
        let move_note = note.clone();
        let duplicate = note.clone();
        let delete = note.clone();
        let mut card = self.context_menu_card("file-menu-card", path);
        if let Some(tab) = tab {
            let label = if self.pinned_tabs.contains(&tab) {
                "Unpin tab"
            } else {
                "Pin tab"
            };
            card = card
                .child(self.context_menu_item(
                    "file-menu-pin",
                    IconName::Pin,
                    label,
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.toggle_tab_pin(tab, cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "file-menu-move-new-window",
                    IconName::ExternalLink,
                    "Move to new window",
                    MenuItemTone::Normal,
                    {
                        let note = note.clone();
                        cx.listener(move |this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.move_main_tab_to_new_window(tab, &note, cx);
                        })
                    },
                ));
            let targets: Vec<u64> = self
                .workspace_windows
                .iter()
                .map(|window| window.key)
                .collect();
            for key in targets {
                let label = format!("Move to window {}", key + 1);
                let note = note.clone();
                card = card.child(self.context_menu_item(
                    gpui::SharedString::from(format!("file-menu-move-window-{key}")),
                    IconName::PanelRight,
                    label,
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.move_main_tab_to_window(tab, &note, key, cx);
                    }),
                ));
            }
            card = card.child(self.context_menu_divider());
        }
        card = card
            .child(self.context_menu_item(
                "file-menu-new-note",
                IconName::FilePlus,
                "New note",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    let mode = match &parent {
                        Some(dir) => DialogMode::NewNoteIn(dir.clone()),
                        None => DialogMode::NewNote,
                    };
                    this.open_dialog(mode, cx);
                }),
            ))
            .child(self.context_menu_item(
                "file-menu-open",
                IconName::FileText,
                "Open",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.open_note(target.clone(), cx);
                }),
            ));
        if tab.is_none() {
            card = card.child(self.context_menu_item(
                "file-menu-open-new-tab",
                IconName::Plus,
                "Open in new tab",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.open_note_in_new_tab(new_tab_target.clone(), cx);
                }),
            ));
        }
        card.child(self.context_menu_item(
            "file-menu-rename",
            IconName::Pencil,
            "Rename",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.start_inline_rename_note(rename.clone(), InlineRenameLocation::FileTree, cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-move",
            IconName::Folder,
            "Move to...",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_dialog(DialogMode::Move(move_note.clone()), cx);
            }),
        ))
        .child(self.context_menu_item(
            "file-menu-duplicate",
            IconName::Plus,
            "Duplicate",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_dialog(DialogMode::Duplicate(duplicate.clone()), cx);
            }),
        ))
        .child(self.context_menu_divider())
        .child(self.context_menu_item(
            "file-menu-delete",
            IconName::X,
            "Delete",
            MenuItemTone::Danger,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::ConfirmDelete(delete.clone());
                this.pending_focus = Some(FocusTarget::Workspace);
                cx.notify();
            }),
        ))
        .into_any_element()
    }

    fn render_graph_file_menu(
        &self,
        note: &NoteId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut card = self.context_menu_card("file-menu-card", "Graph view");
        if let Some(tab) = tab {
            let label = if self.pinned_tabs.contains(&tab) {
                "Unpin tab"
            } else {
                "Pin tab"
            };
            let close_note = note.clone();
            card = card
                .child(self.context_menu_item(
                    "file-menu-pin",
                    IconName::Pin,
                    label,
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.toggle_tab_pin(tab, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "file-menu-close",
                    IconName::X,
                    "Close tab",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.close_tab(tab, &close_note, cx);
                    }),
                ));
        }
        card.into_any_element()
    }

    pub(super) fn render_sidebar_menu(
        &self,
        folder: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = folder.unwrap_or("Vault").to_owned();
        let mut card = self.context_menu_card("sidebar-menu-card", header);
        if let Some(dir) = folder {
            let note_dir = dir.to_owned();
            let folder_dir = dir.to_owned();
            let rename_dir = dir.to_owned();
            let delete_dir = dir.to_owned();
            card = card
                .child(self.context_menu_item(
                    "sidebar-menu-new-note",
                    IconName::FilePlus,
                    "New note",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewNoteIn(note_dir.clone()), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-folder",
                    IconName::FolderPlus,
                    "New folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewFolderIn(folder_dir.clone()), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-rename-folder",
                    IconName::Pencil,
                    "Rename folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.start_inline_rename_folder(rename_dir.clone(), cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "sidebar-menu-delete-folder",
                    IconName::X,
                    "Delete folder",
                    MenuItemTone::Danger,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::ConfirmDeleteFolder(delete_dir.clone());
                        this.pending_focus = Some(FocusTarget::Workspace);
                        cx.notify();
                    }),
                ));
        } else {
            let (toggle_label, toggle_icon) = if self.any_folder_expanded() {
                ("Collapse all folders", IconName::ChevronsDownUp)
            } else {
                ("Expand all folders", IconName::ChevronsUpDown)
            };
            card = card
                .child(self.context_menu_item(
                    "sidebar-menu-new-note",
                    IconName::FilePlus,
                    "New note",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewNote, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-folder",
                    IconName::FolderPlus,
                    "New folder",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.open_dialog(DialogMode::NewFolder, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-toggle-all",
                    toggle_icon,
                    toggle_label,
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(this.note_focus_target());
                        this.toggle_all_folders(cx);
                    }),
                ));
        }
        card.into_any_element()
    }

    pub(super) fn render_recovery(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let note = self
            .recovery_note
            .as_ref()
            .map_or_else(String::new, |note| note.as_str().to_owned());
        let mut list = div()
            .id("recovery-list")
            .flex()
            .flex_col()
            .w(px(260.0))
            .gap(px(2.0))
            .pr(px(8.0))
            .border_r_1()
            .border_color(theme.divider)
            .overflow_y_scroll();
        if self.recovery_entries.is_empty() {
            list = list.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("No snapshots yet. Save a note to start its history."),
            );
        }
        for (index, entry) in self.recovery_entries.iter().enumerate() {
            let active = index == self.recovery_selection;
            let row = div()
                .id(SharedString::from(format!("recovery-{}", entry.id)))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(RADIUS_S))
                .bg(if active {
                    theme.secondary_container
                } else {
                    theme.surface_high
                })
                .text_size(px(FONT_UI_SMALLER))
                .text_color(if active {
                    theme.foreground
                } else {
                    theme.muted
                })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.select_recovery(index, cx);
                }))
                .child(recovery_time(entry.created_ms));
            list = list.child(row);
        }
        let preview = div()
            .id("recovery-preview")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .ml(px(10.0))
            .p(px(12.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .overflow_y_scroll()
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground)
            .child(self.recovery_preview.clone());
        self.style_modal_card(div().id("recovery-card"), 860.0)
            .gap(px(10.0))
            .h(px(560.0))
            .p(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child(format!("File recovery · {note}")),
                    )
                    .child(self.styled_button(
                        "recovery-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(list)
                    .child(preview),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "recovery-delete",
                        "Delete snapshot",
                        ButtonTone::Danger,
                        cx.listener(|this, _event, _window, cx| this.delete_recovery(cx)),
                    ))
                    .child(self.styled_button(
                        "recovery-restore",
                        "Restore",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.restore_recovery(cx)),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_delete(
        &self,
        note: &NoteId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let path = self
            .session
            .note_path(note)
            .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
        let target = note.clone();
        self.style_modal_card(div().id("confirm-delete-card"), 460.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Delete note?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(format!("{path} will be removed from the vault.")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "confirm-delete-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-yes",
                        "Delete",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_note(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_delete_folder(
        &self,
        folder: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let prefix = format!("{folder}/");
        let count = self.session.index().map_or(0, |index| {
            index
                .notes()
                .filter(|indexed| indexed.path().as_str().starts_with(&prefix))
                .count()
        });
        let message = if count > 0 {
            let noun = if count == 1 { "note" } else { "notes" };
            format!("Delete folder '{folder}' and {count} {noun} inside it? This cannot be undone.")
        } else {
            format!("Delete folder '{folder}'? This cannot be undone.")
        };
        let target = folder.to_owned();
        self.style_modal_card(div().id("confirm-delete-folder-card"), 460.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Delete folder?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(message),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "cancel-delete-folder",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-delete-folder",
                        "Delete folder",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.delete_folder(&target, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_unsaved(
        &self,
        action: &UnsavedAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let description = match action {
            UnsavedAction::CloseTab { note, .. } => format!(
                "{} has unsaved changes. Save before closing this tab?",
                self.session
                    .note_title(note)
                    .unwrap_or_else(|| note.as_str())
            ),
            UnsavedAction::CloseWindow => {
                "The window has unsaved notes. Save them before closing?".to_owned()
            }
            UnsavedAction::OpenVault(_) => {
                "The vault has unsaved notes. Save them before switching vaults?".to_owned()
            }
        };
        self.style_modal_card(div().id("confirm-unsaved-card"), 520.0)
            .gap(px(10.0))
            .p(px(20.0))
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
                    .child(self.styled_button(
                        "unsaved-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::confirm_unsaved_cancel),
                    ))
                    .child(self.styled_button(
                        "unsaved-discard",
                        "Discard",
                        ButtonTone::Danger,
                        cx.listener(Self::confirm_unsaved_discard),
                    ))
                    .child(self.styled_button(
                        "unsaved-save",
                        "Save",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_unsaved_save),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_dialog(&self, mode: &DialogMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let (title, prompt) = match mode {
            DialogMode::NewNote | DialogMode::NewNoteIn(_) => (
                "New note",
                "Path relative to the vault (for example notes/idea.md)",
            ),
            DialogMode::NewFolder | DialogMode::NewFolderIn(_) => {
                ("New folder", "Folder path relative to the vault")
            }
            DialogMode::Move(_) => ("Move note", "New vault-relative path for the note"),
            DialogMode::Duplicate(_) => ("Duplicate note", "Vault-relative path for the copy"),
            DialogMode::EncryptFolder => (
                "Encrypt folder",
                "Folder path relative to the vault; leave empty for the whole vault",
            ),
            DialogMode::SettingText(field) => (field.label(), "Leave empty to use the default"),
        };
        self.style_modal_card(div().id("dialog-card"), 480.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(prompt),
            )
            .child(self.recessed_input_well(self.dialog_input.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "dialog-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "dialog-confirm",
                        match mode {
                            DialogMode::NewNote | DialogMode::NewNoteIn(_) => "Create",
                            DialogMode::NewFolder | DialogMode::NewFolderIn(_) => "Create folder",
                            DialogMode::Move(_) => "Move",
                            DialogMode::Duplicate(_) => "Duplicate",
                            DialogMode::EncryptFolder => "Encrypt",
                            DialogMode::SettingText(_) => "Save",
                        },
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_dialog_clicked),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_create_link(&self, target: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        self.style_modal_card(div().id("create-link-card"), 480.0)
            .gap(px(10.0))
            .p(px(20.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(theme.foreground)
                    .child("Create missing note?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("No note matches [[{target}]]. Create it now?")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(self.styled_button(
                        "create-link-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(Self::cancel_dialog_clicked),
                    ))
                    .child(self.styled_button(
                        "create-link-confirm",
                        "Create note",
                        ButtonTone::Primary,
                        cx.listener(Self::confirm_create_link_clicked),
                    )),
            )
            .into_any_element()
    }
}
