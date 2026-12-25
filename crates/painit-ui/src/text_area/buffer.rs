use super::*;
use painit_core::text::{Pairing, TypedOutcome};

/// Content and selection captured when IME composition starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PreeditBaseline {
    content: String,
    cursor: usize,
    anchor: usize,
}

/// Cached shaped lines, one slot per buffer line.
#[derive(Debug)]
pub(super) struct LineSlotCache<T> {
    pub(super) slots: Vec<Option<T>>,
    /// Row heights already worked out, so an edit only measures what it
    /// touched.
    pub(super) heights: Vec<Option<HeightMemo>>,
    /// Counts drops of cached lines, by an edit or a style change.
    pub(super) epoch: u64,
}

/// The height of a line with this key at this wrap width.
#[derive(Debug, Clone)]
pub(super) struct HeightMemo {
    pub(super) key: LineKey,
    pub(super) wrap: Option<Pixels>,
    pub(super) height: Pixels,
}

impl<T> LineSlotCache<T> {
    pub(super) fn with_lines(line_count: usize) -> Self {
        let mut slots = Vec::with_capacity(line_count);
        slots.resize_with(line_count, || None);
        Self {
            slots,
            heights: vec![None; line_count],
            epoch: 0,
        }
    }

    pub(super) fn reset(&mut self, line_count: usize) {
        self.slots.clear();
        self.slots.resize_with(line_count, || None);
        self.heights.clear();
        self.heights.resize(line_count, None);
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(super) fn invalidate_all(&mut self) {
        for slot in &mut self.slots {
            *slot = None;
        }
        self.heights.fill(None);
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(super) fn get(&self, line_index: usize) -> Option<&T> {
        self.slots.get(line_index).and_then(Option::as_ref)
    }

    pub(super) fn set(&mut self, line_index: usize, value: T) {
        if let Some(slot) = self.slots.get_mut(line_index) {
            *slot = Some(value);
        }
    }

    #[cfg(test)]
    pub(super) fn set_all(&mut self, lines: Vec<T>) {
        self.slots = lines.into_iter().map(Some).collect();
    }

    pub(super) fn splice_edit(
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
        self.heights.splice(
            start_line..splice_end.min(self.heights.len()),
            std::iter::repeat_n(None, new_span),
        );
        self.epoch = self.epoch.wrapping_add(1);
        if self.slots.len() != new_line_count || self.heights.len() != new_line_count {
            self.reset(new_line_count);
        }
    }
}

/// How many lines one frame may shape just to learn their height. Longer
/// documents start with estimates and settle over the next frames.
pub(super) const MAX_MEASURED_LINES: usize = 600;

/// Text state rendered by the custom GPUI element.
///
/// The text, selections, and undo history are the pure
/// [`painit_core::text::TextBuffer`]; this wrapper adds the shaped-line
/// cache, input mode, IME preedit state, and reveal request the view needs.
#[derive(Debug)]
pub(super) struct TextBuffer<L = Rc<EditorLine>> {
    pub(super) core: painit_core::text::TextBuffer,
    pub(super) shaped_cache: LineSlotCache<L>,
    pub(super) mode: InputMode,
    /// Whether text typed into a table cell has its pipes escaped, as the
    /// Live Preview grid needs.
    pub(super) escape_table_cells: bool,
    pub(super) pairing: Pairing,
    pub(super) marked_range: Option<Range<usize>>,
    pub(super) preedit: Option<PreeditBaseline>,
    pub(super) preedit_mark: painit_core::text::UndoMark,
    pub(super) reveal: RevealRequest,
}

impl<L> TextBuffer<L> {
    pub(super) fn new(mode: InputMode) -> Self {
        Self {
            core: painit_core::text::TextBuffer::new(),
            shaped_cache: LineSlotCache::with_lines(1),
            mode,
            escape_table_cells: mode == InputMode::MultiLine,
            pairing: Pairing::disabled(),
            marked_range: None,
            preedit: None,
            preedit_mark: painit_core::text::UndoMark::default(),
            reveal: RevealRequest::None,
        }
    }

    pub(super) fn content(&self) -> &str {
        self.core.text()
    }

    pub(super) fn cursor(&self) -> usize {
        self.core.head
    }

    pub(super) fn anchor(&self) -> usize {
        self.core.anchor
    }

    /// Moves the caret and leaves the selection anchor where it is.
    pub(super) fn set_cursor_offset(&mut self, offset: usize) {
        self.core.head = self.floor_boundary(offset);
    }

    /// Moves the caret and drops the selection.
    pub(super) fn collapse_to(&mut self, offset: usize) {
        self.set_cursor_offset(offset);
        self.core.anchor = self.core.head;
    }

    pub(super) fn set_anchor_offset(&mut self, offset: usize) {
        self.core.anchor = self.floor_boundary(offset);
    }

    pub(super) fn line_count(&self) -> usize {
        self.core.line_count().max(1)
    }

    pub(super) fn line_starts(&self) -> &[usize] {
        self.core.line_starts()
    }

    pub(super) fn line_start_for(&self, line: usize) -> usize {
        self.line_starts()
            .get(line)
            .copied()
            .unwrap_or_else(|| self.content().len())
    }

    pub(super) fn line_index_for_offset(&self, offset: usize) -> usize {
        self.core.cursor_at(offset).line
    }

    pub(super) fn line_bounds(&self, offset: usize) -> (usize, usize) {
        let line = self.line_index_for_offset(offset);
        let range = self.core.line_range(line);
        (range.start, range.end)
    }

    pub(super) fn line_str(&self, line: usize) -> &str {
        self.core.line_text(line)
    }

    pub(super) fn line_column(&self, offset: usize) -> (usize, usize) {
        let cursor = self.core.cursor_at(offset);
        (cursor.line, cursor.col)
    }

    /// Whether typed or pasted text must be rewritten to stay in the table
    /// cell under the caret.
    pub(super) fn types_into_table_cell(&self) -> bool {
        self.escape_table_cells && painit_core::text::table::in_cell(self.content(), self.cursor())
    }

    pub(super) fn floor_boundary(&self, offset: usize) -> usize {
        self.core.clamp_offset(offset)
    }

    pub(super) fn previous_boundary(&self, offset: usize) -> usize {
        self.core.prev_grapheme_boundary(offset)
    }

    pub(super) fn next_boundary(&self, offset: usize) -> usize {
        self.core.next_grapheme_boundary(offset)
    }

    /// Moves one grapheme, or collapses a non-empty selection to the edge
    /// `direction` points at. Returns whether the caret changed lines.
    pub(super) fn move_char(
        &mut self,
        direction: HorizontalDirection,
        selection: SelectionMode,
    ) -> bool {
        let before_line = self.line_column(self.cursor()).0;
        if !self.core.extra.is_empty() {
            let cursors = self.core.cursors();
            let sels = cursors
                .sels
                .iter()
                .map(|sel| {
                    let range = sel.range();
                    let (anchor, head) = if selection == SelectionMode::Move && !range.is_empty() {
                        let edge = match direction {
                            HorizontalDirection::Left => range.start,
                            HorizontalDirection::Right => range.end,
                        };
                        (edge, edge)
                    } else {
                        let target = match direction {
                            HorizontalDirection::Left => self.core.prev_grapheme_boundary(sel.head),
                            HorizontalDirection::Right => {
                                self.core.next_grapheme_boundary(sel.head)
                            }
                        };
                        if selection == SelectionMode::Move {
                            (target, target)
                        } else {
                            (sel.anchor, target)
                        }
                    };
                    painit_core::text::Sel {
                        anchor,
                        head,
                        goal: None,
                    }
                })
                .collect();
            self.core.set_cursors(&painit_core::text::Cursors {
                sels,
                primary: cursors.primary,
            });
            return self.line_column(self.cursor()).0 != before_line;
        }
        let range = self.selection_range();
        let target = if selection == SelectionMode::Move && !range.is_empty() {
            match direction {
                HorizontalDirection::Left => range.start,
                HorizontalDirection::Right => range.end,
            }
        } else {
            match direction {
                HorizontalDirection::Left => self.previous_boundary(self.cursor()),
                HorizontalDirection::Right => self.next_boundary(self.cursor()),
            }
        };
        self.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.set_anchor_offset(self.cursor());
        }
        self.line_column(self.cursor()).0 != before_line
    }

    /// Moves by whole words, or collapses a non-empty selection to its edge.
    pub(super) fn move_word(
        &mut self,
        direction: HorizontalDirection,
        selection: SelectionMode,
    ) -> bool {
        let before_line = self.line_column(self.cursor()).0;
        if !self.core.extra.is_empty() {
            let cursors = self.core.cursors();
            let sels = cursors
                .sels
                .iter()
                .map(|sel| {
                    let range = sel.range();
                    let (anchor, head) = if selection == SelectionMode::Move && !range.is_empty() {
                        let edge = match direction {
                            HorizontalDirection::Left => range.start,
                            HorizontalDirection::Right => range.end,
                        };
                        (edge, edge)
                    } else {
                        let target = match direction {
                            HorizontalDirection::Left => self.core.word_left(sel.head),
                            HorizontalDirection::Right => self.core.word_right(sel.head),
                        };
                        if selection == SelectionMode::Move {
                            (target, target)
                        } else {
                            (sel.anchor, target)
                        }
                    };
                    painit_core::text::Sel {
                        anchor,
                        head,
                        goal: None,
                    }
                })
                .collect();
            self.core.set_cursors(&painit_core::text::Cursors {
                sels,
                primary: cursors.primary,
            });
            return self.line_column(self.cursor()).0 != before_line;
        }
        let range = self.selection_range();
        let target = if selection == SelectionMode::Move && !range.is_empty() {
            match direction {
                HorizontalDirection::Left => range.start,
                HorizontalDirection::Right => range.end,
            }
        } else {
            match direction {
                HorizontalDirection::Left => self.core.word_left(self.cursor()),
                HorizontalDirection::Right => self.core.word_right(self.cursor()),
            }
        };
        self.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.set_anchor_offset(self.cursor());
        }
        self.line_column(self.cursor()).0 != before_line
    }

    /// Moves to the edge of the current paragraph, or to the neighbouring
    /// paragraph when already there.
    pub(super) fn move_paragraph(
        &mut self,
        direction: VerticalDirection,
        selection: SelectionMode,
    ) -> bool {
        let before_line = self.line_column(self.cursor()).0;
        let range = self.selection_range();
        let base = if selection == SelectionMode::Move && !range.is_empty() {
            match direction {
                VerticalDirection::Up => range.start,
                VerticalDirection::Down => range.end,
            }
        } else {
            self.cursor()
        };
        let target = match direction {
            VerticalDirection::Up => self.core.paragraph_up(base),
            VerticalDirection::Down => self.core.paragraph_down(base),
        };
        self.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.set_anchor_offset(self.cursor());
        }
        self.line_column(self.cursor()).0 != before_line
    }

    /// Moves to the start or end of the document, collapsing a selection.
    pub(super) fn move_document(
        &mut self,
        edge: HorizontalDirection,
        selection: SelectionMode,
    ) -> bool {
        let before_line = self.line_column(self.cursor()).0;
        let target = match edge {
            HorizontalDirection::Left => 0,
            HorizontalDirection::Right => self.content().len(),
        };
        self.set_cursor_offset(target);
        if selection == SelectionMode::Move {
            self.set_anchor_offset(self.cursor());
        }
        self.line_column(self.cursor()).0 != before_line
    }

    pub(super) fn selection_range(&self) -> Range<usize> {
        self.core.selection()
    }

    pub(super) fn cursor_position(&self) -> CursorPosition {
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

    pub(super) fn set_cursor_position(&mut self, position: CursorPosition) {
        let line = usize::try_from(position.line.saturating_sub(1)).unwrap_or(usize::MAX);
        let column = usize::try_from(position.column.saturating_sub(1)).unwrap_or(usize::MAX);
        let start = self.core.line_range(line).start;
        let column = self.core.clamp_col(line, column);
        self.core.set_cursor(start.saturating_add(column), None);
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    pub(super) fn load_content(&mut self, content: &str) {
        let normalized = normalize_for_mode(self.mode, content).into_owned();
        self.core.load(&normalized);
        self.core.set_cursor(0, None);
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.preedit = None;
    }

    /// Applies one splice to the core buffer and updates the shaped cache.
    pub(super) fn splice_core(
        &mut self,
        start: usize,
        end: usize,
        text: &str,
        kind: Option<EditKind>,
    ) {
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

    pub(super) fn replace_range_silent(&mut self, range: Range<usize>, text: &str) {
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end.max(start));
        let normalized = normalize_for_mode(self.mode, text);
        self.splice_core(start, end, normalized.as_ref(), None);
        let new_end = start.saturating_add(normalized.len());
        self.core.set_cursor(new_end, None);
    }

    pub(super) fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
    ) -> EditOutcome {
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

    pub(super) fn finalize_preedit(&mut self) -> EditOutcome {
        let Some(baseline) = self.preedit.take() else {
            return EditOutcome::Unchanged;
        };
        self.marked_range = None;
        if self.content() == baseline.content {
            self.core.discard_undo_above(self.preedit_mark);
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
        self.preedit_mark = self.core.undo_mark();
        EditOutcome::Changed
    }

    pub(super) fn set_content(&mut self, content: &str) {
        let _preedit = self.finalize_preedit();
        self.core.forget_planted();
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

    /// Takes another version of the text as one undo step on top of the
    /// history. The caret keeps its place.
    pub(super) fn sync_content(&mut self, content: &str) {
        let _changed = self.update_lines(content, None);
    }

    /// Whether `content` is the text the open composition started from.
    pub(super) fn composes_over(&self, content: &str) -> bool {
        self.preedit
            .as_ref()
            .is_some_and(|baseline| baseline.content == normalize_for_mode(self.mode, content))
    }

    /// Turns the content into `text`, changing only the lines that differ and
    /// leaving the changes to line `kept` out.
    pub(super) fn update_lines(&mut self, text: &str, kept: Option<usize>) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        self.core.forget_planted();
        let normalized = normalize_for_mode(self.mode, text).into_owned();
        if !self.core.update_lines(&normalized, kept) {
            return EditOutcome::Unchanged;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        EditOutcome::Changed
    }

    pub(super) fn replace_all_with(
        &mut self,
        query: &str,
        replacement: &str,
        options: painit_core::text::FindOptions,
    ) -> Result<usize, painit_core::text::FindError> {
        let _preedit = self.finalize_preedit();
        let edits = painit_core::text::replace_edits(self.content(), query, replacement, options)?;
        if edits.is_empty() {
            return Ok(0);
        }
        let count = edits.len();
        let removed: usize = edits.iter().map(|(range, _)| range.len()).sum();
        let inserted: usize = edits.iter().map(|(_, text)| text.len()).sum();
        let new_len = self
            .content()
            .len()
            .saturating_sub(removed)
            .saturating_add(inserted);
        let after = painit_core::text::Cursors::at(new_len);
        // The core applies the whole batch as one undo step.
        self.core.apply_edits(edits, &after, EditKind::Other);
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        Ok(count)
    }

    pub(super) fn replace_and_mark_text_in_range(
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
            self.preedit_mark = self.core.undo_mark();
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

    pub(super) fn replace_text_in_range(
        &mut self,
        range_utf16: Option<&Range<usize>>,
        new_text: &str,
    ) -> EditOutcome {
        if range_utf16.is_none()
            && self.preedit.is_none()
            && (new_text.contains('|') || new_text.contains('\n') || new_text.contains('\r'))
            && self.types_into_table_cell()
        {
            let escaped = painit_core::text::table::cell_text(new_text);
            if self.core.extra.is_empty() {
                let range = self.selection_range();
                return self.replace_range(range, &escaped, EditKind::Typing);
            }
            return self.insert_at_cursors(&escaped, EditKind::Typing);
        }
        if range_utf16.is_none() && self.preedit.is_none() && !self.core.extra.is_empty() {
            return self.insert_at_cursors(new_text, EditKind::Typing);
        }
        if range_utf16.is_none()
            && self.preedit.is_none()
            && self.mode == InputMode::MultiLine
            && self.pairing != Pairing::disabled()
        {
            let mut chars = new_text.chars();
            if let (Some(typed), None) = (chars.next(), chars.next()) {
                match self.core.type_pair(typed, self.pairing) {
                    TypedOutcome::Unhandled => {}
                    TypedOutcome::Changed => {
                        self.shaped_cache.reset(self.line_count());
                        self.marked_range = None;
                        self.reveal = RevealRequest::EnsureCaretVisible;
                        return EditOutcome::Changed;
                    }
                    TypedOutcome::Moved => {
                        self.marked_range = None;
                        self.reveal = RevealRequest::EnsureCaretVisible;
                        return EditOutcome::Unchanged;
                    }
                }
            }
        }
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

    pub(super) fn insert_at_cursors(&mut self, text: &str, kind: EditKind) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        let normalized = normalize_for_mode(self.mode, text);
        if !self.core.insert_all(normalized.as_ref(), kind) {
            return EditOutcome::Unchanged;
        }
        self.finish_core_edit();
        EditOutcome::Changed
    }

    fn finish_core_edit(&mut self) {
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
    }

    pub(super) fn backspace(&mut self) -> EditOutcome {
        let preedit = self.finalize_preedit();
        if !self.core.extra.is_empty() {
            let pairing = self.pairing;
            let changed = self.core.delete_all(
                |core, at| painit_core::text::pair::backspace_range(core.text(), at, pairing),
                EditKind::Backspace,
            );
            if changed {
                self.finish_core_edit();
                return EditOutcome::Changed;
            }
            return preedit;
        }
        let range = self.selection_range();
        let (range, kind) = if range.is_empty() {
            (
                painit_core::text::pair::backspace_range(self.content(), range.start, self.pairing),
                EditKind::Backspace,
            )
        } else {
            (range, EditKind::Other)
        };
        let result = self.replace_range(range, "", kind);
        if result == EditOutcome::Changed {
            result
        } else {
            preedit
        }
    }

    pub(super) fn delete_forward(&mut self) -> EditOutcome {
        let preedit = self.finalize_preedit();
        let changed = self.core.delete_all(
            |core, at| at..core.next_grapheme_boundary(at),
            EditKind::Delete,
        );
        if changed {
            self.finish_core_edit();
            EditOutcome::Changed
        } else {
            preedit
        }
    }

    pub(super) fn delete_word(&mut self, direction: HorizontalDirection) -> EditOutcome {
        let preedit = self.finalize_preedit();
        let changed = match direction {
            HorizontalDirection::Left => self.core.delete_word_left(),
            HorizontalDirection::Right => self.core.delete_word_right(),
        };
        if !changed {
            return preedit;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    pub(super) fn delete_to_line_start(&mut self) -> EditOutcome {
        let preedit = self.finalize_preedit();
        if !self.core.extra.is_empty() {
            let changed = self.core.delete_all(
                |core, at| {
                    let line = core.cursor_at(at).line;
                    core.line_range(line).start..at
                },
                EditKind::Backspace,
            );
            if changed {
                self.finish_core_edit();
                return EditOutcome::Changed;
            }
            return preedit;
        }
        let range = self.selection_range();
        let range = if range.is_empty() {
            self.line_bounds(self.cursor()).0..self.cursor()
        } else {
            range
        };
        if range.is_empty() {
            return preedit;
        }
        let result = self.replace_range(range, "", EditKind::Backspace);
        if result == EditOutcome::Changed {
            result
        } else {
            preedit
        }
    }

    pub(super) fn undo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        if !self.core.undo() {
            return EditOutcome::Unchanged;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    pub(super) fn redo(&mut self) -> EditOutcome {
        let _preedit = self.finalize_preedit();
        if !self.core.redo() {
            return EditOutcome::Unchanged;
        }
        self.shaped_cache.reset(self.line_count());
        self.marked_range = None;
        self.reveal = RevealRequest::EnsureCaretVisible;
        EditOutcome::Changed
    }

    pub(super) fn offset_from_utf16(&self, offset: usize) -> usize {
        utf16_to_utf8_offset(self.content(), offset)
    }

    pub(super) fn offset_to_utf16(&self, offset: usize) -> usize {
        utf8_to_utf16_offset(self.content(), offset)
    }

    pub(super) fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub(super) fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }
}
