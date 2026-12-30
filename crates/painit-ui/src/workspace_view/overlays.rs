use super::overlay_menus::{
    CONTEXT_SUBMENU_WIDTH, MenuSection, context_menu_height, context_menu_trigger_offset,
    external_file_menu_copy_path_offset, external_file_menu_row_counts, file_menu_copy_path_offset,
    file_menu_row_counts, menu_submenu_height,
};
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
            submenu,
        } = &overlay
        {
            let viewport = window.viewport_size();
            let external = self.session.note_path(note).is_none()
                && external_kind(std::path::Path::new(note.as_str())).is_some();
            let has_parent = if external {
                std::path::Path::new(note.as_str())
                    .parent()
                    .is_some_and(|parent| !parent.as_os_str().is_empty())
            } else {
                self.session
                    .note_path(note)
                    .and_then(|path| path.parent())
                    .is_some_and(|parent| !parent.is_empty())
            };
            let tab_section = if tab.is_some() {
                MenuSection::Present
            } else {
                MenuSection::Absent
            };
            let parent_section = if has_parent {
                MenuSection::Present
            } else {
                MenuSection::Absent
            };
            let (rows, dividers) = if external {
                external_file_menu_row_counts(
                    tab_section,
                    self.workspace_windows.len(),
                    parent_section,
                )
            } else {
                file_menu_row_counts(tab_section, self.workspace_windows.len(), parent_section)
            };
            let menu_height = context_menu_height(rows, dividers);
            let (menu_x, menu_y) =
                clamp_context_menu_position(*position, viewport, CONTEXT_MENU_WIDTH, menu_height);
            let card = self.render_file_menu(note, *tab, cx);
            let mut layer = div().relative().child(card);
            if let Some(open) = *submenu {
                let path = self
                    .session
                    .note_path(note)
                    .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned());
                let (rows_before, dividers_before) = match open {
                    MenuSubmenu::CopyPath if external => external_file_menu_copy_path_offset(
                        tab_section,
                        self.workspace_windows.len(),
                    ),
                    MenuSubmenu::CopyPath => {
                        file_menu_copy_path_offset(tab_section, self.workspace_windows.len())
                    }
                    MenuSubmenu::SortOrder => (0, 0),
                };
                let flyout = match open {
                    MenuSubmenu::CopyPath => self.render_copy_path_submenu(&path, cx),
                    MenuSubmenu::SortOrder => self.render_sort_submenu(cx),
                };
                let offset = context_menu_trigger_offset(rows_before, dividers_before);
                let (sub_x, sub_y) = editor_menu::clamp_submenu_position(
                    menu_x,
                    menu_y,
                    CONTEXT_MENU_WIDTH,
                    offset,
                    CONTEXT_SUBMENU_WIDTH,
                    menu_submenu_height(open),
                    viewport,
                );
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(sub_x - menu_x))
                        .top(px(sub_y - menu_y))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .child(flyout),
                );
            }
            return Self::render_context_menu_layer(menu_x, menu_y, layer.into_any_element(), cx);
        }
        if let Overlay::SidebarMenu {
            folder,
            position,
            submenu,
        } = &overlay
        {
            let viewport = window.viewport_size();
            let (rows, dividers) = if folder.is_some() { (9, 2) } else { (8, 2) };
            let menu_height = context_menu_height(rows, dividers);
            let (menu_x, menu_y) =
                clamp_context_menu_position(*position, viewport, CONTEXT_MENU_WIDTH, menu_height);
            let card = self.render_sidebar_menu(folder.as_deref(), cx);
            let mut layer = div().relative().child(card);
            if let Some(open) = *submenu {
                let (rows_before, dividers_before) = match open {
                    MenuSubmenu::CopyPath => (6, 1),
                    MenuSubmenu::SortOrder => (6, 2),
                };
                let flyout_path = folder.clone().unwrap_or_default();
                let flyout = match open {
                    MenuSubmenu::CopyPath => self.render_copy_path_submenu(&flyout_path, cx),
                    MenuSubmenu::SortOrder => self.render_sort_submenu(cx),
                };
                let offset = context_menu_trigger_offset(rows_before, dividers_before);
                let (sub_x, sub_y) = editor_menu::clamp_submenu_position(
                    menu_x,
                    menu_y,
                    CONTEXT_MENU_WIDTH,
                    offset,
                    CONTEXT_SUBMENU_WIDTH,
                    menu_submenu_height(open),
                    viewport,
                );
                layer = layer.child(
                    div()
                        .absolute()
                        .left(px(sub_x - menu_x))
                        .top(px(sub_y - menu_y))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .on_mouse_down(
                            gpui::MouseButton::Right,
                            cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
                        )
                        .child(flyout),
                );
            }
            return Self::render_context_menu_layer(menu_x, menu_y, layer.into_any_element(), cx);
        }
        if let Overlay::EditorMenu {
            position,
            link_target,
            submenu,
            misspelling,
            suggestions,
        } = &overlay
        {
            return self.render_editor_context_menu(
                *position,
                link_target.as_deref(),
                *submenu,
                (misspelling.as_ref(), suggestions),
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
            Overlay::ConfirmReplaceAll(request) => self.render_confirm_replace_all(request, cx),
            Overlay::Refactor(prompt) => self.render_refactor_prompt(&prompt, cx),
            Overlay::ConfirmLinkEdit(edit) => self.render_confirm_link_edit(edit, cx),
            Overlay::Recovery => self.render_recovery(cx),
            Overlay::ConfirmClearHistory => self.render_confirm_clear_history(cx),
            Overlay::ConfirmDiscardRecording(route) => {
                self.render_confirm_discard_recording(route, cx)
            }
            Overlay::Git => self.render_git(cx),
            Overlay::Workspaces => self.render_workspaces(cx),
            Overlay::ThemeBrowser => self.render_theme_browser(cx),
            Overlay::Help => self.render_help(cx),
            Overlay::DebugInfo => self.render_debug_info(cx),
            Overlay::TabSwitcher => self.render_tab_switcher(cx),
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
            .bg(self.theme.surface_lowest.opacity(0.76));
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
        self.dialog_card("conflict-card", "Resolve external edit", 560.0)
            .track_focus(&self.conflict_focus)
            .key_context("Conflict")
            .gap(px(12.0))
            .p(px(22.0))
            .border_color(theme.danger.opacity(0.65))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::AlertTriangle, 18.0, theme.danger))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.danger)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
            let mut row = div()
                .id(SharedString::from(format!("recovery-{}", entry.id)))
                .relative()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(RADIUS_S))
                .border_1()
                .border_color(if active {
                    theme.border_focus.opacity(0.45)
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    theme.secondary_container
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(FONT_UI_SMALLER))
                .font_weight(if active {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if active { theme.primary } else { theme.muted })
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.select_recovery(index, cx);
                }))
                .child(recovery_time(entry.created_ms));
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
        let mut preview = div()
            .id("recovery-preview")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .ml(px(10.0))
            .p(px(14.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .overflow_y_scroll()
            .font_family(crate::fonts::mono())
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground);
        if let Some(diff) = &self.recovery_diff {
            if diff.hunks.is_empty() {
                preview = preview.child(
                    div()
                        .text_color(theme.muted)
                        .child("No changes from the current file"),
                );
            } else {
                for hunk in &diff.hunks {
                    preview = preview.child(
                        div()
                            .px(px(4.0))
                            .py(px(2.0))
                            .bg(theme.surface_highest)
                            .text_color(theme.primary)
                            .child(hunk.header()),
                    );
                    for line in &hunk.lines {
                        let (background, foreground, marker) = match line.kind {
                            painit_core::git::DiffLineKind::Added => (
                                theme.success.opacity(0.12),
                                theme.success,
                                line.kind.marker(),
                            ),
                            painit_core::git::DiffLineKind::Removed => {
                                (theme.danger.opacity(0.12), theme.danger, line.kind.marker())
                            }
                            painit_core::git::DiffLineKind::Context => {
                                (theme.surface_lowest, theme.muted, line.kind.marker())
                            }
                        };
                        preview = preview.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .bg(background)
                                .text_color(foreground)
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .flex_shrink_0()
                                        .pr(px(6.0))
                                        .text_right()
                                        .text_color(theme.outline)
                                        .child(
                                            line.old_line.map_or_else(String::new, |number| {
                                                number.to_string()
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(34.0))
                                        .flex_shrink_0()
                                        .pr(px(6.0))
                                        .text_right()
                                        .text_color(theme.outline)
                                        .child(
                                            line.new_line.map_or_else(String::new, |number| {
                                                number.to_string()
                                            }),
                                        ),
                                )
                                .child(div().w(px(12.0)).flex_shrink_0().child(marker.to_string()))
                                .child(line.text.clone()),
                        );
                    }
                }
            }
        } else {
            preview = preview.child(self.recovery_preview.clone());
        }
        self.dialog_card("recovery-card", "File recovery", 860.0)
            .gap(px(10.0))
            .h(px(560.0))
            .p(px(18.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .gap(px(12.0))
                    .pb(px(10.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("File recovery"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.outline)
                                    .child(note),
                            ),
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
                    .justify_between()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "recovery-clear",
                        "Clear all history",
                        ButtonTone::Danger,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::ConfirmClearHistory;
                            this.pending_focus = Some(FocusTarget::Workspace);
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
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
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_workspaces(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let saved = self
            .session
            .vault_settings()
            .and_then(|settings| settings.workspaces.clone())
            .unwrap_or_default();
        let active = saved.active.clone();
        let names: Vec<String> = saved.workspaces.keys().cloned().collect();
        let mut list = div()
            .id("workspaces-list")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .max_h(px(360.0))
            .overflow_y_scroll();
        if names.is_empty() {
            list = list.child(
                div()
                    .py(px(14.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No saved workspace layouts yet. Save the current layout to keep its tabs and splits."),
            );
        }
        for name in names {
            let is_active = active.as_deref() == Some(name.as_str());
            let load_name = name.clone();
            let delete_name = name.clone();
            let mut title = div()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(FONT_UI_SMALL))
                .font_weight(if is_active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if is_active {
                    theme.primary
                } else {
                    theme.foreground
                })
                .child(name.clone());
            if is_active {
                title = title.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.secondary_container)
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child("active"),
                );
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("workspace-row-{name}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(RADIUS_S))
                    .bg(if is_active {
                        theme.secondary_container
                    } else {
                        theme.surface_lowest
                    })
                    .border_1()
                    .border_color(if is_active {
                        theme.border_focus
                    } else {
                        theme.border
                    })
                    .child(title)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(self.styled_button(
                                SharedString::from(format!("workspace-load-{name}")),
                                "Load",
                                ButtonTone::Secondary,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.load_workspace_named(&load_name, cx);
                                }),
                            ))
                            .child(self.styled_button(
                                SharedString::from(format!("workspace-delete-{name}")),
                                "Delete",
                                ButtonTone::Danger,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.delete_workspace_named(&delete_name, cx);
                                }),
                            )),
                    ),
            );
        }
        self.dialog_card("workspaces-card", "Workspace layouts", 560.0)
            .gap(px(12.0))
            .p(px(20.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Workspace layouts"),
                    )
                    .child(self.styled_button(
                        "workspaces-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "workspaces-save",
                        "Save current layout…",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| {
                            this.open_dialog(DialogMode::SaveWorkspace, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn theme_browser_row(
        &self,
        id: &str,
        title: &str,
        detail: &str,
        active: bool,
        action_label: &'static str,
        on_action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let mut title_row = div()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .text_size(px(FONT_UI_SMALL))
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(if active {
                theme.primary
            } else {
                theme.foreground
            })
            .child(title.to_owned());
        if active {
            title_row = title_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.secondary_container)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("active"),
            );
        }
        div()
            .id(SharedString::from(format!("theme-browser-row-{id}")))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(RADIUS_S))
            .bg(if active {
                theme.secondary_container
            } else {
                theme.surface_lowest
            })
            .border_1()
            .border_color(if active {
                theme.border_focus
            } else {
                theme.border
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(title_row)
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail.to_owned()),
                    ),
            )
            .child(self.styled_button(
                SharedString::from(format!("theme-browser-use-{id}")),
                action_label,
                ButtonTone::Secondary,
                on_action,
            ))
            .into_any_element()
    }

    /// The Theme browser modal: default theme, vault CSS themes, and declarative
    /// theme plugins.
    pub(super) fn render_theme_browser(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let config_dir = self.session.config_dir_name();
        let active_css = self
            .session
            .vault_settings()
            .and_then(|settings| settings.appearance.css_theme.as_deref())
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let active_plugin = self
            .session
            .plugins()
            .active_theme()
            .map(|plugin| plugin.id.clone());
        let high_contrast = self
            .session
            .vault_settings()
            .and_then(|settings| settings.appearance.high_contrast)
            .unwrap_or(false);
        let default_active = active_css.is_empty() && active_plugin.is_none() && !high_contrast;
        let mut rows = Vec::new();
        rows.push(self.theme_browser_row(
            "default",
            "Default",
            "painit's monochrome dark palette",
            default_active,
            "Use",
            cx.listener(|this, _event, _window, cx| {
                this.select_theme(None, cx);
            }),
        ));
        rows.push(self.theme_browser_row(
            "high-contrast",
            "High contrast",
            "Black background, white text, and a yellow accent",
            high_contrast,
            if high_contrast { "Turn off" } else { "Use" },
            cx.listener(|this, _event, _window, cx| {
                let enabled = this
                    .session
                    .vault_settings()
                    .and_then(|settings| settings.appearance.high_contrast)
                    .unwrap_or(false);
                this.set_appearance_toggle(
                    super::settings_appearance::AppearanceToggle::HighContrast,
                    OnOff::from(!enabled),
                    cx,
                );
            }),
        ));
        for entry in self.session.vault_themes() {
            let theme_id = entry.id.clone();
            let selected = active_css == entry.id;
            let mut detail = String::new();
            if let Some(author) = &entry.author {
                detail.push_str(author);
            }
            if let Some(version) = &entry.version {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push('v');
                detail.push_str(version);
            }
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            detail.push_str(config_dir);
            detail.push_str("/themes/");
            detail.push_str(&entry.id);
            rows.push(self.theme_browser_row(
                &entry.id,
                &entry.name,
                &detail,
                selected,
                "Use",
                cx.listener(move |this, _event, _window, cx| {
                    this.select_theme(Some(&theme_id), cx);
                }),
            ));
        }
        for plugin in self.session.plugins().plugins.iter().filter(|plugin| {
            plugin.tier == PluginTier::Declarative && plugin.kind.as_deref() == Some("theme")
        }) {
            let plugin_id = plugin.id.clone();
            let selected = active_css.is_empty() && active_plugin.as_ref() == Some(&plugin.id);
            let mut detail = format!("Plugin theme · v{}", plugin.version);
            if let Some(description) = &plugin.description {
                detail.push_str(" · ");
                detail.push_str(description);
            }
            if plugin.enabled {
                rows.push(self.theme_browser_row(
                    plugin.id.as_str(),
                    &plugin.name,
                    &detail,
                    selected,
                    "Use",
                    cx.listener(move |this, _event, _window, cx| {
                        this.select_theme(None, cx);
                    }),
                ));
            } else {
                let action_id = plugin_id.clone();
                rows.push(self.theme_browser_row(
                    plugin.id.as_str(),
                    &plugin.name,
                    &format!("{detail} · enable to use"),
                    false,
                    "Enable",
                    cx.listener(move |this, _event, _window, cx| {
                        this.toggle_plugin(action_id.clone(), PluginToggle::Enable, cx);
                    }),
                ));
            }
        }
        let list = div()
            .id("theme-browser-list")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .max_h(px(420.0))
            .overflow_y_scroll()
            .children(rows);
        self.dialog_card("theme-browser-card", "Theme browser", 560.0)
            .gap(px(12.0))
            .p(px(20.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child("Theme browser"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child("Default, installed vault themes, and declarative theme plugins"),
                            ),
                    )
                    .child(self.styled_button(
                        "theme-browser-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.close_settings_clicked_for_backdrop(cx);
                        }),
                    )),
            )
            .child(list)
            .into_any_element()
    }
}
