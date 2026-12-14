use super::*;

pub(super) fn cell_display(cell: &painit_core::bases::Cell) -> Option<String> {
    match cell.kind {
        CellKind::Checkbox => Some(if matches!(cell.value, Value::Bool(true)) {
            "✓".to_owned()
        } else {
            String::new()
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

/// The index of a row in the table's flat row list.
pub(super) fn global_row(table: &Table, row: &Row) -> usize {
    table
        .rows
        .iter()
        .position(|candidate| candidate.file.path == row.file.path)
        .unwrap_or(0)
}

pub(super) fn column_editable(table: &Table, column: usize) -> bool {
    matches!(
        table.columns.get(column).map(|column| &column.source),
        Some(ColumnSource::Property(_))
    )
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

// ---- loading ---------------------------------------------------------------
