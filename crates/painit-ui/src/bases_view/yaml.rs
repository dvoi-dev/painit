use super::*;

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
        .and_then(|properties| properties.get(property))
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
            let changes = [Change::Set {
                key: property.to_owned(),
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
    match note_properties(source) {
        Some(existing) => {
            let yaml = &source[existing.yaml.clone()];
            let yaml = replace_nested_block(yaml, segments, &scalar)?;
            let mut out = String::with_capacity(source.len() + yaml.len());
            out.push_str(&source[..existing.yaml.start]);
            out.push_str(&yaml);
            out.push_str(&source[existing.yaml.end..]);
            Ok(out)
        }
        None => {
            let block = nested_block(segments, &scalar, 0).replace('\n', newline_of(source));
            Ok(with_new_block(source, &block))
        }
    }
}

/// One parsed key line of a YAML mapping block.
struct YamlLine {
    /// Byte just past this line's newline, where a following line starts.
    next_start: usize,
    indent: usize,
    key: Option<String>,
    path: Vec<String>,
    has_value: bool,
    value_start: usize,
    value_end: usize,
}

fn yaml_lines(yaml: &str) -> Vec<YamlLine> {
    let mut lines = Vec::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut offset = 0;
    for raw in yaml.split_inclusive('\n') {
        let next_start = offset + raw.len();
        let line_start = offset;
        let line = raw.trim_end_matches(['\n', '\r']);
        let line_end = line_start + line.len();
        let indent = line.len() - line.trim_start_matches(' ').len();
        let content = &line[indent..];
        let mut entry = YamlLine {
            next_start,
            indent,
            key: None,
            path: Vec::new(),
            has_value: false,
            value_start: line_end,
            value_end: line_end,
        };
        if !content.is_empty() && !content.starts_with('#') && content != "---" {
            if let Some((key, colon)) = parse_yaml_key(content) {
                while stack.last().is_some_and(|(level, _)| *level >= indent) {
                    stack.pop();
                }
                let mut path: Vec<String> = stack.iter().map(|(_, key)| key.clone()).collect();
                path.push(key.clone());
                let after = &content[colon + 1..];
                let leading = after.len() - after.trim_start().len();
                let value_start = line_start + indent + colon + 1 + leading;
                let rest = &yaml[value_start..line_end];
                let has_value = !rest.trim().is_empty() && !rest.trim_start().starts_with('#');
                let value_end = if has_value {
                    let end = comment_index(rest).unwrap_or(rest.len());
                    value_start + rest[..end].trim_end().len()
                } else {
                    value_start
                };
                entry = YamlLine {
                    next_start,
                    indent,
                    key: Some(key.clone()),
                    path,
                    has_value,
                    value_start,
                    value_end,
                };
                stack.push((indent, key));
            }
        }
        lines.push(entry);
        offset = next_start;
    }
    lines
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
    let lines = yaml_lines(yaml);
    if let Some(line) = lines.iter().find(|line| line.path == segments) {
        if !line.has_value {
            return Err(format!(
                "{} already holds nested values",
                segments.join(".")
            ));
        }
        let mut out = String::with_capacity(yaml.len() + scalar.len());
        out.push_str(&yaml[..line.value_start]);
        out.push_str(scalar);
        out.push_str(&yaml[line.value_end..]);
        return Ok(out);
    }
    let mut best: Option<(usize, &YamlLine, usize)> = None;
    for (index, line) in lines.iter().enumerate() {
        if line.key.is_none() || line.path.len() >= segments.len() {
            continue;
        }
        if segments.starts_with(&line.path) {
            let deeper = best.is_none_or(|(_, _, length)| line.path.len() > length);
            if deeper {
                best = Some((index, line, line.path.len()));
            }
        }
    }
    let (insert_at, indent, rest) = if let Some((index, line, length)) = best {
        if line.has_value {
            return Err(format!(
                "{} is not a mapping in this note",
                line.path.join(".")
            ));
        }
        let mut insert = line.next_start;
        for later in lines.iter().skip(index + 1) {
            if later.key.is_some() && later.indent <= line.indent {
                break;
            }
            insert = later.next_start;
        }
        (insert, line.indent + 2, &segments[length..])
    } else {
        (yaml.len(), 0, segments)
    };
    if rest.is_empty() {
        return Err("empty nested property path".to_owned());
    }
    let block = nested_block(rest, scalar, indent);
    let mut out = String::with_capacity(yaml.len() + block.len() + 1);
    out.push_str(&yaml[..insert_at]);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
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
                .map(|item| properties::render_scalar(item))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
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
            let current = nested_value(yaml, &segments);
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

/// The value the nested property `segments` has now.
pub(super) fn nested_value(yaml: &str, segments: &[String]) -> Option<PropertyValue> {
    let lines = yaml_lines(yaml);
    let line = lines.iter().find(|line| line.path == segments)?;
    let raw = yaml.get(line.value_start..line.value_end)?;
    note_properties(&format!("---\nvalue: {raw}\n---\n"))?
        .get("value")
        .map(|entry| entry.value.clone())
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
