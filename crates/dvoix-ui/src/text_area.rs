//! Reusable keyboard-first text area with IME, selection, undo, and find support.
//!
//! The widget implements GPUI's [`EntityInputHandler`] so Wayland and X11 IME
//! composition works exactly as it does in native GPUI text fields. It renders
//! either a single-line input or a multi-line Markdown editor depending on
//! [`InputMode`].

use std::ops::Range;

use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextRun, UTF16Selection, Window,
    actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    dvoix_text_area,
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

/// Maximum number of undo snapshots retained by a text area.
const HISTORY_LIMIT: usize = 256;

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
    Changed {
        /// New content.
        content: String,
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

/// One undo snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    content: String,
    cursor: usize,
    anchor: usize,
}

/// Editable text state rendered by a custom GPUI element.
pub struct TextArea {
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    mode: InputMode,
    key_context: &'static str,
    cursor: usize,
    anchor: usize,
    marked_range: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    colors: TextAreaColors,
    font_size: Pixels,
    line_height: Pixels,
    last_lines: Vec<gpui::ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    scroll_handle: gpui::ScrollHandle,
}

impl std::fmt::Debug for TextArea {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TextArea")
            .field("mode", &self.mode)
            .field("len", &self.content.len())
            .field("cursor", &self.cursor)
            .field("anchor", &self.anchor)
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
        Self {
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            mode,
            key_context: "TextArea",
            cursor: 0,
            anchor: 0,
            marked_range: None,
            undo: Vec::new(),
            redo: Vec::new(),
            colors,
            font_size: px(15.0),
            line_height: px(22.0),
            last_lines: Vec::new(),
            last_bounds: None,
            is_selecting: false,
            scroll_handle: gpui::ScrollHandle::new(),
        }
    }

    /// Returns the current content.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Returns the caret byte offset.
    #[must_use]
    pub const fn cursor_offset(&self) -> usize {
        self.cursor
    }

    /// Returns the input mode.
    #[must_use]
    pub const fn mode(&self) -> InputMode {
        self.mode
    }

    /// Returns the selection range in byte offsets.
    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }

    /// Returns whether the text area has focus.
    #[must_use]
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Replaces the content without emitting an event.
    ///
    /// Used when a tab is loaded; user-driven edits go through the action or IME
    /// handlers and do emit [`TextAreaEvent::Changed`].
    pub fn load_content(&mut self, content: impl Into<String>, cx: &mut Context<Self>) {
        self.content = content.into();
        self.cursor = 0;
        self.anchor = 0;
        self.marked_range = None;
        self.undo.clear();
        self.redo.clear();
        cx.notify();
    }

    /// Replaces the content programmatically and emits a change event.
    pub fn set_content(&mut self, content: impl Into<String>, cx: &mut Context<Self>) {
        self.content = content.into();
        self.cursor = self.content.len();
        self.anchor = self.cursor;
        self.marked_range = None;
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
        self.colors = colors;
        cx.notify();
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
    pub fn focus(&self, window: &mut Window) {
        window.focus(&self.focus_handle);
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

    /// Selects the next occurrence of `needle` at or after the caret.
    pub fn select_next_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        let matches = find_all(&self.content, needle);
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
        let matches = find_all(&self.content, needle);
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
        if needle.is_empty() {
            return 0;
        }
        let matches = find_all(&self.content, needle);
        if matches.is_empty() {
            return 0;
        }
        self.push_undo();
        let mut content = String::with_capacity(self.content.len());
        let mut cursor = 0;
        for range in &matches {
            if let Some(prefix) = self.content.get(cursor..range.start) {
                content.push_str(prefix);
            }
            content.push_str(replacement);
            cursor = range.end;
        }
        if let Some(suffix) = self.content.get(cursor..) {
            content.push_str(suffix);
        }
        self.content = content;
        self.cursor = self.content.len();
        self.anchor = self.cursor;
        self.marked_range = None;
        self.emit_changed(cx);
        cx.notify();
        matches.len()
    }

    /// Replaces an explicit byte range programmatically.
    pub fn replace_text_at(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.replace_range(range, text, cx);
    }

    /// Selects an explicit byte range.
    pub fn set_selection(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.anchor = self.floor_boundary(start);
        self.cursor = self.floor_boundary(end);
        self.marked_range = None;
        cx.notify();
    }

    fn emit_changed(&self, cx: &mut Context<Self>) {
        cx.emit(TextAreaEvent::Changed {
            content: self.content.clone(),
        });
    }

    fn push_undo(&mut self) {
        if self.undo.len() >= HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot {
            content: self.content.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.redo.clear();
    }

    fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let text = match self.mode {
            InputMode::SingleLine => text.replace(['\n', '\r'], " "),
            InputMode::MultiLine => text.to_owned(),
        };
        self.push_undo();
        let mut content = String::with_capacity(self.content.len().saturating_add(text.len()));
        if let Some(prefix) = self.content.get(..start) {
            content.push_str(prefix);
        }
        content.push_str(&text);
        if let Some(suffix) = self.content.get(end..) {
            content.push_str(suffix);
        }
        self.content = content;
        self.cursor = start.saturating_add(text.len());
        self.anchor = self.cursor;
        self.marked_range = None;
        self.emit_changed(cx);
        cx.notify();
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
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let offset = self.floor_boundary(offset);
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    fn line_bounds(&self, offset: usize) -> (usize, usize) {
        let offset = self.floor_boundary(offset);
        let start = self.content.get(..offset).and_then(|before| {
            before
                .rfind('\n')
                .map_or(Some(0), |index| Some(index.saturating_add(1)))
        });
        let start = start.unwrap_or(0);
        let end = self
            .content
            .get(offset..)
            .and_then(|after| after.find('\n').map(|index| offset.saturating_add(index)))
            .unwrap_or(self.content.len());
        (start, end)
    }

    fn line_column(&self, offset: usize) -> (usize, usize) {
        let offset = self.floor_boundary(offset);
        let (line_start, _line_end) = self.line_bounds(offset);
        let before = self.content.get(..offset).unwrap_or_default();
        let line = before.bytes().filter(|byte| *byte == b'\n').count();
        (line, offset.saturating_sub(line_start))
    }

    fn line_start_for(&self, line: usize) -> usize {
        let mut start = 0;
        for (index, segment) in self.content.split('\n').enumerate() {
            if index == line {
                return start;
            }
            start = start.saturating_add(segment.len()).saturating_add(1);
        }
        self.content.len()
    }

    fn line_count(&self) -> usize {
        self.content.split('\n').count().max(1)
    }

    fn move_horizontal(
        &mut self,
        direction: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        let target = if direction == HorizontalDirection::Left {
            self.previous_boundary(self.cursor)
        } else {
            self.next_boundary(self.cursor)
        };
        self.cursor = target;
        if selection == SelectionMode::Move {
            self.anchor = target;
        }
        cx.notify();
    }

    fn move_vertical(
        &mut self,
        direction: VerticalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        match self.mode {
            InputMode::SingleLine => {
                let target = if direction == VerticalDirection::Up {
                    0
                } else {
                    self.content.len()
                };
                self.cursor = target;
                if selection == SelectionMode::Move {
                    self.anchor = target;
                }
            }
            InputMode::MultiLine => {
                let (line, column) = self.line_column(self.cursor);
                let target_line = if direction == VerticalDirection::Up {
                    line.saturating_sub(1)
                } else {
                    line.saturating_add(1)
                        .min(self.line_count().saturating_sub(1))
                };
                let start = self.line_start_for(target_line);
                let (_, end) = self.line_bounds(start);
                let target = start.saturating_add(column).min(end);
                self.cursor = self.floor_boundary(target);
                if selection == SelectionMode::Move {
                    self.anchor = self.cursor;
                }
            }
        }
        cx.notify();
    }

    fn move_home(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.mode {
            InputMode::SingleLine => 0,
            InputMode::MultiLine => self.line_bounds(self.cursor).0,
        };
        self.cursor = target;
        if selection == SelectionMode::Move {
            self.anchor = target;
        }
        cx.notify();
    }

    fn move_end(&mut self, selection: SelectionMode, cx: &mut Context<Self>) {
        let target = match self.mode {
            InputMode::SingleLine => self.content.len(),
            InputMode::MultiLine => self.line_bounds(self.cursor).1,
        };
        self.cursor = target;
        if selection == SelectionMode::Move {
            self.anchor = target;
        }
        cx.notify();
    }

    fn backspace(&mut self, _: &Backspace, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let start = self.previous_boundary(range.start);
            self.replace_range(start..range.start, "", cx);
        } else {
            self.replace_range(range, "", cx);
        }
    }

    fn delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if range.is_empty() {
            let end = self.next_boundary(range.end);
            self.replace_range(range.end..end, "", cx);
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

    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.cursor = self.content.len();
        cx.notify();
    }

    fn home(&mut self, _: &Home, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_home(SelectionMode::Move, cx);
    }

    fn end(&mut self, _: &End, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_end(SelectionMode::Move, cx);
    }

    fn insert_newline(&mut self, _: &InsertNewline, _window: &mut Window, cx: &mut Context<Self>) {
        match self.mode {
            InputMode::SingleLine => cx.emit(TextAreaEvent::Submitted {
                content: self.content.clone(),
            }),
            InputMode::MultiLine => self.insert_text("\n", cx),
        }
    }

    fn insert_tab(&mut self, _: &InsertTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == InputMode::MultiLine {
            self.insert_text("    ", cx);
        }
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.insert_text(&text, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self.content.get(range) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        let range = self.selection_range();
        if let Some(selected) = self.content.get(range.clone()) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(selected.to_owned()));
            self.replace_range(range, "", cx);
        }
    }

    fn undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.undo.pop() else {
            return;
        };
        self.redo.push(Snapshot {
            content: self.content.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.content = snapshot.content;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.marked_range = None;
        self.emit_changed(cx);
        cx.notify();
    }

    fn redo(&mut self, _: &Redo, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.redo.pop() else {
            return;
        };
        self.undo.push(Snapshot {
            content: self.content.clone(),
            cursor: self.cursor,
            anchor: self.anchor,
        });
        self.content = snapshot.content;
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.marked_range = None;
        self.emit_changed(cx);
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle);
        self.is_selecting = true;
        let offset = self.offset_for_position(event.position);
        self.cursor = offset;
        if !event.modifiers.shift {
            self.anchor = offset;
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
            self.cursor = self.offset_for_position(event.position);
            cx.notify();
        }
    }

    fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return self.content.len();
        };
        if self.content.is_empty() {
            return 0;
        }
        if position.y < bounds.top() {
            return 0;
        }
        let relative_y = position.y - bounds.top();
        let line_index = usize::try_from_line(relative_y / self.line_height);
        let line_index = line_index.min(self.last_lines.len().saturating_sub(1));
        let Some(line) = self.last_lines.get(line_index) else {
            return self.content.len();
        };
        let local_x = position.x - bounds.left();
        let column = line.index_for_x(local_x).unwrap_or(line.len());
        let line_start = self.line_start_for(line_index);
        self.floor_boundary(line_start.saturating_add(column))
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
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        self.content.get(range).map(ToOwned::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection_range()),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        self.replace_range(range, new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection_range());
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        self.push_undo();
        let mut content = String::with_capacity(self.content.len().saturating_add(new_text.len()));
        if let Some(prefix) = self.content.get(..start) {
            content.push_str(prefix);
        }
        content.push_str(new_text);
        if let Some(suffix) = self.content.get(end..) {
            content.push_str(suffix);
        }
        self.content = content;
        let replacement_end = start.saturating_add(new_text.len());
        self.marked_range = (!new_text.is_empty()).then_some(start..replacement_end);
        self.cursor = new_selected_range_utf16
            .as_ref()
            .map_or(replacement_end, |range| {
                start.saturating_add(self.range_from_utf16(range).end)
            });
        self.anchor = new_selected_range_utf16
            .as_ref()
            .map_or(replacement_end, |range| {
                start.saturating_add(self.range_from_utf16(range).start)
            });
        self.emit_changed(cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let (start_line, start_column) = self.line_column(range.start);
        let (end_line, end_column) = self.line_column(range.end);
        let start_layout = self.last_lines.get(start_line)?;
        let end_layout = self.last_lines.get(end_line)?;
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
        let line_index = line_index.min(self.last_lines.len().saturating_sub(1));
        let line = self.last_lines.get(line_index)?;
        let local_x = point.x - bounds.left();
        let column = line.index_for_x(local_x)?;
        let line_start = self.line_start_for(line_index);
        Some(self.offset_to_utf16(self.floor_boundary(line_start.saturating_add(column))))
    }
}

impl TextArea {
    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset: usize = 0;
        let mut utf16_count: usize = 0;
        for character in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count = utf16_count.saturating_add(character.len_utf16());
            utf8_offset = utf8_offset.saturating_add(character.len_utf8());
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset: usize = 0;
        let mut utf8_count: usize = 0;
        for character in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count = utf8_count.saturating_add(character.len_utf8());
            utf16_offset = utf16_offset.saturating_add(character.len_utf16());
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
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

impl IntoElement for TextAreaElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct TextAreaPrepaint {
    lines: Vec<gpui::ShapedLine>,
    quads: Vec<PaintQuad>,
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
        let height = input.line_height * input.line_count();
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
        let text_style = window.text_style();
        let font = text_style.font();
        let mut lines = Vec::with_capacity(input.line_count());
        for raw_line in input.content.split('\n') {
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
        if lines.is_empty() {
            let line = window.text_system().shape_line(
                SharedString::default(),
                input.font_size,
                &[TextRun {
                    len: 0,
                    font,
                    color: input.colors.muted,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            lines.push(line);
        }

        let mut quads = Vec::new();
        let selection = input.selection_range();
        if !selection.is_empty() {
            let (start_line, start_column) = input.line_column(selection.start);
            let (end_line, end_column) = input.line_column(selection.end);
            for line_index in start_line..=end_line {
                let Some(line) = lines.get(line_index) else {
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

        if input.focus_handle.is_focused(window) {
            let (line_index, column) = input.line_column(input.cursor);
            if let Some(line) = lines.get(line_index) {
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

        TextAreaPrepaint { lines, quads }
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
        for (index, line) in prepaint.lines.iter().enumerate() {
            let origin = bounds.origin + point(px(0.0), line_height * index);
            let paint_result = line.paint(origin, line_height, window, cx);
            if let Err(error) = paint_result {
                tracing::warn!(%error, "failed to paint editor line");
            }
        }
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        let lines = std::mem::take(&mut prepaint.lines);
        let bounds = Some(bounds);
        self.input.update(cx, |input, _cx| {
            input.last_lines = lines;
            input.last_bounds = bounds;
        });
    }
}
