use super::*;

/// Runs `keys` over `text` with the cursor at `|`, and gives the text
/// back with the cursor marked the same way. `<Esc>`, `<CR>`, `<BS>`
/// and `<C-x>` name the keys that are not characters; in insert mode
/// characters are typed into the buffer the way the editor would.
fn run_with(vim: &mut Vim, buf: &mut TextBuffer, keys: &str) {
    let mut rest = keys;
    while let Some(c) = rest.chars().next() {
        let key = if c == '<' && rest.contains('>') && rest.len() > 2 {
            let end = rest.find('>').unwrap();
            let name = &rest[1..end];
            let key = match name {
                "Esc" => Some(Key::Esc),
                "CR" => Some(Key::Enter),
                "BS" => Some(Key::Backspace),
                _ if name.starts_with("C-") => Some(Key::Ctrl(name.chars().nth(2).unwrap())),
                _ => None,
            };
            match key {
                Some(key) => {
                    rest = &rest[end + 1..];
                    key
                }
                None => {
                    rest = &rest[1..];
                    Key::Char(c)
                }
            }
        } else {
            rest = &rest[c.len_utf8()..];
            Key::Char(c)
        };
        let out = vim.key(buf, key, &mut NoClipboard);
        if !out.handled {
            match key {
                Key::Char(c) => {
                    buf.insert_all(&c.to_string(), EditKind::Typing);
                }
                Key::Enter => {
                    buf.insert_all("\n", EditKind::Other);
                }
                Key::Backspace => {
                    buf.backspace();
                }
                _ => {}
            }
        }
    }
}

fn load(text: &str) -> TextBuffer {
    let at = text.find('|').expect("a cursor");
    let mut buf = TextBuffer::from_file(&text.replace('|', ""));
    buf.set_cursor(at, None);
    buf
}

fn show(vim: &Vim, buf: &TextBuffer) -> String {
    let mut out = buf.text().to_string();
    if vim.visual() {
        let sel = buf.selection();
        out.insert(sel.end, ']');
        out.insert(sel.start, '[');
    } else {
        out.insert(buf.head, '|');
    }
    out
}

fn run(text: &str, keys: &str) -> String {
    let mut vim = Vim::new();
    let mut buf = load(text);
    run_with(&mut vim, &mut buf, keys);
    show(&vim, &buf)
}

#[test]
fn huge_counts_finish() {
    let line = "x".repeat(1000);
    let mut vim = Vim::new();
    let mut buf = load(&format!("|{line}\nend"));
    run_with(&mut vim, &mut buf, "yy99999p");
    assert!(buf.text().len() <= super::MAX_REPEATED_BYTES + 2 * line.len());
    assert!(buf.text().ends_with("end"));

    let text = run("|a", "99999ib<Esc>");
    assert_eq!(text.len(), 99_999 + "|a".len());
}

#[test]
fn a_counted_search_wraps_around() {
    let text = "a|. x1 . x2 . x3";
    let once = run(text, "/x<CR>");
    assert_eq!(once, "a. |x1 . x2 . x3");
    assert_eq!(run(text, "/x<CR>99999n"), run(text, "/x<CR>"));
    assert_eq!(run(text, "/x<CR>99998n"), run(text, "/x<CR>nn"));
}

#[test]
fn a_command_is_one_undo_step_on_a_full_history() {
    let mut buf = load("|");
    for _ in 0..crate::text::MAX_UNDO_STEPS + 3 {
        let end = buf.len();
        buf.edit(end..end, "z", EditKind::Other);
    }
    let before = buf.text().to_owned();
    let mark = buf.undo_mark();
    buf.edit(0..0, "one", EditKind::Other);
    buf.edit(0..0, "two", EditKind::Other);
    buf.merge_undo_from(mark);
    assert!(buf.undo());
    assert_eq!(buf.text(), before);

    let mark = buf.undo_mark();
    buf.edit(0..0, "one", EditKind::Other);
    buf.discard_undo_above(mark);
    assert_eq!(buf.undo_mark(), mark);
}

#[test]
fn hjkl_stay_on_characters() {
    assert_eq!(run("|abc\nde", "l"), "a|bc\nde");
    assert_eq!(run("|abc\nde", "5l"), "ab|c\nde");
    assert_eq!(run("ab|c\nde", "j"), "abc\nd|e");
    assert_eq!(run("ab|c\nd\nxyz", "jj"), "abc\nd\nxy|z");
    assert_eq!(run("abc\nd|e", "kh"), "|abc\nde");
    assert_eq!(run("a|bc\n\nxyz", "$jj"), "abc\n\nxy|z");
}

#[test]
fn word_motions() {
    assert_eq!(run("|foo bar.baz", "w"), "foo |bar.baz");
    assert_eq!(run("|foo bar.baz", "ww"), "foo bar|.baz");
    assert_eq!(run("|foo bar.baz", "2W"), "foo bar.ba|z");
    assert_eq!(run("foo bar.ba|z", "b"), "foo bar.|baz");
    assert_eq!(run("foo bar.ba|z", "B"), "foo |bar.baz");
    assert_eq!(run("|foo bar", "e"), "fo|o bar");
    assert_eq!(run("fo|o bar", "e"), "foo ba|r");
    assert_eq!(run("foo b|ar", "ge"), "fo|o bar");
    assert_eq!(run("|foo\n\nbar", "w"), "foo\n|\nbar");
    assert_eq!(run("foo\n\n|bar", "b"), "foo\n|\nbar");
}

#[test]
fn line_and_document_motions() {
    assert_eq!(run("  a|bc", "0"), "|  abc");
    assert_eq!(run("  ab|c", "^"), "  |abc");
    assert_eq!(run("|abc", "$"), "ab|c");
    assert_eq!(run("|a\nb\n  c", "G"), "a\nb\n  |c");
    assert_eq!(run("a\nb\n  |c", "gg"), "|a\nb\n  c");
    assert_eq!(run("|a\nb\nc", "2G"), "a\n|b\nc");
    assert_eq!(run("|a\nb\nc", ":3<CR>"), "a\nb\n|c");
}

#[test]
fn find_and_repeat() {
    assert_eq!(run("|a,b,c,d", "f,"), "a|,b,c,d");
    assert_eq!(run("|a,b,c,d", "f,;"), "a,b|,c,d");
    assert_eq!(run("|a,b,c,d", "2f,"), "a,b|,c,d");
    assert_eq!(run("|a,b,c,d", "t,;"), "a,|b,c,d");
    assert_eq!(run("a,b,c,|d", "F,,"), "a,b,c|,d");
    assert_eq!(run("a,b,c,|d", "T,"), "a,b,c,|d");
    assert_eq!(run("a,b,c|,d", "Tb"), "a,b|,c,d");
}

#[test]
fn bracket_match_and_paragraphs() {
    assert_eq!(run("|f(a[1], b)", "%"), "f(a[1], b|)");
    assert_eq!(run("f(a[1], b|)", "%"), "f|(a[1], b)");
    assert_eq!(run("|a\nb\n\nc", "}"), "a\nb\n|\nc");
    assert_eq!(run("a\nb\n\n|c", "{"), "a\nb\n|\nc");
}

#[test]
fn delete_with_motions() {
    assert_eq!(run("|foo bar", "dw"), "|bar");
    assert_eq!(run("foo |bar\nbaz", "dw"), "foo| \nbaz");
    assert_eq!(run("|foo bar baz", "d2w"), "|baz");
    assert_eq!(run("|foo bar baz", "2dw"), "|baz");
    assert_eq!(run("foo b|ar", "d$"), "foo |b");
    assert_eq!(run("foo b|ar", "D"), "foo |b");
    assert_eq!(run("foo b|ar", "d0"), "|ar");
    assert_eq!(run("a|bcd", "x"), "a|cd");
    assert_eq!(run("abc|d", "x"), "ab|c");
    assert_eq!(run("a|bcd", "3x"), "|a");
    assert_eq!(run("ab|cd", "X"), "a|cd");
    assert_eq!(run("|a,b", "df,"), "|b");
    assert_eq!(run("|a,b", "dt,"), "|,b");
    assert_eq!(run("|", "x"), "|");
    assert_eq!(run("a\n|\nb", "D"), "a\n|\nb");
}

#[test]
fn delete_lines() {
    assert_eq!(run("a\n|b\nc", "dd"), "a\n|c");
    assert_eq!(run("a\nb\n|c", "dd"), "a\n|b");
    assert_eq!(run("|a", "dd"), "|");
    assert_eq!(run("|a\nb\nc", "2dd"), "|c");
    assert_eq!(run("|a\nb\nc", "dj"), "|c");
    assert_eq!(run("a\nb\n|c", "dk"), "|a");
    assert_eq!(run("a\n|b\nc", "dG"), "|a");
    assert_eq!(run("a\n|b\nc", "dgg"), "|c");
    assert_eq!(run("|a\nb\n\nc", "d}"), "|\nc");
}

#[test]
fn change_and_insert() {
    assert_eq!(run("|foo bar", "cwxy<Esc>"), "x|y bar");
    assert_eq!(run("foo |bar baz", "cexy<Esc>"), "foo x|y baz");
    assert_eq!(run("  |foo\nbar", "ccx<Esc>"), "  |x\nbar");
    assert_eq!(run("a|bc", "sx<Esc>"), "a|xc");
    assert_eq!(run("a|bc", "Cx<Esc>"), "a|x");
    assert_eq!(run("a|bc", "ix<Esc>"), "a|xbc");
    assert_eq!(run("a|bc", "ax<Esc>"), "ab|xc");
    assert_eq!(run("  a|bc", "Ix<Esc>"), "  |xabc");
    assert_eq!(run("a|bc", "Ax<Esc>"), "abc|x");
    assert_eq!(run("  a|bc\nd", "ox<Esc>"), "  abc\n  |x\nd");
    assert_eq!(run("  a|bc\nd", "Ox<Esc>"), "  |x\n  abc\nd");
    assert_eq!(run("|a", "3ix<Esc>"), "xx|xa");
    assert_eq!(run("|", "ihello<Esc>"), "hell|o");
}

#[test]
fn text_objects() {
    assert_eq!(run("foo b|ar baz", "diw"), "foo | baz");
    assert_eq!(run("foo b|ar baz", "daw"), "foo |baz");
    assert_eq!(run("foo ba|r", "daw"), "fo|o");
    assert_eq!(run("say \"he|llo\" now", "di\""), "say \"|\" now");
    assert_eq!(run("say \"he|llo\" now", "da\""), "say |now");
    assert_eq!(run("|say \"hello\"", "ci\"x<Esc>"), "say \"|x\"");
    assert_eq!(run("f(a, (b|), c)", "di("), "f(a, (|), c)");
    assert_eq!(run("f(a, (b|), c)", "da("), "f(a, |, c)");
    assert_eq!(run("f(a, (b), |c)", "dib"), "f(|)");
    assert_eq!(run("[[No|te]]", "ci[x<Esc>"), "[[|x]]");
    assert_eq!(run("a\n\nb|\nc\n\nd", "dip"), "a\n\n|\nd");
    assert_eq!(run("a\n\nb|\nc\n\nd", "dap"), "a\n\n|d");
}

#[test]
fn yank_and_put() {
    assert_eq!(run("|foo bar", "yiwwP"), "foo fo|obar");
    assert_eq!(run("|foo bar", "yiwwp"), "foo bfo|oar");
    assert_eq!(run("|a\nb", "yyp"), "a\n|a\nb");
    assert_eq!(run("a\n|b", "yyp"), "a\nb\n|b");
    assert_eq!(run("a\n|b", "yyP"), "a\n|b\nb");
    assert_eq!(run("|a\nb", "ddp"), "b\n|a");
    assert_eq!(run("|ab", "xp"), "b|a");
    assert_eq!(run("|a\nb", "yy2p"), "a\n|a\na\nb");
    assert_eq!(run("|a b", "\"ayiww\"byiw0\"ap\"bp"), "aa|b b");
    // A yank survives a delete in register 0.
    assert_eq!(run("|a b", "yiwwdiw\"0P"), "a|a ");
    // The black hole register keeps the unnamed one.
    assert_eq!(run("|a b", "yiww\"_diwP"), "a|a ");
}

#[test]
fn visual_modes() {
    assert_eq!(run("a|bcd", "vl"), "a[bc]d");
    assert_eq!(run("a|bcd", "vld"), "a|d");
    assert_eq!(run("ab|cd", "vhhd"), "|d");
    assert_eq!(run("a\n|b\nc", "Vd"), "a\n|c");
    assert_eq!(run("|a\nb\nc", "Vjd"), "|c");
    assert_eq!(run("|foo bar", "viwcx<Esc>"), "|x bar");
    assert_eq!(run("|foo bar", "veU"), "|FOO bar");
    assert_eq!(run("|foo bar", "wviwyP"), "foo ba|rbar");
    assert_eq!(run("|foo bar", "yiwwviwp"), "foo fo|o");
    assert_eq!(run("a|bcd", "vlo"), "a[bc]d");
    assert_eq!(run("a|bcd", "vloh"), "[abc]d");
    assert_eq!(run("a|bcd", "v<Esc>"), "a|bcd");
    assert_eq!(run("a|bc\nd", "vlrx"), "a|xx\nd");
    assert_eq!(run("a\n|b\nc", "Vj>"), "a\n\t|b\n\tc");
}

#[test]
fn a_mouse_selection_is_a_visual_one() {
    let mut vim = Vim::new();
    let mut buf = TextBuffer::from_file("hello world");
    buf.set_cursor(5, Some(0));
    run_with(&mut vim, &mut buf, "d");
    assert_eq!(show(&vim, &buf), "| world");
}

#[test]
fn replace_join_case_indent() {
    assert_eq!(run("a|bc", "rx"), "a|xc");
    assert_eq!(run("a|bcd", "2rx"), "ax|xd");
    assert_eq!(run("ab|c", "2rx"), "ab|c");
    assert_eq!(run("|a\n  b\nc", "J"), "a| b\nc");
    assert_eq!(run("|a\n  b\nc", "3J"), "a b| c");
    assert_eq!(run("|aBc", "~~"), "Ab|c");
    assert_eq!(run("|foo bar", "gUiw"), "|FOO bar");
    assert_eq!(run("FOO |BAR", "guu"), "|foo bar");
    assert_eq!(run("|a\nb", ">>"), "\t|a\nb");
    assert_eq!(run("|a\nb", ">j"), "\t|a\n\tb");
    assert_eq!(run("\t|a", "<<"), "|a");
    let mut vim = Vim::new();
    vim.indent = IndentStyle::Spaces;
    vim.tab_size = 2;
    let mut buf = load("|a");
    run_with(&mut vim, &mut buf, ">>");
    assert_eq!(show(&vim, &buf), "  |a");
}

#[test]
fn undo_takes_a_whole_command() {
    assert_eq!(run("|foo bar", "cwxyz<Esc>u"), "|foo bar");
    assert_eq!(run("|foo bar", "dwu"), "|foo bar");
    assert_eq!(run("|a\nb", "ox<Esc>u"), "|a\nb");
    assert_eq!(run("|foo bar", "dwu<C-r>"), "|bar");
    assert_eq!(run("|a b c", "dwdwuu"), "|a b c");
    assert_eq!(run("|a", "3ix<Esc>u"), "|a");
}

#[test]
fn counted_redo_keeps_each_step_separate() {
    // Two separate changes, both undone and redone, then one undo: only the
    // last redone step goes back.
    assert_eq!(run("|a b c", "dwdwuu2<C-r>u"), "|b c");
    assert_eq!(run("|a b c d", "dwdwdw3u3<C-r>u"), "|c d");
}

#[test]
fn dot_repeats_the_last_change() {
    assert_eq!(run("|a b c d", "dw."), "|c d");
    assert_eq!(run("|a b c", "cwx<Esc>w."), "x |x c");
    assert_eq!(run("|a\nb\nc", "dd."), "|c");
    assert_eq!(run("|a\nb", "A!<Esc>j."), "a!\nb|!");
    assert_eq!(run("|abc", "x.."), "|");
    assert_eq!(run("|a\nb", "ox<Esc>."), "a\nx\n|x\nb");
    // One undo step for one repeat.
    assert_eq!(run("|a b c", "cwx<Esc>w.u"), "x |b c");
    // A motion in between is not a change.
    assert_eq!(run("|a b c d", "dww."), "b |d");
}

#[test]
fn search() {
    assert_eq!(run("|one two one two", "/two<CR>"), "one |two one two");
    assert_eq!(run("|one two one two", "/two<CR>n"), "one two one |two");
    assert_eq!(run("|one two one two", "/two<CR>nn"), "one |two one two");
    assert_eq!(run("|one two one two", "/two<CR>nN"), "one |two one two");
    assert_eq!(run("one two one |two", "?one<CR>"), "one two |one two");
    assert_eq!(run("|one Two", "/two<CR>"), "one |Two");
    assert_eq!(run("|one two", "/Two<CR>"), "|one two");
    assert_eq!(run("|one two one", "*"), "one two |one");
    assert_eq!(run("one two |one", "#"), "|one two one");
    assert_eq!(run("|a b c", "d/c<CR>"), "|c");
    assert_eq!(run("|one two", "/tx<BS>wo<CR>"), "one |two");
    assert_eq!(run("|one two", "/two<Esc>x"), "|ne two");
    // An invalid pattern is searched for as it stands.
    assert_eq!(run("|a (b", "/(b<CR>"), "a |(b");
}

#[test]
fn escape_cancels_what_is_pending() {
    assert_eq!(run("|a b", "d<Esc>w"), "a |b");
    assert_eq!(run("|a b", "2<Esc>x"), "| b");
    assert_eq!(run("|abc", "dzx"), "|bc");
}

#[test]
fn views() {
    let mut vim = Vim::new();
    let mut buf = load("|a");
    let mut out = Outcome::default();
    for c in "zz".chars() {
        out = vim.key(&mut buf, Key::Char(c), &mut NoClipboard);
    }
    assert_eq!(out.view, Some(View::Center));
    assert!(!out.edited);
    let out = vim.key(&mut buf, Key::Char('x'), &mut NoClipboard);
    assert!(out.edited && out.handled);
    vim.key(&mut buf, Key::Char('i'), &mut NoClipboard);
    let out = vim.key(&mut buf, Key::Char('q'), &mut NoClipboard);
    assert!(!out.handled, "insert mode leaves typing to the editor");
    assert_eq!(vim.mode(), Mode::Insert);
}

#[test]
fn multibyte_text() {
    assert_eq!(run("|é日本 x", "x"), "|日本 x");
    assert_eq!(run("|é日本 x", "dw"), "|x");
    assert_eq!(run("|é日本 x", "$"), "é日本 |x");
    assert_eq!(run("é日|本", "ix<Esc>"), "é日|x本");
    assert_eq!(run("|äb", "~"), "Ä|b");
}

#[test]
fn combining_marks_stay_with_their_word() {
    assert_eq!(run("|cafe\u{301} x", "dw"), "|x");
    assert_eq!(run("|cafe\u{301} x", "w"), "cafe\u{301} |x");
    assert_eq!(run("cafe\u{301} |x", "b"), "|cafe\u{301} x");
    assert_eq!(run("|cafe\u{301} x", "e"), "caf|e\u{301} x");
    assert_eq!(run("|क्x y", "dw"), "|y");
}

#[test]
fn the_clipboard_registers() {
    struct Clip(String);
    impl Host for Clip {
        fn clipboard(&mut self) -> Option<String> {
            Some(self.0.clone())
        }
        fn set_clipboard(&mut self, text: &str) {
            self.0 = text.to_string();
        }
    }
    let mut clip = Clip("zz".to_string());
    let mut vim = Vim::new();
    let mut buf = load("|foo bar");
    for c in "\"+p".chars() {
        vim.key(&mut buf, Key::Char(c), &mut clip);
    }
    assert_eq!(show(&vim, &buf), "fz|zoo bar");
    for c in "\"+yy".chars() {
        vim.key(&mut buf, Key::Char(c), &mut clip);
    }
    assert_eq!(clip.0, "fzzoo bar\n");
}

#[test]
fn the_clipboard_normalizes_line_endings() {
    struct Clip(String);
    impl Host for Clip {
        fn clipboard(&mut self) -> Option<String> {
            Some(self.0.clone())
        }
        fn set_clipboard(&mut self, text: &str) {
            self.0 = text.to_string();
        }
    }
    let mut clip = Clip("a\r\nb".to_string());
    let mut vim = Vim::new();
    let mut buf = load("|x");
    for c in "\"+p".chars() {
        vim.key(&mut buf, Key::Char(c), &mut clip);
    }
    assert_eq!(show(&vim, &buf), "x|a\nb");
    assert!(!buf.text().contains('\r'));

    clip.0 = "c\rd".to_string();
    let mut vim = Vim::new();
    let mut buf = load("|x");
    for c in "\"+p".chars() {
        vim.key(&mut buf, Key::Char(c), &mut clip);
    }
    assert_eq!(show(&vim, &buf), "x|c\nd");
    assert!(!buf.text().contains('\r'));

    clip.0 = "e\r\n".to_string();
    let mut vim = Vim::new();
    let mut buf = load("|x\ny");
    for c in "\"+p".chars() {
        vim.key(&mut buf, Key::Char(c), &mut clip);
    }
    assert_eq!(show(&vim, &buf), "x\n|e\ny");
    assert!(!buf.text().contains('\r'));
}

#[test]
fn moving_in_insert_mode_starts_a_new_insertion() {
    let mut vim = Vim::new();
    let mut buf = load("|one\ntwo\nthree");
    run_with(&mut vim, &mut buf, "3ia");
    // The editor moves the caret itself, as an arrow key or a click does.
    buf.set_cursor(buf.text().len(), None);
    run_with(&mut vim, &mut buf, "b<Esc>");
    assert_eq!(buf.text(), "aone\ntwo\nthreeb");
    buf.set_cursor(0, None);
    run_with(&mut vim, &mut buf, ".");
    assert_eq!(buf.text(), "baone\ntwo\nthreeb");
}

#[test]
fn a_caret_moved_after_typing_repeats_nothing() {
    let mut vim = Vim::new();
    let mut buf = load("|one\ntwo");
    run_with(&mut vim, &mut buf, "3ia");
    buf.set_cursor(5, None);
    run_with(&mut vim, &mut buf, "<Esc>");
    assert_eq!(buf.text(), "aone\ntwo");
}

#[test]
fn repeat_insert_keeps_auto_paired_closers() {
    let mut vim = Vim::new();
    let mut buf = load("|\n");
    let mut host = NoClipboard;
    let _ = vim.key(&mut buf, Key::Char('i'), &mut host);
    assert_eq!(
        buf.type_pair('(', crate::text::Pairing::default()),
        crate::text::TypedOutcome::Changed
    );
    assert!(buf.insert_all("x", EditKind::Typing));
    for key in [Key::Esc, Key::Char('j'), Key::Char('.')] {
        let outcome = vim.key(&mut buf, key, &mut host);
        assert!(outcome.handled, "{key:?}");
    }
    assert_eq!(buf.text(), "(x)\n(x)");
}
