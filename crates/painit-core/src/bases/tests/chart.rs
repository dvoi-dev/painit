//! The chart series: how a resolved table folds into points.

use std::sync::Arc;

use indexmap::IndexMap;

use crate::bases::base::Base;
use crate::bases::chart::{self, ChartSeries};
use crate::bases::layout::{ChartAggregate, Layout};
use crate::bases::table::{self, Env};
use crate::bases::{FileData, Value};

fn note(name: &str, props: &[(&str, Value)]) -> Arc<FileData> {
    let mut properties = IndexMap::new();
    for (key, value) in props {
        properties.insert((*key).to_string(), value.clone());
    }
    Arc::new(FileData {
        name: name.into(),
        basename: name.into(),
        fullname: format!("{name}.md"),
        path: format!("{name}.md"),
        folder: "/".into(),
        ext: "md".into(),
        size: 0.0,
        properties,
        ..FileData::default()
    })
}

fn env(files: Vec<Arc<FileData>>) -> Env {
    Env {
        files,
        base_file: None,
        now: "2026-12-30T12:00:00"
            .parse::<jiff::civil::DateTime>()
            .expect("a fixed clock"),
    }
}

fn series(yaml: &str, files: Vec<Arc<FileData>>) -> ChartSeries {
    let base = Base::from_yaml(yaml).expect("the fixture parses");
    let table = table::build(&base, 0, &env(files));
    let Layout::Chart(layout) = Layout::of(&base.views[0]) else {
        panic!("a chart layout");
    };
    chart::series(&table, base.views[0].group_by.as_ref(), &layout)
}

fn labels_and_values(series: &ChartSeries) -> Vec<(&str, f64)> {
    series
        .points
        .iter()
        .map(|point| (point.label.as_str(), point.value))
        .collect()
}

#[test]
fn a_chart_sums_values_sharing_a_category() {
    let files = vec![
        note(
            "A",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(2.0)),
            ],
        ),
        note(
            "B",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(3.0)),
            ],
        ),
        note(
            "C",
            &[
                ("status", Value::str("done")),
                ("rating", Value::Number(5.0)),
            ],
        ),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    x: status\n    y: rating\n",
        files,
    );
    assert_eq!(series.x_label, "status");
    assert_eq!(series.y_label, "rating");
    assert_eq!(series.aggregate, ChartAggregate::Sum);
    assert_eq!(labels_and_values(&series), [("todo", 5.0), ("done", 5.0)]);
}

#[test]
fn a_chart_without_a_value_property_counts_rows() {
    let files = vec![
        note("A", &[("status", Value::str("todo"))]),
        note("B", &[("status", Value::str("todo"))]),
        note("C", &[("status", Value::str("done"))]),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    x: status\n",
        files,
    );
    assert_eq!(series.y_label, "Count");
    assert_eq!(series.aggregate, ChartAggregate::Count);
    assert_eq!(labels_and_values(&series), [("todo", 2.0), ("done", 1.0)]);
}

#[test]
fn a_chart_uses_the_first_numeric_column_when_y_is_absent() {
    let files = vec![
        note(
            "A",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(2.0)),
            ],
        ),
        note(
            "B",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(4.0)),
            ],
        ),
        note(
            "C",
            &[
                ("status", Value::str("done")),
                ("rating", Value::Number(9.0)),
            ],
        ),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    order: [status, rating]\n",
        files,
    );
    assert_eq!(series.x_label, "status");
    assert_eq!(series.y_label, "rating");
    assert_eq!(labels_and_values(&series), [("todo", 6.0), ("done", 9.0)]);
}

#[test]
fn a_chart_falls_back_to_group_by_as_its_category() {
    let files = vec![
        note(
            "A",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(2.0)),
            ],
        ),
        note(
            "B",
            &[
                ("status", Value::str("done")),
                ("rating", Value::Number(5.0)),
            ],
        ),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    groupBy:\n      property: status\n    groupOrder: [todo, done]\n    y: rating\n",
        files,
    );
    assert_eq!(series.x_label, "status");
    assert_eq!(labels_and_values(&series), [("todo", 2.0), ("done", 5.0)]);
}

#[test]
fn a_chart_applies_mean_min_max_and_count() {
    let files = || {
        vec![
            note("A", &[("g", Value::str("x")), ("v", Value::Number(2.0))]),
            note("B", &[("g", Value::str("x")), ("v", Value::Number(4.0))]),
            note("C", &[("g", Value::str("x")), ("v", Value::Number(10.0))]),
            note("D", &[("g", Value::str("x"))]),
        ]
    };
    let expected = [
        ("mean", 16.0 / 3.0),
        ("min", 2.0),
        ("max", 10.0),
        ("count", 4.0),
    ];
    for (aggregate, value) in expected {
        let series = series(
            &format!(
                "views:\n  - type: chart\n    name: C\n    x: g\n    y: v\n    aggregate: {aggregate}\n"
            ),
            files(),
        );
        assert_eq!(labels_and_values(&series), [("x", value)], "{aggregate}");
    }
}

#[test]
fn a_chart_skips_rows_without_a_number() {
    let files = vec![
        note(
            "A",
            &[
                ("status", Value::str("todo")),
                ("rating", Value::Number(2.0)),
            ],
        ),
        note("B", &[("status", Value::str("todo"))]),
        note(
            "C",
            &[
                ("status", Value::str("done")),
                ("rating", Value::str("five")),
            ],
        ),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    x: status\n    y: rating\n",
        files,
    );
    assert_eq!(labels_and_values(&series), [("todo", 2.0)]);
}

#[test]
fn a_chart_labels_a_missing_category_as_no_value() {
    let files = vec![note("A", &[("rating", Value::Number(3.0))])];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    x: status\n    y: rating\n",
        files,
    );
    assert_eq!(labels_and_values(&series), [("No value", 3.0)]);
}

#[test]
fn a_chart_puts_its_x_and_y_columns_in_the_table() {
    let base =
        Base::from_yaml("views:\n  - type: chart\n    name: C\n    x: status\n    y: rating\n")
            .unwrap();
    let files = vec![note("A", &[])];
    let table = table::build(&base, 0, &env(files));
    let ids: Vec<&str> = table
        .columns
        .iter()
        .map(|column| column.id.as_str())
        .collect();
    assert_eq!(ids, ["status", "rating"]);
}

#[test]
fn a_chart_appends_missing_columns_to_an_order() {
    let base = Base::from_yaml(
        "views:\n  - type: chart\n    name: C\n    order: [file.name]\n    x: status\n    y: rating\n",
    )
    .unwrap();
    let files = vec![note("A", &[])];
    let table = table::build(&base, 0, &env(files));
    let ids: Vec<&str> = table
        .columns
        .iter()
        .map(|column| column.id.as_str())
        .collect();
    assert_eq!(ids, ["file.name", "status", "rating"]);
}

#[test]
fn a_chart_bounds_include_zero_and_handle_negatives() {
    let files = vec![
        note("A", &[("g", Value::str("x")), ("v", Value::Number(-2.0))]),
        note("B", &[("g", Value::str("y")), ("v", Value::Number(5.0))]),
    ];
    let series = series(
        "views:\n  - type: chart\n    name: C\n    x: g\n    y: v\n",
        files,
    );
    assert_eq!(series.bounds(), (-2.0, 5.0));
    assert_eq!(ChartSeries::default().bounds(), (0.0, 0.0));
}

#[test]
fn a_chart_with_no_columns_has_no_points() {
    let base = Base::from_yaml("views:\n  - type: chart\n    name: C\n    order: []\n").unwrap();
    let table = table::build(&base, 0, &env(vec![note("A", &[])]));
    let Layout::Chart(layout) = Layout::of(&base.views[0]) else {
        panic!("chart");
    };
    let series = chart::series(&table, None, &layout);
    assert!(series.points.is_empty());
}
