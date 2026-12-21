//! Catalog editor formatting commands and their `TextArea` operations.
//!
//! `painit_core::commands` owns the Obsidian command ids and names;
//! `painit_core::text` owns the byte-level edits. This module maps the ids the
//! desktop shell implements onto the matching editor operations so the Command
//! Palette and hotkeys use one source of truth.

use painit_core::markdown::HighlightColor;
use painit_core::text::{
    BlockInsert, IndentDirection, LineDirection, LinePrefix, LinkSyntax, TableCommand,
};

use crate::text_area::TextArea;

/// One implemented editor catalog command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::redundant_pub_crate,
    reason = "re-exported crate-wide from the workspace view module"
)]
pub(crate) enum EditorCommand {
    /// Wrap or unwrap every selection in a Markdown marker.
    ToggleWrap(&'static str),
    /// Toggle `==highlight==`, optionally recolouring it.
    ToggleHighlight(Option<HighlightColor>),
    /// `editor:clear-formatting`.
    ClearFormatting,
    /// `editor:set-heading` cycling body and levels 1-6.
    ToggleHeading,
    /// `editor:set-heading-<n>`; 0 removes the heading.
    SetHeading(u8),
    /// Bullet, numbered-list, or blockquote prefix.
    LinePrefix(LinePrefix),
    /// `editor:toggle-checklist-status`.
    ToggleChecklist,
    /// `editor:cycle-list-checklist`.
    CycleChecklist,
    /// Insert a block at the primary caret.
    InsertBlock(BlockInsert),
    /// `editor:insert-table`.
    InsertTable,
    /// Insert one of the three link shapes.
    InsertLink(LinkSyntax),
    /// `editor:indent-list` or `editor:unindent-list`.
    Indent(IndentDirection),
    /// `editor:swap-line-up` or `editor:swap-line-down`.
    SwapLines(LineDirection),
    /// `editor:delete-paragraph`.
    DeleteParagraph,
    /// `editor:add-cursor-above`.
    AddCursorAbove,
    /// `editor:add-cursor-below`.
    AddCursorBelow,
    /// One of the pipe-table commands.
    Table(TableCommand),
}

impl EditorCommand {
    /// Applies the command to the editor at its current selections.
    pub(crate) fn apply(self, editor: &mut TextArea, cx: &mut gpui::Context<TextArea>) {
        match self {
            Self::ToggleWrap(marker) => editor.toggle_format(marker, cx),
            Self::ToggleHighlight(color) => editor.toggle_highlight(color, cx),
            Self::ClearFormatting => editor.clear_formatting(cx),
            Self::ToggleHeading => editor.toggle_heading(cx),
            Self::SetHeading(level) => editor.set_heading(level, cx),
            Self::LinePrefix(kind) => editor.toggle_line_prefix(kind, cx),
            Self::ToggleChecklist => editor.toggle_checklist(cx),
            Self::CycleChecklist => editor.cycle_checklist(cx),
            Self::InsertBlock(kind) => editor.insert_block(kind, cx),
            Self::InsertTable => editor.insert_table(cx),
            Self::InsertLink(kind) => editor.insert_link(kind, cx),
            Self::Indent(direction) => editor.indent_lines(direction, cx),
            Self::SwapLines(direction) => editor.swap_lines(direction, cx),
            Self::DeleteParagraph => editor.delete_paragraph(cx),
            Self::AddCursorAbove => editor.add_cursor_above(cx),
            Self::AddCursorBelow => editor.add_cursor_below(cx),
            Self::Table(command) => {
                editor.table_command(command, cx);
            }
        }
    }
}

/// Returns the editor command an Obsidian command id names, if implemented.
#[allow(
    clippy::redundant_pub_crate,
    reason = "re-exported crate-wide from the workspace view module"
)]
pub(crate) fn editor_command_for(id: &str) -> Option<EditorCommand> {
    if id == "editor:table-row-duplicate" {
        return Some(EditorCommand::Table(TableCommand::RowCopy));
    }
    if id == "editor:table-col-duplicate" {
        return Some(EditorCommand::Table(TableCommand::ColCopy));
    }
    if let Some(command) = TableCommand::from_id(id) {
        return Some(EditorCommand::Table(command));
    }
    if let Some(kind) = BlockInsert::from_id(id) {
        return Some(EditorCommand::InsertBlock(kind));
    }
    Some(match id {
        "editor:toggle-bold" => EditorCommand::ToggleWrap("**"),
        "editor:toggle-italics" => EditorCommand::ToggleWrap("*"),
        "editor:toggle-strikethrough" => EditorCommand::ToggleWrap("~~"),
        "editor:toggle-highlight" => EditorCommand::ToggleHighlight(None),
        "editor:toggle-highlight-red" => EditorCommand::ToggleHighlight(Some(HighlightColor::Red)),
        "editor:toggle-highlight-orange" => {
            EditorCommand::ToggleHighlight(Some(HighlightColor::Orange))
        }
        "editor:toggle-highlight-yellow" => {
            EditorCommand::ToggleHighlight(Some(HighlightColor::Yellow))
        }
        "editor:toggle-highlight-green" => {
            EditorCommand::ToggleHighlight(Some(HighlightColor::Green))
        }
        "editor:toggle-highlight-blue" => {
            EditorCommand::ToggleHighlight(Some(HighlightColor::Blue))
        }
        "editor:toggle-highlight-purple" => {
            EditorCommand::ToggleHighlight(Some(HighlightColor::Purple))
        }
        "editor:toggle-code" => EditorCommand::ToggleWrap("`"),
        "editor:toggle-inline-math" => EditorCommand::ToggleWrap("$"),
        "editor:toggle-blockquote" => EditorCommand::LinePrefix(LinePrefix::Quote),
        "editor:toggle-comments" => EditorCommand::ToggleWrap("%%"),
        "editor:clear-formatting" => EditorCommand::ClearFormatting,
        "editor:toggle-bullet-list" => EditorCommand::LinePrefix(LinePrefix::Bullet),
        "editor:toggle-numbered-list" => EditorCommand::LinePrefix(LinePrefix::Ordered),
        "editor:toggle-checklist-status" => EditorCommand::ToggleChecklist,
        "editor:cycle-list-checklist" => EditorCommand::CycleChecklist,
        "editor:set-heading" => EditorCommand::ToggleHeading,
        "editor:set-heading-0" => EditorCommand::SetHeading(0),
        "editor:set-heading-1" => EditorCommand::SetHeading(1),
        "editor:set-heading-2" => EditorCommand::SetHeading(2),
        "editor:set-heading-3" => EditorCommand::SetHeading(3),
        "editor:set-heading-4" => EditorCommand::SetHeading(4),
        "editor:set-heading-5" => EditorCommand::SetHeading(5),
        "editor:set-heading-6" => EditorCommand::SetHeading(6),
        "editor:insert-table" => EditorCommand::InsertTable,
        "editor:insert-wikilink" => EditorCommand::InsertLink(LinkSyntax::Wikilink),
        "editor:insert-embed" => EditorCommand::InsertLink(LinkSyntax::Embed),
        "editor:insert-link" => EditorCommand::InsertLink(LinkSyntax::Markdown),
        "editor:indent-list" => EditorCommand::Indent(IndentDirection::Indent),
        "editor:unindent-list" => EditorCommand::Indent(IndentDirection::Outdent),
        "editor:swap-line-up" => EditorCommand::SwapLines(LineDirection::Up),
        "editor:swap-line-down" => EditorCommand::SwapLines(LineDirection::Down),
        "editor:delete-paragraph" => EditorCommand::DeleteParagraph,
        "editor:add-cursor-above" => EditorCommand::AddCursorAbove,
        "editor:add-cursor-below" => EditorCommand::AddCursorBelow,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{EditorCommand, editor_command_for};
    use painit_core::markdown::HighlightColor;
    use painit_core::text::{
        BlockInsert, IndentDirection, LineDirection, LinePrefix, LinkSyntax, TableCommand,
    };

    #[test]
    #[allow(
        clippy::cognitive_complexity,
        reason = "a flat table of assertions over the command id mapping"
    )]
    fn formatting_and_insert_commands_map_to_editor_operations() {
        assert_eq!(
            editor_command_for("editor:toggle-bold"),
            Some(EditorCommand::ToggleWrap("**"))
        );
        assert_eq!(
            editor_command_for("editor:toggle-italics"),
            Some(EditorCommand::ToggleWrap("*"))
        );
        assert_eq!(
            editor_command_for("editor:toggle-strikethrough"),
            Some(EditorCommand::ToggleWrap("~~"))
        );
        assert_eq!(
            editor_command_for("editor:toggle-highlight"),
            Some(EditorCommand::ToggleHighlight(None))
        );
        assert_eq!(
            editor_command_for("editor:toggle-highlight-purple"),
            Some(EditorCommand::ToggleHighlight(Some(HighlightColor::Purple)))
        );
        assert_eq!(
            editor_command_for("editor:toggle-code"),
            Some(EditorCommand::ToggleWrap("`"))
        );
        assert_eq!(
            editor_command_for("editor:toggle-inline-math"),
            Some(EditorCommand::ToggleWrap("$"))
        );
        assert_eq!(
            editor_command_for("editor:toggle-blockquote"),
            Some(EditorCommand::LinePrefix(LinePrefix::Quote))
        );
        assert_eq!(
            editor_command_for("editor:toggle-comments"),
            Some(EditorCommand::ToggleWrap("%%"))
        );
        assert_eq!(
            editor_command_for("editor:clear-formatting"),
            Some(EditorCommand::ClearFormatting)
        );
        assert_eq!(
            editor_command_for("editor:toggle-bullet-list"),
            Some(EditorCommand::LinePrefix(LinePrefix::Bullet))
        );
        assert_eq!(
            editor_command_for("editor:toggle-numbered-list"),
            Some(EditorCommand::LinePrefix(LinePrefix::Ordered))
        );
        assert_eq!(
            editor_command_for("editor:cycle-list-checklist"),
            Some(EditorCommand::CycleChecklist)
        );
        assert_eq!(
            editor_command_for("editor:insert-callout"),
            Some(EditorCommand::InsertBlock(BlockInsert::Callout))
        );
        assert_eq!(
            editor_command_for("editor:insert-tag"),
            Some(EditorCommand::InsertBlock(BlockInsert::Tag))
        );
        assert_eq!(
            editor_command_for("editor:insert-wikilink"),
            Some(EditorCommand::InsertLink(LinkSyntax::Wikilink))
        );
        assert_eq!(
            editor_command_for("editor:insert-embed"),
            Some(EditorCommand::InsertLink(LinkSyntax::Embed))
        );
        assert_eq!(
            editor_command_for("editor:insert-link"),
            Some(EditorCommand::InsertLink(LinkSyntax::Markdown))
        );
        assert_eq!(
            editor_command_for("editor:indent-list"),
            Some(EditorCommand::Indent(IndentDirection::Indent))
        );
        assert_eq!(
            editor_command_for("editor:unindent-list"),
            Some(EditorCommand::Indent(IndentDirection::Outdent))
        );
        assert_eq!(
            editor_command_for("editor:swap-line-up"),
            Some(EditorCommand::SwapLines(LineDirection::Up))
        );
        assert_eq!(
            editor_command_for("editor:swap-line-down"),
            Some(EditorCommand::SwapLines(LineDirection::Down))
        );
        assert_eq!(
            editor_command_for("editor:delete-paragraph"),
            Some(EditorCommand::DeleteParagraph)
        );
        assert_eq!(
            editor_command_for("editor:add-cursor-above"),
            Some(EditorCommand::AddCursorAbove)
        );
        assert_eq!(
            editor_command_for("editor:add-cursor-below"),
            Some(EditorCommand::AddCursorBelow)
        );
        assert_eq!(
            editor_command_for("editor:insert-table"),
            Some(EditorCommand::InsertTable)
        );
        assert_eq!(
            editor_command_for("editor:table-row-after"),
            Some(EditorCommand::Table(TableCommand::RowAfter))
        );
    }

    #[test]
    fn heading_commands_cover_every_level_and_the_toggle() {
        assert_eq!(
            editor_command_for("editor:set-heading"),
            Some(EditorCommand::ToggleHeading)
        );
        for level in 0..=6 {
            let id = format!("editor:set-heading-{level}");
            assert_eq!(
                editor_command_for(&id),
                Some(EditorCommand::SetHeading(level))
            );
        }
    }

    #[test]
    fn commands_without_an_editor_operation_stay_unmapped() {
        assert_eq!(editor_command_for("editor:save-file"), None);
        assert_eq!(editor_command_for("editor:follow-link"), None);
        assert_eq!(editor_command_for("unknown:command"), None);
    }
}
