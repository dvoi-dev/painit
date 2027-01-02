//! Regressions for hostile bases and large vaults.

use std::sync::Arc;

use indexmap::IndexMap;

use crate::bases::selection::{CellRange, Selection};
use crate::bases::summary::compute;
use crate::bases::table::{Env, build};
use crate::bases::{Base, Bounds, FileData, SimpleContext, Value, eval_str};

fn run(source: &str) -> Result<Value, String> {
    eval_str(source, &SimpleContext::default()).map_err(|e| e.message)
}

/// The stack a hostile statement gets, well below a thread's default.
fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(512 * 1024);
    thread.spawn(test).unwrap().join().unwrap();
}

const TOO_DEEP: &str = "This value is nested too deeply";
const TOO_LONG: &str = "This formula takes too long to evaluate";

#[test]
fn a_list_that_doubles_on_every_step_is_refused() {
    on_small_stack(|| {
        let source = r#""a".repeat(40).split("").reduce([acc, acc], 0)"#;
        assert_eq!(run(source), Err(TOO_LONG.to_string()));
    });
}

#[test]
fn a_list_that_nests_on_every_step_is_refused() {
    on_small_stack(|| {
        let source = r#""a".repeat(100000).split("").reduce([acc], 0)"#;
        assert_eq!(run(source), Err(TOO_DEEP.to_string()));
    });
}

#[test]
fn values_up_to_the_depth_bound_are_safe_to_use() {
    on_small_stack(|| {
        let deep = r#""a".repeat(64).split("").reduce([acc], 0)"#;
        let value = run(deep).unwrap();
        assert_eq!(value.clone(), value);
        assert_eq!(value.to_string(), "0");
        assert_eq!(run(&format!("{deep} == {deep}")), Ok(Value::Bool(true)));
        assert_eq!(run(&format!("[{deep}]")), Err(TOO_DEEP.to_string()));
        assert_eq!(
            run(&format!("list(1).map({deep})")),
            Err(TOO_DEEP.to_string())
        );
    });
}

#[test]
fn every_way_of_building_a_large_value_is_bounded() {
    let big = r#""a".repeat(1000000)"#;
    let many = r#""a".repeat(2000).split("")"#;
    for source in [
        format!("[{}]", vec![big; 100].join(", ")),
        format!("{many}.map({big})"),
        format!("{many}.reduce(acc + {big}, \"\")"),
        format!("{many}.map({many}).flat()"),
        format!("{big} + {big} + [{}].toString()", vec![big; 70].join(", ")),
    ] {
        assert!(run(&source).is_err(), "{}", &source[..60.min(source.len())]);
    }
}

fn file(path: &str) -> FileData {
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let stem = name.strip_suffix(".md").unwrap_or(&name).to_string();
    FileData {
        path: path.to_string(),
        basename: stem,
        fullname: name.clone(),
        name,
        ..FileData::default()
    }
}

fn base(yaml: &str) -> Base {
    Base::from_yaml(yaml).unwrap()
}

fn env(files: Vec<FileData>) -> Env {
    Env {
        files: files.into_iter().map(Arc::new).collect(),
        base_file: None,
        now: jiff::civil::date(2026, 1, 1).at(0, 0, 0, 0),
    }
}

/// Frontmatter that alternates maps and lists prints with escaping that
/// doubles at every map.
#[test]
fn frontmatter_that_would_print_exponentially_is_refused() {
    let mut value = Value::str("x");
    for _ in 0..30 {
        let map = IndexMap::from([("k".to_string(), value)]);
        value = Value::List(vec![Value::Object(map)]);
    }
    let mut note = file("a.md");
    note.properties.insert("p".into(), value);
    let table = build(
        &base("views:\n  - type: table\n    name: v\n    order: [p]\n"),
        0,
        &env(vec![note]),
    );
    assert_eq!(
        table.rows[0].cells[0].error.as_deref(),
        Some("This value is too large")
    );
}

#[test]
fn a_table_does_not_keep_unbounded_values() {
    let files = (0..300).map(|i| file(&format!("{i}.md"))).collect();
    let table = build(
        &base(
            "formulas:\n  big: '\"a\".repeat(1000000)'\n\
             views:\n  - type: table\n    name: v\n    order: [formula.big]\n",
        ),
        0,
        &env(files),
    );
    let refused = table
        .rows
        .iter()
        .filter(|r| r.cells[0].error.as_deref() == Some("This table holds too much data"))
        .count();
    assert_eq!(refused, 300 - 134);
}

#[test]
fn a_regexp_that_backtracks_too_far_is_an_error() {
    let text = "\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"";
    let pattern = "/(x+x+)+(?>y)/";
    let refusal = "This regular expression takes too long to evaluate";
    for source in [
        format!("{text}.replace({pattern}, \"z\")"),
        format!("{text}.split({pattern})"),
        format!("{pattern}.matches({text})"),
    ] {
        assert_eq!(run(&source), Err(refusal.to_string()), "{source}");
    }
    assert_eq!(
        run(r#""a1b2".replace(/(?<=a)\d/, "-")"#),
        Ok(Value::str("a-b2"))
    );
}

fn linking_context(written: &str) -> SimpleContext {
    let mut note = file("notes/A.md");
    note.links.push(crate::bases::LinkValue {
        path: written.to_string(),
        display: None,
    });
    SimpleContext::default()
        .with_vault_file(file("archive/old/projects/Plan.md"))
        .with_vault_file(file("work/projects/Plan.md"))
        .with_vault_file(file("notes/sub/Deep.md"))
        .with_file(note)
}

#[test]
fn folder_qualified_links_resolve_without_their_extension() {
    let target = "file(\"work/projects/Plan.md\")";
    for written in [
        "work/projects/Plan",
        "Work/Projects/plan#Heading",
        "/work/projects/Plan",
        "projects/Plan",
        "../work/projects/Plan",
    ] {
        let ctx = linking_context(written);
        for source in [
            format!("file.hasLink({target})"),
            format!("file.links[0].linksTo({target})"),
            "file.hasLink(\"work/projects/Plan\")".to_string(),
        ] {
            assert_eq!(
                eval_str(&source, &ctx),
                Ok(Value::Bool(true)),
                "{written}: {source}"
            );
        }
        assert_eq!(
            eval_str("file.links[0].asFile().path", &ctx),
            Ok(Value::str("work/projects/Plan.md")),
            "{written}"
        );
    }
    // Relative to the linking note's folder.
    let ctx = linking_context("sub/Deep");
    assert_eq!(
        eval_str("file.links[0].asFile().path", &ctx),
        Ok(Value::str("notes/sub/Deep.md"))
    );
    // A bare name resolves like the vault index: shortest path, then path order.
    assert_eq!(
        eval_str("file(\"Plan\").path", &ctx),
        Ok(Value::str("work/projects/Plan.md"))
    );
    for missing in ["other/Plan", "/projects/Plan", "../../Plan"] {
        assert_eq!(
            eval_str(&format!("file(\"{missing}\")"), &ctx),
            Ok(Value::Null),
            "{missing}"
        );
    }
}

#[test]
fn median_of_numbers_with_a_nan_is_nan() {
    let numbers: Vec<String> = (0..40).map(|n| (40 - n).to_string()).collect();
    let source = format!("[0 / 0, {}].median()", numbers.join(", "));
    assert!(matches!(run(&source), Ok(Value::Number(n)) if n.is_nan()));
    let mut values: Vec<Value> = (0..40).map(|n| Value::Number(f64::from(40 - n))).collect();
    assert_eq!(compute("Median", None, &values), "20.5");
    values.push(Value::Number(f64::NAN));
    assert_eq!(compute("Median", None, &values), "NaN");
}

#[test]
fn format_handles_many_unclosed_brackets() {
    let now = "date(\"2026-01-02\")";
    assert_eq!(
        run(&format!("{now}.format(\"[YYYY] YYYY [[\")")),
        Ok(Value::str("YYYY 2026 [["))
    );
    assert_eq!(
        run(&format!("{now}.format(\"[\".repeat(4096))")),
        Ok(Value::Str("[".repeat(4096)))
    );
    assert_eq!(
        run(&format!("{now}.format(\"[\".repeat(1000000))")),
        Err("The format pattern is too long".to_string())
    );
}

#[test]
fn random_differs_by_row_and_sorts_by_what_the_cell_shows() {
    let files = (0..20).map(|i| file(&format!("{i}.md"))).collect();
    let table = build(
        &base(
            "formulas:\n  r: random()\n\
             views:\n  - type: table\n    name: v\n    order: [formula.r]\n    \
             sort:\n      - property: formula.r\n        direction: ASC\n",
        ),
        0,
        &env(files),
    );
    let drawn: Vec<f64> = table
        .rows
        .iter()
        .filter_map(|r| r.cells[0].value.as_number())
        .collect();
    assert_eq!(drawn.len(), 20);
    assert!(drawn.iter().all(|n| (0.0..1.0).contains(n)));
    assert!(drawn.windows(2).all(|w| w[0] < w[1]), "{drawn:?}");
}

#[test]
fn extending_after_a_paste_shorter_than_the_range_does_not_underflow() {
    let bounds = Bounds {
        first_row: 0,
        last_row: 9,
        columns: 2,
    };
    let mut selection = Selection::at((0, 1));
    for _ in 0..3 {
        selection.extend(1, 0, bounds);
    }
    selection.cover(CellRange {
        top: 0,
        bottom: 1,
        start: 0,
        end: 0,
    });
    assert_eq!(selection.cursor, (1, 0));
    selection.extend(1, 0, bounds);
    assert_eq!(selection.range().bottom, 2);
}
