//! Moving a Markdown section relative to another heading.
//!
//! Line numbers are one-based source lines, matching the outline pane's
//! entries. A section runs from its heading through the line before the next
//! heading of the same or a higher level. Headings are those the outline
//! lists, from [`Document::parse`]; a setext section starts at its text line.

use crate::markdown::Document;

/// Where a moved section lands relative to the target heading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionPlacement {
    /// Directly before the target heading.
    Before,
    /// Directly after the target section.
    After,
}

/// Result of moving a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionMove {
    /// Rewritten Markdown source.
    pub text: String,
    /// One-based line of the moved section's heading in [`Self::text`].
    pub heading_line: u32,
}

/// Moves the section starting at `from_line` to `target_line`.
///
/// Returns `None` when either line is not a heading, when the target is inside
/// the moved section, or when the numbers are out of range.
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "the splice, target remap, and reassembly read best in one place"
)]
pub fn move_section(
    source: &str,
    from_line: u32,
    target_line: u32,
    placement: SectionPlacement,
) -> Option<SectionMove> {
    let from = usize::try_from(from_line).ok()?.checked_sub(1)?;
    let target = usize::try_from(target_line).ok()?.checked_sub(1)?;
    if from == target {
        return None;
    }
    // A leading BOM stays first, wherever the first section goes.
    let (bom, source) = source
        .strip_prefix('\u{feff}')
        .map_or(("", source), |rest| ("\u{feff}", rest));
    let trailing_newline = source.ends_with('\n');
    let mut lines: Vec<String> = source
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    if trailing_newline {
        lines.pop();
    }
    let levels = heading_levels(&lines);
    let source_level = levels.get(from).copied().flatten()?;
    levels.get(target).copied().flatten()?;
    let from_end = section_end(&levels, from, source_level)?;
    if target > from && target < from_end {
        return None;
    }

    let mut block: Vec<String> = lines.get(from..from_end)?.to_vec();
    while block.last().is_some_and(|line| line.trim().is_empty()) {
        block.pop();
    }
    if block.is_empty() {
        return None;
    }

    let mut remove_end = from_end;
    while remove_end < lines.len()
        && lines
            .get(remove_end)
            .is_some_and(|line| line.trim().is_empty())
    {
        remove_end += 1;
    }
    let removed = remove_end.checked_sub(from)?;
    let mut remaining: Vec<String> = Vec::with_capacity(lines.len().saturating_sub(removed));
    remaining.extend(lines.get(..from)?.iter().cloned());
    remaining.extend(lines.get(remove_end..)?.iter().cloned());
    if from > 0
        && from < remaining.len()
        && remaining
            .get(from - 1)
            .is_some_and(|line| line.trim().is_empty())
        && remaining
            .get(from)
            .is_some_and(|line| line.trim().is_empty())
    {
        let _removed = remaining.remove(from);
    }
    while remaining.last().is_some_and(|line| line.trim().is_empty()) {
        remaining.pop();
    }

    let target_idx = if target >= remove_end {
        target.checked_sub(removed)?
    } else if target < from {
        target
    } else {
        return None;
    };
    let remaining_levels = heading_levels(&remaining);
    let insert_at = match placement {
        SectionPlacement::Before => target_idx,
        SectionPlacement::After => {
            let level = remaining_levels.get(target_idx).copied().flatten()?;
            let mut end = section_end(&remaining_levels, target_idx, level)?;
            while end > target_idx
                && remaining
                    .get(end - 1)
                    .is_some_and(|line| line.trim().is_empty())
            {
                end -= 1;
            }
            end
        }
    };

    let mut before: Vec<String> = remaining.get(..insert_at)?.to_vec();
    while before.last().is_some_and(|line| line.trim().is_empty()) {
        before.pop();
    }
    let after: Vec<String> = remaining
        .get(insert_at..)?
        .iter()
        .skip_while(|line| line.trim().is_empty())
        .cloned()
        .collect();

    let heading_index = if before.is_empty() {
        0
    } else {
        before.len() + 1
    };
    let mut result: Vec<String> = Vec::with_capacity(before.len() + block.len() + after.len() + 2);
    result.extend(before);
    if !result.is_empty() {
        result.push(String::new());
    }
    result.extend(block);
    if !after.is_empty() {
        result.push(String::new());
        result.extend(after);
    }
    let mut text = format!("{bom}{}", result.join("\n"));
    if trailing_newline {
        text.push('\n');
    }
    let heading_line = u32::try_from(heading_index).ok()?.checked_add(1)?;
    Some(SectionMove { text, heading_line })
}

/// Heading level per line, as the outline sees it.
fn heading_levels(lines: &[String]) -> Vec<Option<u8>> {
    let mut out = vec![None; lines.len()];
    for heading in Document::parse(&lines.join("\n"), "").headings {
        let index = usize::try_from(heading.line).ok();
        if let Some(slot) = index
            .and_then(|line| line.checked_sub(1))
            .and_then(|index| out.get_mut(index))
        {
            *slot = Some(heading.level.number());
        }
    }
    out
}

/// End line (exclusive) of the section starting at `start`.
fn section_end(levels: &[Option<u8>], start: usize, level: u8) -> Option<usize> {
    levels.get(start)?;
    let mut index = start.checked_add(1)?;
    while let Some(candidate) = levels.get(index) {
        if candidate.is_some_and(|next| next <= level) {
            return Some(index);
        }
        index = index.saturating_add(1);
    }
    Some(levels.len())
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests use fixed fixtures and index them directly"
)]
mod tests {
    use super::{SectionPlacement, move_section};

    const DOC: &str = "# A\n\na1\n\n# B\n\n## B.1\n\nb1\n\n# C\n\nc1\n";

    #[test]
    fn moving_before_a_later_heading_moves_the_whole_section() {
        let moved = move_section(DOC, 1, 11, SectionPlacement::Before).expect("section moves");
        assert_eq!(
            moved.text,
            "# B\n\n## B.1\n\nb1\n\n# A\n\na1\n\n# C\n\nc1\n"
        );
        assert_eq!(moved.heading_line, 7);
    }

    #[test]
    fn moving_up_places_the_section_before_the_target() {
        let moved = move_section(DOC, 11, 1, SectionPlacement::Before).expect("section moves");
        assert_eq!(
            moved.text,
            "# C\n\nc1\n\n# A\n\na1\n\n# B\n\n## B.1\n\nb1\n"
        );
        assert_eq!(moved.heading_line, 1);
    }

    #[test]
    fn moving_after_a_section_places_it_below_its_children() {
        let moved = move_section(DOC, 1, 5, SectionPlacement::After).expect("section moves");
        assert_eq!(
            moved.text,
            "# B\n\n## B.1\n\nb1\n\n# A\n\na1\n\n# C\n\nc1\n"
        );
        assert_eq!(moved.heading_line, 7);
    }

    #[test]
    fn moving_into_its_own_child_is_rejected() {
        let nested = "# A\n\n## A.1\n\nx\n\n# B\n";
        assert!(move_section(DOC, 1, 1, SectionPlacement::Before).is_none());
        assert!(move_section(nested, 1, 3, SectionPlacement::Before).is_none());
        assert!(move_section(DOC, 2, 5, SectionPlacement::Before).is_none());
        assert!(move_section(DOC, 99, 5, SectionPlacement::Before).is_none());
    }

    #[test]
    fn headings_inside_fences_do_not_split_sections() {
        let doc = "# A\n\n```md\n# fake\n```\n\na1\n\n# B\n\nb1\n";
        let moved = move_section(doc, 9, 1, SectionPlacement::Before).expect("section moves");
        assert!(
            moved
                .text
                .starts_with("# B\n\nb1\n\n# A\n\n```md\n# fake\n```\n\na1\n")
        );
    }

    #[test]
    fn setext_headings_bound_sections_and_can_be_moved() {
        let doc = "# A\na\n\nB\n=\nb\n\n# C\nc\n";
        let moved = move_section(doc, 1, 8, SectionPlacement::After).expect("A moves");
        assert_eq!(moved.text, "B\n=\nb\n\n# C\nc\n\n# A\na\n");
        let moved = move_section(doc, 4, 1, SectionPlacement::Before).expect("B moves");
        assert_eq!(moved.text, "B\n=\nb\n\n# A\na\n\n# C\nc\n");
    }

    #[test]
    fn headings_inside_comments_do_not_split_sections() {
        let doc = "# A\n\n%%\n# hidden\n%%\n\n> ```\n> # quoted\n> ```\n\n# B\n";
        assert!(move_section(doc, 4, 1, SectionPlacement::Before).is_none());
        let moved = move_section(doc, 11, 1, SectionPlacement::Before).expect("B moves");
        assert_eq!(
            moved.text,
            "# B\n\n# A\n\n%%\n# hidden\n%%\n\n> ```\n> # quoted\n> ```\n"
        );
    }

    #[test]
    fn a_byte_order_mark_stays_at_the_start() {
        let moved =
            move_section("\u{feff}# A\n\n# B\n", 3, 1, SectionPlacement::Before).expect("B moves");
        assert_eq!(moved.text, "\u{feff}# B\n\n# A\n");
    }
}
