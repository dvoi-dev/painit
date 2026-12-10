//! YAML frontmatter extraction and typing.
//!
//! Frontmatter is optional. When present it is typed into [`Frontmatter`];
//! malformed YAML is reported as [`ParseError::InvalidFrontmatter`] so the
//! Markdown parser can degrade gracefully instead of rejecting an editable note.

use std::collections::{BTreeMap, BTreeSet};

use serde_yaml_ng::Value;

use crate::error::ParseError;

/// Maximum nesting depth retained for arbitrary frontmatter metadata.
const MAX_METADATA_DEPTH: u32 = 32;

/// Typed frontmatter fields plus arbitrary nested metadata.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frontmatter {
    /// Explicit note title from the `title` key.
    pub title: Option<String>,
    /// Alternative names used by `[[wikilink]]` autocomplete and resolution.
    pub aliases: Vec<String>,
    /// Tags declared in YAML, stored without the leading `#`.
    pub tags: Vec<String>,
    /// Every key not reserved by the typed fields above.
    pub metadata: BTreeMap<String, MetadataValue>,
}

impl Frontmatter {
    /// Returns whether the frontmatter carries no title, aliases, tags, or metadata.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.aliases.is_empty()
            && self.tags.is_empty()
            && self.metadata.is_empty()
    }
}

/// A YAML value retained from arbitrary frontmatter metadata.
#[derive(Debug, Clone, PartialEq)]
pub enum MetadataValue {
    /// YAML `null` or an absent value.
    Null,
    /// Boolean scalar.
    Bool(bool),
    /// Signed integer scalar that fits in `i64`.
    Integer(i64),
    /// Floating-point scalar.
    Float(f64),
    /// String scalar.
    String(String),
    /// Ordered YAML sequence.
    Sequence(Vec<Self>),
    /// YAML mapping with stringified keys.
    Mapping(BTreeMap<String, Self>),
}

/// Result of splitting a note into optional frontmatter and Markdown body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitDocument<'a> {
    /// Raw YAML between the opening and closing delimiters, when present.
    pub frontmatter: Option<&'a str>,
    /// Markdown body that starts after the closing delimiter (or the full note).
    pub body: &'a str,
    /// One-based line number where [`Self::body`] starts.
    pub body_first_line: u32,
    /// Whether an opening delimiter existed without a closing delimiter.
    pub unterminated: bool,
    /// Byte length of a stripped leading UTF-8 BOM (`0` or `3`).
    ///
    /// [`Self::body`] never contains the BOM. Consumers that recompute byte
    /// offsets against the original source must add this value to spans found
    /// on the first body line.
    pub bom_bytes: usize,
}

/// Splits a note into optional frontmatter and body.
///
/// The opening delimiter must be the first non-BOM line of the note and consist
/// of exactly `---` after trimming trailing whitespace. A closing `---` or `...`
/// line terminates the block. When no closing delimiter is found, the whole note
/// is returned as the body and [`SplitDocument::unterminated`] is set so callers
/// can emit a non-fatal warning while keeping the note editable.
#[must_use]
pub fn split_document(source: &str) -> SplitDocument<'_> {
    let (bom_bytes, source) = source
        .strip_prefix('\u{feff}')
        .map_or((0, source), |rest| ('\u{feff}'.len_utf8(), rest));

    let mut lines = source.split_inclusive('\n');
    let Some(first_line) = lines.next() else {
        return SplitDocument {
            frontmatter: None,
            body: source,
            body_first_line: 1,
            unterminated: false,
            bom_bytes,
        };
    };
    if first_line.trim_end() != "---" {
        return SplitDocument {
            frontmatter: None,
            body: source,
            body_first_line: 1,
            unterminated: false,
            bom_bytes,
        };
    }

    let yaml_start = first_line.len();
    let mut offset = yaml_start;
    let mut line_number = 2_u32;
    for line in lines {
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            let frontmatter = source.get(yaml_start..offset).unwrap_or("");
            let body = source
                .get(offset.saturating_add(line.len())..)
                .unwrap_or("");
            return SplitDocument {
                frontmatter: Some(frontmatter),
                body,
                body_first_line: line_number.saturating_add(1),
                unterminated: false,
                bom_bytes,
            };
        }
        offset = offset.saturating_add(line.len());
        line_number = line_number.saturating_add(1);
    }

    SplitDocument {
        frontmatter: None,
        body: source,
        body_first_line: 1,
        unterminated: true,
        bom_bytes,
    }
}

/// Parses a YAML frontmatter block into typed fields.
///
/// # Errors
///
/// Returns [`ParseError::InvalidFrontmatter`] when the YAML is malformed or the
/// document root is not a mapping. Callers that must keep the note editable
/// should catch this error, emit a warning, and continue with default
/// frontmatter.
pub fn parse_yaml(yaml: &str) -> Result<Frontmatter, ParseError> {
    if yaml.trim().is_empty() {
        return Ok(Frontmatter::default());
    }

    let value: Value =
        serde_yaml_ng::from_str(yaml).map_err(|error| ParseError::InvalidFrontmatter {
            message: error.to_string(),
        })?;

    let Value::Mapping(mapping) = value else {
        if value.is_null() {
            return Ok(Frontmatter::default());
        }
        return Err(ParseError::InvalidFrontmatter {
            message: "frontmatter root must be a YAML mapping".to_owned(),
        });
    };

    let mut frontmatter = Frontmatter::default();
    let mut seen_aliases = BTreeSet::new();
    let mut seen_tags = BTreeSet::new();

    for (key, value) in &mapping {
        let Some(key_name) = key.as_str() else {
            frontmatter
                .metadata
                .insert(render_key(key), convert_value(value, 0));
            continue;
        };
        match key_name {
            "title" => {
                frontmatter.title = scalar_string(value)
                    .map(|title| title.trim().to_owned())
                    .filter(|title| !title.is_empty());
            }
            "aliases" => {
                for alias in string_list(value) {
                    let alias = alias.trim().to_owned();
                    if !alias.is_empty() && seen_aliases.insert(alias.to_lowercase()) {
                        frontmatter.aliases.push(alias);
                    }
                }
            }
            "tags" => {
                for tag in string_list(value) {
                    let tag = tag.trim().trim_start_matches('#').trim().to_owned();
                    if !tag.is_empty() && seen_tags.insert(tag.to_lowercase()) {
                        frontmatter.tags.push(tag);
                    }
                }
            }
            _ => {
                frontmatter
                    .metadata
                    .insert(key_name.to_owned(), convert_value(value, 0));
            }
        }
    }

    Ok(frontmatter)
}

/// Extracts string items from a scalar or sequence YAML value.
///
/// Non-string scalars are coerced so `tags: [2024, true]` keeps both entries
/// and `title: 2024` yields `"2024"`. Nulls and non-scalar values are skipped.
fn string_list(value: &Value) -> Vec<String> {
    match value {
        Value::Sequence(values) => values.iter().filter_map(scalar_string).collect(),
        _ => scalar_string(value).into_iter().collect(),
    }
}

/// Renders a YAML scalar as a string.
fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        Value::Bool(value) => Some(value.to_string()),
        Value::Null | Value::Sequence(_) | Value::Mapping(_) | Value::Tagged(_) => None,
    }
}

/// Renders a non-string YAML mapping key deterministically.
fn render_key(key: &Value) -> String {
    key.as_str()
        .map_or_else(|| format!("{key:?}"), ToOwned::to_owned)
}

/// Converts a YAML value into retained metadata, guarding against pathological
/// nesting depth.
fn convert_value(value: &Value, depth: u32) -> MetadataValue {
    if depth >= MAX_METADATA_DEPTH {
        return MetadataValue::Null;
    }
    match value {
        Value::Null => MetadataValue::Null,
        Value::Bool(value) => MetadataValue::Bool(*value),
        Value::Number(number) => match (number.as_i64(), number.as_f64()) {
            (Some(integer), _) => MetadataValue::Integer(integer),
            (None, Some(float)) => MetadataValue::Float(float),
            (None, None) => MetadataValue::String(number.to_string()),
        },
        Value::String(value) => MetadataValue::String(value.clone()),
        Value::Sequence(values) => MetadataValue::Sequence(
            values
                .iter()
                .map(|value| convert_value(value, depth.saturating_add(1)))
                .collect(),
        ),
        Value::Mapping(mapping) => MetadataValue::Mapping(
            mapping
                .iter()
                .map(|(key, value)| {
                    (
                        render_key(key),
                        convert_value(value, depth.saturating_add(1)),
                    )
                })
                .collect(),
        ),
        Value::Tagged(tagged) => convert_value(&tagged.value, depth),
    }
}

#[cfg(test)]
mod tests {
    use super::{MetadataValue, parse_yaml, split_document};
    use crate::error::ParseError;

    #[test]
    fn documents_without_frontmatter_are_returned_whole() {
        let split = split_document("# Title\n\nBody\n");
        assert!(split.frontmatter.is_none());
        assert_eq!(split.body, "# Title\n\nBody\n");
        assert_eq!(split.body_first_line, 1);
        assert!(!split.unterminated);
    }

    #[test]
    fn frontmatter_is_split_and_body_line_is_reported() {
        let source = "---\ntitle: Hello\n---\n# Heading\n";
        let split = split_document(source);
        assert_eq!(split.frontmatter, Some("title: Hello\n"));
        assert_eq!(split.body, "# Heading\n");
        assert_eq!(split.body_first_line, 4);
    }

    #[test]
    fn unterminated_frontmatter_keeps_the_note_readable() {
        let split = split_document("---\ntitle: Hello\n# Heading\n");
        assert!(split.frontmatter.is_none());
        assert!(split.unterminated);
        assert_eq!(split.body, "---\ntitle: Hello\n# Heading\n");
    }

    #[test]
    fn indented_delimiter_does_not_start_frontmatter() {
        let split = split_document("  ---\ntitle: Hello\n  ---\nBody\n");
        assert!(split.frontmatter.is_none());
        assert!(!split.unterminated);
        assert_eq!(split.body, "  ---\ntitle: Hello\n  ---\nBody\n");
    }

    #[test]
    fn crlf_and_bom_are_tolerated() {
        let split = split_document("\u{feff}---\r\ntitle: CRLF\r\n---\r\nBody\r\n");
        assert_eq!(split.frontmatter, Some("title: CRLF\r\n"));
        assert_eq!(split.body, "Body\r\n");
        assert_eq!(split.body_first_line, 4);
        assert_eq!(split.bom_bytes, 3);
    }

    #[test]
    fn bom_bytes_are_reported_for_every_document_shape() {
        let plain = split_document("\u{feff}# Title\n");
        assert_eq!(plain.bom_bytes, 3);
        assert_eq!(plain.body, "# Title\n");

        let unterminated = split_document("\u{feff}---\ntitle: Hello\n");
        assert_eq!(unterminated.bom_bytes, 3);
        assert!(unterminated.unterminated);

        let without_bom = split_document("# Title\n");
        assert_eq!(without_bom.bom_bytes, 0);
    }

    #[test]
    fn typed_fields_are_extracted() {
        let frontmatter = parse_yaml(
            "title: My Note\naliases:\n  - First\n  - second\ntags: [alpha, '#beta']\nstatus: draft\n",
        )
        .expect("yaml should parse");

        assert_eq!(frontmatter.title.as_deref(), Some("My Note"));
        assert_eq!(frontmatter.aliases, ["First", "second"]);
        assert_eq!(frontmatter.tags, ["alpha", "beta"]);
        assert_eq!(
            frontmatter.metadata.get("status"),
            Some(&MetadataValue::String("draft".to_owned()))
        );
    }

    #[test]
    fn scalar_aliases_are_accepted() {
        let frontmatter =
            parse_yaml("aliases: Solo\ntags: '#single'\n").expect("yaml should parse");
        assert_eq!(frontmatter.aliases, ["Solo"]);
        assert_eq!(frontmatter.tags, ["single"]);
    }

    #[test]
    fn non_string_scalars_are_coerced() {
        let frontmatter =
            parse_yaml("title: 2024\ntags: [2024, true, 1.5, null]\n").expect("yaml should parse");
        assert_eq!(frontmatter.title.as_deref(), Some("2024"));
        assert_eq!(frontmatter.tags, ["2024", "true", "1.5"]);
    }

    #[test]
    fn nested_metadata_round_trips() {
        let frontmatter = parse_yaml(
            "custom:\n  enabled: true\n  weights: [1, 2.5]\n  nested:\n    key: value\n",
        )
        .expect("yaml should parse");

        let MetadataValue::Mapping(custom) = frontmatter
            .metadata
            .get("custom")
            .expect("custom metadata should be a mapping")
        else {
            return;
        };
        assert_eq!(custom.get("enabled"), Some(&MetadataValue::Bool(true)));
        assert_eq!(
            custom.get("weights"),
            Some(&MetadataValue::Sequence(vec![
                MetadataValue::Integer(1),
                MetadataValue::Float(2.5),
            ]))
        );
    }

    #[test]
    fn malformed_yaml_is_a_typed_error() {
        assert!(matches!(
            parse_yaml("title: [unclosed\n"),
            Err(ParseError::InvalidFrontmatter { .. })
        ));
        assert!(matches!(
            parse_yaml("- just\n- a list\n"),
            Err(ParseError::InvalidFrontmatter { .. })
        ));
    }

    #[test]
    fn empty_and_null_frontmatter_are_default() {
        assert!(parse_yaml("").expect("empty yaml").is_empty());
        assert!(parse_yaml("null\n").expect("null yaml").is_empty());
    }
}
