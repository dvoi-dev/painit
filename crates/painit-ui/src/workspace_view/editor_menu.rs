//! Editor and preview right-click context menus.
//!
//! The overlay state lives in [`WorkspaceView`]; this module owns the menu
//! geometry helpers and the rendered main card, flyout submenus, and compact
//! reading-view menu.

use gpui::{
    AnyElement, App, ClickEvent, Context, ElementId, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::*, px,
};

use painit_core::spellcheck::Misspelling;

use super::{
    FindFocus, FocusTarget, Overlay, Tab, ViewMode, WorkspaceView, clamp_context_menu_position,
};
use crate::icons::{IconName, icon};
use crate::text_area::TextArea;
use crate::theme::{FONT_UI_SMALL, RADIUS_M, RADIUS_S};

/// Width of the editor context menu card.
pub(super) const EDITOR_CONTEXT_MENU_WIDTH: f32 = 224.0;
/// Width of a flyout submenu card.
pub(super) const EDITOR_SUBMENU_WIDTH: f32 = 216.0;
/// Width of the compact reading-view context menu.
pub(super) const PREVIEW_MENU_WIDTH: f32 = 210.0;
/// Fixed height of one menu row.
pub(super) const MENU_ROW_HEIGHT: f32 = 28.0;
/// Fixed height of one menu divider slot.
pub(super) const MENU_DIVIDER_HEIGHT: f32 = 5.0;

/// Card padding on each side.
const MENU_CARD_PADDING: f32 = 4.0;
/// Horizontal padding inside a menu row.
const MENU_ITEM_PADDING_X: f32 = 10.0;
/// Rendered icon size inside a menu row.
const MENU_ICON_SIZE: f32 = 15.0;
/// Rendered trailing chevron size.
const MENU_CHEVRON_SIZE: f32 = 13.0;
/// Minimum distance between a menu and the viewport edge.
const MENU_MARGIN: f32 = 8.0;
/// Overlap between the main menu and a flyout so hover has no gap.
const MENU_OVERLAP: f32 = 2.0;
/// Rows in the compact preview menu.
const PREVIEW_MENU_ROWS: u16 = 3;
/// Dividers in the compact preview menu.
const PREVIEW_MENU_DIVIDERS: u16 = 1;

/// A cascading submenu opened from the editor context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditorSubmenu {
    /// Inline formatting actions.
    Format,
    /// List, heading, and quote actions.
    Paragraph,
    /// Block insertion actions.
    Insert,
    /// Pipe-table actions, offered only inside a table.
    Table,
}

/// Whether a menu item can be activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuItemState {
    /// Normal interaction and colours.
    Enabled,
    /// Dimmed and non-interactive.
    Disabled,
}

/// Whether hovering a main-menu item dismisses an open flyout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubmenuDismiss {
    /// Keep an open flyout (items inside a submenu).
    Keep,
    /// Close an open flyout (items in the main card).
    Close,
}

/// Link actions available at the click position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinkActionContext {
    /// No link under the click.
    None,
    /// An internal note link (wikilink or relative Markdown link).
    Internal,
    /// An external URL or mailto link.
    External,
}

/// Whether the editor caret is inside a pipe table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TableContext {
    /// Not inside a table.
    Outside,
    /// Inside a table; the Table submenu is offered.
    Inside,
}

/// Context deciding the editor menu's row height.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct EditorMenuContext {
    /// Link actions offered at the top of the menu.
    pub(super) link: LinkActionContext,
    /// Whether the Table submenu is offered.
    pub(super) table: TableContext,
    /// Whether a block of table cells is selected.
    pub(super) table_selection: bool,
    /// Rows the spellcheck section adds, zero when there is none.
    pub(super) spellcheck_rows: u16,
}

/// One table submenu row.
struct TableMenuItem {
    id: &'static str,
    glyph: IconName,
    label: &'static str,
    command: painit_core::text::TableCommand,
}

/// Classifies a right-clicked link target.
pub(super) fn link_action_context(target: Option<&str>) -> LinkActionContext {
    let Some(target) = target else {
        return LinkActionContext::None;
    };
    let target = target.trim();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| target.starts_with(scheme))
    {
        LinkActionContext::External
    } else {
        LinkActionContext::Internal
    }
}

fn menu_card_height(rows: u16, dividers: u16) -> f32 {
    f32::from(dividers).mul_add(
        MENU_DIVIDER_HEIGHT,
        f32::from(rows).mul_add(MENU_ROW_HEIGHT, MENU_CARD_PADDING * 2.0),
    )
}

/// Estimated height of the main editor menu, including padding and dividers.
pub(super) fn estimate_editor_menu_height(context: EditorMenuContext) -> f32 {
    let link_rows: u16 = match context.link {
        LinkActionContext::None => 0,
        LinkActionContext::External => 2,
        LinkActionContext::Internal => 3,
    };
    let table_rows: u16 = match context.table {
        TableContext::Outside => 0,
        TableContext::Inside => 1,
    };
    let selection_rows: u16 = if context.table_selection { 3 } else { 0 };
    let selection_dividers: u16 = u16::from(context.table_selection);
    let rows = link_rows + 2 + 3 + table_rows + 4 + 1 + context.spellcheck_rows + selection_rows;
    let dividers: u16 = match context.link {
        LinkActionContext::None => 3,
        LinkActionContext::Internal | LinkActionContext::External => 4,
    } + u16::from(context.spellcheck_rows > 0)
        + selection_dividers;
    menu_card_height(rows, dividers)
}

/// Rows the spellcheck section adds: suggestions, Add to dictionary, and a
/// "No suggestions" row when the list is empty.
pub(super) fn spellcheck_menu_rows(has_misspelling: bool, suggestions: usize) -> u16 {
    if !has_misspelling {
        return 0;
    }
    let suggestions = u16::try_from(suggestions).unwrap_or(u16::MAX);
    suggestions
        .saturating_add(1)
        .saturating_add(u16::from(suggestions == 0))
}

/// Height of the compact reading-view menu.
pub(super) fn preview_menu_height() -> f32 {
    menu_card_height(PREVIEW_MENU_ROWS, PREVIEW_MENU_DIVIDERS)
}

/// Height of a flyout submenu card.
fn submenu_height(kind: EditorSubmenu) -> f32 {
    let (rows, dividers): (u16, u16) = match kind {
        EditorSubmenu::Format => (8, 1),
        EditorSubmenu::Paragraph => (11, 2),
        EditorSubmenu::Insert => (8, 0),
        EditorSubmenu::Table => (16, 3),
    };
    menu_card_height(rows, dividers)
}

/// Y offset of a submenu trigger row inside the main card.
fn submenu_trigger_offset(context: EditorMenuContext, kind: EditorSubmenu) -> f32 {
    let (link_rows, link_dividers): (u16, u16) = match context.link {
        LinkActionContext::None => (0, 0),
        LinkActionContext::External => (2, 1),
        LinkActionContext::Internal => (3, 1),
    };
    // "Add link" and "Add external link", followed by a divider, precede the
    // submenu trigger rows.
    let selection_rows: u16 = if context.table_selection { 3 } else { 0 };
    let selection_dividers: u16 = u16::from(context.table_selection);
    let rows_before = context.spellcheck_rows + selection_rows + link_rows + 2;
    let dividers_before =
        u16::from(context.spellcheck_rows > 0) + selection_dividers + link_dividers + 1;
    let trigger_index: u16 = match kind {
        EditorSubmenu::Format => 0,
        EditorSubmenu::Paragraph => 1,
        EditorSubmenu::Insert => 2,
        EditorSubmenu::Table => 3,
    };
    f32::from(dividers_before).mul_add(
        MENU_DIVIDER_HEIGHT,
        f32::from(rows_before + trigger_index).mul_add(MENU_ROW_HEIGHT, MENU_CARD_PADDING),
    )
}

/// Places a flyout submenu beside its trigger, flipping left when the right
/// side would overflow and clamping vertically inside the viewport.
pub(super) fn clamp_submenu_position(
    parent_x: f32,
    parent_y: f32,
    parent_width: f32,
    trigger_offset_y: f32,
    submenu_width: f32,
    submenu_height: f32,
    viewport: gpui::Size<gpui::Pixels>,
) -> (f32, f32) {
    let viewport_width = f32::from(viewport.width);
    let viewport_height = f32::from(viewport.height);
    let max_x = (viewport_width - submenu_width - MENU_MARGIN).max(MENU_MARGIN);
    let right_x = parent_x + parent_width - MENU_OVERLAP;
    let left_x = parent_x - submenu_width + MENU_OVERLAP;
    let x = if right_x <= max_x {
        right_x
    } else {
        left_x.clamp(MENU_MARGIN, max_x)
    };
    let max_y = (viewport_height - submenu_height - MENU_MARGIN).max(MENU_MARGIN);
    let y = (parent_y + trigger_offset_y).clamp(MENU_MARGIN, max_y);
    (x, y)
}

impl WorkspaceView {
    /// Builds the full editor context-menu overlay layer.
    pub(super) fn render_editor_context_menu(
        &self,
        position: gpui::Point<gpui::Pixels>,
        link_target: Option<&str>,
        submenu: Option<EditorSubmenu>,
        spelling: (Option<&Misspelling>, &[String]),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (misspelling, suggestions) = spelling;
        let viewport = window.viewport_size();
        let link = link_action_context(link_target);
        let table = self.editor_table_context(cx);
        let table_selection = self.editor.read(cx).has_table_cell_selection();
        let context = EditorMenuContext {
            link,
            table,
            table_selection,
            spellcheck_rows: spellcheck_menu_rows(misspelling.is_some(), suggestions.len()),
        };
        let menu_height = estimate_editor_menu_height(context);
        let (menu_x, menu_y) =
            clamp_context_menu_position(position, viewport, EDITOR_CONTEXT_MENU_WIDTH, menu_height);
        let selection = self.editor_selection_state(cx);
        let card = self.render_editor_main_menu(
            link_target,
            context,
            selection,
            misspelling,
            suggestions,
            cx,
        );
        let mut layer = div().relative().child(card);
        if let Some(kind) = submenu {
            let height = submenu_height(kind);
            let offset = submenu_trigger_offset(context, kind);
            let (sub_x, sub_y) = clamp_submenu_position(
                menu_x,
                menu_y,
                EDITOR_CONTEXT_MENU_WIDTH,
                offset,
                EDITOR_SUBMENU_WIDTH,
                height,
                viewport,
            );
            let flyout = self.render_editor_submenu(kind, selection, cx);
            // The flyout sits outside the main card's bounds, so the card
            // wrapper's mouse-down guard does not cover it. Without its own
            // guard the dismiss layer closes the menu on mouse down and the
            // item's click never fires.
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
        Self::render_context_menu_layer(menu_x, menu_y, layer.into_any_element(), cx)
    }

    fn editor_selection_state(&self, cx: &Context<Self>) -> MenuItemState {
        if self.editor.read(cx).has_selection() {
            MenuItemState::Enabled
        } else {
            MenuItemState::Disabled
        }
    }

    fn editor_table_context(&self, cx: &Context<Self>) -> TableContext {
        if self.editor.read(cx).in_table() {
            TableContext::Inside
        } else {
            TableContext::Outside
        }
    }

    fn render_editor_main_menu(
        &self,
        link_target: Option<&str>,
        context: EditorMenuContext,
        selection: MenuItemState,
        misspelling: Option<&Misspelling>,
        suggestions: &[String],
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut card = self.editor_menu_card("editor-menu-card", EDITOR_CONTEXT_MENU_WIDTH);
        if let Some(misspelling) = misspelling {
            card = self.render_editor_spellcheck_items(card, misspelling, suggestions, cx);
            card = card.child(self.editor_menu_divider());
        }
        if context.table_selection {
            card = self.render_editor_table_selection_items(card, cx);
            card = card.child(self.editor_menu_divider());
        }
        if let Some(target) = link_target {
            card = self.render_editor_link_items(card, target, context.link, cx);
            card = card.child(self.editor_menu_divider());
        }
        card = card
            .child(self.editor_menu_item(
                "editor-menu-add-link",
                IconName::Link,
                "Add link",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.insert_link(painit_core::text::LinkSyntax::Wikilink, cx);
                    });
                }),
                cx,
            ))
            .child(self.editor_menu_item(
                "editor-menu-add-external-link",
                IconName::ExternalLink,
                "Add external link",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.insert_link(painit_core::text::LinkSyntax::Markdown, cx);
                    });
                }),
                cx,
            ))
            .child(self.editor_menu_divider())
            .child(self.editor_submenu_trigger(
                "editor-menu-format",
                IconName::Paintbrush,
                "Format",
                EditorSubmenu::Format,
                cx,
            ))
            .child(self.editor_submenu_trigger(
                "editor-menu-paragraph",
                IconName::Pilcrow,
                "Paragraph",
                EditorSubmenu::Paragraph,
                cx,
            ))
            .child(self.editor_submenu_trigger(
                "editor-menu-insert",
                IconName::ListPlus,
                "Insert",
                EditorSubmenu::Insert,
                cx,
            ));
        if context.table == TableContext::Inside {
            card = card.child(self.editor_submenu_trigger(
                "editor-menu-table",
                IconName::Table,
                "Table",
                EditorSubmenu::Table,
                cx,
            ));
        }
        card = card
            .child(self.editor_menu_divider())
            .child(self.editor_menu_item(
                "editor-menu-cut",
                IconName::Scissors,
                "Cut",
                selection,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, TextArea::cut_selection);
                }),
                cx,
            ))
            .child(self.editor_menu_item(
                "editor-menu-copy",
                IconName::Copy,
                "Copy",
                selection,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, TextArea::copy_selection);
                }),
                cx,
            ))
            .child(self.editor_menu_item(
                "editor-menu-paste",
                IconName::Clipboard,
                "Paste",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.paste_clipboard(crate::text_area::PasteMode::Smart, cx);
                    });
                }),
                cx,
            ))
            .child(self.editor_menu_item(
                "editor-menu-paste-plain",
                IconName::ClipboardType,
                "Paste as plain text",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.paste_clipboard(crate::text_area::PasteMode::PlainText, cx);
                    });
                }),
                cx,
            ))
            .child(self.editor_menu_divider())
            .child(self.editor_menu_item(
                "editor-menu-select-all",
                IconName::SquareDashed,
                "Select all",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, TextArea::select_all_text);
                }),
                cx,
            ));
        card
    }

    fn render_editor_spellcheck_items(
        &self,
        mut card: gpui::Stateful<gpui::Div>,
        misspelling: &Misspelling,
        suggestions: &[String],
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if suggestions.is_empty() {
            card = card.child(self.editor_menu_item(
                "editor-menu-spelling-none",
                IconName::Info,
                "No suggestions",
                MenuItemState::Disabled,
                SubmenuDismiss::Close,
                cx.listener(|_this, _event, _window, _cx| {}),
                cx,
            ));
        }
        for (index, suggestion) in suggestions.iter().enumerate() {
            let range = misspelling.range.clone();
            let replacement = suggestion.clone();
            card = card.child(self.editor_menu_item(
                SharedString::from(format!("editor-menu-spelling-{index}")),
                IconName::Check,
                suggestion.clone(),
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(move |this, _event, _window, cx| {
                    let range = range.clone();
                    let replacement = replacement.clone();
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.replace_text_at(range, &replacement, cx);
                    });
                }),
                cx,
            ));
        }
        let word = misspelling.word.clone();
        card.child(self.editor_menu_item(
            "editor-menu-add-to-dictionary",
            IconName::Bookmark,
            format!("Add \"{word}\" to dictionary"),
            MenuItemState::Enabled,
            SubmenuDismiss::Close,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.pending_focus = Some(FocusTarget::Editor);
                this.add_spellcheck_word(word.clone(), cx);
            }),
            cx,
        ))
    }

    /// Actions offered at the top of the menu while a block of table cells
    /// is selected.
    fn render_editor_table_selection_items(
        &self,
        mut card: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let items = [
            (
                "editor-menu-clear-cells",
                IconName::SquareDashed,
                "Clear cells",
                painit_core::text::TableCommand::CellClear,
            ),
            (
                "editor-menu-delete-rows",
                IconName::Trash2,
                "Delete rows",
                painit_core::text::TableCommand::RowDelete,
            ),
            (
                "editor-menu-delete-columns",
                IconName::Trash2,
                "Delete columns",
                painit_core::text::TableCommand::ColDelete,
            ),
        ];
        for (id, glyph, label, command) in items {
            let state = if self.editor.read(cx).table_command_applies(command) {
                MenuItemState::Enabled
            } else {
                MenuItemState::Disabled
            };
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                state,
                SubmenuDismiss::Close,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.table_command(command, cx);
                    });
                }),
                cx,
            ));
        }
        card
    }

    fn render_editor_link_items(
        &self,
        mut card: gpui::Stateful<gpui::Div>,
        target: &str,
        link: LinkActionContext,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let open_icon = if link == LinkActionContext::External {
            IconName::ExternalLink
        } else {
            IconName::Link
        };
        let open_target = target.to_owned();
        card = card.child(self.editor_menu_item(
            "editor-menu-open-link",
            open_icon,
            "Open link",
            MenuItemState::Enabled,
            SubmenuDismiss::Close,
            cx.listener(move |this, _event, _window, cx| {
                this.overlay = Overlay::None;
                this.open_link(open_target.clone(), cx);
            }),
            cx,
        ));
        if link == LinkActionContext::Internal {
            let right_target = target.to_owned();
            card = card.child(self.editor_menu_item(
                "editor-menu-open-link-right",
                IconName::ExternalLink,
                "Open link to the right",
                MenuItemState::Enabled,
                SubmenuDismiss::Close,
                cx.listener(move |this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.open_link_to_right(right_target.clone(), cx);
                }),
                cx,
            ));
        }
        let copy_target = target.to_owned();
        card.child(self.editor_menu_item(
            "editor-menu-copy-link",
            IconName::Copy,
            "Copy link",
            MenuItemState::Enabled,
            SubmenuDismiss::Close,
            cx.listener(move |this, _event, _window, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_target.clone()));
                this.overlay = Overlay::None;
                this.pending_focus = Some(FocusTarget::Editor);
                cx.notify();
            }),
            cx,
        ))
    }

    fn render_editor_submenu(
        &self,
        kind: EditorSubmenu,
        selection: MenuItemState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match kind {
            EditorSubmenu::Format => self.render_format_submenu(selection, cx),
            EditorSubmenu::Paragraph => self.render_paragraph_submenu(cx),
            EditorSubmenu::Insert => self.render_insert_submenu(cx),
            EditorSubmenu::Table => self.render_table_submenu(cx),
        }
    }

    fn render_format_submenu(
        &self,
        selection: MenuItemState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut card = self.editor_menu_card("editor-submenu-format", EDITOR_SUBMENU_WIDTH);
        let toggles = [
            ("editor-format-bold", IconName::Bold, "Bold", "**"),
            ("editor-format-italic", IconName::Italic, "Italic", "*"),
            (
                "editor-format-strikethrough",
                IconName::Strikethrough,
                "Strikethrough",
                "~~",
            ),
            (
                "editor-format-highlight",
                IconName::Highlighter,
                "Highlight",
                "==",
            ),
            ("editor-format-code", IconName::Code, "Code", "`"),
            ("editor-format-math", IconName::Sigma, "Math", "$"),
            ("editor-format-comment", IconName::Percent, "Comment", "%%"),
        ];
        for (id, glyph, label, marker) in toggles {
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| editor.toggle_format(marker, cx));
                }),
                cx,
            ));
        }
        card.child(self.editor_menu_divider())
            .child(self.editor_menu_item(
                "editor-format-clear",
                IconName::RemoveFormatting,
                "Clear formatting",
                selection,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, TextArea::clear_formatting);
                }),
                cx,
            ))
            .into_any_element()
    }

    fn render_paragraph_submenu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut card = self.editor_menu_card("editor-submenu-paragraph", EDITOR_SUBMENU_WIDTH);
        let prefixes = [
            (
                "editor-paragraph-bullet",
                IconName::List,
                "Bullet list",
                painit_core::text::LinePrefix::Bullet,
            ),
            (
                "editor-paragraph-numbered",
                IconName::ListOrdered,
                "Numbered list",
                painit_core::text::LinePrefix::Ordered,
            ),
        ];
        for (id, glyph, label, prefix) in prefixes {
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.toggle_line_prefix(prefix, cx);
                    });
                }),
                cx,
            ));
        }
        card = card
            .child(self.editor_menu_item(
                "editor-paragraph-task",
                IconName::ListTodo,
                "Task list",
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, TextArea::toggle_checklist);
                }),
                cx,
            ))
            .child(self.editor_menu_divider());
        let headings = [
            ("editor-paragraph-h1", IconName::Heading1, "Heading 1", 1_u8),
            ("editor-paragraph-h2", IconName::Heading2, "Heading 2", 2_u8),
            ("editor-paragraph-h3", IconName::Heading3, "Heading 3", 3_u8),
            ("editor-paragraph-h4", IconName::Heading4, "Heading 4", 4_u8),
            ("editor-paragraph-h5", IconName::Heading5, "Heading 5", 5_u8),
            ("editor-paragraph-h6", IconName::Heading6, "Heading 6", 6_u8),
        ];
        for (id, glyph, label, level) in headings {
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| editor.set_heading(level, cx));
                }),
                cx,
            ));
        }
        card = card.child(self.editor_menu_item(
            "editor-paragraph-body",
            IconName::FileText,
            "Body",
            MenuItemState::Enabled,
            SubmenuDismiss::Keep,
            cx.listener(|this, _event, _window, cx| {
                this.run_editor_menu_action(cx, |editor, cx| editor.set_heading(0, cx));
            }),
            cx,
        ));
        card.child(self.editor_menu_divider())
            .child(self.editor_menu_item(
                "editor-paragraph-quote",
                IconName::Quote,
                "Quote",
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.toggle_line_prefix(painit_core::text::LinePrefix::Quote, cx);
                    });
                }),
                cx,
            ))
            .into_any_element()
    }

    fn render_insert_submenu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut card = self.editor_menu_card("editor-submenu-insert", EDITOR_SUBMENU_WIDTH);
        card = card.child(self.editor_menu_item(
            "editor-insert-footnote",
            IconName::Superscript,
            "Footnote",
            MenuItemState::Enabled,
            SubmenuDismiss::Keep,
            cx.listener(|this, _event, _window, cx| {
                this.run_editor_menu_action(cx, |editor, cx| {
                    editor.insert_block(painit_core::text::BlockInsert::Footnote, cx);
                });
            }),
            cx,
        ));
        card = card.child(self.editor_menu_item(
            "editor-insert-table",
            IconName::Table,
            "Table",
            MenuItemState::Enabled,
            SubmenuDismiss::Keep,
            cx.listener(|this, _event, _window, cx| {
                this.run_editor_menu_action(cx, TextArea::insert_table);
            }),
            cx,
        ));
        let blocks = [
            (
                "editor-insert-callout",
                IconName::Info,
                "Callout",
                painit_core::text::BlockInsert::Callout,
            ),
            (
                "editor-insert-rule",
                IconName::Minus,
                "Horizontal rule",
                painit_core::text::BlockInsert::HorizontalRule,
            ),
            (
                "editor-insert-codeblock",
                IconName::SquareCode,
                "Code block",
                painit_core::text::BlockInsert::CodeBlock,
            ),
            (
                "editor-insert-mathblock",
                IconName::Sigma,
                "Math block",
                painit_core::text::BlockInsert::MathBlock,
            ),
            (
                "editor-insert-tag",
                IconName::Hash,
                "Tag",
                painit_core::text::BlockInsert::Tag,
            ),
        ];
        for (id, glyph, label, kind) in blocks {
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| editor.insert_block(kind, cx));
                }),
                cx,
            ));
        }
        card = card.child(self.editor_menu_item(
            "editor-insert-embed",
            IconName::Link,
            "Embed",
            MenuItemState::Enabled,
            SubmenuDismiss::Keep,
            cx.listener(|this, _event, _window, cx| {
                this.run_editor_menu_action(cx, |editor, cx| {
                    editor.insert_link(painit_core::text::LinkSyntax::Embed, cx);
                });
            }),
            cx,
        ));
        card.into_any_element()
    }

    fn render_table_submenu(&self, cx: &mut Context<Self>) -> AnyElement {
        let block = self.editor.read(cx).has_table_cell_selection();
        let cell_items = [TableMenuItem {
            id: "editor-table-cell-clear",
            glyph: IconName::SquareDashed,
            label: "Clear cells",
            command: painit_core::text::TableCommand::CellClear,
        }];
        let row_items = [
            TableMenuItem {
                id: "editor-table-row-before",
                glyph: IconName::ArrowUp,
                label: "Add row above",
                command: painit_core::text::TableCommand::RowBefore,
            },
            TableMenuItem {
                id: "editor-table-row-after",
                glyph: IconName::ArrowDown,
                label: "Add row below",
                command: painit_core::text::TableCommand::RowAfter,
            },
            TableMenuItem {
                id: "editor-table-row-up",
                glyph: IconName::ArrowUp,
                label: "Move row up",
                command: painit_core::text::TableCommand::RowUp,
            },
            TableMenuItem {
                id: "editor-table-row-down",
                glyph: IconName::ArrowDown,
                label: "Move row down",
                command: painit_core::text::TableCommand::RowDown,
            },
            TableMenuItem {
                id: "editor-table-row-copy",
                glyph: IconName::Copy,
                label: "Duplicate row",
                command: painit_core::text::TableCommand::RowCopy,
            },
            TableMenuItem {
                id: "editor-table-row-delete",
                glyph: IconName::Trash2,
                label: if block { "Delete rows" } else { "Delete row" },
                command: painit_core::text::TableCommand::RowDelete,
            },
        ];
        let column_items = [
            TableMenuItem {
                id: "editor-table-column-before",
                glyph: IconName::ArrowLeft,
                label: "Add column left",
                command: painit_core::text::TableCommand::ColBefore,
            },
            TableMenuItem {
                id: "editor-table-column-after",
                glyph: IconName::ArrowRight,
                label: "Add column right",
                command: painit_core::text::TableCommand::ColAfter,
            },
            TableMenuItem {
                id: "editor-table-column-left",
                glyph: IconName::ArrowLeft,
                label: "Move column left",
                command: painit_core::text::TableCommand::ColLeft,
            },
            TableMenuItem {
                id: "editor-table-column-right",
                glyph: IconName::ArrowRight,
                label: "Move column right",
                command: painit_core::text::TableCommand::ColRight,
            },
            TableMenuItem {
                id: "editor-table-column-copy",
                glyph: IconName::Copy,
                label: "Duplicate column",
                command: painit_core::text::TableCommand::ColCopy,
            },
            TableMenuItem {
                id: "editor-table-column-delete",
                glyph: IconName::Trash2,
                label: if block {
                    "Delete columns"
                } else {
                    "Delete column"
                },
                command: painit_core::text::TableCommand::ColDelete,
            },
        ];
        let align_items = [
            TableMenuItem {
                id: "editor-table-align-left",
                glyph: IconName::AlignLeft,
                label: "Align left",
                command: painit_core::text::TableCommand::AlignLeft,
            },
            TableMenuItem {
                id: "editor-table-align-center",
                glyph: IconName::AlignCenter,
                label: "Align center",
                command: painit_core::text::TableCommand::AlignCenter,
            },
            TableMenuItem {
                id: "editor-table-align-right",
                glyph: IconName::AlignRight,
                label: "Align right",
                command: painit_core::text::TableCommand::AlignRight,
            },
        ];
        let mut card = self.editor_menu_card("editor-submenu-table", EDITOR_SUBMENU_WIDTH);
        card = self.render_table_menu_group(card, &cell_items, cx);
        card = card.child(self.editor_menu_divider());
        card = self.render_table_menu_group(card, &row_items, cx);
        card = card.child(self.editor_menu_divider());
        card = self.render_table_menu_group(card, &column_items, cx);
        card = card.child(self.editor_menu_divider());
        card = self.render_table_menu_group(card, &align_items, cx);
        card.into_any_element()
    }

    fn render_table_menu_group(
        &self,
        mut card: gpui::Stateful<gpui::Div>,
        items: &[TableMenuItem],
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        for item in items {
            let state = if self.editor.read(cx).table_command_applies(item.command) {
                MenuItemState::Enabled
            } else {
                MenuItemState::Disabled
            };
            let id = item.id;
            let glyph = item.glyph;
            let label = item.label;
            let command = item.command;
            card = card.child(self.editor_menu_item(
                id,
                glyph,
                label,
                state,
                SubmenuDismiss::Keep,
                cx.listener(move |this, _event, _window, cx| {
                    this.run_editor_menu_action(cx, |editor, cx| {
                        editor.table_command(command, cx);
                    });
                }),
                cx,
            ));
        }
        card
    }

    /// Builds the compact reading-view context menu.
    pub(super) fn render_preview_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut card = self.editor_menu_card("preview-menu-card", PREVIEW_MENU_WIDTH);
        card = card
            .child(self.editor_menu_item(
                "preview-menu-edit",
                IconName::Pencil,
                "Switch to Editing view",
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    if let Some(tab) = this.session.workspace().focused_tab().map(Tab::id)
                        && let Some(tab) = this.session.workspace_mut().tab_mut(tab)
                    {
                        tab.set_view(ViewMode::Source);
                    }
                    this.pending_focus = Some(FocusTarget::Editor);
                    cx.notify();
                }),
                cx,
            ))
            .child(self.editor_menu_item(
                "preview-menu-find",
                IconName::Search,
                "Find in note",
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    this.overlay = Overlay::None;
                    this.open_find(FindFocus::Find, cx);
                }),
                cx,
            ))
            .child(self.editor_menu_divider())
            .child(self.editor_menu_item(
                "preview-menu-copy",
                IconName::Copy,
                "Copy note Markdown",
                MenuItemState::Enabled,
                SubmenuDismiss::Keep,
                cx.listener(|this, _event, _window, cx| {
                    if let Some(note) = this.session.active_note().cloned()
                        && let Some(content) =
                            this.session.note_content(&note).map(ToOwned::to_owned)
                    {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(content));
                        this.status = "Copied note Markdown".to_owned();
                    }
                    this.overlay = Overlay::None;
                    this.pending_focus = Some(FocusTarget::Workspace);
                    cx.notify();
                }),
                cx,
            ));
        card.into_any_element()
    }

    fn editor_menu_card(&self, id: impl Into<ElementId>, width: f32) -> gpui::Stateful<gpui::Div> {
        let theme = self.theme;
        div()
            .id(id)
            .flex()
            .flex_col()
            .w(px(width))
            .p(px(MENU_CARD_PADDING))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
    }

    fn editor_menu_divider(&self) -> AnyElement {
        div()
            .h(px(MENU_DIVIDER_HEIGHT))
            .flex()
            .items_center()
            .child(div().w_full().h(px(1.0)).bg(self.theme.divider))
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "menu row helper mirrors the GPUI element builder it wraps"
    )]
    fn editor_menu_item(
        &self,
        id: impl Into<ElementId>,
        glyph: IconName,
        label: impl Into<SharedString>,
        state: MenuItemState,
        dismiss: SubmenuDismiss,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id: ElementId = id.into();
        let debug_selector = match &id {
            ElementId::Name(name) => Some(name.clone()),
            _ => None,
        };
        let theme = self.theme;
        let enabled = matches!(state, MenuItemState::Enabled);
        let (text_color, icon_color) = if enabled {
            (theme.foreground, theme.muted)
        } else {
            (theme.faint, theme.faint)
        };
        let mut row = div()
            .id(id)
            .h(px(MENU_ROW_HEIGHT))
            .px(px(MENU_ITEM_PADDING_X))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(text_color)
            .child(icon(glyph, MENU_ICON_SIZE, icon_color))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.into()),
            );
        if let Some(name) = debug_selector {
            row = row.debug_selector(move || name.to_string());
        }
        if !enabled {
            return row.into_any_element();
        }
        let mut row = row
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(on_click);
        if matches!(dismiss, SubmenuDismiss::Close) {
            row = row.on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                if *hovered {
                    this.close_editor_submenu(cx);
                }
            }));
        }
        row.into_any_element()
    }

    fn editor_submenu_trigger(
        &self,
        id: impl Into<ElementId>,
        glyph: IconName,
        label: impl Into<SharedString>,
        target: EditorSubmenu,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let active = matches!(
            &self.overlay,
            Overlay::EditorMenu {
                submenu: Some(open),
                ..
            } if *open == target
        );
        div()
            .id(id)
            .h(px(MENU_ROW_HEIGHT))
            .px(px(MENU_ITEM_PADDING_X))
            .rounded(px(RADIUS_S))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.foreground)
            .when(active, |row| row.bg(theme.hover))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                if *hovered {
                    this.open_editor_submenu(target, cx);
                }
            }))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.toggle_editor_submenu(target, cx);
            }))
            .child(icon(glyph, MENU_ICON_SIZE, theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(label.into()),
            )
            .child(icon(IconName::ChevronRight, MENU_CHEVRON_SIZE, theme.faint))
            .into_any_element()
    }

    fn open_editor_submenu(&mut self, target: EditorSubmenu, cx: &mut Context<Self>) {
        if let Overlay::EditorMenu { submenu, .. } = &mut self.overlay
            && *submenu != Some(target)
        {
            *submenu = Some(target);
            cx.notify();
        }
    }

    fn toggle_editor_submenu(&mut self, target: EditorSubmenu, cx: &mut Context<Self>) {
        if let Overlay::EditorMenu { submenu, .. } = &mut self.overlay {
            *submenu = if *submenu == Some(target) {
                None
            } else {
                Some(target)
            };
            cx.notify();
        }
    }

    fn close_editor_submenu(&mut self, cx: &mut Context<Self>) {
        if let Overlay::EditorMenu { submenu, .. } = &mut self.overlay
            && submenu.take().is_some()
        {
            cx.notify();
        }
    }

    /// Closes the menu, restores editor focus, and runs one editor edit.
    fn run_editor_menu_action(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&mut TextArea, &mut Context<TextArea>),
    ) {
        self.overlay = Overlay::None;
        self.pending_focus = Some(FocusTarget::Editor);
        self.editor.update(cx, |editor, cx| action(editor, cx));
        cx.notify();
    }
}
