//! Markdown reading view: parser and GPUI renderer.
//!
//! The parser consumes the same UTF-8 source the editor shows in source mode,
//! strips any leading UTF-8 BOM and YAML frontmatter via
//! [`painit_core::split_document`], hides `%%comments%%`, and produces a
//! UI-free [`ParsedMarkdown`] AST that [`render_parsed_markdown`] turns into
//! styled GPUI views.
//!
//! The reading view follows rendered Markdown rules closely enough to be
//! useful rather than a subset:
//!
//! - **Blocks:** headings, paragraphs, horizontal rules, blockquotes,
//!   foldable callouts, nested lists, task lists, pipe tables, footnote
//!   definitions, fenced code, and note/image embeds.
//! - **Inline:** inline code, bold, italic, strikethrough, `==highlights==`
//!   (including the six colour emoji), `#tags`, `[[wikilinks]]` with heading
//!   and block subpaths, `[[note#^id]]` block references, `[text](url)`
//!   links, images, footnote references, and `![[embeds]]`.
//! - **Comments:** `%%inline%%` and block comments are hidden everywhere
//!   except inside fenced code, where they are literal text.
//! - **Fenced code:** highlighted with [`painit_highlight`] and painted
//!   from the painit theme, including the Prism post-tokenize hooks.
//!
//! Embeds that need the vault go through [`EmbedResolver`]. The historical
//! [`render_parsed_markdown_scaled`] entry point keeps its signature and
//! renders unresolved embeds as labelled placeholders, so callers that have
//! no vault still get a stable reading view.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, FontWeight, HighlightStyle, Hsla, IntoElement, ParentElement, SharedString, Styled,
    StyledText, TextAlign, div, img, prelude::*, px,
};

use painit_core::callouts::CalloutRegistry;
use painit_core::markdown::{
    CalloutFold, CalloutType, HighlightColor, callout_default_title, canonical_callout_type,
};

use crate::icons::{IconName, icon};
use crate::media::{self, MediaKind};
use crate::theme::{
    CONTENT_MAX_WIDTH, FONT_TEXT, FONT_UI_SMALL, LINE_HEIGHT_NORMAL, RADIUS_M, RADIUS_S, Theme,
    heading_style_scaled,
};

mod cache;
pub(crate) mod parse;
pub mod render;

#[cfg(test)]
mod tests;

pub use cache::{CanvasEmbed, EmbedCache};
pub use parse::{
    parse_markdown, parse_markdown_with_callouts, parse_note, parse_note_with_callouts,
};

/// Splits one pipe-table row into its cell texts, keeping escaped pipes.
#[must_use]
pub(crate) fn split_table_row(line: &str) -> Vec<String> {
    parse::split_table_row(line)
}

/// Whether these two lines are the header and delimiter row of a pipe table.
#[must_use]
pub(crate) fn is_table_start(header: &str, delimiter: &str) -> bool {
    parse::is_table_start(header, delimiter)
}
pub(crate) use render::{
    TableEditingRender, render_parsed_markdown_embedded,
    render_parsed_markdown_embedded_table_editing, render_parsed_markdown_embedded_with,
    syntax_color,
};
pub use render::{
    render_hover_preview, render_hover_preview_editing, render_hover_preview_with, render_markdown,
    render_parsed_markdown, render_parsed_markdown_hover, render_parsed_markdown_scaled,
    render_parsed_markdown_with, render_parsed_markdown_with_hover,
};

/// Maximum indentation depth applied visually to nested list items.
const MAX_VISUAL_INDENT_LEVEL: u16 = 8;

/// Pixels added per nested list indentation level.
const INDENT_STEP_PX: f32 = 16.0;

/// Embedded notes nest at most this deep.
const MAX_EMBED_DEPTH: usize = 4;

/// Callback invoked when a rendered wikilink or embed placeholder is clicked.
pub type LinkHandler = Rc<dyn Fn(String, &mut gpui::App)>;

/// Callback invoked when the pointer enters or leaves a rendered link.
///
/// The target is the link or embed target as written in the note, and the
/// boolean is `true` on hover start and `false` on hover end.
pub type LinkHoverHandler = Rc<dyn Fn(String, bool, &mut gpui::Window, &mut gpui::App)>;

/// `on_link` target prefix for a task checkbox click. The note's one-based
/// source line follows, then `:` and the note's path when it is embedded.
pub const TASK_TOGGLE_PREFIX: &str = "painit:task-toggle:";

/// A clicked task checkbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskToggle<'a> {
    /// One-based line in the note that holds the task.
    pub line: usize,
    /// Vault path of that note when it is embedded in the open one.
    pub embedded: Option<&'a str>,
}

/// Reads a [`TASK_TOGGLE_PREFIX`] target.
#[must_use]
pub fn task_toggle(target: &str) -> Option<TaskToggle<'_>> {
    let task = target.strip_prefix(TASK_TOGGLE_PREFIX)?;
    let (line, embedded) = match task.split_once(':') {
        Some((line, path)) => (line, Some(path)),
        None => (task, None),
    };
    Some(TaskToggle {
        line: line.parse().ok()?,
        embedded,
    })
}

/// What the reading view needs from the vault to inline embeds.
///
/// A caller with no vault passes `None`; embeds then render as labelled
/// placeholders rather than disappearing.
pub trait EmbedResolver {
    /// Resolves a link body to a vault path.
    fn resolve(&self, target: &str) -> Option<String>;
    /// Reads a Markdown file's text.
    fn read(&self, path: &str) -> Option<String>;
    /// Absolute path of a vault file, for images.
    fn absolute(&self, path: &str) -> Option<PathBuf>;
    /// The parsed note an embed shows, or `None` while it loads.
    ///
    /// Folds live in the parse, so a resolver that renders more than once
    /// returns the same one for an unchanged note.
    fn note(&self, path: &str, options: ReadingOptions) -> Option<Arc<ParsedMarkdown>> {
        Some(Arc::new(parse_note(
            &self.read(path).unwrap_or_default(),
            options,
        )))
    }
    /// The number of lines in a file, or `None` while it loads or is missing.
    fn note_lines(&self, path: &str) -> Option<usize> {
        self.read(path).map(|text| text.split('\n').count())
    }
    /// The picture of a `.canvas` file.
    fn canvas(&self, path: &str) -> CanvasEmbed {
        self.read(path)
            .and_then(|text| crate::canvas_view::minimap_of(&text))
            .map_or(CanvasEmbed::Empty, |minimap| {
                CanvasEmbed::Ready(Arc::new(minimap))
            })
    }
    /// Renders a PDF embed; `None` keeps the normal embed placeholder.
    ///
    /// The reader owns the page view and caches one GPUI entity per
    /// `path#page=N`, so the reading view only needs to ask for its element.
    #[allow(
        clippy::unused_self,
        reason = "The default keeps every existing resolver source-compatible; implementors \
                  override it when they have a PDF page view"
    )]
    fn render_pdf_embed(&self, _target: &str, _theme: &Theme) -> Option<AnyElement> {
        None
    }

    /// Renders a `.base` embed as an interactive bases view; `None` keeps the
    /// normal embed placeholder.
    #[allow(
        clippy::unused_self,
        reason = "The default keeps every existing resolver source-compatible; implementors \
                  override it when they can supply a bases view entity"
    )]
    fn render_base_embed(&self, _target: &str, _theme: &Theme) -> Option<AnyElement> {
        None
    }

    /// Renders an audio embed as a player card; `None` keeps the normal embed
    /// placeholder.
    #[allow(
        clippy::unused_self,
        reason = "The default keeps every existing resolver source-compatible; implementors \
                  override it when they can supply an audio player entity"
    )]
    fn render_audio_embed(&self, _target: &str, _theme: &Theme) -> Option<AnyElement> {
        None
    }
}

/// How a single line break inside a paragraph is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum LineBreaks {
    /// As a space, as standard Markdown does.
    #[default]
    Join,
    /// As a new line.
    Keep,
}

/// How the frontmatter appears at the top of a note in Reading view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PropertyDisplay {
    /// Not at all.
    #[default]
    Hidden,
    /// As a table of names and values.
    Table,
    /// As YAML.
    Source,
}

/// How wide the text of a note may get.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PageWidth {
    /// Limited to a comfortable line length.
    #[default]
    Readable,
    /// As wide as the pane.
    Full,
}

impl PageWidth {
    /// Limits the width of `element`.
    pub fn limit<E: Styled>(self, element: E) -> E {
        match self {
            Self::Readable => element.max_w(px(CONTENT_MAX_WIDTH)),
            Self::Full => element,
        }
    }
}

/// The settings Reading view follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ReadingOptions {
    /// Single line breaks.
    pub line_breaks: LineBreaks,
    /// Frontmatter.
    pub properties: PropertyDisplay,
    /// Text width.
    pub width: PageWidth,
}

impl ReadingOptions {
    /// Reads the options from `app.json`.
    #[must_use]
    pub fn from_app(app: &painit_core::settings::AppConfig) -> Self {
        Self {
            line_breaks: match app.strict_line_breaks {
                Some(false) => LineBreaks::Keep,
                Some(true) | None => LineBreaks::Join,
            },
            properties: match app.properties_in_document.as_deref() {
                Some("visible") => PropertyDisplay::Table,
                Some("source") => PropertyDisplay::Source,
                _ => PropertyDisplay::Hidden,
            },
            width: match app.readable_line_length {
                Some(false) => PageWidth::Full,
                Some(true) | None => PageWidth::Readable,
            },
        }
    }
}

/// UI-independent Markdown AST produced by [`parse_markdown`].
#[derive(Debug, Clone, Default)]
pub struct ParsedMarkdown {
    blocks: Vec<MarkdownBlock>,
    /// Byte offsets in the source where top-level thematic-break lines start.
    thematic_breaks: Vec<usize>,
    /// Callouts whose fold state the reader flipped, by document ordinal.
    ///
    /// Interior mutability keeps the state with the cached parse, so a fold
    /// survives a repaint but is discarded when the note is re-parsed.
    folded_callouts: Arc<Mutex<HashSet<usize>>>,
    options: ReadingOptions,
    callouts: Arc<CalloutRegistry>,
}

impl ParsedMarkdown {
    /// Returns the parsed block sequence in document order.
    #[must_use]
    pub fn blocks(&self) -> &[MarkdownBlock] {
        &self.blocks
    }

    /// The Callout Studio definitions this parse was rendered with.
    #[must_use]
    pub fn callouts(&self) -> &CalloutRegistry {
        &self.callouts
    }

    /// Returns the part of the note a `#heading` or `#^block` subpath names.
    ///
    /// `None` means the note has no such heading or block.
    #[must_use]
    pub fn section(&self, subpath: &str) -> Option<Self> {
        let blocks = render::embed_section(&self.blocks, subpath)?;
        Some(Self {
            blocks,
            thematic_breaks: Vec::new(),
            folded_callouts: Arc::new(Mutex::new(HashSet::new())),
            options: self.options,
            callouts: Arc::clone(&self.callouts),
        })
    }

    /// Byte offsets in the source where top-level thematic-break lines start.
    #[must_use]
    pub fn thematic_break_offsets(&self) -> &[usize] {
        &self.thematic_breaks
    }

    /// Returns the footnote definitions in the note, numbered by first
    /// reference, with their text flattened to one line.
    #[must_use]
    pub fn footnote_summaries(&self) -> Vec<FootnoteSummary> {
        let mut summaries = Vec::new();
        collect_footnotes(&self.blocks, &mut summaries);
        summaries.sort_by_key(|summary| summary.number);
        summaries
    }

    /// Targets of every block `.base` embed in document order, including
    /// embeds nested inside callouts, details, and footnotes.
    #[must_use]
    pub(crate) fn base_embed_targets(&self) -> Vec<String> {
        let mut targets = Vec::new();
        collect_base_embed_targets(&self.blocks, &mut targets);
        targets
    }

    /// Targets of every audio embed in document order, including embeds
    /// nested inside callouts, details, and footnotes.
    #[must_use]
    pub(crate) fn audio_embed_targets(&self) -> Vec<String> {
        let mut targets = Vec::new();
        collect_audio_embed_targets(&self.blocks, &mut targets);
        targets
    }
}

fn collect_base_embed_targets(blocks: &[MarkdownBlock], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            MarkdownBlock::Embed(embed) => {
                let target = embed.target.split('#').next().unwrap_or(&embed.target);
                let is_base = target
                    .rsplit_once('.')
                    .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("base"));
                if is_base && !out.iter().any(|existing| existing == target) {
                    out.push(target.to_owned());
                }
            }
            MarkdownBlock::Callout { blocks, .. }
            | MarkdownBlock::Details { blocks, .. }
            | MarkdownBlock::HtmlBlock { blocks } => collect_base_embed_targets(blocks, out),
            MarkdownBlock::Footnotes { notes } => {
                for note in notes {
                    collect_base_embed_targets(&note.blocks, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_audio_embed_targets(blocks: &[MarkdownBlock], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            MarkdownBlock::Embed(embed) => {
                let target = embed.target.split('#').next().unwrap_or(&embed.target);
                if crate::media::kind_for(target) == crate::media::MediaKind::Audio
                    && !out.iter().any(|existing| existing == target)
                {
                    out.push(target.to_owned());
                }
            }
            MarkdownBlock::Callout { blocks, .. }
            | MarkdownBlock::Details { blocks, .. }
            | MarkdownBlock::HtmlBlock { blocks } => collect_audio_embed_targets(blocks, out),
            MarkdownBlock::Footnotes { notes } => {
                for note in notes {
                    collect_audio_embed_targets(&note.blocks, out);
                }
            }
            _ => {}
        }
    }
}

/// One footnote as the footnotes sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteSummary {
    /// Number assigned by first reference.
    pub number: usize,
    /// The `[^label]` label.
    pub label: String,
    /// One-based source line of the definition.
    pub line: u32,
    /// Definition text with block and inline markup flattened to one line.
    pub text: String,
}

/// Collects footnote summaries from `blocks`, descending into callouts.
fn collect_footnotes(blocks: &[MarkdownBlock], out: &mut Vec<FootnoteSummary>) {
    for block in blocks {
        match block {
            MarkdownBlock::Footnotes { notes } => {
                for note in notes {
                    out.push(FootnoteSummary {
                        number: note.number,
                        label: note.label.clone(),
                        line: note.line,
                        text: collapse_whitespace(&blocks_text(&note.blocks)),
                    });
                }
            }
            MarkdownBlock::Callout { blocks, .. } => collect_footnotes(blocks, out),
            _ => {}
        }
    }
}

/// Flattens a block sequence into plain text for a one-line summary.
fn blocks_text(blocks: &[MarkdownBlock]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        let text = match block {
            MarkdownBlock::Blank
            | MarkdownBlock::HorizontalRule
            | MarkdownBlock::Footnotes { .. } => String::new(),
            MarkdownBlock::Math { tex } => tex.clone(),
            MarkdownBlock::Heading { inlines, .. }
            | MarkdownBlock::Blockquote { inlines }
            | MarkdownBlock::Paragraph { inlines } => inlines_text(inlines),
            MarkdownBlock::CodeBlock { lines, .. } => lines.join(" "),
            MarkdownBlock::Callout { title, blocks, .. } => {
                let body = blocks_text(blocks);
                if title.is_empty() {
                    body
                } else if body.is_empty() {
                    title.clone()
                } else {
                    format!("{title} {body}")
                }
            }
            MarkdownBlock::CalloutHeading { title, .. } => inlines_text(title),
            MarkdownBlock::Table { header, rows, .. } => header
                .iter()
                .chain(rows.iter().flatten())
                .map(|cell| inlines_text(cell))
                .collect::<Vec<_>>()
                .join(" "),
            MarkdownBlock::Embed(embed) => {
                embed.label.clone().unwrap_or_else(|| embed.target.clone())
            }
            MarkdownBlock::List { items } => items
                .iter()
                .map(|item| inlines_text(&item.inlines))
                .collect::<Vec<_>>()
                .join(" "),
            MarkdownBlock::Details {
                summary, blocks, ..
            } => {
                let body = blocks_text(blocks);
                let head = inlines_text(summary);
                if head.is_empty() {
                    body
                } else if body.is_empty() {
                    head
                } else {
                    format!("{head} {body}")
                }
            }
            MarkdownBlock::Preformatted { text } => text.clone(),
            MarkdownBlock::HtmlTable { caption, rows } => {
                let mut parts = Vec::new();
                if let Some(caption) = caption {
                    parts.push(inlines_text(caption));
                }
                for row in rows {
                    for cell in &row.cells {
                        parts.push(inlines_text(&cell.inlines));
                    }
                }
                parts.join(" ")
            }
            MarkdownBlock::HtmlBlock { blocks } => blocks_text(blocks),
        };
        if !text.trim().is_empty() {
            parts.push(text);
        }
    }
    parts.join(" ")
}

/// Flattens inline spans into their visible text.
pub(crate) fn inlines_text(inlines: &[InlineSpan]) -> String {
    inlines
        .iter()
        .map(|span| match span {
            InlineSpan::Text(text)
            | InlineSpan::Code(text)
            | InlineSpan::Bold(text)
            | InlineSpan::Italic(text)
            | InlineSpan::Strike(text)
            | InlineSpan::Tag(text)
            | InlineSpan::BlockRef(text)
            | InlineSpan::Highlight { text, .. }
            | InlineSpan::Math { tex: text, .. }
            | InlineSpan::Link { text, .. } => text.clone(),
            InlineSpan::WikiLink { target, label } => {
                if label.is_empty() {
                    target.clone()
                } else {
                    label.clone()
                }
            }
            InlineSpan::Embed(embed) => embed.label.clone().unwrap_or_else(|| embed.target.clone()),
            InlineSpan::FootnoteRef { number, .. } => format!("[{number}]"),
            InlineSpan::Html { children, .. } => inlines_text(children),
            InlineSpan::Image { alt, src, .. } => {
                if alt.is_empty() {
                    src.clone()
                } else {
                    alt.clone()
                }
            }
            InlineSpan::LineBreak => " ".to_owned(),
            InlineSpan::Callout {
                text, type_name, ..
            } => {
                if text.is_empty() {
                    callout_default_title(type_name)
                } else {
                    text.clone()
                }
            }
        })
        .collect::<String>()
}

/// Counts the visible characters of inline spans without building the text.
pub(crate) fn inlines_chars(inlines: &[InlineSpan]) -> usize {
    inlines
        .iter()
        .map(|span| match span {
            InlineSpan::Text(text)
            | InlineSpan::Code(text)
            | InlineSpan::Bold(text)
            | InlineSpan::Italic(text)
            | InlineSpan::Strike(text)
            | InlineSpan::Tag(text)
            | InlineSpan::BlockRef(text)
            | InlineSpan::Highlight { text, .. }
            | InlineSpan::Math { tex: text, .. }
            | InlineSpan::Link { text, .. } => text.chars().count(),
            InlineSpan::WikiLink { target, label } => {
                if label.is_empty() {
                    target.chars().count()
                } else {
                    label.chars().count()
                }
            }
            InlineSpan::Embed(embed) => embed
                .label
                .as_deref()
                .unwrap_or(embed.target.as_str())
                .chars()
                .count(),
            InlineSpan::FootnoteRef { number, .. } => number.to_string().len().saturating_add(2),
            InlineSpan::Html { children, .. } => inlines_chars(children),
            InlineSpan::Image { alt, src, .. } => {
                if alt.is_empty() {
                    src.chars().count()
                } else {
                    alt.chars().count()
                }
            }
            InlineSpan::LineBreak => 1,
            InlineSpan::Callout {
                text, type_name, ..
            } => {
                if text.is_empty() {
                    callout_default_title(type_name).chars().count()
                } else {
                    text.chars().count()
                }
            }
        })
        .sum()
}

/// Collapses runs of whitespace into single spaces and trims the ends.
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One top-level Markdown block in [`ParsedMarkdown`].
#[derive(Debug, Clone, PartialEq)]
pub enum MarkdownBlock {
    /// Vertical spacer corresponding to an empty line.
    Blank,
    /// Horizontal rule (`---`, `***`, `___`).
    HorizontalRule,
    /// `$$...$$` display math, typeset by `painit-rich`.
    Math {
        /// TeX source without the delimiters.
        tex: String,
    },
    /// ATX heading (`#`..`######`) with parsed inline runs.
    Heading {
        /// Heading level from `1` to `6`.
        level: u8,
        /// Inline spans inside the heading.
        inlines: Vec<InlineSpan>,
    },
    /// Fenced code block (`` ``` `` or `~~~`).
    CodeBlock {
        /// Optional info-string language label.
        language: Option<String>,
        /// Raw code lines without fences.
        lines: Vec<String>,
    },
    /// Consecutive `>` blockquote lines joined into a single paragraph.
    Blockquote {
        /// Inline spans inside the blockquote.
        inlines: Vec<InlineSpan>,
    },
    /// A `> [!type]` callout, foldable by clicking its header.
    Callout {
        /// Type exactly as written.
        type_name: String,
        /// Metadata words written after `|`, such as `pink` in `[!note|pink]`.
        metadata: Vec<String>,
        /// Canonical type with aliases folded.
        callout_type: CalloutType,
        /// Header title, or the derived default when empty.
        title: String,
        /// `+` or `-` written after the type.
        fold: Option<CalloutFold>,
        /// Nested blocks inside the callout.
        blocks: Vec<Self>,
        /// Document ordinal used for fold state.
        index: usize,
    },
    /// A `## [!type] Title` heading callout, which remains a real heading.
    CalloutHeading {
        /// Heading level from `1` to `6`.
        level: u8,
        /// Type exactly as written.
        type_name: String,
        /// Metadata words written after `|`.
        metadata: Vec<String>,
        /// Header title with inline formatting.
        title: Vec<InlineSpan>,
    },
    /// A pipe table.
    Table {
        /// Header cells.
        header: Vec<Vec<InlineSpan>>,
        /// Per-column alignment from the delimiter row.
        alignments: Vec<TableAlignment>,
        /// Body rows.
        rows: Vec<Vec<Vec<InlineSpan>>>,
    },
    /// An embed on a line of its own.
    Embed(Embed),
    /// The footnote section gathered at the end of the note.
    Footnotes {
        /// Definitions in first-reference order.
        notes: Vec<Footnote>,
    },
    /// Contiguous sequence of list items.
    List {
        /// Ordered or unordered items in source order.
        items: Vec<ListItem>,
    },
    /// Paragraph of wrapped inline runs.
    Paragraph {
        /// Inline spans inside the paragraph.
        inlines: Vec<InlineSpan>,
    },
    /// An HTML `<details>` block, open or folded.
    Details {
        /// Whether the element carries `open`.
        open: bool,
        /// The `<summary>` heading, or empty when none was written.
        summary: Vec<InlineSpan>,
        /// Blocks inside the panel.
        blocks: Vec<MarkdownBlock>,
        /// Document ordinal used for fold state.
        index: usize,
    },
    /// An HTML `<pre>` block whose whitespace is kept.
    Preformatted {
        /// Raw text inside `<pre>`.
        text: String,
    },
    /// An HTML table with spanning cells and an optional caption.
    HtmlTable {
        /// `<caption>` content, when present.
        caption: Option<Vec<InlineSpan>>,
        /// Header and body rows in source order.
        rows: Vec<HtmlTableRow>,
    },
    /// An HTML block wrapper (`div`, `section`, `p`, ...) around nested blocks.
    HtmlBlock {
        /// Blocks parsed from the wrapper's inner HTML.
        blocks: Vec<MarkdownBlock>,
    },
}

/// One row of an HTML table.
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlTableRow {
    /// Cells in source order.
    pub cells: Vec<HtmlTableCell>,
}

/// One cell of an HTML table.
#[derive(Debug, Clone, PartialEq)]
pub struct HtmlTableCell {
    /// Number of columns the cell covers (`colspan`, at least 1).
    pub colspan: usize,
    /// Number of rows the cell covers (`rowspan`, at least 1).
    pub rowspan: usize,
    /// Whether the cell was a `<th>`.
    pub header: bool,
    /// Horizontal alignment from `align` or `style`.
    pub alignment: TableAlignment,
    /// Parsed inline content.
    pub inlines: Vec<InlineSpan>,
}

/// One item inside a [`MarkdownBlock::List`].
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// Unordered or ordered marker.
    pub marker: ListMarker,
    /// Zero-based nesting level derived from leading indentation.
    pub indent_level: usize,
    /// One-based source line, for toggling a checkbox in the file.
    pub line: usize,
    /// Optional task-list checkbox state.
    pub task: Option<TaskState>,
    /// Inline spans inside the list item body.
    pub inlines: Vec<InlineSpan>,
}

/// Completion state of a Markdown task-list checkbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// `[ ]` unchecked task item.
    Unchecked,
    /// `[x]` or `[X]` checked task item.
    Checked,
    /// Any other character inside the brackets (`[?]`, `[-]`, `[>]`, ...).
    Custom(char),
}

/// A parsed list marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListMarker {
    /// Bullet marker (`-`, `*`, or `+`).
    Unordered,
    /// Numbered marker (`1.`, `2.`, ...).
    Ordered(usize),
}

/// Column alignment from a table's delimiter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlignment {
    /// `---`
    None,
    /// `:--`
    Left,
    /// `:-:`
    Center,
    /// `--:`
    Right,
}

/// An embedded note or image.
#[derive(Debug, Clone, PartialEq)]
pub struct Embed {
    /// Link body: `Note`, `Note#Heading`, `Note#^id`, or `image.png`.
    pub target: String,
    /// Display alias when the embed carries one.
    pub label: Option<String>,
    /// Whether the target names an image.
    pub image: bool,
    /// `|300` width hint in pixels.
    pub width: Option<f32>,
    /// `|300x200` height hint in pixels.
    pub height: Option<f32>,
}

/// One footnote definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Footnote {
    /// Number assigned by first reference.
    pub number: usize,
    /// The `[^label]` label.
    pub label: String,
    /// One-based source line of the definition.
    pub line: u32,
    /// The definition's blocks.
    pub blocks: Vec<MarkdownBlock>,
}

/// One inline run inside a heading, paragraph, blockquote, or list item.
#[derive(Debug, Clone, PartialEq)]
pub enum InlineSpan {
    /// Unstyled plain text.
    Text(String),
    /// Monospace inline code span (`` `...` ``).
    Code(String),
    /// `$...$` or `$$...$$`, typeset by `painit-rich`.
    Math {
        /// TeX source without the delimiters.
        tex: String,
        /// `$$` display math rather than inline `$`.
        display: bool,
    },
    /// Bold span (`**...**` or `__...__`).
    Bold(String),
    /// Italic span (`*...*` or `_..._`).
    Italic(String),
    /// Strikethrough span (`~~...~~`).
    Strike(String),
    /// `==highlight==`, optionally colour-tagged with a leading emoji.
    Highlight {
        /// Highlighted text without the delimiters or colour emoji.
        text: String,
        /// One of the six highlight colours.
        color: Option<HighlightColor>,
    },
    /// `#tag`.
    Tag(String),
    /// Clickable `[[target]]` or `[[target|label]]` wikilink.
    WikiLink {
        /// Target note identifier or name, including any subpath.
        target: String,
        /// Display label shown in preview.
        label: String,
    },
    /// `[text](url)`.
    Link {
        /// Visible link text.
        text: String,
        /// Destination.
        url: String,
    },
    /// An inline `![[...]]` or `![](path)` embed.
    Embed(Embed),
    /// `[^label]`.
    FootnoteRef {
        /// Assigned footnote number.
        number: usize,
        /// The label as written.
        label: String,
    },
    /// `((block-id))` or a trailing `^block-id`.
    BlockRef(String),
    /// An HTML element with formatting from its tag and inline `style`.
    Html {
        /// The formatting the element carries.
        style: HtmlStyle,
        /// Parsed content nested inside the element.
        children: Vec<InlineSpan>,
    },
    /// An HTML `<img>` element.
    Image {
        /// Image source, as written in `src`.
        src: String,
        /// Alt text.
        alt: String,
        /// Optional title.
        title: Option<String>,
    },
    /// An HTML `<br>` line break.
    LineBreak,
    /// An inline callout: `[!type]`, `[!type|meta]`, or `[!type]{Text}`.
    Callout {
        /// Type exactly as written.
        type_name: String,
        /// Metadata words written after `|`.
        metadata: Vec<String>,
        /// Visible pill text, or empty to use the definition's name.
        text: String,
    },
}

/// Formatting applied by an HTML tag or its inline `style` attribute.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HtmlStyle {
    /// `<sup>` or `vertical-align: super`.
    pub sup: bool,
    /// `<sub>` or `vertical-align: sub`.
    pub sub: bool,
    /// `<small>` or a smaller `font-size`.
    pub small: bool,
    /// Bold weight (`<b>`, `<strong>`, `font-weight`).
    pub bold: bool,
    /// Italic slant (`<i>`, `<em>`, `font-style`).
    pub italic: bool,
    /// Underline (`<u>`, `<ins>`, `text-decoration`).
    pub underline: bool,
    /// Strikethrough (`<s>`, `<del>`, `text-decoration`).
    pub strike: bool,
    /// CSS text colour, kept as written for the renderer to parse.
    pub color: Option<String>,
    /// CSS background colour, kept as written.
    pub background: Option<String>,
}

impl HtmlStyle {
    /// Whether the style changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.sup
            && !self.sub
            && !self.small
            && !self.bold
            && !self.italic
            && !self.underline
            && !self.strike
            && self.color.is_none()
            && self.background.is_none()
    }

    /// Combines an outer style with the inner tag's style.
    pub fn merge(&mut self, inner: &Self) {
        self.sup |= inner.sup;
        self.sub |= inner.sub;
        self.small |= inner.small;
        self.bold |= inner.bold;
        self.italic |= inner.italic;
        self.underline |= inner.underline;
        self.strike |= inner.strike;
        if inner.color.is_some() {
            self.color.clone_from(&inner.color);
        }
        if inner.background.is_some() {
            self.background.clone_from(&inner.background);
        }
    }
}
