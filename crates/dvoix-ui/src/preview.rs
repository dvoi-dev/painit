//! Markdown live-preview rendering for the GPUI editor.
//!
//! The renderer consumes the same UTF-8 source the editor shows in source mode
//! and translates the structures specified by SPEC-0001 into styled GPUI views:
//! headings, lists, task checkboxes, fenced code blocks, blockquotes, and
//! clickable `[[wikilinks]]`.

use std::rc::Rc;

use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px,
};

use crate::theme::Theme;

/// Callback invoked when a rendered wikilink is clicked.
pub type LinkHandler = Rc<dyn Fn(String, &mut gpui::App)>;

/// Renders a Markdown source string into a block-level GPUI element.
#[must_use]
pub fn render_markdown(source: &str, theme: &Theme, on_link: &LinkHandler) -> AnyElement {
    let mut blocks: Vec<AnyElement> = Vec::new();
    let body = dvoix_core::split_document(source).body;
    let lines: Vec<&str> = body.split('\n').collect();
    let mut index = 0;

    while let Some(line) = lines.get(index).copied() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            blocks.push(div().h(px(8.0)).into_any_element());
            index = index.saturating_add(1);
            continue;
        }

        if let Some((marker, language)) = fence_start(trimmed) {
            let mut code: Vec<&str> = Vec::new();
            index = index.saturating_add(1);
            while let Some(next) = lines.get(index).copied() {
                if closes_fence(next, marker) {
                    index = index.saturating_add(1);
                    break;
                }
                code.push(next);
                index = index.saturating_add(1);
            }
            blocks.push(render_code_block(&code, language, theme));
            continue;
        }

        if is_horizontal_rule(trimmed) {
            blocks.push(
                div()
                    .h(px(1.0))
                    .w_full()
                    .bg(theme.border)
                    .my(px(8.0))
                    .into_any_element(),
            );
            index = index.saturating_add(1);
            continue;
        }

        if let Some((level, text)) = atx_heading(trimmed) {
            blocks.push(render_heading(level, text, theme, on_link));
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
            blocks.push(
                div()
                    .border_l_2()
                    .border_color(theme.accent)
                    .pl(px(10.0))
                    .py(px(4.0))
                    .child(paragraph(&joined, theme, on_link, Some(theme.muted)))
                    .into_any_element(),
            );
            continue;
        }

        if list_marker(trimmed).is_some() {
            let mut items = Vec::new();
            while let Some(next) = lines.get(index).copied() {
                let next = next.trim_start();
                let Some((marker, text)) = list_marker(next) else {
                    break;
                };
                items.push(render_list_item(marker, text, theme, on_link));
                index = index.saturating_add(1);
            }
            blocks.push(div().flex().flex_col().children(items).into_any_element());
            continue;
        }

        let mut paragraph_lines = Vec::new();
        while let Some(next) = lines.get(index).copied() {
            let next = next.trim();
            if next.is_empty()
                || fence_start(next).is_some()
                || atx_heading(next).is_some()
                || next.starts_with('>')
                || list_marker_can_interrupt(next)
                || is_horizontal_rule(next)
            {
                break;
            }
            paragraph_lines.push(next.to_owned());
            index = index.saturating_add(1);
        }
        let joined = paragraph_lines.join(" ");
        blocks.push(paragraph(&joined, theme, on_link, None));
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

/// A parsed list marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListMarker {
    Unordered,
    Ordered(usize),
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

/// Returns whether a list marker may interrupt the preceding paragraph.
fn list_marker_can_interrupt(line: &str) -> bool {
    match list_marker(line) {
        Some((ListMarker::Unordered, _)) => true,
        Some((ListMarker::Ordered(number), _)) => number == 1,
        None => false,
    }
}

/// Renders a heading block.
fn render_heading(level: u8, text: &str, theme: &Theme, on_link: &LinkHandler) -> AnyElement {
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
        .children(inline_chunks(text, theme, on_link, Some(color)))
        .into_any_element()
}

/// Renders a fenced code block.
fn render_code_block(lines: &[&str], language: Option<String>, theme: &Theme) -> AnyElement {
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
                .child(language),
        );
    }
    block
        .children(lines.iter().map(|line| div().child((*line).to_owned())))
        .into_any_element()
}

/// Renders one list item.
fn render_list_item(
    marker: ListMarker,
    text: &str,
    theme: &Theme,
    on_link: &LinkHandler,
) -> AnyElement {
    let (bullet, indent) = match marker {
        ListMarker::Unordered => ("•".to_owned(), 0.0),
        ListMarker::Ordered(number) => (format!("{number}."), 0.0),
    };

    let (checked, text) = if let Some(rest) = text.strip_prefix("[ ] ") {
        (Some(false), rest)
    } else if let Some(rest) = text
        .strip_prefix("[x] ")
        .or_else(|| text.strip_prefix("[X] "))
    {
        (Some(true), rest)
    } else {
        (None, text)
    };

    let bullet_color = match checked {
        Some(true) => theme.success,
        Some(false) => theme.muted,
        None => theme.accent,
    };
    let bullet_text = match checked {
        Some(true) => "☑".to_owned(),
        Some(false) => "☐".to_owned(),
        None => bullet,
    };

    div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .pl(px(8.0 + indent))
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
                .children(inline_chunks(text, theme, on_link, None)),
        )
        .into_any_element()
}

/// Renders a paragraph of inline content.
fn paragraph(text: &str, theme: &Theme, on_link: &LinkHandler, color: Option<Hsla>) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .text_color(color.unwrap_or(theme.foreground))
        .children(inline_chunks(text, theme, on_link, color))
        .into_any_element()
}

/// Splits inline Markdown into styled GPUI elements.
fn inline_chunks(
    text: &str,
    theme: &Theme,
    on_link: &LinkHandler,
    base_color: Option<Hsla>,
) -> Vec<AnyElement> {
    let mut chunks = Vec::new();
    let mut cursor = 0;
    let color = base_color.unwrap_or(theme.foreground);

    while cursor < text.len() {
        let rest = text.get(cursor..).unwrap_or_default();
        let earliest = ["[[", "`", "**", "*"]
            .into_iter()
            .filter_map(|needle| rest.find(needle))
            .min();
        if let Some(offset) = earliest
            && offset > 0
        {
            let prefix = rest.get(..offset).unwrap_or_default();
            push_plain(&mut chunks, prefix, color);
            cursor = cursor.saturating_add(offset);
            continue;
        }

        if let Some(link_start) = rest.find("[[")
            && let Some(link_end) = rest[link_start.saturating_add(2)..].find("]]")
        {
            let before = rest.get(..link_start).unwrap_or_default();
            push_plain(&mut chunks, before, color);
            let inner = rest
                .get(
                    link_start.saturating_add(2)
                        ..link_start.saturating_add(2).saturating_add(link_end),
                )
                .unwrap_or_default();
            let (target, label) = inner
                .split_once('|')
                .map_or((inner, inner), |(target, label)| (target, label));
            let target = target.trim().to_owned();
            let label = label.trim().to_owned();
            let handler = Rc::clone(on_link);
            let click_target = target;
            chunks.push(
                div()
                    .id(SharedString::from(format!("wikilink-{link_start}")))
                    .text_color(theme.accent)
                    .underline()
                    .cursor_pointer()
                    .child(label)
                    .on_click(move |_event, _window, cx| handler(click_target.clone(), cx))
                    .into_any_element(),
            );
            cursor = cursor
                .saturating_add(link_start)
                .saturating_add(2)
                .saturating_add(link_end)
                .saturating_add(2);
            continue;
        }

        if let Some(rest) = rest.strip_prefix("**")
            && let Some(end) = rest.find("**")
        {
            let bold = rest.get(..end).unwrap_or_default();
            push_emphasis(&mut chunks, bold, color, Emphasis::Bold, theme);
            cursor = cursor
                .saturating_add(2)
                .saturating_add(end)
                .saturating_add(2);
            continue;
        }

        if let Some(rest) = rest.strip_prefix('`')
            && let Some(end) = rest.find('`')
        {
            let code = rest.get(..end).unwrap_or_default();
            chunks.push(
                div()
                    .font_family("monospace")
                    .text_color(theme.code)
                    .bg(theme.panel)
                    .px(px(3.0))
                    .rounded_sm()
                    .child(code.to_owned())
                    .into_any_element(),
            );
            cursor = cursor
                .saturating_add(1)
                .saturating_add(end)
                .saturating_add(1);
            continue;
        }

        if let Some(rest) = rest.strip_prefix('*')
            && let Some(end) = rest.find('*')
        {
            let italic = rest.get(..end).unwrap_or_default();
            push_emphasis(&mut chunks, italic, color, Emphasis::Italic, theme);
            cursor = cursor
                .saturating_add(1)
                .saturating_add(end)
                .saturating_add(1);
            continue;
        }

        push_plain(&mut chunks, rest, color);
        break;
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
fn push_emphasis(
    chunks: &mut Vec<AnyElement>,
    text: &str,
    color: Hsla,
    emphasis: Emphasis,
    theme: &Theme,
) {
    let mut element = div()
        .text_color(color)
        .child(SharedString::from(text.to_owned()));
    element = match emphasis {
        Emphasis::Bold => element.font_weight(FontWeight::BOLD),
        Emphasis::Italic => element.italic().font_weight(FontWeight::NORMAL),
    };
    let _ = theme;
    chunks.push(element.into_any_element());
}

#[cfg(test)]
mod tests {
    use super::{ListMarker, atx_heading, is_horizontal_rule, list_marker};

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
    fn only_number_one_can_interrupt_a_paragraph() {
        assert!(super::list_marker_can_interrupt("1. item"));
        assert!(super::list_marker_can_interrupt("- item"));
        assert!(!super::list_marker_can_interrupt("2026. not a list"));
    }
}
