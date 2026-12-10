// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Markdown reading view: parser and GPUI renderer.
//!
//! The parser consumes the same UTF-8 source the editor shows in source mode,
//! strips any leading UTF-8 BOM and YAML frontmatter via
//! [`painit_core::split_document`], hides `%%comments%%`, and produces a
//! UI-free [`ParsedMarkdown`] AST that [`render_parsed_markdown`] turns into
//! styled GPUI views.
//!
//! The reading view follows Obsidian's rendered Markdown closely enough to be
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
//! - **Fenced code:** highlighted with [`painit_core::highlight`] and painted
//!   from the painit theme, including the Prism post-tokenize hooks.
//!
//! Embeds that need the vault go through [`EmbedResolver`]. The historical
//! [`render_parsed_markdown_scaled`] entry point keeps its signature and
//! renders unresolved embeds as labelled placeholders, so callers that have
//! no vault still get a stable reading view.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, FontWeight, HighlightStyle, Hsla, IntoElement, ParentElement, SharedString, Styled,
    StyledText, TextAlign, div, img, prelude::*, px,
};

use painit_core::markdown::{
    CalloutFold, CalloutType, HighlightColor, callout_default_title, canonical_callout_type,
};

use crate::icons::{IconName, icon};
use crate::media::{self, MediaKind};
use crate::theme::{
    CONTENT_MAX_WIDTH, FONT_TEXT, FONT_UI_SMALL, LINE_HEIGHT_NORMAL, RADIUS_M, RADIUS_S, Theme,
    heading_style_scaled,
};

/// Maximum indentation depth applied visually to nested list items.
const MAX_VISUAL_INDENT_LEVEL: u16 = 8;

/// Pixels added per nested list indentation level.
const INDENT_STEP_PX: f32 = 16.0;

/// Embedded notes nest at most this deep; Obsidian stops at a similar depth.
const MAX_EMBED_DEPTH: usize = 4;

/// Callback invoked when a rendered wikilink or embed placeholder is clicked.
pub type LinkHandler = Rc<dyn Fn(String, &mut gpui::App)>;

/// `on_link` target prefix for a task checkbox click, ending in the note's
/// one-based source line.
pub const TASK_TOGGLE_PREFIX: &str = "painit:task-toggle:";

/// Returns the line encoded in a [`TASK_TOGGLE_PREFIX`] target.
#[must_use]
pub fn task_toggle_line(target: &str) -> Option<usize> {
    target
        .strip_prefix(TASK_TOGGLE_PREFIX)?
        .parse::<usize>()
        .ok()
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
}

/// UI-independent Markdown AST produced by [`parse_markdown`].
#[derive(Debug, Clone, Default)]
pub struct ParsedMarkdown {
    blocks: Vec<MarkdownBlock>,
    /// Callouts whose fold state the reader flipped, by document ordinal.
    ///
    /// Interior mutability keeps the state with the cached parse, so a fold
    /// survives a repaint but is discarded when the note is re-parsed.
    folded_callouts: Arc<Mutex<HashSet<usize>>>,
}

impl ParsedMarkdown {
    /// Returns the parsed block sequence in document order.
    #[must_use]
    pub fn blocks(&self) -> &[MarkdownBlock] {
        &self.blocks
    }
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
        /// Canonical type with aliases folded.
        callout_type: CalloutType,
        /// Header title, or Obsidian's derived default when empty.
        title: String,
        /// `+` or `-` written after the type.
        fold: Option<CalloutFold>,
        /// Nested blocks inside the callout.
        blocks: Vec<Self>,
        /// Document ordinal used for fold state.
        index: usize,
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
        /// One of Obsidian's six highlight colours.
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
}

/// Parses a Markdown source string into a cacheable [`ParsedMarkdown`] AST.
#[must_use]
pub fn parse_markdown(source: &str) -> ParsedMarkdown {
    let split = painit_core::split_document(source);
    let body = split.body;
    let line_base = usize::try_from(split.body_first_line)
        .unwrap_or(1)
        .saturating_sub(1);
    let raw: Vec<String> = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    let lines = mask_comments(&raw);
    let mut footnotes = Footnotes::default();
    let blocks = parse_blocks(&lines, &mut footnotes, line_base);
    let mut blocks = blocks;
    append_footnotes(&mut blocks, footnotes, line_base);
    ParsedMarkdown {
        blocks,
        folded_callouts: Arc::new(Mutex::new(HashSet::new())),
    }
}

/// Renders a pre-parsed [`ParsedMarkdown`] AST into a GPUI element.
#[must_use]
pub fn render_parsed_markdown(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    on_link: &LinkHandler,
) -> AnyElement {
    render_parsed_markdown_scaled(parsed, theme, FONT_TEXT, on_link)
}

/// Renders a pre-parsed [`ParsedMarkdown`] AST at a custom body text size.
///
/// `body_size` scales the body text, headings, and code blocks from the
/// configured `appearance.json` base font size, so a vault's font setting
/// applies to preview panes as well as the source editor.
#[must_use]
pub fn render_parsed_markdown_scaled(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
) -> AnyElement {
    let ids = RenderIds::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        folds: &parsed.folded_callouts,
        resolver: None,
        ids: &ids,
        depth: 0,
        surface: SurfaceKind::Document,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note with a resolver for inline note and image embeds.
#[must_use]
pub fn render_parsed_markdown_with(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: &dyn EmbedResolver,
) -> AnyElement {
    let ids = RenderIds::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        folds: &parsed.folded_callouts,
        resolver: Some(resolver),
        ids: &ids,
        depth: 0,
        surface: SurfaceKind::Document,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note without outer document margins or `CONTENT_MAX_WIDTH`
/// centering, for inline live-preview widgets inside the editor.
#[must_use]
pub(crate) fn render_parsed_markdown_embedded(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
) -> AnyElement {
    let ids = RenderIds::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        folds: &parsed.folded_callouts,
        resolver: None,
        ids: &ids,
        depth: 0,
        surface: SurfaceKind::Nested,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note with an embed resolver and without outer document
/// margins or `CONTENT_MAX_WIDTH` centering, for inline live-preview widgets.
#[must_use]
pub(crate) fn render_parsed_markdown_embedded_with(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: &dyn EmbedResolver,
) -> AnyElement {
    let ids = RenderIds::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        folds: &parsed.folded_callouts,
        resolver: Some(resolver),
        ids: &ids,
        depth: 0,
        surface: SurfaceKind::Nested,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Parses and renders a Markdown source string into a block-level GPUI element.
#[must_use]
pub fn render_markdown(source: &str, theme: &Theme, on_link: &LinkHandler) -> AnyElement {
    let parsed = parse_markdown(source);
    render_parsed_markdown(&parsed, theme, on_link)
}

/// Renders a hover preview card for a note, with its title above the body.
#[must_use]
pub fn render_hover_preview(
    title: &str,
    source: &str,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
) -> AnyElement {
    let parsed = parse_markdown(source);
    let ids = RenderIds::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        folds: &parsed.folded_callouts,
        resolver: None,
        ids: &ids,
        depth: 0,
        surface: SurfaceKind::HoverCard,
    };
    div()
        .flex()
        .flex_col()
        .w(px(420.0))
        .max_h(px(360.0))
        .overflow_hidden()
        .bg(theme.surface_high)
        .border_1()
        .border_color(theme.border)
        .rounded(px(RADIUS_M))
        .shadow_lg()
        .child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(theme.divider)
                .text_size(px(FONT_UI_SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .id(SharedString::from(format!("hover-preview-{title}")))
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .child(render_blocks(&parsed.blocks, &ctx)),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Block parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Footnotes {
    definitions: Vec<(String, Vec<String>, usize)>,
    numbers: Vec<(String, usize)>,
    callouts: usize,
}

impl Footnotes {
    fn number_for(&mut self, label: &str) -> usize {
        if let Some((_, number)) = self.numbers.iter().find(|(name, _)| name == label) {
            return *number;
        }
        let number = self.numbers.len().saturating_add(1);
        self.numbers.push((label.to_owned(), number));
        number
    }

    const fn next_callout(&mut self) -> usize {
        let index = self.callouts;
        self.callouts = self.callouts.saturating_add(1);
        index
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "One block parser keeps the Obsidian block ordering visible in one place"
)]
fn parse_blocks(
    lines: &[String],
    footnotes: &mut Footnotes,
    line_base: usize,
) -> Vec<MarkdownBlock> {
    let mut blocks = Vec::new();
    let mut index = 0;
    while let Some(line) = lines.get(index).map(String::as_str) {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blocks.push(MarkdownBlock::Blank);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((marker, language)) = fence_start(trimmed) {
            let mut code = Vec::new();
            index = index.saturating_add(1);
            while let Some(next) = lines.get(index).map(String::as_str) {
                if closes_fence(next, marker) {
                    index = index.saturating_add(1);
                    break;
                }
                code.push(next.to_owned());
                index = index.saturating_add(1);
            }
            blocks.push(MarkdownBlock::CodeBlock {
                language,
                lines: code,
            });
            continue;
        }

        if let Some((tex, consumed)) = math_block(lines, index) {
            blocks.push(MarkdownBlock::Math { tex });
            index = index.saturating_add(consumed);
            continue;
        }

        if let Some((label, rest, consumed)) = footnote_definition(lines, index) {
            footnotes
                .definitions
                .push((label, rest, line_base.saturating_add(index)));
            index = index.saturating_add(consumed);
            continue;
        }

        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::HorizontalRule);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((level, text)) = atx_heading(trimmed) {
            let (text, block_ref) = split_block_ref(text);
            let mut inlines = parse_inlines_ctx(&text, footnotes);
            if let Some(id) = block_ref {
                inlines.push(InlineSpan::BlockRef(id));
            }
            blocks.push(MarkdownBlock::Heading { level, inlines });
            index = index.saturating_add(1);
            continue;
        }

        if let Some((table, consumed)) = parse_table(lines, index, footnotes) {
            blocks.push(table);
            index = index.saturating_add(consumed);
            continue;
        }

        if trimmed.starts_with('>') {
            let quote_start = index;
            let mut quote_lines = Vec::new();
            while let Some(next) = lines.get(index).map(String::as_str) {
                if !next.trim_start().starts_with('>') {
                    break;
                }
                quote_lines.push(next);
                index = index.saturating_add(1);
            }
            if let Some((type_name, fold, title)) = quote_lines
                .first()
                .and_then(|line| parse_callout_header(line.trim_start().trim_start_matches('>')))
            {
                let body: Vec<String> = quote_lines
                    .iter()
                    .skip(1)
                    .map(|line| strip_quote_prefix(line).to_owned())
                    .collect();
                let index = footnotes.next_callout();
                let children = parse_blocks(
                    &body,
                    footnotes,
                    line_base.saturating_add(quote_start).saturating_add(1),
                );
                blocks.push(MarkdownBlock::Callout {
                    type_name: type_name.clone(),
                    callout_type: canonical_callout_type(&type_name),
                    title,
                    fold,
                    blocks: children,
                    index,
                });
            } else {
                let joined = quote_lines
                    .iter()
                    .map(|line| strip_quote_prefix(line).trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                blocks.push(MarkdownBlock::Blockquote {
                    inlines: parse_inlines_ctx(&joined, footnotes),
                });
            }
            continue;
        }

        if let Some(embed) = block_embed(trimmed) {
            blocks.push(MarkdownBlock::Embed(embed));
            index = index.saturating_add(1);
            continue;
        }

        if list_marker_starts_list(trimmed) {
            let mut items = Vec::new();
            let mut next_index = index;
            while let Some(next) = lines.get(next_index).map(String::as_str) {
                let indent_level = leading_indent_columns(next) / 2;
                let trimmed_item = next.trim_start();
                let Some((marker, text)) = list_marker(trimmed_item) else {
                    break;
                };
                items.push(parse_list_item(
                    marker,
                    indent_level,
                    line_base.saturating_add(next_index).saturating_add(1),
                    text,
                    footnotes,
                ));
                next_index = next_index.saturating_add(1);
            }
            blocks.push(MarkdownBlock::List { items });
            index = next_index;
            continue;
        }

        let mut paragraph_lines = Vec::new();
        while let Some(next) = lines.get(index).map(String::as_str) {
            let next = next.trim();
            if next.is_empty()
                || fence_start(next).is_some()
                || math_block(lines, index).is_some()
                || atx_heading(next).is_some()
                || next.starts_with('>')
                || list_marker_starts_list(next)
                || is_horizontal_rule(next)
                || block_embed(next).is_some()
                || footnote_definition(lines, index).is_some()
                || table_starts(lines, index)
            {
                break;
            }
            paragraph_lines.push(next.to_owned());
            index = index.saturating_add(1);
        }
        let joined = paragraph_lines.join(" ");
        let (text, block_ref) = split_block_ref(&joined);
        let mut inlines = parse_inlines_ctx(&text, footnotes);
        if let Some(id) = block_ref {
            inlines.push(InlineSpan::BlockRef(id));
        }
        blocks.push(MarkdownBlock::Paragraph { inlines });
    }
    blocks
}

fn append_footnotes(blocks: &mut Vec<MarkdownBlock>, mut footnotes: Footnotes, line_base: usize) {
    if footnotes.definitions.is_empty() {
        return;
    }
    // A definition nobody referenced still gets a number, after the ones
    // that were referenced, so nothing silently disappears.
    let definitions = std::mem::take(&mut footnotes.definitions);
    let mut ordered: Vec<(String, Vec<String>, usize)> = Vec::new();
    for (label, lines, _line) in definitions {
        let number = footnotes.number_for(&label);
        ordered.push((label, lines, number));
    }
    ordered.sort_by_key(|(_, _, number)| *number);
    let notes = ordered
        .into_iter()
        .map(|(label, lines, number)| Footnote {
            number,
            label,
            blocks: parse_blocks(&lines, &mut footnotes, line_base),
        })
        .collect();
    blocks.push(MarkdownBlock::Footnotes { notes });
}

fn mask_comments(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut in_comment = false;
    let mut fence: Option<u8> = None;
    for line in lines {
        let trimmed = line.trim();
        if let Some(marker) = fence {
            out.push(line.clone());
            if closes_fence(trimmed, marker) {
                fence = None;
            }
            continue;
        }
        if let Some((marker, _)) = fence_start(trimmed) {
            fence = Some(marker);
            out.push(line.clone());
            continue;
        }
        let mut masked = String::with_capacity(line.len());
        let characters: Vec<char> = line.chars().collect();
        let mut cursor = 0_usize;
        let mut in_code = false;
        while cursor < characters.len() {
            if in_comment {
                if characters.get(cursor) == Some(&'%')
                    && characters.get(cursor.saturating_add(1)) == Some(&'%')
                {
                    in_comment = false;
                    cursor = cursor.saturating_add(2);
                } else {
                    cursor = cursor.saturating_add(1);
                }
                continue;
            }
            if !in_code
                && characters.get(cursor) == Some(&'%')
                && characters.get(cursor.saturating_add(1)) == Some(&'%')
            {
                in_comment = true;
                cursor = cursor.saturating_add(2);
                continue;
            }
            if characters.get(cursor) == Some(&'`') {
                let run = characters
                    .get(cursor..)
                    .map_or(0, |rest| rest.iter().take_while(|ch| **ch == '`').count());
                masked.extend(
                    characters
                        .get(cursor..cursor.saturating_add(run))
                        .unwrap_or(&[]),
                );
                if run == 1 {
                    in_code = !in_code;
                }
                cursor = cursor.saturating_add(run);
                continue;
            }
            if let Some(ch) = characters.get(cursor) {
                masked.push(*ch);
            }
            cursor = cursor.saturating_add(1);
        }
        out.push(masked);
    }
    out
}

fn strip_quote_prefix(line: &str) -> &str {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix('>') else {
        return line;
    };
    rest.strip_prefix(' ').unwrap_or(rest)
}

fn parse_callout_header(line: &str) -> Option<(String, Option<CalloutFold>, String)> {
    let inner = line.trim().strip_prefix("[!")?;
    let close = inner.find(']')?;
    let type_name = inner.get(..close)?.trim().to_owned();
    if type_name.is_empty() {
        return None;
    }
    let mut rest = inner.get(close + 1..)?.trim();
    let fold = match rest.chars().next() {
        Some('-') => {
            rest = rest.get(1..).unwrap_or("").trim();
            Some(CalloutFold::Collapsed)
        }
        Some('+') => {
            rest = rest.get(1..).unwrap_or("").trim();
            Some(CalloutFold::Expanded)
        }
        _ => None,
    };
    let title = if rest.is_empty() {
        callout_default_title(&type_name)
    } else {
        rest.to_owned()
    };
    Some((type_name, fold, title))
}

fn footnote_definition(lines: &[String], index: usize) -> Option<(String, Vec<String>, usize)> {
    let line = lines.get(index)?.trim_start();
    let rest = line.strip_prefix("[^")?;
    let close = rest.find("]:")?;
    let label = rest.get(..close)?.trim().to_owned();
    if label.is_empty() {
        return None;
    }
    let first = rest.get(close + 2..)?.trim().to_owned();
    let mut body = vec![first];
    let mut consumed = 1;
    while let Some(next) = lines.get(index + consumed) {
        if next.trim().is_empty() {
            break;
        }
        if next.starts_with("    ") || next.starts_with('\t') {
            body.push(next.trim_start().to_owned());
            consumed += 1;
        } else {
            break;
        }
    }
    Some((label, body, consumed))
}

fn parse_table(
    lines: &[String],
    index: usize,
    footnotes: &mut Footnotes,
) -> Option<(MarkdownBlock, usize)> {
    let header_line = lines.get(index)?.trim();
    let delimiter = lines.get(index.saturating_add(1))?.trim();
    if !header_line.contains('|') || !delimiter.contains('|') {
        return None;
    }
    let alignments = parse_table_delimiter(delimiter)?;
    let header = split_table_row(header_line)
        .into_iter()
        .map(|cell| parse_inlines_ctx(&cell, footnotes))
        .collect::<Vec<_>>();
    if header.len() != alignments.len() {
        return None;
    }
    let mut rows = Vec::new();
    let mut consumed = 2;
    while let Some(row) = lines.get(index + consumed).map(String::as_str) {
        let row = row.trim();
        if row.is_empty() || !row.contains('|') {
            break;
        }
        let cells = split_table_row(row);
        let mut parsed = Vec::new();
        for (ix, cell) in cells.iter().enumerate() {
            if ix >= alignments.len() {
                break;
            }
            parsed.push(parse_inlines_ctx(cell, footnotes));
        }
        while parsed.len() < alignments.len() {
            parsed.push(Vec::new());
        }
        rows.push(parsed);
        consumed += 1;
    }
    Some((
        MarkdownBlock::Table {
            header,
            alignments,
            rows,
        },
        consumed,
    ))
}

fn table_starts(lines: &[String], index: usize) -> bool {
    let Some(header) = lines.get(index).map(|line| line.trim()) else {
        return false;
    };
    let Some(delimiter) = lines.get(index.saturating_add(1)).map(|line| line.trim()) else {
        return false;
    };
    header.contains('|')
        && delimiter.contains('|')
        && parse_table_delimiter(delimiter).is_some()
        && split_table_row(header).len() == split_table_row(delimiter).len()
}

fn parse_table_delimiter(line: &str) -> Option<Vec<TableAlignment>> {
    let cells = split_table_row(line);
    if cells.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(cells.len());
    for cell in cells {
        let cell = cell.trim();
        if cell.is_empty() || !cell.chars().all(|c| c == '-' || c == ':') {
            return None;
        }
        let left = cell.starts_with(':');
        let right = cell.ends_with(':');
        out.push(match (left, right) {
            (true, true) => TableAlignment::Center,
            (true, false) => TableAlignment::Left,
            (false, true) => TableAlignment::Right,
            (false, false) => TableAlignment::None,
        });
    }
    Some(out)
}

fn split_table_row(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            cell.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '|' {
            cells.push(std::mem::take(&mut cell));
        } else {
            cell.push(ch);
        }
    }
    cells.push(cell);
    cells
}

fn block_embed(line: &str) -> Option<Embed> {
    if let Some(inner) = line.strip_prefix("![[") {
        let inner = inner.strip_suffix("]]")?;
        return Some(embed_from_wikilink(inner));
    }
    let inner = line.strip_prefix("![")?;
    let close = inner.find("](")?;
    let label = inner.get(..close)?;
    let rest = inner.get(close + 2..)?;
    let end = rest.find(')')?;
    Some(embed_from_markdown(label, rest.get(..end)?))
}

fn embed_from_wikilink(body: &str) -> Embed {
    let (target, alias) = body
        .split_once('|')
        .map_or((body, ""), |(target, alias)| (target, alias));
    let (label, width, height) = media::alias_parts(alias);
    Embed {
        target: target.trim().to_owned(),
        label,
        image: matches!(media::kind_for(target), MediaKind::Image),
        width,
        height,
    }
}

fn embed_from_markdown(label: &str, target: &str) -> Embed {
    let (label, width, height) = media::alias_parts(label);
    Embed {
        target: target.trim().to_owned(),
        label,
        image: true,
        width,
        height,
    }
}

fn split_block_ref(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim_end();
    if let Some(caret) = trimmed.rfind('^') {
        let id = trimmed.get(caret + 1..).unwrap_or("").trim();
        let separated = caret == 0
            || trimmed
                .get(..caret)
                .and_then(|prefix| prefix.chars().next_back())
                .is_some_and(char::is_whitespace);
        if !id.is_empty()
            && separated
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            let before = trimmed.get(..caret).unwrap_or("").trim_end().to_owned();
            return (before, Some(id.to_owned()));
        }
    }
    (text.to_owned(), None)
}

// ---------------------------------------------------------------------------
// Inline parsing
// ---------------------------------------------------------------------------

#[cfg(test)]
fn parse_inlines(text: &str) -> Vec<InlineSpan> {
    parse_inlines_ctx(text, &mut Footnotes::default())
}

#[allow(
    clippy::too_many_lines,
    reason = "The inline scanner is a single delimiter dispatch table; splitting it obscures order"
)]
fn parse_inlines_ctx(text: &str, footnotes: &mut Footnotes) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut cursor = 0_usize;

    while cursor < text.len() {
        let rest = text.get(cursor..).unwrap_or_default();
        let Some(offset) = next_special(rest) else {
            push_plain_span(&mut spans, rest);
            break;
        };
        if offset > 0 {
            push_plain_span(&mut spans, rest.get(..offset).unwrap_or_default());
            cursor = cursor.saturating_add(offset);
            continue;
        }

        if let Some(after_open) = rest.strip_prefix('`')
            && let Some(end) = after_open.find('`')
        {
            let code = after_open.get(..end).unwrap_or_default();
            spans.push(InlineSpan::Code(code.to_owned()));
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("![[")
            && let Some(end) = inner.find("]]")
        {
            spans.push(InlineSpan::Embed(embed_from_wikilink(
                inner.get(..end).unwrap_or_default(),
            )));
            cursor = cursor.saturating_add(end).saturating_add(5);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(end) = inner.find("]]")
        {
            let body = inner.get(..end).unwrap_or_default();
            let (target, label) = body
                .split_once('|')
                .map_or((body, body), |(target, label)| (target, label));
            spans.push(InlineSpan::WikiLink {
                target: target.trim().to_owned(),
                label: wikilink_label(label.trim()),
            });
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("**")
            && let Some(end) = inner.find("**")
        {
            spans.push(InlineSpan::Bold(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("__")
            && let Some(end) = inner.find("__")
        {
            spans.push(InlineSpan::Bold(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("~~")
            && let Some(end) = inner.find("~~")
        {
            spans.push(InlineSpan::Strike(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("==")
            && let Some(end) = inner.find("==")
        {
            let raw = inner.get(..end).unwrap_or_default();
            let (color, start) =
                HighlightColor::leading(raw).map_or((None, 0), |(c, n)| (Some(c), n));
            spans.push(InlineSpan::Highlight {
                text: raw.get(start..).unwrap_or_default().to_owned(),
                color,
            });
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("$$")
            && let Some(end) = inner.find("$$")
        {
            let tex = inner.get(..end).unwrap_or_default().trim();
            if !tex.is_empty() {
                spans.push(InlineSpan::Math {
                    tex: tex.to_owned(),
                    display: true,
                });
                cursor = cursor.saturating_add(end).saturating_add(4);
                continue;
            }
        }

        if let Some(inner) = rest.strip_prefix('$') {
            let opens = inner
                .chars()
                .next()
                .is_some_and(|character| !character.is_whitespace());
            if opens && let Some(end) = inner.find('$') {
                let tex = inner.get(..end).unwrap_or_default();
                let closes = tex
                    .chars()
                    .next_back()
                    .is_some_and(|character| !character.is_whitespace());
                if !tex.is_empty() && closes {
                    spans.push(InlineSpan::Math {
                        tex: tex.to_owned(),
                        display: false,
                    });
                    cursor = cursor.saturating_add(end).saturating_add(2);
                    continue;
                }
            }
        }

        if let Some(inner) = rest.strip_prefix("[^")
            && let Some(end) = inner.find(']')
        {
            let label = inner.get(..end).unwrap_or_default().trim();
            let number = footnotes.number_for(label);
            spans.push(InlineSpan::FootnoteRef {
                number,
                label: label.to_owned(),
            });
            cursor = cursor.saturating_add(end).saturating_add(3);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("![")
            && let Some(close) = inner.find("](")
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = rest_after.find(')')
        {
            spans.push(InlineSpan::Embed(embed_from_markdown(
                inner.get(..close).unwrap_or_default(),
                rest_after.get(..end).unwrap_or_default(),
            )));
            cursor = cursor
                .saturating_add(close)
                .saturating_add(end)
                .saturating_add(5);
            continue;
        }

        if let Some(inner) = rest.strip_prefix('[')
            && let Some(close) = inner.find("](")
            && let Some(rest_after) = inner.get(close + 2..)
            && let Some(end) = rest_after.find(')')
        {
            let label = inner.get(..close).unwrap_or_default().to_owned();
            let url = rest_after.get(..end).unwrap_or_default().to_owned();
            spans.push(InlineSpan::Link { text: label, url });
            cursor = cursor
                .saturating_add(close)
                .saturating_add(end)
                .saturating_add(4);
            continue;
        }

        if let Some(inner) = rest.strip_prefix("((")
            && let Some(end) = inner.find("))")
        {
            spans.push(InlineSpan::BlockRef(
                inner.get(..end).unwrap_or_default().trim().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(4);
            continue;
        }

        if rest.starts_with('#')
            && let Some((tag, len)) = parse_tag(rest)
        {
            spans.push(InlineSpan::Tag(tag));
            cursor = cursor.saturating_add(len);
            continue;
        }

        if let Some(inner) = rest.strip_prefix('*')
            && let Some(end) = inner.find('*')
        {
            spans.push(InlineSpan::Italic(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }

        if let Some(inner) = rest.strip_prefix('_')
            && let Some(end) = inner.find('_')
        {
            spans.push(InlineSpan::Italic(
                inner.get(..end).unwrap_or_default().to_owned(),
            ));
            cursor = cursor.saturating_add(end).saturating_add(2);
            continue;
        }

        let literal_len = if rest.starts_with("![[")
            || rest.starts_with("[[")
            || rest.starts_with("**")
            || rest.starts_with("__")
            || rest.starts_with("~~")
            || rest.starts_with("==")
            || rest.starts_with("[^")
            || rest.starts_with("((")
            || rest.starts_with("![")
        {
            2
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
        push_plain_span(&mut spans, rest.get(..literal_len).unwrap_or_default());
        cursor = cursor.saturating_add(literal_len);
    }
    spans
}

fn next_special(text: &str) -> Option<usize> {
    let mut best = None;
    for needle in [
        "`", "![[", "[[", "**", "__", "~~", "==", "[^", "![", "[", "((", "#", "*", "_", "$",
    ] {
        let mut from = 0;
        while let Some(found) = text.get(from..).and_then(|rest| rest.find(needle)) {
            let at = from.saturating_add(found);
            if needle == "#" && !tag_boundary(text, at) {
                from = at.saturating_add(1);
                continue;
            }
            if needle == "_" && !tag_boundary(text, at) {
                from = at.saturating_add(1);
                continue;
            }
            if needle == "*"
                && text
                    .get(at.saturating_add(1)..)
                    .is_some_and(|r| r.starts_with('*'))
            {
                from = at.saturating_add(1);
                continue;
            }
            best = Some(best.map_or(at, |current: usize| current.min(at)));
            break;
        }
    }
    best
}

fn tag_boundary(text: &str, at: usize) -> bool {
    if at == 0 {
        return true;
    }
    text.get(..at)
        .and_then(|prefix| prefix.chars().next_back())
        .is_some_and(|c| !c.is_alphanumeric() && c != '_' && c != '#')
}

fn parse_tag(rest: &str) -> Option<(String, usize)> {
    let body = rest.strip_prefix('#')?;
    let mut chars = body.char_indices();
    let (_, first) = chars.next()?;
    if !(first.is_alphanumeric() || first == '_') {
        return None;
    }
    let mut end = first.len_utf8();
    for (ix, ch) in chars {
        if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
            end = ix.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    Some((
        format!("#{}", body.get(..end).unwrap_or_default()),
        end.saturating_add(1),
    ))
}

fn wikilink_label(label: &str) -> String {
    let Some((target, subpath)) = label.split_once('#') else {
        return label.to_owned();
    };
    if subpath.is_empty() {
        return target.to_owned();
    }
    format!("{target} > {subpath}")
}

fn push_plain_span(spans: &mut Vec<InlineSpan>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineSpan::Text(existing)) = spans.last_mut() {
        existing.push_str(text);
    } else {
        spans.push(InlineSpan::Text(text.to_owned()));
    }
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

/// Hands out unique element ids across one preview render tree.
///
/// GPUI attaches click state to an element id, so nested callouts and embeds
/// must not restart a local counter and collide with their parent's links.
#[derive(Debug, Default)]
struct RenderIds {
    next: Cell<usize>,
}

impl RenderIds {
    fn id(&self, prefix: &str) -> SharedString {
        let value = self.next.get();
        self.next.set(value.saturating_add(1));
        SharedString::from(format!("{prefix}-{value}"))
    }
}

/// Where [`render_blocks`] is mounted, controlling outer margins and width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceKind {
    /// Top-level reading pane: `CONTENT_MAX_WIDTH` column on `theme.background`.
    Document,
    /// Compact hover-preview card: tighter padding without max-width centering.
    HoverCard,
    /// Nested container (callout, embed, footnote): zero outer padding.
    Nested,
}

/// Shared state every block and inline renderer reads.
#[derive(Clone, Copy)]
struct RenderCtx<'a> {
    theme: &'a Theme,
    body_size: f32,
    on_link: &'a LinkHandler,
    folds: &'a Arc<Mutex<HashSet<usize>>>,
    resolver: Option<&'a dyn EmbedResolver>,
    ids: &'a RenderIds,
    depth: usize,
    surface: SurfaceKind,
}

impl RenderCtx<'_> {
    const fn deeper(self) -> Self {
        Self {
            depth: self.depth.saturating_add(1),
            surface: SurfaceKind::Nested,
            ..self
        }
    }

    const fn nested(self) -> Self {
        Self {
            surface: SurfaceKind::Nested,
            ..self
        }
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "One block dispatch keeps every Markdown block kind and its nesting in view"
)]
fn render_blocks(blocks: &[MarkdownBlock], ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let body_size = ctx.body_size;
    let mut elements: Vec<AnyElement> = Vec::with_capacity(blocks.len());
    let scale = body_size / FONT_TEXT;

    for block in blocks {
        let element = match block {
            MarkdownBlock::Blank => div().h(px(8.0)).into_any_element(),
            MarkdownBlock::HorizontalRule => div()
                .h(px(1.0))
                .w_full()
                .bg(theme.divider)
                .my(px(8.0))
                .into_any_element(),
            MarkdownBlock::Math { tex } => render_math_block(tex, theme, body_size),
            MarkdownBlock::Heading { level, inlines } => {
                render_heading(*level, inlines, scale, ctx)
            }
            MarkdownBlock::CodeBlock { language, lines } => {
                render_code_block(lines, language.as_deref(), ctx)
            }
            MarkdownBlock::Blockquote { inlines } => div()
                .w_full()
                .my(px(4.0))
                .border_l(px(3.0))
                .border_color(theme.accent)
                .bg(theme.panel)
                .rounded_r(px(RADIUS_S))
                .px(px(12.0))
                .py(px(8.0))
                .child(render_paragraph(inlines, Some(theme.muted), ctx))
                .into_any_element(),
            MarkdownBlock::Callout {
                type_name,
                callout_type,
                title,
                fold,
                blocks,
                index,
            } => render_callout(type_name, *callout_type, title, *fold, blocks, *index, ctx),
            MarkdownBlock::Table {
                header,
                alignments,
                rows,
            } => render_table(header, alignments, rows, ctx),
            MarkdownBlock::Embed(embed) => render_embed(embed, ctx),
            MarkdownBlock::Footnotes { notes } => render_footnotes(notes, ctx),
            MarkdownBlock::List { items } => div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(items.iter().map(|item| render_list_item(item, ctx)))
                .into_any_element(),
            MarkdownBlock::Paragraph { inlines } => render_paragraph(inlines, None, ctx),
        };
        elements.push(element);
    }

    let body = div()
        .flex()
        .flex_col()
        .text_size(px(body_size))
        .line_height(px(body_size * LINE_HEIGHT_NORMAL))
        .text_color(theme.foreground);
    match ctx.surface {
        SurfaceKind::Document => div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .bg(theme.background)
            .child(
                body.w_full()
                    .max_w(px(CONTENT_MAX_WIDTH))
                    .px(px(24.0))
                    .py(px(16.0))
                    .gap(px(6.0))
                    .children(elements),
            )
            .into_any_element(),
        SurfaceKind::HoverCard => body
            .w_full()
            .p(px(12.0))
            .gap(px(4.0))
            .children(elements)
            .into_any_element(),
        SurfaceKind::Nested => body
            .w_full()
            .gap(px(4.0))
            .children(elements)
            .into_any_element(),
    }
}

fn render_callout(
    type_name: &str,
    callout_type: CalloutType,
    title: &str,
    fold: Option<CalloutFold>,
    blocks: &[MarkdownBlock],
    index: usize,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let &RenderCtx {
        theme, folds, ids, ..
    } = ctx;
    let color = callout_color(callout_type, theme);
    let folded = {
        let set = folds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set.contains(&index)
    };
    let default_collapsed = matches!(fold, Some(CalloutFold::Collapsed));
    let collapsed = folded ^ default_collapsed;
    let fold_arc = Arc::clone(folds);
    let chevron = if collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let title = if title.is_empty() {
        callout_default_title(type_name)
    } else {
        title.to_owned()
    };
    let mut callout = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(4.0))
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border);
    let mut header = div()
        .id(ids.id("callout"))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(8.0))
        .cursor_pointer()
        .text_color(color)
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|style| style.bg(theme.hover))
        .on_click(move |_event, window, _cx| {
            let mut set = fold_arc
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !set.remove(&index) {
                set.insert(index);
            }
            drop(set);
            window.refresh();
        })
        .child(icon(chevron, 13.0, color))
        .child(icon(callout_icon(callout_type), 14.0, color))
        .child(SharedString::from(title));
    header = if collapsed {
        header.rounded(px(RADIUS_M))
    } else {
        header.rounded_t(px(RADIUS_M))
    };
    callout = callout.child(header);
    if !collapsed {
        callout = callout.child(
            div()
                .px(px(12.0))
                .pb(px(10.0))
                .pt(px(2.0))
                .child(render_blocks(blocks, &ctx.nested())),
        );
    }
    callout.into_any_element()
}

const fn callout_icon(callout_type: CalloutType) -> IconName {
    match callout_type {
        CalloutType::Note => IconName::Pencil,
        CalloutType::Abstract | CalloutType::Example => IconName::FileText,
        CalloutType::Info => IconName::Info,
        CalloutType::Todo | CalloutType::Success => IconName::CheckCircle,
        CalloutType::Tip => IconName::Sparkles,
        CalloutType::Question => IconName::HelpCircle,
        CalloutType::Warning => IconName::AlertTriangle,
        CalloutType::Failure | CalloutType::Danger | CalloutType::Bug => IconName::AlertCircle,
        CalloutType::Quote => IconName::Quote,
    }
}

const fn callout_color(callout_type: CalloutType, theme: &Theme) -> Hsla {
    match callout_type {
        CalloutType::Note | CalloutType::Abstract | CalloutType::Info | CalloutType::Example => {
            theme.info
        }
        CalloutType::Todo => theme.accent,
        CalloutType::Tip | CalloutType::Success => theme.success,
        CalloutType::Question | CalloutType::Warning => theme.warning,
        CalloutType::Failure | CalloutType::Danger | CalloutType::Bug => theme.danger,
        CalloutType::Quote => theme.muted,
    }
}

/// Whether a table cell sits before the last column or on the trailing edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnEdge {
    Inner,
    Last,
}

fn render_table(
    header: &[Vec<InlineSpan>],
    alignments: &[TableAlignment],
    rows: &[Vec<Vec<InlineSpan>>],
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let mut table = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(6.0))
        .rounded(px(RADIUS_M))
        .overflow_hidden()
        .border_1()
        .border_color(theme.border);
    let header_last = header.len().saturating_sub(1);
    table = table.child(
        div()
            .flex()
            .flex_row()
            .bg(theme.panel_alt)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .children(header.iter().enumerate().map(|(ix, cell)| {
                let edge = if ix == header_last {
                    ColumnEdge::Last
                } else {
                    ColumnEdge::Inner
                };
                table_cell(
                    cell,
                    alignments.get(ix).copied().unwrap_or(TableAlignment::None),
                    edge,
                    ctx,
                )
            })),
    );
    for (row_ix, row) in rows.iter().enumerate() {
        let row_last = row.len().saturating_sub(1);
        let mut row_div = div()
            .id(ctx.ids.id("table-row"))
            .flex()
            .flex_row()
            .border_t_1()
            .border_color(theme.border)
            .hover(|style| style.bg(theme.hover));
        if row_ix % 2 == 1 {
            row_div = row_div.bg(theme.panel.opacity(0.45));
        }
        table = table.child(row_div.children(row.iter().enumerate().map(|(ix, cell)| {
            let edge = if ix == row_last {
                ColumnEdge::Last
            } else {
                ColumnEdge::Inner
            };
            table_cell(
                cell,
                alignments.get(ix).copied().unwrap_or(TableAlignment::None),
                edge,
                ctx,
            )
        })));
    }
    table.into_any_element()
}

fn table_cell(
    inlines: &[InlineSpan],
    alignment: TableAlignment,
    edge: ColumnEdge,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let mut cell = div()
        .flex_1()
        .min_w(px(60.0))
        .px(px(10.0))
        .py(px(6.0))
        .text_align(match alignment {
            TableAlignment::None | TableAlignment::Left => TextAlign::Left,
            TableAlignment::Center => TextAlign::Center,
            TableAlignment::Right => TextAlign::Right,
        })
        .child(
            div()
                .flex()
                .flex_wrap()
                .children(render_inlines(inlines, None, ctx)),
        );
    if edge == ColumnEdge::Inner {
        cell = cell.border_r_1().border_color(theme.border);
    }
    cell.into_any_element()
}

fn render_footnotes(notes: &[Footnote], ctx: &RenderCtx<'_>) -> AnyElement {
    let &RenderCtx {
        theme, body_size, ..
    } = ctx;
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mt(px(body_size * 2.0))
        .pt(px(body_size))
        .border_t_1()
        .border_color(theme.border)
        .text_size(px(body_size * 0.875))
        .children(notes.iter().map(|note| {
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(28.0))
                        .flex_none()
                        .text_color(theme.muted)
                        .child(SharedString::from(format!("{}.", note.number))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(render_blocks(&note.blocks, &ctx.nested())),
                )
        }))
        .into_any_element()
}

fn render_embed(embed: &Embed, ctx: &RenderCtx<'_>) -> AnyElement {
    let &RenderCtx {
        theme,
        body_size,
        resolver,
        depth,
        ..
    } = ctx;
    let target = embed.target.split('#').next().unwrap_or(&embed.target);
    if media::kind_for(&embed.target) == MediaKind::Pdf
        && let Some(resolver) = resolver
        && let Some(element) = resolver.render_pdf_embed(&embed.target, theme)
    {
        return element;
    }
    if embed.image {
        if media::is_remote(target) {
            return image_element(target.to_owned(), embed, body_size * 26.0);
        }
        if let Some(resolver) = resolver {
            if let Some(path) = resolver
                .resolve(target)
                .and_then(|path| resolver.absolute(&path))
            {
                return image_element(path, embed, body_size * 26.0);
            }
        } else {
            return image_element(PathBuf::from(target), embed, body_size * 26.0);
        }
    } else {
        match media::kind_for(target) {
            MediaKind::Audio => return media_card("Audio", embed, ctx),
            MediaKind::Video => return media_card("Video", embed, ctx),
            MediaKind::Pdf => return media_card("PDF", embed, ctx),
            MediaKind::Image | MediaKind::Other => {}
        }
    }
    if !embed.image
        && let Some(resolver) = resolver
        && depth < MAX_EMBED_DEPTH
        && let Some(path) = resolver.resolve(target)
        && let Some(text) = resolver.read(&path)
    {
        let parsed = parse_markdown(&text);
        let mut blocks = parsed.blocks.clone();
        if let Some((_, subpath)) = embed.target.split_once('#') {
            let section = subpath.trim().strip_prefix('^').map_or_else(
                || heading_section(&blocks, subpath.trim()),
                |id| block_section(&blocks, id.trim()),
            );
            if !section.is_empty() {
                blocks = section;
            }
        }
        return div()
            .w_full()
            .my(px(6.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded_r(px(RADIUS_M))
            .border_l(px(3.0))
            .border_color(theme.accent)
            .bg(theme.panel)
            .child(render_blocks(
                &blocks,
                &RenderCtx {
                    folds: &parsed.folded_callouts,
                    ..ctx.deeper()
                },
            ))
            .into_any_element();
    }

    let text = if embed.image {
        format!("![[{}]]", embed.target)
    } else {
        embed
            .label
            .clone()
            .unwrap_or_else(|| format!("![[{}]]", embed.target))
    };
    div()
        .my(px(4.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border)
        .text_color(theme.muted)
        .text_size(px(body_size * 0.9))
        .child(SharedString::from(text))
        .into_any_element()
}

fn image_element(
    source: impl Into<gpui::ImageSource>,
    embed: &Embed,
    fallback_max_height: f32,
) -> AnyElement {
    let mut image = img(source).max_w_full();
    if let Some(width) = embed.width {
        image = image.w(px(width));
    }
    image = if let Some(height) = embed.height {
        image.h(px(height))
    } else {
        image.max_h(px(fallback_max_height))
    };
    div()
        .my(px(6.0))
        .rounded(px(RADIUS_S))
        .overflow_hidden()
        .child(image)
        .into_any_element()
}

fn media_card(kind: &str, embed: &Embed, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let name = media::file_name(&embed.target).to_owned();
    let handler = Rc::clone(ctx.on_link);
    let target = embed.target.clone();
    let mut card = div()
        .id(ctx.ids.id("media"))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .my(px(6.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border)
        .cursor_pointer()
        .hover(|style| style.bg(theme.hover))
        .on_click(move |_event, _window, cx| handler(target.clone(), cx))
        .child(
            div()
                .text_color(theme.primary)
                .font_weight(FontWeight::SEMIBOLD)
                .child("\u{25b6}"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.0))
                .child(SharedString::from(name))
                .child(
                    div()
                        .text_size(px(ctx.body_size * 0.8))
                        .text_color(theme.muted)
                        .child(kind.to_owned()),
                ),
        );
    if let Some(width) = embed.width {
        card = card.w(px(width));
    }
    card.into_any_element()
}

fn heading_section(blocks: &[MarkdownBlock], heading: &str) -> Vec<MarkdownBlock> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut level = 7_u8;
    for block in blocks {
        if let MarkdownBlock::Heading { level: l, inlines } = block {
            let text = plain_text(inlines);
            if !inside && text.eq_ignore_ascii_case(heading) {
                inside = true;
                level = *l;
                out.push(block.clone());
                continue;
            }
            if inside && *l <= level {
                break;
            }
        }
        if inside {
            out.push(block.clone());
        }
    }
    out
}

fn block_section(blocks: &[MarkdownBlock], id: &str) -> Vec<MarkdownBlock> {
    blocks
        .iter()
        .filter(|block| match block {
            MarkdownBlock::Paragraph { inlines } | MarkdownBlock::Heading { inlines, .. } => {
                inlines
                    .iter()
                    .any(|inline| matches!(inline, InlineSpan::BlockRef(found) if found == id))
            }
            _ => false,
        })
        .cloned()
        .collect()
}

fn plain_text(inlines: &[InlineSpan]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            InlineSpan::Text(text)
            | InlineSpan::Code(text)
            | InlineSpan::Bold(text)
            | InlineSpan::Italic(text)
            | InlineSpan::Strike(text)
            | InlineSpan::Highlight { text, .. } => out.push_str(text),
            InlineSpan::Tag(tag) => out.push_str(tag),
            InlineSpan::WikiLink { label, .. } | InlineSpan::Link { text: label, .. } => {
                out.push_str(label);
            }
            InlineSpan::BlockRef(id) => out.push_str(id),
            _ => {}
        }
    }
    out
}

fn render_heading(
    level: u8,
    inlines: &[InlineSpan],
    scale: f32,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let (size, weight, line_height) = heading_style_scaled(level, scale);
    let color = theme.heading;
    let inline_ctx = RenderCtx {
        body_size: size,
        ..*ctx
    };
    let mut heading = div()
        .flex()
        .flex_wrap()
        .items_center()
        .text_size(px(size))
        .line_height(px(size * line_height))
        .font_weight(weight)
        .text_color(color)
        .children(render_inlines(inlines, Some(color), &inline_ctx));
    heading = if level <= 2 {
        heading
            .w_full()
            .pt(px(12.0))
            .pb(px(6.0))
            .mb(px(2.0))
            .border_b_1()
            .border_color(theme.border)
    } else {
        heading.pt(px(8.0)).pb(px(2.0))
    };
    heading.into_any_element()
}

fn render_code_block(lines: &[String], language: Option<&str>, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let scale = ctx.body_size / FONT_TEXT;
    if crate::rich::mermaid::is_mermaid(language) {
        return crate::rich::mermaid::block(&lines.join("\n"), theme, scale);
    }
    let code = lines.join("\n");
    let mut block = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(4.0))
        .bg(theme.surface_lowest)
        .border_1()
        .border_color(theme.border)
        .rounded(px(RADIUS_M))
        .px(px(14.0))
        .py(px(12.0))
        .gap(px(2.0))
        .font_family(crate::fonts::mono())
        .text_size(px(FONT_UI_SMALL * scale))
        .text_color(theme.code);
    if let Some(language) = language {
        block = block.child(
            div()
                .pb(px(4.0))
                .text_size(px(11.0 * scale))
                .text_color(theme.muted)
                .child(language.to_owned()),
        );
    }
    let spans = painit_core::highlight::highlight(&code, language);
    let styles: Vec<(std::ops::Range<usize>, HighlightStyle)> = spans
        .into_iter()
        .map(|span| {
            (
                span.start..span.end,
                HighlightStyle {
                    color: Some(syntax_color(span.kind, theme)),
                    font_weight: None,
                    font_style: None,
                    ..Default::default()
                },
            )
        })
        .collect();
    let mut line_start = 0_usize;
    for line in lines {
        let line_end = line_start.saturating_add(line.len());
        let highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = styles
            .iter()
            .filter_map(|(range, style)| {
                let start = range.start.max(line_start);
                let end = range.end.min(line_end);
                let local_start = start.saturating_sub(line_start);
                let local_end = end.saturating_sub(line_start);
                (local_start < local_end
                    && line.is_char_boundary(local_start)
                    && line.is_char_boundary(local_end))
                .then_some((local_start..local_end, *style))
            })
            .collect();
        let line_element = if line.is_empty() {
            div().h(px(FONT_UI_SMALL * scale * 1.4)).into_any_element()
        } else {
            div()
                .child(
                    StyledText::new(SharedString::from(line.clone())).with_highlights(highlights),
                )
                .into_any_element()
        };
        block = block.child(line_element);
        line_start = line_end.saturating_add(1);
    }
    block.into_any_element()
}

fn render_math_block(tex: &str, theme: &Theme, body_size: f32) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .my(px(6.0))
        .child(math_element(
            crate::rich::math::typeset_block(tex),
            tex,
            body_size,
            theme.foreground,
        ))
        .into_any_element()
}

fn math_element(
    result: Result<std::sync::Arc<painit_rich::math::Formula>, painit_rich::math::MathError>,
    tex: &str,
    size: f32,
    color: Hsla,
) -> AnyElement {
    result.map_or_else(
        |_| {
            div()
                .font_family(crate::fonts::mono())
                .text_size(px(size * 0.8))
                .text_color(crate::rich::math::error_color())
                .child(SharedString::from(tex.to_owned()))
                .into_any_element()
        },
        |formula| {
            crate::rich::math::FormulaElement::new(formula, px(size), color).into_any_element()
        },
    )
}

pub(crate) fn syntax_color(kind: &str, theme: &Theme) -> Hsla {
    match kind {
        "comment" | "prolog" | "doctype" | "cdata" | "operator" | "punctuation" | "namespace" => {
            theme.muted
        }
        "keyword" | "boolean" | "important" | "atrule" => theme.accent,
        "string" | "char" | "attr-value" | "inserted" => theme.success,
        "number" | "constant" | "symbol" | "tag" | "selector" | "deleted" => theme.warning,
        "function" | "class-name" | "builtin" | "regex" | "url" => theme.info,
        "property" | "attr-name" | "key" | "variable" => theme.link,
        _ => theme.code,
    }
}

fn render_list_item(item: &ListItem, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let bullet = match item.marker {
        ListMarker::Unordered => "\u{2022}".to_owned(),
        ListMarker::Ordered(number) => format!("{number}."),
    };
    let clamped_indent = u16::try_from(item.indent_level)
        .unwrap_or(MAX_VISUAL_INDENT_LEVEL)
        .min(MAX_VISUAL_INDENT_LEVEL);
    let indent_px = f32::from(clamped_indent) * INDENT_STEP_PX;

    let marker = match item.task {
        Some(state) => {
            let handler = Rc::clone(ctx.on_link);
            let target = format!("{TASK_TOGGLE_PREFIX}{}", item.line);
            let checkbox = div()
                .id(ctx.ids.id("task"))
                .w(px(16.0))
                .h(px(16.0))
                .mt(px(3.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_S))
                .border_1()
                .cursor_pointer()
                .on_click(move |_event, _window, cx| handler(target.clone(), cx));
            match state {
                TaskState::Checked => checkbox
                    .bg(theme.accent)
                    .border_color(theme.accent)
                    .text_color(theme.background)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .hover(|style| {
                        style
                            .bg(theme.accent_hover)
                            .border_color(theme.accent_hover)
                    })
                    .child("\u{2713}")
                    .into_any_element(),
                TaskState::Unchecked => checkbox
                    .bg(theme.panel_alt)
                    .border_color(theme.primary)
                    .hover(|style| style.bg(theme.hover).border_color(theme.accent))
                    .into_any_element(),
            }
        }
        None => div()
            .id(ctx.ids.id("task"))
            .w(px(18.0))
            .flex_none()
            .text_color(theme.primary)
            .child(bullet)
            .into_any_element(),
    };

    div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .pl(px(8.0 + indent_px))
        .py(px(1.0))
        .text_color(theme.foreground)
        .child(marker)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_center()
                .children(render_inlines(&item.inlines, None, ctx)),
        )
        .into_any_element()
}

fn render_paragraph(
    inlines: &[InlineSpan],
    color: Option<Hsla>,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .text_color(color.unwrap_or(theme.foreground))
        .children(render_inlines(inlines, color, ctx))
        .into_any_element()
}

#[allow(
    clippy::too_many_lines,
    reason = "Inline rendering is one exhaustive match over InlineSpan so no variant silently drops"
)]
fn render_inlines(
    inlines: &[InlineSpan],
    base_color: Option<Hsla>,
    ctx: &RenderCtx<'_>,
) -> Vec<AnyElement> {
    let &RenderCtx {
        theme,
        body_size,
        on_link,
        resolver,
        ids,
        ..
    } = ctx;
    let mut chunks = Vec::new();
    let color = base_color.unwrap_or(theme.foreground);

    for span in inlines {
        match span {
            InlineSpan::Text(text) => push_plain(&mut chunks, text, color),
            InlineSpan::Code(code) => chunks.push(
                div()
                    .font_family(crate::fonts::mono())
                    .text_color(theme.code)
                    .bg(theme.panel_alt)
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(RADIUS_S))
                    .child(code.clone())
                    .into_any_element(),
            ),
            InlineSpan::Math { tex, display } => {
                let result = if *display {
                    crate::rich::math::typeset_block(tex)
                } else {
                    crate::rich::math::typeset_inline(tex)
                };
                chunks.push(math_element(result, tex, body_size, color));
            }
            InlineSpan::Bold(bold) => {
                push_emphasis(&mut chunks, bold, color, Emphasis::Bold);
            }
            InlineSpan::Italic(italic) => {
                push_emphasis(&mut chunks, italic, color, Emphasis::Italic);
            }
            InlineSpan::Strike(strike) => chunks.push(
                div()
                    .text_color(color)
                    .line_through()
                    .child(SharedString::from(strike.clone()))
                    .into_any_element(),
            ),
            InlineSpan::Highlight {
                text,
                color: highlight,
            } => {
                let bg = highlight.map_or(theme.warning.opacity(0.35), |color| match color {
                    HighlightColor::Red => theme.danger.opacity(0.35),
                    HighlightColor::Orange => theme.warning.opacity(0.35),
                    HighlightColor::Yellow => theme.warning.opacity(0.25),
                    HighlightColor::Green => theme.success.opacity(0.30),
                    HighlightColor::Blue => theme.info.opacity(0.30),
                    HighlightColor::Purple => theme.accent.opacity(0.30),
                });
                chunks.push(
                    div()
                        .bg(bg)
                        .rounded(px(RADIUS_S))
                        .px(px(2.0))
                        .text_color(color)
                        .child(SharedString::from(text.clone()))
                        .into_any_element(),
                );
            }
            InlineSpan::Tag(tag) => chunks.push(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.secondary_container)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(body_size * 0.85))
                    .text_color(theme.primary)
                    .child(SharedString::from(tag.clone()))
                    .into_any_element(),
            ),
            InlineSpan::WikiLink { target, label } => {
                let handler = Rc::clone(on_link);
                let click_target = target.clone();
                let resolved = resolver.is_none_or(|res| res.resolve(target).is_some());
                let (base_color, hover_color) = if resolved {
                    (theme.primary, theme.accent)
                } else {
                    (theme.outline, theme.primary)
                };
                chunks.push(
                    div()
                        .id(ids.id("wikilink"))
                        .text_color(base_color)
                        .underline()
                        .cursor_pointer()
                        .hover(move |style| style.text_color(hover_color))
                        .child(label.clone())
                        .on_click(move |_event, _window, cx| handler(click_target.clone(), cx))
                        .into_any_element(),
                );
            }
            InlineSpan::Link { text, url } => {
                let handler = Rc::clone(on_link);
                let click_target = url.clone();
                let hover_color = theme.accent;
                chunks.push(
                    div()
                        .id(ids.id("link"))
                        .text_color(theme.primary)
                        .underline()
                        .cursor_pointer()
                        .hover(move |style| style.text_color(hover_color))
                        .child(text.clone())
                        .on_click(move |_event, _window, cx| handler(click_target.clone(), cx))
                        .into_any_element(),
                );
            }
            InlineSpan::Embed(embed) => {
                if embed.image {
                    let target = embed.target.split('#').next().unwrap_or(&embed.target);
                    if media::is_remote(target) {
                        chunks.push(image_element(target.to_owned(), embed, body_size * 8.0));
                        continue;
                    }
                    if let Some(resolver) = resolver
                        && let Some(path) = resolver
                            .resolve(target)
                            .and_then(|path| resolver.absolute(&path))
                    {
                        chunks.push(image_element(path, embed, body_size * 8.0));
                        continue;
                    }
                }
                let text = embed
                    .label
                    .clone()
                    .unwrap_or_else(|| format!("![[{}]]", embed.target));
                chunks.push(
                    div()
                        .px(px(4.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.panel_alt)
                        .text_color(theme.muted)
                        .child(SharedString::from(text))
                        .into_any_element(),
                );
            }
            InlineSpan::FootnoteRef { number, .. } => chunks.push(
                div()
                    .id(ids.id("footnote"))
                    .text_size(px(body_size * 0.75))
                    .text_color(theme.primary)
                    .child(SharedString::from(format!("[{number}]")))
                    .into_any_element(),
            ),
            InlineSpan::BlockRef(id) => chunks.push(
                div()
                    .px(px(4.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.panel_alt)
                    .text_color(theme.muted)
                    .text_size(px(body_size * 0.8))
                    .child(SharedString::from(format!("^{id}")))
                    .into_any_element(),
            ),
        }
    }

    chunks
}

fn push_plain(chunks: &mut Vec<AnyElement>, text: &str, color: Hsla) {
    for word in text.split_inclusive(' ') {
        if word.is_empty() {
            continue;
        }
        chunks.push(
            div()
                .text_color(color)
                .child(SharedString::from(word.to_owned()))
                .into_any_element(),
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emphasis {
    Bold,
    Italic,
}

fn push_emphasis(chunks: &mut Vec<AnyElement>, text: &str, color: Hsla, emphasis: Emphasis) {
    let mut element = div()
        .text_color(color)
        .child(SharedString::from(text.to_owned()));
    element = match emphasis {
        Emphasis::Bold => element.font_weight(FontWeight::BOLD),
        Emphasis::Italic => element.italic().font_weight(FontWeight::NORMAL),
    };
    chunks.push(element.into_any_element());
}

// ---------------------------------------------------------------------------
// Small parsers shared with tests
// ---------------------------------------------------------------------------

fn math_block(lines: &[String], index: usize) -> Option<(String, usize)> {
    let trimmed = lines.get(index)?.trim();
    if !trimmed.starts_with("$$") {
        return None;
    }
    if trimmed.len() > 4
        && trimmed.ends_with("$$")
        && let Some(tex) = trimmed.get(2..trimmed.len().saturating_sub(2))
    {
        return Some((tex.trim().to_owned(), 1));
    }
    if trimmed != "$$" {
        return None;
    }
    let mut content = Vec::new();
    let mut cursor = index.saturating_add(1);
    while let Some(line) = lines.get(cursor).map(String::as_str) {
        if line.trim() == "$$" {
            return Some((
                content.join("\n").trim().to_owned(),
                cursor.saturating_sub(index).saturating_add(1),
            ));
        }
        content.push(line.to_owned());
        cursor = cursor.saturating_add(1);
    }
    None
}

fn fence_start(line: &str) -> Option<(u8, Option<String>)> {
    let marker = *line.as_bytes().first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = line.bytes().take_while(|byte| *byte == marker).count();
    if len < 3 {
        return None;
    }
    let language = line
        .get(len..)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    Some((marker, language))
}

fn closes_fence(line: &str, marker: u8) -> bool {
    let trimmed = line.trim();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= 3
        && trimmed
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

fn is_horizontal_rule(line: &str) -> bool {
    let compact: String = line
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let Some(first) = compact.chars().next() else {
        return false;
    };
    compact.len() >= 3
        && matches!(first, '-' | '*' | '_')
        && compact.chars().all(|character| character == first)
}

fn atx_heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line.get(hashes..)?;
    if rest.is_empty() {
        return Some((u8::try_from(hashes).unwrap_or(1), ""));
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim_end();
    Some((u8::try_from(hashes).unwrap_or(1), text))
}

fn leading_indent_columns(line: &str) -> usize {
    let mut columns = 0_usize;
    for byte in line.bytes() {
        match byte {
            b' ' => columns = columns.saturating_add(1),
            b'\t' => columns = columns.saturating_add(4),
            _ => break,
        }
    }
    columns
}

fn list_marker(line: &str) -> Option<(ListMarker, &str)> {
    for (prefix, marker) in [
        ("- ", ListMarker::Unordered),
        ("* ", ListMarker::Unordered),
        ("+ ", ListMarker::Unordered),
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            return Some((marker, rest));
        }
    }
    let (number, rest) = line.split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = number.parse::<usize>().ok()?;
    Some((ListMarker::Ordered(number), rest))
}

fn list_marker_starts_list(line: &str) -> bool {
    match list_marker(line) {
        Some((ListMarker::Unordered, _)) => true,
        Some((ListMarker::Ordered(number), _)) => number == 1,
        None => false,
    }
}

#[allow(
    clippy::option_if_let_else,
    reason = "The checkbox ladder reads more clearly than nested Option combinators"
)]
fn parse_list_item(
    marker: ListMarker,
    indent_level: usize,
    line: usize,
    text: &str,
    footnotes: &mut Footnotes,
) -> ListItem {
    let (task, rest) = if let Some(rest) = text.strip_prefix("[ ] ") {
        (Some(TaskState::Unchecked), rest)
    } else if let Some(rest) = text
        .strip_prefix("[x] ")
        .or_else(|| text.strip_prefix("[X] "))
    {
        (Some(TaskState::Checked), rest)
    } else {
        (None, text)
    };
    ListItem {
        marker,
        indent_level,
        line,
        task,
        inlines: parse_inlines_ctx(rest, footnotes),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::rc::Rc;

    use crate::theme::Theme;

    use super::{
        InlineSpan, ListItem, ListMarker, MarkdownBlock, TableAlignment, TaskState, atx_heading,
        is_horizontal_rule, list_marker, list_marker_starts_list, parse_inlines, parse_markdown,
    };

    struct FixtureResolver;

    impl super::EmbedResolver for FixtureResolver {
        fn resolve(&self, _target: &str) -> Option<String> {
            Some("Note.md".to_owned())
        }

        fn read(&self, _path: &str) -> Option<String> {
            Some("embedded **note**".to_owned())
        }

        fn absolute(&self, _path: &str) -> Option<PathBuf> {
            Some(PathBuf::from("/tmp/image.png"))
        }
    }

    #[test]
    fn headings_and_rules_parse() {
        assert_eq!(atx_heading("## Title"), Some((2, "Title")));
        assert_eq!(atx_heading("#NotAHeading"), None);
        assert!(is_horizontal_rule("---"));
        assert!(is_horizontal_rule("* * *"));
        assert!(!is_horizontal_rule("--"));
    }

    #[test]
    fn list_markers_parse() {
        assert_eq!(list_marker("- item"), Some((ListMarker::Unordered, "item")));
        assert_eq!(
            list_marker("3. item"),
            Some((ListMarker::Ordered(3), "item"))
        );
        assert_eq!(list_marker("plain"), None);
        assert_eq!(list_marker("+1. item"), None);
    }

    #[test]
    fn only_number_one_or_unordered_can_start_or_interrupt_lists() {
        assert!(list_marker_starts_list("1. item"));
        assert!(list_marker_starts_list("- item"));
        assert!(!list_marker_starts_list("2026. not a list"));
    }

    #[test]
    fn year_at_block_start_and_mid_paragraph_stays_paragraph() {
        let block_start = parse_markdown("2026. was a year\n");
        assert_eq!(
            block_start.blocks(),
            &[
                MarkdownBlock::Paragraph {
                    inlines: vec![InlineSpan::Text("2026. was a year".to_owned())],
                },
                MarkdownBlock::Blank,
            ]
        );

        let mid_paragraph = parse_markdown("In\n2026. was a year\n");
        assert_eq!(
            mid_paragraph.blocks(),
            &[
                MarkdownBlock::Paragraph {
                    inlines: vec![InlineSpan::Text("In 2026. was a year".to_owned())],
                },
                MarkdownBlock::Blank,
            ]
        );

        let ordered = parse_markdown("1. first\n2. second\n");
        assert_eq!(
            ordered.blocks(),
            &[
                MarkdownBlock::List {
                    items: vec![
                        ListItem {
                            marker: ListMarker::Ordered(1),
                            indent_level: 0,
                            line: 1,
                            task: None,
                            inlines: vec![InlineSpan::Text("first".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Ordered(2),
                            indent_level: 0,
                            line: 2,
                            task: None,
                            inlines: vec![InlineSpan::Text("second".to_owned())],
                        },
                    ],
                },
                MarkdownBlock::Blank,
            ]
        );
    }

    #[test]
    fn inline_code_keeps_wikilinks_literal_regardless_of_position() {
        assert_eq!(
            parse_inlines("`[[x]]`"),
            vec![InlineSpan::Code("[[x]]".to_owned())]
        );
        assert_eq!(
            parse_inlines("foo `[[x]]` bar"),
            vec![
                InlineSpan::Text("foo ".to_owned()),
                InlineSpan::Code("[[x]]".to_owned()),
                InlineSpan::Text(" bar".to_owned()),
            ]
        );
        assert_eq!(
            parse_inlines("`code` [[link|Label]]"),
            vec![
                InlineSpan::Code("code".to_owned()),
                InlineSpan::Text(" ".to_owned()),
                InlineSpan::WikiLink {
                    target: "link".to_owned(),
                    label: "Label".to_owned(),
                },
            ]
        );
        assert_eq!(
            parse_inlines("**bold** and *italic* then [[target]]"),
            vec![
                InlineSpan::Bold("bold".to_owned()),
                InlineSpan::Text(" and ".to_owned()),
                InlineSpan::Italic("italic".to_owned()),
                InlineSpan::Text(" then ".to_owned()),
                InlineSpan::WikiLink {
                    target: "target".to_owned(),
                    label: "target".to_owned(),
                },
            ]
        );
        assert_eq!(
            parse_inlines("2 * 3 and [[link]]"),
            vec![
                InlineSpan::Text("2 * 3 and ".to_owned()),
                InlineSpan::WikiLink {
                    target: "link".to_owned(),
                    label: "link".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn frontmatter_and_bom_are_stripped_before_parsing_blocks() {
        let source =
            "\u{feff}---\ntitle: Test\n---\n# Heading\n> Quoted\n\n```rust\nlet x = 1;\n```\n";
        let parsed = parse_markdown(source);
        assert_eq!(
            parsed.blocks(),
            &[
                MarkdownBlock::Heading {
                    level: 1,
                    inlines: vec![InlineSpan::Text("Heading".to_owned())],
                },
                MarkdownBlock::Blockquote {
                    inlines: vec![InlineSpan::Text("Quoted".to_owned())],
                },
                MarkdownBlock::Blank,
                MarkdownBlock::CodeBlock {
                    language: Some("rust".to_owned()),
                    lines: vec!["let x = 1;".to_owned()],
                },
                MarkdownBlock::Blank,
            ]
        );
    }

    #[test]
    fn nested_lists_and_checkboxes_preserve_indentation_levels() {
        let source = "- [ ] root\n  - [x] child\n    * grandchild\n\t- tab child\n";
        let parsed = parse_markdown(source);
        assert_eq!(
            parsed.blocks(),
            &[
                MarkdownBlock::List {
                    items: vec![
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 0,
                            line: 1,
                            task: Some(TaskState::Unchecked),
                            inlines: vec![InlineSpan::Text("root".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 1,
                            line: 2,
                            task: Some(TaskState::Checked),
                            inlines: vec![InlineSpan::Text("child".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 2,
                            line: 3,
                            task: None,
                            inlines: vec![InlineSpan::Text("grandchild".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 2,
                            line: 4,
                            task: None,
                            inlines: vec![InlineSpan::Text("tab child".to_owned())],
                        },
                    ],
                },
                MarkdownBlock::Blank,
            ]
        );
    }

    #[test]
    fn task_items_carry_their_source_line_and_toggle_target() {
        let parsed = parse_markdown("---\ntitle: x\n---\n- [ ] task\n");
        assert!(matches!(
            parsed.blocks().first(),
            Some(MarkdownBlock::List { .. })
        ));
        let Some(MarkdownBlock::List { items }) = parsed.blocks().first() else {
            return;
        };
        let Some(item) = items.first() else {
            return;
        };
        assert_eq!(item.line, 4);
        let target = format!("{}{}", super::TASK_TOGGLE_PREFIX, item.line);
        assert_eq!(super::task_toggle_line(&target), Some(4));
        assert_eq!(super::task_toggle_line("Note.md"), None);
    }

    #[test]
    fn comments_are_hidden_but_code_is_literal() {
        let parsed = parse_markdown("a %% hidden %% b\n\n```\n%% code %%\n```\n");
        assert_eq!(
            parsed.blocks(),
            &[
                MarkdownBlock::Paragraph {
                    inlines: vec![InlineSpan::Text("a  b".to_owned())],
                },
                MarkdownBlock::Blank,
                MarkdownBlock::CodeBlock {
                    language: None,
                    lines: vec!["%% code %%".to_owned()],
                },
                MarkdownBlock::Blank,
            ]
        );
    }

    #[test]
    fn callouts_carry_fold_and_nested_blocks() {
        let parsed = parse_markdown("> [!tip]- Read me\n> Body text\n");
        assert!(matches!(
            parsed.blocks().first(),
            Some(MarkdownBlock::Callout { fold: Some(_), .. })
        ));
    }

    #[test]
    fn tables_parse_header_alignment_and_rows() {
        let parsed = parse_markdown("| A | B |\n|---|--:|\n| 1 | 2 |\n");
        assert!(matches!(
            parsed.blocks().first(),
            Some(MarkdownBlock::Table { .. })
        ));
        let Some(MarkdownBlock::Table {
            alignments, rows, ..
        }) = parsed.blocks().first()
        else {
            return;
        };
        assert_eq!(alignments, &[TableAlignment::None, TableAlignment::Right]);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn footnote_references_are_numbered_and_definitions_gathered() {
        let parsed = parse_markdown("Text[^a]\n\n[^a]: note\n");
        assert_eq!(
            parsed.blocks().last(),
            Some(&MarkdownBlock::Footnotes {
                notes: vec![super::Footnote {
                    number: 1,
                    label: "a".to_owned(),
                    blocks: vec![MarkdownBlock::Paragraph {
                        inlines: vec![InlineSpan::Text("note".to_owned())],
                    }],
                }],
            })
        );
    }

    #[test]
    fn inline_embeds_consume_their_closing_delimiters() {
        assert_eq!(
            parse_inlines("![[note]] tail"),
            vec![
                InlineSpan::Embed(super::Embed {
                    target: "note".to_owned(),
                    label: None,
                    image: false,
                    width: None,
                    height: None,
                }),
                InlineSpan::Text(" tail".to_owned()),
            ]
        );
        assert_eq!(
            parse_inlines("![alt](image.png) tail"),
            vec![
                InlineSpan::Embed(super::Embed {
                    target: "image.png".to_owned(),
                    label: Some("alt".to_owned()),
                    image: true,
                    width: None,
                    height: None,
                }),
                InlineSpan::Text(" tail".to_owned()),
            ]
        );
        assert_eq!(
            parse_inlines("![[image.png|alt|300x200]]"),
            vec![InlineSpan::Embed(super::Embed {
                target: "image.png".to_owned(),
                label: Some("alt".to_owned()),
                image: true,
                width: Some(300.0),
                height: Some(200.0),
            })]
        );
    }

    #[test]
    fn standard_links_consume_their_closing_delimiters() {
        assert_eq!(
            parse_inlines("[text](https://example.com) after"),
            vec![
                InlineSpan::Link {
                    text: "text".to_owned(),
                    url: "https://example.com".to_owned(),
                },
                InlineSpan::Text(" after".to_owned()),
            ]
        );
    }

    #[test]
    fn wikilink_subpaths_render_as_paths() {
        assert_eq!(
            parse_inlines("[[Note#Heading]]"),
            vec![InlineSpan::WikiLink {
                target: "Note#Heading".to_owned(),
                label: "Note > Heading".to_owned(),
            }]
        );
        assert_eq!(
            parse_inlines("[[Note#Heading|Alias]]"),
            vec![InlineSpan::WikiLink {
                target: "Note#Heading".to_owned(),
                label: "Alias".to_owned(),
            }]
        );
    }

    #[test]
    fn highlights_tags_and_block_refs_parse() {
        assert_eq!(
            parse_inlines("==🔴red== #tag ((block-a))"),
            vec![
                InlineSpan::Highlight {
                    text: "red".to_owned(),
                    color: Some(painit_core::markdown::HighlightColor::Red),
                },
                InlineSpan::Text(" ".to_owned()),
                InlineSpan::Tag("#tag".to_owned()),
                InlineSpan::Text(" ".to_owned()),
                InlineSpan::BlockRef("block-a".to_owned()),
            ]
        );
        assert_eq!(
            parse_inlines("C# and snake_case"),
            vec![InlineSpan::Text("C# and snake_case".to_owned())]
        );
        assert_eq!(
            parse_inlines("#café and #日本語"),
            vec![
                InlineSpan::Tag("#café".to_owned()),
                InlineSpan::Text(" and ".to_owned()),
                InlineSpan::Tag("#日本語".to_owned()),
            ]
        );
    }

    #[test]
    fn trailing_block_ref_is_split_from_the_paragraph() {
        assert_eq!(
            parse_inlines("body ^block-id"),
            vec![InlineSpan::Text("body ^block-id".to_owned())]
        );
        let math = parse_markdown("x^2\n");
        assert_eq!(
            math.blocks().first(),
            Some(&MarkdownBlock::Paragraph {
                inlines: vec![InlineSpan::Text("x^2".to_owned())],
            })
        );
        let parsed = parse_markdown("body ^block-id\n");
        assert_eq!(
            parsed.blocks().first(),
            Some(&MarkdownBlock::Paragraph {
                inlines: vec![
                    InlineSpan::Text("body".to_owned()),
                    InlineSpan::BlockRef("block-id".to_owned()),
                ],
            })
        );
    }

    #[test]
    fn nested_callouts_get_distinct_fold_ids() {
        let parsed = parse_markdown("> [!note] Outer\n> > [!tip] Inner\n> > body\n");
        assert!(matches!(
            parsed.blocks().first(),
            Some(MarkdownBlock::Callout { .. })
        ));
        let Some(MarkdownBlock::Callout {
            index: outer,
            blocks,
            ..
        }) = parsed.blocks().first()
        else {
            return;
        };
        assert!(matches!(
            blocks.first(),
            Some(MarkdownBlock::Callout { .. })
        ));
        let Some(MarkdownBlock::Callout { index: inner, .. }) = blocks.first() else {
            return;
        };
        assert_ne!(outer, inner);
    }

    #[test]
    fn inline_code_keeps_comment_syntax_literal() {
        assert_eq!(
            parse_markdown("`%%x%%` and %%hidden%%\n").blocks(),
            &[
                MarkdownBlock::Paragraph {
                    inlines: vec![
                        InlineSpan::Code("%%x%%".to_owned()),
                        InlineSpan::Text(" and".to_owned()),
                    ],
                },
                MarkdownBlock::Blank,
            ]
        );
    }

    #[test]
    fn inline_and_display_math_keep_their_tex() {
        assert_eq!(
            parse_inlines("$x^2$ and $$y+1$$ and cost $5 or $6"),
            vec![
                InlineSpan::Math {
                    tex: "x^2".to_owned(),
                    display: false,
                },
                InlineSpan::Text(" and ".to_owned()),
                InlineSpan::Math {
                    tex: "y+1".to_owned(),
                    display: true,
                },
                InlineSpan::Text(" and cost $5 or $6".to_owned()),
            ]
        );
        let parsed = parse_markdown("$$\na + b\n$$\n");
        assert_eq!(
            parsed.blocks().first(),
            Some(&MarkdownBlock::Math {
                tex: "a + b".to_owned(),
            })
        );
    }

    #[test]
    fn unreferenced_footnotes_are_numbered_after_referenced_ones() {
        let parsed = parse_markdown("Text[^b]\n\n[^b]: second\n[^a]: first\n");
        assert!(matches!(
            parsed.blocks().last(),
            Some(MarkdownBlock::Footnotes { .. })
        ));
        let Some(MarkdownBlock::Footnotes { notes }) = parsed.blocks().last() else {
            return;
        };
        assert_eq!(notes.len(), 2);
        let Some(first) = notes.first() else {
            return;
        };
        let Some(second) = notes.get(1) else {
            return;
        };
        assert_eq!(first.label, "b");
        assert_eq!(first.number, 1);
        assert_eq!(second.label, "a");
        assert_eq!(second.number, 2);
    }

    #[test]
    fn block_embeds_select_only_the_referenced_block() {
        let parsed = parse_markdown("first ^one\n\nsecond\n");
        let selected = super::block_section(parsed.blocks(), "one");
        assert_eq!(selected.len(), 1);
        assert!(matches!(
            selected.first(),
            Some(MarkdownBlock::Paragraph { .. })
        ));
    }

    #[test]
    fn every_rendered_block_kind_builds_without_a_window() {
        let source = "\
# Heading

Paragraph with **bold**, *italic*, ~~gone~~, `code`, ==🟢green==, #tag,
[[Note#Heading|Alias]], [link](https://example.com), [^a], and ((block)).

> [!tip]- Callout
> Nested **body**.

| Left | Right |
|:-----|------:|
| 1 | 2 |

- [x] done
- [ ] todo

![[Note]]

![alt](image.png)

```rust
fn main() {}
```

[^a]: Footnote body.
";
        let parsed = parse_markdown(source);
        let theme = Theme::default();
        let handler: super::LinkHandler = Rc::new(|_target, _app| {});
        let _ = super::render_parsed_markdown_scaled(&parsed, &theme, 16.0, &handler);
        let _ =
            super::render_parsed_markdown_with(&parsed, &theme, 16.0, &handler, &FixtureResolver);
        let _ = super::render_hover_preview("Note", source, &theme, 16.0, &handler);
    }
}
