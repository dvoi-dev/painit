use std::fs;

use painit_core::settings::TrashOption;
use painit_core::{NoteContent, NotePath, VaultStorage};
use tempfile::TempDir;

#[cfg(unix)]
use super::FileDiagnosticKind;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use super::xdg_reveal_target;
use super::{
    FingerprintScan, FsVault, VaultLayout, copy_attachment, create_folder, delete_folder,
    open_in_default_app, read_attachment_text, rename_folder, replace_vault_file,
    show_in_file_manager, vault_entry_exists, write_attachment,
};
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use super::{default_open_command, reveal_command};
use crate::error::PlatformError;

fn note(path: &str) -> NotePath {
    NotePath::parse(path).expect("test note path should parse")
}

#[test]
fn desktop_open_and_reveal_reject_escaping_or_missing_paths() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    assert!(matches!(
        open_in_default_app(root, "../outside.md"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        show_in_file_manager(root, "../../outside"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        open_in_default_app(root, "missing.md"),
        Err(PlatformError::Io { .. })
    ));
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[test]
fn linux_desktop_commands_open_and_reveal_with_xdg_open() {
    use std::path::Path;

    let directory = TempDir::new().expect("temporary vault");
    let file = directory.path().join("plan.md");
    fs::write(&file, "# Plan\n").expect("write file");
    assert_eq!(xdg_reveal_target(&file), directory.path());
    assert_eq!(xdg_reveal_target(directory.path()), directory.path());

    let target = Path::new("/vault/notes/plan.md");
    let open = default_open_command(target);
    assert_eq!(open.get_program(), "xdg-open");
    assert_eq!(open.get_args().collect::<Vec<_>>(), vec![target]);
    let reveal = reveal_command(target);
    assert_eq!(reveal.get_program(), "xdg-open");
    assert_eq!(reveal.get_args().collect::<Vec<_>>(), vec![target]);
}

#[test]
fn atomic_write_round_trips_and_preserves_no_temporary_files() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    let path = note("nested/note.md");
    let content = NoteContent::new("# Hello\n\nAtomic write.\n");

    let digest = vault
        .write_atomically(&path, &content)
        .expect("write should succeed");
    assert_eq!(digest, content.digest());
    assert_eq!(vault.read(&path).expect("read should succeed"), content);

    let metadata = vault.metadata(&path).expect("metadata should succeed");
    assert_eq!(metadata.digest, digest);
    assert_eq!(metadata.len, content.as_str().len() as u64);

    let entries: Vec<_> = fs::read_dir(directory.path().join("nested"))
        .expect("nested directory")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("note.md")]);
}

#[test]
fn rename_refuses_to_overwrite_and_creates_parent_directories() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    let source = note("source.md");
    let target = note("deep/target.md");
    vault
        .write_atomically(&source, &NoteContent::new("source"))
        .expect("source write");

    vault
        .rename(&source, &target)
        .expect("rename into a new directory");
    assert!(vault.read(&source).is_err());
    assert_eq!(
        vault.read(&target).expect("target exists").as_str(),
        "source"
    );

    vault
        .write_atomically(&source, &NoteContent::new("new source"))
        .expect("second source write");
    assert!(vault.rename(&source, &target).is_err());
    assert_eq!(
        vault
            .read(&source)
            .expect("source remains after a rejected rename")
            .as_str(),
        "new source"
    );
    assert_eq!(
        vault.read(&target).expect("target remains").as_str(),
        "source"
    );
}

#[test]
fn scanner_skips_internal_directories_and_reports_notes() {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join(".git")).expect(".git");
    fs::create_dir_all(directory.path().join(".GIT")).expect(".GIT");
    fs::create_dir_all(directory.path().join(".painit/plugins")).expect(".painit");
    fs::create_dir_all(directory.path().join(".trash")).expect(".trash");
    fs::create_dir_all(directory.path().join(".obsidian/plugins/dataview")).expect(".obsidian");
    fs::create_dir_all(directory.path().join("notes")).expect("notes");
    fs::write(directory.path().join(".git/hidden.md"), "hidden").expect("hidden note");
    fs::write(directory.path().join(".trash/trashed.md"), "trashed").expect("trash note");
    fs::write(directory.path().join(".GIT/upper.md"), "upper").expect("upper note");
    fs::write(directory.path().join(".painit/plugins/plugin.md"), "plugin").expect("plugin note");
    fs::write(
        directory
            .path()
            .join(".obsidian/plugins/dataview/README.md"),
        "plugin readme",
    )
    .expect("plugin readme");
    fs::write(directory.path().join(".hidden.md"), "hidden root").expect("hidden root note");
    fs::write(directory.path().join("notes/.draft.md"), "draft").expect("hidden nested note");
    fs::write(directory.path().join("notes/alpha.md"), "alpha").expect("alpha");
    fs::write(directory.path().join("notes/beta.MD"), "beta").expect("beta");
    fs::write(directory.path().join("notes/plain.txt"), "plain").expect("plain");

    let vault = FsVault::new(directory.path()).expect("vault should open");
    let report = vault.scan_report().expect("scan should succeed");
    assert!(report.is_clean());
    assert_eq!(
        report.notes(),
        &[note("notes/alpha.md"), note("notes/beta.MD")]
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
            .any(|diagnostic| diagnostic.kind() == FileDiagnosticKind::SymlinkLoop)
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

#[test]
fn scanner_reports_vault_root_that_disappeared() {
    let directory = TempDir::new().expect("temporary vault");
    let vault = FsVault::new(directory.path()).expect("vault should open");
    drop(directory);

    assert!(vault.scan_report().is_err());
}

#[test]
fn layout_rejects_paths_that_escape_the_vault() {
    let directory = TempDir::new().expect("temporary vault");
    #[cfg(unix)]
    let outside = TempDir::new().expect("outside directory");
    let layout = VaultLayout::new(directory.path()).expect("layout");

    assert!(layout.ensure_inside(&layout.metadata_dir()).is_ok());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let escape = directory.path().join(".painit");
        symlink(outside.path(), &escape).expect("escape symlink");
        assert!(matches!(
            layout.ensure_directories(),
            Err(crate::PlatformError::VaultPathEscape { .. })
        ));
    }
}

#[test]
fn layout_uses_dot_obsidian_when_present_and_creates_only_it() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");
    let layout = VaultLayout::new(root).expect("layout");
    assert_eq!(
        layout.config_dir().expect("config dir"),
        root.canonicalize().expect("canonical").join(".obsidian")
    );
    layout.ensure_directories().expect("ensure directories");
    assert!(root.join(".obsidian").is_dir());
    assert!(!root.join(".painit").exists());
}

#[test]
fn layout_uses_dot_painit_without_dot_obsidian() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    let layout = VaultLayout::new(root).expect("layout");
    assert_eq!(
        layout.config_dir().expect("config dir"),
        root.canonicalize().expect("canonical").join(".painit")
    );
    layout.ensure_directories().expect("ensure directories");
    assert!(root.join(".painit/plugins").is_dir());
}

#[cfg(unix)]
#[test]
fn symlinked_dot_obsidian_is_ignored() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    symlink(outside.path(), directory.path().join(".obsidian")).expect("obsidian symlink");
    let layout = VaultLayout::new(directory.path()).expect("layout");
    assert_eq!(
        layout.config_dir().expect("config dir"),
        directory
            .path()
            .canonicalize()
            .expect("canonical")
            .join(".painit")
    );
}

#[test]
fn replace_vault_file_allows_config_json_in_both_config_directories() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    fs::create_dir_all(root.join(".obsidian")).expect("obsidian directory");

    replace_vault_file(root, ".obsidian/app.json", b"{}").expect("obsidian config");
    assert_eq!(
        fs::read_to_string(root.join(".obsidian/app.json")).expect("read"),
        "{}"
    );
    replace_vault_file(root, ".painit/app.json", b"{}").expect("painit config");
    assert!(root.join(".painit/app.json").is_file());
    assert!(replace_vault_file(root, ".obsidian/note.md", b"x").is_err());
    assert!(replace_vault_file(root, ".obsidian/plugins/app.json", b"{}").is_err());
    assert!(replace_vault_file(root, ".obsidian/app.txt", b"x").is_err());
}

#[test]
fn delete_folder_removes_empty_and_nested_folders_and_rejects_unsafe_paths() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    fs::create_dir_all(root.join(".painit/plugins")).expect(".painit");

    create_folder(root, "empty").expect("create empty folder");
    assert!(root.join("empty").is_dir());
    delete_folder(root, "empty", TrashOption::None).expect("delete empty folder");
    assert!(!root.join("empty").exists());

    create_folder(root, "projects/sub").expect("create nested folder");
    fs::write(root.join("projects/note.md"), "top").expect("write top note");
    fs::write(root.join("projects/sub/deep.md"), "deep").expect("write deep note");
    delete_folder(root, "projects", TrashOption::None).expect("delete nested folder");
    assert!(!root.join("projects").exists());

    assert!(matches!(
        delete_folder(root, "../outside", TrashOption::None),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        delete_folder(root, "", TrashOption::None),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        delete_folder(root, ".painit", TrashOption::None),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        create_folder(root, "notes/.git"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        delete_folder(root, "notes/.GIT", TrashOption::None),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(root.join(".painit/plugins").is_dir());
}

#[cfg(unix)]
#[test]
fn delete_folder_rejects_symlink_pointing_outside_vault() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary vault");
    let outside = TempDir::new().expect("outside directory");
    fs::write(outside.path().join("keep.txt"), "important").expect("outside file");
    symlink(outside.path(), directory.path().join("escape")).expect("symlink");

    assert!(matches!(
        delete_folder(directory.path(), "escape", TrashOption::None),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(outside.path().join("keep.txt").exists());
}

#[test]
fn rename_folder_moves_nested_notes_and_rejects_unsafe_or_conflicting_targets() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    fs::create_dir_all(root.join(".painit/plugins")).expect(".painit");
    create_folder(root, "projects/sub").expect("create nested folder");
    fs::write(root.join("projects/note.md"), "# Top\n").expect("write top note");
    fs::write(root.join("projects/sub/deep.md"), "# Deep\n").expect("write deep note");
    create_folder(root, "existing").expect("create existing folder");

    rename_folder(root, "projects", "archive/projects").expect("rename folder");
    assert!(!root.join("projects").exists());
    assert!(root.join("archive/projects/note.md").is_file());
    assert!(root.join("archive/projects/sub/deep.md").is_file());

    assert!(matches!(
        rename_folder(root, "archive/projects", "existing"),
        Err(crate::PlatformError::Io { .. })
    ));
    assert!(matches!(
        rename_folder(root, "archive/projects", "../outside"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        rename_folder(root, "../outside", "valid"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        rename_folder(root, ".painit", "moved-painit"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        rename_folder(root, "archive/projects", ".painit/moved"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        rename_folder(root, "archive/projects", "archive/projects/nested"),
        Err(crate::PlatformError::VaultPathEscape { .. })
    ));
}

#[test]
fn scan_with_fingerprints_and_note_fingerprint_handle_regular_and_symlinked_notes() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    fs::write(root.join("alpha.md"), "# Alpha\n").expect("write alpha");
    fs::write(root.join("pic.png"), "png").expect("write attachment");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(root.join("alpha.md"), root.join("alias.md")).expect("symlink note");
    }

    let vault = FsVault::new(root).expect("open vault");
    let FingerprintScan {
        notes: scanned,
        attachments,
        ..
    } = vault
        .scan_with_fingerprints()
        .expect("scan with fingerprints");
    assert_eq!(attachments, vec!["pic.png".to_owned()]);

    let alpha = note("alpha.md");
    let alpha_entry = scanned
        .iter()
        .find(|item| item.path == alpha)
        .expect("alpha scanned");
    let scanned_fp = alpha_entry.fingerprint.expect("alpha fingerprint");
    assert!(scanned_fp.has_timestamp());
    assert_eq!(scanned_fp.len, 8);

    let direct_fp = vault.note_fingerprint(&alpha).expect("direct fingerprint");
    assert_eq!(direct_fp, scanned_fp);

    assert!(matches!(
        vault.note_fingerprint(&note("missing.md")),
        Err(painit_core::VaultError::NotFound { .. })
    ));

    #[cfg(unix)]
    {
        let alias = note("alias.md");
        let alias_entry = scanned
            .iter()
            .find(|item| item.path == alias)
            .expect("symlinked note still appears in scan");
        assert_eq!(alias_entry.fingerprint, None);
        assert!(vault.note_fingerprint(&alias).is_err());
    }
}

#[test]
fn parallel_scan_produces_deterministic_sorted_output_and_rejects_cycles() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();

    fs::create_dir_all(root.join(".git")).expect(".git");
    fs::write(root.join(".git/ignored.md"), "ignored").expect("git note");
    fs::create_dir_all(root.join(".obsidian")).expect(".obsidian");
    fs::write(root.join(".obsidian/app.json"), "{}").expect("obsidian config");

    fs::write(root.join("root.md"), "# Root").expect("root note");
    fs::write(root.join("cover.png"), "png").expect("root attachment");

    for folder in ["zeta", "epsilon", "delta", "gamma", "beta", "alpha"] {
        fs::create_dir_all(root.join(folder)).expect("top-level folder");
    }
    fs::create_dir_all(root.join("alpha/sub/deep")).expect("nested alpha");
    fs::create_dir_all(root.join("delta/nested")).expect("nested delta");

    fs::write(root.join("zeta/last.md"), "zeta").expect("zeta note");
    fs::write(root.join("epsilon/five.md"), "five").expect("epsilon note");
    fs::write(root.join("delta/four.md"), "four").expect("delta note");
    fs::write(root.join("delta/nested/diagram.png"), "img").expect("delta attachment");
    fs::write(root.join("gamma/three.md"), "three").expect("gamma note");
    fs::write(root.join("gamma/board.canvas"), "{}").expect("gamma attachment");
    fs::write(root.join("beta/two.md"), "two").expect("beta note");
    fs::write(root.join("alpha/sub/deep/one.md"), "one").expect("alpha deep note");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(root.join("beta"), root.join("beta/self-loop")).expect("self loop");
        symlink(root.join("alpha"), root.join("epsilon/cross-loop")).expect("cross loop");
    }

    let vault = FsVault::new(root).expect("open vault");
    let first = vault.scan_report().expect("first parallel scan");
    let second = vault.scan_report().expect("second parallel scan");
    assert_eq!(first, second);

    let expected_notes = vec![
        note("alpha/sub/deep/one.md"),
        note("beta/two.md"),
        note("delta/four.md"),
        note("epsilon/five.md"),
        note("gamma/three.md"),
        note("root.md"),
        note("zeta/last.md"),
    ];
    assert_eq!(first.notes(), expected_notes.as_slice());

    let scanned_paths: Vec<_> = first
        .scanned_notes()
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(scanned_paths, expected_notes);
    assert_eq!(first.scanned_notes.as_slice(), first.scanned_notes());
    assert!(
        first
            .scanned_notes()
            .iter()
            .all(|entry| entry.fingerprint.is_some())
    );

    assert_eq!(
        first.attachments(),
        &[
            "cover.png".to_owned(),
            "delta/nested/diagram.png".to_owned(),
            "gamma/board.canvas".to_owned(),
        ]
    );

    #[cfg(unix)]
    {
        let loop_paths: Vec<_> = first
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.kind() == FileDiagnosticKind::SymlinkLoop)
            .map(|diagnostic| diagnostic.path().to_path_buf())
            .collect();
        let canonical_root = vault.root();
        assert_eq!(
            loop_paths,
            vec![
                canonical_root.join("beta/self-loop"),
                canonical_root.join("epsilon/cross-loop"),
            ]
        );
        // Nothing is missing without the links, so they block nothing.
        let scan = vault.scan_with_fingerprints().expect("scan with links");
        assert_eq!(scan.notes, first.scanned_notes());
        assert_eq!(scan.unread, Vec::<String>::new());
        assert_eq!(
            vault.scan_with_attachments().expect("strict scan"),
            (expected_notes, first.attachments().to_vec())
        );
    }

    #[cfg(not(unix))]
    {
        assert!(first.is_clean());
        let scan = vault
            .scan_with_fingerprints()
            .expect("clean scan_with_fingerprints");
        assert_eq!(scan.notes, first.scanned_notes());
        assert_eq!(scan.unread, Vec::<String>::new());
        assert_eq!(
            vault.scan_with_attachments().expect("strict scan"),
            (expected_notes, first.attachments().to_vec())
        );
    }
}

#[test]
fn attachments_write_without_overwriting_and_stay_inside_the_vault() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    write_attachment(root, "Assets/diagram.png", b"png bytes").expect("attachment write");
    assert_eq!(
        fs::read(root.join("Assets/diagram.png")).expect("written attachment"),
        b"png bytes"
    );
    assert!(
        write_attachment(root, "Assets/diagram.png", b"replacement").is_err(),
        "an existing attachment must not be overwritten"
    );
    assert!(matches!(
        write_attachment(root, "../outside.png", b"x"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        write_attachment(root, ".painit/hidden.png", b"x"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        fs::create_dir(root.join("Real")).expect("real folder");
        symlink(root.join("Real"), root.join("Linked")).expect("symlink parent");
        assert!(matches!(
            write_attachment(root, "Linked/hidden.png", b"x"),
            Err(PlatformError::VaultPathEscape { .. })
        ));
        assert!(
            fs::symlink_metadata(root.join("Real/hidden.png")).is_err(),
            "a symlinked parent must not receive the attachment"
        );
    }

    let outside = TempDir::new().expect("outside directory");
    let source = outside.path().join("photo.png");
    fs::write(&source, b"photo").expect("source file");
    copy_attachment(root, &source, "Assets/photo 1.png").expect("attachment copy");
    assert_eq!(
        fs::read(root.join("Assets/photo 1.png")).expect("copied attachment"),
        b"photo"
    );
}

#[test]
fn replacing_a_vault_file_keeps_its_mode_and_never_follows_symlinks() {
    let directory = tempfile::tempdir().expect("a temp dir");
    let root = directory.path().join("vault");
    let outside = directory.path().join("outside.txt");
    fs::create_dir_all(&root).expect("a vault");
    fs::write(&outside, "untouched").expect("an outside file");

    super::replace_vault_file(&root, "Boards/Plan.canvas", b"one").expect("created");
    super::replace_vault_file(&root, "Boards/Plan.canvas", b"two").expect("replaced");
    assert_eq!(fs::read(root.join("Boards/Plan.canvas")).unwrap(), b"two");
    super::replace_vault_file(&root, ".painit/canvas.json", b"{}").expect("a document");
    for refused in [
        "../outside.txt",
        ".git/config",
        ".painit/a/b.json",
        ".painit/run.sh",
        "",
    ] {
        assert!(
            super::replace_vault_file(&root, refused, b"x").is_err(),
            "{refused}"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let file = root.join("Boards/Plan.canvas");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        super::replace_vault_file(&root, "Boards/Plan.canvas", b"three").expect("replaced");
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o640
        );

        std::os::unix::fs::symlink(&outside, root.join("Link.canvas")).unwrap();
        assert!(super::replace_vault_file(&root, "Link.canvas", b"x").is_err());
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
}

#[test]
fn read_attachment_text_reads_only_small_utf8_regular_files() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    write_attachment(root, "Boards/plan.canvas", br#"{"nodes":[]}"#).expect("canvas write");
    assert_eq!(
        read_attachment_text(root, "Boards/plan.canvas", 1024).expect("read text"),
        Some(r#"{"nodes":[]}"#.to_owned())
    );
    assert_eq!(
        read_attachment_text(root, "Boards/plan.canvas", 4).expect("small limit"),
        None
    );
    assert_eq!(
        read_attachment_text(root, "Boards/missing.canvas", 1024).expect("missing file"),
        None
    );
    write_attachment(root, "Assets/binary.png", &[0xff, 0xfe]).expect("binary write");
    assert_eq!(
        read_attachment_text(root, "Assets/binary.png", 1024).expect("binary read"),
        None
    );
    assert!(matches!(
        read_attachment_text(root, "../outside.canvas", 1024),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new().expect("outside directory");
        let source = outside.path().join("linked.txt");
        fs::write(&source, "outside").expect("outside file");
        symlink(&source, root.join("linked.txt")).expect("symlink file");
        assert_eq!(
            read_attachment_text(root, "linked.txt", 1024).expect("symlink read"),
            None
        );
    }
}

#[test]
fn vault_entry_exists_detects_empty_folders_and_rejects_escapes() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    create_folder(root, "empty/Untitled").expect("create empty folder");
    assert!(vault_entry_exists(root, "empty/Untitled").expect("folder metadata"));
    assert!(!vault_entry_exists(root, "empty/Untitled 1").expect("missing metadata"));
    write_attachment(root, "images/pic.png", b"png").expect("image write");
    assert!(vault_entry_exists(root, "images/pic.png").expect("file metadata"));
    assert!(matches!(
        vault_entry_exists(root, "../outside"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(matches!(
        vault_entry_exists(root, ".painit"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
}

#[test]
fn hidden_paths_are_refused_for_folder_and_attachment_writes() {
    let directory = TempDir::new().expect("temporary vault");
    let root = directory.path();
    for hidden in [".archive", "notes/.hidden"] {
        assert!(
            matches!(
                create_folder(root, hidden),
                Err(PlatformError::InvalidVaultPath { .. })
            ),
            "create_folder({hidden}) must be refused"
        );
        assert!(!root.join(hidden).exists());
    }
    assert!(matches!(
        create_folder(root, ".obsidian/plugins"),
        Err(PlatformError::VaultPathEscape { .. })
    ));
    assert!(!root.join(".obsidian").exists());
    assert!(matches!(
        write_attachment(root, ".assets/pic.png", b"png"),
        Err(PlatformError::InvalidVaultPath { .. })
    ));
    assert!(matches!(
        write_attachment(root, ".hidden.png", b"png"),
        Err(PlatformError::InvalidVaultPath { .. })
    ));
    assert!(!root.join(".assets").exists());
    assert!(!root.join(".hidden.png").exists());
    assert!(create_folder(root, "visible/folder").is_ok());
}
