//! Reads a vault for a static HTML export and writes the result.
//!
//! Only visible files are exported: hidden folders such as `.painit`,
//! `.obsidian`, `.git`, and `.trash` are left out, and locked `.md.age` notes
//! are skipped. Attachments keep their vault-relative paths so relative links
//! and image sources keep working in the exported pages.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use painit_core::backup::validate_entry_path;
use painit_core::{
    VaultExportInput, VaultExportNote, VaultExportPage, VaultExportSummary, has_markdown_extension,
    strip_markdown_extension,
};

use crate::encryption::is_encrypted_path;
use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// Deepest folder nesting an export walks.
const MAX_EXPORT_DEPTH: usize = 64;

/// Reads the visible Markdown notes and attachments below `root`.
///
/// Notes and attachments are sorted by path, so equal vault contents always
/// produce the same export.
///
/// # Errors
///
/// Returns [`PlatformError::InvalidVaultRoot`] when `root` is not a vault,
/// [`PlatformError::VaultExport`] when a note is not UTF-8 or a folder is
/// nested too deeply, and [`PlatformError::Io`] when reading fails.
pub fn read_vault_export_input(root: &Path) -> Result<VaultExportInput, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    let mut files = Vec::new();
    collect_visible_files(root, "", 0, &mut files)?;
    let mut notes = Vec::new();
    let mut attachments = Vec::new();
    for (relative, absolute) in files {
        if is_encrypted_path(&relative) {
            continue;
        }
        if has_markdown_extension(&relative) {
            let markdown = fs::read_to_string(&absolute).map_err(|error| {
                if error.kind() == std::io::ErrorKind::InvalidData {
                    PlatformError::VaultExport {
                        message: format!("`{relative}` is not UTF-8 text and cannot be exported"),
                    }
                } else {
                    PlatformError::io("read a note for export", &error)
                }
            })?;
            let title = strip_markdown_extension(&relative)
                .rsplit('/')
                .next()
                .unwrap_or(&relative)
                .to_owned();
            notes.push(VaultExportNote {
                path: relative,
                title,
                markdown,
            });
        } else {
            attachments.push(relative);
        }
    }
    notes.sort_by(|left, right| left.path.cmp(&right.path));
    attachments.sort();
    Ok(VaultExportInput { notes, attachments })
}

/// Writes rendered pages and copies attachments into `target`.
///
/// `target` must be missing or an empty folder. An attachment whose path
/// collides with a rendered page is skipped, so a page is never overwritten by
/// a copied file. A target folder created here is removed again when a later
/// write fails.
///
/// # Errors
///
/// Returns [`PlatformError::VaultExport`] when the target is not empty, and
/// [`PlatformError::Io`] when writing fails. Pages and attachments whose path
/// cannot be written safely are skipped and counted in the summary.
pub fn write_vault_export(
    root: &Path,
    target: &Path,
    pages: &[VaultExportPage],
    attachments: &[String],
) -> Result<VaultExportSummary, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    let created = prepare_target(target)?;
    let result = write_export_into(root, target, pages, attachments);
    if result.is_err() && created {
        let _ = fs::remove_dir_all(target);
    }
    result
}

fn write_export_into(
    root: &Path,
    target: &Path,
    pages: &[VaultExportPage],
    attachments: &[String],
) -> Result<VaultExportSummary, PlatformError> {
    fs::create_dir_all(target)
        .map_err(|error| PlatformError::io("create the export folder", &error))?;
    let target = fs::canonicalize(target)
        .map_err(|error| PlatformError::io("resolve the export folder", &error))?;
    let mut page_paths = HashSet::new();
    let mut written_pages = 0usize;
    let mut bytes = 0u64;
    let mut skipped = 0usize;
    for page in pages {
        if validate_entry_path(&page.path).is_err() {
            skipped = skipped.saturating_add(1);
            continue;
        }
        let destination = target.join(&page.path);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| PlatformError::io("create an export folder", &error))?;
        }
        fs::write(&destination, page.html.as_bytes())
            .map_err(|error| PlatformError::io("write an exported page", &error))?;
        page_paths.insert(page.path.clone());
        written_pages = written_pages.saturating_add(1);
        bytes = bytes.saturating_add(u64::try_from(page.html.len()).unwrap_or(u64::MAX));
    }
    let mut copied = 0usize;
    for relative in attachments {
        if validate_entry_path(relative).is_err() {
            skipped = skipped.saturating_add(1);
            continue;
        }
        if page_paths.contains(relative) {
            continue;
        }
        let source = root.join(relative);
        let destination = target.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| PlatformError::io("create an export folder", &error))?;
        }
        let copied_bytes = fs::copy(&source, &destination)
            .map_err(|error| PlatformError::io("copy an attachment for export", &error))?;
        copied = copied.saturating_add(1);
        bytes = bytes.saturating_add(copied_bytes);
    }
    Ok(VaultExportSummary {
        pages: written_pages,
        attachments: copied,
        bytes,
        skipped,
    })
}

fn prepare_target(target: &Path) -> Result<bool, PlatformError> {
    if target.as_os_str().is_empty() {
        return Err(PlatformError::VaultExport {
            message: "the export folder must not be empty".to_owned(),
        });
    }
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            if !metadata.is_dir() {
                return Err(PlatformError::VaultExport {
                    message: format!(
                        "the export folder `{}` is not a directory",
                        target.display()
                    ),
                });
            }
            let mut entries = fs::read_dir(target)
                .map_err(|error| PlatformError::io("read the export folder", &error))?;
            if entries.next().is_some() {
                return Err(PlatformError::VaultExport {
                    message: format!(
                        "the export folder `{}` is not empty; choose a new folder",
                        target.display()
                    ),
                });
            }
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(target)
                .map_err(|error| PlatformError::io("create the export folder", &error))?;
            Ok(true)
        }
        Err(error) => Err(PlatformError::io("read the export folder", &error)),
    }
}

fn collect_visible_files(
    directory: &Path,
    prefix: &str,
    depth: usize,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), PlatformError> {
    if depth > MAX_EXPORT_DEPTH {
        return Err(PlatformError::VaultExport {
            message: "vault folders are nested too deeply to export".to_owned(),
        });
    }
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(directory)
        .map_err(|error| PlatformError::io("read a vault folder", &error))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| PlatformError::io("read a vault folder", &error))?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let file_type = entry
            .file_type()
            .map_err(|error| PlatformError::io("read a vault entry", &error))?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if file_type.is_dir() {
            collect_visible_files(&entry.path(), &relative, depth + 1, files)?;
        } else if file_type.is_file() {
            files.push((relative, entry.path()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, contents: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent folder");
        }
        fs::write(path, contents).expect("write file");
    }

    #[test]
    fn reads_visible_notes_and_attachments_only() {
        let vault = tempfile::tempdir().expect("vault");
        write(vault.path(), "notes/alpha.md", b"# Alpha\n");
        write(vault.path(), "beta.md", b"Beta\n");
        write(vault.path(), "assets/pixel.png", b"\x89PNG");
        write(vault.path(), ".painit/app.json", b"{}");
        write(vault.path(), ".git/config", b"[core]\n");
        write(vault.path(), ".hidden.md", b"hidden\n");
        write(vault.path(), "notes/secret.md.age", b"ciphertext");

        let input = read_vault_export_input(vault.path()).expect("input");
        let note_paths: Vec<&str> = input.notes.iter().map(|note| note.path.as_str()).collect();
        assert_eq!(note_paths, ["beta.md", "notes/alpha.md"]);
        assert_eq!(input.notes.first().expect("first note").title, "beta");
        assert_eq!(
            input.notes.get(1).expect("second note").markdown,
            "# Alpha\n"
        );
        assert_eq!(input.attachments, ["assets/pixel.png"]);
    }

    #[test]
    fn writes_pages_and_copies_attachments_without_overwriting_pages() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "notes/alpha.md", b"# Alpha\n");
        write(vault.path(), "assets/pixel.png", b"\x89PNG");
        write(vault.path(), "page.html", b"raw attachment");
        let pages = vec![
            VaultExportPage {
                path: "index.html".to_owned(),
                html: "<html>index</html>".to_owned(),
            },
            VaultExportPage {
                path: "notes/alpha.html".to_owned(),
                html: "<html>alpha</html>".to_owned(),
            },
            VaultExportPage {
                path: "page.html".to_owned(),
                html: "<html>page</html>".to_owned(),
            },
        ];
        let attachments = vec!["assets/pixel.png".to_owned(), "page.html".to_owned()];
        let target = outside.path().join("export");
        let summary =
            write_vault_export(vault.path(), &target, &pages, &attachments).expect("export");
        assert_eq!(summary.pages, 3);
        assert_eq!(summary.attachments, 1);
        assert_eq!(
            fs::read_to_string(target.join("notes/alpha.html")).expect("alpha"),
            "<html>alpha</html>"
        );
        assert_eq!(
            fs::read(target.join("assets/pixel.png")).expect("pixel"),
            b"\x89PNG"
        );
        assert_eq!(
            fs::read_to_string(target.join("page.html")).expect("page"),
            "<html>page</html>"
        );
    }

    #[test]
    fn refuses_a_non_empty_export_folder() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "a.md", b"a\n");
        let target = outside.path().join("existing");
        fs::create_dir_all(&target).expect("target");
        fs::write(target.join("keep.txt"), b"keep").expect("keep");
        let error = write_vault_export(vault.path(), &target, &[], &[]).expect_err("refused");
        assert!(error.to_string().contains("not empty"), "{error}");
        assert!(target.join("keep.txt").exists());
    }

    #[test]
    fn export_keeps_colon_names_and_skips_unwritable_paths() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "Meeting 10:00.md", b"agenda\n");
        let target = outside.path().join("export");
        let pages = vec![
            VaultExportPage {
                path: "Meeting 10:00.html".to_owned(),
                html: "<html>agenda</html>".to_owned(),
            },
            VaultExportPage {
                path: "bad\\name.html".to_owned(),
                html: "<html>bad</html>".to_owned(),
            },
        ];
        let attachments = vec!["bad\\asset.png".to_owned()];
        let summary =
            write_vault_export(vault.path(), &target, &pages, &attachments).expect("export");
        assert_eq!(summary.pages, 1);
        assert_eq!(summary.attachments, 0);
        assert_eq!(summary.skipped, 2);
        assert_eq!(
            fs::read_to_string(target.join("Meeting 10:00.html")).expect("page"),
            "<html>agenda</html>"
        );
    }
}
