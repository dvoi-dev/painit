//! Context menus of files, folders, external files and the graph.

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
pub(super) const CONTEXT_SUBMENU_WIDTH: f32 = 210.0;

/// Estimated pixel height of a context menu with `rows` action rows and
/// `dividers` divider rows.
pub(super) fn context_menu_height(rows: u16, dividers: u16) -> f32 {
    let base = f32::from(dividers).mul_add(
        CONTEXT_MENU_DIVIDER_HEIGHT,
        CONTEXT_MENU_PADDING + CONTEXT_MENU_HEADER_HEIGHT,
    );
    f32::from(rows).mul_add(CONTEXT_MENU_ROW_HEIGHT, base)
}

/// Y offset of a submenu trigger inside its main context-menu card.
pub(super) fn context_menu_trigger_offset(rows_before: u16, dividers_before: u16) -> f32 {
    let base = f32::from(dividers_before).mul_add(
        CONTEXT_MENU_DIVIDER_HEIGHT,
        CONTEXT_MENU_PADDING + CONTEXT_MENU_HEADER_HEIGHT,
    );
    f32::from(rows_before).mul_add(CONTEXT_MENU_ROW_HEIGHT, base)
}

/// Whether a context-menu section (tab actions or folder search) is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuSection {
    Present,
    Absent,
}

impl MenuSection {
    const fn is_present(self) -> bool {
        matches!(self, Self::Present)
    }
}

/// Returns `(rows, dividers)` for the file context menu.
pub(super) fn file_menu_row_counts(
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
pub(super) fn file_menu_copy_path_offset(tab: MenuSection, window_count: usize) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    if tab.is_present() {
        (windows.saturating_add(7), 3)
    } else {
        (6, 1)
    }
}

/// Returns `(rows, dividers)` for the external-file context menu.
pub(super) fn external_file_menu_row_counts(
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
pub(super) fn external_file_menu_copy_path_offset(
    tab: MenuSection,
    window_count: usize,
) -> (u16, u16) {
    let windows = u16::try_from(window_count).unwrap_or(u16::MAX);
    if tab.is_present() {
        (windows.saturating_add(3), 3)
    } else {
        (2, 1)
    }
}

/// Estimated flyout height for one menu submenu.
pub(super) fn menu_submenu_height(submenu: MenuSubmenu) -> f32 {
    match submenu {
        MenuSubmenu::CopyPath => context_menu_height(3, 0),
        MenuSubmenu::SortOrder => context_menu_height(6, 0),
    }
}

impl WorkspaceView {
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

    pub(super) fn context_menu_card(
        &self,
        id: impl Into<ElementId>,
        header: impl Into<SharedString>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        let header: SharedString = header.into();
        div()
            .id(id)
            .role(Role::Menu)
            .aria_label(header.clone())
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
                    .child(header),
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
        let label: SharedString = label.into();
        div()
            .id(id)
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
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
                    .child(label),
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
        let label: SharedString = label.into();
        div()
            .id(id)
            .role(Role::MenuItemCheckBox)
            .aria_label(label.clone())
            .aria_selected(selected)
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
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
                    .child(label),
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
        let label: SharedString = label.into();
        div()
            .id(id)
            .role(Role::MenuItem)
            .aria_label(label.clone())
            .aria_expanded(active)
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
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
                    .child(label),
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

    pub(super) fn render_copy_path_submenu(
        &self,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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

    pub(super) fn render_sort_submenu(&self, cx: &mut Context<Self>) -> AnyElement {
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
        if is_graph_view_note(note) || is_update_notes_note(note) {
            return self.render_virtual_file_menu(note, tab, cx);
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
            card = card.child(self.context_menu_item(
                "file-menu-pin",
                IconName::Pin,
                label,
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.toggle_tab_pin(tab, cx);
                }),
            ));
            for item in self.tab_link_menu_items(tab, cx) {
                card = card.child(item);
            }
            card = card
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
        if let Some(tab) = tab {
            card = card.child(self.context_menu_divider());
            for item in self.tab_close_menu_items(note, tab, cx) {
                card = card.child(item);
            }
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
            card = card.child(self.context_menu_item(
                "file-menu-pin",
                IconName::Pin,
                label,
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.toggle_tab_pin(tab, cx);
                }),
            ));
            for item in self.tab_link_menu_items(tab, cx) {
                card = card.child(item);
            }
            card = card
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
        if let Some(tab) = tab {
            card = card.child(self.context_menu_divider());
            for item in self.tab_close_menu_items(note, tab, cx) {
                card = card.child(item);
            }
        }
        card.into_any_element()
    }

    fn render_virtual_file_menu(
        &self,
        note: &NoteId,
        tab: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = if is_graph_view_note(note) {
            "Graph view"
        } else {
            "Release notes"
        };
        let mut card = self.context_menu_card("file-menu-card", title);
        if let Some(tab) = tab {
            let label = if self.pinned_tabs.contains(&tab) {
                "Unpin tab"
            } else {
                "Pin tab"
            };
            card = card.child(self.context_menu_item(
                "file-menu-pin",
                IconName::Pin,
                label,
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.toggle_tab_pin(tab, cx);
                }),
            ));
            for item in self.tab_link_menu_items(tab, cx) {
                card = card.child(item);
            }
            card = card.child(self.context_menu_divider());
            for item in self.tab_close_menu_items(note, tab, cx) {
                card = card.child(item);
            }
        }
        card.into_any_element()
    }

    /// "Link with tab..." or "Unlink tab", depending on the tab's state.
    fn tab_link_menu_items(&self, tab: TabId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let linked = self
            .session
            .workspace()
            .tab(tab)
            .and_then(Tab::link)
            .is_some();
        if linked {
            vec![self.context_menu_item(
                "file-menu-unlink-tab",
                IconName::Link,
                "Unlink tab",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.unlink_tab_action(tab, cx);
                }),
            )]
        } else {
            vec![self.context_menu_item(
                "file-menu-link-tab",
                IconName::Link,
                "Link with tab...",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.begin_linking_tab(tab, cx);
                }),
            )]
        }
    }

    /// The close actions in a tab's context menu. They act on the tab's pane.
    fn tab_close_menu_items(
        &self,
        note: &NoteId,
        tab: TabId,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pane_tabs: Vec<TabId> = self
            .pane_of_tab(tab)
            .and_then(|pane_id| self.session.workspace().pane(pane_id))
            .map(|pane| pane.tabs().iter().map(Tab::id).collect())
            .unwrap_or_default();
        let position = pane_tabs.iter().position(|id| *id == tab);
        let close_note = note.clone();
        let mut items = vec![self.context_menu_item(
            "file-menu-close",
            IconName::X,
            "Close tab",
            MenuItemTone::Normal,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.close_tab_from_menu(tab, &close_note, cx);
            }),
        )];
        if pane_tabs.len() > 1 {
            items.push(self.context_menu_item(
                "file-menu-close-others",
                IconName::X,
                "Close others",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.close_other_tabs_for(tab, cx);
                }),
            ));
            if position.is_some_and(|index| index.saturating_add(1) < pane_tabs.len()) {
                items.push(self.context_menu_item(
                    "file-menu-close-after",
                    IconName::ChevronRight,
                    "Close tabs after",
                    MenuItemTone::Normal,
                    cx.listener(move |this, _event, _window, cx| {
                        this.overlay = Overlay::None;
                        this.close_tabs_after(tab, cx);
                    }),
                ));
            }
            items.push(self.context_menu_item(
                "file-menu-close-all",
                IconName::X,
                "Close all",
                MenuItemTone::Normal,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.close_all_tabs_in(tab, cx);
                }),
            ));
        }
        items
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
}
