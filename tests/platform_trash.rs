//! Integration tests for moving deleted notes to the operating system trash.

use std::fs;

use painit_core::NotePath;
use painit_core::settings::TrashOption;
use painit_platform::{VaultLayout, delete_note};
use tempfile::TempDir;

#[test]
fn system_trash_moves_a_note_into_the_configured_xdg_trash() {
    let workspace = TempDir::new().expect("temporary workspace");
    let root = workspace.path().join("vault");
    let home = workspace.path().join("home");
    let xdg_data = workspace.path().join("xdg-data");
    fs::create_dir_all(&root).expect("vault root");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&xdg_data).expect("xdg data");
    VaultLayout::create(&root).expect("vault layout");
    fs::write(root.join("note.md"), "delete me").expect("note");

    // SAFETY: this test binary contains one test, which sets these
    // process-global variables before calling the trash implementation.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", &xdg_data);
    }

    let path = NotePath::parse("note.md").expect("note path");
    delete_note(&root, &path, TrashOption::System).expect("move to system trash");

    assert!(!root.join("note.md").exists());
    let trashed = xdg_data.join("Trash/files/note.md");
    assert!(
        trashed.is_file(),
        "expected the note in the system trash at {}",
        trashed.display()
    );
    let info = xdg_data.join("Trash/info/note.md.trashinfo");
    let receipt = fs::read_to_string(&info).expect("trash receipt");
    assert!(receipt.contains("[Trash Info]"));
    assert!(receipt.contains("note.md"));
}
