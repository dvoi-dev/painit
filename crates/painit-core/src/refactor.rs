//! Vault-wide refactoring rules.
//!
//! A [`RefactorRule`] is the pure, per-note part of a vault-wide edit: literal
//! replace, regular expression replace with capture groups, tag rename or
//! merge, frontmatter property rename or merge, and heading rename with
//! `[[Note#Heading]]` link updates. The session applies one rule to every note
//! through its preview, conflict, and recovery pipeline.
//!
//! Everything here works on one note's text and never touches the filesystem,
//! so each rule is testable without a vault.

use std::collections::{BTreeMap, BTreeSet};

use crate::composer::properties::{self, Change, Value};
use crate::index::{CaseSensitivity, VaultIndex};
use crate::markdown::{Document, LinkSpan, inline_tag_spans};
use crate::note::NoteId;
use crate::search::replace_literal;
use crate::text::{FindOptions, replace_matches_all};

/// Why a refactoring rule could not be built or run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RefactorError {
    /// The regular expression did not compile.
    #[error("invalid regular expression: {0}")]
    InvalidRegex(String),
    /// The heading's note is not in the index.
    #[error("`{0}` is not indexed")]
    NoteNotFound(NoteId),
    /// A tag or property name is empty or contains characters it cannot hold.
    #[error("{0}")]
    InvalidName(String),
}

/// One heading renamed across the vault, with the link targets that reach it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingRename {
    /// Note whose heading is renamed.
    pub note: NoteId,
    /// Heading text before the rename.
    pub from: String,
    /// Heading text after the rename.
    pub to: String,
    /// Lowercased link targets that resolve to the note from any note.
    pub targets: BTreeSet<String>,
    /// Lowercased link targets that resolve to the note from one note.
    pub per_note: BTreeMap<NoteId, BTreeSet<String>>,
}

/// A vault-wide edit applied to each note in turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefactorRule {
    /// Literal find and replace.
    Literal {
        /// Text to find.
        needle: String,
        /// Text to insert.
        replacement: String,
        /// Whether matching is case-sensitive.
        case_sensitivity: CaseSensitivity,
    },
    /// Regular expression find and replace; `$1` to `$9` expand capture groups.
    Regex {
        /// Regular expression to match.
        pattern: String,
        /// Replacement template.
        replacement: String,
        /// Whether matching is case-sensitive.
        case_sensitivity: CaseSensitivity,
    },
    /// Rename a tag, or merge it into a tag that already exists.
    Tag {
        /// Tag name without the leading `#`.
        from: String,
        /// New tag name without the leading `#`.
        to: String,
    },
    /// Rename a frontmatter property, or merge it into one that already exists.
    Property {
        /// Existing property key.
        from: String,
        /// New property key.
        to: String,
    },
    /// Rename one heading and update the links that point at it.
    Heading(HeadingRename),
}

impl RefactorRule {
    /// Builds a literal find-and-replace rule.
    #[must_use]
    pub fn literal(needle: &str, replacement: &str, case_sensitivity: CaseSensitivity) -> Self {
        Self::Literal {
            needle: needle.to_owned(),
            replacement: replacement.to_owned(),
            case_sensitivity,
        }
    }

    /// Builds a regular expression rule, rejecting a pattern that does not
    /// compile.
    ///
    /// # Errors
    ///
    /// Returns [`RefactorError::InvalidRegex`] when `pattern` is not a valid
    /// regular expression.
    pub fn regex(
        pattern: &str,
        replacement: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<Self, RefactorError> {
        if !pattern.is_empty() {
            let options = FindOptions {
                regex: true,
                case_sensitive: case_sensitivity == CaseSensitivity::Sensitive,
            };
            crate::text::find_matches("", pattern, options).map_err(|error| match error {
                crate::text::FindError::InvalidRegex(message) => {
                    RefactorError::InvalidRegex(message)
                }
            })?;
        }
        Ok(Self::Regex {
            pattern: pattern.to_owned(),
            replacement: replacement.to_owned(),
            case_sensitivity,
        })
    }

    /// Builds a tag rename rule. A leading `#` on either name is accepted.
    ///
    /// # Errors
    ///
    /// Returns [`RefactorError::InvalidName`] when a name is empty or holds
    /// characters an inline tag cannot contain.
    pub fn tag(from: &str, to: &str) -> Result<Self, RefactorError> {
        let from = normalize_tag_name(from)?;
        let to = normalize_tag_name(to)?;
        Ok(Self::Tag { from, to })
    }

    /// Builds a frontmatter property rename rule.
    ///
    /// # Errors
    ///
    /// Returns [`RefactorError::InvalidName`] when a name is empty or spans
    /// more than one line.
    pub fn property(from: &str, to: &str) -> Result<Self, RefactorError> {
        Ok(Self::Property {
            from: normalize_property_name(from, "property")?,
            to: normalize_property_name(to, "property")?,
        })
    }

    /// Builds a heading rename rule for the heading `from` of `target`.
    ///
    /// # Errors
    ///
    /// Returns [`RefactorError::NoteNotFound`] when `target` is not indexed and
    /// [`RefactorError::InvalidName`] when either heading is empty.
    pub fn heading(
        index: &VaultIndex,
        target: &NoteId,
        from: &str,
        to: &str,
    ) -> Result<Self, RefactorError> {
        let from = from.trim();
        let to = to.trim();
        if from.is_empty() || to.is_empty() {
            return Err(RefactorError::InvalidName(
                "the heading name cannot be empty".to_owned(),
            ));
        }
        if to.contains(['#', '|', '^', '[', ']', '\n', '\r']) || to.contains("%%") {
            return Err(RefactorError::InvalidName(format!(
                "`{to}` cannot be used in a heading link"
            )));
        }
        let indexed = index
            .note(target)
            .ok_or_else(|| RefactorError::NoteNotFound(target.clone()))?;
        let path = indexed.path();
        let mut candidates: Vec<String> = Vec::new();
        for form in [
            path.as_str(),
            path.link_target(),
            path.file_stem(),
            indexed.title(),
        ] {
            push_candidate(&mut candidates, form);
        }
        for alias in indexed.aliases() {
            push_candidate(&mut candidates, alias);
        }
        let mut targets = BTreeSet::new();
        for candidate in &candidates {
            insert_lowercase(&mut targets, candidate);
        }
        let mut per_note: BTreeMap<NoteId, BTreeSet<String>> = BTreeMap::new();
        for note in index.notes() {
            let mut forms = BTreeSet::new();
            for link in note.links() {
                if link.target.trim().is_empty() {
                    continue;
                }
                if resolves_to(index, &link.target, note, target) {
                    insert_lowercase(&mut forms, &link.target);
                }
            }
            for link in note.file_links() {
                if resolves_to(index, link, note, target) {
                    insert_lowercase(&mut forms, link);
                }
            }
            // A link typed in a draft may not be indexed yet. Resolve each of
            // the target's own spellings from this note so duplicate names
            // only match where the link really resolves to the target.
            for candidate in &candidates {
                if resolves_to(index, candidate, note, target) {
                    insert_lowercase(&mut forms, candidate);
                }
            }
            per_note.insert(note.id().clone(), forms);
        }
        Ok(Self::Heading(HeadingRename {
            note: target.clone(),
            from: from.to_owned(),
            to: to.to_owned(),
            targets,
            per_note,
        }))
    }

    /// Returns whether the rule can never change a note.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        match self {
            Self::Literal { needle, .. } => needle.is_empty(),
            Self::Regex { pattern, .. } => pattern.is_empty(),
            Self::Tag { from, to } | Self::Property { from, to } => from == to,
            Self::Heading(rename) => rename.from == rename.to,
        }
    }

    /// Applies the rule to one note's text, returning the new text and the
    /// number of changes, or `None` when the note stays as it is.
    ///
    /// # Errors
    ///
    /// Returns [`RefactorError::InvalidRegex`] when a regular expression rule
    /// does not compile.
    pub fn apply(
        &self,
        note: &NoteId,
        source: &str,
    ) -> Result<Option<(String, usize)>, RefactorError> {
        if self.is_noop() {
            return Ok(None);
        }
        let changed = match self {
            Self::Literal {
                needle,
                replacement,
                case_sensitivity,
            } => {
                let (updated, count) =
                    replace_literal(source, needle, replacement, *case_sensitivity);
                (count > 0).then_some((updated, count))
            }
            Self::Regex {
                pattern,
                replacement,
                case_sensitivity,
            } => {
                let options = FindOptions {
                    regex: true,
                    case_sensitive: *case_sensitivity == CaseSensitivity::Sensitive,
                };
                let (updated, count) = replace_matches_all(source, pattern, replacement, options)
                    .map_err(|error| match error {
                    crate::text::FindError::InvalidRegex(message) => {
                        RefactorError::InvalidRegex(message)
                    }
                })?;
                (count > 0).then_some((updated, count))
            }
            Self::Tag { from, to } => rename_tags(source, from, to),
            Self::Property { from, to } => rename_property(source, from, to),
            Self::Heading(rename) => rename_heading(source, note, rename),
        };
        Ok(changed)
    }

    /// Words a finished run for the status line.
    #[must_use]
    pub fn describe(&self, files: usize, changes: usize) -> String {
        let notes = format!("{files} {}", if files == 1 { "note" } else { "notes" });
        match self {
            Self::Literal { .. } | Self::Regex { .. } => {
                if changes == 0 {
                    "No occurrences replaced".to_owned()
                } else {
                    format!(
                        "Replaced {changes} {} in {notes}",
                        if changes == 1 {
                            "occurrence"
                        } else {
                            "occurrences"
                        }
                    )
                }
            }
            Self::Tag { .. } => {
                if changes == 0 {
                    "No tags renamed".to_owned()
                } else {
                    format!(
                        "Renamed {changes} {} in {notes}",
                        if changes == 1 { "tag" } else { "tags" }
                    )
                }
            }
            Self::Property { .. } => {
                if changes == 0 {
                    "No properties renamed".to_owned()
                } else {
                    format!(
                        "Renamed {changes} {} in {notes}",
                        if changes == 1 {
                            "property"
                        } else {
                            "properties"
                        }
                    )
                }
            }
            Self::Heading(_) => {
                if changes == 0 {
                    "No heading references updated".to_owned()
                } else {
                    format!(
                        "Updated {changes} heading {} in {notes}",
                        if changes == 1 {
                            "reference"
                        } else {
                            "references"
                        }
                    )
                }
            }
        }
    }
}

/// Returns whether a link target written in `note` resolves to `target`.
fn resolves_to(
    index: &VaultIndex,
    written: &str,
    note: &crate::index::IndexedNote,
    target: &NoteId,
) -> bool {
    index
        .resolve_link_from(written, note.path())
        .and_then(|resolved| resolved.note_id().cloned())
        .is_some_and(|resolved| resolved == *target)
}

fn insert_lowercase(set: &mut BTreeSet<String>, value: &str) {
    let value = value.trim().to_lowercase();
    if !value.is_empty() {
        set.insert(value);
    }
}

fn push_candidate(candidates: &mut Vec<String>, value: &str) {
    let value = value.trim();
    if !value.is_empty() && !candidates.iter().any(|existing| existing == value) {
        candidates.push(value.to_owned());
    }
}

fn normalize_tag_name(raw: &str) -> Result<String, RefactorError> {
    let name = raw.trim().trim_start_matches('#').trim();
    let valid = !name.is_empty()
        && crate::markdown::tag_name_len(name) == name.len()
        && name.chars().any(|character| !character.is_ascii_digit());
    if valid {
        Ok(name.to_owned())
    } else {
        Err(RefactorError::InvalidName(format!(
            "`{raw}` is not a valid tag name"
        )))
    }
}

fn normalize_property_name(raw: &str, kind: &str) -> Result<String, RefactorError> {
    let name = raw.trim();
    if name.is_empty() || name.contains(['\n', '\r']) {
        Err(RefactorError::InvalidName(format!(
            "`{raw}` is not a valid {kind} name"
        )))
    } else {
        Ok(name.to_owned())
    }
}

// -------------------------------------------------------------------- tags

/// Returns the renamed tag, or `None` when `name` is not `from` or a nested
/// tag below it.
fn rename_tag_name(name: &str, from: &str, to: &str) -> Option<String> {
    let mut name_chars = name.char_indices();
    for expected in from.chars() {
        let (_, actual) = name_chars.next()?;
        if !same_char_ignore_case(actual, expected) {
            return None;
        }
    }
    let rest_start = name_chars.next().map_or(name.len(), |(index, _)| index);
    let rest = name.get(rest_start..)?;
    if rest.is_empty() {
        Some(to.to_owned())
    } else if rest.starts_with('/') {
        Some(format!("{to}{rest}"))
    } else {
        None
    }
}

fn same_char_ignore_case(left: char, right: char) -> bool {
    left == right || left.to_lowercase().eq(right.to_lowercase())
}

fn rename_frontmatter_tag(item: &str, from: &str, to: &str) -> Option<String> {
    let (hash, name) = item
        .strip_prefix('#')
        .map_or(("", item), |rest| ("#", rest));
    let renamed = rename_tag_name(name, from, to)?;
    let out = format!("{hash}{renamed}");
    (out != item).then_some(out)
}

fn rename_tag_list(items: &[String], from: &str, to: &str) -> Option<(Vec<String>, usize)> {
    let mut out = Vec::with_capacity(items.len());
    let mut count = 0_usize;
    for item in items {
        let value = rename_frontmatter_tag(item, from, to).map_or_else(
            || item.clone(),
            |name| {
                count = count.saturating_add(1);
                name
            },
        );
        if !out
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&value))
        {
            out.push(value);
        }
    }
    (count > 0).then_some((out, count))
}

fn rename_frontmatter_tags(source: &str, from: &str, to: &str) -> Option<(String, usize)> {
    let properties = properties::note_properties(source)?;
    let entry = properties.get("tags")?;
    let (value, count) = match &entry.value {
        Value::List(items) => {
            let (items, count) = rename_tag_list(items, from, to)?;
            (Value::List(items), count)
        }
        Value::Text(item) => {
            let renamed = rename_frontmatter_tag(item, from, to)?;
            (Value::Text(renamed), 1)
        }
        Value::Empty | Value::Number(_) | Value::Checkbox(_) | Value::Other(_) => return None,
    };
    let changes = [Change::Set {
        key: "tags".to_owned(),
        value,
    }];
    let edits = properties::plan(source, &properties, &changes)?;
    Some((properties::apply(source, &edits), count))
}

fn rename_tags(source: &str, from: &str, to: &str) -> Option<(String, usize)> {
    let mut text = source.to_owned();
    let mut count = 0_usize;
    if let Some((updated, renamed)) = rename_frontmatter_tags(&text, from, to) {
        text = updated;
        count = count.saturating_add(renamed);
    }
    let mut edits: BTreeMap<u32, Vec<LineEdit>> = BTreeMap::new();
    for tag in inline_tag_spans(&text) {
        let Some(renamed) = rename_tag_name(&tag.name, from, to) else {
            continue;
        };
        if renamed == tag.name {
            continue;
        }
        edits.entry(tag.line).or_default().push(LineEdit {
            span: tag.span,
            text: format!("#{renamed}"),
        });
    }
    if !edits.is_empty() {
        let renamed: usize = edits.values().map(Vec::len).sum();
        text = apply_line_edits(&text, edits)?;
        count = count.saturating_add(renamed);
    }
    (count > 0).then_some((text, count))
}

// -------------------------------------------------------------- properties

/// Combines the target's value with the old property's value.
///
/// Lists are unioned, a scalar meeting a list joins it, equal scalars stay
/// one, and two different scalars become a two-item list. Numbers keep their
/// written text. Nested mappings (`Value::Other`) are left alone by returning
/// `None`.
fn written_scalar(text: &str, entry: &properties::Property) -> Option<String> {
    let rest = text.get(entry.key_span.end..entry.span.end)?;
    let value = rest.strip_prefix(':')?.trim();
    let value = value.split(" #").next().unwrap_or(value).trim_end();
    (!value.is_empty() && !value.contains('\n')).then(|| value.to_owned())
}

fn entry_items(text: &str, entry: &properties::Property) -> Vec<String> {
    match (&entry.value, written_scalar(text, entry)) {
        (Value::Number(_), Some(written)) => vec![written],
        (value, _) => match value {
            Value::List(items) => items.clone(),
            Value::Empty => Vec::new(),
            other => vec![other.display()],
        },
    }
}

fn raw_entry_copy(
    text: &str,
    entry: &properties::Property,
    key: &str,
    newline: &str,
) -> Option<Value> {
    let raw = text.get(entry.span.clone())?;
    let start = entry.key_span.start.checked_sub(entry.span.start)?;
    let end = entry.key_span.end.checked_sub(entry.span.start)?;
    let mut out = raw.to_owned();
    out.replace_range(start..end, &properties::render_key(key));
    Some(Value::Other(
        out.replace("\r\n", "\n").replace('\n', newline),
    ))
}

fn raw_number_list(key: &str, items: &[String], newline: &str) -> Value {
    let mut out = format!("{}:", properties::render_key(key));
    for item in items {
        out.push_str(newline);
        out.push_str("  - ");
        out.push_str(item);
    }
    Value::Other(out)
}

fn merge_entries(
    source: &str,
    newline: &str,
    target_key: &str,
    target: &properties::Property,
    old: &properties::Property,
) -> Option<Value> {
    match (&target.value, &old.value) {
        (_, Value::Empty) => Some(target.value.clone()),
        (Value::Empty, _) => raw_entry_copy(source, old, target_key, newline),
        (Value::Other(_), _) | (_, Value::Other(_)) => None,
        (Value::List(_), _) | (_, Value::List(_)) => {
            let mut items = entry_items(source, target);
            for item in entry_items(source, old) {
                if !items.contains(&item) {
                    items.push(item);
                }
            }
            Some(Value::List(items))
        }
        (Value::Number(_), Value::Number(_)) => {
            let mut items = entry_items(source, target);
            for item in entry_items(source, old) {
                if !items.contains(&item) {
                    items.push(item);
                }
            }
            if items.len() == 1 {
                raw_entry_copy(source, target, target_key, newline)
            } else {
                Some(raw_number_list(target_key, &items, newline))
            }
        }
        (left, right) if left == right => Some(left.clone()),
        (left, right) => Some(Value::List(vec![left.display(), right.display()])),
    }
}

fn rename_property(source: &str, from: &str, to: &str) -> Option<(String, usize)> {
    let properties = properties::note_properties(source)?;
    let old = properties.get(from)?;
    let changes = match properties.get(to) {
        None => vec![Change::Rename {
            from: from.to_owned(),
            to: to.to_owned(),
        }],
        Some(target) => {
            let merged = merge_entries(source, &properties.newline, to, target, old)?;
            vec![
                Change::Remove {
                    key: from.to_owned(),
                },
                Change::Set {
                    key: to.to_owned(),
                    value: merged,
                },
            ]
        }
    };
    let edits = properties::plan(source, &properties, &changes)?;
    Some((properties::apply(source, &edits), 1))
}

// ---------------------------------------------------------------- headings

/// One replacement of a byte span inside a line.
struct LineEdit {
    span: LinkSpan,
    text: String,
}

/// Applies line edits, keyed by one-based line number.
///
/// Returns `None` when any span is out of bounds, splits a character, or
/// overlaps another edit, so a malformed span can never silently drop text.
fn apply_line_edits(source: &str, mut edits: BTreeMap<u32, Vec<LineEdit>>) -> Option<String> {
    let mut out = String::with_capacity(source.len());
    for (index, line) in source.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let number = u32::try_from(index).map_or(u32::MAX, |offset| offset.saturating_add(1));
        let Some(mut line_edits) = edits.remove(&number) else {
            out.push_str(line);
            continue;
        };
        let (bom, body) = if number == 1 {
            line.strip_prefix('\u{feff}')
                .map_or(("", line), |rest| ("\u{feff}", rest))
        } else {
            ("", line)
        };
        line_edits.sort_by_key(|edit| edit.span.start);
        let mut cursor = 0_usize;
        let mut rewritten = String::with_capacity(body.len());
        for edit in line_edits {
            let LinkSpan { start, end } = edit.span;
            if start < cursor || end <= start || end > body.len() {
                return None;
            }
            rewritten.push_str(body.get(cursor..start)?);
            rewritten.push_str(&edit.text);
            cursor = end;
        }
        rewritten.push_str(body.get(cursor..)?);
        out.push_str(bom);
        out.push_str(&rewritten);
    }
    Some(out)
}

/// Byte span of the heading's text within its line.
///
/// Handles ATX headings, with optional closing hashes, and setext heading text
/// lines. Returns `None` when the line holds no heading text.
fn heading_text_span(line: &str) -> Option<LinkSpan> {
    let trimmed_start = line.trim_start_matches([' ', '\t']);
    let indent = line.len().saturating_sub(trimmed_start.len());
    let hashes = trimmed_start
        .bytes()
        .take_while(|byte| *byte == b'#')
        .count();
    if (1..=6).contains(&hashes) && indent <= 3 {
        let rest = trimmed_start.get(hashes..)?;
        if rest.is_empty() {
            return None;
        }
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        let whitespace = rest
            .len()
            .saturating_sub(rest.trim_start_matches([' ', '\t']).len());
        let start = indent.saturating_add(hashes).saturating_add(whitespace);
        let body = line.get(start..)?;
        let without_cr = body.strip_suffix('\r').unwrap_or(body);
        let trimmed = without_cr.trim_end();
        let without_closing = trimmed.trim_end_matches('#');
        let text = if without_closing.len() == trimmed.len() {
            trimmed
        } else if without_closing.is_empty() || without_closing.ends_with([' ', '\t']) {
            without_closing.trim_end()
        } else {
            trimmed
        };
        if text.is_empty() {
            return None;
        }
        return Some(LinkSpan {
            start,
            end: start.saturating_add(text.len()),
        });
    }
    let without_cr = line.strip_suffix('\r').unwrap_or(line);
    let trimmed = without_cr.trim();
    if trimmed.is_empty() {
        return None;
    }
    let start = without_cr
        .len()
        .saturating_sub(without_cr.trim_start().len());
    Some(LinkSpan {
        start,
        end: start.saturating_add(trimmed.len()),
    })
}

/// Rewrites a wikilink's heading path, keeping its target, alias, table
/// escape, and embed marker.
fn replace_wikilink_heading(written: &str, new_heading: &str) -> Option<String> {
    let open = written.find("[[")?.saturating_add(2);
    let close = written.len().checked_sub(2)?;
    if close < open {
        return None;
    }
    let body = written.get(open..close)?;
    let (target_part, rest) = match body.find('|') {
        Some(pipe) => {
            let target_end = if body
                .get(..pipe)
                .is_some_and(|target| target.ends_with('\\'))
            {
                pipe.saturating_sub(1)
            } else {
                pipe
            };
            (body.get(..target_end)?, body.get(target_end..)?)
        }
        None => (body, ""),
    };
    let hash = target_part.find('#')?;
    let target = target_part.get(..hash)?;
    let prefix = written.get(..open)?;
    Some(format!("{prefix}{target}#{new_heading}{rest}]]"))
}

/// Replaces `from` in a heading path such as `Parent#Old`, returning `None`
/// when no segment matches.
fn rename_heading_path(path: &str, from: &str, to: &str) -> Option<String> {
    let mut replaced = false;
    let parts: Vec<&str> = path
        .split('#')
        .map(|part| {
            let trimmed = part.trim();
            if trimmed.eq_ignore_ascii_case(from) {
                replaced = true;
                to
            } else {
                trimmed
            }
        })
        .collect();
    replaced.then(|| parts.join("#"))
}

fn link_targets_note(note: &NoteId, rename: &HeadingRename, written: &str) -> bool {
    let written = written.trim();
    if written.is_empty() {
        return *note == rename.note;
    }
    let key = written.to_lowercase();
    rename.per_note.get(note).map_or_else(
        || rename.targets.contains(&key),
        |forms| forms.contains(&key),
    )
}

fn rename_heading(source: &str, note: &NoteId, rename: &HeadingRename) -> Option<(String, usize)> {
    let document = Document::parse(source, "");
    let lines: Vec<&str> = source.split('\n').collect();
    let bom_bytes = source
        .strip_prefix('\u{feff}')
        .map_or(0, |_| '\u{feff}'.len_utf8());
    let mut edits: BTreeMap<u32, Vec<LineEdit>> = BTreeMap::new();
    let mut count = 0_usize;

    if *note == rename.note {
        let heading = document
            .headings
            .iter()
            .find(|heading| heading.text.trim().eq_ignore_ascii_case(&rename.from));
        if let Some(heading) = heading {
            let line = heading.line;
            let body = lines
                .get(usize::try_from(line).ok()?.checked_sub(1)?)
                .copied()?;
            let body = if line == 1 {
                body.strip_prefix('\u{feff}').unwrap_or(body)
            } else {
                body
            };
            if let Some(span) = heading_text_span(body) {
                edits.entry(line).or_default().push(LineEdit {
                    span,
                    text: rename.to.clone(),
                });
                count = count.saturating_add(1);
            }
        }
    }

    for link in &document.links {
        if !link_targets_note(note, rename, &link.target) {
            continue;
        }
        let Some(heading) = link.heading.as_deref() else {
            continue;
        };
        if heading.trim_start().starts_with('^') {
            continue;
        }
        let Some(new_heading) = rename_heading_path(heading, &rename.from, &rename.to) else {
            continue;
        };
        let Some(line) = lines
            .get(usize::try_from(link.line).ok()?.checked_sub(1)?)
            .copied()
        else {
            continue;
        };
        let line_body = if link.line == 1 {
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        // Link spans on the first line include the BOM; line edits work on
        // the line without it.
        let shift = if link.line == 1 { bom_bytes } else { 0 };
        let span = LinkSpan {
            start: link.span.start.saturating_sub(shift),
            end: link.span.end.saturating_sub(shift),
        };
        let Some(written) = line_body.get(span.start..span.end) else {
            continue;
        };
        let Some(rewritten) = replace_wikilink_heading(written, &new_heading) else {
            continue;
        };
        if rewritten == written {
            continue;
        }
        edits.entry(link.line).or_default().push(LineEdit {
            span,
            text: rewritten,
        });
        count = count.saturating_add(1);
    }

    if edits.is_empty() {
        return None;
    }
    let updated = apply_line_edits(source, edits)?;
    (count > 0).then_some((updated, count))
}

#[cfg(test)]
mod tests {
    use super::{RefactorError, RefactorRule};
    use crate::index::{CaseSensitivity, VaultIndex};
    use crate::markdown::Document;
    use crate::note::{Note, NoteContent, NoteId, NotePath};

    fn apply(rule: &RefactorRule, source: &str) -> Option<(String, usize)> {
        let note = NoteId::new("note.md").expect("note id");
        rule.apply(&note, source).expect("rule applies")
    }

    fn insert(index: &mut VaultIndex, path: &str, source: &str) -> NoteId {
        let path = NotePath::parse(path).expect("path");
        let note = Note::new(path, NoteContent::new(source));
        let document = Document::parse(source, "note");
        index.upsert_note(&note, &document).expect("indexed");
        note.id().clone()
    }

    #[test]
    fn tags_are_renamed_inline_and_in_frontmatter_with_nested_children() {
        let rule = RefactorRule::tag("#project", "area").expect("rule");
        let source = "---\ntags:\n  - project\n  - project/sub\n  - other\n---\n#project and #Project/sub but #projects and `#project`.\n";
        let (text, count) = apply(&rule, source).expect("changed");
        assert_eq!(count, 4);
        assert_eq!(
            text,
            "---\ntags:\n  - area\n  - area/sub\n  - other\n---\n#area and #area/sub but #projects and `#project`.\n"
        );
    }

    #[test]
    fn merging_a_tag_into_an_existing_one_deduplicates() {
        let rule = RefactorRule::tag("old", "new").expect("rule");
        let source = "---\ntags: [old, new]\n---\n#old #new\n";
        let (text, count) = apply(&rule, source).expect("changed");
        assert_eq!(count, 2);
        assert_eq!(text, "---\ntags:\n  - new\n---\n#new #new\n");
    }

    #[test]
    fn frontmatter_tags_written_with_a_hash_are_renamed() {
        let rule = RefactorRule::tag("project", "area").expect("rule");
        let source = "---\ntags:\n  - \"#project\"\n  - \"#project/sub\"\n---\n";
        let (text, count) = apply(&rule, source).expect("changed");
        assert_eq!(count, 2);
        assert!(text.contains("#area"), "{text}");
        assert!(text.contains("#area/sub"), "{text}");
    }

    #[test]
    fn an_invalid_tag_name_is_refused() {
        assert!(matches!(
            RefactorRule::tag("", "x"),
            Err(RefactorError::InvalidName(_))
        ));
        assert!(matches!(
            RefactorRule::tag("a", "two words"),
            Err(RefactorError::InvalidName(_))
        ));
    }

    #[test]
    fn tags_after_a_leading_bom_are_renamed_in_place() {
        let rule = RefactorRule::tag("old", "new").expect("rule");
        let (text, count) = apply(&rule, "\u{feff}#old\n").expect("changed");
        assert_eq!(text, "\u{feff}#new\n");
        assert_eq!(count, 1);
    }

    #[test]
    fn a_property_is_renamed_and_its_value_keeps_its_bytes() {
        let rule = RefactorRule::property("topics", "tags").expect("rule");
        let source = "---\ntopics: [a, b]\ncount: 1\n---\nbody\n";
        let (text, count) = apply(&rule, source).expect("changed");
        assert_eq!(count, 1);
        assert_eq!(text, "---\ntags: [a, b]\ncount: 1\n---\nbody\n");
    }

    #[test]
    fn merging_properties_unions_lists_and_keeps_both_scalars() {
        let rule = RefactorRule::property("old", "new").expect("rule");
        let lists = "---\nnew: [a, b]\nold: [b, c]\n---\n";
        let (text, _) = apply(&rule, lists).expect("changed");
        assert_eq!(text, "---\nnew:\n  - a\n  - b\n  - c\n---\n");

        let scalars = "---\nnew: one\nold: two\n---\n";
        let (text, _) = apply(&rule, scalars).expect("changed");
        assert_eq!(text, "---\nnew:\n  - one\n  - two\n---\n");
    }

    #[test]
    fn merging_properties_keeps_numbers_as_written() {
        let rule = RefactorRule::property("v", "w").expect("rule");
        let (text, _) = apply(&rule, "---\nv: 1.10\nw:\n---\n").expect("changed");
        assert_eq!(text, "---\nw: 1.10\n---\n");

        let (text, _) = apply(
            &rule,
            "---\nv: 12345678901234567891\nw: 12345678901234567890\n---\n",
        )
        .expect("changed");
        assert_eq!(
            text,
            "---\nw:\n  - 12345678901234567890\n  - 12345678901234567891\n---\n"
        );
    }

    #[test]
    fn renaming_an_absent_property_changes_nothing() {
        let rule = RefactorRule::property("missing", "other").expect("rule");
        assert_eq!(apply(&rule, "---\ntitle: x\n---\n"), None);
    }

    #[test]
    fn a_nested_property_value_is_left_alone_when_merging() {
        let rule = RefactorRule::property("old", "new").expect("rule");
        let source = "---\nnew:\n  nested: 1\nold: x\n---\n";
        assert_eq!(apply(&rule, source), None);
    }

    #[test]
    fn regex_replace_expands_capture_groups_and_reports_errors() {
        let rule =
            RefactorRule::regex(r"(\w+)-(\d+)", "$2:$1", CaseSensitivity::Sensitive).expect("rule");
        let (text, count) = apply(&rule, "item-12 and other-3\n").expect("changed");
        assert_eq!(text, "12:item and 3:other\n");
        assert_eq!(count, 2);
        assert!(matches!(
            RefactorRule::regex("(", "", CaseSensitivity::Sensitive),
            Err(RefactorError::InvalidRegex(_))
        ));
    }

    #[test]
    fn renaming_a_heading_updates_the_heading_and_every_link_form() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "notes/Plan.md", "## Steps\nbody\n");
        insert(
            &mut index,
            "other.md",
            "See [[Plan#Steps]], [[notes/Plan#Steps|alias]], [[Plan#Other#Steps]], ![[Plan#Steps]], [[Plan#^block]], and [[Plan#Other]].\n",
        );
        let rule = RefactorRule::heading(&index, &target, "Steps", "Next steps").expect("rule");

        let (target_text, target_count) = rule
            .apply(&target, "## Steps\nSee [[#Steps]].\n")
            .expect("applies")
            .expect("changed");
        assert_eq!(target_text, "## Next steps\nSee [[#Next steps]].\n");
        assert_eq!(target_count, 2);

        let other = NoteId::new("other.md").expect("id");
        let (other_text, other_count) = rule
            .apply(
                &other,
                "See [[Plan#Steps]], [[notes/Plan#Steps|alias]], [[Plan#Other#Steps]], ![[Plan#Steps]], [[Plan#^block]], and [[Plan#Other]].\n",
            )
            .expect("applies")
            .expect("changed");
        assert_eq!(
            other_text,
            "See [[Plan#Next steps]], [[notes/Plan#Next steps|alias]], [[Plan#Other#Next steps]], ![[Plan#Next steps]], [[Plan#^block]], and [[Plan#Other]].\n"
        );
        assert_eq!(other_count, 4);
    }

    #[test]
    fn a_heading_name_that_would_corrupt_links_is_refused() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "Plan.md", "## Steps\n");
        for name in ["A | B", "C# tips", "a ]] b", "x^y", "a %% b", "line\nbreak"] {
            assert!(
                matches!(
                    RefactorRule::heading(&index, &target, "Steps", name),
                    Err(RefactorError::InvalidName(_))
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn renaming_a_heading_keeps_table_escaped_pipes_and_setext_headings() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "Old.md", "Title\n===\n");
        insert(&mut index, "src.md", "| [[Old#Title\\|Label]] |\n");
        let rule = RefactorRule::heading(&index, &target, "Title", "New Title").expect("rule");

        let (target_text, _) = rule
            .apply(&target, "Title\n===\n")
            .expect("applies")
            .expect("changed");
        assert_eq!(target_text, "New Title\n===\n");

        let src = NoteId::new("src.md").expect("id");
        let (src_text, _) = rule
            .apply(&src, "| [[Old#Title\\|Label]] |\n")
            .expect("applies")
            .expect("changed");
        assert_eq!(src_text, "| [[Old#New Title\\|Label]] |\n");
    }

    #[test]
    fn a_leading_bom_does_not_shift_heading_link_edits() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "Plan.md", "# Plan\n## Steps\n");
        insert(&mut index, "src.md", "\u{feff}See [[Plan#Steps]].\n");
        let rule = RefactorRule::heading(&index, &target, "Steps", "Next").expect("rule");
        let src = NoteId::new("src.md").expect("id");
        let (text, count) = rule
            .apply(&src, "\u{feff}See [[Plan#Steps]].\n")
            .expect("applies")
            .expect("changed");
        assert_eq!(text, "\u{feff}See [[Plan#Next]].\n");
        assert_eq!(count, 1);
    }

    #[test]
    fn duplicate_note_names_only_rewrite_links_that_resolve_to_the_target() {
        let mut index = VaultIndex::new();
        insert(&mut index, "a/Plan.md", "## Steps\n");
        let target = insert(&mut index, "b/Plan.md", "## Steps\n");
        insert(
            &mut index,
            "c/Note.md",
            "[[Plan#Steps]] and [[b/Plan#Steps]]\n",
        );
        let rule = RefactorRule::heading(&index, &target, "Steps", "Next").expect("rule");
        let note = NoteId::new("c/Note.md").expect("id");
        let (text, count) = rule
            .apply(&note, "[[Plan#Steps]] and [[b/Plan#Steps]]\n")
            .expect("applies")
            .expect("changed");
        assert_eq!(text, "[[Plan#Steps]] and [[b/Plan#Next]]\n");
        assert_eq!(count, 1);
    }

    #[test]
    fn status_wording_matches_the_rule_kind() {
        let literal = RefactorRule::literal("a", "b", CaseSensitivity::Sensitive);
        assert_eq!(literal.describe(1, 1), "Replaced 1 occurrence in 1 note");
        assert_eq!(literal.describe(0, 0), "No occurrences replaced");
        let tag = RefactorRule::tag("a", "b").expect("rule");
        assert_eq!(tag.describe(2, 3), "Renamed 3 tags in 2 notes");
        let property = RefactorRule::property("a", "b").expect("rule");
        assert_eq!(property.describe(1, 1), "Renamed 1 property in 1 note");
    }
}
