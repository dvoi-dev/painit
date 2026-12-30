use super::{
    App, Bounds, Context, EditOutcome, EntityInputHandler, FocusHandle, Focusable, Pixels, Point,
    Range, TextArea, UTF16Selection, Window, line_origin_x, line_point, point,
};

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
        self.clear_table_selection();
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
        self.clear_table_selection();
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
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let relative_y = point.y - bounds.top();
        let row = self.rows.row_at(relative_y)?;
        let row = self.rows.rows.get(row)?;
        let line_index = row.line;
        let line_start = self.buffer.line_start_for(line_index);
        if row.widget.is_some() {
            if let Some(offset) = self.table_offset_for_position(point, window) {
                return Some(self.buffer.offset_to_utf16(offset));
            }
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

/// The clipboard behind Vim's `+` and `*` registers.
pub(super) struct VimClipboard {
    pub(super) read: Option<String>,
    pub(super) write: Option<String>,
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
pub(super) fn vim_key(event: &gpui::KeyDownEvent) -> Option<painit_core::text::Key> {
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
            // GPUI names the key in lower case; the typed character has the
            // case and the shifted symbol.
            let typed = event.keystroke.key_char.as_deref().and_then(|text| {
                let mut chars = text.chars();
                chars
                    .next()
                    .filter(|ch| !ch.is_control() && chars.next().is_none())
            });
            if let Some(typed) = typed.filter(|_| !modifiers.control) {
                return Some(Key::Char(typed));
            }
            let mut chars = key.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            if modifiers.control {
                Key::Ctrl(ch.to_ascii_lowercase())
            } else if modifiers.shift {
                Key::Char(ch.to_uppercase().next().unwrap_or(ch))
            } else {
                Key::Char(ch)
            }
        }
    })
}
