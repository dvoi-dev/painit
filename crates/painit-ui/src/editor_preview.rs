// Adapted from Scoria (MIT, (c) 2026 ragtux).
//! Live Preview display lines for the editor: the Markdown syntax hidden
//! except on the caret line, and the rendered text the reader sees instead.
//!
//! Scoria's `editor.rs` builds a widget list for every line and then shapes
//! the source in Source mode and the widgets in Live Preview. Painit has no
//! widget layer yet, so the same result is produced as a display string plus
//! a byte map back to the source. The caret line stays raw, exactly as
//! Obsidian and Scoria keep it while editing.
//!
//! The module is pure: it neither shapes nor paints, which keeps the parser
//! testable without a window and lets the text area reuse it for hit testing.

#![allow(
    clippy::indexing_slicing,
    reason = "byte indices come from str::find and char boundaries on the scanned line"
)]

use std::ops::Range;

use painit_core::markdown::HighlightColor;
use painit_core::settings::AppConfig;

/// Width of the line-number gutter, including its right margin.
pub const GUTTER_WIDTH: f32 = 44.0;

/// The three Editor-tab view toggles the editor draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorChrome {
    /// `showLineNumber`, default off.
    pub line_numbers: bool,
    /// `showIndentGuide`, default on.
    pub indent_guides: bool,
    /// `rightToLeft`, default off.
    pub right_to_left: bool,
}

impl Default for EditorChrome {
    fn default() -> Self {
        Self {
            line_numbers: false,
            indent_guides: true,
            right_to_left: false,
        }
    }
}

impl EditorChrome {
    /// The toggles as `.painit/app.json` has them, with Obsidian's defaults
    /// for a key the file lacks.
    #[must_use]
    pub fn from_app(app: &AppConfig) -> Self {
        let default = Self::default();
        Self {
            line_numbers: app.show_line_number.unwrap_or(default.line_numbers),
            indent_guides: app.show_indent_guide.unwrap_or(default.indent_guides),
            right_to_left: app.right_to_left.unwrap_or(default.right_to_left),
        }
    }

    /// Whether Live Preview is on in source mode, default on.
    #[must_use]
    pub fn live_preview(app: &AppConfig) -> bool {
        app.live_preview.unwrap_or(true)
    }
}

/// The inline styles one run of preview text carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PreviewStyle {
    /// `**bold**` or `__bold__`.
    pub bold: bool,
    /// `*italic*` or `_italic_`.
    pub italic: bool,
    /// `~~strikethrough~~`.
    pub strike: bool,
    /// Inline code or inline math.
    pub code: bool,
    /// `==highlight==`, with its optional leading colour emoji.
    pub highlight: Option<HighlightColor>,
    /// `[text](url)`, `[[target|alias]]`, or `<url>`.
    pub link: bool,
    /// `#tag`.
    pub tag: bool,
    /// Heading level, `0` when the run is not in a heading.
    pub heading: u8,
    /// Quote marker or other chrome shown dimmed.
    pub dim: bool,
}

impl PreviewStyle {
    fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    fn italic(self) -> Self {
        Self {
            italic: true,
            ..self
        }
    }

    fn strike(self) -> Self {
        Self {
            strike: true,
            ..self
        }
    }

    fn code(self) -> Self {
        Self { code: true, ..self }
    }

    fn link(self) -> Self {
        Self { link: true, ..self }
    }

    fn tag(self) -> Self {
        Self { tag: true, ..self }
    }

    fn heading(self, level: u8) -> Self {
        Self {
            heading: level,
            ..self
        }
    }

    fn dim(self) -> Self {
        Self { dim: true, ..self }
    }

    fn highlight(self, color: Option<HighlightColor>) -> Self {
        Self {
            highlight: Some(color.unwrap_or(HighlightColor::Yellow)),
            ..self
        }
    }
}

/// One styled run of a [`PreviewLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewSpan {
    /// Length in display bytes.
    pub len: usize,
    /// Style of the run.
    pub style: PreviewStyle,
}

/// The text the editor draws for one source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewLine {
    /// The rendered text, with Markdown markers removed.
    pub text: String,
    /// Display byte boundary to source byte offset. One longer than `text`.
    pub source_cols: Vec<usize>,
    /// Styled runs covering `text` in order.
    pub spans: Vec<PreviewSpan>,
}

impl PreviewLine {
    /// A line whose display and source bytes are identical.
    #[must_use]
    pub fn identity(source: &str) -> Self {
        Self {
            text: source.to_owned(),
            source_cols: (0..=source.len()).collect(),
            spans: if source.is_empty() {
                Vec::new()
            } else {
                vec![PreviewSpan {
                    len: source.len(),
                    style: PreviewStyle::default(),
                }]
            },
        }
    }

    /// Maps a source byte column to the display byte at or after it.
    ///
    /// A caret inside hidden syntax (a heading marker, a link target) lands
    /// on the visible text that follows it.
    #[must_use]
    pub fn display_index(&self, source_col: usize) -> usize {
        if self.source_cols.is_empty() {
            return 0;
        }
        self.source_cols
            .partition_point(|&column| column < source_col)
            .min(self.text.len())
    }

    /// Maps a display byte back to the source byte it came from.
    #[must_use]
    pub fn source_index(&self, display_col: usize) -> usize {
        self.source_cols
            .get(display_col.min(self.text.len()))
            .copied()
            .unwrap_or(0)
    }

    /// Whether display and source offsets are the same.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.text.len() == self.source_cols.len().saturating_sub(1)
            && self
                .source_cols
                .iter()
                .copied()
                .eq(0..self.source_cols.len())
    }

    /// The style at a display byte, if any.
    #[must_use]
    pub fn style_at(&self, display_col: usize) -> PreviewStyle {
        let mut start: usize = 0;
        for span in &self.spans {
            let end = start.saturating_add(span.len);
            if display_col < end {
                return span.style;
            }
            start = end;
        }
        PreviewStyle::default()
    }

    /// Appends a marker (the fold ellipsis) after the rendered text.
    pub fn append_marker(&mut self, marker: &str, style: PreviewStyle) {
        let source_end = self.source_cols.last().copied().unwrap_or(0);
        for character in marker.chars() {
            let mut buffer = [0_u8; 4];
            let encoded = character.encode_utf8(&mut buffer);
            for _ in 0..encoded.len() {
                self.source_cols.push(source_end);
            }
            self.text.push(character);
        }
        let len = marker.len();
        if len == 0 {
            return;
        }
        match self.spans.last_mut() {
            Some(span) if span.style == style => span.len = span.len.saturating_add(len),
            _ => self.spans.push(PreviewSpan { len, style }),
        }
    }
}

/// How a line should be rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewRequest {
    /// Source mode: every marker stays visible.
    Source,
    /// Live Preview: markers are hidden.
    Live,
    /// Live Preview with the caret on this line: the source stays visible.
    LiveActive,
}

/// Renders one source line for Live Preview.
#[must_use]
pub fn preview_line(source: &str, request: PreviewRequest) -> PreviewLine {
    if request != PreviewRequest::Live || source.is_empty() {
        return PreviewLine::identity(source);
    }
    let mut build = Build::default();
    render_line(&mut build, source);
    build.finish(source.len())
}

#[derive(Default)]
struct Build {
    text: String,
    source_cols: Vec<usize>,
    styles: Vec<PreviewStyle>,
}

impl Build {
    fn push_char(&mut self, character: char, source_start: usize, style: PreviewStyle) {
        let mut buffer = [0_u8; 4];
        let encoded = character.encode_utf8(&mut buffer);
        for offset in 0..encoded.len() {
            self.source_cols.push(source_start.saturating_add(offset));
            self.styles.push(style);
        }
        self.text.push(character);
    }

    fn push_str(&mut self, text: &str, source_start: usize, style: PreviewStyle) {
        for (offset, character) in text.char_indices() {
            self.push_char(character, source_start.saturating_add(offset), style);
        }
    }

    fn finish(mut self, source_len: usize) -> PreviewLine {
        self.source_cols.push(source_len);
        let mut spans = Vec::new();
        let mut start = 0;
        for (offset, style) in self.styles.iter().copied().enumerate() {
            if offset > 0 && style != self.styles[offset - 1] {
                spans.push(PreviewSpan {
                    len: offset - start,
                    style: self.styles[start],
                });
                start = offset;
            }
        }
        if start < self.styles.len() {
            spans.push(PreviewSpan {
                len: self.styles.len() - start,
                style: self.styles[start],
            });
        }
        PreviewLine {
            text: self.text,
            source_cols: self.source_cols,
            spans,
        }
    }
}

fn render_line(build: &mut Build, source: &str) {
    let indent = source.len() - source.trim_start_matches([' ', '\t']).len();
    let after_indent = &source[indent..];
    if indent <= 3
        && let Some((level, marker_len)) = heading_prefix(after_indent)
    {
        build.push_str(&source[..indent], 0, PreviewStyle::default().dim());
        let content_start = indent.saturating_add(marker_len);
        let content = &source[content_start..];
        let content = content.trim_end_matches(['#', ' ']);
        build.push_str(
            content,
            content_start,
            PreviewStyle::default().heading(level),
        );
        return;
    }

    let mut position = 0;
    // Blockquote markers stay visible but dimmed, as Obsidian's quote bar
    // marks the block without eating the author's text.
    while source[position..].starts_with('>') {
        build.push_char('>', position, PreviewStyle::default().dim());
        position = position.saturating_add(1);
        if source[position..].starts_with(' ') {
            build.push_char(' ', position, PreviewStyle::default().dim());
            position = position.saturating_add(1);
        }
    }
    let rest = &source[position..];
    let whitespace = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    build.push_str(&rest[..whitespace], position, PreviewStyle::default());
    position = position.saturating_add(whitespace);
    let rest = &source[position..];

    if let Some((marker_len, bullet)) = list_marker(rest) {
        if let Some(bullet) = bullet {
            build.push_char(bullet, position, PreviewStyle::default().dim());
            if marker_len > 1 {
                build.push_char(' ', position.saturating_add(1), PreviewStyle::default());
            }
        } else {
            build.push_str(&rest[..marker_len], position, PreviewStyle::default().dim());
        }
        position = position.saturating_add(marker_len);
    }

    let rest = &source[position..];
    if let Some((checked, marker_len)) = task_marker(rest) {
        let mark = if checked { '\u{2611}' } else { '\u{2610}' };
        build.push_char(mark, position, PreviewStyle::default());
        position = position.saturating_add(marker_len);
        if source[position..].starts_with(' ') {
            build.push_char(' ', position, PreviewStyle::default());
            position = position.saturating_add(1);
        }
    }

    scan_segment(
        build,
        &source[position..],
        position,
        PreviewStyle::default(),
    );
}

/// Heading level and the byte length of `###` plus its following space.
fn heading_prefix(text: &str) -> Option<(u8, usize)> {
    let hashes = text
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &text[hashes..];
    if after.is_empty() {
        return Some((u8::try_from(hashes).unwrap_or(1), hashes));
    }
    if !after.starts_with(' ') {
        return None;
    }
    Some((u8::try_from(hashes).unwrap_or(1), hashes + 1))
}

/// Unordered list marker, or an ordered one that stays as written.
fn list_marker(text: &str) -> Option<(usize, Option<char>)> {
    let mut chars = text.chars();
    let first = chars.next()?;
    if matches!(first, '-' | '*' | '+') && text[first.len_utf8()..].starts_with(' ') {
        return Some((first.len_utf8() + 1, Some('\u{2022}')));
    }
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let after = &text[digits..];
        if (after.starts_with(". ") || after.starts_with(") ")) && digits <= 9 {
            return Some((digits + 2, None));
        }
    }
    None
}

/// Task checkbox and the byte length of `[ ]` or `[x]`.
fn task_marker(text: &str) -> Option<(bool, usize)> {
    let bytes = text.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'[' || bytes[2] != b']' {
        return None;
    }
    let checked = match bytes[1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    Some((checked, 3))
}

fn scan_segment(build: &mut Build, segment: &str, base: usize, style: PreviewStyle) {
    let mut position = 0;
    while position < segment.len() {
        let rest = &segment[position..];
        let source = base.saturating_add(position);

        if let Some(len) = comment_len(rest) {
            position = position.saturating_add(len);
            continue;
        }

        if let Some((run, inner_start)) = code_opener(rest)
            && let Some(close) = find_closer(&rest[inner_start..], &"`".repeat(run))
        {
            let inner = &rest[inner_start..inner_start + close];
            scan_segment(
                build,
                inner,
                source.saturating_add(inner_start),
                style.code(),
            );
            position = position
                .saturating_add(inner_start)
                .saturating_add(close)
                .saturating_add(run);
            continue;
        }

        if rest.starts_with("![[") || rest.starts_with("[[") {
            let opener = if rest.starts_with("![[") { 3 } else { 2 };
            if let Some(close) = rest[opener..].find("]]") {
                let inner = &rest[opener..opener + close];
                let display = inner.split_once('|').map_or(inner, |(_, alias)| alias);
                build.push_str(display, source.saturating_add(opener), style.link());
                position = position.saturating_add(opener + close + 2);
                continue;
            }
        }

        if rest.starts_with("![") || rest.starts_with('[') {
            let opener = usize::from(rest.starts_with("![")).saturating_add(1);
            if let Some(close) = rest[opener..].find(']') {
                let text_end = opener + close;
                if rest[text_end + 1..].starts_with('(')
                    && let Some(target_end) = rest[text_end + 2..].find(')')
                {
                    let label = &rest[opener..text_end];
                    let target_start = text_end + 2;
                    let target = &rest[target_start..target_start + target_end];
                    let display = if label.is_empty() { target } else { label };
                    build.push_str(display, source.saturating_add(opener), style.link());
                    position = position.saturating_add(target_start + target_end + 1);
                    continue;
                }
            }
        }

        if rest.starts_with("==")
            && let Some(close) = find_closer(&rest[2..], "==")
            && close > 0
        {
            let mut inner = &rest[2..2 + close];
            let (color, emoji_len) =
                HighlightColor::leading(inner).map_or((None, 0), |(color, len)| (Some(color), len));
            inner = &inner[emoji_len..];
            let inner_start = 2 + emoji_len;
            scan_segment(
                build,
                inner,
                source.saturating_add(inner_start),
                style.highlight(color),
            );
            position = position.saturating_add(2 + close + 2);
            continue;
        }

        if let Some((delimiter, emphasis)) = emphasis_opener(rest)
            && let Some(close) = find_closer(&rest[delimiter.len()..], delimiter)
            && close > 0
        {
            let inner = &rest[delimiter.len()..delimiter.len() + close];
            scan_segment(
                build,
                inner,
                source.saturating_add(delimiter.len()),
                emphasis.apply(style),
            );
            position = position.saturating_add(delimiter.len() + close + delimiter.len());
            continue;
        }

        if rest.starts_with('$')
            && let Some(close) = find_closer(&rest[1..], "$")
            && close > 0
        {
            let inner = &rest[1..=close];
            scan_segment(build, inner, source.saturating_add(1), style.code());
            position = position.saturating_add(close + 2);
            continue;
        }

        if rest.starts_with('<')
            && let Some(close) = rest.find('>')
            && close > 1
        {
            let inner = &rest[1..close];
            if inner.starts_with("http") || inner.starts_with("mailto") || inner.contains('@') {
                build.push_str(inner, source.saturating_add(1), style.link());
                position = position.saturating_add(close + 1);
                continue;
            }
        }

        // A tag at the start of a word, but not an attribute or a URL hash.
        if rest.starts_with('#')
            && !segment[..position]
                .chars()
                .next_back()
                .is_some_and(|previous| {
                    previous.is_alphanumeric() || previous == '/' || previous == '#'
                })
            && let Some(len) = tag_len(rest)
        {
            build.push_str(&rest[..len], source, style.tag());
            position = position.saturating_add(len);
            continue;
        }

        if rest.starts_with('\\')
            && let Some(character) = rest[1..].chars().next()
            && character.is_ascii_punctuation()
        {
            build.push_char(character, source.saturating_add(1), style);
            position = position.saturating_add(1 + character.len_utf8());
            continue;
        }

        let Some(character) = rest.chars().next() else {
            break;
        };
        build.push_char(character, source, style);
        position = position.saturating_add(character.len_utf8());
    }
}

fn comment_len(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("%%")?;
    let close = rest.find("%%")?;
    Some(2 + close + 2)
}

fn code_opener(text: &str) -> Option<(usize, usize)> {
    let run = text
        .chars()
        .take_while(|character| *character == '`')
        .count();
    if run > 0 { Some((run, run)) } else { None }
}

#[derive(Debug, Clone, Copy)]
enum Emphasis {
    Bold,
    Italic,
    Strike,
}

impl Emphasis {
    fn apply(self, style: PreviewStyle) -> PreviewStyle {
        match self {
            Self::Bold => style.bold(),
            Self::Italic => style.italic(),
            Self::Strike => style.strike(),
        }
    }
}

fn emphasis_opener(text: &str) -> Option<(&'static str, Emphasis)> {
    if text.starts_with("**") && !text[2..].starts_with(' ') {
        Some(("**", Emphasis::Bold))
    } else if text.starts_with("__") && !text[2..].starts_with(' ') {
        Some(("__", Emphasis::Bold))
    } else if text.starts_with("~~") && !text[2..].starts_with(' ') {
        Some(("~~", Emphasis::Strike))
    } else if text.starts_with('*')
        && !text.starts_with("**")
        && !text[1..].starts_with(' ')
        && !text[1..].starts_with('\t')
    {
        Some(("*", Emphasis::Italic))
    } else if text.starts_with('_')
        && !text.starts_with("__")
        && !text[1..].starts_with(' ')
        && !text[1..].starts_with('\t')
    {
        Some(("_", Emphasis::Italic))
    } else {
        None
    }
}

fn tag_len(text: &str) -> Option<usize> {
    let mut len: usize = 1;
    let mut has_body = false;
    for character in text[1..].chars() {
        if character.is_alphanumeric() || matches!(character, '_' | '-' | '/' | '\u{2013}') {
            has_body = true;
            len = len.saturating_add(character.len_utf8());
        } else {
            break;
        }
    }
    has_body.then_some(len)
}

/// The byte index of the next unescaped `delimiter` in `text`.
fn find_closer(text: &str, delimiter: &str) -> Option<usize> {
    if delimiter.is_empty() {
        return None;
    }
    let mut from = 0;
    while let Some(offset) = text[from..].find(delimiter) {
        let index = from.saturating_add(offset);
        if !is_escaped(text, index) {
            return Some(index);
        }
        from = index.saturating_add(delimiter.len());
    }
    None
}

fn is_escaped(text: &str, index: usize) -> bool {
    let mut slashes = 0;
    for character in text[..index].chars().rev() {
        if character == '\\' {
            slashes += 1;
        } else {
            break;
        }
    }
    slashes % 2 == 1
}

/// Whether a line's first strong character is right-to-left.
///
/// This is the cheap first-strong rule from `scoria_text::bidi`, enough for
/// choosing the paragraph alignment without a full bidi pass here; gpui's
/// shaper reorders the runs inside the line.
#[must_use]
pub fn is_rtl_line(text: &str) -> bool {
    text.chars()
        .find(|character| character.is_alphabetic())
        .is_some_and(|character| {
            let code = u32::from(character);
            matches!(code, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
        })
}

/// The byte column span of a line's leading indentation.
#[must_use]
pub fn indent_range(line: &str) -> Range<usize> {
    0..line
        .len()
        .saturating_sub(line.trim_start_matches([' ', '\t']).len())
}

/// The visual column of a byte offset inside a line's indentation.
#[must_use]
pub fn indent_columns(line: &str, tab_size: usize) -> usize {
    line[..indent_range(line).end]
        .chars()
        .map(|character| {
            if character == '\t' {
                tab_size.max(1)
            } else {
                1
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(source: &str) -> PreviewLine {
        preview_line(source, PreviewRequest::Live)
    }

    #[test]
    fn active_or_disabled_lines_are_raw() {
        assert_eq!(
            preview_line("# Title", PreviewRequest::LiveActive),
            PreviewLine::identity("# Title")
        );
        assert_eq!(
            preview_line("**bold**", PreviewRequest::Source),
            PreviewLine::identity("**bold**")
        );
    }

    #[test]
    fn heading_markers_are_hidden_and_the_text_styled() {
        let line = display("## A heading ##");
        assert_eq!(line.text, "A heading");
        assert_eq!(line.style_at(0).heading, 2);
        assert_eq!(line.source_index(0), 3);
        assert_eq!(line.display_index(3), 0);
    }

    #[test]
    fn list_bullets_and_tasks_render() {
        let bullet = display("- an item");
        assert_eq!(bullet.text, "\u{2022} an item");
        let task = display("- [x] done");
        assert_eq!(task.text, "\u{2022} \u{2611} done");
        let open = display("- [ ] todo");
        assert_eq!(open.text, "\u{2022} \u{2610} todo");
    }

    #[test]
    fn inline_markers_are_hidden() {
        let bold = display("a **bold** b");
        assert_eq!(bold.text, "a bold b");
        assert!(bold.style_at(2).bold);
        let italic = display("a *slanted* b");
        assert_eq!(italic.text, "a slanted b");
        assert!(italic.style_at(2).italic);
        let strike = display("a ~~gone~~ b");
        assert_eq!(strike.text, "a gone b");
        assert!(strike.style_at(2).strike);
        let code = display("a `let x` b");
        assert_eq!(code.text, "a let x b");
        assert!(code.style_at(2).code);
    }

    #[test]
    fn links_and_wikilinks_show_their_label() {
        let link = display("see [the docs](https://example.com) now");
        assert_eq!(link.text, "see the docs now");
        assert!(link.style_at(4).link);
        let wiki = display("see [[Note|alias]] now");
        assert_eq!(wiki.text, "see alias now");
        let target = display("see [[Note]] now");
        assert_eq!(target.text, "see Note now");
        let image = display("![alt](pic.png)");
        assert_eq!(image.text, "alt");
    }

    #[test]
    fn highlights_and_tags_render() {
        let highlight = display("a ==marked== b");
        assert_eq!(highlight.text, "a marked b");
        assert_eq!(
            highlight.style_at(2).highlight,
            Some(HighlightColor::Yellow)
        );
        let colored = display("a ==\u{1f534}red== b");
        assert_eq!(colored.text, "a red b");
        assert_eq!(colored.style_at(2).highlight, Some(HighlightColor::Red));
        let tag = display("a #project/sub b");
        assert_eq!(tag.text, "a #project/sub b");
        assert!(tag.style_at(2).tag);
    }

    #[test]
    fn comments_are_hidden() {
        assert_eq!(display("a %%secret%% b").text, "a  b");
    }

    #[test]
    fn escaping_keeps_the_character() {
        assert_eq!(display(r"a \*literal\* b").text, "a *literal* b");
    }

    #[test]
    fn unmatched_markers_stay_visible() {
        assert_eq!(display("a ** b").text, "a ** b");
        assert_eq!(display("a ` b").text, "a ` b");
    }

    #[test]
    fn map_round_trips_visible_text() {
        let line = display("**hi**");
        assert_eq!(line.text, "hi");
        assert_eq!(line.source_index(0), 2);
        assert_eq!(line.source_index(2), 6);
        assert_eq!(line.display_index(2), 0);
        assert_eq!(line.display_index(3), 1);
        assert_eq!(line.display_index(4), 2);
        assert_eq!(line.source_index(line.text.len()), 6);
    }

    #[test]
    fn fold_marker_extends_the_line() {
        let mut line = display("# Heading");
        let before = line.source_cols.len();
        line.append_marker(" \u{2026}", PreviewStyle::default().dim());
        assert_eq!(line.text, "Heading \u{2026}");
        assert_eq!(line.source_cols.len(), before.saturating_add(4));
        assert_eq!(line.display_index(9), 7);
    }

    #[test]
    fn rtl_detection_uses_the_first_strong_character() {
        assert!(is_rtl_line("\u{05e9}\u{05dc}\u{05d5}\u{05dd}"));
        assert!(!is_rtl_line("hello"));
        assert!(!is_rtl_line("123 hello"));
    }
}
