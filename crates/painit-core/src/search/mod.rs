// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Fuzzy matching, quick-switcher ranking, and full-text search.
//!
//! The fuzzy matcher, path matcher, simple search, snippet windowing, and
//! quick-switcher ranking are adapted from Scoria
//! (MIT, (c) 2026 ragtux). They are kept free of GUI types so the desktop
//! shell can share one implementation across the quick switcher, the command
//! palette, and link autocomplete.
//!
//! Three layers are exposed:
//!
//! * [`fuzzy_match`] scores a subsequence query against one candidate and
//!   returns the byte ranges to highlight.
//! * [`rank_switcher`] turns fuzzy candidates into the ordered rows a quick
//!   switcher shows, including recent files and downranked candidates.
//! * [`SearchIndex`] stores documents and evaluates a [`FullTextQuery`] over
//!   their titles, aliases, paths, tags, and content.
//!
//! The module is split by concern: fuzzy and literal matching, quick-switcher
//! ranking, and full-text query parsing and evaluation.

mod fulltext;
mod fuzzy;
mod switcher;

pub use fulltext::{
    FullTextQuery, MAX_SNIPPET_LINES, MatchLine, NoteQuery, PropertyCompare, SearchDocument,
    SearchError, SearchExpr, SearchField, SearchIndex, SearchResult, SearchScope, SearchableNote,
    explain_search, match_lines, parse_search, search_query_error,
};
pub use fuzzy::{
    FuzzyMatch, find_literal, fuzzy_match, fuzzy_match_path, replace_literal, simple_search,
};
pub use switcher::{
    MAX_SWITCH_RESULTS, SwitcherCandidate, SwitcherItem, SwitcherKind, rank_switcher,
    switcher_create_target,
};

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::single_range_in_vec_init,
    clippy::option_if_let_else,
    clippy::collapsible_if,
    clippy::map_unwrap_or,
    reason = "tests index fixed-length fixtures and compare exact scores"
)]
mod tests;

#[cfg(test)]
mod replace_tests;
