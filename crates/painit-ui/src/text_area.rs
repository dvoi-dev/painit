//! Reusable keyboard-first text area with IME, selection, undo, and find support.
//!
//! The widget implements GPUI's [`EntityInputHandler`] so Wayland and X11 IME
//! composition works exactly as it does in native GPUI text fields. It renders
//! either a single-line input or a multi-line Markdown editor depending on
//! [`InputMode`].
//!
//! The text, selections, and undo history are [`painit_core::text::TextBuffer`]:
//! grouped undo, multi-caret selections, one-step IME composition, smart-list
//! Enter/Tab/Shift+Tab, and the formatting, table, and optional Vim commands
//! all run against that core model while this module owns shaping and painting.
//!
//! The editor renders Live Preview text through [`crate::editor_preview`],
//! shapes and wraps it through [`crate::editor_line`], can hide folded heading and list bodies through
//! [`crate::editor_fold`], and draw an optional line-number gutter,
//! indentation guides, and right-to-left alignment from `.painit/app.json`.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, Context, Corners, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextRun,
    TransformationMatrix, UTF16Selection, Window, actions, div, fill, point, prelude::*, px, quad,
    relative, size,
};
use painit_core::CursorPosition;
use painit_core::text::EditKind;

use crate::editor_fold::{FoldOptions, Foldable, Folds};
use crate::editor_line::{
    BaseMetrics, EditorLine, FoldState, LineKey, LineMetrics, LinePosition, RowGuess, ShapeContext,
};
use crate::editor_preview::{
    self, EditorChrome, LineContext, LineKind, PreviewRequest, indent_columns,
};
use crate::editor_widgets;
use crate::icons::IconName;
use crate::preview::EmbedResolver;
use crate::theme::{FONT_TEXT, FONT_UI_SMALL, LINE_HEIGHT_NORMAL, Theme};

actions!(
    painit_text_area,
    [
        Backspace,
        Delete,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        InsertNewline,
        InsertTab,
        Undo,
        Redo,
    ]
);

/// Maximum number of matches returned by [`find_all`].
const MAX_FIND_MATCHES: usize = 10_000;

/// Whether a text area accepts one line or many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Newlines are converted to spaces; Enter emits [`TextAreaEvent::Submitted`].
    SingleLine,
    /// Newlines are inserted normally.
    MultiLine,
}

/// Horizontal caret movement direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HorizontalDirection {
    /// Move toward the start of the buffer.
    Left,
    /// Move toward the end of the buffer.
    Right,
}

/// Vertical caret movement direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalDirection {
    /// Move toward the previous line.
    Up,
    /// Move toward the next line.
    Down,
}

/// Whether a caret movement extends the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    /// Collapse the selection at the new caret position.
    Move,
    /// Keep the previous anchor and extend the selection.
    Extend,
}

/// Event emitted by [`TextArea`] after user edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextAreaEvent {
    /// The content changed.
    ///
    /// Subscribers that need the new text should read it from the emitting
    /// [`TextArea`] so large documents are not cloned for every keystroke.
    Changed {
        /// Generation assigned by the last `load_content_with_generation`.
        generation: u64,
    },
    /// Enter was pressed in single-line mode.
    Submitted {
        /// Current content.
        content: String,
    },
    /// A link was followed with the platform modifier and a click.
    LinkActivated {
        /// The link target as written in the note.
        target: String,
    },
}

/// Colors used to paint a text area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextAreaColors {
    /// Background color.
    pub background: Hsla,
    /// Text color.
    pub foreground: Hsla,
    /// Selection highlight.
    pub selection: Hsla,
    /// Caret color.
    pub cursor: Hsla,
    /// Placeholder text color.
    pub muted: Hsla,
    /// Heading text color.
    pub heading: Hsla,
    /// Inline code text color.
    pub code: Hsla,
    /// Inline code background.
    pub code_background: Hsla,
    /// Link, tag, and highlight color.
    pub link: Hsla,
    /// Line numbers and dimmed markers.
    pub faint: Hsla,
    /// Red highlight.
    pub danger: Hsla,
    /// Orange highlight.
    pub warning: Hsla,
    /// Green highlight.
    pub success: Hsla,
    /// Blue highlight.
    pub info: Hsla,
}

impl TextAreaColors {
    /// Derives editor colors from a resolved theme.
    #[must_use]
    pub const fn from_theme(theme: &crate::theme::Theme) -> Self {
        Self {
            background: theme.background,
            foreground: theme.foreground,
            selection: theme.selection,
            cursor: theme.accent,
            muted: theme.muted,
            heading: theme.heading,
            code: theme.code,
            code_background: theme.code_background,
            link: theme.link,
            faint: theme.faint,
            danger: theme.danger,
            warning: theme.warning,
            success: theme.success,
            info: theme.info,
        }
    }
}

impl Default for TextAreaColors {
    fn default() -> Self {
        Self::from_theme(&crate::theme::Theme::default())
    }
}

/// Normalizes pasted or programmatic text for the input mode.
///
/// Single-line inputs fold every line break and tab into a space; multi-line
/// inputs canonicalize CRLF and lone CR to `\n`.
#[must_use]
pub fn normalize_for_mode(mode: InputMode, text: &str) -> Cow<'_, str> {
    match mode {
        InputMode::SingleLine => {
            if text.contains(['\r', '\n', '\t']) {
                let unified = text.replace("\r\n", "\n").replace('\r', "\n");
                Cow::Owned(
                    unified
                        .chars()
                        .map(|character| match character {
                            '\n' | '\t' => ' ',
                            other => other,
                        })
                        .collect(),
                )
            } else {
                Cow::Borrowed(text)
            }
        }
        InputMode::MultiLine => {
            if text.contains('\r') {
                Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
            } else {
                Cow::Borrowed(text)
            }
        }
    }
}

/// Converts a UTF-16 offset to a UTF-8 byte offset, flooring split surrogates.
#[must_use]
pub fn utf16_to_utf8_offset(text: &str, offset: usize) -> usize {
    let mut utf16 = 0usize;
    let mut utf8 = 0usize;
    for character in text.chars() {
        let next = utf16.saturating_add(character.len_utf16());
        if next > offset {
            break;
        }
        utf16 = next;
        utf8 = utf8.saturating_add(character.len_utf8());
    }
    utf8
}

/// Converts a UTF-8 byte offset to a UTF-16 offset, flooring mid-character offsets.
#[must_use]
pub fn utf8_to_utf16_offset(text: &str, offset: usize) -> usize {
    let mut utf16 = 0usize;
    let mut utf8 = 0usize;
    for character in text.chars() {
        let next = utf8.saturating_add(character.len_utf8());
        if next > offset {
            break;
        }
        utf8 = next;
        utf16 = utf16.saturating_add(character.len_utf16());
    }
    utf16
}

/// Returns a new GPUI vertical scroll offset (`<= 0`) that keeps `caret_y` in view.
///
/// GPUI's `ScrollHandle::offset().y` is `0.0` at the top and becomes more
/// negative as the viewport scrolls downward (`[-scroll_max.height, 0.0]`).
#[must_use]
pub fn compute_vertical_reveal_offset(
    caret_y: Pixels,
    line_height: Pixels,
    viewport_height: Pixels,
    current_offset_y: Pixels,
    content_height: Pixels,
) -> Option<Pixels> {
    if viewport_height <= px(0.0) || content_height <= viewport_height {
        return None;
    }
    let max_scroll = (content_height - viewport_height).max(px(0.0));
    let visible_top = (-current_offset_y).clamp(px(0.0), max_scroll);
    if caret_y < visible_top {
        return Some(-caret_y.clamp(px(0.0), max_scroll));
    }
    let caret_bottom = caret_y + line_height;
    let visible_bottom = visible_top + viewport_height;
    if caret_bottom > visible_bottom {
        let target = (caret_bottom - viewport_height).clamp(px(0.0), max_scroll);
        return Some(-target);
    }
    None
}

/// Whether the next paint pass must bring the caret into view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RevealRequest {
    #[default]
    None,
    EnsureCaretVisible,
}

/// Whether an edit or finalization changed the buffer content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditOutcome {
    Changed,
    Unchanged,
}

impl From<bool> for EditOutcome {
    fn from(changed: bool) -> Self {
        if changed {
            Self::Changed
        } else {
            Self::Unchanged
        }
    }
}

/// An on/off setting as an enum, so setters do not take a bare `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    /// The setting is on.
    On,
    /// The setting is off.
    Off,
}

impl From<bool> for Toggle {
    fn from(enabled: bool) -> Self {
        if enabled { Self::On } else { Self::Off }
    }
}

impl Toggle {
    /// Whether the setting is on.
    #[must_use]
    pub const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// Content and selection captured when IME composition starts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreeditBaseline {
    content: String,
    cursor: usize,
    anchor: usize,
}

/// Exported undo and redo history for a [`TextArea`].
pub use painit_core::text::TextHistory as TextAreaHistory;

/// Cached shaped lines, one slot per buffer line.
#[derive(Debug)]
struct LineSlotCache<T> {
    slots: Vec<Option<T>>,
}

impl<T> LineSlotCache<T> {
    fn with_lines(line_count: usize) -> Self {
        let mut slots = Vec::with_capacity(line_count);
        slots.resize_with(line_count, || None);
        Self { slots }
    }

    fn reset(&mut self, line_count: usize) {
        self.slots.clear();
        self.slots.resize_with(line_count, || None);
    }

    fn invalidate_all(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
    }

    fn get(&self, line_index: usize) -> Option<&T> {
        self.slots.get(line_index).and_then(Option::as_ref)
    }

    fn set(&mut self, line_index: usize, value: T) {
        if let Some(slot) = self.slots.get_mut(line_index) {
            *slot = Some(value);
        }
    }

    #[cfg(test)]
    fn set_all(&mut self, lines: Vec<T>) {
        self.slots = lines.into_iter().map(Some).collect();
    }

    fn splice_edit(
        &mut self,
        old_line_count: usize,
        new_line_count: usize,
        start_line: usize,
        old_end_line: usize,
        new_end_line: usize,
    ) {
        if self.slots.len() != old_line_count
            || old_end_line < start_line
            || new_end_line < start_line
        {
            self.reset(new_line_count);
            return;
        }
        let old_span = old_end_line.saturating_sub(start_line).saturating_add(1);
        let new_span = new_end_line.saturating_sub(start_line).saturating_add(1);
        let splice_end = start_line.saturating_add(old_span).min(self.slots.len());
        self.slots.splice(
            start_line..splice_end,
            std::iter::repeat_with(|| None).take(new_span),
        );
        if self.slots.len() != new_line_count {
            self.reset(new_line_count);
        }
    }
}

/// How many lines one frame may shape just to learn their height. Longer
/// documents start with estimates and settle over the next frames.
const MAX_MEASURED_LINES: usize = 600;

/// Text state rendered by the custom GPUI element.
///
/// The text, selections, and undo history are the pure
/// [`painit_core::text::TextBuffer`]; this wrapper adds the shaped-line
/// cache, input mode, IME preedit state, and reveal request the view needs.
#[derive(Debug)]
struct TextBuffer<L = Rc<EditorLine>> {
    core: painit_core::text::TextBuffer,
    shaped_cache: LineSlotCache<L>,
    mode: InputMode,
    marked_range: Option<Range<usize>>,
    preedit: Option<PreeditBaseline>,
    preedit_depth: usize,
    reveal: RevealRequest,
}

impl<L> TextBuffer<L> {
    fn new(mode: InputMode) -> Self {
        Self {
            core: painit_core::text::TextBuffer::new(),
            shaped_cache: LineSlotCache::with_lines(1),
            mode,
            marked_range: None,
            preedit: None,
            preedit_depth: 0,
            reveal: RevealRequest::None,
        }
    }

    fn content(&self) -> &str {
        self.core.text()
    }

    fn cursor(&self) -> usize {
        self.core.head
    }

    fn anchor(&self) -> usize {
        self.core.anchor
    }

    /// Moves the caret and leaves the selection anchor where it is.
    fn set_cursor_offset(&mut self, offset: usize) {
        self.core.head = self.floor_boundary(offset);
    }

    /// Moves the caret and drops the selection.
    fn collapse_to(&mut self, offset: usize) {
        self.set_cursor_offset(offset);
        self.core.anchor = self.core.head;
    }

    fn set_anchor_offset(&mut self, offset: usize) {
        self.core.anchor = self.floor_boundary(offset);
    }

    fn line_count(&self) -> usize {
        self.core.line_count().max(1)
    }

    fn line_starts(&self) -> &[usize] {
        self.core.line_starts()
    }

    fn line_start_for(&self, line: usize) -> usize {
        self.line_starts()
            .get(line)
            .copied()
            .unwrap_or_else(|| self.content().len())
    }

    fn line_index_for_offset(&self, offset: usize) -> usize {
        self.core.cursor_at(offset).line
    }

    fn line_bounds(&self, offset: usize) -> (usize, usize) {
        let line = self.line_index_for_offset(offset);
        let range = self.core.line_range(line);
        (range.start, range.end)
    }

    fn line_str(&self, line: usize) -> &str {
        self.core.line_text(line)
    }

    fn line_column(&self, offset: usize) -> (usize, usize) {
        let cursor = self.core.cursor_at(offset);
        (cursor.line, cursor.col)
    }

    fn floor_boundary(&self, offset: usize) -> usize {
        self.core.clamp_offset(offset)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.core.prev_grapheme_boundary(offset)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.core.next_grapheme_boundary(offset)
    }

    fn selection_range(&self) -> Range<usize> {
        self.core.selection()
    }

    fn cursor_position(&self) -> CursorPosition {
        let cursor = self.core.cursor();
        CursorPosition {
            line: u32::try_from(cursor.line)
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            column: u32::try_from(cursor.col)
                .unwrap_or(u32::MAX)
                .saturating_add(1),
        }
    }

    fn set_cursor_position(&mut self, position: CursorPosition) {
        let line = usize::try_from(position.line.saturating_sub(1)).unwrap_or(usize::MAX);
        let column = usize::try_from(position.column.saturating_sub(1)).unwrap_or(usize::MAX);
        let start = self.core.line_range(line).start;
        let column = self.core.clamp_col(line, column);
        self.core.set_cursor(start.saturating_add(column), None);
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn load_content(&mut self, content: &str) {
        let normalized = normalize_for_mode(self.mode, content).into_owned();
        self.core.load(&normalized);
        self.core.set_cursor(0, None);
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.preedit = None;
    }

    /// Applies one splice to the core buffer and updates the shaped cache.
    fn splice_core(&mut self, start: usize, end: usize, text: &str, kind: Option<EditKind>) {
        let old_line_count = self.line_count();
        let start_line = self.line_index_for_offset(start);
        let old_end_line = self.line_index_for_offset(end);
        match kind {
            Some(kind) => self.core.edit(start..end, text, kind),
            None => self.core.edit_unrecorded(start..end, text),
        }
        let inserted_lines = text.bytes().filter(|byte| *byte == b'\n').count();
        let new_end_line = start_line.saturating_add(inserted_lines);
        let new_line_count = old_line_count
            .saturating_add(new_end_line)
            .saturating_sub(old_end_line);
        self.shaped_cache.splice_edit(
            old_line_count,
            new_line_count,
            start_line,
            old_end_line,
            new_end_line,
        );
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn replace_range_silent(&mut self, range: Range<usize>, text: &str) {
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let normalized = normalize_for_mode(self.mode, text);
        self.splice_core(start, end, normalized.as_ref(), None);
        let new_end = start.saturating_add(normalized.len());
        self.core.set_cursor(new_end, None);
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str, kind: EditKind) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let normalized = normalize_for_mode(self.mode, text);
        if self.content().get(start..end) == Some(normalized.as_ref()) {
            return EditOutcome::Unchanged;
        }
        self.splice_core(start, end, normalized.as_ref(), Some(kind));
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    fn finalize_preedit(&mut self) -> EditOutcome {
        let Some(baseline) = self.preedit.take() else {
            return EditOutcome::Unchanged;
        };
        self.marked_range = None;
        if self.content() == baseline.content {
            self.core.discard_undo_above(self.preedit_depth);
            self.core.head = baseline.cursor.min(self.content().len());
            self.core.anchor = baseline.anchor.min(self.content().len());
            return EditOutcome::Unchanged;
        }
        let before = painit_core::text::Cursors {
            sels: vec![painit_core::text::Sel {
                anchor: baseline.anchor,
                head: baseline.cursor,
                goal: None,
            }],
            primary: 0,
        };
        self.core
            .record_diff(&baseline.content, before, EditKind::Other);
        self.preedit_depth = self.core.undo_depth();
        EditOutcome::Changed
    }

    fn set_content(&mut self, content: &str) {
        let _preedit = self.finalize_preedit();
        let normalized = normalize_for_mode(self.mode, content).into_owned();
        if self.content() != normalized {
            let end = self.content().len();
            self.core.edit(0..end, &normalized, EditKind::Other);
            self.shaped_cache.reset(self.line_count());
        }
        let end = self.content().len();
        self.core.set_cursor(end, None);
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn replace_all(&mut self, needle: &str, replacement: &str) -> usize {
        if needle.is_empty() {
            return 0;
        }
        let _preedit = self.finalize_preedit();
        let matches = find_all(self.content(), needle);
        if matches.is_empty() {
            return 0;
        }
        let normalized = normalize_for_mode(self.mode, replacement).into_owned();
        let edits: Vec<(Range<usize>, String)> = matches
            .iter()
            .map(|range| (range.clone(), normalized.clone()))
            .collect();
        let count = edits.len();
        let removed: usize = matches.iter().map(Range::len).sum();
        let new_len = self
            .content()
            .len()
            .saturating_sub(removed)
            .saturating_add(count.saturating_mul(normalized.len()));
        let after = painit_core::text::Cursors::at(new_len);
        // The core applies the whole batch as one undo step.
        self.core.apply_edits(edits, &after, EditKind::Other);
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        count
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<&Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<&Range<usize>>,
    ) {
        if self.preedit.is_none() {
            self.preedit = Some(PreeditBaseline {
                content: self.content().to_owned(),
                cursor: self.core.head,
                anchor: self.core.anchor,
            });
            self.preedit_depth = self.core.undo_depth();
        }
        let range = range_utf16
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let text = normalize_for_mode(self.mode, new_text);
        self.splice_core(start, end, text.as_ref(), None);

        let replacement_end = start.saturating_add(text.len());
        self.marked_range = (!text.is_empty()).then_some(start..replacement_end);
        self.core.head = new_selected_range_utf16.map_or(replacement_end, |range| {
            start.saturating_add(utf16_to_utf8_offset(text.as_ref(), range.end))
        });
        self.core.anchor = new_selected_range_utf16.map_or(replacement_end, |range| {
            start.saturating_add(utf16_to_utf8_offset(text.as_ref(), range.start))
        });
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<&Range<usize>>,
        new_text: &str,
    ) -> EditOutcome {
        let range = range_utf16
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        if self.preedit.is_some() {
            self.replace_range_silent(range, new_text);
            self.marked_range = None;
            self.finalize_preedit()
        } else {
            self.replace_range(range, new_text, EditKind::Typing)
        }
    }

    fn undo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        if !self.core.undo() {
            return EditOutcome::Unchanged;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    fn redo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        if !self.core.redo() {
            return EditOutcome::Unchanged;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        utf16_to_utf8_offset(self.content(), offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_to_utf16_offset(self.content(), offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

/// Editable text state rendered by a custom GPUI element.
pub struct TextArea {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    placeholder: SharedString,
    key_context: &'static str,
    colors: TextAreaColors,
    font_size: Pixels,
    line_height: Pixels,
    indent: String,
    font: Font,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    generation: u64,
    scroll_handle: gpui::ScrollHandle,
    vim: Option<painit_core::text::Vim>,
    chrome: EditorChrome,
    live_preview: bool,
    fold_options: FoldOptions,
    folds: Folds,
    foldables: Vec<Foldable>,
    visible_lines: Vec<usize>,
    contexts: Vec<LineContext>,
    /// The caret offset vertical movement left behind and the pixel column
    /// it aims for, so crossing a short line does not lose the column.
    goal: Option<(usize, Pixels)>,
    /// Whether every height in `rows` was measured rather than estimated.
    layout_settled: bool,
    widgets: Vec<editor_widgets::Widget>,
    rows: editor_widgets::Rows,
    theme: Theme,
    embed_source: Option<Rc<dyn EmbedResolver>>,
}

impl std::fmt::Debug for TextArea {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TextArea")
            .field("mode", &self.buffer.mode)
            .field("len", &self.buffer.content().len())
            .field("cursor", &self.buffer.cursor())
            .field("anchor", &self.buffer.anchor())
            .finish_non_exhaustive()
    }
}

impl EventEmitter<TextAreaEvent> for TextArea {}

impl TextArea {
    /// Creates a text area.
    pub fn new(
        cx: &mut Context<Self>,
        mode: InputMode,
        placeholder: impl Into<SharedString>,
        colors: TextAreaColors,
    ) -> Self {
        let (font_size, line_height) = match mode {
            InputMode::MultiLine => (px(FONT_TEXT), px(FONT_TEXT * LINE_HEIGHT_NORMAL)),
            InputMode::SingleLine => (px(FONT_UI_SMALL), px(18.0)),
        };
        let multiline = mode == InputMode::MultiLine;
        Self {
            focus_handle: cx.focus_handle(),
            buffer: TextBuffer::new(mode),
            placeholder: placeholder.into(),
            key_context: "TextArea",
            colors,
            font_size,
            line_height,
            indent: "    ".to_owned(),
            font: gpui::font(crate::fonts::UI_FONT),
            last_bounds: None,
            is_selecting: false,
            generation: 0,
            scroll_handle: gpui::ScrollHandle::new(),
            vim: None,
            chrome: EditorChrome {
                indent_guides: multiline,
                ..EditorChrome::default()
            },
            live_preview: multiline,
            fold_options: FoldOptions::default(),
            folds: Folds::default(),
            foldables: Vec::new(),
            visible_lines: vec![0],
            contexts: vec![LineContext::default()],
            goal: None,
            layout_settled: true,
            widgets: Vec::new(),
            rows: editor_widgets::Rows::default(),
            theme: Theme::default(),
            embed_source: None,
        }
    }

    /// Returns the current content.
    #[must_use]
    pub fn content(&self) -> &str {
        self.buffer.content()
    }

    /// Returns the caret byte offset.
    #[must_use]
    pub fn cursor_offset(&self) -> usize {
        self.buffer.cursor()
    }

    /// Returns the input mode.
    #[must_use]
    pub const fn mode(&self) -> InputMode {
        self.buffer.mode
    }

    /// Returns the caret as a one-based line/column position.
    #[must_use]
    pub fn cursor_position(&self) -> CursorPosition {
        self.buffer.cursor_position()
    }

    /// Moves the caret to a one-based line/column position.
    pub fn set_cursor_position(&mut self, position: CursorPosition, cx: &mut Context<Self>) {
        self.buffer.set_cursor_position(position);
        cx.notify();
    }

    /// Returns the selection range in byte offsets.
    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        self.buffer.selection_range()
    }

    /// Returns whether the text area has focus.
    #[must_use]
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Swaps out and returns the current undo/redo history, leaving empty stacks.
    pub fn take_history(&mut self) -> TextAreaHistory {
        self.buffer.core.take_history()
    }

    /// Restores previously exported undo/redo history without modifying content.
    pub fn restore_history(&mut self, history: TextAreaHistory) {
        self.buffer.core.restore_history(history);
    }

    /// Replaces the content without emitting an event.
    ///
    /// Used when a tab is loaded; user-driven edits go through the action or IME
    /// handlers and do emit [`TextAreaEvent::Changed`].
    pub fn load_content(&mut self, content: impl Into<String>, cx: &mut Context<Self>) {
        self.load_content_with_generation(content, 0, cx);
    }

    /// Replaces content and tags subsequent change events with `generation`.
    pub fn load_content_with_generation(
        &mut self,
        content: impl Into<String>,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        self.generation = generation;
        let text = content.into();
        self.buffer.load_content(&text);
        if let Some(vim) = &mut self.vim {
            vim.reset();
        }
        self.refresh_folds();
        cx.notify();
    }

    /// Replaces the content programmatically and emits a change event.
    pub fn set_content(&mut self, content: impl Into<String>, cx: &mut Context<Self>) {
        let text = content.into();
        self.buffer.set_content(&text);
        self.emit_changed(cx);
        cx.notify();
    }

    /// Replaces the placeholder text.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Replaces the paint colors.
    pub fn set_colors(&mut self, colors: TextAreaColors, cx: &mut Context<Self>) {
        if self.colors != colors {
            self.colors = colors;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Replaces the theme Live Preview widgets are painted in.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.buffer.shaped_cache.invalidate_all();
            self.rows = editor_widgets::Rows::default();
            cx.notify();
        }
    }

    /// Hands Live Preview the vault resolver for image and note widgets.
    pub fn set_embed_source(
        &mut self,
        source: Option<Rc<dyn EmbedResolver>>,
        cx: &mut Context<Self>,
    ) {
        self.embed_source = source;
        self.rows = editor_widgets::Rows::default();
        cx.notify();
    }

    /// Replaces the body font size and line height.
    pub fn set_font_metrics(
        &mut self,
        font_size: Pixels,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        if self.font_size != font_size || self.line_height != line_height {
            self.font_size = font_size;
            self.line_height = line_height;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// The gutter, indentation-guide, and right-to-left toggles.
    #[must_use]
    pub const fn chrome(&self) -> EditorChrome {
        self.chrome
    }

    /// Replaces the editor chrome toggles.
    pub fn set_chrome(&mut self, chrome: EditorChrome, cx: &mut Context<Self>) {
        if self.chrome != chrome {
            self.chrome = chrome;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Whether Live Preview hides Markdown syntax away from the caret line.
    #[must_use]
    pub const fn live_preview_enabled(&self) -> bool {
        self.live_preview
    }

    /// Turns Live Preview on or off.
    pub fn set_live_preview(&mut self, setting: impl Into<Toggle>, cx: &mut Context<Self>) {
        let enabled = setting.into().is_on();
        if self.live_preview != enabled {
            self.live_preview = enabled;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// The heading and list folding toggles.
    #[must_use]
    pub const fn fold_options(&self) -> FoldOptions {
        self.fold_options
    }

    /// Replaces the heading and list folding toggles.
    pub fn set_fold_options(&mut self, options: FoldOptions, cx: &mut Context<Self>) {
        if self.fold_options != options {
            self.fold_options = options;
            self.refresh_folds();
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Toggles the fold starting on a zero-based buffer line.
    pub fn toggle_fold_at(&mut self, line: usize, cx: &mut Context<Self>) {
        if self.folds.toggle(&self.foldables, line) {
            self.rebuild_visible_lines();
            self.reveal_caret_row();
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Closes every foldable heading and list.
    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        self.folds.fold_all(&self.foldables);
        self.rebuild_visible_lines();
        self.reveal_caret_row();
        self.buffer.shaped_cache.invalidate_all();
        cx.notify();
    }

    /// Opens every fold.
    pub fn unfold_all(&mut self, cx: &mut Context<Self>) {
        self.folds.unfold_all();
        self.rebuild_visible_lines();
        self.buffer.shaped_cache.invalidate_all();
        cx.notify();
    }

    fn refresh_folds(&mut self) {
        self.contexts = if self.buffer.mode == InputMode::MultiLine {
            editor_preview::line_contexts(self.buffer.content())
        } else {
            Vec::new()
        };
        self.foldables = crate::editor_fold::foldables(self.buffer.content(), self.fold_options);
        self.folds.reconcile(&self.foldables);
        self.rebuild_visible_lines();
    }

    fn rebuild_visible_lines(&mut self) {
        let count = self.buffer.line_count();
        self.visible_lines = self.folds.visible_lines(&self.foldables, count);
        if self.visible_lines.is_empty() {
            self.visible_lines.push(0);
        }
        self.rows = editor_widgets::Rows::default();
    }

    /// The selection while it should reveal Markdown markers: as long as the
    /// editor has focus, or keeps a selection such as a search match.
    fn revealed_selection(&self, window: &Window) -> Option<Range<usize>> {
        let selection = self.selection_range();
        (self.is_focused(window) || !selection.is_empty()).then_some(selection)
    }

    fn line_key(&self, line: usize, revealed: Option<&Range<usize>>, folded: &[usize]) -> LineKey {
        let context = self.contexts.get(line).cloned().unwrap_or_default();
        let request = if !self.live_preview {
            PreviewRequest::Source
        } else if let Some(selection) = revealed {
            let (first, start) = self.buffer.line_column(selection.start);
            let (last, end) = self.buffer.line_column(selection.end);
            let in_block = context
                .block
                .is_some_and(|(from, to)| first <= to && last >= from);
            if (first..=last).contains(&line) {
                PreviewRequest::LiveActive {
                    start: if line == first { start } else { 0 },
                    end: if line == last {
                        end
                    } else {
                        self.buffer.line_str(line).len()
                    },
                }
            } else if in_block && context.kind.is_code() {
                PreviewRequest::LiveBlock
            } else {
                PreviewRequest::Live
            }
        } else {
            PreviewRequest::Live
        };
        LineKey {
            request,
            context,
            folded: if folded.binary_search(&line).is_ok() {
                FoldState::Folded
            } else {
                FoldState::Open
            },
            position: if line == 0 {
                LinePosition::First
            } else {
                LinePosition::Later
            },
        }
    }

    const fn base_metrics(&self) -> BaseMetrics {
        BaseMetrics {
            font_size: self.font_size,
            line_height: self.line_height,
        }
    }

    /// The width text wraps at inside a column of `width`.
    fn wrap_width(&self, width: Pixels) -> Option<Pixels> {
        (self.buffer.mode == InputMode::MultiLine).then_some(width)
    }

    /// The shaped form of `line`, from the cache when it is still current.
    fn shaped_line(
        &mut self,
        line: usize,
        key: LineKey,
        width: Pixels,
        window: &Window,
    ) -> Rc<EditorLine> {
        let width = self.wrap_width(width);
        if let Some(cached) = self.buffer.shaped_cache.get(line)
            && cached.matches(&key, width)
        {
            return Rc::clone(cached);
        }
        let shaped = Rc::new(EditorLine::shape(
            self.buffer.line_str(line),
            key,
            &ShapeContext {
                text_font: &self.font,
                base: self.base_metrics(),
                colors: &self.colors,
                theme: &self.theme,
                width,
            },
            window,
        ));
        self.buffer.shaped_cache.set(line, Rc::clone(&shaped));
        shaped
    }

    /// Rescans the buffer for Live Preview widgets and lays the visible rows
    /// out for `width`. Rows are rebuilt every frame: the selection decides
    /// which blocks are widgets, and every height depends on the width.
    fn rebuild_rows(&mut self, width: Pixels, window: &Window) {
        let revealed = self.revealed_selection(window);
        let active_line = if revealed.is_some() {
            self.buffer.line_column(self.buffer.cursor()).0
        } else {
            usize::MAX
        };
        self.widgets = if self.live_preview {
            editor_widgets::detect(self.buffer.content(), active_line)
        } else {
            Vec::new()
        };
        let folded = self.folds.folded_lines(&self.foldables);
        let base = self.base_metrics();
        let mut heights = vec![self.line_height; self.buffer.line_count()];
        let mut budget = MAX_MEASURED_LINES;
        let visible = std::mem::take(&mut self.visible_lines);
        let mut widgets = self
            .widgets
            .iter()
            .map(|widget| (widget.start, widget.end))
            .peekable();
        let mut plain = Vec::with_capacity(visible.len());
        for &line in &visible {
            while widgets.peek().is_some_and(|(_, end)| *end < line) {
                widgets.next();
            }
            if widgets.peek().is_none_or(|(start, _)| *start > line) {
                plain.push(line);
            }
        }
        drop(widgets);
        for line in plain {
            let key = self.line_key(line, revealed.as_ref(), &folded);
            let wrap = self.wrap_width(width);
            let current = self
                .buffer
                .shaped_cache
                .get(line)
                .filter(|cached| cached.matches(&key, wrap))
                .map(|cached| cached.height());
            let height = if let Some(height) = current {
                height
            } else {
                let source = self.buffer.line_str(line);
                let metrics = LineMetrics::of(source, &key, base);
                let guess = wrap.map_or(RowGuess::Exact(1), |width| metrics.guess(source, width));
                match guess {
                    RowGuess::Exact(rows) => metrics.height(rows),
                    RowGuess::Estimate(rows) if budget == 0 => metrics.height(rows),
                    RowGuess::Estimate(_) => {
                        budget = budget.saturating_sub(1);
                        self.shaped_line(line, key, width, window).height()
                    }
                }
            };
            if let Some(slot) = heights.get_mut(line) {
                *slot = height;
            }
        }
        self.visible_lines = visible;
        self.rows = editor_widgets::layout(
            &self.visible_lines,
            &self.widgets,
            &[],
            self.line_height,
            &|line| heights.get(line).copied().unwrap_or(base.line_height),
            width.max(px(1.0)),
            f32::from(self.font_size),
            &self.theme,
            self.embed_source.as_deref(),
        );
        self.layout_settled = budget > 0;
    }

    fn row_of_line(&self, line: usize) -> Option<usize> {
        if self.rows.rows.is_empty() {
            return self.visible_lines.binary_search(&line).ok();
        }
        self.rows.row_of_line(line)
    }

    fn visible_rows(&self) -> usize {
        if self.rows.rows.is_empty() {
            self.visible_lines.len()
        } else {
            self.rows.rows.len()
        }
        .max(1)
    }

    fn row_top(&self, row: usize) -> Pixels {
        self.rows.rows.get(row).map_or(px(0.0), |row| row.top)
    }

    fn row_height(&self, row: usize) -> Pixels {
        self.rows
            .rows
            .get(row)
            .map_or(self.line_height, |row| row.height)
    }

    fn row_covering(&self, line: usize) -> Option<usize> {
        if self.rows.rows.is_empty() {
            return self.visible_lines.binary_search(&line).ok();
        }
        self.rows.row_covering(line)
    }

    /// Opens the closed fold that hides the caret's line, if any.
    fn open_fold_over_caret(&mut self) {
        let line = self.buffer.line_column(self.buffer.cursor()).0;
        if self.visible_lines.binary_search(&line).is_ok() {
            return;
        }
        let covering = self
            .foldables
            .iter()
            .filter(|foldable| {
                foldable.line < line
                    && foldable.end >= line
                    && self.folds.is_folded(&self.foldables, foldable.line)
            })
            .max_by_key(|foldable| foldable.line)
            .map(|foldable| foldable.line);
        if let Some(line) = covering {
            self.folds.unfold(&self.foldables, line);
            self.rebuild_visible_lines();
        }
    }

    /// Moves the caret to the fold start when a closed fold swallowed it.
    fn reveal_caret_row(&mut self) {
        let line = self.buffer.line_column(self.buffer.cursor()).0;
        if self.row_of_line(line).is_some() {
            return;
        }
        let start = self
            .foldables
            .iter()
            .filter(|foldable| foldable.line < line && foldable.end >= line)
            .max_by_key(|foldable| foldable.line)
            .map(|foldable| foldable.line)
            .unwrap_or(line);
        self.buffer.collapse_to(self.buffer.line_start_for(start));
    }

    fn apply_vim_view(&mut self, view: painit_core::text::View, cx: &mut Context<Self>) {
        let line = self.buffer.line_column(self.buffer.cursor()).0;
        match view {
            painit_core::text::View::Center => {}
            painit_core::text::View::ToggleFold => self.toggle_fold_at(line, cx),
            painit_core::text::View::FoldAll => self.fold_all(cx),
            painit_core::text::View::UnfoldAll => self.unfold_all(cx),
        }
    }

    /// Replaces the string inserted by Tab in multi-line mode.
    pub fn set_indent(&mut self, indent: impl Into<String>, cx: &mut Context<Self>) {
        let indent = indent.into();
        if self.indent != indent {
            self.indent = indent;
            cx.notify();
        }
    }

    /// Overrides the key context used for action dispatch.
    pub fn set_key_context(&mut self, key_context: &'static str) {
        self.key_context = key_context;
    }

    /// Returns the key context.
    #[must_use]
    pub const fn key_context(&self) -> &'static str {
        self.key_context
    }

    /// Focuses the text area.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    /// Returns the scroll handle used by the editor container.
    #[must_use]
    pub const fn scroll_handle(&self) -> &gpui::ScrollHandle {
        &self.scroll_handle
    }

    /// Inserts text at the caret, replacing the selection.
    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let range = self.selection_range();
        self.replace_range(range, text, cx);
    }

    /// The indent style and width the current `indent` string implies.
    fn tab_settings(&self) -> (painit_core::text::IndentStyle, u8) {
        let width = u8::try_from(self.indent.chars().count().max(1)).unwrap_or(4);
        if self.indent.contains('\t') {
            (painit_core::text::IndentStyle::Tabs, width)
        } else {
            (painit_core::text::IndentStyle::Spaces, width)
        }
    }

    fn after_core_edit(&mut self, changed: EditOutcome, cx: &mut Context<Self>) {
        if changed == EditOutcome::Changed {
            self.buffer.shaped_cache.reset(self.buffer.line_count());
            self.buffer.marked_range = None;
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            self.emit_changed(cx);
        }
        cx.notify();
    }

    /// Toggles `marker` around every selection, as `editor:toggle-bold` does.
    pub fn toggle_format(&mut self, marker: &str, cx: &mut Context<Self>) {
        let changed = self.buffer.core.toggle_wrap(marker);
        self.after_core_edit(changed.into(), cx);
    }

    /// Toggles a coloured `==highlight==`, as the highlight commands do.
    pub fn toggle_highlight(
        &mut self,
        color: Option<painit_core::markdown::HighlightColor>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.buffer.core.toggle_wrap_colored("==", color);
        self.after_core_edit(changed.into(), cx);
    }

    /// Writes one of the link shapes around every selection.
    pub fn insert_link(&mut self, kind: painit_core::text::LinkSyntax, cx: &mut Context<Self>) {
        let changed = self.buffer.core.insert_link(kind);
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:toggle-checklist-status`.
    pub fn toggle_checklist(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.toggle_checklist();
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:cycle-list-checklist`.
    pub fn cycle_checklist(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.cycle_checklist();
        self.after_core_edit(changed.into(), cx);
    }

    /// Sets the selected lines' heading level; 0 removes the `#`s.
    pub fn set_heading(&mut self, level: u8, cx: &mut Context<Self>) {
        let changed = self.buffer.core.set_heading(level);
        self.after_core_edit(changed.into(), cx);
    }

    /// Toggles the bullet, ordered-list, or blockquote prefix.
    pub fn toggle_line_prefix(
        &mut self,
        kind: painit_core::text::LinePrefix,
        cx: &mut Context<Self>,
    ) {
        let changed = self.buffer.core.toggle_line_prefix(kind);
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:delete-paragraph`.
    pub fn delete_paragraph(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.delete_paragraph();
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:swap-line-up` or `-down`.
    pub fn swap_lines(
        &mut self,
        direction: painit_core::text::LineDirection,
        cx: &mut Context<Self>,
    ) {
        let changed = self.buffer.core.swap_lines(direction);
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:clear-formatting`.
    pub fn clear_formatting(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.clear_formatting();
        self.after_core_edit(changed.into(), cx);
    }

    /// `editor:insert-table`.
    pub fn insert_table(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.insert_table();
        self.after_core_edit(changed.into(), cx);
    }

    /// Runs one of Obsidian's table commands at the caret.
    pub fn table_command(
        &mut self,
        command: painit_core::text::TableCommand,
        cx: &mut Context<Self>,
    ) {
        let changed = self.buffer.core.table_command(command);
        self.after_core_edit(changed.into(), cx);
    }

    /// Whether a table command would change anything at the caret.
    #[must_use]
    pub fn table_command_applies(&self, command: painit_core::text::TableCommand) -> bool {
        self.buffer.core.table_command_applies(command)
    }

    /// Whether the caret is inside a pipe table.
    #[must_use]
    pub fn in_table(&self) -> bool {
        self.buffer.core.in_table()
    }

    /// Inserts a newline, continuing lists and quotes in multi-line mode.
    pub fn insert_smart_newline(&mut self, cx: &mut Context<Self>) {
        if self.buffer.mode == InputMode::SingleLine {
            cx.emit(TextAreaEvent::Submitted {
                content: self.buffer.content().to_owned(),
            });
            return;
        }
        let (_, tab_size) = self.tab_settings();
        let changed =
            if self.buffer.selection_range().is_empty() && self.buffer.core.extra.is_empty() {
                self.buffer
                    .core
                    .newline(tab_size, painit_core::text::SmartLists::Enabled)
            } else {
                let range = self.buffer.selection_range();
                self.buffer.replace_range(range, "\n", EditKind::Other) == EditOutcome::Changed
            };
        self.after_core_edit(changed.into(), cx);
    }

    /// Indents or outdents the selected lines with smart-list numbering.
    pub fn indent_lines(
        &mut self,
        direction: painit_core::text::IndentDirection,
        cx: &mut Context<Self>,
    ) {
        let (style, tab_size) = self.tab_settings();
        let changed = match direction {
            painit_core::text::IndentDirection::Indent => self.buffer.core.indent_with_unit(
                &self.indent,
                style,
                tab_size,
                painit_core::text::SmartLists::Enabled,
            ),
            painit_core::text::IndentDirection::Outdent => {
                self.buffer
                    .core
                    .outdent(style, tab_size, painit_core::text::SmartLists::Enabled)
            }
        };
        self.after_core_edit(changed.into(), cx);
    }

    /// Turns the Vim key state machine on or off.
    pub fn set_vim_enabled(&mut self, setting: impl Into<Toggle>, cx: &mut Context<Self>) {
        if setting.into().is_on() {
            let (style, tab_size) = self.tab_settings();
            let mut vim = painit_core::text::Vim::new();
            vim.indent = style;
            vim.tab_size = tab_size;
            self.vim = Some(vim);
        } else {
            self.vim = None;
        }
        cx.notify();
    }

    /// Whether Vim key bindings are active.
    #[must_use]
    pub const fn vim_enabled(&self) -> bool {
        self.vim.is_some()
    }

    /// The current Vim mode, when Vim is on.
    #[must_use]
    pub fn vim_mode(&self) -> Option<painit_core::text::Mode> {
        self.vim.as_ref().map(painit_core::text::Vim::mode)
    }

    /// Adds a caret on the next line at the same column.
    pub fn add_cursor_below(&mut self, cx: &mut Context<Self>) {
        self.add_extra_cursor(1, cx);
    }

    /// Adds a caret on the previous line at the same column.
    pub fn add_cursor_above(&mut self, cx: &mut Context<Self>) {
        self.add_extra_cursor(-1, cx);
    }

    fn add_extra_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        let primary = self.buffer.core.cursor_at(self.buffer.core.head);
        let target_line = primary.line.saturating_add_signed(delta);
        if target_line == primary.line || target_line >= self.buffer.line_count() {
            return;
        }
        let start = self.buffer.core.line_range(target_line).start;
        let column = self.buffer.core.clamp_col(target_line, primary.col);
        let offset = start.saturating_add(column);
        let mut cursors = self.buffer.core.cursors();
        cursors.sels.push(painit_core::text::Sel::at(offset));
        self.buffer.core.set_cursors(&cursors);
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    /// Drops every caret but the primary one.
    pub fn clear_extra_cursors(&mut self, cx: &mut Context<Self>) {
        self.buffer.core.collapse_cursors();
        cx.notify();
    }

    /// How many carets the editor has.
    #[must_use]
    pub fn cursor_count(&self) -> usize {
        self.buffer.core.cursor_count()
    }

    fn vim_key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(vim) = self.vim.as_mut() else {
            return false;
        };
        let Some(key) = vim_key(event) else {
            return false;
        };
        let mut host = VimClipboard {
            read: cx.read_from_clipboard().and_then(|item| item.text()),
            write: None,
        };
        let outcome = vim.key(&mut self.buffer.core, key, &mut host);
        if let Some(text) = host.write {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        if outcome.handled {
            if let Some(view) = outcome.view {
                self.apply_vim_view(view, cx);
            }
            if outcome.edited {
                self.buffer.shaped_cache.reset(self.buffer.line_count());
                self.buffer.marked_range = None;
                self.buffer.reveal = RevealRequest::EnsureCaretVisible;
                self.emit_changed(cx);
            }
            cx.notify();
            cx.stop_propagation();
            true
        } else {
            false
        }
    }

    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.mode == InputMode::MultiLine
            && event.keystroke.key == "tab"
            && event.keystroke.modifiers.shift
        {
            self.indent_lines(painit_core::text::IndentDirection::Outdent, cx);
            cx.stop_propagation();
            return;
        }
        self.vim_key_down(event, cx);
    }

    /// Selects the next occurrence of `needle` at or after the caret.
    pub fn select_next_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        let matches = find_all(self.buffer.content(), needle);
        if matches.is_empty() {
            return None;
        }
        let next = matches
            .iter()
            .position(|range| range.start >= self.selection_range().end)
            .unwrap_or(0);
        let range = matches.get(next)?.clone();
        self.set_selection(range.start, range.end, cx);
        Some(next)
    }

    /// Selects the previous occurrence of `needle` before the caret.
    pub fn select_previous_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        let matches = find_all(self.buffer.content(), needle);
        if matches.is_empty() {
            return None;
        }
        let index = matches
            .iter()
            .rposition(|range| range.end <= self.selection_range().start)
            .unwrap_or_else(|| matches.len().saturating_sub(1));
        let range = matches.get(index)?.clone();
        self.set_selection(range.start, range.end, cx);
        Some(index)
    }

    /// Replaces the current selection.
    pub fn replace_selection(&mut self, replacement: &str, cx: &mut Context<Self>) {
        let range = self.selection_range();
        self.replace_range(range, replacement, cx);
    }

    /// Replaces every occurrence of `needle` and returns the replacement count.
    pub fn replace_all(
        &mut self,
        needle: &str,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> usize {
        let count = self.buffer.replace_all(needle, replacement);
        if count > 0 {
            self.emit_changed(cx);
            cx.notify();
        }
        count
    }

    /// Replaces an explicit byte range programmatically.
    pub fn replace_text_at(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.replace_range(range, text, cx);
    }

    /// Selects an explicit byte range.
    pub fn set_selection(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.buffer
            .set_anchor_offset(self.buffer.floor_boundary(start));
        self.buffer
            .set_cursor_offset(self.buffer.floor_boundary(end));
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn emit_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_folds();
        cx.emit(TextAreaEvent::Changed {
            generation: self.generation,
        });
    }

    /// Finalizes an open IME composition as at most one undo/change step.
    pub fn commit_preedit(&mut self, cx: &mut Context<Self>) {
        if self.buffer.preedit.is_some() {
            if self.buffer.finalize_preedit() == EditOutcome::Changed {
                self.emit_changed(cx);
            }
            cx.notify();
        }
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.replace_range_with_kind(range, text, EditKind::Other, cx);
    }

    fn replace_range_with_kind(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.replace_range(range, text, kind) == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn move_horizontal(
        &mut self,
        direction: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        let target = if direction == HorizontalDirection::Left {
            self.buffer.previous_boundary(self.buffer.cursor())
        } else {
            self.buffer.next_boundary(self.buffer.cursor())
        };
        self.buffer.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.buffer.set_anchor_offset(target);
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_vertical(
        &mut self,
        direction: VerticalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        match self.buffer.mode {
            InputMode::SingleLine => {
                let target = if direction == VerticalDirection::Up {
                    0
                } else {
                    self.buffer.content().len()
                };
                self.buffer.set_cursor_offset(target);
                if selection == SelectionMode::Move {
                    self.buffer.set_anchor_offset(target);
                }
            }
            InputMode::MultiLine => {
                if let Some((target, x)) = self.visual_vertical_target(direction) {
                    self.buffer.set_cursor_offset(target);
                    if selection == SelectionMode::Move {
                        self.buffer.set_anchor_offset(self.buffer.cursor());
                    }
                    self.goal = Some((self.buffer.cursor(), x));
                    self.buffer.reveal = RevealRequest::EnsureCaretVisible;
                    cx.notify();
                    return;
                }
                let (line, column) = self.buffer.line_column(self.buffer.cursor());
                let target_line = if direction == VerticalDirection::Up {
                    line.saturating_sub(1)
                } else {
                    line.saturating_add(1)
                        .min(self.buffer.line_count().saturating_sub(1))
                };
                let start = self.buffer.line_start_for(target_line);
                let (_, end) = self.buffer.line_bounds(start);
                let target = start.saturating_add(column).min(end);
                self.buffer
                    .set_cursor_offset(self.buffer.floor_boundary(target));
                if selection == SelectionMode::Move {
                    self.buffer.set_anchor_offset(self.buffer.cursor());
                }
            }
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    /// The offset one visual row away from the caret, and the pixel column
    /// the movement keeps. `None` when the rows around it are not laid out.
    fn visual_vertical_target(&self, direction: VerticalDirection) -> Option<(usize, Pixels)> {
        let cursor = self.buffer.cursor();
        let (line, column) = self.buffer.line_column(cursor);
        let shaped = self.buffer.shaped_cache.get(line)?;
        let x = self
            .goal
            .filter(|(offset, _)| *offset == cursor)
            .map_or_else(|| shaped.point_of_source(column).x, |(_, x)| x);
        let visual = shaped.row_of_source(column);
        let within = match direction {
            VerticalDirection::Up => visual.checked_sub(1),
            VerticalDirection::Down => Some(visual + 1).filter(|row| *row < shaped.row_count()),
        };
        if let Some(visual) = within {
            let start = self.buffer.line_start_for(line);
            return Some((start + shaped.source_at_row(visual, x), x));
        }
        let row = self.row_of_line(line)?;
        let row = match direction {
            VerticalDirection::Up => row.checked_sub(1)?,
            VerticalDirection::Down => row + 1,
        };
        let row = self.rows.rows.get(row)?;
        if let Some(widget) = row.widget.and_then(|widget| self.widgets.get(widget)) {
            // Stepping onto a widget opens its source at the near edge.
            let edge = match direction {
                VerticalDirection::Up => widget.end,
                VerticalDirection::Down => widget.start,
            };
            return Some((self.buffer.line_start_for(edge), x));
        }
        let target = self.buffer.shaped_cache.get(row.line)?;
        let visual = match direction {
            VerticalDirection::Up => target.row_count().saturating_sub(1),
            VerticalDirection::Down => 0,
        };
        let start = self.buffer.line_start_for(row.line);
        Some((start + target.source_at_row(visual, x), x))
    }

    /// First and last offset of the visual row the caret is on.
    fn visual_row_ends(&self) -> (usize, usize) {
        let (line, column) = self.buffer.line_column(self.buffer.cursor());
        let bounds = self.buffer.line_bounds(self.buffer.cursor());
        self.buffer
            .shaped_cache
            .get(line)
            .filter(|shaped| shaped.row_count() > 1)
            .map_or(bounds, |shaped| {
                let (start, end) = shaped.row_ends(shaped.row_of_source(column));
                (bounds.0 + start, (bounds.0 + end).min(bounds.1))
            })
    }

    fn move_home(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.buffer.mode {
            InputMode::SingleLine => 0,
            InputMode::MultiLine => self.visual_row_ends().0,
        };
        self.buffer.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.buffer.set_anchor_offset(target);
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_end(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.buffer.mode {
            InputMode::SingleLine => self.buffer.content().len(),
            InputMode::MultiLine => self.visual_row_ends().1,
        };
        self.buffer.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.buffer.set_anchor_offset(target);
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let start = self.buffer.previous_boundary(range.start);
            self.replace_range_with_kind(start..range.start, "", EditKind::Backspace, cx);
        } else {
            self.replace_range(range, "", cx);
        }
    }

    fn delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let end = self.buffer.next_boundary(range.end);
            self.replace_range_with_kind(range.end..end, "", EditKind::Delete, cx);
        } else {
            self.replace_range(range, "", cx);
        }
    }

    fn move_left(&mut self, _: &MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(HorizontalDirection::Left, SelectionMode::Move, cx);
    }

    fn move_right(&mut self, _: &MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(HorizontalDirection::Right, SelectionMode::Move, cx);
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(VerticalDirection::Up, SelectionMode::Move, cx);
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(VerticalDirection::Down, SelectionMode::Move, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(HorizontalDirection::Left, SelectionMode::Extend, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_horizontal(HorizontalDirection::Right, SelectionMode::Extend, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(VerticalDirection::Up, SelectionMode::Extend, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(VerticalDirection::Down, SelectionMode::Extend, cx);
    }

    /// Selects all text in the input so typing replaces the current value.
    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.buffer.set_anchor_offset(0);
        self.buffer.set_cursor_offset(self.buffer.content().len());
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn home(&mut self, _: &Home, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_home(SelectionMode::Move, cx);
    }

    fn end(&mut self, _: &End, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_end(SelectionMode::Move, cx);
    }

    fn insert_newline(&mut self, _: &InsertNewline, _window: &mut Window, cx: &mut Context<Self>) {
        match self.buffer.mode {
            InputMode::SingleLine => cx.emit(TextAreaEvent::Submitted {
                content: self.buffer.content().to_owned(),
            }),
            InputMode::MultiLine => self.insert_smart_newline(cx),
        }
    }

    fn insert_tab(&mut self, _: &InsertTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.mode == InputMode::MultiLine {
            self.indent_lines(painit_core::text::IndentDirection::Indent, cx);
        }
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let range = self.selection_range();
            self.replace_range(range, &text, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self.buffer.content().get(range) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self
            .buffer
            .content()
            .get(range.clone())
            .map(ToOwned::to_owned)
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
            self.replace_range(range, "", cx);
        }
    }

    fn undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.undo() == EditOutcome::Changed {
            self.emit_changed(cx);
            cx.notify();
        }
    }

    fn redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.redo() == EditOutcome::Changed {
            self.emit_changed(cx);
            cx.notify();
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        if self.chrome.line_numbers
            && let Some(bounds) = self.last_bounds
        {
            let gutter = px(editor_preview::GUTTER_WIDTH);
            let in_gutter = if self.chrome.right_to_left {
                event.position.x >= bounds.right() - gutter
            } else {
                event.position.x <= bounds.left() + gutter
            };
            if in_gutter {
                let row = self
                    .rows
                    .row_at((event.position.y - bounds.top()).max(px(0.0)));
                let line = row
                    .and_then(|row| self.rows.rows.get(row))
                    .map_or(0, |row| row.line);
                self.toggle_fold_at(line, cx);
                return;
            }
        }
        if let Some(target) = event
            .modifiers
            .secondary(cx)
            .then(|| self.hit_line(event.position, EditorLine::link_at))
            .flatten()
        {
            let target = target.to_owned();
            cx.emit(TextAreaEvent::LinkActivated { target });
            return;
        }
        if let Some(state) = self.task_state_at(event.position) {
            self.toggle_task(state, cx);
            return;
        }
        self.is_selecting = true;
        let offset = self.offset_for_position(event.position);
        self.buffer.set_cursor_offset(offset);
        if !event.modifiers.shift {
            self.buffer.set_anchor_offset(offset);
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.buffer
                .set_cursor_offset(self.offset_for_position(event.position));
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
        }
    }

    /// Asks the shaped line under a window position about that point.
    fn hit_line<'a, T>(
        &'a self,
        position: Point<Pixels>,
        ask: impl FnOnce(&'a EditorLine, Point<Pixels>) -> Option<T>,
    ) -> Option<T> {
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let row = self.rows.rows.get(row).filter(|row| row.widget.is_none())?;
        let line = self.buffer.shaped_cache.get(row.line)?;
        ask(line, line_point(line, row, position, self.chrome, bounds))
    }

    /// The source offset of the state character of the checkbox at `position`.
    fn task_state_at(&self, position: Point<Pixels>) -> Option<usize> {
        let task = self.hit_line(position, EditorLine::task_at)?;
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let row = self.rows.rows.get(row)?;
        Some(self.buffer.line_start_for(row.line) + task.state)
    }

    /// Flips `[ ]` and `[x]` without moving the caret.
    fn toggle_task(&mut self, state: usize, cx: &mut Context<Self>) {
        let next = match self.buffer.content().get(state..state + 1) {
            Some(" ") => "x",
            Some("x" | "X") => " ",
            _ => return,
        };
        let (anchor, cursor) = (self.buffer.anchor(), self.buffer.cursor());
        self.replace_range(state..state + 1, next, cx);
        self.buffer.set_cursor_offset(cursor);
        self.buffer.set_anchor_offset(anchor);
        self.buffer.reveal = RevealRequest::None;
    }

    fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return self.buffer.content().len();
        };
        if self.buffer.content().is_empty() {
            return 0;
        }
        if position.y < bounds.top() {
            return 0;
        }
        let relative_y = position.y - bounds.top();
        let Some(row) = self
            .rows
            .row_at(relative_y)
            .and_then(|row| self.rows.rows.get(row))
        else {
            return self.buffer.content().len();
        };
        let line_index = row.line;
        let line_start = self.buffer.line_start_for(line_index);
        if row.widget.is_some() {
            return line_start;
        }
        let Some(line) = self.buffer.shaped_cache.get(line_index) else {
            // Off-screen lines are shaped lazily; fall back to the line start
            // instead of the end of the document when one is not cached yet.
            return line_start;
        };
        let column = line.source_at(line_point(line, row, position, self.chrome, bounds));
        self.buffer
            .floor_boundary(line_start.saturating_add(column))
    }
}

impl Focusable for TextArea {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        actual_range.replace(self.buffer.range_to_utf16(&range));
        self.buffer.content().get(range).map(ToOwned::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_to_utf16(&self.selection_range()),
            reversed: self.buffer.cursor() < self.buffer.anchor(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer
            .marked_range
            .as_ref()
            .map(|range| self.buffer.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.preedit.is_some() {
            if self.buffer.finalize_preedit() == EditOutcome::Changed {
                self.emit_changed(cx);
            }
            cx.notify();
        } else {
            self.buffer.marked_range = None;
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .buffer
            .replace_text_in_range(range_utf16.as_ref(), new_text)
            == EditOutcome::Changed
        {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.replace_and_mark_text_in_range(
            range_utf16.as_ref(),
            new_text,
            new_selected_range_utf16.as_ref(),
        );
        // Composition stays private: no undo entry and no Changed event until
        // `unmark_text`, `replace_text_in_range`, or `commit_preedit` finalizes.
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        let (start_line, start_column) = self.buffer.line_column(range.start);
        let (end_line, end_column) = self.buffer.line_column(range.end);
        let start_layout = self.buffer.shaped_cache.get(start_line)?;
        let end_layout = self.buffer.shaped_cache.get(end_line)?;
        let start_row = self.row_covering(start_line)?;
        let end_row = self.row_covering(end_line)?;
        let start = start_layout.point_of_source(start_column);
        let end = end_layout.point_of_source(end_column);
        Some(Bounds::from_corners(
            point(
                line_origin_x(start_layout, self.chrome, bounds) + start.x,
                bounds.top() + self.row_top(start_row) + start.y,
            ),
            point(
                line_origin_x(end_layout, self.chrome, bounds) + end.x,
                bounds.top() + self.row_top(end_row) + end.y + end_layout.metrics.line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let relative_y = point.y - bounds.top();
        let row = self.rows.row_at(relative_y)?;
        let row = self.rows.rows.get(row)?;
        let line_index = row.line;
        let line_start = self.buffer.line_start_for(line_index);
        if row.widget.is_some() {
            return Some(
                self.buffer
                    .offset_to_utf16(self.buffer.floor_boundary(line_start)),
            );
        }
        let line = self.buffer.shaped_cache.get(line_index)?;
        let column = line.source_at(line_point(line, row, point, self.chrome, bounds));
        Some(
            self.buffer.offset_to_utf16(
                self.buffer
                    .floor_boundary(line_start.saturating_add(column)),
            ),
        )
    }
}

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self
            .last_bounds
            .map_or(px(800.0), |bounds| content_width(bounds, self.chrome));
        self.rebuild_rows(width, window);
        let single_line = self.buffer.mode == InputMode::SingleLine;
        let mut root = div()
            .id(self.key_context)
            .key_context(self.key_context)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .cursor(CursorStyle::IBeam)
            .when(!single_line, |root| root.bg(self.colors.background))
            .when(single_line, |root| {
                root.w_full()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .px(px(2.0))
                    .py(px(1.0))
            })
            .text_color(self.colors.foreground)
            .font(self.font.clone())
            .text_size(self.font_size)
            .line_height(self.line_height)
            .relative()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::insert_newline))
            .on_action(cx.listener(Self::insert_tab))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextAreaElement { input: cx.entity() });
        let gutter = if self.chrome.line_numbers && !self.chrome.right_to_left {
            px(editor_preview::GUTTER_WIDTH)
        } else {
            px(0.0)
        };
        for (index, widget) in self.widgets.iter().enumerate() {
            let Some(row) = self
                .rows
                .rows
                .iter()
                .find(|row| row.widget == Some(index))
                .copied()
            else {
                continue;
            };
            let element = widget.element(
                &self.theme,
                f32::from(self.font_size),
                self.embed_source.as_ref(),
            );
            root = root.child(
                div()
                    .absolute()
                    .top(row.top)
                    .left(px(0.0))
                    .right(px(0.0))
                    .pl(gutter)
                    .pr(px(8.0))
                    .h(row.height)
                    .overflow_hidden()
                    .child(element),
            );
        }
        root
    }
}

/// Returns every non-overlapping match of `needle` in `content`.
#[must_use]
pub fn find_all(content: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    content
        .match_indices(needle)
        .take(MAX_FIND_MATCHES)
        .map(|(start, matched)| start..start.saturating_add(matched.len()))
        .collect()
}

/// The editor's custom-painted rows and the widget children above them.
struct TextAreaElement {
    input: Entity<TextArea>,
}

struct TextAreaPrepaint {
    rows: Vec<editor_widgets::Row>,
    lines: Vec<Option<Rc<EditorLine>>>,
    placeholder_line: Option<gpui::ShapedLine>,
    gutter_lines: Vec<gpui::ShapedLine>,
    /// Code blocks, quote bars, and rules, below everything else.
    block_quads: Vec<PaintQuad>,
    /// Selections, between the run backgrounds and the glyphs.
    selection_quads: Vec<PaintQuad>,
    /// Carets and indentation guides, above the glyphs.
    quads: Vec<PaintQuad>,
    checkboxes: Vec<(Bounds<Pixels>, CheckState)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckState {
    Open,
    Done,
}

impl Element for TextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = TextAreaPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let height = if input.rows.rows.is_empty() {
            input.line_height * input.visible_rows()
        } else {
            input.rows.height
        };
        style.size.height = height.max(input.line_height).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.input
            .update(cx, |input, _cx| input.open_fold_over_caret());
        let width = content_width(bounds, self.input.read(cx).chrome);
        let previous_height = self.input.read(cx).rows.height;
        self.input
            .update(cx, |input, _cx| input.rebuild_rows(width, window));
        let height = self.input.read(cx).rows.height;
        if (height - previous_height).abs() > px(0.5) || !self.input.read(cx).layout_settled {
            // The element was laid out with the previous frame's heights; ask
            // for one more frame at the settled height.
            window.request_animation_frame();
        }
        let (rows, visible, lines) = self.input.update(cx, |input, _cx| {
            let rows = input.rows.clone();
            let visible = visible_row_range(bounds, &rows, window);
            let revealed = input.revealed_selection(window);
            let folded = input.folds.folded_lines(&input.foldables);
            let lines: Vec<Option<Rc<EditorLine>>> = rows
                .rows
                .get(visible.clone())
                .unwrap_or_default()
                .iter()
                .map(|row| {
                    row.widget.is_none().then(|| {
                        let key = input.line_key(row.line, revealed.as_ref(), &folded);
                        input.shaped_line(row.line, key, width, window)
                    })
                })
                .collect();
            (rows, visible, lines)
        });
        let input = self.input.read(cx);
        let font = input.font.clone();

        let mut gutter_lines = Vec::new();
        if input.chrome.line_numbers {
            let number_size = input.font_size * 0.75;
            let run = TextRun {
                len: 0,
                font: font.clone(),
                color: input.theme.outline,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            for row_index in visible.clone() {
                let Some(row) = rows.rows.get(row_index) else {
                    continue;
                };
                let number = format!("{}", row.line.saturating_add(1));
                let mut run = run.clone();
                run.len = number.len();
                gutter_lines.push(window.text_system().shape_line(
                    SharedString::from(number),
                    number_size,
                    &[run],
                    None,
                ));
            }
        }

        let placeholder_line = if input.buffer.content().is_empty()
            && !input.placeholder.is_empty()
            && visible.start == 0
        {
            let run = TextRun {
                len: input.placeholder.len(),
                font,
                color: input.colors.faint,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(window.text_system().shape_line(
                input.placeholder.clone(),
                input.font_size,
                &[run],
                None,
            ))
        } else {
            None
        };

        let view = LineView {
            rows: rows.rows.get(visible.clone()).unwrap_or_default(),
            lines: &lines,
            bounds,
        };
        let (block_quads, checkboxes) = block_decorations(input, &view);
        let selection_quads = selection_quads(input, &view);
        let quads = overlay_quads(input, &view, window);

        if input.buffer.reveal == RevealRequest::EnsureCaretVisible {
            reveal_caret_in_viewport(input, bounds, window);
            self.input
                .update(cx, |input, _cx| input.buffer.reveal = RevealRequest::None);
        }

        TextAreaPrepaint {
            rows: rows.rows.get(visible.clone()).unwrap_or_default().to_vec(),
            lines,
            placeholder_line,
            gutter_lines,
            block_quads,
            selection_quads,
            quads,
            checkboxes,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        let chrome = self.input.read(cx).chrome;
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        paint_placeholder(
            prepaint.placeholder_line.as_ref(),
            &prepaint.rows,
            bounds,
            chrome,
            window,
            cx,
        );
        for quad in prepaint.block_quads.drain(..) {
            window.paint_quad(quad);
        }
        let view = LineView {
            rows: &prepaint.rows,
            lines: &prepaint.lines,
            bounds,
        };
        for (line, row) in view.lines() {
            line.paint_backgrounds(view.origin(line, row, chrome), window, cx);
        }
        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }
        for (line, row) in view.lines() {
            line.paint_text(view.origin(line, row, chrome), window, cx);
        }
        let theme = self.input.read(cx).theme;
        for (bounds, state) in prepaint.checkboxes.drain(..) {
            paint_checkbox(bounds, state, &theme, window, cx);
        }
        if chrome.line_numbers {
            paint_gutter_numbers(
                &prepaint.gutter_lines,
                &prepaint.rows,
                bounds,
                chrome,
                window,
                cx,
            );
        }
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        self.input
            .update(cx, |input, _cx| input.last_bounds = Some(bounds));
    }
}

fn paint_placeholder(
    placeholder: Option<&gpui::ShapedLine>,
    rows: &[editor_widgets::Row],
    bounds: Bounds<Pixels>,
    chrome: EditorChrome,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(placeholder) = placeholder else {
        return;
    };
    let Some(first_row) = rows.first() else {
        return;
    };
    let origin = point(text_left(bounds, chrome), bounds.top() + first_row.top);
    if let Err(error) = placeholder.paint(
        origin,
        first_row.height,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    ) {
        tracing::warn!(%error, "failed to paint placeholder");
    }
}

fn paint_gutter_numbers(
    gutter_lines: &[gpui::ShapedLine],
    rows: &[editor_widgets::Row],
    bounds: Bounds<Pixels>,
    chrome: EditorChrome,
    window: &mut Window,
    cx: &mut App,
) {
    for (offset, number) in gutter_lines.iter().enumerate() {
        let Some(row) = rows.get(offset) else {
            continue;
        };
        let gutter_left = if chrome.right_to_left {
            bounds.right() - px(editor_preview::GUTTER_WIDTH)
        } else {
            bounds.left()
        };
        let x = gutter_left + px(editor_preview::GUTTER_WIDTH) - px(6.0) - number.width;
        let origin = point(x, bounds.top() + row.top);
        if let Err(error) =
            number.paint(origin, row.height, gpui::TextAlign::Left, None, window, cx)
        {
            tracing::warn!(%error, "failed to paint line number");
        }
    }
}

/// The lines on screen with the rows they are painted in.
struct LineView<'a> {
    rows: &'a [editor_widgets::Row],
    lines: &'a [Option<Rc<EditorLine>>],
    bounds: Bounds<Pixels>,
}

impl<'a> LineView<'a> {
    /// Every row that shows a source line rather than a widget.
    fn lines(&self) -> impl Iterator<Item = (&'a EditorLine, &'a editor_widgets::Row)> + use<'a> {
        self.lines
            .iter()
            .zip(self.rows)
            .filter_map(|(line, row)| Some((line.as_deref()?, row)))
    }

    /// Where the line's own coordinates start in the window.
    fn origin(
        &self,
        line: &EditorLine,
        row: &editor_widgets::Row,
        chrome: EditorChrome,
    ) -> Point<Pixels> {
        point(
            line_origin_x(line, chrome, self.bounds),
            self.bounds.top() + row.top,
        )
    }
}

/// Code block panels, quote bars, rules, and the checkboxes of task items.
fn block_decorations(
    input: &TextArea,
    view: &LineView<'_>,
) -> (Vec<PaintQuad>, Vec<(Bounds<Pixels>, CheckState)>) {
    let mut quads = Vec::new();
    let mut checkboxes = Vec::new();
    let theme = &input.theme;
    let left = text_left(view.bounds, input.chrome);
    let width = content_width(view.bounds, input.chrome);
    for (line, row) in view.lines() {
        let origin = view.origin(line, row, input.chrome);
        let context = &line.key.context;
        if context.kind.is_code() && input.live_preview {
            let (first, last) = context.block.unwrap_or((row.line, row.line));
            let radius = |edge: usize| {
                if row.line == edge {
                    px(crate::theme::RADIUS_M)
                } else {
                    px(0.0)
                }
            };
            quads.push(
                fill(
                    Bounds::new(point(left, origin.y), size(width, row.height)),
                    theme.surface_lowest,
                )
                .corner_radii(Corners {
                    top_left: radius(first),
                    top_right: radius(first),
                    bottom_left: radius(last),
                    bottom_right: radius(last),
                }),
            );
        }
        for depth in 0..line.preview.quote_depth {
            let x = origin.x + line.metrics.font_size * depth + px(1.0);
            quads.push(fill(
                Bounds::new(point(x, origin.y), size(px(3.0), row.height)),
                theme.accent.opacity(0.7),
            ));
        }
        if line.preview.rule {
            quads.push(fill(
                Bounds::new(
                    point(left, origin.y + row.height * 0.5),
                    size(width, px(1.0)),
                ),
                theme.border,
            ));
        }
        if let (Some(task), Some((start, end, top))) = (line.preview.task, line.task_span()) {
            let side = line.metrics.font_size.min(end - start).max(px(8.0));
            let inset = (line.metrics.line_height - side) * 0.5;
            checkboxes.push((
                Bounds::new(
                    point(
                        origin.x + start + (end - start - side) * 0.5,
                        origin.y + top + inset,
                    ),
                    size(side, side),
                ),
                if task.checked {
                    CheckState::Done
                } else {
                    CheckState::Open
                },
            ));
        }
    }
    (quads, checkboxes)
}

fn paint_checkbox(
    bounds: Bounds<Pixels>,
    state: CheckState,
    theme: &Theme,
    window: &mut Window,
    cx: &App,
) {
    let (background, border) = match state {
        CheckState::Open => (gpui::transparent_black(), theme.outline),
        CheckState::Done => (theme.accent, theme.accent),
    };
    window.paint_quad(quad(
        bounds,
        px(crate::theme::RADIUS_S),
        background,
        px(1.5),
        border,
        BorderStyle::Solid,
    ));
    if state == CheckState::Done
        && let Err(error) = window.paint_svg(
            bounds,
            SharedString::new_static(IconName::Check.path()),
            None,
            TransformationMatrix::unit(),
            theme.background,
            cx,
        )
    {
        tracing::warn!(%error, "failed to paint a checkbox");
    }
}

/// One strip per visual row of every selection.
fn selection_quads(input: &TextArea, view: &LineView<'_>) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    for selection in input
        .buffer
        .core
        .cursors()
        .sels
        .iter()
        .map(painit_core::text::Sel::range)
    {
        if selection.is_empty() {
            continue;
        }
        let (start_line, start_column) = input.buffer.line_column(selection.start);
        let (end_line, end_column) = input.buffer.line_column(selection.end);
        for (line, row) in view.lines() {
            if !(start_line..=end_line).contains(&row.line) {
                continue;
            }
            let start = if row.line == start_line {
                start_column
            } else {
                0
            };
            let length = input.buffer.line_str(row.line).len();
            let end = if row.line == end_line {
                end_column
            } else {
                length
            };
            let origin = view.origin(line, row, input.chrome);
            let mut strips = line.selection_strips(start..end);
            if row.line < end_line {
                // The selected line break shows as a sliver after the text.
                let caret = line.point_of_source(length);
                strips.push((caret.x, caret.y, caret.x + px(6.0)));
            }
            for (left, top, right) in strips {
                quads.push(fill(
                    Bounds::new(
                        point(origin.x + left, origin.y + top),
                        size(right - left, line.metrics.line_height),
                    ),
                    input.colors.selection,
                ));
            }
        }
    }
    quads
}

/// Carets and indentation guides.
fn overlay_quads(input: &TextArea, view: &LineView<'_>, window: &Window) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    if input.focus_handle.is_focused(window) {
        for selection in &input.buffer.core.cursors().sels {
            let (caret_line, column) = input.buffer.line_column(selection.head);
            if let Some((line, row)) = view.lines().find(|(_, row)| row.line == caret_line) {
                let caret = view.origin(line, row, input.chrome) + line.point_of_source(column);
                quads.push(fill(
                    Bounds::new(caret, size(px(2.0), line.metrics.line_height)),
                    input.colors.cursor,
                ));
            }
        }
    }

    if input.chrome.indent_guides {
        let tab_size = input.indent.chars().count().max(1);
        let guide_color = input.theme.outline.opacity(0.35);
        for (line, row) in view.lines() {
            let raw = input.buffer.line_str(row.line);
            let indent = indent_columns(raw, tab_size);
            if line.key.context.kind != LineKind::Text || indent == 0 || raw.trim().is_empty() {
                continue;
            }
            let origin = view.origin(line, row, input.chrome);
            let offset = line.metrics.font_size * 0.25;
            for unit in (0..indent).step_by(tab_size) {
                let x = origin.x + line.point_of_source(unit.min(raw.len())).x + offset;
                quads.push(fill(
                    Bounds::new(point(x, origin.y), size(px(1.0), row.height)),
                    guide_color,
                ));
            }
        }
    }

    quads
}

fn text_left(bounds: Bounds<Pixels>, chrome: EditorChrome) -> Pixels {
    if chrome.line_numbers && !chrome.right_to_left {
        bounds.left() + px(editor_preview::GUTTER_WIDTH)
    } else {
        bounds.left()
    }
}

/// The width a row's text or widget may use inside `bounds`.
fn content_width(bounds: Bounds<Pixels>, chrome: EditorChrome) -> Pixels {
    let gutter = if chrome.line_numbers {
        px(editor_preview::GUTTER_WIDTH)
    } else {
        px(0.0)
    };
    (bounds.size.width - gutter - px(8.0)).max(px(1.0))
}

/// A window position relative to the line painted in `row`.
fn line_point(
    line: &EditorLine,
    row: &editor_widgets::Row,
    position: Point<Pixels>,
    chrome: EditorChrome,
    bounds: Bounds<Pixels>,
) -> Point<Pixels> {
    point(
        position.x - line_origin_x(line, chrome, bounds),
        position.y - bounds.top() - row.top,
    )
}

fn line_origin_x(line: &EditorLine, chrome: EditorChrome, bounds: Bounds<Pixels>) -> Pixels {
    let left = text_left(bounds, chrome);
    if line.rtl {
        let right = if chrome.line_numbers && chrome.right_to_left {
            bounds.right() - px(editor_preview::GUTTER_WIDTH)
        } else {
            bounds.right()
        };
        let width = (right - left).max(px(0.0));
        left + (width - line.width()).max(px(0.0))
    } else {
        left
    }
}

/// Returns the row range that intersects the current paint clip.
fn visible_row_range(
    bounds: Bounds<Pixels>,
    rows: &editor_widgets::Rows,
    window: &Window,
) -> Range<usize> {
    let count = rows.rows.len();
    if count == 0 {
        return 0..0;
    }
    let mask = window.content_mask();
    let visible_top = (mask.bounds.top() - bounds.top()).max(px(0.0));
    let visible_bottom = (mask.bounds.bottom() - bounds.top()).min(bounds.size.height);
    if visible_bottom <= visible_top {
        return 0..0;
    }
    // One row of overscan on each side keeps scrolling smooth while bounding
    // shaping and painting to what is actually on screen.
    let first = rows
        .rows
        .iter()
        .position(|row| row.top + row.height >= visible_top)
        .unwrap_or(count)
        .saturating_sub(1);
    let last = rows
        .rows
        .iter()
        .rposition(|row| row.top <= visible_bottom)
        .map_or(count, |index| index.saturating_add(2))
        .min(count);
    let first = first.min(count);
    if last <= first { 0..0 } else { first..last }
}

fn reveal_caret_in_viewport(input: &TextArea, bounds: Bounds<Pixels>, window: &Window) {
    let (caret_line, column) = input.buffer.line_column(input.buffer.cursor());
    let caret_row = input.row_covering(caret_line).unwrap_or(0);
    let row_count = input.visible_rows();
    let scroll_bounds = input.scroll_handle.bounds();
    let viewport_height = scroll_bounds.size.height;
    let offset = input.scroll_handle.offset();
    let padding_top = (bounds.top() - offset.y - scroll_bounds.top()).max(px(0.0));
    let max_scroll = input.scroll_handle.max_offset().y;
    let content_height = if max_scroll > px(0.0) {
        viewport_height + max_scroll
    } else {
        input.rows.height + padding_top * 2.0
    };
    // Inside a wrapped paragraph only the caret's own row has to be visible.
    let (offset_in_row, row_height, first, last) = input
        .buffer
        .shaped_cache
        .get(caret_line)
        .filter(|_| {
            input
                .rows
                .rows
                .get(caret_row)
                .is_some_and(|row| row.widget.is_none())
        })
        .map_or_else(
            || (px(0.0), input.row_height(caret_row), true, true),
            |line| {
                let visual = line.row_of_source(column);
                (
                    line.point_of_source(column).y,
                    line.metrics.line_height,
                    visual == 0,
                    visual + 1 == line.row_count(),
                )
            },
        );
    let caret_y = if caret_row == 0 && first {
        px(0.0)
    } else {
        padding_top + input.row_top(caret_row) + offset_in_row
    };
    let reveal_height = if caret_row.saturating_add(1) == row_count && last {
        row_height + padding_top
    } else {
        row_height
    };
    if let Some(next_y) = compute_vertical_reveal_offset(
        caret_y,
        reveal_height,
        viewport_height,
        offset.y,
        content_height,
    ) && next_y != offset.y
    {
        input.scroll_handle.set_offset(point(offset.x, next_y));
        // `#editor-scroll` computed its frame scroll offset before this child
        // prepaint ran, so schedule an immediate next-frame redraw.
        window.request_animation_frame();
    }
}

/// The clipboard behind Vim's `+` and `*` registers.
struct VimClipboard {
    read: Option<String>,
    write: Option<String>,
}

impl painit_core::text::Host for VimClipboard {
    fn clipboard(&mut self) -> Option<String> {
        self.read.clone()
    }

    fn set_clipboard(&mut self, text: &str) {
        self.write = Some(text.to_owned());
    }
}

/// Translates one GPUI keystroke into the key Vim understands.
fn vim_key(event: &gpui::KeyDownEvent) -> Option<painit_core::text::Key> {
    use painit_core::text::Key;
    let modifiers = event.keystroke.modifiers;
    Some(match event.keystroke.key.as_str() {
        "escape" => Key::Esc,
        "enter" => Key::Enter,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "space" => Key::Char(' '),
        key => {
            let mut chars = key.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            if modifiers.control {
                Key::Ctrl(ch.to_ascii_lowercase())
            } else {
                Key::Char(ch)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        EditKind, EditOutcome, InputMode, LineSlotCache, TextAreaHistory, TextBuffer,
        compute_vertical_reveal_offset, normalize_for_mode, utf8_to_utf16_offset,
        utf16_to_utf8_offset,
    };
    use gpui::px;
    use painit_core::text::{MAX_UNDO_BYTES, MAX_UNDO_STEPS};

    fn line_starts(content: &str) -> Vec<usize> {
        std::iter::once(0)
            .chain(content.match_indices('\n').map(|(index, _)| index + 1))
            .collect()
    }

    #[test]
    fn single_line_normalizes_line_breaks_and_tabs() {
        assert_eq!(
            normalize_for_mode(InputMode::SingleLine, "a\r\nb\tc\n").as_ref(),
            "a b c "
        );
        assert_eq!(
            normalize_for_mode(InputMode::MultiLine, "a\r\nb\rc").as_ref(),
            "a\nb\nc"
        );
    }

    #[test]
    fn utf16_conversion_floors_surrogate_boundaries() {
        let text = "a\u{1f600}b";
        assert_eq!(utf16_to_utf8_offset(text, 0), 0);
        assert_eq!(utf16_to_utf8_offset(text, 1), 1);
        // Offset 2 splits the emoji surrogate pair and floors before it.
        assert_eq!(utf16_to_utf8_offset(text, 2), 1);
        assert_eq!(utf16_to_utf8_offset(text, 3), 5);
        assert_eq!(utf8_to_utf16_offset(text, 2), 1);
        assert_eq!(utf8_to_utf16_offset(text, 6), 4);
        assert_eq!(utf16_to_utf8_offset(text, 99), text.len());
    }

    #[test]
    fn utf16_conversion_handles_umlauts() {
        let text = "\u{e4}bc";
        assert_eq!(utf16_to_utf8_offset(text, 1), 2);
        assert_eq!(utf8_to_utf16_offset(text, 2), 1);
    }

    #[test]
    fn reveal_uses_gpui_negative_scroll_offsets() {
        // Caret already inside viewport [0, 100]: no scroll.
        assert_eq!(
            compute_vertical_reveal_offset(px(10.0), px(20.0), px(100.0), px(0.0), px(400.0)),
            None
        );
        // Caret below viewport: scroll down -> negative GPUI offset.
        assert_eq!(
            compute_vertical_reveal_offset(px(300.0), px(20.0), px(100.0), px(0.0), px(400.0)),
            Some(px(-220.0))
        );
        // Caret above scrolled viewport (-100 => visible [100, 200]): scroll up toward 0.
        assert_eq!(
            compute_vertical_reveal_offset(px(40.0), px(20.0), px(100.0), px(-100.0), px(400.0)),
            Some(px(-40.0))
        );
        // Caret inside scrolled viewport (-100 => visible [100, 200]): no scroll.
        assert_eq!(
            compute_vertical_reveal_offset(px(120.0), px(20.0), px(100.0), px(-100.0), px(400.0)),
            None
        );
        // Content shorter than viewport: no scroll.
        assert_eq!(
            compute_vertical_reveal_offset(px(0.0), px(20.0), px(200.0), px(0.0), px(100.0)),
            None
        );
    }

    #[test]
    fn ime_preedit_selection_uses_inserted_text_offsets_for_cjk_cases() {
        // Case 1 from #64: multibyte prefix "你好", caret at end, IME composes "ni" with 2..2.
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("你好");
        let end = buffer.content().len();
        buffer.set_cursor_offset(end);
        buffer.set_anchor_offset(end);
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(buffer.content(), "你好ni");
        assert_eq!(buffer.cursor(), 8);
        assert_eq!(buffer.anchor(), 8);
        assert!(buffer.content().is_char_boundary(buffer.cursor()));

        // Case 2 from #64: ASCII prefix "ab", IME composes "にほ" with 2..2.
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("ab");
        buffer.set_cursor_offset(2);
        buffer.set_anchor_offset(2);
        buffer.replace_and_mark_text_in_range(None, "にほ", Some(&(2..2)));
        assert_eq!(buffer.content(), "abにほ");
        assert_eq!(buffer.cursor(), 8);
        assert_eq!(buffer.anchor(), 8);
        assert!(buffer.content().is_char_boundary(buffer.cursor()));

        // Mid-composition selection inside multibyte preedit text.
        buffer.replace_and_mark_text_in_range(None, "にほん", Some(&(1..2)));
        assert_eq!(buffer.content(), "abにほん");
        assert_eq!(buffer.anchor(), 5);
        assert_eq!(buffer.cursor(), 8);
        assert!(buffer.content().is_char_boundary(buffer.anchor()));
        assert!(buffer.content().is_char_boundary(buffer.cursor()));
    }

    #[test]
    fn cancelled_ime_preedit_does_not_push_undo_or_clear_redo() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hello");
        buffer.set_cursor_offset(5);
        buffer.set_anchor_offset(5);
        assert_eq!(
            buffer.replace_range(5..5, "!", EditKind::Other),
            EditOutcome::Changed
        );
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hello");
        assert_eq!(buffer.core.history().redo_len(), 1);

        // Start composition and cancel back to original text.
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(buffer.content(), "helloni");
        assert_eq!(
            buffer.replace_text_in_range(None, ""),
            EditOutcome::Unchanged
        );
        assert_eq!(buffer.content(), "hello");
        assert_eq!(buffer.core.history().undo_len(), 0);
        assert_eq!(buffer.core.history().redo_len(), 1);
    }

    #[test]
    fn non_ime_mutators_finalize_open_preedit_cleanly() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hello");
        buffer.set_cursor_offset(5);
        buffer.set_anchor_offset(5);
        buffer.replace_and_mark_text_in_range(None, "に", Some(&(1..1)));
        assert_eq!(buffer.content(), "helloに");

        // Regular edit while preedit is open commits the preedit first.
        assert_eq!(
            buffer.replace_range(8..8, "!", EditKind::Other),
            EditOutcome::Changed
        );
        assert_eq!(buffer.content(), "helloに!");
        assert!(buffer.preedit.is_none());
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "helloに");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hello");

        // Undo while preedit is open reverts back to baseline.
        buffer.replace_and_mark_text_in_range(None, "あ", Some(&(1..1)));
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hello");
        assert!(buffer.preedit.is_none());
    }

    #[test]
    fn line_starts_and_scoped_boundaries_stay_exact_across_edits() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("alpha\nbeta\ngamma");
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
        assert_eq!(buffer.line_column(0), (0, 0));
        assert_eq!(buffer.line_column(6), (1, 0));
        assert_eq!(buffer.line_column(13), (2, 2));
        assert_eq!(buffer.line_start_for(2), 11);

        // Insert a newline inside line 1 and delete a line break.
        buffer.replace_range(8..8, "\nmid", EditKind::Other);
        assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
        assert_eq!(buffer.line_count(), 4);

        buffer.replace_range(5..6, "", EditKind::Other);
        assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
        assert_eq!(buffer.line_count(), 3);

        // Scoped grapheme boundaries across newline and combining marks.
        buffer.load_content("a\ne\u{301}b");
        assert_eq!(buffer.next_boundary(0), 1); // 'a' -> before '\n'
        assert_eq!(buffer.next_boundary(1), 2); // '\n' -> 'é'
        assert_eq!(buffer.next_boundary(2), 5); // 'é' -> 'b'
        assert_eq!(buffer.previous_boundary(5), 2);
        assert_eq!(buffer.previous_boundary(2), 1);
        assert_eq!(buffer.previous_boundary(1), 0);
    }

    #[test]
    fn moving_the_caret_keeps_the_selection_anchor() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("alpha beta");
        buffer.collapse_to(6);
        buffer.set_cursor_offset(10);
        assert_eq!(buffer.selection_range(), 6..10);
        buffer.collapse_to(2);
        assert_eq!(buffer.selection_range(), 2..2);
    }

    #[test]
    fn per_line_cache_invalidates_only_touched_lines() {
        let mut buffer: TextBuffer<i32> = TextBuffer::new(InputMode::MultiLine);
        buffer.load_content("line0\nline1\nline2\nline3");
        buffer.shaped_cache.set_all(vec![10, 11, 12, 13]);

        // Edit within line 1: only line 1 is invalidated.
        buffer.replace_range(7..7, "x", EditKind::Other);
        assert_eq!(buffer.shaped_cache.get(0), Some(&10));
        assert_eq!(buffer.shaped_cache.get(1), None);
        assert_eq!(buffer.shaped_cache.get(2), Some(&12));
        assert_eq!(buffer.shaped_cache.get(3), Some(&13));

        // Insert a newline in line 1: lines 1 and 2 become dirty, line 0 and trailing lines shift.
        buffer.shaped_cache.set_all(vec![20, 21, 22, 23]);
        buffer.replace_range(8..8, "\n", EditKind::Other);
        assert_eq!(buffer.shaped_cache.get(0), Some(&20));
        assert_eq!(buffer.shaped_cache.get(1), None);
        assert_eq!(buffer.shaped_cache.get(2), None);
        assert_eq!(buffer.shaped_cache.get(3), Some(&22));
        assert_eq!(buffer.shaped_cache.get(4), Some(&23));

        // Pure LineSlotCache join test.
        let mut cache = LineSlotCache::with_lines(3);
        cache.set_all(vec![1, 2, 3]);
        cache.splice_edit(3, 2, 0, 1, 0);
        assert_eq!(cache.get(0), None);
        assert_eq!(cache.get(1), Some(&3));
    }

    #[test]
    fn delta_undo_redo_coalesces_typing_and_backspace() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);

        // Contiguous typing coalesces into one undo step.
        for (index, ch) in "hi there".chars().enumerate() {
            let mut one = [0u8; 4];
            let s = ch.encode_utf8(&mut one);
            buffer.replace_range(index..index, s, EditKind::Typing);
        }
        assert_eq!(buffer.content(), "hi there");
        assert_eq!(buffer.core.history().undo_len(), 1);
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hi there");

        // Consecutive single-character backspaces coalesce into one undo step.
        for _ in 0..3 {
            let end = buffer.content().len();
            let start = buffer.previous_boundary(end);
            buffer.replace_range(start..end, "", EditKind::Backspace);
        }
        assert_eq!(buffer.content(), "hi th");
        assert_eq!(buffer.core.history().undo_len(), 2);
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hi there");
    }

    #[test]
    fn delta_undo_redo_handles_replace_all_set_content_and_ime() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hi there");

        // replace_all undo/redo.
        assert_eq!(buffer.replace_all("h", "HH"), 2);
        assert_eq!(buffer.content(), "HHi tHHere");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "hi there");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "HHi tHHere");

        // set_content undo/redo.
        buffer.set_content("replaced");
        assert_eq!(buffer.content(), "replaced");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "HHi tHHere");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "replaced");

        // IME commit undo/redo.
        buffer.set_cursor_offset(8);
        buffer.set_anchor_offset(8);
        buffer.replace_and_mark_text_in_range(None, "n", Some(&(1..1)));
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(
            buffer.replace_text_in_range(None, "你"),
            EditOutcome::Changed
        );
        assert_eq!(buffer.content(), "replaced你");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "replaced");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "replaced你");
    }

    #[test]
    fn history_enforces_byte_and_count_limits_on_undo_and_redo() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        let chunk = "a".repeat(2 * 1024 * 1024);

        // 5 * 2 MiB = 10 MiB > 8 MiB: oldest delta is evicted, leaving 4 entries (8 MiB).
        for _ in 0..5 {
            let end = buffer.content().len();
            buffer.replace_range(end..end, &chunk, EditKind::Other);
        }
        assert_eq!(buffer.core.history().undo_len(), 4);
        assert!(buffer.core.history().undo_bytes() <= MAX_UNDO_BYTES);

        // Undo remaining 4 entries cleanly and check redo byte bound.
        for _ in 0..4 {
            assert_eq!(buffer.undo(), EditOutcome::Changed);
        }
        assert_eq!(buffer.undo(), EditOutcome::Unchanged);
        assert_eq!(buffer.core.history().redo_len(), 4);
        assert!(buffer.core.history().redo_bytes() <= MAX_UNDO_BYTES);

        // Single edit > 8 MiB resets undo safely so delta invariants stay valid.
        let oversized = "b".repeat(MAX_UNDO_BYTES + 1);
        buffer.set_content(&oversized);
        assert_eq!(buffer.core.history().undo_len(), 0);
        assert_eq!(buffer.core.history().undo_bytes(), 0);
        assert_eq!(buffer.undo(), EditOutcome::Unchanged);

        // Entry count limit (MAX_UNDO_STEPS = 256).
        buffer.load_content("");
        for i in 0..(MAX_UNDO_STEPS + 20) {
            let end = buffer.content().len();
            buffer.replace_range(end..end, &format!("{i}\n"), EditKind::Other);
        }
        assert_eq!(buffer.core.history().undo_len(), MAX_UNDO_STEPS);
    }

    #[test]
    fn history_export_and_restore_round_trips() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("alpha");
        buffer.replace_range(5..5, " beta", EditKind::Other);
        let exported: TextAreaHistory = buffer.core.take_history();
        assert!(buffer.core.history().is_empty());
        assert_eq!(exported.undo_len(), 1);

        // Simulate switching to another note and back.
        buffer.load_content("other");
        assert!(buffer.core.history().is_empty());
        buffer.load_content("alpha beta");
        buffer.core.restore_history(exported);
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "alpha");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content(), "alpha beta");
    }
}
