#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty,
    clippy::cloned_instead_of_copied,
    clippy::cognitive_complexity,
    clippy::collapsible_if,
    clippy::derive_partial_eq_without_eq,
    clippy::doc_markdown,
    clippy::double_ended_iterator_last,
    clippy::enum_glob_use,
    clippy::float_cmp,
    clippy::format_push_string,
    clippy::if_not_else,
    clippy::indexing_slicing,
    clippy::len_zero,
    clippy::manual_let_else,
    clippy::manual_midpoint,
    clippy::map_unwrap_or,
    clippy::match_same_arms,
    clippy::maybe_infinite_iter,
    clippy::missing_const_for_fn,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::needless_continue,
    clippy::needless_pass_by_ref_mut,
    clippy::needless_pass_by_value,
    clippy::needless_range_loop,
    clippy::needless_raw_string_hashes,
    clippy::option_if_let_else,
    clippy::or_fun_call,
    clippy::redundant_clone,
    clippy::redundant_closure_for_method_calls,
    clippy::redundant_pub_crate,
    clippy::return_self_not_must_use,
    clippy::single_match_else,
    clippy::suboptimal_flops,
    clippy::too_long_first_doc_paragraph,
    clippy::too_many_lines,
    clippy::tuple_array_conversions,
    clippy::unnested_or_patterns,
    clippy::unnecessary_wraps,
    clippy::unreadable_literal,
    clippy::use_self,
    clippy::useless_let_if_seq,
    reason = "The Bases port mirrors Obsidian's expression semantics and JavaScript numeric conversions; tightening these stylistic lints would obscure the mapping to the observed specification. Every slice index is locally bounded by the parser/evaluator checks beside it."
)]

//! The Bases expression language and `.base` file model.
//!
//! A `.base` holds statements (filters, formulas, summaries) as strings. This
//! module turns one into the tree it is parsed into, evaluates that tree
//! against a row, and models the surrounding YAML file so the desktop UI can
//! read and edit it without a GUI dependency.
//!
//! The implementation stays pure: the host supplies a [`Context`] and fills
//! a [`FileData`] per row, so nothing here reads a vault or touches a GUI.

pub mod base;
pub mod cell;
pub mod chart;
pub mod context;
pub mod csv;
pub mod eval;
pub mod expr;
pub mod funcs;
pub mod layout;
pub mod lookup;
mod num;
pub mod rule;
pub mod selection;
pub mod summary;
pub mod table;
#[cfg(test)]
mod tests;
pub mod undo;
pub mod value;

pub use base::{
    Base, BaseError, DEFAULT_VIEW_NAME, DEFAULT_VIEW_TYPE, Filter, GroupBy, PARSE_ERROR_BANNER,
    PropertyConfig, Sort, View, written_id,
};
pub use cell::{Cell, CellKind};
pub use chart::{ChartPoint, ChartSeries, series as chart_series};
pub use context::{Context, SimpleContext};
pub use csv::table_csv;
pub use eval::{EvalError, EvalResult, Evaluator, Scope, eval, eval_str, matches_filter};
pub use expr::{BinaryOp, Expr, Literal, ParseError, parse, parse_node};
pub use layout::{
    CardsLayout, ChartAggregate, ChartLayout, ChartType, ImageFit, KanbanLayout, Layout,
    ListLayout, Markers, RowHeight, TableLayout, Toggle,
};
pub use rule::{
    Operator, PropertyKind, Rule, RuleValue, ValueKind, new_rule, operators_for, parse_rule,
};
pub use selection::{
    Bounds, CellAt, CellRange, CellWrite, CopiedCell, PasteTarget, PropertyValue, Selection,
    by_row, copied_value, copy_text, delete_plan, encode_tsv, parse_text, paste_plan, text_cells,
};
pub use summary::{SummaryOption, SummarySource, ValueClass, class_of, compute, icon_of, options};
pub use table::{
    Column, ColumnSource, Env, Group, Row, RowContext, Table, VIEW_KINDS, build, column, columns,
    implied_columns, passes, qualified_id, source_of, value_of,
};
pub use value::{
    Cmp, DateValue, DurationValue, FileData, LinkValue, RegexpValue, RenderKind, RenderedValue,
    Type, Value, compare, js_number, loose_eq, numeric, str_as_number,
};
