//! Heading and list folding for the editor.
//!
//! A fold is derived from the note's lines rather than kept as a fold record
//! outside the vault. Painit already has a line-oriented text model, so this
//! module reads the same rules straight from the lines: a heading folds through
//! the line before the next heading of the same or a higher level, and a list
//! item folds through the lines indented under it. Folds live only in memory
//! for now; persisting them alongside the tab is a separate step.

use crate::editor_lines::Lines;
use crate::editor_preview::{LineContext, LineKind, line_contexts};
use painit_core::settings::AppConfig;
use std::collections::{BTreeMap, BTreeSet};

/// What kind of line a fold starts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FoldKind {
    /// A heading of this level.
    Heading(u8),
    /// A list item with lines under it.
    List,
}

/// A line that can fold, and the last line its fold hides (inclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foldable {
    /// Heading or list item.
    pub kind: FoldKind,
    /// Zero-based first line.
    pub line: usize,
    /// Zero-based last hidden line, inclusive.
    pub end: usize,
    /// Heading text or trimmed first line, used to find the fold after edits.
    pub text: String,
}

/// How a fold is remembered across edits that move its line.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct FoldKey {
    /// Heading or list item.
    pub kind: FoldKind,
    /// Heading text or trimmed list first line.
    pub text: String,
    /// Which of the foldables with this kind and text it is.
    pub nth: usize,
}

/// Which of the two `app.json` toggles are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldOptions {
    /// `foldHeading`, default on.
    pub headings: bool,
    /// `foldIndent`, default on.
    pub lists: bool,
}

impl Default for FoldOptions {
    fn default() -> Self {
        Self {
            headings: true,
            lists: true,
        }
    }
}

impl FoldOptions {
    /// The toggles as `.painit/app.json` has them.
    #[must_use]
    pub fn from_app(app: &AppConfig) -> Self {
        let default = Self::default();
        Self {
            headings: app.fold_heading.unwrap_or(default.headings),
            lists: app.fold_indent.unwrap_or(default.lists),
        }
    }
}

/// Every foldable line in `text`, in line order.
#[must_use]
pub fn foldables(text: &str, options: FoldOptions) -> Vec<Foldable> {
    foldables_in(&Lines::new(text), &line_contexts(text), options)
}

/// [`foldables`] for a caller that has already classified the lines.
pub(crate) fn foldables_in(
    lines: &Lines,
    contexts: &[LineContext],
    options: FoldOptions,
) -> Vec<Foldable> {
    let mut out = Vec::new();
    if options.headings {
        headings(lines, contexts, &mut out);
    }
    if options.lists {
        lists(lines, contexts, &mut out);
    }
    out.sort_by_key(|foldable| (foldable.line, foldable.kind));
    out.dedup_by_key(|foldable| foldable.line);
    out
}

/// The closed folds as `(line, end)` in line order, dropping those whose line
/// no longer folds. Unlike [`foldables_in`] it copies nothing from a line that
/// starts no closed fold.
pub(crate) fn closed_folds(
    folds: &mut Folds,
    lines: &Lines,
    contexts: &[LineContext],
    options: FoldOptions,
) -> Vec<(usize, usize)> {
    if folds.keys.is_empty() {
        return Vec::new();
    }
    // Every kind and text with a closed fold, and how often it was seen.
    let mut wanted: BTreeMap<(FoldKind, &str), usize> = BTreeMap::new();
    let mut seen = Vec::new();
    for key in &folds.keys {
        wanted
            .entry((key.kind, key.text.as_str()))
            .or_insert_with(|| {
                seen.push(0_usize);
                seen.len() - 1
            });
    }
    let mut closed = Vec::new();
    let mut kept = BTreeSet::new();
    for line in 0..lines.len() {
        if !markdown(contexts, line) {
            continue;
        }
        let text = lines.get(line);
        let (kind, name) = match heading_level(text).filter(|_| options.headings) {
            Some(level) => (FoldKind::Heading(level), heading_text(text)),
            None if options.lists && list_item(text) => (FoldKind::List, text.trim()),
            None => continue,
        };
        let Some(&slot) = wanted.get(&(kind, name)) else {
            continue;
        };
        let end = match kind {
            FoldKind::Heading(level) => heading_end(lines, contexts, line, level),
            FoldKind::List => item_end(lines, contexts, line),
        };
        if end <= line {
            continue;
        }
        let Some(count) = seen.get_mut(slot) else {
            continue;
        };
        let key = FoldKey {
            kind,
            text: name.to_owned(),
            nth: *count,
        };
        *count += 1;
        if folds.keys.contains(&key) {
            closed.push((line, end));
            kept.insert(key);
        }
    }
    folds.keys = kept;
    closed
}

/// Whether a line is Markdown, not code, math, or a YAML property.
fn markdown(contexts: &[LineContext], line: usize) -> bool {
    contexts
        .get(line)
        .is_none_or(|context| context.kind == LineKind::Text)
}

fn headings(lines: &Lines, contexts: &[LineContext], out: &mut Vec<Foldable>) {
    let found: Vec<(usize, u8)> = (0..lines.len())
        .filter(|line| markdown(contexts, *line))
        .filter_map(|line| heading_level(lines.get(line)).map(|level| (line, level)))
        .collect();
    let last = lines.len().saturating_sub(1);
    for (index, (line, level)) in found.iter().copied().enumerate() {
        let end = found
            .get(index + 1..)
            .unwrap_or_default()
            .iter()
            .find(|(_, next)| *next <= level)
            .map_or(last, |(next, _)| next.saturating_sub(1));
        if end > line {
            out.push(Foldable {
                kind: FoldKind::Heading(level),
                line,
                end,
                text: heading_text(lines.get(line)).to_owned(),
            });
        }
    }
}

/// The line before the next heading of `level` or higher, or the last line.
fn heading_end(lines: &Lines, contexts: &[LineContext], line: usize, level: u8) -> usize {
    (line + 1..lines.len())
        .find(|next| {
            markdown(contexts, *next)
                && heading_level(lines.get(*next)).is_some_and(|next| next <= level)
        })
        .map_or_else(|| lines.len() - 1, |next| next - 1)
}

fn lists(lines: &Lines, contexts: &[LineContext], out: &mut Vec<Foldable>) {
    for line in 0..lines.len() {
        let text = lines.get(line);
        if !markdown(contexts, line) || !list_item(text) {
            continue;
        }
        let end = item_end(lines, contexts, line);
        if end > line {
            out.push(Foldable {
                kind: FoldKind::List,
                line,
                end,
                text: text.trim().to_string(),
            });
        }
    }
}

/// The last line indented under the list item on `line`.
fn item_end(lines: &Lines, contexts: &[LineContext], line: usize) -> usize {
    let indent = indent_width(lines.get(line));
    let mut end = line;
    for offset in line + 1..lines.len() {
        let next = lines.get(offset);
        if next.trim().is_empty() {
            continue;
        }
        // A block indented under the item folds whole, however its own
        // lines are indented.
        let in_nested_block = contexts
            .get(offset)
            .and_then(|context| context.block)
            .is_some_and(|(from, _)| from > line && indent_width(lines.get(from)) > indent);
        if in_nested_block || indent_width(next) > indent {
            end = offset;
        } else {
            break;
        }
    }
    end
}

/// Heading level of a top-level ATX heading, `1..=6`.
fn heading_level(line: &str) -> Option<u8> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let text = &line[indent..];
    let hashes = text
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = text.get(hashes..).unwrap_or_default();
    if after.is_empty() || after.starts_with(' ') || after.starts_with('\t') {
        Some(u8::try_from(hashes).unwrap_or(1))
    } else {
        None
    }
}

/// Whether a line starts a list item, ordered or unordered.
fn list_item(line: &str) -> bool {
    let text = line.trim_start_matches([' ', '\t']);
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if matches!(first, '-' | '*' | '+') {
        return text[first.len_utf8()..].starts_with(' ');
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return false;
    }
    let after = &text[digits..];
    after.starts_with(". ") || after.starts_with(") ")
}

/// Visual width of a line's leading whitespace, tabs counting four columns.
fn indent_width(line: &str) -> usize {
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .map(|character| if character == '\t' { 4 } else { 1 })
        .sum()
}

fn heading_text(line: &str) -> &str {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let text = line.get(indent..).unwrap_or_default();
    let hashes = text
        .chars()
        .take_while(|character| *character == '#')
        .count();
    let rest = text.get(hashes..).unwrap_or_default().trim();
    // A closing run of `#` only counts when whitespace separates it from the
    // title, so `# C#` keeps its language name.
    let without_closing = rest.trim_end_matches('#');
    if without_closing.len() != rest.len()
        && (without_closing.is_empty() || without_closing.ends_with([' ', '\t']))
    {
        without_closing.trim_end()
    } else {
        rest
    }
}

/// The key of the `index`th foldable.
#[must_use]
pub fn key_of(foldables: &[Foldable], index: usize) -> Option<FoldKey> {
    keys_of(foldables).get(index).cloned()
}

fn keys_of(foldables: &[Foldable]) -> Vec<FoldKey> {
    let mut counts: BTreeMap<(FoldKind, String), usize> = BTreeMap::new();
    let mut keys = Vec::with_capacity(foldables.len());
    for foldable in foldables {
        let count = counts
            .entry((foldable.kind, foldable.text.clone()))
            .or_default();
        keys.push(FoldKey {
            kind: foldable.kind,
            text: foldable.text.clone(),
            nth: *count,
        });
        *count = count.saturating_add(1);
    }
    keys
}

fn key_for_line(foldables: &[Foldable], line: usize) -> Option<FoldKey> {
    let index = foldables
        .iter()
        .position(|foldable| foldable.line == line)?;
    key_of(foldables, index)
}

/// The set of closed folds, remembered by kind and text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds {
    keys: BTreeSet<FoldKey>,
}

impl Folds {
    /// Whether the fold starting on `line` is closed.
    #[must_use]
    pub fn is_folded(&self, foldables: &[Foldable], line: usize) -> bool {
        key_for_line(foldables, line).is_some_and(|key| self.keys.contains(&key))
    }

    /// Toggles `line` when it is foldable and reports the new state.
    pub fn toggle(&mut self, foldables: &[Foldable], line: usize) -> bool {
        let Some(key) = key_for_line(foldables, line) else {
            return false;
        };
        if self.keys.remove(&key) {
            false
        } else {
            self.keys.insert(key);
            true
        }
    }

    /// Opens the fold starting on `line`, reporting whether it was closed.
    pub fn unfold(&mut self, foldables: &[Foldable], line: usize) -> bool {
        key_for_line(foldables, line).is_some_and(|key| self.keys.remove(&key))
    }

    /// Closes every foldable line that hides something.
    pub fn fold_all(&mut self, foldables: &[Foldable]) {
        self.keys = keys_of(foldables)
            .iter()
            .zip(foldables)
            .filter(|(_, foldable)| foldable.end > foldable.line)
            .map(|(key, _)| key.clone())
            .collect();
    }

    /// Opens every fold.
    pub fn unfold_all(&mut self) {
        self.keys.clear();
    }

    /// Closes every foldable heading, leaving list folds as they are.
    pub fn fold_headings(&mut self, foldables: &[Foldable]) {
        let keys = keys_of(foldables);
        for (key, foldable) in keys.into_iter().zip(foldables) {
            if matches!(foldable.kind, FoldKind::Heading(_)) && foldable.end > foldable.line {
                self.keys.insert(key);
            }
        }
    }

    /// Opens every heading fold, leaving list folds as they are.
    pub fn unfold_headings(&mut self) {
        self.keys
            .retain(|key| !matches!(key.kind, FoldKind::Heading(_)));
    }

    /// Drops folds whose line no longer folds after an edit.
    pub fn reconcile(&mut self, foldables: &[Foldable]) {
        let valid: BTreeSet<FoldKey> = keys_of(foldables).into_iter().collect();
        self.keys.retain(|key| valid.contains(key));
    }

    fn resolved(&self, foldables: &[Foldable]) -> BTreeMap<usize, FoldKey> {
        keys_of(foldables)
            .into_iter()
            .zip(foldables)
            .filter_map(|(key, foldable)| self.keys.contains(&key).then_some((foldable.line, key)))
            .collect()
    }

    /// The buffer lines hidden by closed folds.
    #[must_use]
    pub fn hidden_lines(&self, foldables: &[Foldable], line_count: usize) -> BTreeSet<usize> {
        let mut hidden = BTreeSet::new();
        for (line, _) in self.resolved(foldables) {
            let Some(foldable) = foldables.iter().find(|foldable| foldable.line == line) else {
                continue;
            };
            for line in foldable.line.saturating_add(1)..=foldable.end.min(line_count) {
                hidden.insert(line);
            }
        }
        hidden
    }

    /// Maps paint rows to buffer lines, skipping hidden lines.
    #[must_use]
    pub fn visible_lines(&self, foldables: &[Foldable], line_count: usize) -> Vec<usize> {
        let hidden = self.hidden_lines(foldables, line_count);
        (0..line_count)
            .filter(|line| !hidden.contains(line))
            .collect()
    }

    /// The folded lines, for diagnostics and tests.
    #[must_use]
    pub fn folded_lines(&self, foldables: &[Foldable]) -> Vec<usize> {
        self.resolved(foldables).into_keys().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Vec<Foldable> {
        foldables(text, FoldOptions::default())
    }

    #[test]
    fn heading_folds_to_the_next_same_or_higher() {
        let found = all("# One\ntext\n## Two\ntext\n# Three\n");
        assert_eq!(
            found,
            vec![
                Foldable {
                    kind: FoldKind::Heading(1),
                    line: 0,
                    end: 3,
                    text: "One".to_owned()
                },
                Foldable {
                    kind: FoldKind::Heading(2),
                    line: 2,
                    end: 3,
                    text: "Two".to_owned()
                },
                Foldable {
                    kind: FoldKind::Heading(1),
                    line: 4,
                    end: 5,
                    text: "Three".to_owned()
                },
            ]
        );
    }

    #[test]
    fn trailing_blank_lines_belong_to_a_heading() {
        let found = all("# One\ntext\n\n# Two\n");
        assert_eq!(found.first().map(|foldable| foldable.end), Some(2));
    }

    #[test]
    fn list_folds_its_indented_lines_but_not_the_blank_after() {
        let found = all("- one\n  - child\n- two\n");
        assert_eq!(
            found,
            vec![Foldable {
                kind: FoldKind::List,
                line: 0,
                end: 1,
                text: "- one".to_owned()
            }]
        );
    }

    #[test]
    fn quoted_headings_do_not_fold() {
        assert_eq!(all("> # quoted\ntext\n"), Vec::new());
    }

    #[test]
    fn heading_text_keeps_a_hash_that_is_not_a_closing_sequence() {
        let found = all("# C#\ntext\n# Title ###\ntext\n# ###\ntext\n");
        let texts: Vec<&str> = found
            .iter()
            .map(|foldable| foldable.text.as_str())
            .collect();
        assert_eq!(texts, ["C#", "Title", ""]);
    }

    #[test]
    fn folds_toggle_and_hide_lines() {
        let found = all("# One\ntext\n# Two\ntext\n");
        let mut folds = Folds::default();
        assert!(folds.toggle(&found, 0));
        assert_eq!(folds.hidden_lines(&found, 4).len(), 1);
        assert_eq!(folds.visible_lines(&found, 4), vec![0, 2, 3]);
        assert!(!folds.toggle(&found, 0));
        assert_eq!(folds.visible_lines(&found, 4).len(), 4);
    }

    #[test]
    fn fold_all_and_unfold_all() {
        let found = all("# One\ntext\n# Two\ntext\n");
        let mut folds = Folds::default();
        folds.fold_all(&found);
        assert!(folds.is_folded(&found, 0));
        assert!(folds.is_folded(&found, 2));
        folds.unfold_all();
        assert!(!folds.is_folded(&found, 0));
    }

    #[test]
    fn heading_folds_leave_list_folds_alone() {
        let found = all("# One\ntext\n- item\n  nested\n# Two\ntext\n");
        let mut folds = Folds::default();
        folds.fold_headings(&found);
        assert!(folds.is_folded(&found, 0));
        assert!(!folds.is_folded(&found, 2));
        assert!(folds.is_folded(&found, 4));

        assert!(folds.toggle(&found, 2));
        folds.unfold_headings();
        assert!(!folds.is_folded(&found, 0));
        assert!(folds.is_folded(&found, 2));
        assert!(!folds.is_folded(&found, 4));
    }

    #[test]
    fn reconciliation_drops_stale_folds() {
        let found = all("# One\ntext\n");
        let mut folds = Folds::default();
        folds.toggle(&found, 0);
        folds.reconcile(&[]);
        assert!(!folds.is_folded(&found, 0));
    }

    #[test]
    fn a_fold_survives_an_edit_above_it() {
        let before = all("# One\ntext\n");
        let mut folds = Folds::default();
        folds.toggle(&before, 0);
        let after = all("intro\n# One\ntext\n");
        folds.reconcile(&after);
        assert!(folds.is_folded(&after, 1));
        assert_eq!(folds.hidden_lines(&after, 4), BTreeSet::from([2, 3]));
    }

    #[test]
    fn code_and_properties_neither_start_nor_end_a_fold() {
        let text = "---\ntags:\n  - a\n---\n## Setup\n```bash\n# install\n- x\n  y\n```\ntext\n## Next\nend";
        let folds: Vec<(usize, usize)> = foldables(text, FoldOptions::default())
            .into_iter()
            .map(|foldable| (foldable.line, foldable.end))
            .collect();
        assert_eq!(folds, [(4, 10), (11, 12)]);
    }

    #[test]
    fn a_list_item_folds_the_whole_code_block_under_it() {
        let text = "- item\n  ```\ncode\n  ```\n- next";
        let folds: Vec<(usize, usize)> = foldables(text, FoldOptions::default())
            .into_iter()
            .map(|foldable| (foldable.line, foldable.end))
            .collect();
        assert_eq!(folds, [(0, 3)]);
    }
}
