//! The buffer: the text, its line index, the selections over it and the
//! undo history.
//!
//! Adapted from Scoria (MIT, (c) 2026 ragtux).
//!
//! There is one method per thing the editor's keys do to them.
//! The editor view owns a [`TextBuffer`] and adds the window work around it
//! (shaping, scrolling, decorations, the find panel). Everything that
//! decides *bytes* lives here, so a save round trip can drive the same code
//! the keys do.
//!
//! [`TextBuffer`] holds `\n` line endings; a file's own ending and byte order
//! mark are remembered at load and restored by [`TextBuffer::file_contents`],
//! so a save changes nothing but the edited bytes.

use crate::markdown::HighlightColor;
use crate::text::format;
use crate::text::lists::{self, SmartLists};
use crate::text::pair::{self, Act, CloserOrigin, Pairing, TypedOutcome};
use crate::text::plan::{IndentDirection, IndentSettings, indent_plan, newline_plan, shifted};
use crate::text::table;
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_segmentation::GraphemeCursor;

/// Typing or deleting within this of the previous step of the same kind
/// joins its undo group.
const UNDO_GROUP: Duration = Duration::from_millis(500);

/// Most undo steps one buffer keeps.
pub const MAX_UNDO_STEPS: usize = 256;

/// How long lining up two versions of a note may take before the rest counts
/// as one change.
const MAX_LINE_DIFF_TIME: std::time::Duration = std::time::Duration::from_millis(100);

/// Most bytes the undo and redo stacks keep each.
pub const MAX_UNDO_BYTES: usize = 8 * 1024 * 1024;

/// A position in the text: zero-based line and byte offset within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    /// Zero-based line number.
    pub line: usize,
    /// Byte offset within the line.
    pub col: usize,
}

/// One selection: `head` is the moving end (the cursor), `anchor` the fixed
/// one; equal when nothing is selected.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sel {
    /// The fixed end of the selection.
    pub anchor: usize,
    /// The moving end of the selection; the cursor.
    pub head: usize,
    /// Preferred x when moving between rows, in pixels. The buffer only
    /// carries it; the view measures and uses it.
    pub goal: Option<f32>,
}

impl Sel {
    /// A collapsed selection (a caret) at `offset`.
    #[must_use]
    pub const fn at(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
            goal: None,
        }
    }

    /// The bytes between the anchor and the head, in text order.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.head.min(self.anchor)..self.head.max(self.anchor)
    }

    /// Whether nothing is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.head == self.anchor
    }
}

/// Every selection in buffer order, and which one is the primary (the one
/// the find panel, IME and scrolling follow).
#[derive(Debug, Clone, PartialEq)]
pub struct Cursors {
    /// The selections, disjoint and in buffer order.
    pub sels: Vec<Sel>,
    /// Index into [`Cursors::sels`] of the primary selection.
    pub primary: usize,
}

impl Cursors {
    /// One cursor at `offset`, nothing selected.
    #[must_use]
    pub fn at(offset: usize) -> Self {
        Self {
            sels: vec![Sel::at(offset)],
            primary: 0,
        }
    }

    /// The selections' ends, for comparing where one step ended and the
    /// next began without regard to goal x.
    #[must_use]
    pub fn positions(&self) -> Vec<(usize, usize)> {
        self.sels.iter().map(|sel| (sel.anchor, sel.head)).collect()
    }
}

/// What kind of step an edit is, for grouping the undo history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    /// Typed characters, which join a run of typing.
    Typing,
    /// Backspace, which joins a run of deleting backwards.
    Backspace,
    /// Delete, which joins a run of deleting forwards.
    Delete,
    /// Anything else, which stands as its own undo step.
    Other,
}

/// One replacement: `old` at `at` became `new`.
#[derive(Debug, Clone)]
struct Edit {
    at: usize,
    old: String,
    new: String,
}

/// Edits undone and redone together, with the selections either side.
#[derive(Debug, Clone)]
struct Group {
    edits: Vec<Edit>,
    before: Cursors,
    after: Cursors,
    kind: EditKind,
    at: Instant,
}

#[derive(Debug, Default)]
struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// Steps evicted from the front of `undo`, so an [`UndoMark`] stays valid
    /// once the stack is full.
    evicted: usize,
}

impl History {
    fn trim_undo(&mut self) {
        let before = self.undo.len();
        trim_stack(&mut self.undo);
        self.evicted += before - self.undo.len();
    }

    /// Where `mark` is on the stack now.
    const fn position(&self, mark: UndoMark) -> usize {
        mark.0.saturating_sub(self.evicted)
    }
}

/// A place in the undo history, taken with [`TextBuffer::undo_mark`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UndoMark(usize);

/// An exported undo/redo history, for callers that keep one per note while
/// a single editor widget is shared.
#[derive(Debug, Clone, Default)]
pub struct TextHistory {
    undo: Vec<Group>,
    redo: Vec<Group>,
}

impl TextHistory {
    /// Whether both stacks are empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.undo.is_empty() && self.redo.is_empty()
    }

    /// How many steps are on the undo stack.
    #[must_use]
    pub const fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// How many steps are on the redo stack.
    #[must_use]
    pub const fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Bytes retained by the undo stack, for bounding a per-note cache.
    #[must_use]
    pub fn undo_bytes(&self) -> usize {
        self.undo
            .iter()
            .map(Group::byte_len)
            .fold(0, usize::saturating_add)
    }

    /// Bytes retained by the redo stack.
    #[must_use]
    pub fn redo_bytes(&self) -> usize {
        self.redo
            .iter()
            .map(Group::byte_len)
            .fold(0, usize::saturating_add)
    }
}

impl Group {
    fn byte_len(&self) -> usize {
        self.edits
            .iter()
            .map(|edit| edit.old.len().saturating_add(edit.new.len()))
            .fold(0, usize::saturating_add)
    }
}

/// The whole-line replacements, in order, that turn `old` into `new`.
fn changed_lines(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    let offsets = |text: &str| -> Vec<usize> {
        std::iter::once(0)
            .chain(text.split_inclusive('\n').scan(0, |at, line| {
                *at += line.len();
                Some(*at)
            }))
            .collect()
    };
    let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = new.split_inclusive('\n').collect();
    let diff = similar::TextDiff::configure()
        .timeout(MAX_LINE_DIFF_TIME)
        .diff_slices(&old_lines, &new_lines);
    let at = |offsets: &[usize], line: usize| offsets.get(line).copied().unwrap_or_default();
    let old_at = offsets(old);
    let new_at = offsets(new);
    let mut edits: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for op in diff.ops() {
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        let (from, to) = (op.old_range(), op.new_range());
        let from = at(&old_at, from.start)..at(&old_at, from.end);
        let to = at(&new_at, to.start)..at(&new_at, to.end);
        match edits.last_mut() {
            Some((range, text)) if range.end == from.start => {
                range.end = from.end;
                text.end = to.end;
            }
            _ => edits.push((from, to)),
        }
    }
    edits
        .into_iter()
        .map(|(range, text)| (range, new[text].to_owned()))
        .collect()
}

/// Where `offset` of `text` ends up once `edits` are applied. Inside a changed
/// line it keeps its distance from the unchanged start or end of that line.
fn moved_offset(text: &str, edits: &[(Range<usize>, String)], offset: usize) -> usize {
    let mut removed = 0;
    let mut added = 0;
    for (range, new) in edits {
        if offset < range.start {
            break;
        }
        let old = &text[range.clone()];
        let on_last_line = offset == range.end && !old.is_empty() && !old.ends_with('\n');
        if offset < range.end || on_last_line {
            return range.start - removed + added + offset_in_hunk(old, new, offset - range.start);
        }
        removed += range.len();
        added += new.len();
    }
    offset - removed + added
}

fn offset_in_hunk(old: &str, new: &str, offset: usize) -> usize {
    let old_start = old[..offset].rfind('\n').map_or(0, |at| at + 1);
    let index = old[..old_start].matches('\n').count();
    let line_at = |text: &str, start: usize| -> usize {
        text[start..]
            .find('\n')
            .map_or(text.len(), |len| start + len)
    };
    let mut new_start = 0;
    for _ in 0..index {
        let end = line_at(new, new_start);
        if end + 1 >= new.len() {
            break;
        }
        new_start = end + 1;
    }
    let from = &old[old_start..line_at(old, old_start)];
    let to = &new[new_start..line_at(new, new_start)];
    let column = offset - old_start;
    let same: usize = from
        .chars()
        .zip(to.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let mut target = if column <= same {
        column
    } else {
        to.len().saturating_sub(from.len() - column).max(same)
    };
    while !to.is_char_boundary(target) {
        target -= 1;
    }
    new_start + target
}

/// Evicts the oldest steps until `stack` fits the count and byte budget.
fn trim_stack(stack: &mut Vec<Group>) {
    let mut bytes: usize = stack
        .iter()
        .map(Group::byte_len)
        .fold(0, usize::saturating_add);
    while stack.len() > MAX_UNDO_STEPS || bytes > MAX_UNDO_BYTES {
        let Some(oldest) = stack.first() else {
            break;
        };
        bytes = bytes.saturating_sub(oldest.byte_len());
        stack.remove(0);
    }
}

/// A file's text split from the bytes the buffer normalizes away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    bom: bool,
    /// The file used `\r\n` on most of its lines; a save puts that ending
    /// back on every line.
    crlf: bool,
    /// The file used both endings, so [`FileText::to_bytes`] cannot
    /// reproduce it. The buffer keeps such a file's bytes and writes them
    /// back verbatim while nothing has changed.
    mixed: bool,
    /// The body with `\n` line endings.
    text: String,
}

impl FileText {
    /// Splits `raw` into its BOM, dominant line ending and `\n`-normalized
    /// body.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let (bom, body) = raw
            .strip_prefix('\u{feff}')
            .map_or((false, raw), |rest| (true, rest));
        // The dominant ending, not merely the presence of one: a single
        // stray `\r\n` in a file of 4000 Unix lines must not turn every
        // one of them on the next save.
        let breaks = body.matches('\n').count();
        let crlf_breaks = body.matches("\r\n").count();
        let crlf = crlf_breaks * 2 > breaks;
        let mut mixed = crlf_breaks != 0 && crlf_breaks != breaks;
        let mut text = if crlf_breaks > 0 {
            body.replace("\r\n", "\n")
        } else {
            body.to_string()
        };
        // The editor shows a lone `\r` as a line break as well.
        if text.contains('\r') {
            text = text.replace('\r', "\n");
            mixed = true;
        }
        Self {
            bom,
            crlf,
            mixed,
            text,
        }
    }

    /// The bytes the body and its recorded BOM and line endings stand for.
    #[must_use]
    pub fn to_bytes(&self) -> String {
        self.encode(&self.text)
    }

    /// The bytes for another `\n`-separated body in this file's format.
    #[must_use]
    pub fn encode(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 3);
        if self.bom {
            out.push('\u{feff}');
        }
        if self.crlf {
            out.push_str(&text.replace('\n', "\r\n"));
        } else {
            out.push_str(text);
        }
        out
    }

    /// Where the byte `offset` of the file `raw` lies in its normalized body.
    #[must_use]
    pub fn offset_in_text(raw: &str, offset: usize) -> usize {
        let before = raw.get(..offset).unwrap_or(raw);
        let bom = if before.starts_with('\u{feff}') { 3 } else { 0 };
        offset
            .saturating_sub(bom)
            .saturating_sub(before.matches("\r\n").count())
    }

    /// Whether the file started with a byte order mark.
    #[must_use]
    pub const fn bom(&self) -> bool {
        self.bom
    }

    /// Whether the file used `\r\n` on most of its lines.
    #[must_use]
    pub const fn crlf(&self) -> bool {
        self.crlf
    }

    /// Whether the file mixed its line endings.
    #[must_use]
    pub const fn mixed(&self) -> bool {
        self.mixed
    }

    /// The normalized body.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The text of one open file with everything the editor keeps about it that
/// a window is not needed for.
///
/// `text` and `line_starts` are private and always in step: the text only
/// ever changes through the editing methods, each of which rebuilds the
/// index and records the step for undo. The selections are public: moving a
/// cursor needs shaped lines, which only the view has.
#[derive(Debug, Default)]
pub struct TextBuffer {
    text: String,
    line_starts: Vec<usize>,
    /// The moving end of the primary selection; the cursor.
    pub head: usize,
    /// The fixed end of the primary selection; equals `head` when nothing
    /// is selected.
    pub anchor: usize,
    /// Preferred x when moving between rows.
    pub goal: Option<f32>,
    /// Further selections (find all, alt-click, add cursor above and
    /// below), in buffer order, disjoint from each other and the primary.
    pub extra: Vec<Sel>,
    /// IME composition range, absolute.
    pub marked: Option<Range<usize>>,
    /// Offsets of closers auto-pairing planted that the cursor has not yet
    /// left the line of. Typing the same character over one steps past it
    /// instead of doubling it. Edits shift them, and one inside a replaced
    /// range is forgotten.
    planted: Vec<usize>,
    history: History,
    dirty: bool,
    /// A fingerprint of the bytes last known to be on disk: what was
    /// loaded, or what was last written.
    disk: u64,
    /// The file used `\r\n`; restored on save.
    crlf: bool,
    /// The file started with a byte order mark; restored on save.
    bom: bool,
    /// A file whose line endings are not all the same: its bytes and the
    /// text they loaded as. [`TextBuffer::file_contents`] writes those bytes
    /// back while the text still matches, so opening and saving such a file
    /// changes nothing; once it is edited, the dominant ending wins.
    mixed: Option<Box<MixedFile>>,
}

/// The bytes of a file the buffer cannot reproduce from its text alone.
#[derive(Debug)]
struct MixedFile {
    raw: String,
    text: String,
}

/// A cheap fingerprint of a file's bytes, so a buffer can notice the file
/// changed underneath without keeping a second copy of it.
fn fingerprint(raw: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    raw.len().hash(&mut hasher);
    raw.hash(&mut hasher);
    hasher.finish()
}

#[allow(
    clippy::indexing_slicing,
    reason = "the line index and byte ranges are invariants of the buffer; ranges are clamped at the API boundary"
)]
impl TextBuffer {
    /// An empty buffer, as a new editor starts.
    #[must_use]
    pub fn new() -> Self {
        let mut buffer = Self::default();
        buffer.rebuild_lines();
        buffer
    }

    /// A buffer holding a file's bytes, the cursor at the start.
    #[must_use]
    pub fn from_file(raw: &str) -> Self {
        let mut buffer = Self::new();
        buffer.load(raw);
        buffer
    }

    /// Replaces the text with a file's raw bytes, remembering its BOM and
    /// line endings and dropping the history. The caller places the cursor:
    /// opening a file puts it at the start, a reload clamps it where it was.
    pub fn load(&mut self, raw: &str) {
        let file = FileText::parse(raw);
        self.crlf = file.crlf;
        self.bom = file.bom;
        self.mixed = file.mixed.then(|| {
            Box::new(MixedFile {
                raw: raw.to_string(),
                text: file.text.clone(),
            })
        });
        self.text = file.text;
        self.marked = None;
        self.goal = None;
        self.extra.clear();
        self.planted.clear();
        self.dirty = false;
        self.disk = fingerprint(raw);
        self.history = History::default();
        self.rebuild_lines();
    }

    /// Takes bytes another part of the app just wrote to this buffer's file
    /// as **one undo step**, rather than a [`TextBuffer::load`] that drops
    /// the history. False, and a plain `load` instead, when the file's BOM
    /// or line endings differ from the buffer's or either is mixed: a span
    /// could not say that.
    pub fn absorb_file(&mut self, raw: &str) -> bool {
        let file = FileText::parse(raw);
        if file.bom != self.bom || file.crlf != self.crlf || file.mixed || self.mixed.is_some() {
            let (head, anchor) = (self.head, self.anchor);
            self.load(raw);
            self.head = self.clamp_offset(head);
            self.anchor = self.clamp_offset(anchor);
            return false;
        }
        if file.text != self.text {
            let old = self.text.as_bytes();
            let new = file.text.as_bytes();
            let mut start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
            while !self.text.is_char_boundary(start) || !file.text.is_char_boundary(start) {
                start -= 1;
            }
            let room = old.len().min(new.len()) - start;
            let mut tail = old
                .iter()
                .rev()
                .zip(new.iter().rev())
                .take(room)
                .take_while(|(a, b)| a == b)
                .count();
            while !self.text.is_char_boundary(old.len() - tail)
                || !file.text.is_char_boundary(new.len() - tail)
            {
                tail -= 1;
            }
            let range = start..old.len() - tail;
            let insert = file
                .text
                .get(start..new.len() - tail)
                .unwrap_or_default()
                .to_string();
            let delta = isize::try_from(insert.len()).unwrap_or(0)
                - isize::try_from(range.len()).unwrap_or(0);
            let moved = |at: usize| {
                if at >= range.end {
                    at.saturating_add_signed(delta)
                } else if at > range.start {
                    range.start + insert.len().min(at - range.start)
                } else {
                    at
                }
            };
            let cursors = self.cursors();
            let after = Cursors {
                sels: cursors
                    .sels
                    .iter()
                    .map(|sel| Sel {
                        anchor: moved(sel.anchor),
                        head: moved(sel.head),
                        goal: None,
                    })
                    .collect(),
                primary: cursors.primary,
            };
            self.apply_edits(vec![(range, insert)], &after, EditKind::Other);
        }
        self.dirty = false;
        self.disk = fingerprint(raw);
        true
    }

    /// The bytes to write back: the text with the file's original line
    /// endings and byte order mark.
    #[must_use]
    pub fn file_contents(&self) -> String {
        match &self.mixed {
            // Untouched, and not reproducible from the text: its own bytes.
            Some(file) if file.text == self.text => file.raw.clone(),
            _ => FileText {
                bom: self.bom,
                crlf: self.crlf,
                mixed: false,
                text: self.text.clone(),
            }
            .to_bytes(),
        }
    }

    /// Whether `raw` (a file's bytes) is this buffer, ignoring the BOM and
    /// line endings the buffer normalizes away.
    #[must_use]
    pub fn matches_file(&self, raw: &str) -> bool {
        FileText::parse(raw).text == self.text
    }

    /// Whether the text changed since it was loaded or last saved.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The fingerprint of the bytes last known to be on disk.
    #[must_use]
    pub const fn disk(&self) -> u64 {
        self.disk
    }

    /// Marks the text as saved without changing it.
    pub const fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// Records that `raw` is what the file holds now: the bytes loaded, or
    /// the bytes just written.
    pub fn mark_on_disk(&mut self, raw: &str) {
        self.disk = fingerprint(raw);
    }

    /// Whether `raw` is the bytes this buffer was loaded from or last saved
    /// as.
    ///
    /// A save that finds anything else is about to write over a change it
    /// never saw, so it must not. The fingerprint is kept rather than a
    /// second copy of the file.
    #[must_use]
    pub fn disk_unchanged(&self, raw: &str) -> bool {
        self.disk == fingerprint(raw)
    }

    /// Marks the text changed; the history steps do their own bookkeeping
    /// and call this.
    pub const fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// The file's line ending, for text written into it from elsewhere.
    #[must_use]
    pub const fn crlf(&self) -> bool {
        self.crlf
    }

    /// Whether the file started with a byte order mark.
    #[must_use]
    pub const fn bom(&self) -> bool {
        self.bom
    }

    // ----- the text ------------------------------------------------------------

    /// The text with `\n` line endings.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The text's length in bytes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether the text is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Byte offsets where each line starts.
    #[must_use]
    pub fn line_starts(&self) -> &[usize] {
        &self.line_starts
    }

    /// How many lines the text has (a trailing newline starts a last, empty
    /// line).
    #[must_use]
    pub const fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    fn rebuild_lines(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        self.line_starts
            .extend(self.text.match_indices('\n').map(|(index, _)| index + 1));
    }

    /// The line's bytes without its newline. A line past the end is the
    /// empty range at the end of the text.
    #[must_use]
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let Some(&start) = self.line_starts.get(line) else {
            let end = self.text.len();
            return end..end;
        };
        let end = self
            .line_starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next.saturating_sub(1));
        start..end
    }

    /// The line's text without its newline, empty past the end.
    #[must_use]
    pub fn line_text(&self, line: usize) -> &str {
        self.text.get(self.line_range(line)).unwrap_or_default()
    }

    /// The line and column `offset` falls on, clamped to the text.
    #[must_use]
    pub fn cursor_at(&self, offset: usize) -> Cursor {
        let offset = self.clamp_offset(offset);
        let line = match self.line_starts.binary_search(&offset) {
            Ok(line) => line,
            Err(0) => 0,
            Err(next) => next - 1,
        };
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        Cursor {
            line,
            col: offset - start,
        }
    }

    /// `col` clamped to the line's length and back to a character boundary.
    #[must_use]
    pub fn clamp_col(&self, line: usize, col: usize) -> usize {
        let text = self.line_text(line);
        let mut col = col.min(text.len());
        while !text.is_char_boundary(col) {
            col -= 1;
        }
        col
    }

    /// `offset` clamped to the text and back to a character boundary.
    #[must_use]
    pub fn clamp_offset(&self, offset: usize) -> usize {
        floor_char_boundary(&self.text, offset)
    }

    /// One caret step back: the start of the grapheme cluster before
    /// `offset`.
    #[must_use]
    pub fn prev_grapheme_boundary(&self, offset: usize) -> usize {
        prev_grapheme_boundary(&self.text, offset)
    }

    /// One caret step forward: the end of the grapheme cluster at `offset`.
    #[must_use]
    pub fn next_grapheme_boundary(&self, offset: usize) -> usize {
        next_grapheme_boundary(&self.text, offset)
    }

    /// The caret step under the name the editor view calls it by.
    #[must_use]
    pub fn prev_char_boundary(&self, offset: usize) -> usize {
        self.prev_grapheme_boundary(offset)
    }

    /// The caret step forward under the name the editor view calls it by.
    #[must_use]
    pub fn next_char_boundary(&self, offset: usize) -> usize {
        self.next_grapheme_boundary(offset)
    }

    /// The class of the grapheme cluster starting at `at`, taken from the
    /// cluster's first character so that a combining accent counts as part
    /// of the letter it sits on rather than as punctuation of its own.
    fn class_at(&self, at: usize) -> Option<u8> {
        self.text.get(at..)?.chars().next().map(char_class)
    }

    /// The class of the cluster that ends at `at`.
    fn class_before(&self, at: usize) -> Option<u8> {
        (at > 0)
            .then(|| self.class_at(self.prev_grapheme_boundary(at)))
            .flatten()
    }

    /// Word-boundary scan: whitespace, then a run of one character class.
    #[must_use]
    pub fn word_left(&self, from: usize) -> usize {
        let mut at = from;
        while at > 0 && self.class_before(at) == Some(0) {
            at = self.prev_grapheme_boundary(at);
        }
        let class = self.class_before(at);
        while at > 0 && self.class_before(at) == class {
            at = self.prev_grapheme_boundary(at);
        }
        at
    }

    /// The end of the word starting at or after `from`.
    #[must_use]
    pub fn word_right(&self, from: usize) -> usize {
        let mut at = from;
        let len = self.text.len();
        while at < len && self.class_at(at) == Some(0) {
            at = self.next_grapheme_boundary(at);
        }
        let class = self.class_at(at);
        while at < len && self.class_at(at) == class {
            at = self.next_grapheme_boundary(at);
        }
        at
    }

    /// The start of the word before `from`, stopping at the start of its
    /// line. Word deletion uses this so it never eats a line break and the
    /// word on the previous line in one step.
    fn word_left_in_line(&self, from: usize) -> usize {
        let line_start = self.line_range(self.cursor_at(from).line).start;
        let mut at = from;
        while at > line_start && self.class_before(at) == Some(0) {
            at = self.prev_grapheme_boundary(at);
        }
        if at == line_start {
            return line_start;
        }
        let class = self.class_before(at);
        while at > line_start && self.class_before(at) == class {
            at = self.prev_grapheme_boundary(at);
        }
        at
    }

    /// The end of the word at or after `from`, stopping at the end of its
    /// line, for forward word deletion.
    fn word_right_in_line(&self, from: usize) -> usize {
        let line_end = self.line_range(self.cursor_at(from).line).end;
        let mut at = from;
        while at < line_end && self.class_at(at) == Some(0) {
            at = self.next_grapheme_boundary(at);
        }
        if at == line_end {
            return line_end;
        }
        let class = self.class_at(at);
        while at < line_end && self.class_at(at) == class {
            at = self.next_grapheme_boundary(at);
        }
        at
    }

    /// The word the caret is in or just after; whitespace selects itself.
    #[must_use]
    pub fn word_at(&self, at: usize) -> Range<usize> {
        let class_before = self.class_before(at);
        let class_after = self.class_at(at);
        let class = class_after
            .filter(|class| *class != 0)
            .or_else(|| class_before.filter(|class| *class != 0))
            .or(class_after)
            .or(class_before);
        let Some(class) = class else {
            return at..at;
        };
        let mut start = at;
        while start > 0
            && self.class_before(start) == Some(class)
            && !self.text[..start].ends_with('\n')
        {
            start = self.prev_grapheme_boundary(start);
        }
        let mut end = at;
        while end < self.text.len()
            && self.class_at(end) == Some(class)
            && !self.text[end..].starts_with('\n')
        {
            end = self.next_grapheme_boundary(end);
        }
        start..end
    }

    /// Whether `line` contains only whitespace.
    fn line_is_blank(&self, line: usize) -> bool {
        self.line_text(line).trim().is_empty()
    }

    /// The run of non-blank lines holding `line`; a blank line is its own
    /// range. Used by the paragraph motions.
    fn paragraph_line_range(&self, line: usize) -> Range<usize> {
        let count = self.line_starts.len();
        let line = line.min(count.saturating_sub(1));
        if self.line_is_blank(line) {
            return line..line.saturating_add(1);
        }
        let mut start = line;
        while start > 0 && !self.line_is_blank(start - 1) {
            start -= 1;
        }
        let mut end = line.saturating_add(1);
        while end < count && !self.line_is_blank(end) {
            end += 1;
        }
        start..end
    }

    /// The start offset of the closest non-blank paragraph above `line`.
    fn previous_paragraph_start(&self, line: usize) -> Option<usize> {
        let mut line = line.checked_sub(1)?;
        while self.line_is_blank(line) {
            line = line.checked_sub(1)?;
        }
        while line > 0 && !self.line_is_blank(line - 1) {
            line -= 1;
        }
        Some(self.line_range(line).start)
    }

    /// The start offset of the closest non-blank paragraph at or below `line`.
    fn next_paragraph_start(&self, line: usize) -> Option<usize> {
        let count = self.line_starts.len();
        let mut line = line;
        while line < count && self.line_is_blank(line) {
            line += 1;
        }
        (line < count).then(|| self.line_range(line).start)
    }

    /// Ctrl+Up: the start of the paragraph holding `from`, or of the previous
    /// paragraph when already at a paragraph start.
    ///
    /// Blank separator lines are skipped, so a jump from a blank line lands
    /// at the start of the paragraph above it. At the top of the text it
    /// returns 0.
    #[must_use]
    pub fn paragraph_up(&self, from: usize) -> usize {
        let from = self.clamp_offset(from);
        let line = self.cursor_at(from).line;
        if self.line_is_blank(line) {
            return self.previous_paragraph_start(line).unwrap_or(0);
        }
        let paragraph = self.paragraph_line_range(line);
        let start = self.line_range(paragraph.start).start;
        if from > start {
            return start;
        }
        self.previous_paragraph_start(paragraph.start).unwrap_or(0)
    }

    /// Ctrl+Down: the last byte of the paragraph holding `from` (before its
    /// line break), or the start of the next paragraph when already there.
    ///
    /// Blank separator lines are skipped. On the last paragraph it returns
    /// the end of the text.
    #[must_use]
    pub fn paragraph_down(&self, from: usize) -> usize {
        let from = self.clamp_offset(from);
        let line = self.cursor_at(from).line;
        if self.line_is_blank(line) {
            return self
                .next_paragraph_start(line.saturating_add(1))
                .unwrap_or(self.text.len());
        }
        let paragraph = self.paragraph_line_range(line);
        let end = self.line_range(paragraph.end.saturating_sub(1)).end;
        if from < end {
            return end;
        }
        self.next_paragraph_start(paragraph.end)
            .unwrap_or(self.text.len())
    }

    // ----- selections ----------------------------------------------------------

    /// The primary cursor's line and column.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.cursor_at(self.head)
    }

    /// The primary selection's byte range, empty at the cursor when
    /// nothing is selected.
    #[must_use]
    pub fn selection(&self) -> Range<usize> {
        self.head.min(self.anchor)..self.head.max(self.anchor)
    }

    /// How many cursors there are (one unless find all or alt-click added
    /// more).
    #[must_use]
    pub const fn cursor_count(&self) -> usize {
        self.extra.len() + 1
    }

    /// Every selection in buffer order, with the primary's index.
    #[must_use]
    pub fn cursors(&self) -> Cursors {
        let primary = Sel {
            anchor: self.anchor,
            head: self.head,
            goal: self.goal,
        };
        let mut ordered = self.extra.clone();
        let start = primary.range().start;
        let index = ordered.partition_point(|sel| sel.range().start < start);
        ordered.insert(index, primary);
        Cursors {
            sels: ordered,
            primary: index,
        }
    }

    /// Installs the given cursors, clamped to the text, with selections that
    /// overlap (or cursors at the same place) merged into one.
    pub fn set_cursors(&mut self, installed: &Cursors) {
        if installed.sels.is_empty() {
            return;
        }
        let mut ordered: Vec<(Sel, bool)> = installed
            .sels
            .iter()
            .enumerate()
            .map(|(index, sel)| {
                let sel = Sel {
                    anchor: self.clamp_offset(sel.anchor),
                    head: self.clamp_offset(sel.head),
                    goal: sel.goal,
                };
                (sel, index == installed.primary)
            })
            .collect();
        ordered.sort_by_key(|(sel, _)| (sel.range().start, sel.range().end));
        let mut merged: Vec<(Sel, bool)> = Vec::new();
        for (sel, primary) in ordered {
            if let Some((last, last_primary)) = merged.last_mut() {
                let (last_range, range) = (last.range(), sel.range());
                let same_spot =
                    last_range.is_empty() && range.is_empty() && range.start == last_range.start;
                let intersects = last_range.end > range.start;
                let overlaps = intersects || same_spot;
                if overlaps {
                    let (start, end) = (
                        last_range.start.min(range.start),
                        last_range.end.max(range.end),
                    );
                    // The primary's direction wins; otherwise the earlier one's.
                    let reversed = if primary && !*last_primary {
                        sel.head < sel.anchor
                    } else {
                        last.head < last.anchor
                    };
                    *last = Sel {
                        anchor: if reversed { end } else { start },
                        head: if reversed { start } else { end },
                        goal: None,
                    };
                    *last_primary |= primary;
                    continue;
                }
            }
            merged.push((sel, primary));
        }
        let primary = merged.iter().position(|(_, primary)| *primary).unwrap_or(0);
        let (main, _) = merged.remove(primary);
        self.head = main.head;
        self.anchor = main.anchor;
        self.goal = main.goal;
        self.extra = merged.into_iter().map(|(sel, _)| sel).collect();
    }

    /// Drops every cursor but the primary.
    pub fn collapse_cursors(&mut self) {
        self.extra.clear();
    }

    /// Puts one cursor at `offset` (a selection when `anchor` is given),
    /// clamped to the text, dropping the rest.
    pub fn set_cursor(&mut self, offset: usize, anchor: Option<usize>) {
        self.collapse_cursors();
        self.head = self.clamp_offset(offset);
        self.anchor = match anchor {
            Some(anchor) => self.clamp_offset(anchor),
            None => self.head,
        };
        self.goal = None;
        self.marked = None;
    }

    /// Selects the whole text, as Ctrl+A does.
    pub fn select_all(&mut self) {
        self.collapse_cursors();
        self.anchor = 0;
        self.head = self.text.len();
        self.goal = None;
    }

    /// The lines a selection touches (the cursor's line when collapsed).
    #[must_use]
    pub fn selected_lines(&self) -> Range<usize> {
        let sel = self.selection();
        let first = self.cursor_at(sel.start).line;
        let mut last = self.cursor_at(sel.end).line;
        // A selection ending at a line start does not include that line.
        if last > first && sel.end == self.line_starts.get(last).copied().unwrap_or(0) {
            last -= 1;
        }
        first..last + 1
    }

    /// Keeps the extra cursors in place after the primary's edit replaced
    /// `range` with `inserted` bytes.
    fn shift_extras(&mut self, range: &Range<usize>, inserted: usize) {
        if self.extra.is_empty() {
            return;
        }
        let map = |at: usize| -> usize {
            if at >= range.end {
                at.saturating_sub(range.len()).saturating_add(inserted)
            } else if at > range.start {
                range.start + inserted
            } else {
                at
            }
        };
        for sel in &mut self.extra {
            sel.head = map(sel.head);
            sel.anchor = map(sel.anchor);
        }
        let cursors = self.cursors();
        self.set_cursors(&cursors);
    }

    /// Moves planted closers with the text and forgets one that an edit
    /// replaced.
    fn remap_planted(&mut self, edits: &[(Range<usize>, usize)]) {
        if self.planted.is_empty() {
            return;
        }
        self.planted = self
            .planted
            .iter()
            .filter_map(|&at| {
                let mut moved = at;
                for (range, new_len) in edits {
                    if at >= range.end {
                        let delta = isize::try_from(*new_len).unwrap_or(isize::MAX)
                            - isize::try_from(range.len()).unwrap_or(isize::MAX);
                        moved = moved.saturating_add_signed(delta);
                    } else if at > range.start || (at == range.start && !range.is_empty()) {
                        return None;
                    }
                }
                Some(moved)
            })
            .collect();
    }

    /// Forgets the closers auto-pairing planted, so typing one again writes
    /// it rather than stepping over it.
    pub fn forget_planted(&mut self) {
        self.planted.clear();
    }

    // ----- editing -------------------------------------------------------------

    /// Replaces `range` with `insert` at the primary cursor, records it for
    /// undo and moves the cursor after the insertion; other cursors keep
    /// their place in the text.
    pub fn edit(&mut self, range: Range<usize>, insert: &str, kind: EditKind) {
        let range = clamp_range(&self.text, range);
        let before = self.cursors();
        let old = self.text.get(range.clone()).unwrap_or_default().to_string();
        self.remap_planted(&[(range.clone(), insert.len())]);
        self.text.replace_range(range.clone(), insert);
        self.rebuild_lines();
        self.head = range.start + insert.len();
        self.anchor = self.head;
        self.marked = None;
        self.goal = None;
        self.dirty = true;
        self.shift_extras(&range, insert.len());
        self.record(
            vec![Edit {
                at: range.start,
                old,
                new: insert.to_string(),
            }],
            kind,
            before,
        );
    }

    /// Replaces `range` with `insert` without recording an undo step.
    ///
    /// IME composition uses this while a preedit is open: the whole
    /// composition becomes one history step when it is finalized.
    pub fn edit_unrecorded(&mut self, range: Range<usize>, insert: &str) {
        let range = clamp_range(&self.text, range);
        self.remap_planted(&[(range.clone(), insert.len())]);
        self.text.replace_range(range.clone(), insert);
        self.rebuild_lines();
        self.head = range.start + insert.len();
        self.anchor = self.head;
        self.marked = None;
        self.goal = None;
        self.dirty = true;
        self.shift_extras(&range, insert.len());
    }

    /// Records the difference from `before_text` to the current text as one
    /// undo step, without changing either. IME composition uses this when it
    /// is committed: the composition itself was applied unrecorded.
    pub fn record_diff(
        &mut self,
        before_text: &str,
        before_cursors: Cursors,
        kind: EditKind,
    ) -> bool {
        if before_text == self.text {
            return false;
        }
        let old = before_text.as_bytes();
        let new = self.text.as_bytes();
        let mut start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        while !before_text.is_char_boundary(start) || !self.text.is_char_boundary(start) {
            start -= 1;
        }
        let room = old.len().min(new.len()).saturating_sub(start);
        let mut tail = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        while !before_text.is_char_boundary(old.len() - tail)
            || !self.text.is_char_boundary(new.len() - tail)
        {
            tail -= 1;
        }
        let edit = Edit {
            at: start,
            old: before_text
                .get(start..old.len() - tail)
                .unwrap_or_default()
                .to_string(),
            new: self
                .text
                .get(start..new.len() - tail)
                .unwrap_or_default()
                .to_string(),
        };
        self.history.redo.clear();
        self.history.undo.push(Group {
            edits: vec![edit],
            before: before_cursors,
            after: self.cursors(),
            kind,
            at: Instant::now(),
        });
        self.history.trim_undo();
        self.dirty = true;
        true
    }

    /// One replacement per selection, in [`TextBuffer::cursors`] order, as
    /// one undo step; every cursor collapses after its own insertion.
    /// Ranges that reach into the previous selection's replacement are cut
    /// short. False when there was nothing to do.
    pub fn edit_all(&mut self, mut edits: Vec<(Range<usize>, String)>, kind: EditKind) -> bool {
        let cursors = self.cursors();
        if edits.len() != cursors.sels.len() {
            return false;
        }
        let mut floor = 0;
        for (range, _) in &mut edits {
            range.start = range.start.max(floor).min(range.end);
            floor = range.end;
        }
        if edits
            .iter()
            .all(|(range, new)| range.is_empty() && new.is_empty())
        {
            return false;
        }
        let mut after = Vec::with_capacity(edits.len());
        let mut delta: isize = 0;
        for (range, new) in &edits {
            let start = range.start.saturating_add_signed(delta);
            after.push(Sel::at(start + new.len()));
            delta +=
                isize::try_from(new.len()).unwrap_or(0) - isize::try_from(range.len()).unwrap_or(0);
        }
        let after = Cursors {
            sels: after,
            primary: cursors.primary.min(cursors.sels.len().saturating_sub(1)),
        };
        self.apply_edits(edits, &after, kind);
        true
    }

    /// Inserts `s` at every cursor, replacing what each has selected.
    pub fn insert_all(&mut self, s: &str, kind: EditKind) -> bool {
        let edits = self
            .cursors()
            .sels
            .iter()
            .map(|sel| (sel.range(), s.to_string()))
            .collect();
        self.edit_all(edits, kind)
    }

    /// Deletes at every cursor: the selection, or what `range` gives for a
    /// collapsed one.
    pub fn delete_all(
        &mut self,
        range: impl Fn(&Self, usize) -> Range<usize>,
        kind: EditKind,
    ) -> bool {
        let edits = self
            .cursors()
            .sels
            .iter()
            .map(|sel| {
                let range = if sel.is_empty() {
                    range(self, sel.head)
                } else {
                    sel.range()
                };
                (range, String::new())
            })
            .collect();
        self.edit_all(edits, kind)
    }

    /// Applies several non-overlapping replacements as one undo step and
    /// puts the cursor at `cursor` (a selection when `anchor` is given),
    /// both in post-edit coordinates; other cursors are dropped. Ranges may
    /// come in any order. False when `edits` was empty.
    pub fn edit_many(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        cursor: usize,
        anchor: Option<usize>,
    ) -> bool {
        if edits.is_empty() {
            return false;
        }
        let after = Cursors {
            sels: vec![Sel {
                anchor: anchor.unwrap_or(cursor),
                head: cursor,
                goal: None,
            }],
            primary: 0,
        };
        self.apply_edits(edits, &after, EditKind::Other);
        true
    }

    /// Turns the text into `new` as one undo step, changing only the lines
    /// that differ, so the caret keeps its place in the text. `kept` names a
    /// line whose changes, and those right next to it, are left out. False when nothing changed.
    pub fn update_lines(&mut self, new: &str, kept: Option<usize>) -> bool {
        let mut edits = changed_lines(&self.text, new);
        if let Some(line) = kept {
            let kept = self.line_range(line);
            edits.retain(|(range, _)| range.end < kept.start || range.start > kept.end + 1);
        }
        if edits.is_empty() {
            return false;
        }
        let mut after = self.cursors();
        for sel in &mut after.sels {
            sel.anchor = moved_offset(&self.text, &edits, sel.anchor);
            sel.head = moved_offset(&self.text, &edits, sel.head);
            sel.goal = None;
        }
        self.apply_edits(edits, &after, EditKind::Other);
        true
    }

    /// The text and history part of every multi-cursor edit: `after` is in
    /// post-edit coordinates.
    pub fn apply_edits(
        &mut self,
        edits: Vec<(Range<usize>, String)>,
        after: &Cursors,
        kind: EditKind,
    ) {
        let before = self.cursors();
        let mut edits: Vec<(Range<usize>, String)> = edits
            .into_iter()
            .map(|(range, new)| (clamp_range(&self.text, range), new))
            .collect();
        let spans: Vec<(Range<usize>, usize)> = edits
            .iter()
            .map(|(range, new)| (range.clone(), new.len()))
            .collect();
        self.remap_planted(&spans);
        // Back to front, so earlier offsets stay valid while later text
        // moves; of two edits at one offset the replacement goes before
        // the insertion.
        edits.sort_by_key(|(range, _)| {
            (std::cmp::Reverse(range.start), std::cmp::Reverse(range.end))
        });
        let mut recorded = Vec::with_capacity(edits.len());
        for (range, new) in edits {
            let old = self.text.get(range.clone()).unwrap_or_default().to_string();
            self.text.replace_range(range.clone(), &new);
            recorded.push(Edit {
                at: range.start,
                old,
                new,
            });
        }
        self.rebuild_lines();
        self.set_cursors(after);
        self.marked = None;
        self.dirty = true;
        self.record(recorded, kind, before);
    }

    /// Records one step's edits (in the order they were applied). A typing
    /// or deleting step that starts exactly where the previous one of the
    /// same kind ended, within [`UNDO_GROUP`], joins its group.
    fn record(&mut self, edits: Vec<Edit>, kind: EditKind, before: Cursors) {
        let after = self.cursors();
        let now = Instant::now();
        self.history.redo.clear();
        if kind != EditKind::Other
            && let Some(last) = self.history.undo.last_mut()
            && last.kind == kind
            && last.after.positions() == before.positions()
            && now.duration_since(last.at) < UNDO_GROUP
        {
            last.edits.extend(edits);
            last.after = after;
            last.at = now;
            self.history.trim_undo();
            return;
        }
        self.history.undo.push(Group {
            edits,
            before,
            after,
            kind,
            at: now,
        });
        self.history.trim_undo();
    }

    /// Undoes one step, restoring the selections it started from. False
    /// when the history is empty.
    pub fn undo(&mut self) -> bool {
        let Some(group) = self.history.undo.pop() else {
            return false;
        };
        for edit in group.edits.iter().rev() {
            let end = edit.at.saturating_add(edit.new.len());
            if self.text.get(edit.at..end).is_some() {
                self.text.replace_range(edit.at..end, &edit.old);
            }
        }
        self.rebuild_lines();
        self.set_cursors(&group.before);
        self.history.redo.push(group);
        trim_stack(&mut self.history.redo);
        self.finish_history_step();
        true
    }

    /// Redoes one undone step. False when there is none.
    pub fn redo(&mut self) -> bool {
        let Some(group) = self.history.redo.pop() else {
            return false;
        };
        for edit in &group.edits {
            let end = edit.at.saturating_add(edit.old.len());
            if self.text.get(edit.at..end).is_some() {
                self.text.replace_range(edit.at..end, &edit.new);
            }
        }
        self.rebuild_lines();
        self.set_cursors(&group.after);
        self.history.undo.push(group);
        self.history.trim_undo();
        self.finish_history_step();
        true
    }

    /// The top of the undo stack. With [`TextBuffer::merge_undo_from`] it lets
    /// a caller make one step of whatever it does next.
    #[must_use]
    pub const fn undo_mark(&self) -> UndoMark {
        UndoMark(self.history.evicted + self.history.undo.len())
    }

    /// How many steps are on the undo stack.
    #[must_use]
    pub const fn undo_depth(&self) -> usize {
        self.history.undo.len()
    }

    /// Joins every undo step above `mark` into one, so a command made of
    /// several edits is undone whole. The joined step no longer groups with
    /// later typing.
    pub fn merge_undo_from(&mut self, mark: UndoMark) {
        let depth = self.history.position(mark);
        if self.history.undo.len() < depth + 1 {
            return;
        }
        let rest = self.history.undo.split_off(depth);
        let mut rest = rest.into_iter();
        let Some(mut first) = rest.next() else {
            return;
        };
        for group in rest {
            first.edits.extend(group.edits);
            first.after = group.after;
            first.at = group.at;
        }
        first.kind = EditKind::Other;
        self.history.undo.push(first);
        self.history.trim_undo();
    }

    /// Drops the undo steps above `mark`, leaving the text as it is. An IME
    /// composition that cancelled back to its baseline uses this so it
    /// leaves no undo step behind; the redo stack is untouched.
    pub fn discard_undo_above(&mut self, mark: UndoMark) {
        let depth = self.history.position(mark);
        self.history.undo.truncate(depth);
    }

    /// Takes the undo and redo stacks, leaving both empty.
    #[must_use]
    pub fn take_history(&mut self) -> TextHistory {
        let history = std::mem::take(&mut self.history);
        TextHistory {
            undo: history.undo,
            redo: history.redo,
        }
    }

    /// A copy of the undo and redo stacks, for inspecting an editor's history.
    #[must_use]
    pub fn history(&self) -> TextHistory {
        TextHistory {
            undo: self.history.undo.clone(),
            redo: self.history.redo.clone(),
        }
    }

    /// Restores undo and redo stacks taken by [`TextBuffer::take_history`].
    pub fn restore_history(&mut self, history: TextHistory) {
        self.history = History {
            undo: history.undo,
            redo: history.redo,
            evicted: 0,
        };
    }

    /// Whether anything is on the undo stack.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        !self.history.undo.is_empty()
    }

    fn finish_history_step(&mut self) {
        self.marked = None;
        self.goal = None;
        self.planted.clear();
        self.dirty = true;
    }

    // ----- the editing commands ------------------------------------------------

    /// Auto-pairs one typed character at every cursor: the closer it brings
    /// with it, the closer it steps over, or the pair a selection is wrapped
    /// in. [`TypedOutcome::Unhandled`] means the caller inserts the character
    /// the ordinary way.
    pub fn type_pair(&mut self, typed: char, pairing: Pairing) -> TypedOutcome {
        let line = self.cursor_at(self.head).line;
        let planted = std::mem::take(&mut self.planted);
        self.planted = planted
            .into_iter()
            .filter(|&at| self.cursor_at(at).line == line)
            .collect();

        let cursors = self.cursors();
        let acts: Vec<Act> = cursors
            .sels
            .iter()
            .map(|sel| {
                let origin = if sel.is_empty() && self.planted.contains(&sel.head) {
                    CloserOrigin::Planted
                } else {
                    CloserOrigin::NotPlanted
                };
                pair::act(&self.text, sel.range(), typed, pairing, origin)
            })
            .collect();
        if acts.iter().all(|act| *act == Act::Insert) {
            return TypedOutcome::Unhandled;
        }

        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut after_sels: Vec<Sel> = Vec::with_capacity(acts.len());
        let mut delta: isize = 0;
        for (sel, act) in cursors.sels.iter().zip(&acts) {
            let range = sel.range();
            let start = range.start.saturating_add_signed(delta);
            let end = range.end.saturating_add_signed(delta);
            match *act {
                Act::Insert | Act::Close(_) => {
                    let mut new = String::new();
                    new.push(typed);
                    if let Act::Close(close) = *act {
                        new.push(close);
                    }
                    after_sels.push(Sel::at(start.saturating_add(typed.len_utf8())));
                    let change = isize::try_from(new.len()).unwrap_or(isize::MAX)
                        - isize::try_from(range.len()).unwrap_or(isize::MAX);
                    delta = delta.saturating_add(change);
                    edits.push((range, new));
                }
                Act::Skip => {
                    after_sels.push(Sel::at(start.saturating_add(typed.len_utf8())));
                }
                Act::Wrap(open, close) => {
                    let inner_start = start.saturating_add(open.len_utf8());
                    let inner_end = end.saturating_add(open.len_utf8());
                    let reversed = sel.head < sel.anchor;
                    after_sels.push(Sel {
                        anchor: if reversed { inner_end } else { inner_start },
                        head: if reversed { inner_start } else { inner_end },
                        goal: None,
                    });
                    let mut new =
                        String::with_capacity(range.len() + open.len_utf8() + close.len_utf8());
                    new.push(open);
                    if let Some(selected) = self.text.get(range.clone()) {
                        new.push_str(selected);
                    }
                    new.push(close);
                    let change = isize::try_from(new.len()).unwrap_or(isize::MAX)
                        - isize::try_from(range.len()).unwrap_or(isize::MAX);
                    delta = delta.saturating_add(change);
                    edits.push((range, new));
                }
            }
        }
        let after = Cursors {
            sels: after_sels,
            primary: cursors.primary.min(acts.len().saturating_sub(1)),
        };
        if edits.is_empty() {
            self.set_cursors(&after);
            self.marked = None;
            return TypedOutcome::Moved;
        }
        let kind = if acts.iter().any(|act| matches!(act, Act::Wrap(..))) {
            EditKind::Other
        } else {
            EditKind::Typing
        };
        self.apply_edits(edits, &after, kind);
        let closers: Vec<usize> = self
            .cursors()
            .sels
            .iter()
            .zip(&acts)
            .filter(|(_, act)| matches!(act, Act::Close(_)))
            .map(|(sel, _)| sel.head)
            .collect();
        self.planted.extend(closers);
        TypedOutcome::Changed
    }

    /// Backspace with auto-pairing: an empty pair at a collapsed cursor goes
    /// whole, and anything else deletes as [`TextBuffer::backspace`] does.
    pub fn backspace_with_pairing(&mut self, pairing: Pairing) -> bool {
        let kind = if self.selection().is_empty() {
            EditKind::Backspace
        } else {
            EditKind::Other
        };
        self.delete_all(
            |buffer, at| pair::backspace_range(buffer.text(), at, pairing),
            kind,
        )
    }

    /// Backspace: the selection at every cursor, or the character before a
    /// collapsed one.
    pub fn backspace(&mut self) -> bool {
        let kind = if self.selection().is_empty() {
            EditKind::Backspace
        } else {
            EditKind::Other
        };
        self.delete_all(|buffer, at| buffer.prev_char_boundary(at)..at, kind)
    }

    /// Delete: the selection at every cursor, or the character after a
    /// collapsed one.
    pub fn delete_forward(&mut self) -> bool {
        let kind = if self.selection().is_empty() {
            EditKind::Delete
        } else {
            EditKind::Other
        };
        self.delete_all(|buffer, at| at..buffer.next_char_boundary(at), kind)
    }

    /// Deletes the word before every cursor.
    pub fn delete_word_left(&mut self) -> bool {
        self.delete_all(
            |buffer, at| {
                let start = buffer.word_left_in_line(at);
                if start == at && at > 0 && buffer.text.as_bytes().get(at - 1) == Some(&b'\n') {
                    at.saturating_sub(1)..at
                } else {
                    start..at
                }
            },
            EditKind::Other,
        )
    }

    /// Deletes the word after every cursor.
    pub fn delete_word_right(&mut self) -> bool {
        self.delete_all(
            |buffer, at| {
                let end = buffer.word_right_in_line(at);
                if end == at && buffer.text.as_bytes().get(at) == Some(&b'\n') {
                    at..at.saturating_add(1)
                } else {
                    at..end
                }
            },
            EditKind::Other,
        )
    }

    /// Enter: with [`SmartLists::Enabled`], a newline that continues list
    /// and quote markers and the numbering of ordered lists, and clears or
    /// outdents an empty item by one `tab_size` step. With several cursors,
    /// or a selection, a plain newline at each.
    pub fn newline(&mut self, tab_size: u8, smart_lists: SmartLists) -> bool {
        let sel = self.selection();
        if smart_lists == SmartLists::Disabled || sel.start != sel.end || !self.extra.is_empty() {
            return self.insert_all("\n", EditKind::Other);
        }
        let (edits, cursor) = newline_plan(&self.text, &self.line_starts, self.head, tab_size);
        self.edit_many(edits, cursor, None)
    }

    /// Inserts `text` at every cursor, replacing what each has selected,
    /// as one undo step.
    pub fn insert_at_cursors(&mut self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        self.insert_all(text, EditKind::Other)
    }

    /// Tab: indents list items and the selected lines by one step
    /// (renumbering the ordered lists it touches), and inserts the step
    /// anywhere else.
    pub fn indent(
        &mut self,
        style: lists::IndentStyle,
        tab_size: u8,
        smart_lists: SmartLists,
    ) -> bool {
        self.indent_with_unit(&lists::indent_unit(style), style, tab_size, smart_lists)
    }

    /// Tab with an editor-configured indent unit, such as two spaces.
    pub fn indent_with_unit(
        &mut self,
        unit: &str,
        style: lists::IndentStyle,
        tab_size: u8,
        smart_lists: SmartLists,
    ) -> bool {
        let sel = self.selection();
        let lines = self.selected_lines();
        let on_item = lists::parse_prefix(self.line_text(lines.start))
            .marker
            .is_some();
        if !self.extra.is_empty()
            || (sel.start == sel.end && !(smart_lists.is_enabled() && on_item))
        {
            return self.insert_all(unit, EditKind::Typing);
        }
        let settings = IndentSettings {
            style,
            tab_size,
            lists: smart_lists,
        };
        let edits = indent_plan(
            &self.text,
            &self.line_starts,
            lines,
            unit,
            settings,
            IndentDirection::Indent,
        );
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// Shift+Tab: removes one indentation unit of display columns from the
    /// selected lines, clamped at zero and written back as tabs then spaces
    /// (see [`lists::outdent_edit`]), renumbering the ordered lists it
    /// touches.
    pub fn outdent(
        &mut self,
        style: lists::IndentStyle,
        tab_size: u8,
        smart_lists: SmartLists,
    ) -> bool {
        let lines = self.selected_lines();
        let settings = IndentSettings {
            style,
            tab_size,
            lists: smart_lists,
        };
        let edits = indent_plan(
            &self.text,
            &self.line_starts,
            lines,
            "",
            settings,
            IndentDirection::Outdent,
        );
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// A formatting toggle (`editor:toggle-bold` and the rest): every
    /// selection is wrapped in `marker`, or loses the marker it is already
    /// wrapped in, as one undo step. A selection over several lines is
    /// wrapped line by line, blank lines left out, except by the comment
    /// toggle, which puts one `%%` pair around the whole of it. A bare
    /// caret takes the word it is on, or gets the pair with the caret
    /// between the halves when it is on none; the selection stays on the
    /// text it was on.
    pub fn toggle_wrap(&mut self, marker: &str) -> bool {
        self.toggle_wrap_colored(marker, None)
    }

    /// [`TextBuffer::toggle_wrap`] for `==`, with the colour one of the
    /// `editor:toggle-highlight-<colour>` commands carries.
    #[allow(
        clippy::too_many_lines,
        reason = "one selection walk covers strip, wrap, and recolour in one undo step"
    )]
    pub fn toggle_wrap_colored(&mut self, marker: &str, color: Option<HighlightColor>) -> bool {
        let cursors = self.cursors();
        let m = marker.len();
        let opener = format!("{marker}{}", color.map_or("", HighlightColor::emoji));
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut after = Vec::with_capacity(cursors.sels.len());
        // `apply_edits` wants the selections in post-edit coordinates, and
        // every earlier piece's markers have moved the later ones.
        let mut delta: isize = 0;
        let mut floor = 0;
        for sel in &cursors.sels {
            let reversed = sel.head < sel.anchor;
            let pieces = self.wrap_pieces(sel.range(), marker);
            // One line keeps the selection on its text; several keep it on
            // the whole of the wrapped text, markers included, so that a
            // second press finds a pair inside each line's part.
            let outer = pieces.len() > 1
                || pieces
                    .first()
                    .is_some_and(|piece| piece.start > sel.range().start);
            let sel_start = sel.range().start.saturating_add_signed(delta);
            let mut first: Option<usize> = None;
            let mut last = 0;
            for range in pieces {
                let shift = |at: usize| at.saturating_add_signed(delta);
                let (start, end) = match format::toggle_wrap_colored(
                    &self.text,
                    range.clone(),
                    marker,
                    color,
                    floor,
                ) {
                    format::Toggle::Strip(open, close) => {
                        let ends = if sel.range().is_empty() && !outer {
                            // A bare caret stays one, moved with the text
                            // the markers leave behind.
                            let head = sel.head;
                            let mut at = if head >= open.end {
                                head - open.len()
                            } else {
                                head.min(open.start)
                            };
                            if head >= close.end {
                                at -= close.len();
                            } else if head > close.start {
                                at -= head - close.start;
                            }
                            (shift(at), shift(at))
                        } else {
                            (shift(open.start), shift(close.start) - open.len())
                        };
                        floor = close.end;
                        delta -= isize::try_from(open.len() + close.len()).unwrap_or(0);
                        edits.push((open, String::new()));
                        edits.push((close, String::new()));
                        ends
                    }
                    format::Toggle::Wrap(range) => {
                        let ends = if outer {
                            (shift(range.start), shift(range.end) + opener.len() + m)
                        } else if sel.range().is_empty() {
                            // A bare caret that took the word stays a bare
                            // caret, where it was in the word.
                            let at = shift(sel.head) + opener.len();
                            (at, at)
                        } else {
                            (
                                shift(range.start) + opener.len(),
                                shift(range.end) + opener.len(),
                            )
                        };
                        floor = range.end;
                        delta += isize::try_from(opener.len() + m).unwrap_or(0);
                        // One edit over the whole piece rather than an
                        // insertion at each end: two markers at one offset
                        // would land in whichever order the sort chose.
                        let mut new = String::with_capacity(range.len() + opener.len() + m);
                        new.push_str(&opener);
                        new.push_str(&self.text[range.clone()]);
                        new.push_str(marker);
                        edits.push((range, new));
                        ends
                    }
                    format::Toggle::Recolor(emoji, with) => {
                        let grow = isize::try_from(with.len()).unwrap_or(0)
                            - isize::try_from(emoji.len()).unwrap_or(0);
                        let inner_start = shift(emoji.end).saturating_add_signed(grow);
                        let inner_end = shift(range.end.max(emoji.end)).saturating_add_signed(grow);
                        floor = range.end.max(emoji.end);
                        delta += grow;
                        edits.push((emoji, with.to_string()));
                        (inner_start, inner_end)
                    }
                };
                first.get_or_insert(start);
                last = end;
            }
            // Selected from before a marker, the selection keeps that start.
            let start = if outer {
                sel_start
            } else {
                first.unwrap_or(sel_start)
            };
            let end = last;
            after.push(Sel {
                anchor: if reversed { end } else { start },
                head: if reversed { start } else { end },
                goal: None,
            });
        }
        if edits.is_empty() {
            return false;
        }
        let after = Cursors {
            sels: after,
            primary: cursors.primary,
        };
        self.apply_edits(edits, &after, EditKind::Other);
        true
    }

    /// The pieces a toggle treats `range` as: the whole of it for the
    /// comment toggle; otherwise its part on each line, blank lines left
    /// out; and for a bare caret the word under it, unless the caret is
    /// between a pair of the marker, which the toggle takes out again.
    fn wrap_pieces(&self, range: Range<usize>, marker: &str) -> Vec<Range<usize>> {
        if range.is_empty() {
            let between = matches!(
                format::toggle_wrap(&self.text, range.clone(), marker, 0),
                format::Toggle::Strip(..)
            );
            if between {
                return vec![range];
            }
            let word = self.word_at(range.start);
            let on_word = self.class_at(word.start).is_some_and(|class| class != 0);
            return vec![if on_word { word } else { range }];
        }
        if marker == "%%" {
            return vec![range];
        }
        let first = self.cursor_at(range.start).line;
        let last = self.cursor_at(range.end).line;
        if first == last {
            // One whole list line is wrapped after its marker too.
            let line_range = self.line_range(first);
            let content = line_range.start + lists::parse_prefix(self.line_text(first)).content;
            let start = if range.start < content {
                content.min(range.end)
            } else {
                range.start
            };
            return std::iter::once(start..range.end).collect();
        }
        (first..=last)
            .filter_map(|line| {
                let line_range = self.line_range(line);
                let mut piece = range.start.max(line_range.start)..range.end.min(line_range.end);
                // A piece that starts inside a list item's prefix wraps the
                // item's own text, not its marker.
                let content = line_range.start + lists::parse_prefix(self.line_text(line)).content;
                if piece.start < content {
                    piece.start = content.min(piece.end);
                }
                (piece.start < piece.end && !self.text[piece.clone()].trim().is_empty())
                    .then_some(piece)
            })
            .collect()
    }

    /// `editor:toggle-checklist-status` (Mod+L): a checkbox on every
    /// selected line that has none, or the one it has flipped.
    pub fn toggle_checklist(&mut self) -> bool {
        let lines = self.selected_lines();
        let edits = format::checklist_plan(&self.text, &self.line_starts, lines);
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// `editor:cycle-list-checklist`: bullet -> `[ ]` -> `[x]` -> bullet on
    /// the selected lines.
    pub fn cycle_checklist(&mut self) -> bool {
        let lines = self.selected_lines();
        let edits = format::cycle_checklist_plan(&self.text, &self.line_starts, lines);
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// One of the six insert-block commands at the primary caret; the
    /// selection is ignored, as Obsidian ignores it.
    pub fn insert_block(&mut self, kind: format::BlockInsert) -> bool {
        let (edits, selection) =
            format::block_insert_plan(&self.text, &self.line_starts, self.head, kind);
        self.edit_many(edits, selection.end, Some(selection.start))
    }

    /// `editor:clear-formatting`: the markers inside every selection go,
    /// line prefixes included. A bare caret changes nothing.
    pub fn clear_formatting(&mut self) -> bool {
        let cursors = self.cursors();
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut after = Vec::with_capacity(cursors.sels.len());
        for sel in &cursors.sels {
            let own = format::clear_formatting_plan(&self.text, &self.line_starts, sel.range());
            edits.extend(own);
            after.push(*sel);
        }
        if edits.is_empty() {
            return false;
        }
        let after = Cursors {
            sels: after
                .into_iter()
                .map(|sel| Sel {
                    anchor: shifted(sel.anchor, &edits),
                    head: shifted(sel.head, &edits),
                    goal: None,
                })
                .collect(),
            primary: cursors.primary,
        };
        self.apply_edits(edits, &after, EditKind::Other);
        true
    }

    /// `editor:set-heading-<n>`: rewrites the selected lines' leading `#`s,
    /// or removes them when `level` is 0.
    pub fn set_heading(&mut self, level: u8) -> bool {
        let lines = self.selected_lines();
        let edits = format::heading_plan(&self.text, &self.line_starts, lines, level);
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// `editor:set-heading`: cycles the selected lines through body, heading 1
    /// through heading 6, then back to body.
    pub fn toggle_heading(&mut self) -> bool {
        let lines = self.selected_lines();
        let level = format::heading_level(self.line_text(lines.start));
        let next = if level == 0 {
            1
        } else if level < 6 {
            level.saturating_add(1)
        } else {
            0
        };
        self.set_heading(next)
    }

    /// `editor:toggle-bullet-list`, `-numbered-list` and `-blockquote`:
    /// adds the prefix to the selected lines, or takes it off when they all
    /// already have it.
    pub fn toggle_line_prefix(&mut self, kind: format::LinePrefix) -> bool {
        let lines = self.selected_lines();
        let edits = format::line_prefix_plan(&self.text, &self.line_starts, lines, kind);
        let (head, anchor) = (shifted(self.head, &edits), shifted(self.anchor, &edits));
        self.edit_many(edits, head, Some(anchor))
    }

    /// `editor:delete-paragraph`: removes the block of lines around the
    /// cursor, out to the blank line either side.
    pub fn delete_paragraph(&mut self) -> bool {
        let lines = self.selected_lines();
        let span = format::paragraph_span(&self.text, &self.line_starts, lines);
        if span.is_empty() {
            return false;
        }
        let at = span.start;
        self.edit_many(vec![(span, String::new())], at, None)
    }

    /// `editor:swap-line-up` and `-down`: moves the selected lines over the
    /// line above or below, carrying the selection with them.
    pub fn swap_lines(&mut self, direction: format::LineDirection) -> bool {
        let lines = self.selected_lines();
        let Some((edit, shift)) =
            format::swap_lines_plan(&self.text, &self.line_starts, lines, direction)
        else {
            return false;
        };
        let moved = |at: usize| at.saturating_add_signed(shift);
        let (head, anchor) = (moved(self.head), moved(self.anchor));
        self.edit_many(vec![edit], head, Some(anchor))
    }

    /// `editor:insert-link`, `-wikilink` and `-embed`: writes the link
    /// shape around every selection, with the caret where the target is
    /// typed.
    pub fn insert_link(&mut self, kind: format::LinkSyntax) -> bool {
        let cursors = self.cursors();
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        let mut after = Vec::with_capacity(cursors.sels.len());
        let mut delta: isize = 0;
        for sel in &cursors.sels {
            let range = sel.range();
            let (new, caret) = format::link_insertion(&self.text[range.clone()], kind);
            let at = range.start.saturating_add_signed(delta);
            after.push(Sel::at(at + caret));
            delta +=
                isize::try_from(new.len()).unwrap_or(0) - isize::try_from(range.len()).unwrap_or(0);
            edits.push((range, new));
        }
        let after = Cursors {
            sels: after,
            primary: cursors.primary,
        };
        self.apply_edits(edits, &after, EditKind::Other);
        true
    }

    /// *Add unique internal link*: `[[inner]]` over the primary selection,
    /// one undo step.
    pub fn insert_unique_link(&mut self, inner: &str) -> bool {
        let range = self.selection();
        let (new, selection) = format::unique_link_insertion(inner, range.len());
        let start = range.start;
        self.edit_many(
            vec![(range, new)],
            start + selection.end,
            Some(start + selection.start),
        )
    }

    /// Whether the cursor is in a table, which is what the table commands
    /// are offered for.
    #[must_use]
    pub fn in_table(&self) -> bool {
        table::table_at(&self.text, self.head).is_some()
    }

    /// Whether a table command would write anything at the cursor.
    #[must_use]
    pub fn table_command_applies(&self, cmd: table::TableCommand) -> bool {
        table::table_at(&self.text, self.head).is_some_and(|at| table::applies(&at, cmd))
    }

    /// Runs a table command at the cursor. The whole table is rewritten, as
    /// Obsidian rewrites it, and the cursor stays in the cell it was in.
    pub fn table_command(&mut self, cmd: table::TableCommand) -> bool {
        let Some(at) = table::table_at(&self.text, self.head) else {
            return false;
        };
        let Some(edit) = table::apply(&at, cmd) else {
            return false;
        };
        let cursor = at.span.start + edit.cursor;
        self.edit_many(vec![(at.span, edit.text)], cursor, None)
    }

    /// `editor:insert-table`: a blank line and an empty two-by-two table,
    /// with the cursor in the first header cell.
    pub fn insert_table(&mut self) -> bool {
        let edit = table::insert_table();
        let line = self.cursor().line;
        let at = self.line_range(line).end;
        let mut text = edit.text;
        let mut cursor = at + edit.cursor;
        if !self.line_text(line).trim().is_empty() {
            // A table cannot interrupt a longer paragraph, so without a
            // blank line of its own the block stays paragraph text.
            text.insert(0, '\n');
            cursor += 1;
        }
        if line + 1 < self.line_count() && self.line_text(line + 1).trim().is_empty() {
            // The line we insert before is blank already: one more newline
            // would leave two blank lines under the table.
            text.pop();
        }
        self.edit_many(vec![(at..at, text)], cursor, None)
    }

    /// The primary selection's text, empty when nothing is selected.
    #[must_use]
    pub fn selected_text(&self) -> &str {
        self.text.get(self.selection()).unwrap_or_default()
    }

    /// What each cursor copies: its selection, or its whole line when
    /// nothing is selected.
    #[must_use]
    pub fn copy_ranges(&self) -> Vec<Range<usize>> {
        self.cursors()
            .sels
            .iter()
            .map(|sel| {
                if !sel.is_empty() {
                    return sel.range();
                }
                let line = self.cursor_at(sel.head).line;
                let start = self.line_starts.get(line).copied().unwrap_or(0);
                let end = self
                    .line_starts
                    .get(line + 1)
                    .copied()
                    .unwrap_or(self.text.len());
                start..end
            })
            .collect()
    }

    /// The clipboard text for `ranges`: several cursors' texts joined with
    /// newlines.
    #[must_use]
    pub fn clipboard_text(&self, ranges: &[Range<usize>]) -> String {
        let parts: Vec<&str> = ranges
            .iter()
            .map(|range| self.text.get(range.clone()).unwrap_or_default())
            .collect();
        parts.join("\n")
    }

    /// Pastes `text` at every cursor; a clipboard with one line per cursor
    /// gives each its own line, the way a multi-cursor paste does.
    pub fn paste(&mut self, text: &str) -> bool {
        let text = text.replace("\r\n", "\n");
        let cursors = self.cursors();
        let lines: Vec<&str> = text.split('\n').collect();
        let count = cursors.sels.len();
        let edits = cursors
            .sels
            .iter()
            .enumerate()
            .map(|(index, sel)| {
                let piece = if count > 1 && lines.len() == count {
                    lines.get(index).copied().unwrap_or_default().to_string()
                } else {
                    text.clone()
                };
                (sel.range(), piece)
            })
            .collect();
        self.edit_all(edits, EditKind::Other)
    }
}

/// The start of the grapheme cluster before `at`, or `at` at the start.
///
/// Deletion and caret motion step by cluster because a
/// combining accent, a regional-indicator flag pair and a zero-width-joiner
/// emoji are each one character to whoever typed them.
#[must_use]
pub fn prev_grapheme_boundary(text: &str, at: usize) -> usize {
    let at = floor_char_boundary(text, at);
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    // The whole text is in hand, so the chunked-scan errors cannot happen
    // and `None` only means there is nothing before `at`.
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(at)
}

/// The end of the grapheme cluster at `at`, or `at` itself at the end of
/// the text.
#[must_use]
pub fn next_grapheme_boundary(text: &str, at: usize) -> usize {
    let at = floor_char_boundary(text, at);
    let mut cursor = GraphemeCursor::new(at, text.len(), true);
    cursor.next_boundary(text, 0).ok().flatten().unwrap_or(at)
}

/// `at`, moved back to the character boundary at or before it.
fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// `range` clamped to the text and back to character boundaries.
fn clamp_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = floor_char_boundary(text, range.start);
    let end = floor_char_boundary(text, range.end.max(range.start));
    start..end
}

/// 0 for whitespace, 1 for word characters, 2 for punctuation.
#[must_use]
pub fn char_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Cursors, EditKind, FileText, MAX_UNDO_STEPS, Pairing, Sel, TextBuffer, TypedOutcome,
        char_class,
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
}
