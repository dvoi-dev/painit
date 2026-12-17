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
}

/// Field that produced the strongest part of a full-text match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    /// Note title.
    Title,
    /// Frontmatter alias.
    Alias,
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
            Self::Title => 5,
            Self::Alias => 4,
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
    /// Query text. Supports quoted phrases, `-term` exclusions, and the
    /// `tag:`, `path:`, `file:`, `title:`, and `content:` scopes.
    pub text: String,
    /// Tags that must all be present on a matching note.
    pub tags: Vec<String>,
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
            case_sensitivity: query.case_sensitivity,
            limit: query.limit,
        }
    }
}

/// One document stored in a [`SearchIndex`].
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Full note content.
    pub content: String,
}

impl SearchDocument {
    /// Creates a document with no aliases and no tags.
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
        }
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
}

/// A ranked full-text result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// Matching note identifier.
    pub id: NoteId,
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

/// In-memory full-text index for one vault.
///
/// The index owns a prepared copy of every [`SearchDocument`], including
/// case-folded text with byte-offset mapping, so repeated queries do not
/// re-fold note bodies.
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
        let parsed = ParsedQuery::parse(&query.text);
        let filters: Vec<String> = query
            .tags
            .iter()
            .map(|tag| normalize_tag(tag))
            .filter(|tag| !tag.is_empty())
            .collect();

        let mut results = Vec::new();
        for prepared in self.documents.values() {
            if let Some(result) = prepared.evaluate(&parsed, &filters, query.case_sensitivity) {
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

    fn equals(&self, literal: &Literal, case_sensitivity: CaseSensitivity) -> bool {
        match case_sensitivity {
            CaseSensitivity::Sensitive => self.original == literal.text,
            CaseSensitivity::Insensitive => self.folded == literal.folded,
        }
    }

    fn starts_with(&self, literal: &Literal, case_sensitivity: CaseSensitivity) -> bool {
        match case_sensitivity {
            CaseSensitivity::Sensitive => self.original.starts_with(&literal.text),
            CaseSensitivity::Insensitive => self.folded.starts_with(&literal.folded),
        }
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

/// Field scope of one parsed term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermScope {
    Any,
    Title,
    Path,
    Content,
}

/// One parsed positive or negative term.
#[derive(Debug, Clone)]
struct Term {
    literal: Literal,
    scope: TermScope,
    negated: bool,
}

/// Query text parsed into terms and tag filters.
#[derive(Debug, Default)]
struct ParsedQuery {
    terms: Vec<Term>,
    tags: Vec<String>,
    excluded_tags: Vec<String>,
}

impl ParsedQuery {
    fn parse(input: &str) -> Self {
        let mut parsed = Self::default();
        let mut remaining = input;

        loop {
            remaining = remaining.trim_start();
            if remaining.is_empty() {
                break;
            }

            let (negated, body) = if let Some(stripped) = remaining.strip_prefix('-') {
                if stripped.is_empty() || stripped.starts_with(char::is_whitespace) {
                    // A dangling `-` is ignored, matching Obsidian's tolerance
                    // for half-typed input.
                    remaining = stripped;
                    continue;
                }
                (true, stripped)
            } else {
                (false, remaining)
            };

            let (raw, quoted, rest) = body.strip_prefix('"').map_or_else(
                || {
                    let end = body.find(char::is_whitespace).unwrap_or(body.len());
                    let raw = body.get(..end).unwrap_or(body);
                    let rest = body.get(end..).unwrap_or("");
                    (raw, false, rest)
                },
                |after_quote| {
                    let end = after_quote.find('"');
                    let raw = end.map_or(after_quote, |end| {
                        after_quote.get(..end).unwrap_or(after_quote)
                    });
                    // An unclosed quote reads as the rest of the query.
                    let rest = end.map_or("", |end| {
                        after_quote.get(end.saturating_add(1)..).unwrap_or("")
                    });
                    (raw, true, rest)
                },
            );
            remaining = rest;

            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }

            if !quoted && let Some((prefix, _)) = raw.split_once(':') {
                let value = raw.get(prefix.len().saturating_add(1)..).unwrap_or("");
                match prefix.to_lowercase().as_str() {
                    "tag" => {
                        let tag = normalize_tag(value);
                        if tag.is_empty() {
                            continue;
                        }
                        if negated {
                            parsed.excluded_tags.push(tag);
                        } else {
                            parsed.tags.push(tag);
                        }
                        continue;
                    }
                    "path" => {
                        if !value.trim().is_empty() {
                            parsed.terms.push(Term {
                                literal: Literal::new(value),
                                scope: TermScope::Path,
                                negated,
                            });
                        }
                        continue;
                    }
                    "file" | "title" => {
                        if !value.trim().is_empty() {
                            parsed.terms.push(Term {
                                literal: Literal::new(value),
                                scope: TermScope::Title,
                                negated,
                            });
                        }
                        continue;
                    }
                    "content" => {
                        if !value.trim().is_empty() {
                            parsed.terms.push(Term {
                                literal: Literal::new(value),
                                scope: TermScope::Content,
                                negated,
                            });
                        }
                        continue;
                    }
                    // An unknown prefix stays part of the word.
                    _ => {}
                }
            }

            parsed.terms.push(Term {
                literal: Literal::new(raw),
                scope: TermScope::Any,
                negated,
            });
        }

        parsed
    }
}

/// Matches found for one term, split by field.
#[derive(Debug, Default)]
struct FieldMatches {
    title: Vec<Range<usize>>,
    alias: Vec<Range<usize>>,
    path: Vec<Range<usize>>,
    content: Vec<Range<usize>>,
}

impl FieldMatches {
    const fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.alias.is_empty()
            && self.path.is_empty()
            && self.content.is_empty()
    }
}

/// Accumulated score and highlight ranges while evaluating one document.
#[derive(Debug, Default)]
struct HitAccumulator {
    score: u32,
    best_field: Option<SearchField>,
    name_ranges: Vec<Range<usize>>,
    content_ranges: Vec<Range<usize>>,
}

impl HitAccumulator {
    fn improve_field(&mut self, field: SearchField) {
        let stronger = self
            .best_field
            .is_none_or(|current| field.priority() > current.priority());
        if stronger {
            self.best_field = Some(field);
        }
    }

    fn absorb(
        &mut self,
        matches: &FieldMatches,
        literal: &Literal,
        case: CaseSensitivity,
        title: &FoldedText,
    ) {
        if !matches.title.is_empty() {
            let mut add = 260 + occurrence_bonus(matches.title.len());
            if title.equals(literal, case) {
                add += 80;
            } else if title.starts_with(literal, case) {
                add += 40;
            }
            self.score = self.score.saturating_add(add);
            self.improve_field(SearchField::Title);
            self.name_ranges.extend(matches.title.iter().cloned());
        }
        if !matches.alias.is_empty() {
            self.score = self
                .score
                .saturating_add(220 + occurrence_bonus(matches.alias.len()));
            self.improve_field(SearchField::Alias);
        }
        if !matches.path.is_empty() {
            self.score = self
                .score
                .saturating_add(180 + occurrence_bonus(matches.path.len()));
            self.improve_field(SearchField::Path);
        }
        if !matches.content.is_empty() {
            self.score = self
                .score
                .saturating_add(100 + occurrence_bonus(matches.content.len()));
            self.improve_field(SearchField::Content);
            self.content_ranges.extend(matches.content.iter().cloned());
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

/// A document with pre-folded fields ready for matching.
#[derive(Debug)]
struct PreparedDocument {
    document: SearchDocument,
    title: FoldedText,
    path: FoldedText,
    content: FoldedText,
    aliases: Vec<FoldedText>,
    tags_lower: Vec<String>,
}

impl PreparedDocument {
    fn new(document: SearchDocument) -> Self {
        let title = FoldedText::new(document.title.clone());
        let path = FoldedText::new(document.path.clone());
        let content = FoldedText::new(document.content.clone());
        let aliases = document
            .aliases
            .iter()
            .map(|alias| FoldedText::new(alias.clone()))
            .collect();
        let tags_lower = document.tags.iter().map(|tag| normalize_tag(tag)).collect();
        Self {
            document,
            title,
            path,
            content,
            aliases,
            tags_lower,
        }
    }

    fn has_tag(&self, tag: &str) -> bool {
        self.tags_lower
            .iter()
            .any(|present| present == tag || present.starts_with(&format!("{tag}/")))
    }

    fn match_term(&self, term: &Term, case: CaseSensitivity) -> FieldMatches {
        let mut matches = FieldMatches::default();
        match term.scope {
            TermScope::Any => {
                matches.title = self.title.find_all(&term.literal, case);
                for alias in &self.aliases {
                    matches.alias.extend(alias.find_all(&term.literal, case));
                }
                matches.path = self.path.find_all(&term.literal, case);
                matches.content = self.content.find_all(&term.literal, case);
            }
            TermScope::Title => {
                matches.title = self.title.find_all(&term.literal, case);
            }
            TermScope::Path => {
                matches.path = self.path.find_all(&term.literal, case);
            }
            TermScope::Content => {
                matches.content = self.content.find_all(&term.literal, case);
            }
        }
        matches
    }

    fn evaluate(
        &self,
        parsed: &ParsedQuery,
        filters: &[String],
        case: CaseSensitivity,
    ) -> Option<SearchResult> {
        for tag in filters.iter().chain(parsed.tags.iter()) {
            if !self.has_tag(tag) {
                return None;
            }
        }
        for tag in &parsed.excluded_tags {
            if self.has_tag(tag) {
                return None;
            }
        }

        let mut hits = HitAccumulator::default();
        let mut positive_terms = 0;
        for term in &parsed.terms {
            let matches = self.match_term(term, case);
            if term.negated {
                if !matches.is_empty() {
                    return None;
                }
                continue;
            }
            positive_terms += 1;
            if matches.is_empty() {
                return None;
            }
            hits.absorb(&matches, &term.literal, case, &self.title);
        }

        let filter_count = filters.len() + parsed.tags.len();
        if positive_terms == 0 {
            if filter_count == 0 {
                hits.best_field = Some(SearchField::All);
            } else {
                hits.score = hits.score.saturating_add(
                    u32::try_from(filter_count).map_or(u32::MAX, |count| count.saturating_mul(300)),
                );
                hits.improve_field(SearchField::Tag);
            }
        }

        let content_ranges = merge_ranges(hits.content_ranges);
        let name_ranges = merge_ranges(hits.name_ranges);
        let mut lines = match_lines(&self.content.original, &content_ranges);
        lines.truncate(MAX_SNIPPET_LINES);

        Some(SearchResult {
            id: self.document.id.clone(),
            title: self.document.title.clone(),
            score: hits.score,
            matched_field: hits.best_field.unwrap_or(SearchField::All),
            name_ranges,
            content_ranges,
            lines,
        })
    }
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
/// rewritten against the snippet. The line number is one-based.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn match_lines(text: &str, ranges: &[Range<usize>]) -> Vec<MatchLine> {
    let mut lines = Vec::new();
    let mut line_start: usize = 0;
    let mut line_number = 1_u32;
    let mut range_index = 0;
    for line in text.split_inclusive('\n') {
        let line_end = line_start.saturating_add(line.len());
        let body = line.trim_end_matches(['\n', '\r']);

        let mut hits: Vec<Range<usize>> = Vec::new();
        while let Some(range) = ranges.get(range_index) {
            if range.start >= line_end {
                break;
            }
            // A stale range over changed text can fall off a boundary; widen
            // it to the characters it covers rather than splitting one.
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
                // Resume after the whitespace nearest the left edge. That
                // whitespace may be wider than one byte (NBSP, thin space,
                // ideographic space), so its own width moves the offset.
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
            });
        }

        line_start = line_end;
        line_number = line_number.saturating_add(1);
        if range_index >= ranges.len() {
            break;
        }
    }
    lines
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
        SwitcherCandidate, SwitcherKind, fuzzy_match, fuzzy_match_path, match_lines, rank_switcher,
        simple_search, switcher_create_target,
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
}
