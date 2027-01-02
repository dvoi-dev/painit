use super::buffer::{LineSlotCache, TextBuffer};
use super::{
    EditKind, EditOutcome, HorizontalDirection, InputMode, PasteMode, PasteSource, SelectionMode,
    TextArea, TextAreaColors, TextAreaHistory, VerticalDirection, compute_typewriter_offset,
    compute_vertical_reveal_offset, normalize_for_mode, page_row_index, page_step, page_target_y,
    paste_replacement, should_move_caret_on_context_click, utf8_to_utf16_offset,
    utf16_to_utf8_offset,
};
use crate::editor_lines::{Lines, Splice};
use crate::editor_preview::Contexts;
use crate::editor_widgets::{Row, Rows};
use gpui::px;
use painit_core::text::{MAX_UNDO_BYTES, MAX_UNDO_STEPS, Pairing};

fn line_starts(content: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(content.match_indices('\n').map(|(index, _)| index + 1))
        .collect()
}

#[test]
fn single_line_normalizes_line_breaks_and_tabs() {
    assert_eq!(
        normalize_for_mode(InputMode::SingleLine, "a\r\nb\tc\n").as_ref(),
        "a b c "
    );
    assert_eq!(
        normalize_for_mode(InputMode::MultiLine, "a\r\nb\rc").as_ref(),
        "a\nb\nc"
    );
}

#[test]
fn context_click_keeps_selection_only_when_inside_it() {
    assert!(should_move_caret_on_context_click(0..0, 3));
    assert!(!should_move_caret_on_context_click(2..7, 3));
    assert!(!should_move_caret_on_context_click(2..7, 7));
    assert!(should_move_caret_on_context_click(2..7, 1));
    assert!(should_move_caret_on_context_click(2..7, 8));
}

#[test]
fn smart_paste_wraps_urls_over_single_line_selections() {
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "example",
            "http://example.com"
        ),
        "[example](http://example.com)"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "example",
            "https://example.com"
        ),
        "[example](https://example.com)"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::PlainText,
            "example",
            "https://example.com"
        ),
        "https://example.com"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "example",
            "not a url"
        ),
        "not a url"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "line one\nline two",
            "https://example.com"
        ),
        "https://example.com"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "",
            "https://example.com"
        ),
        "https://example.com"
    );
    assert_eq!(
        paste_replacement(
            InputMode::MultiLine,
            PasteMode::Smart,
            "example",
            "https://example.com more"
        ),
        "https://example.com more"
    );
}

#[test]
fn utf16_conversion_floors_surrogate_boundaries() {
    let text = "a\u{1f600}b";
    assert_eq!(utf16_to_utf8_offset(text, 0), 0);
    assert_eq!(utf16_to_utf8_offset(text, 1), 1);
    // Offset 2 splits the emoji surrogate pair and floors before it.
    assert_eq!(utf16_to_utf8_offset(text, 2), 1);
    assert_eq!(utf16_to_utf8_offset(text, 3), 5);
    assert_eq!(utf8_to_utf16_offset(text, 2), 1);
    assert_eq!(utf8_to_utf16_offset(text, 6), 4);
    assert_eq!(utf16_to_utf8_offset(text, 99), text.len());
}

#[test]
fn utf16_conversion_handles_umlauts() {
    let text = "\u{e4}bc";
    assert_eq!(utf16_to_utf8_offset(text, 1), 2);
    assert_eq!(utf8_to_utf16_offset(text, 2), 1);
}

#[test]
fn reveal_uses_gpui_negative_scroll_offsets() {
    // Caret already inside viewport [0, 100]: no scroll.
    assert_eq!(
        compute_vertical_reveal_offset(px(10.0), px(20.0), px(100.0), px(0.0), px(400.0)),
        None
    );
    // Caret below viewport: scroll down -> negative GPUI offset.
    assert_eq!(
        compute_vertical_reveal_offset(px(300.0), px(20.0), px(100.0), px(0.0), px(400.0)),
        Some(px(-220.0))
    );
    // Caret above scrolled viewport (-100 => visible [100, 200]): scroll up toward 0.
    assert_eq!(
        compute_vertical_reveal_offset(px(40.0), px(20.0), px(100.0), px(-100.0), px(400.0)),
        Some(px(-40.0))
    );
    // Caret inside scrolled viewport (-100 => visible [100, 200]): no scroll.
    assert_eq!(
        compute_vertical_reveal_offset(px(120.0), px(20.0), px(100.0), px(-100.0), px(400.0)),
        None
    );
    // Content shorter than viewport: no scroll.
    assert_eq!(
        compute_vertical_reveal_offset(px(0.0), px(20.0), px(200.0), px(0.0), px(100.0)),
        None
    );
}

#[test]
fn typewriter_mode_centres_the_caret_row_and_clamps() {
    // Centre row: caret at 300, 20 high, viewport 100 -> top = 300 + 10 - 50 = 260.
    assert_eq!(
        compute_typewriter_offset(px(300.0), px(20.0), px(100.0), px(1000.0)),
        Some(px(-260.0))
    );
    // Near the top: never scrolls above the start of the document.
    assert_eq!(
        compute_typewriter_offset(px(10.0), px(20.0), px(100.0), px(1000.0)),
        Some(px(0.0))
    );
    // Near the end: clamps to the last possible scroll position.
    assert_eq!(
        compute_typewriter_offset(px(980.0), px(20.0), px(100.0), px(1000.0)),
        Some(px(-900.0))
    );
    // Nothing to scroll.
    assert_eq!(
        compute_typewriter_offset(px(10.0), px(20.0), px(200.0), px(100.0)),
        None
    );
}

#[gpui::test]
fn spellcheck_marks_prose_and_skips_inline_code(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use painit_core::spellcheck::SpellChecker;

    let aff = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n";
    let dic = "3\nhello\nworld\nand\n";
    let checker = Arc::new(SpellChecker::from_sources(aff, dic, &[]).unwrap());
    let source = "hello wrold `wrold` and world";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor.set_spellcheck(Some(checker.clone()), cx);
        editor
    });
    visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
    visual.run_until_parked();
    editor.read_with(&*visual, |editor, _| {
        let line = editor.buffer.shaped_cache.get(0).expect("line shaped");
        let ranges = line.misspelling_ranges();
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!(
            line.preview.text.get(ranges.first().cloned().unwrap()),
            Some("wrold")
        );
    });

    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_live_preview(super::Toggle::Off, cx);
        });
    });
    visual.run_until_parked();
    editor.read_with(&*visual, |editor, _| {
        let line = editor.buffer.shaped_cache.get(0).expect("line shaped");
        let ranges = line.misspelling_ranges();
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!(
            line.preview.text.get(ranges.first().cloned().unwrap()),
            Some("wrold")
        );
    });

    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_spellcheck(None, cx);
        });
    });
    visual.run_until_parked();
    editor.read_with(&*visual, |editor, _| {
        let line = editor.buffer.shaped_cache.get(0).expect("line shaped");
        assert_eq!(
            line.misspelling_ranges(),
            Vec::<std::ops::Range<usize>>::new()
        );
    });
}

#[gpui::test]
fn a_misspelling_keeps_hidden_markers_out_of_its_range(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use painit_core::spellcheck::SpellChecker;

    let checker = Arc::new(SpellChecker::from_sources("SET UTF-8\n", "1\nhello\n", &[]).unwrap());
    let source = "hello\n\nhello **wrold** hello";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor.set_spellcheck(Some(checker.clone()), cx);
        editor
    });
    visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
    visual.run_until_parked();
    let (position, start) = editor.read_with(&*visual, |editor, _| {
        let line = editor.buffer.shaped_cache.get(2).expect("line shaped");
        let bounds = editor.last_bounds.expect("painted");
        let row = editor.rows.rows.iter().find(|row| row.line == 2).unwrap();
        // Walk the row until the pointer lands on the misspelled word.
        let position = (0..400_u16)
            .map(|x| {
                gpui::point(
                    bounds.left() + gpui::px(f32::from(x)),
                    bounds.top() + row.top + gpui::px(4.0),
                )
            })
            .find(|position| editor.misspelling_at(*position).is_some())
            .expect("a misspelled word on the line");
        assert_eq!(line.misspelling_ranges().len(), 1);
        (position, editor.buffer.line_start_for(2))
    });
    editor.read_with(&*visual, |editor, _| {
        let found = editor.misspelling_at(position).expect("misspelling");
        assert!(found.range.start >= start);
        assert_eq!(&editor.content()[found.range], "wrold");
    });
}

#[test]
fn ime_preedit_selection_uses_inserted_text_offsets_for_cjk_cases() {
    // Case 1 from #64: multibyte prefix "你好", caret at end, IME composes "ni" with 2..2.
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("你好");
    let end = buffer.content().len();
    buffer.set_cursor_offset(end);
    buffer.set_anchor_offset(end);
    buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
    assert_eq!(buffer.content(), "你好ni");
    assert_eq!(buffer.cursor(), 8);
    assert_eq!(buffer.anchor(), 8);
    assert!(buffer.content().is_char_boundary(buffer.cursor()));

    // Case 2 from #64: ASCII prefix "ab", IME composes "にほ" with 2..2.
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("ab");
    buffer.set_cursor_offset(2);
    buffer.set_anchor_offset(2);
    buffer.replace_and_mark_text_in_range(None, "にほ", Some(&(2..2)));
    assert_eq!(buffer.content(), "abにほ");
    assert_eq!(buffer.cursor(), 8);
    assert_eq!(buffer.anchor(), 8);
    assert!(buffer.content().is_char_boundary(buffer.cursor()));

    // Mid-composition selection inside multibyte preedit text.
    buffer.replace_and_mark_text_in_range(None, "にほん", Some(&(1..2)));
    assert_eq!(buffer.content(), "abにほん");
    assert_eq!(buffer.anchor(), 5);
    assert_eq!(buffer.cursor(), 8);
    assert!(buffer.content().is_char_boundary(buffer.anchor()));
    assert!(buffer.content().is_char_boundary(buffer.cursor()));
}

#[test]
fn cancelled_ime_preedit_does_not_push_undo_or_clear_redo() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("hello");
    buffer.set_cursor_offset(5);
    buffer.set_anchor_offset(5);
    assert_eq!(
        buffer.replace_range(5..5, "!", EditKind::Other),
        EditOutcome::Changed
    );
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hello");
    assert_eq!(buffer.core.history().redo_len(), 1);

    // Start composition and cancel back to original text.
    buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
    assert_eq!(buffer.content(), "helloni");
    assert_eq!(
        buffer.replace_text_in_range(None, ""),
        EditOutcome::Unchanged
    );
    assert_eq!(buffer.content(), "hello");
    assert_eq!(buffer.core.history().undo_len(), 0);
    assert_eq!(buffer.core.history().redo_len(), 1);
}

#[test]
fn non_ime_mutators_finalize_open_preedit_cleanly() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("hello");
    buffer.set_cursor_offset(5);
    buffer.set_anchor_offset(5);
    buffer.replace_and_mark_text_in_range(None, "に", Some(&(1..1)));
    assert_eq!(buffer.content(), "helloに");

    // Regular edit while preedit is open commits the preedit first.
    assert_eq!(
        buffer.replace_range(8..8, "!", EditKind::Other),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "helloに!");
    assert!(buffer.preedit.is_none());
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "helloに");
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hello");

    // Undo while preedit is open reverts back to baseline.
    buffer.replace_and_mark_text_in_range(None, "あ", Some(&(1..1)));
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hello");
    assert!(buffer.preedit.is_none());
}

#[test]
fn line_starts_and_scoped_boundaries_stay_exact_across_edits() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("alpha\nbeta\ngamma");
    assert_eq!(buffer.line_count(), 3);
    assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
    assert_eq!(buffer.line_column(0), (0, 0));
    assert_eq!(buffer.line_column(6), (1, 0));
    assert_eq!(buffer.line_column(13), (2, 2));
    assert_eq!(buffer.line_start_for(2), 11);

    // Insert a newline inside line 1 and delete a line break.
    buffer.replace_range(8..8, "\nmid", EditKind::Other);
    assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
    assert_eq!(buffer.line_count(), 4);

    buffer.replace_range(5..6, "", EditKind::Other);
    assert_eq!(buffer.line_starts(), line_starts(buffer.content()));
    assert_eq!(buffer.line_count(), 3);

    // Scoped grapheme boundaries across newline and combining marks.
    buffer.load_content("a\ne\u{301}b");
    assert_eq!(buffer.next_boundary(0), 1); // 'a' -> before '\n'
    assert_eq!(buffer.next_boundary(1), 2); // '\n' -> 'é'
    assert_eq!(buffer.next_boundary(2), 5); // 'é' -> 'b'
    assert_eq!(buffer.previous_boundary(5), 2);
    assert_eq!(buffer.previous_boundary(2), 1);
    assert_eq!(buffer.previous_boundary(1), 0);
}

#[test]
fn moving_the_caret_keeps_the_selection_anchor() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("alpha beta");
    buffer.collapse_to(6);
    buffer.set_cursor_offset(10);
    assert_eq!(buffer.selection_range(), 6..10);
    buffer.collapse_to(2);
    assert_eq!(buffer.selection_range(), 2..2);
}

#[test]
fn word_moves_extend_and_collapse_selections_to_word_boundaries() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("alpha beta gamma");
    buffer.collapse_to(8);
    buffer.move_word(HorizontalDirection::Left, SelectionMode::Move);
    assert_eq!(buffer.cursor(), 6);
    assert_eq!(buffer.selection_range(), 6..6);

    buffer.move_word(HorizontalDirection::Right, SelectionMode::Extend);
    assert_eq!(buffer.selection_range(), 6..10);
    assert_eq!((buffer.anchor(), buffer.cursor()), (6, 10));

    // Unshifted word movement collapses a selection to the edge it points
    // at without stepping again.
    buffer.move_word(HorizontalDirection::Left, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (6, 6));
    buffer.set_cursor_offset(10);
    assert_eq!(buffer.selection_range(), 6..10);
    buffer.move_word(HorizontalDirection::Right, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (10, 10));

    // Character arrows follow the same directional-collapse rule.
    buffer.set_anchor_offset(6);
    assert_eq!(buffer.selection_range(), 6..10);
    buffer.move_char(HorizontalDirection::Left, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (6, 6));
    buffer.set_cursor_offset(10);
    assert_eq!(buffer.selection_range(), 6..10);
    buffer.move_char(HorizontalDirection::Right, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (10, 10));
}

#[test]
fn paragraph_moves_follow_blank_line_blocks_and_extend_with_shift() {
    let text = "one\ntwo\n\nthree\nfour\n";
    let starts = line_starts(text);
    let start0 = *starts.first().unwrap();
    let start2 = *starts.get(2).unwrap();
    let start3 = *starts.get(3).unwrap();
    let start4 = *starts.get(4).unwrap();
    let start5 = *starts.get(5).unwrap();
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content(text);

    // Inside the second paragraph, Up reaches its first line, then the first
    // paragraph, skipping the blank separator.
    buffer.collapse_to(start4 + 2);
    assert!(buffer.move_paragraph(VerticalDirection::Up, SelectionMode::Move));
    assert_eq!(buffer.cursor(), start3);
    assert!(buffer.move_paragraph(VerticalDirection::Up, SelectionMode::Move));
    assert_eq!(buffer.cursor(), start0);

    // Shift extends to the end of the paragraph, then to the next paragraph.
    buffer.collapse_to(start0);
    assert!(buffer.move_paragraph(VerticalDirection::Down, SelectionMode::Extend));
    assert_eq!(buffer.selection_range(), start0..start2 - 1);
    assert!(buffer.move_paragraph(VerticalDirection::Down, SelectionMode::Move));
    assert_eq!(buffer.selection_range(), start3..start3);
    assert!(buffer.move_paragraph(VerticalDirection::Down, SelectionMode::Move));
    assert_eq!(buffer.cursor(), start5 - 1);
    assert!(buffer.move_paragraph(VerticalDirection::Down, SelectionMode::Move));
    assert_eq!(buffer.cursor(), text.len());

    // Single-line fields treat Up/Down as document boundaries.
    let mut single = TextBuffer::<()>::new(InputMode::SingleLine);
    single.load_content("hello world");
    single.collapse_to(4);
    single.move_paragraph(VerticalDirection::Up, SelectionMode::Move);
    assert_eq!(single.cursor(), 0);
    single.move_paragraph(VerticalDirection::Down, SelectionMode::Move);
    assert_eq!(single.cursor(), single.content().len());
}

#[test]
fn page_motion_uses_viewport_pixels_and_wrapped_row_heights() {
    assert_eq!(page_step(px(100.0), px(20.0)), px(80.0));
    assert_eq!(page_step(px(10.0), px(20.0)), px(20.0));
    assert_eq!(
        page_target_y(px(30.0), px(80.0), VerticalDirection::Down, px(300.0)),
        px(110.0)
    );
    assert_eq!(
        page_target_y(px(30.0), px(80.0), VerticalDirection::Up, px(300.0)),
        px(0.0)
    );
    assert_eq!(
        page_target_y(px(250.0), px(80.0), VerticalDirection::Down, px(300.0)),
        px(300.0)
    );

    // Line 0 is a wrapped paragraph four visual rows tall (80 px), so a
    // page step of 80 px from its top reaches line 1 instead of skipping
    // four source lines.
    let row = |line: usize, top: f32, height: f32| Row {
        line,
        widget: None,
        top: px(top),
        height: px(height),
    };
    let rows = Rows {
        rows: vec![
            row(0, 0.0, 80.0),
            row(1, 80.0, 20.0),
            row(2, 100.0, 20.0),
            row(3, 120.0, 300.0),
        ],
        height: px(420.0),
    };
    assert_eq!(page_row_index(&rows, px(-5.0)), Some(0));
    assert_eq!(page_row_index(&rows, px(0.0)), Some(0));
    assert_eq!(page_row_index(&rows, px(79.0)), Some(0));
    assert_eq!(page_row_index(&rows, px(80.0)), Some(1));
    assert_eq!(page_row_index(&rows, px(100.0)), Some(2));
    assert_eq!(page_row_index(&rows, px(420.0)), Some(3));
    let target = page_target_y(px(40.0), px(80.0), VerticalDirection::Down, rows.height);
    assert_eq!(target, px(120.0));
    assert_eq!(page_row_index(&rows, target), Some(3));
    assert_eq!(page_row_index(&Rows::default(), px(0.0)), None);
}

#[test]
fn document_moves_go_to_edges_and_extend_selection() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("abcdef");
    buffer.collapse_to(3);
    buffer.set_cursor_offset(5);
    assert_eq!(buffer.selection_range(), 3..5);
    buffer.move_document(HorizontalDirection::Left, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (0, 0));

    buffer.collapse_to(2);
    buffer.move_document(HorizontalDirection::Right, SelectionMode::Extend);
    assert_eq!(buffer.selection_range(), 2..6);
    buffer.move_document(HorizontalDirection::Left, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (0, 0));
    buffer.set_cursor_offset(4);
    buffer.move_document(HorizontalDirection::Right, SelectionMode::Move);
    assert_eq!((buffer.anchor(), buffer.cursor()), (6, 6));
}

#[test]
fn word_deletion_edits_content_and_reports_changes() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("alpha beta gamma");
    buffer.collapse_to(11);
    assert_eq!(
        buffer.delete_word(HorizontalDirection::Left),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "alpha gamma");
    assert_eq!(buffer.cursor(), 6);
    assert_eq!(
        buffer.delete_word(HorizontalDirection::Left),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "gamma");
    assert_eq!(buffer.cursor(), 0);
    assert_eq!(
        buffer.delete_word(HorizontalDirection::Left),
        EditOutcome::Unchanged
    );

    buffer.collapse_to(0);
    assert_eq!(
        buffer.delete_word(HorizontalDirection::Right),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "");

    // Word deletion stops at a line break and removes only the break.
    let mut backward = TextBuffer::<()>::new(InputMode::MultiLine);
    backward.load_content("alpha beta\ngamma");
    let line_start = backward.line_bounds(0).1.saturating_add(1);
    backward.collapse_to(line_start);
    assert_eq!(
        backward.delete_word(HorizontalDirection::Left),
        EditOutcome::Changed
    );
    assert_eq!(backward.content(), "alpha betagamma");
    let mut forward = TextBuffer::<()>::new(InputMode::MultiLine);
    forward.load_content("alpha beta\ngamma");
    let line_end = forward.line_bounds(0).1;
    forward.collapse_to(line_end);
    assert_eq!(
        forward.delete_word(HorizontalDirection::Right),
        EditOutcome::Changed
    );
    assert_eq!(forward.content(), "alpha betagamma");
}

#[test]
fn delete_to_line_start_removes_the_prefix_or_selection() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("one\ntwo three\nfour");
    buffer.collapse_to(8);
    assert_eq!(buffer.delete_to_line_start(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "one\nthree\nfour");
    assert_eq!(buffer.cursor(), 4);

    buffer.set_anchor_offset(0);
    assert_eq!(buffer.selection_range(), 0..4);
    assert_eq!(buffer.delete_to_line_start(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "three\nfour");
    assert_eq!(buffer.cursor(), 0);
}

#[test]
fn per_line_cache_invalidates_only_touched_lines() {
    let mut buffer: TextBuffer<i32> = TextBuffer::new(InputMode::MultiLine);
    buffer.load_content("line0\nline1\nline2\nline3");
    buffer.shaped_cache.set_all(vec![10, 11, 12, 13]);

    // Edit within line 1: only line 1 is invalidated.
    buffer.replace_range(7..7, "x", EditKind::Other);
    assert_eq!(buffer.shaped_cache.get(0), Some(&10));
    assert_eq!(buffer.shaped_cache.get(1), None);
    assert_eq!(buffer.shaped_cache.get(2), Some(&12));
    assert_eq!(buffer.shaped_cache.get(3), Some(&13));

    // Insert a newline in line 1: lines 1 and 2 become dirty, line 0 and trailing lines shift.
    buffer.shaped_cache.set_all(vec![20, 21, 22, 23]);
    buffer.replace_range(8..8, "\n", EditKind::Other);
    assert_eq!(buffer.shaped_cache.get(0), Some(&20));
    assert_eq!(buffer.shaped_cache.get(1), None);
    assert_eq!(buffer.shaped_cache.get(2), None);
    assert_eq!(buffer.shaped_cache.get(3), Some(&22));
    assert_eq!(buffer.shaped_cache.get(4), Some(&23));

    // Pure LineSlotCache join test.
    let mut cache = LineSlotCache::with_lines(3);
    cache.set_all(vec![1, 2, 3]);
    cache.splice_edit(3, 2, 0, 1, 0);
    assert_eq!(cache.get(0), None);
    assert_eq!(cache.get(1), Some(&3));
}

#[test]
fn delta_undo_redo_coalesces_typing_and_backspace() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);

    // Contiguous typing coalesces into one undo step.
    for (index, ch) in "hi there".chars().enumerate() {
        let mut one = [0u8; 4];
        let s = ch.encode_utf8(&mut one);
        buffer.replace_range(index..index, s, EditKind::Typing);
    }
    assert_eq!(buffer.content(), "hi there");
    assert_eq!(buffer.core.history().undo_len(), 1);
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "");
    assert_eq!(buffer.redo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hi there");

    // Consecutive single-character backspaces coalesce into one undo step.
    for _ in 0..3 {
        let end = buffer.content().len();
        let start = buffer.previous_boundary(end);
        buffer.replace_range(start..end, "", EditKind::Backspace);
    }
    assert_eq!(buffer.content(), "hi th");
    assert_eq!(buffer.core.history().undo_len(), 2);
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hi there");
}

#[test]
fn delta_undo_redo_handles_replace_all_set_content_and_ime() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("hi there");

    // replace_all undo/redo.
    assert_eq!(
        buffer
            .replace_all_with("h", "HH", painit_core::text::FindOptions::literal())
            .expect("literal search"),
        2
    );
    assert_eq!(buffer.content(), "HHi tHHere");
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "hi there");
    assert_eq!(buffer.redo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "HHi tHHere");

    // set_content undo/redo.
    buffer.set_content("replaced");
    assert_eq!(buffer.content(), "replaced");
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "HHi tHHere");
    assert_eq!(buffer.redo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "replaced");

    // IME commit undo/redo.
    buffer.set_cursor_offset(8);
    buffer.set_anchor_offset(8);
    buffer.replace_and_mark_text_in_range(None, "n", Some(&(1..1)));
    buffer.replace_and_mark_text_in_range(None, "ni", Some(&(2..2)));
    assert_eq!(
        buffer.replace_text_in_range(None, "你"),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "replaced你");
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "replaced");
    assert_eq!(buffer.redo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "replaced你");
}

#[test]
fn history_enforces_byte_and_count_limits_on_undo_and_redo() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    let chunk = "a".repeat(2 * 1024 * 1024);

    // 5 * 2 MiB = 10 MiB > 8 MiB: oldest delta is evicted, leaving 4 entries (8 MiB).
    for _ in 0..5 {
        let end = buffer.content().len();
        buffer.replace_range(end..end, &chunk, EditKind::Other);
    }
    assert_eq!(buffer.core.history().undo_len(), 4);
    assert!(buffer.core.history().undo_bytes() <= MAX_UNDO_BYTES);

    // Undo remaining 4 entries cleanly and check redo byte bound.
    for _ in 0..4 {
        assert_eq!(buffer.undo(), EditOutcome::Changed);
    }
    assert_eq!(buffer.undo(), EditOutcome::Unchanged);
    assert_eq!(buffer.core.history().redo_len(), 4);
    assert!(buffer.core.history().redo_bytes() <= MAX_UNDO_BYTES);

    // Single edit > 8 MiB resets undo safely so delta invariants stay valid.
    let oversized = "b".repeat(MAX_UNDO_BYTES + 1);
    buffer.set_content(&oversized);
    assert_eq!(buffer.core.history().undo_len(), 0);
    assert_eq!(buffer.core.history().undo_bytes(), 0);
    assert_eq!(buffer.undo(), EditOutcome::Unchanged);

    // Entry count limit (MAX_UNDO_STEPS = 256).
    buffer.load_content("");
    for i in 0..(MAX_UNDO_STEPS + 20) {
        let end = buffer.content().len();
        buffer.replace_range(end..end, &format!("{i}\n"), EditKind::Other);
    }
    assert_eq!(buffer.core.history().undo_len(), MAX_UNDO_STEPS);
}

#[test]
fn history_export_and_restore_round_trips() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("alpha");
    buffer.replace_range(5..5, " beta", EditKind::Other);
    let exported: TextAreaHistory = buffer.core.take_history();
    assert!(buffer.core.history().is_empty());
    assert_eq!(exported.undo_len(), 1);

    // Simulate switching to another note and back.
    buffer.load_content("other");
    assert!(buffer.core.history().is_empty());
    buffer.load_content("alpha beta");
    buffer.core.restore_history(exported);
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "alpha");
    assert_eq!(buffer.redo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "alpha beta");
}

#[test]
fn paired_typing_through_the_input_handler_inserts_and_skips() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("");
    buffer.collapse_to(0);

    assert_eq!(
        buffer.replace_text_in_range(None, "("),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "()");
    assert_eq!(buffer.cursor(), 1);

    assert_eq!(
        buffer.replace_text_in_range(None, ")"),
        EditOutcome::Unchanged
    );
    assert_eq!(buffer.content(), "()");
    assert_eq!(buffer.cursor(), 2);
}

#[test]
fn paired_typing_wraps_a_selection_through_the_input_handler() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("alpha beta");
    buffer.set_anchor_offset(0);
    buffer.set_cursor_offset(5);
    assert_eq!(
        buffer.replace_text_in_range(None, "*"),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "*alpha* beta");
    assert_eq!(buffer.selection_range(), 1..6);
}

#[test]
fn pairing_does_not_run_for_ranged_input_preedit_or_single_line_fields() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("");
    buffer.collapse_to(0);
    assert_eq!(
        buffer.replace_text_in_range(Some(&(0..0)), "("),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "(");

    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("");
    buffer.collapse_to(0);
    buffer.replace_and_mark_text_in_range(None, "x", Some(&(1..1)));
    assert_eq!(
        buffer.replace_text_in_range(None, "("),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "(");

    let mut buffer = TextBuffer::<()>::new(InputMode::SingleLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("");
    buffer.collapse_to(0);
    assert_eq!(
        buffer.replace_text_in_range(None, "("),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "(");
}

#[test]
fn paired_backspace_removes_an_empty_pair_in_the_ui_buffer() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.pairing = Pairing::default();
    buffer.load_content("()\n");
    buffer.collapse_to(1);
    assert_eq!(buffer.backspace(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "\n");
    assert_eq!(buffer.cursor(), 0);
}

#[test]
fn multi_cursor_typing_and_deleting_reach_every_cursor() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("a\nb\nc");
    buffer.core.set_cursors(&painit_core::text::Cursors {
        sels: vec![
            painit_core::text::Sel::at(0),
            painit_core::text::Sel::at(2),
            painit_core::text::Sel::at(4),
        ],
        primary: 0,
    });
    assert_eq!(
        buffer.insert_at_cursors("x", EditKind::Typing),
        EditOutcome::Changed
    );
    assert_eq!(buffer.content(), "xa\nxb\nxc");
    assert_eq!(buffer.core.cursor_count(), 3);
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "a\nb\nc");
    assert_eq!(buffer.core.cursor_count(), 3);
}

#[test]
fn find_replace_handles_regex_capture_groups_and_case() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("John Smith, Jane Doe");
    let options = painit_core::text::FindOptions {
        regex: true,
        case_sensitive: true,
    };
    assert_eq!(
        buffer
            .replace_all_with(r"(\w+) (\w+)", "$2, $1", options)
            .expect("the pattern compiles"),
        2
    );
    assert_eq!(buffer.content(), "Smith, John, Doe, Jane");
    assert_eq!(buffer.undo(), EditOutcome::Changed);
    assert_eq!(buffer.content(), "John Smith, Jane Doe");
}

#[test]
fn typing_a_pipe_inside_a_table_escapes_it() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("| A | B |\n| --- | --- |\n| x | y |");
    buffer.set_cursor_offset(3);
    buffer.set_anchor_offset(3);
    assert_eq!(
        buffer.replace_text_in_range(None, "|"),
        EditOutcome::Changed
    );
    assert!(buffer.content().contains("\\|"));
    assert_eq!(painit_core::text::table::tables(buffer.content()).len(), 1);
}

#[test]
fn typing_a_newline_inside_a_table_stays_in_the_cell() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    let source = "| A | B |\n| --- | --- |\n| x | y |";
    buffer.load_content(source);
    let cursor = source.find('x').expect("the cell has text");
    buffer.set_cursor_offset(cursor);
    buffer.set_anchor_offset(cursor);
    assert_eq!(
        buffer.replace_text_in_range(None, "one\ntwo"),
        EditOutcome::Changed
    );
    assert!(buffer.content().contains("one two"));
    assert_eq!(painit_core::text::table::tables(buffer.content()).len(), 1);
}

#[gpui::test]
fn enter_in_a_table_cell_lands_in_the_new_row(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let source = "| A | B |\n| --- | --- |\n| x | y |";
    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let header = source.find('A').expect("the header has text");
    editor.update(cx, |editor, cx| {
        editor.set_selection(header, header, cx);
        assert!(editor.table_enter(cx));
        assert!(editor.live_preview);
        let at = painit_core::text::table::table_at(editor.content(), editor.cursor_offset())
            .expect("the caret stays in the table");
        assert_eq!((at.row, at.col), (1, 0));
        assert_eq!(at.table.rows.len(), 3);
    });
    editor.update(cx, TextArea::insert_smart_newline);
    editor.read_with(cx, |editor, _| {
        let at = painit_core::text::table::table_at(editor.content(), editor.cursor_offset())
            .expect("the caret stays in the table");
        assert_eq!(at.table.rows.len(), 4);
        assert_eq!(painit_core::text::table::tables(editor.content()).len(), 1);
    });
}

#[gpui::test]
fn deleting_at_a_table_cell_edge_keeps_the_table(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let source = "| A | B |\n| --- | --- |\n| x | y |";
    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let cell = source.find('x').expect("the cell has text");
    editor.update(cx, |editor, cx| {
        editor.set_selection(cell, cell, cx);
        assert!(editor.table_delete_blocked(HorizontalDirection::Left));
        assert!(!editor.table_delete_blocked(HorizontalDirection::Right));
        let end = cell + 1;
        editor.set_selection(end, end, cx);
        assert!(editor.table_delete_blocked(HorizontalDirection::Right));
    });
}

#[gpui::test]
fn a_rendered_table_keeps_editing_state_for_its_active_cell(cx: &mut gpui::TestAppContext) {
    let source = "| A | B |\n| --- | --- |\n| x | y |";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let cell = source.find('x').expect("the cell has text");
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_selection(cell, cell + 1, cx);
        });
    });
    visual.run_until_parked();
    editor.read_with(&*visual, |editor, _| {
        let widget = editor
            .widgets
            .iter()
            .find(|widget| widget.kind == crate::editor_widgets::WidgetKind::Table)
            .expect("the table stays a widget");
        let caret = widget.editing.as_ref().expect("the active cell is edited");
        assert_eq!(caret.cursor, cell + 1);
        assert_eq!(caret.selection, Some(cell..cell + 1));
        assert_eq!(
            widget
                .active_table_cell()
                .map(|(row, col, range)| (row, col, source.get(range))),
            Some((1, 0, Some("x")))
        );
        assert!(editor.rows.rows.iter().any(|row| row.widget.is_some()));
    });
}

#[gpui::test]
fn a_table_being_edited_fits_its_row_height(cx: &mut gpui::TestAppContext) {
    let source = "## Tabelle\n\n| Spalte A | Spalte B |  |\n| --- | --- | --- |\n| 1 | 2 |  |\n| 3 | 4 |  |\n|  |  |  |";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let cell = source.find('1').expect("the table has a cell");
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_selection(cell, cell, cx);
        });
    });
    visual.run_until_parked();
    let table = visual
        .debug_bounds("preview-table")
        .expect("the edited table is drawn");
    let row_height = editor.read_with(&*visual, |editor, _| {
        editor
            .rows
            .rows
            .iter()
            .find(|row| row.widget.is_some())
            .map(|row| row.height)
            .expect("the table has a row")
    });
    // The table's bounds exclude its 6px top and bottom margins.
    assert!(
        table.size.height + gpui::px(12.0) <= row_height + gpui::px(0.5),
        "the edited table {table:?} is taller than its row {row_height:?}"
    );
}

#[gpui::test]
fn a_found_match_in_a_rendered_table_stays_selected(cx: &mut gpui::TestAppContext) {
    let source = "| A | B |\n| --- | --- |\n| x | y |";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let options = painit_core::text::FindOptions::literal();
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            editor.select_next_match_with("y |", options, cx).unwrap();
        });
    });
    visual.run_until_parked();
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| {
            assert!(editor.replace_current_match("y |", "z |", options, cx));
            assert_eq!(editor.content(), source.replace('y', "z"));
        });
    });
}

#[gpui::test]
fn typewriter_top_padding_clicks_land_on_the_first_row(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent};

    let source = "# A\nbody\n# B\nmore";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        let mut chrome = editor.chrome();
        chrome.line_numbers = true;
        editor.set_chrome(chrome, cx);
        editor.set_typewriter(super::Toggle::On, cx);
        editor
    });
    visual.run_until_parked();
    let (bounds, first_top) = editor.read_with(&*visual, |editor, _| {
        let bounds = editor.last_bounds.expect("the editor was laid out");
        let first_top = editor
            .rows
            .rows
            .first()
            .expect("the rows were laid out")
            .top;
        assert!(first_top > px(0.0), "typewriter mode pads the first row");
        (bounds, first_top)
    });
    let click = |x: gpui::Pixels, y: gpui::Pixels| MouseDownEvent {
        button: MouseButton::Left,
        position: gpui::point(x, y),
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    };
    let top_padding = bounds.top() + first_top * 0.5;
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let text_left = bounds.left() + px(crate::editor_preview::GUTTER_WIDTH) + px(1.0);
            editor.on_mouse_down(&click(text_left, top_padding), window, cx);
            let cursor = editor.cursor_offset();
            assert_eq!(
                editor.buffer.line_column(cursor).0,
                0,
                "clicking the top padding stays on the first line"
            );
            editor.on_mouse_down(&click(bounds.left() + px(1.0), top_padding), window, cx);
            assert!(
                !editor.is_folded_at(0),
                "a gutter click above every row folds nothing"
            );
        });
    });
}

#[gpui::test]
fn fold_all_keeps_outer_folds_closed_when_the_caret_is_nested(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let source = "# A\n## B\ntext";
    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    let text = source.find("text").expect("the body has text");
    editor.update(cx, |editor, cx| {
        editor.set_selection(text, text, cx);
        editor.fold_all(cx);
        assert!(editor.is_folded_at(0));
        assert!(editor.is_folded_at(1));
        assert_eq!(editor.cursor_offset(), 0);
        editor.open_fold_over_caret();
        assert!(editor.is_folded_at(0), "the outer fold stays closed");
    });
}

#[gpui::test]
fn copying_or_cutting_an_empty_selection_leaves_the_clipboard(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content("alpha beta gamma", cx);
        editor
    });
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".to_owned()));
    editor.update(cx, |editor, cx| {
        editor.set_selection(3, 3, cx);
        editor.copy_selection(cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("kept".to_owned())
        );
        editor.cut_selection(cx);
        assert_eq!(editor.content(), "alpha beta gamma");
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("kept".to_owned())
        );
    });
}

#[gpui::test]
fn cutting_with_a_bare_caret_keeps_that_caret_in_place(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content("alpha beta gamma", cx);
        editor
    });
    editor.update(cx, |editor, cx| {
        editor.buffer.core.set_cursors(&painit_core::text::Cursors {
            sels: vec![
                painit_core::text::Sel {
                    anchor: 6,
                    head: 10,
                    goal: None,
                },
                painit_core::text::Sel::at(14),
            ],
            primary: 0,
        });
        editor.copy_selection(cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("beta".to_owned())
        );
        editor.cut_selection(cx);
        assert_eq!(editor.content(), "alpha  gamma");
        assert_eq!(
            editor.buffer.core.cursors().positions(),
            vec![(6, 6), (10, 10)]
        );
    });
}

fn paste_editor(
    cx: &mut gpui::TestAppContext,
    native: crate::backend::NativeClipboard,
) -> (
    gpui::Entity<TextArea>,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    use gpui::AppContext as _;

    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&reads);
    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content("start", cx);
        editor.set_auto_convert_html(super::Toggle::On, cx);
        editor.set_clipboard_reader(std::sync::Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            native.clone()
        }));
        editor
    });
    (editor, reads)
}

/// Asking the desktop for painit's own copy would wait for painit to answer.
#[gpui::test]
fn pasting_painits_own_copy_never_asks_the_desktop(cx: &mut gpui::TestAppContext) {
    let (editor, reads) = paste_editor(cx, crate::backend::NativeClipboard::default());
    editor.update(cx, |editor, cx| {
        editor.set_selection(0, 5, cx);
        editor.copy_selection(cx);
        editor.set_selection(5, 5, cx);
        editor.paste_clipboard(PasteMode::Smart, cx);
        assert_eq!(editor.content(), "startstart");
    });
    cx.run_until_parked();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[gpui::test]
fn another_programs_clipboard_is_read_in_the_background(cx: &mut gpui::TestAppContext) {
    let html = crate::backend::NativeClipboard {
        html: Some("<b>bold</b>".to_owned()),
        ..Default::default()
    };
    let (editor, _reads) = paste_editor(cx, html);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("bold".to_owned()));
    editor.update(cx, |editor, cx| {
        editor.set_selection(5, 5, cx);
        editor.paste_clipboard(PasteMode::Smart, cx);
        assert_eq!(editor.content(), "start", "the event loop is not blocked");
    });
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| {
        assert_eq!(editor.content(), "start**bold**");
    });

    // A paste that finishes after another note opened is dropped.
    editor.update(cx, |editor, cx| {
        editor.paste_clipboard(PasteMode::Smart, cx);
        editor.load_content("another note", cx);
    });
    cx.run_until_parked();
    editor.read_with(cx, |editor, _| assert_eq!(editor.content(), "another note"));
}

#[gpui::test]
fn a_large_html_paste_converts_in_the_background_and_respects_later_edits(
    cx: &mut gpui::TestAppContext,
) {
    let html = crate::backend::NativeClipboard {
        html: Some("<p>word</p>".repeat(8_000)),
        ..Default::default()
    };
    let (editor, _reads) = paste_editor(cx, html);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("plain".to_owned()));
    editor.update(cx, |editor, cx| {
        editor.set_selection(5, 5, cx);
        editor.paste_clipboard(PasteMode::Smart, cx);
    });
    cx.run_until_parked();
    let pasted = editor.update(cx, |editor, _| editor.content().to_owned());
    assert!(
        pasted.starts_with("startword\n\nword"),
        "converted and pasted"
    );

    editor.update(cx, |editor, cx| {
        let source = PasteSource {
            paths: Vec::new(),
            image: None,
            text: None,
        };
        let native = crate::backend::NativeClipboard {
            html: Some("<p>late</p>".repeat(8_000)),
            ..Default::default()
        };
        editor.finish_paste(PasteMode::Smart, source, native, cx);
        // The caret moves while the page converts.
        editor.set_selection(1, 1, cx);
    });
    let dropped = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&dropped);
    let _events = cx.update(|cx| {
        cx.subscribe(&editor, move |_, event, _| {
            if matches!(event, super::TextAreaEvent::PasteDropped) {
                seen.set(seen.get() + 1);
            }
        })
    });
    cx.run_until_parked();
    editor.update(cx, |editor, _| assert_eq!(editor.content(), pasted));
    assert_eq!(dropped.get(), 1, "the user is told the paste was dropped");
}

#[test]
fn vim_keys_take_the_case_and_symbol_the_keyboard_typed() {
    use painit_core::text::Key;
    let translate = |key: &'static str, key_char: Option<&str>, shift: bool| {
        let mut keystroke = gpui::Keystroke::parse(key).expect("keystroke");
        keystroke.key_char = key_char.map(ToOwned::to_owned);
        keystroke.modifiers.shift = shift;
        super::vim_key(&gpui::KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        })
    };
    assert_eq!(translate("g", Some("G"), true), Some(Key::Char('G')));
    assert_eq!(translate("g", None, true), Some(Key::Char('G')));
    assert_eq!(translate("g", Some("g"), false), Some(Key::Char('g')));
    assert_eq!(translate("4", Some("$"), true), Some(Key::Char('$')));
    assert_eq!(translate("ctrl-r", None, false), Some(Key::Ctrl('r')));
    assert_eq!(translate("tab", Some("\t"), false), None);
}

#[gpui::test]
fn a_synced_edit_is_one_undo_step_on_top_of_the_history(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let editor = cx.new(|cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content("one", cx);
        editor
    });
    editor.update(cx, |editor, cx| {
        editor.set_selection(3, 3, cx);
        editor.insert_text(" typed here", cx);
        editor.sync_content("one typed here\nfrom another window", 1, cx);
        assert_eq!(editor.cursor_offset(), "one typed here".len());
        assert_eq!(editor.buffer.undo(), EditOutcome::Changed);
        assert_eq!(editor.content(), "one typed here");
        assert_eq!(editor.buffer.undo(), EditOutcome::Changed);
        assert_eq!(editor.content(), "one");
    });
}

#[test]
fn a_sync_of_the_unchanged_text_keeps_the_composition() {
    let mut buffer = TextBuffer::<()>::new(InputMode::MultiLine);
    buffer.load_content("ab");
    buffer.set_cursor_offset(2);
    buffer.set_anchor_offset(2);
    buffer.replace_and_mark_text_in_range(None, "にほ", None);
    assert!(buffer.composes_over("ab"));
    assert!(!buffer.composes_over("abc"));
}

#[gpui::test]
fn layout_redoes_only_what_changed_in_a_large_note(cx: &mut gpui::TestAppContext) {
    // Six lines each, 7,200 in all: large enough that a full re-layout
    // breaks the incremental bounds below, small enough to settle quickly.
    const SECTIONS: usize = 1_200;
    let source = (0..SECTIONS).fold(String::new(), |mut source, i| {
        use std::fmt::Write as _;
        let _infallible = write!(
            source,
            "## Heading {i}\n\nAn ordinary paragraph {i}.\n> [!note] {i}\n\n- item\n"
        );
        source
    });
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source.as_str(), cx);
        editor
    });
    visual.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    for _ in 0..40 {
        visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
        visual.run_until_parked();
    }
    let work =
        |visual: &gpui::VisualTestContext| editor.read_with(visual, |editor, _| editor.layout.work);

    let before = work(visual);
    visual.update(|_window, cx| {
        editor.update(cx, |_, cx| cx.notify());
    });
    visual.run_until_parked();
    assert_eq!(
        work(visual),
        before,
        "an unchanged frame does no layout work"
    );

    for offset in 30..50 {
        visual.update(|_window, cx| {
            editor.update(cx, |editor, cx| editor.set_selection(offset, offset, cx));
        });
        visual.run_until_parked();
    }
    let moved = work(visual);
    assert_eq!(
        (moved.lines_classified, moved.lines_scanned),
        (before.lines_classified, before.lines_scanned),
        "caret moves scan nothing"
    );
    assert!(
        moved.lines_measured - before.lines_measured <= 40,
        "{before:?} {moved:?}"
    );

    // Type in the middle of the note.
    let middle = source.find("paragraph 2100.").unwrap_or_default();
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| editor.set_selection(middle, middle, cx));
    });
    visual.run_until_parked();
    for text in ["a", "b", "c"] {
        let before = work(visual);
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                gpui::EntityInputHandler::replace_text_in_range(editor, None, text, window, cx);
            });
        });
        visual.run_until_parked();
        let typed = work(visual);
        assert!(
            typed.lines_classified - before.lines_classified <= 4,
            "{before:?} {typed:?}"
        );
        assert!(
            typed.lines_scanned - before.lines_scanned <= 4,
            "{before:?} {typed:?}"
        );
        assert!(
            typed.lines_measured - before.lines_measured <= 2,
            "{before:?} {typed:?}"
        );
        assert_eq!(typed.full_passes, before.full_passes);
        assert!(typed.row_placements - before.row_placements <= 1);
    }

    // A new line moves the rows below it, and nothing is read again for that.
    let before = work(visual);
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            gpui::EntityInputHandler::replace_text_in_range(editor, None, "\n", window, cx);
        });
    });
    visual.run_until_parked();
    let split = work(visual);
    assert!(
        split.lines_classified - before.lines_classified <= 5,
        "{before:?} {split:?}"
    );
    assert!(
        split.lines_scanned - before.lines_scanned <= 5,
        "{before:?} {split:?}"
    );
    assert!(
        split.lines_measured - before.lines_measured <= 3,
        "{before:?} {split:?}"
    );
    assert_eq!(split.full_passes, before.full_passes);
}

#[gpui::test]
fn a_block_opening_under_the_caret_gets_its_lines_measured(cx: &mut gpui::TestAppContext) {
    let long = "word ".repeat(400);
    let source = format!("top\n\n> [!note] title\n> {long}\n\ntail");
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source.as_str(), cx);
        editor
    });
    visual.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    visual.run_until_parked();
    // Entering the callout by its first line turns the whole block to source.
    let title = source.find("title").expect("the callout has a title");
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| editor.set_selection(title, title, cx));
    });
    visual.run_until_parked();
    editor.read_with(&*visual, |editor, _| {
        let height = editor
            .rows
            .rows
            .iter()
            .find(|row| row.line == 3)
            .map(|row| row.height)
            .expect("the long line has a row");
        assert!(height > editor.line_height * 2.0, "{height:?}");
    });
}

/// Edits a note at random and checks after every step that what was brought up
/// to date equals what is worked out from nothing.
#[gpui::test]
fn random_edits_leave_the_same_lines_blocks_folds_and_rows(cx: &mut gpui::TestAppContext) {
    const FRAGMENTS: [&str; 30] = [
        "a",
        " ",
        "\n",
        "\r\n",
        "\n\n",
        "# ",
        "## Two\n",
        "- item\n",
        "  - nested\n",
        "1. one\n",
        "```",
        "```rust\nlet a = 1;\n",
        "````\n",
        "~~~mermaid\n",
        "```math\n",
        "$$",
        "$$\n",
        "$$ x $$\n",
        "---",
        "---\n",
        "===\n",
        "-- -",
        "| a | b |\n",
        "|---|---|\n",
        "> [!note]\n",
        "> quoted\n",
        "![[image.png]]\n",
        "title: x\n",
        "Title\n",
        "|",
    ];
    let start = "---\ntitle: a\n---\n# One\ntext\n## Two\n- item\n  - nested\n\n```js\nx\n```\n\
                 | a | b |\n|---|---|\n| 1 | 2 |\n$$\ny\n$$\n# Three\nTitle\n===\n";
    // Properties and math still waiting to be closed, and Windows line ends.
    let open = "---\ntitle: a\n\n# One\ntext\n\n$$\n## Two\n- item\n\n  - nested\ntext\n";
    let crlf = start.replace('\n', "\r\n");
    let starts = [start, open, crlf.as_str()];
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.set_live_preview(true, cx);
        editor.load_content(start, cx);
        editor
    });
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |bound: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % u64::try_from(bound.max(1)).unwrap_or(1)).unwrap_or_default()
    };
    for step in 0..2400 {
        // Start over now and then, so the note does not settle into one
        // unclosed block.
        if step % 150 == 149 {
            visual.update(|_window, cx| {
                editor.update(cx, |editor, cx| {
                    let fresh = starts.get((step / 150) % starts.len());
                    editor.set_content(fresh.copied().unwrap_or(start), cx);
                });
            });
        }
        let operation = next(20);
        let (first, second) = (next(usize::MAX), next(usize::MAX));
        let fragment = FRAGMENTS
            .get(next(FRAGMENTS.len()))
            .copied()
            .unwrap_or_default();
        visual.update(|_window, cx| {
            editor.update(cx, |editor, cx| {
                let content = editor.content().to_owned();
                let boundary = |mut at: usize| {
                    while !content.is_char_boundary(at) {
                        at -= 1;
                    }
                    at
                };
                // Mostly at the start of a line, where blocks begin and end.
                let anywhere = boundary(first % (content.len() + 1));
                let at = match first % 16 {
                    0 => 0,
                    1 => content.len(),
                    2..=9 => content[..anywhere].rfind('\n').map_or(0, |end| end + 1),
                    10 | 11 => content[anywhere..]
                        .find('\n')
                        .map_or(content.len(), |end| anywhere + end),
                    _ => anywhere,
                };
                match operation {
                    0 | 1 => {
                        editor.buffer.undo();
                        editor.emit_changed(cx);
                    }
                    2 => {
                        editor.buffer.redo();
                        editor.emit_changed(cx);
                    }
                    3 => {
                        let line = second % editor.buffer.line_count();
                        editor.toggle_fold_at(line, cx);
                    }
                    4 if second % 4 == 0 => editor.fold_all(cx),
                    4 => editor.unfold_all(cx),
                    5..=8 => {
                        let end = boundary((at + second % 24).min(content.len()));
                        editor.apply_edit_plan(vec![(at..end, String::new())], at..at, cx);
                    }
                    9 => {
                        // Two changes far apart in one step.
                        let other = boundary(second % (content.len() + 1));
                        let (low, high) = (at.min(other), at.max(other));
                        if low < high {
                            editor.apply_edit_plan(
                                vec![
                                    (low..low, fragment.to_owned()),
                                    (high..high, "\n".to_owned()),
                                ],
                                low..low,
                                cx,
                            );
                        }
                    }
                    _ => {
                        editor.apply_edit_plan(vec![(at..at, fragment.to_owned())], at..at, cx);
                    }
                }
            });
        });
        // Now and then two edits reach one frame.
        if step % 7 == 3 {
            continue;
        }
        visual.run_until_parked();
        visual.update(|window, cx| {
            editor.update(cx, |editor, _| {
                let content = editor.content().to_owned();
                let lines = Lines::new(&content);
                let all = Splice {
                    first: 0,
                    old_end: 0,
                    new_end: lines.len(),
                };
                let mut contexts = Contexts::default();
                contexts.update(&lines, all);
                let mut blocks = crate::editor_widgets::Blocks::default();
                blocks.update(&lines, all);
                assert_eq!(editor.lines, lines, "step {step}: {content:?}");
                assert_eq!(editor.contexts, contexts, "step {step}: {content:?}");
                assert_eq!(editor.blocks, blocks, "step {step}: {content:?}");

                let foldables = crate::editor_fold::foldables(&content, editor.fold_options);
                let count = lines.len();
                assert_eq!(
                    editor.visible_lines,
                    editor.folds.visible_lines(&foldables, count),
                    "step {step}: {content:?}"
                );
                assert_eq!(
                    editor.folded,
                    editor.folds.folded_lines(&foldables),
                    "step {step}: {content:?}"
                );

                let width = editor.rendered_width.unwrap_or_default();
                editor.rebuild_rows(width, window);
                let kept = (editor.rows.clone(), editor.widgets.clone());
                editor.layout.invalidate();
                editor.layout.shown = None;
                editor.rebuild_rows(width, window);
                assert_eq!(
                    kept,
                    (editor.rows.clone(), editor.widgets.clone()),
                    "step {step}: {content:?}"
                );
            });
        });
    }
}

/// The openers that wait for a line far below them, and the closers taken away
/// again.
#[test]
fn a_closing_line_far_below_reclassifies_the_lines_above() {
    let cases = [
        "---\ntitle: a\n\ntext\n\nmore\n",
        "text\n$$\nx\n\nmore\n\nend\n",
        "a\n```\nx\n\n## Heading\n\nend\n",
        "Title\ntext\n\nend\n",
        "a\n| a | b |\nx\n\n> [!note]\nend\n",
    ];
    let closers = ["---", "$$", "```", "===", "|---|---|", "> more", "y $$ z"];
    for case in cases {
        let count = case.split('\n').count();
        for closer in closers {
            for line in 0..count {
                let mut added: Vec<&str> = case.split('\n').collect();
                added.insert(line, closer);
                let added = added.join("\n");
                for (old, new) in [(case, added.as_str()), (added.as_str(), case)] {
                    let mut lines = Lines::new("");
                    let mut contexts = Contexts::default();
                    let mut blocks = crate::editor_widgets::Blocks::default();
                    for text in [old, new] {
                        if let Some(change) = lines.update(text) {
                            contexts.update(&lines, change);
                            blocks.update(&lines, change);
                        }
                    }
                    let all = Splice {
                        first: 0,
                        old_end: 0,
                        new_end: lines.len(),
                    };
                    let mut fresh_contexts = Contexts::default();
                    fresh_contexts.update(&lines, all);
                    let mut fresh_blocks = crate::editor_widgets::Blocks::default();
                    fresh_blocks.update(&lines, all);
                    assert_eq!(contexts, fresh_contexts, "{old:?} -> {new:?}");
                    assert_eq!(blocks, fresh_blocks, "{old:?} -> {new:?}");
                }
            }
        }
    }
}

#[gpui::test]
fn typing_in_a_large_code_block_waits_for_no_highlighting(cx: &mut gpui::TestAppContext) {
    const LINES: usize = 1_000;
    let line = "    let value = compute(&items[3], \"text\", 42); // note\n";
    let source = format!("Text\n\n```rust\n{}```\n\nMore\n", line.repeat(LINES));
    cx.update(|cx| crate::code_highlight::install(cx));
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source.as_str(), cx);
        editor
    });
    visual.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    for _ in 0..40 {
        visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
        visual.run_until_parked();
    }
    let middle = LINES / 2;
    let kinds = |visual: &gpui::VisualTestContext, line: usize| {
        editor.read_with(visual, |editor, _| {
            let context = editor.contexts.lines.get(line).expect("line");
            let syntax = context.syntax.iter();
            syntax.map(|span| span.kind).collect::<Vec<_>>()
        })
    };
    let colored = kinds(visual, middle);
    assert!(colored.contains(&"keyword"), "{colored:?}");

    let at = source.find("```rust\n").unwrap_or_default() + 8 + line.len() * (middle - 3);
    visual.update(|_window, cx| {
        editor.update(cx, |editor, cx| editor.set_selection(at, at, cx));
    });
    visual.run_until_parked();
    // The last keystroke opens a string, which moves every string below.
    for text in ["\n", "x", "\""] {
        let before = editor.read_with(visual, |editor, _| editor.layout.work);
        visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                gpui::EntityInputHandler::replace_text_in_range(editor, None, text, window, cx);
                editor.refresh_lines();
            });
        });
        // Until the background work ran, the other lines keep their colors.
        assert_eq!(kinds(visual, middle + 100), colored);
        visual.run_until_parked();
        let after = editor.read_with(visual, |editor, _| editor.layout.work);
        assert_eq!(after.full_passes, before.full_passes);
        if text != "\n" {
            assert!(
                after.lines_measured - before.lines_measured <= 2,
                "{before:?} {after:?}"
            );
        }
    }
    assert_ne!(kinds(visual, middle + 100), colored);
}

#[gpui::test]
fn clicking_a_scrolled_table_cell_lands_in_that_cell(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent};

    let source = "| Rang | Konsolidiertes Problemfeld | Zentrale verifizierte Belege (2025/2026) | Lösungsstatus (Kat. A-C) | Existierende Lösungen (Auswahl) | Ungelöste Kernlücken (White Spaces) | Chance für Software-Lösungen |\n| --- | --- | --- | --- | --- | --- | --- |\n| 1 | Bürokratie, Behörden & Regulierung | 65 % Top-Risiko (DMB); 58 % Investitionshemmnis (KfW) | C (Behörden/Recht) / B (RegTech) | ELSTER, DATEV, Lexware, Clockodo | Kein flächendeckendes Once-Only/NOOTS | Sehr hoch |";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let bounds = editor.last_bounds.expect("the editor was laid out");
            let width = super::element::content_width(bounds, editor.chrome);
            let row = editor
                .rows
                .rows
                .iter()
                .find(|row| row.widget.is_some())
                .copied()
                .expect("the table row was laid out");
            let widget_index = row.widget.expect("the table is a widget");
            let widget = editor.widgets.get(widget_index).expect("the table widget");
            let geometry = widget
                .table_geometry(
                    width,
                    f32::from(editor.font_size),
                    editor.embed_source.as_deref(),
                    window,
                )
                .expect("the table has geometry");
            let handle = editor
                .layout
                .table_scroll(widget_index)
                .expect("the table has a scroll handle");
            handle.set_offset(gpui::point(gpui::px(-200.0), gpui::px(0.0)));
            let column = geometry
                .columns
                .get(1)
                .expect("the table has a second column");
            let body = geometry.rows.get(1).expect("the table has a body row");
            let left = if editor.chrome.line_numbers && !editor.chrome.right_to_left {
                bounds.left() + gpui::px(crate::editor_preview::GUTTER_WIDTH)
            } else {
                bounds.left()
            };
            let scroll_x = handle.offset().x;
            let click = MouseDownEvent {
                button: MouseButton::Left,
                position: gpui::point(
                    left + gpui::px(column.x + column.width / 2.0) + scroll_x,
                    bounds.top() + row.top + gpui::px(body.top + body.height / 2.0),
                ),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            };
            editor.on_mouse_down(&click, window, cx);
            let at = painit_core::text::table::table_at(editor.content(), editor.cursor_offset())
                .expect("the caret stays in the table");
            assert_eq!(
                (at.row, at.col),
                (1, 1),
                "a click on a scrolled table lands in the cell under the pointer"
            );
        });
    });
}

#[gpui::test]
fn dragging_across_table_cells_selects_the_block(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent};

    let source = "| A | B |\n| --- | --- |\n| x | y |\n\ntail";
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source, cx);
        editor
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let bounds = editor.last_bounds.expect("the editor was laid out");
            let width = super::element::content_width(bounds, editor.chrome);
            let row = editor
                .rows
                .rows
                .iter()
                .find(|row| row.widget.is_some())
                .copied()
                .expect("the table row was laid out");
            let row_top = row.top;
            let widget_index = row.widget.expect("the table is a widget");
            let widget = editor.widgets.get(widget_index).expect("the table widget");
            let geometry = widget
                .table_geometry(
                    width,
                    f32::from(editor.font_size),
                    editor.embed_source.as_deref(),
                    window,
                )
                .expect("the table has geometry");
            let left = if editor.chrome.line_numbers && !editor.chrome.right_to_left {
                bounds.left() + gpui::px(crate::editor_preview::GUTTER_WIDTH)
            } else {
                bounds.left()
            };
            let cell = |cell_row: usize, cell_col: usize| {
                let column = geometry.columns.get(cell_col).expect("the column");
                let row = geometry.rows.get(cell_row).expect("the row");
                gpui::point(
                    left + gpui::px(column.x + column.width / 2.0),
                    bounds.top() + row_top + gpui::px(row.top + row.height / 2.0),
                )
            };
            let start = cell(1, 0);
            let end = cell(1, 1);
            let modifiers = Modifiers::default();
            editor.on_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Left,
                    position: start,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                },
                window,
                cx,
            );
            editor.on_mouse_move(
                &MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    modifiers,
                },
                window,
                cx,
            );
            editor.on_mouse_up(
                &MouseUpEvent {
                    button: MouseButton::Left,
                    position: end,
                    modifiers,
                    click_count: 1,
                },
                window,
                cx,
            );
            let (at, range) = editor
                .table_cell_selection()
                .expect("the dragged cells are selected");
            assert_eq!(
                range,
                painit_core::text::CellRange {
                    top: 1,
                    bottom: 1,
                    start: 0,
                    end: 1
                }
            );
            assert_eq!(painit_core::text::table::copy_cells(&at, range), "x\ty");
            assert!(editor.clear_table_selection_cells(cx));
            assert_eq!(
                editor.content(),
                "| A   | B   |\n| --- | --- |\n|     |     |\n\ntail"
            );
        });
    });
}

#[gpui::test]
fn the_ime_rectangle_is_known_while_composing_on_a_far_line(cx: &mut gpui::TestAppContext) {
    use gpui::EntityInputHandler as _;

    let mut source = String::new();
    for line in 0..40 {
        use std::fmt::Write as _;
        writeln!(&mut source, "line {line}").expect("write line");
    }
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source.as_str(), cx);
        editor
    });
    visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
    visual.run_until_parked();
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            let caret = source.len();
            editor.set_selection(caret, caret, cx);
            // GPUI asks for the IME area straight after the composition edit,
            // before any repaint shapes the line that changed.
            editor.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            let marked = editor
                .marked_text_range(window, cx)
                .expect("a marked range");
            let bounds = editor.last_bounds.expect("the editor was painted");
            let rect = editor.bounds_for_range(marked, bounds, window, cx);
            assert!(
                rect.is_some(),
                "the composing line has a rectangle before the next frame"
            );
        });
    });
}

#[gpui::test]
fn drawing_a_note_with_many_tables_parses_each_one_once(cx: &mut gpui::TestAppContext) {
    let mut source = String::new();
    for index in 0..200 {
        use std::fmt::Write as _;
        write!(
            &mut source,
            "| a{index} | b |\n| --- | --- |\n| 1 | 2 |\n\n"
        )
        .expect("write table");
    }
    let (editor, visual) = cx.add_window_view(|_window, cx| {
        let mut editor = TextArea::new(cx, InputMode::MultiLine, "", TextAreaColors::default());
        editor.load_content(source.as_str(), cx);
        editor
    });
    visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
    visual.run_until_parked();
    let parses = |visual: &gpui::VisualTestContext| {
        editor.read_with(visual, |editor, _| {
            editor
                .widgets
                .iter()
                .map(crate::editor_widgets::Widget::parses)
                .sum::<usize>()
        })
    };
    let first = parses(visual);
    assert_eq!(
        editor.read_with(&*visual, |editor, _| editor.widgets.len()),
        200,
        "every table is a widget"
    );
    assert!(first > 0, "the first frame parsed the tables");
    // Another frame draws the same tables again.
    visual.update(|_window, cx| editor.update(cx, |_, cx| cx.notify()));
    visual.run_until_parked();
    assert_eq!(parses(visual), first, "a later frame parses no table again");
}
