//! Markdown structure extraction for `painit` notes.
//!
//! The parser is intentionally focused on the structures the application needs:
//! ATX headings, `[[wikilinks]]`, and inline `#tags`. Fenced code blocks and
//! inline code spans are masked so their contents never produce phantom links or
//! tags. Everything else stays untouched so raw editing remains lossless.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::frontmatter::{Frontmatter, parse_yaml, split_document};
use crate::text::{fence, lists};

mod inline;

#[cfg(test)]
mod tests;

pub use inline::{MarkdownLink, inline_tag_len, inline_tag_spans, markdown_links, tag_name_len};
use inline::{
    ScannedLink, column_of, file_links, heading_at, mask_destinations_and_html, mask_inline_code,
    mask_link_spans, merge_tags, non_empty, scan_links_into, scan_tags_into, setext_heading,
};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSpan {
    /// Inclusive byte offset where the construct starts.
    pub start: usize,
    /// Exclusive byte offset where the construct ends.
    pub end: usize,
}

/// A parsed `[[wikilink]]` or `![[embed]]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Whether the link uses embed syntax (`![[...]]`).
    pub embed: bool,
}

impl WikiLink {
    /// Returns the `^block-id` selected by a `[[Note#^id]]` link.
    #[must_use]
    pub fn block_id(&self) -> Option<&str> {
        let heading = self.heading.as_deref()?;
        let id = heading.strip_prefix('^')?.trim();
        if id.is_empty() { None } else { Some(id) }
    }

    /// Returns whether this link selects a block rather than a heading.
    #[must_use]
    pub fn is_block_reference(&self) -> bool {
        self.block_id().is_some()
    }

    /// Splits a nested heading target such as `#Notes#Details` into its parts.
    #[must_use]
    pub fn heading_path(&self) -> Vec<&str> {
        self.heading.as_deref().map_or_else(Vec::new, |heading| {
            heading
                .split('#')
                .map(str::trim)
                .filter(|part| !part.is_empty() && !part.starts_with('^'))
                .collect()
        })
    }
}

/// Heading or block selector following the `#` of a wikilink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkSubpath {
    /// One or more heading names after `#`.
    Headings(Vec<String>),
    /// A `#^id` block reference.
    Block(String),
}

/// The parsed pieces of the text inside `[[...]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikilinkParts {
    /// File or note target before `#`; empty for a same-note reference.
    pub target: String,
    /// Heading or block selector.
    pub subpath: Option<LinkSubpath>,
    /// Display alias after `|`.
    pub alias: Option<String>,
}

/// Splits `Note#Heading#Sub|Alias` into its target, subpath, and alias.
///
/// The first `|` ends the target, and the first `#` starts the subpath. A
/// subpath beginning with `^` is a block reference; anything else is a
/// `#`-separated heading path.
#[must_use]
pub fn parse_wikilink_body(body: &str) -> WikilinkParts {
    let (raw_target, alias) = split_alias(body);
    let alias = alias.and_then(non_empty);
    let target = raw_target.trim();
    let (path, subpath) = target
        .split_once('#')
        .map_or((target, None), |(path, raw)| {
            let raw = raw.trim();
            let subpath = raw.strip_prefix('^').map_or_else(
                || {
                    LinkSubpath::Headings(
                        raw.split('#')
                            .map(str::trim)
                            .filter(|part| !part.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    )
                },
                |block| LinkSubpath::Block(block.trim().to_owned()),
            );
            (path, Some(subpath))
        });
    WikilinkParts {
        target: path.trim().to_owned(),
        subpath,
        alias,
    }
}

/// Splits a wikilink body at its first `|`. Table cells write it as `\|`, so
/// the escaping backslash is dropped from the target.
pub(crate) fn split_alias(body: &str) -> (&str, Option<&str>) {
    body.split_once('|')
        .map_or((body, None), |(target, alias)| {
            (target.strip_suffix('\\').unwrap_or(target), Some(alias))
        })
}

/// Callout kinds, with aliases folded onto the canonical kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalloutType {
    /// Default `note` callout.
    Note,
    /// `abstract`, `summary`, or `tldr`.
    Abstract,
    /// `info` callout.
    Info,
    /// `todo` callout.
    Todo,
    /// `tip`, `hint`, or `important`.
    Tip,
    /// `success`, `check`, or `done`.
    Success,
    /// `question`, `help`, or `faq`.
    Question,
    /// `warning`, `caution`, or `attention`.
    Warning,
    /// `failure`, `fail`, or `missing`.
    Failure,
    /// `danger` or `error`.
    Danger,
    /// `bug` callout.
    Bug,
    /// `example` callout.
    Example,
    /// `quote` or `cite`.
    Quote,
}

impl CalloutType {
    /// Returns the canonical lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Abstract => "abstract",
            Self::Info => "info",
            Self::Todo => "todo",
            Self::Tip => "tip",
            Self::Success => "success",
            Self::Question => "question",
            Self::Warning => "warning",
            Self::Failure => "failure",
            Self::Danger => "danger",
            Self::Bug => "bug",
            Self::Example => "example",
            Self::Quote => "quote",
        }
    }
}

/// Maps a written callout type and its aliases to a canonical kind.
///
/// Unknown types fall back to [`CalloutType::Note`].
#[must_use]
pub fn canonical_callout_type(name: &str) -> CalloutType {
    match name.to_ascii_lowercase().as_str() {
        "abstract" | "summary" | "tldr" => CalloutType::Abstract,
        "info" => CalloutType::Info,
        "todo" => CalloutType::Todo,
        "tip" | "hint" | "important" => CalloutType::Tip,
        "success" | "check" | "done" => CalloutType::Success,
        "question" | "help" | "faq" => CalloutType::Question,
        "warning" | "caution" | "attention" => CalloutType::Warning,
        "failure" | "fail" | "missing" => CalloutType::Failure,
        "danger" | "error" => CalloutType::Danger,
        "bug" => CalloutType::Bug,
        "example" => CalloutType::Example,
        "quote" | "cite" => CalloutType::Quote,
        _ => CalloutType::Note,
    }
}

/// The default title shown for a callout header that carries none.
///
/// Each `-` becomes a space, the result is lowercased except for its first
/// character, and underscores are left untouched: `bad-type-two` becomes
/// `Bad type two`.
#[must_use]
pub fn callout_default_title(callout_type: &str) -> String {
    let spaced = callout_type.replace('-', " ");
    let mut characters = spaced.chars();
    characters.next().map_or_else(String::new, |first| {
        first
            .to_uppercase()
            .chain(characters.map(|character| character.to_ascii_lowercase()))
            .collect()
    })
}

/// Fold state written after a callout type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutFold {
    /// `-`: collapsed by default.
    Collapsed,
    /// `+`: expanded by default.
    Expanded,
}

/// A `> [!type] Title` callout header discovered in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Callout {
    /// Type exactly as written, trimmed.
    pub callout_type: String,
    /// Metadata words written after `|`, such as `pink` in `[!note|pink]`.
    pub metadata: Vec<String>,
    /// Canonical kind with aliases folded.
    pub canonical_type: CalloutType,
    /// Default fold state written after the type.
    pub fold: Option<CalloutFold>,
    /// Explicit header title, empty when the header has none.
    pub title: String,
    /// Trailing `^id` attached to the header.
    pub block_id: Option<String>,
    /// One-based line number in the original note.
    pub line: u32,
    /// One-based character column where the header starts.
    pub column: u32,
    /// Byte span of the `[!type]` header and its title within the line.
    pub span: LinkSpan,
}

impl Callout {
    /// Returns the explicit title, or the derived default title.
    #[must_use]
    pub fn display_title(&self) -> Cow<'_, str> {
        if self.title.is_empty() {
            Cow::Owned(callout_default_title(&self.callout_type))
        } else {
            Cow::Borrowed(&self.title)
        }
    }
}

/// One of the six highlight colours, written as a leading emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HighlightColor {
    /// `🔴`
    Red,
    /// `🟠`
    Orange,
    /// `🟡`
    Yellow,
    /// `🟢`
    Green,
    /// `🔵`
    Blue,
    /// `🟣`
    Purple,
}

impl HighlightColor {
    /// Every supported colour.
    pub const ALL: [Self; 6] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
    ];

    /// The emoji that selects this colour.
    #[must_use]
    pub const fn emoji(self) -> &'static str {
        match self {
            Self::Red => "\u{1f534}",
            Self::Orange => "\u{1f7e0}",
            Self::Yellow => "\u{1f7e1}",
            Self::Green => "\u{1f7e2}",
            Self::Blue => "\u{1f535}",
            Self::Purple => "\u{1f7e3}",
        }
    }

    /// The lowercase colour name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
        }
    }

    /// Looks up a colour by its lowercase name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.name() == name)
    }

    /// Returns the colour `text` starts with and the emoji's byte length.
    #[must_use]
    pub fn leading(text: &str) -> Option<(Self, usize)> {
        Self::ALL
            .into_iter()
            .find(|color| text.starts_with(color.emoji()))
            .map(|color| (color, color.emoji().len()))
    }
}

/// A `==highlight==` span discovered in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Highlight {
    /// Highlighted text without the delimiters or a leading colour emoji.
    pub text: String,
    /// Colour selected by a leading emoji.
    pub color: Option<HighlightColor>,
    /// One-based line number in the original note.
    pub line: u32,
    /// Byte span of the complete `==...==` construct within its line.
    pub span: LinkSpan,
}

/// A `%%comment%%` discovered in a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Comment text without the `%%` delimiters.
    pub text: String,
    /// One-based line where the comment starts.
    pub start_line: u32,
    /// One-based line where the comment ends.
    pub end_line: u32,
}

/// A `^block-id` marker attached to a line or block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockId {
    /// Identifier text without the leading `^`.
    pub id: String,
    /// One-based line number in the original note.
    pub line: u32,
    /// One-based character column where the `^` starts.
    pub column: u32,
    /// Byte span of `^id` within its line.
    pub span: LinkSpan,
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

/// One inline `#tag` together with where it sits in the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineTagSpan {
    /// Tag text without the leading `#`.
    pub name: String,
    /// One-based line number in the original note.
    pub line: u32,
    /// Byte span of `#tag` within its line, after any leading BOM.
    pub span: LinkSpan,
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
    /// Paths that `[text](path)` links name, each once, in document order.
    pub file_links: Vec<String>,
    /// Unique tags from frontmatter and body.
    pub tags: Vec<Tag>,
    /// `^block-id` markers in document order.
    pub block_ids: Vec<BlockId>,
    /// Callout headers in document order.
    pub callouts: Vec<Callout>,
    /// `==highlight==` spans in document order.
    pub highlights: Vec<Highlight>,
    /// `%%comment%%` spans in document order.
    pub comments: Vec<Comment>,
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

        let mut links = Vec::new();
        if let Some(yaml) = split.frontmatter {
            let mut scanned = Vec::new();
            for (index, raw_line) in yaml.split('\n').enumerate() {
                let line_number =
                    u32::try_from(index).map_or(u32::MAX, |offset| 2_u32.saturating_add(offset));
                let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
                scanned.clear();
                scan_links_into(line, line, line_number, &mut scanned);
                for mut parsed in std::mem::take(&mut scanned) {
                    warnings.append(&mut parsed.warnings);
                    links.push(parsed.link);
                }
            }
        }

        let mut scanner = BodyScanner::new(warnings);
        scanner.scan_body(split.body, split.body_first_line, split.bom_bytes);

        let BodyScanner {
            headings,
            links: body_links,
            inline_tags,
            block_ids,
            callouts,
            highlights,
            comments,
            warnings,
            ..
        } = scanner;
        links.extend(body_links);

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
            file_links: file_links(source),
            tags,
            block_ids,
            callouts,
            highlights,
            comments,
            warnings,
        }
    }

    /// Finds a heading by name, ignoring ASCII case.
    ///
    /// Both sides are compared in the link-safe form [`link_safe_heading`]
    /// gives them, so a heading containing a wikilink or a pipe is still found
    /// by the link that names it.
    #[must_use]
    pub fn find_heading(&self, name: &str) -> Option<&Heading> {
        let needle = link_safe_heading(name);
        self.headings
            .iter()
            .find(|heading| link_safe_heading(&heading.text).eq_ignore_ascii_case(&needle))
    }

    /// Returns whether the document declares a tag, ignoring case.
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        let needle = tag.trim().trim_start_matches('#').to_lowercase();
        self.tags
            .iter()
            .any(|candidate| candidate.name.to_lowercase() == needle)
    }
}

/// The text a heading can be written as in a `[[Note#Heading]]` link.
///
/// A wikilink inside the heading becomes its display text, link delimiters
/// and heading syntax become spaces, and whitespace is collapsed.
#[must_use]
pub fn link_safe_heading(heading: &str) -> String {
    let mut unwrapped = String::with_capacity(heading.len());
    let mut rest = heading;
    while let Some(start) = rest.find("[[") {
        unwrapped.push_str(rest.get(..start).unwrap_or_default());
        let after = rest.get(start + 2..).unwrap_or_default();
        let Some(end) = after.find("]]") else {
            unwrapped.push_str(rest.get(start..).unwrap_or_default());
            rest = "";
            break;
        };
        let parts = parse_wikilink_body(after.get(..end).unwrap_or_default());
        if let Some(alias) = parts.alias {
            unwrapped.push_str(&alias);
        } else {
            unwrapped.push_str(&parts.target);
        }
        rest = after.get(end + 2..).unwrap_or_default();
    }
    unwrapped.push_str(rest);

    let mut out = String::with_capacity(unwrapped.len());
    let mut pending_space = false;
    for character in unwrapped.chars() {
        if matches!(character, '|' | '#' | '^' | '[' | ']') || character.is_whitespace() {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(character);
        }
    }
    out
}

/// Where a line stands relative to an open `%%` block comment.
enum CommentProgress {
    Outside,
    Inside,
    /// The comment closed; visible text resumes at this byte.
    Closed(usize),
}

fn non_empty_line(text: &str) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![text.to_owned()]
    }
}

/// What the next line needs to know about the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LastLine {
    Blank,
    /// A setext underline may follow.
    Paragraph,
    IndentedCode,
    Other,
}

/// Block structure carried from line to line.
struct BlockContext {
    last: LastLine,
    /// Whether unindented lines continue a list item or quote.
    lazy: bool,
    in_list: bool,
}

impl BlockContext {
    const fn new() -> Self {
        Self {
            last: LastLine::Blank,
            lazy: false,
            in_list: false,
        }
    }

    /// Stops a setext underline from applying to the last line.
    fn end_paragraph(&mut self) {
        if self.last == LastLine::Paragraph {
            self.last = LastLine::Other;
        }
    }

    /// Records a line outside fences and comments; returns whether it is
    /// indented code.
    fn observe(&mut self, line: &str) -> bool {
        if line.trim().is_empty() {
            self.lazy = false;
            self.last = LastLine::Blank;
            return false;
        }
        let (indent, trimmed) = leading_indent(line);
        let indented = indent > MAX_HEADING_INDENT;
        let after_blank = self.last == LastLine::Blank;
        let thematic = !indented && is_thematic_break(trimmed);
        let heading = heading_at(line, 0).is_some();
        let mut indented_code = false;
        if !thematic && is_list_item(trimmed) && (!indented || self.in_list) {
            self.lazy = true;
            self.in_list = true;
        } else {
            indented_code = indented
                && !self.in_list
                && matches!(self.last, LastLine::Blank | LastLine::IndentedCode);
            if after_blank && indent == 0 {
                self.in_list = false;
            }
            if thematic || heading {
                self.lazy = false;
            } else if !indented && trimmed.starts_with('>') {
                self.lazy = true;
            }
        }
        self.last = if indented_code {
            LastLine::IndentedCode
        } else if self.lazy || thematic || heading || (indented && self.in_list) {
            LastLine::Other
        } else {
            LastLine::Paragraph
        };
        indented_code
    }
}

/// Returns whether unindented `text` starts with a list marker.
fn is_list_item(text: &str) -> bool {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if (1..=9).contains(&digits) {
        text.get(digits..)
            .and_then(|rest| rest.strip_prefix(['.', ')']))
    } else {
        text.strip_prefix(['-', '*', '+'])
    };
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// Returns whether unindented `text` is a `***`, `---` or `___` rule.
fn is_thematic_break(text: &str) -> bool {
    let mut marks = text.chars().filter(|ch| !ch.is_whitespace());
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

/// An open fenced code block: its marker, run length, quote depth and column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenFence {
    marker: u8,
    len: usize,
    quotes: usize,
    column: usize,
}

/// Fenced and indented code state from line to line, including fences inside
/// blockquotes, callouts and list items.
#[derive(Debug)]
pub(crate) struct FenceState {
    open: Option<OpenFence>,
    /// Content column of the list item the current line may continue.
    list: usize,
    /// Whether an indented line here starts or continues indented code.
    may_indent: bool,
}

impl Default for FenceState {
    fn default() -> Self {
        Self::new()
    }
}

impl FenceState {
    const fn new() -> Self {
        Self {
            open: None,
            list: 0,
            may_indent: true,
        }
    }

    const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Returns whether `line` is a fence delimiter, fenced content, or
    /// indented code.
    pub(crate) fn consumes(&mut self, line: &str) -> bool {
        if let Some(open) = self.open {
            let (depth, rest) = strip_quote_markers(line, open.quotes);
            if depth == open.quotes {
                let (column, rest) = leading_indent(rest);
                let run = rest.bytes().take_while(|byte| *byte == open.marker).count();
                if column <= open.column.saturating_add(MAX_HEADING_INDENT)
                    && run >= open.len
                    && rest.get(run..).is_some_and(|tail| tail.trim().is_empty())
                {
                    self.open = None;
                    self.may_indent = true;
                }
                return true;
            }
            // The quote ended, and the fence with it.
            self.open = None;
        }
        let (quotes, rest) = strip_quote_markers(line, usize::MAX);
        let (column, rest) = leading_indent(rest);
        if rest.is_empty() {
            self.may_indent = true;
            return false;
        }
        if column < self.list {
            self.list = 0;
        }
        if self.may_indent && column >= self.list.saturating_add(4) {
            return true;
        }
        self.may_indent = false;
        let prefix = lists::parse_prefix(rest);
        let (column, rest) = if prefix.marker.is_some() {
            self.list = column.saturating_add(prefix.content);
            let cut = prefix.content.min(rest.len());
            (self.list, rest.get(cut..).unwrap_or(""))
        } else if column > self.list.saturating_add(MAX_HEADING_INDENT) {
            return false;
        } else {
            (column, rest)
        };
        if let Some((marker, len)) = fence::fence_marker(rest) {
            self.open = Some(OpenFence {
                marker,
                len,
                quotes,
                column,
            });
            return true;
        }
        false
    }
}

/// Removes up to `max` `>` markers, returning how many and the rest.
fn strip_quote_markers(line: &str, max: usize) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    while depth < max {
        let (indent, trimmed) = leading_indent(rest);
        let Some(after) = trimmed
            .strip_prefix('>')
            .filter(|_| indent <= MAX_HEADING_INDENT)
        else {
            break;
        };
        rest = after.strip_prefix([' ', '\t']).unwrap_or(after);
        depth += 1;
    }
    (depth, rest)
}

struct BodyScanner {
    headings: Vec<Heading>,
    links: Vec<WikiLink>,
    inline_tags: Vec<Tag>,
    tag_spans: Vec<InlineTagSpan>,
    block_ids: Vec<BlockId>,
    callouts: Vec<Callout>,
    highlights: Vec<Highlight>,
    comments: Vec<Comment>,
    warnings: Vec<ParseWarning>,
    fences: FenceState,
    block_comment: Option<BlockCommentState>,
    context: BlockContext,
    scanned: Vec<ScannedLink>,
}

/// Accumulated text for a multi-line `%%` comment.
struct BlockCommentState {
    start_line: u32,
    lines: Vec<String>,
}

impl BodyScanner {
    const fn new(warnings: Vec<ParseWarning>) -> Self {
        Self {
            headings: Vec::new(),
            links: Vec::new(),
            inline_tags: Vec::new(),
            tag_spans: Vec::new(),
            block_ids: Vec::new(),
            callouts: Vec::new(),
            highlights: Vec::new(),
            comments: Vec::new(),
            warnings,
            fences: FenceState::new(),
            block_comment: None,
            context: BlockContext::new(),
            scanned: Vec::new(),
        }
    }

    fn scan_body(&mut self, body: &str, body_first_line: u32, bom_bytes: usize) {
        let mut last_line = body_first_line;
        let mut previous: Option<(u32, &str)> = None;
        for (index, raw_line) in body.split('\n').enumerate() {
            let line_number = u32::try_from(index)
                .map_or(u32::MAX, |offset| body_first_line.saturating_add(offset));
            let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
            if !line.is_empty() {
                last_line = line_number;
            }
            let may_underline = self.context.last == LastLine::Paragraph
                && !self.fences.is_open()
                && self.block_comment.is_none();
            let heading = may_underline
                .then(|| setext_heading(previous, line))
                .flatten();
            let underline = heading.is_some();
            self.headings.extend(heading);
            self.scan_line(line, line_number, bom_bytes);
            if underline {
                self.context.end_paragraph();
            }
            previous = Some((line_number, line));
        }
        if let Some(state) = self.block_comment.take() {
            let text = state.lines.join("\n");
            self.comments.push(Comment {
                text: text.trim_end_matches('\n').to_owned(),
                start_line: state.start_line,
                end_line: last_line,
            });
        }
    }

    fn scan_line(&mut self, line: &str, line_number: u32, bom_bytes: usize) {
        // Bytes hidden because a block comment closed on this line.
        let resume = match self.continue_block_comment(line, line_number) {
            CommentProgress::Outside => None,
            CommentProgress::Inside => return,
            CommentProgress::Closed(end) => Some(end),
        };
        self.context.end_paragraph();
        if resume.is_none() && self.fences.consumes(line) {
            // A fence ends any list item or quote paragraph.
            self.context.lazy = false;
            return;
        }
        let indented_code = resume.is_none() && self.context.observe(line);

        let visible = resume.map_or(Cow::Borrowed(line), |end| {
            mask_spans(line, &[LinkSpan { start: 0, end }])
        });
        let masked_code = mask_inline_code(&visible);
        let (mut comment_spans, opener) =
            scan_inline_comments(line, &masked_code, line_number, &mut self.comments);
        if let Some(start) = opener.filter(|_| !indented_code) {
            let rest = line.get(start.saturating_add(2)..).unwrap_or("");
            self.block_comment = Some(BlockCommentState {
                start_line: line_number,
                lines: non_empty_line(rest),
            });
            comment_spans.push(LinkSpan {
                start,
                end: line.len(),
            });
        }

        // Only the start of a line can begin a heading or callout, and text
        // from an unmatched `%%` on belongs to the comment.
        let mut is_heading = false;
        let mut callout_header = false;
        if resume.is_none() {
            let head = self
                .block_comment
                .as_ref()
                .and(opener)
                .and_then(|end| line.get(..end))
                .unwrap_or(line);
            if let Some(heading) = heading_at(head, line_number) {
                self.headings.push(heading);
                is_heading = true;
            }
            if let Some(header) = parse_callout_header(head) {
                self.push_callout(header, line, line_number);
                callout_header = true;
            }
        }

        let masked = if comment_spans.is_empty() {
            masked_code
        } else {
            mask_spans(&masked_code, &comment_spans)
        };

        if !callout_header
            && !is_heading
            && let Some((id, span)) = trailing_block_id(&masked)
        {
            self.block_ids.push(BlockId {
                id,
                line: line_number,
                column: column_of(line, span.start),
                span,
            });
        }

        scan_highlights_into(&masked, line_number, &mut self.highlights);
        self.scan_links_and_tags(line, &masked, line_number, bom_bytes);
    }

    /// Appends a line to an open block comment, reporting where it closed.
    fn continue_block_comment(&mut self, line: &str, line_number: u32) -> CommentProgress {
        let Some(state) = self.block_comment.as_mut() else {
            return CommentProgress::Outside;
        };
        let Some(close) = line.find("%%") else {
            state.lines.push(line.to_owned());
            return CommentProgress::Inside;
        };
        state
            .lines
            .extend(non_empty_line(line.get(..close).unwrap_or("")));
        let start_line = state.start_line;
        let text = state.lines.join("\n");
        self.block_comment = None;
        self.comments.push(Comment {
            text,
            start_line,
            end_line: line_number,
        });
        CommentProgress::Closed(close.saturating_add(2))
    }

    fn push_callout(&mut self, header: CalloutHeader, line: &str, line_number: u32) {
        let mut header = header;
        let block_id = if let Some((id, span)) = trailing_block_id(&header.title) {
            let absolute = LinkSpan {
                start: header.title_span.start.saturating_add(span.start),
                end: header.title_span.start.saturating_add(span.end),
            };
            self.block_ids.push(BlockId {
                id: id.clone(),
                line: line_number,
                column: column_of(line, absolute.start),
                span: absolute,
            });
            header.title.truncate(span.start);
            let trimmed_len = header.title.trim_end().len();
            header.title.truncate(trimmed_len);
            let title_end = header.title_span.start.saturating_add(header.title.len());
            header.title_span.end = title_end;
            header.span.end = title_end;
            Some(id)
        } else {
            None
        };
        self.callouts.push(Callout {
            canonical_type: canonical_callout_type(&header.callout_type),
            callout_type: header.callout_type,
            metadata: header.metadata,
            fold: header.fold,
            title: header.title,
            block_id,
            line: line_number,
            column: column_of(line, header.span.start),
            span: header.span,
        });
    }

    fn scan_links_and_tags(
        &mut self,
        line: &str,
        masked: &str,
        line_number: u32,
        bom_bytes: usize,
    ) {
        self.scanned.clear();
        scan_links_into(line, masked, line_number, &mut self.scanned);
        // `split.body` has any leading BOM stripped, so spans found on the
        // first body line are shifted back to match the raw note content.
        // Tag masking below must keep operating on the unshifted spans.
        let tag_mask = mask_link_spans(masked, &self.scanned);
        if line_number == 1 && bom_bytes > 0 {
            for parsed in &mut self.scanned {
                parsed.link.span.start = parsed.link.span.start.saturating_add(bom_bytes);
                parsed.link.span.end = parsed.link.span.end.saturating_add(bom_bytes);
            }
        }
        let warnings = &mut self.warnings;
        for parsed in &mut self.scanned {
            warnings.append(&mut parsed.warnings);
        }
        let scanned = &mut self.scanned;
        let links = &mut self.links;
        #[allow(
            clippy::iter_with_drain,
            reason = "draining reuses the per-line scan buffer instead of reallocating it"
        )]
        links.extend(scanned.drain(..).map(|parsed| parsed.link));
        if tag_mask.contains('#') {
            let tag_mask = mask_destinations_and_html(&tag_mask);
            scan_tags_into(
                &tag_mask,
                line_number,
                &mut self.inline_tags,
                &mut self.tag_spans,
            );
        }
    }
}

/// A parsed `> [!type] Title` callout header, relative to its line.
struct CalloutHeader {
    callout_type: String,
    metadata: Vec<String>,
    fold: Option<CalloutFold>,
    title: String,
    title_span: LinkSpan,
    span: LinkSpan,
}

/// Parses a callout header after stripping any blockquote markers.
fn parse_callout_header(line: &str) -> Option<CalloutHeader> {
    let mut offset = 0usize;
    let mut saw_quote = false;
    loop {
        let rest = line.get(offset..)?;
        let trimmed = rest.trim_start_matches([' ', '\t']);
        offset = offset.saturating_add(rest.len().saturating_sub(trimmed.len()));
        if !trimmed.starts_with('>') {
            break;
        }
        saw_quote = true;
        offset = offset.saturating_add(1);
        if line
            .get(offset..)
            .is_some_and(|tail| tail.starts_with([' ', '\t']))
        {
            offset = offset.saturating_add(1);
        }
    }
    if !saw_quote {
        return None;
    }
    let rest = line.get(offset..)?;
    let marker = crate::callouts::parse_marker(rest)?;
    let fold = marker.fold;
    let fold_len = usize::from(fold.is_some());
    let tail = rest.get(marker.len..)?.get(fold_len..)?;
    if !tail.is_empty() && !tail.starts_with([' ', '\t']) {
        return None;
    }
    let title_lead = tail.len().saturating_sub(tail.trim_start().len());
    let title = tail.trim();
    let header_end = offset.saturating_add(marker.len).saturating_add(fold_len);
    let title_start = header_end.saturating_add(title_lead);
    let title_end = title_start.saturating_add(title.len());
    Some(CalloutHeader {
        callout_type: marker.type_name,
        metadata: marker.metadata,
        fold,
        title: title.to_owned(),
        title_span: LinkSpan {
            start: title_start,
            end: title_end,
        },
        span: LinkSpan {
            start: offset,
            end: title_end.max(header_end),
        },
    })
}

/// Counts leading indentation columns using `CommonMark` tab stops and returns
/// the unindented remainder of `line`.
fn leading_indent(line: &str) -> (usize, &str) {
    let mut columns = 0usize;
    let mut index = 0usize;
    for byte in line.bytes() {
        match byte {
            b' ' => columns = columns.saturating_add(1),
            // CommonMark advances to the next four-column tab stop.
            b'\t' => columns = columns.saturating_add(4 - columns % 4),
            _ => break,
        }
        index = index.saturating_add(1);
    }
    (columns, &line[index..])
}

/// Scans `%%...%%` pairs on one line, recording them and returning their spans
/// plus the offset of an unmatched opening `%%`.
fn scan_inline_comments(
    line: &str,
    masked: &str,
    line_number: u32,
    comments: &mut Vec<Comment>,
) -> (Vec<LinkSpan>, Option<usize>) {
    let mut spans = Vec::new();
    let mut search = 0;
    while let Some(relative) = masked.get(search..).and_then(|rest| rest.find("%%")) {
        let start = search.saturating_add(relative);
        if is_escaped(masked, start) {
            search = start.saturating_add(2);
            continue;
        }
        let content_start = start.saturating_add(2);
        let Some(relative_close) = masked.get(content_start..).and_then(|rest| rest.find("%%"))
        else {
            return (spans, Some(start));
        };
        let close = content_start.saturating_add(relative_close);
        let end = close.saturating_add(2);
        let text = line.get(content_start..close).unwrap_or("");
        comments.push(Comment {
            text: text.to_owned(),
            start_line: line_number,
            end_line: line_number,
        });
        spans.push(LinkSpan { start, end });
        search = end;
    }
    (spans, None)
}

/// Replaces the given byte spans with spaces while preserving offsets.
fn mask_spans<'a>(line: &'a str, spans: &[LinkSpan]) -> Cow<'a, str> {
    if spans.is_empty() {
        return Cow::Borrowed(line);
    }
    let mut masked = String::with_capacity(line.len());
    let mut cursor = 0;
    for span in spans {
        let start = span.start.min(line.len());
        let end = span.end.min(line.len());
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

/// Scans one masked line for `==highlight==` spans.
fn scan_highlights_into(masked: &str, line_number: u32, highlights: &mut Vec<Highlight>) {
    let bytes = masked.as_bytes();
    let mut search = 0;
    while let Some(relative) = masked.get(search..).and_then(|rest| rest.find("==")) {
        let start = search.saturating_add(relative);
        let follows_equals = start
            .checked_sub(1)
            .and_then(|index| bytes.get(index))
            .is_some_and(|byte| *byte == b'=');
        if is_escaped(masked, start) || follows_equals {
            search = start.saturating_add(2);
            continue;
        }
        let content_start = start.saturating_add(2);
        let Some(relative_close) = masked.get(content_start..).and_then(|rest| rest.find("=="))
        else {
            break;
        };
        let close = content_start.saturating_add(relative_close);
        let end = close.saturating_add(2);
        let followed_by_equals = bytes.get(end) == Some(&b'=');
        let opens_into_space = masked
            .get(content_start..close)
            .is_some_and(|text| text.starts_with(char::is_whitespace));
        let closes_after_space = masked
            .get(content_start..close)
            .is_some_and(|text| text.ends_with(char::is_whitespace));
        if close == content_start || followed_by_equals || opens_into_space || closes_after_space {
            search = content_start;
            continue;
        }
        let raw = masked.get(content_start..close).unwrap_or("");
        let (color, text) = match HighlightColor::leading(raw) {
            Some((color, color_len)) => (Some(color), raw.get(color_len..).unwrap_or("")),
            None => (None, raw),
        };
        highlights.push(Highlight {
            text: text.to_owned(),
            color,
            line: line_number,
            span: LinkSpan { start, end },
        });
        search = end;
    }
}

/// Returns whether the character at `index` is escaped by a backslash.
fn is_escaped(text: &str, index: usize) -> bool {
    let mut backslashes = 0;
    let mut cursor = index;
    while cursor > 0 && text.as_bytes().get(cursor.saturating_sub(1)) == Some(&b'\\') {
        backslashes += 1;
        cursor = cursor.saturating_sub(1);
    }
    backslashes & 1 == 1
}

/// Extracts a trailing ` ^id` marker from a line.
fn trailing_block_id(masked: &str) -> Option<(String, LinkSpan)> {
    let trimmed = masked.trim_end_matches([' ', '\t']);
    let caret = trimmed.rfind('^')?;
    let id = trimmed.get(caret.saturating_add(1)..)?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    let before = trimmed.get(..caret)?;
    let whole_line = before.trim().is_empty();
    if !whole_line && !before.ends_with([' ', '\t']) {
        return None;
    }
    Some((
        id.to_owned(),
        LinkSpan {
            start: caret,
            end: trimmed.len(),
        },
    ))
}
