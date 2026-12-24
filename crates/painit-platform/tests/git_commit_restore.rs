//! Real Git commit and version-restore flows through the platform API.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail loudly on broken fixtures"
)]

use std::fs;
use std::path::Path;
use std::process::Command;

use painit_core::git::GitChangeKind;
use painit_core::{NoteContent, NotePath, VaultStorage as _};
use painit_platform::{
    FsVault, git_commit_all, git_file_at_revision, git_file_diff, git_file_history, git_init,
    git_status,
};
use tempfile::TempDir;

fn git(root: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .current_dir(root)
        .args(arguments)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn configure_identity(root: &Path) {
    git(root, &["config", "user.name", "Test User"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "commit.gpgsign", "false"]);
}

fn note(path: &str) -> NotePath {
    NotePath::parse(path).expect("test note path should parse")
}

#[test]
fn commit_and_restore_a_note_version_round_trip() {
    let directory = TempDir::new().expect("temporary repository");
    let root = directory.path();
    git_init(root).expect("init repository");
    configure_identity(root);
    let vault = FsVault::new(root).expect("vault should open");

    let path = note("journal/day-one.md");
    let first_content = NoteContent::new("# Day one\n\nFirst entry.\n");
    vault
        .write_atomically(&path, &first_content)
        .expect("write first version");
    let first = git_commit_all(root, "Add day one").expect("first commit");
    assert_eq!(first.summary, "Add day one");
    assert_eq!(first.author, "Test User");
    let clean = git_status(root).expect("status").expect("repository");
    assert!(clean.is_clean());
    assert_eq!(clean.head.as_deref(), Some(first.id.as_str()));

    let second_content = NoteContent::new("# Day one\n\nSecond entry.\n");
    vault
        .write_atomically(&path, &second_content)
        .expect("write second version");
    let modified = git_status(root).expect("status").expect("repository");
    assert_eq!(modified.entries.len(), 1);
    let entry = modified.entries.first().expect("one changed path");
    assert_eq!(entry.path, "journal/day-one.md");
    assert_eq!(entry.kind, GitChangeKind::Modified);
    let second = git_commit_all(root, "Revise day one").expect("second commit");

    let history = git_file_history(root, "journal/day-one.md").expect("history");
    assert_eq!(
        history
            .iter()
            .map(|commit| commit.id.as_str())
            .collect::<Vec<_>>(),
        vec![second.id.as_str(), first.id.as_str()]
    );

    // The Git manager restores a selected version by reading it from the
    // commit and writing it back into the vault.
    let restored = git_file_at_revision(root, "journal/day-one.md", &first.id)
        .expect("read first version")
        .expect("first version has Markdown content");
    assert_eq!(restored, first_content.as_str());
    vault
        .write_atomically(&path, &NoteContent::new(restored))
        .expect("restore note");
    let dirty = git_status(root).expect("status").expect("repository");
    assert_eq!(
        dirty.entries.first().expect("restored change").kind,
        GitChangeKind::Modified
    );
    let restore = git_commit_all(root, "Restore day one").expect("restore commit");
    assert_eq!(
        vault.read(&path).expect("read restored note").as_str(),
        first_content.as_str()
    );
    assert_eq!(
        git_file_at_revision(root, "journal/day-one.md", &restore.id)
            .expect("read restored commit")
            .as_deref(),
        Some(first_content.as_str())
    );
    assert_eq!(
        git_file_history(root, "journal/day-one.md")
            .expect("history")
            .len(),
        3
    );

    let diff =
        git_file_diff(root, "journal/day-one.md", Some(&restore.id)).expect("restore commit diff");
    assert_eq!(diff.old_path, None);
    assert!(!diff.is_new);
    assert_eq!(diff.additions, 1);
    assert_eq!(diff.deletions, 1);
    let clean = git_status(root).expect("status").expect("repository");
    assert!(clean.is_clean());
}

#[test]
fn restore_reads_a_version_from_before_a_rename() {
    let directory = TempDir::new().expect("temporary repository");
    let root = directory.path();
    git_init(root).expect("init repository");
    configure_identity(root);
    let vault = FsVault::new(root).expect("vault should open");

    fs::write(root.join("note.md"), "one\ntwo\n").expect("write note");
    let first = git_commit_all(root, "Add note").expect("first commit");
    fs::write(root.join("note.md"), "one\ntwo\nthree\n").expect("extend note");
    let second = git_commit_all(root, "Extend note").expect("second commit");
    git(root, &["mv", "note.md", "renamed.md"]);
    let renamed = git_commit_all(root, "Rename note").expect("rename commit");

    let history = git_file_history(root, "renamed.md").expect("history");
    assert_eq!(
        history
            .iter()
            .map(|commit| commit.summary.as_str())
            .collect::<Vec<_>>(),
        vec!["Rename note", "Extend note", "Add note"]
    );
    assert_eq!(
        git_file_at_revision(root, "renamed.md", &first.id)
            .expect("read pre-rename version")
            .as_deref(),
        Some("one\ntwo\n")
    );
    assert_eq!(
        git_file_at_revision(root, "renamed.md", &second.id)
            .expect("read pre-rename version")
            .as_deref(),
        Some("one\ntwo\nthree\n")
    );

    let restored = git_file_at_revision(root, "renamed.md", &first.id)
        .expect("read pre-rename version")
        .expect("first version has content");
    vault
        .write_atomically(&note("renamed.md"), &NoteContent::new(restored))
        .expect("restore renamed note");
    let restore = git_commit_all(root, "Restore renamed note").expect("restore commit");
    assert_eq!(
        fs::read_to_string(root.join("renamed.md")).expect("working tree note"),
        "one\ntwo\n"
    );
    assert_eq!(
        git_file_at_revision(root, "renamed.md", &restore.id)
            .expect("read restore commit")
            .as_deref(),
        Some("one\ntwo\n")
    );

    let rename_diff =
        git_file_diff(root, "renamed.md", Some(&renamed.id)).expect("rename commit diff");
    assert_eq!(rename_diff.old_path.as_deref(), Some("note.md"));
    assert_eq!(rename_diff.additions, 0);
    assert_eq!(rename_diff.deletions, 0);
}
