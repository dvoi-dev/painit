//! Git repository status, file history, and diff models.
//!
//! The platform crate runs Git and reads repository objects. This module owns
//! the data shapes the UI renders and the pure logic behind them: parsing a
//! unified diff into hunks and lines, and producing a unified diff between two
//! text revisions without touching the filesystem.

use similar::{ChangeTag, TextDiff};

/// Kind of change for one path in the working tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitChangeKind {
    /// A new file in the index.
    Added,
    /// A tracked file changed in the index or working tree.
    Modified,
    /// A tracked file was removed.
    Deleted,
    /// A tracked file was renamed or moved.
    Renamed,
    /// A file that Git does not track yet.
    Untracked,
    /// A merge conflict or unmerged path.
    Conflicted,
}

impl GitChangeKind {
    /// Single-letter badge shown in the Git manager.
    #[must_use]
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflicted => "!",
        }
    }

    /// Human-readable label for the change.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Modified => "Modified",
            Self::Deleted => "Deleted",
            Self::Renamed => "Renamed",
            Self::Untracked => "Untracked",
            Self::Conflicted => "Conflicted",
        }
    }
}

/// One changed path in the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusEntry {
    /// Vault-relative path using `/` separators.
    pub path: String,
    /// Kind of change.
    pub kind: GitChangeKind,
    /// Previous path for a rename or move.
    pub original_path: Option<String>,
}

/// Working tree status of the repository containing a vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitStatus {
    /// Current branch name, or `None` when HEAD is detached.
    pub branch: Option<String>,
    /// Full commit id of HEAD, or `None` for a repository without commits.
    pub head: Option<String>,
    /// Changed paths, sorted by path.
    pub entries: Vec<GitStatusEntry>,
}

impl GitStatus {
    /// Returns whether the working tree has no changes.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One commit in a file's version history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommit {
    /// Full hexadecimal commit id.
    pub id: String,
    /// First line of the commit message.
    pub summary: String,
    /// Author name.
    pub author: String,
    /// Author time in seconds since the Unix epoch.
    pub timestamp: i64,
}

impl GitCommit {
    /// Short commit id used in compact lists.
    #[must_use]
    pub fn short_id(&self) -> &str {
        short_commit_id(&self.id)
    }
}

/// Returns the abbreviated form of a commit id.
#[must_use]
pub fn short_commit_id(id: &str) -> &str {
    id.get(..7).unwrap_or(id)
}

/// Kind of one line inside a diff hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffLineKind {
    /// Unchanged context line.
    Context,
    /// Line present only in the new revision.
    Added,
    /// Line present only in the old revision.
    Removed,
}

impl DiffLineKind {
    /// The unified-diff prefix character for this line.
    #[must_use]
    pub const fn marker(self) -> char {
        match self {
            Self::Context => ' ',
            Self::Added => '+',
            Self::Removed => '-',
        }
    }
}

/// One rendered line of a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// Whether the line is context, added, or removed.
    pub kind: DiffLineKind,
    /// Line number in the old revision, when the line exists there.
    pub old_line: Option<u32>,
    /// Line number in the new revision, when the line exists there.
    pub new_line: Option<u32>,
    /// Line text without its trailing newline or diff prefix.
    pub text: String,
}

/// A contiguous run of changed lines with surrounding context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    /// First old line covered by the hunk.
    pub old_start: u32,
    /// Number of old lines covered by the hunk.
    pub old_count: u32,
    /// First new line covered by the hunk.
    pub new_start: u32,
    /// Number of new lines covered by the hunk.
    pub new_count: u32,
    /// Lines in the hunk.
    pub lines: Vec<DiffLine>,
}

impl DiffHunk {
    /// Header text in unified-diff form.
    #[must_use]
    pub fn header(&self) -> String {
        format!(
            "@@ -{},{} +{},{} @@",
            self.old_start, self.old_count, self.new_start, self.new_count
        )
    }
}

/// Structured diff for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// Vault-relative path of the file.
    pub path: String,
    /// Previous path when the file was renamed.
    pub old_path: Option<String>,
    /// Label of the old revision, such as `HEAD` or a commit id.
    pub old_revision: String,
    /// Label of the new revision, such as `working tree` or a commit id.
    pub new_revision: String,
    /// Parsed hunks in file order.
    pub hunks: Vec<DiffHunk>,
    /// Whether Git reported the file as binary.
    pub is_binary: bool,
    /// Whether the file is new in the new revision.
    pub is_new: bool,
    /// Whether the file was deleted in the new revision.
    pub is_deleted: bool,
    /// Number of added lines across all hunks.
    pub additions: usize,
    /// Number of removed lines across all hunks.
    pub deletions: usize,
}

impl FileDiff {
    /// Returns whether there is anything to show.
    #[must_use]
    pub const fn has_changes(&self) -> bool {
        self.is_binary || !self.hunks.is_empty()
    }
}

/// Builds a structured diff between two text revisions.
///
/// `old` is `None` for a new file and `new` is `None` for a deleted file.
/// Files are compared line by line with three lines of context.
#[must_use]
pub fn diff_text(
    path: &str,
    old: Option<&str>,
    new: Option<&str>,
    old_revision: &str,
    new_revision: &str,
) -> FileDiff {
    let old_text = old.unwrap_or_default();
    let new_text = new.unwrap_or_default();
    let text_diff = TextDiff::from_lines(old_text, new_text);
    let mut hunks = Vec::new();
    for group in text_diff.grouped_ops(3) {
        let Some(first_op) = group.first() else {
            continue;
        };
        let Some(last_op) = group.last() else {
            continue;
        };
        let old_range = first_op.old_range().start..last_op.old_range().end;
        let new_range = first_op.new_range().start..last_op.new_range().end;
        let old_count = u32_from_usize(old_range.end.saturating_sub(old_range.start));
        let new_count = u32_from_usize(new_range.end.saturating_sub(new_range.start));
        let old_start = hunk_start(old_range.start, old_count);
        let new_start = hunk_start(new_range.start, new_count);
        let mut lines = Vec::new();
        for operation in &group {
            for change in text_diff.iter_changes(operation) {
                let text = strip_line_ending(change.value());
                let line = match change.tag() {
                    ChangeTag::Delete => DiffLine {
                        kind: DiffLineKind::Removed,
                        old_line: change.old_index().map(|index| u32_from_usize(index + 1)),
                        new_line: None,
                        text,
                    },
                    ChangeTag::Insert => DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: change.new_index().map(|index| u32_from_usize(index + 1)),
                        text,
                    },
                    ChangeTag::Equal => DiffLine {
                        kind: DiffLineKind::Context,
                        old_line: change.old_index().map(|index| u32_from_usize(index + 1)),
                        new_line: change.new_index().map(|index| u32_from_usize(index + 1)),
                        text,
                    },
                };
                lines.push(line);
            }
        }
        hunks.push(DiffHunk {
            old_start,
            old_count,
            new_start,
            new_count,
            lines,
        });
    }
    let (additions, deletions) = count_changes(&hunks);
    FileDiff {
        path: path.to_owned(),
        old_path: None,
        old_revision: old_revision.to_owned(),
        new_revision: new_revision.to_owned(),
        hunks,
        is_binary: false,
        is_new: old.is_none(),
        is_deleted: new.is_none(),
        additions,
        deletions,
    }
}

/// Parses one file's unified diff output into structured hunks.
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "a single pass over Git's headers, hunks, and lines keeps the parser state together"
)]
pub fn parse_unified_diff(
    text: &str,
    path: &str,
    old_revision: &str,
    new_revision: &str,
) -> FileDiff {
    let mut hunks = Vec::new();
    let mut current: Option<DiffHunk> = None;
    let mut old_line = 0_u32;
    let mut new_line = 0_u32;
    let mut is_binary = false;
    let mut is_new = false;
    let mut is_deleted = false;
    let mut old_path = None;
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("diff --git ") {
            if let Some(hunk) = current.take() {
                hunks.push(hunk);
            }
            continue;
        }
        if line.starts_with("new file mode ") {
            is_new = true;
            continue;
        }
        if line.starts_with("deleted file mode ") {
            is_deleted = true;
            continue;
        }
        if line.starts_with("Binary files ") || line == "GIT binary patch" {
            is_binary = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("rename from ") {
            old_path = Some(rest.to_owned());
            continue;
        }
        if line == "--- /dev/null" {
            is_new = true;
            continue;
        }
        if line == "+++ /dev/null" {
            is_deleted = true;
            continue;
        }
        if let Some(hunk) = parse_hunk_header(line) {
            if let Some(previous) = current.take() {
                hunks.push(previous);
            }
            old_line = hunk.old_start;
            new_line = hunk.new_start;
            current = Some(hunk);
            continue;
        }
        let Some(hunk) = current.as_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix('+') {
            hunk.lines.push(DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(new_line),
                text: rest.to_owned(),
            });
            new_line = new_line.saturating_add(1);
        } else if let Some(rest) = line.strip_prefix('-') {
            hunk.lines.push(DiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_line),
                new_line: None,
                text: rest.to_owned(),
            });
            old_line = old_line.saturating_add(1);
        } else if let Some(rest) = line.strip_prefix(' ') {
            hunk.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_line),
                new_line: Some(new_line),
                text: rest.to_owned(),
            });
            old_line = old_line.saturating_add(1);
            new_line = new_line.saturating_add(1);
        } else if line.starts_with('\\') {
            // "\ No newline at end of file" describes the preceding line.
        } else if line.is_empty() {
            hunk.lines.push(DiffLine {
                kind: DiffLineKind::Context,
                old_line: Some(old_line),
                new_line: Some(new_line),
                text: String::new(),
            });
            old_line = old_line.saturating_add(1);
            new_line = new_line.saturating_add(1);
        } else {
            let finished = current.take();
            if let Some(finished) = finished {
                hunks.push(finished);
            }
        }
    }
    if let Some(hunk) = current.take() {
        hunks.push(hunk);
    }
    let (additions, deletions) = count_changes(&hunks);
    FileDiff {
        path: path.to_owned(),
        old_path,
        old_revision: old_revision.to_owned(),
        new_revision: new_revision.to_owned(),
        hunks,
        is_binary,
        is_new,
        is_deleted,
        additions,
        deletions,
    }
}

/// Parses a hunk header such as `@@ -1,2 +1,3 @@`.
fn parse_hunk_header(line: &str) -> Option<DiffHunk> {
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let inner = &rest[..end];
    let mut parts = inner.split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let (old_start, old_count) = parse_hunk_range(old)?;
    let (new_start, new_count) = parse_hunk_range(new)?;
    Some(DiffHunk {
        old_start,
        old_count,
        new_start,
        new_count,
        lines: Vec::new(),
    })
}

/// Parses `start,count` or `start` from a hunk header range.
fn parse_hunk_range(range: &str) -> Option<(u32, u32)> {
    match range.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((range.parse().ok()?, 1)),
    }
}

/// Converts a 0-based range start into the 1-based unified-diff start line.
fn hunk_start(start: usize, count: u32) -> u32 {
    if count == 0 {
        u32_from_usize(start)
    } else {
        u32_from_usize(start.saturating_add(1))
    }
}

/// Counts added and removed lines across hunks.
fn count_changes(hunks: &[DiffHunk]) -> (usize, usize) {
    let mut additions = 0_usize;
    let mut deletions = 0_usize;
    for line in hunks.iter().flat_map(|hunk| &hunk.lines) {
        match line.kind {
            DiffLineKind::Added => additions = additions.saturating_add(1),
            DiffLineKind::Removed => deletions = deletions.saturating_add(1),
            DiffLineKind::Context => {}
        }
    }
    (additions, deletions)
}

/// Removes the trailing newline and carriage return from a diff line.
fn strip_line_ending(line: &str) -> String {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line).to_owned()
}

/// Converts a line index to `u32`, saturating at the maximum.
fn u32_from_usize(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::{
        DiffLineKind, FileDiff, GitChangeKind, GitCommit, GitStatus, diff_text, parse_unified_diff,
        short_commit_id,
    };

    #[test]
    fn diff_text_marks_new_and_deleted_files() {
        let added = diff_text("note.md", None, Some("one\ntwo\n"), "", "working tree");
        assert!(added.is_new);
        assert!(!added.is_deleted);
        assert_eq!(added.additions, 2);
        assert_eq!(added.deletions, 0);
        let lines: Vec<_> = added.hunks.iter().flat_map(|hunk| &hunk.lines).collect();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.kind == DiffLineKind::Added));
        let first = lines.first().expect("the first added line");
        assert_eq!(first.text, "one");
        assert_eq!(first.new_line, Some(1));

        let deleted = diff_text("note.md", Some("one\n"), None, "HEAD", "working tree");
        assert!(deleted.is_deleted);
        assert_eq!(deleted.deletions, 1);
    }

    #[test]
    fn diff_text_groups_changes_with_context() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nb\nc\nd\nE\nf\ng\nh\ni\nj\n";
        let diff = diff_text("note.md", Some(old), Some(new), "HEAD", "working tree");
        assert!(!diff.is_new);
        assert!(!diff.is_deleted);
        assert_eq!(diff.additions, 1);
        assert_eq!(diff.deletions, 1);
        assert_eq!(diff.hunks.len(), 1);
        let hunk = diff.hunks.first().expect("one hunk");
        assert_eq!(hunk.old_start, 2);
        assert_eq!(hunk.old_count, 7);
        assert_eq!(hunk.new_start, 2);
        assert_eq!(hunk.new_count, 7);
        assert!(hunk.lines.iter().any(|line| {
            line.kind == DiffLineKind::Removed && line.old_line == Some(5) && line.text == "e"
        }));
        assert!(hunk.lines.iter().any(|line| {
            line.kind == DiffLineKind::Added && line.new_line == Some(5) && line.text == "E"
        }));
        assert!(
            hunk.lines
                .iter()
                .any(|line| line.kind == DiffLineKind::Context && line.text == "d")
        );
    }

    #[test]
    fn identical_revisions_produce_no_hunks() {
        let diff = diff_text("note.md", Some("same\n"), Some("same\n"), "a", "b");
        assert_eq!(diff.hunks.len(), 0);
        assert!(!diff.has_changes());
    }

    #[test]
    fn parse_unified_diff_reads_git_headers_and_hunks() {
        let patch = "\
diff --git a/notes/a.md b/notes/a.md
index 1111111..2222222 100644
--- a/notes/a.md
+++ b/notes/a.md
@@ -1,3 +1,4 @@
 one
-two
+two changed
+three
 four
";
        let diff = parse_unified_diff(patch, "notes/a.md", "HEAD", "working tree");
        assert_eq!(diff.path, "notes/a.md");
        assert_eq!(diff.additions, 2);
        assert_eq!(diff.deletions, 1);
        assert_eq!(diff.hunks.len(), 1);
        let hunk = diff.hunks.first().expect("one hunk");
        assert_eq!(hunk.old_start, 1);
        assert_eq!(hunk.old_count, 3);
        assert_eq!(hunk.new_start, 1);
        assert_eq!(hunk.new_count, 4);
        assert_eq!(hunk.header(), "@@ -1,3 +1,4 @@");
        assert_eq!(hunk.lines.len(), 5);
        let removed = hunk.lines.get(1).expect("the removed line");
        assert_eq!(removed.kind, DiffLineKind::Removed);
        let added = hunk.lines.get(2).expect("the added line");
        assert_eq!(added.kind, DiffLineKind::Added);
        assert_eq!(added.new_line, Some(2));
        let context = hunk.lines.get(4).expect("the trailing context line");
        assert_eq!(context.old_line, Some(3));
    }

    #[test]
    fn parse_unified_diff_detects_new_deleted_renamed_and_binary_files() {
        let added = "\
diff --git a/new.md b/new.md
new file mode 100644
--- /dev/null
+++ b/new.md
@@ -0,0 +1,2 @@
+one
+two
";
        let diff = parse_unified_diff(added, "new.md", "", "abc1234");
        assert!(diff.is_new);
        assert!(!diff.is_deleted);
        assert_eq!(diff.additions, 2);

        let deleted = "\
deleted file mode 100644
--- a/old.md
+++ /dev/null
@@ -1,1 +0,0 @@
-gone
";
        let diff = parse_unified_diff(deleted, "old.md", "abc1234", "working tree");
        assert!(diff.is_deleted);
        assert_eq!(diff.deletions, 1);

        let renamed = "\
rename from notes/old.md
rename to notes/new.md
@@ -1 +1 @@
-a
+b
";
        let diff = parse_unified_diff(renamed, "notes/new.md", "abc1234", "working tree");
        assert_eq!(diff.old_path.as_deref(), Some("notes/old.md"));
        assert_eq!(diff.additions, 1);
        assert_eq!(diff.deletions, 1);

        let binary = "diff --git a/a.png b/a.png\nBinary files a/a.png and b/a.png differ\n";
        let diff = parse_unified_diff(binary, "a.png", "HEAD", "working tree");
        assert!(diff.is_binary);
        assert!(diff.has_changes());
    }

    #[test]
    fn status_and_commit_helpers_are_stable() {
        let clean = GitStatus::default();
        assert!(clean.is_clean());
        assert_eq!(GitChangeKind::Renamed.badge(), "R");
        assert_eq!(GitChangeKind::Untracked.label(), "Untracked");
        let commit = GitCommit {
            id: "1234567890abcdef".to_owned(),
            summary: "Add note".to_owned(),
            author: "Tester".to_owned(),
            timestamp: 1_700_000_000,
        };
        assert_eq!(commit.short_id(), "1234567");
        assert_eq!(short_commit_id("abc"), "abc");
        let empty = FileDiff::default();
        assert!(!empty.has_changes());
    }
}
