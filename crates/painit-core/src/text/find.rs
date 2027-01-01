//! Find and replace in one note: literal or regular expression, case toggle,
//! capture group replacement, and every match as a cursor.
//!
//! The scanner is pure so the find bar, replace commands, and the editor
//! share one definition of a match. A regular expression is compiled with
//! [`fancy_regex`], the engine the vault search already uses, so lookarounds
//! and backreferences behave the same everywhere. An invalid pattern is an
//! error the caller can show instead of silently matching nothing.

use std::ops::Range;

use fancy_regex::{Captures, RegexBuilder};

use crate::index::CaseSensitivity;

/// The most matches one search returns. A note longer than this is capped
/// rather than allowed to freeze the editor.
pub const MAX_FIND_MATCHES: usize = 10_000;

/// How the query in the find bar is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindOptions {
    /// Treat the query as a regular expression instead of literal text.
    pub regex: bool,
    /// Require an exact case match; off folds case.
    pub case_sensitive: bool,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            regex: false,
            case_sensitive: true,
        }
    }
}

impl FindOptions {
    /// A literal, case-sensitive search, the default of the find bar.
    #[must_use]
    pub const fn literal() -> Self {
        Self {
            regex: false,
            case_sensitive: true,
        }
    }

    /// The case sensitivity as the rest of the core spells it.
    #[must_use]
    pub const fn case_sensitivity(self) -> CaseSensitivity {
        if self.case_sensitive {
            CaseSensitivity::Sensitive
        } else {
            CaseSensitivity::Insensitive
        }
    }
}

/// Why a query could not be run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FindError {
    /// The regular expression did not compile.
    #[error("Invalid regular expression: {0}")]
    InvalidRegex(String),
}

fn compile(query: &str, options: FindOptions) -> Result<fancy_regex::Regex, FindError> {
    RegexBuilder::new(query)
        .case_insensitive(!options.case_sensitive)
        .build()
        .map_err(|error: fancy_regex::Error| FindError::InvalidRegex(error.to_string()))
}

/// Every non-overlapping match of `query` in `text`, in buffer order.
///
/// An empty query matches nothing. Zero-length regular expression matches are
/// skipped so a cursor always covers at least one byte.
///
/// # Errors
///
/// Returns [`FindError::InvalidRegex`] when a regular expression query does
/// not compile.
pub fn find_matches(
    text: &str,
    query: &str,
    options: FindOptions,
) -> Result<Vec<Range<usize>>, FindError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if !options.regex {
        if options.case_sensitive {
            return Ok(text
                .match_indices(query)
                .take(MAX_FIND_MATCHES)
                .map(|(start, matched)| start..start.saturating_add(matched.len()))
                .collect());
        }
        return Ok(
            crate::search::find_literal(text, query, CaseSensitivity::Insensitive)
                .into_iter()
                .take(MAX_FIND_MATCHES)
                .collect(),
        );
    }
    let regex = compile(query, options)?;
    let mut matches = Vec::new();
    for found in regex.find_iter(text) {
        let span = found
            .map_err(|error: fancy_regex::Error| FindError::InvalidRegex(error.to_string()))?;
        if span.end() > span.start() {
            matches.push(span.start()..span.end());
            if matches.len() >= MAX_FIND_MATCHES {
                break;
            }
        }
    }
    Ok(matches)
}

/// Expands a replacement template against the groups of one match.
///
/// `$1` through `$9` (and `$0`, the whole match) stand for capture groups;
/// `$$` stands for a literal `$`; any other `$` stays as written. A group that
/// did not participate in the match expands to nothing.
#[must_use]
pub fn expand_replacement(template: &str, groups: &[Option<&str>]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '$' {
            out.push(character);
            continue;
        }
        match chars.peek().copied() {
            Some('$') => {
                chars.next();
                out.push('$');
            }
            Some(digit) if digit.is_ascii_digit() => {
                chars.next();
                let index = digit
                    .to_digit(10)
                    .map_or(0, |value| usize::try_from(value).unwrap_or(0));
                if let Some(Some(value)) = groups.get(index) {
                    out.push_str(value);
                }
            }
            _ => out.push('$'),
        }
    }
    out
}

fn groups_of<'t>(captures: &Captures<'t, str>) -> Vec<Option<&'t str>> {
    captures
        .iter()
        .map(|group| group.map(|matched| matched.as_str()))
        .collect()
}

/// Every replacement `replace_matches` makes: the byte range it replaces and
/// the text inserted there.
///
/// The ranges are in the original text, sorted, and non-overlapping, so a
/// caller can apply them as one batch edit. Powering the editor's undoable
/// replace-all through this keeps the capture expansion in one place.
///
/// # Errors
///
/// Returns [`FindError::InvalidRegex`] when a regular expression query does
/// not compile.
pub fn replace_edits(
    text: &str,
    query: &str,
    replacement: &str,
    options: FindOptions,
) -> Result<Vec<(Range<usize>, String)>, FindError> {
    replace_edits_with_limit(text, query, replacement, options, Some(MAX_FIND_MATCHES))
}

fn replace_edits_with_limit(
    text: &str,
    query: &str,
    replacement: &str,
    options: FindOptions,
    limit: Option<usize>,
) -> Result<Vec<(Range<usize>, String)>, FindError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    if !options.regex {
        let cap = limit.unwrap_or(usize::MAX);
        let ranges: Vec<Range<usize>> = if options.case_sensitive {
            text.match_indices(query)
                .take(cap)
                .map(|(start, matched)| start..start.saturating_add(matched.len()))
                .collect()
        } else {
            crate::search::find_literal(text, query, CaseSensitivity::Insensitive)
                .into_iter()
                .take(cap)
                .collect()
        };
        return Ok(ranges
            .into_iter()
            .map(|range| (range, replacement.to_owned()))
            .collect());
    }
    let regex = compile(query, options)?;
    let mut edits = Vec::new();
    for captures in regex.captures_iter(text) {
        let captures = captures
            .map_err(|error: fancy_regex::Error| FindError::InvalidRegex(error.to_string()))?;
        let Some(whole) = captures.get(0) else {
            continue;
        };
        if whole.end() <= whole.start() {
            continue;
        }
        let groups = groups_of(&captures);
        edits.push((
            whole.start()..whole.end(),
            expand_replacement(replacement, &groups),
        ));
        if limit.is_some_and(|limit| edits.len() >= limit) {
            break;
        }
    }
    Ok(edits)
}

/// Replaces every match of `query` with `replacement`, returning the new text
/// and the number of replacements.
///
/// With `options.regex` on, `$1` to `$9` in `replacement` expand to the
/// match's capture groups; with it off the replacement is inserted verbatim.
///
/// # Errors
///
/// Returns [`FindError::InvalidRegex`] when a regular expression query does
/// not compile.
pub fn replace_matches(
    text: &str,
    query: &str,
    replacement: &str,
    options: FindOptions,
) -> Result<(String, usize), FindError> {
    let edits = replace_edits(text, query, replacement, options)?;
    Ok(apply_edits(text, &edits))
}

/// Replaces every match without the interactive search cap, for vault-wide
/// edits that already run in the background.
///
/// # Errors
///
/// Returns [`FindError::InvalidRegex`] when a regular expression query does
/// not compile.
pub fn replace_matches_all(
    text: &str,
    query: &str,
    replacement: &str,
    options: FindOptions,
) -> Result<(String, usize), FindError> {
    let edits = replace_edits_with_limit(text, query, replacement, options, None)?;
    Ok(apply_edits(text, &edits))
}

fn apply_edits(text: &str, edits: &[(Range<usize>, String)]) -> (String, usize) {
    if edits.is_empty() {
        return (text.to_owned(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let count = edits.len();
    for (range, new) in edits {
        if let Some(before) = text.get(cursor..range.start) {
            out.push_str(before);
        }
        out.push_str(new);
        cursor = range.end;
    }
    if let Some(rest) = text.get(cursor..) {
        out.push_str(rest);
    }
    (out, count)
}

/// What a regular expression match at exactly `range` of `text` is replaced with.
///
/// Capture groups are expanded. The whole text is searched, so lookaround
/// and anchors see what surrounds the range, as in [`replace_edits`].
///
/// Returns `None` when the match found at `range.start` is not `range`, the
/// query is empty or does not compile, or the search fails.
#[must_use]
pub fn replace_match_at(
    text: &str,
    range: &Range<usize>,
    query: &str,
    replacement: &str,
    options: FindOptions,
) -> Option<String> {
    if query.is_empty() || text.get(range.clone()).is_none() {
        return None;
    }
    let regex = compile(query, options).ok()?;
    let captures = regex.captures_from_pos(text, range.start).ok()??;
    let whole = captures.get(0)?;
    if whole.start() != range.start || whole.end() != range.end {
        return None;
    }
    let groups = groups_of(&captures);
    Some(expand_replacement(replacement, &groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_find_honors_case_and_returns_ordered_ranges() {
        let options = FindOptions::literal();
        assert_eq!(
            find_matches("Foo foo FOO", "foo", options).unwrap(),
            vec![4..7]
        );
        let insensitive = FindOptions {
            case_sensitive: false,
            ..options
        };
        assert_eq!(
            find_matches("Foo foo FOO", "foo", insensitive).unwrap(),
            vec![0..3, 4..7, 8..11]
        );
        assert_eq!(
            find_matches("anything", "", options).unwrap(),
            Vec::<Range<usize>>::new()
        );
    }

    #[test]
    fn regex_find_supports_patterns_and_reports_errors() {
        let options = FindOptions {
            regex: true,
            case_sensitive: true,
        };
        assert_eq!(
            find_matches("a1 b22 c333", r"([a-z])(\d+)", options).unwrap(),
            vec![0..2, 3..6, 7..11]
        );
        let insensitive = FindOptions {
            case_sensitive: false,
            ..options
        };
        assert_eq!(
            find_matches("Alpha alpha", "alpha", insensitive).unwrap(),
            vec![0..5, 6..11]
        );
        assert!(matches!(
            find_matches("x", "(", options),
            Err(FindError::InvalidRegex(_))
        ));
        // Empty matches are skipped rather than turning into zero-width ones.
        assert_eq!(
            find_matches("abc", r"x*", options).unwrap(),
            Vec::<Range<usize>>::new()
        );
    }

    #[test]
    fn replacement_expands_capture_groups_one_to_nine() {
        let groups = [Some("John Smith"), Some("John"), Some("Smith"), None];
        assert_eq!(expand_replacement("$2 $1", &groups), "Smith John");
        assert_eq!(
            expand_replacement("[$0] $2 $3", &groups),
            "[John Smith] Smith "
        );
        assert_eq!(expand_replacement("[$0] $3 $4", &groups), "[John Smith]  ");
        assert_eq!(expand_replacement("$$1 $x", &groups), "$1 $x");
        assert_eq!(expand_replacement("$", &groups), "$");
    }

    #[test]
    fn regex_replace_uses_captures_and_literal_replace_stays_verbatim() {
        let options = FindOptions {
            regex: true,
            case_sensitive: true,
        };
        let (text, count) =
            replace_matches("John Smith, Jane Doe", r"(\w+) (\w+)", "$2, $1", options).unwrap();
        assert_eq!(text, "Smith, John, Doe, Jane");
        assert_eq!(count, 2);

        let literal = FindOptions::literal();
        let (text, count) = replace_matches("a.b a.b", ".", "$1", literal).unwrap();
        assert_eq!(text, "a$1b a$1b");
        assert_eq!(count, 2);
    }

    #[test]
    fn replace_matches_all_goes_past_the_interactive_search_cap() {
        let count = MAX_FIND_MATCHES + 1;
        let text = "a ".repeat(count);
        let (updated, replaced) =
            replace_matches_all(&text, "a", "b", FindOptions::literal()).unwrap();
        assert_eq!(replaced, count);
        assert_eq!(updated, "b ".repeat(count));
    }

    #[test]
    fn one_match_replacement_sees_the_text_around_the_match() {
        let options = FindOptions {
            regex: true,
            case_sensitive: true,
        };
        let at = |text: &str, range, query| replace_match_at(text, &range, query, "$1.5", options);
        assert_eq!(at("10px", 0..2, r"(\d+)(?=px)"), Some("10.5".to_owned()));
        assert_eq!(at("v10", 1..3, r"(?<=v)(\d+)"), Some("10.5".to_owned()));
        assert_eq!(at("a 10", 2..4, r"(\d+)$"), Some("10.5".to_owned()));
        assert_eq!(at("x10", 1..3, r"\B(\d+)"), Some("10.5".to_owned()));
        // Not the whole range, or no match there.
        assert_eq!(at("10px", 0..1, r"(\d+)(?=px)"), None);
        assert_eq!(at("10em", 0..2, r"(\d+)(?=px)"), None);
        assert_eq!(at("a 10", 0..4, r"(\d+)"), None);
    }
}
