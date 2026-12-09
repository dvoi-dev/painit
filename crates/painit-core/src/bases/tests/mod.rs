// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Ported Scoria Bases test corpus.
//!
//! The fixtures are Obsidian 1.14.5/1.15.1 observations captured by Scoria's
//! probe runs. They exercise the parser against recorded parse trees, the
//! evaluator against recorded values and refusals, and the table engine
//! against rendered views.
//!
//! The two demo-vault tests that read `.base` files from Scoria's documentation
//! tree are omitted: those fixtures are not part of painit. Everything else is
//! verbatim apart from import paths.

#![allow(clippy::panic, reason = "Test assertions fail by panicking.")]

mod cell;
mod core_eval;
mod file_funcs;
mod globals;
mod list_funcs;
mod number_funcs;
mod obsidian_trees;
mod obsidian_values;
mod string_funcs;
mod table;
mod table_conformance;
mod time_funcs;
