//! Shaping, wrapping, and measuring one editor line.
//!
//! The text area paints its rows by hand. This module turns one
//! [`PreviewLine`] into shaped visual rows: it picks the heading or code
//! metrics, wraps at the text column with list and quote text hanging below
//! itself, and maps between source columns and pixels in both directions.

use std::ops::Range;

use gpui::{
    App, Font, FontStyle, FontWeight, Hsla, Pixels, Point, ShapedLine, SharedString,
    StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, font, point, px,
};

use painit_core::spellcheck::{self, Misspelling, SpellChecker};

use crate::editor_preview::{
    self, LineContext, LineKind, PreviewLine, PreviewRequest, PreviewStyle,
};
use crate::text_area::TextAreaColors;
use crate::theme::{HEADINGS, Theme};

/// Room between the edge of a code block and its text.
const CODE_INSET: f32 = 14.0;
/// Code size relative to body text, as `--code-size`.
const CODE_SCALE: f32 = 0.875;
/// Text opacity for paragraphs outside the caret's paragraph in focus mode.
pub(crate) const DIM_OPACITY: f32 = 0.35;

/// Whether focus mode dims a line's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dimming {
    /// Normal contrast.
    Normal,
    /// Focus mode dims text outside the caret's paragraph.
    Dimmed,
}

/// Everything besides the text that decides how a line looks. A cached line
/// is reused while its key still matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineKey {
    pub request: PreviewRequest,
    pub context: LineContext,
    pub folded: FoldState,
    pub position: LinePosition,
    /// Focus mode dims lines outside the caret's paragraph.
    pub dimmed: bool,
    /// Revision of the spellchecker, so a changed dictionary reshapes lines.
    pub spellcheck: u64,
}

/// Whether a closed fold starts on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FoldState {
    Open,
    Folded,
}

/// Whether the line opens the document and so needs no space above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinePosition {
    First,
    Later,
}

/// The body text metrics every line derives its own from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BaseMetrics {
    pub font_size: Pixels,
    pub line_height: Pixels,
}

/// The size, row height, and surrounding space of one line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LineMetrics {
    pub font_size: Pixels,
    pub line_height: Pixels,
    pub space_above: Pixels,
    pub inset: Pixels,
}

impl LineMetrics {
    /// Metrics for a line of `source` inside its block.
    #[must_use]
    pub(crate) fn of(source: &str, key: &LineKey, base: BaseMetrics) -> Self {
        let body = Self {
            font_size: base.font_size,
            line_height: base.line_height,
            space_above: px(0.0),
            inset: px(0.0),
        };
        if key.request == PreviewRequest::Source {
            return body;
        }
        if key.context.kind.is_code() {
            return Self {
                font_size: base.font_size * CODE_SCALE,
                inset: px(CODE_INSET),
                ..body
            };
        }
        if key.context.kind != LineKind::Text {
            return body;
        }
        let level = usize::from(if key.context.setext > 0 {
            key.context.setext
        } else {
            editor_preview::heading_level(source)
        });
        let Some((scale, _, line_height)) = level.checked_sub(1).and_then(|ix| HEADINGS.get(ix))
        else {
            return body;
        };
        let font_size = base.font_size * *scale;
        let space = if key.position == LinePosition::First {
            0.0
        } else if level <= 2 {
            0.7
        } else {
            0.45
        };
        Self {
            font_size,
            line_height: (font_size * *line_height).max(base.line_height),
            space_above: base.font_size * space,
            inset: px(0.0),
        }
    }

    /// The height of `rows` visual rows.
    #[must_use]
    pub(crate) fn height(&self, rows: usize) -> Pixels {
        self.space_above + self.line_height * rows.max(1)
    }

    /// Guesses the visual rows `source` wraps to at `width` without shaping.
    #[must_use]
    pub(crate) fn guess(&self, source: &str, width: Pixels) -> RowGuess {
        let width = f32::from(width - self.inset * 2.0).max(1.0);
        let em = f32::from(self.font_size).max(1.0);
        // No Latin glyph is wider than an em; emoji and list tabs are, so
        // they count twice.
        let columns: f32 = source
            .chars()
            .map(|character| match character {
                '\t' => 2.0,
                character if u32::from(character) >= 0x1_F000 => 2.0,
                _ => 1.0,
            })
            .sum();
        if columns * em <= width {
            return RowGuess::Exact(1);
        }
        let mut rows = 1;
        let mut remaining = columns.mul_add(em * 0.5, -width);
        while remaining > 0.0 && rows < 10_000 {
            rows += 1;
            remaining -= width;
        }
        RowGuess::Estimate(rows)
    }
}

/// How many visual rows a line takes, before it has been shaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowGuess {
    /// The line is certain to take this many rows.
    Exact(usize),
    /// Only shaping can tell; this is close.
    Estimate(usize),
}

/// The inputs shared by every line of one frame.
pub(crate) struct ShapeContext<'a> {
    pub text_font: &'a Font,
    pub base: BaseMetrics,
    pub colors: &'a TextAreaColors,
    pub theme: &'a Theme,
    /// The width lines wrap at, or `None` for a single-line input.
    pub width: Option<Pixels>,
    /// The active spellchecker, when spellcheck is on.
    pub spellcheck: Option<&'a SpellChecker>,
}

#[derive(Debug, Clone)]
struct VisualRow {
    line: ShapedLine,
    /// Display byte the row starts at.
    start: usize,
    /// Left edge relative to the text column.
    x: Pixels,
}

/// One typeset inline formula drawn over its placeholder run.
#[derive(Debug, Clone)]
struct InlineFormula {
    /// Display bytes of the placeholder within the line.
    range: Range<usize>,
    formula: std::sync::Arc<painit_rich::math::Formula>,
    color: Hsla,
}

/// One misspelled word on a shaped line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LineMisspelling {
    /// Display byte range of the word.
    range: Range<usize>,
    /// Source byte range of the word.
    source_range: Range<usize>,
    /// The word as written.
    word: String,
}

/// One shaped editor line plus the map back to its source.
#[derive(Debug, Clone)]
pub(crate) struct EditorLine {
    rows: Vec<VisualRow>,
    pub preview: PreviewLine,
    pub key: LineKey,
    pub metrics: LineMetrics,
    /// Whether the line's first strong character is right-to-left.
    pub rtl: bool,
    natural_width: Pixels,
    wrapped_at: Option<Pixels>,
    inline_math: Vec<InlineFormula>,
    misspellings: Vec<LineMisspelling>,
}

impl EditorLine {
    /// Shapes and wraps one source line.
    pub(crate) fn shape(
        source: &str,
        key: LineKey,
        context: &ShapeContext<'_>,
        window: &Window,
    ) -> Self {
        let mut preview = editor_preview::preview_line(source, &key.context, key.request);
        if key.folded == FoldState::Folded {
            preview.append_marker(
                " \u{2026}",
                PreviewStyle {
                    dim: true,
                    heading: preview.heading,
                    ..PreviewStyle::default()
                },
            );
        }
        let metrics = LineMetrics::of(source, &key, context.base);
        let dimming = if key.dimmed {
            Dimming::Dimmed
        } else {
            Dimming::Normal
        };
        let inline_math = prepare_inline_math(&mut preview, &metrics, context, dimming, window);
        let misspellings = line_misspellings(&preview, &key, context);
        let full = window.text_system().shape_line(
            SharedString::from(preview.text.clone()),
            metrics.font_size,
            &text_runs(&preview, context, dimming, &misspellings),
            None,
        );
        let natural_width = full.width();
        let rtl = editor_preview::is_rtl_line(&preview.text);
        let rows = if rtl {
            Vec::new()
        } else {
            context.width.map_or_else(Vec::new, |width| {
                wrap_rows(&full, &preview, (width - metrics.inset * 2.0).max(px(1.0)))
            })
        };
        let rows = if rows.is_empty() {
            vec![VisualRow {
                line: full,
                start: 0,
                x: px(0.0),
            }]
        } else {
            rows
        };
        Self {
            rows,
            preview,
            key,
            metrics,
            rtl,
            natural_width,
            wrapped_at: context.width,
            inline_math,
            misspellings,
        }
    }

    /// Whether this shaping is still right for `key` at `width`.
    pub(crate) fn matches(&self, key: &LineKey, width: Option<Pixels>) -> bool {
        self.key == *key
            && (self.wrapped_at == width
                || (self.rows.len() == 1
                    && width.is_none_or(|width| {
                        self.natural_width <= width - self.metrics.inset * 2.0
                    })))
    }

    /// The height of every visual row plus the space above the line.
    pub(crate) fn height(&self) -> Pixels {
        self.metrics.height(self.rows.len())
    }

    /// The number of visual rows.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The width of the widest row.
    pub(crate) fn width(&self) -> Pixels {
        if self.rows.len() == 1 {
            self.natural_width
        } else {
            self.wrapped_at.unwrap_or(self.natural_width)
        }
    }

    fn row_top(&self, row: usize) -> Pixels {
        self.metrics.space_above + self.metrics.line_height * row
    }

    fn row_of_display(&self, display: usize) -> usize {
        self.rows
            .iter()
            .rposition(|row| row.start <= display)
            .unwrap_or(0)
    }

    /// The visual row holding a source column.
    pub(crate) fn row_of_source(&self, column: usize) -> usize {
        self.row_of_display(self.preview.display_index(column))
    }

    fn point_of_display(&self, display: usize) -> Point<Pixels> {
        let index = self.row_of_display(display);
        let x = self.rows.get(index).map_or(px(0.0), |row| {
            row.x + row.line.x_for_index(display.saturating_sub(row.start))
        });
        point(self.metrics.inset + x, self.row_top(index))
    }

    /// The top left of the caret at a source column.
    pub(crate) fn point_of_source(&self, column: usize) -> Point<Pixels> {
        self.point_of_display(self.preview.display_index(column))
    }

    /// The display byte nearest to `x` on one visual row.
    fn display_at(&self, row_index: usize, x: Pixels) -> usize {
        let Some(row) = self.rows.get(row_index) else {
            return 0;
        };
        let index = nearest_index(&row.line, x - self.metrics.inset - row.x);
        let is_last = row_index + 1 == self.rows.len();
        // The end of a wrapped row and the start of the next share a byte:
        // stay on this row, in front of the space it wrapped at.
        if !is_last && index >= row.line.len() {
            return row.start + last_char_start(&row.line.text);
        }
        row.start + index
    }

    /// The source column nearest to a point relative to the line.
    pub(crate) fn source_at(&self, position: Point<Pixels>) -> usize {
        let row = (0..self.rows.len())
            .rev()
            .find(|row| position.y >= self.row_top(*row))
            .unwrap_or(0);
        self.source_at_row(row, position.x)
    }

    /// The source column nearest to `x` on one visual row.
    pub(crate) fn source_at_row(&self, row: usize, x: Pixels) -> usize {
        self.preview.source_index(self.display_at(row, x))
    }

    /// First and last source column of one visual row.
    pub(crate) fn row_ends(&self, row: usize) -> (usize, usize) {
        let start = if row == 0 {
            0
        } else {
            self.source_at_row(row, px(-1.0))
        };
        let end = if row + 1 == self.rows.len() {
            self.preview.source_cols.last().copied().unwrap_or(0)
        } else {
            self.source_at_row(row, px(f32::MAX))
        };
        (start, end)
    }

    /// The display byte under a point, when a glyph is there.
    fn glyph_at(&self, position: Point<Pixels>) -> Option<usize> {
        let row_index = (0..self.rows.len())
            .rev()
            .find(|row| position.y >= self.row_top(*row))?;
        let row = self.rows.get(row_index)?;
        let x = position.x - self.metrics.inset - row.x;
        if x < px(0.0) {
            return None;
        }
        Some(row.start + row.line.index_for_x(x)?)
    }

    /// The task whose checkbox is under a point.
    pub(crate) fn task_at(&self, position: Point<Pixels>) -> Option<editor_preview::TaskMark> {
        let task = self.preview.task?;
        let display = self.glyph_at(position)?;
        (task.start..task.end).contains(&display).then_some(task)
    }

    /// The target of the link under a point.
    pub(crate) fn link_at(&self, position: Point<Pixels>) -> Option<&str> {
        let display = self.glyph_at(position)?;
        self.preview
            .links
            .iter()
            .find(|link| (link.start..link.end).contains(&display))
            .map(|link| link.target.as_str())
    }

    /// The misspelled word under a point, in source bytes.
    pub(crate) fn misspelling_at(&self, position: Point<Pixels>) -> Option<Misspelling> {
        let display = self.glyph_at(position)?;
        self.misspellings
            .iter()
            .find(|misspelling| misspelling.range.contains(&display))
            .map(|misspelling| Misspelling {
                word: misspelling.word.clone(),
                range: misspelling.source_range.clone(),
            })
    }

    /// The display ranges of the misspelled words, for tests.
    #[cfg(test)]
    pub(crate) fn misspelling_ranges(&self) -> Vec<Range<usize>> {
        self.misspellings
            .iter()
            .map(|misspelling| misspelling.range.clone())
            .collect()
    }

    /// Left edge, right edge, and top of the checkbox glyph.
    pub(crate) fn task_span(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let task = self.preview.task?;
        let start = self.point_of_display(task.start);
        Some((start.x, self.point_of_display(task.end).x, start.y))
    }

    /// One `(left, top, right)` strip per visual row the columns cover.
    pub(crate) fn selection_strips(&self, columns: Range<usize>) -> Vec<(Pixels, Pixels, Pixels)> {
        let start = self.preview.display_index(columns.start);
        let end = self.preview.display_index(columns.end);
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let from = start.max(row.start);
                let to = end.min(row.start + row.line.len());
                (from < to).then(|| {
                    let left = self.metrics.inset + row.x;
                    (
                        left + row.line.x_for_index(from - row.start),
                        self.row_top(index),
                        left + row.line.x_for_index(to - row.start),
                    )
                })
            })
            .collect()
    }

    /// Paints the code and highlight backgrounds, which go below a selection.
    pub(crate) fn paint_backgrounds(
        &self,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (index, row) in self.rows.iter().enumerate() {
            let origin = origin + point(self.metrics.inset + row.x, self.row_top(index));
            let height = self.metrics.line_height;
            if let Err(error) =
                row.line
                    .paint_background(origin, height, TextAlign::Left, None, window, cx)
            {
                tracing::warn!(%error, "failed to paint an editor line background");
            }
        }
    }

    /// Paints the glyphs.
    pub(crate) fn paint_text(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut App) {
        for (index, row) in self.rows.iter().enumerate() {
            let origin = origin + point(self.metrics.inset + row.x, self.row_top(index));
            let height = self.metrics.line_height;
            if let Err(error) = row
                .line
                .paint(origin, height, TextAlign::Left, None, window, cx)
            {
                tracing::warn!(%error, "failed to paint an editor line");
            }
            for math in &self.inline_math {
                if math.range.start < row.start
                    || math.range.start > row.start.saturating_add(row.line.len())
                {
                    continue;
                }
                let start = math.range.start.saturating_sub(row.start);
                let end = math.range.end.saturating_sub(row.start).min(row.line.len());
                if start > row.line.len() || end < start {
                    continue;
                }
                let left = row.line.x_for_index(start);
                let right = row.line.x_for_index(end);
                let width = crate::rich::math::width_px(&math.formula, self.metrics.font_size);
                let slack = ((right - left) - width).max(px(0.0));
                let ascent = row.line.ascent;
                let descent = row.line.descent;
                let baseline = origin
                    + point(
                        left + slack / 2.0,
                        (height - ascent - descent) / 2.0 + ascent,
                    );
                crate::rich::math::paint(
                    &math.formula,
                    baseline,
                    self.metrics.font_size,
                    math.color,
                    window,
                );
            }
        }
    }
}

/// Typesets the inline math of a line and replaces its TeX source with
/// measured no-break-space placeholders the shaped text lays out.
fn prepare_inline_math(
    preview: &mut PreviewLine,
    metrics: &LineMetrics,
    context: &ShapeContext<'_>,
    dimming: Dimming,
    window: &Window,
) -> Vec<InlineFormula> {
    if preview.math.is_empty() {
        return Vec::new();
    }
    let space_widths = crate::rich::math::SpaceWidths::measure(
        window.text_system(),
        context.text_font,
        metrics.font_size,
    );
    let items = preview.math.clone();
    let mut formulas: Vec<InlineFormula> = Vec::new();
    for math in items.iter().rev() {
        let Ok(formula) = crate::rich::math::typeset_inline(&math.tex) else {
            continue;
        };
        let start = math.start.min(preview.text.len());
        let end = math.end.min(preview.text.len());
        if start >= end
            || !preview.text.is_char_boundary(start)
            || !preview.text.is_char_boundary(end)
        {
            continue;
        }
        let width = crate::rich::math::width_px(&formula, metrics.font_size);
        let (placeholder, _slot) = space_widths.nearest(width);
        let style = preview.style_at(start);
        preview.replace_display(start..end, &placeholder, style);
        let delta = isize::try_from(placeholder.len())
            .unwrap_or(isize::MAX)
            .saturating_sub(isize::try_from(end.saturating_sub(start)).unwrap_or(isize::MAX));
        for entry in &mut formulas {
            entry.range.start = entry.range.start.saturating_add_signed(delta);
            entry.range.end = entry.range.end.saturating_add_signed(delta);
        }
        let color = dim_color(style_color(style, context), dimming);
        formulas.push(InlineFormula {
            range: start..start.saturating_add(placeholder.len()),
            formula,
            color,
        });
    }
    formulas.sort_by_key(|formula| formula.range.start);
    formulas
}

/// The byte boundary of `line` nearest to `x`.
fn nearest_index(line: &ShapedLine, x: Pixels) -> usize {
    let Some(index) = line.index_for_x(x.max(px(0.0))) else {
        return line.len();
    };
    let next = line
        .text
        .get(index..)
        .and_then(|rest| rest.chars().next())
        .map_or(line.len(), |character| index + character.len_utf8());
    if x - line.x_for_index(index) > line.x_for_index(next) - x {
        next
    } else {
        index
    }
}

fn last_char_start(text: &str) -> usize {
    text.char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

/// Splits a shaped line into the rows it wraps to, or none when it fits.
fn wrap_rows(full: &ShapedLine, preview: &PreviewLine, width: Pixels) -> Vec<VisualRow> {
    if full.width() <= width {
        return Vec::new();
    }
    let glyphs: Vec<(usize, f32)> = full
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (glyph.index, f32::from(glyph.position.x)))
        .collect();
    if !glyphs.is_sorted_by_key(|glyph| glyph.0) {
        return Vec::new();
    }
    let hang = full.x_for_index(preview.prefix);
    let hang = if preview.prefix > 0 && hang < width * 0.5 {
        hang
    } else {
        px(0.0)
    };
    let boundaries = wrap_boundaries(
        &preview.text,
        &glyphs,
        &WrapWidths {
            natural: f32::from(full.width()),
            first: f32::from(width),
            rest: f32::from(width - hang),
            prefix: preview.prefix,
        },
    );
    let mut cursor = full.cursor();
    let mut rows = Vec::with_capacity(boundaries.len() + 1);
    let mut start: usize = 0;
    for end in boundaries.into_iter().chain([full.len()]) {
        rows.push(VisualRow {
            line: cursor.take_until(end),
            start,
            x: if start == 0 { px(0.0) } else { hang },
        });
        start = end;
    }
    rows
}

struct WrapWidths {
    /// The whole line's width.
    natural: f32,
    /// Room on the first row.
    first: f32,
    /// Room on every following row.
    rest: f32,
    /// Display bytes of the marker, which never stands alone on a row.
    prefix: usize,
}

/// The display bytes at which new rows start. `glyphs` holds the byte index
/// and left edge of every glyph in text order.
fn wrap_boundaries(text: &str, glyphs: &[(usize, f32)], widths: &WrapWidths) -> Vec<usize> {
    let mut boundaries = Vec::new();
    let mut available = widths.first;
    let mut row = (0, 0.0);
    let mut candidate: Option<(usize, f32)> = None;
    for (position, &(index, x)) in glyphs.iter().enumerate() {
        let (Some(before), Some(after)) = (text.get(..index), text.get(index..)) else {
            continue;
        };
        let Some(character) = after.chars().next() else {
            continue;
        };
        let previous = before.chars().next_back();
        if index > row.0.max(widths.prefix)
            && previous.is_some_and(|previous| can_break(previous, character))
        {
            candidate = Some((index, x));
        }
        let end = glyphs
            .get(position + 1)
            .map_or(widths.natural, |glyph| glyph.1);
        if !character.is_whitespace() && end - row.1 > available && index > row.0 {
            row = candidate.take().unwrap_or((index, x));
            boundaries.push(row.0);
            available = widths.rest;
        }
    }
    boundaries
}

fn can_break(previous: char, next: char) -> bool {
    (previous.is_whitespace() && !next.is_whitespace())
        || (matches!(previous, '-' | '\u{2013}' | '\u{2014}') && next.is_alphabetic())
        || is_ideograph(previous)
        || is_ideograph(next)
}

/// Scripts that wrap between any two characters.
fn is_ideograph(character: char) -> bool {
    matches!(u32::from(character), 0x3041..=0x30FF | 0x3400..=0x9FFF | 0x2_0000..=0x3_FFFF)
}

fn text_runs(
    preview: &PreviewLine,
    context: &ShapeContext<'_>,
    dimming: Dimming,
    misspellings: &[LineMisspelling],
) -> Vec<TextRun> {
    let spans: Vec<(usize, PreviewStyle)> = if preview.spans.is_empty() {
        vec![(preview.text.len(), PreviewStyle::default())]
    } else {
        preview
            .spans
            .iter()
            .map(|span| (span.len, span.style))
            .collect()
    };
    let mut runs = Vec::new();
    let mut start: usize = 0;
    for (len, style) in spans {
        let end = start.saturating_add(len);
        let mut boundaries = vec![start, end];
        for misspelling in misspellings {
            if misspelling.range.start > start && misspelling.range.start < end {
                boundaries.push(misspelling.range.start);
            }
            if misspelling.range.end > start && misspelling.range.end < end {
                boundaries.push(misspelling.range.end);
            }
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        for pair in boundaries.windows(2) {
            let (Some(&from), Some(&to)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            if from >= to {
                continue;
            }
            let misspelled = misspellings
                .iter()
                .any(|misspelling| misspelling.range.start <= from && to <= misspelling.range.end);
            runs.push(text_run(
                preview, context, dimming, style, from, to, misspelled,
            ));
        }
        start = end;
    }
    if runs.is_empty() {
        runs.push(text_run(
            preview,
            context,
            dimming,
            PreviewStyle::default(),
            0,
            0,
            false,
        ));
    }
    runs
}

fn text_run(
    preview: &PreviewLine,
    context: &ShapeContext<'_>,
    dimming: Dimming,
    style: PreviewStyle,
    from: usize,
    to: usize,
    misspelled: bool,
) -> TextRun {
    // The checkbox glyph only reserves room: the box is painted.
    let reserved = preview
        .task
        .is_some_and(|task| task.start <= from && from < task.end);
    let mut run_font = if style.code || style.mono {
        font(crate::fonts::mono())
    } else {
        context.text_font.clone()
    };
    if style.heading > 0 {
        run_font.weight = crate::theme::heading_style(style.heading).1;
    }
    if style.bold {
        run_font.weight = FontWeight::BOLD;
    }
    if style.italic {
        run_font.style = FontStyle::Italic;
    }
    let underline = if misspelled {
        Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(dim_color(context.colors.danger, dimming)),
            wavy: true,
        })
    } else if style.link && !style.dim {
        Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(dim_color(context.colors.link.opacity(0.55), dimming)),
            wavy: false,
        })
    } else {
        None
    };
    TextRun {
        len: to.saturating_sub(from),
        font: run_font,
        color: if reserved {
            gpui::transparent_black()
        } else {
            dim_color(style_color(style, context), dimming)
        },
        background_color: if style.code {
            Some(dim_color(context.colors.code_background, dimming))
        } else {
            style
                .highlight
                .map(|color| dim_color(highlight_color(color, context.colors), dimming))
        },
        underline,
        strikethrough: style.strike.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(dim_color(context.colors.muted, dimming)),
        }),
    }
}

/// Finds the misspelled words of a preview line, skipping code, math, tags,
/// hidden markers, and Markdown syntax in Source mode.
fn line_misspellings(
    preview: &PreviewLine,
    key: &LineKey,
    context: &ShapeContext<'_>,
) -> Vec<LineMisspelling> {
    let Some(checker) = context.spellcheck else {
        return Vec::new();
    };
    if key.context.kind.is_code()
        || matches!(
            key.context.kind,
            LineKind::Properties
                | LineKind::PropertiesFence
                | LineKind::Rule
                | LineKind::SetextUnderline
        )
    {
        return Vec::new();
    }
    let skip = if key.request == PreviewRequest::Source {
        spellcheck::markdown_skip_ranges(&preview.text)
    } else {
        Vec::new()
    };
    let mut out = Vec::new();
    for word in spellcheck::words(&preview.text) {
        if skip
            .iter()
            .any(|range| word.range.start < range.end && range.start < word.range.end)
        {
            continue;
        }
        if key.request != PreviewRequest::Source {
            let style = preview.style_at(word.range.start);
            if style.code
                || style.math
                || style.mono
                || style.dim
                || style.tag
                || style.syntax.is_some()
            {
                continue;
            }
        }
        if checker.check(word.text) {
            continue;
        }
        let source_start = preview.source_index(word.range.start);
        // Map the last character, not the position after it: that one lies
        // past any hidden marker, such as a closing `**`.
        let last = word.text.chars().next_back().map_or(0, char::len_utf8);
        let source_end = preview.source_index(word.range.end - last) + last;
        out.push(LineMisspelling {
            range: word.range,
            source_range: source_start..source_end,
            word: word.text.to_owned(),
        });
    }
    out
}

/// Applies the focus-mode dimming to one color.
fn dim_color(color: Hsla, dimming: Dimming) -> Hsla {
    match dimming {
        Dimming::Normal => color,
        Dimming::Dimmed => color.opacity(DIM_OPACITY),
    }
}

fn style_color(style: PreviewStyle, context: &ShapeContext<'_>) -> Hsla {
    let colors = context.colors;
    if style.dim {
        colors.faint
    } else if let Some(kind) = style.syntax {
        crate::preview::syntax_color(kind, context.theme)
    } else if style.code || style.mono {
        colors.code
    } else if style.link || style.tag {
        colors.link
    } else if style.strike {
        colors.muted
    } else if style.heading > 0 {
        colors.heading
    } else {
        colors.foreground
    }
}

fn highlight_color(color: painit_core::markdown::HighlightColor, colors: &TextAreaColors) -> Hsla {
    use painit_core::markdown::HighlightColor;
    match color {
        HighlightColor::Red => colors.danger.opacity(0.35),
        HighlightColor::Orange => colors.warning.opacity(0.35),
        HighlightColor::Yellow => colors.warning.opacity(0.25),
        HighlightColor::Green => colors.success.opacity(0.30),
        HighlightColor::Blue => colors.info.opacity(0.30),
        HighlightColor::Purple => colors.link.opacity(0.30),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten-pixel glyphs, one per character.
    fn wrap(text: &str, first: f32, rest: f32, prefix: usize) -> Vec<&str> {
        let mut x = 0.0;
        let glyphs: Vec<(usize, f32)> = text
            .char_indices()
            .map(|(index, _)| {
                let glyph = (index, x);
                x += 10.0;
                glyph
            })
            .collect();
        let widths = WrapWidths {
            natural: x,
            first,
            rest,
            prefix,
        };
        let mut start = 0;
        let mut rows = Vec::new();
        for end in wrap_boundaries(text, &glyphs, &widths)
            .into_iter()
            .chain([text.len()])
        {
            rows.push(&text[start..end]);
            start = end;
        }
        rows
    }

    fn key(kind: LineKind, position: LinePosition) -> LineKey {
        LineKey {
            request: PreviewRequest::Live,
            context: LineContext {
                kind,
                ..LineContext::default()
            },
            folded: FoldState::Open,
            position,
            dimmed: false,
            spellcheck: 0,
        }
    }

    const BASE: BaseMetrics = BaseMetrics {
        font_size: px(16.0),
        line_height: px(24.0),
    };

    #[test]
    fn text_wraps_at_words_and_keeps_the_space_on_the_row() {
        assert_eq!(wrap("aaa bbb ccc", 80.0, 80.0, 0), vec!["aaa bbb ", "ccc"]);
        assert_eq!(wrap("aaa bbb", 70.0, 70.0, 0), vec!["aaa bbb"]);
        // Trailing spaces never force a row of their own.
        assert_eq!(wrap("aaa    ", 30.0, 30.0, 0), vec!["aaa    "]);
    }

    #[test]
    fn a_long_word_breaks_anywhere_and_markers_never_stand_alone() {
        assert_eq!(wrap("abcdefg", 30.0, 30.0, 0), vec!["abc", "def", "g"]);
        assert_eq!(wrap("- abcdef", 40.0, 20.0, 2), vec!["- ab", "cd", "ef"]);
        assert_eq!(wrap("a-b/c", 30.0, 30.0, 0), vec!["a-", "b/c"]);
        assert_eq!(wrap("\u{65e5}\u{672c}\u{8a9e}", 20.0, 20.0, 0).len(), 2);
    }

    #[test]
    fn headings_are_larger_and_spaced_except_at_the_top() {
        let later = LineMetrics::of("# T", &key(LineKind::Text, LinePosition::Later), BASE);
        let first = LineMetrics::of("# T", &key(LineKind::Text, LinePosition::First), BASE);
        assert!(later.font_size > px(25.0));
        assert!(later.space_above > px(0.0));
        assert_eq!(first.space_above, px(0.0));
        assert_eq!(first.font_size, later.font_size);
        let code = LineMetrics::of("# T", &key(LineKind::Code, LinePosition::Later), BASE);
        assert!(code.font_size < BASE.font_size);
    }

    #[test]
    fn metrics_do_not_change_when_the_caret_enters_a_line() {
        let idle = key(LineKind::Text, LinePosition::Later);
        let active = LineKey {
            request: PreviewRequest::LiveActive { start: 0, end: 0 },
            ..idle.clone()
        };
        for source in ["### Title", "text", "- item", ""] {
            assert_eq!(
                LineMetrics::of(source, &idle, BASE),
                LineMetrics::of(source, &active, BASE)
            );
        }
    }

    #[test]
    fn row_guesses_are_exact_only_when_certain() {
        let metrics = LineMetrics::of("", &key(LineKind::Text, LinePosition::Later), BASE);
        assert_eq!(metrics.guess("short", px(800.0)), RowGuess::Exact(1));
        let long = "word ".repeat(100);
        assert_eq!(metrics.guess(&long, px(800.0)), RowGuess::Estimate(5));
        assert_eq!(metrics.guess("", px(0.0)), RowGuess::Exact(1));
    }
}
