//! Smart lists and quotes for the editor.
//!
//!
//! What Enter continues, what Tab and Shift+Tab indent, and how ordered
//! items renumber: pure functions over one line's text so they are testable
//! without a window.
//!
//! A line is read as `indent` `quotes` `list_indent` `marker` `task` `rest`,
//! for example `  > > - [x] done`: two spaces of outer indent, two quote
//! markers, no list indent, a `-` bullet, a checked task and `done`.

use std::ops::Range;

/// How Tab writes one indentation step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IndentStyle {
    /// A tab per step.
    #[default]
    Tabs,
    /// Four spaces per step.
    Spaces,
}

/// Whether Enter and Tab apply Markdown list and quote rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SmartLists {
    /// Continue markers and renumber ordered items.
    #[default]
    Enabled,
    /// Leave list and quote lines alone.
    Disabled,
}

impl SmartLists {
    /// Whether the smart rules apply.
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// The prefix of one line that Enter would continue.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prefix {
    /// Whitespace before the first quote marker (or list marker).
    pub indent: Range<usize>,
    /// `> ` markers, verbatim, possibly nested; empty when the line is not quoted.
    pub quotes: Range<usize>,
    /// Whitespace between the quotes and the list marker.
    pub list_indent: Range<usize>,
    /// The list marker without its trailing space; `None` on a plain line.
    pub marker: Option<Marker>,
    /// `[ ]` or `[x]` after the marker, with its trailing space.
    pub task: Option<Range<usize>>,
    /// Where the item's own text starts.
    pub content: usize,
}

/// A list marker found at the start of a line's list content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    /// A `-`, `*` or `+` bullet.
    Bullet {
        /// The marker's byte range.
        range: Range<usize>,
        /// The bullet character.
        ch: char,
    },
    /// A `1.` or `1)` ordered item.
    Ordered {
        /// The marker's byte range, digits and delimiter.
        range: Range<usize>,
        /// The number the item carries.
        number: u64,
        /// `.` or `)`.
        delimiter: char,
    },
}

impl Marker {
    fn range(&self) -> Range<usize> {
        match self {
            Self::Bullet { range, .. } | Self::Ordered { range, .. } => range.clone(),
        }
    }
}

/// Parses the continuable prefix of `line` (one line, no newline).
#[allow(
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "byte indices come from scanning the same line, which is read in one pass"
)]
#[must_use]
pub fn parse_prefix(line: &str) -> Prefix {
    let bytes = line.as_bytes();
    let mut at = 0;
    while at < bytes.len() && (bytes[at] == b' ' || bytes[at] == b'\t') {
        at += 1;
    }
    let indent = 0..at;
    let quotes_start = at;
    loop {
        if at < bytes.len() && bytes[at] == b'>' {
            at += 1;
            if at < bytes.len() && bytes[at] == b' ' {
                at += 1;
            }
            // Up to three spaces may precede a nested marker.
            let mut next = at;
            let mut spaces = 0;
            while next < bytes.len() && bytes[next] == b' ' && spaces < 3 {
                next += 1;
                spaces += 1;
            }
            if next < bytes.len() && bytes[next] == b'>' {
                at = next;
                continue;
            }
        }
        break;
    }
    let quotes = quotes_start..at;
    let mut indent = indent;
    let mut list_start = at;
    if quotes.is_empty() {
        // No quote: the leading whitespace is the list's own nesting.
        list_start = 0;
        at = indent.end;
        indent = 0..0;
    }
    while at < bytes.len() && (bytes[at] == b' ' || bytes[at] == b'\t') {
        at += 1;
    }
    let list_indent = list_start..at;
    let mut prefix = Prefix {
        indent,
        quotes,
        list_indent: list_indent.clone(),
        marker: None,
        task: None,
        content: at,
    };
    // A marker needs a space (or the end of the line) after it.
    let marker = if at < bytes.len() && matches!(bytes[at], b'-' | b'*' | b'+') {
        if at + 1 == bytes.len() || bytes[at + 1] == b' ' {
            Some(Marker::Bullet {
                range: at..at + 1,
                ch: char::from(bytes[at]),
            })
        } else {
            None
        }
    } else {
        let mut digits_end = at;
        while digits_end < bytes.len() && bytes[digits_end].is_ascii_digit() && digits_end - at < 9
        {
            digits_end += 1;
        }
        if digits_end > at
            && digits_end < bytes.len()
            && matches!(bytes[digits_end], b'.' | b')')
            && (digits_end + 1 == bytes.len() || bytes[digits_end + 1] == b' ')
        {
            Some(Marker::Ordered {
                range: at..digits_end + 1,
                number: line[at..digits_end].parse().unwrap_or(0),
                delimiter: char::from(bytes[digits_end]),
            })
        } else {
            None
        }
    };
    let Some(marker) = marker else {
        // No list: the whitespace belongs to the line's indentation.
        if prefix.quotes.is_empty() {
            prefix.indent = 0..list_indent.end;
        }
        prefix.list_indent = list_start..list_start;
        prefix.content = if prefix.quotes.is_empty() {
            prefix.indent.end
        } else {
            list_start
        };
        return prefix;
    };
    at = marker.range().end;
    if at < bytes.len() && bytes[at] == b' ' {
        at += 1;
    }
    // `[ ] ` or `[x] ` with any single character inside, including a
    // multibyte one.
    if let Some(rest) = line.get(at..)
        && let Some(after_open) = rest.strip_prefix('[')
        && let Some(mark) = after_open.chars().next()
        && after_open
            .get(mark.len_utf8()..)
            .is_some_and(|tail| tail.starts_with(']'))
    {
        let mut end = at + 1 + mark.len_utf8() + 1;
        if end == bytes.len() || bytes[end] == b' ' {
            if end < bytes.len() {
                end += 1;
            }
            prefix.task = Some(at..end);
            at = end;
        }
    }
    prefix.marker = Some(marker);
    prefix.content = at;
    prefix
}

/// What Enter does at byte `col` of `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continuation {
    /// Insert a newline followed by this prefix (the indentation alone on a
    /// plain line, the quote and list markers on a continued item).
    Insert(String),
    /// The item is empty: replace `range` of the line with `with` (clears
    /// the marker, or outdents a nested item) instead of adding a line.
    Clear {
        /// The bytes of the line to replace.
        range: Range<usize>,
        /// What replaces them.
        with: String,
    },
}

/// Smart-list behaviour for Enter at `col`: continues the marker, numbering
/// and checkbox, and clears or outdents an empty item by one `tab_size` step.
#[allow(
    clippy::indexing_slicing,
    reason = "ranges come from parse_prefix on the same line"
)]
#[must_use]
pub fn continuation(line: &str, col: usize, tab_size: u8) -> Continuation {
    let prefix = parse_prefix(line);
    if col < prefix.content {
        // Before the marker: only the leading whitespace carries over, and
        // never more than the text already before the caret.
        let mut whitespace = line[prefix.indent.clone()].to_string();
        if prefix.quotes.is_empty() {
            whitespace.push_str(&line[prefix.list_indent]);
        }
        let keep = col.min(whitespace.len());
        return Continuation::Insert(whitespace.chars().take(keep).collect());
    }
    let mut continued = String::new();
    continued.push_str(&line[prefix.indent.clone()]);
    continued.push_str(&line[prefix.quotes.clone()]);
    let Some(marker) = &prefix.marker else {
        // A bare quote line continues the quote; an empty one ends it.
        if !prefix.quotes.is_empty() && line[prefix.content..].trim().is_empty() {
            return Continuation::Clear {
                range: prefix.indent.start..line.len(),
                with: String::new(),
            };
        }
        return Continuation::Insert(continued);
    };
    if line[prefix.content..].trim().is_empty() {
        // Empty item: a nested one outdents, a top-level one loses its marker.
        if !prefix.list_indent.is_empty() {
            let unit = outdent_width(&line[prefix.list_indent.clone()], tab_size);
            let cut = prefix.list_indent.start..prefix.list_indent.start + unit;
            return Continuation::Clear {
                range: cut,
                with: String::new(),
            };
        }
        return Continuation::Clear {
            range: prefix.list_indent.start..line.len(),
            with: String::new(),
        };
    }
    continued.push_str(&line[prefix.list_indent.clone()]);
    match marker {
        Marker::Bullet { ch, .. } => {
            continued.push(*ch);
            continued.push(' ');
        }
        Marker::Ordered {
            number, delimiter, ..
        } => {
            continued.push_str(&(number + 1).to_string());
            continued.push(*delimiter);
            continued.push(' ');
        }
    }
    if prefix.task.is_some() {
        continued.push_str("[ ] ");
    }
    Continuation::Insert(continued)
}

/// Bytes of one indentation step to remove from the start of `ws`.
///
/// A tab, or up to `tab_size` spaces, so that Shift+Tab undoes exactly
/// what Tab did. Ragged indentation gives up only the spaces it has rather
/// than snapping back to the previous multiple of the step.
#[must_use]
pub fn outdent_width(ws: &str, tab_size: u8) -> usize {
    let bytes = ws.as_bytes();
    if bytes.first() == Some(&b'\t') {
        return 1;
    }
    bytes
        .iter()
        .take(usize::from(tab_size.max(1)))
        .take_while(|&&c| c == b' ')
        .count()
}

/// The indentation unit for Tab.
///
/// A tab, or four spaces whatever the tab width says.
#[must_use]
pub fn indent_unit(style: IndentStyle) -> String {
    match style {
        IndentStyle::Tabs => "\t".to_string(),
        IndentStyle::Spaces => "    ".to_string(),
    }
}

/// The display columns of an indentation string: a tab counts `tab_size`
/// columns, a space one.
fn indent_columns(ws: &str, tab_size: u8) -> usize {
    ws.bytes()
        .map(|byte| {
            if byte == b'\t' {
                usize::from(tab_size.max(1))
            } else {
                1
            }
        })
        .sum()
}

/// `columns` of indentation written back: tabs then spaces with
/// [`IndentStyle::Tabs`], spaces alone otherwise.
fn indent_string(columns: usize, style: IndentStyle, tab_size: u8) -> String {
    match style {
        IndentStyle::Tabs => {
            let width = usize::from(tab_size.max(1));
            format!(
                "{}{}",
                "\t".repeat(columns / width),
                " ".repeat(columns % width)
            )
        }
        IndentStyle::Spaces => " ".repeat(columns),
    }
}

/// What Shift+Tab does to this line's indentation.
///
/// One unit of display columns is taken off, clamped at zero, and the rest
/// is written back as tabs then spaces ([`IndentStyle::Tabs`]) or spaces.
/// The unit is `tab_size` columns with tabs, four without, as
/// [`indent_unit`]. `None` when the line has no indentation to give up.
#[allow(
    clippy::indexing_slicing,
    reason = "the whitespace range comes from parse_prefix on the same line"
)]
#[must_use]
pub fn outdent_edit(
    line: &str,
    style: IndentStyle,
    tab_size: u8,
) -> Option<(Range<usize>, String)> {
    let prefix = parse_prefix(line);
    let whitespace = if prefix.marker.is_some() {
        prefix.list_indent
    } else {
        prefix.indent
    };
    let old = &line[whitespace.clone()];
    let unit = match style {
        IndentStyle::Tabs => usize::from(tab_size.max(1)),
        IndentStyle::Spaces => 4,
    };
    let columns = indent_columns(old, tab_size).saturating_sub(unit);
    let new = indent_string(columns, style, tab_size);
    (new != old).then_some((whitespace, new))
}

/// Where an indentation step goes on this line: after the quote markers
/// for a list item, at the line start otherwise.
#[must_use]
pub fn indent_point(line: &str) -> usize {
    let prefix = parse_prefix(line);
    if prefix.marker.is_some() {
        prefix.list_indent.start
    } else {
        0
    }
}

/// The range an outdent removes from this line, if there is anything to remove.
#[allow(
    clippy::indexing_slicing,
    reason = "the whitespace range comes from parse_prefix on the same line"
)]
#[must_use]
pub fn outdent_range(line: &str, tab_size: u8) -> Option<Range<usize>> {
    let prefix = parse_prefix(line);
    let whitespace = if prefix.marker.is_some() {
        prefix.list_indent
    } else {
        prefix.indent
    };
    let width = outdent_width(&line[whitespace.clone()], tab_size);
    (width > 0).then(|| whitespace.start..whitespace.start + width)
}

/// The ordered items that follow an item at the same depth.
///
/// Each gets the number it should carry, counting from `next`. Deeper items
/// are skipped; a blank line, a bullet or a shallower line ends the list.
/// Returns `(line index, marker range, new number)` for items whose number
/// is wrong.
#[allow(
    clippy::indexing_slicing,
    reason = "ranges come from parse_prefix on each line in turn"
)]
#[must_use]
pub fn renumber_following<'a>(
    lines: impl Iterator<Item = &'a str>,
    reference: &str,
    mut next: u64,
) -> Vec<(usize, Range<usize>, u64)> {
    let parsed = parse_prefix(reference);
    let depth = (
        &reference[parsed.indent],
        &reference[parsed.quotes],
        &reference[parsed.list_indent],
    );
    let mut out = Vec::new();
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            break;
        }
        let prefix = parse_prefix(line);
        let here = (
            &line[prefix.indent.clone()],
            &line[prefix.quotes.clone()],
            &line[prefix.list_indent.clone()],
        );
        if here.0 != depth.0 || here.1 != depth.1 {
            break;
        }
        if here.2.len() > depth.2.len() {
            continue;
        }
        if here.2 != depth.2 {
            break;
        }
        match prefix.marker {
            Some(Marker::Ordered { range, number, .. }) => {
                if number != next {
                    out.push((index, range.start..range.end - 1, next));
                }
                next += 1;
            }
            _ => break,
        }
    }
    out
}

/// The numbers the ordered items of a reindented block should carry.
///
/// From the first changed line to the end of the block (a blank line), each
/// item follows its previous sibling at the same depth, and one with no
/// previous sibling (the first of a nested list, or the first left behind)
/// restarts at 1. Deeper lines are skipped on the way up; a bullet or a
/// shallower line ends a run. Returns `(line index, digits range, new
/// number)` for items whose number is wrong.
#[allow(
    clippy::indexing_slicing,
    reason = "indexes are bounded by the line vector being rewritten"
)]
#[must_use]
pub fn renumber_block(lines: &[String], changed: Range<usize>) -> Vec<(usize, Range<usize>, u64)> {
    #[derive(Clone)]
    struct Item {
        key: (String, String, String),
        number: Option<u64>,
        digits: Range<usize>,
        bullet: bool,
    }
    let mut items: Vec<Option<Item>> = lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                return None;
            }
            let prefix = parse_prefix(line);
            let key = (
                line[prefix.indent.clone()].to_string(),
                line[prefix.quotes.clone()].to_string(),
                line[prefix.list_indent.clone()].to_string(),
            );
            Some(match prefix.marker {
                Some(Marker::Ordered { range, number, .. }) => Item {
                    key,
                    number: Some(number),
                    digits: range.start..range.end - 1,
                    bullet: false,
                },
                Some(Marker::Bullet { .. }) => Item {
                    key,
                    number: None,
                    digits: 0..0,
                    bullet: true,
                },
                None => Item {
                    key,
                    number: None,
                    digits: 0..0,
                    bullet: false,
                },
            })
        })
        .collect();
    let mut out = Vec::new();
    let mut index = changed.start;
    while index < lines.len() {
        let Some(item) = items[index].clone() else {
            break;
        };
        if item.number.is_none() {
            index += 1;
            continue;
        }
        // The previous sibling: up past deeper lines and plain text.
        let mut previous = None;
        let mut above_index = index;
        while above_index > 0 {
            above_index -= 1;
            let Some(above) = &items[above_index] else {
                break;
            };
            if !above.bullet && above.number.is_none() {
                // Plain text (an item's continuation): not a sibling.
                continue;
            }
            if above.key.0 != item.key.0 || above.key.1 != item.key.1 {
                break;
            }
            if above.key.2.len() > item.key.2.len() {
                continue;
            }
            if above.key.2 != item.key.2 {
                break;
            }
            if above.bullet {
                break;
            }
            previous = above.number;
            break;
        }
        let wanted = previous.map_or(1, |number| number + 1);
        if item.number != Some(wanted) {
            out.push((index, item.digits, wanted));
            if let Some(item) = &mut items[index] {
                item.number = Some(wanted);
            }
        }
        index += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        Continuation, IndentStyle, continuation, indent_point, indent_unit, outdent_edit,
        outdent_range, renumber_block, renumber_following,
    };
    use std::ops::Range;

    fn cont(line: &str) -> Continuation {
        continuation(line, line.len(), 4)
    }

    #[test]
    fn bullets_numbers_and_tasks_continue() {
        assert_eq!(cont("- item"), Continuation::Insert("- ".into()));
        assert_eq!(cont("* item"), Continuation::Insert("* ".into()));
        assert_eq!(cont("3. item"), Continuation::Insert("4. ".into()));
        assert_eq!(cont("3) item"), Continuation::Insert("4) ".into()));
        assert_eq!(cont("- [x] done"), Continuation::Insert("- [ ] ".into()));
        assert_eq!(cont("  - nested"), Continuation::Insert("  - ".into()));
        assert_eq!(cont("\t1. nested"), Continuation::Insert("\t2. ".into()));
    }

    #[test]
    fn quotes_continue_and_combine_with_lists() {
        assert_eq!(cont("> quoted"), Continuation::Insert("> ".into()));
        assert_eq!(cont("> > deep"), Continuation::Insert("> > ".into()));
        assert_eq!(cont("> - item"), Continuation::Insert("> - ".into()));
        assert_eq!(cont("> [!note] Title"), Continuation::Insert("> ".into()));
    }

    #[test]
    fn plain_lines_keep_their_indentation_only() {
        assert_eq!(cont("text"), Continuation::Insert(String::new()));
        assert_eq!(cont("    code"), Continuation::Insert("    ".into()));
        assert_eq!(cont("-not a list"), Continuation::Insert(String::new()));
        assert_eq!(cont("1.5 not a list"), Continuation::Insert(String::new()));
    }

    #[test]
    fn empty_items_clear_or_outdent() {
        assert_eq!(
            cont("- "),
            Continuation::Clear {
                range: 0..2,
                with: String::new()
            }
        );
        assert_eq!(
            cont("- [ ] "),
            Continuation::Clear {
                range: 0..6,
                with: String::new()
            }
        );
        assert_eq!(
            cont("    - "),
            Continuation::Clear {
                range: 0..4,
                with: String::new()
            }
        );
        assert_eq!(
            cont("\t- "),
            Continuation::Clear {
                range: 0..1,
                with: String::new()
            }
        );
        assert_eq!(
            cont("> - "),
            Continuation::Clear {
                range: 2..4,
                with: String::new()
            }
        );
        assert_eq!(
            cont("> "),
            Continuation::Clear {
                range: 0..2,
                with: String::new()
            }
        );
    }

    #[test]
    fn enter_before_the_marker_does_not_continue() {
        assert_eq!(
            continuation("- item", 0, 4),
            Continuation::Insert(String::new())
        );
        assert_eq!(
            continuation("  - item", 1, 4),
            Continuation::Insert(" ".into())
        );
        assert_eq!(
            continuation("    code", 0, 4),
            Continuation::Insert(String::new())
        );
        assert_eq!(
            continuation("    code", 2, 4),
            Continuation::Insert("  ".into())
        );
        // Right after the marker's space the item counts as continued.
        assert_eq!(
            continuation("- item", 2, 4),
            Continuation::Insert("- ".into())
        );
    }

    #[test]
    fn indent_and_outdent_points() {
        assert_eq!(indent_point("- a"), 0);
        assert_eq!(indent_point("> - a"), 2);
        assert_eq!(indent_point("text"), 0);
        assert_eq!(outdent_range("    - a", 4), Some(0..4));
        assert_eq!(outdent_range("\t\t- a", 4), Some(0..1));
        assert_eq!(outdent_range("> \t- a", 4), Some(2..3));
        assert_eq!(outdent_range("- a", 4), None);
        assert_eq!(outdent_range("  text", 4), Some(0..2));
        assert_eq!(indent_unit(IndentStyle::Tabs), "\t");
        // Four spaces whatever the width.
        assert_eq!(indent_unit(IndentStyle::Spaces), "    ");
    }

    #[test]
    fn shift_tab_removes_one_unit_of_columns() {
        let spaced = |count: usize| format!("{}- b", " ".repeat(count));
        // Tabs, width 2.
        assert_eq!(
            outdent_edit(&spaced(3), IndentStyle::Tabs, 2),
            Some((0..3, " ".into()))
        );
        assert_eq!(
            outdent_edit(&spaced(2), IndentStyle::Tabs, 2),
            Some((0..2, String::new()))
        );
        assert_eq!(
            outdent_edit(&spaced(1), IndentStyle::Tabs, 2),
            Some((0..1, String::new()))
        );
        assert_eq!(
            outdent_edit(&spaced(5), IndentStyle::Tabs, 2),
            Some((0..5, "\t ".into()))
        );
        assert_eq!(
            outdent_edit("\t- b", IndentStyle::Tabs, 2),
            Some((0..1, String::new()))
        );
        assert_eq!(
            outdent_edit("\t - b", IndentStyle::Tabs, 2),
            Some((0..2, " ".into()))
        );
        assert_eq!(
            outdent_edit("   plain", IndentStyle::Tabs, 2),
            Some((0..3, " ".into()))
        );
        assert_eq!(outdent_edit("- a", IndentStyle::Tabs, 2), None);
        // Tabs, width 4.
        assert_eq!(
            outdent_edit(&spaced(3), IndentStyle::Tabs, 4),
            Some((0..3, String::new()))
        );
        assert_eq!(
            outdent_edit(&spaced(5), IndentStyle::Tabs, 4),
            Some((0..5, " ".into()))
        );
        // Spaces: the unit is four columns whatever the width says.
        assert_eq!(
            outdent_edit(&spaced(3), IndentStyle::Spaces, 2),
            Some((0..3, String::new()))
        );
        assert_eq!(
            outdent_edit(&spaced(5), IndentStyle::Spaces, 2),
            Some((0..5, " ".into()))
        );
        // After a quote marker the list's own indentation is what goes.
        assert_eq!(
            outdent_edit("> \t- a", IndentStyle::Tabs, 4),
            Some((2..3, String::new()))
        );
    }

    #[test]
    fn an_outdent_step_is_the_configured_width() {
        assert_eq!(outdent_range("    - a", 2), Some(0..2));
        assert_eq!(outdent_range("  - a", 2), Some(0..2));
        assert_eq!(outdent_range("        - a", 8), Some(0..8));
        // A tab is one level whatever the width is.
        assert_eq!(outdent_range("\t\t- a", 2), Some(0..1));
        // Indentation shallower than a step gives up what it has.
        assert_eq!(outdent_range(" - a", 2), Some(0..1));
        assert_eq!(
            continuation("    - ", 6, 2),
            Continuation::Clear {
                range: 0..2,
                with: String::new()
            }
        );
    }

    #[test]
    fn following_ordered_items_renumber() {
        let lines = ["2. b", "   - nested", "3. c", "9. d", "", "7. e"];
        let fixes = renumber_following(lines.iter().copied(), "1. a", 2);
        assert_eq!(fixes, vec![(3, 0..1, 4)]);
        let fixes = renumber_following(lines.iter().copied(), "1. a", 3);
        assert_eq!(fixes, vec![(0, 0..1, 3), (2, 0..1, 4), (3, 0..1, 5)]);
        // A bullet or a shallower line ends the run.
        let lines = ["  2. b", "- c"];
        assert_eq!(
            renumber_following(lines.iter().copied(), "  1. a", 2),
            vec![]
        );
    }

    fn block(lines: &[&str], changed: Range<usize>) -> Vec<(usize, Range<usize>, u64)> {
        let lines: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
        renumber_block(&lines, changed)
    }

    #[test]
    fn indented_items_restart_and_the_rest_close_the_gap() {
        // `2. b` was indented under `1. a`.
        let lines = ["1. a", "\t2. b", "3. c", "4. d", "", "9. e"];
        assert_eq!(
            block(&lines, 1..2),
            vec![(1, 1..2, 1), (2, 0..1, 2), (3, 0..1, 3)]
        );
        // The first item was indented: the rest restart at 1.
        let lines = ["\t1. a", "2. b", "3. c"];
        assert_eq!(block(&lines, 0..1), vec![(1, 0..1, 1), (2, 0..1, 2)]);
        // Outdented back: it follows its new sibling and its old siblings
        // below become a nested list that restarts.
        let lines = ["1. a", "\t1. x", "1. b", "\t3. y", "\t4. z", "2. c"];
        assert_eq!(
            block(&lines, 2..3),
            vec![(2, 0..1, 2), (3, 1..2, 1), (4, 1..2, 2), (5, 0..1, 3)]
        );
        // Bullets and quotes bound a run; plain lines are skipped.
        let lines = ["- a", "\t5. b", "> 1. q", "> \t7. r"];
        assert_eq!(block(&lines, 1..2), vec![(1, 1..2, 1), (3, 3..4, 1)]);
        let lines = ["1. a", "   text", "7. b"];
        assert_eq!(block(&lines, 2..3), vec![(2, 0..1, 2)]);
    }
}
