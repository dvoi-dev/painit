//! Real encryption and decryption flows through the platform API.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration tests fail loudly on broken fixtures"
)]

use std::fs;
use std::path::Path;
use std::process::Command;

use painit_platform::{
    decrypt_folder, decrypt_note, encrypt_folder, encrypt_note, encrypted_path_for, git_commit_all,
    git_file_at_revision, git_file_history, git_init, git_status, is_encrypted_path, key_file_path,
    list_encrypted_notes, vault_recipient,
};
use tempfile::TempDir;

fn write_note(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("note parent");
    }
    fs::write(path, content).expect("write note");
}

fn git(root: &Path, arguments: &[&str]) -> Vec<u8> {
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
    output.stdout
}

fn configure_identity(root: &Path) {
    git(root, &["config", "user.name", "Test User"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "commit.gpgsign", "false"]);
}

fn all_file_bytes(directory: &Path) -> Vec<Vec<u8>> {
    let mut bytes = Vec::new();
    for entry in fs::read_dir(directory).expect("read directory") {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        let file_type = entry.file_type().expect("file type");
        if file_type.is_dir() {
            bytes.extend(all_file_bytes(&path));
        } else if file_type.is_file() {
            bytes.push(fs::read(&path).expect("read file"));
        }
    }
    bytes
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn encrypt_and_decrypt_a_note_round_trip() {
    let config = TempDir::new().expect("config directory");
    let workspace = TempDir::new().expect("vault");
    let root = workspace.path();
    let content = "# Secret\n\nplain text\n";
    write_note(root, "Notes/Secret.md", content);

    let locked = encrypt_note(config.path(), root, "Notes/Secret.md").expect("encrypt note");
    assert_eq!(locked, encrypted_path_for("Notes/Secret.md"));
    assert!(is_encrypted_path(&locked));
    assert!(!root.join("Notes/Secret.md").exists());
    let ciphertext = fs::read(root.join(&locked)).expect("ciphertext");
    assert!(ciphertext.starts_with(b"age-encryption.org/v1\n"));
    assert!(!contains_bytes(&ciphertext, b"plain text"));
    assert_eq!(
        list_encrypted_notes(root).expect("list encrypted notes"),
        vec![locked.clone()]
    );

    let key = key_file_path(config.path(), root);
    assert!(key.is_file());
    assert!(!key.starts_with(root));
    assert!(!root.join(".painit").join("vault-keys").exists());
    let recipient = vault_recipient(config.path(), root).expect("vault recipient");
    assert!(recipient.starts_with("age1"));
    assert_eq!(
        vault_recipient(config.path(), root).expect("stable recipient"),
        recipient
    );

    let restored = decrypt_note(config.path(), root, &locked).expect("decrypt note");
    assert_eq!(restored, "Notes/Secret.md");
    assert!(!root.join(&locked).exists());
    assert_eq!(
        fs::read_to_string(root.join("Notes/Secret.md")).expect("restored note"),
        content
    );
    assert_eq!(
        list_encrypted_notes(root).expect("list"),
        Vec::<String>::new()
    );
}

#[test]
fn folder_encryption_covers_trash_and_leaves_no_plaintext() {
    let config = TempDir::new().expect("config directory");
    let workspace = TempDir::new().expect("vault");
    let root = workspace.path();
    write_note(root, "Private/One.md", "first secret marker\n");
    write_note(root, "Private/Deep/Two.md", "second secret marker\n");
    write_note(root, "Public/Three.md", "public marker\n");
    write_note(root, ".trash/Private/Deleted.md", "deleted secret marker\n");

    let locked = encrypt_folder(config.path(), root, "Private").expect("encrypt folder");
    assert_eq!(
        locked,
        vec![
            ".trash/Private/Deleted.md.age".to_owned(),
            "Private/Deep/Two.md.age".to_owned(),
            "Private/One.md.age".to_owned()
        ]
    );
    assert!(root.join("Public/Three.md").is_file());
    assert!(!root.join("Private/One.md").exists());
    assert!(!root.join("Private/Deep/Two.md").exists());
    assert!(!root.join(".trash/Private/Deleted.md").exists());
    for bytes in all_file_bytes(root) {
        assert!(!contains_bytes(&bytes, b"secret marker"));
    }

    let restored = decrypt_folder(config.path(), root, "Private").expect("decrypt folder");
    assert_eq!(
        restored,
        vec![
            ".trash/Private/Deleted.md".to_owned(),
            "Private/Deep/Two.md".to_owned(),
            "Private/One.md".to_owned()
        ]
    );
    assert_eq!(
        fs::read_to_string(root.join("Private/Deep/Two.md")).expect("two"),
        "second secret marker\n"
    );
    assert_eq!(
        fs::read_to_string(root.join(".trash/Private/Deleted.md")).expect("deleted"),
        "deleted secret marker\n"
    );
    assert_eq!(
        list_encrypted_notes(root).expect("list"),
        Vec::<String>::new()
    );
}

#[test]
fn decrypting_without_the_key_or_onto_an_existing_note_fails_safely() {
    let config = TempDir::new().expect("config directory");
    let workspace = TempDir::new().expect("vault");
    let root = workspace.path();
    write_note(root, "Secret.md", "classified\n");
    let locked = encrypt_note(config.path(), root, "Secret.md").expect("encrypt note");

    let other_config = TempDir::new().expect("other config");
    let missing_key =
        decrypt_note(other_config.path(), root, &locked).expect_err("missing key must refuse");
    assert!(missing_key.to_string().contains("no encryption key"));
    assert!(root.join(&locked).is_file());
    assert!(!root.join("Secret.md").exists());

    write_note(root, "Secret.md", "newer plaintext\n");
    let collision =
        decrypt_note(config.path(), root, &locked).expect_err("must not overwrite existing note");
    assert!(collision.to_string().contains("refusing to overwrite"));
    assert_eq!(
        fs::read_to_string(root.join("Secret.md")).expect("existing note"),
        "newer plaintext\n"
    );
    assert!(root.join(&locked).is_file());
}

#[test]
fn git_history_only_ever_contains_encrypted_note_content() {
    let config = TempDir::new().expect("config directory");
    let workspace = TempDir::new().expect("vault");
    let root = workspace.path();
    git_init(root).expect("init repository");
    configure_identity(root);

    write_note(root, "Notes/Secret.md", "plain secret marker\n");
    let locked = encrypt_note(config.path(), root, "Notes/Secret.md").expect("encrypt note");
    let first = git_commit_all(root, "Lock note").expect("lock commit");
    let status = git_status(root).expect("status").expect("repository");
    assert!(status.is_clean());

    let committed = git(root, &["show", &format!("{}:{locked}", first.id)]);
    assert!(committed.starts_with(b"age-encryption.org/v1\n"));
    assert!(!contains_bytes(&committed, b"plain secret marker"));
    assert!(
        git_file_at_revision(root, &locked, &first.id)
            .expect("read committed ciphertext")
            .is_none(),
        "ciphertext must not read back as Markdown text"
    );

    let restored = decrypt_note(config.path(), root, &locked).expect("decrypt note");
    assert_eq!(restored, "Notes/Secret.md");
    let second = git_commit_all(root, "Unlock note").expect("unlock commit");
    assert_eq!(
        git_file_at_revision(root, "Notes/Secret.md", &second.id)
            .expect("read committed plaintext")
            .as_deref(),
        Some("plain secret marker\n")
    );
    let history = git_file_history(root, &locked).expect("ciphertext history");
    assert!(
        history.iter().any(|commit| commit.id == first.id),
        "the lock commit must appear in the ciphertext history"
    );
    let plaintext_commits = git_file_history(root, "Notes/Secret.md").expect("plaintext history");
    assert!(
        plaintext_commits
            .iter()
            .any(|commit| commit.id == second.id),
        "the unlock commit must appear in the plaintext history"
    );
}
