//! Live Preview display lines for the editor: the Markdown syntax hidden
//! except on the caret line, and the rendered text the reader sees instead.
//!
//! The editor builds a widget list for every line and then shapes the source
//! in Source mode and the widgets in Live Preview. Painit produces the same
//! result as a display string plus a byte map back to the source. Styling
//! never goes away while editing: only the markers the selection touches come
//! back.
//!
//! What a line means can depend on the lines above it (a fence, the YAML
//! properties), so [`line_contexts`] classifies the whole buffer first and
//! [`preview_line`] renders one line inside its [`LineContext`].
//!
//! The module is pure: it neither shapes nor paints, which keeps the parser
//! testable without a window and lets the text area reuse it for hit testing.

#![allow(
    clippy::indexing_slicing,
    reason = "byte indices come from str::find and char boundaries on the scanned line"
)]

use std::ops::Range;
use std::sync::Arc;

use painit_core::markdown::HighlightColor;
use painit_core::settings::AppConfig;

use crate::editor_lines::{Lines, Splice};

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
    /// The toggles as `.painit/app.json` has them, with the defaults for a
    /// key the file lacks.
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
    /// Inline math rendered over a placeholder, with the TeX source hidden.
    pub math: bool,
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
    /// Source that keeps its monospace face: a fenced block, YAML, or math.
    pub mono: bool,
    /// Prism token name inside a fenced block.
    pub syntax: Option<&'static str>,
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

    fn math(self) -> Self {
        Self { math: true, ..self }
    }

    fn link(self) -> Self {
        Self { link: true, ..self }
    }

    fn tag(self) -> Self {
        Self { tag: true, ..self }
    }

    fn mono(self) -> Self {
        Self { mono: true, ..self }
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

/// One inline formula of a [`PreviewLine`], in display bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewMath {
    /// Display byte where the TeX source starts.
    pub start: usize,
    /// Display byte after the TeX source.
    pub end: usize,
    /// TeX source without its `$` delimiters.
    pub tex: String,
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
    /// Display bytes of the indentation and list or quote marker. Wrapped
    /// rows hang below the text that follows it.
    pub prefix: usize,
    /// Heading level of the whole line, `0` for body text. It does not change
    /// when the caret enters the line, so neither does the line's height.
    pub heading: u8,
    /// How many quote bars stand left of the text.
    pub quote_depth: usize,
    /// Whether the line is drawn as a horizontal rule.
    pub rule: bool,
    /// The checkbox of a task item, when it is drawn as one.
    pub task: Option<TaskMark>,
    /// Links in display order, for following one from the editor.
    pub links: Vec<PreviewLink>,
    /// Inline formulas hidden behind their typeset glyphs.
    pub math: Vec<PreviewMath>,
}

/// The checkbox of a rendered task item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskMark {
    /// Display byte where the box starts.
    pub start: usize,
    /// Display byte after the box.
    pub end: usize,
    /// Source byte of the character between the brackets.
    pub state: usize,
    /// Whether the task is done.
    pub checked: bool,
}

/// One link inside a [`PreviewLine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewLink {
    /// Display byte where the label starts.
    pub start: usize,
    /// Display byte after the label.
    pub end: usize,
    /// Link target as written, without an alias.
    pub target: String,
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
            prefix: 0,
            heading: 0,
            quote_depth: 0,
            rule: false,
            task: None,
            links: Vec::new(),
            math: Vec::new(),
        }
    }

    /// Replaces one display range with `replacement`, keeping the source map,
    /// spans, and links consistent. Inline math uses this to put a measured
    /// placeholder under the typeset formula.
    pub(crate) fn replace_display(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        style: PreviewStyle,
    ) {
        let start = range.start.min(self.text.len());
        let end = range.end.min(self.text.len()).max(start);
        let old_len = end.saturating_sub(start);
        let new_len = replacement.len();
        let delta = isize::try_from(new_len)
            .unwrap_or(isize::MAX)
            .saturating_sub(isize::try_from(old_len).unwrap_or(isize::MAX));
        let source_start = self.source_cols.get(start).copied().unwrap_or(0);
        let source_end = self.source_cols.get(end).copied().unwrap_or(source_start);
        let mut text = String::with_capacity(
            self.text
                .len()
                .saturating_sub(old_len)
                .saturating_add(new_len),
        );
        text.push_str(self.text.get(..start).unwrap_or_default());
        text.push_str(replacement);
        text.push_str(self.text.get(end..).unwrap_or_default());
        self.text = text;
        let mut cols = Vec::with_capacity(self.text.len().saturating_add(1));
        cols.extend_from_slice(self.source_cols.get(..start).unwrap_or_default());
        cols.extend(std::iter::repeat_n(source_start, new_len));
        cols.push(source_end);
        if let Some(rest) = self.source_cols.get(end.saturating_add(1)..) {
            cols.extend_from_slice(rest);
        }
        self.source_cols = cols;
        let mut spans: Vec<PreviewSpan> = Vec::with_capacity(self.spans.len().saturating_add(1));
        let push = |spans: &mut Vec<PreviewSpan>, len: usize, style: PreviewStyle| {
            if len == 0 {
                return;
            }
            if let Some(last) = spans.last_mut()
                && last.style == style
            {
                last.len = last.len.saturating_add(len);
            } else {
                spans.push(PreviewSpan { len, style });
            }
        };
        let mut inserted = new_len == 0;
        let mut cursor: usize = 0;
        for span in &self.spans {
            let span_start = cursor;
            let span_end = cursor.saturating_add(span.len);
            cursor = span_end;
            if span_end <= start {
                push(&mut spans, span.len, span.style);
                continue;
            }
            if span_start >= end {
                if !inserted {
                    push(&mut spans, new_len, style);
                    inserted = true;
                }
                push(&mut spans, span.len, span.style);
                continue;
            }
            if span_start < start {
                push(&mut spans, start.saturating_sub(span_start), span.style);
            }
            if !inserted {
                push(&mut spans, new_len, style);
                inserted = true;
            }
            if span_end > end {
                push(&mut spans, span_end.saturating_sub(end), span.style);
            }
        }
        if !inserted {
            push(&mut spans, new_len, style);
        }
        self.spans = spans;
        for link in &mut self.links {
            if link.end <= start {
                continue;
            }
            if link.start >= end {
                link.start = link.start.saturating_add_signed(delta);
                link.end = link.end.saturating_add_signed(delta);
            } else if link.start < start && link.end > end {
                link.end = start
                    .saturating_add(new_len)
                    .saturating_add(link.end.saturating_sub(end));
            } else if link.start < start {
                link.end = start;
            } else {
                link.start = start.saturating_add(new_len);
                link.end = link.start;
            }
        }
        self.links.retain(|link| link.start < link.end);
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
    /// Source mode: every marker stays visible and nothing is styled.
    Source,
    /// Live Preview: markers are hidden.
    Live,
    /// Live Preview with the selection on this line, in source columns. The
    /// markers it touches stay visible.
    LiveActive {
        /// First selected column.
        start: usize,
        /// Last selected column.
        end: usize,
    },
    /// Live Preview with the caret elsewhere in the same fenced block, whose
    /// fences are therefore visible.
    LiveBlock,
}

/// What a source line is, as decided by the lines around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineKind {
    /// Markdown text.
    #[default]
    Text,
    /// A thematic break.
    Rule,
    /// A `---` around the YAML properties.
    PropertiesFence,
    /// A YAML property line.
    Properties,
    /// The opening line of a fenced block.
    CodeOpen,
    /// A line inside a fenced or `$$` block.
    Code,
    /// The closing line of a fenced block.
    CodeClose,
    /// The `===` or `---` underline of a setext heading.
    SetextUnderline,
}

impl LineKind {
    /// Whether the line belongs to a fenced block, fences included.
    #[must_use]
    pub const fn is_code(self) -> bool {
        matches!(self, Self::CodeOpen | Self::Code | Self::CodeClose)
    }
}

/// One highlighted token of a code line, in source columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxSpan {
    /// Byte columns the token covers.
    pub range: Range<usize>,
    /// Prism token name.
    pub kind: &'static str,
}

/// The meaning of one source line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineContext {
    /// What the line is.
    pub kind: LineKind,
    /// First and last line of the block the line belongs to.
    pub block: Option<(usize, usize)>,
    /// Highlighted tokens, for a code line.
    pub syntax: Arc<[SyntaxSpan]>,
    /// Setext heading level (`1` for `===`, `2` for `---`), `0` otherwise.
    pub setext: u8,
}

/// Classifies every line of `content`.
#[must_use]
pub fn line_contexts(content: &str) -> Vec<LineContext> {
    let lines = Lines::new(content);
    let mut contexts = Contexts::default();
    contexts.update(
        &lines,
        Splice {
            first: 0,
            old_end: 0,
            new_end: lines.len(),
        },
    );
    contexts.lines
}

/// The contexts of a text's lines, redone where an edit can change them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Contexts {
    pub lines: Vec<LineContext>,
    /// The `$$` line that waits for a closing one. There is at most one.
    open_math: Option<usize>,
    /// Some code block is still being highlighted in the background.
    guessed_syntax: bool,
}

impl Contexts {
    /// Takes over code highlighting that has finished in the background.
    pub(crate) fn refresh_syntax(&mut self, lines: &Lines) {
        if !std::mem::take(&mut self.guessed_syntax) {
            return;
        }
        let mut index = 0;
        while let Some(context) = self.lines.get(index) {
            let block = context.block.filter(|_| context.kind == LineKind::CodeOpen);
            if let Some((start, end)) = block
                && let Some((_, _, info)) = fence_open(lines.get(start).trim())
            {
                self.guessed_syntax |= !mark_code_block(lines, &mut self.lines, (start, end), info);
            }
            index = block.map_or(index, |(_, end)| end) + 1;
        }
    }

    /// Takes over `change` to `lines` and returns the lines classified again.
    pub(crate) fn update(&mut self, lines: &Lines, change: Splice) -> Splice {
        let count = lines.len();
        let changed = change.first..change.new_end;
        // A line decides what the one above it is.
        let mut from = change.first.saturating_sub(1);
        if let Some((start, _)) = self.lines.get(from).and_then(|context| context.block) {
            from = start;
        }
        // Openers above that wait for a closing line.
        if let Some(open) = self.open_math
            && open < from
            && changed.clone().any(|line| lines.get(line).contains("$$"))
        {
            from = open;
        }
        if from > 0
            && lines.get(0).trim_end() == "---"
            && self.lines.first().map(|context| context.kind) != Some(LineKind::PropertiesFence)
            && changed
                .clone()
                .any(|line| lines.get(line).trim_end() == "---")
        {
            from = 0;
        }
        let end = change.old_end.min(self.lines.len());
        self.lines.splice(
            change.first.min(end)..end,
            std::iter::repeat_with(LineContext::default).take(changed.len()),
        );
        let old_open = self.open_math.filter(|open| *open >= from);
        let mut open = self.open_math.filter(|open| *open < from);
        if let Some(context) = from
            .checked_sub(1)
            .and_then(|above| self.lines.get_mut(above))
        {
            context.setext = 0;
        }

        let mut after_paragraph = from.checked_sub(1).is_some_and(|above| {
            self.lines[above].kind == LineKind::Text && is_paragraph(lines.get(above).trim())
        });
        // What the line above `index` was before this update.
        let mut was: Option<(LineKind, u8)> = None;
        let mut index = from;
        let mut done = count;
        while index < count {
            if index > change.new_end
                && let Some((kind, setext)) = was
            {
                // The same line in the old text.
                let old = index + change.old_end - change.new_end;
                let starts_here = self.lines[index]
                    .block
                    .is_none_or(|(start, _)| start == old);
                let paragraph = kind == LineKind::Text && is_paragraph(lines.get(index - 1).trim());
                if starts_here && paragraph == after_paragraph {
                    self.lines[index - 1].setext = setext;
                    done = index;
                    break;
                }
            }
            let trimmed = lines.get(index).trim();
            if index == 0
                && let Some(end) = properties_end(lines)
            {
                was = self.replace(0..end + 1);
                mark_properties(&mut self.lines[..=end]);
                index = end + 1;
                continue;
            }
            if let Some((marker, run, info)) = fence_open(trimmed) {
                let end = fence_end(lines, index, marker, run);
                was = self.replace(index..end + 1);
                self.guessed_syntax |= !mark_code_block(lines, &mut self.lines, (index, end), info);
                after_paragraph = false;
                index = end + 1;
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("$$")
                && !rest.contains("$$")
            {
                if let Some(end) = (index + 1..count).find(|line| lines.get(*line).contains("$$")) {
                    was = self.replace(index..end + 1);
                    for context in &mut self.lines[index..=end] {
                        context.kind = LineKind::Code;
                        context.block = Some((index, end));
                    }
                    after_paragraph = false;
                    index = end + 1;
                    continue;
                }
                open = Some(index);
            }
            was = self.replace(index..index + 1);
            if after_paragraph
                && index > 0
                && self.lines[index - 1].kind == LineKind::Text
                && let Some(level) = setext_underline(trimmed)
            {
                self.lines[index].kind = LineKind::SetextUnderline;
                self.lines[index - 1].setext = level;
                after_paragraph = false;
            } else if is_rule(trimmed) && !(after_paragraph && trimmed.starts_with('-')) {
                // `---` right below a paragraph underlines a heading instead.
                self.lines[index].kind = LineKind::Rule;
                after_paragraph = false;
            } else {
                after_paragraph = is_paragraph(trimmed);
            }
            index += 1;
        }

        let old_done = done + change.old_end - change.new_end;
        if done < count {
            if change.old_end != change.new_end {
                for context in &mut self.lines[done..] {
                    if let Some((start, end)) = context.block {
                        context.block = Some((change.moved(start), change.moved(end)));
                    }
                }
            }
            if let Some(line) = old_open.filter(|line| *line >= old_done) {
                open = Some(change.moved(line));
            }
        }
        self.open_math = open;
        // The line above may have gained or lost its setext level.
        let first = from.saturating_sub(1);
        Splice {
            first,
            old_end: old_done,
            new_end: done,
        }
    }

    /// Clears the contexts of `range` and returns what its last line was.
    fn replace(&mut self, range: Range<usize>) -> Option<(LineKind, u8)> {
        let was = self
            .lines
            .get(range.end.saturating_sub(1))
            .map(|context| (context.kind, context.setext));
        for context in self.lines.get_mut(range).into_iter().flatten() {
            *context = LineContext::default();
        }
        was
    }
}

/// Whether a line of text can be underlined into a setext heading.
fn is_paragraph(trimmed: &str) -> bool {
    !trimmed.is_empty()
        && heading_prefix(trimmed).is_none()
        && list_marker(trimmed).is_none()
        && !trimmed.starts_with('>')
}

/// The closing line of leading YAML properties.
fn properties_end(lines: &Lines) -> Option<usize> {
    if lines.get(0).trim_end() != "---" {
        return None;
    }
    (1..lines.len()).find(|line| lines.get(*line).trim_end() == "---")
}

fn mark_properties(contexts: &mut [LineContext]) {
    let end = contexts.len().saturating_sub(1);
    for (index, context) in contexts.iter_mut().enumerate() {
        context.kind = if index == 0 || index == end {
            LineKind::PropertiesFence
        } else {
            LineKind::Properties
        };
        context.block = Some((0, end));
    }
}

/// Returns whether the highlighting is final.
fn mark_code_block(
    lines: &Lines,
    contexts: &mut [LineContext],
    (start, end): (usize, usize),
    info: &str,
) -> bool {
    let closed =
        end > start && fence_open(lines.get(end).trim()).is_some_and(|fence| fence.2.is_empty());
    let body_end = if closed { end } else { end.saturating_add(1) };
    let body = start.saturating_add(1).min(body_end)..body_end;
    let code = lines.join(body.clone());
    let (syntax, exact) = crate::code_highlight::lines(&code, Some(info));
    for (context, syntax) in contexts[body].iter_mut().zip(syntax.iter()) {
        context.syntax = Arc::clone(syntax);
    }
    for (index, context) in contexts.iter_mut().enumerate().take(end + 1).skip(start) {
        context.kind = if index == start {
            LineKind::CodeOpen
        } else if index == end && closed {
            LineKind::CodeClose
        } else {
            LineKind::Code
        };
        context.block = Some((start, end));
    }
    exact
}

/// The marker, run length, and info string of a code fence.
pub(crate) fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    let marker = line
        .chars()
        .next()
        .filter(|marker| matches!(marker, '`' | '~'))?;
    let run = line
        .chars()
        .take_while(|character| *character == marker)
        .count();
    let info = line[run..].trim();
    (run >= 3 && !(marker == '`' && info.contains('`'))).then_some((marker, run, info))
}

/// The closing line of the fence opened at `start`, or the last line.
pub(crate) fn fence_end(lines: &Lines, start: usize, marker: char, run: usize) -> usize {
    (start + 1..lines.len())
        .find(|line| {
            fence_open(lines.get(*line).trim())
                .is_some_and(|(other, len, info)| other == marker && len >= run && info.is_empty())
        })
        .unwrap_or_else(|| lines.len() - 1)
}

fn setext_underline(line: &str) -> Option<u8> {
    let first = line.chars().next()?;
    let level = match first {
        '=' => 1,
        '-' => 2,
        _ => return None,
    };
    (!line.is_empty() && line.chars().all(|ch| ch == first)).then_some(level)
}

fn is_rule(line: &str) -> bool {
    let Some(marker) = line
        .chars()
        .next()
        .filter(|marker| matches!(marker, '-' | '*' | '_'))
    else {
        return false;
    };
    line.chars()
        .all(|character| character == marker || character == ' ')
        && line
            .chars()
            .filter(|character| *character == marker)
            .count()
            >= 3
}

/// Renders one source line for the editor.
#[must_use]
pub fn preview_line(source: &str, context: &LineContext, request: PreviewRequest) -> PreviewLine {
    if request == PreviewRequest::Source {
        if !source.contains('\t') {
            return PreviewLine::identity(source);
        }
        let mut build = Build::default();
        build.push_source(source, 0, PreviewStyle::default());
        return build.finish(source.len());
    }
    if source.is_empty() {
        return PreviewLine::identity(source);
    }
    let mut build = Build {
        reveal: match request {
            PreviewRequest::LiveActive { start, end } => Some((start, end)),
            _ => None,
        },
        ..Build::default()
    };
    match context.kind {
        LineKind::Text => {
            if context.setext > 0 {
                render_heading(&mut build, source, context.setext, 0);
            } else {
                render_line(&mut build, source);
            }
        }
        LineKind::SetextUnderline => {
            if build.reveal.is_some() {
                build.push_source(source, 0, PreviewStyle::default().dim());
            }
        }
        LineKind::Rule => {
            if build.reveal.is_some() {
                build.push_source(source, 0, PreviewStyle::default().dim());
            } else {
                build.rule = true;
            }
        }
        LineKind::PropertiesFence => build.push_source(source, 0, PreviewStyle::default().dim()),
        LineKind::Properties => render_property(&mut build, source),
        LineKind::Code => render_code(&mut build, source, &context.syntax),
        LineKind::CodeOpen | LineKind::CodeClose => {
            let dim = PreviewStyle::default().mono().dim();
            if request != PreviewRequest::Live {
                build.push_source(source, 0, dim);
            } else if context.kind == LineKind::CodeOpen {
                let info = source.trim_start_matches(['`', '~', ' ', '\t']);
                let language = info.split_whitespace().next().unwrap_or_default();
                build.push_source(language, source.len() - info.len(), dim);
            }
        }
    }
    build.finish(source.len())
}

#[derive(Default)]
struct Build {
    text: String,
    source_cols: Vec<usize>,
    styles: Vec<PreviewStyle>,
    reveal: Option<(usize, usize)>,
    prefix: usize,
    heading: u8,
    quote_depth: usize,
    rule: bool,
    task: Option<TaskMark>,
    links: Vec<PreviewLink>,
    math: Vec<PreviewMath>,
}

impl Build {
    /// Whether the selection touches the source range, so its markers show.
    fn touches(&self, start: usize, end: usize) -> bool {
        self.reveal
            .is_some_and(|(from, to)| from <= end && to >= start)
    }

    fn push_char(&mut self, character: char, source_start: usize, style: PreviewStyle) {
        for offset in 0..character.len_utf8() {
            self.source_cols.push(source_start.saturating_add(offset));
            self.styles.push(style);
        }
        self.text.push(character);
    }

    /// Pushes a glyph that stands for source it does not spell out.
    fn push_glyph(&mut self, character: char, source_start: usize, style: PreviewStyle) {
        for _ in 0..character.len_utf8() {
            self.source_cols.push(source_start);
            self.styles.push(style);
        }
        self.text.push(character);
    }

    fn push_str(&mut self, text: &str, source_start: usize, style: PreviewStyle) {
        for (offset, character) in text.char_indices() {
            self.push_char(character, source_start.saturating_add(offset), style);
        }
    }

    /// Pushes source verbatim, with tabs widened to four columns.
    fn push_source(&mut self, text: &str, source_start: usize, style: PreviewStyle) {
        for (offset, character) in text.char_indices() {
            let source = source_start.saturating_add(offset);
            if character == '\t' {
                for _ in 0..4 {
                    self.push_glyph(' ', source, style);
                }
            } else {
                self.push_char(character, source, style);
            }
        }
    }

    /// Pushes leading whitespace wide enough to read as nesting.
    fn push_indent(&mut self, text: &str, source_start: usize) {
        for (offset, character) in text.char_indices() {
            let source = source_start.saturating_add(offset);
            let repeat = if character == '\t' { 4 } else { 1 };
            for _ in 0..repeat {
                self.push_glyph(EN_SPACE, source, PreviewStyle::default());
            }
        }
    }

    fn push_link(&mut self, label: &str, source_start: usize, target: &str, style: PreviewStyle) {
        let start = self.text.len();
        self.push_str(label, source_start, style.link());
        self.links.push(PreviewLink {
            start,
            end: self.text.len(),
            target: target.to_owned(),
        });
    }

    fn push_math(&mut self, tex: &str, source_start: usize, style: PreviewStyle) {
        let start = self.text.len();
        self.push_str(tex, source_start, style);
        self.math.push(PreviewMath {
            start,
            end: self.text.len(),
            tex: tex.to_owned(),
        });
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
            prefix: self.prefix,
            heading: self.heading,
            quote_depth: self.quote_depth,
            rule: self.rule,
            task: self.task,
            links: self.links,
            math: self.math,
        }
    }
}

/// Half an em: the width one column of list indentation takes.
const EN_SPACE: char = '\u{2002}';
/// One em: the room a quote bar takes.
const EM_SPACE: char = '\u{2003}';

fn render_property(build: &mut Build, source: &str) {
    let key = PreviewStyle::default().dim();
    let split = source
        .find(':')
        .filter(|_| !source.starts_with([' ', '-', '#']))
        .map_or(0, |colon| colon + 1);
    build.push_source(&source[..split], 0, key);
    build.push_source(&source[split..], split, PreviewStyle::default());
}

fn render_code(build: &mut Build, source: &str, syntax: &[SyntaxSpan]) {
    let mut styles = vec![PreviewStyle::default().mono(); source.len()];
    // A nested token follows the one that holds it, so the innermost wins.
    for span in syntax {
        if let Some(styles) = styles.get_mut(span.range.clone()) {
            for style in styles {
                style.syntax = Some(span.kind);
            }
        }
    }
    for (offset, character) in source.char_indices() {
        let mut buffer = [0_u8; 4];
        build.push_source(character.encode_utf8(&mut buffer), offset, styles[offset]);
    }
}

fn render_line(build: &mut Build, source: &str) {
    let indent = source.len() - source.trim_start_matches([' ', '\t']).len();
    let after_indent = &source[indent..];
    if indent <= 3
        && let Some((level, marker_len)) = heading_prefix(after_indent)
    {
        render_heading(build, source, level, indent.saturating_add(marker_len));
        return;
    }

    let mut position = 0;
    while source[position..].starts_with('>') {
        let marker_len = 1 + usize::from(source[position + 1..].starts_with(' '));
        let marker = &source[position..position + marker_len];
        // The bar replaces the marker until the caret steps onto it.
        if build
            .reveal
            .is_some_and(|(start, _)| start < position + marker_len)
            && build.touches(position, position + marker_len)
        {
            build.push_str(marker, position, PreviewStyle::default().dim());
        } else {
            build.push_glyph(EM_SPACE, position, PreviewStyle::default());
        }
        build.quote_depth += 1;
        position += marker_len;
    }
    let rest = &source[position..];
    let whitespace = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    build.push_indent(&rest[..whitespace], position);
    position = position.saturating_add(whitespace);

    let mut style = PreviewStyle::default();
    if let Some((marker_len, bullet)) = list_marker(&source[position..]) {
        let after_marker = position + marker_len;
        let task = task_marker(&source[after_marker..]);
        let revealed = build.reveal.is_some_and(|(start, _)| start < after_marker)
            && build.touches(position, after_marker);
        if revealed || bullet.is_none() {
            let marker = &source[position..after_marker];
            build.push_str(marker, position, PreviewStyle::default().dim());
        } else if let Some(bullet) = bullet
            && task.is_none()
        {
            build.push_glyph(bullet, position, PreviewStyle::default().dim());
            build.push_glyph(EN_SPACE, position + 1, PreviewStyle::default());
        }
        position = after_marker;

        if let Some((checked, marker_len)) = task {
            let after_task = position + marker_len;
            if build.touches(position, after_task) {
                let marker = &source[position..after_task];
                build.push_str(marker, position, PreviewStyle::default().dim());
            } else {
                let mark = if checked { '\u{2611}' } else { '\u{2610}' };
                let start = build.text.len();
                build.push_glyph(mark, position, PreviewStyle::default().mono());
                build.task = Some(TaskMark {
                    start,
                    end: build.text.len(),
                    state: position + 1,
                    checked,
                });
            }
            position = after_task;
            if source[position..].starts_with(' ') {
                build.push_glyph(EN_SPACE, position, PreviewStyle::default());
                position += 1;
            }
            if checked {
                style = style.strike();
            }
        }
    }
    build.prefix = build.text.len();

    scan_segment(build, &source[position..], position, style);
}

fn render_heading(build: &mut Build, source: &str, level: u8, content_start: usize) {
    let style = PreviewStyle::default().heading(level);
    build.heading = level;
    let content = &source[content_start..];
    let visible = heading_text_len(content);
    let revealed = build.reveal.is_some();
    if revealed {
        build.push_str(&source[..content_start], 0, style.dim());
    }
    scan_segment(build, &content[..visible], content_start, style);
    if revealed {
        build.push_str(&content[visible..], content_start + visible, style.dim());
    }
}

/// The length of a heading's text without its optional closing `#`s.
fn heading_text_len(content: &str) -> usize {
    let trimmed = content.trim_end();
    let without_closing = trimmed.trim_end_matches('#');
    if without_closing.is_empty() || without_closing.ends_with(' ') {
        without_closing.trim_end().len()
    } else {
        trimmed.len()
    }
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

/// The heading level a line of Markdown text has, `0` for body text.
#[must_use]
pub fn heading_level(source: &str) -> u8 {
    let trimmed = source.trim_start_matches([' ', '\t']);
    if source.len() - trimmed.len() > 3 {
        return 0;
    }
    heading_prefix(trimmed).map_or(0, |(level, _)| level)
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

/// Task checkbox and the byte length of `[ ]`, `[x]`, or a custom box.
fn task_marker(text: &str) -> Option<(bool, usize)> {
    let mut chars = text.chars();
    if chars.next()? != '[' {
        return None;
    }
    let mark = chars.next()?;
    if chars.next()? != ']' {
        return None;
    }
    Some((matches!(mark, 'x' | 'X'), mark.len_utf8() + 2))
}

fn scan_segment(build: &mut Build, segment: &str, base: usize, style: PreviewStyle) {
    let mut position = 0;
    while position < segment.len() {
        let rest = &segment[position..];
        let source = base.saturating_add(position);
        let consumed = scan_verbatim(build, rest, source, style)
            .or_else(|| scan_link(build, rest, source, style))
            .or_else(|| scan_highlight(build, rest, source, style))
            .or_else(|| scan_emphasis(build, segment, position, base, style))
            .or_else(|| scan_word(build, segment, position, base, style));
        if let Some(consumed) = consumed {
            position = position.saturating_add(consumed);
            continue;
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        if character == '\t' {
            build.push_source("\t", source, style);
        } else {
            build.push_char(character, source, style);
        }
        position = position.saturating_add(character.len_utf8());
    }
}

/// Comments, code spans, inline math, and escapes: nothing inside is parsed.
fn scan_verbatim(
    build: &mut Build,
    rest: &str,
    source: usize,
    style: PreviewStyle,
) -> Option<usize> {
    if let Some(len) = comment_len(rest) {
        if build.touches(source, source + len) {
            build.push_str(&rest[..len], source, style.dim());
        }
        return Some(len);
    }
    if let Some(run) = code_opener(rest)
        && let Some(close) = find_closer(&rest[run..], &"`".repeat(run))
    {
        wrap_verbatim(build, rest, source, (run, run + close), style.code());
        return Some(run + close + run);
    }
    if rest.starts_with('$')
        && rest[1..].starts_with(|next: char| !next.is_whitespace() && next != '$')
        && let Some(close) = find_closer(&rest[1..], "$")
        && !rest[..=close].ends_with(char::is_whitespace)
        && !rest[close + 2..].starts_with(|next: char| next.is_ascii_digit())
    {
        if build.touches(source, source + close + 2) {
            wrap_verbatim(build, rest, source, (1, 1 + close), style.code());
        } else {
            build.push_math(&rest[1..=close], source + 1, style.math());
        }
        return Some(close + 2);
    }
    if rest.starts_with('\\')
        && let Some(character) = rest[1..].chars().next()
        && character.is_ascii_punctuation()
    {
        let len = 1 + character.len_utf8();
        if build.touches(source, source + len) {
            build.push_char('\\', source, style.dim());
        }
        build.push_char(character, source.saturating_add(1), style);
        return Some(len);
    }
    None
}

/// Pushes `rest[inner]` verbatim, with its equally long delimiters around it
/// while the selection touches them.
fn wrap_verbatim(
    build: &mut Build,
    rest: &str,
    source: usize,
    (start, end): (usize, usize),
    style: PreviewStyle,
) {
    let total = end + start;
    let revealed = build.touches(source, source + total);
    if revealed {
        build.push_str(&rest[..start], source, style.dim());
    }
    build.push_source(&rest[start..end], source + start, style);
    if revealed {
        build.push_str(&rest[end..total], source + end, style.dim());
    }
}

fn scan_link(build: &mut Build, rest: &str, source: usize, style: PreviewStyle) -> Option<usize> {
    let dim = style.dim();
    if rest.starts_with("![[") || rest.starts_with("[[") {
        let opener = if rest.starts_with("![[") { 3 } else { 2 };
        let close = rest[opener..].find("]]")? + opener;
        let inner = &rest[opener..close];
        let target = inner.split('|').next().unwrap_or(inner);
        if build.touches(source, source + close + 2) {
            build.push_str(&rest[..opener], source, dim);
            build.push_link(inner, source + opener, target, style);
            build.push_str("]]", source + close, dim);
        } else {
            let label = inner.split_once('|').map_or(inner, |(_, alias)| alias);
            let start = source + close - label.len();
            build.push_link(label, start, target, style);
        }
        return Some(close + 2);
    }
    if rest.starts_with("![") || rest.starts_with('[') {
        let opener = usize::from(rest.starts_with('!')) + 1;
        let label_end = rest[opener..].find(']')? + opener;
        if !rest[label_end + 1..].starts_with('(') {
            return None;
        }
        let target_start = label_end + 2;
        let target_end = rest[target_start..].find(')')? + target_start;
        let label = &rest[opener..label_end];
        let target = &rest[target_start..target_end];
        if build.touches(source, source + target_end + 1) {
            build.push_str(&rest[..opener], source, dim);
            build.push_link(label, source + opener, target, style);
            build.push_str(&rest[label_end..=target_end], source + label_end, dim);
        } else if label.is_empty() {
            build.push_link(target, source + target_start, target, style);
        } else {
            build.push_link(label, source + opener, target, style);
        }
        return Some(target_end + 1);
    }
    if rest.starts_with('<')
        && let Some(close) = rest.find('>')
        && close > 1
    {
        let inner = &rest[1..close];
        if inner.starts_with("http") || inner.starts_with("mailto") || inner.contains('@') {
            let revealed = build.touches(source, source + close + 1);
            if revealed {
                build.push_str("<", source, dim);
            }
            let mailto = (!inner.starts_with("mailto:") && inner.contains('@'))
                .then(|| format!("mailto:{inner}"));
            build.push_link(inner, source + 1, mailto.as_deref().unwrap_or(inner), style);
            if revealed {
                build.push_str(">", source + close, dim);
            }
            return Some(close + 1);
        }
    }
    None
}

fn scan_highlight(
    build: &mut Build,
    rest: &str,
    source: usize,
    style: PreviewStyle,
) -> Option<usize> {
    let body = rest.strip_prefix("==")?;
    let close = find_closer(body, "==").filter(|close| *close > 0)?;
    let inner = &body[..close];
    let (color, emoji_len) =
        HighlightColor::leading(inner).map_or((None, 0), |(color, len)| (Some(color), len));
    let revealed = build.touches(source, source + close + 4);
    let marked = style.highlight(color);
    if revealed {
        build.push_str(&rest[..2 + emoji_len], source, marked.dim());
    }
    scan_segment(build, &inner[emoji_len..], source + 2 + emoji_len, marked);
    if revealed {
        build.push_str("==", source + 2 + close, marked.dim());
    }
    Some(close + 4)
}

fn scan_emphasis(
    build: &mut Build,
    segment: &str,
    position: usize,
    base: usize,
    style: PreviewStyle,
) -> Option<usize> {
    let rest = &segment[position..];
    let source = base + position;
    let marker = rest
        .chars()
        .next()
        .filter(|marker| matches!(marker, '*' | '_' | '~'))?;
    let run = marker_run(rest, marker);
    let previous = segment[..position].chars().next_back();
    let opens = !rest[run..].starts_with(char::is_whitespace)
        && (marker != '_' || !previous.is_some_and(char::is_alphanumeric));
    let lengths: &[usize] = match (marker, run) {
        ('*' | '_', 3) => &[3, 2, 1],
        (_, 2) => &[2],
        ('*' | '_', 1) => &[1],
        _ => &[],
    };
    let found = lengths
        .iter()
        .filter(|_| opens)
        .find_map(|len| Some((*len, emphasis_closer(&rest[*len..], marker, *len)?)));
    let Some((len, close)) = found else {
        // The whole run is literal: its tail must not open a shorter one.
        build.push_str(&rest[..run], source, style);
        return Some(run);
    };
    let total = len + close + len;
    let revealed = build.touches(source, source + total);
    let inner_style = match (marker, len) {
        ('~', _) => style.strike(),
        (_, 1) => style.italic(),
        (_, 2) => style.bold(),
        _ => style.bold().italic(),
    };
    if revealed {
        build.push_str(&rest[..len], source, inner_style.dim());
    }
    scan_segment(build, &rest[len..len + close], source + len, inner_style);
    if revealed {
        build.push_str(
            &rest[len + close..total],
            source + len + close,
            inner_style.dim(),
        );
    }
    Some(total)
}

fn marker_run(text: &str, marker: char) -> usize {
    text.chars()
        .take_while(|character| *character == marker)
        .count()
}

/// Where the closing delimiter of `len` markers starts in `text`.
fn emphasis_closer(text: &str, marker: char, len: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(marker) {
        let start = from + offset;
        let run = marker_run(&text[start..], marker);
        let after = &text[start + run..];
        let closes = start > 0
            && !is_escaped(text, start)
            && !text[..start].ends_with(char::is_whitespace)
            && (marker != '_' || !after.starts_with(char::is_alphanumeric));
        // A run of three closes an inner and an outer delimiter at once.
        if closes && (run == len || (run == 3 && len < 3)) {
            return Some(start + run - len);
        }
        from = start + run;
    }
    None
}

/// Bare URLs and tags, which only start at a word boundary.
fn scan_word(
    build: &mut Build,
    segment: &str,
    position: usize,
    base: usize,
    style: PreviewStyle,
) -> Option<usize> {
    let rest = &segment[position..];
    let previous = segment[..position].chars().next_back();
    if previous.is_some_and(|previous| previous.is_alphanumeric() || matches!(previous, '/' | '#'))
    {
        return None;
    }
    if rest.starts_with("https://") || rest.starts_with("http://") {
        let end = rest
            .find(|character: char| character.is_whitespace() || matches!(character, '<' | '>'))
            .unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'']);
        build.push_link(url, base + position, url, style);
        return Some(url.len());
    }
    if let Some(len) = bare_email_len(rest) {
        let email = &rest[..len];
        let target = format!("mailto:{email}");
        build.push_link(email, base + position, &target, style);
        return Some(len);
    }
    if rest.starts_with('#') {
        let len = tag_len(rest)?;
        build.push_str(&rest[..len], base + position, style.tag());
        return Some(len);
    }
    None
}

fn bare_email_len(text: &str) -> Option<usize> {
    let mut len: usize = 0;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '%' | '+' | '-') {
            len = len.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    if len == 0 || !text.get(len..).is_some_and(|rest| rest.starts_with('@')) {
        return None;
    }
    let domain_start = len + 1;
    let mut end = domain_start;
    for ch in text.get(domain_start..).unwrap_or_default().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-') {
            end = end.saturating_add(ch.len_utf8());
        } else {
            break;
        }
    }
    let domain = text.get(domain_start..end)?;
    if domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.ends_with('-')
    {
        Some(end)
    } else {
        None
    }
}

fn comment_len(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("%%")?;
    let close = rest.find("%%")?;
    Some(2 + close + 2)
}

/// The length of the backtick run that opens a code span.
fn code_opener(text: &str) -> Option<usize> {
    let run = marker_run(text, '`');
    (run > 0).then_some(run)
}

fn tag_len(text: &str) -> Option<usize> {
    let mut len: usize = 1;
    let mut has_body = false;
    for character in text[1..].chars() {
        if character.is_alphanumeric() || matches!(character, '_' | '-' | '/' | '\u{2013}') {
            // `#1` is a number; a tag needs at least one other character.
            has_body |= !character.is_ascii_digit();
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
/// This is the cheap first-strong rule for bidi text, enough for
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
        preview_line(source, &LineContext::default(), PreviewRequest::Live)
    }

    fn at(source: &str, caret: usize) -> PreviewLine {
        let request = PreviewRequest::LiveActive {
            start: caret,
            end: caret,
        };
        preview_line(source, &LineContext::default(), request)
    }

    fn kinds(source: &str) -> Vec<LineKind> {
        line_contexts(source)
            .into_iter()
            .map(|context| context.kind)
            .collect()
    }

    #[test]
    fn source_mode_is_raw() {
        let context = LineContext::default();
        assert_eq!(
            preview_line("**bold**", &context, PreviewRequest::Source),
            PreviewLine::identity("**bold**")
        );
    }

    #[test]
    fn the_caret_reveals_only_the_markers_it_touches() {
        let source = "a **bold** and *slanted*";
        assert_eq!(at(source, 0).text, "a bold and slanted");
        let inside = at(source, 5);
        assert_eq!(inside.text, "a **bold** and slanted");
        assert!(inside.style_at(4).bold && !inside.style_at(4).dim);
        assert!(inside.style_at(2).bold && inside.style_at(2).dim);
        assert_eq!(at(source, 10).text, "a **bold** and slanted");
        assert_eq!(at(source, 12).text, "a bold and slanted");
        assert_eq!(
            at("see [[Note|alias]] now", 8).text,
            "see [[Note|alias]] now"
        );
        assert_eq!(at("[a](b)", 1).text, "[a](b)");
    }

    #[test]
    fn a_heading_keeps_its_style_while_it_is_edited() {
        let line = at("## A *b* heading", 16);
        assert_eq!(line.text, "## A b heading");
        assert_eq!(line.heading, 2);
        assert_eq!(line.style_at(0).heading, 2);
        assert!(line.style_at(0).dim && !line.style_at(3).dim);
        assert_eq!(at("# Title  ", 9).text, "# Title  ");
        assert_eq!(display("# Learn C#").text, "Learn C#");
    }

    #[test]
    fn list_markers_come_back_only_under_the_caret() {
        assert_eq!(at("- item", 2).text, "\u{2022}\u{2002}item");
        assert_eq!(at("- item", 1).text, "- item");
        assert_eq!(at("- [ ] todo", 6).text, "\u{2610}\u{2002}todo");
        assert_eq!(at("- [ ] todo", 3).text, "[ ]\u{2002}todo");
    }

    #[test]
    fn contexts_classify_properties_fences_and_rules() {
        use LineKind::{
            Code, CodeClose, CodeOpen, Properties, PropertiesFence, Rule, SetextUnderline, Text,
        };
        assert_eq!(
            kinds("---\ntags: [a]\n---\n\n---\ntext\n---"),
            vec![
                PropertiesFence,
                Properties,
                PropertiesFence,
                Text,
                Rule,
                Text,
                SetextUnderline
            ]
        );
        assert_eq!(
            kinds("```sh\n# no heading\n---\n```\n***"),
            vec![CodeOpen, Code, Code, CodeClose, Rule]
        );
        assert_eq!(kinds("~~~\nopen"), vec![CodeOpen, Code]);
        assert_eq!(kinds("$$\na_b\n$$"), vec![Code, Code, Code]);
        assert_eq!(kinds(""), vec![Text]);
        assert_eq!(kinds("---"), vec![Rule]);
        assert_eq!(kinds("```"), vec![CodeOpen]);
    }

    #[test]
    fn code_lines_are_verbatim_and_highlighted() {
        let contexts = line_contexts("```js\nlet a = **b**;\n```");
        let code = preview_line("let a = **b**;", &contexts[1], PreviewRequest::Live);
        assert_eq!(code.text, "let a = **b**;");
        assert_eq!(code.style_at(0).syntax, Some("keyword"));
        assert!(code.style_at(0).mono);
        let open = preview_line("```js", &contexts[0], PreviewRequest::Live);
        assert_eq!(open.text, "js");
        let open = preview_line("```js", &contexts[0], PreviewRequest::LiveBlock);
        assert_eq!(open.text, "```js");
        let close = preview_line("```", &contexts[2], PreviewRequest::Live);
        assert_eq!(close.text, "");
    }

    #[test]
    fn a_rule_is_drawn_until_it_is_edited() {
        let contexts = line_contexts("\n---");
        let rule = preview_line("---", &contexts[1], PreviewRequest::Live);
        assert!(rule.rule && rule.text.is_empty());
        let request = PreviewRequest::LiveActive { start: 0, end: 0 };
        assert_eq!(preview_line("---", &contexts[1], request).text, "---");
    }

    #[test]
    fn emphasis_nests_and_respects_words() {
        let both = display("a ***x*** b");
        assert_eq!(both.text, "a x b");
        assert!(both.style_at(2).bold && both.style_at(2).italic);
        assert_eq!(display("**a *b***").text, "a b");
        assert_eq!(display("*a **b***").text, "a b");
        assert_eq!(display("snake_case_name").text, "snake_case_name");
        assert_eq!(display("`**raw**`").text, "**raw**");
        assert_eq!(display("**** x").text, "**** x");
    }

    #[test]
    fn bare_urls_prices_and_numbers() {
        let url = display("go https://example.com/a_b_c.");
        assert_eq!(url.text, "go https://example.com/a_b_c.");
        assert_eq!(url.links[0].target, "https://example.com/a_b_c");
        assert!(!display("$5 and $10").style_at(0).code);
        assert!(display("$x$").style_at(0).math);
        assert_eq!(display("$x$").math.len(), 1);
        assert!(!display("issue #12").style_at(6).tag);
    }

    #[test]
    fn quotes_become_bars() {
        let quote = display("> > deep");
        assert_eq!(quote.quote_depth, 2);
        assert_eq!(quote.text, "\u{2003}\u{2003}deep");
        assert_eq!(quote.prefix, 6);
        assert_eq!(at("> text", 0).text, "> text");
        assert_eq!(at("> text", 4).text, "\u{2003}text");
    }

    #[test]
    fn every_display_byte_maps_into_the_source() {
        for source in [
            "",
            "\t- [x] **\u{e4}** `c` #t",
            "> - a [[b|c]] ==d== $e$",
            "1. *\u{1f600}* ~~x~~ \\* %%y%%",
            "###### h ######",
        ] {
            for caret in (0..=source.len()).filter(|caret| source.is_char_boundary(*caret)) {
                let line = at(source, caret);
                assert_eq!(line.source_cols.len(), line.text.len() + 1);
                assert!(line.source_cols.is_sorted(), "{source:?} at {caret}");
                let spans: usize = line.spans.iter().map(|span| span.len).sum();
                assert_eq!(spans, line.text.len());
                assert!(line.text.is_char_boundary(line.display_index(caret)));
            }
        }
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
        assert_eq!(bullet.text, "\u{2022}\u{2002}an item");
        let task = display("- [x] done");
        assert_eq!(task.text, "\u{2611}\u{2002}done");
        assert!(
            task.task
                .is_some_and(|task| task.checked && task.state == 3)
        );
        assert!(task.style_at(task.prefix).strike);
        let open = display("- [ ] todo");
        assert_eq!(open.text, "\u{2610}\u{2002}todo");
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
    fn setext_headings_render_without_the_underline() {
        let contexts = line_contexts("Title\n===\n\nSub\n---");
        assert_eq!(contexts[0].setext, 1);
        assert_eq!(contexts[1].kind, LineKind::SetextUnderline);
        let title = preview_line("Title", &contexts[0], PreviewRequest::Live);
        assert_eq!(title.text, "Title");
        assert_eq!(title.heading, 1);
        let underline = preview_line("===", &contexts[1], PreviewRequest::Live);
        assert_eq!(underline.text, "");
        assert_eq!(contexts[3].setext, 2);
        assert_eq!(
            preview_line("Sub", &contexts[3], PreviewRequest::Live).heading,
            2
        );
    }

    #[test]
    fn custom_task_boxes_and_email_links_render() {
        let contexts = line_contexts("- [?] ask mail a@b.com");
        let line = preview_line("- [?] ask mail a@b.com", &contexts[0], PreviewRequest::Live);
        assert!(line.task.is_some());
        assert_eq!(line.links[0].target, "mailto:a@b.com");
    }

    #[test]
    fn math_is_marked_without_its_delimiters() {
        let line = display("a $x + 1$ b");
        assert_eq!(line.text, "a x + 1 b");
        assert_eq!(line.math.len(), 1);
        let math = &line.math[0];
        assert_eq!(math.tex, "x + 1");
        assert_eq!(&line.text[math.start..math.end], "x + 1");
        assert!(line.style_at(math.start).math);

        let active = at("a $x + 1$ b", 4);
        assert_eq!(active.math, Vec::<PreviewMath>::new());
        assert_eq!(active.text, "a $x + 1$ b");
    }

    #[test]
    fn rtl_detection_uses_the_first_strong_character() {
        assert!(is_rtl_line("\u{05e9}\u{05dc}\u{05d5}\u{05dd}"));
        assert!(!is_rtl_line("hello"));
        assert!(!is_rtl_line("123 hello"));
    }
}
