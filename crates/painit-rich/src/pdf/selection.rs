// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Text selection in a PDF: where a point falls among a page's text items,
//! what a selection covers, the text it copies, and the link it names.
//!
//! The numbering and offsets follow [`Selection`]: `a,b,c,d` is from character
//! `b` of text item `a` to character `d` of item `c`, with UTF-16 offsets.

use std::cmp::Ordering;

use super::{Selection, TextItem};

/// A place in the text: before character `offset` of item `item` on page
/// `page`, all zero-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct TextPos {
    /// Zero-based page.
    pub page: usize,
    /// Zero-based text item on the page.
    pub item: usize,
    /// Zero-based character offset in the item.
    pub offset: usize,
}

impl PartialOrd for TextPos {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TextPos {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.page, self.item, self.offset).cmp(&(other.page, other.item, other.offset))
    }
}

/// The character offset in `item` nearest `x`: before the first character
/// whose middle is right of it.
fn offset_at(item: &TextItem, x: f32) -> usize {
    item.edges
        .iter()
        .position(|(left, right)| (left + right) / 2.0 > x)
        .unwrap_or(item.edges.len())
}

/// Where the point `(x, y)` (points on the page) falls in `items`: in the
/// item whose box holds it, else the nearest item on its line, else the
/// nearest item at all. `None` when the page has no text.
#[must_use]
pub fn hit(items: &[TextItem], x: f32, y: f32) -> Option<(usize, usize)> {
    let mut best: Option<(f32, usize)> = None;
    for (index, item) in items.iter().enumerate() {
        if item.is_empty() {
            continue;
        }
        let [left, top, right, bottom] = item.bounds();
        let dx = if x < left {
            left - x
        } else if x > right {
            x - right
        } else {
            0.0
        };
        let dy = if y < top {
            top - y
        } else if y > bottom {
            y - bottom
        } else {
            0.0
        };
        // A point on an item's line is nearer than any point off it.
        let distance = if dy == 0.0 {
            dx
        } else {
            10_000.0 + dy * 100.0 + dx
        };
        if best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, index));
        }
    }
    best.map(|(_, index)| (index, offset_at(&items[index], x)))
}

/// The word around character `offset` of `item`, as a character range: a
/// run of letters and digits, a run of spaces, or one other character.
#[must_use]
pub fn word_at(item: &TextItem, offset: usize) -> (usize, usize) {
    let chars: Vec<char> = item.text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let at = offset.min(chars.len() - 1);
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' || c == '\'' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let kind = class(chars[at]);
    if kind == 2 {
        return (at, at + 1);
    }
    let mut from = at;
    while from > 0 && class(chars[from - 1]) == kind {
        from -= 1;
    }
    let mut to = at + 1;
    while to < chars.len() && class(chars[to]) == kind {
        to += 1;
    }
    (from, to)
}

/// The selected characters of one page: `(item, from, to)` for every item
/// the range `start..end` covers there, in order.
#[must_use]
pub fn page_ranges(
    items: &[TextItem],
    page: usize,
    start: TextPos,
    end: TextPos,
) -> Vec<(usize, usize, usize)> {
    if page < start.page || page > end.page || items.is_empty() {
        return Vec::new();
    }
    let first = if page == start.page { start.item } else { 0 };
    let last = if page == end.page {
        end.item.min(items.len().saturating_sub(1))
    } else {
        items.len() - 1
    };
    let mut out = Vec::new();
    for index in first..=last {
        let Some(item) = items.get(index) else {
            break;
        };
        let from = if page == start.page && index == start.item {
            start.offset.min(item.len())
        } else {
            0
        };
        let to = if page == end.page && index == end.item {
            end.offset.min(item.len())
        } else {
            item.len()
        };
        out.push((index, from, to.max(from)));
    }
    out
}

/// The selection's text as the text layer reads it: the items' characters,
/// a newline after an item that ends its line and between pages. `pages`
/// gives each page's items, or `None` when a page's text is not read yet.
#[must_use]
pub fn selected_text(
    start: TextPos,
    end: TextPos,
    pages: &dyn Fn(usize) -> Option<std::sync::Arc<Vec<TextItem>>>,
) -> String {
    let mut out = String::new();
    for page in start.page..=end.page {
        if page > start.page {
            out.push('\n');
        }
        let Some(items) = pages(page) else {
            continue;
        };
        let ranges = page_ranges(&items, page, start, end);
        let count = ranges.len();
        for (number, (index, from, to)) in ranges.into_iter().enumerate() {
            let item = &items[index];
            out.push_str(&item.slice(from, to));
            if item.has_eol && number + 1 < count {
                out.push('\n');
            }
        }
    }
    out
}

/// What "Copy" and `Ctrl+C` write: every line break a space.
#[must_use]
pub fn copy_text(text: &str) -> String {
    text.replace('\n', " ")
}

/// What "Copy as quote" writes around the link: `> text`, a blank line,
/// and the link.
#[must_use]
pub fn quote(text: &str, link: &str) -> String {
    format!("> {}\n\n{link}", copy_text(text))
}

/// The `selection=` of a range on one page, offsets in UTF-16 units.
#[must_use]
pub fn link_selection(items: &[TextItem], start: TextPos, end: TextPos) -> Option<Selection> {
    let first = items.get(start.item)?;
    let last = items.get(end.item)?;
    Some(Selection {
        start_item: start.item,
        start_offset: first.utf16_offset(start.offset),
        end_item: end.item,
        end_offset: last.utf16_offset(end.offset),
    })
}

/// A link's `selection=` back as positions on `page`, clamped to the items;
/// `None` when it names an item the page does not have.
#[must_use]
pub fn resolve_selection(
    items: &[TextItem],
    page: usize,
    selection: Selection,
) -> Option<(TextPos, TextPos)> {
    let first = items.get(selection.start_item)?;
    let last = items.get(selection.end_item)?;
    let start = TextPos {
        page,
        item: selection.start_item,
        offset: first.char_index(selection.start_offset),
    };
    let end = TextPos {
        page,
        item: selection.end_item,
        offset: last.char_index(selection.end_offset),
    };
    (start <= end).then_some((start, end))
}

#[cfg(test)]
mod tests {
    use super::{
        TextPos, copy_text, hit, link_selection, quote, resolve_selection, selected_text, word_at,
    };
    use crate::pdf::{Selection, TextItem};
    use std::sync::Arc;

    fn item(text: &str, x: f32, baseline: f32, eol: bool) -> TextItem {
        let edges = text
            .chars()
            .enumerate()
            .map(|(index, _)| (x + index as f32 * 6.0, x + (index as f32 + 1.0) * 6.0))
            .collect();
        TextItem {
            text: text.to_owned(),
            has_eol: eol,
            edges,
            baseline,
            size: 12.0,
        }
    }

    fn page() -> Vec<TextItem> {
        vec![
            item("Hello world", 72.0, 72.0, true),
            item("Kern ed", 72.0, 92.0, true),
            item("Wide", 72.0, 112.0, false),
            item(" ", 96.0, 112.0, false),
            item("gap", 123.0, 112.0, true),
        ]
    }

    fn pos(item: usize, offset: usize) -> TextPos {
        TextPos {
            page: 0,
            item,
            offset,
        }
    }

    #[test]
    fn the_observed_multi_item_selection_reads_and_copies_as_obsidian_did() {
        let items = Arc::new(page());
        let pages = |p: usize| (p == 0).then(|| items.clone());
        let text = selected_text(pos(0, 2), pos(4, 3), &pages);
        assert_eq!(text, "llo world\nKern ed\nWide gap");
        assert_eq!(copy_text(&text), "llo world Kern ed Wide gap");
        let selection = link_selection(&items, pos(0, 2), pos(4, 3)).expect("selection");
        assert_eq!(selection.to_value(), "0,2,4,3");
        assert_eq!(
            quote(&text, "[[x]]"),
            "> llo world Kern ed Wide gap\n\n[[x]]"
        );
    }

    #[test]
    fn a_partial_selection_keeps_its_trailing_space() {
        let items = Arc::new(page());
        let pages = |_: usize| Some(items.clone());
        assert_eq!(selected_text(pos(1, 2), pos(1, 5), &pages), "rn ");
    }

    #[test]
    fn a_selection_over_two_pages_breaks_between_them() {
        let one = Arc::new(vec![item("Black text", 0.0, 10.0, false)]);
        let two = Arc::new(vec![item("Second page first line", 0.0, 10.0, true)]);
        let pages = |p: usize| Some(if p == 0 { one.clone() } else { two.clone() });
        let end = TextPos {
            page: 1,
            item: 0,
            offset: 22,
        };
        let text = selected_text(pos(0, 0), end, &pages);
        assert_eq!(copy_text(&text), "Black text Second page first line");
    }

    #[test]
    fn a_point_falls_in_its_item_or_the_nearest_on_its_line() {
        let items = page();
        assert_eq!(hit(&items, 72.0 + 2.0 * 6.0 + 4.0, 68.0), Some((0, 3)));
        assert_eq!(hit(&items, 400.0, 68.0), Some((0, 11)));
        assert_eq!(hit(&items, 10.0, 88.0), Some((1, 0)));
        assert_eq!(hit(&[], 0.0, 0.0), None);
    }

    #[test]
    fn a_double_click_takes_the_word() {
        let text = item("Hello world", 0.0, 0.0, false);
        assert_eq!(word_at(&text, 8), (6, 11));
        assert_eq!(word_at(&text, 5), (5, 6));
        assert_eq!(word_at(&text, 0), (0, 5));
        let dotted = item("one.", 0.0, 0.0, false);
        assert_eq!(word_at(&dotted, 3), (3, 4));
    }

    #[test]
    fn a_link_selection_resolves_back_or_not_at_all() {
        let items = page();
        let selection = Selection::parse("0,2,4,3").expect("selection");
        assert_eq!(
            resolve_selection(&items, 0, selection),
            Some((pos(0, 2), pos(4, 3)))
        );
        let bad = Selection::parse("999,0,999,4").expect("selection");
        assert_eq!(resolve_selection(&items, 0, bad), None);
    }
}
