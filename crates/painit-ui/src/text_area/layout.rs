//! Lays the editor's rows out, redoing only what changed since the last frame.
//!
//! An edit marks the lines it rescanned, a line is measured again only when
//! it was rescanned or the selection around it changed, and the rows are
//! placed again only when a height, a line number or a widget did.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use super::buffer::{HeightMemo, MAX_MEASURED_LINES};
use super::{InputMode, Pixels, TextArea, Window, editor_widgets, px};
use crate::editor_line::{LineMetrics, RowGuess};
use crate::editor_lines::Splice;
use crate::editor_widgets::WidgetKind;

/// Everything that, when it differs, makes every height stale.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LayoutKey {
    styles: u64,
    width: Pixels,
    font_size: Pixels,
    line_height: Pixels,
    live_preview: bool,
}

/// The widgets as last built from the blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shown {
    /// The block left out because the caret is in it.
    hidden: Option<usize>,
}

/// What a widget's height was measured from.
///
/// A table's height depends on the cell being edited: its raw source takes
/// the place of the rendered text, so the geometry changes when the caret
/// moves to another cell or that cell's text changes. Every other widget's
/// height depends on the widget and the width alone.
#[derive(Debug, Clone, PartialEq)]
struct HeightKey {
    width: Pixels,
    font_size: Pixels,
    /// The active table cell: row, column, byte range and source text.
    cell: Option<(usize, usize, Range<usize>, String)>,
}

/// A widget height, and the inputs it was measured from.
#[derive(Debug, Clone, PartialEq)]
struct MeasuredHeight {
    key: HeightKey,
    height: Pixels,
}

/// What the current rows were built from.
#[derive(Debug, Default)]
pub(super) struct LayoutCache {
    /// The lines rescanned since the last layout.
    edited: Option<Splice>,
    /// The widgets no longer match the blocks of the text.
    stale_widgets: bool,
    /// The block left out of the widgets because the caret is in it.
    pub(super) shown: Option<Shown>,
    widget_heights: Vec<Option<MeasuredHeight>>,
    /// The horizontal scroll handle of each table widget, aligned with the
    /// widgets so the editor can follow a scrolled table's offset.
    table_scrolls: Vec<Option<gpui::ScrollHandle>>,
    heights: Vec<Pixels>,
    key: Option<LayoutKey>,
    /// The selection the heights reveal markers for, and its lines.
    revealed: Option<Range<usize>>,
    revealed_lines: Option<Range<usize>>,
    paragraph: Option<(u64, usize)>,
    padding: Pixels,
    #[cfg(test)]
    pub(super) work: LayoutWork,
}

/// How much work layout has done, for tests.
#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct LayoutWork {
    pub(super) lines_classified: usize,
    pub(super) lines_scanned: usize,
    pub(super) full_passes: usize,
    pub(super) lines_measured: usize,
    pub(super) row_placements: usize,
}

impl LayoutCache {
    /// Forces the next layout to measure and place everything.
    pub(super) const fn invalidate(&mut self) {
        self.key = None;
    }

    /// The horizontal scroll handle of the widget at `index`, if it is a table.
    pub(super) fn table_scroll(&self, index: usize) -> Option<&gpui::ScrollHandle> {
        self.table_scrolls.get(index).and_then(Option::as_ref)
    }

    /// Records that an edit rescanned `lines`.
    pub(super) fn edited(&mut self, lines: Splice, blocks_changed: bool) {
        self.edited = Some(self.edited.map_or(lines, |earlier| earlier.then(lines)));
        if blocks_changed {
            self.stale_widgets = true;
        }
        // Keep the heights of the other lines with their lines.
        let kept = lines.old_end.min(lines.new_end);
        if lines.old_end <= self.heights.len() {
            self.heights.splice(
                kept..lines.old_end,
                std::iter::repeat_n(px(0.0), lines.new_end - kept),
            );
        }
        if let Some(revealed) = &mut self.revealed_lines {
            *revealed = lines.moved(revealed.start)..lines.moved(revealed.end);
        }
    }
}

impl TextArea {
    /// Brings the widgets and rows up to date for `width`.
    pub(super) fn rebuild_rows(&mut self, width: Pixels, window: &Window) {
        let revision = self.buffer.core.revision();
        if self.lines_revision != revision {
            self.refresh_folds();
        }
        let highlighted = crate::code_highlight::revision();
        if self.highlight_revision != highlighted {
            self.highlight_revision = highlighted;
            self.contexts.refresh_syntax(&self.lines);
        }
        if self.focus_mode {
            let active_line = self.buffer.line_column(self.buffer.cursor()).0;
            if self.layout.paragraph != Some((revision, active_line)) {
                self.active_paragraph = self.paragraph_around(active_line);
                self.layout.paragraph = Some((revision, active_line));
            }
        }
        let revealed = self.revealed_selection(window);
        let widgets_changed = self.update_widgets(revealed.is_some(), window);

        let key = LayoutKey {
            styles: self.buffer.shaped_cache.epoch,
            width,
            font_size: self.font_size,
            line_height: self.line_height,
            live_preview: self.live_preview,
        };
        let count = self.buffer.line_count();
        let full = !self.layout_settled
            || self.layout.key != Some(key)
            || self.layout.heights.len() != count;
        let edited = self.layout.edited.take();
        // A block showing its source has lines to measure far from the caret.
        let shown_source = self
            .layout
            .shown
            .and_then(|shown| self.blocks.widgets().nth(shown.hidden?))
            .map(|block| (block.start, block.end));
        let revealed_lines = revealed.as_ref().map(|selection| {
            let first = self.buffer.line_column(selection.start).0;
            let last = self.buffer.line_column(selection.end).0;
            let block = |line: usize| {
                self.contexts
                    .lines
                    .get(line)
                    .and_then(|context| context.block)
            };
            let first = block(first).map_or(first, |(start, _)| start.min(first));
            let last = block(last).map_or(last, |(_, end)| end.max(last));
            let (first, last) = shown_source.map_or((first, last), |(start, end)| {
                (start.min(first), end.max(last))
            });
            first..last.saturating_add(1)
        });

        let mut dirty = Vec::new();
        if full {
            #[cfg(test)]
            {
                self.layout.work.full_passes += 1;
            }
            self.layout.key = Some(key);
            self.layout.heights.clear();
            self.layout.heights.resize(count, self.line_height);
            self.layout.widget_heights.fill(None);
            dirty.clone_from(&self.visible_lines);
        } else {
            if widgets_changed || self.layout.revealed != revealed || edited.is_some() {
                let old = self.layout.revealed_lines.clone();
                for lines in old.into_iter().chain(revealed_lines.clone()) {
                    dirty.extend(lines);
                }
            }
            if let Some(edited) = edited {
                dirty.extend(edited.first..edited.new_end);
                // The first line is shaped unlike the others.
                dirty.extend([0, edited.new_end]);
            }
            dirty.sort_unstable();
            dirty.dedup();
            dirty.retain(|line| self.visible_lines.binary_search(line).is_ok());
        }
        self.layout.revealed.clone_from(&revealed);
        self.layout.revealed_lines = revealed_lines;

        let mut budget = MAX_MEASURED_LINES;
        let mut changed = self.measure_lines(&dirty, width, revealed.as_ref(), &mut budget, window);
        changed |= self.measure_widgets(width, window);
        self.layout_settled = budget > 0;

        let padding = if self.typewriter {
            let viewport = self.scroll_handle.bounds().size.height;
            let viewport = if viewport > px(0.0) {
                viewport
            } else {
                window.viewport_size().height
            };
            (viewport * 0.5).max(self.line_height)
        } else {
            px(0.0)
        };
        let unplaced = self.rows.rows.is_empty();
        if !(full || unplaced || changed || widgets_changed || self.layout.padding != padding) {
            return;
        }
        self.layout.padding = padding;
        #[cfg(test)]
        {
            self.layout.work.row_placements += 1;
        }
        let heights = &self.layout.heights;
        let widget_heights = &self.layout.widget_heights;
        let line_height = self.line_height;
        self.rows = editor_widgets::layout(
            &self.visible_lines,
            &self.widgets,
            &[],
            line_height,
            &|line| heights.get(line).copied().unwrap_or(line_height),
            &|widget| {
                widget_heights
                    .get(widget)
                    .and_then(Option::as_ref)
                    .map_or(line_height, |measured| measured.height)
            },
        );
        if padding > px(0.0) {
            for row in &mut self.rows.rows {
                row.top += padding;
            }
            self.rows.height += padding * 2.0;
        }
    }

    /// Picks the blocks drawn as widgets and places the table caret. Returns
    /// whether the set of widgets changed.
    fn update_widgets(&mut self, revealed: bool, window: &Window) -> bool {
        if !self.live_preview {
            let changed = self.layout.shown.take().is_some() || !self.widgets.is_empty();
            self.widgets.clear();
            self.layout.widget_heights.clear();
            self.layout.table_scrolls.clear();
            return changed;
        }
        if std::mem::take(&mut self.layout.stale_widgets) {
            self.layout.shown = None;
        }
        let active_line = if revealed {
            self.buffer.line_column(self.buffer.cursor()).0
        } else {
            usize::MAX
        };
        // Other blocks show their source under the caret. A table stays a
        // grid, except while its delimiter row is being typed.
        let hidden = self.blocks.widgets().position(|block| {
            (block.start..=block.end).contains(&active_line)
                && (block.kind != WidgetKind::Table || active_line == block.start + 1)
        });
        // The last frame's table caret is rebuilt from this frame's cursor,
        // and the height it measured stays: a table whose active cell did not
        // change measures the same at the same width.
        for widget in &mut self.widgets {
            widget.editing = None;
        }
        let changed = self.layout.shown != Some(Shown { hidden });
        if changed {
            // A block that kept its source keeps its height.
            let known: HashMap<*const u8, Option<MeasuredHeight>> = self
                .widgets
                .iter()
                .zip(&self.layout.widget_heights)
                .map(|(widget, height)| (Rc::as_ptr(&widget.source).cast::<u8>(), height.clone()))
                .collect();
            // A table that stays at the same line keeps its scroll offset.
            let known_scrolls: HashMap<usize, gpui::ScrollHandle> = self
                .widgets
                .iter()
                .zip(&self.layout.table_scrolls)
                .filter_map(|(widget, scroll)| scroll.clone().map(|scroll| (widget.start, scroll)))
                .collect();
            self.widgets = self
                .blocks
                .widgets()
                .enumerate()
                .filter(|(index, _)| Some(*index) != hidden)
                .map(|(_, widget)| widget)
                .collect();
            self.layout.widget_heights = self
                .widgets
                .iter()
                .map(|widget| {
                    known
                        .get(&Rc::as_ptr(&widget.source).cast::<u8>())
                        .cloned()
                        .flatten()
                })
                .collect();
            self.layout.table_scrolls = self
                .widgets
                .iter()
                .map(|widget| {
                    (widget.kind == WidgetKind::Table).then(|| {
                        known_scrolls
                            .get(&widget.start)
                            .cloned()
                            .unwrap_or_default()
                    })
                })
                .collect();
        }
        self.layout.shown = Some(Shown { hidden });
        if revealed {
            self.place_table_caret(window);
        }
        changed
    }

    /// The run of non-blank lines around `line`.
    fn paragraph_around(&self, line: usize) -> Range<usize> {
        let blank = |line: usize| self.lines.get(line).trim().is_empty();
        let line = line.min(self.lines.len() - 1);
        let (mut start, mut end) = (line, line + 1);
        if !blank(line) {
            while start > 0 && !blank(start - 1) {
                start -= 1;
            }
            while end < self.lines.len() && !blank(end) {
                end += 1;
            }
        }
        start..end
    }

    /// Gives the table holding the caret its editing state.
    fn place_table_caret(&mut self, window: &Window) {
        let cursor = self.buffer.cursor();
        let cursor_line = self.buffer.line_column(cursor).0;
        let Some(widget) = self.widgets.iter_mut().find(|widget| {
            widget.kind == WidgetKind::Table && (widget.start..=widget.end).contains(&cursor_line)
        }) else {
            return;
        };
        let start = self.buffer.line_start_for(widget.start);
        let end = start
            .saturating_add(widget.source.len())
            .min(self.buffer.content().len());
        let mut relative = cursor.saturating_sub(start).min(widget.source.len());
        if let Some(at) = painit_core::text::table::table_at(&widget.source, relative)
            && let Some(cell) = painit_core::text::table::cell_bounds(&at, at.row, at.col)
            && (relative < cell.start || relative > cell.end)
        {
            relative = if relative <= cell.start {
                cell.start
            } else {
                cell.end
            };
            // Moving the end of a selection would change what the next edit
            // replaces.
            if self.buffer.selection_range().is_empty() {
                let global = start.saturating_add(relative);
                self.buffer.set_cursor_offset(global);
                self.buffer.set_anchor_offset(global);
            }
        }
        let selection = self.buffer.selection_range();
        let relative_selection = if selection.is_empty() {
            None
        } else {
            let from = selection.start.max(start).saturating_sub(start);
            let to = selection.end.min(end).saturating_sub(start);
            (from < to).then_some(from..to)
        };
        let cell_selection = self.table_selection.and_then(|selection| {
            let at = painit_core::text::table::table_at(&widget.source, relative)?;
            selection
                .range()
                .clamp(at.table.rows.len(), at.table.columns())
                .filter(|range| range.cell_count() > 1)
        });
        widget.editing = Some(editor_widgets::TableCaret {
            cursor: relative,
            selection: relative_selection,
            cell_selection,
            focused: self.focus_handle.is_focused(window),
        });
    }

    /// Updates the heights of the `lines` no widget covers, and returns
    /// whether any of them moved.
    fn measure_lines(
        &mut self,
        lines: &[usize],
        width: Pixels,
        revealed: Option<&Range<usize>>,
        budget: &mut usize,
        window: &Window,
    ) -> bool {
        let base = self.base_metrics();
        let wrap = (self.buffer.mode == InputMode::MultiLine).then_some(width);
        let mut changed = false;
        let mut widget = 0;
        for &line in lines {
            while self
                .widgets
                .get(widget)
                .is_some_and(|block| block.end < line)
            {
                widget += 1;
            }
            if self
                .widgets
                .get(widget)
                .is_some_and(|block| block.start <= line)
            {
                continue;
            }
            let key = self.line_key(line, revealed);
            let cache = &self.buffer.shaped_cache;
            let known = cache
                .get(line)
                .filter(|cached| cached.matches(&key, wrap))
                .map(|cached| cached.height())
                .or_else(|| {
                    cache
                        .heights
                        .get(line)
                        .and_then(Option::as_ref)
                        .filter(|memo| memo.wrap == wrap && memo.key == key)
                        .map(|memo| memo.height)
                });
            let height = known.unwrap_or_else(|| {
                #[cfg(test)]
                {
                    self.layout.work.lines_measured += 1;
                }
                let source = self.buffer.line_str(line);
                let metrics = LineMetrics::of(source, &key, base);
                let guess = wrap.map_or(RowGuess::Exact(1), |width| metrics.guess(source, width));
                let (height, exact) = match guess {
                    RowGuess::Exact(rows) => (metrics.height(rows), true),
                    RowGuess::Estimate(rows) if *budget == 0 => (metrics.height(rows), false),
                    RowGuess::Estimate(_) => {
                        *budget = budget.saturating_sub(1);
                        (
                            self.shaped_line(line, key.clone(), width, window).height(),
                            true,
                        )
                    }
                };
                if exact && let Some(slot) = self.buffer.shaped_cache.heights.get_mut(line) {
                    *slot = Some(HeightMemo { key, wrap, height });
                }
                height
            });
            if let Some(slot) = self.layout.heights.get_mut(line)
                && *slot != height
            {
                *slot = height;
                changed = true;
            }
        }
        changed
    }

    /// Works out the widget heights that are not known, and returns whether
    /// any changed. Embeds and diagrams load in the background, so theirs are
    /// asked for every frame; a table is measured again only when its width
    /// or the cell being edited changes, since a table's geometry shapes
    /// every word of every cell.
    fn measure_widgets(&mut self, width: Pixels, window: &Window) -> bool {
        let width = width.max(px(1.0));
        let mut changed = false;
        for (widget, slot) in self.widgets.iter().zip(&mut self.layout.widget_heights) {
            let loads = matches!(widget.kind, WidgetKind::Media | WidgetKind::Mermaid);
            if self.visible_lines.binary_search(&widget.start).is_err() {
                continue;
            }
            let key = HeightKey {
                width,
                font_size: self.font_size,
                cell: widget.active_table_cell().and_then(|(row, column, range)| {
                    widget
                        .source
                        .get(range.clone())
                        .map(|text| (row, column, range, text.to_owned()))
                }),
            };
            if !loads && slot.as_ref().is_some_and(|measured| measured.key == key) {
                continue;
            }
            let height = widget.height(
                width,
                f32::from(self.font_size),
                self.line_height,
                &self.theme,
                self.embed_source.as_deref(),
                window,
            );
            let known = slot.as_ref().map(|measured| measured.height);
            if known.is_some_and(|known| known == height) {
                // Same height for another reason: keep the record but do not
                // place the rows again.
                if let Some(measured) = slot {
                    measured.key = key;
                }
                continue;
            }
            changed = true;
            *slot = Some(MeasuredHeight { key, height });
        }
        changed
    }
}
