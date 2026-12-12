// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! A name edited where it is drawn, with no box of its own.
//!
//! Obsidian has two of these and they behave alike: the view header's
//! `.view-header-title`, editable in its resting state, and the file tree's
//! `.nav-file-title-content`, which F2 makes `contenteditable` (see
//! \[\[Specification#The view-header title is an inline rename field\]\] and
//! \[\[Specification#The 2026-10-25 pass: real drags, and the inline rename
//! committed\]\]). A caret sits in running text, typing edits the name while
//! the file keeps its old one, Enter commits and Escape abandons.
//!
//! [`TitleField`] is the text model both share. This is everything above it
//! that GPUI needs -- the shaping and painting, the click that lands the
//! caret, the platform input method's half, and the editing keys -- so the
//! behaviour has one implementation and a host only says where its field is
//! drawn and what committing means.
//!
//! A field is *not* a [`TextArea`](crate::text_area::TextArea): that widget draws a
//! 30 px bordered box and keeps its caret private, so a click could not land
//! the caret where the pointer was.

#![allow(
    clippy::derive_partial_eq_without_eq,
    reason = "gpui's actions! derives PartialEq on the generated action structs"
)]

use crate::title_field::{self, Edge, SelectionMode, Step, TitleField};
use gpui::{
    App, Bounds, ClipboardItem, Context, Hsla, Pixels, ShapedLine, SharedString, TextAlign,
    UTF16Selection, Window, actions, fill, point, prelude::*, px, size,
};
use std::ops::Range;

actions!(
    inline_field,
    [
        Left,
        Right,
        SelectLeft,
        SelectRight,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Backspace,
        Delete,
        DeleteWordBackward,
        Clear,
        Copy,
        Cut,
        Paste,
        Submit,
        Cancel,
        Swallow,
    ]
);

/// Whether the field has the keyboard, and so carries a caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusState {
    /// The field is focused.
    Focused,
    /// The field is painted without a caret.
    Unfocused,
}

/// Whether a clipboard command copies or cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardAction {
    /// Leave the text in place.
    Copy,
    /// Remove the selection after copying it.
    Cut,
}

/// A field open somewhere: the text being typed into and the composition
/// the platform's input method has in it.
#[derive(Debug, Clone, Default)]
pub struct Editing {
    pub field: TitleField,
    /// The bytes an open composition will replace with its committed text.
    pub marked: Option<Range<usize>>,
}

impl Editing {
    /// A field over `text` with the caret at its end, which is where one
    /// opened by anything but a click starts.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            field: TitleField::new(text),
            marked: None,
        }
    }

    /// A field over `text` with all of it selected, which is the state F2
    /// leaves a tree row in: the probe of 2026-10-25 read the selection as
    /// the whole basename, `Beta` and not `Beta.md`.
    pub fn selected(text: impl Into<String>) -> Self {
        let mut editing = Self::new(text);
        editing.field.select_all();
        editing
    }

    /// Where typed or composed text lands: the range the platform named,
    /// else the composition it has open, else the selection -- so a
    /// keystroke with text selected replaces it.
    fn input_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        let text = self.field.text();
        range_utf16
            .map(|r| {
                title_field::utf16_to_byte(text, r.start)..title_field::utf16_to_byte(text, r.end)
            })
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.field.selection())
    }
}

/// Where a field was last painted and how its text was shaped: what a click
/// is measured against to find the offset it landed on, and what the input
/// method is told when it asks where the text is.
#[derive(Clone, Debug)]
pub struct Layout {
    pub bounds: Bounds<Pixels>,
    pub line: ShapedLine,
    pub line_height: Pixels,
    pub scroll_x: Pixels,
}

impl Layout {
    /// The byte offset a press at `position` landed on, or `None` for one
    /// past the end of the text -- which is a press on whatever holds the
    /// field rather than on the field, and changes nothing.
    #[must_use]
    pub fn offset_for(&self, position: gpui::Point<Pixels>, text: &str) -> Option<usize> {
        let x = position.x - self.bounds.origin.x + self.scroll_x;
        if x > self.line.width + px(4.) {
            return None;
        }
        let mut at = self.line.closest_index_for_x(x).min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        Some(at)
    }
}

/// What a field works out before it paints.
#[derive(Debug)]
pub struct Prepaint {
    line: ShapedLine,
    cursor_x: Pixels,
    /// The selection's two edges in the shaped line, when there is one.
    selection_x: Option<Range<Pixels>>,
    scroll_x: Pixels,
    line_height: Pixels,
    /// The field has the keyboard, so it carries a caret.
    caret: bool,
}

/// Shapes the line a field will paint, and works out how far it has to
/// scroll to keep the caret in view. `editing` is the open field, if the
/// host has one here; with none the text is painted as plain text.
///
/// Call this from a [`gpui::canvas`]'s prepaint, where the text style is
/// the one the field is drawn in.
#[allow(
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    reason = "The shaped line owns its text and the prepaint reads every field in one pass"
)]
pub fn shape(
    text: SharedString,
    editing: Option<&Editing>,
    color: Hsla,
    focus: FocusState,
    bounds: Bounds<Pixels>,
    previous_scroll_x: Pixels,
    window: &mut Window,
) -> Prepaint {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let line_height = window.line_height();
    let cursor = editing.map_or(0, |e| e.field.cursor());
    let selection = editing
        .map(|e| e.field.selection())
        .filter(|s| !s.is_empty());
    let mut run = style.to_run(text.len());
    run.color = color;
    let line = window
        .text_system()
        .shape_line(text.clone(), font_size, &[run], None);
    let cursor_x = if text.is_empty() {
        px(0.)
    } else {
        line.x_for_index(cursor)
    };
    let selection_x = selection.map(|s| line.x_for_index(s.start)..line.x_for_index(s.end));
    // A name too long for the space it is drawn in scrolls to keep the
    // caret in view, the way the crate's other field does.
    let width = bounds.size.width;
    let mut scroll_x = previous_scroll_x;
    if cursor_x - scroll_x > width - px(2.) {
        scroll_x = cursor_x - width + px(2.);
    }
    if cursor_x - scroll_x < px(0.) {
        scroll_x = cursor_x;
    }
    if line.width < width {
        scroll_x = px(0.);
    }
    Prepaint {
        line,
        cursor_x,
        selection_x,
        scroll_x,
        line_height,
        caret: editing.is_some() && focus == FocusState::Focused,
    }
}

/// Paints the shaped line, its selection and its caret, and returns where
/// it landed so the next click can be measured against it.
pub fn paint(
    prepaint: Prepaint,
    bounds: Bounds<Pixels>,
    selection_color: Hsla,
    caret_color: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Layout {
    let y = bounds.origin.y + (bounds.size.height - prepaint.line_height) / 2.;
    let origin = point(bounds.origin.x - prepaint.scroll_x, y);
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        if let Some(selection) = &prepaint.selection_x {
            window.paint_quad(fill(
                Bounds::from_corners(
                    point(origin.x + selection.start, y),
                    point(origin.x + selection.end, y + prepaint.line_height),
                ),
                selection_color,
            ));
        }
        let _ = prepaint.line.paint(
            origin,
            prepaint.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        if prepaint.caret {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + prepaint.cursor_x, y + px(2.)),
                    size(px(1.5), prepaint.line_height - px(4.)),
                ),
                caret_color,
            ));
        }
    });
    Layout {
        bounds,
        line: prepaint.line,
        line_height: prepaint.line_height,
        scroll_x: prepaint.scroll_x,
    }
}

// ----- the platform input method's half -------------------------------------
//
// Text comes in through GPUI's input handler so IME composition and dead
// keys work, as they do in the crate's other field. Each host registers one
// against its own focus handle and hands these the field it has open; with
// no field open every one of them answers as an empty field would.

#[must_use]
pub fn text_for_range(
    editing: &Editing,
    range_utf16: Range<usize>,
    adjusted_range: &mut Option<Range<usize>>,
) -> Option<String> {
    let text = editing.field.text();
    let start = title_field::utf16_to_byte(text, range_utf16.start);
    let end = title_field::utf16_to_byte(text, range_utf16.end);
    adjusted_range
        .replace(title_field::byte_to_utf16(text, start)..title_field::byte_to_utf16(text, end));
    Some(text[start..end].to_string())
}

#[must_use]
pub fn selected_text_range(editing: &Editing) -> UTF16Selection {
    let text = editing.field.text();
    let selection = editing.field.selection();
    UTF16Selection {
        range: title_field::byte_to_utf16(text, selection.start)
            ..title_field::byte_to_utf16(text, selection.end),
        reversed: editing.field.reversed(),
    }
}

#[must_use]
pub fn marked_text_range(editing: &Editing) -> Option<Range<usize>> {
    let marked = editing.marked.clone()?;
    let text = editing.field.text();
    Some(
        title_field::byte_to_utf16(text, marked.start)
            ..title_field::byte_to_utf16(text, marked.end),
    )
}

pub fn replace_text_in_range(
    editing: &mut Editing,
    range_utf16: Option<Range<usize>>,
    new_text: &str,
) {
    let range = editing.input_range(range_utf16);
    editing.field.replace(range, new_text);
    editing.marked = None;
}

pub fn replace_and_mark_text_in_range(
    editing: &mut Editing,
    range_utf16: Option<Range<usize>>,
    new_text: &str,
    new_selected_range: Option<Range<usize>>,
) {
    let range = editing.input_range(range_utf16);
    let landed = editing.field.replace(range.clone(), new_text);
    let marked = range.start..range.start + landed;
    if let Some(selected) = new_selected_range {
        let at = marked.start + title_field::utf16_to_byte(new_text, selected.end);
        editing.field.move_to(at, SelectionMode::Collapse);
    }
    editing.marked = Some(marked);
}

/// Where the composition sits on screen, which is what the input method
/// puts its candidate window beside.
#[must_use]
pub fn bounds_for_range(
    editing: &Editing,
    layout: &Layout,
    range_utf16: Range<usize>,
    element_bounds: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let text = editing.field.text();
    let start = title_field::utf16_to_byte(text, range_utf16.start);
    let end = title_field::utf16_to_byte(text, range_utf16.end);
    let x0 = element_bounds.origin.x - layout.scroll_x;
    Bounds::from_corners(
        point(x0 + layout.line.x_for_index(start), element_bounds.origin.y),
        point(
            x0 + layout.line.x_for_index(end),
            element_bounds.origin.y + layout.line_height,
        ),
    )
}

// ----- the editing keys ------------------------------------------------------

/// A view with one inline field open at a time.
pub trait Host: Sized + 'static {
    /// The open field, if there is one.
    fn editing(&mut self) -> Option<&mut Editing>;
    /// Enter: the name is taken.
    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Escape: the name is left as it was.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

/// Binds the crate's field keys to the host's open field. They are the
/// same actions this module declares, so a field edited in place and one
/// edited in a box take the same keys.
///
/// Attach this to the element that tracks the field's focus handle, and
/// give that element `key_context("TextArea")`.
#[allow(
    clippy::semicolon_if_nothing_returned,
    clippy::redundant_closure,
    clippy::redundant_closure_for_method_calls,
    reason = "The key table is a fluent chain of on_action calls; the closures read as one line \
              per key"
)]
pub fn bind_keys<T: Host, E: InteractiveElement>(el: E, cx: &mut Context<T>) -> E {
    el.on_action(cx.listener(|this, _: &Left, _, cx| {
        apply(this, cx, |f| {
            f.step(Step::Backward, SelectionMode::Collapse)
        })
    }))
    .on_action(cx.listener(|this, _: &Right, _, cx| {
        apply(this, cx, |f| f.step(Step::Forward, SelectionMode::Collapse))
    }))
    .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
        apply(this, cx, |f| f.step(Step::Backward, SelectionMode::Extend))
    }))
    .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
        apply(this, cx, |f| f.step(Step::Forward, SelectionMode::Extend))
    }))
    .on_action(cx.listener(|this, _: &WordLeft, _, cx| {
        apply(this, cx, |f| {
            f.step_word(Step::Backward, SelectionMode::Collapse)
        })
    }))
    .on_action(cx.listener(|this, _: &WordRight, _, cx| {
        apply(this, cx, |f| {
            f.step_word(Step::Forward, SelectionMode::Collapse)
        })
    }))
    .on_action(cx.listener(|this, _: &SelectWordLeft, _, cx| {
        apply(this, cx, |f| {
            f.step_word(Step::Backward, SelectionMode::Extend)
        })
    }))
    .on_action(cx.listener(|this, _: &SelectWordRight, _, cx| {
        apply(this, cx, |f| {
            f.step_word(Step::Forward, SelectionMode::Extend)
        })
    }))
    .on_action(cx.listener(|this, _: &Home, _, cx| {
        apply(this, cx, |f| {
            f.move_to_edge(Edge::Start, SelectionMode::Collapse)
        })
    }))
    .on_action(cx.listener(|this, _: &End, _, cx| {
        apply(this, cx, |f| {
            f.move_to_edge(Edge::End, SelectionMode::Collapse)
        })
    }))
    .on_action(cx.listener(|this, _: &SelectHome, _, cx| {
        apply(this, cx, |f| {
            f.move_to_edge(Edge::Start, SelectionMode::Extend)
        })
    }))
    .on_action(cx.listener(|this, _: &SelectEnd, _, cx| {
        apply(this, cx, |f| {
            f.move_to_edge(Edge::End, SelectionMode::Extend)
        })
    }))
    .on_action(cx.listener(|this, _: &SelectAll, _, cx| apply(this, cx, |f| f.select_all())))
    .on_action(cx.listener(|this, _: &Backspace, _, cx| apply(this, cx, |f| f.backspace())))
    .on_action(cx.listener(|this, _: &Delete, _, cx| apply(this, cx, |f| f.delete())))
    .on_action(
        cx.listener(|this, _: &DeleteWordBackward, _, cx| {
            apply(this, cx, |f| f.delete_word_back())
        }),
    )
    .on_action(cx.listener(|this, _: &Clear, _, cx| {
        apply(this, cx, |f| {
            f.select_all();
            f.insert("");
        })
    }))
    .on_action(cx.listener(|this, _: &Copy, _, cx| copy(this, ClipboardAction::Copy, cx)))
    .on_action(cx.listener(|this, _: &Cut, _, cx| copy(this, ClipboardAction::Cut, cx)))
    .on_action(cx.listener(|this, _: &Paste, _, cx| paste(this, cx)))
    .on_action(cx.listener(|this, _: &Submit, window, cx| this.commit(window, cx)))
    .on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)))
    // Ctrl+E in a field is swallowed rather than toggling the mode behind
    // it, as it is in every other field here.
    .on_action(cx.listener(|_, _: &Swallow, _, _| {}))
}

/// Applies an editing key to the open field. Any edit drops the
/// composition: what the input method was holding is no longer what is
/// there.
pub fn apply<T: Host>(this: &mut T, cx: &mut Context<T>, f: impl FnOnce(&mut TitleField)) {
    if let Some(editing) = this.editing() {
        f(&mut editing.field);
        editing.marked = None;
        cx.notify();
    }
}

fn copy<T: Host>(this: &mut T, action: ClipboardAction, cx: &mut Context<T>) {
    let Some(editing) = this.editing() else {
        return;
    };
    let range = editing.field.selection();
    if range.is_empty() {
        return;
    }
    let text = editing.field.text()[range.clone()].to_string();
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    if action == ClipboardAction::Cut
        && let Some(editing) = this.editing()
    {
        editing.field.replace(range, "");
        editing.marked = None;
        cx.notify();
    }
}

fn paste<T: Host>(this: &mut T, cx: &mut Context<T>) {
    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
        return;
    };
    apply(this, cx, |f| f.insert(&text));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F2 on a tree row selects the whole name, so the first keystroke
    /// replaces it: the 2026-10-25 pass read the selection as `Beta` on
    /// `Beta.md` and `cover` on `cover.png` -- the basename, never the
    /// extension.
    #[test]
    fn a_field_opened_on_a_row_has_the_whole_name_selected() {
        let editing = Editing::selected("Beta");
        assert_eq!(editing.field.selection(), 0..4);
        assert!(editing.field.has_selection());
        // A field opened by anything but a click starts at the end with
        // nothing selected, which is the view header's resting state.
        assert_eq!(Editing::new("Beta").field.selection(), 4..4);
    }

    /// Typed text lands on the selection when the platform names no range,
    /// which is how the first keystroke after F2 replaces the name.
    #[test]
    fn typed_text_replaces_what_is_selected() {
        let mut editing = Editing::selected("Beta");
        replace_text_in_range(&mut editing, None, "Gamma");
        assert_eq!(editing.field.text(), "Gamma");
        assert_eq!(editing.marked, None);
    }

    /// An input method's composition is replaced by its next one rather
    /// than appended to, and committing it leaves no composition behind.
    #[test]
    fn a_composition_replaces_the_one_before_it() {
        let mut editing = Editing::new("");
        replace_and_mark_text_in_range(&mut editing, None, "n", None);
        assert_eq!(editing.field.text(), "n");
        assert_eq!(editing.marked, Some(0..1));
        replace_and_mark_text_in_range(&mut editing, None, "ni", None);
        assert_eq!(editing.field.text(), "ni");
        assert_eq!(editing.marked, Some(0..2));
        replace_text_in_range(&mut editing, None, "に");
        assert_eq!(editing.field.text(), "に");
        assert_eq!(editing.marked, None);
    }
}
