use super::{
    Cursors, EditKind, FileText, MAX_UNDO_STEPS, Pairing, Sel, TextBuffer, TypedOutcome, char_class,
};
use crate::text::lists::{IndentStyle, SmartLists};

#[test]
fn an_outside_write_absorbed_is_one_undo_step_and_leaves_the_buffer_clean() {
    let before = "---\nstatus: todo\nprice: 1.5\n---\nAlpha body.\n";
    let after = "---\nstatus: S\nprice: 1.5\n---\nAlpha body.\n";
    let mut buffer = TextBuffer::from_file(before);
    buffer.set_cursor(before.len() - 2, None);
    assert!(buffer.absorb_file(after));
    assert_eq!(buffer.text(), after);
    assert!(!buffer.is_dirty());
    assert!(buffer.disk_unchanged(after));
    // The cursor after the span keeps its place in the text.
    assert_eq!(buffer.head, after.len() - 2);
    assert_eq!(buffer.undo_depth(), 1);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), before);
    assert!(buffer.is_dirty(), "the undo is an edit the autosave writes");
    assert!(buffer.redo());
    assert_eq!(buffer.text(), after);
    // The same bytes again change nothing and add no step.
    assert!(buffer.absorb_file(after));
    assert_eq!(buffer.undo_depth(), 1);
}

#[test]
fn an_absorbed_write_keeps_the_typing_before_it_as_its_own_step() {
    let mut buffer = TextBuffer::from_file("---\na: 1\n---\nbody\n");
    let end = buffer.len();
    buffer.set_cursor(end, None);
    buffer.insert_all("x", EditKind::Typing);
    let typed = buffer.file_contents();
    buffer.mark_saved();
    buffer.mark_on_disk(&typed);
    assert!(buffer.absorb_file("---\na: 2\n---\nbody\nx"));
    assert_eq!(buffer.undo_depth(), 2);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "---\na: 1\n---\nbody\nx");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "---\na: 1\n---\nbody\n");
}

#[test]
fn a_write_that_changes_the_line_endings_is_loaded_not_absorbed() {
    let mut buffer = TextBuffer::from_file("---\na: 1\n---\nbody\n");
    assert!(!buffer.absorb_file("---\r\na: 2\r\n---\r\nbody\r\n"));
    assert_eq!(buffer.file_contents(), "---\r\na: 2\r\n---\r\nbody\r\n");
    assert!(!buffer.can_undo());
    assert!(!buffer.is_dirty());
    // Multi-byte text on both sides of the span stays whole.
    let mut buffer = TextBuffer::from_file("é: ü\n");
    assert!(buffer.absorb_file("é: ö\n"));
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "é: ü\n");
}

#[test]
fn word_classes_split_identifiers_from_punctuation() {
    assert_eq!(char_class(' '), 0);
    assert_eq!(char_class('a'), 1);
    assert_eq!(char_class('_'), 1);
    assert_eq!(char_class('['), 2);
}

#[test]
fn file_text_round_trips_bom_and_line_endings() {
    for raw in [
        "plain\nlf\n",
        "\u{feff}bom\nlf",
        "crlf\r\nlines\r\n",
        "\u{feff}# both\r\n\r\ntext\r\n",
        "",
        "no trailing newline",
    ] {
        let file = FileText::parse(raw);
        assert!(!file.text().contains('\r'), "{raw:?}");
        assert_eq!(file.to_bytes(), raw, "{raw:?}");
    }
}

#[test]
fn the_dominant_line_ending_wins_and_mixed_files_are_flagged() {
    // Two CRLF breaks against one bare LF: a Windows file.
    let file = FileText::parse("a\r\nb\r\nc\nd");
    assert_eq!(file.text(), "a\nb\nc\nd");
    assert!(file.crlf() && file.mixed());
    assert_eq!(file.to_bytes(), "a\r\nb\r\nc\r\nd");
    // One stray CRLF in a Unix file does not make it a Windows one.
    let file = FileText::parse("a\r\nb\nc\nd");
    assert!(!file.crlf() && file.mixed());
    assert_eq!(file.to_bytes(), "a\nb\nc\nd");
    // Uniform files are not mixed either way.
    assert!(!FileText::parse("a\nb\n").mixed());
    assert!(!FileText::parse("a\r\nb\r\n").mixed());
}

#[test]
fn a_mixed_file_saves_as_itself_until_it_is_edited() {
    let raw = "# Changelog\r\nfirst\nsecond\nthird\n";
    let mut buffer = TextBuffer::from_file(raw);
    assert_eq!(buffer.file_contents(), raw);

    buffer.set_cursor(buffer.len(), None);
    buffer.insert_all("fourth", EditKind::Typing);
    // Edited: the dominant ending, on every line.
    assert_eq!(
        buffer.file_contents(),
        "# Changelog\nfirst\nsecond\nthird\nfourth"
    );
    buffer.undo();
    assert_eq!(
        buffer.file_contents(),
        raw,
        "undo did not restore the bytes"
    );
}

#[test]
fn a_loaded_file_comes_back_as_its_own_bytes() {
    for raw in ["# A\n\ntext\n", "\u{feff}bom\r\nlines\r\n", "no newline"] {
        let buffer = TextBuffer::from_file(raw);
        assert_eq!(buffer.file_contents(), raw, "{raw:?}");
        assert!(!buffer.is_dirty());
        assert_eq!(buffer.head, 0);
    }
}

#[test]
fn undo_winds_an_edited_buffer_back_to_its_bytes() {
    let raw = "- one\n- two\n";
    let mut buffer = TextBuffer::from_file(raw);
    buffer.set_cursor(5, None);
    buffer.newline(4, SmartLists::Enabled);
    buffer.insert_all("three", EditKind::Typing);
    assert_eq!(buffer.text(), "- one\n- three\n- two\n");
    while buffer.can_undo() {
        buffer.undo();
    }
    assert_eq!(buffer.file_contents(), raw);
}

#[test]
fn tab_and_shift_tab_round_trip_at_the_configured_width() {
    // Tabs, width 2: a tab in, a tab out.
    let mut buffer = TextBuffer::from_file("- a\n- b\n");
    buffer.set_cursor(7, None);
    buffer.indent(IndentStyle::Tabs, 2, SmartLists::Enabled);
    buffer.indent(IndentStyle::Tabs, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "\t\t- b");
    buffer.outdent(IndentStyle::Tabs, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "\t- b");
    buffer.outdent(IndentStyle::Tabs, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "- b");
    // Spaces: four spaces whatever the width says, both ways.
    let mut buffer = TextBuffer::from_file("- a\n- b\n");
    buffer.set_cursor(7, None);
    buffer.indent(IndentStyle::Spaces, 2, SmartLists::Enabled);
    buffer.indent(IndentStyle::Spaces, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "        - b");
    buffer.outdent(IndentStyle::Spaces, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "    - b");
    buffer.outdent(IndentStyle::Spaces, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "- b");
    // Ragged spaces with tabs come back as tabs then spaces.
    let mut buffer = TextBuffer::from_file("     - b\n");
    buffer.set_cursor(7, None);
    buffer.outdent(IndentStyle::Tabs, 2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(0), "\t - b");
}

#[test]
fn an_empty_nested_item_outdents_one_level() {
    let mut buffer = TextBuffer::from_file("- a\n    - \n");
    buffer.set_cursor(10, None);
    buffer.newline(2, SmartLists::Enabled);
    assert_eq!(buffer.line_text(1), "  - ");
}

#[test]
fn the_line_index_follows_every_edit() {
    let mut buffer = TextBuffer::from_file("a\nb\nc\n");
    assert_eq!(buffer.line_count(), 4);
    buffer.set_cursor(2, None);
    buffer.insert_all("x\ny", EditKind::Typing);
    assert_eq!(buffer.text(), "a\nx\nyb\nc\n");
    assert_eq!(buffer.line_starts(), [0, 2, 4, 7, 9]);
    assert_eq!(buffer.line_text(2), "yb");
    buffer.undo();
    assert_eq!(buffer.line_starts(), [0, 2, 4, 6]);
}

#[test]
fn two_selections_take_one_replace_each_in_one_undo_step() {
    let mut buffer = TextBuffer::from_file("alpha beta\n");
    buffer.set_cursor(0, None);
    buffer.extra = vec![Sel::at(6)];
    assert!(buffer.insert_all("-", EditKind::Typing));
    assert_eq!(buffer.text(), "-alpha -beta\n");
    assert_eq!(buffer.head, 1);
    assert_eq!(buffer.cursor_count(), 2);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "alpha beta\n");
    assert_eq!(buffer.head, 0);
    assert_eq!(buffer.extra, vec![Sel::at(6)]);
}

#[test]
fn overlapping_selections_are_merged() {
    let mut buffer = TextBuffer::from_file("abcdef\n");
    buffer.set_cursors(&Cursors {
        sels: vec![
            Sel::at(1),
            Sel {
                anchor: 3,
                head: 5,
                goal: None,
            },
            Sel::at(4),
        ],
        primary: 0,
    });
    assert_eq!(buffer.cursor_count(), 2);
    assert_eq!(buffer.head, 1);
    assert_eq!(buffer.extra.len(), 1);
    assert_eq!(buffer.extra.first().map(Sel::range), Some(3..5));
}

#[test]
fn typing_at_one_caret_groups_and_a_command_does_not() {
    let mut buffer = TextBuffer::from_file("\n");
    buffer.set_cursor(0, None);
    buffer.insert_all("a", EditKind::Typing);
    buffer.insert_all("b", EditKind::Typing);
    assert_eq!(buffer.undo_depth(), 1);
    assert_eq!(buffer.text(), "ab\n");
    buffer.insert_all("c", EditKind::Other);
    assert_eq!(buffer.undo_depth(), 2);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "ab\n");
}

#[test]
fn backspace_and_delete_take_a_selection_or_one_step() {
    let mut buffer = TextBuffer::from_file("ab\n");
    buffer.set_cursor(2, Some(0));
    assert!(buffer.backspace());
    assert_eq!(buffer.text(), "\n");
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "ab\n");
    buffer.set_cursor(0, None);
    assert!(buffer.delete_forward());
    assert_eq!(buffer.text(), "b\n");
    assert!(buffer.undo());
    buffer.set_cursor(1, None);
    assert!(buffer.backspace());
    assert_eq!(buffer.text(), "b\n");
}

#[test]
fn copy_takes_whole_lines_for_carets_and_paste_splits_per_cursor() {
    let mut buffer = TextBuffer::from_file("one\ntwo\n");
    buffer.set_cursor(1, None);
    buffer.extra = vec![Sel::at(5)];
    let ranges = buffer.copy_ranges();
    assert_eq!(buffer.clipboard_text(&ranges), "one\n\ntwo\n");
    buffer.extra = vec![Sel {
        anchor: 4,
        head: 7,
        goal: None,
    }];
    assert!(buffer.paste("a\nb"));
    assert_eq!(buffer.text(), "oane\nb\n");
}

#[test]
fn deletion_and_caret_motion_take_a_grapheme_cluster_whole() {
    for cluster in [
        "e\u{301}",
        "\u{1f1eb}\u{1f1f7}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}",
        "x",
    ] {
        let text = format!("a{cluster}b\n");
        let after = 1 + cluster.len();

        let mut buffer = TextBuffer::from_file(&text);
        buffer.set_cursor(after, None);
        assert!(buffer.backspace());
        assert_eq!(buffer.text(), "ab\n", "backspace over {cluster:?}");

        let mut buffer = TextBuffer::from_file(&text);
        buffer.set_cursor(1, None);
        assert!(buffer.delete_forward());
        assert_eq!(buffer.text(), "ab\n", "delete over {cluster:?}");

        // The caret stops either side of the cluster, never inside it.
        let buffer = TextBuffer::from_file(&text);
        assert_eq!(
            buffer.next_grapheme_boundary(1),
            after,
            "right over {cluster:?}"
        );
        assert_eq!(
            buffer.prev_grapheme_boundary(after),
            1,
            "left over {cluster:?}"
        );
        assert_eq!(buffer.prev_grapheme_boundary(0), 0);
        assert_eq!(buffer.next_grapheme_boundary(buffer.len()), buffer.len());
    }
}

#[test]
fn word_motion_keeps_an_accented_letter_in_its_word() {
    let buffer = TextBuffer::from_file("one cafe\u{301} two\n");
    let end = "one cafe\u{301}".len();
    assert_eq!(buffer.word_left(end), 4);
    assert_eq!(buffer.word_right(4), end);
    assert_eq!(buffer.word_at(5), 4..end);
}

#[test]
fn paragraph_motion_moves_to_block_edges_and_skips_blank_lines() {
    let text = "first para\nsecond line\n\nthird para\nmore\n\nlast";
    let buffer = TextBuffer::from_file(text);
    let line_start = |line: usize| buffer.line_range(line).start;
    let line_end = |line: usize| buffer.line_range(line).end;

    // Inside a paragraph the first jump reaches its start; the next
    // reaches the start of the paragraph above, skipping blank lines.
    assert_eq!(buffer.paragraph_up(3), line_start(0));
    assert_eq!(buffer.paragraph_up(line_start(0)), line_start(0));
    assert_eq!(buffer.paragraph_up(line_start(2) + 1), line_start(0));
    assert_eq!(buffer.paragraph_up(line_end(4)), line_start(3));
    assert_eq!(buffer.paragraph_up(line_start(3)), line_start(0));

    // Downwards reaches the last byte before the line break, then the
    // start of the next paragraph.
    assert_eq!(buffer.paragraph_down(2), line_end(1));
    assert_eq!(buffer.paragraph_down(line_end(1)), line_start(3));
    assert_eq!(buffer.paragraph_down(line_start(2)), line_start(3));
    assert_eq!(buffer.paragraph_down(line_start(6)), text.len());

    // The empty line after a trailing newline belongs to the end of the
    // text, and jumping up from it lands on the last paragraph.
    let trailing = TextBuffer::from_file("last\n");
    assert_eq!(trailing.paragraph_down(trailing.len()), trailing.len());
    assert_eq!(trailing.paragraph_up(trailing.len()), 0);
    let empty = TextBuffer::from_file("");
    assert_eq!(empty.paragraph_up(0), 0);
    assert_eq!(empty.paragraph_down(0), 0);
}

#[test]
fn word_deletions_remove_whole_words_and_selections() {
    let mut buffer = TextBuffer::from_file("alpha beta gamma");
    buffer.set_cursor(11, None);
    assert!(buffer.delete_word_left());
    assert_eq!(buffer.text(), "alpha gamma");
    assert_eq!(buffer.head, 6);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "alpha beta gamma");

    let mut buffer = TextBuffer::from_file("alpha beta gamma");
    buffer.set_cursor(6, None);
    assert!(buffer.delete_word_right());
    assert_eq!(buffer.text(), "alpha  gamma");
    assert_eq!(buffer.head, 6);

    let mut buffer = TextBuffer::from_file("one two");
    buffer.set_cursor(3, Some(0));
    assert!(buffer.delete_word_left());
    assert_eq!(buffer.text(), " two");
    assert_eq!((buffer.anchor, buffer.head), (0, 0));
}

#[test]
fn word_deletion_stops_at_line_breaks() {
    // Ctrl+Backspace at a line start removes the line break alone, not
    // the previous line's word with it.
    let mut buffer = TextBuffer::from_file("alpha beta\ngamma\n");
    let line_start = buffer.line_range(1).start;
    buffer.set_cursor(line_start, None);
    assert!(buffer.delete_word_left());
    assert_eq!(buffer.text(), "alpha betagamma\n");
    assert_eq!(buffer.head, line_start - 1);

    // Ctrl+Delete at a line end removes the line break alone too.
    let mut buffer = TextBuffer::from_file("alpha beta\ngamma\n");
    let line_end = buffer.line_range(0).end;
    buffer.set_cursor(line_end, None);
    assert!(buffer.delete_word_right());
    assert_eq!(buffer.text(), "alpha betagamma\n");
    assert_eq!(buffer.head, line_end);

    // Indentation before a word is deleted within the line; the line
    // break stays.
    let mut buffer = TextBuffer::from_file("one\n    two\n");
    let line_start = buffer.line_range(1).start;
    buffer.set_cursor(line_start + 4, None);
    assert!(buffer.delete_word_left());
    assert_eq!(buffer.text(), "one\ntwo\n");
    assert_eq!(buffer.head, line_start);
}

#[test]
fn formatting_toggles_wrap_and_unwrap_a_selection() {
    let mut buffer = TextBuffer::from_file("alpha beta\n");
    buffer.set_cursor(5, Some(0));
    assert!(buffer.toggle_wrap("**"));
    assert_eq!(buffer.text(), "**alpha** beta\n");
    assert_eq!((buffer.anchor, buffer.head), (2, 7));
    assert!(buffer.toggle_wrap("**"));
    assert_eq!(buffer.text(), "alpha beta\n");
    // An unwrap and a wrap are each one undo step.
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "**alpha** beta\n");
}

#[test]
fn a_coloured_highlight_wraps_with_its_emoji() {
    use crate::markdown::HighlightColor;
    let mut buffer = TextBuffer::from_file("word\n");
    buffer.set_cursor(4, Some(0));
    assert!(buffer.toggle_wrap_colored("==", Some(HighlightColor::Red)));
    assert_eq!(buffer.text(), "==\u{1f534}word==\n");
    assert!(buffer.toggle_wrap_colored("==", Some(HighlightColor::Red)));
    assert_eq!(buffer.text(), "word\n");
}

#[test]
fn checklist_heading_and_line_prefixes_go_through_the_buffer() {
    let mut buffer = TextBuffer::from_file("plain text\n");
    assert!(buffer.toggle_checklist());
    assert_eq!(buffer.text(), "- [ ] plain text\n");
    assert!(buffer.toggle_checklist());
    assert_eq!(buffer.text(), "- [x] plain text\n");

    let mut buffer = TextBuffer::from_file("alpha\n");
    assert!(buffer.set_heading(2));
    assert_eq!(buffer.text(), "## alpha\n");
    assert!(buffer.set_heading(0));
    assert_eq!(buffer.text(), "alpha\n");

    let mut buffer = TextBuffer::from_file("alpha\n");
    assert!(buffer.toggle_heading());
    assert_eq!(buffer.text(), "# alpha\n");
    assert!(buffer.toggle_heading());
    assert_eq!(buffer.text(), "## alpha\n");
    assert!(buffer.set_heading(6));
    assert!(buffer.toggle_heading());
    assert_eq!(buffer.text(), "alpha\n");

    let mut buffer = TextBuffer::from_file("one\ntwo\n");
    buffer.select_all();
    assert!(buffer.toggle_line_prefix(crate::text::format::LinePrefix::Bullet));
    assert_eq!(buffer.text(), "- one\n- two\n");
}

#[test]
fn insert_link_puts_the_caret_where_the_target_goes() {
    use crate::text::format::LinkSyntax;
    let mut buffer = TextBuffer::from_file("see x\n");
    buffer.set_cursor(4, None);
    assert!(buffer.insert_link(LinkSyntax::Markdown));
    assert_eq!(buffer.text(), "see []()x\n");
    assert_eq!(buffer.head, 5);
    assert!(buffer.undo());
    buffer.set_cursor(4, Some(3));
    assert!(buffer.insert_link(LinkSyntax::Wikilink));
    assert_eq!(buffer.text(), "see[[ ]]x\n");
    assert_eq!(buffer.head, 6);
}

#[test]
fn an_inserted_table_is_a_block_of_its_own() {
    use crate::text::table::TableCommand;
    const TABLE: &str = "|     |     |\n| --- | --- |\n|     |     |";

    let mut buffer = TextBuffer::from_file("# H\n\nalpha\n");
    buffer.set_cursor(4, None);
    assert!(buffer.insert_table());
    assert_eq!(buffer.text(), format!("# H\n\n{TABLE}\n\nalpha\n"));
    assert!(buffer.in_table());
    assert!(buffer.table_command(TableCommand::RowAfter));
    assert!(buffer.text().contains("|     |     |\n|     |     |"));
}

#[test]
fn swap_and_delete_paragraph_carry_the_selection() {
    use crate::text::format::LineDirection;
    let mut buffer = TextBuffer::from_file("a\nbb\nc\n");
    buffer.set_cursor(3, None);
    assert!(buffer.swap_lines(LineDirection::Up));
    assert_eq!(buffer.text(), "bb\na\nc\n");
    assert_eq!(buffer.head, 1);
    assert!(buffer.swap_lines(LineDirection::Down));
    assert_eq!(buffer.text(), "a\nbb\nc\n");

    let mut buffer = TextBuffer::from_file("one\n\ntwo\nthree\n\nfour\n");
    buffer.set_cursor(7, None);
    assert!(buffer.delete_paragraph());
    assert_eq!(buffer.text(), "one\n\n\nfour\n");
}

#[test]
fn a_recorded_diff_is_one_undo_step() {
    let mut buffer = TextBuffer::from_file("hello");
    let before = buffer.cursors();
    buffer.set_cursor(5, None);
    buffer.edit_unrecorded(5..5, "に");
    assert!(buffer.record_diff("hello", before, EditKind::Other));
    assert_eq!(buffer.text(), "helloに");
    assert_eq!(buffer.undo_depth(), 1);
    assert!(buffer.undo());
    assert_eq!(buffer.text(), "hello");
    assert!(buffer.redo());
    assert_eq!(buffer.text(), "helloに");
}

#[test]
fn history_keeps_only_the_newest_steps() {
    let mut buffer = TextBuffer::from_file("");
    for _ in 0..(MAX_UNDO_STEPS + 5) {
        let end = buffer.len();
        buffer.set_cursor(end, None);
        buffer.insert_all("x", EditKind::Other);
    }
    assert_eq!(buffer.undo_depth(), MAX_UNDO_STEPS);
    assert_eq!(buffer.history().undo_len(), MAX_UNDO_STEPS);
    let exported = buffer.take_history();
    assert_eq!(exported.undo_len(), MAX_UNDO_STEPS);
    assert!(!exported.is_empty());
    buffer.restore_history(exported);
    assert_eq!(buffer.undo_depth(), MAX_UNDO_STEPS);
}

#[test]
fn invalid_offsets_and_ranges_are_clamped_not_panicking() {
    let mut buffer = TextBuffer::from_file("éa\n");
    assert_eq!(buffer.clamp_offset(99), 4);
    assert_eq!(buffer.clamp_offset(1), 0);
    assert_eq!(buffer.line_text(99), "");
    assert_eq!(buffer.cursor_at(99).col, 0);
    buffer.set_cursor(99, Some(99));
    assert_eq!(buffer.head, 4);
    buffer.edit(3..99, "x", EditKind::Other);
    assert_eq!(buffer.text(), "éax");
}

#[test]
fn a_typed_bracket_brings_its_closer_and_undoes_with_it() {
    let mut buffer = TextBuffer::from_file("seed\n");
    buffer.set_cursor(4, None);
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "seed()\n");
    assert_eq!(buffer.head, 5);

    assert_eq!(
        buffer.type_pair(')', Pairing::default()),
        TypedOutcome::Moved
    );
    assert_eq!(buffer.text(), "seed()\n");
    assert_eq!(buffer.head, 6);

    assert!(buffer.undo());
    assert_eq!(buffer.text(), "seed\n");
    assert_eq!(buffer.head, 4);
}

#[test]
fn a_pair_character_wraps_a_selection_and_keeps_it() {
    let mut buffer = TextBuffer::from_file("alpha beta\n");
    buffer.set_cursor(5, Some(0));
    assert_eq!(
        buffer.type_pair('*', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "*alpha* beta\n");
    assert_eq!((buffer.anchor, buffer.head), (1, 6));

    assert!(buffer.undo());
    assert_eq!(buffer.text(), "alpha beta\n");
    assert_eq!(buffer.selection(), 0..5);
}

#[test]
fn a_backwards_selection_keeps_its_direction_through_the_wrap() {
    let mut buffer = TextBuffer::from_file("alpha beta\n");
    buffer.set_cursor(0, Some(5));
    assert_eq!(
        buffer.type_pair('_', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "_alpha_ beta\n");
    assert_eq!((buffer.anchor, buffer.head), (6, 1));
}

#[test]
fn each_selection_is_wrapped_without_crossing() {
    let mut buffer = TextBuffer::from_file("alpha beta\n");
    buffer.set_cursor(5, Some(0));
    buffer.extra = vec![Sel {
        anchor: 6,
        head: 10,
        goal: None,
    }];
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "(alpha) (beta)\n");
    let ranges: Vec<_> = buffer.cursors().sels.iter().map(Sel::range).collect();
    assert_eq!(ranges, vec![1..6, 9..13]);

    let mut touching = TextBuffer::from_file("alphabeta\n");
    touching.set_cursor(5, Some(0));
    touching.extra = vec![Sel {
        anchor: 5,
        head: 9,
        goal: None,
    }];
    assert_eq!(
        touching.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(touching.text(), "(alpha)(beta)\n");
    let ranges: Vec<_> = touching.cursors().sels.iter().map(Sel::range).collect();
    assert_eq!(ranges, vec![1..6, 8..12]);
}

#[test]
fn each_cursor_decides_for_itself_whether_to_close() {
    let mut buffer = TextBuffer::from_file("ab\ncd\n");
    buffer.set_cursor(0, None);
    buffer.extra = vec![Sel::at(5)];
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "(ab\ncd()\n");
}

#[test]
fn a_closer_skips_only_when_it_was_planted() {
    let mut buffer = TextBuffer::from_file("x)\n");
    buffer.set_cursor(1, None);
    assert_eq!(
        buffer.type_pair(')', Pairing::default()),
        TypedOutcome::Unhandled
    );
    assert_eq!(buffer.text(), "x)\n");

    let mut buffer = TextBuffer::from_file("");
    buffer.set_cursor(0, None);
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    buffer.edit(1..1, "a", EditKind::Typing);
    assert_eq!(buffer.text(), "(a)");
    assert_eq!(buffer.head, 2);
    assert_eq!(
        buffer.type_pair(')', Pairing::default()),
        TypedOutcome::Moved
    );
    assert_eq!(buffer.text(), "(a)");
    assert_eq!(buffer.head, 3);
}

#[test]
fn planted_closers_are_forgotten_on_leave_line_and_edits_on_them() {
    let mut buffer = TextBuffer::from_file("first()\nsecond");
    buffer.set_cursor(6, None);
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "first(())\nsecond");
    buffer.set_cursor(buffer.text().find("second").unwrap_or_default(), None);
    assert_eq!(
        buffer.type_pair('x', Pairing::default()),
        TypedOutcome::Unhandled
    );
    buffer.set_cursor(7, None);
    assert_eq!(
        buffer.type_pair(')', Pairing::default()),
        TypedOutcome::Unhandled
    );

    let mut buffer = TextBuffer::from_file("()");
    buffer.set_cursor(1, None);
    assert_eq!(
        buffer.type_pair('(', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "(())");
    buffer.edit(2..3, ")", EditKind::Other);
    buffer.set_cursor(2, None);
    assert_eq!(
        buffer.type_pair(')', Pairing::default()),
        TypedOutcome::Unhandled
    );
}

#[test]
fn wikilink_brackets_nest_and_skip_out() {
    let mut buffer = TextBuffer::from_file("");
    buffer.set_cursor(0, None);
    assert_eq!(
        buffer.type_pair('[', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(
        buffer.type_pair('[', Pairing::default()),
        TypedOutcome::Changed
    );
    assert_eq!(buffer.text(), "[[]]");
    assert_eq!(buffer.head, 2);
    assert_eq!(
        buffer.type_pair(']', Pairing::default()),
        TypedOutcome::Moved
    );
    assert_eq!(
        buffer.type_pair(']', Pairing::default()),
        TypedOutcome::Moved
    );
    assert_eq!(buffer.text(), "[[]]");
    assert_eq!(buffer.head, 4);
}

#[test]
fn toggles_are_independent_and_off_by_default_for_fields() {
    let brackets = Pairing {
        brackets: true,
        markdown: false,
    };
    let markdown = Pairing {
        brackets: false,
        markdown: true,
    };
    let mut buffer = TextBuffer::from_file("say ");
    buffer.set_cursor(4, None);
    assert_eq!(buffer.type_pair('(', brackets), TypedOutcome::Changed);
    assert_eq!(buffer.text(), "say ()");

    let mut buffer = TextBuffer::from_file("say ");
    buffer.set_cursor(4, None);
    assert_eq!(buffer.type_pair('*', brackets), TypedOutcome::Unhandled);
    assert_eq!(buffer.type_pair('*', markdown), TypedOutcome::Changed);
    assert_eq!(buffer.text(), "say **");

    let mut buffer = TextBuffer::from_file("say ");
    buffer.set_cursor(4, None);
    assert_eq!(
        buffer.type_pair('(', Pairing::disabled()),
        TypedOutcome::Unhandled
    );
    assert_eq!(buffer.text(), "say ");
}

#[test]
fn backspace_takes_an_empty_pair_whole_and_respects_toggles() {
    let mut buffer = TextBuffer::from_file("()\n");
    buffer.set_cursor(1, None);
    assert!(buffer.backspace_with_pairing(Pairing::default()));
    assert_eq!(buffer.text(), "\n");
    assert_eq!(buffer.head, 0);

    let mut buffer = TextBuffer::from_file("**\n");
    buffer.set_cursor(1, None);
    assert!(buffer.backspace_with_pairing(Pairing::default()));
    assert_eq!(buffer.text(), "\n");

    let mut buffer = TextBuffer::from_file("~~\n");
    buffer.set_cursor(1, None);
    assert!(buffer.backspace_with_pairing(Pairing::default()));
    assert_eq!(buffer.text(), "~\n");

    let mut buffer = TextBuffer::from_file("(x)\n");
    buffer.set_cursor(1, None);
    assert!(buffer.backspace_with_pairing(Pairing::default()));
    assert_eq!(buffer.text(), "x)\n");

    let mut buffer = TextBuffer::from_file("()\n");
    buffer.set_cursor(1, None);
    assert!(buffer.backspace_with_pairing(Pairing::disabled()));
    assert_eq!(buffer.text(), ")\n");
}

fn loaded(text: &str) -> TextBuffer {
    let mut buffer = TextBuffer::new();
    buffer.load(text);
    buffer
}

#[test]
fn updating_lines_keeps_the_caret_in_place() {
    let caret = |old: &str, new: &str, at: usize| {
        let mut buffer = loaded(old);
        buffer.set_cursor(at, None);
        assert!(buffer.update_lines(new, None));
        assert_eq!(buffer.text(), new);
        let head = buffer.head;
        assert!(buffer.undo());
        assert_eq!(buffer.text(), old);
        head
    };
    // A line added above, and a marker changed on the caret's own line.
    assert_eq!(caret("# A\ntext\n", "# A\n\ntext\n", 6), 7);
    assert_eq!(caret("#  Ab\n", "# Ab\n", 4), 3);
    assert_eq!(caret("* one\n* two\n", "- one\n- two\n", 9), 9);
    // At the end of a file that gains its last newline.
    assert_eq!(caret("one\ntwo", "one\ntwo\n", 7), 7);
    // The caret's line is gone.
    assert_eq!(caret("a\n\n\nb\n", "a\n\nb\n", 3), 3);
    assert_eq!(caret("ä  \n", "ä\n", 4), 2);
}

#[test]
fn updating_lines_can_leave_the_carets_line_alone() {
    let mut buffer = loaded("* a\ntext\n* b \n");
    buffer.set_cursor(14, None);
    assert!(buffer.update_lines("- a\ntext\n- b\n", Some(2)));
    assert_eq!(buffer.text(), "- a\ntext\n* b \n");
    assert_eq!(buffer.head, 14);
    let mut buffer = loaded("foo\n\n");
    assert!(!buffer.update_lines("foo\n", Some(2)));
}

#[test]
fn two_carets_in_one_word_toggle_it_once() {
    for (text, marker, expected, carets) in [
        ("word", "**", "**word**", [3, 5]),
        ("**word**", "**", "word", [1, 3]),
    ] {
        let mut buf = TextBuffer::from_file(text);
        let at = if text == "word" { [1, 3] } else { [3, 5] };
        buf.set_cursors(&Cursors {
            sels: at.into_iter().map(Sel::at).collect(),
            primary: 0,
        });
        assert!(buf.toggle_wrap(marker));
        assert_eq!(buf.text(), expected);
        let heads: Vec<usize> = buf.cursors().sels.iter().map(|sel| sel.head).collect();
        assert_eq!(heads, carets);
    }
}

#[test]
fn a_caret_overlapping_a_wrapped_selection_adds_no_second_edit() {
    let mut buf = TextBuffer::from_file("word next");
    buf.set_cursors(&Cursors {
        sels: vec![
            Sel {
                anchor: 0,
                head: 3,
                goal: None,
            },
            Sel::at(4),
            Sel::at(7),
        ],
        primary: 0,
    });
    assert!(buf.toggle_wrap("**"));
    assert_eq!(buf.text(), "**wor**d **next**");
}

#[test]
fn probe_format_keeps_title_for_every_caret_line() {
    let src = "---\ntitle: N\nauthor: me\ndate: d\n---\nbody\n";
    let formatted = crate::lint::format_markdown(src, &crate::lint::FormatOptions::default()).text;
    let mut bad = Vec::new();
    for line in 0..6 {
        let mut b = TextBuffer::from_file(src);
        b.update_lines(&formatted, Some(line));
        if b.text().matches("title: N").count() != 1 {
            bad.push((line, b.text().to_owned()));
        }
    }
    assert!(bad.is_empty(), "formatted={formatted:?} bad={bad:?}");
}

#[test]
fn multi_cursor_word_delete_does_not_overlap_or_panic() {
    let mut buffer = TextBuffer::from_file("hello world");
    buffer.set_cursors(&Cursors {
        sels: vec![
            Sel::at(0),
            Sel {
                anchor: 1,
                head: 2,
                goal: None,
            },
            Sel::at(3),
        ],
        primary: 0,
    });
    buffer.delete_word_right();
    assert_eq!(buffer.text(), " world");

    let mut short = TextBuffer::from_file("hello");
    short.set_cursors(&Cursors {
        sels: vec![
            Sel::at(0),
            Sel {
                anchor: 1,
                head: 2,
                goal: None,
            },
            Sel::at(3),
        ],
        primary: 0,
    });
    short.delete_word_right();
    assert_eq!(short.text(), "");
}

#[test]
fn enter_before_indentation_keeps_it_once() {
    let mut buffer = TextBuffer::from_file("    x\n");
    buffer.set_cursor(0, None);
    buffer.newline(4, SmartLists::Enabled);
    assert_eq!(buffer.text(), "\n    x\n");
}
