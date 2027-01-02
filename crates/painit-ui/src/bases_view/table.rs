use super::*;
use std::ops::Range;

pub(super) fn cell_display(cell: &painit_core::bases::Cell) -> Option<String> {
    match cell.kind {
        // An unchecked box stays visible so a card or list can check it again.
        CellKind::Checkbox => Some(if matches!(cell.value, Value::Bool(true)) {
            "✓".to_owned()
        } else {
            "☐".to_owned()
        }),
        CellKind::Text | CellKind::Number => (!cell.text.is_empty()).then(|| cell.text.clone()),
    }
}

/// The first column's rendered value, or the file name when it is empty.
pub(super) fn row_title(row: &Row) -> String {
    row.cells
        .first()
        .and_then(cell_display)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| row.file.name.clone())
}

/// The flat row index where each shown group starts, in `Table::groups` order.
///
/// `Table::rows` is the shown groups flattened, so a group's rows sit at a
/// known offset; walking the groups avoids searching the whole row list once
/// per rendered row.
pub(super) fn group_row_offsets(table: &Table) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(table.groups.len());
    let mut next = 0_usize;
    for group in &table.groups {
        offsets.push(next);
        next = next.saturating_add(group.rows.len());
    }
    offsets
}

pub(super) fn column_editable(table: &Table, column: usize) -> bool {
    matches!(
        table.columns.get(column).map(|column| &column.source),
        Some(ColumnSource::Property(_))
    )
}

/// Whether a row's file is a note whose frontmatter the view may write.
///
/// The base file itself can be listed as a row, and it has no frontmatter: a
/// write to it would put a YAML block into the `.base` file.
pub(super) fn row_editable(row: &Row) -> bool {
    crate::vault_files::has_markdown_extension(&row.file.fullname)
}

/// The remaining columns' rendered values with their column indices.
pub(super) fn row_body_cells(row: &Row) -> Vec<(usize, String)> {
    row.cells
        .iter()
        .enumerate()
        .skip(1)
        .filter_map(|(column, cell)| cell_display(cell).map(|text| (column, text)))
        .filter(|(_, text)| !text.is_empty())
        .collect()
}

pub(super) fn list_marker(markers: Markers, number: usize) -> Option<String> {
    match markers {
        Markers::Bullet => Some("•".to_owned()),
        Markers::Number => Some(format!("{number}.")),
        Markers::None => None,
    }
}

/// The rows and columns a selection may cover at `row`.
///
/// A grouped table confines a selection to the group its cursor is in. The
/// table flattens the shown groups in order into `Table::rows` (see
/// `painit_core::bases::table::build`), so cumulative group lengths are the
/// row ordinals of each group. A view without `groupBy` has one group holding
/// every row, which is the same bounds as the whole table.
pub(super) fn table_bounds(table: &Table, row: usize) -> Bounds {
    let columns = table.columns.len();
    let whole = Bounds {
        first_row: 0,
        last_row: table.rows.len().saturating_sub(1),
        columns,
    };
    if columns == 0 || table.rows.is_empty() || table.groups.is_empty() {
        return whole;
    }
    let mut first = 0usize;
    for group in &table.groups {
        let len = group.rows.len();
        if len == 0 {
            continue;
        }
        let last = first + len - 1;
        if row >= first && row <= last {
            return Bounds {
                first_row: first,
                last_row: last.min(table.rows.len() - 1),
                columns,
            };
        }
        first = last + 1;
    }
    whole
}

/// Moves the cursor by one step, dropping any range, through the core
/// selection's own bounds clamp.
pub(super) fn move_cursor(selection: &mut Selection, d_row: i32, d_col: i32, bounds: Bounds) {
    selection.collapse();
    selection.extend(d_row, d_col, bounds);
    selection.collapse();
}

/// Keeps a selection inside a reloaded table's rows, columns and group.
pub(super) fn clamp_selection(selection: &mut Selection, table: &Table) {
    let rows = table.rows.len();
    let columns = table.columns.len();
    if rows == 0 || columns == 0 {
        *selection = Selection::at((0, 0));
        return;
    }
    let clamp_cell = |(row, col): CellAt| (row.min(rows - 1), col.min(columns - 1));
    let mut cursor = clamp_cell(selection.cursor);
    let bounds = table_bounds(table, cursor.0);
    if bounds.columns == 0 {
        *selection = Selection::at((0, 0));
        return;
    }
    cursor.0 = cursor.0.clamp(bounds.first_row, bounds.last_row);
    cursor.1 = cursor.1.min(bounds.columns - 1);
    selection.cursor = cursor;
    if let Some(corner) = selection.corner.as_mut() {
        let (row, col) = clamp_cell(*corner);
        *corner = (
            row.clamp(bounds.first_row, bounds.last_row),
            col.min(bounds.columns - 1),
        );
    }
    if let Some(all) = selection.all.as_mut() {
        let top = all.top.min(rows - 1).max(bounds.first_row);
        let bottom = all.bottom.min(rows - 1).min(bounds.last_row);
        let start = all.start.min(columns - 1);
        let end = all.end.min(columns - 1);
        if top <= bottom && start <= end {
            *all = CellRange {
                top,
                bottom,
                start,
                end,
            };
        } else {
            selection.all = None;
        }
    }
}

/// The clipboard text and typed values of a range copied from the table.
pub(super) struct CopiedGrid {
    pub text: String,
    pub cells: Vec<Vec<CopiedCell>>,
}

/// Copies `range` as TSV strings and typed note property values. A column
/// that is not a note property copies as `None`, which a paste skips.
pub(super) fn copy_grid(table: &Table, range: CellRange) -> CopiedGrid {
    let mut text_rows = Vec::new();
    let mut type_rows = Vec::new();
    for row_ix in range.top..=range.bottom {
        let row = table.rows.get(row_ix);
        let mut texts = Vec::new();
        let mut cells = Vec::new();
        for col in range.start..=range.end {
            let cell = row.and_then(|row| row.cells.get(col));
            texts.push(cell.map_or_else(String::new, |cell| copy_text(&cell.value)));
            let editable = matches!(
                table.columns.get(col).map(|column| &column.source),
                Some(ColumnSource::Property(_))
            );
            cells.push(if editable {
                cell.map(|cell| copied_value(&cell.value))
            } else {
                None
            });
        }
        text_rows.push(texts);
        type_rows.push(cells);
    }
    CopiedGrid {
        text: encode_tsv(&text_rows),
        cells: type_rows,
    }
}

/// One note's property writes, ready for `yaml::write_note_properties`.
pub(super) struct RowWrites {
    pub note_path: String,
    pub values: Vec<(String, SelectionValue)>,
}

/// Turns planned writes into one batch per row, naming each column's note
/// property. Rows without a property column are skipped.
pub(super) fn plan_row_writes(table: &Table, writes: &[CellWrite]) -> Vec<RowWrites> {
    by_row(writes)
        .into_iter()
        .filter_map(|(row_ix, columns)| {
            let row = table.rows.get(row_ix)?;
            if !row_editable(row) {
                return None;
            }
            let values: Vec<(String, SelectionValue)> = columns
                .into_iter()
                .filter_map(|(col, value)| {
                    let ColumnSource::Property(property) = &table.columns.get(col)?.source else {
                        return None;
                    };
                    Some((property.clone(), value))
                })
                .collect();
            if values.is_empty() {
                return None;
            }
            Some(RowWrites {
                note_path: row.file.path.clone(),
                values,
            })
        })
        .collect()
}

// ---- loading ---------------------------------------------------------------

// ---- virtualised layouts ---------------------------------------------------

/// One entry of a virtualised list: only the visible ones become elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Item {
    Header {
        group: usize,
    },
    /// A list line, numbered within its group.
    Row {
        row: usize,
        number: usize,
    },
    /// The cards that share one line of the grid.
    Line {
        rows: Range<usize>,
    },
}

/// The rows of each group, or all rows as one section.
pub(super) fn sections(table: &Table, grouped: bool) -> Vec<(Option<usize>, Range<usize>)> {
    if !grouped || table.groups.is_empty() {
        return vec![(None, 0..table.rows.len())];
    }
    table
        .groups
        .iter()
        .zip(group_row_offsets(table))
        .enumerate()
        .map(|(index, (group, offset))| (Some(index), offset..offset + group.rows.len()))
        .collect()
}

pub(super) fn list_items(table: &Table, grouped: bool) -> Vec<Item> {
    let mut items = Vec::new();
    for (group, rows) in sections(table, grouped) {
        items.extend(group.map(|group| Item::Header { group }));
        items.extend(rows.enumerate().map(|(index, row)| Item::Row {
            row,
            number: index + 1,
        }));
    }
    items
}

pub(super) fn card_items(table: &Table, grouped: bool, per_line: usize) -> Vec<Item> {
    let per_line = per_line.max(1);
    let mut items = Vec::new();
    for (group, rows) in sections(table, grouped) {
        items.extend(group.map(|group| Item::Header { group }));
        let end = rows.end;
        items.extend(rows.step_by(per_line).map(|start| Item::Line {
            rows: start..end.min(start + per_line),
        }));
    }
    items
}
