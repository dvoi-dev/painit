//! Markdown lint rules and the formatter used by format-on-save.
//!
//! The formatter is line-oriented and pure: it never touches the filesystem
//! or the clock, so the timestamp written to an `updated` frontmatter field is
//! supplied through [`FormatOptions::today`]. Fenced code blocks and their
//! contents are copied verbatim; frontmatter is only rewritten when a rule
//! actually changes it.

use std::collections::BTreeSet;

use serde_yaml_ng::Value;

use crate::composer::properties;
use crate::frontmatter::split_document;

/// One formatting or lint rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintRule {
    /// Sort top-level frontmatter keys alphabetically.
    FrontmatterOrder,
    /// Refresh an existing `updated` frontmatter field to the supplied date.
    UpdatedTimestamp,
    /// Normalize ATX heading markers and spacing.
    HeadingSpacing,
    /// Normalize list markers to `-` and ordered markers to `1.` with one space.
    ListMarker,
    /// Collapse repeated blank lines and pad headings with a blank line.
    BlankLines,
    /// Strip trailing whitespace, keeping intentional two-space hard breaks.
    TrailingWhitespace,
    /// End the note with exactly one newline.
    FinalNewline,
}

impl LintRule {
    /// Every rule the formatter knows, in report order.
    pub const ALL: [Self; 7] = [
        Self::FrontmatterOrder,
        Self::UpdatedTimestamp,
        Self::HeadingSpacing,
        Self::ListMarker,
        Self::BlankLines,
        Self::TrailingWhitespace,
        Self::FinalNewline,
    ];
}

/// One issue found (and fixed) by the formatter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintIssue {
    /// Rule that reported the issue.
    pub rule: LintRule,
    /// One-based source line the issue belongs to.
    pub line: u32,
    /// Short human-readable description.
    pub message: String,
}

/// Configuration for [`format_markdown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatOptions {
    /// Rules to apply.
    pub rules: BTreeSet<LintRule>,
    /// Date written to an existing `updated` frontmatter field, `YYYY-MM-DD`.
    pub today: String,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            rules: LintRule::ALL.into_iter().collect(),
            today: String::new(),
        }
    }
}

impl FormatOptions {
    /// Default rules with the given `YYYY-MM-DD` date for `updated`.
    #[must_use]
    pub fn with_today(today: impl Into<String>) -> Self {
        Self {
            rules: LintRule::ALL.into_iter().collect(),
            today: today.into(),
        }
    }

    fn enabled(&self, rule: LintRule) -> bool {
        self.rules.contains(&rule)
    }
}

/// The formatted text and the rules that changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatResult {
    /// Resulting Markdown source.
    pub text: String,
    /// Whether `text` differs from the input.
    pub changed: bool,
    /// Issues the formatter fixed.
    pub issues: Vec<LintIssue>,
}

/// Reports what [`format_markdown`] would change without applying it.
#[must_use]
pub fn lint_markdown(source: &str, options: &FormatOptions) -> Vec<LintIssue> {
    format_markdown(source, options).issues
}

/// Formats a Markdown note and reports each rule it fixed.
#[must_use]
pub fn format_markdown(source: &str, options: &FormatOptions) -> FormatResult {
    let mut issues = Vec::new();
    let split = split_document(source);
    let bom = if split.bom_bytes > 0 { "\u{feff}" } else { "" };

    let frontmatter = split
        .frontmatter
        .map(|yaml| format_frontmatter(yaml, options, &mut issues));
    let body = format_body(split.body, split.body_first_line, options, &mut issues);

    let text = frontmatter.map_or_else(
        || format!("{bom}{body}"),
        |yaml| {
            let mut out = String::from(bom);
            out.push_str("---\n");
            out.push_str(&yaml);
            if !yaml.is_empty() && !yaml.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("---\n");
            if !body.is_empty() {
                let separated = split.body.starts_with('\n')
                    || split.body.starts_with("\r\n")
                    || options.enabled(LintRule::BlankLines);
                if separated && !body.starts_with('\n') {
                    out.push('\n');
                }
                out.push_str(&body);
            }
            out
        },
    );

    FormatResult {
        changed: text != source,
        text,
        issues,
    }
}

/// A body line after the per-line rules ran.
struct PreparedLine {
    text: String,
    blank: bool,
    heading: bool,
    /// Fence markers and their contents are copied without blank-line rules.
    verbatim: bool,
}

impl PreparedLine {
    fn verbatim(line: &str) -> Self {
        Self {
            text: line.to_owned(),
            blank: false,
            heading: false,
            verbatim: true,
        }
    }
}

/// Text that ends the block `line` opens, when that block is not Markdown:
/// display math, an HTML comment, or an element that keeps its whitespace.
fn verbatim_block(line: &str) -> Option<&'static str> {
    let outside_code: String = line.split('`').step_by(2).collect();
    if outside_code.matches("$$").count() % 2 == 1 {
        return Some("$$");
    }
    let lower = outside_code.to_ascii_lowercase();
    [
        ("<!--", "-->"),
        ("<pre", "</pre"),
        ("<script", "</script"),
        ("<style", "</style"),
        ("<textarea", "</textarea"),
    ]
    .into_iter()
    .find_map(|(open, close)| {
        let rest = lower.trim_start().strip_prefix(open)?;
        (!rest.contains(close)).then_some(close)
    })
}

/// Formats the Markdown body below any frontmatter.
fn format_body(
    body: &str,
    first_line: u32,
    options: &FormatOptions,
    issues: &mut Vec<LintIssue>,
) -> String {
    if body.is_empty() {
        return String::new();
    }
    let prepared = prepare_body(body, first_line, options, issues);
    let text = if options.enabled(LintRule::BlankLines) {
        assemble_blank_lines(&prepared, options, issues)
    } else {
        prepared
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut out = text;
    if !out.is_empty() && options.enabled(LintRule::FinalNewline) {
        while out.ends_with('\n') {
            out.pop();
        }
        out.push('\n');
        if !body.ends_with('\n') || body.ends_with("\n\n") {
            issues.push(LintIssue {
                rule: LintRule::FinalNewline,
                line: last_line_number(first_line, body),
                message: "normalized the final newline".to_owned(),
            });
        }
    }
    out
}

/// Runs the per-line rules and marks fenced code blocks as verbatim.
fn prepare_body(
    body: &str,
    first_line: u32,
    options: &FormatOptions,
    issues: &mut Vec<LintIssue>,
) -> Vec<PreparedLine> {
    let mut out = Vec::new();
    let mut fence: Option<Fence> = None;
    let mut block: Option<&'static str> = None;
    let mut place = Place::TopLevel;
    let mut indented_code = false;
    let mut previous_blank_or_start = true;
    let mut lines = body.split('\n').enumerate().peekable();
    while let Some((index, raw)) = lines.next() {
        let line_number = first_line.saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(open) = fence {
            out.push(PreparedLine::verbatim(line));
            if open.closed_by(line) {
                fence = None;
            }
            previous_blank_or_start = false;
            continue;
        }
        if let Some(end) = block {
            out.push(PreparedLine::verbatim(line));
            if line.to_ascii_lowercase().contains(end) {
                block = None;
            }
            previous_blank_or_start = false;
            continue;
        }
        if normalize_list_item(line).is_some() {
            place = Place::List;
        } else if previous_blank_or_start && !line.starts_with([' ', '\t']) && !line.is_empty() {
            place = Place::TopLevel;
        }
        fence = Fence::opened_by(line, place);
        block = verbatim_block(line);
        if fence.is_some() || block.is_some() {
            out.push(PreparedLine::verbatim(line));
            previous_blank_or_start = false;
            continue;
        }
        if indented_code {
            if line.trim().is_empty() || is_indented_code_line(line) {
                out.push(PreparedLine::verbatim(line));
                continue;
            }
            indented_code = false;
        }
        if previous_blank_or_start && is_indented_code_line(line) {
            indented_code = true;
            out.push(PreparedLine::verbatim(line));
            previous_blank_or_start = false;
            continue;
        }
        let next = lines.peek().map(|(_, next)| *next);
        let text = format_line(line, next, line_number, options, issues);
        out.push(PreparedLine {
            blank: text.trim().is_empty(),
            heading: heading_level(&text).is_some(),
            text,
            verbatim: false,
        });
        previous_blank_or_start = out.last().is_some_and(|prepared| prepared.blank);
    }
    out
}

/// Applies the per-line rules to one line of prose. `next` is the line below.
fn format_line(
    line: &str,
    next: Option<&str>,
    line_number: u32,
    options: &FormatOptions,
    issues: &mut Vec<LintIssue>,
) -> String {
    let mut text = line.to_owned();
    if options.enabled(LintRule::TrailingWhitespace) {
        let trimmed = trim_trailing(&text);
        if trimmed != text {
            issues.push(LintIssue {
                rule: LintRule::TrailingWhitespace,
                line: line_number,
                message: "removed trailing whitespace".to_owned(),
            });
            text = trimmed;
        }
    }
    if options.enabled(LintRule::HeadingSpacing)
        && let Some(normalized) = normalize_heading(&text)
        && normalized != text
    {
        issues.push(LintIssue {
            rule: LintRule::HeadingSpacing,
            line: line_number,
            message: "normalized heading spacing".to_owned(),
        });
        text = normalized;
    }
    if options.enabled(LintRule::ListMarker)
        && let Some(mut normalized) = normalize_list_item(&text)
        && {
            // Two trailing spaces break the line only when text follows.
            let continues = next
                .is_some_and(|next| !next.trim().is_empty() && normalize_list_item(next).is_none());
            if !continues {
                normalized.truncate(normalized.trim_end().len());
            }
            normalized != text
        }
    {
        issues.push(LintIssue {
            rule: LintRule::ListMarker,
            line: line_number,
            message: "normalized list marker".to_owned(),
        });
        text = normalized;
    }
    text
}

/// Whether `line` begins an indented code block (four spaces or a tab).
fn is_indented_code_line(line: &str) -> bool {
    !line.trim().is_empty() && (line.starts_with('\t') || line.starts_with("    "))
}

/// Joins prepared lines, collapsing blank runs and padding headings.
fn assemble_blank_lines(
    lines: &[PreparedLine],
    options: &FormatOptions,
    issues: &mut Vec<LintIssue>,
) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut pending_blank = false;
    let mut pending_reported = false;
    let mut after_heading = false;
    for line in lines {
        if line.verbatim {
            if after_heading && !out.last().is_some_and(String::is_empty) {
                out.push(String::new());
            }
            if pending_blank && !out.is_empty() && !out.last().is_some_and(String::is_empty) {
                out.push(String::new());
            }
            pending_blank = false;
            pending_reported = false;
            after_heading = false;
            out.push(line.text.clone());
            continue;
        }
        if line.blank {
            if pending_blank && !pending_reported && !out.is_empty() {
                issues.push(LintIssue {
                    rule: LintRule::BlankLines,
                    line: 1,
                    message: "collapsed repeated blank lines".to_owned(),
                });
                pending_reported = true;
            }
            pending_blank = true;
            after_heading = false;
            continue;
        }
        if out.is_empty() {
        } else {
            let last_blank = out.last().is_some_and(String::is_empty);
            if !last_blank
                && (pending_blank
                    || after_heading
                    || (line.heading && options.enabled(LintRule::BlankLines)))
            {
                if !pending_blank && (line.heading || after_heading) {
                    issues.push(LintIssue {
                        rule: LintRule::BlankLines,
                        line: 1,
                        message: "padded a heading with a blank line".to_owned(),
                    });
                }
                out.push(String::new());
            }
        }
        pending_blank = false;
        pending_reported = false;
        out.push(line.text.clone());
        after_heading = line.heading;
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.join("\n")
}

/// Last one-based line number of a body, for the final-newline issue.
fn last_line_number(first_line: u32, body: &str) -> u32 {
    let count = u32::try_from(body.split('\n').count()).unwrap_or(u32::MAX);
    first_line.saturating_add(count.saturating_sub(1)).max(1)
}

/// Trims trailing spaces and tabs while keeping Markdown hard breaks.
fn trim_trailing(line: &str) -> String {
    let body = line.trim_end_matches(' ');
    if !body.is_empty() && line.len() == body.len().saturating_add(2) {
        return line.to_owned();
    }
    line.trim_end().to_owned()
}

/// Returns the level of an ATX heading line (`1` to `6`).
#[must_use]
pub fn heading_level(line: &str) -> Option<u8> {
    let trimmed = strip_leading_spaces(line);
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if rest.is_empty() || rest.starts_with([' ', '\t']) {
        u8::try_from(hashes).ok()
    } else {
        None
    }
}

/// Removes up to three leading spaces, the most `CommonMark` allows for ATX.
fn strip_leading_spaces(line: &str) -> &str {
    let spaces = line
        .chars()
        .take_while(|character| *character == ' ')
        .count();
    if spaces > 3 {
        return line;
    }
    line.get(spaces..).unwrap_or(line)
}

/// Normalizes an ATX heading's marker spacing and closing hashes.
fn normalize_heading(line: &str) -> Option<String> {
    let indent_spaces = line
        .chars()
        .take_while(|character| *character == ' ')
        .count();
    if indent_spaces > 3 {
        return None;
    }
    let indent = line.get(..indent_spaces)?;
    let trimmed = line.get(indent_spaces..)?;
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = strip_closing_hashes(rest.trim());
    let marker = "#".repeat(hashes);
    Some(if text.is_empty() {
        format!("{indent}{marker}")
    } else {
        format!("{indent}{marker} {text}")
    })
}

/// Drops a trailing run of `#` after whitespace, `CommonMark`'s closing sequence.
fn strip_closing_hashes(text: &str) -> &str {
    let without = text.trim_end_matches('#');
    if without.len() == text.len() {
        return text;
    }
    if without.is_empty() {
        return "";
    }
    if without.ends_with([' ', '\t']) {
        return without.trim_end();
    }
    text
}

/// Whether the text after a list marker is an indented code block.
fn starts_with_code(after_marker: &str) -> bool {
    after_marker.starts_with("     ") && !after_marker.trim().is_empty()
}

/// Whether a line is a horizontal rule such as `* * *`.
fn is_thematic_break(line: &str) -> bool {
    let mut marks = line.chars().filter(|character| !character.is_whitespace());
    let Some(first @ ('-' | '*' | '_')) = marks.next() else {
        return false;
    };
    let mut count = 1_usize;
    for mark in marks {
        if mark != first {
            return false;
        }
        count = count.saturating_add(1);
    }
    count >= 3
}

/// Normalizes a bullet or ordered list marker when the line starts one.
fn normalize_list_item(line: &str) -> Option<String> {
    let indent_len = line
        .len()
        .saturating_sub(line.trim_start_matches([' ', '\t']).len());
    let indent = line.get(..indent_len)?;
    let trimmed = line.get(indent_len..)?;
    if trimmed.starts_with('>') || is_thematic_break(trimmed) {
        return None;
    }
    let first = trimmed.as_bytes().first().copied()?;
    if matches!(first, b'-' | b'*' | b'+') {
        let rest = trimmed.get(1..)?;
        if rest.is_empty() {
            return Some(format!("{indent}-"));
        }
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        if starts_with_code(rest) {
            return None;
        }
        let content = rest.trim_start();
        return Some(if content.is_empty() {
            format!("{indent}-")
        } else {
            format!("{indent}- {content}")
        });
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let marker = trimmed.as_bytes().get(digits).copied()?;
    if marker != b'.' && marker != b')' {
        return None;
    }
    let rest = trimmed.get(digits.saturating_add(1)..)?;
    if !rest.starts_with([' ', '\t']) || starts_with_code(rest) {
        return None;
    }
    let content = rest.trim_start();
    let number = trimmed.get(..digits)?;
    Some(if content.is_empty() {
        format!("{indent}{number}.")
    } else {
        format!("{indent}{number}. {content}")
    })
}

/// An open fenced code block.
#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: u8,
    length: usize,
    place: Place,
}

/// Where a line sits. Inside a list a fence may be indented as deep as its item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    TopLevel,
    List,
}

impl Fence {
    /// Returns the fence `line` opens, looking behind list markers too.
    fn opened_by(line: &str, place: Place) -> Option<Self> {
        let trimmed = if place == Place::List {
            let mut rest = line.trim_start();
            while let Some((marker, after)) = rest.split_once([' ', '\t'])
                && is_list_marker(marker)
            {
                rest = after.trim_start();
            }
            rest
        } else {
            strip_leading_spaces(line)
        };
        let bytes = trimmed.as_bytes();
        let marker = *bytes.first()?;
        if marker != b'`' && marker != b'~' {
            return None;
        }
        let length = bytes.iter().take_while(|byte| **byte == marker).count();
        if length < 3 {
            return None;
        }
        let rest = trimmed.get(length..)?;
        if marker == b'`' && rest.contains('`') {
            return None;
        }
        Some(Self {
            marker,
            length,
            place,
        })
    }

    /// Whether `line` closes this fence.
    fn closed_by(self, line: &str) -> bool {
        let trimmed = if self.place == Place::List {
            line.trim()
        } else {
            strip_leading_spaces(line).trim_end()
        };
        trimmed.len() >= self.length && trimmed.bytes().all(|byte| byte == self.marker)
    }
}

/// Whether `text` is a bullet or a number that starts a list item.
fn is_list_marker(text: &str) -> bool {
    matches!(text, "-" | "*" | "+")
        || text.strip_suffix(['.', ')']).is_some_and(|digits| {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Formats the YAML between the frontmatter delimiters.
///
/// Entries are moved and edited as text, so comments, quoting, and numbers
/// such as `1.10` stay as the user wrote them.
fn format_frontmatter(yaml: &str, options: &FormatOptions, issues: &mut Vec<LintIssue>) -> String {
    let Ok(before) = serde_yaml_ng::from_str::<Value>(yaml) else {
        return yaml.to_owned();
    };
    let sorted = options
        .enabled(LintRule::FrontmatterOrder)
        .then(|| sort_entries(yaml))
        .flatten()
        // Moving an entry can break what refers to it, such as an anchor.
        .filter(|sorted| {
            serde_yaml_ng::from_str::<Value>(sorted).is_ok_and(|after| after == before)
        });
    if sorted.is_some() {
        issues.push(LintIssue {
            rule: LintRule::FrontmatterOrder,
            line: 1,
            message: "sorted frontmatter keys".to_owned(),
        });
    }
    let mut text = sorted.unwrap_or_else(|| yaml.to_owned());
    if options.enabled(LintRule::UpdatedTimestamp)
        && !options.today.is_empty()
        && let Some(updated) = refresh_updated(&text, &options.today)
    {
        issues.push(LintIssue {
            rule: LintRule::UpdatedTimestamp,
            line: updated_line(yaml),
            message: format!("set updated to {}", options.today),
        });
        text = updated;
    }
    text
}

/// Sorts top-level entries by key. Comments and blank lines above an entry
/// move with it. Returns `None` when the entries are already in order.
fn sort_entries(yaml: &str) -> Option<String> {
    let entries = properties::parse(yaml, 0..yaml.len(), 0..yaml.len()).entries;
    if entries.is_sorted_by(|left, right| left.key <= right.key) {
        return None;
    }
    let mut chunks = Vec::with_capacity(entries.len());
    let mut start = 0;
    for entry in &entries {
        let rest = yaml.get(entry.span.end..)?;
        let end = rest.find('\n').map_or(yaml.len(), |at| {
            entry.span.end.saturating_add(at).saturating_add(1)
        });
        chunks.push((entry.key.as_str(), yaml.get(start..end)?));
        start = end;
    }
    chunks.sort_by_key(|(key, _)| *key);
    let mut out = String::with_capacity(yaml.len().saturating_add(1));
    for (_, chunk) in chunks {
        out.push_str(chunk);
        if !chunk.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(yaml.get(start..)?);
    Some(out)
}

/// Writes `today` into an `updated` entry that holds a plain value. Returns
/// `None` when there is none or it is already current.
fn refresh_updated(yaml: &str, today: &str) -> Option<String> {
    let parsed = properties::parse(yaml, 0..yaml.len(), 0..yaml.len());
    let entry = parsed.get("updated")?;
    match &entry.value {
        properties::Value::Text(text) if text == today || text.contains('\n') => return None,
        properties::Value::Text(_) | properties::Value::Empty | properties::Value::Number(_) => {}
        _ => return None,
    }
    let written = yaml.get(entry.key_span.end..entry.span.end)?;
    let comment = written.find(" #").and_then(|at| written.get(at..));
    Some(format!(
        "{}: {today}{}{}",
        yaml.get(..entry.key_span.end)?,
        comment.unwrap_or_default(),
        yaml.get(entry.span.end..)?
    ))
}

/// One-based note line an `updated:` key appears on.
fn updated_line(yaml: &str) -> u32 {
    yaml.lines()
        .position(|line| {
            let trimmed = line.trim_start();
            trimmed
                .strip_prefix("updated")
                .is_some_and(|rest| rest.trim_start().starts_with(':'))
        })
        .map_or(2, |index| {
            u32::try_from(index).unwrap_or(0).saturating_add(2)
        })
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::assert_is_empty,
    reason = "tests use fixed fixtures and index them directly"
)]
mod tests {
    use super::{FormatOptions, LintRule, format_markdown, lint_markdown};
    use std::collections::BTreeSet;

    fn options(today: &str) -> FormatOptions {
        FormatOptions::with_today(today)
    }

    #[test]
    fn normalizes_headings_lists_and_blank_lines() {
        let source = "#  Title\n\n\n\n*   item  \n+ second\n1)   first\n\n\n## Sub ##\ntext";
        let result = format_markdown(source, &options("2026-12-17"));
        assert_eq!(
            result.text,
            "# Title\n\n- item\n- second\n1. first\n\n## Sub\n\ntext\n"
        );
        assert!(result.changed);
        assert!(
            result
                .issues
                .iter()
                .any(|issue| issue.rule == LintRule::HeadingSpacing)
        );
        assert!(
            result
                .issues
                .iter()
                .any(|issue| issue.rule == LintRule::BlankLines)
        );
    }

    #[test]
    fn does_not_touch_tags_or_code_fences() {
        let source = "#tag\n\n```rust\n#not a heading  \n\n\n*  code\n```\n\n# Real\n";
        let result = format_markdown(source, &options(""));
        assert!(result.text.contains("#tag\n"));
        assert!(
            result
                .text
                .contains("```rust\n#not a heading  \n\n\n*  code\n```")
        );
        assert!(result.text.contains("# Real\n"));
    }

    #[test]
    fn hash_at_the_end_of_a_heading_is_not_a_closing_sequence() {
        let source = "# C#\n\n# Title ##\n";
        let result = format_markdown(source, &options(""));
        assert!(result.text.contains("# C#\n"));
        assert!(result.text.contains("# Title\n"));
    }

    #[test]
    fn indented_code_blocks_are_preserved_verbatim() {
        let source = "para\n\n    * code  \n    # not a heading\n\n    * more\n";
        let result = format_markdown(source, &options(""));
        assert!(
            result
                .text
                .contains("    * code  \n    # not a heading\n\n    * more\n")
        );
    }

    #[test]
    fn sorts_frontmatter_and_refreshes_updated() {
        let source = "---\ntitle: Hello\nupdated: 2025-01-01\ntags: [a]\n---\n\n# Hello\n";
        let result = format_markdown(source, &options("2026-12-17"));
        assert!(result.changed);
        let yaml = result
            .text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map_or_default(|(yaml, _)| yaml);
        let keys: Vec<&str> = yaml
            .lines()
            .filter_map(|line| line.split_once(':').map(|(key, _)| key))
            .collect();
        assert_eq!(keys, ["tags", "title", "updated"]);
        assert!(yaml.contains("2026-12-17"));
    }

    #[test]
    fn lint_reports_issues_without_changing_input() {
        let source = "#  Heading  \n* item\n";
        let issues = lint_markdown(source, &options(""));
        assert!(
            issues
                .iter()
                .any(|issue| issue.rule == LintRule::HeadingSpacing)
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.rule == LintRule::ListMarker)
        );
        let formatted = format_markdown(source, &options(""));
        assert_eq!(formatted.text, "# Heading\n\n- item\n");
    }

    #[test]
    fn disabled_rules_leave_content_alone() {
        let source = "---\nz: 1\na: 2\n---\n#  Hi\n";
        let rules: BTreeSet<LintRule> = std::iter::once(LintRule::FrontmatterOrder).collect();
        let result = format_markdown(
            source,
            &FormatOptions {
                rules,
                today: String::new(),
            },
        );
        assert_eq!(result.text, "---\na: 2\nz: 1\n---\n#  Hi\n");
    }

    #[test]
    fn formatting_is_idempotent_and_keeps_hard_breaks() {
        let source = "---\ntitle: One\nupdated: 2025-01-01\n---\n\n#  Heading\n\n\n*  item  \nline  \nnext\n\n\n";
        let first = format_markdown(source, &options("2026-12-17"));
        assert!(first.text.contains("line  \nnext\n"));
        let second = format_markdown(&first.text, &options("2026-12-17"));
        assert_eq!(first.text, second.text);
        assert!(!second.changed);
        assert!(second.issues.is_empty());
    }

    #[test]
    fn text_that_is_not_markdown_stays_as_written() {
        for source in [
            "$$\na\n+ b\n#c\n$$\n",
            "text $$x\n* y$$ end\n",
            "a\n\n* * *\n\nb\n",
            "- a\n\n  ```sh\n  * x\n  ```\n",
            "1. a\n   - b\n\n     ```\n     * x\n     #   y\n     ```\n",
            "- ```\n  * x\n  ```\n",
            "-     code\n",
            "<!--\n* x\n#  y\n-->\n",
            "<pre>\n* x\n\n\n* y\n</pre>\n",
            "- item  \n  next\n",
        ] {
            assert_eq!(format_markdown(source, &options("")).text, source);
        }
    }

    /// Code spans and closed blocks must not switch the formatter off.
    #[test]
    fn formatting_continues_after_a_block_ends() {
        for (source, formatted) in [
            ("`$$`\n* a\n", "`$$`\n- a\n"),
            ("$$x$$\n* a\n", "$$x$$\n- a\n"),
            ("$$\n* x\n$$\n* a\n", "$$\n* x\n$$\n- a\n"),
            ("<!-- c -->\n* a\n", "<!-- c -->\n- a\n"),
            (
                "- a\n  ```\n  * x\n  ```\n* b\n",
                "- a\n  ```\n  * x\n  ```\n- b\n",
            ),
        ] {
            assert_eq!(format_markdown(source, &options("")).text, formatted);
        }
    }

    #[test]
    fn frontmatter_keeps_comments_and_values_when_it_is_sorted() {
        let source = "---\nversion: 1.10\n# about the title\ntitle: \"x\"\n\
                      updated: 2025-01-01 # by painit\naliases: [a, 1.20]\n# end\n---\nb\n";
        assert_eq!(
            format_markdown(source, &options("2026-12-17")).text,
            "---\naliases: [a, 1.20]\n# about the title\ntitle: \"x\"\n\
             updated: 2026-12-17 # by painit\nversion: 1.10\n# end\n---\n\nb\n"
        );
    }

    /// Sorting would put the alias before the anchor it needs.
    #[test]
    fn frontmatter_that_cannot_be_reordered_is_left_alone() {
        let source = "---\nz: &x 1\na: *x\n---\n\nb\n";
        assert_eq!(format_markdown(source, &options("")).text, source);
    }
}
