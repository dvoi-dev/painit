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

use std::collections::BTreeMap;
use std::ops::Range;

use fancy_regex::{Regex, RegexBuilder};

use crate::frontmatter::{Frontmatter, MetadataValue};
use crate::index::CaseSensitivity;
use crate::note::NoteId;

/// Maximum number of rows a quick switcher shows by default.
pub const MAX_SWITCH_RESULTS: usize = 50;

/// Maximum number of match lines attached to one full-text result.
pub const MAX_SNIPPET_LINES: usize = 3;

/// Narrowest snippet window, in bytes, around the first hit on a line.
const SNIPPET_WIDTH: usize = 160;

/// Lead-in bytes kept before the first hit on a snippet line.
const SNIPPET_LEAD: usize = 40;

/// What a snippet starts with when its line was cut on the left.
const ELLIPSIS: &str = "\u{2026}";

// ---------------------------------------------------------------------------
// Fuzzy matching
// ---------------------------------------------------------------------------

/// Result of a successful fuzzy match.
#[derive(Debug, Clone, PartialEq)]
pub struct FuzzyMatch {
    /// Relative score; higher is a better match.
    pub score: f64,
    /// Byte ranges of the matched characters, merged when adjacent.
    pub ranges: Vec<Range<usize>>,
}

/// Whether `current` begins a word after `previous`.
fn is_word_start(previous: Option<char>, current: char) -> bool {
    previous.is_none_or(|previous| {
        !previous.is_alphanumeric() || (previous.is_lowercase() && current.is_uppercase())
    })
}

/// Converts a count into a float without a lossy `as` cast.
fn len_as_f64(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

/// Lowercases one character without allocating, keeping the original when
/// the case mapping expands to several characters.
///
/// This is simple lowercasing, not full case folding: multi-character mappings
/// such as `ß` to `ss` are deliberately not expanded.
fn lower_char(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

/// Normalizes a fuzzy query into the characters that must be matched.
fn normalize_query(query: &str) -> Vec<char> {
    query
        .chars()
        .filter(|character| !character.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Sentinel for "no match" in the fuzzy scoring grid.
const NO_SCORE: f64 = f64::NEG_INFINITY;

/// Scores `candidate` against `query`; `None` when the query characters do not
/// appear in order.
///
/// Every query character must appear in the candidate, ignoring whitespace and
/// case. The score rewards matches at the start of the candidate and at word
/// starts, consecutive matches, and shorter candidates. An empty query
/// matches everything with score `0.0`.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let query_chars = normalize_query(query);
    if query_chars.is_empty() {
        return Some(FuzzyMatch {
            score: 0.0,
            ranges: Vec::new(),
        });
    }

    let candidate_chars: Vec<(usize, char)> = candidate.char_indices().collect();
    if query_chars.len() > candidate_chars.len() {
        return None;
    }
    let candidate_lower: Vec<char> = candidate_chars
        .iter()
        .map(|(_, character)| lower_char(*character))
        .collect();

    let query_len = query_chars.len();
    let candidate_len = candidate_chars.len();
    let (scores, backtrack) = score_grid(&query_chars, &candidate_chars, &candidate_lower);
    let (end, best) = best_end(&scores, query_len)?;
    if !best.is_finite() {
        return None;
    }

    // Shorter candidates win ties; unmatched length costs a little.
    let score = len_as_f64(candidate_len - query_len).mul_add(-0.05, best);
    let positions = backtrack_positions(&backtrack, query_len, end)?;
    let ranges = positions_to_ranges(&candidate_chars, &positions)?;
    Some(FuzzyMatch { score, ranges })
}

/// Builds the fuzzy scoring grid and the backtracking grid.
///
/// `scores[i][j]` is the best score for matching the first `i` query
/// characters with the first `j` candidate characters when query character
/// `i - 1` is matched at candidate character `j - 1`. `backtrack[i][j]`
/// stores the candidate column that score came from.
fn score_grid(
    query: &[char],
    candidate: &[(usize, char)],
    candidate_lower: &[char],
) -> (Vec<Vec<f64>>, Vec<Vec<usize>>) {
    let candidate_len = candidate.len();
    let query_len = query.len();
    let mut scores =
        vec![vec![NO_SCORE; candidate_len.saturating_add(1)]; query_len.saturating_add(1)];
    let mut backtrack =
        vec![vec![0_usize; candidate_len.saturating_add(1)]; query_len.saturating_add(1)];

    let Some(first) = query.first().copied() else {
        return (scores, backtrack);
    };
    for (index, lower) in candidate_lower.iter().enumerate() {
        if *lower != first {
            continue;
        }
        let Some((_, character)) = candidate.get(index) else {
            continue;
        };
        let previous = index
            .checked_sub(1)
            .and_then(|previous| candidate.get(previous))
            .map(|(_, character)| *character);
        let mut score = 1.0;
        if index == 0 {
            score += 8.0;
        } else if is_word_start(previous, *character) {
            score += 5.0;
        }
        set_score(&mut scores, 1, index.saturating_add(1), score);
    }

    for query_index in 2..=query_len {
        let Some(query_char) = query.get(query_index.saturating_sub(1)).copied() else {
            continue;
        };
        for candidate_index in query_index..=candidate_len {
            let Some(lower) = candidate_lower
                .get(candidate_index.saturating_sub(1))
                .copied()
            else {
                continue;
            };
            if lower != query_char {
                continue;
            }
            let Some((_, character)) = candidate.get(candidate_index.saturating_sub(1)) else {
                continue;
            };
            let Some(previous) = candidate
                .get(candidate_index.saturating_sub(2))
                .map(|(_, character)| *character)
            else {
                continue;
            };
            let (best, best_previous) =
                best_step(&scores, query_index, candidate_index, previous, *character);
            set_score(&mut scores, query_index, candidate_index, best);
            set_index(&mut backtrack, query_index, candidate_index, best_previous);
        }
    }

    (scores, backtrack)
}

/// Picks the best predecessor for matching one query character.
fn best_step(
    scores: &[Vec<f64>],
    query_index: usize,
    candidate_index: usize,
    previous: char,
    character: char,
) -> (f64, usize) {
    let mut best = NO_SCORE;
    let mut best_previous = 0;
    let previous_end = candidate_index.saturating_sub(1);
    for previous_index in query_index.saturating_sub(1)..candidate_index {
        let base = score_at(scores, query_index.saturating_sub(1), previous_index);
        if !base.is_finite() {
            continue;
        }
        let gap_chars = previous_end.saturating_sub(previous_index);
        let mut score = base + 1.0;
        if gap_chars == 0 {
            score += 3.0;
        } else {
            let gap = len_as_f64(gap_chars).min(10.0);
            score -= gap.mul_add(0.1, 0.5);
        }
        if is_word_start(Some(previous), character) {
            score += 5.0;
        }
        if score > best {
            best = score;
            best_previous = previous_index;
        }
    }
    (best, best_previous)
}

/// Returns the best final column and its score for a fully matched query.
fn best_end(scores: &[Vec<f64>], query_len: usize) -> Option<(usize, f64)> {
    let row = scores.get(query_len)?;
    let mut best = NO_SCORE;
    let mut end = 0;
    for (index, score) in row.iter().enumerate() {
        if *score > best {
            best = *score;
            end = index;
        }
    }
    Some((end, best))
}

/// Walks the backtracking grid from the final match to the first one.
fn backtrack_positions(
    backtrack: &[Vec<usize>],
    query_len: usize,
    end: usize,
) -> Option<Vec<usize>> {
    let mut positions = Vec::with_capacity(query_len);
    let mut candidate_position = end;
    for query_index in (1..=query_len).rev() {
        positions.push(candidate_position.checked_sub(1)?);
        candidate_position = index_at(backtrack, query_index, candidate_position);
    }
    positions.reverse();
    Some(positions)
}

/// Turns matched candidate characters into merged byte ranges.
fn positions_to_ranges(
    candidate: &[(usize, char)],
    positions: &[usize],
) -> Option<Vec<Range<usize>>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for position in positions {
        let (start, character) = *candidate.get(*position)?;
        let end = start.saturating_add(character.len_utf8());
        if let Some(last) = ranges.last_mut()
            && last.end == start
        {
            last.end = end;
            continue;
        }
        ranges.push(start..end);
    }
    Some(ranges)
}

/// Reads a score cell, treating an out-of-range column as no match.
fn score_at(scores: &[Vec<f64>], row: usize, column: usize) -> f64 {
    scores
        .get(row)
        .and_then(|row| row.get(column))
        .copied()
        .unwrap_or(NO_SCORE)
}

/// Writes a score cell if the row and column exist.
fn set_score(scores: &mut [Vec<f64>], row: usize, column: usize, value: f64) {
    if let Some(slot) = scores.get_mut(row).and_then(|row| row.get_mut(column)) {
        *slot = value;
    }
}

/// Reads a backtracking cell, treating an out-of-range column as zero.
fn index_at(backtrack: &[Vec<usize>], row: usize, column: usize) -> usize {
    backtrack
        .get(row)
        .and_then(|row| row.get(column))
        .copied()
        .unwrap_or(0)
}

/// Writes a backtracking cell if the row and column exist.
fn set_index(backtrack: &mut [Vec<usize>], row: usize, column: usize, value: usize) {
    if let Some(slot) = backtrack.get_mut(row).and_then(|row| row.get_mut(column)) {
        *slot = value;
    }
}

/// Matches a file-picker query against the whole `path` while clipping the
/// highlight ranges to the visible `label`.
///
/// A picker matches the path including its extension, so `Note.md` finds the
/// file, but the row shows only the label (usually the path without `.md`).
/// Ranges that run into the hidden suffix are dropped, as are the parts of
/// ranges that fall outside the label. When `label` is not a prefix of `path`
/// the label is matched on its own.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn fuzzy_match_path(query: &str, path: &str, label: &str) -> Option<FuzzyMatch> {
    if !path.starts_with(label) {
        return fuzzy_match(query, label);
    }
    let mut matched = fuzzy_match(query, path)?;
    let shown = label.len();
    matched.ranges.retain_mut(|range| {
        range.end = range.end.min(shown);
        range.start < range.end
    });
    Some(matched)
}

/// Case-folded text paired with the source byte range of every folded byte.
#[derive(Debug)]
struct FoldedText {
    original: String,
    folded: String,
    source: Vec<Range<usize>>,
}

impl FoldedText {
    fn new(original: String) -> Self {
        let mut folded = String::with_capacity(original.len());
        let mut source = Vec::with_capacity(original.len());
        for (at, character) in original.char_indices() {
            for lower in character.to_lowercase() {
                folded.push(lower);
            }
            source.resize(folded.len(), at..at.saturating_add(character.len_utf8()));
        }
        Self {
            original,
            folded,
            source,
        }
    }

    fn find_all(&self, literal: &Literal, case_sensitivity: CaseSensitivity) -> Vec<Range<usize>> {
        match case_sensitivity {
            CaseSensitivity::Sensitive => self.find_exact(&literal.text),
            CaseSensitivity::Insensitive => self.find_folded(&literal.folded),
        }
    }

    fn find_first(
        &self,
        literal: &Literal,
        case_sensitivity: CaseSensitivity,
    ) -> Option<Range<usize>> {
        self.find_all(literal, case_sensitivity).into_iter().next()
    }

    fn find_exact(&self, needle: &str) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return Vec::new();
        }
        self.original
            .match_indices(needle)
            .map(|(at, matched)| at..at.saturating_add(matched.len()))
            .collect()
    }

    fn find_folded(&self, needle: &str) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        for (at, matched) in self.folded.match_indices(needle) {
            let Some(first) = self.source.get(at) else {
                continue;
            };
            let Some(last) = at
                .checked_add(matched.len())
                .and_then(|end| end.checked_sub(1))
                .and_then(|last| self.source.get(last))
            else {
                continue;
            };
            ranges.push(first.start..last.end);
        }
        ranges
    }
}

/// A literal query term in case-sensitive and case-folded form.
#[derive(Debug, Clone)]
struct Literal {
    text: String,
    folded: String,
}

impl Literal {
    fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            folded: text.to_lowercase(),
        }
    }
}

/// Every whitespace-separated token of `query` must be a case-insensitive
/// substring of `candidate`; the first occurrence of each is returned.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn simple_search(query: &str, candidate: &str) -> Option<Vec<Range<usize>>> {
    let text = FoldedText::new(candidate.to_owned());
    let mut ranges = Vec::new();
    for token in query.split_whitespace() {
        let literal = Literal::new(token);
        ranges.push(text.find_first(&literal, CaseSensitivity::Insensitive)?);
    }
    ranges.sort_by_key(|range| range.start);
    Some(ranges)
}

/// Byte ranges of every non-overlapping occurrence of `needle`.
///
/// Matching is literal, not a pattern language. An empty needle matches
/// nothing. Case-insensitive ranges still cover whole characters of `text`.
#[must_use]
pub fn find_literal(
    text: &str,
    needle: &str,
    case_sensitivity: CaseSensitivity,
) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    let folded = FoldedText::new(text.to_owned());
    let literal = Literal::new(needle);
    let mut ranges = Vec::new();
    let mut cursor = 0;
    for range in folded.find_all(&literal, case_sensitivity) {
        if range.start < cursor || range.start >= range.end {
            continue;
        }
        cursor = range.end;
        ranges.push(range);
    }
    ranges
}

/// Replaces every occurrence of `needle` and returns the new text and count.
#[must_use]
pub fn replace_literal(
    text: &str,
    needle: &str,
    replacement: &str,
    case_sensitivity: CaseSensitivity,
) -> (String, usize) {
    let ranges = find_literal(text, needle, case_sensitivity);
    if ranges.is_empty() {
        return (text.to_owned(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for range in &ranges {
        if let Some(before) = text.get(cursor..range.start) {
            out.push_str(before);
        }
        out.push_str(replacement);
        cursor = range.end;
    }
    if let Some(rest) = text.get(cursor..) {
        out.push_str(rest);
    }
    (out, ranges.len())
}

// ---------------------------------------------------------------------------
// Quick-switcher ranking
// ---------------------------------------------------------------------------

/// What kind of row a quick-switcher candidate represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherKind {
    /// An existing file, matched by its name and path.
    File,
    /// A frontmatter alias of an existing file.
    Alias,
    /// A link target no file resolves to; opening it creates the note.
    Unresolved,
}

/// One row offered to the quick switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherCandidate {
    /// Vault-relative path, or the link text for an unresolved target.
    pub path: String,
    /// What is matched and shown: the file name without `.md`, or the alias.
    pub label: String,
    /// Kind of candidate.
    pub kind: SwitcherKind,
    /// Whether the candidate belongs to an excluded file.
    pub downranked: bool,
}

impl SwitcherCandidate {
    /// Creates a candidate in the given kind with no downranking.
    #[must_use]
    pub fn new(path: impl Into<String>, label: impl Into<String>, kind: SwitcherKind) -> Self {
        Self {
            path: path.into(),
            label: label.into(),
            kind,
            downranked: false,
        }
    }

    /// Creates a file candidate whose label is the file name without `.md`.
    #[must_use]
    pub fn file(path: impl Into<String>) -> Self {
        let path = path.into();
        let label = path.rsplit('/').next().map_or_else(
            || path.clone(),
            |name| name.trim_end_matches(".md").to_owned(),
        );
        Self::new(path, label, SwitcherKind::File)
    }

    /// Creates an alias candidate for `path`.
    #[must_use]
    pub fn alias(path: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(path, label, SwitcherKind::Alias)
    }

    /// Creates an unresolved link-target candidate.
    #[must_use]
    pub fn unresolved(target: impl Into<String>) -> Self {
        let target = target.into();
        Self::new(target.clone(), target, SwitcherKind::Unresolved)
    }

    /// Marks this candidate as belonging to an excluded file.
    #[must_use]
    pub const fn mark_downranked(mut self) -> Self {
        self.downranked = true;
        self
    }
}

/// One ordered quick-switcher row.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitcherItem {
    /// Vault path, or the link text for an unresolved target.
    pub path: String,
    /// Row text.
    pub label: String,
    /// Kind of row.
    pub kind: SwitcherKind,
    /// Whether the row belongs to an excluded file.
    pub downranked: bool,
    /// Relative score; higher is a better match.
    pub score: f64,
    /// Byte ranges of the matched characters inside `label`.
    pub ranges: Vec<Range<usize>>,
}

/// Ranks `candidates` for `query`.
///
/// An empty query lists `recent` paths first and most recent first, leaving
/// out downranked candidates. A non-empty query fuzzy-matches labels, and
/// files additionally match their full path at a small penalty without a
/// label highlight. Downranked candidates always come after every other
/// match. A `limit` of `0` returns every row; otherwise the list is capped.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn rank_switcher(
    candidates: &[SwitcherCandidate],
    recent: &[String],
    query: &str,
    limit: usize,
) -> Vec<SwitcherItem> {
    let query = query.trim();
    if query.is_empty() {
        let mut items = Vec::new();
        for (index, path) in recent.iter().enumerate() {
            let Some(candidate) = candidates.iter().find(|candidate| {
                candidate.kind == SwitcherKind::File
                    && candidate.path == *path
                    && !candidate.downranked
            }) else {
                continue;
            };
            items.push(SwitcherItem {
                path: candidate.path.clone(),
                label: candidate.label.clone(),
                kind: candidate.kind,
                downranked: candidate.downranked,
                score: -len_as_f64(index),
                ranges: Vec::new(),
            });
        }
        if limit > 0 {
            items.truncate(limit);
        }
        return items;
    }

    let mut scored: Vec<(f64, SwitcherItem)> = Vec::new();
    for candidate in candidates {
        let by_label = fuzzy_match(query, &candidate.label);
        let by_path = if candidate.kind == SwitcherKind::File {
            fuzzy_match(query, &candidate.path).map(|matched| (matched.score - 2.0, matched))
        } else {
            None
        };
        let best = match (by_label, by_path) {
            (Some(label_match), Some((path_score, _))) if label_match.score >= path_score => {
                Some((label_match.score, label_match.ranges))
            }
            // A path-only match highlights nothing in the label.
            (_, Some((path_score, _))) => Some((path_score, Vec::new())),
            (Some(label_match), None) => Some((label_match.score, label_match.ranges)),
            (None, None) => None,
        };
        let Some((score, ranges)) = best else {
            continue;
        };
        let penalty = match candidate.kind {
            SwitcherKind::File => 0.0,
            SwitcherKind::Alias => 0.5,
            SwitcherKind::Unresolved => 3.0,
        };
        scored.push((
            score - penalty,
            SwitcherItem {
                path: candidate.path.clone(),
                label: candidate.label.clone(),
                kind: candidate.kind,
                downranked: candidate.downranked,
                score: score - penalty,
                ranges,
            },
        ));
    }

    scored.sort_by(|left, right| {
        left.1
            .downranked
            .cmp(&right.1.downranked)
            .then_with(|| right.0.total_cmp(&left.0))
            .then_with(|| left.1.label.len().cmp(&right.1.label.len()))
            .then_with(|| left.1.path.cmp(&right.1.path))
    });

    let mut items: Vec<SwitcherItem> = scored.into_iter().map(|(_, item)| item).collect();
    if limit > 0 {
        items.truncate(limit);
    }
    items
}

/// The note name Shift+Enter creates for `query`: the query trimmed, or
/// nothing for an empty query.
#[must_use]
pub fn switcher_create_target(query: &str) -> Option<String> {
    let name = query.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

// ---------------------------------------------------------------------------
// Full-text search
// ---------------------------------------------------------------------------

/// One line of context shown under a full-text result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchLine {
    /// One-based line number in the source text.
    pub line: u32,
    /// Byte offset of the line in the source text, for scrolling.
    pub offset: usize,
    /// The line trimmed and windowed around its first hit.
    pub snippet: String,
    /// Hit ranges inside `snippet`.
    pub ranges: Vec<Range<usize>>,
    /// Trimmed line directly above the match, when it is not blank.
    pub before: Option<String>,
    /// Trimmed line directly below the match, when it is not blank.
    pub after: Option<String>,
}

/// Field that produced the strongest part of a full-text match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    /// Note title.
    Title,
    /// Frontmatter alias.
    Alias,
    /// Frontmatter property query.
    Property,
    /// Tag filter.
    Tag,
    /// Vault-relative path.
    Path,
    /// Body content.
    Content,
    /// Empty query returning every note.
    All,
}

impl SearchField {
    /// Priority used to keep the strongest field of a multi-term match.
    const fn priority(self) -> u8 {
        match self {
            Self::Title => 6,
            Self::Alias => 5,
            Self::Property => 4,
            Self::Tag => 3,
            Self::Path => 2,
            Self::Content => 1,
            Self::All => 0,
        }
    }
}

/// Full-text and metadata search request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullTextQuery {
    /// Query text. Supports boolean `OR` and parentheses, quoted phrases,
    /// `-term` exclusions, `/regex/flags`, `match-case:` / `ignore-case:`,
    /// scoped operators (`file:`, `path:`, `content:`, `tag:`, `line:`,
    /// `block:`, `section:`, `task:`, `task-todo:`, `task-done:`), and
    /// frontmatter property queries such as `[status:done]`.
    pub text: String,
    /// Tags that must all be present on a matching note.
    pub tags: Vec<String>,
    /// Restricts hits to notes inside this vault-relative folder.
    pub folder: Option<String>,
    /// Case handling for literal matching.
    pub case_sensitivity: CaseSensitivity,
    /// Maximum number of hits; `0` means unlimited.
    pub limit: usize,
}

impl FullTextQuery {
    /// Creates a case-insensitive query with no tag filter and no limit.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tags: Vec::new(),
            folder: None,
            case_sensitivity: CaseSensitivity::Insensitive,
            limit: 0,
        }
    }

    /// Requires a tag to be present.
    #[must_use]
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Restricts results to notes inside `folder` and its subfolders.
    #[must_use]
    pub fn with_folder(mut self, folder: impl Into<String>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// Overrides case handling.
    #[must_use]
    pub const fn with_case_sensitivity(mut self, case_sensitivity: CaseSensitivity) -> Self {
        self.case_sensitivity = case_sensitivity;
        self
    }

    /// Caps the number of returned hits.
    #[must_use]
    pub const fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
}

impl From<crate::index::SearchQuery> for FullTextQuery {
    fn from(query: crate::index::SearchQuery) -> Self {
        Self {
            text: query.text,
            tags: query.tags,
            folder: None,
            case_sensitivity: query.case_sensitivity,
            limit: query.limit,
        }
    }
}

/// One document stored in a [`SearchIndex`].
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDocument {
    /// Stable note identifier.
    pub id: NoteId,
    /// Display title.
    pub title: String,
    /// Vault-relative path.
    pub path: String,
    /// Frontmatter aliases in declaration order.
    pub aliases: Vec<String>,
    /// Tags declared by the note, without `#` and lowercased.
    pub tags: Vec<String>,
    /// Full note content, or the empty string for a canvas file.
    pub content: String,
    /// Parsed frontmatter, backing property queries. Defaults when absent.
    pub frontmatter: Frontmatter,
    /// Whether the document is a `.canvas` file searched card by card.
    pub canvas: bool,
    /// Text card contents of a canvas, in file order. Empty for notes.
    pub cards: Vec<String>,
}

impl SearchDocument {
    /// Creates a document with no aliases, tags, frontmatter, or cards.
    #[must_use]
    pub fn new(
        id: NoteId,
        title: impl Into<String>,
        path: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            path: path.into(),
            aliases: Vec::new(),
            tags: Vec::new(),
            content: content.into(),
            frontmatter: Frontmatter::default(),
            canvas: false,
            cards: Vec::new(),
        }
    }

    /// Creates the document for an indexed note whose text is `body`.
    #[must_use]
    pub fn for_note(note: &crate::index::IndexedNote, body: &str) -> Self {
        let frontmatter = crate::frontmatter::split_document(body)
            .frontmatter
            .map_or_else(Frontmatter::default, |yaml| {
                crate::frontmatter::parse_yaml(yaml).unwrap_or_default()
            });
        Self::new(note.id().clone(), note.title(), note.path().as_str(), body)
            .with_aliases(note.aliases().to_vec())
            .with_tags(note.tags().iter().cloned())
            .with_frontmatter(frontmatter)
    }

    /// Adds aliases to the document.
    #[must_use]
    pub fn with_aliases(mut self, aliases: impl IntoIterator<Item = String>) -> Self {
        self.aliases = aliases.into_iter().collect();
        self
    }

    /// Adds tags to the document. Tags are normalized when the document is
    /// inserted into a [`SearchIndex`].
    #[must_use]
    pub fn with_tags(mut self, tags: impl IntoIterator<Item = String>) -> Self {
        self.tags = tags.into_iter().collect();
        self
    }

    /// Attaches parsed frontmatter for property queries.
    #[must_use]
    pub fn with_frontmatter(mut self, frontmatter: Frontmatter) -> Self {
        self.frontmatter = frontmatter;
        self
    }

    /// Marks this document as a canvas and records its text cards.
    #[must_use]
    pub fn with_cards(mut self, cards: impl IntoIterator<Item = String>) -> Self {
        self.canvas = true;
        self.cards = cards.into_iter().collect();
        self
    }

    /// Marks this document as a canvas even when it has no text cards.
    #[must_use]
    pub const fn with_canvas(mut self) -> Self {
        self.canvas = true;
        self
    }
}

/// A ranked full-text result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// Matching note identifier.
    pub id: NoteId,
    /// Matching vault-relative path.
    pub path: String,
    /// Resolved note title.
    pub title: String,
    /// Relative score; higher is a better match.
    pub score: u32,
    /// Strongest field that matched.
    pub matched_field: SearchField,
    /// Matching byte ranges inside the title.
    pub name_ranges: Vec<Range<usize>>,
    /// Matching byte ranges inside the note content, sorted and merged.
    pub content_ranges: Vec<Range<usize>>,
    /// Up to [`MAX_SNIPPET_LINES`] content lines around the first hits.
    pub lines: Vec<MatchLine>,
}

/// The field an expression is restricted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    /// The note title, or the file name for `file:`.
    Title,
    /// The file name.
    File,
    /// The full vault path.
    Path,
    /// The note body.
    Content,
    /// A note tag.
    Tag,
    /// One line of the body.
    Line,
    /// One Markdown block.
    Block,
    /// One heading section.
    Section,
    /// One task list item.
    Task,
    /// One open task list item.
    TaskTodo,
    /// One completed task list item.
    TaskDone,
}

impl SearchScope {
    fn from_prefix(prefix: &str) -> Option<Self> {
        Some(match prefix {
            "file" => Self::File,
            "title" => Self::Title,
            "path" => Self::Path,
            "content" => Self::Content,
            "tag" => Self::Tag,
            "line" => Self::Line,
            "block" => Self::Block,
            "section" => Self::Section,
            "task" => Self::Task,
            "task-todo" => Self::TaskTodo,
            "task-done" => Self::TaskDone,
            _ => return None,
        })
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Title => "Match title",
            Self::File => "Match file name",
            Self::Path => "Match file path",
            Self::Content => "Match file content",
            Self::Tag => "Match tag",
            Self::Line => "Match line",
            Self::Block => "Match block",
            Self::Section => "Match section",
            Self::Task => "Match task",
            Self::TaskTodo => "Match task (todo)",
            Self::TaskDone => "Match task (done)",
        }
    }
}

/// Direction of a property comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyCompare {
    /// `[name:>value]`.
    Greater,
    /// `[name:<value]`.
    Less,
}

/// Parsed full-text search expression.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchExpr {
    /// Every child matches; an empty group matches nothing.
    All(Vec<Self>),
    /// Any child matches.
    Any(Vec<Self>),
    /// The child does not match.
    Not(Box<Self>),
    /// A bare word.
    Text(String),
    /// A quoted phrase.
    Exact(String),
    /// `/pattern/flags`.
    Regex {
        /// Regular expression source.
        pattern: String,
        /// Flag letters (`i`, `m`, `s`).
        flags: String,
    },
    /// `match-case:`.
    CaseSensitive(Box<Self>),
    /// `ignore-case:`.
    CaseInsensitive(Box<Self>),
    /// `scope:term`.
    Field(SearchScope, Box<Self>),
    /// `[name]`.
    HasProperty(String),
    /// `[name:null]`.
    PropertyEmpty(String),
    /// `[name:true]` or `[name:false]`.
    PropertyBool(String, bool),
    /// `[name:>value]` or `[name:<value]`.
    PropertyCompare(String, PropertyCompare, String),
    /// `[name:value]`, matching the value as a query.
    PropertyMatch(String, Box<Self>),
}

impl SearchExpr {
    /// Renders the tree in Obsidian's "Explain search terms" format.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut out = String::new();
        self.explain_into(&mut out, 0);
        out
    }

    fn explain_into(&self, out: &mut String, depth: usize) {
        let indent = "  ".repeat(depth);
        let mut line = |text: &str| {
            out.push_str(&indent);
            out.push_str(text);
            out.push('\n');
        };
        match self {
            Self::All(children) => {
                line("Match all of");
                for child in children {
                    child.explain_into(out, depth.saturating_add(1));
                }
            }
            Self::Any(children) => {
                line("Match any of");
                for child in children {
                    child.explain_into(out, depth.saturating_add(1));
                }
            }
            Self::Not(child) => {
                line("Excluding");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::Text(text) => line(&format!("Matches text: \"{text}\"")),
            Self::Exact(text) => line(&format!("Contains exact text: {text}")),
            Self::Regex { pattern, flags } => {
                line(&format!("Matches regex: /{pattern}/{flags}"));
            }
            Self::CaseSensitive(child) => {
                line("Case sensitive");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::CaseInsensitive(child) => {
                line("Case insensitive");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::Field(field, child) => {
                line(field.label());
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::HasProperty(name) => line(&format!("Contains property: {name}")),
            Self::PropertyEmpty(name) => line(&format!("Is empty: {name}")),
            Self::PropertyBool(name, true) => line(&format!("Is true: {name}")),
            Self::PropertyBool(name, false) => line(&format!("Is false: {name}")),
            Self::PropertyCompare(name, PropertyCompare::Greater, value) => {
                line(&format!("Greater than: {name} > {value}"));
            }
            Self::PropertyCompare(name, PropertyCompare::Less, value) => {
                line(&format!("Less than: {name} < {value}"));
            }
            Self::PropertyMatch(name, child) => {
                line(&format!("Contains property: {name}"));
                child.explain_into(out, depth.saturating_add(1));
            }
        }
    }

    /// Whether the expression holds no term able to match anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::All(children) | Self::Any(children) => children.iter().all(Self::is_empty),
            Self::Not(child)
            | Self::CaseSensitive(child)
            | Self::CaseInsensitive(child)
            | Self::Field(_, child)
            | Self::PropertyMatch(_, child) => child.is_empty(),
            Self::Text(text) | Self::Exact(text) => text.is_empty(),
            Self::Regex { pattern, .. } => pattern.is_empty(),
            Self::HasProperty(name) | Self::PropertyEmpty(name) | Self::PropertyBool(name, _) => {
                name.is_empty()
            }
            Self::PropertyCompare(name, _, value) => name.is_empty() || value.is_empty(),
        }
    }
}

/// Parses a query string. Never fails: half-typed input is read as far as it
/// goes, the way Obsidian's search field does while typing.
#[must_use]
pub fn parse_search(input: &str) -> SearchExpr {
    let mut parser = QueryParser {
        chars: input.chars().collect(),
        pos: 0,
        nesting: 0,
    };
    let first = parser.or(None);
    parser.skip_ws();
    if parser.pos < parser.chars.len() {
        parser.pos = parser.pos.saturating_add(1);
        let rest = parser.or(None);
        return simplify_expr(SearchExpr::All(vec![first, rest]));
    }
    simplify_expr(first)
}

/// Returns the "Explain search terms" tree for `input`.
#[must_use]
pub fn explain_search(input: &str) -> String {
    parse_search(input).explain()
}

/// Flattens single-child groups and nested groups of the same kind.
fn simplify_expr(expr: SearchExpr) -> SearchExpr {
    match expr {
        SearchExpr::All(children) => {
            let mut flat = Vec::new();
            for child in children.into_iter().map(simplify_expr) {
                match child {
                    SearchExpr::All(inner) if !inner.is_empty() => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.len() == 1 {
                flat.pop().unwrap_or_else(|| SearchExpr::All(Vec::new()))
            } else {
                SearchExpr::All(flat)
            }
        }
        SearchExpr::Any(children) => {
            let mut flat = Vec::new();
            for child in children.into_iter().map(simplify_expr) {
                match child {
                    SearchExpr::Any(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.len() == 1 {
                flat.pop().unwrap_or_else(|| SearchExpr::Any(Vec::new()))
            } else {
                SearchExpr::Any(flat)
            }
        }
        SearchExpr::Not(child) => SearchExpr::Not(Box::new(simplify_expr(*child))),
        SearchExpr::CaseSensitive(child) => {
            SearchExpr::CaseSensitive(Box::new(simplify_expr(*child)))
        }
        SearchExpr::CaseInsensitive(child) => {
            SearchExpr::CaseInsensitive(Box::new(simplify_expr(*child)))
        }
        SearchExpr::Field(field, child) => {
            SearchExpr::Field(field, Box::new(simplify_expr(*child)))
        }
        SearchExpr::PropertyMatch(name, child) => {
            SearchExpr::PropertyMatch(name, Box::new(simplify_expr(*child)))
        }
        other => other,
    }
}

/// How deep groups, negations and scopes may nest in a query. Parsing and
/// matching both recurse once per level.
const MAX_QUERY_NESTING: usize = 64;

struct QueryParser {
    chars: Vec<char>,
    pos: usize,
    nesting: usize,
}

impl QueryParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos.saturating_add(offset)).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn at_terminator(&self, close: Option<char>) -> bool {
        match (self.peek(), close) {
            (None, _) => true,
            (Some(found), Some(close)) if found == close => true,
            _ => false,
        }
    }

    fn at_keyword(&self, word: &str) -> bool {
        for (index, expected) in word.chars().enumerate() {
            if self.peek_at(index) != Some(expected) {
                return false;
            }
        }
        self.peek_at(word.chars().count())
            .is_none_or(|found| found.is_whitespace() || found == '(' || found == ')')
    }

    fn at_or(&self) -> bool {
        self.at_keyword("OR")
    }

    fn nothing_follows(&self, offset: usize, close: Option<char>) -> bool {
        let mut index = offset;
        while self.peek_at(index).is_some_and(char::is_whitespace) {
            index = index.saturating_add(1);
        }
        match (self.peek_at(index), close) {
            (None, _) => true,
            (Some(found), Some(close)) => found == close,
            _ => false,
        }
    }

    fn at_dangling_and(&self, close: Option<char>) -> bool {
        self.at_keyword("AND") && self.nothing_follows(3, close)
    }

    fn or(&mut self, close: Option<char>) -> SearchExpr {
        let mut branches = vec![self.and(close)];
        loop {
            self.skip_ws();
            if self.at_or() {
                self.pos = self.pos.saturating_add(2);
                branches.push(self.and(close));
            } else {
                break;
            }
        }
        if branches.len() == 1 {
            branches
                .pop()
                .unwrap_or_else(|| SearchExpr::All(Vec::new()))
        } else {
            SearchExpr::Any(branches)
        }
    }

    fn and(&mut self, close: Option<char>) -> SearchExpr {
        let mut terms = Vec::new();
        loop {
            self.skip_ws();
            if self.at_terminator(close) || self.at_or() {
                break;
            }
            if close.is_none() && self.peek() == Some(')') {
                self.pos = self.pos.saturating_add(1);
                continue;
            }
            if self.at_dangling_and(close) {
                self.pos = self.pos.saturating_add(3);
                terms.push(SearchExpr::All(Vec::new()));
                continue;
            }
            match self.unary(close) {
                Some(term) => terms.push(term),
                None => break,
            }
        }
        SearchExpr::All(terms)
    }

    fn unary(&mut self, close: Option<char>) -> Option<SearchExpr> {
        if self.nesting >= MAX_QUERY_NESTING {
            // Nothing past this depth can be meant: drop the rest of the query.
            self.pos = self.chars.len();
            return None;
        }
        self.nesting = self.nesting.saturating_add(1);
        let term = self.unary_term(close);
        self.nesting = self.nesting.saturating_sub(1);
        term
    }

    fn unary_term(&mut self, close: Option<char>) -> Option<SearchExpr> {
        if self.peek() == Some('-') {
            if self.nothing_follows(1, close) {
                self.pos = self.pos.saturating_add(1);
                self.skip_ws();
                return None;
            }
            self.pos = self.pos.saturating_add(1);
            return self.unary(close).map_or_else(
                || Some(SearchExpr::Text("-".to_owned())),
                |child| Some(SearchExpr::Not(Box::new(child))),
            );
        }
        self.primary(close)
    }

    fn primary(&mut self, close: Option<char>) -> Option<SearchExpr> {
        match self.peek()? {
            '(' => {
                self.pos = self.pos.saturating_add(1);
                let inner = self.or(Some(')'));
                if self.peek() == Some(')') {
                    self.pos = self.pos.saturating_add(1);
                }
                Some(inner)
            }
            '"' => {
                self.pos = self.pos.saturating_add(1);
                Some(SearchExpr::Exact(self.quoted()))
            }
            '/' => {
                self.pos = self.pos.saturating_add(1);
                Some(self.regex())
            }
            '[' => {
                self.pos = self.pos.saturating_add(1);
                Some(self.property())
            }
            _ => self.word(close),
        }
    }

    fn regex(&mut self) -> SearchExpr {
        let mut pattern = String::new();
        let mut closed = false;
        while let Some(found) = self.peek() {
            self.pos = self.pos.saturating_add(1);
            if found == '\\' {
                pattern.push(found);
                if let Some(next) = self.peek() {
                    pattern.push(next);
                    self.pos = self.pos.saturating_add(1);
                }
            } else if found == '/' {
                closed = true;
                break;
            } else {
                pattern.push(found);
            }
        }
        let mut flags = String::new();
        if closed {
            while let Some(found) = self.peek() {
                if found.is_ascii_alphabetic() {
                    flags.push(found);
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
        }
        SearchExpr::Regex { pattern, flags }
    }

    fn quoted(&mut self) -> String {
        let mut out = String::new();
        while let Some(found) = self.peek() {
            self.pos = self.pos.saturating_add(1);
            match found {
                '\\' if self.peek() == Some('"') => {
                    out.push('"');
                    self.pos = self.pos.saturating_add(1);
                }
                '"' => break,
                other => out.push(other),
            }
        }
        out
    }

    fn word(&mut self, close: Option<char>) -> Option<SearchExpr> {
        let start = self.pos;
        let mut word = String::new();
        while let Some(found) = self.peek() {
            if found.is_whitespace() || found == '(' || found == ')' || Some(found) == close {
                break;
            }
            if found == ':' {
                let prefix = word.as_str();
                let is_prefix = SearchScope::from_prefix(prefix).is_some()
                    || prefix == "match-case"
                    || prefix == "ignore-case";
                if is_prefix {
                    self.pos = self.pos.saturating_add(1);
                    let inner = self
                        .unary(close)
                        .unwrap_or_else(|| SearchExpr::Text(String::new()));
                    return Some(match prefix {
                        "match-case" => SearchExpr::CaseSensitive(Box::new(inner)),
                        "ignore-case" => SearchExpr::CaseInsensitive(Box::new(inner)),
                        other => {
                            let field = SearchScope::from_prefix(other)?;
                            SearchExpr::Field(field, Box::new(inner))
                        }
                    });
                }
            }
            if found == '"' && word.is_empty() {
                break;
            }
            word.push(found);
            self.pos = self.pos.saturating_add(1);
        }
        if word.is_empty() {
            if self.pos == start {
                self.pos = self.pos.saturating_add(1);
            }
            return None;
        }
        Some(SearchExpr::Text(word))
    }

    fn property(&mut self) -> SearchExpr {
        let mut name = String::new();
        while let Some(found) = self.peek() {
            if found == ']' || found == ':' {
                break;
            }
            name.push(found);
            self.pos = self.pos.saturating_add(1);
        }
        let name = name.trim().trim_matches('"').trim().to_owned();
        match self.peek() {
            Some(']') => {
                self.pos = self.pos.saturating_add(1);
                SearchExpr::HasProperty(name)
            }
            Some(':') => {
                self.pos = self.pos.saturating_add(1);
                self.skip_ws();
                let value_start = self.pos;
                let value = self.or(Some(']'));
                let raw: String = self
                    .chars
                    .get(value_start..self.pos)
                    .map_or_else(String::new, |slice| slice.iter().collect());
                if self.peek() == Some(']') {
                    self.pos = self.pos.saturating_add(1);
                }
                let raw = raw.trim();
                if raw == "null" {
                    SearchExpr::PropertyEmpty(name)
                } else if raw == "true" {
                    SearchExpr::PropertyBool(name, true)
                } else if raw == "false" {
                    SearchExpr::PropertyBool(name, false)
                } else if let Some(value) = raw.strip_prefix('>') {
                    SearchExpr::PropertyCompare(
                        name,
                        PropertyCompare::Greater,
                        value.trim().to_owned(),
                    )
                } else if let Some(value) = raw.strip_prefix('<') {
                    SearchExpr::PropertyCompare(
                        name,
                        PropertyCompare::Less,
                        value.trim().to_owned(),
                    )
                } else {
                    SearchExpr::PropertyMatch(name, Box::new(value))
                }
            }
            _ => SearchExpr::HasProperty(name),
        }
    }
}

/// An error while compiling a full-text query.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    /// A `/pattern/` could not be compiled.
    #[error("invalid regex: {0}")]
    Regex(String),
}

/// Returns a diagnostic for a query that cannot be compiled, such as one with
/// an invalid regular expression.
#[must_use]
pub fn search_query_error(input: &str) -> Option<String> {
    SearchProgram::new(input)
        .err()
        .map(|error| error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseMode {
    Insensitive,
    Sensitive,
}

#[derive(Debug, Clone)]
struct SearchProgram {
    expr: SearchExpr,
    root: CompiledNode,
}

impl SearchProgram {
    fn new(input: &str) -> Result<Self, SearchError> {
        let expr = parse_search(input);
        let root = compile_expr(&expr)?;
        Ok(Self { expr, root })
    }

    fn is_empty(&self) -> bool {
        self.expr.is_empty()
    }
}

#[derive(Debug, Clone)]
enum CompiledNode {
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Text {
        insensitive: Regex,
        sensitive: Regex,
    },
    Tag(String),
    Field(SearchScope, Box<Self>),
    Case(CaseMode, Box<Self>),
    HasProperty(String),
    PropertyEmpty(String),
    PropertyBool(String, bool),
    PropertyCompare(String, PropertyCompare, String),
    PropertyMatch(String, Box<Self>),
}

fn compile_expr(expr: &SearchExpr) -> Result<CompiledNode, SearchError> {
    Ok(match expr {
        SearchExpr::All(children) => CompiledNode::All(
            children
                .iter()
                .map(compile_expr)
                .collect::<Result<_, _>>()?,
        ),
        SearchExpr::Any(children) => CompiledNode::Any(
            children
                .iter()
                .map(compile_expr)
                .collect::<Result<_, _>>()?,
        ),
        SearchExpr::Not(child) => CompiledNode::Not(Box::new(compile_expr(child)?)),
        SearchExpr::Text(text) | SearchExpr::Exact(text) => compile_literal(text)?,
        SearchExpr::Regex { pattern, flags } => {
            let build = |insensitive: CaseMode| {
                RegexBuilder::new(pattern)
                    .case_insensitive(
                        matches!(insensitive, CaseMode::Insensitive) || flags.contains('i'),
                    )
                    .multi_line(flags.contains('m'))
                    .dot_matches_new_line(flags.contains('s'))
                    .build()
                    .map_err(|error: fancy_regex::Error| SearchError::Regex(error.to_string()))
            };
            CompiledNode::Text {
                insensitive: build(CaseMode::Insensitive)?,
                sensitive: build(CaseMode::Sensitive)?,
            }
        }
        SearchExpr::CaseSensitive(child) => {
            CompiledNode::Case(CaseMode::Sensitive, Box::new(compile_expr(child)?))
        }
        SearchExpr::CaseInsensitive(child) => {
            CompiledNode::Case(CaseMode::Insensitive, Box::new(compile_expr(child)?))
        }
        SearchExpr::Field(SearchScope::Tag, child) => match child.as_ref() {
            SearchExpr::Text(tag) | SearchExpr::Exact(tag) => CompiledNode::Tag(normalize_tag(tag)),
            other => CompiledNode::Field(SearchScope::Tag, Box::new(compile_expr(other)?)),
        },
        SearchExpr::Field(field, child) => {
            CompiledNode::Field(*field, Box::new(compile_expr(child)?))
        }
        SearchExpr::HasProperty(name) => CompiledNode::HasProperty(name.to_lowercase()),
        SearchExpr::PropertyEmpty(name) => CompiledNode::PropertyEmpty(name.to_lowercase()),
        SearchExpr::PropertyBool(name, value) => {
            CompiledNode::PropertyBool(name.to_lowercase(), *value)
        }
        SearchExpr::PropertyCompare(name, compare, value) => {
            CompiledNode::PropertyCompare(name.to_lowercase(), *compare, value.clone())
        }
        SearchExpr::PropertyMatch(name, child) => {
            CompiledNode::PropertyMatch(name.to_lowercase(), Box::new(compile_expr(child)?))
        }
    })
}

fn compile_literal(text: &str) -> Result<CompiledNode, SearchError> {
    let escaped = fancy_regex::escape(text);
    let build = |case: CaseMode| {
        RegexBuilder::new(&escaped)
            .case_insensitive(matches!(case, CaseMode::Insensitive))
            .build()
            .map_err(|error: fancy_regex::Error| SearchError::Regex(error.to_string()))
    };
    Ok(CompiledNode::Text {
        insensitive: build(CaseMode::Insensitive)?,
        sensitive: build(CaseMode::Sensitive)?,
    })
}

/// In-memory full-text index for one vault.
///
/// The index owns a prepared copy of every [`SearchDocument`], including the
/// structural ranges used by scoped operators, so repeated queries do not
/// re-parse note bodies.
#[derive(Debug, Default)]
pub struct SearchIndex {
    documents: BTreeMap<NoteId, PreparedDocument>,
}

impl SearchIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of indexed documents.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Returns whether the index holds no documents.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    /// Removes every document.
    pub fn clear(&mut self) {
        self.documents.clear();
    }

    /// Returns a stored document.
    #[must_use]
    pub fn get(&self, id: &NoteId) -> Option<&SearchDocument> {
        self.documents.get(id).map(|prepared| &prepared.document)
    }

    /// Iterates over stored documents in identifier order.
    pub fn documents(&self) -> impl Iterator<Item = &SearchDocument> {
        self.documents.values().map(|prepared| &prepared.document)
    }

    /// Inserts or replaces a document, returning the previous document.
    pub fn upsert(&mut self, document: SearchDocument) -> Option<SearchDocument> {
        let id = document.id.clone();
        let prepared = PreparedDocument::new(document);
        self.documents
            .insert(id, prepared)
            .map(|previous| previous.document)
    }

    /// Removes a document, returning it when it was present.
    pub fn remove(&mut self, id: &NoteId) -> Option<SearchDocument> {
        self.documents.remove(id).map(|prepared| prepared.document)
    }

    /// Runs a full-text and metadata search.
    #[must_use]
    pub fn search(&self, query: &FullTextQuery) -> Vec<SearchResult> {
        let Ok(program) = SearchProgram::new(&query.text) else {
            return Vec::new();
        };
        let filters: Vec<String> = query
            .tags
            .iter()
            .map(|tag| normalize_tag(tag))
            .filter(|tag| !tag.is_empty())
            .collect();
        let base_case = match query.case_sensitivity {
            CaseSensitivity::Sensitive => CaseMode::Sensitive,
            CaseSensitivity::Insensitive => CaseMode::Insensitive,
        };
        let folder = query
            .folder
            .as_deref()
            .map(|folder| folder.trim_matches('/'))
            .filter(|folder| !folder.is_empty());

        let mut results = Vec::new();
        for prepared in self.documents.values() {
            if folder.is_some_and(|folder| !path_in_folder(&prepared.document.path, folder)) {
                continue;
            }
            if let Some(result) = prepared.evaluate(&program, &filters, base_case) {
                results.push(result);
            }
        }

        results.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.title.len().cmp(&right.title.len()))
                .then_with(|| left.id.cmp(&right.id))
        });
        if query.limit > 0 {
            results.truncate(query.limit);
        }
        results
    }
}

/// A task list line inside a document.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskLine {
    range: Range<usize>,
    done: bool,
}

/// Structural ranges of one Markdown text, for scoped operators.
#[derive(Debug, Default)]
struct Structure {
    blocks: Vec<Range<usize>>,
    sections: Vec<Range<usize>>,
    tasks: Vec<TaskLine>,
}

/// One prepared canvas text card.
#[derive(Debug)]
struct PreparedCard {
    text: String,
    tags: Vec<String>,
    structure: Structure,
}

/// A note prepared for repeated [`NoteQuery`] checks.
#[derive(Debug)]
pub struct SearchableNote(PreparedDocument);

impl SearchableNote {
    /// Prepares `document`.
    #[must_use]
    pub fn new(document: SearchDocument) -> Self {
        Self(PreparedDocument::new(document))
    }
}

impl PartialEq for SearchableNote {
    fn eq(&self, other: &Self) -> bool {
        self.0.document == other.0.document
    }
}

/// A search query that answers yes or no for one note at a time.
#[derive(Debug)]
pub struct NoteQuery(Option<SearchProgram>);

impl NoteQuery {
    /// Compiles `query`. One with an invalid regular expression matches
    /// nothing, as in search.
    #[must_use]
    pub fn new(query: &str) -> Self {
        Self(SearchProgram::new(query).ok())
    }

    /// Whether `note` matches.
    #[must_use]
    pub fn matches(&self, note: &SearchableNote) -> bool {
        self.0.as_ref().is_some_and(|program| {
            note.0
                .evaluate(program, &[], CaseMode::Insensitive)
                .is_some()
        })
    }
}

/// A document with pre-parsed structure ready for matching.
#[derive(Debug)]
struct PreparedDocument {
    document: SearchDocument,
    normalized_tags: Vec<String>,
    structure: Structure,
    cards: Vec<PreparedCard>,
}

impl PreparedDocument {
    fn new(document: SearchDocument) -> Self {
        let normalized_tags = document.tags.iter().map(|tag| normalize_tag(tag)).collect();
        let structure = if document.canvas {
            Structure::default()
        } else {
            parse_structure(&document.content)
        };
        let cards = document
            .cards
            .iter()
            .map(|card| {
                let tags = crate::markdown::Document::parse(card, "")
                    .tags
                    .iter()
                    .map(|tag| normalize_tag(&tag.name))
                    .collect();
                PreparedCard {
                    text: card.clone(),
                    tags,
                    structure: parse_structure(card),
                }
            })
            .collect();
        Self {
            document,
            normalized_tags,
            structure,
            cards,
        }
    }

    fn has_all_tags(&self, filters: &[String]) -> bool {
        filters
            .iter()
            .all(|tag| tags_contain(&self.normalized_tags, tag))
    }

    fn evaluate(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if self.document.canvas {
            self.evaluate_canvas(program, filters, base_case)
        } else {
            self.evaluate_note(program, filters, base_case)
        }
    }

    fn evaluate_note(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if !self.has_all_tags(filters) {
            return None;
        }
        let content = self.document.content.as_str();
        let mut hits = MatchAccumulator::default();
        if program.is_empty() {
            if filters.is_empty() {
                return None;
            }
            hits.tag = filters.len();
            for tag in filters {
                tag_occurrences(tag, content, 0, &mut hits.content);
            }
            return Some(self.finish(hits, content));
        }
        let view = SearchableView {
            document: &self.document,
            name: file_name(&self.document.path),
            tags: &self.normalized_tags,
            structure: &self.structure,
        };
        let scope = EvalScope {
            text: content,
            base: 0,
            kind: ScopeKind::Note,
            target: RangeTarget::Content,
        };
        if !eval_node(&program.root, &view, scope, base_case, &mut hits) {
            return None;
        }
        Some(self.finish(hits, content))
    }

    fn evaluate_canvas(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if program.is_empty() && filters.is_empty() {
            return None;
        }
        let name = file_name(&self.document.path);
        let whole_structure = Structure::default();
        let whole_view = SearchableView {
            document: &self.document,
            name,
            tags: &[],
            structure: &whole_structure,
        };
        let mut hits = MatchAccumulator::default();
        let matched = if program.is_empty() {
            false
        } else {
            let scope = EvalScope {
                text: "",
                base: 0,
                kind: ScopeKind::CanvasFile,
                target: RangeTarget::Content,
            };
            eval_node(&program.root, &whole_view, scope, base_case, &mut hits)
        };

        let mut joined = String::new();
        let mut bases = Vec::with_capacity(self.cards.len());
        for card in &self.cards {
            if !joined.is_empty() {
                joined.push('\n');
            }
            bases.push(joined.len());
            joined.push_str(&card.text);
        }

        let mut card_matched = false;
        for (card, base) in self.cards.iter().zip(bases.iter().copied()) {
            if !filters.iter().all(|tag| tags_contain(&card.tags, tag)) {
                continue;
            }
            if program.is_empty() {
                if !filters.is_empty() {
                    card_matched = true;
                    for tag in filters {
                        tag_occurrences(tag, &card.text, base, &mut hits.content);
                    }
                }
                continue;
            }
            let view = SearchableView {
                document: &self.document,
                name,
                tags: &card.tags,
                structure: &card.structure,
            };
            let scope = EvalScope {
                text: &card.text,
                base,
                kind: ScopeKind::Text,
                target: RangeTarget::Content,
            };
            let mut local = MatchAccumulator::default();
            if eval_node(&program.root, &view, scope, base_case, &mut local) {
                card_matched = true;
                hits.extend(local);
            }
        }
        if !matched && !card_matched {
            return None;
        }
        Some(self.finish(hits, &joined))
    }

    fn finish(&self, hits: MatchAccumulator, content_text: &str) -> SearchResult {
        let name_ranges = merge_ranges(hits.title);
        let content_ranges = merge_ranges(hits.content);
        let mut lines = if content_ranges.is_empty() {
            Vec::new()
        } else {
            match_lines(content_text, &content_ranges)
        };
        lines.truncate(MAX_SNIPPET_LINES);

        let mut score: u32 = 0;
        let mut matched_field = SearchField::All;
        let improve = |candidate: SearchField, current: &mut SearchField| {
            if candidate.priority() > current.priority() {
                *current = candidate;
            }
        };
        if !name_ranges.is_empty() {
            score = score
                .saturating_add(260)
                .saturating_add(occurrence_bonus(name_ranges.len()));
            improve(SearchField::Title, &mut matched_field);
        }
        if !hits.alias.is_empty() {
            score = score
                .saturating_add(220)
                .saturating_add(occurrence_bonus(hits.alias.len()));
            improve(SearchField::Alias, &mut matched_field);
        }
        if !hits.path.is_empty() {
            score = score
                .saturating_add(180)
                .saturating_add(occurrence_bonus(hits.path.len()));
            improve(SearchField::Path, &mut matched_field);
        }
        if hits.name_hit {
            score = score.saturating_add(200);
            improve(SearchField::Title, &mut matched_field);
        }
        if hits.property > 0 {
            score = score
                .saturating_add(250)
                .saturating_add(occurrence_bonus(hits.property));
            improve(SearchField::Property, &mut matched_field);
        }
        if hits.tag > 0 {
            score = score
                .saturating_add(300)
                .saturating_add(occurrence_bonus(hits.tag));
            improve(SearchField::Tag, &mut matched_field);
        }
        if !content_ranges.is_empty() {
            score = score
                .saturating_add(100)
                .saturating_add(occurrence_bonus(content_ranges.len()));
            improve(SearchField::Content, &mut matched_field);
        }

        SearchResult {
            id: self.document.id.clone(),
            path: self.document.path.clone(),
            title: self.document.title.clone(),
            score,
            matched_field,
            name_ranges,
            content_ranges,
            lines,
        }
    }
}

/// Score added for repeated occurrences, capped so one noisy field cannot
/// dominate the result.
fn occurrence_bonus(count: usize) -> u32 {
    if count > 5 {
        50
    } else {
        u32::try_from(count).map_or(0, |count| count.saturating_mul(10))
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn path_in_folder(path: &str, folder: &str) -> bool {
    let path = path.to_lowercase();
    let prefix = format!("{}/", folder.to_lowercase());
    path.starts_with(&prefix)
}

fn tags_contain(tags: &[String], wanted: &str) -> bool {
    let wanted = normalize_tag(wanted);
    if wanted.is_empty() {
        return true;
    }
    let child_prefix = format!("{wanted}/");
    tags.iter()
        .any(|present| present == &wanted || present.starts_with(&child_prefix))
}

/// A document view for one evaluation, either a whole note, a canvas file, or
/// one canvas text card.
struct SearchableView<'a> {
    document: &'a SearchDocument,
    name: &'a str,
    tags: &'a [String],
    structure: &'a Structure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// Whole note: bare terms match title, aliases, path, and content.
    Note,
    /// Canvas file: bare terms match only the file name.
    CanvasFile,
    /// One part of a document: bare terms match only this text.
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeTarget {
    Title,
    Alias,
    Path,
    Name,
    Content,
    Discard,
}

#[derive(Clone, Copy)]
struct EvalScope<'a> {
    text: &'a str,
    base: usize,
    kind: ScopeKind,
    target: RangeTarget,
}

#[derive(Debug, Default)]
struct MatchAccumulator {
    title: Vec<Range<usize>>,
    alias: Vec<Range<usize>>,
    path: Vec<Range<usize>>,
    content: Vec<Range<usize>>,
    name_hit: bool,
    tag: usize,
    property: usize,
}

impl MatchAccumulator {
    fn extend(&mut self, other: Self) {
        self.title.extend(other.title);
        self.alias.extend(other.alias);
        self.path.extend(other.path);
        self.content.extend(other.content);
        self.name_hit |= other.name_hit;
        self.tag = self.tag.saturating_add(other.tag);
        self.property = self.property.saturating_add(other.property);
    }

    fn push(&mut self, target: RangeTarget, range: Range<usize>) {
        match target {
            RangeTarget::Title => self.title.push(range),
            RangeTarget::Alias => self.alias.push(range),
            RangeTarget::Path => self.path.push(range),
            RangeTarget::Name => self.name_hit = true,
            RangeTarget::Content => self.content.push(range),
            RangeTarget::Discard => {}
        }
    }
}

fn eval_node(
    node: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let found = eval_inner(node, view, scope, case, hits);
    if found && let Some(name) = property_name(node) {
        hits.property = hits.property.saturating_add(1);
        if let Some(range) = property_key_range(&view.document.content, name) {
            hits.content.push(range);
        }
    }
    found
}

fn property_name(node: &CompiledNode) -> Option<&str> {
    match node {
        CompiledNode::HasProperty(name)
        | CompiledNode::PropertyEmpty(name)
        | CompiledNode::PropertyBool(name, _)
        | CompiledNode::PropertyCompare(name, _, _)
        | CompiledNode::PropertyMatch(name, _) => Some(name),
        _ => None,
    }
}

fn eval_inner(
    node: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    match node {
        CompiledNode::All(children) => {
            if children.is_empty() {
                return false;
            }
            let mut local = MatchAccumulator::default();
            for child in children {
                if !eval_node(child, view, scope, case, &mut local) {
                    return false;
                }
            }
            hits.extend(local);
            true
        }
        CompiledNode::Any(children) => {
            let mut any = false;
            for child in children {
                let mut local = MatchAccumulator::default();
                if eval_node(child, view, scope, case, &mut local) {
                    any = true;
                    hits.extend(local);
                }
            }
            any
        }
        CompiledNode::Not(child) => {
            let mut local = MatchAccumulator::default();
            !eval_node(child, view, scope, case, &mut local)
        }
        CompiledNode::Text {
            insensitive,
            sensitive,
        } => {
            let regex = match case {
                CaseMode::Insensitive => insensitive,
                CaseMode::Sensitive => sensitive,
            };
            let mut found = find_all(regex, scope.text, scope.base, scope.target, hits);
            match scope.kind {
                ScopeKind::Note => {
                    found |= find_all(regex, &view.document.title, 0, RangeTarget::Title, hits);
                    for alias in &view.document.aliases {
                        found |= find_all(regex, alias, 0, RangeTarget::Alias, hits);
                    }
                    found |= find_all(regex, &view.document.path, 0, RangeTarget::Path, hits);
                    if view.name != view.document.title {
                        found |= find_all(regex, view.name, 0, RangeTarget::Name, hits);
                    }
                }
                ScopeKind::CanvasFile => {
                    found |= find_all(regex, &view.document.title, 0, RangeTarget::Title, hits);
                }
                ScopeKind::Text => {}
            }
            found || regex.as_str().is_empty()
        }
        CompiledNode::Case(mode, child) => eval_node(child, view, scope, *mode, hits),
        CompiledNode::Tag(tag) => {
            let found = tags_contain(view.tags, tag);
            if found {
                hits.tag = hits.tag.saturating_add(1);
                tag_occurrences(tag, scope.text, scope.base, &mut hits.content);
            }
            found
        }
        CompiledNode::Field(field, child) => eval_field(*field, child, view, scope, case, hits),
        CompiledNode::HasProperty(_)
        | CompiledNode::PropertyEmpty(_)
        | CompiledNode::PropertyBool(_, _)
        | CompiledNode::PropertyCompare(_, _, _)
        | CompiledNode::PropertyMatch(_, _) => eval_property(node, view, case),
    }
}

fn eval_property(node: &CompiledNode, view: &SearchableView<'_>, case: CaseMode) -> bool {
    match node {
        CompiledNode::HasProperty(name) => property_value(view.document, name).is_some(),
        CompiledNode::PropertyEmpty(name) => {
            property_value(view.document, name).is_some_and(|value| property_is_empty(&value))
        }
        CompiledNode::PropertyBool(name, wanted) => {
            let text = if *wanted { "true" } else { "false" };
            property_value(view.document, name).is_some_and(|value| {
                property_strings(&value)
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(text))
            })
        }
        CompiledNode::PropertyCompare(name, compare, rhs) => property_value(view.document, name)
            .is_some_and(|value| {
                property_strings(&value)
                    .iter()
                    .any(|lhs| compare_property(lhs, rhs) == Some(*compare))
            }),
        CompiledNode::PropertyMatch(name, child) => property_value(view.document, name)
            .is_some_and(|value| {
                property_strings(&value).iter().any(|text| {
                    let mut local = MatchAccumulator::default();
                    let value_scope = EvalScope {
                        text,
                        base: 0,
                        kind: ScopeKind::Text,
                        target: RangeTarget::Discard,
                    };
                    eval_node(child, view, value_scope, case, &mut local)
                })
            }),
        _ => false,
    }
}

fn eval_field(
    field: SearchScope,
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    match field {
        SearchScope::Content => {
            let content_scope = EvalScope {
                kind: ScopeKind::Text,
                ..scope
            };
            eval_node(child, view, content_scope, case, hits)
        }
        SearchScope::Title => eval_named_scope(
            child,
            view,
            &view.document.title,
            RangeTarget::Title,
            case,
            hits,
        ),
        SearchScope::File => {
            let mut local = MatchAccumulator::default();
            let title_found = eval_named_scope(
                child,
                view,
                &view.document.title,
                RangeTarget::Title,
                case,
                &mut local,
            );
            let name_found =
                eval_named_scope(child, view, view.name, RangeTarget::Name, case, &mut local);
            if title_found || name_found {
                hits.extend(local);
                true
            } else {
                false
            }
        }
        SearchScope::Path => eval_named_scope(
            child,
            view,
            &view.document.path,
            RangeTarget::Path,
            case,
            hits,
        ),
        SearchScope::Tag => eval_tag_field(child, view, case, hits),
        SearchScope::Line => eval_line_field(child, view, scope, case, hits),
        SearchScope::Block => {
            eval_ranges(child, view, scope, view.structure.blocks.iter(), case, hits)
        }
        SearchScope::Section => eval_ranges(
            child,
            view,
            scope,
            view.structure.sections.iter(),
            case,
            hits,
        ),
        SearchScope::Task | SearchScope::TaskTodo | SearchScope::TaskDone => {
            let wanted = match field {
                SearchScope::TaskTodo => Some(false),
                SearchScope::TaskDone => Some(true),
                _ => None,
            };
            let ranges = view
                .structure
                .tasks
                .iter()
                .filter(|task| wanted.is_none_or(|want| task.done == want))
                .map(|task| &task.range);
            eval_ranges(child, view, scope, ranges, case, hits)
        }
    }
}

fn eval_tag_field(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let found = view.tags.iter().any(|tag| {
        let mut local = MatchAccumulator::default();
        let tag_scope = EvalScope {
            text: tag,
            base: 0,
            kind: ScopeKind::Text,
            target: RangeTarget::Discard,
        };
        eval_node(child, view, tag_scope, case, &mut local)
    });
    if found {
        hits.tag = hits.tag.saturating_add(1);
    }
    found
}

fn eval_line_field(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let mut any = false;
    let mut at: usize = 0;
    for line in scope.text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let line_scope = EvalScope {
            text: trimmed,
            base: scope.base.saturating_add(at),
            kind: ScopeKind::Text,
            target: scope.target,
        };
        let mut local = MatchAccumulator::default();
        if eval_node(child, view, line_scope, case, &mut local) {
            any = true;
            hits.extend(local);
        }
        at = at.saturating_add(line.len());
    }
    any
}

fn eval_named_scope(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    text: &str,
    target: RangeTarget,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let named_scope = EvalScope {
        text,
        base: 0,
        kind: ScopeKind::Text,
        target,
    };
    eval_node(child, view, named_scope, case, hits)
}

fn eval_ranges<'r>(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    ranges: impl Iterator<Item = &'r Range<usize>>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let mut any = false;
    for range in ranges {
        let Some(text) = scope.text.get(range.clone()) else {
            continue;
        };
        let range_scope = EvalScope {
            text,
            base: scope.base.saturating_add(range.start),
            kind: ScopeKind::Text,
            target: scope.target,
        };
        let mut local = MatchAccumulator::default();
        if eval_node(child, view, range_scope, case, &mut local) {
            any = true;
            hits.extend(local);
        }
    }
    any
}

fn find_all(
    regex: &Regex,
    text: &str,
    base: usize,
    target: RangeTarget,
    hits: &mut MatchAccumulator,
) -> bool {
    if regex.as_str().is_empty() {
        return true;
    }
    let mut found = false;
    for matched in regex.find_iter(text).flatten() {
        found = true;
        if matched.end() > matched.start() {
            hits.push(
                target,
                base.saturating_add(matched.start())..base.saturating_add(matched.end()),
            );
        }
    }
    found
}

/// A frontmatter property value, borrowed from the document.
enum PropertyValue<'a> {
    Metadata(&'a MetadataValue),
    Text(&'a str),
    List(&'a [String]),
}

fn property_value<'a>(document: &'a SearchDocument, name: &str) -> Option<PropertyValue<'a>> {
    if name.eq_ignore_ascii_case("title") {
        return document
            .frontmatter
            .title
            .as_deref()
            .map(PropertyValue::Text);
    }
    if name.eq_ignore_ascii_case("aliases") || name.eq_ignore_ascii_case("alias") {
        let aliases = if document.frontmatter.aliases.is_empty() {
            document.aliases.as_slice()
        } else {
            document.frontmatter.aliases.as_slice()
        };
        return (!aliases.is_empty()).then_some(PropertyValue::List(aliases));
    }
    if name.eq_ignore_ascii_case("tags") || name.eq_ignore_ascii_case("tag") {
        let tags = if document.frontmatter.tags.is_empty() {
            document.tags.as_slice()
        } else {
            document.frontmatter.tags.as_slice()
        };
        return (!tags.is_empty()).then_some(PropertyValue::List(tags));
    }
    document
        .frontmatter
        .metadata
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| PropertyValue::Metadata(value))
}

fn property_is_empty(value: &PropertyValue<'_>) -> bool {
    match value {
        PropertyValue::Text(text) => text.trim().is_empty(),
        PropertyValue::List(items) => items.is_empty(),
        PropertyValue::Metadata(metadata) => metadata_is_empty(metadata),
    }
}

fn metadata_is_empty(value: &MetadataValue) -> bool {
    match value {
        MetadataValue::Null => true,
        MetadataValue::String(text) => text.trim().is_empty(),
        MetadataValue::Sequence(items) => items.is_empty(),
        MetadataValue::Mapping(map) => map.is_empty(),
        MetadataValue::Bool(_) | MetadataValue::Integer(_) | MetadataValue::Float(_) => false,
    }
}

fn property_strings(value: &PropertyValue<'_>) -> Vec<String> {
    match value {
        PropertyValue::Text(text) => vec![(*text).to_owned()],
        PropertyValue::List(items) => items.to_vec(),
        PropertyValue::Metadata(metadata) => metadata_strings(metadata),
    }
}

fn metadata_strings(value: &MetadataValue) -> Vec<String> {
    match value {
        MetadataValue::Null => vec![String::new()],
        MetadataValue::Bool(flag) => vec![flag.to_string()],
        MetadataValue::Integer(number) => vec![number.to_string()],
        MetadataValue::Float(number) => vec![number.to_string()],
        MetadataValue::String(text) => vec![text.clone()],
        MetadataValue::Sequence(items) => items.iter().flat_map(metadata_strings).collect(),
        MetadataValue::Mapping(map) => map.values().flat_map(metadata_strings).collect(),
    }
}

fn compare_property(lhs: &str, rhs: &str) -> Option<PropertyCompare> {
    let ordering = match (lhs.trim().parse::<f64>(), rhs.trim().parse::<f64>()) {
        (Ok(left), Ok(right)) => left.partial_cmp(&right)?,
        _ => lhs.trim().cmp(rhs.trim()),
    };
    match ordering {
        std::cmp::Ordering::Greater => Some(PropertyCompare::Greater),
        std::cmp::Ordering::Less => Some(PropertyCompare::Less),
        std::cmp::Ordering::Equal => None,
    }
}

/// The key as written on its own frontmatter line, so a property hit has a
/// line to show and highlights the key, matching Obsidian's result rows.
fn property_key_range(content: &str, name: &str) -> Option<Range<usize>> {
    let split = crate::frontmatter::split_document(content);
    let _ = split.frontmatter?;
    let frontmatter_len = content.len().saturating_sub(split.body.len());
    let frontmatter = content.get(..frontmatter_len)?;
    let last = name.rsplit('.').next().unwrap_or(name);
    let dotted = name.contains('.');
    let mut at: usize = 0;
    for line in frontmatter.split_inclusive('\n') {
        let body_line = line.trim_end_matches(['\n', '\r']);
        let trimmed = body_line.trim_start();
        let lead = body_line.len().saturating_sub(trimmed.len());
        if let Some(colon) = trimmed.find(':') {
            let raw_key = trimmed.get(..colon)?.trim();
            let key = raw_key.trim_matches('"');
            let matches = if lead == 0 {
                key.eq_ignore_ascii_case(name) || (dotted && key.eq_ignore_ascii_case(last))
            } else {
                dotted && key.eq_ignore_ascii_case(last)
            };
            if matches && let Some(key_at) = body_line.find(raw_key) {
                let quote = usize::from(raw_key.starts_with('"'));
                let start = at.saturating_add(key_at).saturating_add(quote);
                let end = at
                    .saturating_add(key_at)
                    .saturating_add(raw_key.len())
                    .saturating_sub(quote);
                return Some(start..end);
            }
        }
        at = at.saturating_add(line.len());
    }
    None
}

/// Highlights where a matched tag is written: inline `#tag` and `#tag/sub`,
/// and the bare name on a frontmatter `tags:` line or its list items.
fn tag_occurrences(tag: &str, text: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let tag = normalize_tag(tag);
    if tag.is_empty() {
        return;
    }
    let mut at = 0;
    while let Some(relative) = text.get(at..).and_then(|rest| rest.find('#')) {
        let hash = at.saturating_add(relative);
        let previous = text
            .get(..hash)
            .and_then(|before| before.chars().next_back());
        let boundary = previous.is_none_or(|character| {
            !character.is_alphanumeric() && character != '_' && character != '/' && character != '#'
        });
        let candidate_start = hash.saturating_add(1);
        let candidate_len = tag_candidate_len(text.get(candidate_start..).unwrap_or(""));
        let candidate_end = candidate_start.saturating_add(candidate_len);
        if boundary && let Some(candidate) = text.get(candidate_start..candidate_end) {
            let lower = candidate.to_lowercase();
            if lower == tag || lower.starts_with(&format!("{tag}/")) {
                out.push(base.saturating_add(hash)..base.saturating_add(candidate_end));
            }
        }
        at = hash.saturating_add(1);
    }

    let split = crate::frontmatter::split_document(text);
    let Some(frontmatter) = split.frontmatter else {
        return;
    };
    let mut line_at = 0;
    for line in frontmatter.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        if trimmed.starts_with("tags:") || trimmed.starts_with("tag:") || trimmed.starts_with("- ")
        {
            let mut search_at = 0;
            while let Some(found) = body.get(search_at..).and_then(|rest| rest.find(&tag)) {
                let start = search_at.saturating_add(found);
                let before_ok = body
                    .get(..start)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_none_or(|character| {
                        !character.is_alphanumeric() && character != '_' && character != '/'
                    });
                let end = start.saturating_add(tag.len());
                let full_end = end.saturating_add(tag_candidate_len(body.get(end..).unwrap_or("")));
                let after_ok = body
                    .get(full_end..)
                    .and_then(|rest| rest.chars().next())
                    .is_none_or(|character| {
                        !character.is_alphanumeric() && character != '_' && character != '/'
                    });
                if before_ok && after_ok {
                    let include_hash =
                        start > 0 && body.as_bytes().get(start.saturating_sub(1)) == Some(&b'#');
                    let shown_start = if include_hash {
                        start.saturating_sub(1)
                    } else {
                        start
                    };
                    out.push(
                        base.saturating_add(line_at).saturating_add(shown_start)
                            ..base.saturating_add(line_at).saturating_add(full_end),
                    );
                }
                search_at = start.saturating_add(1);
            }
        }
        line_at = line_at.saturating_add(line.len());
    }
}

fn tag_candidate_len(text: &str) -> usize {
    text.char_indices()
        .take_while(|(_, character)| {
            character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
        })
        .map(|(at, character)| at.saturating_add(character.len_utf8()))
        .last()
        .unwrap_or(0)
}

fn parse_structure(content: &str) -> Structure {
    let split = crate::frontmatter::split_document(content);
    let body_first_line = split.body_first_line;
    let mut lines: Vec<(usize, &str, bool)> = Vec::new();
    let mut at: usize = 0;
    for (index, raw) in content.split_inclusive('\n').enumerate() {
        let body = raw.trim_end_matches(['\n', '\r']);
        let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
        lines.push((at, body, line_number >= body_first_line));
        at = at.saturating_add(raw.len());
    }

    let mut sections = Vec::new();
    let mut section_start = 0;
    for (offset, body, in_body) in &lines {
        if *in_body && is_heading(body) {
            if *offset > section_start {
                sections.push(section_start..*offset);
            }
            section_start = *offset;
        }
    }
    sections.push(section_start..content.len());

    let mut blocks = Vec::new();
    let mut tasks = Vec::new();
    let mut index = 0;
    let mut fence: Option<char> = None;
    while let Some(&(offset, body, in_body)) = lines.get(index) {
        if !in_body {
            index = index.saturating_add(1);
            continue;
        }
        let trimmed = body.trim();
        if fence.is_some() {
            if is_fence_closer(trimmed, fence) {
                fence = None;
            }
            index = index.saturating_add(1);
            continue;
        }
        if let Some(marker) = fence_open(body) {
            let start = offset;
            let mut end = offset.saturating_add(body.len());
            fence = Some(marker);
            index = index.saturating_add(1);
            while let Some(&(next_offset, next_body, next_in_body)) = lines.get(index) {
                end = next_offset.saturating_add(next_body.len());
                if next_in_body && is_fence_closer(next_body.trim(), fence) {
                    fence = None;
                    index = index.saturating_add(1);
                    break;
                }
                index = index.saturating_add(1);
            }
            blocks.push(start..end);
            continue;
        }
        if trimmed.is_empty() {
            index = index.saturating_add(1);
            continue;
        }
        if is_heading(body) {
            blocks.push(offset..offset.saturating_add(body.len()));
            index = index.saturating_add(1);
            continue;
        }
        let start = offset;
        let mut end = offset.saturating_add(body.len());
        if let Some(task) = task_line(body, offset) {
            tasks.push(task);
        }
        index = index.saturating_add(1);
        while let Some(&(next_offset, next_body, next_in_body)) = lines.get(index) {
            if !next_in_body
                || next_body.trim().is_empty()
                || fence_open(next_body).is_some()
                || is_heading(next_body)
            {
                break;
            }
            end = next_offset.saturating_add(next_body.len());
            if let Some(task) = task_line(next_body, next_offset) {
                tasks.push(task);
            }
            index = index.saturating_add(1);
        }
        blocks.push(start..end);
    }

    Structure {
        blocks,
        sections,
        tasks,
    }
}

fn is_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    let rest = trimmed.get(hashes..).unwrap_or("");
    rest.is_empty() || rest.starts_with([' ', '\t'])
}

fn fence_open(line: &str) -> Option<char> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = trimmed
        .chars()
        .take_while(|character| *character == marker)
        .count();
    (count >= 3).then_some(marker)
}

fn is_fence_closer(line: &str, fence: Option<char>) -> bool {
    let Some(marker) = fence else {
        return false;
    };
    let trimmed = line.trim();
    let count = trimmed
        .chars()
        .take_while(|character| *character == marker)
        .count();
    count >= 3 && trimmed.chars().all(|character| character == marker)
}

fn task_line(line: &str, offset: usize) -> Option<TaskLine> {
    let trimmed = line.trim_start();
    let lead = line.len().saturating_sub(trimmed.len());
    let rest = if let Some(after) = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('*'))
        .or_else(|| trimmed.strip_prefix('+'))
    {
        after.strip_prefix([' ', '\t'])?
    } else {
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let after = trimmed.get(digits..)?.strip_prefix('.')?;
        after.strip_prefix([' ', '\t'])?
    };
    let rest = rest.trim_start();
    let after_open = rest.strip_prefix('[')?;
    let mut chars = after_open.chars();
    let state = chars.next()?;
    let after_state = chars.as_str().strip_prefix(']')?;
    if !after_state.is_empty() && !after_state.starts_with([' ', '\t']) {
        return None;
    }
    Some(TaskLine {
        range: offset.saturating_add(lead)..offset.saturating_add(line.len()),
        done: state != ' ',
    })
}

/// Normalizes a tag by dropping a leading `#` and trailing `/` and folding
/// case.
fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .trim_end_matches('/')
        .to_lowercase()
}

/// Sorts and merges overlapping or adjacent byte ranges.
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Clamps `at` into `text` and rounds it down to a character boundary.
fn floor_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_sub(1);
    }
    at
}

/// Clamps `at` into `text` and rounds it up to a character boundary.
fn ceil_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_add(1);
    }
    at
}

/// Groups hit ranges by line and windows each hit line around its first hit.
///
/// Ranges are byte offsets into `text`. Each returned snippet has a few words
/// of lead-in and an ellipsis when the line was cut, and its ranges are
/// rewritten against the snippet. The line number is one-based. Every line
/// also carries the non-blank lines directly above and below it, for the
/// expandable ±1 line context in the Search pane.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn match_lines(text: &str, ranges: &[Range<usize>]) -> Vec<MatchLine> {
    let entries: Vec<(usize, usize, &str)> = {
        let mut entries = Vec::new();
        let mut at: usize = 0;
        for raw in text.split_inclusive('\n') {
            let body = raw.trim_end_matches(['\n', '\r']);
            entries.push((at, raw.len(), body));
            at = at.saturating_add(raw.len());
        }
        entries
    };

    let mut lines = Vec::new();
    let mut range_index = 0;
    for (index, &(line_start, raw_len, body)) in entries.iter().enumerate() {
        let line_end = line_start.saturating_add(raw_len);
        let mut hits: Vec<Range<usize>> = Vec::new();
        while let Some(range) = ranges.get(range_index) {
            if range.start >= line_end {
                break;
            }
            let start = floor_byte(body, range.start.saturating_sub(line_start));
            let end = ceil_byte(body, range.end.saturating_sub(line_start));
            if end > start {
                hits.push(start..end);
            }
            if range.end <= line_end {
                range_index = range_index.saturating_add(1);
            } else {
                break;
            }
        }

        if let Some(first_hit) = hits.first() {
            let first = first_hit.start;
            let mut window_start = floor_byte(body, first.saturating_sub(SNIPPET_LEAD));
            if window_start > 0
                && let Some(lead_in) = body.get(window_start..first)
                && let Some((at, whitespace)) = lead_in
                    .char_indices()
                    .find(|(_, character)| character.is_whitespace())
            {
                window_start = window_start
                    .saturating_add(at)
                    .saturating_add(whitespace.len_utf8());
            }
            let window_end = ceil_byte(body, window_start.saturating_add(SNIPPET_WIDTH));
            let window = body.get(window_start..window_end).unwrap_or("");
            let snippet = window.trim_start();
            let base = window_start.saturating_add(window.len().saturating_sub(snippet.len()));
            let (prefix, shift) = if window_start > 0 {
                (ELLIPSIS, ELLIPSIS.len())
            } else {
                ("", 0)
            };

            let mut line_snippet = String::with_capacity(prefix.len() + snippet.len());
            line_snippet.push_str(prefix);
            line_snippet.push_str(snippet);
            let before = context_line(index.checked_sub(1).and_then(|at| entries.get(at)));
            let after = context_line(entries.get(index.saturating_add(1)));
            let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            lines.push(MatchLine {
                line: line_number,
                offset: line_start,
                snippet: line_snippet,
                ranges: hits
                    .iter()
                    .filter(|hit| hit.start >= base && hit.end <= window_end)
                    .filter_map(|hit| {
                        let start = hit.start.checked_sub(base)?.checked_add(shift)?;
                        let end = hit.end.checked_sub(base)?.checked_add(shift)?;
                        Some(start..end)
                    })
                    .collect(),
                before,
                after,
            });
        }

        if range_index >= ranges.len() {
            break;
        }
    }
    lines
}

fn context_line(entry: Option<&(usize, usize, &str)>) -> Option<String> {
    let (_, _, body) = entry?;
    let trimmed = body.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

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
mod tests {
    use super::{
        FullTextQuery, MAX_SNIPPET_LINES, SearchDocument, SearchField, SearchIndex,
        SwitcherCandidate, SwitcherKind, explain_search, fuzzy_match, fuzzy_match_path,
        match_lines, parse_search, rank_switcher, search_query_error, simple_search,
        switcher_create_target,
    };
    use crate::index::CaseSensitivity;
    use crate::note::NoteId;

    fn score(query: &str, candidate: &str) -> f64 {
        fuzzy_match(query, candidate)
            .map(|matched| matched.score)
            .unwrap_or(f64::NEG_INFINITY)
    }

    fn note_id(path: &str) -> NoteId {
        NoteId::new(path).expect("test note id should be valid")
    }

    fn document(path: &str, title: &str, content: &str) -> SearchDocument {
        SearchDocument::new(note_id(path), title, path, content)
    }

    #[test]
    fn fuzzy_characters_must_appear_in_order() {
        assert!(fuzzy_match("abc", "a b c").is_some());
        assert!(fuzzy_match("abc", "cba").is_none());
        assert!(fuzzy_match("abcd", "abc").is_none());
        assert_eq!(fuzzy_match("", "anything").expect("empty query").score, 0.0);
    }

    #[test]
    fn fuzzy_word_starts_and_consecutive_runs_rank_higher() {
        assert!(score("fsn", "File System Notes") > score("fsn", "offsetting now"));
        assert!(score("dev", "Development") > score("dev", "my device"));
        assert!(score("note", "Note") > score("note", "Notebook"));
        assert!(score("mc", "MetadataCache") > score("mc", "machine"));
        assert!(score("plan", "Projects/Plan.md") > score("plan", "Explanation.md"));
    }

    #[test]
    fn fuzzy_ranges_cover_matched_characters() {
        let matched = fuzzy_match("dvl", "Development").expect("a match");
        let shown: Vec<&str> = matched
            .ranges
            .iter()
            .map(|range| &"Development"[range.clone()])
            .collect();
        assert_eq!(shown, vec!["D", "v", "l"]);
        let matched = fuzzy_match("dev", "Development").expect("a match");
        assert_eq!(matched.ranges, vec![0..3]);
    }

    #[test]
    fn a_path_match_reaches_the_extension_and_lights_the_label() {
        let rows = [
            ("Other/Folder/Note.md", "Other/Folder/Note"),
            ("Folder Note md.md", "Folder Note md"),
            ("Note.md", "Note"),
            ("Folder/Sub/Note.md", "Folder/Sub/Note"),
            ("Folder/Notebook.md", "Folder/Notebook"),
            ("Folder/Note.md", "Folder/Note"),
            ("Folder/Note.png", "Folder/Note.png"),
        ];
        let first = |query: &str| -> (&str, Vec<&str>) {
            let mut best: Option<(f64, &str, Vec<std::ops::Range<usize>>)> = None;
            for (path, label) in rows {
                if let Some(matched) = fuzzy_match_path(query, path, label) {
                    if best
                        .as_ref()
                        .is_none_or(|current| matched.score > current.0)
                    {
                        best = Some((matched.score, label, matched.ranges));
                    }
                }
            }
            let (_, label, ranges) = best.expect("a row");
            (
                label,
                ranges.into_iter().map(|range| &label[range]).collect(),
            )
        };
        assert_eq!(
            first("Folder/Note.md"),
            ("Folder/Note", vec!["Folder/Note"])
        );
        assert_eq!(
            first("folder/note.md"),
            ("Folder/Note", vec!["Folder/Note"])
        );
        assert_eq!(
            first("FOLDER/NOTE.MD"),
            ("Folder/Note", vec!["Folder/Note"])
        );
        assert_eq!(first("Note.md"), ("Note", vec!["Note"]));
        assert_eq!(first("Folder/Note"), ("Folder/Note", vec!["Folder/Note"]));
        assert_eq!(first("Folder/Note.png").0, "Folder/Note.png");
        assert_eq!(first("Folder/Notebook.md").0, "Folder/Notebook");

        let matched = fuzzy_match_path("Note.md", "Folder Note md.md", "Folder Note md")
            .expect("the extension is matched");
        let lit: Vec<&str> = matched
            .ranges
            .iter()
            .map(|range| &"Folder Note md"[range.clone()])
            .collect();
        assert_eq!(lit, ["Note"]);

        assert!(fuzzy_match_path("Folder/Note.pdf", "Folder/Note.md", "Folder/Note").is_none());
        assert!(fuzzy_match_path("al", "x.md", "Alias").is_some());
        assert!(fuzzy_match("Folder/Note.md", "Folder/Note").is_none());
    }

    #[test]
    fn simple_search_needs_every_token() {
        assert_eq!(
            simple_search("sys fi", "File System"),
            Some(vec![0..2, 5..8])
        );
        assert_eq!(simple_search("zzz", "File System"), None);
        assert_eq!(simple_search("ß", "Straße"), Some(vec![4..6]));
        assert_eq!(simple_search("", "x"), Some(Vec::new()));

        let city = "İstanbul";
        let hit = simple_search("stan", city).expect("a match");
        assert_eq!(&city[hit[0].clone()], "stan");
        let dot = simple_search("\u{307}", city).expect("a match");
        assert_eq!(&city[dot[0].clone()], "İ");
    }

    #[test]
    fn switcher_recent_files_come_first_and_excluded_files_are_left_out() {
        let candidates = vec![
            SwitcherCandidate::file("Archive/Old.md").mark_downranked(),
            SwitcherCandidate::file("Archive/Older.md").mark_downranked(),
            SwitcherCandidate::file("Old twin.md"),
            SwitcherCandidate::file("Other/Archive/Nested.md"),
            SwitcherCandidate::file("Keep.md"),
        ];
        let paths = |items: Vec<super::SwitcherItem>| -> Vec<String> {
            items.into_iter().map(|item| item.path).collect()
        };
        assert_eq!(
            paths(rank_switcher(&candidates, &[], "old", 10)),
            ["Old twin.md", "Archive/Old.md", "Archive/Older.md"]
        );
        let all = paths(rank_switcher(&candidates, &[], "o", 10));
        assert_eq!(
            &all[all.len().saturating_sub(2)..],
            ["Archive/Old.md", "Archive/Older.md"]
        );
        let recent = vec!["Archive/Old.md".to_owned(), "Keep.md".to_owned()];
        assert_eq!(
            paths(rank_switcher(&candidates, &recent, "", 10)),
            ["Keep.md"]
        );
    }

    #[test]
    fn switcher_prefers_labels_and_penalizes_aliases_and_unresolved_targets() {
        let candidates = vec![
            SwitcherCandidate::new("One.md", "Project Plan", SwitcherKind::File),
            SwitcherCandidate::alias("One.md", "Project Plan alias"),
            SwitcherCandidate::unresolved("Project Plan missing"),
        ];
        let items = rank_switcher(&candidates, &[], "project plan", 10);
        assert_eq!(items[0].kind, SwitcherKind::File);
        assert_eq!(items[1].kind, SwitcherKind::Alias);
        assert_eq!(items[2].kind, SwitcherKind::Unresolved);
    }

    #[test]
    fn shift_enter_target_is_trimmed_and_never_empty() {
        assert_eq!(
            switcher_create_target("  Gate D1 Scoria ").as_deref(),
            Some("Gate D1 Scoria")
        );
        assert_eq!(switcher_create_target(""), None);
        assert_eq!(switcher_create_target("   "), None);
    }

    #[test]
    fn full_text_search_ranks_title_matches_above_content() {
        let mut index = SearchIndex::new();
        index.upsert(document("alpha.md", "Alpha", "Body mentions beta once."));
        index.upsert(document("beta.md", "Beta", "Nothing about the query here."));

        let results = index.search(&FullTextQuery::new("beta"));
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].title, "Beta");
        assert_eq!(results[0].matched_field, SearchField::Title);
        assert_eq!(results[1].matched_field, SearchField::Content);
        assert_eq!(results[1].lines[0].line, 1);
        assert_eq!(results[1].lines[0].snippet, "Body mentions beta once.");
    }

    #[test]
    fn full_text_search_requires_every_term_and_honors_exclusions() {
        let mut index = SearchIndex::new();
        index.upsert(document("one.md", "One", "alpha beta"));
        index.upsert(document("two.md", "Two", "alpha gamma"));
        index.upsert(document("three.md", "Three", "beta gamma"));

        let hits = index.search(&FullTextQuery::new("alpha beta"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("one.md"));

        let hits = index.search(&FullTextQuery::new("alpha -gamma"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("one.md"));
    }

    #[test]
    fn full_text_search_supports_phrases_and_scopes() {
        let mut index = SearchIndex::new();
        index.upsert(document(
            "projects/plan.md",
            "Release Plan",
            "The exact phrase appears here.",
        ));
        index.upsert(document(
            "daily/note.md",
            "Daily Note",
            "A phrase exact elsewhere.",
        ));

        let hits = index.search(&FullTextQuery::new("\"exact phrase\""));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("projects/plan.md"));

        let hits = index.search(&FullTextQuery::new("path:daily"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("daily/note.md"));

        let hits = index.search(&FullTextQuery::new("file:release"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("projects/plan.md"));
    }

    #[test]
    fn full_text_search_filters_by_tag_and_normalizes_it() {
        let mut index = SearchIndex::new();
        index.upsert(
            document("tagged.md", "Tagged", "Body").with_tags(["Projects/Alpha".to_owned()]),
        );
        index.upsert(document("plain.md", "Plain", "Body"));

        let hits = index.search(&FullTextQuery::new("").with_tag("#projects"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("tagged.md"));
        assert_eq!(hits[0].matched_field, SearchField::Tag);

        let hits = index.search(&FullTextQuery::new("tag:projects/alpha"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("tagged.md"));

        let hits = index.search(&FullTextQuery::new("-tag:projects/alpha"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("plain.md"));
    }

    #[test]
    fn full_text_search_respects_case_sensitivity() {
        let mut index = SearchIndex::new();
        index.upsert(document("case.md", "Case", "Needle and needle"));

        let insensitive = index.search(&FullTextQuery::new("NEEDLE"));
        assert_eq!(insensitive.len(), 1);

        let sensitive = index.search(
            &FullTextQuery::new("NEEDLE").with_case_sensitivity(CaseSensitivity::Sensitive),
        );
        assert_eq!(sensitive.len(), 0);

        let sensitive = index.search(
            &FullTextQuery::new("Needle").with_case_sensitivity(CaseSensitivity::Sensitive),
        );
        assert_eq!(sensitive.len(), 1);
    }

    #[test]
    fn full_text_search_keeps_snippet_lines_bounded() {
        let mut index = SearchIndex::new();
        let content = (0..10)
            .map(|index| format!("line {index} needle"))
            .collect::<Vec<_>>()
            .join("\n");
        index.upsert(document("many.md", "Many", &content));

        let hits = index.search(&FullTextQuery::new("needle"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].lines.len(), MAX_SNIPPET_LINES);
        assert_eq!(hits[0].content_ranges.len(), 10);
    }

    #[test]
    fn index_upsert_replaces_and_remove_returns_the_document() {
        let mut index = SearchIndex::new();
        let first = document("note.md", "First", "old");
        index.upsert(first.clone());
        assert_eq!(index.len(), 1);
        assert_eq!(index.get(&first.id), Some(&first));

        let replacement = document("note.md", "Second", "new");
        let previous = index
            .upsert(replacement.clone())
            .expect("previous document");
        assert_eq!(previous.title, "First");
        assert_eq!(index.get(&first.id).expect("document").title, "Second");

        assert_eq!(index.remove(&first.id), Some(replacement));
        assert!(index.is_empty());
    }

    #[test]
    fn snippets_window_around_hits_on_character_boundaries() {
        let text = "alpha beta\ngamma delta epsilon\nzeta";
        let delta = text.find("delta").expect("needle in text");
        let zeta = text.find("zeta").expect("needle in text");
        let lines = match_lines(
            text,
            &[delta..delta + 5, delta + 6..delta + 7, zeta..zeta + 4],
        );
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].line, 2);
        assert_eq!(lines[0].offset, 11);
        assert_eq!(lines[0].snippet, "gamma delta epsilon");
        assert_eq!(lines[0].ranges, vec![6..11, 12..13]);
        assert_eq!(lines[1].line, 3);
        assert_eq!(lines[1].snippet, "zeta");

        let long = format!("{} needle {}", "x".repeat(100), "y".repeat(300));
        let needle = long.find("needle").expect("needle in text");
        let lines = match_lines(&long, &[needle..needle + 6]);
        assert!(lines[0].snippet.starts_with('\u{2026}'));
        assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
        assert!(lines[0].snippet.len() < 200);
    }

    #[test]
    fn snippets_never_split_multibyte_spaces_or_characters() {
        for space in ['\u{a0}', '\u{2009}', '\u{3000}'] {
            let text = format!("{}{space}needle tail", "a".repeat(45));
            let needle = text.find("needle").expect("needle in text");
            let lines = match_lines(&text, &[needle..needle + 6]);
            assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
        }

        let text = format!("{}needle{}", "\u{65e5}".repeat(100), "\u{672c}".repeat(300));
        let needle = text.find("needle").expect("needle in text");
        let lines = match_lines(&text, &[needle..needle + 6]);
        assert_eq!(&lines[0].snippet[lines[0].ranges[0].clone()], "needle");
    }

    fn frontmatter_document(path: &str, title: &str, content: &str) -> SearchDocument {
        let yaml = content
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map(|(yaml, _)| yaml)
            .unwrap_or("");
        let frontmatter = crate::frontmatter::parse_yaml(yaml).unwrap_or_default();
        document(path, title, content).with_frontmatter(frontmatter)
    }

    #[test]
    fn boolean_or_parentheses_and_precedence() {
        let mut index = SearchIndex::new();
        index.upsert(document("a.md", "Alpha", "apple apple"));
        index.upsert(document("b.md", "Beta", "banana"));
        index.upsert(document("c.md", "Gamma", "cherry"));

        let ids = |query: &str| -> Vec<String> {
            index
                .search(&FullTextQuery::new(query))
                .into_iter()
                .map(|hit| hit.id.as_str().to_owned())
                .collect()
        };
        assert_eq!(ids("apple OR cherry").len(), 2);
        assert_eq!(ids("apple OR banana cherry").len(), 1);
        assert_eq!(ids("(apple OR banana) cherry").len(), 0);
        assert_eq!(ids("apple banana OR cherry").len(), 1);
        assert!(
            parse_search("a b OR c")
                .explain()
                .starts_with("Match any of\n  Match all of\n")
        );
        assert!(parse_search("   ").is_empty());
        assert!(!parse_search("foo OR").is_empty());
    }

    #[test]
    fn regex_flags_and_case_operators() {
        let mut index = SearchIndex::new();
        index.upsert(document("a.md", "Alpha", "2026-12-21\nMiXeD Case"));
        index.upsert(document("b.md", "Beta", "plain"));

        let hits = index.search(&FullTextQuery::new(r"/\d{4}-\d{2}-\d{2}/"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note_id("a.md"));
        assert_eq!(
            hits[0].lines[0].ranges.len(),
            1,
            "the regex match is highlighted"
        );
        assert_eq!(
            index.search(&FullTextQuery::new(r"/\d{4}-\d{2}/i")).len(),
            1
        );
        assert_eq!(
            index.search(&FullTextQuery::new("match-case:mixed")).len(),
            0
        );
        assert_eq!(
            index.search(&FullTextQuery::new("match-case:MiXeD")).len(),
            1
        );
        assert_eq!(
            index.search(&FullTextQuery::new("ignore-case:MIXED")).len(),
            1
        );
        assert!(search_query_error("/(/").is_some());
        assert!(search_query_error("plain").is_none());
    }

    #[test]
    fn scoped_operators_match_lines_blocks_sections_and_tasks() {
        let content =
            "# One\nquick fox\n- [ ] buy milk\n- [x] call Bob\n\n## Two\nquick again\nfox apart\n";
        let mut index = SearchIndex::new();
        index.upsert(document("note.md", "Note", content));
        let matches = |query: &str| index.search(&FullTextQuery::new(query)).len();

        assert_eq!(matches("line:(quick fox)"), 1);
        assert_eq!(matches("line:(quick apart)"), 0);
        assert_eq!(matches("block:(quick apart)"), 1);
        assert_eq!(matches("section:(milk quick)"), 1);
        assert_eq!(matches("section:(milk again)"), 0);
        assert_eq!(matches("task:milk"), 1);
        assert_eq!(matches("task-done:milk"), 0);
        assert_eq!(matches("task-done:bob"), 1);
        assert_eq!(matches("task-todo:bob"), 0);
        assert_eq!(matches("-line:(quick fox)"), 0);
    }

    #[test]
    fn property_queries_compare_booleans_empties_and_numbers() {
        let content = "---\nstatus: Done\nrating: 7\nwhen: 2026-10-16\nlist: [a, b]\nempty:\ndone: true\n---\n# Heading\nbody\n";
        let mut index = SearchIndex::new();
        index.upsert(frontmatter_document("note.md", "Note", content));
        index.upsert(document("plain.md", "Plain", "no frontmatter"));
        let hits = |query: &str| index.search(&FullTextQuery::new(query));

        assert_eq!(hits("[status]").len(), 1);
        assert_eq!(hits("[\"Status\"]").len(), 1);
        assert_eq!(hits("[missing]").len(), 0);
        assert_eq!(hits("[status:done]").len(), 1);
        assert_eq!(hits("[status:don]").len(), 1);
        assert_eq!(hits("[list:b]").len(), 1);
        assert_eq!(hits("[empty:null]").len(), 1);
        assert_eq!(hits("[status:null]").len(), 0);
        assert_eq!(hits("[rating:>5]").len(), 1);
        assert_eq!(hits("[rating:<5]").len(), 0);
        assert_eq!(hits("[when:>2026-01-01]").len(), 1);
        assert_eq!(hits("[done:true]").len(), 1);
        assert_eq!(hits("[done:false]").len(), 0);
        assert_eq!(hits("[rating:true]").len(), 0);
        let hit = hits("[status]").into_iter().next().expect("property hit");
        assert_eq!(hit.matched_field, SearchField::Property);
        assert!(hit.lines[0].snippet.contains("status"));
    }

    #[test]
    fn tag_search_includes_child_tags_and_explains() {
        let mut index = SearchIndex::new();
        index.upsert(
            document("tagged.md", "Tagged", "See #project/scoria here")
                .with_tags(["project/scoria".to_owned()]),
        );
        let hits = index.search(&FullTextQuery::new("tag:#project"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].matched_field, SearchField::Tag);
        assert_eq!(hits[0].lines[0].snippet, "See #project/scoria here");

        let tree = explain_search(r#"-file:draft (tag:#work OR "exact one") match-case:Case"#);
        assert!(tree.contains("Excluding"));
        assert!(tree.contains("Match any of"));
        assert!(tree.contains("Match tag"));
        assert!(tree.contains("Matches text: \"Case\""));
    }

    #[test]
    fn canvas_text_cards_are_searched_card_by_card() {
        let mut index = SearchIndex::new();
        index.upsert(
            SearchDocument::new(note_id("Board.canvas"), "Board.canvas", "Board.canvas", "")
                .with_cards([
                    "needle first\nsecond line".to_owned(),
                    "needle two".to_owned(),
                    "## Heading needle\n#cardtag".to_owned(),
                ]),
        );
        index.upsert(
            SearchDocument::new(
                note_id("Needle board.canvas"),
                "Needle board.canvas",
                "Needle board.canvas",
                "",
            )
            .with_cards(["nothing here".to_owned()]),
        );
        index.upsert(
            SearchDocument::new(note_id("Empty.canvas"), "Empty.canvas", "Empty.canvas", "")
                .with_canvas(),
        );

        let ids = |query: &str| -> Vec<String> {
            index
                .search(&FullTextQuery::new(query))
                .into_iter()
                .map(|hit| hit.id.as_str().to_owned())
                .collect()
        };
        let hits = index.search(&FullTextQuery::new("needle"));
        assert_eq!(hits.len(), 2);
        assert!(
            hits.iter()
                .any(|hit| hit.id.as_str() == "Needle board.canvas")
        );
        let board = hits
            .iter()
            .find(|hit| hit.id.as_str() == "Board.canvas")
            .expect("board result");
        assert_eq!(board.lines.len(), MAX_SNIPPET_LINES);
        assert!(ids("section:(heading needle)").contains(&"Board.canvas".to_owned()));
        assert!(ids("tag:#cardtag").contains(&"Board.canvas".to_owned()));
        assert_eq!(ids("needle two"), vec!["Board.canvas".to_owned()]);
        assert_eq!(
            ids("nothing -needle"),
            vec!["Needle board.canvas".to_owned()]
        );
        assert!(ids("file:board two").contains(&"Board.canvas".to_owned()));
        assert!(ids("-needle").contains(&"Empty.canvas".to_owned()));
    }

    #[test]
    fn full_text_search_folder_scope_includes_subfolders_and_excludes_others() {
        let mut index = SearchIndex::new();
        index.upsert(document("projects/a.md", "A", "needle"));
        index.upsert(document("projects/sub/b.md", "B", "needle"));
        index.upsert(document("projects-other/c.md", "C", "needle"));
        index.upsert(document("other/d.md", "D", "needle"));

        let ids = |query: FullTextQuery| -> Vec<String> {
            index
                .search(&query)
                .into_iter()
                .map(|hit| hit.path)
                .collect()
        };
        let mut scoped = ids(FullTextQuery::new("needle").with_folder("projects"));
        scoped.sort();
        assert_eq!(scoped, vec!["projects/a.md", "projects/sub/b.md"]);
        let mut scoped_case = ids(FullTextQuery::new("needle").with_folder("Projects/"));
        scoped_case.sort();
        assert_eq!(scoped_case, vec!["projects/a.md", "projects/sub/b.md"]);
        let unscoped = ids(FullTextQuery::new("needle"));
        assert_eq!(unscoped.len(), 4);
    }

    #[test]
    fn match_lines_carry_one_line_of_context_each_side() {
        let text = "before line\nmatching line\nafter line\n\ntail";
        let match_at = text.find("matching").expect("needle");
        let lines = match_lines(text, &[match_at..match_at + 8]);
        assert_eq!(lines[0].before.as_deref(), Some("before line"));
        assert_eq!(lines[0].after.as_deref(), Some("after line"));

        let tail_at = text.find("tail").expect("tail");
        let lines = match_lines(text, &[tail_at..tail_at + 4]);
        assert_eq!(lines[0].before, None);
        assert_eq!(lines[0].after, None);
    }
}

#[cfg(test)]
mod replace_tests {
    use super::{find_literal, replace_literal};
    use crate::index::CaseSensitivity;

    #[test]
    fn replaces_literally_and_counts_each_hit() {
        let (text, count) = replace_literal(
            "cat sat on the CAT mat",
            "cat",
            "dog",
            CaseSensitivity::Insensitive,
        );
        assert_eq!(count, 2);
        assert_eq!(text, "dog sat on the dog mat");

        let (text, count) = replace_literal("cat CAT", "cat", "dog", CaseSensitivity::Sensitive);
        assert_eq!(count, 1);
        assert_eq!(text, "dog CAT");
    }

    #[test]
    fn empty_needle_changes_nothing() {
        assert_eq!(
            find_literal("abc", "", CaseSensitivity::Sensitive),
            Vec::<std::ops::Range<usize>>::new()
        );
        let (text, count) = replace_literal("abc", "", "x", CaseSensitivity::Insensitive);
        assert_eq!(text, "abc");
        assert_eq!(count, 0);
    }

    #[test]
    fn unicode_folding_keeps_whole_character_ranges() {
        let ranges = find_literal("Grüße GEMÜSE", "grüße", CaseSensitivity::Insensitive);
        assert_eq!(ranges, vec![0.."Grüße".len()]);
    }

    #[test]
    fn deeply_nested_queries_parse_without_overflowing_the_stack() {
        for unit in ["(", "-", "file:", "-(", "[a:"] {
            let parsed = super::parse_search(&unit.repeat(100_000));
            let _ = parsed.is_empty();
        }
        assert!(!super::parse_search("((((needle))))").is_empty());
    }
}
