//! The editor's copy of the lines of a note, and which of them the last edit
//! replaced, so that derived state is only redone there.

/// Lines `first..old_end` became lines `first..new_end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Splice {
    pub first: usize,
    pub old_end: usize,
    pub new_end: usize,
}

impl Splice {
    /// One splice that covers `self` and then `next`.
    #[must_use]
    pub(crate) fn then(self, next: Self) -> Self {
        // The end of both changes, in the lines between them.
        let between = self.new_end.max(next.old_end);
        Self {
            first: self.first.min(next.first),
            old_end: between
                .saturating_add(self.old_end)
                .saturating_sub(self.new_end),
            new_end: between
                .saturating_add(next.new_end)
                .saturating_sub(next.old_end),
        }
    }

    /// Where the unchanged line `line` of the old text is now.
    #[must_use]
    pub(crate) const fn moved(self, line: usize) -> usize {
        if line < self.old_end {
            line
        } else {
            line.saturating_add(self.new_end)
                .saturating_sub(self.old_end)
        }
    }
}

/// A text split at `\n`, updated in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lines {
    text: String,
    starts: Vec<usize>,
}

impl Default for Lines {
    fn default() -> Self {
        Self::new("")
    }
}

impl Lines {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            starts: std::iter::once(0)
                .chain(text.match_indices('\n').map(|(at, _)| at + 1))
                .collect(),
        }
    }

    /// How many lines there are, never zero.
    pub(crate) const fn len(&self) -> usize {
        self.starts.len()
    }

    /// Line `index` without its `\n`, or nothing past the end.
    pub(crate) fn get(&self, index: usize) -> &str {
        let Some(&start) = self.starts.get(index) else {
            return "";
        };
        let end = self
            .starts
            .get(index + 1)
            .map_or(self.text.len(), |next| next - 1);
        self.text.get(start..end).unwrap_or_default()
    }

    /// The lines `range`, joined.
    pub(crate) fn join(&self, range: std::ops::Range<usize>) -> String {
        if range.is_empty() {
            return String::new();
        }
        let start = self.starts.get(range.start).copied();
        let end = self
            .starts
            .get(range.end)
            .map_or(self.text.len(), |next| next - 1);
        start
            .and_then(|start| self.text.get(start..end))
            .unwrap_or_default()
            .to_owned()
    }

    /// Takes over `text` and returns the lines that differ, if any.
    pub(crate) fn update(&mut self, text: &str) -> Option<Splice> {
        if self.text == text {
            return None;
        }
        let (old, new) = (self.text.as_bytes(), text.as_bytes());
        let prefix = common_prefix(old, new);
        let suffix = common_suffix(
            old.get(prefix..).unwrap_or_default(),
            new.get(prefix..).unwrap_or_default(),
        );
        let line_of = |starts: &[usize], at: usize| {
            starts
                .partition_point(|start| *start <= at)
                .saturating_sub(1)
        };
        let first = line_of(&self.starts, prefix);
        let old_end = line_of(&self.starts, old.len() - suffix) + 1;
        let tail = new.len() - suffix;
        let changed_start = self.starts.get(first).copied().unwrap_or_default();
        let inside: Vec<usize> = text
            .get(changed_start..)
            .unwrap_or_default()
            .match_indices('\n')
            .map(|(at, _)| changed_start + at + 1)
            .take_while(|start| *start <= tail)
            .collect();
        let new_end = first + 1 + inside.len();
        let (shift_from, shift_to) = (old.len(), new.len());
        for start in self.starts.iter_mut().skip(old_end) {
            *start = *start + shift_to - shift_from;
        }
        self.starts.splice(first + 1..old_end, inside);
        self.text.clear();
        self.text.push_str(text);
        Some(Splice {
            first,
            old_end,
            new_end,
        })
    }
}

const CHUNK: usize = 256;

pub(crate) fn common_prefix(old: &[u8], new: &[u8]) -> usize {
    let whole = old
        .as_chunks::<CHUNK>()
        .0
        .iter()
        .zip(new.as_chunks::<CHUNK>().0)
        .take_while(|(a, b)| a == b)
        .count()
        * CHUNK;
    whole
        + old
            .iter()
            .zip(new)
            .skip(whole)
            .take_while(|(a, b)| a == b)
            .count()
}

pub(crate) fn common_suffix(old: &[u8], new: &[u8]) -> usize {
    let whole = old
        .as_rchunks::<CHUNK>()
        .1
        .iter()
        .rev()
        .zip(new.as_rchunks::<CHUNK>().1.iter().rev())
        .take_while(|(a, b)| a == b)
        .count()
        * CHUNK;
    whole
        + old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .skip(whole)
            .take_while(|(a, b)| a == b)
            .count()
}

#[cfg(test)]
mod tests {
    use super::{Lines, Splice};

    #[test]
    fn an_update_matches_splitting_the_text_again() {
        let texts = [
            "",
            "a",
            "a\n",
            "a\nb\nc",
            "a\nbb\nc",
            "a\nc",
            "\n\n",
            "a\r\nb\r\n",
            "é\nè",
            "x\na\nb\nc",
        ];
        for old in texts {
            for new in texts {
                let mut lines = Lines::new(old);
                let change = lines.update(new);
                assert_eq!(change.is_none(), old == new);
                let split: Vec<&str> = new.split('\n').collect();
                let kept: Vec<&str> = (0..lines.len()).map(|line| lines.get(line)).collect();
                assert_eq!(kept, split, "{old:?} -> {new:?}");
                let Some(Splice {
                    first,
                    old_end,
                    new_end,
                }) = change
                else {
                    continue;
                };
                let mut spliced: Vec<&str> = old.split('\n').collect();
                spliced.splice(
                    first..old_end,
                    split.iter().copied().take(new_end).skip(first),
                );
                assert_eq!(spliced, split, "{old:?} -> {new:?}");
            }
        }
    }

    #[test]
    fn two_splices_cover_both_changes() {
        let grow = Splice {
            first: 2,
            old_end: 3,
            new_end: 6,
        };
        let below = Splice {
            first: 8,
            old_end: 9,
            new_end: 9,
        };
        assert_eq!(
            grow.then(below),
            Splice {
                first: 2,
                old_end: 6,
                new_end: 9
            }
        );
    }
}
