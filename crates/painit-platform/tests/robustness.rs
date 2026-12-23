//! Vaults in awkward states: unreadable parts, conflicts, moves, and links.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail loudly on broken fixtures"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use painit_core::{NotePath, ResyncRequirement, VaultChange};
use painit_platform::{
    FsVault, VaultWatcher, WatcherOptions, encrypt_folder, encrypt_note, git_commit_all,
    list_snapshots, load_vault_config, move_snapshots, rename_folder, save_snapshot,
    write_hotkeys_config, write_vault_config,
};
use tempfile::TempDir;

fn git(directory: &Path, arguments: &[&str]) -> Output {
    Command::new("git")
        .current_dir(directory)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(arguments)
        .output()
        .unwrap()
}

fn note(path: &str) -> NotePath {
    NotePath::parse(path).unwrap()
}

fn watch(directory: &Path, known: &[&str]) -> VaultWatcher {
    VaultWatcher::with_known_notes(
        directory,
        known.iter().map(|path| note(path)),
        WatcherOptions::new(Duration::from_millis(50)),
    )
    .unwrap()
}

/// Collects changes until `done` accepts them or three seconds have passed.
fn collect(watcher: &VaultWatcher, done: impl Fn(&[VaultChange]) -> bool) -> Vec<VaultChange> {
    let end = Instant::now() + Duration::from_secs(3);
    let mut all = Vec::new();
    while Instant::now() < end && !done(&all) {
        let batch = watcher.wait_for_change(Duration::from_millis(100)).unwrap();
        assert_eq!(batch.resync, ResyncRequirement::None);
        all.extend(batch.changes);
    }
    all
}

/// A repository whose merge left `a.md` with conflict markers.
fn conflicted_repository() -> TempDir {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "t"]);
    git(root, &["config", "user.email", "t@example.invalid"]);
    fs::write(root.join("a.md"), "base\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-qm", "base"]);
    git(root, &["checkout", "-qb", "other"]);
    fs::write(root.join("a.md"), "other\n").unwrap();
    git(root, &["commit", "-qam", "other"]);
    git(root, &["checkout", "-q", "main"]);
    fs::write(root.join("a.md"), "main\n").unwrap();
    git(root, &["commit", "-qam", "main"]);
    git(root, &["merge", "other"]);
    directory
}

fn unmerged(root: &Path) -> String {
    String::from_utf8(git(root, &["ls-files", "-u"]).stdout).unwrap()
}

#[test]
fn an_unreadable_folder_does_not_keep_the_vault_closed() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("a.md"), "a").unwrap();
    fs::create_dir(root.join("private")).unwrap();
    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o000)).unwrap();
    // Root ignores permissions, so there may be nothing to report.
    let readable = fs::read_dir(root.join("private")).is_ok();

    let scan = FsVault::new(root).unwrap().scan_with_fingerprints();

    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    let scan = scan.unwrap();
    assert_eq!(scan.notes.len(), 1);
    if !readable {
        assert_eq!(scan.unread.len(), 1);
        assert!(scan.unread.iter().all(|entry| entry.starts_with("private")));
    }
}

#[test]
fn a_commit_refuses_an_unresolved_merge_and_finishes_a_resolved_one() {
    let directory = conflicted_repository();
    let root = directory.path();
    assert_ne!(unmerged(root), "");

    let refused = git_commit_all(root, "note edits").unwrap_err();
    assert!(refused.to_string().contains("a.md"), "{refused}");
    assert_ne!(unmerged(root), "");

    fs::write(root.join("a.md"), "both\n").unwrap();
    git_commit_all(root, "merged").unwrap();
    assert_eq!(unmerged(root), "");
    let parents = git(root, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    let parents = String::from_utf8(parents.stdout).unwrap();
    assert_eq!(parents.split_whitespace().count(), 3, "a merge commit");
}

#[test]
fn hotkeys_that_cannot_be_read_survive_a_save() {
    let directory = TempDir::new().unwrap();
    let root = directory.path();
    fs::create_dir_all(root.join(".painit")).unwrap();
    let file = root.join(".painit/hotkeys.json");
    fs::write(
        &file,
        r#"{"a:one":[{"modifiers":["Mod"],"key":"B"}],"a:bad":[{"key":"Y"}],"a:two":[]}"#,
    )
    .unwrap();
    let mut config = load_vault_config(root).unwrap();
    assert_eq!(config.hotkeys.len(), 2);
    assert_eq!(config.diagnostics.len(), 1);

    write_vault_config(root, &config).unwrap();
    let saved = fs::read_to_string(&file).unwrap();
    for command in ["a:one", "a:bad", "a:two"] {
        assert!(saved.contains(command), "{saved}");
    }

    config.hotkeys.shift_remove("a:one");
    write_hotkeys_config(root, &config.hotkeys).unwrap();
    let saved = fs::read_to_string(&file).unwrap();
    assert!(!saved.contains("a:one"), "{saved}");
    assert!(saved.contains("a:bad"), "{saved}");
}

#[test]
fn encrypting_leaves_no_plaintext_behind() {
    let directory = TempDir::new().unwrap();
    let config = TempDir::new().unwrap();
    let root = directory.path();
    fs::write(root.join("Upper.MD"), "classified").unwrap();
    encrypt_folder(config.path(), root, "").unwrap();
    assert!(!root.join("Upper.MD").exists());
    assert!(root.join("Upper.MD.age").exists());

    save_snapshot(root, "a.md", "classified", 7).unwrap();
    move_snapshots(root, "a.md", "folder/b.md").unwrap();
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(root.join("folder/b.md"), "classified").unwrap();
    rename_folder(root, "folder", "moved").unwrap();
    assert_eq!(list_snapshots(root, "moved/b.md").unwrap().len(), 1);
    encrypt_note(config.path(), root, "moved/b.md").unwrap();
    let found = Command::new("grep")
        .args(["-rl", "classified", "."])
        .current_dir(root)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&found.stdout), "");
}

#[test]
fn a_note_moved_out_of_the_vault_is_reported_without_further_events() {
    let directory = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    fs::write(directory.path().join("a.md"), "a").unwrap();
    let watcher = watch(directory.path(), &["a.md"]);
    fs::rename(directory.path().join("a.md"), outside.path().join("a.md")).unwrap();
    let removed = VaultChange::Removed { path: note("a.md") };
    let changes = collect(&watcher, |changes| changes.contains(&removed));
    assert!(changes.contains(&removed), "{changes:?}");
}

#[test]
fn a_note_that_comes_back_is_not_reported_as_removed() {
    let directory = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    let inside = directory.path().join("a.md");
    let away = outside.path().join("a.md");
    fs::write(&inside, "a").unwrap();
    let watcher = watch(directory.path(), &["a.md"]);
    fs::rename(&inside, &away).unwrap();
    fs::rename(&away, &inside).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let changes = watcher.drain_changes().unwrap().changes;
    assert!(
        !changes.contains(&VaultChange::Removed { path: note("a.md") }),
        "{changes:?}"
    );
}

#[test]
fn the_watcher_does_not_follow_links_out_of_the_vault() {
    let directory = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    std::os::unix::fs::symlink(outside.path(), directory.path().join("link")).unwrap();
    let watcher = watch(directory.path(), &[]);
    fs::write(outside.path().join("secret.md"), "s").unwrap();
    fs::write(directory.path().join("own.md"), "o").unwrap();
    let own = VaultChange::Created {
        path: note("own.md"),
    };
    let changes = collect(&watcher, |changes| changes.contains(&own));
    assert_eq!(changes, vec![own]);
}

#[test]
fn new_notes_get_the_default_permissions_and_old_ones_keep_theirs() {
    use painit_core::{NoteContent, VaultStorage as _};

    let directory = TempDir::new().unwrap();
    let root = directory.path();
    let vault = FsVault::new(root).unwrap();
    let mode = |name: &str| fs::metadata(root.join(name)).unwrap().permissions().mode() & 0o777;
    fs::write(root.join("reference"), "").unwrap();
    vault
        .write_atomically(&note("new.md"), &NoteContent::new("x"))
        .unwrap();
    assert_eq!(mode("new.md"), mode("reference"));

    fs::set_permissions(root.join("new.md"), fs::Permissions::from_mode(0o600)).unwrap();
    vault
        .write_atomically(&note("new.md"), &NoteContent::new("y"))
        .unwrap();
    assert_eq!(mode("new.md"), 0o600);
}
