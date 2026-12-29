//! Integration tests for vault backup, restore, and static HTML export.

#![allow(
    clippy::expect_used,
    reason = "integration test helpers panic on invalid fixtures by design"
)]

use std::fs;
use std::path::Path;

fn write(root: &Path, relative: &str, contents: &[u8]) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent folder");
    }
    fs::write(path, contents).expect("write file");
}

fn fixture_vault(root: &Path) {
    write(
        root,
        "Notes/alpha.md",
        b"# Alpha\n\nSee [[Beta]] and [[Notes/sub/Gamma|gamma]].\n\n![[pixel.png]]\n",
    );
    write(root, "Beta.md", b"# Beta\n\n[back](Notes/alpha.md)\n");
    write(root, "Notes/sub/Gamma.md", b"# Gamma\n");
    write(root, "assets/pixel.png", b"\x89PNG\r\n");
    write(root, ".painit/app.json", b"{}");
    write(root, ".git/config", b"[core]\n");
    write(root, ".trash/deleted.md", b"old\n");
    write(root, ".hidden.md", b"hidden\n");
    write(root, "locked.md.age", b"ciphertext");
}

#[test]
fn backup_and_restore_round_trip_the_vault() {
    let vault = tempfile::tempdir().expect("vault");
    let outside = tempfile::tempdir().expect("outside");
    fixture_vault(vault.path());

    let archive = outside.path().join("vault-backup.zip");
    let summary = painit_platform::create_backup(vault.path(), &archive).expect("backup");
    assert_eq!(summary.files, 7);
    assert!(archive.is_file());

    let restored = outside.path().join("restored");
    let restored_summary = painit_platform::restore_backup(&archive, &restored).expect("restore");
    assert_eq!(restored_summary.files, 7);
    assert_eq!(
        fs::read(restored.join("Notes/alpha.md")).expect("alpha"),
        fs::read(vault.path().join("Notes/alpha.md")).expect("source alpha")
    );
    assert_eq!(
        fs::read(restored.join("assets/pixel.png")).expect("pixel"),
        b"\x89PNG\r\n"
    );
    assert_eq!(
        fs::read(restored.join(".painit/app.json")).expect("config"),
        b"{}"
    );
    assert!(!restored.join(".git").exists());
    assert!(!restored.join(".trash").exists());
}

#[test]
fn static_export_writes_linked_pages_and_copies_attachments() {
    let vault = tempfile::tempdir().expect("vault");
    let outside = tempfile::tempdir().expect("outside");
    fixture_vault(vault.path());

    let input = painit_platform::read_vault_export_input(vault.path()).expect("input");
    let note_paths: Vec<&str> = input.notes.iter().map(|note| note.path.as_str()).collect();
    assert_eq!(
        note_paths,
        ["Beta.md", "Notes/alpha.md", "Notes/sub/Gamma.md"]
    );
    assert_eq!(input.attachments, ["assets/pixel.png"]);

    let pages = painit_ui::render_vault_export(&input);
    let target = outside.path().join("site");
    let summary =
        painit_platform::write_vault_export(vault.path(), &target, &pages, &input.attachments)
            .expect("export");
    assert_eq!(summary.pages, 4);
    assert_eq!(summary.attachments, 1);

    let alpha = fs::read_to_string(target.join("Notes/alpha.html")).expect("alpha page");
    assert!(alpha.contains("href=\"../Beta.html\""), "{alpha}");
    assert!(alpha.contains("href=\"sub/Gamma.html\""), "{alpha}");
    assert!(
        alpha.contains("<img src=\"../assets/pixel.png\""),
        "{alpha}"
    );

    let beta = fs::read_to_string(target.join("Beta.html")).expect("beta page");
    assert!(beta.contains("href=\"Notes/alpha.html\""), "{beta}");

    let index = fs::read_to_string(target.join("index.html")).expect("index page");
    assert!(index.contains("Notes/alpha"), "{index}");
    assert!(index.contains("Beta.html"), "{index}");

    assert_eq!(
        fs::read(target.join("assets/pixel.png")).expect("pixel"),
        b"\x89PNG\r\n"
    );
    assert!(!target.join(".git").exists());
    assert!(!target.join(".painit").exists());
    assert!(!target.join("locked.html").exists());
    assert!(!target.join(".hidden.html").exists());
}
