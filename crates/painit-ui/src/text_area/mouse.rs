//! Mouse handling and hit testing for the text area.
#![allow(clippy::wildcard_imports, reason = "shares the text area's imports")]

use super::*;

use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent};

impl TextArea {
    pub(super) fn on_mouse_down(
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

    pub(super) fn on_secondary_mouse_down(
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

    pub(super) fn on_mouse_up(
        &mut self,
        _: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        self.is_selecting = false;
    }

    pub(super) fn on_mouse_move(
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
    pub(super) fn on_hover(
        &mut self,
        hovered: &bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !*hovered && self.hovered_link.take().is_some() {
            cx.emit(TextAreaEvent::LinkHovered {
                target: None,
                position: point(px(0.0), px(0.0)),
            });
        }
    }

    /// Maps a window position on a table widget to a note offset, placing
    /// the caret inside the clicked cell.
    pub(super) fn table_offset_for_position(
        &self,
        position: Point<Pixels>,
        window: &Window,
    ) -> Option<usize> {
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
        let geometry = widget.table_geometry(
            width,
            f32::from(self.font_size),
            self.embed_source.as_deref(),
            window,
        )?;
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
    pub(super) fn hit_line<'a, T>(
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
    pub(super) fn misspelling_at(&self, position: Point<Pixels>) -> Option<Misspelling> {
        let mut found = self.hit_line(position, EditorLine::misspelling_at)?;
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let start = self.buffer.line_start_for(self.rows.rows.get(row)?.line);
        found.range = found.range.start + start..found.range.end + start;
        Some(found)
    }

    /// The source offset of the state character of the checkbox at `position`.
    pub(super) fn task_state_at(&self, position: Point<Pixels>) -> Option<usize> {
        let task = self.hit_line(position, EditorLine::task_at)?;
        let bounds = self.last_bounds?;
        let row = self.rows.row_at(position.y - bounds.top())?;
        let row = self.rows.rows.get(row)?;
        Some(self.buffer.line_start_for(row.line) + task.state)
    }

    /// Flips `[ ]`, `[x]`, or any custom task box without moving the caret.
    pub(super) fn toggle_task(&mut self, state: usize, cx: &mut Context<Self>) {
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

    pub(super) fn offset_for_position(&self, position: Point<Pixels>) -> usize {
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
