//! Writing aids computed from the active note: word and character counts,
//! reading time, and the paragraph around the caret.
//!
//! Everything here is pure text processing over the note body (frontmatter
//! excluded) so the status bar and focus mode can be tested without a window.

use std::ops::Range;

use crate::frontmatter::split_document;

/// Reading speed used for the reading-time estimate, in words per minute.
pub const READING_WORDS_PER_MINUTE: usize = 200;

/// Counts and estimated reading time for a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextStatistics {
    /// Words in the note body.
    pub words: usize,
    /// Unicode scalar values in the note body, whitespace included.
    pub characters: usize,
    /// Whole minutes to read the note at [`READING_WORDS_PER_MINUTE`].
    pub reading_minutes: u32,
}

/// Computes the statistics a status bar shows for `text`.
///
/// YAML frontmatter is not counted: the numbers describe the note the reader
/// sees. A word is a run of Unicode alphanumeric characters; apostrophes and
/// hyphens between them keep one word together (`don't`, `well-known`).
#[must_use]
pub fn statistics(text: &str) -> TextStatistics {
    let body = split_document(text).body;
    // Most notes are ASCII; counting bytes there skips UTF-8 decoding and the
    // Unicode tables on every keystroke.
    let (words, characters) = count_words_ascii(body).map_or_else(
        || (count_words(body), body.chars().count()),
        |words| (words, body.len()),
    );
    let reading_minutes =
        u32::try_from(words.div_ceil(READING_WORDS_PER_MINUTE)).unwrap_or(u32::MAX);
    TextStatistics {
        words,
        characters,
        reading_minutes,
    }
}

/// Counts words in ASCII text, where a character is a byte. Returns `None`
/// when the text holds a non-ASCII byte.
fn count_words_ascii(text: &str) -> Option<usize> {
    let mut words = 0_usize;
    let mut in_word = false;
    for byte in text.bytes() {
        if !byte.is_ascii() {
            return None;
        }
        if byte.is_ascii_alphanumeric() {
            if !in_word {
                words = words.saturating_add(1);
                in_word = true;
            }
        } else if !(in_word && (byte == b'\'' || byte == b'-')) {
            in_word = false;
        }
    }
    Some(words)
}

/// Counts words as runs of Unicode alphanumeric characters.
fn count_words(text: &str) -> usize {
    let mut words = 0_usize;
    let mut in_word = false;
    for character in text.chars() {
        if character.is_alphanumeric() {
            if !in_word {
                words = words.saturating_add(1);
                in_word = true;
            }
        } else if !(in_word && is_word_joiner(character)) {
            in_word = false;
        }
    }
    words
}

/// Whether `character` may sit inside a word, as in `don't` or `well-known`.
const fn is_word_joiner(character: char) -> bool {
    matches!(character, '\'' | '\u{2019}' | '-')
}

/// Returns the zero-based, half-open line range of the paragraph holding
/// `line`.
///
/// A paragraph is a run of non-blank lines; blank lines separate paragraphs.
/// When `line` itself is blank the range covers only that line, so focus mode
/// keeps the caret's empty line bright and dims the paragraphs around it. A
/// line past the end of `text` is clamped to the last line.
#[must_use]
pub fn paragraph_lines(text: &str, line: usize) -> Range<usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len().saturating_sub(1);
    let line = line.min(last);
    let blank = |index: usize| {
        lines
            .get(index)
            .is_none_or(|candidate| candidate.trim().is_empty())
    };
    if blank(line) {
        return line..line.saturating_add(1);
    }
    let mut start = line;
    while start > 0 && !blank(start.saturating_sub(1)) {
        start = start.saturating_sub(1);
    }
    let mut end = line.saturating_add(1);
    while end < lines.len() && !blank(end) {
        end = end.saturating_add(1);
    }
    start..end
}

#[cfg(test)]
mod tests {
    use super::{READING_WORDS_PER_MINUTE, paragraph_lines, statistics};

    #[test]
    fn empty_and_whitespace_notes_have_no_reading_time() {
        let empty = statistics("");
        assert_eq!(empty.words, 0);
        assert_eq!(empty.characters, 0);
        assert_eq!(empty.reading_minutes, 0);

        let blank = statistics("   \n\n");
        assert_eq!(blank.words, 0);
        assert_eq!(blank.characters, 5);
        assert_eq!(blank.reading_minutes, 0);
    }

    #[test]
    fn frontmatter_is_excluded_from_counts() {
        let note = "---\ntitle: Ignored words here\n---\nHello, world!\n";
        let stats = statistics(note);
        assert_eq!(stats.words, 2);
        assert_eq!(stats.characters, "Hello, world!\n".chars().count());
        assert_eq!(stats.reading_minutes, 1);
    }

    #[test]
    fn words_keep_apostrophes_and_hyphens_and_split_on_punctuation() {
        let stats = statistics("don't well-known — two/three 42 café");
        // don't, well-known, two, three, 42, café
        assert_eq!(stats.words, 6);
        assert_eq!(
            stats.characters,
            "don't well-known — two/three 42 café".chars().count()
        );
    }

    #[test]
    fn ascii_and_unicode_paths_agree() {
        for text in [
            "",
            "plain ascii words and 123 numbers",
            "don't well-known -dash- 'quoted' a--b",
            "---\ntitle: x\n---\nbody words",
        ] {
            let body = crate::frontmatter::split_document(text).body;
            assert!(body.is_ascii());
            let ascii = super::count_words_ascii(body).expect("ascii text");
            let unicode = super::count_words(body);
            assert_eq!(ascii, unicode, "{text:?}");
        }
    }

    #[test]
    fn reading_time_rounds_up_to_whole_minutes() {
        let one = statistics("word");
        assert_eq!(one.reading_minutes, 1);
        let exact = "w ".repeat(READING_WORDS_PER_MINUTE);
        assert_eq!(statistics(&exact).reading_minutes, 1);
        let one_over = "w ".repeat(READING_WORDS_PER_MINUTE + 1);
        assert_eq!(statistics(&one_over).reading_minutes, 2);
        let double = "w ".repeat(READING_WORDS_PER_MINUTE * 2);
        assert_eq!(statistics(&double).reading_minutes, 2);
    }

    #[test]
    fn paragraph_lines_follow_blank_line_boundaries() {
        let text = "first para\nsecond line\n\nthird para\nstill third\n\nlast";
        assert_eq!(paragraph_lines(text, 0), 0..2);
        assert_eq!(paragraph_lines(text, 1), 0..2);
        assert_eq!(paragraph_lines(text, 2), 2..3);
        assert_eq!(paragraph_lines(text, 3), 3..5);
        assert_eq!(paragraph_lines(text, 5), 5..6);
        assert_eq!(paragraph_lines(text, 6), 6..7);
        // Past the end clamps to the last line.
        assert_eq!(paragraph_lines(text, 99), 6..7);
    }

    #[test]
    fn paragraph_lines_handles_empty_and_single_line_text() {
        assert_eq!(paragraph_lines("", 0), 0..1);
        assert_eq!(paragraph_lines("only line", 0), 0..1);
        assert_eq!(paragraph_lines("  \nword", 0), 0..1);
        assert_eq!(paragraph_lines("word\n  ", 1), 1..2);
    }
}
