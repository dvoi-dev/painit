//! Markdown structure extraction for `painit` notes.
//!
//! The parser is intentionally focused on the structures the application needs:
//! ATX headings, `[[wikilinks]]`, and inline `#tags`. Fenced code blocks and
//! inline code spans are masked so their contents never produce phantom links or
//! tags. Everything else stays untouched so raw editing remains lossless.

use std::borrow::Cow;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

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

        let mut scanner = BodyScanner::new(warnings);
        scanner.scan_body(split.body, split.body_first_line, split.bom_bytes);

        let BodyScanner {
            headings,
            links,
            inline_tags,
            block_ids,
            callouts,
            highlights,
            comments,
            warnings,
            ..
        } = scanner;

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
    #[must_use]
    pub fn find_heading(&self, name: &str) -> Option<&Heading> {
        let needle = name.trim();
        self.headings
            .iter()
            .find(|heading| heading.text.trim().eq_ignore_ascii_case(needle))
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

/// Mutable state for one pass over a note body.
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
            fences: FenceState { open: None },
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
    let after = rest.strip_prefix("[!")?;
    let close = after.find(']')?;
    let raw = after.get(..close)?;
    if raw.is_empty() || raw.contains('[') {
        return None;
    }
    let callout_type = raw.trim();
    let mut tail = after.get(close.saturating_add(1)..)?;
    let fold = match tail.chars().next() {
        Some('-') => Some(CalloutFold::Collapsed),
        Some('+') => Some(CalloutFold::Expanded),
        _ => None,
    };
    let fold_len = usize::from(fold.is_some());
    if fold.is_some() {
        tail = tail.get(1..)?;
    }
    if !tail.is_empty() && !tail.starts_with([' ', '\t']) {
        return None;
    }
    let title_lead = tail.len().saturating_sub(tail.trim_start().len());
    let title = tail.trim();
    let header_end = offset
        .saturating_add(2)
        .saturating_add(close)
        .saturating_add(1)
        .saturating_add(fold_len);
    let title_start = header_end.saturating_add(title_lead);
    let title_end = title_start.saturating_add(title.len());
    Some(CalloutHeader {
        callout_type: callout_type.to_owned(),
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

/// Fenced code state from line to line, including fences inside blockquotes
/// and callouts.
#[derive(Debug, Default)]
pub(crate) struct FenceState {
    /// The open fence and the number of quote markers around it.
    open: Option<(usize, Fence)>,
}

impl FenceState {
    const fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Returns whether `line` is a fence delimiter or fenced content.
    pub(crate) fn consumes(&mut self, line: &str) -> bool {
        if let Some((depth, fence)) = self.open {
            let (found, rest) = strip_quote_markers(line, depth);
            if found == depth {
                if closes_fence(rest, fence) {
                    self.open = None;
                }
                return true;
            }
            // The quote ended, and the fence with it.
            self.open = None;
        }
        let (depth, rest) = strip_quote_markers(line, usize::MAX);
        self.open = fence_start(rest).map(|fence| (depth, fence));
        self.is_open()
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

/// Parsed link plus any warnings produced while scanning it.
struct ScannedLink {
    link: WikiLink,
    warnings: Vec<ParseWarning>,
}

/// Returns the heading a setext underline turns the previous paragraph line
/// into (`===` is H1, `---` is H2).
fn setext_heading(previous: Option<(u32, &str)>, underline: &str) -> Option<Heading> {
    let (line_number, previous) = previous?;
    let text = previous.trim();
    if text.is_empty()
        || heading_at(previous, line_number).is_some()
        || text.starts_with(['>', '#', '`', '~', '|', '<'])
        || text.starts_with("%%")
    {
        return None;
    }
    let (indent, underline) = leading_indent(underline);
    if indent > MAX_HEADING_INDENT {
        return None;
    }
    let underline = underline.trim_end();
    let first = underline.chars().next()?;
    if underline.is_empty() || !underline.chars().all(|ch| ch == first) {
        return None;
    }
    let level = match first {
        '=' => HeadingLevel::H1,
        '-' => HeadingLevel::H2,
        _ => return None,
    };
    Some(Heading {
        level,
        text: text.to_owned(),
        line: line_number,
    })
}

/// Returns a heading when `line` is an ATX heading outside indented code.
fn heading_at(line: &str, line_number: u32) -> Option<Heading> {
    let (indent, trimmed) = leading_indent(line);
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

/// The destination of a `[text](path)` link, an `![](path)` embed, or a
/// `[label]: path` definition that names a file in the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownLink {
    /// One-based line of the note.
    pub line: u32,
    /// Bytes of the path inside the line, without `<>` and without `#heading`.
    pub span: LinkSpan,
    /// The path with `%20` and the like decoded.
    pub path: String,
    /// Whether the destination is written inside `<` and `>`.
    pub bracketed: bool,
}

/// Lists the Markdown links to vault files in `source`, skipping frontmatter,
/// code, and web addresses.
#[must_use]
pub fn markdown_links(source: &str) -> Vec<MarkdownLink> {
    let split = split_document(source);
    let mut links = Vec::new();
    let mut fences = FenceState::default();
    for (index, line) in source.split('\n').enumerate() {
        let number = u32::try_from(index).map_or(u32::MAX, |index| index.saturating_add(1));
        if number < split.body_first_line {
            continue;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        // A BOM would hide a fence or definition on the first line.
        let bom = if number == 1 { split.bom_bytes } else { 0 };
        let line = line.get(bom..).unwrap_or(line);
        if fences.consumes(line) || !line.contains(']') {
            continue;
        }
        let masked = mask_inline_code(line);
        let definition = masked
            .trim_start()
            .starts_with('[')
            .then(|| masked.find("]:"))
            .flatten();
        let starts = masked
            .match_indices("](")
            .map(|(at, _)| at)
            .chain(definition)
            .map(|at| at.saturating_add(2));
        for start in starts {
            if let Some((span, bracketed)) = destination(&masked, start)
                && let Some(raw) = line.get(span.start..span.end)
                && !raw.is_empty()
                && !raw.contains("://")
                && !raw.starts_with("mailto:")
            {
                links.push(MarkdownLink {
                    line: number,
                    path: crate::attachments::percent_decode(raw),
                    span: LinkSpan {
                        start: span.start.saturating_add(bom),
                        end: span.end.saturating_add(bom),
                    },
                    bracketed,
                });
            }
        }
    }
    links.sort_by_key(|link| (link.line, link.span.start));
    links
}

/// The distinct paths [`markdown_links`] finds.
fn file_links(source: &str) -> Vec<String> {
    if !source.contains("](") && !source.contains("]:") {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    markdown_links(source)
        .into_iter()
        .map(|link| link.path)
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

/// Finds the path of the link destination that begins at byte `start`.
fn destination(line: &str, start: usize) -> Option<(LinkSpan, bool)> {
    let rest = line.get(start..)?;
    let start = start.saturating_add(rest.len().saturating_sub(rest.trim_start().len()));
    let rest = rest.trim_start();
    if let Some(inner) = rest.strip_prefix('<') {
        let inner = inner.get(..inner.find('>')?)?;
        let start = start.saturating_add(1);
        let end = start.saturating_add(inner.find('#').unwrap_or(inner.len()));
        return Some((LinkSpan { start, end }, true));
    }
    let mut depth = 0_usize;
    let mut length = rest.len();
    for (at, character) in rest.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth > 0 => depth = depth.saturating_sub(1),
            ')' | ' ' | '\t' => {
                length = at;
                break;
            }
            _ => {}
        }
    }
    let raw = rest.get(..length)?;
    let end = start.saturating_add(raw.find('#').unwrap_or(raw.len()));
    Some((LinkSpan { start, end }, false))
}

/// Detects the opening line of a fenced code block.
fn fence_start(line: &str) -> Option<Fence> {
    let (indent, trimmed) = leading_indent(line);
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
    // CommonMark forbids backticks in the info string of a backtick fence;
    // such a line is inline code with an unclosed run instead.
    if marker == b'`' && trimmed.get(len..).is_some_and(|rest| rest.contains('`')) {
        return None;
    }
    Some(Fence { marker, len })
}

/// Returns whether `line` closes `fence`.
fn closes_fence(line: &str, fence: Fence) -> bool {
    let (indent, trimmed) = leading_indent(line);
    if indent > MAX_HEADING_INDENT {
        return false;
    }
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
    // Collect every backtick run once. Pairing each run with the next run of
    // equal length is the CommonMark rule; precomputing those links makes the
    // pass linear even for adversarial runs.
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes.get(cursor) != Some(&b'`') {
            cursor = cursor.saturating_add(1);
            continue;
        }
        let mut len = 0;
        while bytes.get(cursor.saturating_add(len)) == Some(&b'`') {
            len = len.saturating_add(1);
        }
        runs.push((cursor, len));
        cursor = cursor.saturating_add(len);
    }
    if runs.len() < 2 {
        return Cow::Borrowed(line);
    }

    let mut next_same = vec![None; runs.len()];
    let mut last_seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (index, (_, len)) in runs.iter().enumerate().rev() {
        if let Some(slot) = next_same.get_mut(index) {
            *slot = last_seen.insert(*len, index);
        }
    }

    let mut masked = bytes.to_vec();
    let mut index = 0;
    while index < runs.len() {
        let Some(open_run) = runs.get(index) else {
            break;
        };
        if let Some(close) = next_same.get(index).copied().flatten()
            && let Some(close_run) = runs.get(close)
        {
            let open_start = open_run.0;
            let close_end = close_run.0.saturating_add(close_run.1);
            if let Some(slice) = masked.get_mut(open_start..close_end) {
                slice.fill(b' ');
            }
            index = close.saturating_add(1);
        } else {
            index = index.saturating_add(1);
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

/// Blanks Markdown link destinations, HTML tags and comments, and autolinks,
/// where a `#` is a fragment or a colour rather than a tag.
fn mask_destinations_and_html(line: &str) -> Cow<'_, str> {
    let mut spans: Vec<LinkSpan> = line
        .match_indices("](")
        .filter_map(|(at, _)| {
            let start = at.saturating_add(2);
            let end = closing_parenthesis(line, start)?;
            Some(LinkSpan { start, end })
        })
        .collect();
    spans.extend(line.match_indices('<').filter_map(|(start, _)| {
        let end = start.saturating_add(html_len(line.get(start..)?)?);
        Some(LinkSpan { start, end })
    }));
    spans.extend(definition_destination(line));
    spans.sort_by_key(|span| span.start);
    mask_spans(line, &spans)
}

/// The offset of the `)` ending the link destination and title at `start`.
fn closing_parenthesis(line: &str, start: usize) -> Option<usize> {
    let rest = line.get(start..)?;
    let bracketed = rest.trim_start().strip_prefix('<');
    let skipped = match bracketed {
        Some(inner) => rest.len().saturating_sub(inner.len()) + inner.find('>')?,
        None => 0,
    };
    let mut depth = 0_usize;
    for (at, character) in rest.get(skipped..)?.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth == 0 => return Some(start + skipped + at),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The destination of a `[label]: destination` definition.
fn definition_destination(line: &str) -> Option<LinkSpan> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with('[') || trimmed.starts_with("[^") {
        return None;
    }
    let after = line.find("]:")?.saturating_add(2);
    let rest = line.get(after..)?;
    let start = after + rest.len().saturating_sub(rest.trim_start().len());
    let destination = line.get(start..)?;
    let length = destination
        .find(char::is_whitespace)
        .unwrap_or(destination.len());
    Some(LinkSpan {
        start,
        end: start.saturating_add(length),
    })
}

/// The byte length of the HTML tag, comment or autolink `text` starts with.
fn html_len(text: &str) -> Option<usize> {
    if let Some(comment) = text.strip_prefix("<!--") {
        return comment.find("-->").map(|end| end + 7);
    }
    let rest = text.strip_prefix('<')?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if !rest.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        return None;
    }
    let mut rest = rest
        .trim_start_matches(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'));
    if let Some(address) = rest.strip_prefix(':') {
        let end = address.find(|ch: char| ch == '>' || ch == '<' || ch.is_whitespace())?;
        let tail = address.get(end..)?.strip_prefix('>')?;
        return Some(text.len().saturating_sub(tail.len()));
    }
    // Attributes, each preceded by whitespace.
    loop {
        let trimmed = rest.trim_start();
        if let Some(tail) = trimmed
            .strip_prefix("/>")
            .or_else(|| trimmed.strip_prefix('>'))
        {
            return Some(text.len().saturating_sub(tail.len()));
        }
        let is_name = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-');
        if trimmed.len() == rest.len() || !trimmed.starts_with(is_name) {
            return None;
        }
        rest = trimmed.trim_start_matches(is_name);
        if let Some(value) = rest.trim_start().strip_prefix('=') {
            let value = value.trim_start();
            rest = match value.chars().next()? {
                quote @ ('"' | '\'') => value.get(1..)?.split_once(quote)?.1,
                _ => value.trim_start_matches(|ch: char| {
                    !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '=' | '<' | '>' | '`')
                }),
            };
        }
    }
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
                        // Only the unclosed opener is a link construct. Masking
                        // the rest of the line would hide real `#tags` after it.
                        end: start.saturating_add(2),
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
    let parts = parse_wikilink_body(raw);
    let heading = match parts.subpath {
        Some(LinkSubpath::Headings(headings)) if !headings.is_empty() => Some(headings.join("#")),
        Some(LinkSubpath::Block(block)) => Some(format!("^{block}")),
        None | Some(LinkSubpath::Headings(_)) => None,
    };
    if parts.target.is_empty() && heading.is_none() {
        return None;
    }
    Some((parts.target, heading, parts.alias))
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
fn scan_tags_into(
    masked: &str,
    line_number: u32,
    tags: &mut Vec<Tag>,
    spans: &mut Vec<InlineTagSpan>,
) {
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
        if !is_tag_character(first) {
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

        let name = masked.get(start.saturating_add(1)..end).unwrap_or("");
        if !name.is_empty() && name.chars().any(|candidate| !candidate.is_ascii_digit()) {
            tags.push(Tag {
                name: name.to_owned(),
                source: TagSource::Inline,
                line: Some(line_number),
            });
            spans.push(InlineTagSpan {
                name: name.to_owned(),
                line: line_number,
                span: LinkSpan { start, end },
            });
        }
    }
}

/// Lists every inline `#tag` of a note with its line and byte span.
///
/// Spans are measured against the line after any leading UTF-8 BOM is
/// stripped, matching the spans [`WikiLink`] carries on the first line.
#[must_use]
pub fn inline_tag_spans(source: &str) -> Vec<InlineTagSpan> {
    let split = split_document(source);
    let mut scanner = BodyScanner::new(Vec::new());
    scanner.scan_body(split.body, split.body_first_line, split.bom_bytes);
    scanner.tag_spans
}

/// Returns whether `character` may follow the start of a tag.
fn is_tag_boundary(previous: Option<char>) -> bool {
    previous.is_none_or(|character| {
        !character.is_alphanumeric() && !matches!(character, '#' | '\\' | '/' | '_')
    })
}

/// Returns whether `character` is valid inside an inline tag.
fn is_tag_character(character: char) -> bool {
    character.is_alphanumeric()
        || matches!(character, '_' | '-' | '/')
        || (!character.is_ascii() && !character.is_whitespace())
}

/// Returns the byte length of an inline `#tag` at the start of `text`, or
/// `None` when `text` does not start with a tag.
///
/// The rules match the document scanner: the `#` must be followed by a tag
/// character, and the name needs at least one non-digit character.
#[must_use]
pub fn inline_tag_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix('#')?;
    let len = tag_name_len(body);
    if len == 0 {
        return None;
    }
    body.get(..len)?
        .chars()
        .any(|character| !character.is_ascii_digit())
        .then_some(len.saturating_add(1))
}

/// Returns the byte length of the tag name at the start of `text`.
///
/// A tag name is a run of tag characters; it may be empty.
#[must_use]
pub fn tag_name_len(text: &str) -> usize {
    text.char_indices()
        .take_while(|(_, character)| is_tag_character(*character))
        .map(|(index, character)| index.saturating_add(character.len_utf8()))
        .last()
        .unwrap_or(0)
}

/// Merges inline and frontmatter tags, deduplicating case-insensitively.
fn merge_tags(inline: &[Tag], frontmatter: &Frontmatter) -> Vec<Tag> {
    let mut seen = BTreeSet::new();
    let mut tags = Vec::new();

    for tag in inline {
        let key = tag.name.to_lowercase();
        if seen.insert(key) {
            tags.push(tag.clone());
        }
    }
    for name in &frontmatter.tags {
        let key = name.to_lowercase();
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
    use super::{
        CalloutFold, CalloutType, Document, HeadingLevel, HighlightColor, LinkSubpath, TagSource,
        WarningKind, callout_default_title, canonical_callout_type, inline_tag_len,
        parse_wikilink_body,
    };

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
    fn mid_line_comment_closes_on_a_later_line() {
        let document = Document::parse(
            "Intro %% draft [[Hidden]]\nhidden\n%%\n## Real heading\n[[Target]] #tag\n",
            "note",
        );
        let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
        assert_eq!(targets, ["Target"]);
        assert_eq!(document.headings.len(), 1);
        assert!(document.has_tag("tag"));
        let comment = document.comments.first().expect("comment");
        assert_eq!((comment.start_line, comment.end_line), (1, 3));
    }

    #[test]
    fn text_after_a_closing_block_comment_is_parsed() {
        let source = "%%\nx\n%% see [[Target]] #tag %% a\n[[Hidden]]\nb %% [[Last]]\n";
        let document = Document::parse(source, "note");
        let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
        assert_eq!(targets, ["Target", "Last"]);
        assert!(document.has_tag("tag"));
        let link = document.links.first().expect("link");
        let third_line = source.lines().nth(2).expect("third line");
        assert_eq!(
            third_line.get(link.span.start..link.span.end),
            Some("[[Target]]")
        );
    }

    #[test]
    fn unmatched_percent_pairs_in_code_or_escapes_open_no_comment() {
        for source in [
            "`%%` then\n[[Target]]\n",
            "100\\%% done\n[[Target]]\n",
            "text\n\n    printf(\"%%\");\n\n[[Target]]\n",
        ] {
            let document = Document::parse(source, "note");
            assert_eq!(document.links.len(), 1, "{source:?}");
            assert!(document.comments.is_empty(), "{source:?}");
        }
        let nested = Document::parse("- item\n\n    %%\n    [[Hidden]]\n    %%\n", "note");
        assert_eq!(nested.links, Vec::new());
    }

    #[test]
    fn fences_inside_quotes_and_callouts_hide_their_contents() {
        let source = "> [!example]\n> ```c\n> #include <stdio.h>\n> x = a[[0]];\n> [p](a.png)\n> ```\n\
                      > > ~~~\n> > [[Nested]] #nested\n> > ~~~\n> [[Real]] #real\n";
        let document = Document::parse(source, "note");
        let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
        assert_eq!(targets, ["Real"]);
        let tags: Vec<_> = document.tags.iter().map(|tag| &tag.name).collect();
        assert_eq!(tags, ["real"]);
        assert_eq!(document.file_links, Vec::<String>::new());
    }

    #[test]
    fn a_quoted_fence_ends_with_its_quote() {
        let source = "> ```\n> code\n[[After]] [p](a.png)\n```\n> ```\n[[Hidden]]\n```\n[[Last]]\n";
        let document = Document::parse(source, "note");
        let targets: Vec<_> = document.links.iter().map(|link| &link.target).collect();
        assert_eq!(targets, ["After", "Last"]);
        assert_eq!(document.file_links, ["a.png"]);
    }

    #[test]
    fn setext_underlines_need_a_paragraph_above() {
        for source in [
            "- buy milk\n---\n",
            "* a\n===\n",
            "+ a\n-\n",
            "1. one\n---\n",
            "2) two\n===\n",
            "- a\nlazy\n---\n",
            "- a\n\n    nested\n---\n",
            "> quote\nlazy\n===\n",
            "***\n===\n",
            "text\n\n    code\n---\n",
            "text\n    ---\n",
            "```\ncode\n```\n---\n",
            "%% c %%\n---\n",
        ] {
            let document = Document::parse(source, "note");
            assert!(document.headings.is_empty(), "{source:?}");
            assert_eq!(document.title, "note", "{source:?}");
        }
    }

    #[test]
    fn setext_headings_after_paragraphs_are_kept() {
        let source = "Title\n===\n---\n- item\n```\n```\nAfter fence\n===\n- item\n\nSection\n   ---  \n# A\nB\n---\n";
        let document = Document::parse(source, "note");
        let texts: Vec<_> = document
            .headings
            .iter()
            .map(|heading| &heading.text)
            .collect();
        assert_eq!(texts, ["Title", "After fence", "Section", "A", "B"]);
    }

    #[test]
    fn destinations_and_html_attributes_are_not_tags() {
        let source = "- [Setup](#setup) [b](<#two words> \"see #title\") [c](#My (old) #Heading)\n\
                      <span style=\"color: #ff0000\">x</span> <a href='#top' data-x=#y>\n\
                      <http://e.com/(#auto)> <!-- #hidden -->\n[ref]: #defined\n";
        let document = Document::parse(source, "note");
        assert!(document.tags.is_empty(), "{:?}", document.tags);
    }

    #[test]
    fn tags_around_links_and_html_are_kept() {
        let source = "[#text](url) (#paren) <b>#bold</b> a <b and #less > c\n[^1]: #footnote\n";
        let document = Document::parse(source, "note");
        let tags: Vec<_> = document.tags.iter().map(|tag| &tag.name).collect();
        assert_eq!(tags, ["text", "paren", "bold", "less", "footnote"]);
    }

    #[test]
    fn table_escaped_pipes_leave_no_backslash() {
        let source = "| [[My Alias\\|x]] | [[Note#Section\\|y]] | [[Note#^id\\|z]] |\n";
        let document = Document::parse(source, "note");
        let parts: Vec<_> = document
            .links
            .iter()
            .map(|link| (link.target.as_str(), link.heading.as_deref()))
            .collect();
        assert_eq!(
            parts,
            [
                ("My Alias", None),
                ("Note", Some("Section")),
                ("Note", Some("^id")),
            ]
        );
        assert_eq!(parse_wikilink_body("a\\|b").alias.as_deref(), Some("b"));
    }

    #[test]
    fn a_bom_does_not_hide_a_fence_or_definition_on_the_first_line() {
        let fenced = "\u{feff}```\ncode\n```\n[pic](img.png)\n";
        assert_eq!(Document::parse(fenced, "note").file_links, ["img.png"]);
        for source in ["\u{feff}[pic](img.png)\n", "\u{feff}[ref]: img.png\n"] {
            let links = super::markdown_links(source);
            let link = links.first().expect("link");
            assert_eq!(
                source.get(link.span.start..link.span.end),
                Some("img.png"),
                "{source:?}"
            );
        }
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
    fn an_unclosed_link_does_not_hide_later_tags() {
        let document = Document::parse("[[unclosed #real\n", "note");
        assert_eq!(document.links.len(), 1);
        assert_eq!(document.warnings.len(), 1);
        assert!(document.has_tag("real"));
    }

    #[test]
    fn tabs_and_unicode_whitespace_are_not_heading_indent() {
        let document = Document::parse("\t# tabbed\n\u{a0}# non-breaking\n# real\n", "note");
        let headings: Vec<_> = document
            .headings
            .iter()
            .map(|heading| heading.text.as_str())
            .collect();
        assert_eq!(headings, ["real"]);
    }

    #[test]
    fn closing_fences_may_be_indented_at_most_three_spaces() {
        let source = "```\n# still code\n    ```\n# also code\n```\n# after\n";
        let document = Document::parse(source, "note");
        let headings: Vec<_> = document
            .headings
            .iter()
            .map(|heading| heading.text.as_str())
            .collect();
        assert_eq!(headings, ["after"]);
    }

    #[test]
    fn backtick_info_strings_reject_backticks() {
        let document = Document::parse("```a`b\n# heading\n", "note");
        let headings: Vec<_> = document
            .headings
            .iter()
            .map(|heading| heading.text.as_str())
            .collect();
        assert_eq!(headings, ["heading"]);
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

    #[test]
    fn wikilinks_support_nested_headings_blocks_and_embeds() {
        let source = "[[Note#H1#H2|Alias]] [[Note#^abc-1]] [[#^local]] ![[image.png|300]]\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.links.len(), 4);

        let nested = document.links.first().expect("nested heading link");
        assert_eq!(nested.target, "Note");
        assert_eq!(nested.heading.as_deref(), Some("H1#H2"));
        assert_eq!(nested.heading_path(), ["H1", "H2"]);
        assert_eq!(nested.alias.as_deref(), Some("Alias"));

        let block = document.links.get(1).expect("block link");
        assert_eq!(block.heading.as_deref(), Some("^abc-1"));
        assert_eq!(block.block_id(), Some("abc-1"));
        assert!(block.is_block_reference());

        let local = document.links.get(2).expect("same-note block link");
        assert_eq!(local.target, "");
        assert_eq!(local.block_id(), Some("local"));

        let embed = document.links.get(3).expect("embed");
        assert!(embed.embed);
        assert_eq!(embed.target, "image.png");
        assert_eq!(embed.alias.as_deref(), Some("300"));
    }

    #[test]
    fn wikilink_body_parts_are_exposed_for_resolution() {
        let nested = parse_wikilink_body("Note#H1#H2|Alias");
        assert_eq!(nested.target, "Note");
        assert_eq!(
            nested.subpath,
            Some(LinkSubpath::Headings(vec![
                "H1".to_owned(),
                "H2".to_owned()
            ]))
        );
        assert_eq!(nested.alias.as_deref(), Some("Alias"));

        let block = parse_wikilink_body("#^abc");
        assert_eq!(block.target, "");
        assert_eq!(block.subpath, Some(LinkSubpath::Block("abc".to_owned())));
        assert_eq!(block.alias, None);
    }

    #[test]
    fn callouts_capture_type_alias_fold_title_and_block_id() {
        let source = "> [!tip]- Custom title\n> body\n> [!warning]+\n> [!tldr] Summary\n\
                      > [!note] Title ^note-1\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.callouts.len(), 4);

        let first = document.callouts.first().expect("tip callout");
        assert_eq!(first.callout_type, "tip");
        assert_eq!(first.canonical_type, CalloutType::Tip);
        assert_eq!(first.fold, Some(CalloutFold::Collapsed));
        assert_eq!(first.title, "Custom title");
        assert_eq!(first.line, 1);
        assert_eq!(first.display_title().as_ref(), "Custom title");

        let second = document.callouts.get(1).expect("warning callout");
        assert_eq!(second.canonical_type, CalloutType::Warning);
        assert_eq!(second.fold, Some(CalloutFold::Expanded));
        assert_eq!(second.title, "");
        assert_eq!(second.display_title().as_ref(), "Warning");

        let third = document.callouts.get(2).expect("abstract callout");
        assert_eq!(third.canonical_type, CalloutType::Abstract);
        assert_eq!(third.display_title().as_ref(), "Summary");

        let fourth = document.callouts.get(3).expect("block id callout");
        assert_eq!(fourth.title, "Title");
        assert_eq!(fourth.block_id.as_deref(), Some("note-1"));
        assert_eq!(document.block_ids.len(), 1);
        assert_eq!(
            document.block_ids.first().map(|id| id.id.as_str()),
            Some("note-1")
        );
    }

    #[test]
    fn callouts_and_comments_do_not_leak_out_of_verbatim_blocks() {
        let source = "```\n> [!note] fenced\n```\n%%\n> [!tip] hidden\n%%\n> [!info] real\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.callouts.len(), 1);
        assert_eq!(
            document
                .callouts
                .first()
                .map(|callout| callout.canonical_type),
            Some(CalloutType::Info)
        );
        assert_eq!(document.comments.len(), 1);
        assert_eq!(
            document
                .comments
                .first()
                .map(|comment| comment.text.as_str()),
            Some("> [!tip] hidden")
        );
    }

    #[test]
    fn highlights_parse_plain_and_coloured_spans() {
        let source = "==plain== ==🔴red== `==code==` \\==escaped== ==  ==\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.highlights.len(), 2);

        let plain = document.highlights.first().expect("plain highlight");
        assert_eq!(plain.text, "plain");
        assert_eq!(plain.color, None);

        let coloured = document.highlights.get(1).expect("coloured highlight");
        assert_eq!(coloured.text, "red");
        assert_eq!(coloured.color, Some(HighlightColor::Red));
    }

    #[test]
    fn tags_and_links_inside_highlights_are_still_visible() {
        let document = Document::parse("==see [[Note]] and #tag==\n", "stem");
        assert_eq!(document.links.len(), 1);
        assert!(document.has_tag("tag"));
        assert_eq!(document.highlights.len(), 1);
    }

    #[test]
    fn comments_are_parsed_inline_and_across_lines() {
        let source = "before %%hidden #no [[no]]%% after #yes\n%%\nblock [[no]] #no\n%%\nend\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.comments.len(), 2);

        let inline = document.comments.first().expect("inline comment");
        assert_eq!(inline.text, "hidden #no [[no]]");
        assert_eq!((inline.start_line, inline.end_line), (1, 1));

        let block = document.comments.get(1).expect("block comment");
        assert_eq!(block.text, "block [[no]] #no");
        assert_eq!((block.start_line, block.end_line), (2, 4));

        assert_eq!(document.links.len(), 0);
        let tags: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(tags, ["yes"]);
    }

    #[test]
    fn block_ids_attach_to_lines_and_can_stand_alone() {
        let source = "Paragraph text ^para-1\n^alone\nSentence\nNot an id ^bad!\n`code ^no`\n";
        let document = Document::parse(source, "stem");
        assert_eq!(document.block_ids.len(), 2);

        let paragraph = document.block_ids.first().expect("paragraph id");
        assert_eq!(paragraph.id, "para-1");
        assert_eq!(paragraph.line, 1);
        assert_eq!(paragraph.column, 16);

        let alone = document.block_ids.get(1).expect("standalone id");
        assert_eq!(alone.id, "alone");
        assert_eq!(alone.line, 2);
        assert_eq!(alone.column, 1);
    }

    #[test]
    fn unterminated_block_comment_is_flushed_at_eof() {
        let document = Document::parse("%%\nhidden\n", "stem");
        assert_eq!(document.comments.len(), 1);
        let comment = document.comments.first().expect("unterminated comment");
        assert_eq!(comment.text, "hidden");
        assert_eq!((comment.start_line, comment.end_line), (1, 2));
    }

    #[test]
    fn tags_allow_unicode_and_require_a_non_digit() {
        let document = Document::parse("#123 #abc123 #🔥 #naïve #nested/tag\n", "stem");
        let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["abc123", "🔥", "naïve", "nested/tag"]);
    }

    #[test]
    fn tags_deduplicate_and_match_ignoring_unicode_case() {
        let document = Document::parse("#Über #über\n", "stem");
        let names: Vec<_> = document.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, ["Über"]);
        assert!(document.has_tag("über"));
        assert!(document.has_tag("#ÜBER"));
    }

    #[test]
    fn inline_tag_len_matches_the_document_scanner() {
        assert_eq!(inline_tag_len("#tag"), Some(4));
        assert_eq!(inline_tag_len("#🔥"), Some(5));
        assert_eq!(inline_tag_len("#123"), None);
        assert_eq!(inline_tag_len("#123a"), Some(5));
        assert_eq!(inline_tag_len("#"), None);
        assert_eq!(inline_tag_len("tag"), None);
        assert_eq!(inline_tag_len("#nested/tag rest"), Some(11));
    }

    #[test]
    fn callout_aliases_and_default_titles_match_obsidian() {
        assert_eq!(canonical_callout_type("TLDR"), CalloutType::Abstract);
        assert_eq!(canonical_callout_type("cite"), CalloutType::Quote);
        assert_eq!(canonical_callout_type("custom"), CalloutType::Note);
        assert_eq!(callout_default_title("bad-type-two"), "Bad type two");
        assert_eq!(callout_default_title("bad_type"), "Bad_type");
    }
    #[test]
    fn setext_underlines_become_headings() {
        let document = Document::parse("Title\n=====\n\nSub\n---\n", "note");
        let headings: Vec<_> = document
            .headings
            .iter()
            .map(|heading| (heading.level, heading.text.as_str(), heading.line))
            .collect();
        assert_eq!(
            headings,
            [(HeadingLevel::H1, "Title", 1), (HeadingLevel::H2, "Sub", 4)]
        );
    }
}
