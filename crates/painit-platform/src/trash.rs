//! Trash-aware deletion for notes and folders inside a vault.
//!
//! `app.json`'s `trashOption` chooses between moving to the operating
//! system's trash, moving to `<vault>/.trash`, and permanent removal. The
//! permanent path keeps using the hardened storage/folder implementations;
//! this module owns the two moving modes.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use painit_core::VaultStorage as _;
use painit_core::NotePath;
use painit_core::settings::TrashOption;

use crate::error::PlatformError;
use crate::fs_vault::{FsVault, VaultLayout, is_internal_directory_name};

/// How many numbered names to try before giving up on a local-trash collision.
const MAX_TRASH_ATTEMPTS: u64 = 10_000;

/// Kind of entry being moved into the vault's `.trash` folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrashEntry {
    /// A note or other single file.
    File,
    /// A folder with all its contents.
    Folder,
}

/// Deletes a note according to `trashOption`.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when the path escapes the vault,
/// names an internal directory, or is a symlink, [`PlatformError::InvalidVaultRoot`]
/// for a bad root, and [`PlatformError::Io`] when the note cannot be removed
/// or moved to the chosen trash.
pub fn delete_note(
    root: &Path,
    path: &NotePath,
    option: TrashOption,
) -> Result<(), PlatformError> {
    match option {
        TrashOption::None => FsVault::new(root)?.remove(path).map_err(|error| {
            PlatformError::Io {
                context: "delete note",
                message: error.to_string(),
            }
        }),
        TrashOption::Local => {
            let (layout, target) = note_target(root, path)?;
            move_to_local_trash(&layout, path.as_str(), &target, TrashEntry::File)
        }
        TrashOption::System => move_to_system_trash(&note_target(root, path)?.1),
    }
}

/// Validates a note path inside the vault and checks that it names a real file.
fn note_target(root: &Path, path: &NotePath) -> Result<(VaultLayout, PathBuf), PlatformError> {
    let layout = VaultLayout::new(root)?;
    if path
        .as_str()
        .split('/')
        .any(is_internal_directory_name)
    {
        return Err(PlatformError::VaultPathEscape {
            path: layout.root().join(path.as_str()),
        });
    }
    let target = layout.root().join(path.as_str());
    layout.ensure_inside(&target)?;
    let metadata = fs::symlink_metadata(&target)
        .map_err(|error| PlatformError::io("delete note", &error))?;
    if metadata.file_type().is_symlink() {
        return Err(PlatformError::VaultPathEscape { path: target });
    }
    if !metadata.is_file() {
        return Err(PlatformError::Io {
            context: "delete note",
            message: format!("`{}` is not a file", target.display()),
        });
    }
    Ok((layout, target))
}

/// Moves a validated folder into the vault's `.trash` folder.
pub(crate) fn move_folder_to_local_trash(
    layout: &VaultLayout,
    relative: &str,
    source: &Path,
) -> Result<(), PlatformError> {
    move_to_local_trash(layout, relative, source, TrashEntry::Folder)
}

/// Moves a validated path to the operating system's trash.
pub(crate) fn move_to_system_trash(source: &Path) -> Result<(), PlatformError> {
    ::trash::delete(source).map_err(|error| PlatformError::Io {
        context: "move to system trash",
        message: error.to_string(),
    })
}

/// Moves `source` to `<vault>/.trash`, preserving the vault-relative path and
/// adding a numeric suffix when the destination already exists.
fn move_to_local_trash(
    layout: &VaultLayout,
    relative: &str,
    source: &Path,
    entry: TrashEntry,
) -> Result<(), PlatformError> {
    let trash_root = layout.root().join(".trash");
    let (parent, name) = relative
        .rsplit_once('/')
        .map_or(("", relative), |(parent, name)| (parent, name));
    if name.is_empty() {
        return Err(PlatformError::VaultPathEscape {
            path: layout.root().join(relative),
        });
    }
    let destination_dir = if parent.is_empty() {
        trash_root
    } else {
        trash_root.join(parent)
    };
    ensure_directory(layout.root(), &destination_dir)?;
    let destination = unique_destination(&destination_dir, name, entry)?;
    fs::rename(source, &destination)
        .map_err(|error| PlatformError::io("move to vault trash", &error))
}

/// Creates `directory` and its missing parents inside the canonical vault
/// root, refusing symlinked components.
fn ensure_directory(root: &Path, directory: &Path) -> Result<(), PlatformError> {
    let relative = directory
        .strip_prefix(root)
        .map_err(|_| PlatformError::VaultPathEscape {
            path: directory.to_path_buf(),
        })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return Err(PlatformError::VaultPathEscape {
                path: directory.to_path_buf(),
            });
        };
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(PlatformError::VaultPathEscape { path: current });
            }
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(PlatformError::Io {
                    context: "create vault trash directory",
                    message: format!("`{}` is not a directory", current.display()),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|error| {
                    PlatformError::io("create vault trash directory", &error)
                })?;
            }
            Err(error) => {
                return Err(PlatformError::io(
                    "read vault trash directory",
                    &error,
                ));
            }
        }
    }
    Ok(())
}

/// Returns `dir/name`, or a numbered alternative when that path already exists.
fn unique_destination(
    dir: &Path,
    name: &str,
    entry: TrashEntry,
) -> Result<PathBuf, PlatformError> {
    let first = dir.join(name);
    if missing(&first)? {
        return Ok(first);
    }
    for counter in 1..=MAX_TRASH_ATTEMPTS {
        let candidate = dir.join(numbered_name(name, counter, entry));
        if missing(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(PlatformError::Io {
        context: "move to vault trash",
        message: format!(
            "`{}` has too many conflicting entries in the vault trash",
            dir.join(name).display()
        ),
    })
}

fn missing(path: &Path) -> Result<bool, PlatformError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(PlatformError::io("inspect vault trash", &error)),
    }
}

fn numbered_name(name: &str, counter: u64, entry: TrashEntry) -> String {
    if entry == TrashEntry::File
        && let Some((stem, extension)) = name.rsplit_once('.')
        && !stem.is_empty()
    {
        return format!("{stem} {counter}.{extension}");
    }
    format!("{name} {counter}")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use painit_core::NotePath;
    use painit_core::settings::TrashOption;
    use tempfile::TempDir;

    use super::delete_note;
    use crate::fs_vault::{FsVault, delete_folder};
    use painit_core::VaultScanner as _;

    fn note_path(raw: &str) -> NotePath {
        NotePath::parse(raw).expect("valid note path")
    }

    #[test]
    fn local_trash_moves_notes_and_folders_and_numbers_collisions() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join("notes")).expect("notes folder");
        fs::write(root.join("notes/a.md"), "first").expect("first note");

        delete_note(root, &note_path("notes/a.md"), TrashOption::Local)
            .expect("move note to local trash");
        assert!(!root.join("notes/a.md").exists());
        assert_eq!(
            fs::read_to_string(root.join(".trash/notes/a.md")).expect("trashed note"),
            "first"
        );

        fs::write(root.join("notes/a.md"), "second").expect("second note");
        delete_note(root, &note_path("notes/a.md"), TrashOption::Local)
            .expect("move second note to local trash");
        assert_eq!(
            fs::read_to_string(root.join(".trash/notes/a 1.md")).expect("numbered trashed note"),
            "second"
        );

        fs::create_dir_all(root.join("projects/sub")).expect("nested folder");
        fs::write(root.join("projects/sub/b.md"), "nested").expect("nested note");
        delete_folder(root, "projects", TrashOption::Local)
            .expect("move folder to local trash");
        assert!(!root.join("projects").exists());
        assert_eq!(
            fs::read_to_string(root.join(".trash/projects/sub/b.md")).expect("trashed folder note"),
            "nested"
        );

        let vault = FsVault::new(root).expect("vault");
        let scanned = vault.scan().expect("scan");
        assert!(scanned.is_empty(), ".trash must not be indexed");
    }

    #[test]
    fn none_permanently_deletes_notes_and_folders() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::write(root.join("note.md"), "gone").expect("note");
        delete_note(root, &note_path("note.md"), TrashOption::None)
            .expect("permanently delete note");
        assert!(!root.join("note.md").exists());
        assert!(!root.join(".trash").exists());

        fs::create_dir_all(root.join("folder")).expect("folder");
        fs::write(root.join("folder/inner.md"), "gone").expect("inner note");
        delete_folder(root, "folder", TrashOption::None).expect("permanently delete folder");
        assert!(!root.join("folder").exists());
        assert!(!root.join(".trash").exists());
    }

    #[cfg(unix)]
    #[test]
    fn local_trash_rejects_symlinked_targets() {
        use std::os::unix::fs::symlink;

        let directory = TempDir::new().expect("temporary vault");
        let outside = TempDir::new().expect("outside directory");
        fs::write(outside.path().join("keep.md"), "keep").expect("outside note");
        symlink(
            outside.path().join("keep.md"),
            directory.path().join("link.md"),
        )
        .expect("symlink");

        assert!(delete_note(
            directory.path(),
            &note_path("link.md"),
            TrashOption::Local
        )
        .is_err());
        assert!(outside.path().join("keep.md").exists());
    }
}
