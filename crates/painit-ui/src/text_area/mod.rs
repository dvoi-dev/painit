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
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, Context, Corners, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextRun,
    TransformationMatrix, UTF16Selection, Window, actions, div, fill, point, prelude::*, px, quad,
    relative, size,
};
use painit_core::CursorPosition;
use painit_core::spellcheck::{Misspelling, SpellChecker};
use painit_core::text::EditKind;

use crate::editor_fold::{FoldOptions, Foldable, Folds};
use crate::editor_line::{BaseMetrics, EditorLine, FoldState, LineKey, LinePosition, ShapeContext};
use crate::editor_lines::{Lines, Splice};
use crate::editor_preview::{
    self, Contexts, EditorChrome, LineContext, LineKind, PreviewRequest, indent_columns,
};
use crate::editor_widgets;
use crate::icons::IconName;
use crate::preview::{EmbedResolver, LinkHoverHandler};
use crate::theme::{FONT_TEXT, FONT_UI_SMALL, LINE_HEIGHT_NORMAL, Theme};

mod buffer;

use buffer::TextBuffer;

mod element;
mod input;
mod layout;

#[cfg(test)]
mod tests;

use element::{content_width, line_origin_x, line_point};
use input::{VimClipboard, vim_key};

actions!(
    painit_text_area,
    [
        Backspace,
        Delete,
        MoveLeft,
        MoveRight,
        MoveUp,
        MoveDown,
        MoveWordLeft,
        MoveWordRight,
        MoveParagraphUp,
        MoveParagraphDown,
        MoveDocumentStart,
        MoveDocumentEnd,
        MovePageUp,
        MovePageDown,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectWordLeft,
        SelectWordRight,
        SelectParagraphUp,
        SelectParagraphDown,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectPageUp,
        SelectPageDown,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteToLineStart,
        Paste,
        Cut,
        Copy,
        InsertNewline,
        InsertTab,
        Undo,
        Redo,
    ]
);

/// What the find bar shows beside its query: the match count and which match
/// the selection is on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindSummary {
    /// How many matches the query has.
    pub total: usize,
    /// The current match, one-based, when the selection is on one.
    pub current: Option<usize>,
    /// The regular expression error, when the query does not compile.
    pub error: Option<String>,
}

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

/// How clipboard text is inserted into the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteMode {
    /// Smart Markdown paste (e.g., wraps a pasted URL over a text selection).
    Smart,
    /// Inserts clipboard text verbatim without Markdown link wrapping.
    PlainText,
}

/// Event emitted by [`TextArea`] after user edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextAreaEvent {
    /// A paste was still converting when the note or the caret changed, so
    /// nothing was inserted; the user has to be told.
    PasteDropped,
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
    /// The pointer entered or left a link in Live Preview.
    LinkHovered {
        /// The link target under the pointer, or `None` when it left one.
        target: Option<String>,
        /// Window coordinates of the pointer.
        position: Point<Pixels>,
    },
    /// The user right-clicked inside a multi-line editor.
    ContextMenuRequested {
        /// Window coordinates where the context menu should open.
        position: Point<Pixels>,
        /// Link target directly under the click, if any.
        link_target: Option<String>,
        /// Misspelled word directly under the click, if any.
        misspelling: Option<Misspelling>,
    },
    /// An image on the clipboard, to be saved as an attachment by its host.
    PasteImage {
        /// The clipboard image format's file extension (for example `png`).
        extension: String,
        /// The encoded image bytes.
        bytes: Vec<u8>,
    },
    /// Local files on the clipboard (a file manager copy), to be imported as
    /// attachments by the host.
    PasteFiles {
        /// Absolute paths of the copied files.
        paths: Vec<PathBuf>,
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

/// Returns the GPUI scroll offset (`<= 0`) that centres the caret's row in the
/// viewport, for typewriter mode.
///
/// The offset is clamped to the scrollable range. `None` means there is nothing
/// to scroll (the content fits the viewport or the viewport has no height).
#[must_use]
pub fn compute_typewriter_offset(
    caret_y: Pixels,
    line_height: Pixels,
    viewport_height: Pixels,
    content_height: Pixels,
) -> Option<Pixels> {
    if viewport_height <= px(0.0) || content_height <= viewport_height {
        return None;
    }
    let max_scroll = (content_height - viewport_height).max(px(0.0));
    let centre = caret_y + line_height * 0.5 - viewport_height * 0.5;
    Some(-centre.clamp(px(0.0), max_scroll))
}

/// Whether a right-click should move the caret to `click_offset`.
///
/// A click inside an active selection keeps that selection so menu actions
/// such as Cut, Copy, and Clear formatting can act on it.
#[must_use]
pub fn should_move_caret_on_context_click(selection: Range<usize>, click_offset: usize) -> bool {
    selection.is_empty() || !(selection.start..=selection.end).contains(&click_offset)
}

/// Marks clipboard text painit wrote itself. Only painit's own process can read
/// it back, which tells a paste that there are no other formats to look for.
const OWN_CLIPBOARD_MARK: &str = "painit";

fn own_clipboard_item(text: String) -> gpui::ClipboardItem {
    gpui::ClipboardItem::new_string_with_metadata(text, OWN_CLIPBOARD_MARK.to_owned())
}

/// What GPUI itself returned for a paste.
#[derive(Debug, Default)]
struct PasteSource {
    paths: Vec<std::path::PathBuf>,
    /// Extension and bytes of a copied picture.
    image: Option<(String, Vec<u8>)>,
    text: Option<String>,
}

/// Copied HTML from this size converts in the background.
const BACKGROUND_HTML_BYTES: usize = 64 * 1024;

/// The text a paste should insert.
///
/// In multi-line Smart mode a single-line `http://` or `https://` URL pasted
/// over a non-empty single-line selection becomes a Markdown link around that
/// selection. All other pastes insert the clipboard text
/// unchanged.
#[must_use]
pub fn paste_replacement(
    mode: InputMode,
    paste_mode: PasteMode,
    selected: &str,
    clipboard: &str,
) -> String {
    if mode != InputMode::MultiLine || paste_mode != PasteMode::Smart {
        return clipboard.to_owned();
    }
    let url = clipboard.trim();
    let is_url = !url.is_empty()
        && (url.starts_with("http://") || url.starts_with("https://"))
        && !url.chars().any(char::is_whitespace);
    let selection_is_line = !selected.is_empty() && !selected.contains(['\r', '\n']);
    if is_url && selection_is_line {
        format!("[{selected}]({url})")
    } else {
        clipboard.to_owned()
    }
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

/// Which lines [`TextArea::update_lines`] may rewrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateScope {
    /// Every line.
    Everything,
    /// Every line but the caret's, which the user may still be typing.
    ExceptCaretLine,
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

/// The status shown when a paste had to be given up.
pub(crate) const PASTE_DROPPED_STATUS: &str =
    "Paste cancelled: the note changed while converting it. Paste again";

/// Exported undo and redo history for a [`TextArea`].
pub use painit_core::text::TextHistory as TextAreaHistory;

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
    /// Counts loads that replaced the text, so a finished background read can
    /// tell whether it still belongs to the note on screen.
    loads: u64,
    scroll_handle: gpui::ScrollHandle,
    vim: Option<painit_core::text::Vim>,
    chrome: EditorChrome,
    live_preview: bool,
    /// Focus mode dims paragraphs away from the caret and hides editor chrome.
    focus_mode: bool,
    /// Typewriter mode keeps the caret's row centred in the viewport.
    typewriter: bool,
    /// Zero-based line range of the paragraph holding the caret, refreshed
    /// before rows are laid out while focus mode is on.
    active_paragraph: Range<usize>,
    fold_options: FoldOptions,
    folds: Folds,
    /// The [`crate::code_highlight::revision`] that `contexts` has seen.
    highlight_revision: u64,
    /// The lines `contexts` and `blocks` describe, as of `lines_revision`.
    lines: Lines,
    lines_revision: u64,
    visible_lines: Vec<usize>,
    contexts: Contexts,
    blocks: editor_widgets::Blocks,
    /// The caret offset vertical movement left behind and the pixel column
    /// it aims for, so crossing a short line does not lose the column.
    goal: Option<(usize, Pixels)>,
    /// Whether every height in `rows` was measured rather than estimated.
    layout_settled: bool,
    widgets: Vec<editor_widgets::Widget>,
    rows: editor_widgets::Rows,
    /// What `rows` and `widgets` were built from, to redo only what changed.
    layout: layout::LayoutCache,
    /// Lines hidden under closed folds.
    folded: Vec<usize>,
    /// The width `render` laid the rows out for, until `prepaint` uses it.
    rendered_width: Option<Pixels>,
    theme: Theme,
    embed_source: Option<Rc<dyn EmbedResolver>>,
    /// Called when the pointer enters or leaves a link in Live Preview.
    link_hover: Option<LinkHoverHandler>,
    /// The link target currently under the pointer, to report changes once.
    hovered_link: Option<String>,
    /// Reads the clipboard formats GPUI does not expose (HTML, copied files).
    clipboard_reader: Option<Arc<dyn Fn() -> crate::backend::NativeClipboard + Send + Sync>>,
    /// Whether pasted HTML is converted to Markdown (`autoConvertHtml`).
    auto_convert_html: bool,
    /// Whether Enter and Tab apply list rules (`smartIndentList`).
    smart_lists: painit_core::text::SmartLists,
    /// The active spellchecker, when spellcheck is on.
    spellcheck: Option<Arc<SpellChecker>>,
    /// Counts spellchecker changes, so cached shaped lines are redone.
    spellcheck_revision: u64,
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
            loads: 0,
            scroll_handle: gpui::ScrollHandle::new(),
            vim: None,
            chrome: EditorChrome {
                indent_guides: multiline,
                ..EditorChrome::default()
            },
            live_preview: multiline,
            focus_mode: false,
            typewriter: false,
            active_paragraph: 0..1,
            fold_options: FoldOptions::default(),
            folds: Folds::default(),
            lines: Lines::default(),
            lines_revision: 0,
            visible_lines: vec![0],
            highlight_revision: 0,
            contexts: Contexts::default(),
            blocks: editor_widgets::Blocks::default(),
            goal: None,
            layout_settled: true,
            widgets: Vec::new(),
            rows: editor_widgets::Rows::default(),
            layout: layout::LayoutCache::default(),
            folded: Vec::new(),
            rendered_width: None,
            theme: Theme::default(),
            embed_source: None,
            link_hover: None,
            hovered_link: None,
            clipboard_reader: None,
            auto_convert_html: true,
            smart_lists: painit_core::text::SmartLists::Enabled,
            spellcheck: None,
            spellcheck_revision: 0,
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
        self.buffer.core.forget_planted();
        self.buffer.set_cursor_position(position);
        cx.notify();
    }

    /// Returns the selection range in byte offsets.
    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        self.buffer.selection_range()
    }

    /// Returns whether any text is currently selected.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        !self.selection_range().is_empty()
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
        if text != self.buffer.content() {
            self.loads = self.loads.wrapping_add(1);
        }
        self.buffer.load_content(&text);
        if let Some(vim) = &mut self.vim {
            vim.reset();
        }
        self.refresh_folds();
        cx.notify();
    }

    /// Loads a newer version of the same text, as another window or a save
    /// writes it, as one undo step, and leaves the caret where it was in the
    /// text. An open composition survives when nothing else changed.
    pub fn sync_content(&mut self, content: &str, generation: u64, cx: &mut Context<Self>) {
        self.generation = generation;
        if content != self.buffer.content() && !self.buffer.composes_over(content) {
            self.loads = self.loads.wrapping_add(1);
            self.buffer.sync_content(content);
        }
        self.refresh_folds();
        cx.notify();
    }

    /// Rewrites the lines that differ from `content` as one undo step and
    /// leaves the caret where it was in the text.
    pub fn update_lines(&mut self, content: &str, scope: UpdateScope, cx: &mut Context<Self>) {
        let kept = match scope {
            UpdateScope::Everything => None,
            UpdateScope::ExceptCaretLine => Some(self.buffer.line_column(self.buffer.cursor()).0),
        };
        if self.buffer.update_lines(content, kept) == EditOutcome::Changed {
            self.emit_changed(cx);
        }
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

    /// Sets the callback that reports link hover changes in Live Preview.
    pub fn set_link_hover_handler(
        &mut self,
        handler: Option<LinkHoverHandler>,
        cx: &mut Context<Self>,
    ) {
        self.link_hover = handler;
        cx.notify();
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

    /// Where embeds are read from.
    #[cfg(test)]
    pub(crate) fn embed_source(&self) -> Option<Rc<dyn EmbedResolver>> {
        self.embed_source.clone()
    }

    /// Hands Live Preview the vault resolver for image and note widgets.
    pub fn set_embed_source(
        &mut self,
        source: Option<Rc<dyn EmbedResolver>>,
        cx: &mut Context<Self>,
    ) {
        self.embed_source = source;
        self.layout.invalidate();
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
            self.buffer.escape_table_cells = enabled && self.buffer.mode == InputMode::MultiLine;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Supplies the reader for clipboard formats GPUI does not expose: rich
    /// HTML and files copied in a file manager.
    pub fn set_clipboard_reader(
        &mut self,
        reader: Arc<dyn Fn() -> crate::backend::NativeClipboard + Send + Sync>,
    ) {
        self.clipboard_reader = Some(reader);
    }

    /// Sets whether Enter and Tab apply Markdown list and quote rules.
    pub const fn set_smart_lists(&mut self, smart_lists: painit_core::text::SmartLists) {
        self.smart_lists = smart_lists;
    }

    /// Replaces the active spellchecker, or turns spellcheck off with `None`.
    pub fn set_spellcheck(&mut self, checker: Option<Arc<SpellChecker>>, cx: &mut Context<Self>) {
        let changed = match (&self.spellcheck, &checker) {
            (Some(old), Some(new)) => !Arc::ptr_eq(old, new),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.spellcheck = checker;
            self.spellcheck_revision = self.spellcheck_revision.wrapping_add(1);
            self.buffer.shaped_cache.invalidate_all();
            self.layout.invalidate();
            cx.notify();
        }
    }

    /// Re-checks lines after the active checker's custom words changed.
    pub fn invalidate_spellcheck(&mut self, cx: &mut Context<Self>) {
        self.spellcheck_revision = self.spellcheck_revision.wrapping_add(1);
        self.buffer.shaped_cache.invalidate_all();
        self.layout.invalidate();
        cx.notify();
    }

    /// The active spellchecker, if any.
    #[must_use]
    pub fn spellchecker(&self) -> Option<Arc<SpellChecker>> {
        self.spellcheck.clone()
    }

    /// Whether pasted rich HTML is converted to Markdown (`autoConvertHtml`).
    pub fn set_auto_convert_html(&mut self, setting: impl Into<Toggle>, cx: &mut Context<Self>) {
        let enabled = setting.into().is_on();
        if self.auto_convert_html != enabled {
            self.auto_convert_html = enabled;
            cx.notify();
        }
    }

    /// Whether focus mode is on.
    #[must_use]
    pub const fn focus_mode_enabled(&self) -> bool {
        self.focus_mode
    }

    /// Turns focus mode on or off: paragraphs away from the caret dim.
    pub fn set_focus_mode(&mut self, setting: impl Into<Toggle>, cx: &mut Context<Self>) {
        let enabled = setting.into().is_on();
        if self.focus_mode != enabled {
            self.focus_mode = enabled;
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Whether typewriter mode is on.
    #[must_use]
    pub const fn typewriter_enabled(&self) -> bool {
        self.typewriter
    }

    /// Turns typewriter mode on or off: the caret's line stays centred.
    pub fn set_typewriter(&mut self, setting: impl Into<Toggle>, cx: &mut Context<Self>) {
        let enabled = setting.into().is_on();
        if self.typewriter != enabled {
            self.typewriter = enabled;
            self.rows = editor_widgets::Rows::default();
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
        }
    }

    /// Applies a prepared multi-edit plan as one undo step.
    pub fn apply_edit_plan(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        selection: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let changed = self
            .buffer
            .core
            .edit_many(edits, selection.end, Some(selection.start));
        self.after_core_edit(changed.into(), cx);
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
        if self.folds.toggle(&self.foldables(), line) {
            self.rebuild_visible_lines();
            self.reveal_caret_row();
            self.buffer.shaped_cache.invalidate_all();
            cx.notify();
        }
    }

    /// Whether the fold starting on a zero-based buffer line is closed.
    #[must_use]
    pub fn is_folded_at(&self, line: usize) -> bool {
        self.folded.binary_search(&line).is_ok()
    }

    /// Closes every foldable heading and list.
    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        self.folds.fold_all(&self.foldables());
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

    /// Closes every heading fold, leaving list folds as they are.
    pub fn fold_headings(&mut self, cx: &mut Context<Self>) {
        self.folds.fold_headings(&self.foldables());
        self.rebuild_visible_lines();
        self.reveal_caret_row();
        self.buffer.shaped_cache.invalidate_all();
        cx.notify();
    }

    /// Opens every heading fold, leaving list folds as they are.
    pub fn unfold_headings(&mut self, cx: &mut Context<Self>) {
        self.folds.unfold_headings();
        self.rebuild_visible_lines();
        self.buffer.shaped_cache.invalidate_all();
        cx.notify();
    }

    /// Brings everything derived from the text up to date after an edit.
    fn refresh_folds(&mut self) {
        self.refresh_lines();
        if self.apply_folds() {
            self.invalidate_rows();
        }
    }

    /// Classifies again the lines the last edits can have changed.
    fn refresh_lines(&mut self) {
        self.lines_revision = self.buffer.core.revision();
        let Some(change) = self.lines.update(self.buffer.content()) else {
            return;
        };
        let (mut rescanned, mut blocks_changed) = (change, false);
        if self.buffer.mode == InputMode::MultiLine {
            let classified = self.contexts.update(&self.lines, change);
            let (scanned, differs) = self.blocks.update(&self.lines, change);
            // Both cover `change`, so they cover one stretch together.
            rescanned = Splice {
                first: classified.first.min(scanned.first),
                old_end: classified.old_end.max(scanned.old_end),
                new_end: classified.new_end.max(scanned.new_end),
            };
            blocks_changed = differs;
            #[cfg(test)]
            {
                self.layout.work.lines_classified += classified.new_end - classified.first;
                self.layout.work.lines_scanned += scanned.new_end - scanned.first;
            }
        } else {
            self.contexts = Contexts::default();
        }
        self.layout.edited(rescanned, blocks_changed);
        // Line numbers or widgets moved, so the rows no longer describe them.
        if blocks_changed || change.old_end != change.new_end {
            self.rows.rows.clear();
        }
    }

    /// Hides the lines under closed folds and returns whether that changes
    /// more than lines appearing or going at the end.
    fn apply_folds(&mut self) -> bool {
        let count = self.lines.len();
        let closed = crate::editor_fold::closed_folds(
            &mut self.folds,
            &self.lines,
            &self.contexts.lines,
            self.fold_options,
        );
        if closed.is_empty() && self.folded.is_empty() {
            let shown = self.visible_lines.len();
            self.visible_lines.truncate(count);
            self.visible_lines.extend(shown..count);
            return false;
        }
        let mut visible = Vec::with_capacity(count);
        // The first line no fold has decided about yet.
        let mut next = 0;
        for &(line, end) in &closed {
            // A fold inside a closed one shows nothing of its own.
            if line >= next {
                visible.extend(next..=line);
            }
            next = next.max(end.saturating_add(1));
        }
        visible.extend(next..count);
        let folded: Vec<usize> = closed.iter().map(|(line, _)| *line).collect();
        let changed = visible != self.visible_lines || folded != self.folded;
        self.visible_lines = visible;
        self.folded = folded;
        changed
    }

    fn foldables(&self) -> Vec<Foldable> {
        crate::editor_fold::foldables_in(&self.lines, &self.contexts.lines, self.fold_options)
    }

    /// The innermost and outermost closed folds that hide `line`.
    fn folds_over(&self, line: usize) -> Option<(usize, usize)> {
        if self.folded.is_empty() {
            return None;
        }
        let foldables = self.foldables();
        let mut over = foldables
            .iter()
            .filter(|foldable| {
                foldable.line < line
                    && foldable.end >= line
                    && self.folded.binary_search(&foldable.line).is_ok()
            })
            .map(|foldable| foldable.line);
        let outermost = over.next()?;
        Some((over.next_back().unwrap_or(outermost), outermost))
    }

    fn invalidate_rows(&mut self) {
        self.layout.invalidate();
        self.rows = editor_widgets::Rows::default();
    }

    fn rebuild_visible_lines(&mut self) {
        self.apply_folds();
        self.invalidate_rows();
    }

    /// The selection while it should reveal Markdown markers: as long as the
    /// editor has focus, or keeps a selection such as a search match.
    fn revealed_selection(&self, window: &Window) -> Option<Range<usize>> {
        let selection = self.selection_range();
        (self.is_focused(window) || !selection.is_empty()).then_some(selection)
    }

    fn line_key(&self, line: usize, revealed: Option<&Range<usize>>) -> LineKey {
        let context = self.contexts.lines.get(line).cloned().unwrap_or_default();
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
            folded: if self.folded.binary_search(&line).is_ok() {
                FoldState::Folded
            } else {
                FoldState::Open
            },
            position: if line == 0 {
                LinePosition::First
            } else {
                LinePosition::Later
            },
            dimmed: self.focus_mode && !self.active_paragraph.contains(&line),
            spellcheck: self.spellcheck_revision,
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
                spellcheck: self.spellcheck.as_deref(),
            },
            window,
        ));
        self.buffer.shaped_cache.set(line, Rc::clone(&shaped));
        shaped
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
        if let Some((innermost, _)) = self.folds_over(line) {
            self.folds.unfold(&self.foldables(), innermost);
            self.rebuild_visible_lines();
        }
    }

    /// Moves the caret to the fold start when a closed fold swallowed it.
    fn reveal_caret_row(&mut self) {
        let line = self.buffer.line_column(self.buffer.cursor()).0;
        if self.row_of_line(line).is_some() {
            return;
        }
        // The outermost closed fold is the visible ancestor; moving the caret
        // into an inner fold hidden under it would make the next prepaint
        // reopen the outer one.
        let start = self
            .folds_over(line)
            .map_or(line, |(_, outermost)| outermost);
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

    /// Whether an input method is composing text that is not yet committed.
    #[must_use]
    pub(crate) const fn is_composing(&self) -> bool {
        self.buffer.preedit.is_some()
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

    /// Inserts text at the caret, replacing the selection. With several
    /// cursors, the same text goes into every selection as one undo step.
    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.buffer.core.extra.is_empty() {
            let range = self.selection_range();
            self.replace_range(range, text, cx);
            return;
        }
        if self.buffer.insert_at_cursors(text, EditKind::Typing) == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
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

    /// `editor:set-heading`: cycles the selected lines through body and the
    /// six heading levels.
    pub fn toggle_heading(&mut self, cx: &mut Context<Self>) {
        let changed = self.buffer.core.toggle_heading();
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

    /// One of the six insert-block commands at the primary caret.
    pub fn insert_block(&mut self, kind: painit_core::text::BlockInsert, cx: &mut Context<Self>) {
        let changed = self.buffer.core.insert_block(kind);
        self.after_core_edit(changed.into(), cx);
    }

    /// Runs one of the table commands at the caret.
    pub fn table_command(
        &mut self,
        command: painit_core::text::TableCommand,
        cx: &mut Context<Self>,
    ) -> bool {
        let changed = self.buffer.core.table_command(command);
        self.after_core_edit(changed.into(), cx);
        changed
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

    fn select_table_cell(&mut self, row: usize, col: usize, cx: &mut Context<Self>) -> bool {
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let Some(range) = painit_core::text::table::cell_bounds(&at, row, col) else {
            return false;
        };
        self.buffer.core.set_cursor(range.end, Some(range.start));
        self.buffer.core.forget_planted();
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    /// Moves the selection to the adjacent cell in Live Preview's table grid.
    ///
    /// Tab at the last cell grows the table by one row and lands in the new
    /// row's first cell. The arrows leave the table at its outer edges.
    pub fn table_move_cell(
        &mut self,
        direction: painit_core::text::CellStep,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let (row, col) = match painit_core::text::cell_step(&at, direction) {
            Some(cell) => cell,
            None if direction == painit_core::text::CellStep::Next => {
                let new_row = at.row.saturating_add(1);
                if !self.table_command(painit_core::text::TableCommand::RowAfter, cx) {
                    return false;
                }
                (new_row, 0)
            }
            None if direction == painit_core::text::CellStep::Previous => {
                cx.notify();
                return true;
            }
            None => return self.leave_table(direction, cx),
        };
        self.select_table_cell(row, col, cx)
    }

    /// Enter in a table grid: insert a row below and select its cell.
    pub fn table_enter(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let target_row = at.row.saturating_add(1);
        let target_col = at.col;
        if !self
            .buffer
            .core
            .table_command(painit_core::text::TableCommand::RowAfter)
        {
            return false;
        }
        self.after_core_edit(EditOutcome::Changed, cx);
        self.select_table_cell(target_row, target_col, cx)
    }

    /// Moves the caret out of a table onto the line before or after it.
    fn leave_table(
        &mut self,
        direction: painit_core::text::CellStep,
        cx: &mut Context<Self>,
    ) -> bool {
        use painit_core::text::CellStep;
        let backwards = match direction {
            CellStep::Up | CellStep::Left => true,
            CellStep::Down | CellStep::Right => false,
            CellStep::Next | CellStep::Previous => return false,
        };
        let (line, _) = self.buffer.line_column(self.buffer.cursor());
        let Some(widget) = self.table_widget_for_line(line) else {
            return false;
        };
        let target = if backwards {
            widget.start.checked_sub(1).map(|previous| {
                let start = self.buffer.line_start_for(previous);
                self.buffer.line_bounds(start).1
            })
        } else {
            let next = widget.end.saturating_add(1);
            (next < self.buffer.line_count()).then(|| self.buffer.line_start_for(next))
        };
        let Some(target) = target else {
            cx.notify();
            return true;
        };
        self.buffer.core.forget_planted();
        self.buffer.set_cursor_offset(target);
        self.buffer.set_anchor_offset(target);
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    fn table_widget_for_line(&self, line: usize) -> Option<&editor_widgets::Widget> {
        self.widgets.iter().rev().find(|widget| {
            widget.kind == editor_widgets::WidgetKind::Table
                && widget.start <= line
                && line <= widget.end
        })
    }

    fn table_move_cell_at_edge(
        &mut self,
        direction: painit_core::text::CellStep,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if selection == SelectionMode::Move && !self.selection_range().is_empty() {
            return false;
        }
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let Some(bounds) = painit_core::text::table::cell_bounds(&at, at.row, at.col) else {
            return false;
        };
        let cursor = self.buffer.cursor();
        let at_edge = match direction {
            painit_core::text::CellStep::Left => cursor <= bounds.start,
            painit_core::text::CellStep::Right => cursor >= bounds.end,
            _ => false,
        };
        if !at_edge {
            return false;
        }
        let Some((row, col)) = painit_core::text::cell_step(&at, direction) else {
            return if selection == SelectionMode::Move {
                self.leave_table(direction, cx)
            } else {
                cx.notify();
                true
            };
        };
        if selection == SelectionMode::Move {
            return self.select_table_cell(row, col, cx);
        }
        let Some(range) = painit_core::text::table::cell_bounds(&at, row, col) else {
            return false;
        };
        let target = match direction {
            painit_core::text::CellStep::Left => range.start,
            painit_core::text::CellStep::Right => range.end,
            _ => return false,
        };
        self.buffer.core.forget_planted();
        self.buffer.set_cursor_offset(target);
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    fn table_cell_edge(
        &mut self,
        edge: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let Some(bounds) = painit_core::text::table::cell_bounds(&at, at.row, at.col) else {
            return false;
        };
        let target = match edge {
            HorizontalDirection::Left => bounds.start,
            HorizontalDirection::Right => bounds.end,
        };
        self.buffer.core.forget_planted();
        self.buffer.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.buffer.set_anchor_offset(target);
        }
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    fn table_extend_to_cell(
        &mut self,
        direction: painit_core::text::CellStep,
        cx: &mut Context<Self>,
    ) -> bool {
        use painit_core::text::CellStep;
        let Some(at) =
            painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())
        else {
            return false;
        };
        let Some((row, col)) = painit_core::text::cell_step(&at, direction) else {
            cx.notify();
            return true;
        };
        let Some(range) = painit_core::text::table::cell_bounds(&at, row, col) else {
            return false;
        };
        let target = match direction {
            CellStep::Up | CellStep::Left | CellStep::Previous => range.start,
            CellStep::Down | CellStep::Right | CellStep::Next => range.end,
        };
        self.buffer.core.forget_planted();
        self.buffer.set_cursor_offset(target);
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        true
    }

    /// Inserts a newline, continuing lists and quotes in multi-line mode.
    pub fn insert_smart_newline(&mut self, cx: &mut Context<Self>) {
        if self.buffer.mode == InputMode::SingleLine {
            cx.emit(TextAreaEvent::Submitted {
                content: self.buffer.content().to_owned(),
            });
            return;
        }
        if self.live_preview && self.buffer.core.in_table() {
            self.table_enter(cx);
            return;
        }
        let (_, tab_size) = self.tab_settings();
        let changed = self.buffer.core.newline(tab_size, self.smart_lists);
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
            painit_core::text::IndentDirection::Indent => {
                self.buffer
                    .core
                    .indent_with_unit(&self.indent, style, tab_size, self.smart_lists)
            }
            painit_core::text::IndentDirection::Outdent => {
                self.buffer.core.outdent(style, tab_size, self.smart_lists)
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

    /// Sets the auto-pair toggles used by the typing path.
    pub fn set_auto_pair(&mut self, pairing: painit_core::text::Pairing, cx: &mut Context<Self>) {
        if self.buffer.pairing != pairing {
            self.buffer.pairing = pairing;
            cx.notify();
        }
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
        vim_key(event).is_some_and(|key| self.vim_feed(key, cx))
    }

    /// Offers Vim a key that a binding turned into an action. Outside insert
    /// mode such keys are Vim's, and the editor's own action must not run.
    fn vim_takes(&mut self, key: painit_core::text::Key, cx: &mut Context<Self>) -> bool {
        if self
            .vim_mode()
            .is_none_or(|mode| mode == painit_core::text::Mode::Insert)
        {
            return false;
        }
        self.vim_feed(key, cx);
        true
    }

    fn vim_feed(&mut self, key: painit_core::text::Key, cx: &mut Context<Self>) -> bool {
        let Some(vim) = self.vim.as_mut() else {
            return false;
        };
        let mut host = VimClipboard {
            read: cx.read_from_clipboard().and_then(|item| item.text()),
            write: None,
        };
        let outcome = vim.key(&mut self.buffer.core, key, &mut host);
        if let Some(text) = host.write {
            cx.write_to_clipboard(own_clipboard_item(text));
        }
        if !outcome.handled {
            return false;
        }
        if let Some(view) = outcome.view {
            self.apply_vim_view(view, cx);
        }
        if outcome.edited {
            self.buffer.shaped_cache.reset(self.buffer.line_count());
            self.buffer.marked_range = None;
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            self.emit_changed(cx);
        } else {
            self.buffer.core.forget_planted();
        }
        cx.notify();
        cx.stop_propagation();
        true
    }

    /// Whether the caret is in a table the Live Preview grid edits, where the
    /// navigation keys move between cells.
    fn in_table_grid(&self) -> bool {
        self.buffer.mode == InputMode::MultiLine
            && self.live_preview
            && self.buffer.core.extra.is_empty()
            && self.buffer.core.in_table()
    }

    fn table_vertical(
        &mut self,
        step: painit_core::text::CellStep,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.in_table_grid()
            && match selection {
                SelectionMode::Move => self.table_move_cell(step, cx),
                SelectionMode::Extend => self.table_extend_to_cell(step, cx),
            }
    }

    fn table_horizontal(
        &mut self,
        step: painit_core::text::CellStep,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.in_table_grid() && self.table_move_cell_at_edge(step, selection, cx)
    }

    fn table_line_edge(
        &mut self,
        edge: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) -> bool {
        self.in_table_grid() && self.table_cell_edge(edge, selection, cx)
    }

    /// Keys no binding claims: Escape, Shift+Tab, and Vim's commands.
    fn key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" && !self.buffer.core.extra.is_empty() {
            self.clear_extra_cursors(cx);
            cx.stop_propagation();
            return;
        }
        if self.buffer.mode == InputMode::MultiLine
            && event.keystroke.key == "tab"
            && event.keystroke.modifiers.shift
        {
            if !(self.in_table_grid()
                && self.table_move_cell(painit_core::text::CellStep::Previous, cx))
            {
                self.indent_lines(painit_core::text::IndentDirection::Outdent, cx);
            }
            cx.stop_propagation();
            return;
        }
        self.vim_key_down(event, cx);
    }

    /// Selects the next occurrence of `needle` at or after the caret.
    pub fn select_next_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        self.select_next_match_with(needle, painit_core::text::FindOptions::literal(), cx)
            .ok()
            .flatten()
    }

    /// Selects the next match of `query` under `options`.
    ///
    /// # Errors
    ///
    /// Returns an error when a regular expression query does not compile.
    pub fn select_next_match_with(
        &mut self,
        query: &str,
        options: painit_core::text::FindOptions,
        cx: &mut Context<Self>,
    ) -> Result<Option<usize>, painit_core::text::FindError> {
        let matches = painit_core::text::find_matches(self.buffer.content(), query, options)?;
        if matches.is_empty() {
            return Ok(None);
        }
        let next = matches
            .iter()
            .position(|range| range.start >= self.selection_range().end)
            .unwrap_or(0);
        let Some(range) = matches.get(next).cloned() else {
            return Ok(None);
        };
        self.set_selection(range.start, range.end, cx);
        Ok(Some(next))
    }

    /// Selects the previous occurrence of `needle` before the caret.
    pub fn select_previous_match(&mut self, needle: &str, cx: &mut Context<Self>) -> Option<usize> {
        self.select_previous_match_with(needle, painit_core::text::FindOptions::literal(), cx)
            .ok()
            .flatten()
    }

    /// Selects the previous match of `query` before the caret.
    ///
    /// # Errors
    ///
    /// Returns an error when a regular expression query does not compile.
    pub fn select_previous_match_with(
        &mut self,
        query: &str,
        options: painit_core::text::FindOptions,
        cx: &mut Context<Self>,
    ) -> Result<Option<usize>, painit_core::text::FindError> {
        let matches = painit_core::text::find_matches(self.buffer.content(), query, options)?;
        if matches.is_empty() {
            return Ok(None);
        }
        let index = matches
            .iter()
            .rposition(|range| range.end <= self.selection_range().start)
            .unwrap_or_else(|| matches.len().saturating_sub(1));
        let Some(range) = matches.get(index).cloned() else {
            return Ok(None);
        };
        self.set_selection(range.start, range.end, cx);
        Ok(Some(index))
    }

    /// Turns every match of `query` into a cursor in one step.
    ///
    /// # Errors
    ///
    /// Returns an error when a regular expression query does not compile.
    pub fn select_all_matches(
        &mut self,
        query: &str,
        options: painit_core::text::FindOptions,
        cx: &mut Context<Self>,
    ) -> Result<usize, painit_core::text::FindError> {
        let matches = painit_core::text::find_matches(self.buffer.content(), query, options)?;
        if matches.is_empty() {
            return Ok(0);
        }
        let count = matches.len();
        let cursors = painit_core::text::Cursors {
            sels: matches
                .into_iter()
                .map(|range| painit_core::text::Sel {
                    anchor: range.start,
                    head: range.end,
                    goal: None,
                })
                .collect(),
            primary: 0,
        };
        self.buffer.core.set_cursors(&cursors);
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
        Ok(count)
    }

    /// The match count and the current match (one-based) for the find bar.
    #[must_use]
    pub fn find_summary(
        &self,
        query: &str,
        options: painit_core::text::FindOptions,
    ) -> FindSummary {
        match painit_core::text::find_matches(self.buffer.content(), query, options) {
            Ok(matches) => {
                let selection = self.selection_range();
                let current = matches
                    .iter()
                    .position(|range| range.start == selection.start && range.end == selection.end)
                    .or_else(|| {
                        matches
                            .iter()
                            .position(|range| range.contains(&selection.start))
                    })
                    .map(|index| index.saturating_add(1));
                FindSummary {
                    total: matches.len(),
                    current,
                    error: None,
                }
            }
            Err(error) => FindSummary {
                total: 0,
                current: None,
                error: Some(error.to_string()),
            },
        }
    }

    /// Replaces the current selection.
    pub fn replace_selection(&mut self, replacement: &str, cx: &mut Context<Self>) {
        let range = self.selection_range();
        self.replace_range(range, replacement, cx);
    }

    /// Replaces the current selection (or the next match when nothing is
    /// selected), expanding `$1` to `$9` capture groups for a regex query.
    pub fn replace_current_match(
        &mut self,
        query: &str,
        replacement: &str,
        options: painit_core::text::FindOptions,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selection_range().is_empty() {
            let _ = self.select_next_match_with(query, options, cx);
        }
        let range = self.selection_range();
        if range.is_empty() {
            return false;
        }
        let expanded = if options.regex {
            let expanded = painit_core::text::replace_match_at(
                self.buffer.content(),
                &range,
                query,
                replacement,
                options,
            );
            // A selection that is not a match is not replaced by the template.
            let Some(expanded) = expanded else {
                let _ = self.select_next_match_with(query, options, cx);
                return false;
            };
            expanded
        } else {
            replacement.to_owned()
        };
        self.replace_range(range, &expanded, cx);
        true
    }

    /// Replaces every occurrence of `needle` and returns the replacement count.
    pub fn replace_all(
        &mut self,
        needle: &str,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> usize {
        self.replace_all_with(
            needle,
            replacement,
            painit_core::text::FindOptions::literal(),
            cx,
        )
        .unwrap_or(0)
    }

    /// Replaces every match of `query` under `options` as one undo step.
    ///
    /// # Errors
    ///
    /// Returns an error when a regular expression query does not compile.
    pub fn replace_all_with(
        &mut self,
        query: &str,
        replacement: &str,
        options: painit_core::text::FindOptions,
        cx: &mut Context<Self>,
    ) -> Result<usize, painit_core::text::FindError> {
        let count = self.buffer.replace_all_with(query, replacement, options)?;
        if count > 0 {
            self.emit_changed(cx);
            cx.notify();
        }
        Ok(count)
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
        if self.buffer.move_char(direction, selection) {
            self.buffer.core.forget_planted();
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_word(
        &mut self,
        direction: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.move_word(direction, selection) {
            self.buffer.core.forget_planted();
        }
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_paragraph(
        &mut self,
        direction: VerticalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        self.buffer.move_paragraph(direction, selection);
        self.buffer.core.forget_planted();
        self.goal = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    fn move_document(
        &mut self,
        edge: HorizontalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        self.buffer.move_document(edge, selection);
        self.buffer.core.forget_planted();
        self.goal = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    /// Height of the scroll viewport, falling back to the painted bounds or
    /// one text line before the first layout.
    fn page_viewport_height(&self) -> Pixels {
        let viewport = self.scroll_handle.bounds().size.height;
        if viewport > px(0.0) {
            return viewport;
        }
        self.last_bounds
            .map(|bounds| bounds.size.height)
            .filter(|height| *height > px(0.0))
            .unwrap_or(self.line_height)
    }

    fn move_page(
        &mut self,
        direction: VerticalDirection,
        selection: SelectionMode,
        cx: &mut Context<Self>,
    ) {
        self.buffer.core.forget_planted();
        self.goal = None;
        if self.buffer.mode == InputMode::SingleLine {
            let edge = match direction {
                VerticalDirection::Up => HorizontalDirection::Left,
                VerticalDirection::Down => HorizontalDirection::Right,
            };
            self.buffer.move_document(edge, selection);
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
            return;
        }
        let range = self.buffer.selection_range();
        let base = if selection == SelectionMode::Move && !range.is_empty() {
            match direction {
                VerticalDirection::Up => range.start,
                VerticalDirection::Down => range.end,
            }
        } else {
            self.buffer.cursor()
        };
        let (line, column) = self.buffer.line_column(base);
        let caret_y = self
            .row_of_line(line)
            .and_then(|row_index| {
                let row = self.rows.rows.get(row_index)?;
                let within = self
                    .buffer
                    .shaped_cache
                    .get(line)
                    .filter(|_| row.widget.is_none())
                    .map_or(px(0.0), |shaped| shaped.point_of_source(column).y);
                Some(row.top + within)
            })
            .unwrap_or(px(0.0));
        let step = page_step(self.page_viewport_height(), self.line_height);
        let target_y = page_target_y(caret_y, step, direction, self.rows.height);
        let Some(row_index) = page_row_index(&self.rows, target_y) else {
            return;
        };
        let Some(row) = self.rows.rows.get(row_index) else {
            return;
        };
        let target_line = match row.widget.and_then(|widget| self.widgets.get(widget)) {
            Some(widget) => match direction {
                VerticalDirection::Up => widget.end,
                VerticalDirection::Down => widget.start,
            },
            None => row.line,
        };
        let start = self.buffer.line_start_for(target_line);
        let (_, end) = self.buffer.line_bounds(start);
        let target_col = match (
            self.buffer.shaped_cache.get(line),
            self.buffer.shaped_cache.get(target_line),
            row.widget.is_none(),
        ) {
            (Some(base_shaped), Some(target_shaped), true) => {
                let x = base_shaped.point_of_source(column).x;
                let y = (target_y - row.top).max(px(0.0));
                target_shaped.source_at(point(x, y))
            }
            _ => column.min(end.saturating_sub(start)),
        };
        let target = start.saturating_add(target_col).min(end);
        self.buffer
            .set_cursor_offset(self.buffer.floor_boundary(target));
        if selection == SelectionMode::Move {
            self.buffer.set_anchor_offset(self.buffer.cursor());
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
        self.buffer.core.forget_planted();
        let range = self.buffer.selection_range();
        if selection == SelectionMode::Move && !range.is_empty() {
            let edge = match direction {
                VerticalDirection::Up => range.start,
                VerticalDirection::Down => range.end,
            };
            self.buffer.set_cursor_offset(edge);
            self.buffer.set_anchor_offset(edge);
        }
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
        if self.vim_takes(painit_core::text::Key::Backspace, cx) {
            return;
        }
        if self.table_delete_blocked(HorizontalDirection::Left) {
            cx.notify();
            return;
        }
        if self.buffer.backspace() == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn delete(&mut self, _: &Delete, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Delete, cx) {
            return;
        }
        if self.table_delete_blocked(HorizontalDirection::Right) {
            cx.notify();
            return;
        }
        if self.buffer.delete_forward() == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_delete_blocked(HorizontalDirection::Left) {
            cx.notify();
            return;
        }
        if self.buffer.delete_word(HorizontalDirection::Left) == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_delete_blocked(HorizontalDirection::Right) {
            cx.notify();
            return;
        }
        if self.buffer.delete_word(HorizontalDirection::Right) == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    fn delete_to_line_start(
        &mut self,
        _: &DeleteToLineStart,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.mode == InputMode::MultiLine
            && self.live_preview
            && self.selection_range().is_empty()
            && self.buffer.core.in_table()
            && let Some(bounds) = self.table_cell_bounds_at_caret()
        {
            let cursor = self.buffer.cursor();
            if cursor <= bounds.start {
                cx.notify();
                return;
            }
            self.replace_range_with_kind(bounds.start..cursor, "", EditKind::Backspace, cx);
            return;
        }
        if self.buffer.delete_to_line_start() == EditOutcome::Changed {
            self.emit_changed(cx);
        }
        cx.notify();
    }

    /// The cell the caret is in, when it is inside a pipe table.
    fn table_cell_bounds_at_caret(&self) -> Option<Range<usize>> {
        let at = painit_core::text::table::table_at(self.buffer.content(), self.buffer.cursor())?;
        painit_core::text::table::cell_bounds(&at, at.row, at.col)
    }

    /// Whether a deletion at the caret would remove table syntax instead of
    /// cell text. Live Preview keeps the pipes hidden, so deleting at a cell
    /// edge stops there.
    fn table_delete_blocked(&self, direction: HorizontalDirection) -> bool {
        if !self.live_preview
            || self.buffer.mode != InputMode::MultiLine
            || !self.selection_range().is_empty()
            || !self.buffer.core.in_table()
        {
            return false;
        }
        let Some(bounds) = self.table_cell_bounds_at_caret() else {
            return false;
        };
        let cursor = self.buffer.cursor();
        match direction {
            HorizontalDirection::Left => cursor <= bounds.start,
            HorizontalDirection::Right => cursor >= bounds.end,
        }
    }

    fn move_left(&mut self, _: &MoveLeft, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Left, cx)
            || self.table_horizontal(painit_core::text::CellStep::Left, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_horizontal(HorizontalDirection::Left, SelectionMode::Move, cx);
    }

    fn move_right(&mut self, _: &MoveRight, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Right, cx)
            || self.table_horizontal(painit_core::text::CellStep::Right, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_horizontal(HorizontalDirection::Right, SelectionMode::Move, cx);
    }

    fn move_up(&mut self, _: &MoveUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Up, cx)
            || self.table_vertical(painit_core::text::CellStep::Up, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_vertical(VerticalDirection::Up, SelectionMode::Move, cx);
    }

    fn move_down(&mut self, _: &MoveDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Down, cx)
            || self.table_vertical(painit_core::text::CellStep::Down, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_vertical(VerticalDirection::Down, SelectionMode::Move, cx);
    }

    fn move_word_left(&mut self, _: &MoveWordLeft, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_word(HorizontalDirection::Left, SelectionMode::Move, cx);
    }

    fn move_word_right(&mut self, _: &MoveWordRight, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_word(HorizontalDirection::Right, SelectionMode::Move, cx);
    }

    fn move_paragraph_up(
        &mut self,
        _: &MoveParagraphUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_paragraph(VerticalDirection::Up, SelectionMode::Move, cx);
    }

    fn move_paragraph_down(
        &mut self,
        _: &MoveParagraphDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_paragraph(VerticalDirection::Down, SelectionMode::Move, cx);
    }

    fn move_document_start(
        &mut self,
        _: &MoveDocumentStart,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document(HorizontalDirection::Left, SelectionMode::Move, cx);
    }

    fn move_document_end(
        &mut self,
        _: &MoveDocumentEnd,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document(HorizontalDirection::Right, SelectionMode::Move, cx);
    }

    fn move_page_up(&mut self, _: &MovePageUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_page(VerticalDirection::Up, SelectionMode::Move, cx);
    }

    fn move_page_down(&mut self, _: &MovePageDown, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_page(VerticalDirection::Down, SelectionMode::Move, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_horizontal(painit_core::text::CellStep::Left, SelectionMode::Extend, cx) {
            return;
        }
        self.move_horizontal(HorizontalDirection::Left, SelectionMode::Extend, cx);
    }

    fn select_right(&mut self, _: &SelectRight, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_horizontal(
            painit_core::text::CellStep::Right,
            SelectionMode::Extend,
            cx,
        ) {
            return;
        }
        self.move_horizontal(HorizontalDirection::Right, SelectionMode::Extend, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_vertical(painit_core::text::CellStep::Up, SelectionMode::Extend, cx) {
            return;
        }
        self.move_vertical(VerticalDirection::Up, SelectionMode::Extend, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_vertical(painit_core::text::CellStep::Down, SelectionMode::Extend, cx) {
            return;
        }
        self.move_vertical(VerticalDirection::Down, SelectionMode::Extend, cx);
    }

    fn select_word_left(
        &mut self,
        _: &SelectWordLeft,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_word(HorizontalDirection::Left, SelectionMode::Extend, cx);
    }

    fn select_word_right(
        &mut self,
        _: &SelectWordRight,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_word(HorizontalDirection::Right, SelectionMode::Extend, cx);
    }

    fn select_paragraph_up(
        &mut self,
        _: &SelectParagraphUp,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_paragraph(VerticalDirection::Up, SelectionMode::Extend, cx);
    }

    fn select_paragraph_down(
        &mut self,
        _: &SelectParagraphDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_paragraph(VerticalDirection::Down, SelectionMode::Extend, cx);
    }

    fn select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document(HorizontalDirection::Left, SelectionMode::Extend, cx);
    }

    fn select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_document(HorizontalDirection::Right, SelectionMode::Extend, cx);
    }

    fn select_page_up(&mut self, _: &SelectPageUp, _window: &mut Window, cx: &mut Context<Self>) {
        self.move_page(VerticalDirection::Up, SelectionMode::Extend, cx);
    }

    fn select_page_down(
        &mut self,
        _: &SelectPageDown,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_page(VerticalDirection::Down, SelectionMode::Extend, cx);
    }

    /// Selects all text in the input so typing replaces the current value.
    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.buffer.core.forget_planted();
        self.buffer.set_anchor_offset(0);
        self.buffer.set_cursor_offset(self.buffer.content().len());
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }

    /// Copies the current selection to the clipboard.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let cursors = self.buffer.core.cursors();
        if cursors.sels.iter().all(painit_core::text::Sel::is_empty) {
            return;
        }
        if cursors.sels.len() > 1 {
            let mut joined = String::new();
            for sel in cursors.sels.iter().filter(|sel| !sel.is_empty()) {
                if !joined.is_empty() {
                    joined.push('\n');
                }
                if let Some(selected) = self.buffer.content().get(sel.range()) {
                    joined.push_str(selected);
                }
            }
            cx.write_to_clipboard(own_clipboard_item(joined));
            return;
        }
        let range = self.selection_range();
        if let Some(selected) = self.buffer.content().get(range) {
            cx.write_to_clipboard(own_clipboard_item(selected.to_owned()));
        }
    }

    /// Copies the current selection to the clipboard and removes it.
    pub fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self
            .buffer
            .core
            .cursors()
            .sels
            .iter()
            .all(painit_core::text::Sel::is_empty)
        {
            return;
        }
        if !self.buffer.core.extra.is_empty() {
            self.copy_selection(cx);
            if self
                .buffer
                .core
                .delete_all(|_, head| head..head, EditKind::Other)
            {
                self.buffer.shaped_cache.reset(self.buffer.line_count());
                self.buffer.marked_range = None;
                self.emit_changed(cx);
            }
            cx.notify();
            return;
        }
        let range = self.selection_range();
        if let Some(selected) = self
            .buffer
            .content()
            .get(range.clone())
            .map(ToOwned::to_owned)
        {
            cx.write_to_clipboard(own_clipboard_item(selected));
            self.replace_range(range, "", cx);
        }
    }

    /// Inserts clipboard text according to `mode`.
    ///
    /// Formats GPUI does not expose come from a desktop tool, which asks the
    /// program that owns the clipboard for them. That program can be slow, or
    /// painit itself, so the read runs in the background: waiting for it here
    /// would stop the event loop that has to answer.
    pub fn paste_clipboard(&mut self, mode: PasteMode, cx: &mut Context<Self>) {
        let mut source = PasteSource::default();
        let item = cx.read_from_clipboard();
        let copied_here = item
            .as_ref()
            .and_then(gpui::ClipboardItem::metadata)
            .is_some_and(|metadata| metadata == OWN_CLIPBOARD_MARK);
        if let Some(item) = item {
            for entry in item.entries() {
                match entry {
                    gpui::ClipboardEntry::ExternalPaths(files) => {
                        source.paths.extend(files.paths().iter().cloned());
                    }
                    gpui::ClipboardEntry::Image(file) if source.image.is_none() => {
                        source.image =
                            Some((file.format.extension().to_owned(), file.bytes.clone()));
                    }
                    gpui::ClipboardEntry::String(_) | gpui::ClipboardEntry::Image(_) => {}
                }
            }
            source.text = item.text();
        }
        let wants_native = self.buffer.mode == InputMode::MultiLine
            && !copied_here
            && (source.paths.is_empty()
                || source.text.is_none()
                || (mode == PasteMode::Smart && self.auto_convert_html));
        let Some(reader) = self.clipboard_reader.clone().filter(|_| wants_native) else {
            self.finish_paste(mode, source, crate::backend::NativeClipboard::default(), cx);
            return;
        };
        let loads = self.loads;
        let read = cx.background_executor().spawn(async move { reader() });
        cx.spawn(async move |this, cx| {
            let native = read.await;
            let _ = this.update(cx, |this, cx| {
                // Another note opened in the meantime: this is not its paste.
                if this.loads == loads {
                    this.finish_paste(mode, source, native, cx);
                }
            });
        })
        .detach();
    }

    fn finish_paste(
        &mut self,
        mode: PasteMode,
        source: PasteSource,
        native: crate::backend::NativeClipboard,
        cx: &mut Context<Self>,
    ) {
        let PasteSource {
            mut paths,
            image,
            text: toolkit_text,
        } = source;
        if paths.is_empty() {
            paths = native.files;
        }
        if !paths.is_empty() && mode == PasteMode::Smart {
            cx.emit(TextAreaEvent::PasteFiles { paths });
            return;
        }
        if let Some((extension, bytes)) = image {
            cx.emit(TextAreaEvent::PasteImage { extension, bytes });
            return;
        }
        let fallback = toolkit_text.or(native.text);
        let html = native
            .html
            .filter(|_| mode == PasteMode::Smart && self.auto_convert_html);
        let Some(html) = html else {
            self.paste_text(mode, fallback, cx);
            return;
        };
        if html.len() < BACKGROUND_HTML_BYTES {
            let markdown = painit_core::paste::to_markdown(&html);
            let text = Some(markdown).filter(|markdown| !markdown.is_empty());
            self.paste_text(mode, text.or(fallback), cx);
            return;
        }
        // A large page converts off the UI thread.
        let loads = self.loads;
        let content = self.buffer.content().to_owned();
        let cursors = self.buffer.core.cursors();
        let convert = cx
            .background_executor()
            .spawn(async move { painit_core::paste::to_markdown(&html) });
        cx.spawn(async move |this, cx| {
            let markdown = convert.await;
            let _ = this.update(cx, |this, cx| {
                // An edit or a moved caret means the paste no longer has its place.
                if this.loads != loads
                    || this.buffer.content() != content
                    || this.buffer.core.cursors().positions() != cursors.positions()
                {
                    tracing::warn!("dropped a paste: the note changed while converting it");
                    cx.emit(TextAreaEvent::PasteDropped);
                    return;
                }
                let text = Some(markdown).filter(|markdown| !markdown.is_empty());
                this.paste_text(mode, text.or(fallback), cx);
            });
        })
        .detach();
    }

    fn paste_text(&mut self, mode: PasteMode, text: Option<String>, cx: &mut Context<Self>) {
        let Some(clipboard) = text else {
            return;
        };
        if !self.buffer.core.extra.is_empty() {
            let clipboard = if self.buffer.types_into_table_cell() {
                painit_core::text::table::cell_text(&clipboard)
            } else {
                clipboard
            };
            if self.buffer.insert_at_cursors(&clipboard, EditKind::Other) == EditOutcome::Changed {
                self.emit_changed(cx);
            }
            cx.notify();
            return;
        }
        let range = self.selection_range();
        let selected = self
            .buffer
            .content()
            .get(range.clone())
            .unwrap_or_default()
            .to_owned();
        let replacement = paste_replacement(self.buffer.mode, mode, &selected, &clipboard);
        let replacement = if self.buffer.types_into_table_cell() {
            painit_core::text::table::cell_text(&replacement)
        } else {
            replacement
        };
        self.replace_range(range, &replacement, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn home(&mut self, _: &Home, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Home, cx)
            || self.table_line_edge(HorizontalDirection::Left, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_home(SelectionMode::Move, cx);
    }

    fn end(&mut self, _: &End, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::End, cx)
            || self.table_line_edge(HorizontalDirection::Right, SelectionMode::Move, cx)
        {
            return;
        }
        self.move_end(SelectionMode::Move, cx);
    }

    fn select_home(&mut self, _: &SelectHome, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_line_edge(HorizontalDirection::Left, SelectionMode::Extend, cx) {
            return;
        }
        self.move_home(SelectionMode::Extend, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _window: &mut Window, cx: &mut Context<Self>) {
        if self.table_line_edge(HorizontalDirection::Right, SelectionMode::Extend, cx) {
            return;
        }
        self.move_end(SelectionMode::Extend, cx);
    }

    fn insert_newline(&mut self, _: &InsertNewline, _window: &mut Window, cx: &mut Context<Self>) {
        if self.vim_takes(painit_core::text::Key::Enter, cx) {
            return;
        }
        match self.buffer.mode {
            InputMode::SingleLine => cx.emit(TextAreaEvent::Submitted {
                content: self.buffer.content().to_owned(),
            }),
            InputMode::MultiLine => self.insert_smart_newline(cx),
        }
    }

    fn insert_tab(&mut self, _: &InsertTab, _window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.mode != InputMode::MultiLine
            || (self.in_table_grid() && self.table_move_cell(painit_core::text::CellStep::Next, cx))
        {
            return;
        }
        self.indent_lines(painit_core::text::IndentDirection::Indent, cx);
    }

    fn paste(&mut self, _: &Paste, _window: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(PasteMode::Smart, cx);
    }

    fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn cut(&mut self, _: &Cut, _window: &mut Window, cx: &mut Context<Self>) {
        self.cut_selection(cx);
    }

    pub(crate) fn undo(&mut self, _: &Undo, _window: &mut Window, cx: &mut Context<Self>) {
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
                    .row_at((event.position.y - bounds.top()).max(px(0.0)))
                    .and_then(|row| self.rows.rows.get(row))
                    .map(|row| row.line);
                if let Some(line) = row {
                    self.toggle_fold_at(line, cx);
                }
                return;
            }
        }
        let follow_link = event.modifiers.secondary(cx)
            || (self.live_preview
                && self.buffer.mode == InputMode::MultiLine
                && !event.modifiers.shift
                && !event.modifiers.alt);
        if let Some(target) = follow_link
            .then(|| self.hit_line(event.position, EditorLine::link_at))
            .flatten()
        {
            let target = target.to_owned();
            cx.emit(TextAreaEvent::LinkActivated { target });
            return;
        }
        if let Some(offset) = self.table_offset_for_position(event.position, window) {
            self.is_selecting = true;
            self.buffer.core.collapse_cursors();
            self.buffer.core.forget_planted();
            self.buffer.set_cursor_offset(offset);
            if !event.modifiers.shift {
                self.buffer.set_anchor_offset(offset);
            }
            if self.typewriter {
                self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            }
            cx.notify();
            return;
        }
        if event.modifiers.alt && self.buffer.mode == InputMode::MultiLine {
            let offset = self.offset_for_position(event.position);
            let mut cursors = self.buffer.core.cursors();
            cursors.sels.push(painit_core::text::Sel::at(offset));
            self.buffer.core.set_cursors(&cursors);
            self.buffer.core.forget_planted();
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
            return;
        }
        if let Some(state) = self.task_state_at(event.position) {
            self.toggle_task(state, cx);
            return;
        }
        self.is_selecting = true;
        self.buffer.core.collapse_cursors();
        self.buffer.core.forget_planted();
        let offset = self.offset_for_position(event.position);
        self.buffer.set_cursor_offset(offset);
        if !event.modifiers.shift {
            self.buffer.set_anchor_offset(offset);
        }
        if self.typewriter {
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        }
        cx.notify();
    }

    fn on_secondary_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.buffer.mode == InputMode::SingleLine {
            return;
        }
        window.focus(&self.focus_handle, cx);
        cx.stop_propagation();
        let click_offset = self
            .table_offset_for_position(event.position, window)
            .unwrap_or_else(|| self.offset_for_position(event.position));
        if should_move_caret_on_context_click(self.selection_range(), click_offset) {
            self.buffer.core.forget_planted();
            self.buffer.set_cursor_offset(click_offset);
            self.buffer.set_anchor_offset(click_offset);
            self.buffer.marked_range = None;
            cx.notify();
        }
        let link_target = self
            .hit_line(event.position, EditorLine::link_at)
            .map(ToOwned::to_owned);
        let misspelling = self.misspelling_at(event.position);
        cx.emit(TextAreaEvent::ContextMenuRequested {
            position: event.position,
            link_target,
            misspelling,
        });
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.buffer.core.forget_planted();
            let offset = self
                .table_offset_for_position(event.position, window)
                .unwrap_or_else(|| self.offset_for_position(event.position));
            self.buffer.set_cursor_offset(offset);
            self.buffer.reveal = RevealRequest::EnsureCaretVisible;
            cx.notify();
            return;
        }
        let previewing = event.modifiers.secondary(cx);
        let target = self
            .hit_line(event.position, EditorLine::link_at)
            .filter(|_| previewing)
            .map(ToOwned::to_owned);
        if target != self.hovered_link {
            self.hovered_link = target.clone();
            cx.emit(TextAreaEvent::LinkHovered {
                target,
                position: event.position,
            });
        }
    }

    #[allow(
        clippy::trivially_copy_pass_by_ref,
        reason = "GPUI hover listeners receive &bool"
    )]
    fn on_hover(&mut self, hovered: &bool, _window: &mut Window, cx: &mut Context<Self>) {
        if !*hovered && self.hovered_link.take().is_some() {
            cx.emit(TextAreaEvent::LinkHovered {
                target: None,
                position: point(px(0.0), px(0.0)),
            });
        }
    }

    /// Maps a window position on a table widget to a note offset, placing
    /// the caret inside the clicked cell.
    fn table_offset_for_position(&self, position: Point<Pixels>, window: &Window) -> Option<usize> {
        let bounds = self.last_bounds?;
        let relative_y = (position.y - bounds.top()).max(px(0.0));
        let row = self
            .rows
            .row_at(relative_y)
            .and_then(|index| self.rows.rows.get(index))?;
        let widget_index = row.widget?;
        let widget = self.widgets.get(widget_index)?;
        if widget.kind != editor_widgets::WidgetKind::Table {
            return None;
        }
        let width = content_width(bounds, self.chrome);
        let geometry = widget.table_geometry(width, f32::from(self.font_size), window)?;
        let left = if self.chrome.line_numbers && !self.chrome.right_to_left {
            bounds.left() + px(editor_preview::GUTTER_WIDTH)
        } else {
            bounds.left()
        };
        let content_x = position.x - left;
        if content_x < px(0.0) || content_x > width {
            return None;
        }
        let scroll_x = self
            .layout
            .table_scroll(widget_index)
            .map_or(px(0.0), |handle| handle.offset().x);
        let x = content_x - scroll_x;
        let y = relative_y - row.top;
        let (cell_row, cell_col) = geometry.locate(x, y)?;
        let at = painit_core::text::table::table_at(&widget.source, 0)?;
        let cell = painit_core::text::table::cell_bounds(&at, cell_row, cell_col)?;
        let text = widget.source.get(cell.clone())?;
        let (tx, ty, tw, _) = geometry.cell_text_rect(cell_row, cell_col)?;
        let alignment = at
            .table
            .alignments
            .get(cell_col)
            .copied()
            .unwrap_or(painit_core::text::Alignment::None);
        let key = LineKey {
            request: PreviewRequest::Source,
            context: LineContext::default(),
            folded: FoldState::Open,
            position: LinePosition::Later,
            dimmed: false,
            spellcheck: 0,
        };
        let context = ShapeContext {
            text_font: &self.font,
            base: self.base_metrics(),
            colors: &self.colors,
            theme: &self.theme,
            width: Some(tw),
            spellcheck: None,
        };
        let line = EditorLine::shape(text, key, &context, window);
        let offset_x = match alignment {
            painit_core::text::Alignment::Center => ((tw - line.width()) * 0.5).max(px(0.0)),
            painit_core::text::Alignment::Right => (tw - line.width()).max(px(0.0)),
            painit_core::text::Alignment::Left | painit_core::text::Alignment::None => px(0.0),
        };
        let local = point(
            position.x - (left + scroll_x + tx + offset_x),
            position.y - (bounds.top() + row.top + ty),
        );
        let column = line.source_at(local).min(text.len());
        let start = self.buffer.line_start_for(widget.start);
        Some(self.buffer.floor_boundary(start + cell.start + column))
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

    /// The misspelled word at `position`, with its range in the whole buffer.
    fn misspelling_at(&self, position: Point<Pixels>) -> Option<Misspelling> {
        let mut found = self.hit_line(position, EditorLine::misspelling_at)?;
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let start = self.buffer.line_start_for(self.rows.rows.get(row)?.line);
        found.range = found.range.start + start..found.range.end + start;
        Some(found)
    }

    /// The source offset of the state character of the checkbox at `position`.
    fn task_state_at(&self, position: Point<Pixels>) -> Option<usize> {
        let task = self.hit_line(position, EditorLine::task_at)?;
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let row = self.rows.rows.get(row)?;
        Some(self.buffer.line_start_for(row.line) + task.state)
    }

    /// Flips `[ ]`, `[x]`, or any custom task box without moving the caret.
    fn toggle_task(&mut self, state: usize, cx: &mut Context<Self>) {
        let Some(mark) = self
            .buffer
            .content()
            .get(state..)
            .and_then(|rest| rest.chars().next())
        else {
            return;
        };
        let end = state.saturating_add(mark.len_utf8());
        let next = if mark == ' ' { "x" } else { " " };
        let (anchor, cursor) = (self.buffer.anchor(), self.buffer.cursor());
        self.replace_range(state..end, next, cx);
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
        // Above the first row is the typewriter mode padding, not the end of
        // the note: clamp to the first row instead of jumping past the end.
        let row_index = self.rows.row_at(relative_y).or_else(|| {
            self.rows
                .rows
                .first()
                .is_some_and(|first| relative_y < first.top)
                .then_some(0)
        });
        let Some(row) = row_index.and_then(|row| self.rows.rows.get(row)) else {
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

/// One page of movement in pixels: a viewport with one line of overlap, and
/// at least one line when the viewport is unknown or very short.
#[must_use]
fn page_step(viewport: Pixels, line_height: Pixels) -> Pixels {
    (viewport - line_height).max(line_height)
}

/// The caret's target y in content pixels for one page move.
#[must_use]
fn page_target_y(
    caret_y: Pixels,
    step: Pixels,
    direction: VerticalDirection,
    content_height: Pixels,
) -> Pixels {
    let height = content_height.max(px(0.0));
    match direction {
        VerticalDirection::Up => (caret_y - step).max(px(0.0)),
        VerticalDirection::Down => (caret_y + step).min(height),
    }
}

/// The laid-out row at `y`, clamping above the first row and past the last
/// one. `None` before the first layout.
fn page_row_index(rows: &editor_widgets::Rows, y: Pixels) -> Option<usize> {
    if rows.rows.is_empty() {
        return None;
    }
    if let Some(index) = rows.row_at(y) {
        return Some(index);
    }
    if y < rows.rows.first()?.top {
        Some(0)
    } else {
        rows.rows.len().checked_sub(1)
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
