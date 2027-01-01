//! Vault backup and restore as a ZIP archive.
//!
//! A backup contains every regular file in the vault except `.git` and
//! `.trash`, plus folder entries so empty folders survive. The archive is
//! written to a temporary sibling file and renamed into place, so an
//! interrupted backup never replaces an earlier archive. Restoring only writes
//! into a new or empty folder and validates every entry path first.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};

use painit_core::backup::{
    BackupError, BackupSummary, MAX_ENTRY_BYTES, RestoreSummary, ZipReader, ZipWriter,
    validate_entry_path,
};

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// The Git directory. A backup never writes it, because the Git manager is a
/// separate feature, and a restore never reads it, because a crafted archive
/// would otherwise plant a `.git/config` that runs programs when the vault is
/// later opened in the Git manager.
const GIT_DIRECTORY: &str = ".git";

/// Directory names left out of a backup at any depth.
const SKIPPED_DIRECTORIES: [&str; 2] = [GIT_DIRECTORY, ".trash"];

/// Deepest folder nesting a backup walks, matching the vault scanner.
const MAX_BACKUP_DEPTH: usize = 64;

/// Files and folders found below a vault root, sorted by path.
#[derive(Debug, Default)]
struct BackupPlan {
    directories: Vec<String>,
    files: Vec<(String, PathBuf)>,
    skipped: usize,
}

/// Writes a backup of the vault at `root` to `archive`.
///
/// The archive must live outside the vault. An existing archive is replaced
/// only after the new one is complete.
///
/// # Errors
///
/// Returns [`PlatformError::InvalidVaultRoot`] when `root` is not a vault,
/// [`PlatformError::Backup`] when the archive is inside the vault, an entry is
/// too large, or the archive cannot be written, and
/// [`PlatformError::Io`] when reading the vault fails.
pub fn create_backup(root: &Path, archive: &Path) -> Result<BackupSummary, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let root = layout.root();
    ensure_archive_outside_vault(root, archive)?;
    let plan = collect_entries(root)?;
    let temporary = temporary_archive_path(archive);
    let result = write_archive(archive, &temporary, &plan);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn write_archive(
    archive: &Path,
    temporary: &Path,
    plan: &BackupPlan,
) -> Result<BackupSummary, PlatformError> {
    let file = File::create(temporary)
        .map_err(|error| PlatformError::io("create the backup archive", &error))?;
    let mut writer = ZipWriter::new(BufWriter::new(file));
    for directory in &plan.directories {
        writer
            .add_directory(directory)
            .map_err(|error| backup_error(&error))?;
    }
    let mut files = 0usize;
    let mut bytes = 0u64;
    for (relative, source) in &plan.files {
        let metadata =
            fs::metadata(source).map_err(|error| PlatformError::io("read a vault file", &error))?;
        if metadata.len() > MAX_ENTRY_BYTES {
            return Err(PlatformError::Backup {
                message: format!("`{relative}` is larger than the 1 GiB backup entry limit"),
            });
        }
        let data =
            fs::read(source).map_err(|error| PlatformError::io("read a vault file", &error))?;
        writer
            .add_file(relative, &data)
            .map_err(|error| backup_error(&error))?;
        files = files.saturating_add(1);
        bytes = bytes.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
    }
    let mut buffered = writer.finish().map_err(|error| backup_error(&error))?;
    buffered
        .flush()
        .map_err(|error| PlatformError::io("write the backup archive", &error))?;
    drop(buffered);
    fs::rename(temporary, archive)
        .map_err(|error| PlatformError::io("move the backup archive into place", &error))?;
    let archive_bytes = fs::metadata(archive)
        .map_err(|error| PlatformError::io("read the backup archive size", &error))?
        .len();
    Ok(BackupSummary {
        files,
        bytes,
        archive_bytes,
        skipped: plan.skipped,
    })
}

/// Restores `archive` into `target`, which must be missing or an empty folder.
///
/// Every entry path is validated before any file is written. A target folder
/// created by this call is removed again when a later entry fails, so a failed
/// restore leaves no half-written vault behind.
///
/// # Errors
///
/// Returns [`PlatformError::Backup`] when the archive is damaged, uses
/// unsupported ZIP features, or contains an unsafe path, and
/// [`PlatformError::Io`] when the target or a file cannot be written.
pub fn restore_backup(archive: &Path, target: &Path) -> Result<RestoreSummary, PlatformError> {
    if target.as_os_str().is_empty() {
        return Err(PlatformError::Backup {
            message: "the restore folder must not be empty".to_owned(),
        });
    }
    let created = prepare_target(target)?;
    let result = restore_into(archive, target);
    if result.is_err() && created {
        let _ = fs::remove_dir_all(target);
    }
    result
}

fn prepare_target(target: &Path) -> Result<bool, PlatformError> {
    match fs::symlink_metadata(target) {
        Ok(metadata) => {
            if !metadata.is_dir() {
                return Err(PlatformError::Backup {
                    message: format!(
                        "the restore folder `{}` is not a directory",
                        target.display()
                    ),
                });
            }
            let mut entries = fs::read_dir(target)
                .map_err(|error| PlatformError::io("read the restore folder", &error))?;
            if entries.next().is_some() {
                return Err(PlatformError::Backup {
                    message: format!(
                        "the restore folder `{}` is not empty; choose a new folder",
                        target.display()
                    ),
                });
            }
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(target)
                .map_err(|error| PlatformError::io("create the restore folder", &error))?;
            Ok(true)
        }
        Err(error) => Err(PlatformError::io("read the restore folder", &error)),
    }
}

fn restore_into(archive: &Path, target: &Path) -> Result<RestoreSummary, PlatformError> {
    let file = File::open(archive)
        .map_err(|error| PlatformError::io("open the backup archive", &error))?;
    let mut reader = ZipReader::open(BufReader::new(file)).map_err(|error| backup_error(&error))?;
    let target = fs::canonicalize(target)
        .map_err(|error| PlatformError::io("resolve the restore folder", &error))?;
    let entry_count = reader.entries().len();
    let mut files = 0usize;
    let mut bytes = 0u64;
    for index in 0..entry_count {
        let (relative, directory) = {
            let entry = reader
                .entries()
                .get(index)
                .ok_or_else(|| PlatformError::Backup {
                    message: "the backup archive is damaged".to_owned(),
                })?;
            (entry.path().to_owned(), entry.is_directory())
        };
        let destination = target.join(&relative);
        if relative
            .split('/')
            .any(|segment| segment.eq_ignore_ascii_case(GIT_DIRECTORY))
        {
            continue;
        }
        if directory {
            fs::create_dir_all(&destination)
                .map_err(|error| PlatformError::io("create a restored folder", &error))?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| PlatformError::io("create a restored folder", &error))?;
        }
        let data = reader
            .read_entry(index)
            .map_err(|error| backup_error(&error))?;
        fs::write(&destination, &data)
            .map_err(|error| PlatformError::io("write a restored file", &error))?;
        files = files.saturating_add(1);
        bytes = bytes.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
    }
    Ok(RestoreSummary { files, bytes })
}

fn ensure_archive_outside_vault(root: &Path, archive: &Path) -> Result<(), PlatformError> {
    let parent = archive
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = fs::canonicalize(parent)
        .map_err(|error| PlatformError::io("resolve the backup folder", &error))?;
    if parent.starts_with(root) {
        return Err(PlatformError::Backup {
            message: "the backup archive must be stored outside the vault".to_owned(),
        });
    }
    Ok(())
}

fn temporary_archive_path(archive: &Path) -> PathBuf {
    let mut name = archive.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn collect_entries(root: &Path) -> Result<BackupPlan, PlatformError> {
    let mut plan = BackupPlan::default();
    collect_directory(root, "", 0, &mut plan)?;
    plan.directories.sort();
    plan.files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(plan)
}

fn collect_directory(
    directory: &Path,
    prefix: &str,
    depth: usize,
    plan: &mut BackupPlan,
) -> Result<(), PlatformError> {
    if depth > MAX_BACKUP_DEPTH {
        return Err(PlatformError::Backup {
            message: "vault folders are nested too deeply to back up".to_owned(),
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
            plan.skipped = plan.skipped.saturating_add(1);
            continue;
        };
        let relative = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if file_type.is_dir() {
            if SKIPPED_DIRECTORIES
                .iter()
                .any(|skipped| name.eq_ignore_ascii_case(skipped))
            {
                continue;
            }
            if validate_entry_path(&relative).is_err() {
                plan.skipped = plan.skipped.saturating_add(1);
                continue;
            }
            plan.directories.push(relative.clone());
            collect_directory(&entry.path(), &relative, depth + 1, plan)?;
        } else if file_type.is_file() {
            if validate_entry_path(&relative).is_err() {
                plan.skipped = plan.skipped.saturating_add(1);
                continue;
            }
            plan.files.push((relative, entry.path()));
        }
    }
    Ok(())
}

fn backup_error(error: &BackupError) -> PlatformError {
    PlatformError::Backup {
        message: error.to_string(),
    }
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
    fn backup_round_trips_the_vault_and_skips_git() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "notes/alpha.md", b"# Alpha\n");
        write(vault.path(), "beta.md", b"Beta\n");
        write(vault.path(), "assets/pixel.png", b"\x89PNG");
        write(vault.path(), ".painit/app.json", b"{}");
        write(vault.path(), ".git/config", b"[core]\n");
        write(vault.path(), ".trash/deleted.md", b"old\n");
        fs::create_dir_all(vault.path().join("empty")).expect("empty folder");

        let archive = outside.path().join("vault-backup.zip");
        let summary = create_backup(vault.path(), &archive).expect("backup");
        assert_eq!(summary.files, 4);
        assert!(summary.archive_bytes > 0);
        assert!(archive.is_file());

        let restored = outside.path().join("restored");
        let restored_summary = restore_backup(&archive, &restored).expect("restore");
        assert_eq!(restored_summary.files, 4);
        assert_eq!(restored_summary.bytes, summary.bytes);
        assert_eq!(
            fs::read(restored.join("notes/alpha.md")).expect("alpha"),
            b"# Alpha\n"
        );
        assert_eq!(
            fs::read(restored.join("assets/pixel.png")).expect("pixel"),
            b"\x89PNG"
        );
        assert_eq!(
            fs::read(restored.join(".painit/app.json")).expect("config"),
            b"{}"
        );
        assert!(restored.join("empty").is_dir());
        assert!(!restored.join(".git").exists());
        assert!(!restored.join(".trash").exists());
    }

    #[test]
    fn backup_refuses_an_archive_inside_the_vault() {
        let vault = tempfile::tempdir().expect("vault");
        write(vault.path(), "a.md", b"a\n");
        let archive = vault.path().join("backup.zip");
        let error = create_backup(vault.path(), &archive).expect_err("refused");
        assert!(error.to_string().contains("outside the vault"), "{error}");
        assert!(!archive.exists());
    }

    #[test]
    fn restore_refuses_a_non_empty_target_and_keeps_it() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "a.md", b"a\n");
        let archive = outside.path().join("backup.zip");
        create_backup(vault.path(), &archive).expect("backup");

        let target = outside.path().join("existing");
        fs::create_dir_all(&target).expect("target");
        fs::write(target.join("keep.md"), b"keep\n").expect("keep");
        let error = restore_backup(&archive, &target).expect_err("refused");
        assert!(error.to_string().contains("not empty"), "{error}");
        assert_eq!(fs::read(target.join("keep.md")).expect("kept"), b"keep\n");
        assert!(!target.join("a.md").exists());
    }

    #[test]
    fn restore_removes_a_target_it_created_when_the_archive_is_damaged() {
        let outside = tempfile::tempdir().expect("outside");
        let archive = outside.path().join("broken.zip");
        fs::write(&archive, b"not a zip file").expect("broken archive");
        let target = outside.path().join("restored");
        assert!(restore_backup(&archive, &target).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn restore_accepts_an_existing_empty_folder() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "a.md", b"a\n");
        let archive = outside.path().join("backup.zip");
        create_backup(vault.path(), &archive).expect("backup");
        let target = outside.path().join("empty-target");
        fs::create_dir_all(&target).expect("target");
        let summary = restore_backup(&archive, &target).expect("restore");
        assert_eq!(summary.files, 1);
        assert_eq!(fs::read(target.join("a.md")).expect("a"), b"a\n");
    }

    #[test]
    fn restore_skips_git_entries_from_a_crafted_archive() {
        let outside = tempfile::tempdir().expect("outside");
        let archive = outside.path().join("hostile.zip");
        let mut writer = ZipWriter::new(BufWriter::new(
            File::create(&archive).expect("create archive"),
        ));
        writer.add_file("note.md", b"# Note\n").expect("note");
        writer
            .add_file(".git/config", b"[core]\n\thooksPath = /tmp/x\n")
            .expect("git config");
        writer
            .add_file("nested/.git/HEAD", b"ref: refs/heads/main\n")
            .expect("nested git file");
        writer.finish().expect("finish archive");

        let target = outside.path().join("restored");
        let summary = restore_backup(&archive, &target).expect("restore");
        assert_eq!(summary.files, 1);
        assert_eq!(fs::read(target.join("note.md")).expect("note"), b"# Note\n");
        assert!(!target.join(".git").exists());
        assert!(!target.join("nested").exists());
    }

    #[cfg(unix)]
    #[test]
    fn backup_skips_symlinks() {
        use std::os::unix::fs::symlink;

        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "a.md", b"a\n");
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, b"secret").expect("secret");
        symlink(&secret, vault.path().join("link.txt")).expect("symlink");
        let archive = outside.path().join("backup.zip");
        let summary = create_backup(vault.path(), &archive).expect("backup");
        assert_eq!(summary.files, 1);
        let restored = outside.path().join("restored");
        restore_backup(&archive, &restored).expect("restore");
        assert!(!restored.join("link.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn backup_keeps_colon_names_and_skips_names_the_archive_cannot_hold() {
        let vault = tempfile::tempdir().expect("vault");
        let outside = tempfile::tempdir().expect("outside");
        write(vault.path(), "Meeting 10:00.md", b"agenda\n");
        write(vault.path(), "bad\\name.md", b"skipped\n");
        let archive = outside.path().join("vault-backup.zip");

        let summary = create_backup(vault.path(), &archive).expect("backup");
        assert_eq!(summary.files, 1);
        assert_eq!(summary.skipped, 1);

        let restored = outside.path().join("restored");
        restore_backup(&archive, &restored).expect("restore");
        assert_eq!(
            fs::read(restored.join("Meeting 10:00.md")).expect("note"),
            b"agenda\n"
        );
        assert!(!restored.join("bad\\name.md").exists());
    }
}
