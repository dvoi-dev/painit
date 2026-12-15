//! Auto-pairing of brackets, quotes and Markdown markers while typing.
//!
//! The rules are the ones observed in Obsidian and recorded by Scoria's
//! probes: a bracket closes when the character ahead is whitespace, the end of
//! the line or a closing bracket; a quote or Markdown marker needs that and
//! whitespace or the start of the text behind. No context suppresses pairing.
//! Stepping over a closer is provenance-tracked: only a closer the editor
//! itself planted is skipped, which is the buffer's bookkeeping rather than
//! this module's.

use std::ops::Range;

use crate::text::buffer::prev_grapheme_boundary;

/// Obsidian's two `app.json` auto-pair toggles. Both default to enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pairing {
    /// `autoPairBrackets`: `(`, `[`, `{`, `"` and `'`.
    pub brackets: bool,
    /// `autoPairMarkdown`: the backtick, `*` and `_`, plus the four
    /// characters that only ever wrap.
    pub markdown: bool,
}

impl Default for Pairing {
    fn default() -> Self {
        Self {
            brackets: true,
            markdown: true,
        }
    }
}

impl Pairing {
    /// Both toggles off, as for fields that are not the note editor.
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            brackets: false,
            markdown: false,
        }
    }
}

/// Whether a closer ahead of the cursor was planted by auto-pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloserOrigin {
    /// The editor inserted the closer and the cursor has not left its line.
    Planted,
    /// Anything else, including a closer typed or pasted by the user.
    NotPlanted,
}

/// What a typed pair character does at one selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Nothing special: write the character the way any other key writes one,
    /// replacing whatever is selected.
    Insert,
    /// Write the character and this closer, leaving the cursor between them.
    Close(char),
    /// Write nothing and step over the closer already ahead of the cursor.
    Skip,
    /// Put these either side of the selection, which survives over the text
    /// between them.
    Wrap(char, char),
}

/// What a typed character did to the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypedOutcome {
    /// Pairing did not handle the character; insert it the ordinary way.
    Unhandled,
    /// The text changed; undo and change events apply.
    Changed,
    /// Only the caret moved over an existing closer; no text changed.
    Moved,
}

/// Which toggle owns a pair character, and where it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `(`, `[`, `{`: these close unless something other than whitespace,
    /// the end of the line or a closing bracket follows.
    Bracket,
    /// `"` and `'`: the bracket toggle owns them, but they close where the
    /// Markdown markers do.
    Quote,
    /// The backtick, `*` and `_`.
    Marker,
    /// `~`, `=`, `$` and `%`, which close in no position under either toggle
    /// and only ever wrap a selection.
    WrapOnly,
}

impl Kind {
    const fn enabled(self, pairing: Pairing) -> bool {
        match self {
            Self::Bracket | Self::Quote => pairing.brackets,
            Self::Marker | Self::WrapOnly => pairing.markdown,
        }
    }
}

/// The closer `open` brings with it. `<` is absent on purpose: it replaces a
/// selection rather than wrapping it.
const fn pair(open: char) -> Option<(char, Kind)> {
    Some(match open {
        '(' => (')', Kind::Bracket),
        '[' => (']', Kind::Bracket),
        '{' => ('}', Kind::Bracket),
        '"' => ('"', Kind::Quote),
        '\'' => ('\'', Kind::Quote),
        '`' => ('`', Kind::Marker),
        '*' => ('*', Kind::Marker),
        '_' => ('_', Kind::Marker),
        '~' => ('~', Kind::WrapOnly),
        '=' => ('=', Kind::WrapOnly),
        '$' => ('$', Kind::WrapOnly),
        '%' => ('%', Kind::WrapOnly),
        _ => return None,
    })
}

/// The kind of pair a closing character ends, for the skip-over.
const fn closer_kind(close: char) -> Option<Kind> {
    Some(match close {
        ')' | ']' | '}' => Kind::Bracket,
        '"' | '\'' => Kind::Quote,
        '`' | '*' | '_' => Kind::Marker,
        _ => return None,
    })
}

/// What typing `typed` over `sel` does. `sel` is a byte range into `text`,
/// empty for a bare cursor.
#[must_use]
pub fn act(
    text: &str,
    sel: Range<usize>,
    typed: char,
    pairing: Pairing,
    origin: CloserOrigin,
) -> Act {
    if !sel.is_empty() {
        return match pair(typed) {
            Some((close, kind)) if kind.enabled(pairing) => Act::Wrap(typed, close),
            _ => Act::Insert,
        };
    }
    let at = sel.start;
    let next = text.get(at..).and_then(|rest| rest.chars().next());
    if origin == CloserOrigin::Planted
        && next == Some(typed)
        && let Some(kind) = closer_kind(typed)
        && kind.enabled(pairing)
    {
        return Act::Skip;
    }
    let Some((close, kind)) = pair(typed) else {
        return Act::Insert;
    };
    if !kind.enabled(pairing) {
        return Act::Insert;
    }
    if closes(text, at, kind) {
        Act::Close(close)
    } else {
        Act::Insert
    }
}

/// Whether a pair of `kind` closes at `at`.
fn closes(text: &str, at: usize, kind: Kind) -> bool {
    let next = text.get(at..).and_then(|rest| rest.chars().next());
    let ahead_clear = next.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}'));
    match kind {
        Kind::Bracket => ahead_clear,
        Kind::Quote | Kind::Marker => {
            let prev = text.get(..at).and_then(|before| before.chars().next_back());
            ahead_clear && prev.is_none_or(char::is_whitespace)
        }
        Kind::WrapOnly => false,
    }
}

/// What a Backspace at `at` deletes: an empty pair either side of the cursor
/// goes whole, anything else loses one grapheme cluster. The pair need not be
/// one the editor inserted.
#[must_use]
pub fn backspace_range(text: &str, at: usize, pairing: Pairing) -> Range<usize> {
    let start = prev_grapheme_boundary(text, at);
    if start == at {
        return at..at;
    }
    let Some((close, kind)) = text.get(start..at).and_then(lone_char).and_then(pair) else {
        return start..at;
    };
    // Wrap-only characters never plant a closer, so there is no pair of
    // theirs to take away.
    if kind == Kind::WrapOnly || !kind.enabled(pairing) {
        return start..at;
    }
    match text.get(at..).and_then(|rest| rest.chars().next()) {
        Some(c) if c == close => start..at.saturating_add(c.len_utf8()),
        _ => start..at,
    }
}

/// The one character a cluster is made of, if it is made of one: an opener
/// carrying a combining mark is its own cluster and no half of a pair.
fn lone_char(cluster: &str) -> Option<char> {
    let mut chars = cluster.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index ranges they just asserted on their own fixtures"
)]
mod tests {
    use super::*;

    fn act_at(text: &str, at: usize, typed: char) -> Act {
        act(
            text,
            at..at,
            typed,
            Pairing::default(),
            CloserOrigin::NotPlanted,
        )
    }

    fn act_planted(text: &str, at: usize, typed: char) -> Act {
        act(
            text,
            at..at,
            typed,
            Pairing::default(),
            CloserOrigin::Planted,
        )
    }

    #[test]
    fn brackets_close_on_the_character_ahead() {
        for open in ['(', '[', '{'] {
            let close = pair(open).unwrap().0;
            assert_eq!(act_at("word", 0, open), Act::Insert, "|word {open}");
            assert_eq!(act_at("dont", 3, open), Act::Insert, "don|t {open}");
            assert_eq!(act_at("word", 4, open), Act::Close(close), "word| {open}");
            assert_eq!(act_at("say ", 4, open), Act::Close(close), "say | {open}");
            assert_eq!(
                act_at("say  word", 4, open),
                Act::Close(close),
                "say | word"
            );
            assert_eq!(act_at("say .", 4, open), Act::Insert, "say |. {open}");
            assert_eq!(act_at("say.", 4, open), Act::Close(close), "say.| {open}");
            assert_eq!(act_at("()", 1, open), Act::Close(close), "(|) {open}");
            assert_eq!(act_at("a\nb", 1, open), Act::Close(close), "a|\nb {open}");
        }
        assert_eq!(act_at("para text here", 4, '('), Act::Close(')'));
        assert_eq!(act_at("x = 1", 3, '('), Act::Close(')'));
    }

    #[test]
    fn quotes_and_markers_need_space_on_both_sides() {
        for open in ['"', '\'', '`', '*', '_'] {
            assert_eq!(act_at("word", 0, open), Act::Insert, "|word {open}");
            assert_eq!(act_at("dont", 3, open), Act::Insert, "don|t {open}");
            assert_eq!(act_at("word", 4, open), Act::Insert, "word| {open}");
            assert_eq!(act_at("say ", 4, open), Act::Close(open), "say | {open}");
            assert_eq!(act_at("say  word", 4, open), Act::Close(open), "say | word");
            assert_eq!(act_at("say .", 4, open), Act::Insert, "say |. {open}");
            assert_eq!(act_at("say.", 4, open), Act::Insert, "say.| {open}");
            assert_eq!(act_at("()", 1, open), Act::Insert, "(|) {open}");
            assert_eq!(act_at("\tx ", 3, open), Act::Close(open), "\\tx | {open}");
        }
        assert_eq!(act_at("para text here", 4, '*'), Act::Insert);
        assert_eq!(act_at("x = 1", 3, '*'), Act::Insert);
        assert_eq!(act_at("", 0, '*'), Act::Close('*'));
        assert_eq!(act_at("x `say `", 7, '('), Act::Insert);
        assert_eq!(act_at("x `say `", 7, '*'), Act::Insert);
    }

    #[test]
    fn four_characters_never_close() {
        for c in ['~', '=', '$', '%', '<'] {
            assert_eq!(act_at("", 0, c), Act::Insert, "{c} on an empty line");
            assert_eq!(act_at("say ", 4, c), Act::Insert, "say |{c}");
        }
    }

    #[test]
    fn a_closer_skips_only_the_one_the_editor_planted() {
        for (open, close) in [
            ('(', ')'),
            ('[', ']'),
            ('{', '}'),
            ('"', '"'),
            ('\'', '\''),
            ('`', '`'),
            ('*', '*'),
            ('_', '_'),
        ] {
            let pair: String = [open, close].iter().collect();
            assert_eq!(act_planted(&pair, 1, close), Act::Skip, "{pair}");
            let planted = format!("x{close}");
            assert_eq!(act_at(&planted, 1, close), Act::Insert, "x|{close}");
        }
        assert_eq!(act_planted("()", 1, '('), Act::Close(')'));
        assert_eq!(act_planted("[[]]", 2, '['), Act::Close(']'));
        assert_eq!(act_at("~~", 1, '~'), Act::Insert);
    }

    #[test]
    fn every_pair_character_wraps_a_selection_except_the_angle_bracket() {
        for (open, close) in [
            ('(', ')'),
            ('[', ']'),
            ('{', '}'),
            ('"', '"'),
            ('\'', '\''),
            ('`', '`'),
            ('*', '*'),
            ('_', '_'),
            ('~', '~'),
            ('=', '='),
            ('$', '$'),
            ('%', '%'),
        ] {
            let got = act(
                "alpha beta",
                0..5,
                open,
                Pairing::default(),
                CloserOrigin::NotPlanted,
            );
            assert_eq!(got, Act::Wrap(open, close), "wrapping with {open}");
        }
        assert_eq!(
            act(
                "alpha beta",
                0..5,
                '<',
                Pairing::default(),
                CloserOrigin::NotPlanted
            ),
            Act::Insert
        );
    }

    #[test]
    fn each_toggle_owns_its_own_characters() {
        let brackets = Pairing {
            brackets: true,
            markdown: false,
        };
        let markdown = Pairing {
            brackets: false,
            markdown: true,
        };
        let off = Pairing::disabled();
        assert_eq!(
            act("say ", 4..4, '(', brackets, CloserOrigin::NotPlanted),
            Act::Close(')')
        );
        assert_eq!(
            act("say ", 4..4, '*', brackets, CloserOrigin::NotPlanted),
            Act::Insert
        );
        assert_eq!(
            act("say ", 4..4, '(', markdown, CloserOrigin::NotPlanted),
            Act::Insert
        );
        assert_eq!(
            act("say ", 4..4, '*', markdown, CloserOrigin::NotPlanted),
            Act::Close('*')
        );
        for c in ['(', '[', '{', '"', '\'', '`', '*', '_'] {
            assert_eq!(
                act("say ", 4..4, c, off, CloserOrigin::NotPlanted),
                Act::Insert,
                "{c} with both off"
            );
            assert_eq!(
                act("a b", 0..1, c, off, CloserOrigin::NotPlanted),
                Act::Insert,
                "{c} wrap with both off"
            );
        }
        assert_eq!(
            act("()", 1..1, ')', off, CloserOrigin::Planted),
            Act::Insert
        );
        assert_eq!(
            act("\"\"", 1..1, '"', off, CloserOrigin::Planted),
            Act::Insert
        );
    }

    #[test]
    fn backspace_takes_an_empty_pair_whole() {
        let opts = Pairing::default();
        assert_eq!(backspace_range("()", 1, opts), 0..2);
        assert_eq!(backspace_range("**", 1, opts), 0..2);
        assert_eq!(backspace_range("[]", 1, opts), 0..2);
        assert_eq!(backspace_range("(x)", 1, opts), 0..1);
        assert_eq!(backspace_range("plain", 3, opts), 2..3);
        assert_eq!(backspace_range("ab", 0, opts), 0..0);
        assert_eq!(backspace_range("é", 2, opts), 0..2);
    }

    #[test]
    fn backspace_takes_a_grapheme_cluster_whole() {
        let opts = Pairing::default();
        assert_eq!(backspace_range("cafe\u{301}", 6, opts), 3..6);
        assert_eq!(backspace_range("\u{1f1eb}\u{1f1f7}", 8, opts), 0..8);
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";
        assert_eq!(backspace_range(family, family.len(), opts), 0..family.len());
        assert_eq!(backspace_range("(\u{301})", 3, opts), 0..3);
    }

    #[test]
    fn backspace_leaves_pairs_alone_when_their_toggle_is_off() {
        let off = Pairing::disabled();
        assert_eq!(backspace_range("()", 1, off), 0..1);
        assert_eq!(backspace_range("**", 1, off), 0..1);
        assert_eq!(backspace_range("~~", 1, Pairing::default()), 0..1);
    }
}
