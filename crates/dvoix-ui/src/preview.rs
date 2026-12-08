//! Markdown live-preview parser and GPUI renderer.
//!
//! The parser consumes the same UTF-8 source the editor shows in source mode,
//! strips any leading UTF-8 BOM and YAML frontmatter via
//! [`dvoix_core::split_document`], and produces a UI-free [`ParsedMarkdown`]
//! AST that [`render_parsed_markdown`] turns into styled GPUI views.
//!
//! ## Supported Markdown Subset (MVP)
//!
//! - **Document structure:** optional YAML frontmatter (`---`) stripped before
//!   rendering, ATX headings (`#` through `######`), paragraphs, horizontal
//!   rules (`---`, `***`, `___`), blockquotes (`>`), fenced code blocks
//!   (`` ``` `` or `~~~` with optional language label), unordered lists
//!   (`-`, `*`, `+`), ordered lists (`1.` to start a list or interrupt a
//!   paragraph; subsequent items may use any `N.`), nested list indentation
//!   from leading spaces/tabs, and read-only task checkboxes (`- [ ]`,
//!   `- [x]`, `- [X]`).
//! - **Inline syntax:** inline code (`` `...` ``, evaluated before wikilinks
//!   and emphasis so `` `[[x]]` `` remains literal code), bold (`**...**`),
//!   italic (`*...*`), and clickable `[[wikilinks]]` / `[[target|label]]`.
//! - **Unsupported in MVP:** setext headings, standard inline Markdown links
//!   (`[text](url)`), images, strikethrough (`~~...~~`), backslash escapes,
//!   tables, nested inline formatting, and interactive checkbox toggling.

use std::rc::Rc;

use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px,
};

use crate::theme::Theme;

/// Maximum indentation depth applied visually to nested list items.
const MAX_VISUAL_INDENT_LEVEL: u16 = 8;

/// Pixels added per nested list indentation level.
const INDENT_STEP_PX: f32 = 16.0;

/// Callback invoked when a rendered wikilink is clicked.
pub type LinkHandler = Rc<dyn Fn(String, &mut gpui::App)>;

/// UI-independent Markdown AST produced by [`parse_markdown`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedMarkdown {
    blocks: Vec<MarkdownBlock>,
}

impl ParsedMarkdown {
    /// Returns the parsed block sequence in document order.
    #[must_use]
    pub fn blocks(&self) -> &[MarkdownBlock] {
        &self.blocks
    }
}

/// One top-level Markdown block in [`ParsedMarkdown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    /// Vertical spacer corresponding to an empty line.
    Blank,
    /// Horizontal rule (`---`, `***`, `___`).
    HorizontalRule,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListItem {
    /// Unordered or ordered marker.
    pub marker: ListMarker,
    /// Zero-based nesting level derived from leading indentation.
    pub indent_level: usize,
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

/// One inline run inside a heading, paragraph, blockquote, or list item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    /// Unstyled plain text.
    Text(String),
    /// Monospace inline code span (`` `...` ``).
    Code(String),
    /// Bold span (`**...**`).
    Bold(String),
    /// Italic span (`*...*`).
    Italic(String),
    /// Clickable `[[target]]` or `[[target|label]]` wikilink.
    WikiLink {
        /// Target note identifier or name.
        target: String,
        /// Display label shown in preview.
        label: String,
    },
}

/// Parses a Markdown source string into a cacheable [`ParsedMarkdown`] AST.
#[must_use]
pub fn parse_markdown(source: &str) -> ParsedMarkdown {
    let mut blocks: Vec<MarkdownBlock> = Vec::new();
    let body = dvoix_core::split_document(source).body;
    let lines: Vec<&str> = body
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut index = 0;

    while let Some(line) = lines.get(index).copied() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blocks.push(MarkdownBlock::Blank);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((marker, language)) = fence_start(trimmed) {
            let mut code: Vec<String> = Vec::new();
            index = index.saturating_add(1);
            while let Some(next) = lines.get(index).copied() {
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

        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::HorizontalRule);
            index = index.saturating_add(1);
            continue;
        }

        if let Some((level, text)) = atx_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                inlines: parse_inlines(text),
            });
            index = index.saturating_add(1);
            continue;
        }

        if trimmed.starts_with('>') {
            let mut quote = Vec::new();
            while let Some(next) = lines.get(index).copied() {
                let next = next.trim();
                if !next.starts_with('>') {
                    break;
                }
                quote.push(next.trim_start_matches('>').trim_start().to_owned());
                index = index.saturating_add(1);
            }
            let joined = quote.join(" ");
            blocks.push(MarkdownBlock::Blockquote {
                inlines: parse_inlines(&joined),
            });
            continue;
        }

        if list_marker_starts_list(trimmed) {
            let mut items = Vec::new();
            while let Some(next) = lines.get(index).copied() {
                let indent_level = leading_indent_columns(next) / 2;
                let trimmed_item = next.trim_start();
                let Some((marker, text)) = list_marker(trimmed_item) else {
                    break;
                };
                items.push(parse_list_item(marker, indent_level, text));
                index = index.saturating_add(1);
            }
            blocks.push(MarkdownBlock::List { items });
            continue;
        }

        let mut paragraph_lines = Vec::new();
        while let Some(next) = lines.get(index).copied() {
            let next = next.trim();
            if next.is_empty()
                || fence_start(next).is_some()
                || atx_heading(next).is_some()
                || next.starts_with('>')
                || list_marker_starts_list(next)
                || is_horizontal_rule(next)
            {
                break;
            }
            paragraph_lines.push(next.to_owned());
            index = index.saturating_add(1);
        }
        let joined = paragraph_lines.join(" ");
        blocks.push(MarkdownBlock::Paragraph {
            inlines: parse_inlines(&joined),
        });
    }

    ParsedMarkdown { blocks }
}

/// Renders a pre-parsed [`ParsedMarkdown`] AST into a GPUI element.
#[must_use]
pub fn render_parsed_markdown(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    on_link: &LinkHandler,
) -> AnyElement {
    let mut blocks: Vec<AnyElement> = Vec::with_capacity(parsed.blocks.len());
    let mut next_link_id = 0_usize;

    for block in &parsed.blocks {
        let element = match block {
            MarkdownBlock::Blank => div().h(px(8.0)).into_any_element(),
            MarkdownBlock::HorizontalRule => div()
                .h(px(1.0))
                .w_full()
                .bg(theme.border)
                .my(px(8.0))
                .into_any_element(),
            MarkdownBlock::Heading { level, inlines } => {
                render_heading(*level, inlines, theme, on_link, &mut next_link_id)
            }
            MarkdownBlock::CodeBlock { language, lines } => {
                render_code_block(lines, language.as_deref(), theme)
            }
            MarkdownBlock::Blockquote { inlines } => div()
                .border_l_2()
                .border_color(theme.accent)
                .pl(px(10.0))
                .py(px(4.0))
                .child(render_paragraph(
                    inlines,
                    theme,
                    on_link,
                    Some(theme.muted),
                    &mut next_link_id,
                ))
                .into_any_element(),
            MarkdownBlock::List { items } => div()
                .flex()
                .flex_col()
                .children(
                    items
                        .iter()
                        .map(|item| render_list_item(item, theme, on_link, &mut next_link_id)),
                )
                .into_any_element(),
            MarkdownBlock::Paragraph { inlines } => {
                render_paragraph(inlines, theme, on_link, None, &mut next_link_id)
            }
        };
        blocks.push(element);
    }

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(16.0))
        .text_color(theme.foreground)
        .children(blocks)
        .into_any_element()
}

/// Parses and renders a Markdown source string into a block-level GPUI element.
#[must_use]
pub fn render_markdown(source: &str, theme: &Theme, on_link: &LinkHandler) -> AnyElement {
    let parsed = parse_markdown(source);
    render_parsed_markdown(&parsed, theme, on_link)
}

/// Fenced code block opening.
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

/// Returns whether `line` closes a fenced code block.
fn closes_fence(line: &str, marker: u8) -> bool {
    let trimmed = line.trim();
    let len = trimmed.bytes().take_while(|byte| *byte == marker).count();
    len >= 3
        && trimmed
            .get(len..)
            .is_some_and(|rest| rest.trim().is_empty())
}

/// Returns whether `line` is a horizontal rule.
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

/// Parses an ATX heading into its level and text.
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

/// Counts leading spaces and tabs as visual indentation columns.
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

/// Parses a list marker from a trimmed line.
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

/// Returns whether a list marker may start a list block or interrupt a paragraph.
///
/// Only unordered markers and `1.` may start or interrupt so standalone years
/// like `"2026. was a year"` stay plain paragraphs.
fn list_marker_starts_list(line: &str) -> bool {
    match list_marker(line) {
        Some((ListMarker::Unordered, _)) => true,
        Some((ListMarker::Ordered(number), _)) => number == 1,
        None => false,
    }
}

/// Parses a single list item's checkbox state and inline runs.
fn parse_list_item(marker: ListMarker, indent_level: usize, text: &str) -> ListItem {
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
        task,
        inlines: parse_inlines(rest),
    }
}

/// Parses inline Markdown into [`InlineSpan`] runs.
///
/// Delimiters are evaluated at the earliest occurrence in the remaining text,
/// with inline code checked before wikilinks and emphasis at offset `0` so
/// `` `[[x]]` `` remains literal code.
fn parse_inlines(text: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut cursor = 0_usize;

    while cursor < text.len() {
        let rest = text.get(cursor..).unwrap_or_default();
        let earliest = ["`", "[[", "**", "*"]
            .into_iter()
            .filter_map(|needle| rest.find(needle))
            .min();

        match earliest {
            None => {
                push_plain_span(&mut spans, rest);
                break;
            }
            Some(offset) if offset > 0 => {
                let prefix = rest.get(..offset).unwrap_or_default();
                push_plain_span(&mut spans, prefix);
                cursor = cursor.saturating_add(offset);
                continue;
            }
            Some(_) => {}
        }

        if let Some(after_open) = rest.strip_prefix('`')
            && let Some(end) = after_open.find('`')
        {
            let code = after_open.get(..end).unwrap_or_default();
            spans.push(InlineSpan::Code(code.to_owned()));
            cursor = cursor
                .saturating_add(1)
                .saturating_add(end)
                .saturating_add(1);
            continue;
        }

        if let Some(after_open) = rest.strip_prefix("[[")
            && let Some(end) = after_open.find("]]")
        {
            let inner = after_open.get(..end).unwrap_or_default();
            let (target, label) = inner
                .split_once('|')
                .map_or((inner, inner), |(target, label)| (target, label));
            spans.push(InlineSpan::WikiLink {
                target: target.trim().to_owned(),
                label: label.trim().to_owned(),
            });
            cursor = cursor
                .saturating_add(2)
                .saturating_add(end)
                .saturating_add(2);
            continue;
        }

        if let Some(after_open) = rest.strip_prefix("**")
            && let Some(end) = after_open.find("**")
        {
            let bold = after_open.get(..end).unwrap_or_default();
            spans.push(InlineSpan::Bold(bold.to_owned()));
            cursor = cursor
                .saturating_add(2)
                .saturating_add(end)
                .saturating_add(2);
            continue;
        }

        if let Some(after_open) = rest.strip_prefix('*')
            && let Some(end) = after_open.find('*')
        {
            let italic = after_open.get(..end).unwrap_or_default();
            spans.push(InlineSpan::Italic(italic.to_owned()));
            cursor = cursor
                .saturating_add(1)
                .saturating_add(end)
                .saturating_add(1);
            continue;
        }

        // Unclosed delimiter at `rest` start: emit literally so later inline
        // spans on the same line are still parsed.
        let literal_len = if rest.starts_with("[[") || rest.starts_with("**") {
            2
        } else {
            rest.chars().next().map_or(1, char::len_utf8)
        };
        let literal = rest.get(..literal_len).unwrap_or_default();
        push_plain_span(&mut spans, literal);
        cursor = cursor.saturating_add(literal_len);
    }

    spans
}

/// Appends plain text, merging adjacent [`InlineSpan::Text`] runs.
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

/// Renders a heading block.
fn render_heading(
    level: u8,
    inlines: &[InlineSpan],
    theme: &Theme,
    on_link: &LinkHandler,
    next_link_id: &mut usize,
) -> AnyElement {
    let (size, weight, color) = match level {
        1 => (26.0, FontWeight::BOLD, theme.heading),
        2 => (22.0, FontWeight::BOLD, theme.heading),
        3 => (19.0, FontWeight::SEMIBOLD, theme.heading),
        4 => (17.0, FontWeight::SEMIBOLD, theme.foreground),
        5 => (16.0, FontWeight::MEDIUM, theme.foreground),
        _ => (15.0, FontWeight::MEDIUM, theme.muted),
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .pt(px(8.0))
        .pb(px(2.0))
        .text_size(px(size))
        .font_weight(weight)
        .text_color(color)
        .children(render_inlines(
            inlines,
            theme,
            on_link,
            Some(color),
            next_link_id,
        ))
        .into_any_element()
}

/// Renders a fenced code block.
fn render_code_block(lines: &[String], language: Option<&str>, theme: &Theme) -> AnyElement {
    let mut block = div()
        .flex()
        .flex_col()
        .bg(theme.panel)
        .border_1()
        .border_color(theme.border)
        .rounded_md()
        .p(px(10.0))
        .font_family("monospace")
        .text_size(px(13.0))
        .text_color(theme.code);
    if let Some(language) = language {
        block = block.child(
            div()
                .text_size(px(11.0))
                .text_color(theme.muted)
                .child(language.to_owned()),
        );
    }
    block
        .children(lines.iter().map(|line| div().child(line.clone())))
        .into_any_element()
}

/// Renders one list item.
fn render_list_item(
    item: &ListItem,
    theme: &Theme,
    on_link: &LinkHandler,
    next_link_id: &mut usize,
) -> AnyElement {
    let bullet = match item.marker {
        ListMarker::Unordered => "•".to_owned(),
        ListMarker::Ordered(number) => format!("{number}."),
    };
    let clamped_indent = u16::try_from(item.indent_level)
        .unwrap_or(MAX_VISUAL_INDENT_LEVEL)
        .min(MAX_VISUAL_INDENT_LEVEL);
    let indent_px = f32::from(clamped_indent) * INDENT_STEP_PX;

    let bullet_color = match item.task {
        Some(TaskState::Checked) => theme.success,
        Some(TaskState::Unchecked) => theme.muted,
        None => theme.accent,
    };
    let bullet_text = match item.task {
        Some(TaskState::Checked) => "☑".to_owned(),
        Some(TaskState::Unchecked) => "☐".to_owned(),
        None => bullet,
    };

    div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .pl(px(8.0 + indent_px))
        .py(px(1.0))
        .text_color(theme.foreground)
        .child(
            div()
                .w(px(18.0))
                .flex_none()
                .text_color(bullet_color)
                .child(bullet_text),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_wrap()
                .items_center()
                .children(render_inlines(
                    &item.inlines,
                    theme,
                    on_link,
                    None,
                    next_link_id,
                )),
        )
        .into_any_element()
}

/// Renders a paragraph of inline spans.
fn render_paragraph(
    inlines: &[InlineSpan],
    theme: &Theme,
    on_link: &LinkHandler,
    color: Option<Hsla>,
    next_link_id: &mut usize,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .text_color(color.unwrap_or(theme.foreground))
        .children(render_inlines(inlines, theme, on_link, color, next_link_id))
        .into_any_element()
}

/// Renders parsed [`InlineSpan`] runs into styled GPUI elements.
fn render_inlines(
    inlines: &[InlineSpan],
    theme: &Theme,
    on_link: &LinkHandler,
    base_color: Option<Hsla>,
    next_link_id: &mut usize,
) -> Vec<AnyElement> {
    let mut chunks = Vec::new();
    let color = base_color.unwrap_or(theme.foreground);

    for span in inlines {
        match span {
            InlineSpan::Text(text) => push_plain(&mut chunks, text, color),
            InlineSpan::Code(code) => chunks.push(
                div()
                    .font_family("monospace")
                    .text_color(theme.code)
                    .bg(theme.panel)
                    .px(px(3.0))
                    .rounded_sm()
                    .child(code.clone())
                    .into_any_element(),
            ),
            InlineSpan::Bold(bold) => {
                push_emphasis(&mut chunks, bold, color, Emphasis::Bold);
            }
            InlineSpan::Italic(italic) => {
                push_emphasis(&mut chunks, italic, color, Emphasis::Italic);
            }
            InlineSpan::WikiLink { target, label } => {
                let link_id = *next_link_id;
                *next_link_id = next_link_id.saturating_add(1);
                let handler = Rc::clone(on_link);
                let click_target = target.clone();
                chunks.push(
                    div()
                        .id(SharedString::from(format!("wikilink-{link_id}")))
                        .text_color(theme.accent)
                        .underline()
                        .cursor_pointer()
                        .child(label.clone())
                        .on_click(move |_event, _window, cx| handler(click_target.clone(), cx))
                        .into_any_element(),
                );
            }
        }
    }

    chunks
}

/// Pushes unstyled text, splitting on whitespace so it can wrap.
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

/// Inline emphasis style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emphasis {
    Bold,
    Italic,
}

/// Pushes an emphasized inline run.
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

#[cfg(test)]
mod tests {
    use super::{
        InlineSpan, ListItem, ListMarker, MarkdownBlock, TaskState, atx_heading,
        is_horizontal_rule, list_marker, list_marker_starts_list, parse_inlines, parse_markdown,
    };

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
                            task: None,
                            inlines: vec![InlineSpan::Text("first".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Ordered(2),
                            indent_level: 0,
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
                            task: Some(TaskState::Unchecked),
                            inlines: vec![InlineSpan::Text("root".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 1,
                            task: Some(TaskState::Checked),
                            inlines: vec![InlineSpan::Text("child".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 2,
                            task: None,
                            inlines: vec![InlineSpan::Text("grandchild".to_owned())],
                        },
                        ListItem {
                            marker: ListMarker::Unordered,
                            indent_level: 2,
                            task: None,
                            inlines: vec![InlineSpan::Text("tab child".to_owned())],
                        },
                    ],
                },
                MarkdownBlock::Blank,
            ]
        );
    }
}
