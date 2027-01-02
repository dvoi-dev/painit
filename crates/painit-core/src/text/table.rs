//! Editing a pipe table: the seventeen table commands, and the one form
//! a table is written back in.
//!
//!
//! The table under the cursor is found by scanning pipe tables line by
//! line, so a `|` inside a code span splits a cell here as it does in a
//! GFM table. Every command rewrites the whole table.

// Every function scans byte offsets of the text it was given.
#![allow(
    clippy::assert_is_empty,
    clippy::missing_const_for_fn,
    clippy::must_use_candidate,
    clippy::range_plus_one,
    clippy::redundant_clone,
    clippy::return_self_not_must_use,
    clippy::single_match_else,
    clippy::too_long_first_doc_paragraph,
    clippy::use_self,
    clippy::indexing_slicing,
    reason = "the ported table scanner indexes the text it scanned and keeps Scoria's terse shape"
)]

use std::ops::Range;

use crate::text::{fence, lists};

/// The narrowest a column may be: `---` is what the delimiter needs.
const MIN_WIDTH: usize = 3;

/// How a column aligns, from its delimiter cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
    /// `---`
    #[default]
    None,
    /// `:--`
    Left,
    /// `:-:`
    Center,
    /// `--:`
    Right,
}

/// Whether a handle moves rows or columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// The lines of the table.
    Row,
    /// The columns of the table.
    Column,
}

/// One of the table commands, by its command id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableCommand {
    RowBefore,
    RowAfter,
    RowUp,
    RowDown,
    RowCopy,
    RowDelete,
    CellClear,
    ColBefore,
    ColAfter,
    ColLeft,
    ColRight,
    ColCopy,
    ColDelete,
    AlignLeft,
    AlignCenter,
    AlignRight,
}

impl TableCommand {
    /// The command with this id, if it is a table command.
    pub fn from_id(id: &str) -> Option<TableCommand> {
        Some(match id {
            "editor:table-row-before" => TableCommand::RowBefore,
            "editor:table-row-after" => TableCommand::RowAfter,
            "editor:table-row-up" => TableCommand::RowUp,
            "editor:table-row-down" => TableCommand::RowDown,
            "editor:table-row-copy" => TableCommand::RowCopy,
            "editor:table-row-delete" => TableCommand::RowDelete,
            "editor:table-cell-clear" => TableCommand::CellClear,
            "editor:table-col-before" => TableCommand::ColBefore,
            "editor:table-col-after" => TableCommand::ColAfter,
            "editor:table-col-left" => TableCommand::ColLeft,
            "editor:table-col-right" => TableCommand::ColRight,
            "editor:table-col-copy" => TableCommand::ColCopy,
            "editor:table-col-delete" => TableCommand::ColDelete,
            "editor:table-col-align-left" => TableCommand::AlignLeft,
            "editor:table-col-align-center" => TableCommand::AlignCenter,
            "editor:table-col-align-right" => TableCommand::AlignRight,
            _ => return None,
        })
    }
}

/// A table as the commands work on it: the header is row 0. The first body
/// row does not move up into it: "Move row up" is hidden there, so it never
/// swaps with the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub alignments: Vec<Alignment>,
    /// The header first, then the body rows, every row the same width.
    pub rows: Vec<Vec<String>>,
}

/// The table the cursor is in, and where in it the cursor is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableAt {
    /// The table's bytes in the document, the trailing newline excluded.
    pub span: Range<usize>,
    /// The indentation before the header line's first pipe.
    pub indent: String,
    pub table: Table,
    /// The bytes each cell stands for, the header row first. A row written
    /// with too few cells has too few spans: there is nowhere to type.
    pub cells: Vec<Vec<Range<usize>>>,
    /// The row the cursor is in, the header being 0.
    pub row: usize,
    pub col: usize,
}

/// What a command writes: the text replacing [`TableAt::span`], and where
/// in it the cursor lands — the start of the cell it was in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableEdit {
    pub text: String,
    pub cursor: usize,
}

/// A rectangle of table cells, inclusive at both corners. Row 0 is the
/// header and column 0 the first column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellRange {
    /// First row, the header being 0.
    pub top: usize,
    /// Last row, inclusive.
    pub bottom: usize,
    /// First column.
    pub start: usize,
    /// Last column, inclusive.
    pub end: usize,
}

impl CellRange {
    /// The rectangle between two cells.
    #[must_use]
    pub fn of(a: (usize, usize), b: (usize, usize)) -> CellRange {
        CellRange {
            top: a.0.min(b.0),
            bottom: a.0.max(b.0),
            start: a.1.min(b.1),
            end: a.1.max(b.1),
        }
    }

    /// Whether the cell at `row`, `col` is inside the rectangle.
    #[must_use]
    pub const fn contains(&self, row: usize, col: usize) -> bool {
        self.top <= row && row <= self.bottom && self.start <= col && col <= self.end
    }

    /// The number of rows the rectangle covers.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.bottom - self.top + 1
    }

    /// The number of columns the rectangle covers.
    #[must_use]
    pub const fn columns(&self) -> usize {
        self.end - self.start + 1
    }

    /// The number of cells the rectangle covers.
    #[must_use]
    pub const fn cell_count(&self) -> usize {
        self.rows() * self.columns()
    }

    /// The rectangle clamped to a table of `rows` rows and `columns`
    /// columns, or `None` when it lies outside that table.
    #[must_use]
    pub fn clamp(self, rows: usize, columns: usize) -> Option<CellRange> {
        if rows == 0 || columns == 0 || self.top >= rows || self.start >= columns {
            return None;
        }
        Some(CellRange {
            top: self.top,
            bottom: self.bottom.min(rows - 1),
            start: self.start,
            end: self.end.min(columns - 1),
        })
    }

    /// Every cell, row by row.
    pub fn cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (self.top..=self.bottom)
            .flat_map(move |row| (self.start..=self.end).map(move |col| (row, col)))
    }
}

/// Characters in a cell, which is what the padding counts.
fn width(cell: &str) -> usize {
    cell.chars().count()
}

impl Table {
    pub fn columns(&self) -> usize {
        self.alignments.len()
    }

    /// Each column as wide as its widest cell, and never under three.
    fn widths(&self) -> Vec<usize> {
        (0..self.columns())
            .map(|c| {
                self.rows
                    .iter()
                    .filter_map(|r| r.get(c))
                    .map(String::as_str)
                    .map(width)
                    .chain(std::iter::once(MIN_WIDTH))
                    .max()
                    .unwrap_or(MIN_WIDTH)
            })
            .collect()
    }

    /// The whole table as it is written back at `indent`.
    fn render_indented(&self, indent: &str) -> String {
        let text = self.render();
        if indent.is_empty() {
            return text;
        }
        let mut out = String::with_capacity(text.len() + indent.len() * (self.rows.len() + 2));
        for (ix, line) in text.split('\n').enumerate() {
            if ix > 0 {
                out.push('\n');
            }
            out.push_str(indent);
            out.push_str(line);
        }
        out
    }

    /// The whole table as it is written back.
    pub fn render(&self) -> String {
        let widths = self.widths();
        let mut out = String::new();
        for (ix, row) in self.rows.iter().enumerate() {
            push_row(&mut out, row, &widths, &self.alignments);
            if ix == 0 {
                push_delimiter(&mut out, &widths, &self.alignments);
            }
        }
        // The last line carries no newline: the span it replaces had none.
        out.pop();
        out
    }

    /// Byte offset of column `col`'s text within rendered row `row`, for
    /// putting the cursor back in the cell it was in.
    fn cell_start(&self, row: usize, col: usize) -> usize {
        let mut at = 1;
        for (c, w) in self.widths().iter().enumerate().take(col) {
            let cell = self.rows[row].get(c).map_or("", String::as_str);
            at += 1 + cell.len() + w.saturating_sub(width(cell)) + 2;
        }
        at + 1
    }

    /// Byte offset of the cell at `row`, `col` in the whole rendered table,
    /// whose first pipe on each line sits `indent` bytes in.
    fn cursor_at(&self, text: &str, indent: usize, row: usize, col: usize) -> usize {
        // Row 0 is the header, and the delimiter follows it.
        let line = if row == 0 { 0 } else { row + 1 };
        let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
        start + indent + self.cell_start(row, col)
    }

    fn empty_row(&self) -> Vec<String> {
        vec![String::new(); self.columns()]
    }
}

fn pad(cell: &str, to: usize, align: Alignment) -> String {
    let room = to.saturating_sub(width(cell));
    match align {
        Alignment::Right => format!("{}{cell}", " ".repeat(room)),
        // The odd space goes on the right.
        Alignment::Center => {
            let left = room / 2;
            format!("{}{cell}{}", " ".repeat(left), " ".repeat(room - left))
        }
        _ => format!("{cell}{}", " ".repeat(room)),
    }
}

fn push_row(out: &mut String, row: &[String], widths: &[usize], alignments: &[Alignment]) {
    out.push('|');
    for (c, w) in widths.iter().enumerate() {
        let cell = row.get(c).map_or("", String::as_str);
        let align = alignments.get(c).copied().unwrap_or(Alignment::None);
        out.push(' ');
        out.push_str(&pad(cell, *w, align));
        out.push_str(" |");
    }
    out.push('\n');
}

fn push_delimiter(out: &mut String, widths: &[usize], alignments: &[Alignment]) {
    out.push('|');
    for (c, w) in widths.iter().enumerate() {
        let align = alignments.get(c).copied().unwrap_or(Alignment::None);
        out.push(' ');
        match align {
            Alignment::None => out.push_str(&"-".repeat(*w)),
            Alignment::Left => {
                out.push(':');
                out.push_str(&"-".repeat(w - 1));
            }
            Alignment::Right => {
                out.push_str(&"-".repeat(w - 1));
                out.push(':');
            }
            Alignment::Center => {
                out.push(':');
                out.push_str(&"-".repeat(w - 2));
                out.push(':');
            }
        }
        out.push_str(" |");
    }
    out.push('\n');
}

/// Every line of `text` without its newline.
fn line_bounds(text: &str) -> Vec<Range<usize>> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(index, _)| index + 1));
    starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let end = starts
                .get(index + 1)
                .map_or(text.len(), |next| next.saturating_sub(1));
            start..end
        })
        .collect()
}

/// Whether `text[line]` holds an unescaped pipe.
fn has_pipe(text: &str, line: &Range<usize>) -> bool {
    let bytes = text[line.clone()].as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'|' => return true,
            _ => at += 1,
        }
    }
    false
}

/// The cell content spans of one table line: split on unescaped pipes,
/// drop the empty cells the outer pipes create, and trim the padding.
fn cell_ranges(text: &str, line: &Range<usize>) -> Vec<Range<usize>> {
    let content = &text[line.clone()];
    let bytes = content.as_bytes();
    let mut pipes = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            b'|' => {
                pipes.push(at);
                at += 1;
            }
            _ => at += 1,
        }
    }
    if pipes.is_empty() {
        return Vec::new();
    }
    let mut segments = Vec::new();
    let mut start = 0;
    for pipe in pipes {
        segments.push(start..pipe);
        start = pipe + 1;
    }
    segments.push(start..bytes.len());
    if segments
        .first()
        .is_some_and(|range| content[range.clone()].trim().is_empty())
    {
        segments.remove(0);
    }
    if segments
        .last()
        .is_some_and(|range| content[range.clone()].trim().is_empty())
    {
        segments.pop();
    }
    segments
        .into_iter()
        .map(|range| {
            let cell = &content[range.clone()];
            let lead = cell.len() - cell.trim_start_matches([' ', '\t']).len();
            let trail = cell.len() - cell.trim_end_matches([' ', '\t']).len();
            let start = range.start + lead;
            let end = range.end.saturating_sub(trail).max(start);
            line.start + start..line.start + end
        })
        .collect()
}

/// The alignments a delimiter line declares, if every cell is a run of
/// dashes with optional colons.
fn alignments_of(text: &str, line: &Range<usize>) -> Option<Vec<Alignment>> {
    let cells = cell_ranges(text, line);
    if cells.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(cells.len());
    for cell in cells {
        let token = text[cell].trim();
        let left = token.starts_with(':');
        let right = token.ends_with(':') && token.len() >= 2;
        let core = token.trim_matches(':');
        if core.is_empty() || !core.bytes().all(|byte| byte == b'-') {
            return None;
        }
        out.push(match (left, right) {
            (true, true) => Alignment::Center,
            (true, false) => Alignment::Left,
            (false, true) => Alignment::Right,
            (false, false) => Alignment::None,
        });
    }
    Some(out)
}

/// A table found by the scanner, before the cursor is mapped into it.
struct RawTable {
    span: Range<usize>,
    alignments: Vec<Alignment>,
    cells: Vec<Vec<Range<usize>>>,
}

/// The bounds of the run of non-blank lines with a pipe around `offset`,
/// the only lines a table holding `offset` can use.
fn block_bounds(text: &str, offset: usize) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let offset = offset.min(bytes.len());
    let start_of = |at: usize| {
        bytes[..at]
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |newline| newline + 1)
    };
    let end_of = |at: usize| {
        bytes[at..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(bytes.len(), |newline| at + newline)
    };
    let row = |line: &Range<usize>| !text[line.clone()].trim().is_empty() && has_pipe(text, line);
    let at = start_of(offset)..end_of(offset);
    if !row(&at) {
        return Vec::new();
    }
    let mut out = vec![at.clone()];
    let mut start = at.start;
    while start > 0 {
        let line = start_of(start - 1)..start - 1;
        if !row(&line) {
            break;
        }
        start = line.start;
        out.push(line);
    }
    out.reverse();
    let mut end = at.end;
    while end < bytes.len() {
        let line = end + 1..end_of(end + 1);
        if !row(&line) {
            break;
        }
        end = line.end;
        out.push(line);
    }
    out
}

/// Every pipe table in `text`, from one line scan.
fn raw_tables(text: &str) -> Vec<RawTable> {
    tables_in(text, &line_bounds(text))
}

/// The tables made of `bounds`, which are consecutive lines of `text`.
fn tables_in(text: &str, bounds: &[Range<usize>]) -> Vec<RawTable> {
    let mut out = Vec::new();
    let mut line = 0;
    // Found on the first candidate: most notes have no pipes to check.
    let mut code: Option<Vec<Range<usize>>> = None;
    while line + 1 < bounds.len() {
        if !has_pipe(text, &bounds[line]) {
            line += 1;
            continue;
        }
        let header = cell_ranges(text, &bounds[line]);
        let Some(alignments) = alignments_of(text, &bounds[line + 1]) else {
            line += 1;
            continue;
        };
        if header.is_empty() || header.len() != alignments.len() {
            line += 1;
            continue;
        }
        let code = code.get_or_insert_with(|| fence::code_ranges(text));
        if fence::contains_line(code, bounds[line].start) {
            line += 1;
            continue;
        }
        let mut last = line + 1;
        while last + 1 < bounds.len()
            && !ends_table(&text[bounds[last + 1].clone()])
            && !text[bounds[last + 1].clone()].trim().is_empty()
            && has_pipe(text, &bounds[last + 1])
            && !fence::contains_line(code, bounds[last + 1].start)
        {
            last += 1;
        }
        let mut cells = vec![header];
        for bound in bounds.iter().take(last + 1).skip(line + 2) {
            cells.push(cell_ranges(text, bound));
        }
        out.push(RawTable {
            span: bounds[line].start..bounds[last].end,
            alignments,
            cells,
        });
        line = last + 1;
    }
    out
}

/// Every table in `text`, by the bytes it covers.
#[must_use]
pub fn tables(text: &str) -> Vec<Range<usize>> {
    raw_tables(text)
        .into_iter()
        .map(|table| table.span)
        .collect()
}

/// The table containing `offset`, parsed from `text`.
///
/// The cursor counts as inside the table anywhere in its lines, the
/// delimiter row included; a cursor on the delimiter is treated as being in
/// the header, which is the row its alignment belongs to.
#[must_use]
pub fn table_at(text: &str, offset: usize) -> Option<TableAt> {
    let raw = tables_in(text, &block_bounds(text, offset))
        .into_iter()
        .find(|table| table.span.start <= offset && offset <= table.span.end)?;
    // A row may hold more cells than the header. The reading view hides them,
    // but a table command must not delete them, so the table grows instead.
    let columns = raw
        .cells
        .iter()
        .map(Vec::len)
        .fold(raw.alignments.len(), usize::max);
    let mut alignments = raw.alignments;
    alignments.resize(columns, Alignment::None);
    let mut table = Table {
        alignments,
        rows: Vec::new(),
    };
    for cells in &raw.cells {
        let mut row: Vec<String> = cells
            .iter()
            .map(|cell| text[cell.clone()].to_string())
            .collect();
        row.resize(columns, String::new());
        table.rows.push(row);
    }
    let line = text
        .get(raw.span.start..offset.min(raw.span.end))
        .unwrap_or_default()
        .matches('\n')
        .count();
    let row = if line == 0 { 0 } else { line - 1 }.min(table.rows.len().saturating_sub(1));
    let col = raw.cells.get(row).map_or(0, |cells| {
        cells
            .iter()
            .rposition(|cell| cell.start <= offset)
            .unwrap_or(0)
            .min(columns.saturating_sub(1))
    });
    let indent: String = text
        .get(raw.span.start..)
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take_while(|c| matches!(c, ' ' | '\t'))
        .collect();
    Some(TableAt {
        span: raw.span,
        indent,
        table,
        cells: raw.cells,
        row,
        col,
    })
}

/// The text `cmd` writes for the table at the cursor, or `None` when it
/// cannot apply — deleting the only column, or moving the first column
/// left.
pub fn apply(at: &TableAt, cmd: TableCommand) -> Option<TableEdit> {
    applies_inner(at, cmd)
}

/// Whether `cmd` would write anything at `at`. A table command whose check
/// fails is hidden, so the palette asks this before listing one.
pub fn applies(at: &TableAt, cmd: TableCommand) -> bool {
    applies_inner(at, cmd).is_some()
}

fn applies_inner(at: &TableAt, cmd: TableCommand) -> Option<TableEdit> {
    let mut t = at.table.clone();
    let (mut row, mut col) = (at.row, at.col);
    let rows = t.rows.len();
    let cols = t.columns();
    match cmd {
        TableCommand::RowBefore => {
            t.rows.insert(row, t.empty_row());
        }
        TableCommand::RowAfter => {
            t.rows.insert(row + 1, t.empty_row());
            row += 1;
        }
        TableCommand::RowUp => {
            // Row 1 is the first body row; the header is not a row it can
            // change places with.
            if row <= 1 {
                return None;
            }
            t.rows.swap(row, row - 1);
            row -= 1;
        }
        TableCommand::RowDown => {
            if row + 1 >= rows {
                return None;
            }
            t.rows.swap(row, row + 1);
            row += 1;
        }
        TableCommand::RowCopy => {
            let copy = t.rows[row].clone();
            t.rows.insert(row + 1, copy);
            row += 1;
        }
        TableCommand::RowDelete => {
            // The header is a row like any other: deleting it promotes the
            // one below, and the last row standing cannot go.
            if rows <= 1 {
                return None;
            }
            t.rows.remove(row);
            row = row.min(t.rows.len() - 1);
        }
        TableCommand::CellClear => {
            let cell = t.rows.get_mut(row).and_then(|r| r.get_mut(col))?;
            if cell.is_empty() {
                return None;
            }
            cell.clear();
        }
        TableCommand::ColBefore => {
            insert_column(&mut t, col, Alignment::None, None);
        }
        TableCommand::ColAfter => {
            insert_column(&mut t, col + 1, Alignment::None, None);
            col += 1;
        }
        TableCommand::ColLeft => {
            if col == 0 {
                return None;
            }
            swap_columns(&mut t, col, col - 1);
            col -= 1;
        }
        TableCommand::ColRight => {
            if col + 1 >= cols {
                return None;
            }
            swap_columns(&mut t, col, col + 1);
            col += 1;
        }
        TableCommand::ColCopy => {
            let cells: Vec<String> = t.rows.iter().map(|r| r[col].clone()).collect();
            let align = t.alignments[col];
            insert_column(&mut t, col + 1, align, Some(&cells));
            col += 1;
        }
        TableCommand::ColDelete => {
            if cols <= 1 {
                return None;
            }
            for r in &mut t.rows {
                r.remove(col);
            }
            t.alignments.remove(col);
            col = col.min(t.columns() - 1);
        }
        TableCommand::AlignLeft => t.alignments[col] = Alignment::Left,
        TableCommand::AlignCenter => t.alignments[col] = Alignment::Center,
        TableCommand::AlignRight => t.alignments[col] = Alignment::Right,
    }
    let text = t.render_indented(&at.indent);
    let cursor = t.cursor_at(&text, at.indent.len(), row, col.min(t.columns() - 1));
    Some(TableEdit { text, cursor })
}

/// Empties every cell in `range`, keeping the table's rows and columns.
/// `None` when the range is outside the table or nothing in it holds text.
pub fn clear_cells(at: &TableAt, range: CellRange) -> Option<TableEdit> {
    let range = range.clamp(at.table.rows.len(), at.table.columns())?;
    let mut table = at.table.clone();
    let mut cleared = false;
    for (row, col) in range.cells() {
        if let Some(cell) = table.rows.get_mut(row).and_then(|r| r.get_mut(col))
            && !cell.is_empty()
        {
            cell.clear();
            cleared = true;
        }
    }
    if !cleared {
        return None;
    }
    let text = table.render_indented(&at.indent);
    let cursor = table.cursor_at(&text, at.indent.len(), at.row, at.col);
    Some(TableEdit { text, cursor })
}

/// Removes every row in `range`. The header is a row like any other, so
/// deleting it promotes the next row; deleting every row is refused.
pub fn delete_rows(at: &TableAt, range: CellRange) -> Option<TableEdit> {
    let rows = at.table.rows.len();
    let range = range.clamp(rows, at.table.columns())?;
    let removed = range.rows();
    if removed >= rows {
        return None;
    }
    let mut table = at.table.clone();
    table.rows.drain(range.top..=range.bottom);
    let row = if at.row < range.top {
        at.row
    } else if at.row > range.bottom {
        at.row - removed
    } else {
        range.top.min(table.rows.len() - 1)
    };
    let col = at.col.min(table.columns().saturating_sub(1));
    let text = table.render_indented(&at.indent);
    let cursor = table.cursor_at(&text, at.indent.len(), row, col);
    Some(TableEdit { text, cursor })
}

/// Removes every column in `range`, keeping each column's alignment with
/// it. Deleting every column is refused.
pub fn delete_columns(at: &TableAt, range: CellRange) -> Option<TableEdit> {
    let columns = at.table.columns();
    let range = range.clamp(at.table.rows.len(), columns)?;
    let removed = range.columns();
    if removed >= columns {
        return None;
    }
    let mut table = at.table.clone();
    for row in &mut table.rows {
        row.drain(range.start..=range.end);
    }
    table.alignments.drain(range.start..=range.end);
    let col = if at.col < range.start {
        at.col
    } else if at.col > range.end {
        at.col - removed
    } else {
        range.start.min(table.columns() - 1)
    };
    let row = at.row.min(table.rows.len().saturating_sub(1));
    let text = table.render_indented(&at.indent);
    let cursor = table.cursor_at(&text, at.indent.len(), row, col);
    Some(TableEdit { text, cursor })
}

/// The cells in `range` as tab-separated rows, the way a spreadsheet
/// copies a block. An empty string when the range lies outside the table.
#[must_use]
pub fn copy_cells(at: &TableAt, range: CellRange) -> String {
    let Some(range) = range.clamp(at.table.rows.len(), at.table.columns()) else {
        return String::new();
    };
    let mut out = String::new();
    for row in range.top..=range.bottom {
        if row > range.top {
            out.push('\n');
        }
        for col in range.start..=range.end {
            if col > range.start {
                out.push('\t');
            }
            if let Some(cell) = at.table.rows.get(row).and_then(|r| r.get(col)) {
                out.push_str(cell);
            }
        }
    }
    out
}

/// Where row or column `from` ends up when it is dropped into the gap
/// `slot`, counted in the order before the move: the gap after the last
/// line is `len`, and a line dropped into the gap either side of itself
/// stays where it is.
pub const fn move_destination(from: usize, slot: usize) -> usize {
    if from < slot { slot - 1 } else { slot }
}

/// Moves one row, or one column when `axis` says so, to the gap `slot`:
/// what dragging a row or column handle does. The header is a row like any
/// other, so it can be dragged and a body row dropped above it, as the
/// move commands treat it; a column takes its alignment with it. `None`
/// when the drop leaves the line where it was or names a gap that is not
/// there. The cursor lands in the moved line's first cell.
pub fn move_line(at: &TableAt, axis: Axis, from: usize, slot: usize) -> Option<TableEdit> {
    let mut t = at.table.clone();
    let len = match axis {
        Axis::Column => t.columns(),
        Axis::Row => t.rows.len(),
    };
    if from >= len || slot > len {
        return None;
    }
    let dest = move_destination(from, slot);
    if dest == from {
        return None;
    }
    if axis == Axis::Column {
        for r in &mut t.rows {
            let cell = r.remove(from);
            r.insert(dest, cell);
        }
        let align = t.alignments.remove(from);
        t.alignments.insert(dest, align);
    } else {
        let row = t.rows.remove(from);
        t.rows.insert(dest, row);
    }
    let text = t.render_indented(&at.indent);
    let (row, col) = match axis {
        Axis::Column => (0, dest),
        Axis::Row => (dest, 0),
    };
    let cursor = t.cursor_at(&text, at.indent.len(), row, col);
    Some(TableEdit { text, cursor })
}

/// The table at `at` written as a command writes it, every cell padded to
/// its column, with the cursor at the start of the cell it was in. The
/// caller compares the text with the bytes it replaces: a table that is
/// already padded is left alone.
///
/// A table is rewritten this way on the first click into a cell, with
/// nothing typed (`| A | B |` became `| A   | B   |`), so a table is not
/// left ragged once a caret has been in it, even though typing itself
/// re-pads nothing.
pub fn repad(at: &TableAt) -> TableEdit {
    let text = at.table.render_indented(&at.indent);
    let cursor = at.table.cursor_at(&text, at.indent.len(), at.row, at.col);
    TableEdit { text, cursor }
}

/// Appends an empty row under the last row, or an empty column to the
/// right of the last when `axis` says so: what the "+" bar below a table
/// and the one to its right do. The table is re-padded as a command re-pads
/// it, and the cursor lands in the new row's first cell or the new column's
/// header cell.
pub fn append_line(at: &TableAt, axis: Axis) -> Option<TableEdit> {
    // The commands insert beside the cursor and leave it on the line it was
    // in, so it is put in the last row's first cell for a row and the last
    // column's header cell for a column: the new line's first cell is then
    // where the cursor lands.
    let mut at = at.clone();
    let (row, col) = match axis {
        Axis::Column => (0, at.table.columns().checked_sub(1)?),
        Axis::Row => (at.table.rows.len().checked_sub(1)?, 0),
    };
    at.row = row;
    at.col = col;
    apply(
        &at,
        match axis {
            Axis::Column => TableCommand::ColAfter,
            Axis::Row => TableCommand::RowAfter,
        },
    )
}

fn insert_column(t: &mut Table, at: usize, align: Alignment, cells: Option<&[String]>) {
    for (ix, r) in t.rows.iter_mut().enumerate() {
        let cell = cells
            .as_ref()
            .and_then(|c| c.get(ix).cloned())
            .unwrap_or_default();
        r.insert(at.min(r.len()), cell);
    }
    t.alignments.insert(at.min(t.alignments.len()), align);
}

fn swap_columns(t: &mut Table, a: usize, b: usize) {
    for r in &mut t.rows {
        r.swap(a, b);
    }
    t.alignments.swap(a, b);
}

/// Whether text typed at `offset` lands inside a header or body cell, not
/// on the delimiter row or outside a row's outer pipes.
#[must_use]
pub fn in_cell(text: &str, offset: usize) -> bool {
    let Some(at) = table_at(text, offset) else {
        return false;
    };
    let before = &text[at.span.start..offset.min(at.span.end)];
    if before.matches('\n').count() == 1 {
        return false;
    }
    let start = before
        .rfind('\n')
        .map_or(at.span.start, |newline| at.span.start + newline + 1);
    let end = text[start..]
        .find('\n')
        .map_or(text.len(), |newline| start + newline);
    let line = text[start..end].trim();
    let opened = !line.starts_with('|') || has_pipe(text, &(start..offset));
    let closed = !line.ends_with('|') || line.ends_with("\\|") || has_pipe(text, &(offset..end));
    opened && closed
}

/// What text typed into a cell is written as.
///
/// A bare `|` would split the cell in two and a newline would end the row,
/// so both are kept inside the cell they were typed in. Editing a cell
/// re-pads nothing: only a table command re-pads, so the
/// rest of the table keeps its bytes.
pub fn cell_text(typed: &str) -> String {
    cell_text_after(typed, "")
}

/// Like [`cell_text`], but aware of the text already before the caret: a
/// backslash there that already escapes a pipe the user is typing now is not
/// doubled into `\\|`.
#[must_use]
pub fn cell_text_after(typed: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(typed.len());
    let mut backslashes = prefix.chars().rev().take_while(|c| *c == '\\').count();
    for character in typed.chars() {
        match character {
            '\n' | '\r' => {
                out.push(' ');
                backslashes = 0;
            }
            '|' if backslashes % 2 == 1 => {
                out.push('|');
                backslashes = 0;
            }
            '|' => {
                out.push_str("\\|");
                backslashes = 0;
            }
            '\\' => {
                out.push('\\');
                backslashes += 1;
            }
            other => {
                out.push(other);
                backslashes = 0;
            }
        }
    }
    out
}

/// Whether `line` starts a block that ends a GFM table: a blank line, list
/// item, blockquote, ATX heading, thematic break or code fence.
#[must_use]
pub fn ends_table(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return true;
    }
    let leading = &line[..line.len() - trimmed.len()];
    if leading.len() > 3 || leading.contains('\t') {
        return true;
    }
    if trimmed.starts_with('>') || lists::parse_prefix(trimmed).marker.is_some() {
        return true;
    }
    if fence::fence_marker(trimmed).is_some() {
        return true;
    }
    if atx_heading(trimmed) || thematic_break(trimmed) {
        return true;
    }
    false
}

fn atx_heading(trimmed: &str) -> bool {
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return false;
    }
    trimmed
        .as_bytes()
        .get(hashes)
        .is_none_or(|byte| *byte == b' ' || *byte == b'\t')
}

fn thematic_break(trimmed: &str) -> bool {
    let mut marker = None;
    let mut count = 0;
    for character in trimmed.chars() {
        if character == ' ' || character == '\t' {
            continue;
        }
        if !matches!(character, '-' | '*' | '_') {
            return false;
        }
        if marker.is_some_and(|seen| seen != character) {
            return false;
        }
        marker = Some(character);
        count += 1;
    }
    count >= 3
}

/// The table `editor:insert-table` writes: a blank line, then two by two
/// empty cells, with the cursor in the first header cell.
pub fn insert_table() -> TableEdit {
    let table = Table {
        alignments: vec![Alignment::None; 2],
        rows: vec![vec![String::new(); 2]; 2],
    };
    let text = format!("\n{}\n", table.render());
    // The cursor goes in the first header cell, just past its pipe.
    TableEdit {
        text,
        cursor: "\n|".len(),
    }
}

/// One step between cells of a table in Live Preview's grid editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellStep {
    /// Right, wrapping to the first cell of the next row (Tab).
    Next,
    /// Left, wrapping to the last cell of the previous row (Shift+Tab).
    Previous,
    /// The cell one row up in the same column.
    Up,
    /// The cell one row down in the same column.
    Down,
    /// The cell to the left in the same row.
    Left,
    /// The cell to the right in the same row.
    Right,
}

/// The bytes of the cell at `row`, `col`, when the row was written with it.
#[must_use]
pub fn cell_bounds(at: &TableAt, row: usize, col: usize) -> Option<Range<usize>> {
    at.cells.get(row)?.get(col).cloned()
}

/// The cell a grid step lands on, or `None` at the table's edge.
///
/// `Next` and `Previous` follow Tab's wrap between rows; the arrows stay in
/// the table, so moving past the header or the last row returns `None` and
/// lets ordinary cursor movement leave the table.
#[must_use]
pub fn cell_step(at: &TableAt, direction: CellStep) -> Option<(usize, usize)> {
    cell_step_from(at, (at.row, at.col), direction)
}

/// The cell one grid step from `cell`, or `None` at the table's edge.
///
/// The arrows stay in the table, so moving past the header or the last row
/// returns `None`; `Next` and `Previous` wrap between rows like Tab.
#[must_use]
pub fn cell_step_from(
    at: &TableAt,
    cell: (usize, usize),
    direction: CellStep,
) -> Option<(usize, usize)> {
    let rows = at.table.rows.len();
    let cols = at.table.columns();
    if rows == 0 || cols == 0 {
        return None;
    }
    let row = cell.0.min(rows.saturating_sub(1));
    let col = cell.1.min(cols.saturating_sub(1));
    match direction {
        CellStep::Next => {
            if col.saturating_add(1) < cols {
                Some((row, col.saturating_add(1)))
            } else if row.saturating_add(1) < rows {
                Some((row.saturating_add(1), 0))
            } else {
                None
            }
        }
        CellStep::Previous => {
            if col > 0 {
                Some((row, col.saturating_sub(1)))
            } else if row > 0 {
                Some((row.saturating_sub(1), cols.saturating_sub(1)))
            } else {
                None
            }
        }
        CellStep::Up => row.checked_sub(1).map(|row| (row, col)),
        CellStep::Down => (row.saturating_add(1) < rows).then_some((row.saturating_add(1), col)),
        CellStep::Left => col.checked_sub(1).map(|col| (row, col)),
        CellStep::Right => (col.saturating_add(1) < cols).then_some((row, col.saturating_add(1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `cmd` with the cursor at the first byte of `cell` in `src`.
    fn run(src: &str, cursor: &str, cmd: TableCommand) -> String {
        let offset = src.find(cursor).expect("the cursor text is in the table");
        let at = table_at(src, offset).expect("the cursor is in a table");
        let edit = apply(&at, cmd).expect("the command applies");
        let mut out = src.to_string();
        out.replace_range(at.span.clone(), &edit.text);
        out
    }

    const PADDED: &str = "| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n";

    /// Drags `from` into the gap `slot` and returns the document and where
    /// the cursor landed in it.
    fn dragged(src: &str, axis: Axis, from: usize, slot: usize) -> Option<(String, usize)> {
        let at = table_at(src, 2).expect("a table");
        let edit = move_line(&at, axis, from, slot)?;
        let mut out = src.to_string();
        out.replace_range(at.span.clone(), &edit.text);
        Some((out, at.span.start + edit.cursor))
    }

    const THREE: &str =
        "| A | B | C |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n| 4 | 5 | 6 |\n| 7 | 8 | 9 |\n";

    #[test]
    fn a_dragged_row_lands_in_the_gap_and_the_cursor_in_its_first_cell() {
        // Probe of 2026-11-08. The header is row 0, so the rows 1, 4 and 7 are 1, 2 and 3:
        // row 4 below 7, row 4 above 1, row 1 below 4, row 7 above 4.
        let (out, at) = dragged(THREE, Axis::Row, 2, 4).unwrap();
        assert_eq!(
            out,
            "| A   | B   | C   |\n| --- | --- | --- |\n| 1   | 2   | 3   |\n| 7   | 8   | 9   |\n| 4   | 5   | 6   |\n"
        );
        assert_eq!(&out[at..at + 1], "4");
        let (out, _) = dragged(THREE, Axis::Row, 2, 1).unwrap();
        assert!(out.contains("| 4   | 5   | 6   |\n| 1   | 2   | 3   |\n| 7   | 8   | 9   |\n"));
        let (out, _) = dragged(THREE, Axis::Row, 1, 3).unwrap();
        assert!(out.contains("| 4   | 5   | 6   |\n| 1   | 2   | 3   |\n| 7   | 8   | 9   |\n"));
        let (out, _) = dragged(THREE, Axis::Row, 3, 2).unwrap();
        assert!(out.contains("| 1   | 2   | 3   |\n| 7   | 8   | 9   |\n| 4   | 5   | 6   |\n"));
    }

    #[test]
    fn a_dragged_column_takes_its_alignment_and_the_cursor_goes_to_its_header() {
        let src = "| A | B | C |\n| --- | :-: | --: |\n| 1 | 2 | 3 |\n";
        let (out, at) = dragged(src, Axis::Column, 1, 3).unwrap();
        assert_eq!(
            out,
            "| A   |   C |  B  |\n| --- | --: | :-: |\n| 1   |   3 |  2  |\n"
        );
        assert_eq!(&out[at..at + 3], " B ");
        let (out, _) = dragged(src, Axis::Column, 1, 0).unwrap();
        assert!(out.starts_with("|  B  | A   |   C |\n| :-: | --- | --: |\n"));
    }

    #[test]
    fn the_header_is_a_row_that_can_be_dragged() {
        let (out, _) = dragged(THREE, Axis::Row, 0, 2).unwrap();
        assert!(out.starts_with("| 1   | 2   | 3   |\n| --- | --- | --- |\n| A   | B   | C   |\n"));
    }

    #[test]
    fn the_plus_bars_append_a_row_below_and_a_column_to_the_right() {
        // The bytes and the cursor left after a click on each bar.
        let src = "intro\n\n| A   | B   | C   |\n| --- | --- | --- |\n| 1   | 2   | 3   |\n| 4   | 5   | 6   |\n| 7   | 8   | 9   |\n\nafter\n";
        let at = table_at(src, src.find("| A").unwrap()).expect("a table");
        let row = append_line(&at, Axis::Row).expect("a row appends");
        let mut out = src.to_string();
        out.replace_range(at.span.clone(), &row.text);
        assert_eq!(
            out,
            "intro\n\n| A   | B   | C   |\n| --- | --- | --- |\n| 1   | 2   | 3   |\n| 4   | 5   | 6   |\n| 7   | 8   | 9   |\n|     |     |     |\n\nafter\n"
        );
        // The new row's first cell, at the cell's start as every edit's
        // cursor is.
        let cursor = at.span.start + row.cursor;
        assert_eq!(&out[cursor - 2..cursor + 5], "|     |");
        assert_eq!(out[..cursor].matches('\n').count(), 7);

        let col = append_line(&at, Axis::Column).expect("a column appends");
        let mut out = src.to_string();
        out.replace_range(at.span.clone(), &col.text);
        assert_eq!(
            out,
            "intro\n\n| A   | B   | C   |     |\n| --- | --- | --- | --- |\n| 1   | 2   | 3   |     |\n| 4   | 5   | 6   |     |\n| 7   | 8   | 9   |     |\n\nafter\n"
        );
        // The new column's header cell, on the header line.
        let cursor = at.span.start + col.cursor;
        assert_eq!(&out[cursor - 2..cursor + 5], "|     |");
        assert_eq!(out[..cursor].matches('\n').count(), 2);
    }

    #[test]
    fn a_drop_that_changes_nothing_writes_nothing() {
        // Either gap beside the line, and a gap that is not there.
        assert!(dragged(THREE, Axis::Row, 2, 2).is_none());
        assert!(dragged(THREE, Axis::Row, 2, 3).is_none());
        assert!(dragged(THREE, Axis::Column, 0, 1).is_none());
        assert!(dragged(THREE, Axis::Row, 2, 9).is_none());
        assert_eq!(move_destination(3, 5), 4);
        assert_eq!(move_destination(3, 2), 2);
    }

    #[test]
    fn any_command_rewrites_the_whole_table() {
        // Every cell is padded, however the table was written.
        assert_eq!(
            run("|A|B|\n|-|-|\n|1|2|\n|3|4|\n", "1", TableCommand::RowAfter),
            "| A   | B   |\n| --- | --- |\n| 1   | 2   |\n|     |     |\n| 3   | 4   |\n"
        );
        // Outer pipes are added to a table written without them.
        assert_eq!(
            run("A | B\n--- | ---\n1 | 2\n", "1 |", TableCommand::RowAfter),
            "| A   | B   |\n| --- | --- |\n| 1   | 2   |\n|     |     |\n"
        );
    }

    #[test]
    fn rows_are_added_moved_copied_and_deleted() {
        assert_eq!(
            run(PADDED, "1", TableCommand::RowBefore),
            "| A   | B   |\n| --- | --- |\n|     |     |\n| 1   | 2   |\n| 3   | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "1", TableCommand::RowAfter),
            "| A   | B   |\n| --- | --- |\n| 1   | 2   |\n|     |     |\n| 3   | 4   |\n"
        );
        // The first body row has nowhere to go: it does not swap with the
        // header (the command is hidden there). The second
        // swaps with the first.
        let first = table_at(PADDED, PADDED.find('1').unwrap()).unwrap();
        assert_eq!(apply(&first, TableCommand::RowUp), None);
        assert_eq!(
            run(PADDED, "3", TableCommand::RowUp),
            "| A   | B   |\n| --- | --- |\n| 3   | 4   |\n| 1   | 2   |\n"
        );
        assert_eq!(
            run(PADDED, "1", TableCommand::RowDown),
            "| A   | B   |\n| --- | --- |\n| 3   | 4   |\n| 1   | 2   |\n"
        );
        assert_eq!(
            run(PADDED, "1", TableCommand::RowCopy),
            "| A   | B   |\n| --- | --- |\n| 1   | 2   |\n| 1   | 2   |\n| 3   | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "1", TableCommand::RowDelete),
            "| A   | B   |\n| --- | --- |\n| 3   | 4   |\n"
        );
        // Deleting the header promotes the row below it.
        assert_eq!(
            run(PADDED, "A", TableCommand::RowDelete),
            "| 1   | 2   |\n| --- | --- |\n| 3   | 4   |\n"
        );
    }

    #[test]
    fn columns_are_added_moved_copied_and_deleted() {
        assert_eq!(
            run(PADDED, "A", TableCommand::ColBefore),
            "|     | A   | B   |\n| --- | --- | --- |\n|     | 1   | 2   |\n|     | 3   | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "A", TableCommand::ColAfter),
            "| A   |     | B   |\n| --- | --- | --- |\n| 1   |     | 2   |\n| 3   |     | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "A", TableCommand::ColRight),
            "| B   | A   |\n| --- | --- |\n| 2   | 1   |\n| 4   | 3   |\n"
        );
        assert_eq!(
            run(PADDED, "B", TableCommand::ColLeft),
            "| B   | A   |\n| --- | --- |\n| 2   | 1   |\n| 4   | 3   |\n"
        );
        assert_eq!(
            run(PADDED, "A", TableCommand::ColCopy),
            "| A   | A   | B   |\n| --- | --- | --- |\n| 1   | 1   | 2   |\n| 3   | 3   | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "A", TableCommand::ColDelete),
            "| B   |\n| --- |\n| 2   |\n| 4   |\n"
        );
    }

    /// A ragged table is re-padded as a click into a cell re-pads it, the
    /// cursor staying in the cell; one already padded renders to itself.
    #[test]
    fn repad_pads_every_cell_and_keeps_the_cursor_in_its_cell() {
        let text = "x\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4444 |\n\ny\n";
        let at = table_at(text, text.find("| 3").unwrap() + 2).expect("a table");
        let edit = repad(&at);
        assert_eq!(
            edit.text,
            "| A   | B    |\n| --- | ---- |\n| 1   | 2    |\n| 3   | 4444 |"
        );
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 1], "3");
        let padded = format!("x\n\n{}\n\ny\n", edit.text);
        let at = table_at(&padded, padded.find("| 3").unwrap() + 2).expect("a table");
        assert_eq!(repad(&at).text, edit.text);
    }

    #[test]
    fn alignment_sets_the_delimiter_and_repads_the_column() {
        assert_eq!(
            run(PADDED, "B", TableCommand::AlignLeft),
            "| A   | B   |\n| --- | :-- |\n| 1   | 2   |\n| 3   | 4   |\n"
        );
        assert_eq!(
            run(PADDED, "B", TableCommand::AlignCenter),
            "| A   |  B  |\n| --- | :-: |\n| 1   |  2  |\n| 3   |  4  |\n"
        );
        assert_eq!(
            run(PADDED, "B", TableCommand::AlignRight),
            "| A   |   B |\n| --- | --: |\n| 1   |   2 |\n| 3   |   4 |\n"
        );
        // Wider columns grow the delimiter and keep the odd space right.
        let ragged = "| Long header | B |\n| --- | ------ |\n| x | yyyyyy |\n| z | w |\n";
        assert_eq!(
            run(ragged, "yyyyyy", TableCommand::AlignCenter),
            "| Long header |   B    |\n| ----------- | :----: |\n| x           | yyyyyy |\n| z           |   w    |\n"
        );
        assert_eq!(
            run(ragged, "yyyyyy", TableCommand::AlignRight),
            "| Long header |      B |\n| ----------- | -----: |\n| x           | yyyyyy |\n| z           |      w |\n"
        );
    }

    #[test]
    fn existing_alignments_survive_an_edit() {
        let aligned = "| A | B | C |\n| :-- | :-: | --: |\n| 1 | 2 | 3 |\n";
        assert_eq!(
            run(aligned, "A", TableCommand::RowAfter),
            "| A   |  B  |   C |\n| :-- | :-: | --: |\n|     |     |     |\n| 1   |  2  |   3 |\n"
        );
        // Alignment travels with the column it belongs to.
        assert_eq!(
            run(aligned, "A", TableCommand::ColRight),
            "|  B  | A   |   C |\n| :-: | :-- | --: |\n|  2  | 1   |   3 |\n"
        );
        assert_eq!(
            run(aligned, "A", TableCommand::ColCopy),
            "| A   | A   |  B  |   C |\n| :-- | :-- | :-: | --: |\n| 1   | 1   |  2  |   3 |\n"
        );
        assert_eq!(
            run(aligned, "A", TableCommand::ColDelete),
            "|  B  |   C |\n| :-: | --: |\n|  2  |   3 |\n"
        );
    }

    #[test]
    fn short_rows_are_filled_out_and_escapes_are_kept() {
        assert_eq!(
            run(
                "| A | B | C |\n| --- | --- | --- |\n| 1 |\n",
                "1",
                TableCommand::RowAfter
            ),
            "| A   | B   | C   |\n| --- | --- | --- |\n| 1   |     |     |\n|     |     |     |\n"
        );
        // `\|` keeps the cell whole, and the escape is written back.
        let escaped = "| a | b |\n| --- | --- |\n| x \\| y | [[Alpha]] |\n";
        assert_eq!(
            run(escaped, "Alpha", TableCommand::RowAfter),
            "| a      | b         |\n| ------ | --------- |\n| x \\| y | [[Alpha]] |\n|        |           |\n"
        );
    }

    #[test]
    fn a_header_the_parser_rejects_is_not_a_table() {
        // A `|` inside a code span splits a cell, so this header has three
        // cells against the delimiter's two and GFM makes it a paragraph.
        // A looser table editor would rewrite it into a three-column table,
        // but this acts on what the parser calls a table, so the command does
        // not apply rather than turning prose into one.
        let rich = "| `a|b` | **bold** |\n| --- | --- |\n| x | y |\n";
        assert!(table_at(rich, rich.find("bold").unwrap()).is_none());
    }

    #[test]
    fn a_command_that_cannot_apply_writes_nothing() {
        let at = table_at(PADDED, PADDED.find('A').unwrap()).unwrap();
        // Nothing is above the header, nothing is left of the first column.
        assert_eq!(apply(&at, TableCommand::RowUp), None);
        assert_eq!(apply(&at, TableCommand::ColLeft), None);
        assert!(!applies(&at, TableCommand::RowUp));
        assert!(applies(&at, TableCommand::RowDown));
        // The first body row cannot move up either, and the last cannot
        // move down.
        let at = table_at(PADDED, PADDED.find('1').unwrap()).unwrap();
        assert!(!applies(&at, TableCommand::RowUp));
        assert!(applies(&at, TableCommand::RowDown));
        let at = table_at(PADDED, PADDED.find('3').unwrap()).unwrap();
        assert!(applies(&at, TableCommand::RowUp));
        assert!(!applies(&at, TableCommand::RowDown));
        let one = "| A |\n| --- |\n| 1 |\n";
        let at = table_at(one, one.find('1').unwrap()).unwrap();
        assert_eq!(apply(&at, TableCommand::ColDelete), None);
    }

    #[test]
    fn the_cursor_is_found_in_the_right_cell() {
        let at = table_at(PADDED, PADDED.find('4').unwrap()).unwrap();
        assert_eq!((at.row, at.col), (2, 1));
        // The delimiter belongs to the header, whose alignment it carries.
        let at = table_at(PADDED, PADDED.find("---").unwrap()).unwrap();
        assert_eq!(at.row, 0);
        // Text outside any table is not in one.
        let src = "para\n\n| A |\n| --- |\n| 1 |\n\nafter\n";
        assert!(table_at(src, 0).is_none());
        assert!(table_at(src, src.find("after").unwrap()).is_none());
        assert!(table_at(src, src.find('1').unwrap()).is_some());
    }

    #[test]
    fn typed_cell_text_keeps_the_row_whole() {
        assert_eq!(cell_text("plain"), "plain");
        // A bare pipe would split the cell; an escaped one is already safe.
        assert_eq!(cell_text("x|y"), "x\\|y");
        assert_eq!(cell_text("x\\|y"), "x\\|y");
        assert_eq!(cell_text("a|b|c"), "a\\|b\\|c");
        // A newline would end the row.
        assert_eq!(cell_text("two\nlines"), "two lines");
        assert_eq!(cell_text("`a|b`"), "`a\\|b`");
        // A backslash typed just before the pipe already escapes it.
        assert_eq!(cell_text_after("|", "x\\"), "|");
        assert_eq!(cell_text_after("|", "x\\\\"), "\\|");
    }

    #[test]
    fn a_following_list_item_or_heading_ends_the_table() {
        let source = "| a | b |\n|---|---|\n| 1 | 2 |\n- x [[N|a]]\n";
        let table = table_at(source, source.find('1').expect("a cell")).expect("a table");
        assert_eq!(table.span.end, source.find("\n- x").expect("the list item"));
        assert!(ends_table("- see [[Note|alias]]"));
        assert!(ends_table("## A | B"));
        assert!(ends_table("> [[a|b]]"));
        assert!(!ends_table("| a | b |"));
    }

    #[test]
    fn insert_writes_an_empty_two_by_two_table() {
        let edit = insert_table();
        assert_eq!(edit.text, "\n|     |     |\n| --- | --- |\n|     |     |\n");
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 5], "     ");
    }

    #[test]
    fn the_cursor_lands_in_the_cell_it_was_in() {
        // The cell the cursor was in, in the rewritten table.
        let at = table_at(PADDED, PADDED.find('4').unwrap()).unwrap();
        let edit = apply(&at, TableCommand::RowCopy).unwrap();
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 1], "4");
        let at = table_at(PADDED, PADDED.find('A').unwrap()).unwrap();
        let edit = apply(&at, TableCommand::ColAfter).unwrap();
        // The new column is empty, and the cursor sits in it.
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 3], "   ");
        // A multibyte cell still lands on a character boundary.
        let wide = "| é | b |\n| --- | --- |\n| ü | x |\n";
        let at = table_at(wide, wide.find('x').unwrap()).unwrap();
        let edit = apply(&at, TableCommand::RowAfter).unwrap();
        assert!(edit.text.is_char_boundary(edit.cursor));
    }
    #[test]
    fn grid_steps_walk_cells_and_wrap_like_tab() {
        let at = table_at(PADDED, PADDED.find('A').unwrap()).unwrap();
        assert_eq!(cell_step(&at, CellStep::Right), Some((0, 1)));
        assert_eq!(cell_step(&at, CellStep::Left), None);
        assert_eq!(cell_step(&at, CellStep::Down), Some((1, 0)));
        assert_eq!(cell_step(&at, CellStep::Up), None);
        let last = table_at(PADDED, PADDED.find('4').unwrap()).unwrap();
        assert_eq!(cell_step(&last, CellStep::Next), None);
        let second = table_at(PADDED, PADDED.find('2').unwrap()).unwrap();
        assert_eq!(cell_step(&second, CellStep::Next), Some((2, 0)));
        assert_eq!(cell_step(&second, CellStep::Previous), Some((1, 0)));
        let first_body = table_at(PADDED, PADDED.find('1').unwrap()).unwrap();
        assert_eq!(cell_step(&first_body, CellStep::Previous), Some((0, 1)));
        assert_eq!(
            cell_bounds(&at, 0, 0).map(|range| PADDED[range].to_owned()),
            Some("A".to_owned())
        );
    }

    #[test]
    fn cells_beyond_the_header_are_kept() {
        let source = "| a | b |\n| --- | --- |\n| 1 | 2 | done |\n";
        let at = table_at(source, source.len() - 3).expect("a table");
        assert!(at.table.render().contains("done"), "{}", at.table.render());
    }

    #[test]
    fn a_nested_table_keeps_its_indentation() {
        let source = "- item\n\n  | a | b |\n  |---|---|\n  | 1 | 2 |\n";
        let at = table_at(source, source.find('1').unwrap()).expect("a table");
        assert_eq!(at.indent, "  ");
        let edit = apply(&at, TableCommand::AlignRight).expect("applies");
        assert_eq!(
            edit.text,
            "  |   a | b   |\n  | --: | --- |\n  |   1 | 2   |"
        );
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 3], "  1");
        let mut out = source.to_string();
        out.replace_range(at.span.clone(), &edit.text);
        assert_eq!(
            out,
            "- item\n\n  |   a | b   |\n  | --: | --- |\n  |   1 | 2   |\n"
        );
        // The other table writers inherit the same indentation.
        let repadded = repad(&at);
        assert!(repadded.text.lines().all(|line| line.starts_with("  |")));
        let moved = move_line(&at, Axis::Row, 1, 0).expect("moves");
        assert!(moved.text.lines().all(|line| line.starts_with("  |")));
        let appended = append_line(&at, Axis::Row).expect("appends");
        assert!(appended.text.lines().all(|line| line.starts_with("  |")));
    }

    #[test]
    fn a_pipe_table_inside_code_or_frontmatter_is_not_a_table() {
        let table = "|A|B|\n|-|-|\n|1|2|";
        for source in [
            format!("```markdown\n{table}\n```"),
            format!("~~~\n```\n{table}\n~~~"),
            format!("````\n```\n{table}\n````"),
            format!("```\nunclosed\n{table}"),
            format!("> ```\n> a\n{table}\n").replace("\n|", "\n> |"),
            format!("---\nx: |\n{table}\n---\n"),
            "text\n\n    |A|B|\n    |-|-|\n    |1|2|".to_owned(),
        ] {
            let at = source.find('1').expect("a cell");
            assert!(table_at(&source, at).is_none(), "{source:?}");
            assert!(tables(&source).is_empty(), "{source:?}");
        }
        let after = format!("```\ncode\n```\n{table}");
        assert_eq!(tables(&after).len(), 1);
    }

    #[test]
    fn typed_text_is_in_a_cell_only_inside_header_and_body_rows() {
        let text = "| a | b |\n|---|---|\n| c | d |\ntail";
        assert!(in_cell(text, 2));
        assert!(in_cell(text, text.find('d').unwrap_or_default()));
        assert!(!in_cell(text, 0), "before the first pipe");
        assert!(!in_cell(text, 9), "after the closing pipe");
        assert!(
            !in_cell(text, text.find("---").unwrap_or_default()),
            "delimiter"
        );
        assert!(!in_cell(text, text.len()));
        let open = "a | b\n--|--\nc | d";
        assert!(in_cell(open, 0));
        assert!(in_cell(open, open.len()));
        let fenced = "```\n| a |\n|---|\n| b |\n```";
        assert!(!in_cell(fenced, fenced.find('b').unwrap_or_default()));
    }

    #[test]
    fn a_table_is_found_from_any_of_its_lines_among_other_pipe_lines() {
        let text = "x | y\n| a |\n|---|\n| b |\nc | d\n\n| e |\n|---|";
        assert_eq!(tables(text).len(), 2);
        let second = text.find('b').unwrap_or_default();
        let found = table_at(text, second).map(|at| (at.span.start, at.row));
        assert_eq!(found, Some((6, 1)));
        assert!(table_at(text, 0).is_none(), "above the header");
        assert!(table_at(text, text.find('e').unwrap_or_default()).is_some());
    }

    #[test]
    fn a_cell_range_covers_the_cells_between_two_corners() {
        let range = CellRange::of((2, 1), (0, 0));
        assert_eq!(
            range,
            CellRange {
                top: 0,
                bottom: 2,
                start: 0,
                end: 1
            }
        );
        assert_eq!(
            (range.rows(), range.columns(), range.cell_count()),
            (3, 2, 6)
        );
        assert!(range.contains(1, 1));
        assert!(!range.contains(3, 0));
        assert_eq!(range.cells().count(), 6);
        assert_eq!(CellRange::of((5, 5), (6, 6)).clamp(3, 2), None);
        assert_eq!(
            CellRange::of((1, 1), (9, 9)).clamp(3, 2),
            Some(CellRange {
                top: 1,
                bottom: 2,
                start: 1,
                end: 1
            })
        );
    }

    #[test]
    fn clearing_cells_empties_the_block_and_keeps_its_shape() {
        let at = table_at(PADDED, PADDED.find('1').unwrap()).expect("a table");
        let edit = clear_cells(&at, CellRange::of((1, 0), (2, 1))).expect("clears");
        assert_eq!(
            edit.text,
            "| A   | B   |\n| --- | --- |\n|     |     |\n|     |     |"
        );
        // The cursor stays in the cell it was in.
        assert_eq!(&edit.text[edit.cursor..edit.cursor + 1], " ");
        let header = table_at(PADDED, PADDED.find('A').unwrap()).expect("a table");
        let edit = clear_cells(&header, CellRange::of((0, 0), (0, 0))).expect("clears");
        assert!(edit.text.starts_with("|     | B   |\n| --- | --- |"));
        // Nothing left to clear means no edit.
        assert!(clear_cells(&at, CellRange::of((1, 0), (1, 1))).is_some());
        let empty = table_at(edit.text.as_str(), 2).expect("a table");
        assert_eq!(clear_cells(&empty, CellRange::of((0, 0), (0, 0))), None);
    }

    #[test]
    fn deleting_a_range_removes_every_row_or_column_in_it() {
        let at = table_at(PADDED, PADDED.find('1').unwrap()).expect("a table");
        let edit = delete_rows(&at, CellRange::of((1, 0), (2, 1))).expect("deletes");
        assert_eq!(edit.text, "| A   | B   |\n| --- | --- |");
        // Deleting the header promotes the row below it.
        let edit = delete_rows(&at, CellRange::of((0, 0), (0, 1))).expect("deletes");
        assert_eq!(edit.text, "| 1   | 2   |\n| --- | --- |\n| 3   | 4   |");
        // The last row standing cannot go.
        let one = "| A |\n| --- |\n| 1 |\n";
        let at = table_at(one, one.find('1').unwrap()).expect("a table");
        assert_eq!(delete_rows(&at, CellRange::of((0, 0), (1, 0))), None);

        let at = table_at(PADDED, PADDED.find('1').unwrap()).expect("a table");
        let edit = delete_columns(&at, CellRange::of((0, 0), (2, 0))).expect("deletes");
        assert_eq!(edit.text, "| B   |\n| --- |\n| 2   |\n| 4   |");
        let edit = delete_columns(&at, CellRange::of((0, 1), (2, 1))).expect("deletes");
        assert_eq!(edit.text, "| A   |\n| --- |\n| 1   |\n| 3   |");
        let narrow = "| A |\n| --- |\n| 1 |\n";
        let at = table_at(narrow, narrow.find('1').unwrap()).expect("a table");
        assert_eq!(delete_columns(&at, CellRange::of((0, 0), (1, 0))), None);
    }

    #[test]
    fn a_copied_range_is_tab_separated_rows() {
        let at = table_at(PADDED, PADDED.find('1').unwrap()).expect("a table");
        assert_eq!(
            copy_cells(&at, CellRange::of((0, 0), (2, 1))),
            "A\tB\n1\t2\n3\t4"
        );
        assert_eq!(copy_cells(&at, CellRange::of((1, 1), (1, 1))), "2");
        assert_eq!(copy_cells(&at, CellRange::of((9, 9), (9, 9))), "");
    }

    #[test]
    fn the_clear_cell_command_empties_only_its_cell() {
        assert_eq!(
            run(PADDED, "1", TableCommand::CellClear),
            "| A   | B   |\n| --- | --- |\n|     | 2   |\n| 3   | 4   |\n"
        );
        let empty = "| A | B |\n| --- | --- |\n|   | 2 |\n";
        let at = table_at(empty, empty.find("   |").unwrap() + 1).expect("a table");
        assert!(!applies(&at, TableCommand::CellClear));
    }

    #[test]
    fn a_grid_step_can_start_from_any_cell() {
        let at = table_at(PADDED, PADDED.find('A').unwrap()).expect("a table");
        assert_eq!(cell_step_from(&at, (2, 1), CellStep::Left), Some((2, 0)));
        assert_eq!(cell_step_from(&at, (2, 1), CellStep::Down), None);
        assert_eq!(cell_step_from(&at, (0, 1), CellStep::Next), Some((1, 0)));
    }
}
