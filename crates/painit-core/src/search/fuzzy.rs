//! Fuzzy subsequence matching and literal search.
//!
//! Adapted from Scoria (MIT, (c) 2026 ragtux).

use std::ops::Range;

use crate::index::CaseSensitivity;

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
pub(super) fn len_as_f64(value: usize) -> f64 {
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
