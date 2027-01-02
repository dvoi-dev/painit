//! Live Preview block widgets: Mermaid diagrams, display math, media embeds,
//! callouts and tables drawn in place of their source when the caret is
//! elsewhere.
//!
//! The editor builds a widget list for every line and shapes the source in
//! Source mode and the widgets in Live Preview. painit paints editor rows by
//! hand, so this module supplies the other half: a source scan that finds the
//! blocks that render as widgets, a row layout that collapses a block to one
//! row of the widget's height, and an element for each widget. The text area
//! paints the rows and lets GPUI paint the widget children above them.
//!
//! The scan matches the block widget set: ```` ```mermaid ```` and
//! ```` ```math ```` fences, `$$…$$` display math, a lone `![[…]]` or
//! `![…](…)` image/embed, a `> [!type]` callout, and a pipe table. A block is
//! a widget only while the caret is outside it: the line holding the caret
//! always shows its source. A pipe table is the exception: it stays a table
//! while the caret is inside it, and the active cell is edited in place.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "Geometry is f64 or usize from layout engines and CSS pixels; GPUI takes f32 \
              device pixels, and every height and width here is non-negative and bounded"
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{AnyElement, IntoElement, ParentElement, Pixels, SharedString, Styled, Window, div, px};
use painit_core::callouts::CalloutRegistry;
use painit_core::strip_markdown_extension;

use crate::editor_lines::{Lines, Splice};
use crate::editor_preview::{fence_end, fence_open};
use crate::media::{self, MediaKind};
use crate::preview::{self, EmbedResolver, LinkHandler, LinkHoverHandler, ParsedMarkdown, render};
use crate::theme::{FONT_TEXT, LINE_HEIGHT_NORMAL, Theme};

/// Room above and below a widget, in pixels.
pub(crate) const WIDGET_MARGIN: f32 = 8.0;

/// What kind of block a widget draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WidgetKind {
    /// A ```` ```mermaid ```` fence.
    Mermaid,
    /// Display math: `$$…$$` or a ```` ```math ```` fence.
    Math,
    /// A pipe table.
    Table,
    /// A `> [!type]` callout.
    Callout,
    /// An image, audio, video, PDF or note embed on its own line.
    Media,
}

/// One block that Live Preview can draw instead of its source.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Widget {
    /// First source line the block covers.
    pub start: usize,
    /// Last source line the block covers, inclusive.
    pub end: usize,
    /// What to draw.
    pub kind: WidgetKind,
    /// The fence body for Mermaid and math, the whole block otherwise.
    pub source: Rc<str>,
    /// The parsed form of [`Self::source`], shared with the block it came from
    /// so drawing the widget again does not parse it again.
    parsed: ParsedSource,
    /// The caret and selection in an active table, in bytes of [`Self::source`].
    pub editing: Option<TableCaret>,
}

/// The parsed form of one block's source.
///
/// A frame that changes what is shown rebuilds the widget list, and every
/// widget's element parses its source to draw it. Keeping the parse with the
/// block makes both free: the block rescans only where the note changed, and
/// a widget built from it reuses the same parse.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedSource(Rc<RefCell<ParsedCell>>);

#[derive(Debug, Default)]
struct ParsedCell {
    /// The Callout Studio registry the cached parse was made with, kept by
    /// identity: the editor swaps the whole `Arc` when the definitions change.
    callouts: Option<Arc<CalloutRegistry>>,
    parsed: Option<Rc<ParsedMarkdown>>,
    /// How many times this source has been parsed, for tests.
    #[cfg(test)]
    parses: usize,
}

impl ParsedSource {
    /// The parsed form of `source` for `callouts`, parsed the first time it
    /// is asked for and again only when `callouts` is another registry.
    fn parse(&self, source: &str, callouts: Option<&Arc<CalloutRegistry>>) -> Rc<ParsedMarkdown> {
        if let Some(parsed) = self.cached(callouts) {
            return parsed;
        }
        let parsed = Rc::new(callouts.map_or_else(
            || preview::parse_markdown(source),
            |registry| preview::parse_markdown_with_callouts(source, Arc::clone(registry)),
        ));
        let mut cell = self.0.borrow_mut();
        #[cfg(test)]
        {
            cell.parses = cell.parses.saturating_add(1);
        }
        cell.callouts = callouts.cloned();
        cell.parsed = Some(Rc::clone(&parsed));
        parsed
    }

    /// The parse already made for `callouts`, if there is one.
    fn cached(&self, callouts: Option<&Arc<CalloutRegistry>>) -> Option<Rc<ParsedMarkdown>> {
        let cell = self.0.borrow();
        let parsed = cell.parsed.as_ref()?;
        let same = match (&cell.callouts, callouts) {
            (None, None) => true,
            (Some(cached), Some(current)) => Arc::ptr_eq(cached, current),
            _ => false,
        };
        same.then(|| Rc::clone(parsed))
    }

    /// How many times this source has been parsed, for tests.
    #[cfg(test)]
    pub(crate) fn parses(&self) -> usize {
        self.0.borrow().parses
    }
}

/// A cached parse is not part of what a widget draws.
impl PartialEq for ParsedSource {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Caret and selection inside an editable table widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableCaret {
    /// Caret byte offset within the widget source.
    pub cursor: usize,
    /// Selection byte range within the widget source, if any.
    pub selection: Option<Range<usize>>,
    /// The rectangular block of cells selected like a spreadsheet, if any.
    pub cell_selection: Option<painit_core::text::table::CellRange>,
    /// Whether the editor has focus and should draw the caret.
    pub focused: bool,
}

/// One rendered table column, relative to the widget's content origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TableColumnGeometry {
    /// Left edge including the outer border.
    pub x: f32,
    /// Width including cell padding.
    pub width: f32,
}

/// One rendered table row, relative to the widget's content origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TableRowGeometry {
    /// Top edge of the row.
    pub top: f32,
    /// Row height including cell padding.
    pub height: f32,
}

/// Where a rendered pipe table's cells sit, for clicks and the cell editor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableGeometry {
    /// Columns from left to right.
    pub columns: Vec<TableColumnGeometry>,
    /// Header row first, then body rows.
    pub rows: Vec<TableRowGeometry>,
    /// The widget's height, matching the rendered table's flex layout.
    pub height: Pixels,
}

impl TableGeometry {
    /// The cell holding `x`, `y`, relative to the widget's content origin.
    #[must_use]
    pub(crate) fn locate(&self, x: Pixels, y: Pixels) -> Option<(usize, usize)> {
        if self.columns.is_empty() || self.rows.is_empty() {
            return None;
        }
        let x = f32::from(x.max(px(0.0)));
        let y = f32::from(y.max(px(0.0)));
        let row = self
            .rows
            .iter()
            .position(|row| y < row.top + row.height)
            .unwrap_or_else(|| self.rows.len().saturating_sub(1));
        let col = self
            .columns
            .iter()
            .position(|column| x < column.x + column.width)
            .unwrap_or_else(|| self.columns.len().saturating_sub(1));
        Some((row, col))
    }

    /// The cell's text rectangle, inside its padding.
    #[must_use]
    pub(crate) fn cell_text_rect(
        &self,
        row: usize,
        col: usize,
    ) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        const CELL_PAD_X: f32 = 10.0;
        const CELL_PAD_Y: f32 = 6.0;
        let column = self.columns.get(col)?;
        let row = self.rows.get(row)?;
        // Inner cells draw their right border inside their width.
        let border = if col.saturating_add(1) < self.columns.len() {
            1.0
        } else {
            0.0
        };
        let width = CELL_PAD_X.mul_add(-2.0, column.width - border).max(1.0);
        let height = CELL_PAD_Y.mul_add(-2.0, row.height).max(1.0);
        Some((
            px(column.x + CELL_PAD_X),
            px(row.top + CELL_PAD_Y),
            px(width),
            px(height),
        ))
    }
}

/// One painted row: either a source line or a widget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Row {
    /// The source line this row starts at.
    pub line: usize,
    /// The widget this row draws, as an index into the frame's widget list.
    pub widget: Option<usize>,
    /// Top of the row relative to the text area.
    pub top: Pixels,
    /// The row's height.
    pub height: Pixels,
}

/// The rows of one frame and their total height.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Rows {
    /// Rows in document order.
    pub rows: Vec<Row>,
    /// Total height of every row.
    pub height: Pixels,
}

impl Rows {
    /// The row holding `line`, if it is visible.
    #[must_use]
    pub(crate) fn row_of_line(&self, line: usize) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.line == line && row.widget.is_none())
            .or_else(|| self.rows.iter().position(|row| row.line == line))
    }

    /// The row at `y` pixels from the top.
    #[must_use]
    pub(crate) fn row_at(&self, y: Pixels) -> Option<usize> {
        let y = y.max(px(0.0));
        self.rows
            .iter()
            .position(|row| row.top <= y && y < row.top + row.height.max(px(1.0)))
    }

    /// The row showing `line`, or the one that hides it.
    #[must_use]
    pub(crate) fn row_covering(&self, line: usize) -> Option<usize> {
        self.rows.iter().rposition(|row| row.line <= line)
    }
}

/// Finds the blocks that Live Preview draws, skipping any block that holds
/// `active_line` (its source is shown while the caret is in it). Pipe tables
/// stay widgets: the text area edits their active cell in place.
#[cfg(test)]
#[must_use]
pub(crate) fn detect(content: &str, active_line: usize) -> Vec<Widget> {
    let lines = Lines::new(content);
    let mut blocks = Blocks::default();
    blocks.update(
        &lines,
        Splice {
            first: 0,
            old_end: 0,
            new_end: lines.len(),
        },
    );
    blocks
        .widgets()
        .filter(|widget| {
            widget.kind == WidgetKind::Table || !(widget.start..=widget.end).contains(&active_line)
        })
        .collect()
}

/// A run of lines the scan takes as one, drawn or not.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    start: usize,
    end: usize,
    widget: Option<BlockWidget>,
}

/// What a block draws, with the parse of its source kept beside it so a new
/// widget from an unchanged block draws without parsing again.
#[derive(Debug, Clone)]
struct BlockWidget {
    kind: WidgetKind,
    source: Rc<str>,
    parsed: ParsedSource,
}

impl BlockWidget {
    fn new(kind: WidgetKind, source: Rc<str>) -> Self {
        Self {
            kind,
            source,
            parsed: ParsedSource::default(),
        }
    }
}

/// Two block widgets are the same when they draw the same thing; the parse
/// they carry is a cache, not part of what they are.
impl PartialEq for BlockWidget {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.source == other.source
    }
}

/// The blocks of a text, rescanned where an edit can change them.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Blocks {
    blocks: Vec<Block>,
    /// The `$$` line that waits for a closing one. There is at most one.
    open_math: Option<usize>,
}

impl Blocks {
    /// Every block Live Preview can draw, in line order.
    pub(crate) fn widgets(&self) -> impl Iterator<Item = Widget> + '_ {
        self.blocks.iter().filter_map(|block| {
            let widget = block.widget.as_ref()?;
            Some(Widget {
                start: block.start,
                end: block.end,
                kind: widget.kind,
                source: Rc::clone(&widget.source),
                parsed: widget.parsed.clone(),
                editing: None,
            })
        })
    }

    /// Takes over `change` to `lines`. Returns the lines scanned again and
    /// whether any block differs.
    pub(crate) fn update(&mut self, lines: &Lines, change: Splice) -> (Splice, bool) {
        let count = lines.len();
        // A table is known by the line below its first.
        let mut from = change.first.saturating_sub(1);
        let head = self.blocks.partition_point(|block| block.end < from);
        if let Some(block) = self.blocks.get(head) {
            from = from.min(block.start);
        }
        if let Some(open) = self.open_math
            && open < from
            && (change.first..change.new_end).any(|line| lines.get(line).contains("$$"))
        {
            from = open;
        }
        let head = self.blocks.partition_point(|block| block.end < from);
        let old_open = self.open_math;
        let mut open = old_open.filter(|open| *open < from);
        let mut found = Vec::new();
        let mut index = from;
        let mut done = count;
        let mut tail = self.blocks.len();
        while index < count {
            if index >= change.new_end {
                // The same line in the old text.
                let old = index + change.old_end - change.new_end;
                let next = self.blocks.partition_point(|block| block.start < old);
                if next == 0
                    || self
                        .blocks
                        .get(next - 1)
                        .is_none_or(|block| block.end < old)
                {
                    done = index;
                    tail = next;
                    break;
                }
            }
            let trimmed = lines.get(index).trim();
            if trimmed
                .strip_prefix("$$")
                .is_some_and(|rest| !rest.contains("$$"))
                && !(index + 1..count).any(|line| lines.get(line).contains("$$"))
            {
                open = Some(index);
            }
            if let Some((marker, run, info)) = fence_open(trimmed) {
                let end = fence_end(lines, index, marker, run);
                let language = info
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let kind = match language.as_str() {
                    "mermaid" => Some(WidgetKind::Mermaid),
                    "math" | "latex" | "katex" => Some(WidgetKind::Math),
                    _ => None,
                };
                let widget =
                    kind.map(|kind| BlockWidget::new(kind, lines.join(index + 1..end).into()));
                found.push(Block {
                    start: index,
                    end,
                    widget,
                });
                index = end + 1;
            } else if let Some((kind, end, source)) = block_start(lines, index) {
                found.push(Block {
                    start: index,
                    end,
                    widget: Some(BlockWidget::new(kind, source.into())),
                });
                index = end + 1;
            } else {
                index += 1;
            }
        }

        let old_done = done + change.old_end - change.new_end;
        let head = head.min(tail);
        let moved = change.old_end != change.new_end && tail < self.blocks.len();
        let differs = moved || self.blocks.get(head..tail) != Some(found.as_slice());
        if moved {
            for block in self.blocks.iter_mut().skip(tail) {
                block.start = change.moved(block.start);
                block.end = change.moved(block.end);
            }
        }
        // Unchanged blocks keep their sources, and so their measured heights.
        if differs {
            self.blocks.splice(head..tail, found);
        }
        if done < count
            && let Some(line) = old_open.filter(|line| *line >= old_done)
        {
            open = Some(change.moved(line));
        }
        self.open_math = open;
        (
            Splice {
                first: from,
                old_end: old_done,
                new_end: done,
            },
            differs,
        )
    }
}

fn block_start(lines: &Lines, index: usize) -> Option<(WidgetKind, usize, String)> {
    let trimmed = lines.get(index).trim();
    if let Some(widget) = display_math(lines, index, trimmed) {
        return Some(widget);
    }
    if trimmed.starts_with("> [!") {
        let end = callout_end(lines, index);
        return Some((WidgetKind::Callout, end, lines.join(index..end + 1)));
    }
    if is_table_start(lines, index) {
        let end = table_end(lines, index);
        return Some((WidgetKind::Table, end, lines.join(index..end + 1)));
    }
    if is_media_line(trimmed) {
        return Some((WidgetKind::Media, index, trimmed.to_owned()));
    }
    None
}

fn display_math(lines: &Lines, index: usize, trimmed: &str) -> Option<(WidgetKind, usize, String)> {
    let rest = trimmed.strip_prefix("$$")?;
    if let Some((body, _)) = rest.split_once("$$") {
        return Some((WidgetKind::Math, index, body.trim().to_owned()));
    }
    let end = (index + 1..lines.len()).find(|line| lines.get(*line).contains("$$"))?;
    let mut text = rest.to_owned();
    for line in index + 1..end {
        text.push('\n');
        text.push_str(lines.get(line));
    }
    if let Some((before, _)) = lines.get(end).split_once("$$")
        && !before.trim().is_empty()
    {
        text.push('\n');
        text.push_str(before.trim_end());
    }
    Some((WidgetKind::Math, end, text))
}

fn callout_end(lines: &Lines, start: usize) -> usize {
    let mut end = start;
    while end + 1 < lines.len() && lines.get(end + 1).trim().starts_with('>') {
        end += 1;
    }
    end
}

/// Whether a table starts here, by the rule Reading view uses.
fn is_table_start(lines: &Lines, index: usize) -> bool {
    index + 1 < lines.len()
        && crate::preview::is_table_start(lines.get(index), lines.get(index + 1))
}

fn table_end(lines: &Lines, start: usize) -> usize {
    let mut index = start;
    while index + 1 < lines.len() {
        let line = lines.get(index + 1);
        if !line.contains('|') || line.trim().is_empty() {
            break;
        }
        index += 1;
    }
    index
}

fn is_media_line(line: &str) -> bool {
    if line.starts_with("![[") && line.ends_with("]]") {
        return true;
    }
    line.starts_with("![") && line.ends_with(')') && line.contains("](") && !line.contains("![![")
}

/// Target of a lone `![[alias]]` or `![alt](path)` line.
fn media_target(source: &str) -> Option<String> {
    let trimmed = source.trim();
    if let Some(inner) = trimmed
        .strip_prefix("![[")
        .and_then(|rest| rest.strip_suffix("]]"))
    {
        return Some(inner.split('|').next().unwrap_or(inner).to_owned());
    }
    let open = trimmed.find("](")?;
    let close = trimmed.rfind(')')?;
    trimmed
        .get(open.saturating_add(2)..close)
        .map(ToOwned::to_owned)
}

impl Widget {
    /// The height the widget takes at `width`.
    #[must_use]
    pub(crate) fn height(
        &self,
        width: Pixels,
        font_size: f32,
        line_height: Pixels,
        theme: &Theme,
        embed: Option<&dyn EmbedResolver>,
        window: &Window,
    ) -> Pixels {
        let width = f32::from(width).max(1.0);
        let lines = self.source.split('\n').count().max(1);
        match self.kind {
            WidgetKind::Mermaid => match crate::rich::mermaid::cached(&self.source, theme) {
                Some(Ok(diagram)) => {
                    let natural = (diagram.width as f32).max(1.0);
                    let scale = if natural > width {
                        width / natural
                    } else {
                        1.0
                    };
                    px(diagram.height as f32 * scale)
                        + px(crate::rich::mermaid::BOTTOM_GAP)
                        + px(WIDGET_MARGIN)
                }
                // Not laid out yet, or not a diagram.
                _ => px(font_size * 1.5 * lines as f32) + px(WIDGET_MARGIN),
            },
            WidgetKind::Math => painit_rich::math::typeset_block(&self.source).map_or_else(
                |_| px(font_size * 1.5 * lines as f32) + px(WIDGET_MARGIN),
                |formula| px(formula.total_height() as f32 * font_size) + px(WIDGET_MARGIN),
            ),
            WidgetKind::Table => {
                let active = self.active_table_cell().and_then(|(row, col, range)| {
                    self.source.get(range).map(|text| (row, col, text))
                });
                table_height(
                    &self.source,
                    &self.parsed(None),
                    width,
                    font_size,
                    active,
                    embed,
                    window,
                )
            }
            WidgetKind::Callout => {
                let inner_width = (width - 28.0).max(font_size);
                let wrapped_lines: f32 = self
                    .source
                    .split('\n')
                    .map(|line| {
                        let chars =
                            f32::from(u16::try_from(line.chars().count()).unwrap_or(u16::MAX));
                        (chars * font_size * 0.58 / inner_width).ceil().max(1.0)
                    })
                    .sum();
                px(wrapped_lines.mul_add(font_size * LINE_HEIGHT_NORMAL, 48.0))
            }
            WidgetKind::Media => media_height(&self.source, width, line_height, embed),
        }
        .max(line_height)
    }

    /// The parsed form of the widget's source.
    ///
    /// Only a callout block draws through Callout Studio definitions, so only
    /// it parses with them: every other block keeps one parse whatever
    /// registry the editor holds, including the one the table geometry asks
    /// for.
    #[must_use]
    pub(crate) fn parsed(&self, callouts: Option<&Arc<CalloutRegistry>>) -> Rc<ParsedMarkdown> {
        let callouts = if self.kind == WidgetKind::Callout {
            callouts
        } else {
            None
        };
        self.parsed.parse(&self.source, callouts)
    }

    /// How many times this widget's source has been parsed, for tests.
    #[cfg(test)]
    pub(crate) fn parses(&self) -> usize {
        self.parsed.parses()
    }

    /// The active cell of an editable table: its row, column, and byte range
    /// within [`Self::source`].
    #[must_use]
    pub(crate) fn active_table_cell(&self) -> Option<(usize, usize, Range<usize>)> {
        let caret = self.editing.as_ref()?;
        let at = painit_core::text::table::table_at(&self.source, caret.cursor)?;
        let range = painit_core::text::table::cell_bounds(&at, at.row, at.col)?;
        Some((at.row, at.col, range))
    }

    /// Where this table's cells sit at `width`, or `None` for another widget.
    #[must_use]
    pub(crate) fn table_geometry(
        &self,
        width: Pixels,
        font_size: f32,
        embed: Option<&dyn EmbedResolver>,
        window: &Window,
    ) -> Option<TableGeometry> {
        let active = self
            .active_table_cell()
            .and_then(|(row, col, range)| self.source.get(range).map(|text| (row, col, text)));
        table_geometry(
            &self.source,
            &self.parsed(None),
            f32::from(width).max(1.0),
            font_size,
            active,
            embed,
            window,
        )
    }

    /// The widget as a GPUI element, at the width its row gives it.
    #[must_use]
    #[cfg(test)]
    pub(crate) fn element(
        &self,
        theme: &Theme,
        font_size: f32,
        embed: Option<&Rc<dyn EmbedResolver>>,
        on_hover: Option<&LinkHoverHandler>,
        table_scroll: Option<&gpui::ScrollHandle>,
    ) -> AnyElement {
        self.element_with_callouts(theme, font_size, embed, on_hover, table_scroll, None)
    }

    /// The widget as a GPUI element, rendering callouts with `callouts` when
    /// the vault provides custom definitions.
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "the widget element threads theme, font, embeds, hover, scroll and callouts from the editor"
    )]
    pub(crate) fn element_with_callouts(
        &self,
        theme: &Theme,
        font_size: f32,
        embed: Option<&Rc<dyn EmbedResolver>>,
        on_hover: Option<&LinkHoverHandler>,
        table_scroll: Option<&gpui::ScrollHandle>,
        callouts: Option<&Arc<CalloutRegistry>>,
    ) -> AnyElement {
        let scale = font_size / FONT_TEXT;
        match self.kind {
            WidgetKind::Mermaid => crate::rich::mermaid::block(&self.source, theme, scale),
            WidgetKind::Math => match painit_rich::math::typeset_block(&self.source) {
                Ok(formula) => div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(crate::rich::math::FormulaElement::new(
                        formula,
                        px(font_size),
                        theme.foreground,
                    ))
                    .into_any_element(),
                Err(error) => widget_error(&error.message, theme, font_size),
            },
            WidgetKind::Table | WidgetKind::Callout | WidgetKind::Media => {
                let parsed = self.parsed(callouts);
                if self.kind == WidgetKind::Table
                    && let Some((row, col, text)) =
                        self.active_table_cell().and_then(|(row, col, range)| {
                            self.source.get(range).map(|text| (row, col, text))
                        })
                {
                    let editing = preview::TableEditingRender {
                        row,
                        col,
                        cell_text: text.to_owned(),
                        selection: self.editing.as_ref().and_then(|caret| caret.cell_selection),
                    };
                    return preview::render_parsed_markdown_embedded_table_editing(
                        &parsed,
                        theme,
                        font_size,
                        &link_handler(),
                        embed.map(Rc::as_ref),
                        &editing,
                        on_hover,
                        table_scroll,
                    );
                }
                match embed {
                    Some(resolver) => preview::render_parsed_markdown_embedded_with(
                        &parsed,
                        theme,
                        font_size,
                        &link_handler(),
                        resolver.as_ref(),
                        on_hover,
                        table_scroll,
                    ),
                    None => preview::render_parsed_markdown_embedded(
                        &parsed,
                        theme,
                        font_size,
                        &link_handler(),
                        on_hover,
                        table_scroll,
                    ),
                }
            }
        }
    }
}

/// Lays `visible` source lines out, collapsing each widget to one row.
#[must_use]
pub(crate) fn layout(
    visible: &[usize],
    widgets: &[Widget],
    folded: &[usize],
    line_height: Pixels,
    text_height: &dyn Fn(usize) -> Pixels,
    widget_height: &dyn Fn(usize) -> Pixels,
) -> Rows {
    let starts: HashMap<usize, usize> = widgets
        .iter()
        .enumerate()
        .map(|(index, widget)| (widget.start, index))
        .collect();
    let mut rows = Vec::with_capacity(visible.len());
    let mut top = px(0.0);
    let mut index = 0;
    while let Some(&line) = visible.get(index) {
        if let Some(widget_index) = starts.get(&line).copied() {
            let widget = widgets.get(widget_index);
            let skip = widget.map_or(line, |widget| widget.end);
            let hidden = widget.is_some_and(|widget| {
                folded.binary_search(&widget.start).is_ok()
                    || (widget.start..=widget.end).any(|line| folded.binary_search(&line).is_ok())
            });
            if !hidden {
                let height = widget.map_or(line_height, |_| widget_height(widget_index));
                rows.push(Row {
                    line,
                    widget: Some(widget_index),
                    top,
                    height,
                });
                top += height;
                while visible.get(index).is_some_and(|line| *line <= skip) {
                    index = index.saturating_add(1);
                }
                continue;
            }
        }
        if folded.binary_search(&line).is_err() {
            let height = text_height(line);
            rows.push(Row {
                line,
                widget: None,
                top,
                height,
            });
            top += height;
        }
        index = index.saturating_add(1);
    }
    Rows { rows, height: top }
}

fn link_handler() -> LinkHandler {
    Rc::new(|_, _| {})
}

/// Height the table widget needs at `width`, matching
/// `preview::render_table`'s flex layout.
fn table_height(
    source: &str,
    parsed: &ParsedMarkdown,
    width: f32,
    font_size: f32,
    active_cell: Option<(usize, usize, &str)>,
    embed: Option<&dyn EmbedResolver>,
    window: &Window,
) -> Pixels {
    table_geometry(source, parsed, width, font_size, active_cell, embed, window).map_or_else(
        || px(font_size * LINE_HEIGHT_NORMAL),
        |geometry| geometry.height,
    )
}

/// One cell's content, as the table geometry measures it.
enum CellContent<'a> {
    /// Parsed inline spans, laid out the way the renderer lays them out.
    Inlines(&'a [preview::InlineSpan]),
    /// Raw cell source, which an active cell edits and `table_cell_raw` hides.
    Raw(String),
}

/// One flex item a rendered cell line holds: its size and whether a space
/// separates it from its neighbours.
struct CellToken {
    width: f32,
    height: f32,
    start_space: bool,
    end_space: bool,
}

/// Where a pipe table's rows and columns sit, matching
/// `preview::render_table`'s flex layout.
///
/// The table keeps its natural column widths and scrolls horizontally when
/// `width` is narrower than the table, so the geometry reports the scrolled
/// content's columns.
///
/// The active cell, when one is being edited, contributes its raw source
/// instead of its rendered text, so the editable cell and the table agree on
/// the row height while the caret is in it.
fn table_geometry(
    source: &str,
    parsed: &ParsedMarkdown,
    width: f32,
    font_size: f32,
    active_cell: Option<(usize, usize, &str)>,
    embed: Option<&dyn EmbedResolver>,
    window: &Window,
) -> Option<TableGeometry> {
    // Every constant here mirrors a value in `preview::render::render_table`.
    const BORDER: f32 = 1.0;
    const MARGIN_Y: f32 = 6.0;
    const CELL_PAD_X: f32 = 10.0;
    const CELL_PAD_Y: f32 = 6.0;
    const MIN_CELL_WIDTH: f32 = 60.0;

    let (header, body) = parsed.blocks().iter().find_map(|block| match block {
        preview::MarkdownBlock::Table { header, rows, .. } => Some((header, rows)),
        _ => None,
    })?;
    let raw_rows: Vec<Vec<String>> = source
        .split('\n')
        .enumerate()
        .filter(|(index, _)| *index != 1)
        .map(|(_, line)| preview::split_table_row(line))
        .collect();
    let row_count = body.len().saturating_add(1);
    let columns = header
        .len()
        .max(body.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    let mut contents: Vec<Vec<CellContent<'_>>> = Vec::with_capacity(row_count);
    let mut chars = vec![0_usize; columns];
    for row in 0..row_count {
        let mut cells = Vec::with_capacity(columns);
        for col in 0..columns {
            let active = match active_cell {
                Some((active_row, active_col, text)) if active_row == row && active_col == col => {
                    Some(text)
                }
                _ => None,
            };
            let content = if let Some(text) = active {
                CellContent::Raw(text.to_owned())
            } else {
                let parsed_cell = if row == 0 {
                    header.get(col)
                } else {
                    body.get(row.saturating_sub(1)).and_then(|r| r.get(col))
                };
                parsed_cell.map_or_else(
                    || {
                        CellContent::Raw(
                            raw_rows
                                .get(row)
                                .and_then(|r| r.get(col))
                                .cloned()
                                .unwrap_or_default(),
                        )
                    },
                    |inlines| CellContent::Inlines(inlines.as_slice()),
                )
            };
            let count = match &content {
                CellContent::Inlines(inlines) => preview::inlines_chars(inlines),
                CellContent::Raw(text) => text.chars().count(),
            };
            if let Some(slot) = chars.get_mut(col) {
                *slot = (*slot).max(count);
            }
            cells.push(content);
        }
        contents.push(cells);
    }
    let basis: Vec<f32> = chars
        .iter()
        .map(|&chars| preview::render::table_basis_width(chars, font_size))
        .collect();
    // The table keeps its natural width and scrolls horizontally when the
    // editor is narrower; when it fits, the columns share the spare room.
    let natural_width: f32 = BORDER.mul_add(2.0, basis.iter().sum::<f32>());
    let widths: Vec<f32> = if natural_width <= width {
        let extra = (width - natural_width) / columns as f32;
        basis.iter().map(|width| width + extra).collect()
    } else {
        basis
    };
    let line_height = font_size * LINE_HEIGHT_NORMAL;
    let mut normal = gpui::font(crate::fonts::UI_FONT);
    normal.weight = gpui::FontWeight::NORMAL;
    let mut semibold = normal.clone();
    semibold.weight = gpui::FontWeight::SEMIBOLD;

    let mut columns_geometry = Vec::with_capacity(columns);
    let mut x = BORDER;
    for width in &widths {
        columns_geometry.push(TableColumnGeometry { x, width: *width });
        x += *width;
    }
    let mut rows_geometry = Vec::with_capacity(row_count);
    let mut top = MARGIN_Y + BORDER;
    for (index, row) in contents.iter().enumerate() {
        if index > 0 {
            // Body rows draw `border_t_1`.
            top += BORDER;
        }
        let font = if index == 0 { &semibold } else { &normal };
        let content_height = row
            .iter()
            .enumerate()
            .map(|(column, content)| {
                let column_width = widths
                    .get(column)
                    .copied()
                    .unwrap_or(MIN_CELL_WIDTH)
                    .max(MIN_CELL_WIDTH);
                // Inner cells draw their right border inside their width.
                let border = if column.saturating_add(1) < columns {
                    BORDER
                } else {
                    0.0
                };
                let cell_width = CELL_PAD_X.mul_add(-2.0, column_width - border).max(1.0);
                cell_content_height(
                    content,
                    font,
                    font_size,
                    line_height,
                    cell_width,
                    embed,
                    window,
                )
            })
            .fold(0.0_f32, f32::max);
        let height = CELL_PAD_Y.mul_add(2.0, content_height);
        rows_geometry.push(TableRowGeometry { top, height });
        top += height;
    }
    let height = px(top + BORDER + MARGIN_Y);
    Some(TableGeometry {
        columns: columns_geometry,
        rows: rows_geometry,
        height,
    })
}

/// How tall a cell's content is drawn at `width`.
///
/// Mirrors `preview::render_inlines`: a text-only cell is one shaped block
/// that wraps natively, and any other cell is a flex-wrap row of words and
/// atomic inline widgets.
fn cell_content_height(
    content: &CellContent<'_>,
    font: &gpui::Font,
    font_size: f32,
    line_height: f32,
    width: f32,
    embed: Option<&dyn EmbedResolver>,
    window: &Window,
) -> f32 {
    match content {
        CellContent::Raw(text) => {
            // `table_cell_raw` draws every space-terminated word as its own
            // flex item, so each word wraps on its own.
            let items: Vec<(f32, f32)> = text
                .split_inclusive(' ')
                .filter(|word| !word.is_empty())
                .map(|word| (text_width(word, font, font_size, window), line_height))
                .collect();
            flex_height(&items, width)
        }
        CellContent::Inlines(inlines) => {
            if inlines.is_empty() {
                return 0.0;
            }
            if preview::render::text_only_spans(inlines) {
                let text = preview::inlines_text(inlines);
                return wrapped_lines_in(&text, font, font_size, width, window) as f32
                    * line_height;
            }
            let clusters =
                cell_clusters(inlines, font, font_size, line_height, width, embed, window);
            flex_height(&clusters, width)
        }
    }
}

/// The flex items a rendered cell lays out: adjacent inline tokens with no
/// space between them form one unbreakable cluster, as
/// `preview::render_inlines_wrapped` groups them.
fn cell_clusters(
    inlines: &[preview::InlineSpan],
    font: &gpui::Font,
    font_size: f32,
    line_height: f32,
    width: f32,
    embed: Option<&dyn EmbedResolver>,
    window: &Window,
) -> Vec<(f32, f32)> {
    let tokens = cell_tokens(inlines, font, font_size, line_height, width, embed, window);
    let mut clusters: Vec<(f32, f32)> = Vec::new();
    let mut prev_end_space = true;
    for token in tokens {
        if !prev_end_space
            && !token.start_space
            && let Some(last) = clusters.last_mut()
        {
            last.0 += token.width;
            last.1 = last.1.max(token.height);
            prev_end_space = token.end_space;
            continue;
        }
        clusters.push((token.width, token.height));
        prev_end_space = token.end_space;
    }
    clusters
}

/// Pushes `text` as word-sized tokens, as `preview::push_words` does.
fn push_cell_words(
    tokens: &mut Vec<CellToken>,
    text: &str,
    font: &gpui::Font,
    font_size: f32,
    line_height: f32,
    extra_width: f32,
    window: &Window,
) {
    for word in text.split_inclusive(char::is_whitespace) {
        if word.is_empty() {
            continue;
        }
        tokens.push(CellToken {
            width: text_width(word, font, font_size, window) + extra_width,
            height: line_height,
            start_space: word.starts_with(char::is_whitespace),
            end_space: word.ends_with(char::is_whitespace),
        });
    }
}

/// One atomic inline item, which never merges with its neighbours.
const fn cell_atomic(width: f32, height: f32) -> CellToken {
    CellToken {
        width,
        height,
        start_space: false,
        end_space: false,
    }
}

/// The inline tokens of one cell, mirroring `preview::render_inlines_wrapped`.
fn cell_tokens(
    inlines: &[preview::InlineSpan],
    font: &gpui::Font,
    font_size: f32,
    line_height: f32,
    width: f32,
    embed: Option<&dyn EmbedResolver>,
    window: &Window,
) -> Vec<CellToken> {
    use preview::InlineSpan;
    let mut tokens = Vec::new();
    for span in inlines {
        match span {
            InlineSpan::Text(text) | InlineSpan::Strike(text) => {
                push_cell_words(&mut tokens, text, font, font_size, line_height, 0.0, window);
            }
            InlineSpan::Bold(text) => {
                let mut bold = font.clone();
                bold.weight = gpui::FontWeight::BOLD;
                push_cell_words(
                    &mut tokens,
                    text,
                    &bold,
                    font_size,
                    line_height,
                    0.0,
                    window,
                );
            }
            InlineSpan::Italic(text) => {
                let mut italic = font.clone();
                italic.style = gpui::FontStyle::Italic;
                italic.weight = gpui::FontWeight::NORMAL;
                push_cell_words(
                    &mut tokens,
                    text,
                    &italic,
                    font_size,
                    line_height,
                    0.0,
                    window,
                );
            }
            InlineSpan::Highlight { text, .. } => {
                push_cell_words(
                    &mut tokens,
                    text,
                    font,
                    font_size,
                    line_height,
                    both_sides(render::HIGHLIGHT_PAD_X),
                    window,
                );
            }
            InlineSpan::Code(code) => {
                let mut mono = gpui::font(crate::fonts::mono());
                mono.weight = font.weight;
                mono.style = font.style;
                tokens.push(cell_atomic(
                    text_width(code, &mono, font_size, window) + both_sides(render::CODE_PAD_X),
                    line_height + both_sides(render::CODE_PAD_Y),
                ));
            }
            InlineSpan::Math { tex, display } => {
                let formula = if *display {
                    painit_rich::math::typeset_block(tex)
                } else {
                    painit_rich::math::typeset_inline(tex)
                };
                tokens.push(match formula {
                    Ok(formula) => cell_atomic(
                        formula.width as f32 * font_size,
                        formula.total_height() as f32 * font_size,
                    ),
                    Err(_) => {
                        let mut mono = gpui::font(crate::fonts::mono());
                        mono.weight = font.weight;
                        mono.style = font.style;
                        cell_atomic(text_width(tex, &mono, font_size * 0.8, window), line_height)
                    }
                });
            }
            InlineSpan::Tag(tag) => {
                tokens.push(cell_atomic(
                    text_width(tag, font, font_size * render::TAG_TEXT_SCALE, window)
                        + both_sides(render::TAG_PAD_X + render::TAG_BORDER),
                    line_height + both_sides(render::TAG_PAD_Y + render::TAG_BORDER),
                ));
            }
            InlineSpan::WikiLink { label, .. } | InlineSpan::Link { text: label, .. } => {
                push_cell_words(
                    &mut tokens,
                    label,
                    font,
                    font_size,
                    line_height,
                    0.0,
                    window,
                );
            }
            InlineSpan::Embed(target) => {
                if target.image
                    && !media::is_remote(&target.target)
                    && let Some(resolver) = embed
                    && let Some(path) = resolver
                        .resolve(target.target.split('#').next().unwrap_or(&target.target))
                        .and_then(|path| resolver.absolute(&path))
                {
                    let (width, height) = image_token_size(
                        &path,
                        target.width,
                        target.height,
                        Some(width),
                        font_size * render::INLINE_IMAGE_MAX_HEIGHT,
                        render::EMBED_IMAGE_MARGIN_Y,
                    );
                    tokens.push(cell_atomic(width, height));
                    continue;
                }
                let label = target
                    .label
                    .clone()
                    .unwrap_or_else(|| format!("![[{}]]", target.target));
                tokens.push(cell_atomic(
                    text_width(&label, font, font_size, window) + both_sides(render::CHIP_PAD_X),
                    line_height,
                ));
            }
            InlineSpan::Image { src, alt, .. } => {
                let target = src.split('#').next().unwrap_or(src);
                if media::is_remote(target) {
                    let label = if alt.is_empty() { target } else { alt };
                    tokens.push(cell_atomic(
                        text_width(label, font, font_size, window) + both_sides(render::CHIP_PAD_X),
                        line_height,
                    ));
                    continue;
                }
                let resolved = match embed {
                    Some(resolver) => resolver
                        .resolve(target)
                        .and_then(|path| resolver.absolute(&path)),
                    None => Some(PathBuf::from(target)),
                };
                if let Some(path) = resolved {
                    let (width, height) = image_token_size(
                        &path,
                        None,
                        None,
                        None,
                        font_size * render::INLINE_IMAGE_MAX_HEIGHT,
                        render::INLINE_IMAGE_MARGIN_Y,
                    );
                    tokens.push(cell_atomic(width, height));
                } else {
                    let label = if alt.is_empty() { src } else { alt };
                    tokens.push(cell_atomic(
                        text_width(label, font, font_size, window) + both_sides(render::CHIP_PAD_X),
                        line_height,
                    ));
                }
            }
            InlineSpan::Html { children, .. } => {
                let text = preview::inlines_text(children);
                let height =
                    wrapped_lines_in(&text, font, font_size, width, window) as f32 * line_height;
                tokens.push(cell_atomic(width, height));
            }
            InlineSpan::LineBreak => tokens.push(CellToken {
                width,
                height: 0.0,
                start_space: true,
                end_space: true,
            }),
            InlineSpan::Callout {
                type_name, text, ..
            } => {
                let label = if text.is_empty() {
                    painit_core::markdown::callout_default_title(type_name)
                } else {
                    text.clone()
                };
                tokens.push(cell_atomic(
                    text_width(&label, font, font_size * render::TAG_TEXT_SCALE, window)
                        + both_sides(render::TAG_PAD_X + render::TAG_BORDER),
                    line_height + both_sides(render::TAG_PAD_Y + render::TAG_BORDER),
                ));
            }
            InlineSpan::FootnoteRef { number, .. } => {
                let label = format!("[{number}]");
                tokens.push(cell_atomic(
                    text_width(
                        &label,
                        font,
                        font_size * render::FOOTNOTE_TEXT_SCALE,
                        window,
                    ),
                    line_height,
                ));
            }
            InlineSpan::BlockRef(id) => {
                let label = format!("^{id}");
                tokens.push(cell_atomic(
                    text_width(
                        &label,
                        font,
                        font_size * render::BLOCK_REF_TEXT_SCALE,
                        window,
                    ) + both_sides(render::CHIP_PAD_X),
                    line_height,
                ));
            }
        }
    }
    tokens
}

/// A widget's padding or border on both opposite sides.
const fn both_sides(padding: f32) -> f32 {
    padding * 2.0
}

/// The height of a flex-wrap row of `items` at `width`.
fn flex_height(items: &[(f32, f32)], width: f32) -> f32 {
    let mut total = 0.0_f32;
    let mut line_width = 0.0_f32;
    let mut line_height = 0.0_f32;
    let mut line_started = false;
    for &(item_width, item_height) in items {
        if line_started && line_width + item_width > width {
            total += line_height;
            line_width = 0.0;
            line_height = 0.0;
        }
        line_width += item_width;
        line_height = line_height.max(item_height);
        line_started = true;
    }
    if line_started {
        total += line_height;
    }
    total
}

/// The drawn size of an image inside a table cell, mirroring the `img`
/// element's layout: an intrinsic size, explicit `|width`/`|height` hints,
/// a height cap and the wrapper's vertical margin.
fn image_token_size(
    path: &std::path::Path,
    explicit_width: Option<f32>,
    explicit_height: Option<f32>,
    max_width: Option<f32>,
    max_height: f32,
    margin_y: f32,
) -> (f32, f32) {
    let (intrinsic_width, intrinsic_height) = image_size(path).unwrap_or((0.0, 0.0));
    let (mut width, mut height) = match (explicit_width, explicit_height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (
            width,
            if intrinsic_width > 0.0 {
                intrinsic_height * width / intrinsic_width
            } else {
                0.0
            },
        ),
        (None, Some(height)) => (
            if intrinsic_height > 0.0 {
                intrinsic_width * height / intrinsic_height
            } else {
                0.0
            },
            height,
        ),
        (None, None) => (intrinsic_width, intrinsic_height),
    };
    if explicit_height.is_none() && height > max_height {
        height = max_height;
        width = if intrinsic_height > 0.0 {
            intrinsic_width * max_height / intrinsic_height
        } else {
            0.0
        };
    }
    if let Some(max_width) = max_width {
        width = width.min(max_width);
    }
    (width, margin_y.mul_add(2.0, height))
}

/// The drawn width of a run of text, measured with the same text system that
/// lays rendered inline text out.
fn text_width(text: &str, font: &gpui::Font, font_size: f32, window: &Window) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = gpui::TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_text(
            SharedString::from(text.to_owned()),
            px(font_size),
            &[run],
            None,
            None,
        )
        .ok()
        .and_then(|lines| lines.first().map(|line| f32::from(line.width())))
        .unwrap_or(0.0)
}

/// How many lines one cell's text occupies at `width`, measured with the same
/// text system that lays the rendered cell out.
fn wrapped_lines_in(
    cell: &str,
    font: &gpui::Font,
    font_size: f32,
    width: f32,
    window: &Window,
) -> usize {
    if cell.trim().is_empty() {
        // A cell that holds only whitespace still draws one text line.
        return usize::from(!cell.is_empty());
    }
    let run = gpui::TextRun {
        len: cell.len(),
        font: font.clone(),
        color: gpui::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    // `shape_text` lets trailing whitespace hang past the wrap width, while a
    // rendered cell counts the space the parser keeps after the cell text.
    // Shrink the width by one space so the measured line count matches.
    let wrap_width = font_size.mul_add(-0.25, width).max(1.0);
    window
        .text_system()
        .shape_text(
            SharedString::from(cell.to_owned()),
            px(font_size),
            &[run],
            Some(px(wrap_width)),
            None,
        )
        .map_or(1, |lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries().len().saturating_add(1))
                .sum::<usize>()
                .max(1)
        })
}

fn media_height(
    source: &str,
    width: f32,
    line_height: Pixels,
    embed: Option<&dyn EmbedResolver>,
) -> Pixels {
    let Some(target) = media_target(source) else {
        return line_height;
    };
    let path = target.split('#').next().unwrap_or(&target);
    match media::kind_for(path) {
        MediaKind::Image => {
            let resolved = match embed {
                Some(resolver) => resolver
                    .resolve(path)
                    .and_then(|path| resolver.absolute(&path)),
                None => Some(PathBuf::from(path)),
            };
            let (image_width, image_height) = resolved
                .as_deref()
                .and_then(|path| image_size(path))
                .unwrap_or((width, width * 0.75));
            let scale = if image_width > width {
                width / image_width.max(1.0)
            } else {
                1.0
            };
            (px(image_height * scale) + px(2.0_f32.mul_add(WIDGET_MARGIN, 16.0))).min(px(600.0))
        }
        MediaKind::Audio | MediaKind::Video | MediaKind::Pdf => px(220.0),
        MediaKind::Other => {
            let file = embed.and_then(|resolver| Some((resolver, resolver.resolve(path)?)));
            if path
                .rsplit_once('.')
                .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("canvas"))
            {
                let Some((resolver, file)) = file else {
                    return line_height + px(WIDGET_MARGIN);
                };
                let preview::CanvasEmbed::Ready(minimap) = resolver.canvas(&file) else {
                    return line_height + px(WIDGET_MARGIN);
                };
                let height = painit_core::canvas::minimap::picture_height(
                    &minimap.view,
                    f64::from(width),
                    crate::canvas_view::EMBED_PADDING,
                    crate::canvas_view::EMBED_MAX_HEIGHT,
                ) as f32;
                return px(height) + px(2.0 * WIDGET_MARGIN);
            }
            let lines = file
                .and_then(|(resolver, file)| resolver.note_lines(&file))
                .unwrap_or(2);
            line_height * (lines as f32) + px(3.0 * WIDGET_MARGIN)
        }
    }
}

/// An image's pixel size, read once per path.
fn image_size(path: &std::path::Path) -> Option<(f32, f32)> {
    static SIZES: OnceLock<Mutex<HashMap<PathBuf, Option<(f32, f32)>>>> = OnceLock::new();
    let cache = SIZES.get_or_init(|| Mutex::new(HashMap::new()));
    let cached = {
        let guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.get(path).copied()
    };
    if let Some(size) = cached {
        return size;
    }
    let size = image::image_dimensions(path)
        .ok()
        .map(|(width, height)| (width as f32, height as f32));
    cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(path.to_owned(), size);
    size
}

fn widget_error(message: &str, theme: &Theme, font_size: f32) -> AnyElement {
    let mut text = String::new();
    for line in message.split('\n') {
        text.push_str(line);
        text.push('\n');
    }
    div()
        .w_full()
        .p(px(8.0))
        .rounded(px(4.0))
        .bg(theme.panel_alt)
        .font_family(crate::fonts::mono())
        .text_size(px(font_size * 0.8))
        .text_color(crate::rich::math::error_color())
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests;

/// A vault-backed [`EmbedResolver`] for Live Preview widgets.
///
/// The reading view resolves embeds through its own source; the editor has no
/// view model, so this resolver owns the few strings it needs and caches file
/// reads: a widget element is rebuilt every frame, and a nested note must not
/// be read from disk every time.
#[derive(Debug)]
pub(crate) struct LiveEmbedResolver {
    root: PathBuf,
    notes: Vec<String>,
    attachments: Vec<String>,
    /// Lowercased note path without `.md` -> index into `notes`.
    note_paths: HashMap<String, usize>,
    /// Lowercased note basename without `.md` -> index into `notes`.
    note_names: HashMap<String, usize>,
    /// Lowercased attachment path -> index into `attachments`.
    attachment_paths: HashMap<String, usize>,
    /// Lowercased attachment basename -> index into `attachments`.
    attachment_names: HashMap<String, usize>,
    texts: Mutex<HashMap<String, Option<String>>>,
    /// Loads and keeps parsed notes and canvases; without one they are read
    /// where they are asked for.
    cache: Option<Rc<preview::EmbedCache>>,
}

impl LiveEmbedResolver {
    /// A resolver over a vault root, its indexed note paths and attachment
    /// paths (both vault-relative).
    #[must_use]
    pub(crate) fn new(root: PathBuf, notes: Vec<String>, attachments: Vec<String>) -> Self {
        let mut note_paths = HashMap::with_capacity(notes.len());
        let mut note_names = HashMap::with_capacity(notes.len());
        for (index, path) in notes.iter().enumerate() {
            note_paths
                .entry(strip_markdown_extension(path).to_lowercase())
                .or_insert(index);
            let name = path.rsplit('/').next().unwrap_or(path);
            note_names
                .entry(strip_markdown_extension(name).to_lowercase())
                .or_insert(index);
        }
        let mut attachment_paths = HashMap::with_capacity(attachments.len());
        let mut attachment_names = HashMap::with_capacity(attachments.len());
        for (index, path) in attachments.iter().enumerate() {
            attachment_paths.entry(path.to_lowercase()).or_insert(index);
            let name = path.rsplit('/').next().unwrap_or(path);
            attachment_names.entry(name.to_lowercase()).or_insert(index);
        }
        Self {
            root,
            notes,
            attachments,
            note_paths,
            note_names,
            attachment_paths,
            attachment_names,
            texts: Mutex::new(HashMap::new()),
            cache: None,
        }
    }

    /// Reads embeds through `cache`, off the UI thread.
    #[must_use]
    pub(crate) fn with_cache(mut self, cache: Rc<preview::EmbedCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    fn note_path(&self, target: &str) -> Option<&str> {
        let target = target.trim_start_matches('/');
        let stripped = strip_markdown_extension(target).to_lowercase();
        let raw = target.to_lowercase();
        let lookup = |key: &str| {
            self.note_paths
                .get(key)
                .or_else(|| self.note_names.get(key))
                .and_then(|&index| self.notes.get(index))
                .map(String::as_str)
        };
        if let Some(found) = lookup(&stripped) {
            return Some(found);
        }
        if raw != stripped {
            return lookup(&raw);
        }
        None
    }

    fn attachment_path(&self, target: &str) -> Option<&str> {
        let target = target.trim_start_matches('/').to_lowercase();
        self.attachment_paths
            .get(&target)
            .or_else(|| self.attachment_names.get(&target))
            .and_then(|&index| self.attachments.get(index))
            .map(String::as_str)
    }
}

impl EmbedResolver for LiveEmbedResolver {
    fn resolve(&self, target: &str) -> Option<String> {
        self.note_path(target)
            .or_else(|| self.attachment_path(target))
            .map(ToOwned::to_owned)
    }

    fn read(&self, path: &str) -> Option<String> {
        if let Some(text) = self
            .texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
        {
            return text.clone();
        }
        let text = crate::vault_files::read_text(
            &self.root,
            std::path::Path::new(path),
            crate::vault_files::MAX_EMBED_BYTES,
        );
        self.texts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(path.to_owned(), text.clone());
        text
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        match &self.cache {
            Some(cache) => cache.absolute(&self.root, path),
            None => crate::vault_files::resolve(&self.root, std::path::Path::new(path)),
        }
    }

    fn note(&self, path: &str, options: preview::ReadingOptions) -> Option<Arc<ParsedMarkdown>> {
        match &self.cache {
            Some(cache) => cache.note(&self.root, path, options, None),
            None => Some(Arc::new(preview::parse_note(
                &self.read(path).unwrap_or_default(),
                options,
            ))),
        }
    }

    fn note_lines(&self, path: &str) -> Option<usize> {
        match &self.cache {
            Some(cache) => cache.note_lines(&self.root, path),
            None => self.read(path).map(|text| text.split('\n').count()),
        }
    }

    fn canvas(&self, path: &str) -> preview::CanvasEmbed {
        match &self.cache {
            Some(cache) => cache.canvas(&self.root, path),
            None => self
                .read(path)
                .and_then(|text| crate::canvas_view::minimap_of(&text))
                .map_or(preview::CanvasEmbed::Empty, |minimap| {
                    preview::CanvasEmbed::Ready(Arc::new(minimap))
                }),
        }
    }
}
