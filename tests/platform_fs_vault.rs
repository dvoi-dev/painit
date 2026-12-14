//! Integration tests for crash-safe vault persistence and scanning.

#![allow(
    clippy::expect_used,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;

use painit_core::{ContentDigest, NoteContent, NotePath, VaultScanner, VaultStorage};
#[cfg(unix)]
use painit_platform::{FileDiagnosticKind, PlatformError};
use painit_platform::{FsVault, VaultLayout};
use tempfile::TempDir;

fn note(path: &str) -> NotePath {
    NotePath::parse(path).expect("test note path should parse")
}

#[test]
fn atomic_write_read_rename_and_remove_round_trip() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    let source = note("journal/day-one.md");
    let target = note("archive/day-one.md");
    let content = NoteContent::new("# Day one\n\nFirst entry.\n");

    let digest = vault
        .write_atomically(&source, &content)
        .expect("atomic write should succeed");
    assert_eq!(digest, ContentDigest::of(content.as_str().as_bytes()));
    assert_eq!(vault.read(&source).expect("read should succeed"), content);

    let metadata = vault.metadata(&source).expect("metadata should succeed");
    assert_eq!(metadata.digest, digest);
    assert_eq!(
        metadata.len,
        u64::try_from(content.as_str().len()).expect("content length fits in u64")
    );

    vault
        .rename(&source, &target)
        .expect("rename should succeed");
    assert!(vault.read(&source).is_err());
    assert_eq!(vault.read(&target).expect("target should exist"), content);

    vault.remove(&target).expect("remove should succeed");
    assert!(matches!(
        vault.read(&target),
        Err(painit_core::VaultError::NotFound { .. })
    ));
}

#[test]
fn scanner_skips_internal_directories_and_reports_notes() {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join(".git")).expect(".git");
    fs::create_dir_all(directory.path().join(".painit/plugins")).expect(".painit");
    fs::create_dir_all(directory.path().join("notes")).expect("notes");
    fs::write(directory.path().join(".git/private.md"), "private").expect("git note");
    fs::write(directory.path().join(".painit/plugins/plugin.md"), "plugin").expect("plugin note");
    fs::write(directory.path().join("notes/alpha.md"), "alpha").expect("alpha");
    fs::write(directory.path().join("notes/beta.MD"), "beta").expect("beta");
    fs::write(directory.path().join("notes/readme.txt"), "text").expect("text file");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report().expect("scan should succeed");
    assert!(report.is_clean());
    assert_eq!(
        report.notes(),
        &[note("notes/alpha.md"), note("notes/beta.MD")]
    );
    assert_eq!(
        VaultScanner::scan(&vault).expect("trait scan"),
        vec![note("notes/alpha.md"), note("notes/beta.MD")]
    );
}

#[cfg(unix)]
#[test]
fn scanner_detects_symlink_cycles_and_non_utf8_names() {
    use std::os::unix::ffi::OsStringExt as _;
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join("loop")).expect("loop directory");
    fs::write(directory.path().join("loop/note.md"), "note").expect("note");
    symlink(
        directory.path().join("loop"),
        directory.path().join("loop/again"),
    )
    .expect("symlink cycle");

    let invalid_name = std::ffi::OsString::from_vec(b"bad-\xff.md".to_vec());
    // APFS (macOS) rejects non-UTF-8 names with EILSEQ; only assert the
    // diagnostic where the filesystem can actually hold such a name.
    let wrote_invalid_name = fs::write(directory.path().join(invalid_name), "invalid").is_ok();

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report().expect("scan should succeed");
    assert_eq!(report.notes(), &[note("loop/note.md")]);
    assert!(
        report
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.kind() == FileDiagnosticKind::SymlinkLoop })
    );
    if wrote_invalid_name {
        assert!(
            report
                .diagnostics()
                .iter()
                .any(|diagnostic| { diagnostic.kind() == FileDiagnosticKind::NonUtf8Path })
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn scanner_reports_permission_denied_entries_without_failing() {
    use std::os::unix::fs::PermissionsExt as _;

    let directory = TempDir::new().expect("temporary vault");
    let locked = directory.path().join("locked");
    fs::create_dir(&locked).expect("locked directory");
    fs::write(locked.join("hidden.md"), "hidden").expect("hidden note");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))
        .expect("remove directory permissions");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report();
    let trait_scan = VaultScanner::scan(&vault);

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755))
        .expect("restore directory permissions");
    let report = report.expect("scan should succeed despite an unreadable entry");

    if running_as_root() {
        return;
    }
    assert!(report.diagnostics().iter().any(|diagnostic| {
        diagnostic.kind() == FileDiagnosticKind::PermissionDenied && diagnostic.path() == locked
    }));
    assert!(matches!(trait_scan, Err(painit_core::VaultError::Io(_))));
}

#[cfg(target_os = "linux")]
fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|status| {
        status
            .lines()
            .find(|line| line.starts_with("Uid:"))
            .is_some_and(|line| line.split_whitespace().nth(1) == Some("0"))
    })
}

#[test]
fn layout_creates_metadata_directories_inside_the_vault() {
    let directory = TempDir::new().expect("temporary vault");
    let layout = VaultLayout::new(directory.path()).expect("layout should validate");
    layout
        .ensure_directories()
        .expect("metadata directories should be created");

    assert!(layout.metadata_dir().is_dir());
    assert!(layout.plugins_dir().is_dir());
    layout
        .ensure_directories()
        .expect("creating metadata directories should be idempotent");

    assert!(layout.ensure_inside(&layout.plugins_dir()).is_ok());
}

#[cfg(unix)]
#[test]
fn layout_rejects_symlinked_metadata_escape() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    let layout = VaultLayout::new(directory.path()).expect("layout should validate");
    symlink(outside.path(), directory.path().join(".painit")).expect("escape symlink");

    assert!(matches!(
        layout.ensure_directories(),
        Err(PlatformError::VaultPathEscape { .. })
    ));
}

#[test]
fn non_utf8_note_content_is_reported_as_not_utf8() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    let path = note("binary.md");
    fs::write(directory.path().join("binary.md"), [0xff_u8, 0xfe]).expect("binary note");

    assert!(matches!(
        vault.read(&path),
        Err(painit_core::VaultError::NotUtf8 { .. })
    ));
}

#[test]
fn rename_refuses_existing_target_and_reports_missing_source() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    let source = note("source.md");
    let target = note("target.md");
    fs::write(directory.path().join("source.md"), "source").expect("source note");
    fs::write(directory.path().join("target.md"), "target").expect("target note");

    assert!(matches!(
        VaultStorage::rename(&vault, &source, &target),
        Err(painit_core::VaultError::AlreadyExists { .. })
    ));
    assert_eq!(
        fs::read_to_string(directory.path().join("source.md")).expect("source stays"),
        "source"
    );

    let missing = note("missing.md");
    assert!(matches!(
        VaultStorage::rename(&vault, &missing, &note("fresh.md")),
        Err(painit_core::VaultError::NotFound { .. })
    ));
}

#[test]
fn remove_reports_missing_notes() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    assert!(matches!(
        VaultStorage::remove(&vault, &note("missing.md")),
        Err(painit_core::VaultError::NotFound { .. })
    ));
}

#[cfg(unix)]
#[test]
fn scanner_skips_escaped_symlinks_without_failing_the_scan() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    fs::write(outside.path().join("external.md"), "outside").expect("outside note");
    symlink(outside.path(), directory.path().join("escaped")).expect("escaped directory");
    symlink(
        outside.path().join("external.md"),
        directory.path().join("leak.md"),
    )
    .expect("escaped file");
    symlink(outside.path(), outside.path().join("cycle")).expect("outside cycle");
    fs::write(directory.path().join("inside.md"), "inside").expect("inside note");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report().expect("scan should succeed");
    assert_eq!(report.notes(), &[note("inside.md")]);
    assert!(report.diagnostics().iter().any(|diagnostic| {
        diagnostic.kind() == FileDiagnosticKind::EscapedSymlink
            && diagnostic.path().ends_with("escaped")
    }));
    assert!(report.diagnostics().iter().any(|diagnostic| {
        diagnostic.kind() == FileDiagnosticKind::EscapedSymlink
            && diagnostic.path().ends_with("leak.md")
    }));
    assert_eq!(
        VaultScanner::scan(&vault).expect("escaped symlinks are non-blocking"),
        vec![note("inside.md")]
    );
}

#[cfg(unix)]
#[test]
fn storage_rejects_symlinked_parents_and_symlinked_targets() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    fs::write(outside.path().join("target.md"), "outside").expect("outside note");
    symlink(outside.path(), directory.path().join("sub")).expect("symlinked parent");
    symlink(
        outside.path().join("target.md"),
        directory.path().join("link.md"),
    )
    .expect("symlinked target");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let content = NoteContent::new("replacement");

    assert!(
        vault
            .write_atomically(&note("sub/new.md"), &content)
            .is_err()
    );
    assert!(!outside.path().join("new.md").exists());
    assert!(
        fs::read_dir(outside.path())
            .expect("outside directory")
            .all(|entry| !entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .starts_with(".painit-tmp-"))
    );

    assert!(vault.read(&note("sub/target.md")).is_err());
    assert!(vault.metadata(&note("sub/target.md")).is_err());
    assert!(vault.remove(&note("sub/target.md")).is_err());
    assert!(outside.path().join("target.md").exists());
    assert!(
        vault
            .rename(&note("sub/target.md"), &note("moved.md"))
            .is_err()
    );

    vault
        .write_atomically(&note("inside.md"), &content)
        .expect("inside write");
    assert!(
        vault
            .rename(&note("inside.md"), &note("sub/target.md"))
            .is_err()
    );
    assert!(directory.path().join("inside.md").exists());
    assert_eq!(
        fs::read_to_string(outside.path().join("target.md")).expect("outside note"),
        "outside"
    );

    assert!(vault.read(&note("link.md")).is_err());
    assert!(vault.metadata(&note("link.md")).is_err());
    assert!(vault.write_atomically(&note("link.md"), &content).is_err());
    assert!(vault.remove(&note("link.md")).is_err());
    assert!(vault.rename(&note("link.md"), &note("moved.md")).is_err());
    assert!(vault.rename(&note("inside.md"), &note("link.md")).is_err());
    assert!(directory.path().join("link.md").symlink_metadata().is_ok());
    assert_eq!(
        fs::read_to_string(outside.path().join("target.md")).expect("outside note"),
        "outside"
    );
}

#[cfg(unix)]
#[test]
fn storage_rejects_dangling_symlinked_targets() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    symlink(
        outside.path().join("missing.md"),
        directory.path().join("dangling.md"),
    )
    .expect("dangling symlink");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let content = NoteContent::new("replacement");

    assert!(vault.read(&note("dangling.md")).is_err());
    assert!(vault.metadata(&note("dangling.md")).is_err());
    assert!(
        vault
            .write_atomically(&note("dangling.md"), &content)
            .is_err()
    );
    assert!(vault.remove(&note("dangling.md")).is_err());
    assert!(!outside.path().join("missing.md").exists());
    assert!(
        directory
            .path()
            .join("dangling.md")
            .symlink_metadata()
            .is_ok()
    );
}

#[cfg(unix)]
#[test]
fn layout_rejects_dangling_metadata_symlink() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    let layout = VaultLayout::new(directory.path()).expect("layout should validate");
    symlink(
        outside.path().join("missing"),
        directory.path().join(".painit"),
    )
    .expect("dangling metadata symlink");

    assert!(matches!(
        layout.ensure_directories(),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(!outside.path().join("missing").exists());
}

#[test]
fn layout_create_initializes_a_missing_root() {
    let directory = TempDir::new().expect("temporary parent");
    let root = directory.path().join("nested/vault");

    let layout = VaultLayout::create(&root).expect("create vault layout");

    assert_eq!(layout.root(), root.canonicalize().expect("canonical root"));
    assert!(layout.metadata_dir().is_dir());
    assert!(layout.plugins_dir().is_dir());
}

#[test]
fn scanner_discovers_attachments_while_excluding_hidden_paths() {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join("Boards")).expect("boards");
    fs::create_dir_all(directory.path().join("Views")).expect("views");
    fs::create_dir_all(directory.path().join("Assets")).expect("assets");
    fs::create_dir_all(directory.path().join(".git")).expect("git");
    fs::create_dir_all(directory.path().join(".painit")).expect("painit");
    fs::create_dir_all(directory.path().join(".obsidian")).expect("obsidian");

    fs::write(directory.path().join("Boards/ideas.canvas"), "{}").expect("canvas");
    fs::write(directory.path().join("Views/reading.base"), "views: []").expect("base");
    fs::write(directory.path().join("Assets/photo.png"), "png").expect("png");
    fs::write(directory.path().join(".DS_Store"), "junk").expect("ds_store");
    fs::write(directory.path().join(".git/config"), "git").expect("git config");
    fs::write(directory.path().join(".painit/app.json"), "{}").expect("painit app");
    fs::write(directory.path().join(".obsidian/app.json"), "{}").expect("obsidian app");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report().expect("scan should succeed");
    assert!(report.is_clean());
    assert_eq!(
        report.attachments(),
        &[
            "Assets/photo.png".to_owned(),
            "Boards/ideas.canvas".to_owned(),
            "Views/reading.base".to_owned(),
        ]
    );

    let (notes, attachments) = vault
        .scan_with_attachments()
        .expect("scan_with_attachments should succeed");
    assert_eq!(notes, [] as [painit_core::NotePath; 0]);
    assert_eq!(attachments, report.attachments());
}
