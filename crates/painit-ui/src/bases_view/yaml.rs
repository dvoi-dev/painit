use super::*;
use painit_core::frontmatter::Frontmatter;

pub(super) fn write_note_property(
    files: &VaultFiles,
    note: &Path,
    property: &str,
    kind: CellKind,
    text: &str,
) -> Result<(), String> {
    if property.contains('.') {
        return write_nested_property(files, note, property, kind, text);
    }
    let source = std::fs::read_to_string(note)
        .map_err(|error| format!("could not read {}: {error}", note.display()))?;
    let existing = note_properties(&source);
    let current = existing
        .as_ref()
        .and_then(|properties| existing_property(properties, property))
        .map(|entry| &entry.value);
    let value = edited_value(current, kind, property, text)?;
    let updated = set_top_value(&source, property, &value);
    if updated == source {
        return Ok(());
    }
    files.replace(note, updated.as_bytes())
}

/// Writes several properties of one note in a single read and one replace, so
/// a paste or a Delete over a row changes that note atomically.
pub(super) fn write_note_properties(
    files: &VaultFiles,
    note: &Path,
    values: &[(String, SelectionValue)],
) -> Result<(), String> {
    if values.is_empty() {
        return Ok(());
    }
    let source = std::fs::read_to_string(note)
        .map_err(|error| format!("could not read {}: {error}", note.display()))?;
    let mut updated = source.clone();
    for (property, value) in values {
        let value = composer_value(value);
        updated = set_note_value(&updated, property, &value)?;
    }
    if updated == source {
        return Ok(());
    }
    files.replace(note, updated.as_bytes())
}

fn composer_value(value: &SelectionValue) -> PropertyValue {
    match value {
        SelectionValue::Text(text) => PropertyValue::Text(text.clone()),
        SelectionValue::Number(number) => PropertyValue::Number(*number),
        SelectionValue::Checkbox(checked) => PropertyValue::Checkbox(*checked),
        SelectionValue::List(items) => PropertyValue::List(items.clone()),
        SelectionValue::Empty => PropertyValue::Empty,
        SelectionValue::Other(text) => PropertyValue::Other(text.clone()),
    }
}

fn set_note_value(source: &str, property: &str, value: &PropertyValue) -> Result<String, String> {
    if property.contains('.') {
        set_nested_value(source, property, value)
    } else {
        Ok(set_top_value(source, property, value))
    }
}

fn set_top_value(source: &str, property: &str, value: &PropertyValue) -> String {
    match note_properties(source) {
        Some(existing) => {
            let key = existing_property(&existing, property)
                .map_or_else(|| property.to_owned(), |entry| entry.key.clone());
            let changes = [Change::Set {
                key,
                value: value.clone(),
            }];
            match plan(source, &existing, &changes) {
                Some(edits) => apply(source, &edits),
                None => source.to_owned(),
            }
        }
        None => {
            let newline = newline_of(source);
            let entry = properties::render_entry(property, value, newline);
            with_new_block(source, &format!("{entry}{newline}"))
        }
    }
}

/// The note's own entry for `property`: exact match first, then ASCII
/// case-insensitive, as property lookup in the query engine works.
fn existing_property<'a>(
    properties: &'a painit_core::composer::properties::Properties,
    property: &str,
) -> Option<&'a painit_core::composer::properties::Property> {
    properties.get(property).or_else(|| {
        properties
            .entries
            .iter()
            .find(|entry| entry.key.eq_ignore_ascii_case(property))
    })
}

/// `segments` resolved to the keys the note already spells, per level, so a
/// dotted write updates `Meta.Status` for `meta.status` instead of adding a
/// second key beside it.
fn resolve_segments(yaml: &str, segments: &[String]) -> Vec<String> {
    let lines = split_lines(yaml);
    let entries = yaml_entries(yaml, &lines);
    let mut resolved: Vec<String> = Vec::with_capacity(segments.len());
    for (depth, segment) in segments.iter().enumerate() {
        let found = entries.iter().find_map(|entry| {
            if entry.path.len() <= depth {
                return None;
            }
            let prefix_matches = entry
                .path
                .iter()
                .zip(&resolved)
                .all(|(existing, wanted)| existing.eq_ignore_ascii_case(wanted));
            if !prefix_matches {
                return None;
            }
            entry.path[depth]
                .eq_ignore_ascii_case(segment)
                .then(|| entry.path[depth].clone())
        });
        resolved.push(found.unwrap_or_else(|| segment.clone()));
    }
    resolved
}

fn set_nested_value(source: &str, property: &str, value: &PropertyValue) -> Result<String, String> {
    let segments = property_segments(property)?;
    set_nested_segments(source, &segments, value)
}

fn property_segments(property: &str) -> Result<Vec<String>, String> {
    let segments: Vec<String> = property
        .split('.')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    if segments.is_empty() {
        return Err(format!("{property} is not a property path"));
    }
    Ok(segments)
}

fn set_nested_segments(
    source: &str,
    segments: &[String],
    value: &PropertyValue,
) -> Result<String, String> {
    let scalar = nested_scalar(value);
    let updated = match note_properties(source) {
        Some(existing) => {
            let yaml = &source[existing.yaml.clone()];
            let resolved = resolve_segments(yaml, segments);
            let yaml = replace_nested_block(yaml, &resolved, &scalar)?;
            let mut out = String::with_capacity(source.len() + yaml.len());
            out.push_str(&source[..existing.yaml.start]);
            out.push_str(&yaml);
            out.push_str(&source[existing.yaml.end..]);
            out
        }
        None => {
            let block = nested_block(segments, &scalar, 0).replace('\n', newline_of(source));
            with_new_block(source, &block)
        }
    };
    let resolved = resolve_segments(
        note_properties(source)
            .as_ref()
            .and_then(|properties| source.get(properties.yaml.clone()))
            .unwrap_or(""),
        segments,
    );
    verify_nested_edit(source, &updated, &resolved, &scalar)?;
    Ok(updated)
}

/// Refuses an edit unless it changes the properties in exactly the one leaf, so
/// that a YAML shape the line editor misreads is never written.
fn verify_nested_edit(
    before: &str,
    after: &str,
    segments: &[String],
    scalar: &str,
) -> Result<(), String> {
    let refuse = || {
        format!(
            "{} cannot be edited here. Edit it in the note.",
            segments.join(".")
        )
    };
    let leaf = frontmatter(&format!("---\nvalue: {scalar}\n---\n"))
        .metadata
        .remove("value")
        .ok_or_else(refuse)?;
    let mut expected = frontmatter(before);
    let (first, rest) = segments.split_first().ok_or_else(refuse)?;
    let mut slot = expected
        .metadata
        .entry(first.clone())
        .or_insert(MetadataValue::Null);
    for segment in rest {
        if *slot == MetadataValue::Null {
            *slot = MetadataValue::Mapping(std::collections::BTreeMap::new());
        }
        let MetadataValue::Mapping(entries) = slot else {
            return Err(refuse());
        };
        slot = entries
            .entry(segment.clone())
            .or_insert(MetadataValue::Null);
    }
    *slot = leaf;
    if frontmatter(after) == expected {
        Ok(())
    } else {
        Err(refuse())
    }
}

fn frontmatter(source: &str) -> Frontmatter {
    Document::parse(source, "").frontmatter
}

/// One line of a YAML block, without its newline.
struct Line<'a> {
    start: usize,
    next_start: usize,
    indent: usize,
    content: &'a str,
}

impl Line<'_> {
    const fn end(&self) -> usize {
        self.start + self.indent + self.content.len()
    }

    fn is_blank(&self) -> bool {
        self.content.trim().is_empty()
    }

    fn is_comment(&self) -> bool {
        self.content.starts_with('#')
    }

    fn is_significant(&self) -> bool {
        !self.is_blank() && !self.is_comment()
    }
}

/// What follows a key.
enum Shape {
    /// Nothing: replacing `start..end` with a space and a scalar fills it.
    Empty { start: usize, end: usize },
    /// A nested mapping.
    Mapping,
    /// A scalar or a sequence, on the key's line, below it, or both.
    Value {
        start: usize,
        end: usize,
        /// The value starts below the key, so a replacement needs a space.
        below: bool,
        /// A comment on the key's line that the replaced range covers.
        comment: String,
        /// Comment lines sit inside the value and a replacement would lose them.
        holds_comments: bool,
    },
}

struct Entry {
    path: Vec<String>,
    indent: usize,
    /// Index of the first line after the key and, for a value, the value.
    next_line: usize,
    line: usize,
    shape: Shape,
}

fn split_lines(yaml: &str) -> Vec<Line<'_>> {
    let mut offset = 0;
    yaml.split_inclusive('\n')
        .map(|raw| {
            let line = raw.trim_end_matches(['\n', '\r']);
            let content = line.trim_start_matches(' ');
            let entry = Line {
                start: offset,
                next_start: offset + raw.len(),
                indent: line.len() - content.len(),
                content,
            };
            offset += raw.len();
            entry
        })
        .collect()
}

/// The keys of the block in order. Lines that belong to a scalar or a sequence
/// are never read as keys.
fn yaml_entries(yaml: &str, lines: &[Line<'_>]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut at = 0;
    while let Some(line) = lines.get(at) {
        let key = line
            .is_significant()
            .then(|| parse_yaml_key(line.content))
            .flatten();
        let Some((key, colon)) = key else {
            at += 1;
            continue;
        };
        while stack.last().is_some_and(|(level, _)| *level >= line.indent) {
            stack.pop();
        }
        let mut path: Vec<String> = stack.iter().map(|(_, key)| key.clone()).collect();
        path.push(key.clone());
        let after_colon = line.start + line.indent + colon + 1;
        let (shape, next_line) = value_shape(yaml, lines, at, after_colon);
        entries.push(Entry {
            path,
            indent: line.indent,
            next_line,
            line: at,
            shape,
        });
        stack.push((line.indent, key));
        at = next_line;
    }
    entries
}

fn value_shape(yaml: &str, lines: &[Line<'_>], at: usize, after_colon: usize) -> (Shape, usize) {
    let line = &lines[at];
    let after = &yaml[after_colon..line.end()];
    let rest = after.trim_start();
    let value_start = line.end() - rest.len();
    let inline = !rest.is_empty() && !rest.starts_with('#');
    let block = inline && rest.starts_with(['|', '>']);
    // Lines below the key that can belong to it. A sequence may sit at the
    // key's own indentation.
    let owned = lines[at + 1..]
        .iter()
        .take_while(|next| {
            next.is_blank()
                || next.indent > line.indent
                || (!inline
                    && next.indent == line.indent
                    && (next.content == "-" || next.content.starts_with("- ")))
                || (!block && next.is_comment())
        })
        .count();
    let below = &lines[at + 1..at + 1 + owned];
    if !inline {
        let Some(first) = below.iter().find(|next| next.is_significant()) else {
            let end = if rest.is_empty() {
                line.end()
            } else {
                after_colon
            };
            return (
                Shape::Empty {
                    start: after_colon,
                    end,
                },
                at + 1,
            );
        };
        let sequence = first.content == "-" || first.content.starts_with("- ");
        if !sequence && parse_yaml_key(first.content).is_some() {
            return (Shape::Mapping, at + 1);
        }
    }
    // The number of lines below the key that the value reaches over. Every
    // non-blank line of a block scalar is content, `#` included.
    let content_indent = below.iter().find(|next| !next.is_blank()).map(|l| l.indent);
    let taken = if block {
        let body = below
            .iter()
            .take_while(|next| next.is_blank() || Some(next.indent) >= content_indent)
            .count();
        below[..body]
            .iter()
            .rposition(|next| !next.is_blank())
            .map_or(0, |last| last + 1)
    } else {
        below
            .iter()
            .rposition(Line::is_significant)
            .map_or(0, |last| last + 1)
    };
    let last_end = below[..taken].last().map_or_else(|| line.end(), Line::end);
    let holds_comments = !block && below[..taken].iter().any(Line::is_comment);
    let (start, end, comment) = if block {
        let comment = comment_start(rest).map_or("", |index| &rest[index..]);
        (value_start, last_end, comment)
    } else if inline {
        let value = &yaml[value_start..last_end];
        let end = comment_start(value).unwrap_or(value.len());
        (value_start, value_start + value[..end].trim_end().len(), "")
    } else {
        (after_colon, last_end, rest)
    };
    let comment = if comment.is_empty() {
        String::new()
    } else {
        format!(" {}", comment.trim_end())
    };
    (
        Shape::Value {
            start,
            end,
            below: !inline,
            comment,
            holds_comments,
        },
        at + 1 + taken,
    )
}

/// Where a trailing comment of `value` begins. Quotes hide a `#` only in a
/// value that opens with one or with a flow collection.
fn comment_start(value: &str) -> Option<usize> {
    if value.starts_with(['"', '\'', '[', '{']) {
        return comment_index(value);
    }
    value
        .match_indices('#')
        .map(|(index, _)| index)
        .find(|&index| index == 0 || value[..index].ends_with([' ', '\t', '\n']))
}

fn parse_yaml_key(content: &str) -> Option<(String, usize)> {
    if content.starts_with('-') {
        return None;
    }
    if content.starts_with('"') || content.starts_with('\'') {
        let quote = content.chars().next()?;
        let mut escaped = false;
        let mut close = None;
        for (index, character) in content.char_indices().skip(1) {
            if escaped {
                escaped = false;
                continue;
            }
            if quote == '"' && character == '\\' {
                escaped = true;
                continue;
            }
            if character == quote {
                close = Some(index);
                break;
            }
        }
        let close = close?;
        let rest = &content[close + 1..];
        let colon = close + 1 + rest.find(':')?;
        let raw = &content[..=close];
        return Some((unquote_yaml_key(raw), colon));
    }
    for (index, character) in content.char_indices() {
        if character != ':' {
            continue;
        }
        let next = content[index + 1..].chars().next();
        if next.is_none() || next == Some(' ') || next == Some('\t') {
            let key = content[..index].trim();
            if key.is_empty() {
                return None;
            }
            return Some((unquote_yaml_key(key), index));
        }
    }
    None
}

fn unquote_yaml_key(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        return raw[1..raw.len() - 1]
            .replace("\\\\", "\\")
            .replace("\\\"", "\"");
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return raw[1..raw.len() - 1].replace("''", "'");
    }
    raw.to_owned()
}

fn comment_index(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if active == '"' && character == '\\' {
                escaped = true;
            } else if character == active {
                quote = None;
            }
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == '#'
            && (index == 0 || text[..index].ends_with(' ') || text[..index].ends_with('\t'))
        {
            return Some(index);
        }
    }
    None
}

fn nested_block(segments: &[String], scalar: &str, indent: usize) -> String {
    let mut out = String::new();
    for (index, segment) in segments.iter().enumerate() {
        let level = indent + index * 2;
        out.push_str(&" ".repeat(level));
        out.push_str(&properties::render_key(segment));
        if index + 1 == segments.len() && !scalar.is_empty() {
            out.push_str(": ");
            out.push_str(scalar);
        } else {
            out.push(':');
        }
        out.push('\n');
    }
    out
}

pub(super) fn replace_nested_block(
    yaml: &str,
    segments: &[String],
    scalar: &str,
) -> Result<String, String> {
    let lines = split_lines(yaml);
    let entries = yaml_entries(yaml, &lines);
    let name = || segments.join(".");
    if let Some(entry) = entries.iter().find(|entry| entry.path == segments) {
        let (start, end, text) = match &entry.shape {
            Shape::Mapping => return Err(format!("{} already holds nested values", name())),
            Shape::Empty { .. } if scalar.is_empty() => return Ok(yaml.to_owned()),
            Shape::Empty { start, end } => (*start, *end, format!(" {scalar}")),
            Shape::Value {
                holds_comments: true,
                ..
            } => {
                return Err(format!(
                    "{} has comments inside its value. Edit it in the note.",
                    name()
                ));
            }
            Shape::Value {
                start,
                end,
                below,
                comment,
                ..
            } => {
                let space = if *below && !scalar.is_empty() {
                    " "
                } else {
                    ""
                };
                (*start, *end, format!("{space}{scalar}{comment}"))
            }
        };
        let mut out = String::with_capacity(yaml.len() + text.len());
        out.push_str(&yaml[..start]);
        out.push_str(&text);
        out.push_str(&yaml[end..]);
        return Ok(out);
    }
    let parent = entries
        .iter()
        .filter(|entry| entry.path.len() < segments.len() && segments.starts_with(&entry.path))
        .max_by_key(|entry| entry.path.len());
    let (insert_at, indent, rest) = if let Some(parent) = parent {
        if matches!(parent.shape, Shape::Value { .. }) {
            return Err(format!(
                "{} is not a mapping in this note",
                parent.path.join(".")
            ));
        }
        let mut insert = lines[parent.line].next_start;
        let mut child_indent = None;
        let mut at = parent.next_line;
        while let Some(line) = lines.get(at) {
            if !line.is_significant() {
                at += 1;
                continue;
            }
            if line.indent <= parent.indent {
                break;
            }
            child_indent.get_or_insert(line.indent);
            // A key's value may run over further lines; step over all of it.
            at = entries
                .iter()
                .find(|entry| entry.line == at)
                .map_or(at + 1, |entry| entry.next_line);
            insert = lines[at - 1].next_start;
        }
        (
            insert,
            child_indent.unwrap_or(parent.indent + 2),
            &segments[parent.path.len()..],
        )
    } else {
        (yaml.len(), 0, segments)
    };
    if rest.is_empty() {
        return Err("empty nested property path".to_owned());
    }
    let block = nested_block(rest, scalar, indent).replace('\n', newline_of(yaml));
    let mut out = String::with_capacity(yaml.len() + block.len() + 1);
    out.push_str(&yaml[..insert_at]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(newline_of(yaml));
    }
    out.push_str(&block);
    out.push_str(&yaml[insert_at..]);
    Ok(out)
}

fn nested_scalar(value: &PropertyValue) -> String {
    match value {
        PropertyValue::Text(text) | PropertyValue::Other(text) => properties::render_scalar(text),
        PropertyValue::Number(_) | PropertyValue::Checkbox(_) => value.display(),
        PropertyValue::Empty => String::new(),
        PropertyValue::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| flow_item(item))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// A scalar inside `[..]`, where commas and brackets also need quoting.
fn flow_item(item: &str) -> String {
    let scalar = properties::render_scalar(item);
    if scalar.starts_with('"') || !scalar.contains([',', '[', ']', '{', '}']) {
        return scalar;
    }
    format!("\"{}\"", scalar.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Writes a dotted property such as `meta.status` through the nested mapping
/// it names.
///
/// Only the leaf's value bytes change: comments, key order, quoting elsewhere,
/// and the note body stay byte-for-byte identical. Missing keys are inserted
/// with two-space indentation at the end of the deepest existing parent.
fn write_nested_property(
    files: &VaultFiles,
    note: &Path,
    property: &str,
    kind: CellKind,
    text: &str,
) -> Result<(), String> {
    let source = std::fs::read_to_string(note)
        .map_err(|error| format!("could not read {}: {error}", note.display()))?;
    let segments = property_segments(property)?;
    let value = match note_properties(&source) {
        Some(existing) => {
            let yaml = &source[existing.yaml.clone()];
            let resolved = resolve_segments(yaml, &segments);
            let current = nested_value(yaml, &resolved);
            edited_value(current.as_ref(), kind, property, text)?
        }
        None => edited_value(None, kind, property, text)?,
    };
    let updated = set_nested_segments(&source, &segments, &value)?;
    if updated == source {
        return Ok(());
    }
    files.replace(note, updated.as_bytes())
}

fn newline_of(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// `source` with a properties block holding `entries` in front of its body,
/// behind the byte order mark when the file has one.
pub(super) fn with_new_block(source: &str, entries: &str) -> String {
    let newline = newline_of(source);
    let (bom, body) = source
        .strip_prefix('\u{feff}')
        .map_or(("", source), |body| ("\u{feff}", body));
    format!("{bom}---{newline}{entries}---{newline}{body}")
}

/// The list the nested property `segments` holds now; other shapes are `None`,
/// as [`edited_value`] treats them alike.
pub(super) fn nested_value(yaml: &str, segments: &[String]) -> Option<PropertyValue> {
    let metadata = frontmatter(&format!("---\n{yaml}\n---\n")).metadata;
    let (first, rest) = segments.split_first()?;
    let mut value = metadata.get(first)?;
    for segment in rest {
        let MetadataValue::Mapping(entries) = value else {
            return None;
        };
        value = entries.get(segment)?;
    }
    let MetadataValue::Sequence(items) = value else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            MetadataValue::String(text) => Some(text.clone()),
            MetadataValue::Integer(number) => Some(number.to_string()),
            MetadataValue::Float(number) => Some(number.to_string()),
            MetadataValue::Bool(flag) => Some(flag.to_string()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(PropertyValue::List)
}

/// The value `text` stands for, given what the property holds now. A list
/// stays a list.
pub(super) fn edited_value(
    current: Option<&PropertyValue>,
    kind: CellKind,
    property: &str,
    text: &str,
) -> Result<PropertyValue, String> {
    let Some(PropertyValue::List(items)) = current else {
        return Ok(property_value(kind, property, text));
    };
    if items.iter().any(|item| item.contains(',')) {
        return Err(format!(
            "An entry in {property} contains a comma. Edit this list in the note."
        ));
    }
    Ok(PropertyValue::List(
        text.split(',')
            .map(|item| item.trim().to_owned())
            .filter(|item| !item.is_empty())
            .collect(),
    ))
}

pub(super) fn property_value(kind: CellKind, property: &str, text: &str) -> PropertyValue {
    match kind {
        CellKind::Checkbox => PropertyValue::Checkbox(text.trim().eq_ignore_ascii_case("true")),
        CellKind::Number => text.trim().parse::<f64>().map_or_else(
            |_| PropertyValue::Text(text.to_owned()),
            PropertyValue::Number,
        ),
        CellKind::Text => {
            if text.trim().is_empty() {
                PropertyValue::Empty
            } else if matches!(property, "tags" | "aliases")
                && text.contains(',')
                && !text.contains('\n')
            {
                PropertyValue::List(
                    text.split(',')
                        .map(|item| item.trim().trim_start_matches('#').to_owned())
                        .filter(|item| !item.is_empty())
                        .collect(),
                )
            } else {
                PropertyValue::Text(text.to_owned())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(yaml: &str, property: &str, value: &str) -> Result<String, String> {
        let source = format!("---\n{yaml}---\nbody\n");
        let value = if value.is_empty() {
            PropertyValue::Empty
        } else {
            PropertyValue::Text(value.to_owned())
        };
        set_nested_value(&source, property, &value)
    }

    fn assert_edit(yaml: &str, property: &str, value: &str, expected: &str) {
        assert_eq!(
            edit(yaml, property, value),
            Ok(format!("---\n{expected}---\nbody\n")),
            "{yaml:?}"
        );
    }

    #[test]
    fn a_cleared_leaf_takes_a_value_again() {
        assert_edit(
            "meta:\n  status: todo\n",
            "meta.status",
            "",
            "meta:\n  status: \n",
        );
        assert_edit(
            "meta:\n  status: \nx: 1\n",
            "meta.status",
            "done",
            "meta:\n  status: done\nx: 1\n",
        );
        assert_edit(
            "meta:\n  status: # why\n",
            "meta.status",
            "done",
            "meta:\n  status: done # why\n",
        );
    }

    #[test]
    fn a_block_scalar_is_replaced_whole() {
        for header in ["|-", "|", ">", ">+", "|2"] {
            let yaml = format!("meta:\n  desc: {header}\n    old\n\n    # text\n  n: 1\n");
            assert_edit(&yaml, "meta.desc", "new", "meta:\n  desc: new\n  n: 1\n");
        }
        assert_edit(
            "meta:\n  desc: |- # c\n    old\n# after\n",
            "meta.desc",
            "new",
            "meta:\n  desc: new # c\n# after\n",
        );
    }

    #[test]
    fn continuation_lines_go_with_their_value() {
        assert_edit(
            "meta:\n  desc: old\n    and more\n  n: 1\n",
            "meta.desc",
            "new",
            "meta:\n  desc: new\n  n: 1\n",
        );
        assert_edit(
            "meta:\n  \"desc\": \"old: # x\n    more: y\" # c\n",
            "meta.desc",
            "new",
            "meta:\n  \"desc\": new # c\n",
        );
        assert_edit(
            "meta:\n  desc:\n    old\n    more\nn: 1\n",
            "meta.desc",
            "new",
            "meta:\n  desc: new\nn: 1\n",
        );
        assert_edit(
            "meta:\n  who:\n  - a\n  - b\n  n: 1\n",
            "meta.who",
            "c",
            "meta:\n  who: c\n  n: 1\n",
        );
    }

    #[test]
    fn keys_inside_a_value_are_not_keys() {
        assert_edit(
            "meta:\n  desc: |\n    status: no\n  status: todo\n",
            "meta.status",
            "done",
            "meta:\n  desc: |\n    status: no\n  status: done\n",
        );
        assert_edit(
            "meta:\n  items:\n    - status: no\n",
            "meta.status",
            "done",
            "meta:\n  items:\n    - status: no\n  status: done\n",
        );
    }

    #[test]
    fn a_new_key_follows_its_siblings_indentation_and_newline() {
        assert_edit(
            "meta:\n    a: |\n        x\n        # y\n# tail\nz: 1\n",
            "meta.b",
            "v",
            "meta:\n    a: |\n        x\n        # y\n    b: v\n# tail\nz: 1\n",
        );
        let out = set_nested_value(
            "---\r\nmeta:\r\n  a: 1\r\n---\r\n",
            "meta.b",
            &PropertyValue::Text("v".to_owned()),
        );
        assert_eq!(
            out.as_deref(),
            Ok("---\r\nmeta:\r\n  a: 1\r\n  b: v\r\n---\r\n")
        );
    }

    #[test]
    fn a_list_with_commas_and_brackets_stays_a_list() {
        let items = vec!["a, b".to_owned(), "c]".to_owned()];
        let out = set_nested_value(
            "---\nmeta:\n  l: []\n---\n",
            "meta.l",
            &PropertyValue::List(items.clone()),
        )
        .expect("edit");
        let yaml = &out["---\n".len()..out.len() - "---\n".len()];
        assert_eq!(
            nested_value(yaml, &["meta".to_owned(), "l".to_owned()]),
            Some(PropertyValue::List(items))
        );
    }

    #[test]
    fn top_level_write_uses_the_existing_key_casing() {
        let source = "---\nStatus: todo\nother: 1\n---\nbody\n";
        let updated = set_top_value(
            source,
            "status",
            &PropertyValue::Text("done".to_owned()),
        );
        assert_eq!(updated, "---\nStatus: done\nother: 1\n---\nbody\n");
    }

    #[test]
    fn nested_write_uses_the_existing_key_casing() {
        assert_edit(
            "Meta:\n  Status: todo\n",
            "meta.status",
            "done",
            "Meta:\n  Status: done\n",
        );
        assert_edit(
            "Meta:\n  Status: todo\n",
            "META.STATUS",
            "done",
            "Meta:\n  Status: done\n",
        );
    }

    #[test]
    fn an_edit_that_would_damage_the_properties_is_refused() {
        for (yaml, property) in [
            ("meta:\n  who:\n    # keep\n    - a\n", "meta.who"),
            ("meta:\n  sub:\n    a: 1\n", "meta.sub"),
            ("meta: {a: 1}\n", "meta.b"),
            ("meta:\n  a: &x 1\nother: *x\n", "meta.a"),
            ("meta: [\n", "meta.a"),
        ] {
            assert!(edit(yaml, property, "v").is_err(), "{yaml:?}");
        }
    }
}
