//! Frontmatter properties: a typed value model and surgical edits to the YAML
//! block, used by the note composer.
//!
//! Rewriting the whole properties block whenever anything in it changes would
//! delete YAML comments, turn flow sequences into block sequences, and drop
//! blank lines inside the block. This module does not rewrite the block:
//! [`plan`] returns byte ranges covering only the entries that actually
//! change, so comments, flow lists, blank lines, indentation, and quoting
//! elsewhere in the block keep their bytes.
//!
//! The form written here is the canonical form, which is idempotent
//! under the serializer, so a vault edited in both apps converges instead of
//! ping-ponging.

use std::ops::Range;

use serde_yaml_ng::Value as Yaml;
use serde_yaml_ng::from_str as parse_yaml;

use crate::frontmatter::split_document;

/// A property value, in the shapes the properties UI can edit. Anything else
/// (a nested mapping, a sequence of mappings) stays [`Value::Other`] and is
/// kept as written.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A scalar string.
    Text(String),
    /// A number.
    Number(f64),
    /// `true` or `false`.
    Checkbox(bool),
    /// A list of scalars.
    List(Vec<String>),
    /// `key:` with no value, or an explicit `null`.
    Empty,
    /// Not editable; the entry's YAML text as written.
    Other(String),
}

impl Value {
    /// Returns the value as the single-line text an editable field shows. A
    /// list joins with `, `; [`Value::Other`] gives its YAML back.
    #[must_use]
    pub fn display(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Number(number) => format_number(*number),
            Self::Checkbox(checked) => checked.to_string(),
            Self::List(items) => items.join(", "),
            Self::Empty => String::new(),
            Self::Other(text) => text.trim().to_owned(),
        }
    }
}

/// Formats an integer-valued number without a fractional part, and anything
/// else as the shortest round-tripping decimal.
fn format_number(number: f64) -> String {
    if number == 0.0 {
        "0".to_owned()
    } else {
        format!("{number}")
    }
}

/// One top-level entry of the properties block, with the byte ranges that let
/// an edit replace it without touching anything else. Offsets are relative to
/// the start of the file, not of the YAML text.
#[derive(Debug, Clone, PartialEq)]
pub struct Property {
    /// The property's key, unquoted.
    pub key: String,
    /// The property's value.
    pub value: Value,
    /// The whole entry: the key through the last line of its value, with no
    /// trailing newline and no trailing blank or comment lines.
    pub span: Range<usize>,
    /// Just the key token, so a rename keeps the entry in place.
    pub key_span: Range<usize>,
}

/// The properties block of a note: its entries in file order, and the ranges
/// of the block itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    /// Top-level entries in file order.
    pub entries: Vec<Property>,
    /// The whole block including both fence lines and the newline after the
    /// closing fence.
    pub block: Range<usize>,
    /// The YAML between the fences, excluding both fence lines.
    pub yaml: Range<usize>,
    /// `\r\n` when the block's lines end that way, else `\n`.
    pub newline: String,
}

impl Properties {
    /// Returns the entry for `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Property> {
        self.entries.iter().find(|property| property.key == key)
    }
}

/// Returns the note's frontmatter block, `None` when it has none.
#[must_use]
pub fn note_properties(text: &str) -> Option<Properties> {
    let split = split_document(text);
    split.frontmatter?;
    let bom = split.bom_bytes;
    let body_start = text.len().checked_sub(split.body.len())?;
    let before_close = text.get(..body_start)?.trim_end_matches('\n');
    let close_start = before_close
        .rfind('\n')
        .map_or(bom, |index| index.saturating_add(1));
    let yaml_start = text
        .get(bom..)?
        .find('\n')
        .map_or(bom, |index| bom.saturating_add(index).saturating_add(1));
    Some(parse(text, yaml_start..close_start, bom..body_start))
}

/// Parses the properties block of `text`.
///
/// `yaml_range` is the range of the YAML between the fences and `block_range`
/// the whole block, as [`crate::frontmatter::split_document`] reports them.
#[must_use]
#[allow(
    clippy::indexing_slicing,
    reason = "both ranges come from the block's own fence scan"
)]
pub fn parse(text: &str, yaml_range: Range<usize>, block_range: Range<usize>) -> Properties {
    let newline = if text[block_range.clone()].contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    Properties {
        entries: parse_entries(&text[yaml_range.clone()], yaml_range.start),
        block: block_range,
        yaml: yaml_range,
        newline: newline.to_owned(),
    }
}

/// Splits the YAML text into top-level entries. A new entry starts on an
/// unindented line that is not blank, a comment, a document marker, or a
/// sequence item; everything indented, blank, or part of a block scalar
/// belongs to the entry above it.
#[allow(
    clippy::indexing_slicing,
    reason = "scan positions come from find() and are always char boundaries"
)]
fn parse_entries(yaml: &str, base: usize) -> Vec<Property> {
    let mut starts: Vec<(usize, Range<usize>, String)> = Vec::new();
    let mut at = 0;
    while at < yaml.len() {
        let end = yaml[at..].find('\n').map_or(yaml.len(), |index| at + index);
        let line = yaml[at..end].trim_end_matches('\r');
        if !line.starts_with([' ', '\t'])
            && !line.trim().is_empty()
            && !line.starts_with('#')
            && let Some((key, key_range)) = scan_key(line)
        {
            starts.push((at, at + key_range.start..at + key_range.end, key));
        }
        at = end.saturating_add(1);
    }
    let mut out = Vec::with_capacity(starts.len());
    for (index, (start, key_range, key)) in starts.iter().enumerate() {
        let next = starts
            .get(index + 1)
            .map_or(yaml.len(), |(start, _, _)| *start);
        let entry_end = entry_end(yaml, *start, next);
        out.push(Property {
            key: key.clone(),
            value: read_value(&yaml[*start..entry_end], key),
            span: base + start..base + entry_end,
            key_span: base + key_range.start..base + key_range.end,
        });
    }
    out
}

/// Returns the key of a top-level `key:` line and its range within the line.
fn scan_key(line: &str) -> Option<(String, Range<usize>)> {
    if line.starts_with("---") || line.starts_with("...") || line.starts_with("- ") {
        return None;
    }
    let bytes = line.as_bytes();
    let raw_end = match bytes.first().copied() {
        Some(quote @ (b'"' | b'\'')) => quoted_key_end(line, quote)?,
        _ => match line.find(": ") {
            Some(index) => index,
            None if line.ends_with(':') => line.len().saturating_sub(1),
            None => return None,
        },
    };
    let key = unquote(line.get(..raw_end)?.trim_end());
    if key.is_empty() {
        None
    } else {
        Some((key, 0..raw_end))
    }
}

/// Returns the index of the colon after a quoted key.
#[allow(
    clippy::indexing_slicing,
    reason = "the loop checks every index against the line length"
)]
fn quoted_key_end(line: &str, quote: u8) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' && quote == b'"' {
            index = index.saturating_add(2);
            continue;
        }
        if bytes[index] == quote {
            index = index.saturating_add(1);
            break;
        }
        index = index.saturating_add(1);
    }
    if bytes.get(index).copied()? == b':' {
        Some(index)
    } else {
        None
    }
}

/// Strips one layer of YAML quoting from a key.
fn unquote(value: &str) -> String {
    let bytes = value.as_bytes();
    if let (Some(&first), Some(&last)) = (bytes.first(), bytes.last())
        && first == last
        && (first == b'"' || first == b'\'')
    {
        let inner = value.get(1..value.len() - 1).unwrap_or_default();
        return if first == b'"' {
            inner.replace("\\\"", "\"").replace("\\\\", "\\")
        } else {
            inner.replace("''", "'")
        };
    }
    value.to_owned()
}

/// Shrinks `[start, next)` to the entry itself: the trailing newline and any
/// blank or comment lines after the value belong to the block, not the entry.
#[allow(
    clippy::indexing_slicing,
    reason = "the loop keeps end on line boundaries inside the YAML range"
)]
fn entry_end(yaml: &str, start: usize, next: usize) -> usize {
    let mut end = next;
    loop {
        let body = &yaml[start..end];
        let trimmed = body.trim_end_matches(['\n', '\r']);
        if trimmed.len() < body.len() {
            end = start + trimmed.len();
            continue;
        }
        let Some(last_line_start) = body.rfind('\n') else {
            return end;
        };
        let last = &yaml[start + last_line_start + 1..end];
        if last.trim().is_empty() || last.trim_start().starts_with('#') {
            end = start + last_line_start;
        } else {
            return end;
        }
    }
}

/// Interprets one entry's YAML text as a value.
fn read_value(entry: &str, key: &str) -> Value {
    let parsed: Yaml = match parse_yaml(entry) {
        Ok(value) => value,
        Err(_) => return Value::Other(entry.to_owned()),
    };
    let Yaml::Mapping(map) = parsed else {
        return Value::Other(entry.to_owned());
    };
    map.iter()
        .find(|(candidate, _)| matches!(candidate, Yaml::String(name) if name == key))
        .map_or_else(
            || Value::Other(entry.to_owned()),
            |(_, value)| from_yaml(value, entry),
        )
}

/// Splits a simple list entry into its items as written, without reading
/// quotes or nesting. Only good for looking up plain items.
fn written_items(entry: &str) -> Vec<&str> {
    let flow = entry
        .split_once('[')
        .filter(|(key, _)| !key.contains('\n'))
        .and_then(|(_, rest)| rest.rsplit_once(']'));
    if let Some((items, _)) = flow {
        return items.split(',').map(str::trim).collect();
    }
    entry
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("- "))
        .map(|item| item.split(" #").next().unwrap_or(item).trim())
        .collect()
}

fn from_yaml(value: &Yaml, entry: &str) -> Value {
    match value {
        Yaml::Null => Value::Empty,
        Yaml::Bool(checked) => Value::Checkbox(*checked),
        Yaml::Number(number) => number
            .as_f64()
            .map_or_else(|| Value::Other(entry.to_owned()), Value::Number),
        Yaml::String(text) => Value::Text(text.clone()),
        Yaml::Sequence(items) => {
            let mut out = Vec::with_capacity(items.len());
            let written = written_items(entry);
            for (index, item) in items.iter().enumerate() {
                match item {
                    Yaml::String(text) => out.push(text.clone()),
                    // The parsed number turns `1.10` into `1.1`.
                    Yaml::Number(number) => out.push(
                        written
                            .get(index)
                            .filter(|text| {
                                written.len() == items.len()
                                    && parse_yaml(text).ok() == Some(item.clone())
                            })
                            .map_or_else(|| number.to_string(), |text| (*text).to_owned()),
                    ),
                    Yaml::Bool(checked) => out.push(checked.to_string()),
                    _ => return Value::Other(entry.to_owned()),
                }
            }
            Value::List(out)
        }
        _ => Value::Other(entry.to_owned()),
    }
}

// ---------------------------------------------------------------- rendering

/// Renders `key: value` in canonical form, with `newline` between lines
/// and no trailing newline.
#[must_use]
pub fn render_entry(key: &str, value: &Value, newline: &str) -> String {
    let key = render_key(key);
    match value {
        Value::Empty => format!("{key}:"),
        Value::Number(number) => format!("{key}: {}", format_number(*number)),
        Value::Checkbox(checked) => format!("{key}: {checked}"),
        Value::Text(text) if text.contains('\n') => {
            let mut out = format!("{key}: |-");
            for line in text.split('\n') {
                out.push_str(newline);
                out.push_str("  ");
                out.push_str(line.trim_end_matches('\r'));
            }
            out
        }
        Value::Text(text) => format!("{key}: {}", render_scalar(text)),
        Value::List(items) if items.is_empty() => format!("{key}: []"),
        Value::List(items) => {
            let mut out = format!("{key}:");
            for item in items {
                out.push_str(newline);
                out.push_str("  - ");
                out.push_str(&render_scalar(item));
            }
            out
        }
        Value::Other(text) => text.trim_end_matches(['\n', '\r']).to_owned(),
    }
}

/// Returns a key quoted only where YAML needs it.
#[must_use]
pub fn render_key(key: &str) -> String {
    if key.is_empty()
        || key.trim() != key
        || key.contains(": ")
        || key.contains(" #")
        || key.contains(['\t', '\n', '\r'])
        || key.ends_with(':')
        || key.starts_with([
            '#', '-', '?', '&', '*', '!', '|', '>', '%', '@', '`', '[', ']', '{', '}', '"', '\'',
            ',',
        ])
    {
        quote(key)
    } else {
        key.to_owned()
    }
}

/// Returns a scalar plain where YAML allows it and double quoted otherwise.
#[must_use]
pub fn render_scalar(value: &str) -> String {
    if needs_quotes(value) {
        quote(value)
    } else {
        value.to_owned()
    }
}

fn needs_quotes(value: &str) -> bool {
    if value.is_empty() || value.trim() != value {
        return true;
    }
    if value.contains('\n') || value.contains(": ") || value.ends_with(':') {
        return true;
    }
    if value.contains(" #") {
        return true;
    }
    if value.starts_with([
        '#', '&', '*', '!', '|', '>', '%', '@', '`', '\'', '"', '[', ']', '{', '}', ',',
    ]) {
        return true;
    }
    if value == "-" || value.starts_with("- ") {
        return true;
    }
    value.parse::<f64>().is_ok()
        || matches!(
            value,
            "true" | "false" | "True" | "False" | "TRUE" | "FALSE" | "null" | "Null" | "NULL" | "~"
        )
}

fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

// ------------------------------------------------------------------- edits

/// A byte range of the file to replace with `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Inclusive start byte.
    pub start: usize,
    /// Exclusive end byte.
    pub end: usize,
    /// Replacement text.
    pub text: String,
}

/// What to do to one property.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Replace the value of an existing key, or add the property after the
    /// last entry when the key is new.
    Set {
        /// Property key.
        key: String,
        /// New value.
        value: Value,
    },
    /// Rename a key, keeping the entry where it is.
    Rename {
        /// Existing key.
        from: String,
        /// New key.
        to: String,
    },
    /// Remove a property. Removing the last one removes the block.
    Remove {
        /// Property key.
        key: String,
    },
}

/// Plans `changes` against the block `props` describes, over the file `text`.
/// Returns the edits in file order, or `None` when nothing would change.
#[must_use]
#[allow(
    clippy::indexing_slicing,
    reason = "edit spans come from the parsed block's own entry ranges"
)]
pub fn plan(text: &str, props: &Properties, changes: &[Change]) -> Option<Vec<Edit>> {
    let newline = props.newline.as_str();
    let removes: Vec<&str> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Remove { key } if props.get(key).is_some() => Some(key.as_str()),
            _ => None,
        })
        .collect();
    let adds = changes
        .iter()
        .any(|change| matches!(change, Change::Set { key, .. } if props.get(key).is_none()));
    let all_gone = !props.entries.is_empty()
        && props
            .entries
            .iter()
            .all(|property| removes.contains(&property.key.as_str()))
        && !adds;
    if all_gone {
        return Some(vec![Edit {
            start: props.block.start,
            end: props.block.end,
            text: String::new(),
        }]);
    }

    let kept_last = props
        .entries
        .iter()
        .rfind(|property| !removes.contains(&property.key.as_str()));
    let append_at = kept_last.map_or(props.yaml.start, |property| property.span.end);
    let mut edits: Vec<Edit> = Vec::new();
    for change in changes {
        match change {
            Change::Set { key, value } => match props.get(key) {
                Some(existing) if existing.value == *value => {}
                Some(existing) => edits.push(Edit {
                    start: existing.span.start,
                    end: existing.span.end,
                    text: render_entry(key, value, newline),
                }),
                None => {
                    let entry = render_entry(key, value, newline);
                    let text = match kept_last {
                        Some(_) => format!("{newline}{entry}"),
                        None => format!("{entry}{newline}"),
                    };
                    edits.push(Edit {
                        start: append_at,
                        end: append_at,
                        text,
                    });
                }
            },
            Change::Rename { from, to } => {
                // A second entry with the same key is invalid YAML.
                let taken =
                    to != from && props.get(to).is_some() && !removes.contains(&to.as_str());
                if let Some(existing) = props.get(from).filter(|_| !taken) {
                    edits.push(Edit {
                        start: existing.key_span.start,
                        end: existing.key_span.end,
                        text: render_key(to),
                    });
                }
            }
            Change::Remove { key } => {
                if let Some(existing) = props.get(key) {
                    let mut end = existing.span.end;
                    if text[end..].starts_with("\r\n") {
                        end = end.saturating_add(2);
                    } else if text[end..].starts_with('\n') {
                        end = end.saturating_add(1);
                    }
                    edits.push(Edit {
                        start: existing.span.start,
                        end,
                        text: String::new(),
                    });
                }
            }
        }
    }
    edits.sort_by_key(|edit| (edit.start, edit.end));
    edits.retain(|edit| text.get(edit.start..edit.end) != Some(edit.text.as_str()));
    if edits.is_empty() { None } else { Some(edits) }
}

/// Applies planned edits to `text`.
#[must_use]
#[allow(
    clippy::indexing_slicing,
    reason = "edits are sorted non-overlapping ranges from plan()"
)]
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut at = 0;
    for edit in edits {
        if edit.start < at {
            continue;
        }
        out.push_str(&text[at..edit.start]);
        out.push_str(&edit.text);
        at = edit.end;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index ranges on their own fixed fixtures"
)]
mod tests {
    use super::{Change, Value, apply, note_properties, plan, render_entry, render_scalar};

    #[test]
    fn renaming_onto_an_existing_key_is_refused() {
        let text = "---\ntags: [a]\ntopics: [b]\n---\n";
        let props = note_properties(text).expect("frontmatter");
        let rename = Change::Rename {
            from: "topics".into(),
            to: "tags".into(),
        };
        assert_eq!(plan(text, &props, std::slice::from_ref(&rename)), None);
        let replace = [Change::Remove { key: "tags".into() }, rename];
        let edits = plan(text, &props, &replace).expect("the target is removed");
        assert_eq!(apply(text, &edits), "---\ntags: [b]\n---\n");
    }

    #[test]
    fn parses_entries_in_file_order_with_spans() {
        let text = "---\ntitle: Hi\ncount: 3\n---\nbody\n";
        let properties = note_properties(text).expect("frontmatter");
        assert_eq!(properties.entries.len(), 2);
        assert_eq!(properties.entries[0].key, "title");
        assert_eq!(properties.entries[0].value, Value::Text("Hi".into()));
        assert_eq!(&text[properties.entries[0].span.clone()], "title: Hi");
        assert_eq!(properties.entries[1].value, Value::Number(3.0));
        assert_eq!(&text[properties.entries[1].key_span.clone()], "count");
    }

    #[test]
    fn every_value_shape_round_trips() {
        let text = concat!(
            "---\n",
            "plain: hello\n",
            "quoted: \"hello\"\n",
            "num: 42\n",
            "flag: true\n",
            "nul: null\n",
            "flow: [a, b]\n",
            "block:\n  - a\n  - b\n",
            "---\n",
        );
        let properties = note_properties(text).expect("frontmatter");
        let values: Vec<_> = properties
            .entries
            .iter()
            .map(|property| property.value.clone())
            .collect();
        assert_eq!(
            values,
            vec![
                Value::Text("hello".into()),
                Value::Text("hello".into()),
                Value::Number(42.0),
                Value::Checkbox(true),
                Value::Empty,
                Value::List(vec!["a".into(), "b".into()]),
                Value::List(vec!["a".into(), "b".into()]),
            ]
        );
    }

    #[test]
    fn a_changed_value_replaces_only_its_entry() {
        let text = "---\ntitle: Hi\n# keep me\ncount: 3\n---\nbody\n";
        let properties = note_properties(text).expect("frontmatter");
        let edits = plan(
            text,
            &properties,
            &[Change::Set {
                key: "count".into(),
                value: Value::Number(4.0),
            }],
        )
        .expect("a change");
        assert_eq!(
            apply(text, &edits),
            "---\ntitle: Hi\n# keep me\ncount: 4\n---\nbody\n"
        );
    }

    #[test]
    fn an_unchanged_value_is_left_exactly_as_written() {
        let text = "---\ntags: [a, b]\n---\nbody\n";
        let properties = note_properties(text).expect("frontmatter");
        let edits = plan(
            text,
            &properties,
            &[Change::Set {
                key: "tags".into(),
                value: Value::List(vec!["a".into(), "b".into()]),
            }],
        );
        assert!(edits.is_none());
    }

    #[test]
    fn a_new_key_goes_after_the_last_entry_and_removal_takes_the_fences() {
        let text = "---\na: 1\n---\nbody\n";
        let properties = note_properties(text).expect("frontmatter");
        let edits = plan(
            text,
            &properties,
            &[Change::Set {
                key: "b".into(),
                value: Value::Text("two".into()),
            }],
        )
        .expect("a change");
        assert_eq!(apply(text, &edits), "---\na: 1\nb: two\n---\nbody\n");
        let edits =
            plan(text, &properties, &[Change::Remove { key: "a".into() }]).expect("a change");
        assert_eq!(apply(text, &edits), "body\n");
    }

    #[test]
    fn scalars_are_quoted_only_where_yaml_needs_it() {
        assert_eq!(render_scalar("hello"), "hello");
        assert_eq!(render_scalar("42"), "\"42\"");
        assert_eq!(render_scalar("a: b"), "\"a: b\"");
        assert_eq!(render_entry("k", &Value::Empty, "\n"), "k:");
        assert_eq!(
            render_entry("k", &Value::List(vec!["x".into(), "y".into()]), "\n"),
            "k:\n  - x\n  - y"
        );
    }

    #[test]
    fn keys_are_quoted_when_yaml_needs_it() {
        use super::render_key;
        for key in ["@type", "a #b", "%x", "|x", ">x", "`x", "a\tb"] {
            let source = format!("---\ntitle: t\n{}: v\n---\n", render_key(key));
            let document = crate::markdown::Document::parse(&source, "n");
            assert_eq!(document.frontmatter.title.as_deref(), Some("t"), "{key:?}");
            assert!(
                document.frontmatter.metadata.contains_key(key),
                "{key:?} missing in {source:?}"
            );
        }
    }

    #[test]
    fn numbers_in_a_list_keep_their_text() {
        for source in [
            "---\nversions: [1.10, 2.0, x]\n---\n",
            "---\nversions:\n  - 1.10 # old\n  - 2.0\n  - x\n---\n",
        ] {
            let parsed = note_properties(source).expect("properties");
            assert_eq!(
                parsed.get("versions").map(|entry| &entry.value),
                Some(&Value::List(vec!["1.10".into(), "2.0".into(), "x".into()]))
            );
        }
    }
}
