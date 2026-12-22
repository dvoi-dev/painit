//! Integration tests for debounced vault filesystem watches.

#![allow(
    clippy::expect_used,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;
use std::time::{Duration, Instant};

use painit_core::{NotePath, VaultChange, VaultChangeSource, VaultStorage};
use painit_platform::{FsVault, VaultWatcher, WatcherOptions};
use tempfile::TempDir;

fn note(path: &str) -> NotePath {
    NotePath::parse(path).expect("test note path should parse")
}

#[test]
fn watcher_delivers_create_modify_rename_and_delete_events() {
    let directory = TempDir::new().expect("temporary vault");
    let watcher = VaultWatcher::new(
        directory.path(),
        WatcherOptions::new(Duration::from_millis(100)),
    )
    .expect("watcher should start");
    let vault = FsVault::new(directory.path()).expect("vault should open");

    let source = note("alpha.md");
    let target = note("beta.md");
    vault
        .write_atomically(&source, &painit_core::NoteContent::new("one"))
        .expect("create note");
    wait_until(&watcher, Duration::from_secs(10), &|changes| {
        changes
            .iter()
            .any(|change| matches!(change, VaultChange::Created { path } if path == &source))
    });

    vault
        .write_atomically(&source, &painit_core::NoteContent::new("two"))
        .expect("modify note");
    // An atomic write replaces the file; Windows reports that as a fresh
    // create rather than a modify, which is an equally valid signal.
    wait_until(&watcher, Duration::from_secs(10), &|changes| {
        changes.iter().any(|change| {
            matches!(change, VaultChange::Modified { path } | VaultChange::Created { path } if path == &source)
        })
    });

    vault.rename(&source, &target).expect("rename note");
    wait_until(&watcher, Duration::from_secs(10), &|changes| {
        rename_observed(changes, &source, &target)
    });

    vault.remove(&target).expect("remove note");
    wait_until(&watcher, Duration::from_secs(10), &|changes| {
        changes
            .iter()
            .any(|change| matches!(change, VaultChange::Removed { path } if path == &target))
    });
}

#[test]
fn watcher_trait_drain_returns_buffered_events() {
    let directory = TempDir::new().expect("temporary vault");
    let watcher = VaultWatcher::new(
        directory.path(),
        WatcherOptions::new(Duration::from_millis(50)),
    )
    .expect("watcher should start");

    fs::write(directory.path().join("inbox.md"), "# Inbox\n").expect("write note");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let batch = VaultChangeSource::drain_changes(&watcher).expect("trait drain should succeed");
        if batch.changes.iter().any(
            |change| matches!(change, VaultChange::Created { path } if path.as_str() == "inbox.md"),
        ) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for watcher event"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn reseeded_notes_move_with_the_first_folder_rename() {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir(directory.path().join("Projects")).expect("folder");
    fs::write(directory.path().join("Projects/plan.md"), "# Plan\n").expect("note");
    let watcher = VaultWatcher::new(
        directory.path(),
        WatcherOptions::new(Duration::from_millis(50)),
    )
    .expect("watcher should start");
    // Let the worker reach its blocking wait before the notes are seeded.
    std::thread::sleep(Duration::from_millis(100));
    watcher.reseed_known_notes([note("Projects/plan.md")]);

    fs::rename(
        directory.path().join("Projects"),
        directory.path().join("Archive"),
    )
    .expect("external folder rename");
    wait_until(&watcher, Duration::from_secs(10), &|changes| {
        rename_observed(changes, &note("Projects/plan.md"), &note("Archive/plan.md"))
    });
}

fn rename_observed(changes: &[VaultChange], from: &NotePath, to: &NotePath) -> bool {
    if changes.iter().any(
        |change| matches!(change, VaultChange::Renamed { from: a, to: b } if a == from && b == to),
    ) {
        return true;
    }

    // Some backends split a rename into a remove/create pair; accept it only
    // when both halves are present in the same drained batch.
    let removed = changes
        .iter()
        .any(|change| matches!(change, VaultChange::Removed { path } if path == from));
    let created = changes
        .iter()
        .any(|change| matches!(change, VaultChange::Created { path } if path == to));
    removed && created
}

fn wait_until(
    watcher: &VaultWatcher,
    timeout: Duration,
    predicate: &impl Fn(&[VaultChange]) -> bool,
) -> Vec<VaultChange> {
    let deadline = Instant::now() + timeout;
    let mut observed = Vec::new();
    loop {
        let batch = watcher
            .wait_for_change(Duration::from_millis(250))
            .expect("watcher should not fail");
        observed.extend(batch.changes);
        if predicate(&observed) {
            return observed;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for watcher event; observed: {observed:?}"
        );
    }
}
