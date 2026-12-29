//! The editor's slash-command menu: what the `/` typed on a line asks for,
//! which commands match the query, and the edits accepting one writes.
//!
//! Triggering, filtering, and the resulting edits are pure text operations so
//! the menu can be tested headlessly. The UI only renders the rows and hands
//! the chosen command back here.

use std::ops::Range;

use crate::search::fuzzy_match;
use crate::text::{BlockInsert, TextBuffer, format, table};

/// Maximum number of rows the menu shows at once.
pub const LIMIT: usize = 10;

/// One command the slash menu can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    /// Insert a callout block.
    Callout,
    /// Insert a fenced code block.
    CodeBlock,
    /// Insert a `$$` math block.
    MathBlock,
    /// Insert a horizontal rule.
    HorizontalRule,
    /// Insert a footnote reference and definition.
    Footnote,
    /// Insert a pipe table.
    Table,
    /// Insert today's date.
    CurrentDate,
    /// Insert the current time.
    CurrentTime,
    /// Insert the content of a template note.
    Template,
}

impl Command {
    /// Every command in menu order.
    pub const ALL: [Self; 9] = [
        Self::Callout,
        Self::Table,
        Self::CodeBlock,
        Self::MathBlock,
        Self::CurrentDate,
        Self::CurrentTime,
        Self::Footnote,
        Self::Template,
        Self::HorizontalRule,
    ];

    /// Stable command identifier, matching the command catalog when one exists.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Callout => "editor:insert-callout",
            Self::CodeBlock => "editor:insert-codeblock",
            Self::MathBlock => "editor:insert-mathblock",
            Self::HorizontalRule => "editor:insert-horizontal-rule",
            Self::Footnote => "editor:insert-footnote",
            Self::Table => "editor:insert-table",
            Self::CurrentDate => "insert-current-date",
            Self::CurrentTime => "insert-current-time",
            Self::Template => "insert-template",
        }
    }

    /// The label shown in the slash menu.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Callout => "Callout",
            Self::CodeBlock => "Code block",
            Self::MathBlock => "Math block",
            Self::HorizontalRule => "Horizontal rule",
            Self::Footnote => "Footnote",
            Self::Table => "Table",
            Self::CurrentDate => "Current date",
            Self::CurrentTime => "Current time",
            Self::Template => "Template",
        }
    }

    /// A short description shown beside the label.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::Callout => "Insert a callout block",
            Self::CodeBlock => "Insert a fenced code block",
            Self::MathBlock => "Insert a math block",
            Self::HorizontalRule => "Insert a divider",
            Self::Footnote => "Insert a footnote",
            Self::Table => "Insert a table",
            Self::CurrentDate => "Insert today's date",
            Self::CurrentTime => "Insert the current time",
            Self::Template => "Insert a template",
        }
    }

    /// Extra search terms that are not in the label or description.
    #[must_use]
    pub const fn keywords(self) -> &'static str {
        match self {
            Self::Callout => "note info warning tip callout",
            Self::CodeBlock => "codeblock fence code",
            Self::MathBlock => "latex formula math",
            Self::HorizontalRule => "rule divider separator horizontal",
            Self::Footnote => "footnote reference",
            Self::Table => "grid table",
            Self::CurrentDate => "today date current",
            Self::CurrentTime => "now clock time current",
            Self::Template => "snippet template",
        }
    }

    /// The core plugin whose state decides whether this row is offered.
    #[must_use]
    pub const fn plugin(self) -> Option<&'static str> {
        match self {
            Self::CurrentDate | Self::CurrentTime | Self::Template => Some("templates"),
            _ => None,
        }
    }

    /// The block insertion this command delegates to, when it is one.
    #[must_use]
    pub const fn block_insert(self) -> Option<BlockInsert> {
        match self {
            Self::Callout => Some(BlockInsert::Callout),
            Self::CodeBlock => Some(BlockInsert::CodeBlock),
            Self::MathBlock => Some(BlockInsert::MathBlock),
            Self::HorizontalRule => Some(BlockInsert::HorizontalRule),
            Self::Footnote => Some(BlockInsert::Footnote),
            Self::Table | Self::CurrentDate | Self::CurrentTime | Self::Template => None,
        }
    }
}

/// What the text before the cursor asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Triggered<'a> {
    /// Byte range on the line the query replaces: the `/` and the typed query.
    pub range: Range<usize>,
    /// Text typed after the `/`.
    pub query: &'a str,
}

/// Returns the slash query ending at byte column `col` on `line`.
///
/// The `/` must start the line or follow whitespace, and the token holds no
/// further `/`. A space ends the query, so normal prose such as `and / or` and
/// paths such as `a/b` never open the menu.
#[must_use]
pub fn trigger(line: &str, col: usize) -> Option<Triggered<'_>> {
    let col = col.min(line.len());
    if !line.is_char_boundary(col) {
        return None;
    }
    let before = line.get(..col)?;
    let token_start = before
        .char_indices()
        .rev()
        .find(|(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| {
            index.saturating_add(character.len_utf8())
        });
    let token = before.get(token_start..)?;
    let query = token.strip_prefix('/')?;
    if query.contains('/') {
        return None;
    }
    Some(Triggered {
        range: token_start..col,
        query,
    })
}

/// One row of the slash menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Command accepting the row runs.
    pub command: Command,
    /// Display label.
    pub label: String,
    /// Muted description.
    pub detail: String,
    /// Byte ranges of `label` that the query matched.
    pub ranges: Vec<Range<usize>>,
}

/// Returns the commands matching `query`, best match first.
///
/// An empty query lists every command in menu order.
#[must_use]
pub fn suggestions(query: &str) -> Vec<Suggestion> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Command::ALL
            .into_iter()
            .map(|command| Suggestion {
                command,
                label: command.label().to_owned(),
                detail: command.detail().to_owned(),
                ranges: Vec::new(),
            })
            .collect();
    }
    let mut scored: Vec<(f64, Suggestion)> = Command::ALL
        .into_iter()
        .filter_map(|command| {
            let scenario = [
                label_match(command, trimmed, 4.0),
                id_match(command, trimmed),
                keyword_match(command, trimmed),
            ]
            .into_iter()
            .flatten()
            .max_by(|left, right| left.0.total_cmp(&right.0));
            scenario.map(|(score, ranges)| {
                (
                    score,
                    Suggestion {
                        command,
                        label: command.label().to_owned(),
                        detail: command.detail().to_owned(),
                        ranges,
                    },
                )
            })
        })
        .collect();
    // `sort_by` is stable, so equal scores keep menu order.
    scored.sort_by(|left, right| right.0.total_cmp(&left.0));
    let mut rows: Vec<Suggestion> = scored.into_iter().map(|(_, row)| row).collect();
    rows.truncate(LIMIT);
    rows
}

fn label_match(command: Command, query: &str, bonus: f64) -> Option<(f64, Vec<Range<usize>>)> {
    fuzzy_match(query, command.label()).map(|matched| (matched.score + bonus, matched.ranges))
}

fn id_match(command: Command, query: &str) -> Option<(f64, Vec<Range<usize>>)> {
    fuzzy_match(query, command.id()).map(|matched| (matched.score + 1.0, Vec::new()))
}

fn keyword_match(command: Command, query: &str) -> Option<(f64, Vec<Range<usize>>)> {
    fuzzy_match(query, command.keywords()).map(|matched| (matched.score, Vec::new()))
}

/// Edits accepting a command writes and the selection that follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Range replacements in original-text coordinates.
    pub edits: Vec<(Range<usize>, String)>,
    /// Selection after every edit, in post-edit coordinates.
    pub selection: Range<usize>,
}

/// Builds the edits that replace `triggered` with `command`'s insertion.
///
/// `caret` is the byte offset of the cursor that triggered the menu;
/// `triggered.range` is relative to the line holding it. `payload` is inserted
/// verbatim for [`Command::CurrentDate`], [`Command::CurrentTime`], and
/// [`Command::Template`]; other commands ignore it. The returned edits can be
/// handed to [`TextBuffer::edit_many`] as one undo step.
#[must_use]
pub fn apply(
    text: &str,
    caret: usize,
    triggered: &Triggered<'_>,
    command: Command,
    payload: &str,
) -> Applied {
    let (removed, caret_removed) = remove_trigger(text, caret, triggered);
    let line_starts = line_starts(&removed);
    let (plan_edits, selection) = match command {
        Command::CurrentDate | Command::CurrentTime | Command::Template => (
            vec![(caret_removed..caret_removed, payload.to_owned())],
            caret_removed.saturating_add(payload.len())
                ..caret_removed.saturating_add(payload.len()),
        ),
        Command::Table => table_plan(&removed, &line_starts, caret_removed),
        Command::Callout => block_plan(&removed, &line_starts, caret_removed, BlockInsert::Callout),
        Command::CodeBlock => block_plan(
            &removed,
            &line_starts,
            caret_removed,
            BlockInsert::CodeBlock,
        ),
        Command::MathBlock => block_plan(
            &removed,
            &line_starts,
            caret_removed,
            BlockInsert::MathBlock,
        ),
        Command::HorizontalRule => block_plan(
            &removed,
            &line_starts,
            caret_removed,
            BlockInsert::HorizontalRule,
        ),
        Command::Footnote => {
            block_plan(&removed, &line_starts, caret_removed, BlockInsert::Footnote)
        }
    };
    let edits = replacement_edit(text, &apply_plan(&removed, plan_edits))
        .into_iter()
        .collect();
    Applied { edits, selection }
}

/// Builds the edits that replace `triggered` with `payload` verbatim.
///
/// The slash menu uses this to insert a declarative snippet body. The returned
/// selection is the caret after the inserted text, and the edits can be handed
/// to [`TextBuffer::edit_many`] as one undo step.
#[must_use]
pub fn insert(text: &str, caret: usize, triggered: &Triggered<'_>, payload: &str) -> Applied {
    let (removed, caret_removed) = remove_trigger(text, caret, triggered);
    let plan_edits = vec![(caret_removed..caret_removed, payload.to_owned())];
    let selection =
        caret_removed.saturating_add(payload.len())..caret_removed.saturating_add(payload.len());
    let edits = replacement_edit(text, &apply_plan(&removed, plan_edits))
        .into_iter()
        .collect();
    Applied { edits, selection }
}

/// Returns `text` without the triggered slash query and the caret offset in it.
fn remove_trigger(text: &str, caret: usize, triggered: &Triggered<'_>) -> (String, usize) {
    let caret = caret.min(text.len());
    let line_start = text
        .get(..caret)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |index| index.saturating_add(1));
    let start = line_start
        .saturating_add(triggered.range.start)
        .min(text.len());
    let end = line_start
        .saturating_add(triggered.range.end)
        .min(text.len())
        .max(start);
    let mut removed = String::with_capacity(text.len().saturating_sub(end.saturating_sub(start)));
    removed.push_str(text.get(..start).unwrap_or_default());
    removed.push_str(text.get(end..).unwrap_or_default());
    let caret_removed = start.min(removed.len());
    (removed, caret_removed)
}

/// The text `plan` leaves behind. `plan` is in `text` coordinates and its
/// ranges do not overlap.
fn apply_plan(text: &str, mut plan: Vec<(Range<usize>, String)>) -> String {
    plan.sort_by_key(|(range, _)| (range.start, range.end));
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    for (range, replacement) in plan {
        result.push_str(text.get(cursor..range.start).unwrap_or_default());
        result.push_str(&replacement);
        cursor = range.end.max(cursor);
    }
    result.push_str(text.get(cursor..).unwrap_or_default());
    result
}

/// The one edit that turns `before` into `after`, or `None` when they match.
///
/// Removing the typed command and inserting its block can touch the same
/// bytes, so they are written as a single replacement rather than as edits
/// that would overlap.
fn replacement_edit(before: &str, after: &str) -> Option<(Range<usize>, String)> {
    if before == after {
        return None;
    }
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .map(|(shared, _)| shared.len_utf8())
        .sum();
    let old = before.get(prefix..).unwrap_or_default();
    let new = after.get(prefix..).unwrap_or_default();
    let suffix: usize = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(shared, _)| shared.len_utf8())
        .sum();
    let old_end = before.len().saturating_sub(suffix);
    let new_end = new.len().saturating_sub(suffix);
    Some((
        prefix..old_end,
        new.get(..new_end).unwrap_or_default().to_owned(),
    ))
}

fn block_plan(
    text: &str,
    line_starts: &[usize],
    caret: usize,
    kind: BlockInsert,
) -> (Vec<(Range<usize>, String)>, Range<usize>) {
    format::block_insert_plan(text, line_starts, caret, kind)
}

/// The table insertion from [`TextBuffer::insert_table`], applied to plain text.
fn table_plan(
    text: &str,
    line_starts: &[usize],
    caret: usize,
) -> (Vec<(Range<usize>, String)>, Range<usize>) {
    let line = line_starts
        .partition_point(|&start| start <= caret)
        .saturating_sub(1);
    let current_line_end = line_end(text, line_starts, line);
    let edit = table::insert_table();
    let mut insertion = edit.text;
    let mut cursor = current_line_end.saturating_add(edit.cursor);
    let line_start = line_starts.get(line).copied().unwrap_or(0);
    if !text
        .get(line_start..current_line_end)
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        // A table cannot interrupt a longer paragraph, so without a blank line
        // of its own the block stays paragraph text.
        insertion.insert(0, '\n');
        cursor = cursor.saturating_add(1);
    }
    if line_starts.get(line.saturating_add(1)).is_some() {
        let next_start = line_starts
            .get(line.saturating_add(1))
            .copied()
            .unwrap_or(current_line_end);
        let next_end = line_end(text, line_starts, line.saturating_add(1));
        let next_blank = text
            .get(next_start..next_end)
            .is_none_or(|next| next.trim().is_empty());
        if next_blank {
            // The line below is blank already: one more newline would leave two
            // blank lines under the table.
            insertion.pop();
        }
    }
    (
        vec![(current_line_end..current_line_end, insertion)],
        cursor..cursor,
    )
}

fn line_end(text: &str, line_starts: &[usize], line: usize) -> usize {
    line_starts
        .get(line.saturating_add(1))
        .map_or(text.len(), |next| next.saturating_sub(1))
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(
            text.match_indices('\n')
                .map(|(index, _)| index.saturating_add(1)),
        )
        .collect()
}

/// Runs `command` against a real [`TextBuffer`], for tests and callers that
/// already own a buffer.
pub fn apply_to_buffer(
    buffer: &mut TextBuffer,
    caret: usize,
    triggered: &Triggered<'_>,
    command: Command,
    payload: &str,
) -> bool {
    let applied = apply(buffer.text(), caret, triggered, command, payload);
    buffer.edit_many(
        applied.edits,
        applied.selection.end,
        Some(applied.selection.start),
    )
}

#[cfg(test)]
mod tests {
    use super::{Command, LIMIT, apply, suggestions, trigger};
    use crate::text::TextBuffer;

    fn trigger_at(line: &str) -> Option<(std::ops::Range<usize>, &str)> {
        trigger(line, line.len()).map(|triggered| (triggered.range, triggered.query))
    }

    #[test]
    fn slash_starts_a_line_or_follows_whitespace() {
        assert_eq!(trigger_at("/"), Some((0..1, "")));
        assert_eq!(trigger_at("/co"), Some((0..3, "co")));
        assert_eq!(trigger_at("  /call"), Some((2..7, "call")));
        assert_eq!(trigger_at("say /date"), Some((4..9, "date")));
        assert_eq!(trigger_at("héllo /x"), Some((7..9, "x")));
    }

    #[test]
    fn prose_paths_and_spaces_do_not_trigger() {
        assert_eq!(trigger_at("and/or"), None);
        assert_eq!(trigger_at("and / or"), None);
        assert_eq!(trigger_at("https://example.com/"), None);
        assert_eq!(trigger_at("a /b /c"), Some((5..7, "c")));
        assert_eq!(trigger_at("/code "), None);
        // A cursor before the end of a token still sees its own query.
        let triggered = trigger("/codeblock", 5).expect("triggers");
        assert_eq!(triggered.query, "code");
        assert_eq!(triggered.range, 0..5);
        // A column inside a multibyte character is not a boundary.
        assert_eq!(trigger("é/x", 1), None);
    }

    #[test]
    fn suggestions_list_every_command_then_rank_fuzzy_matches() {
        let all = suggestions("");
        assert_eq!(all.len(), Command::ALL.len());
        assert_eq!(all.first().map(|row| row.command), Some(Command::Callout));

        let call = suggestions("call");
        assert_eq!(call.first().map(|row| row.command), Some(Command::Callout));
        assert!(!call.first().is_some_and(|row| row.ranges.is_empty()));

        let code = suggestions("code");
        assert_eq!(
            code.first().map(|row| row.command),
            Some(Command::CodeBlock)
        );

        let date = suggestions("date");
        assert_eq!(
            date.first().map(|row| row.command),
            Some(Command::CurrentDate)
        );

        let table = suggestions("tbl");
        assert_eq!(table.first().map(|row| row.command), Some(Command::Table));

        assert_eq!(suggestions("zzzzzz"), Vec::new());
        assert!(suggestions("").len() <= LIMIT);
    }

    fn run(
        source: &str,
        caret: usize,
        command: Command,
        payload: &str,
    ) -> (String, std::ops::Range<usize>) {
        let line_start = source
            .get(..caret)
            .and_then(|before| before.rfind('\n'))
            .map_or(0, |index| index.saturating_add(1));
        let line_end = source
            .get(caret..)
            .and_then(|after| after.find('\n'))
            .map_or(source.len(), |index| caret.saturating_add(index));
        let line = source.get(line_start..line_end).unwrap_or_default();
        let column = caret.saturating_sub(line_start);
        let triggered = trigger(line, column).expect("a slash trigger");
        let applied = apply(source, caret, &triggered, command, payload);
        let selection = applied.selection.clone();
        let mut buffer = TextBuffer::new();
        buffer.load(source);
        // Put the buffer's caret where the menu was opened.
        buffer.edit_many(applied.edits, selection.end, Some(selection.start));
        (buffer.text().to_owned(), buffer.selection())
    }

    #[test]
    fn accepting_a_callout_replaces_the_slash_query_on_an_empty_line() {
        let (text, selection) = run("/callout", 8, Command::Callout, "");
        assert_eq!(text, "\n> [!NOTE] Title\n> Contents\n");
        let selected = text.get(selection).unwrap_or_default();
        assert_eq!(selected, "NOTE");
    }

    #[test]
    fn accepting_a_code_block_replaces_the_slash_query() {
        let (text, selection) = run("/code", 5, Command::CodeBlock, "");
        assert_eq!(text, "```\n\n```");
        assert_eq!(selection, 4..4);
    }

    #[test]
    fn accepting_a_table_replaces_the_slash_query() {
        let (text, selection) = run("/table", 6, Command::Table, "");
        assert_eq!(text, "\n|     |     |\n| --- | --- |\n|     |     |\n");
        assert_eq!(selection, 2..2);
    }

    #[test]
    fn accepting_a_date_or_template_inserts_its_payload() {
        let (text, selection) = run("/date", 5, Command::CurrentDate, "2026-12-17");
        assert_eq!(text, "2026-12-17");
        assert_eq!(selection, 10..10);

        let (text, selection) = run("before\n/templ", 13, Command::Template, "# Meeting\n");
        assert_eq!(text, "before\n# Meeting\n");
        assert_eq!(selection, 17..17);
    }

    #[test]
    fn accepting_a_footnote_on_a_document_keeps_the_definition_at_the_end() {
        let source = "Body /footnote\ntail";
        let cursor = source.find("/footnote").unwrap_or(0).saturating_add(9);
        let (text, selection) = run(source, cursor, Command::Footnote, "");
        assert_eq!(text, "Body [^1]\ntail\n\n[^1]: \n");
        assert_eq!(selection, 9..9);
    }

    #[test]
    fn accepting_a_command_on_a_later_line_replaces_only_that_query() {
        let source = "first line\n/date\nlast line";
        let cursor = source.find("/date").unwrap_or(0).saturating_add(5);
        let (text, selection) = run(source, cursor, Command::CurrentDate, "2026-12-17");
        assert_eq!(text, "first line\n2026-12-17\nlast line");
        assert_eq!(selection, 21..21);
    }

    #[test]
    fn inserting_a_payload_replaces_only_the_slash_query() {
        let source = "before /snip after";
        let caret = source.find("/snip").unwrap_or(0).saturating_add(5);
        let triggered = trigger("before /snip", 12).expect("triggers");
        let applied = super::insert(source, caret, &triggered, "- [ ] ");
        let mut buffer = TextBuffer::new();
        buffer.load(source);
        buffer.edit_many(
            applied.edits,
            applied.selection.end,
            Some(applied.selection.start),
        );
        assert_eq!(buffer.text(), "before - [ ]  after");
        assert_eq!(buffer.selection(), 13..13);
    }

    #[test]
    fn accept_edits_apply_in_one_undo_step() {
        let mut buffer = TextBuffer::new();
        buffer.load("/date");
        let triggered = trigger("/date", 5).expect("triggers");
        assert!(super::apply_to_buffer(
            &mut buffer,
            5,
            &triggered,
            Command::CurrentDate,
            "2026-12-17"
        ));
        assert_eq!(buffer.text(), "2026-12-17");
        assert!(buffer.undo());
        assert_eq!(buffer.text(), "/date");
    }

    #[test]
    fn block_commands_after_text_keep_the_line_and_the_next_one() {
        for command in Command::ALL {
            let source = "say /x\nnext line\n";
            let (text, _) = run(source, 6, command, "payload");
            assert!(text.contains("say"), "{command:?}: {text:?}");
            assert!(text.contains("next line"), "{command:?}: {text:?}");
            assert!(!text.contains("/x"), "{command:?}: {text:?}");

            let (text, _) = run("- /x\nnext line\n", 4, command, "payload");
            assert!(text.contains("next line"), "{command:?}: {text:?}");
        }
        // The last line of a note, where there is no text to run into.
        let (text, _) = run("héllo /code", 12, Command::CodeBlock, "");
        assert!(text.contains("héllo"), "{text:?}");
        assert!(text.contains("```"), "{text:?}");
    }
}
