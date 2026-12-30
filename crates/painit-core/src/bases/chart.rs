//! The points a chart view draws, aggregated from a resolved [`Table`].
//!
//! A chart view has no editing of its own: it reads the same rows, filters,
//! sort, limit and grouping the other layouts do, then folds those rows into
//! one point per x value. The work lives here rather than in the UI so the
//! folding rules are testable without a window.

use indexmap::IndexMap;

use crate::bases::base::GroupBy;
use crate::bases::cell::text_of;
use crate::bases::layout::{ChartAggregate, ChartLayout};
use crate::bases::table::{Table, qualified_id};
use crate::bases::value::Value;

/// One drawn value: the category label on the x axis and the aggregated
/// number on the y axis.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartPoint {
    pub label: String,
    pub value: f64,
}

/// Everything a chart renderer needs, with the columns already resolved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChartSeries {
    /// The display name of the category column.
    pub x_label: String,
    /// The display name of the value column, or `"Count"` when the series
    /// counts rows because no numeric column was available.
    pub y_label: String,
    /// The aggregate actually applied. This is [`ChartAggregate::Count`] when
    /// the view names no `y` and no numeric column exists.
    pub aggregate: ChartAggregate,
    pub points: Vec<ChartPoint>,
}

impl ChartSeries {
    /// The smallest and largest value in the series, including zero so a bar
    /// or line chart has a baseline. Answers `(0.0, 0.0)` for an empty series.
    #[must_use]
    pub fn bounds(&self) -> (f64, f64) {
        let mut min = 0.0_f64;
        let mut max = 0.0_f64;
        for point in &self.points {
            min = min.min(point.value);
            max = max.max(point.value);
        }
        (min, max)
    }
}

/// Folds `table`'s rows into a chart series.
///
/// Resolution rules, in order:
///
/// - `x` is the layout's `x` column when it names one, else the view's
///   `groupBy` property, else the first column.
/// - `y` is the layout's `y` column when it names one, else the first numeric
///   column other than `x`. With no numeric column the series counts rows per
///   x value.
/// - Rows sharing an x label combine with the layout's `aggregate`; a row
///   whose y value is not a finite number is skipped.
pub fn series(table: &Table, group_by: Option<&GroupBy>, layout: &ChartLayout) -> ChartSeries {
    let x_index = layout
        .x
        .as_deref()
        .and_then(|id| find_column(table, id))
        .or_else(|| group_by.and_then(|group| find_column(table, &group.property)))
        .or_else(|| (!table.columns.is_empty()).then_some(0));
    let Some(x_index) = x_index else {
        return ChartSeries::default();
    };

    let (y_index, aggregate) = match layout.y.as_deref() {
        Some(id) => (find_column(table, id), layout.aggregate),
        None => match first_numeric_column(table, x_index) {
            Some(index) => (Some(index), layout.aggregate),
            None => (None, ChartAggregate::Count),
        },
    };

    let x_label = table
        .columns
        .get(x_index)
        .map(|column| column.display.clone())
        .unwrap_or_default();
    let y_label = if aggregate == ChartAggregate::Count {
        "Count".to_string()
    } else {
        y_index
            .and_then(|index| table.columns.get(index))
            .map(|column| column.display.clone())
            .unwrap_or_default()
    };

    let mut buckets: IndexMap<String, Bucket> = IndexMap::new();
    for row in &table.rows {
        let label = row
            .cells
            .get(x_index)
            .map(|cell| label_of(&cell.value))
            .unwrap_or_else(|| row.file.name.clone());
        if aggregate == ChartAggregate::Count {
            buckets.entry(label).or_default().count += 1;
            continue;
        }
        let Some(y_index) = y_index else {
            continue;
        };
        let Some(value) = row
            .cells
            .get(y_index)
            .and_then(|cell| number_of(&cell.value))
        else {
            continue;
        };
        buckets.entry(label).or_default().push(value);
    }

    let points = buckets
        .into_iter()
        .map(|(label, bucket)| ChartPoint {
            label,
            value: bucket.value(aggregate),
        })
        .collect();

    ChartSeries {
        x_label,
        y_label,
        aggregate,
        points,
    }
}

#[derive(Debug, Default)]
struct Bucket {
    sum: f64,
    count: u64,
    min: f64,
    max: f64,
}

impl Bucket {
    fn push(&mut self, value: f64) {
        if self.count == 0 {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
        self.sum += value;
        self.count += 1;
    }

    #[allow(
        clippy::cast_precision_loss,
        reason = "a chart's point count is far below 2^53"
    )]
    fn value(&self, aggregate: ChartAggregate) -> f64 {
        match aggregate {
            ChartAggregate::Sum => self.sum,
            ChartAggregate::Mean => {
                if self.count == 0 {
                    0.0
                } else {
                    self.sum / self.count as f64
                }
            }
            ChartAggregate::Count => self.count as f64,
            ChartAggregate::Min => self.min,
            ChartAggregate::Max => self.max,
        }
    }
}

/// Finds the column `id` names, accepting either the bare or qualified
/// spelling, case-insensitively like the rest of the Bases engine.
fn find_column(table: &Table, id: &str) -> Option<usize> {
    let wanted = qualified_id(id);
    table
        .columns
        .iter()
        .position(|column| qualified_id(&column.id).eq_ignore_ascii_case(&wanted))
}

/// The first column other than `x` that carries at least one number.
fn first_numeric_column(table: &Table, x_index: usize) -> Option<usize> {
    table.columns.iter().enumerate().find_map(|(index, _)| {
        if index == x_index {
            return None;
        }
        let numeric = table.rows.iter().any(|row| {
            row.cells
                .get(index)
                .is_some_and(|cell| matches!(cell.value, Value::Number(_)))
        });
        numeric.then_some(index)
    })
}

/// The label an x value contributes to the chart.
fn label_of(value: &Value) -> String {
    let label = match value {
        Value::Bool(flag) => flag.to_string(),
        other => text_of(other),
    };
    if label.is_empty() {
        "No value".to_string()
    } else {
        label
    }
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) if number.is_finite() => Some(*number),
        _ => None,
    }
}
