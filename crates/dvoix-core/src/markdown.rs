//! Markdown structure extraction for `dvoix` notes.
//!
//! The parser is intentionally focused on the structures the application needs:
//! ATX headings, `[[wikilinks]]`, and inline `#tags`. Fenced code blocks and
//! inline code spans are masked so their contents never produce phantom links or
//! tags. Everything else stays untouched so raw editing remains lossless.

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::frontmatter::{Frontmatter, parse_yaml, split_document};

/// Maximum number of consecutive `#` characters recognized as a heading.
const MAX_HEADING_LEVEL: usize = 6;

/// Maximum number of leading spaces before a line is treated as indented code.
const MAX_HEADING_INDENT: usize = 3;

/// One-based ATX heading level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HeadingLevel {
    /// `#` heading.
    H1,
    /// `##` heading.
    H2,
    /// `###` heading.
    H3,
    /// `####` heading.
    H4,
    /// `#####` heading.
    H5,
    /// `######` heading.
    H6,
}

impl HeadingLevel {
    /// Converts a run of `#` characters into a heading level.
    #[must_use]
    pub const fn from_hashes(count: usize) -> Option<Self> {
        match count {
            1 => Some(Self::H1),
            2 => Some(Self::H2),
            3 => Some(Self::H3),
            4 => Some(Self::H4),
            5 => Some(Self::H5),
            6 => Some(Self::H6),
            _ => None,
        }
    }

    /// Returns the numeric level from 1 to 6.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::H1 => 1,
            Self::H2 => 2,
            Self::H3 => 3,
            Self::H4 => 4,
            Self::H5 => 5,
            Self::H6 => 6,
        }
    }
}

/// An ATX heading discovered in a note body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Heading depth.
    pub level: HeadingLevel,
    /// Heading text with surrounding whitespace and closing hashes removed.
    pub text: String,
    /// One-based line number in the original note (including frontmatter).
    pub line: u32,
}

/// Byte span of a construct within its original source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkSpan {
    /// Inclusive byte offset where the construct starts.
    pub start: usize,
    /// Exclusive byte offset where the construct ends.
    pub end: usize,
}

/// A parsed `[[wikilink]]` or `![[embed]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    /// Raw link target as typed, trimmed but still including any `.md` suffix.
    pub target: String,
    /// Optional `#heading` fragment.
    pub heading: Option<String>,
    /// Optional `|alias` display text.
    pub alias: Option<String>,
    /// One-based line number in the original note.
    pub line: u32,
    /// One-based character column where the link starts, counted from the first
    /// visible character (an invisible leading BOM is not counted).
    pub column: u32,
    /// Byte span of the complete link within its line in the original note.
    ///
    /// Spans on the first line include the three-byte UTF-8 BOM when the note
    /// starts with one, so they can be applied directly to the raw content.
    pub span: LinkSpan,
    /// Whether the link used Obsidian embed syntax (`![[...]]`).
    pub embed: bool,
}

/// Where a tag was declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TagSource {
    /// Declared in YAML frontmatter.
    Frontmatter,
    /// Written inline as `#tag`.
    Inline,
}

/// A tag extracted from frontmatter or note body.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tag {
    /// Tag text without the leading `#`.
    pub name: String,
    /// Origin of the tag.
    pub source: TagSource,
    /// One-based line number for inline tags; `None` for frontmatter.
    pub line: Option<u32>,
}

/// Category of a non-fatal parse warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningKind {
    /// Frontmatter was malformed or unterminated.
    Frontmatter,
    /// A wikilink was malformed or never closed.
    Link,
}

/// A non-fatal problem encountered while parsing a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseWarning {
    /// Warning category.
    pub kind: WarningKind,
    /// Human-readable diagnostic.
    pub message: String,
    /// One-based line number when the problem is tied to a line.
    pub line: Option<u32>,
}

/// Structured view of a note's Markdown body.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// Resolved display title: frontmatter title, first H1, or fallback.
    pub title: String,
    /// Typed frontmatter; defaults when the block is absent or malformed.
    pub frontmatter: Frontmatter,
    /// Headings in document order.
    pub headings: Vec<Heading>,
    /// Wikilinks in document order.
    pub links: Vec<WikiLink>,
    /// Unique tags from frontmatter and body.
    pub tags: Vec<Tag>,
    /// Non-fatal parser warnings.
    pub warnings: Vec<ParseWarning>,
}

impl Document {
    /// Parses a Markdown note.
    ///
    /// `fallback_title` is typically the note file stem. Malformed frontmatter
    /// never fails the parse: it produces a warning and empty frontmatter so the
    /// note stays readable and editable.
    #[must_use]
    pub fn parse(source: &str, fallback_title: &str) -> Self {
        let split = split_document(source);
        let mut warnings = Vec::new();

        if split.unterminated {
            warnings.push(ParseWarning {
                kind: WarningKind::Frontmatter,
                message: "frontmatter has no closing delimiter".to_owned(),
                line: Some(1),
            });
        }

        let frontmatter =
            split
                .frontmatter
                .map_or_else(Frontmatter::default, |yaml| match parse_yaml(yaml) {
                    Ok(frontmatter) => frontmatter,
                    Err(error) => {
                        warnings.push(ParseWarning {
                            kind: WarningKind::Frontmatter,
                            message: error.to_string(),
                            line: Some(1),
                        });
                        Frontmatter::default()
                    }
                });

        let mut headings = Vec::new();
        let mut links = Vec::new();
        let mut inline_tags = Vec::new();
        let mut scanned = Vec::new();
        let mut fence: Option<Fence> = None;

        for (index, raw_line) in split.body.split('\n').enumerate() {
            let line_number = u32::try_from(index).map_or(u32::MAX, |offset| {
                split.body_first_line.saturating_add(offset)
            });
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

            if let Some(open) = fence {
                if closes_fence(line, open) {
                    fence = None;
                }
                continue;
            }
            if let Some(open) = fence_start(line) {
                fence = Some(open);
                continue;
            }

            if let Some(heading) = heading_at(line, line_number) {
                headings.push(heading);
            }

            let masked = mask_inline_code(line);
            scanned.clear();
            scan_links_into(line, &masked, line_number, &mut scanned);
            // `split.body` has any leading BOM stripped, so spans found on the
            // first body line are shifted back to match the raw note content.
            // Tag masking below must keep operating on the unshifted spans.
            let tag_mask = mask_link_spans(&masked, &scanned);
            if line_number == 1 && split.bom_bytes > 0 {
                for parsed in &mut scanned {
                    parsed.link.span.start = parsed.link.span.start.saturating_add(split.bom_bytes);
                    parsed.link.span.end = parsed.link.span.end.saturating_add(split.bom_bytes);
                }
            }
            for parsed in &mut scanned {
                warnings.append(&mut parsed.warnings);
            }
            #[allow(
                clippy::iter_with_drain,
                reason = "draining reuses the per-line scan buffer instead of reallocating it"
            )]
            links.extend(scanned.drain(..).map(|parsed| parsed.link));

            if tag_mask.contains('#') {
                scan_tags_into(&tag_mask, line_number, &mut inline_tags);
            }
        }

        let tags = merge_tags(&inline_tags, &frontmatter);
        let title = frontmatter
            .title
            .clone()
            .or_else(|| {
                headings
                    .iter()
                    .find(|heading| heading.level == HeadingLevel::H1 && !heading.text.is_empty())
                    .map(|heading| heading.text.clone())
            })
            .unwrap_or_else(|| fallback_title.to_owned());

        Self {
            title,
            frontmatter,
            headings,
            links,
            tags,
            warnings,
        }
    }

    /// Finds a heading by name, ignoring ASCII case.
    #[must_use]
    pub fn find_heading(&self, name: &str) -> Option<&Heading> {
        let needle = name.trim();
        self.headings
            .iter()
            .find(|heading| heading.text.trim().eq_ignore_ascii_case(needle))
    }

    /// Returns whether the document declares a tag, ignoring ASCII case.
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        let needle = tag.trim().trim_start_matches('#');
        self.tags
            .iter()
            .any(|candidate| candidate.name.eq_ignore_ascii_case(needle))
    }
}

/// Fenced code block marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fence {
    marker: u8,
    len: usize,
}

impl Fence {
    /// Returns the fence marker character.
    const fn marker(self) -> u8 {
        self.marker
    }
}

/// Parsed link plus any warnings produced while scanning it.
struct ScannedLink {
    link: WikiLink,
    warnings: Vec<ParseWarning>,
}

/// Returns a heading when `line` is an ATX heading outside indented code.
fn heading_at(line: &str, line_number: u32) -> Option<Heading> {
    let trimmed = line.trim_start();
    let indent = line.len().saturating_sub(trimmed.len());
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > MAX_HEADING_LEVEL {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if rest.is_empty() {
        return Some(Heading {
            level: HeadingLevel::from_hashes(hashes)?,
            text: String::new(),
            line: line_number,
        });
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = trim_closing_hashes(rest.trim());
    Some(Heading {
        level: HeadingLevel::from_hashes(hashes)?,
        text: text.to_owned(),
        line: line_number,
    })
}

/// Removes a trailing run of `#` characters when it is preceded by whitespace.
fn trim_closing_hashes(text: &str) -> &str {
    let trimmed = text.trim_end();
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.len() == trimmed.len() {
        return trimmed;
    }
    if without_hashes.is_empty() || without_hashes.ends_with([' ', '\t']) {
        return without_hashes.trim_end();
    }
    trimmed
}

/// Detects the opening line of a fenced code block.
fn fence_start(line: &str) -> Option<Fence> {
    let trimmed = line.trim_start();
    let indent = line.len().saturating_sub(trimmed.len());
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let marker = *trimmed.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    if len < 3 {
        return None;
    }
    Some(Fence { marker, len })
}

/// Returns whether `line` closes `fence`.
fn closes_fence(line: &str, fence: Fence) -> bool {
    let trimmed = line.trim();
    let marker = fence.marker();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= fence.len
        && trimmed
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

/// Replaces inline code spans with spaces while preserving byte offsets.
///
/// Lines without a backtick are returned borrowed so parsing prose does not
/// allocate a masked copy per line.
fn mask_inline_code(line: &str) -> Cow<'_, str> {
    if !line.as_bytes().contains(&b'`') {
        return Cow::Borrowed(line);
    }
    let bytes = line.as_bytes();
    let mut masked = bytes.to_vec();
    let mut cursor = 0;

    while cursor < bytes.len() {
        if bytes.get(cursor) != Some(&b'`') {
            cursor = cursor.saturating_add(1);
            continue;
        }
        let open = cursor;
        let mut run = 0;
        while bytes.get(cursor.saturating_add(run)) == Some(&b'`') {
            run = run.saturating_add(1);
        }
        let mut probe = cursor.saturating_add(run);
        let mut close = None;
        while probe < bytes.len() {
            if bytes.get(probe) != Some(&b'`') {
                probe = probe.saturating_add(1);
                continue;
            }
            let mut close_run = 0;
            while bytes.get(probe.saturating_add(close_run)) == Some(&b'`') {
                close_run = close_run.saturating_add(1);
            }
            if close_run == run {
                close = Some(probe.saturating_add(close_run));
                break;
            }
            probe = probe.saturating_add(close_run);
        }

        if let Some(end) = close {
            if let Some(slice) = masked.get_mut(open..end) {
                slice.fill(b' ');
            }
            cursor = end;
        } else {
            cursor = cursor.saturating_add(run);
        }
    }

    Cow::Owned(String::from_utf8(masked).unwrap_or_else(|_| line.to_owned()))
}

/// Replaces parsed link spans with spaces so tags cannot be read from links.
fn mask_link_spans<'a>(line: &'a str, links: &[ScannedLink]) -> Cow<'a, str> {
    if links.is_empty() {
        return Cow::Borrowed(line);
    }
    let mut masked = String::with_capacity(line.len());
    let mut cursor = 0;
    for link in links {
        let start = link.link.span.start.min(line.len());
        let end = link.link.span.end.min(line.len());
        if start < cursor || end <= start {
            continue;
        }
        if let Some(prefix) = line.get(cursor..start) {
            masked.push_str(prefix);
        }
        masked.push_str(&" ".repeat(end.saturating_sub(start)));
        cursor = end;
    }
    if let Some(suffix) = line.get(cursor..) {
        masked.push_str(suffix);
    }
    Cow::Owned(masked)
}

/// Scans one masked line for wikilinks.
fn scan_links_into(line: &str, masked: &str, line_number: u32, scanned: &mut Vec<ScannedLink>) {
    let mut search_from = 0;

    while let Some(relative) = masked.get(search_from..).and_then(|rest| rest.find("[[")) {
        let start = search_from.saturating_add(relative);
        let body_start = start.saturating_add(2);
        let Some(relative_close) = masked.get(body_start..).and_then(|rest| rest.find("]]")) else {
            scanned.push(ScannedLink {
                link: placeholder_link(
                    line,
                    LinkSpan {
                        start,
                        end: line.len(),
                    },
                    line_number,
                ),
                warnings: vec![ParseWarning {
                    kind: WarningKind::Link,
                    message: "wikilink is missing its closing `]]`".to_owned(),
                    line: Some(line_number),
                }],
            });
            break;
        };
        let body_end = body_start.saturating_add(relative_close);
        let end = body_end.saturating_add(2);
        let embed = start > 0 && masked.as_bytes().get(start.saturating_sub(1)) == Some(&b'!');
        let span_start = if embed {
            start.saturating_sub(1)
        } else {
            start
        };
        let raw = line.get(body_start..body_end).unwrap_or("");
        search_from = end;

        match parse_link_body(raw) {
            Some((target, heading, alias)) => scanned.push(ScannedLink {
                link: WikiLink {
                    target,
                    heading,
                    alias,
                    line: line_number,
                    column: column_of(line, span_start),
                    span: LinkSpan {
                        start: span_start,
                        end,
                    },
                    embed,
                },
                warnings: Vec::new(),
            }),
            None => scanned.push(ScannedLink {
                link: placeholder_link(
                    line,
                    LinkSpan {
                        start: span_start,
                        end,
                    },
                    line_number,
                ),
                warnings: vec![ParseWarning {
                    kind: WarningKind::Link,
                    message: "wikilink has no target".to_owned(),
                    line: Some(line_number),
                }],
            }),
        }
    }
}

/// Builds a placeholder link used to retain spans for malformed links.
fn placeholder_link(line: &str, span: LinkSpan, line_number: u32) -> WikiLink {
    WikiLink {
        target: String::new(),
        heading: None,
        alias: None,
        line: line_number,
        column: column_of(line, span.start),
        span,
        embed: false,
    }
}

/// Splits `target#heading|alias` into its three components.
fn parse_link_body(raw: &str) -> Option<(String, Option<String>, Option<String>)> {
    let (before_alias, alias) = raw
        .split_once('|')
        .map_or((raw, None), |(body, alias)| (body, non_empty(alias)));
    let (target, heading) = before_alias
        .split_once('#')
        .map_or((before_alias, None), |(target, heading)| {
            (target, non_empty(heading))
        });
    let target = target.trim();
    if target.is_empty() && heading.is_none() {
        return None;
    }
    Some((target.to_owned(), heading, alias))
}

/// Trims a value and returns `None` when the result is empty.
fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// Computes a one-based character column for a byte offset.
fn column_of(line: &str, byte_offset: usize) -> u32 {
    u32::try_from(
        line.get(..byte_offset)
            .map_or(0, |prefix| prefix.chars().count())
            .saturating_add(1),
    )
    .unwrap_or(u32::MAX)
}

/// Scans a masked line for inline `#tags`.
fn scan_tags_into(masked: &str, line_number: u32, tags: &mut Vec<Tag>) {
    let mut characters = masked.char_indices().peekable();
    let mut previous: Option<char> = None;

    while let Some((start, character)) = characters.next() {
        if character != '#' || !is_tag_boundary(previous) {
            previous = Some(character);
            continue;
        }

        let Some(&(_, first)) = characters.peek() else {
            previous = Some(character);
            continue;
        };
        if !(first.is_alphabetic() || first == '_') {
            previous = Some(character);
            continue;
        }

        let mut end = start.saturating_add(character.len_utf8());
        while let Some(&(index, candidate)) = characters.peek() {
            if !is_tag_character(candidate) {
                break;
            }
            end = index.saturating_add(candidate.len_utf8());
            previous = Some(candidate);
            characters.next();
        }

        let raw = masked.get(start.saturating_add(1)..end).unwrap_or("");
        let name = raw.trim_end_matches('/');
        if !name.is_empty() {
            tags.push(Tag {
                name: name.to_owned(),
                source: TagSource::Inline,
                line: Some(line_number),
            });
        }
    }
}

/// Returns whether `character` may follow the start of a tag.
fn is_tag_boundary(previous: Option<char>) -> bool {
    previous.is_none_or(|character| {
        !character.is_alphanumeric() && !matches!(character, '#' | '\\' | '/' | '_')
    })
}

/// Returns whether `character` is valid inside an inline tag.
fn is_tag_character(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
}

/// Merges inline and frontmatter tags, deduplicating case-insensitively.
fn merge_tags(inline: &[Tag], frontmatter: &Frontmatter) -> Vec<Tag> {
    let mut seen = BTreeSet::new();
    let mut tags = Vec::new();

    for tag in inline {
        let key = tag.name.to_ascii_lowercase();
        if seen.insert(key) {
            tags.push(tag.clone());
        }
    }
    for name in &frontmatter.tags {
        let key = name.to_ascii_lowercase();
        if seen.insert(key) {
            tags.push(Tag {
                name: name.clone(),
                source: TagSource::Frontmatter,
                line: None,
            });
        }
    }

    tags
}

#[cfg(test)]
mod tests {
    use super::{Document, HeadingLevel, TagSource, WarningKind};

    #[test]
    fn headings_are_parsed_at_all_levels() {
        let document = Document::parse(
            "# One\n## Two ##\n### Three\n#### Four\n##### Five\n###### Six\n####### Seven\n",
            "note",
        );
        let levels: Vec<_> = document
            .headings
            .iter()
            .map(|heading| heading.level)
            .collect();
        assert_eq!(
            levels,
            [
                HeadingLevel::H1,
                HeadingLevel::H2,
                HeadingLevel::H3,
                HeadingLevel::H4,
                HeadingLevel::H5,
                HeadingLevel::H6,
            ]
        );
        let second = document.headings.get(1).expect("second heading");
        assert_eq!(second.text, "Two");
        assert_eq!(second.line, 2);
    }

    #[test]
    fn headings_inside_code_or_indented_blocks_are_ignored() {
        let source = "```markdown\n# Not a heading\n```\n    # Indented code\n# Real\n";
        let document = Document::parse(source, "note");
        assert_eq!(document.headings.len(), 1);
        assert_eq!(
            document
                .headings
                .first()
                .map(|heading| heading.text.as_str()),
            Some("Real")
        );
    }

    #[test]
    fn wikilink_forms_are_parsed() {
        let source = "See [[note]], [[folder/target#Section]], [[note|Alias]], \
                      [[note#Section|Alias]], and ![[embedded]].\nSelf: [[#Heading]]\n";
        let document = Document::parse(source, "note");

        assert_eq!(document.links.len(), 6);
        let links = &document.links;
        assert_eq!(links.first().map(|link| link.target.as_str()), Some("note"));
        assert_eq!(
            links.get(1).map(|link| link.target.as_str()),
            Some("folder/target")
        );
        assert_eq!(
            links.get(1).and_then(|link| link.heading.as_deref()),
            Some("Section")
        );
        assert_eq!(
            links.get(2).and_then(|link| link.alias.as_deref()),
            Some("Alias")
        );
        assert_eq!(
            links.get(3).and_then(|link| link.heading.as_deref()),
            Some("Section")
        );
        assert_eq!(
            links.get(3).and_then(|link| link.alias.as_deref()),
            Some("Alias")
        );
        assert_eq!(links.get(4).map(|link| link.embed), Some(true));
        assert_eq!(
            links.get(4).map(|link| link.target.as_str()),
            Some("embedded")
        );
        assert_eq!(links.get(5).map(|link| link.target.as_str()), Some(""));
        assert_eq!(
            links.get(5).and_then(|link| link.heading.as_deref()),
            Some("Heading")
        );
    }

    #[test]
    fn links_and_tags_inside_code_are_ignored() {
        let source = "`[[code]]` and `#code`\n```\n[[fenced]] #fenced\n```\n[[real]] #real\n";
        let document = Document::parse(source, "note");
        assert_eq!(document.links.len(), 1);
        assert_eq!(
            document.links.first().map(|link| link.target.as_str()),
            Some("real")
        );
        assert!(document.has_tag("real"));
        assert!(!document.has_tag("code"));
        assert!(!document.has_tag("fenced"));
    }

    #[test]
    fn malformed_links_warn_without_failing() {
        let document = Document::parse("[[unclosed\n[[|alias]]\n", "note");
        assert_eq!(document.links.len(), 2);
        assert_eq!(document.warnings.len(), 2);
        assert!(
            document
                .warnings
                .iter()
                .all(|warning| warning.kind == WarningKind::Link)
        );
    }

    #[test]
    fn inline_tags_respect_boundaries_and_character_rules() {
        let source = "# Heading #heading-tag\nrust #rust #rust-lang #nested/tag #123 C# foo#bar\n";
        let document = Document::parse(source, "note");
        let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["heading-tag", "rust", "rust-lang", "nested/tag"]);
        assert!(
            document
                .tags
                .iter()
                .all(|tag| tag.source == TagSource::Inline)
        );
        assert_eq!(document.tags.first().and_then(|tag| tag.line), Some(1));
    }

    #[test]
    fn frontmatter_tags_and_aliases_are_merged() {
        let source = "---\ntitle: Frontmatter Title\naliases: [Alias]\ntags: [yaml, shared]\n---\n\
                      # Body #shared #inline\n";
        let document = Document::parse(source, "file-stem");

        assert_eq!(document.title, "Frontmatter Title");
        assert_eq!(document.frontmatter.aliases, ["Alias"]);
        assert!(document.has_tag("yaml"));
        assert!(document.has_tag("shared"));
        assert!(document.has_tag("inline"));
        assert_eq!(
            document
                .tags
                .iter()
                .filter(|tag| tag.name == "shared")
                .count(),
            1
        );
        assert_eq!(
            document.headings.first().map(|heading| heading.line),
            Some(6)
        );
    }

    #[test]
    fn title_falls_back_to_first_h1_then_file_stem() {
        let heading = Document::parse("## Sub\n# Real Title\n", "stem");
        assert_eq!(heading.title, "Real Title");

        let fallback = Document::parse("## Sub\n", "stem");
        assert_eq!(fallback.title, "stem");
    }

    #[test]
    fn malformed_frontmatter_degrades_to_a_warning() {
        let source = "---\ntitle: [broken\n---\n# Body\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.title, "Body");
        assert_eq!(document.warnings.len(), 1);
        assert_eq!(
            document.warnings.first().map(|warning| warning.kind),
            Some(WarningKind::Frontmatter)
        );
    }

    #[test]
    fn unterminated_frontmatter_degrades_to_a_warning() {
        let source = "---\ntitle: Missing close\n# Body\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.title, "Body");
        assert_eq!(document.warnings.len(), 1);
        assert_eq!(
            document.warnings.first().map(|warning| warning.kind),
            Some(WarningKind::Frontmatter)
        );
    }

    #[test]
    fn lines_are_counted_from_the_original_note() {
        let source = "---\ntitle: T\n---\nline four [[target]] #tag\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.links.first().map(|link| link.line), Some(4));
        assert_eq!(document.tags.first().and_then(|tag| tag.line), Some(4));
        assert_eq!(document.links.first().map(|link| link.column), Some(11));
    }

    #[test]
    fn find_heading_is_case_insensitive() {
        let document = Document::parse("# Design Notes\n", "stem");
        assert!(document.find_heading("design notes").is_some());
        assert!(document.find_heading("missing").is_none());
    }

    #[test]
    fn bom_shifts_first_line_link_spans_to_raw_offsets() {
        let source = "\u{feff}[[old]] #tag\n";
        let document = Document::parse(source, "stem");
        let link = document.links.first().expect("link");
        assert_eq!(link.span.start, 3);
        assert_eq!(link.span.end, 10);
        assert_eq!(&source[link.span.start..link.span.end], "[[old]]");
        // The tag after the link must survive link masking.
        assert!(document.has_tag("tag"));
    }

    #[test]
    fn bom_before_heading_still_parses_the_heading() {
        let document = Document::parse("\u{feff}# Heading\n[[old]]\n", "stem");
        assert_eq!(
            document
                .headings
                .first()
                .map(|heading| heading.text.as_str()),
            Some("Heading")
        );
        let link = document.links.first().expect("link");
        assert_eq!(link.line, 2);
        assert_eq!(link.span.start, 0);
    }

    #[test]
    fn bom_with_multibyte_prefix_keeps_span_in_sync() {
        let source = "\u{feff}\u{65e5} [[old]]\n";
        let document = Document::parse(source, "stem");
        let link = document.links.first().expect("link");
        assert_eq!(&source[link.span.start..link.span.end], "[[old]]");
        assert_eq!(link.column, 3);
    }
}
