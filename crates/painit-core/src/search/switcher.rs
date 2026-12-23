//! Quick-switcher ranking.

use std::ops::Range;

use super::fuzzy::{fuzzy_match, len_as_f64};

/// Maximum number of rows a quick switcher shows by default.
pub const MAX_SWITCH_RESULTS: usize = 50;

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
