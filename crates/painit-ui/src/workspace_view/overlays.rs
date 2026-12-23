use super::*;

/// Approximate rendered height of one context-menu action row including gap.
const CONTEXT_MENU_ROW_HEIGHT: f32 = 28.0;
/// Approximate rendered height of one context-menu divider including gap.
const CONTEXT_MENU_DIVIDER_HEIGHT: f32 = 7.0;
/// Approximate rendered height of the context-menu header row.
const CONTEXT_MENU_HEADER_HEIGHT: f32 = 26.0;
/// Context-menu card padding above and below its children.
const CONTEXT_MENU_PADDING: f32 = 8.0;
/// Width of a context-menu flyout submenu.
const CONTEXT_SUBMENU_WIDTH: f32 = 210.0;

/// Renders palette text with matched byte ranges highlighted sharply in the
/// monochrome palette.
fn palette_highlighted_text(text: &str, ranges: &[Range<usize>], theme: &Theme) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = ranges
        .iter()
        .filter(|range| {
            range.start < range.end
                && range.end <= text.len()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
        })
        .map(|range| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(theme.primary),
                    background_color: Some(theme.selection),
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..HighlightStyle::default()
                },
            )
        })
        .collect();
    if highlights.is_empty() {
        return div()
            .child(SharedString::from(text.to_owned()))
            .into_any_element();
    }
    StyledText::new(text.to_owned())
        .with_highlights(highlights)
        .into_any_element()
}

/// Estimated pixel height of a context menu with `rows` action rows and
/// `dividers` divider rows.
fn context_menu_height(rows: u16, dividers: u16) -> f32 {
    let base = f32::from(dividers).mul_add(
        CONTEXT_MENU_DIVIDER_HEIGHT,
        CONTEXT_MENU_PADDING + CONTEXT_MENU_HEADER_HEIGHT,
    );
    f32::from(rows).mul_add(CONTEXT_MENU_ROW_HEIGHT, base)
}

/// Y offset of a submenu trigger inside its main context-menu card.
fn context_menu_trigger_offset(rows_before: u16, dividers_before: u16) -> f32 {
    let base = f32::from(dividers_before).mul_add(
        CONTEXT_MENU_DIVIDER_HEIGHT,
        CONTEXT_MENU_PADDING + CONTEXT_MENU_HEADER_HEIGHT,
    );
    f32::from(rows_before).mul_add(CONTEXT_MENU_ROW_HEIGHT, base)
}

/// Whether a context-menu section (tab actions or folder search) is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuSection {
    Present,
    Absent,
}

impl MenuSection {
    const fn is_present(self) -> bool {
        matches!(self, Self::Present)
    }
}

/// Returns `(rows, dividers)` for the file context menu.
fn file_menu_row_counts(tab: MenuSection, window_count: usize, parent: MenuSection) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    let has_tab = tab.is_present();
    let tab_rows = if has_tab {
        windows.saturating_add(2)
    } else {
        0
    };
    let mut rows = tab_rows.saturating_add(5);
    if !has_tab {
        rows = rows.saturating_add(1);
    }
    rows = rows.saturating_add(3);
    if parent.is_present() {
        rows = rows.saturating_add(1);
    }
    rows = rows.saturating_add(1);
    let dividers = if has_tab { 4 } else { 2 };
    (rows, dividers)
}

/// Returns `(rows_before, dividers_before)` for the file menu's Copy path row.
fn file_menu_copy_path_offset(tab: MenuSection, window_count: usize) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    if tab.is_present() {
        (windows.saturating_add(7), 3)
    } else {
        (6, 1)
    }
}

/// Returns `(rows, dividers)` for the external-file context menu.
fn external_file_menu_row_counts(
    tab: MenuSection,
    window_count: usize,
    parent: MenuSection,
) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    let has_tab = tab.is_present();
    let tab_rows = if has_tab {
        windows.saturating_add(2)
    } else {
        0
    };
    let mut rows = tab_rows.saturating_add(4);
    if !has_tab {
        rows = rows.saturating_add(1);
    }
    if parent.is_present() {
        rows = rows.saturating_add(1);
    }
    let dividers = if has_tab { 3 } else { 1 };
    (rows, dividers)
}

/// Returns `(rows_before, dividers_before)` for an external file menu's Copy path row.
fn external_file_menu_copy_path_offset(tab: MenuSection, window_count: usize) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    if tab.is_present() {
        (windows.saturating_add(3), 3)
    } else {
        (2, 1)
    }
}

/// Estimated flyout height for one menu submenu.
fn menu_submenu_height(submenu: MenuSubmenu) -> f32 {
    match submenu {
        MenuSubmenu::CopyPath => context_menu_height(3, 0),
        MenuSubmenu::SortOrder => context_menu_height(6, 0),
    }
}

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
            Overlay::ConfirmReplaceAll(request) => self.render_confirm_replace_all(request, cx),
            Overlay::ConfirmLinkEdit(edit) => self.render_confirm_link_edit(edit, cx),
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
            .gap(px(14.0))
            .p(px(28.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(28.0))
                                    .rounded(px(RADIUS_M))
                                    .bg(theme.accent)
                                    .child(icon(IconName::FileText, 15.0, theme.on_primary)),
                            )
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(theme.foreground)
                                    .child("painit"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.muted)
                            .child(
                                "Local-first Markdown notes. Open an existing vault folder or create a new one.",
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child(if current.is_empty() {
                                "Vault directory".to_owned()
                            } else {
                                format!("Current vault · {current}")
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
                                "Settings",
                                ButtonTone::Secondary,
                                cx.listener(Self::settings_clicked),
                            )),
                    ),
            )
            .child(self.render_recent_vaults(cx))
            .into_any_element()
    }

    pub(super) fn render_recent_vaults(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let recent: Vec<_> = self.recent_vaults.clone();
        let mut pane = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(6.0));
        if recent.is_empty() {
            return pane.into_any_element();
        }
        pane = pane
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme.divider)
            .child(
                div()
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
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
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
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.secondary_container))
                    .on_click(cx.listener(move |this, _event, _window, cx| {
                        this.begin_open_vault(target.clone(), cx);
                    }))
                    .child(icon(IconName::Folder, 15.0, theme.muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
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
                                    .text_color(theme.outline)
                                    .child(path.display().to_string()),
                            ),
                    )
                    .child(icon(IconName::ChevronRight, 13.0, theme.faint)),
            );
        }
        pane.child(list).into_any_element()
    }

    pub(super) fn render_palette(&self, mode: PaletteMode, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let entries = &self.palette_cache.entries;
        let selected = self.palette_selection.min(entries.len().saturating_sub(1));
        let (heading_icon, heading_title) = match mode {
            PaletteMode::Commands => (IconName::Terminal, "Command Palette"),
            PaletteMode::Notes => (IconName::QuickSwitch, "Quick Note Switcher"),
        };
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(px(360.0))
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll)
            .px(px(6.0))
            .py(px(6.0))
            .gap(px(2.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .py(px(20.0))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(icon(IconName::Search, 14.0, theme.outline))
                    .child("No matches"),
            );
        }
        for (index, entry) in entries.iter().enumerate() {
            let active = index == selected;
            let action_index = index;
            let detail_is_shortcut = matches!(mode, PaletteMode::Commands)
                && !entry.detail.is_empty()
                && !entry.detail.contains(" · ");
            let mut row = div()
                .id(SharedString::from(format!("palette-entry-{index}")))
                .relative()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .gap(px(12.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(RADIUS_M))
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
                .cursor_pointer()
                .when(!active, |row| row.hover(|style| style.bg(theme.hover)))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.execute_palette_index(action_index, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(FONT_UI_SMALL))
                        .font_weight(if active {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if active {
                            theme.primary
                        } else {
                            theme.foreground
                        })
                        .child(palette_highlighted_text(
                            &entry.title,
                            &entry.ranges,
                            &theme,
                        )),
                );
            if !entry.detail.is_empty() {
                if detail_is_shortcut {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(if active {
                                theme.border_focus
                            } else {
                                theme.border
                            })
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if active {
                                theme.foreground
                            } else {
                                theme.muted
                            })
                            .child(entry.detail.clone()),
                    );
                } else {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(240.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if active { theme.muted } else { theme.outline })
                            .child(entry.detail.clone()),
                    );
                }
            }
            if active {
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
            list = list.child(row);
        }
        let count_label = match entries.len() {
            0 => String::new(),
            1 => "1 result".to_owned(),
            n => format!("{n} results"),
        };
        self.style_modal_card(div().id("palette-card"), 640.0)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme.muted)
                                    .child(icon(heading_icon, 13.0, theme.muted))
                                    .child(heading_title),
                            )
                            .when(!count_label.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(theme.outline)
                                        .child(count_label),
                                )
                            }),
                    )
                    .child(self.recessed_input_well(self.palette_input.clone())),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(12.0))
                    .py(px(7.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .bg(theme.panel_alt)
                    .rounded_b(px(RADIUS_L))
                    .text_size(px(11.0))
                    .text_color(theme.outline)
                    .child("↑↓ navigate  ·  Enter select  ·  Esc close"),
            )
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
            .bg(theme.surface_highest)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .child(
                div()
                    .min_w(px(0.0))
                    .h(px(24.0))
                    .mb(px(2.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(theme.divider)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.outline)
                    .child(header.into()),
            )
    }

    pub(super) fn context_menu_divider(&self) -> AnyElement {
        div()
            .h(px(1.0))
            .my(px(2.0))
            .mx(px(6.0))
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
            .h(px(26.0))
            .px(px(8.0))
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

    /// One context-menu row with a leading check mark when selected.
    fn context_menu_choice_item(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        state: OnOff,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = state.is_on();
        div()
            .id(id)
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if selected {
                theme.primary
            } else {
                theme.foreground
            })
            .font_weight(if selected {
                gpui::FontWeight::MEDIUM
            } else {
                gpui::FontWeight::NORMAL
            })
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
            .on_click(handler)
            .child(
                div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(selected.then(|| icon(IconName::Check, 14.0, theme.primary))),
            )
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

    /// A context-menu row that opens or closes a cascading submenu.
    fn context_menu_submenu_trigger(
        &self,
        id: impl Into<ElementId>,
        glyph: IconName,
        label: impl Into<SharedString>,
        target: MenuSubmenu,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let active = matches!(
            &self.overlay,
            Overlay::FileMenu {
                submenu: Some(open),
                ..
            } | Overlay::SidebarMenu {
                submenu: Some(open),
                ..
            } if *open == target
        );
        div()
            .id(id)
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(if active {
                theme.primary
            } else {
                theme.foreground
            })
            .when(active, |row| row.bg(theme.primary_container))
            .cursor_pointer()
            .when(!active, |row| row.hover(move |style| style.bg(theme.hover)))
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                if *hovered {
                    this.set_menu_submenu(Some(target), cx);
                }
            }))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                let current = match &this.overlay {
                    Overlay::FileMenu { submenu, .. } | Overlay::SidebarMenu { submenu, .. } => {
                        *submenu
                    }
                    _ => None,
                };
                this.set_menu_submenu(
                    if current == Some(target) {
                        None
                    } else {
                        Some(target)
                    },
                    cx,
                );
            }))
            .child(icon(
                glyph,
                14.0,
                if active { theme.primary } else { theme.muted },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.into()),
            )
            .child(icon(
                IconName::ChevronRight,
                13.0,
                if active {
                    theme.foreground
                } else {
                    theme.muted
                },
            ))
            .into_any_element()
    }

    fn set_menu_submenu(&mut self, submenu: Option<MenuSubmenu>, cx: &mut Context<Self>) {
        if let Overlay::FileMenu {
            submenu: current, ..
        }
        | Overlay::SidebarMenu {
            submenu: current, ..
        } = &mut self.overlay
            && *current != submenu
        {
            *current = submenu;
            cx.notify();
        }
    }

    fn render_copy_path_submenu(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let url_path = path.to_owned();
        let vault_path = path.to_owned();
        let system = path.to_owned();
        self.context_menu_card("copy-path-submenu-card", "Copy path")
            .child(self.context_menu_item(
                "copy-path-obsidian-url",
                IconName::Link,
                "Obsidian URL",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.copy_obsidian_url(&url_path, cx);
                }),
            ))
            .child(self.context_menu_item(
                "copy-path-vault",
                IconName::Folder,
                "Vault path",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.copy_vault_path(&vault_path, cx);
                }),
            ))
            .child(self.context_menu_item(
                "copy-path-system",
                IconName::FileText,
                "System path",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.copy_system_path(&system, cx);
                }),
            ))
            .into_any_element()
    }

    fn render_sort_submenu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut card = self.context_menu_card("sort-submenu-card", "Sort order");
        for (index, order) in FileSortOrder::ALL.into_iter().enumerate() {
            card = card.child(self.context_menu_choice_item(
                SharedString::from(format!("sort-order-{index}")),
                order.label(),
                OnOff::from(self.file_sort == order),
                cx.listener(move |this, _event, _window, cx| {
                    this.set_file_sort(order, cx);
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(this.note_focus_target());
                    cx.notify();
                }),
            ));
        }
        card.into_any_element()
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
        if self.session.note_path(note).is_none()
            && external_kind(std::path::Path::new(note.as_str())).is_some()
        {
            return self.render_external_file_menu(note, tab, cx);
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
        let search_parent = parent.clone();
        let open_default_path = path.clone();
        let show_explorer_path = path.clone();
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
        card = card
            .child(self.context_menu_item(
                "file-menu-rename",
                IconName::Pencil,
                "Rename",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.start_inline_rename_note(
                        rename.clone(),
                        InlineRenameLocation::FileTree,
                        cx,
                    );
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
            .child(self.context_menu_submenu_trigger(
                "file-menu-copy-path",
                IconName::Copy,
                "Copy path",
                MenuSubmenu::CopyPath,
                cx,
            ))
            .child(self.context_menu_item(
                "file-menu-open-default",
                IconName::ExternalLink,
                "Open in default app",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.open_path_in_default_app(&open_default_path, cx);
                }),
            ))
            .child(self.context_menu_item(
                "file-menu-show-explorer",
                IconName::FolderOpen,
                "Show in system explorer",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.show_path_in_system_explorer(&show_explorer_path, cx);
                }),
            ));
        if let Some(dir) = search_parent {
            card = card.child(self.context_menu_item(
                "file-menu-search-folder",
                IconName::Search,
                "Search in folder",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.search_in_folder(&dir, cx);
                }),
            ));
        }
        card.child(self.context_menu_divider())
            .child(self.context_menu_item(
                "file-menu-delete",
                IconName::Trash2,
                "Delete",
                MenuItemTone::Danger,
                cx.listener(move |this, _event, _window, cx| {
                    this.request_delete_note(&delete, cx);
                }),
            ))
            .into_any_element()
    }

    fn render_external_file_menu(
        &self,
        note: &NoteId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = note.as_str().to_owned();
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
            .filter(|dir| !dir.is_empty());
        let open_path = path.clone();
        let open_new_tab_path = path.clone();
        let open_default_path = path.clone();
        let show_explorer_path = path.clone();
        let search_parent = parent.clone();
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
                    SharedString::from(format!("file-menu-move-window-{key}")),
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
        card = card.child(self.context_menu_item(
            "file-menu-open",
            IconName::FileText,
            "Open",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_external(PathBuf::from(open_path.clone()), cx);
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
                    this.open_external_in_new_tab(PathBuf::from(open_new_tab_path.clone()), cx);
                }),
            ));
        }
        card = card
            .child(self.context_menu_divider())
            .child(self.context_menu_submenu_trigger(
                "file-menu-copy-path",
                IconName::Copy,
                "Copy path",
                MenuSubmenu::CopyPath,
                cx,
            ))
            .child(self.context_menu_item(
                "file-menu-open-default",
                IconName::ExternalLink,
                "Open in default app",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.open_path_in_default_app(&open_default_path, cx);
                }),
            ))
            .child(self.context_menu_item(
                "file-menu-show-explorer",
                IconName::FolderOpen,
                "Show in system explorer",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.show_path_in_system_explorer(&show_explorer_path, cx);
                }),
            ));
        if let Some(dir) = search_parent {
            card = card.child(self.context_menu_item(
                "file-menu-search-folder",
                IconName::Search,
                "Search in folder",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.search_in_folder(&dir, cx);
                }),
            ));
        }
        card.into_any_element()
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
            let canvas_dir = dir.to_owned();
            let base_dir = dir.to_owned();
            let rename_dir = dir.to_owned();
            let search_dir = dir.to_owned();
            let show_dir = dir.to_owned();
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
                        this.create_folder_and_rename(Some(folder_dir.clone()), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-canvas",
                    IconName::LayoutGrid,
                    "New canvas",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.create_external_in_folder(
                            ExternalKind::Canvas,
                            Some(canvas_dir.clone()),
                            cx,
                        );
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-base",
                    IconName::Table,
                    "New base",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.create_external_in_folder(
                            ExternalKind::Bases,
                            Some(base_dir.clone()),
                            cx,
                        );
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "sidebar-menu-rename-folder",
                    IconName::Pencil,
                    "Rename folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.start_inline_rename_folder(rename_dir.clone(), cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-search-folder",
                    IconName::Search,
                    "Search in folder",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.search_in_folder(&search_dir, cx);
                    }),
                ))
                .child(self.context_menu_submenu_trigger(
                    "sidebar-menu-copy-path",
                    IconName::Copy,
                    "Copy path",
                    MenuSubmenu::CopyPath,
                    cx,
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-show-explorer",
                    IconName::FolderOpen,
                    "Show in system explorer",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.show_path_in_system_explorer(&show_dir, cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "sidebar-menu-delete-folder",
                    IconName::Trash2,
                    "Delete folder",
                    MenuItemTone::Danger,
                    cx.listener(move |this, _event, _window, cx| {
                        this.request_delete_folder(&delete_dir, cx);
                    }),
                ));
        } else {
            let auto_label = if self.auto_reveal_active_file {
                "Auto reveal current file: on"
            } else {
                "Auto reveal current file: off"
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
                        this.create_folder_and_rename(None, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-canvas",
                    IconName::LayoutGrid,
                    "New canvas",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.create_external_in_folder(ExternalKind::Canvas, None, cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-new-base",
                    IconName::Table,
                    "New base",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.create_external_in_folder(ExternalKind::Bases, None, cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_item(
                    "sidebar-menu-expand-all",
                    IconName::ChevronsUpDown,
                    "Expand all folders",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(FocusTarget::FileTree);
                        this.expand_all_folders(cx);
                    }),
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-collapse-all",
                    IconName::ChevronsDownUp,
                    "Collapse all folders",
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.pending_focus = Some(FocusTarget::FileTree);
                        this.collapse_all_folders(cx);
                    }),
                ))
                .child(self.context_menu_divider())
                .child(self.context_menu_submenu_trigger(
                    "sidebar-menu-sort-order",
                    IconName::List,
                    "Sort order",
                    MenuSubmenu::SortOrder,
                    cx,
                ))
                .child(self.context_menu_item(
                    "sidebar-menu-auto-reveal",
                    IconName::Crosshair,
                    auto_label,
                    MenuItemTone::Normal,
                    cx.listener(|this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.toggle_auto_reveal(cx);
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
        let preview = div()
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
            .text_color(theme.foreground)
            .child(self.recovery_preview.clone());
        self.style_modal_card(div().id("recovery-card"), 860.0)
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
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Trash2, 17.0, theme.danger))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Delete note?"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(format!("{path} will be removed from the vault.")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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

    fn render_confirm_replace_all(
        &self,
        request: ReplaceAllRequest,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let crate::session::VaultReplaceScope { files, occurrences } = request.scope;
        let places = if occurrences == 1 { "place" } else { "places" };
        let notes = if files == 1 { "note" } else { "notes" };
        let change = if request.replacement.is_empty() {
            format!(
                "\u{201c}{}\u{201d} is deleted in {occurrences} {places} in {files} {notes}.",
                request.needle
            )
        } else {
            format!(
                "\u{201c}{}\u{201d} becomes \u{201c}{}\u{201d} in {occurrences} {places} in {files} {notes}.",
                request.needle, request.replacement
            )
        };
        self.style_modal_card(div().id("confirm-replace-all-card"), 460.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Replace in the whole vault?"),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(change),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(
                        "Unsaved edits in these notes are saved too. File recovery keeps the current text of each note.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "confirm-replace-all-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(FocusTarget::Search);
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-replace-all-yes",
                        "Replace all",
                        ButtonTone::Danger,
                        cx.listener(move |this, _event, _window, cx| {
                            this.apply_replace_all(&request, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_confirm_link_edit(
        &self,
        edit: crate::startup::LinkEdit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let path = edit.note.as_str();
        let (title, effect, action, tone) = match edit.mode {
            crate::startup::LinkEditMode::Append => (
                "Add text to this note?",
                format!("A link wants to add text to the end of {path}."),
                "Add text",
                ButtonTone::Primary,
            ),
            crate::startup::LinkEditMode::Prepend => (
                "Add text to this note?",
                format!("A link wants to add text to the start of {path}."),
                "Add text",
                ButtonTone::Primary,
            ),
            crate::startup::LinkEditMode::Overwrite => (
                "Replace this note?",
                format!(
                    "A link wants to replace everything in {path}. File recovery keeps the current text."
                ),
                "Replace",
                ButtonTone::Danger,
            ),
        };
        let mut preview: String = edit.content.chars().take(400).collect();
        if preview.len() < edit.content.len() {
            preview.push('…');
        }
        if preview.trim().is_empty() {
            "(no text)".clone_into(&mut preview);
        }
        self.style_modal_card(div().id("confirm-link-edit-card"), 460.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Pencil, 17.0, theme.accent))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(effect),
            )
            .child(
                div()
                    .p(px(8.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.panel_alt)
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(preview),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
                    .child(self.styled_button(
                        "confirm-link-edit-cancel",
                        "Cancel",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    ))
                    .child(self.styled_button(
                        "confirm-link-edit-yes",
                        action,
                        tone,
                        cx.listener(move |this, _event, _window, cx| {
                            this.apply_link_edit(&edit, cx);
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
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Trash2, 17.0, theme.danger))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Delete folder?"),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(message),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::AlertCircle, 17.0, theme.warning))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Unsaved changes"),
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
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
            DialogMode::Move(_) => ("Move note", "New vault-relative path for the note"),
            DialogMode::Duplicate(_) => ("Duplicate note", "Vault-relative path for the copy"),
            DialogMode::EncryptFolder => (
                "Encrypt folder",
                "Folder path relative to the vault; leave empty for the whole vault",
            ),
            DialogMode::SettingText(SettingText::AccentColor) => (
                SettingText::AccentColor.label(),
                "Hex color like #3B82F6; leave empty for the theme default",
            ),
            DialogMode::SettingText(field) => (field.label(), "Leave empty to use the default"),
        };
        self.style_modal_card(div().id("dialog-card"), 480.0)
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.muted)
                            .child(prompt),
                    ),
            )
            .child(self.recessed_input_well(self.dialog_input.clone()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
            .gap(px(12.0))
            .p(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Link, 16.0, theme.muted))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child("Create missing note?"),
                    ),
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
                    .pt(px(12.0))
                    .border_t_1()
                    .border_color(theme.divider)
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
