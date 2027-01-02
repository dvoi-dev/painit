//! Find and replace over the text area.
#![allow(
    clippy::wildcard_imports,
    clippy::redundant_pub_crate,
    reason = "shares the text area's imports and its cell helper is crate-visible"
)]

use super::*;

impl TextArea {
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

    /// Replaces an explicit byte range programmatically, keeping the text in
    /// its table cell when the range sits in one.
    ///
    /// `caret` is an offset within `text`; the returned offset is where it
    /// lands in the text actually written, which moves right by one byte for
    /// every pipe escaped. Use this for link and suggestion inserts, which
    /// carry a `|` between a path and its display text.
    pub fn insert_into_text(
        &mut self,
        range: Range<usize>,
        text: &str,
        caret: usize,
        cx: &mut Context<Self>,
    ) -> usize {
        let (written, caret) = escaped_for_cells(self.buffer.content(), range.start, text, caret);
        self.replace_range(range, &written, cx);
        caret
    }

    /// Selects an explicit byte range.
    pub fn set_selection(&mut self, start: usize, end: usize, cx: &mut Context<Self>) {
        self.clear_table_selection();
        self.buffer
            .set_anchor_offset(self.buffer.floor_boundary(start));
        self.buffer
            .set_cursor_offset(self.buffer.floor_boundary(end));
        self.buffer.marked_range = None;
        self.buffer.reveal = RevealRequest::EnsureCaretVisible;
        cx.notify();
    }
}

/// Returns `text` as writing it at `offset` in `content` must write it: a
/// pipe becomes `\|` inside a table cell, so the row keeps its columns, and
/// everything elsewhere is unchanged.
///
/// The second value is where `caret`, an offset within `text`, lands in the
/// text returned.
#[must_use]
pub(crate) fn escaped_for_cells(
    content: &str,
    offset: usize,
    text: &str,
    caret: usize,
) -> (String, usize) {
    if !painit_core::text::table::in_cell(content, offset) {
        return (text.to_owned(), caret.min(text.len()));
    }
    // A backslash already before the caret escapes the pipe being written.
    let before = content.get(..offset).unwrap_or_default();
    let escaped = painit_core::text::table::cell_text_after(text, before);
    let caret = text.get(..caret).map_or(escaped.len(), |prefix| {
        painit_core::text::table::cell_text_after(prefix, before).len()
    });
    (escaped, caret)
}
