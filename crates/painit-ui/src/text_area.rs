//! Reusable keyboard-first text area with IME, selection, undo, and find support.
//!
//! The widget implements GPUI's [`EntityInputHandler`] so Wayland and X11 IME
//! composition works exactly as it does in native GPUI text fields. It renders
//! either a single-line input or a multi-line Markdown editor depending on
//! [`InputMode`].

use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;

use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextRun, UTF16Selection, Window,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use painit_core::CursorPosition;
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{FONT_TEXT, FONT_UI_SMALL, LINE_HEIGHT_NORMAL};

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

/// Maximum number of undo/redo entries retained by a text area.
const HISTORY_LIMIT: usize = 256;

/// Maximum retained bytes across each undo/redo stack.
const HISTORY_BYTE_LIMIT: usize = 8 * 1024 * 1024;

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

/// Whether a single-range edit should attempt coalescing with the prior entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoalescePolicy {
    Allow,
    Separate,
}

/// Content and selection captured when IME composition starts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PreeditBaseline {
    content: String,
    cursor: usize,
    anchor: usize,
}

/// One reversible splice against the buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TextEditDelta {
    old_start: usize,
    new_start: usize,
    old_text: String,
    new_text: String,
}

impl TextEditDelta {
    const fn byte_len(&self) -> usize {
        self.old_text.len().saturating_add(self.new_text.len())
    }
}

/// Payload stored inside an [`UndoEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditOperation {
    Single(TextEditDelta),
    Batch(Vec<TextEditDelta>),
}

impl EditOperation {
    fn byte_len(&self) -> usize {
        match self {
            Self::Single(delta) => delta.byte_len(),
            Self::Batch(deltas) => deltas
                .iter()
                .fold(0usize, |acc, delta| acc.saturating_add(delta.byte_len())),
        }
    }
}

/// One undo/redo step with pre- and post-edit cursor state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UndoEntry {
    op: EditOperation,
    before_cursor: usize,
    before_anchor: usize,
    after_cursor: usize,
    after_anchor: usize,
}

impl UndoEntry {
    fn byte_len(&self) -> usize {
        self.op.byte_len()
    }
}

/// Exported undo and redo history for a [`TextArea`].
///
/// Allows callers (such as tab switching) to preserve per-note edit history
/// independently of the shared [`TextArea`] widget.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextAreaHistory {
    undo: VecDeque<UndoEntry>,
    redo: VecDeque<UndoEntry>,
    undo_bytes: usize,
    redo_bytes: usize,
}

impl TextAreaHistory {
    /// Returns whether both undo and redo stacks are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.undo.is_empty() && self.redo.is_empty()
    }

    /// Returns the number of entries on the undo stack.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Returns the number of entries on the redo stack.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Returns the total byte weight retained on the undo stack.
    #[must_use]
    pub const fn undo_bytes(&self) -> usize {
        self.undo_bytes
    }

    /// Returns the total byte weight retained on the redo stack.
    #[must_use]
    pub const fn redo_bytes(&self) -> usize {
        self.redo_bytes
    }

    fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
        self.redo_bytes = 0;
    }

    fn record_edit(&mut self, entry: UndoEntry, policy: CoalescePolicy) {
        self.redo.clear();
        self.redo_bytes = 0;
        if policy == CoalescePolicy::Allow && self.try_coalesce(&entry) {
            return;
        }
        self.push_undo_bounded(entry);
    }

    fn try_coalesce(&mut self, entry: &UndoEntry) -> bool {
        let EditOperation::Single(cur) = &entry.op else {
            return false;
        };
        let Some(prev) = self.undo.back() else {
            return false;
        };
        let EditOperation::Single(prev_delta) = &prev.op else {
            return false;
        };
        let Some(merged) = coalesce_single_deltas(prev, prev_delta, entry, cur) else {
            return false;
        };
        let prev_bytes = prev.byte_len();
        let merged_bytes = merged.byte_len();
        let next_total = self
            .undo_bytes
            .saturating_sub(prev_bytes)
            .saturating_add(merged_bytes);
        if next_total > HISTORY_BYTE_LIMIT {
            return false;
        }
        if let Some(slot) = self.undo.back_mut() {
            *slot = merged;
        }
        self.undo_bytes = next_total;
        true
    }

    fn push_undo_bounded(&mut self, entry: UndoEntry) {
        let entry_bytes = entry.byte_len();
        if entry_bytes > HISTORY_BYTE_LIMIT {
            // Dropping only the newest delta would leave older deltas pointing
            // at offsets that no longer match the buffer.
            self.undo.clear();
            self.undo_bytes = 0;
            return;
        }
        while !self.undo.is_empty()
            && (self.undo.len() >= HISTORY_LIMIT
                || self.undo_bytes.saturating_add(entry_bytes) > HISTORY_BYTE_LIMIT)
        {
            if let Some(evicted) = self.undo.pop_front() {
                self.undo_bytes = self.undo_bytes.saturating_sub(evicted.byte_len());
            }
        }
        self.undo_bytes = self.undo_bytes.saturating_add(entry_bytes);
        self.undo.push_back(entry);
    }

    fn push_redo_bounded(&mut self, entry: UndoEntry) {
        let entry_bytes = entry.byte_len();
        if entry_bytes > HISTORY_BYTE_LIMIT {
            self.redo.clear();
            self.redo_bytes = 0;
            return;
        }
        while !self.redo.is_empty()
            && (self.redo.len() >= HISTORY_LIMIT
                || self.redo_bytes.saturating_add(entry_bytes) > HISTORY_BYTE_LIMIT)
        {
            if let Some(evicted) = self.redo.pop_front() {
                self.redo_bytes = self.redo_bytes.saturating_sub(evicted.byte_len());
            }
        }
        self.redo_bytes = self.redo_bytes.saturating_add(entry_bytes);
        self.redo.push_back(entry);
    }

    fn pop_undo(&mut self) -> Option<UndoEntry> {
        let entry = self.undo.pop_back()?;
        self.undo_bytes = self.undo_bytes.saturating_sub(entry.byte_len());
        Some(entry)
    }

    fn pop_redo(&mut self) -> Option<UndoEntry> {
        let entry = self.redo.pop_back()?;
        self.redo_bytes = self.redo_bytes.saturating_sub(entry.byte_len());
        Some(entry)
    }
}

fn coalesce_single_deltas(
    prev_entry: &UndoEntry,
    prev: &TextEditDelta,
    cur_entry: &UndoEntry,
    cur: &TextEditDelta,
) -> Option<UndoEntry> {
    if cur_entry.before_cursor != cur_entry.before_anchor
        || prev_entry.after_cursor != prev_entry.after_anchor
    {
        return None;
    }
    if cur_entry.before_cursor != prev_entry.after_cursor {
        return None;
    }

    let is_single_char_insert = prev.old_text.is_empty()
        && cur.old_text.is_empty()
        && cur.new_text.chars().count() == 1
        && !cur.new_text.contains('\n')
        && !prev.new_text.contains('\n')
        && cur.old_start == prev.old_start.saturating_add(prev.new_text.len());
    if is_single_char_insert {
        let starts_new_word = prev.new_text.ends_with(char::is_whitespace)
            && !cur.new_text.starts_with(char::is_whitespace);
        if starts_new_word {
            return None;
        }
        let mut combined =
            String::with_capacity(prev.new_text.len().saturating_add(cur.new_text.len()));
        combined.push_str(&prev.new_text);
        combined.push_str(&cur.new_text);
        return Some(UndoEntry {
            op: EditOperation::Single(TextEditDelta {
                old_start: prev.old_start,
                new_start: prev.new_start,
                old_text: String::new(),
                new_text: combined,
            }),
            before_cursor: prev_entry.before_cursor,
            before_anchor: prev_entry.before_anchor,
            after_cursor: cur_entry.after_cursor,
            after_anchor: cur_entry.after_anchor,
        });
    }

    let is_single_char_backspace = prev.new_text.is_empty()
        && cur.new_text.is_empty()
        && cur.old_text.chars().count() == 1
        && !cur.old_text.contains('\n')
        && !prev.old_text.contains('\n')
        && cur.old_start.saturating_add(cur.old_text.len()) == prev.old_start;
    if is_single_char_backspace {
        let mut combined =
            String::with_capacity(cur.old_text.len().saturating_add(prev.old_text.len()));
        combined.push_str(&cur.old_text);
        combined.push_str(&prev.old_text);
        return Some(UndoEntry {
            op: EditOperation::Single(TextEditDelta {
                old_start: cur.old_start,
                new_start: cur.new_start,
                old_text: combined,
                new_text: String::new(),
            }),
            before_cursor: prev_entry.before_cursor,
            before_anchor: prev_entry.before_anchor,
            after_cursor: cur_entry.after_cursor,
            after_anchor: cur_entry.after_anchor,
        });
    }

    None
}

/// Computes the minimal single-delta difference between `old` and `new`.
fn minimal_diff_delta(old: &str, new: &str) -> Option<TextEditDelta> {
    if old == new {
        return None;
    }
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(left, right)| left == right)
        .count();
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix = prefix.saturating_sub(1);
    }

    let old_rem = old.len().saturating_sub(prefix);
    let new_rem = new.len().saturating_sub(prefix);
    let max_suffix = old_rem.min(new_rem);
    let old_tail = old.as_bytes().get(prefix..).unwrap_or_default();
    let new_tail = new.as_bytes().get(prefix..).unwrap_or_default();
    let mut suffix = old_tail
        .iter()
        .rev()
        .zip(new_tail.iter().rev())
        .take(max_suffix)
        .take_while(|(left, right)| left == right)
        .count();
    while suffix > 0
        && (!old.is_char_boundary(old.len().saturating_sub(suffix))
            || !new.is_char_boundary(new.len().saturating_sub(suffix)))
    {
        suffix = suffix.saturating_sub(1);
    }

    let old_end = old.len().saturating_sub(suffix);
    let new_end = new.len().saturating_sub(suffix);
    Some(TextEditDelta {
        old_start: prefix,
        new_start: prefix,
        old_text: old.get(prefix..old_end).unwrap_or_default().to_owned(),
        new_text: new.get(prefix..new_end).unwrap_or_default().to_owned(),
    })
}

/// Builds the full `line_starts` vector (`[0, ...]`) for `content`.
fn rebuild_line_starts(content: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in content.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index.saturating_add(1));
        }
    }
    starts
}

/// Cached per-line slots indexed by 0-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Shaping parameters that invalidate cached [`gpui::ShapedLine`] entries when changed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ShapeStyle {
    font: Font,
    font_size: Pixels,
    foreground: Hsla,
}

/// Pure-Rust text buffer, line-start index, preedit state, and delta undo history.
#[derive(Debug)]
struct TextBuffer<L = gpui::ShapedLine> {
    content: String,
    line_starts: Vec<usize>,
    shaped_cache: LineSlotCache<L>,
    mode: InputMode,
    cursor: usize,
    anchor: usize,
    marked_range: Option<Range<usize>>,
    preedit: Option<PreeditBaseline>,
    history: TextAreaHistory,
    reveal: RevealRequest,
}

impl<L> TextBuffer<L> {
    fn new(mode: InputMode) -> Self {
        Self {
            content: String::new(),
            line_starts: vec![0],
            shaped_cache: LineSlotCache::with_lines(1),
            mode,
            cursor: 0,
            anchor: 0,
            marked_range: None,
            preedit: None,
            history: TextAreaHistory::default(),
            reveal: RevealRequest::None,
        }
    }

    fn line_count(&self) -> usize {
        self.line_starts.len().max(1)
    }

    fn line_start_for(&self, line: usize) -> usize {
        self.line_starts
            .get(line)
            .copied()
            .unwrap_or(self.content.len())
    }

    fn line_index_for_offset(&self, offset: usize) -> usize {
        let offset = offset.min(self.content.len());
        self.line_starts
            .partition_point(|&start| start <= offset)
            .saturating_sub(1)
    }

    fn line_bounds(&self, offset: usize) -> (usize, usize) {
        let offset = self.floor_boundary(offset);
        let line = self.line_index_for_offset(offset);
        let start = self.line_start_for(line);
        let end = self
            .line_starts
            .get(line.saturating_add(1))
            .map_or(self.content.len(), |&next| next.saturating_sub(1));
        (start, end)
    }

    fn line_column(&self, offset: usize) -> (usize, usize) {
        let offset = self.floor_boundary(offset);
        let line = self.line_index_for_offset(offset);
        let line_start = self.line_start_for(line);
        (line, offset.saturating_sub(line_start))
    }

    fn line_str(&self, line: usize) -> &str {
        let start = self.line_start_for(line);
        let end = self
            .line_starts
            .get(line.saturating_add(1))
            .map_or(self.content.len(), |&next| next.saturating_sub(1));
        self.content.get(start..end).unwrap_or_default()
    }

    fn floor_boundary(&self, offset: usize) -> usize {
        if offset >= self.content.len() {
            return self.content.len();
        }
        let mut boundary = offset;
        while boundary > 0 && !self.content.is_char_boundary(boundary) {
            boundary = boundary.saturating_sub(1);
        }
        boundary
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let offset = self.floor_boundary(offset);
        if offset == 0 {
            return 0;
        }
        let (line_start, _) = self.line_bounds(offset);
        if offset == line_start {
            // `normalize_for_mode` strips `\r`, leaving `\n` as a single byte.
            return offset.saturating_sub(1);
        }
        let slice = self.content.get(line_start..offset).unwrap_or_default();
        slice
            .grapheme_indices(true)
            .next_back()
            .map_or(line_start, |(index, _)| line_start.saturating_add(index))
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.floor_boundary(offset);
        if offset >= self.content.len() {
            return self.content.len();
        }
        let (_, line_end) = self.line_bounds(offset);
        if offset == line_end {
            return offset.saturating_add(1).min(self.content.len());
        }
        let slice = self.content.get(offset..line_end).unwrap_or_default();
        slice
            .graphemes(true)
            .next()
            .map_or(line_end, |grapheme| offset.saturating_add(grapheme.len()))
    }

    fn selection_range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    fn cursor_position(&self) -> CursorPosition {
        let (line, column) = self.line_column(self.cursor);
        CursorPosition {
            line: u32::try_from(line).unwrap_or(u32::MAX).saturating_add(1),
            column: u32::try_from(column).unwrap_or(u32::MAX).saturating_add(1),
        }
    }

    fn set_cursor_position(&mut self, position: CursorPosition) {
        let line = usize::try_from(position.line.saturating_sub(1)).unwrap_or(usize::MAX);
        let column = usize::try_from(position.column.saturating_sub(1)).unwrap_or(usize::MAX);
        let start = self.line_start_for(line);
        let (_, end) = self.line_bounds(start);
        let target = self.floor_boundary(start.saturating_add(column).min(end));
        self.cursor = target;
        self.anchor = target;
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn load_content(&mut self, content: &str) {
        let normalized = normalize_for_mode(self.mode, content).into_owned();
        self.content = normalized;
        self.line_starts = rebuild_line_starts(&self.content);
        self.shaped_cache.reset(self.line_count());
        self.cursor = 0;
        self.anchor = 0;
        self.marked_range = None;
        self.preedit = None;
        self.history.clear();
    }

    fn apply_splice_and_update_lines(&mut self, start: usize, old_end: usize, new_text: &str) {
        let old_line_count = self.line_count();
        let start_line = self.line_index_for_offset(start);
        let old_end_line = self.line_index_for_offset(old_end);

        let mut next = String::with_capacity(
            self.content
                .len()
                .saturating_sub(old_end.saturating_sub(start))
                .saturating_add(new_text.len()),
        );
        if let Some(prefix) = self.content.get(..start) {
            next.push_str(prefix);
        }
        next.push_str(new_text);
        if let Some(suffix) = self.content.get(old_end..) {
            next.push_str(suffix);
        }
        self.content = next;

        self.splice_line_starts(start, old_end, new_text);
        let new_end = start.saturating_add(new_text.len());
        let new_end_line = self.line_index_for_offset(new_end);
        let new_line_count = self.line_count();
        self.shaped_cache.splice_edit(
            old_line_count,
            new_line_count,
            start_line,
            old_end_line,
            new_end_line,
        );
    }

    fn splice_line_starts(&mut self, start: usize, old_end: usize, new_text: &str) {
        let remove_start = self.line_starts.partition_point(|&entry| entry <= start);
        let remove_end = self.line_starts.partition_point(|&entry| entry <= old_end);
        let old_len = old_end.saturating_sub(start);
        let new_len = new_text.len();

        if let Some(tail) = self.line_starts.get_mut(remove_end..) {
            if new_len >= old_len {
                let delta = new_len.saturating_sub(old_len);
                for entry in tail {
                    *entry = entry.saturating_add(delta);
                }
            } else {
                let delta = old_len.saturating_sub(new_len);
                for entry in tail {
                    *entry = entry.saturating_sub(delta);
                }
            }
        }

        let mut inserted = Vec::new();
        for (index, byte) in new_text.bytes().enumerate() {
            if byte == b'\n' {
                inserted.push(start.saturating_add(index).saturating_add(1));
            }
        }
        self.line_starts.splice(remove_start..remove_end, inserted);
    }

    fn replace_range_silent(&mut self, range: Range<usize>, text: &str) -> TextEditDelta {
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let normalized = normalize_for_mode(self.mode, text);
        let old_text = self.content.get(start..end).unwrap_or_default().to_owned();
        self.apply_splice_and_update_lines(start, end, normalized.as_ref());
        self.cursor = start.saturating_add(normalized.len());
        self.anchor = self.cursor;
        self.reveal = RevealRequest::EnsureCaretVisible;
        TextEditDelta {
            old_start: start,
            new_start: start,
            old_text,
            new_text: normalized.into_owned(),
        }
    }

    fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        policy: CoalescePolicy,
    ) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let delta = self.replace_range_silent(range, text);
        self.marked_range = None;
        if delta.old_text == delta.new_text {
            return EditOutcome::Unchanged;
        }
        self.history.record_edit(
            UndoEntry {
                op: EditOperation::Single(delta),
                before_cursor,
                before_anchor,
                after_cursor: self.cursor,
                after_anchor: self.anchor,
            },
            policy,
        );
        EditOutcome::Changed
    }

    fn finalize_preedit(&mut self) -> EditOutcome {
        let Some(baseline) = self.preedit.take() else {
            return EditOutcome::Unchanged;
        };
        self.marked_range = None;
        let Some(delta) = minimal_diff_delta(&baseline.content, &self.content) else {
            // Composition was cancelled back to the exact baseline text: do not
            // push a no-op undo entry or wipe the redo stack.
            return EditOutcome::Unchanged;
        };
        self.history.record_edit(
            UndoEntry {
                op: EditOperation::Single(delta),
                before_cursor: baseline.cursor,
                before_anchor: baseline.anchor,
                after_cursor: self.cursor,
                after_anchor: self.anchor,
            },
            CoalescePolicy::Separate,
        );
        EditOutcome::Changed
    }

    fn set_content(&mut self, content: &str) {
        let _preedit = self.finalize_preedit();
        let normalized = normalize_for_mode(self.mode, content).into_owned();
        if let Some(delta) = minimal_diff_delta(&self.content, &normalized) {
            let before_cursor = self.cursor;
            let before_anchor = self.anchor;
            let old_end = delta.old_start.saturating_add(delta.old_text.len());
            self.apply_splice_and_update_lines(delta.old_start, old_end, &delta.new_text);
            self.cursor = self.content.len();
            self.anchor = self.cursor;
            self.history.record_edit(
                UndoEntry {
                    op: EditOperation::Single(delta),
                    before_cursor,
                    before_anchor,
                    after_cursor: self.cursor,
                    after_anchor: self.anchor,
                },
                CoalescePolicy::Separate,
            );
        } else {
            self.cursor = self.content.len();
            self.anchor = self.cursor;
        }
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    fn replace_all(&mut self, needle: &str, replacement: &str) -> usize {
        if needle.is_empty() {
            return 0;
        }
        let _preedit = self.finalize_preedit();
        let matches = find_all(&self.content, needle);
        if matches.is_empty() {
            return 0;
        }
        let normalized_replacement = normalize_for_mode(self.mode, replacement);
        let before_cursor = self.cursor;
        let before_anchor = self.anchor;
        let mut content = String::with_capacity(self.content.len());
        let mut deltas = Vec::with_capacity(matches.len());
        let mut prev_end = 0usize;
        for range in &matches {
            if let Some(prefix) = self.content.get(prev_end..range.start) {
                content.push_str(prefix);
            }
            let new_start = content.len();
            let old_text = self
                .content
                .get(range.clone())
                .unwrap_or_default()
                .to_owned();
            content.push_str(&normalized_replacement);
            deltas.push(TextEditDelta {
                old_start: range.start,
                new_start,
                old_text,
                new_text: normalized_replacement.as_ref().to_owned(),
            });
            prev_end = range.end;
        }
        if let Some(suffix) = self.content.get(prev_end..) {
            content.push_str(suffix);
        }

        let after_cursor = content.len();
        if content != self.content {
            self.content = content;
            self.line_starts = rebuild_line_starts(&self.content);
            self.shaped_cache.reset(self.line_count());
            self.history.record_edit(
                UndoEntry {
                    op: EditOperation::Batch(deltas),
                    before_cursor,
                    before_anchor,
                    after_cursor,
                    after_anchor: after_cursor,
                },
                CoalescePolicy::Separate,
            );
        }
        self.cursor = after_cursor;
        self.anchor = after_cursor;
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        matches.len()
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<&Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<&Range<usize>>,
    ) {
        if self.preedit.is_none() {
            self.preedit = Some(PreeditBaseline {
                content: self.content.clone(),
                cursor: self.cursor,
                anchor: self.anchor,
            });
        }
        let range = range_utf16
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let text = normalize_for_mode(self.mode, new_text);
        self.apply_splice_and_update_lines(start, end, text.as_ref());

        let replacement_end = start.saturating_add(text.len());
        self.marked_range = (!text.is_empty()).then_some(start..replacement_end);
        // GPUI supplies `new_selected_range_utf16` relative to `new_text`, not the full buffer.
        self.cursor = new_selected_range_utf16.map_or(replacement_end, |range| {
            start.saturating_add(utf16_to_utf8_offset(text.as_ref(), range.end))
        });
        self.anchor = new_selected_range_utf16.map_or(replacement_end, |range| {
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
            let _delta = self.replace_range_silent(range, new_text);
            self.marked_range = None;
            self.finalize_preedit()
        } else {
            self.replace_range(range, new_text, CoalescePolicy::Allow)
        }
    }

    fn undo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        let Some(entry) = self.history.pop_undo() else {
            return EditOutcome::Unchanged;
        };
        self.apply_operation_backward(&entry.op);
        self.cursor = self.floor_boundary(entry.before_cursor);
        self.anchor = self.floor_boundary(entry.before_anchor);
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        self.history.push_redo_bounded(entry);
        EditOutcome::Changed
    }

    fn redo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        let Some(entry) = self.history.pop_redo() else {
            return EditOutcome::Unchanged;
        };
        self.apply_operation_forward(&entry.op);
        self.cursor = self.floor_boundary(entry.after_cursor);
        self.anchor = self.floor_boundary(entry.after_anchor);
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        self.history.push_undo_bounded(entry);
        EditOutcome::Changed
    }

    fn apply_operation_backward(&mut self, op: &EditOperation) {
        match op {
            EditOperation::Single(delta) => {
                let end = delta.new_start.saturating_add(delta.new_text.len());
                self.apply_splice_and_update_lines(delta.new_start, end, &delta.old_text);
            }
            EditOperation::Batch(deltas) => {
                // Reverse order preserves earlier `new_start` offsets.
                for delta in deltas.iter().rev() {
                    let end = delta.new_start.saturating_add(delta.new_text.len());
                    splice_string(&mut self.content, delta.new_start..end, &delta.old_text);
                }
                self.line_starts = rebuild_line_starts(&self.content);
                self.shaped_cache.reset(self.line_count());
            }
        }
    }

    fn apply_operation_forward(&mut self, op: &EditOperation) {
        match op {
            EditOperation::Single(delta) => {
                let end = delta.old_start.saturating_add(delta.old_text.len());
                self.apply_splice_and_update_lines(delta.old_start, end, &delta.new_text);
            }
            EditOperation::Batch(deltas) => {
                // Reverse order preserves earlier `old_start` offsets.
                for delta in deltas.iter().rev() {
                    let end = delta.old_start.saturating_add(delta.old_text.len());
                    splice_string(&mut self.content, delta.old_start..end, &delta.new_text);
                }
                self.line_starts = rebuild_line_starts(&self.content);
                self.shaped_cache.reset(self.line_count());
            }
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        utf16_to_utf8_offset(&self.content, offset)
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_to_utf16_offset(&self.content, offset)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}

fn splice_string(target: &mut String, range: Range<usize>, replacement: &str) {
    let start = range.start.min(target.len());
    let end = range.end.max(start).min(target.len());
    if target.is_char_boundary(start) && target.is_char_boundary(end) {
        target.replace_range(start..end, replacement);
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
    shape_style: Option<ShapeStyle>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    generation: u64,
    scroll_handle: gpui::ScrollHandle,
}

impl std::fmt::Debug for TextArea {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TextArea")
            .field("mode", &self.buffer.mode)
            .field("len", &self.buffer.content.len())
            .field("cursor", &self.buffer.cursor)
            .field("anchor", &self.buffer.anchor)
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
        Self {
            focus_handle: cx.focus_handle(),
            buffer: TextBuffer::new(mode),
            placeholder: placeholder.into(),
            key_context: "TextArea",
            colors,
            font_size,
            line_height,
            shape_style: None,
            last_bounds: None,
            is_selecting: false,
            generation: 0,
            scroll_handle: gpui::ScrollHandle::new(),
        }
    }

    /// Returns the current content.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.buffer.content
    }

    /// Returns the caret byte offset.
    #[must_use]
    pub const fn cursor_offset(&self) -> usize {
        self.buffer.cursor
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
        std::mem::take(&mut self.buffer.history)
    }

    /// Restores previously exported undo/redo history without modifying content.
    pub fn restore_history(&mut self, history: TextAreaHistory) {
        self.buffer.history = history;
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
            self.shape_style = None;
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
        self.replace_range(range, text, CoalescePolicy::Separate, cx);
    }

    /// Selects the next occurrence of `needle` at or after the caret.
    pub fn select_next_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        let matches = find_all(&self.buffer.content, needle);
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
        let matches = find_all(&self.buffer.content, needle);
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
        self.replace_range(range, replacement, CoalescePolicy::Separate, cx);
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
        self.replace_range(range, text, CoalescePolicy::Separate, cx);
    }

    /// Selects an explicit byte range.
    pub fn set_selection(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.buffer.anchor = self.buffer.floor_boundary(start);
        self.buffer.cursor = self.buffer.floor_boundary(end);
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn emit_changed(&self, cx: &mut Context<Self>) {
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

    fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        policy: CoalescePolicy,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.replace_range(range, text, policy) == EditOutcome::Changed {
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
            self.buffer.previous_boundary(self.buffer.cursor)
        } else {
            self.buffer.next_boundary(self.buffer.cursor)
        };
        self.buffer.cursor = target;
        if selection == SelectionMode::Move {
            self.buffer.anchor = target;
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
                    self.buffer.content.len()
                };
                self.buffer.cursor = target;
                if selection == SelectionMode::Move {
                    self.buffer.anchor = target;
                }
            }
            InputMode::MultiLine => {
                let (line, column) = self.buffer.line_column(self.buffer.cursor);
                let target_line = if direction == VerticalDirection::Up {
                    line.saturating_sub(1)
                } else {
                    line.saturating_add(1)
                        .min(self.buffer.line_count().saturating_sub(1))
                };
                let start = self.buffer.line_start_for(target_line);
                let (_, end) = self.buffer.line_bounds(start);
                let target = start.saturating_add(column).min(end);
                self.buffer.cursor = self.buffer.floor_boundary(target);
                if selection == SelectionMode::Move {
                    self.buffer.anchor = self.buffer.cursor;
                }
            }
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_home(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.buffer.mode {
            InputMode::SingleLine => 0,
            InputMode::MultiLine => self.buffer.line_bounds(self.buffer.cursor).0,
        };
        self.buffer.cursor = target;
        if selection == SelectionMode::Move {
            self.buffer.anchor = target;
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_end(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.buffer.mode {
            InputMode::SingleLine => self.buffer.content.len(),
            InputMode::MultiLine => self.buffer.line_bounds(self.buffer.cursor).1,
        };
        self.buffer.cursor = target;
        if selection == SelectionMode::Move {
            self.buffer.anchor = target;
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let start = self.buffer.previous_boundary(range.start);
            self.replace_range(start..range.start, "", CoalescePolicy::Allow, cx);
        } else {
            self.replace_range(range, "", CoalescePolicy::Separate, cx);
        }
    }

    fn delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let end = self.buffer.next_boundary(range.end);
            self.replace_range(range.end..end, "", CoalescePolicy::Separate, cx);
        } else {
            self.replace_range(range, "", CoalescePolicy::Separate, cx);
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

    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.anchor = 0;
        self.buffer.cursor = self.buffer.content.len();
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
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
                content: self.buffer.content.clone(),
            }),
            InputMode::MultiLine => {
                let range = self.selection_range();
                self.replace_range(range, "\n", CoalescePolicy::Separate, cx);
            }
        }
    }

    fn insert_tab(&mut self, _: &InsertTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.mode == InputMode::MultiLine {
            let range = self.selection_range();
            self.replace_range(range, "    ", CoalescePolicy::Separate, cx);
        }
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let range = self.selection_range();
            self.replace_range(range, &text, CoalescePolicy::Separate, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self.buffer.content.get(range) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self
            .buffer
            .content
            .get(range.clone())
            .map(ToOwned::to_owned)
        {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected));
            self.replace_range(range, "", CoalescePolicy::Separate, cx);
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
        self.is_selecting = true;
        let offset = self.offset_for_position(event.position);
        self.buffer.cursor = offset;
        if !event.modifiers.shift {
            self.buffer.anchor = offset;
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
            self.buffer.cursor = self.offset_for_position(event.position);
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
        }
    }

    fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return self.buffer.content.len();
        };
        if self.buffer.content.is_empty() {
            return 0;
        }
        if position.y < bounds.top() {
            return 0;
        }
        let relative_y = position.y - bounds.top();
        let line_index = usize::try_from_line(relative_y / self.line_height);
        let line_index = line_index.min(self.buffer.line_count().saturating_sub(1));
        let line_start = self.buffer.line_start_for(line_index);
        let Some(line) = self.buffer.shaped_cache.get(line_index) else {
            // Off-screen lines are shaped lazily; fall back to the line start
            // instead of the end of the document when one is not cached yet.
            return line_start;
        };
        let local_x = position.x - bounds.left();
        let column = line.index_for_x(local_x).unwrap_or(line.len());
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
        self.buffer.content.get(range).map(ToOwned::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_to_utf16(&self.selection_range()),
            reversed: self.buffer.cursor < self.buffer.anchor,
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
        let start_x = bounds.left() + start_layout.x_for_index(start_column);
        let end_x = bounds.left() + end_layout.x_for_index(end_column);
        let start_y = bounds.top() + self.line_height * start_line;
        let end_y = bounds.top() + self.line_height * end_line.saturating_add(1);
        Some(Bounds::from_corners(
            point(start_x, start_y),
            point(end_x, end_y),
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
        let line_index = usize::try_from_line(relative_y / self.line_height);
        let line_index = line_index.min(self.buffer.line_count().saturating_sub(1));
        let line = self.buffer.shaped_cache.get(line_index)?;
        let local_x = point.x - bounds.left();
        let column = line.index_for_x(local_x)?;
        let line_start = self.buffer.line_start_for(line_index);
        Some(
            self.buffer.offset_to_utf16(
                self.buffer
                    .floor_boundary(line_start.saturating_add(column)),
            ),
        )
    }
}

impl Render for TextArea {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id(self.key_context)
            .key_context(self.key_context)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .bg(self.colors.background)
            .text_color(self.colors.foreground)
            .text_size(self.font_size)
            .line_height(self.line_height)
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
            .child(TextAreaElement { input: cx.entity() })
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

/// Converts a non-negative pixel ratio into a line index.
trait PixelsToLine {
    fn try_from_line(value: f32) -> usize;
}

impl PixelsToLine for usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "line indices are clamped to the rendered line count and the ratio is non-negative"
    )]
    fn try_from_line(value: f32) -> usize {
        if value <= 0.0 {
            return 0;
        }
        value as usize
    }
}

struct TextAreaElement {
    input: Entity<TextArea>,
}

struct TextAreaPrepaint {
    lines_start: usize,
    lines: Vec<gpui::ShapedLine>,
    quads: Vec<PaintQuad>,
    shape_style: ShapeStyle,
    style_changed: bool,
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
        let height = input.line_height * input.buffer.line_count();
        style.size.height = if height < input.line_height {
            input.line_height
        } else {
            height
        }
        .into();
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
        let input = self.input.read(cx);
        let font = window.text_style().font();
        let style = ShapeStyle {
            font: font.clone(),
            font_size: input.font_size,
            foreground: input.colors.foreground,
        };
        let style_matches = input.shape_style.as_ref() == Some(&style);
        let line_count = input.buffer.line_count();
        let visible = visible_line_range(bounds, input.line_height, line_count, window);
        let mut lines = Vec::with_capacity(visible.len());
        for line_index in visible.clone() {
            if style_matches && let Some(cached) = input.buffer.shaped_cache.get(line_index) {
                lines.push(cached.clone());
                continue;
            }
            let raw_line = input.buffer.line_str(line_index);
            let run = TextRun {
                len: raw_line.len(),
                font: font.clone(),
                color: input.colors.foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                SharedString::from(raw_line.to_owned()),
                input.font_size,
                &[run],
                None,
            );
            lines.push(line);
        }

        let quads = build_editor_quads(input, visible.start, &lines, bounds, window);

        if input.buffer.reveal == RevealRequest::EnsureCaretVisible {
            reveal_caret_in_viewport(input, line_count, bounds, window);
            self.input
                .update(cx, |input, _cx| input.buffer.reveal = RevealRequest::None);
        }

        TextAreaPrepaint {
            lines_start: visible.start,
            lines,
            quads,
            shape_style: style,
            style_changed: !style_matches,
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
        let line_height = self.input.read(cx).line_height;
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        for (offset, line) in prepaint.lines.iter().enumerate() {
            let index = prepaint.lines_start.saturating_add(offset);
            let origin = bounds.origin + point(px(0.0), line_height * index);
            let paint_result =
                line.paint(origin, line_height, gpui::TextAlign::Left, None, window, cx);
            if let Err(error) = paint_result {
                tracing::warn!(%error, "failed to paint editor line");
            }
        }
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        let lines_start = prepaint.lines_start;
        let lines = std::mem::take(&mut prepaint.lines);
        let shape_style = prepaint.shape_style.clone();
        let style_changed = prepaint.style_changed;
        self.input.update(cx, |input, _cx| {
            if style_changed {
                // Off-screen entries were shaped with the previous font or
                // color; drop them instead of reusing stale glyph runs.
                input.buffer.shaped_cache.invalidate_all();
            }
            for (offset, line) in lines.into_iter().enumerate() {
                input
                    .buffer
                    .shaped_cache
                    .set(lines_start.saturating_add(offset), line);
            }
            input.shape_style = Some(shape_style);
            input.last_bounds = Some(bounds);
        });
    }
}

fn build_editor_quads(
    input: &TextArea,
    lines_start: usize,
    lines: &[gpui::ShapedLine],
    bounds: Bounds<Pixels>,
    window: &Window,
) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    let line_at = |line_index: usize| {
        line_index
            .checked_sub(lines_start)
            .and_then(|offset| lines.get(offset))
    };
    let selection = input.selection_range();
    if !selection.is_empty() {
        let (start_line, start_column) = input.buffer.line_column(selection.start);
        let (end_line, end_column) = input.buffer.line_column(selection.end);
        // A selection can span thousands of off-screen lines; only the visible
        // intersection needs quads.
        let visible_end = lines_start.saturating_add(lines.len()).saturating_sub(1);
        let first_visible = start_line.max(lines_start);
        let last_visible = end_line.min(visible_end);
        if first_visible <= last_visible {
            for line_index in first_visible..=last_visible {
                let Some(line) = line_at(line_index) else {
                    break;
                };
                let start = if line_index == start_line {
                    start_column
                } else {
                    0
                };
                let end = if line_index == end_line {
                    end_column
                } else {
                    line.len()
                };
                let x = line.x_for_index(start);
                let width = line.x_for_index(end) - x;
                if width > px(0.0) {
                    quads.push(fill(
                        Bounds::new(
                            point(
                                bounds.left() + x,
                                bounds.top() + input.line_height * line_index,
                            ),
                            size(width, input.line_height),
                        ),
                        input.colors.selection,
                    ));
                }
            }
        }
    }

    if input.focus_handle.is_focused(window) {
        let (line_index, column) = input.buffer.line_column(input.buffer.cursor);
        if let Some(line) = line_at(line_index) {
            let x = line.x_for_index(column);
            quads.push(fill(
                Bounds::new(
                    point(
                        bounds.left() + x,
                        bounds.top() + input.line_height * line_index,
                    ),
                    size(px(2.0), input.line_height),
                ),
                input.colors.cursor,
            ));
        }
    }

    quads
}

/// Returns the absolute line range that intersects the current paint clip.
fn visible_line_range(
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    line_count: usize,
    window: &Window,
) -> Range<usize> {
    if line_count == 0 || line_height <= px(0.0) {
        return 0..line_count;
    }
    let mask = window.content_mask();
    let visible_top = (mask.bounds.top() - bounds.top()).max(px(0.0));
    let visible_bottom = (mask.bounds.bottom() - bounds.top()).min(bounds.size.height);
    if visible_bottom <= visible_top {
        return 0..0;
    }
    // One line of overscan on each side keeps scrolling smooth while bounding
    // shaping and painting to what is actually on screen.
    let first = usize::try_from_line(visible_top / line_height).saturating_sub(1);
    let last = usize::try_from_line(visible_bottom / line_height)
        .saturating_add(2)
        .min(line_count);
    let first = first.min(line_count);
    if last <= first { 0..0 } else { first..last }
}

fn reveal_caret_in_viewport(
    input: &TextArea,
    line_count: usize,
    bounds: Bounds<Pixels>,
    window: &Window,
) {
    let (caret_line, _column) = input.buffer.line_column(input.buffer.cursor);
    let scroll_bounds = input.scroll_handle.bounds();
    let viewport_height = scroll_bounds.size.height;
    let offset = input.scroll_handle.offset();
    let padding_top = (bounds.top() - offset.y - scroll_bounds.top()).max(px(0.0));
    let max_scroll = input.scroll_handle.max_offset().y;
    let content_height = if max_scroll > px(0.0) {
        viewport_height + max_scroll
    } else {
        input.line_height * line_count + padding_top * 2.0
    };
    let caret_y = if caret_line == 0 {
        px(0.0)
    } else {
        padding_top + input.line_height * caret_line
    };
    let reveal_height = if caret_line.saturating_add(1) == line_count {
        input.line_height + padding_top
    } else {
        input.line_height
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

#[cfg(test)]
mod tests {
    use super::{
        CoalescePolicy, EditOutcome, HISTORY_BYTE_LIMIT, HISTORY_LIMIT, InputMode, LineSlotCache,
        TextAreaHistory, TextBuffer, compute_vertical_reveal_offset, normalize_for_mode,
        rebuild_line_starts, utf8_to_utf16_offset, utf16_to_utf8_offset,
    };
    use gpui::px;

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
        let end = buffer.content.len();
        buffer.cursor = end;
        buffer.anchor = end;
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(buffer.content, "你好ni");
        assert_eq!(buffer.cursor, 8);
        assert_eq!(buffer.anchor, 8);
        assert!(buffer.content.is_char_boundary(buffer.cursor));

        // Case 2 from #64: ASCII prefix "ab", IME composes "にほ" with 2..2.
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("ab");
        buffer.cursor = 2;
        buffer.anchor = 2;
        buffer.replace_and_mark_text_in_range(None, "にほ", Some(&(2..2)));
        assert_eq!(buffer.content, "abにほ");
        assert_eq!(buffer.cursor, 8);
        assert_eq!(buffer.anchor, 8);
        assert!(buffer.content.is_char_boundary(buffer.cursor));

        // Mid-composition selection inside multibyte preedit text.
        buffer.replace_and_mark_text_in_range(None, "にほん", Some(&(1..2)));
        assert_eq!(buffer.content, "abにほん");
        assert_eq!(buffer.anchor, 5);
        assert_eq!(buffer.cursor, 8);
        assert!(buffer.content.is_char_boundary(buffer.anchor));
        assert!(buffer.content.is_char_boundary(buffer.cursor));
    }

    #[test]
    fn cancelled_ime_preedit_does_not_push_undo_or_clear_redo() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hello");
        buffer.cursor = 5;
        buffer.anchor = 5;
        assert_eq!(
            buffer.replace_range(5..5, "!", CoalescePolicy::Separate),
            EditOutcome::Changed
        );
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hello");
        assert_eq!(buffer.history.redo_len(), 1);

        // Start composition and cancel back to original text.
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(buffer.content, "helloni");
        assert_eq!(
            buffer.replace_text_in_range(None, ""),
            EditOutcome::Unchanged
        );
        assert_eq!(buffer.content, "hello");
        assert_eq!(buffer.history.undo_len(), 0);
        assert_eq!(buffer.history.redo_len(), 1);
    }

    #[test]
    fn non_ime_mutators_finalize_open_preedit_cleanly() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hello");
        buffer.cursor = 5;
        buffer.anchor = 5;
        buffer.replace_and_mark_text_in_range(None, "に", Some(&(1..1)));
        assert_eq!(buffer.content, "helloに");

        // Regular edit while preedit is open commits the preedit first.
        assert_eq!(
            buffer.replace_range(8..8, "!", CoalescePolicy::Separate),
            EditOutcome::Changed
        );
        assert_eq!(buffer.content, "helloに!");
        assert!(buffer.preedit.is_none());
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "helloに");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hello");

        // Undo while preedit is open reverts back to baseline.
        buffer.replace_and_mark_text_in_range(None, "あ", Some(&(1..1)));
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hello");
        assert!(buffer.preedit.is_none());
    }

    #[test]
    fn line_starts_and_scoped_boundaries_stay_exact_across_edits() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("alpha\nbeta\ngamma");
        assert_eq!(buffer.line_count(), 3);
        assert_eq!(buffer.line_starts, rebuild_line_starts(&buffer.content));
        assert_eq!(buffer.line_column(0), (0, 0));
        assert_eq!(buffer.line_column(6), (1, 0));
        assert_eq!(buffer.line_column(13), (2, 2));
        assert_eq!(buffer.line_start_for(2), 11);

        // Insert a newline inside line 1 and delete a line break.
        buffer.replace_range(8..8, "\nmid", CoalescePolicy::Separate);
        assert_eq!(buffer.line_starts, rebuild_line_starts(&buffer.content));
        assert_eq!(buffer.line_count(), 4);

        buffer.replace_range(5..6, "", CoalescePolicy::Separate);
        assert_eq!(buffer.line_starts, rebuild_line_starts(&buffer.content));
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
    fn per_line_cache_invalidates_only_touched_lines() {
        let mut buffer: TextBuffer<i32> = TextBuffer::new(InputMode::MultiLine);
        buffer.load_content("line0\nline1\nline2\nline3");
        buffer.shaped_cache.set_all(vec![10, 11, 12, 13]);

        // Edit within line 1: only line 1 is invalidated.
        buffer.replace_range(7..7, "x", CoalescePolicy::Separate);
        assert_eq!(buffer.shaped_cache.get(0), Some(&10));
        assert_eq!(buffer.shaped_cache.get(1), None);
        assert_eq!(buffer.shaped_cache.get(2), Some(&12));
        assert_eq!(buffer.shaped_cache.get(3), Some(&13));

        // Insert a newline in line 1: lines 1 and 2 become dirty, line 0 and trailing lines shift.
        buffer.shaped_cache.set_all(vec![20, 21, 22, 23]);
        buffer.replace_range(8..8, "\n", CoalescePolicy::Separate);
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

        // Typing coalesces within a word and breaks on space/newline.
        for (index, ch) in "hi there".chars().enumerate() {
            let mut one = [0u8; 4];
            let s = ch.encode_utf8(&mut one);
            buffer.replace_range(index..index, s, CoalescePolicy::Allow);
        }
        assert_eq!(buffer.content, "hi there");
        assert_eq!(buffer.history.undo_len(), 2);
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hi ");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hi ");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hi there");

        // Consecutive single-character backspaces coalesce into one undo step.
        for _ in 0..3 {
            let end = buffer.content.len();
            let start = buffer.previous_boundary(end);
            buffer.replace_range(start..end, "", CoalescePolicy::Allow);
        }
        assert_eq!(buffer.content, "hi th");
        assert_eq!(buffer.history.undo_len(), 3);
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hi there");
    }

    #[test]
    fn delta_undo_redo_handles_replace_all_set_content_and_ime() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("hi there");

        // replace_all undo/redo.
        assert_eq!(buffer.replace_all("h", "HH"), 2);
        assert_eq!(buffer.content, "HHi tHHere");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "hi there");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "HHi tHHere");

        // set_content undo/redo.
        buffer.set_content("replaced");
        assert_eq!(buffer.content, "replaced");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "HHi tHHere");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "replaced");

        // IME commit undo/redo.
        buffer.cursor = 8;
        buffer.anchor = 8;
        buffer.replace_and_mark_text_in_range(None, "n", Some(&(1..1)));
        buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
        assert_eq!(
            buffer.replace_text_in_range(None, "你"),
            EditOutcome::Changed
        );
        assert_eq!(buffer.content, "replaced你");
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "replaced");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "replaced你");
    }

    #[test]
    fn history_enforces_byte_and_count_limits_on_undo_and_redo() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        let chunk = "a".repeat(2 * 1024 * 1024);

        // 5 * 2 MiB = 10 MiB > 8 MiB: oldest delta is evicted, leaving 4 entries (8 MiB).
        for _ in 0..5 {
            let end = buffer.content.len();
            buffer.replace_range(end..end, &chunk, CoalescePolicy::Separate);
        }
        assert_eq!(buffer.history.undo_len(), 4);
        assert!(buffer.history.undo_bytes() <= HISTORY_BYTE_LIMIT);

        // Undo remaining 4 entries cleanly and check redo byte bound.
        for _ in 0..4 {
            assert_eq!(buffer.undo(), EditOutcome::Changed);
        }
        assert_eq!(buffer.undo(), EditOutcome::Unchanged);
        assert_eq!(buffer.history.redo_len(), 4);
        assert!(buffer.history.redo_bytes() <= HISTORY_BYTE_LIMIT);

        // Single edit > 8 MiB resets undo safely so delta invariants stay valid.
        let oversized = "b".repeat(HISTORY_BYTE_LIMIT + 1);
        buffer.set_content(&oversized);
        assert_eq!(buffer.history.undo_len(), 0);
        assert_eq!(buffer.history.undo_bytes(), 0);
        assert_eq!(buffer.undo(), EditOutcome::Unchanged);

        // Entry count limit (HISTORY_LIMIT = 256).
        buffer.load_content("");
        for i in 0..(HISTORY_LIMIT + 20) {
            let end = buffer.content.len();
            buffer.replace_range(end..end, &format!("{i}\n"), CoalescePolicy::Separate);
        }
        assert_eq!(buffer.history.undo_len(), HISTORY_LIMIT);
    }

    #[test]
    fn history_export_and_restore_round_trips() {
        let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
        buffer.load_content("alpha");
        buffer.replace_range(5..5, " beta", CoalescePolicy::Separate);
        let exported: TextAreaHistory = std::mem::take(&mut buffer.history);
        assert!(buffer.history.is_empty());
        assert_eq!(exported.undo_len(), 1);

        // Simulate switching to another note and back.
        buffer.load_content("other");
        assert!(buffer.history.is_empty());
        buffer.load_content("alpha beta");
        buffer.history = exported;
        assert_eq!(buffer.undo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "alpha");
        assert_eq!(buffer.redo(), EditOutcome::Changed);
        assert_eq!(buffer.content, "alpha beta");
    }
}
