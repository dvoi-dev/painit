//! Local file-recovery snapshots under `<vault>/.painit/recovery/`.
//!
//! Some apps keep history in `IndexedDB`, outside the vault. painit keeps a
//! small JSON snapshot per save so history stays inside the vault's own
//! metadata and survives a crash: one directory per note path, one file per
//! snapshot, pruned to the configured history length.
//!
//! The note path is never used as a filesystem path directly. It is reduced to
//! a readable slug plus a stable hash, and a snapshot id must be numeric, so a
//! crafted note path or id cannot escape the metadata directory.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash as _, Hasher as _};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::PlatformError;
use crate::fs_vault::VaultLayout;

/// One snapshot as listed in the recovery modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySnapshot {
    /// Numeric identifier, also the file stem.
    pub id: String,
    /// Vault-relative path the snapshot belongs to.
    pub path: String,
    /// Creation time in Unix milliseconds.
    pub created_ms: u64,
    /// Snapshot size in bytes of content.
    pub size: usize,
}

/// What one snapshot file holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SnapshotFile {
    path: String,
    created_ms: u64,
    content: String,
}

/// Saves `content` as a snapshot of `path`, pruning files older than
/// `keep_days`.
///
/// # Errors
///
/// Returns an error when the path is invalid, the recovery directory cannot be
/// created, or the snapshot cannot be written.
pub fn save_snapshot(
    root: &Path,
    path: &str,
    content: &str,
    keep_days: u32,
) -> Result<RecoverySnapshot, PlatformError> {
    let directory = note_directory(root, path)?;
    fs::create_dir_all(&directory)
        .map_err(|error| PlatformError::io("create recovery directory", &error))?;

    let created_ms = now_ms();
    let mut id = created_ms.to_string();
    let mut attempt = 0_u32;
    while directory.join(format!("{id}.json")).exists() {
        attempt = attempt.saturating_add(1);
        id = format!("{created_ms}-{attempt}");
    }
    let snapshot = SnapshotFile {
        path: path.to_owned(),
        created_ms,
        content: content.to_owned(),
    };
    let rendered =
        serde_json::to_string_pretty(&snapshot).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
    write_atomic(&directory.join(format!("{id}.json")), &rendered)?;
    prune(&directory, keep_days)?;
    Ok(RecoverySnapshot {
        id,
        path: path.to_owned(),
        created_ms,
        size: content.len(),
    })
}

/// Lists snapshots for `path`, newest first.
///
/// # Errors
///
/// Returns an error when the recovery directory cannot be read.
pub fn list_snapshots(root: &Path, path: &str) -> Result<Vec<RecoverySnapshot>, PlatformError> {
    let directory = note_directory(root, path)?;
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut snapshots = Vec::new();
    let entries = fs::read_dir(&directory)
        .map_err(|error| PlatformError::io("read recovery directory", &error))?;
    for entry in entries {
        let entry = entry.map_err(|error| PlatformError::io("read recovery entry", &error))?;
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file = entry.path();
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if file.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        let Ok(snapshot) = serde_json::from_str::<SnapshotFile>(&text) else {
            continue;
        };
        snapshots.push(RecoverySnapshot {
            id: stem.to_owned(),
            path: snapshot.path,
            created_ms: snapshot.created_ms,
            size: snapshot.content.len(),
        });
    }
    snapshots.sort_by_key(|entry| std::cmp::Reverse(entry.created_ms));
    Ok(snapshots)
}

/// The creation time of the newest snapshot for `path`, in Unix milliseconds,
/// read from the snapshot file names without opening them.
///
/// # Errors
///
/// Returns an error when the recovery directory cannot be read.
pub fn latest_snapshot_ms(root: &Path, path: &str) -> Result<Option<u64>, PlatformError> {
    let directory = note_directory(root, path)?;
    if !directory.is_dir() {
        return Ok(None);
    }
    let entries = fs::read_dir(&directory)
        .map_err(|error| PlatformError::io("read recovery directory", &error))?;
    let mut newest = None;
    for entry in entries {
        let entry = entry.map_err(|error| PlatformError::io("read recovery entry", &error))?;
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file = entry.path();
        if file.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let Some(created) = id_timestamp(stem) else {
            continue;
        };
        newest = Some(newest.map_or(created, |current: u64| current.max(created)));
    }
    Ok(newest)
}

/// The creation time carried by a snapshot id, before any collision suffix.
fn id_timestamp(stem: &str) -> Option<u64> {
    stem.split('-')
        .next()
        .and_then(|digits| digits.parse::<u64>().ok())
}

/// Reads one snapshot's content.
///
/// # Errors
///
/// Returns an error when the id is not a safe numeric snapshot name or the
/// file cannot be read.
pub fn read_snapshot(root: &Path, path: &str, id: &str) -> Result<String, PlatformError> {
    let directory = note_directory(root, path)?;
    let file = snapshot_path(&directory, id)?;
    let text = fs::read_to_string(&file)
        .map_err(|error| PlatformError::io("read recovery snapshot", &error))?;
    let snapshot =
        serde_json::from_str::<SnapshotFile>(&text).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
    Ok(snapshot.content)
}

/// Deletes one snapshot.
///
/// # Errors
///
/// Returns an error when the id is unsafe or the file cannot be removed.
pub fn delete_snapshot(root: &Path, path: &str, id: &str) -> Result<(), PlatformError> {
    let directory = note_directory(root, path)?;
    let file = snapshot_path(&directory, id)?;
    match fs::remove_file(&file) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PlatformError::io("remove recovery snapshot", &error)),
    }
}

/// Deletes every snapshot for `path`.
///
/// # Errors
///
/// Returns an error when the directory cannot be removed.
pub fn clear_snapshots(root: &Path, path: &str) -> Result<(), PlatformError> {
    let directory = note_directory(root, path)?;
    match fs::remove_dir_all(&directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PlatformError::io("clear recovery directory", &error)),
    }
}

/// Deletes every snapshot directory whose stored note path matches
/// `predicate`.
///
/// A deleted or renamed-away note has no live path left to clear, so folder
/// encryption uses this to find its plaintext history by the path recorded
/// inside each snapshot.
///
/// # Errors
///
/// Returns an error when the recovery directory cannot be read or a matching
/// directory cannot be removed.
pub(crate) fn clear_snapshots_matching(
    root: &Path,
    mut predicate: impl FnMut(&str) -> bool,
) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let metadata = layout.metadata_dir();
    layout.ensure_real_directory_inside(&metadata)?;
    let recovery = metadata.join("recovery");
    layout.ensure_real_directory_inside(&recovery)?;
    let entries = match fs::read_dir(&recovery) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(PlatformError::io("read recovery directory", &error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| PlatformError::io("read recovery entry", &error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| PlatformError::io("read recovery entry type", &error))?;
        if !file_type.is_dir() {
            continue;
        }
        let directory = entry.path();
        let files = match fs::read_dir(&directory) {
            Ok(files) => files,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(PlatformError::io("read recovery directory", &error)),
        };
        let mut matched = false;
        for file in files {
            let file = file.map_err(|error| PlatformError::io("read recovery entry", &error))?;
            let Ok(file_type) = file.file_type() else {
                continue;
            };
            let path = file.path();
            if !file_type.is_file() || path.extension().is_none_or(|extension| extension != "json")
            {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(snapshot) = serde_json::from_str::<SnapshotFile>(&text) else {
                continue;
            };
            if predicate(&snapshot.path) {
                matched = true;
                break;
            }
        }
        if matched {
            fs::remove_dir_all(&directory)
                .map_err(|error| PlatformError::io("clear recovery directory", &error))?;
        }
    }
    Ok(())
}

/// Deletes the local history of every file in the vault.
///
/// # Errors
///
/// Returns an error when the recovery directory cannot be removed.
pub fn clear_recovery_history(root: &Path) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let metadata = layout.metadata_dir();
    layout.ensure_real_directory_inside(&metadata)?;
    let directory = metadata.join("recovery");
    layout.ensure_real_directory_inside(&directory)?;
    match fs::remove_dir_all(&directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(PlatformError::io("clear recovery history", &error)),
    }
}

/// Moves the snapshots of a renamed note along with it, so that its history
/// stays reachable and is cleared when the note is encrypted.
///
/// # Errors
///
/// Returns an error when a path is not vault-relative or the history cannot be
/// moved.
pub fn move_snapshots(root: &Path, from: &str, to: &str) -> Result<(), PlatformError> {
    move_snapshots_in(&VaultLayout::new(root)?, from, to)
}

fn move_snapshots_in(layout: &VaultLayout, from: &str, to: &str) -> Result<(), PlatformError> {
    let source = note_directory_in(layout, from)?;
    let target = note_directory_in(layout, to)?;
    if source == target {
        return Ok(());
    }
    let entries = match fs::read_dir(&source) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(PlatformError::io("read recovery directory", &error)),
    };
    fs::create_dir_all(&target)
        .map_err(|error| PlatformError::io("create recovery directory", &error))?;
    for entry in entries {
        let entry = entry.map_err(|error| PlatformError::io("read recovery entry", &error))?;
        fs::rename(entry.path(), target.join(entry.file_name()))
            .map_err(|error| PlatformError::io("move recovery snapshot", &error))?;
    }
    fs::remove_dir(&source).map_err(|error| PlatformError::io("clear recovery directory", &error))
}

/// Moves the snapshots of every note below the renamed folder `to`. History is
/// secondary to the rename that already happened, so problems are only logged.
pub(crate) fn move_folder_snapshots(root: &Path, from: &str, to: &str) {
    let layout = match VaultLayout::new(root) {
        Ok(layout) => layout,
        Err(error) => {
            tracing::warn!(%error, "could not resolve vault for history move");
            return;
        }
    };
    let mut pending = vec![(layout.root().join(to), to.to_owned(), from.to_owned())];
    while let Some((directory, new_prefix, old_prefix)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let (Ok(file_type), Ok(name)) = (entry.file_type(), entry.file_name().into_string())
            else {
                continue;
            };
            let new = format!("{new_prefix}/{name}");
            let old = format!("{old_prefix}/{name}");
            if file_type.is_dir() {
                pending.push((entry.path(), new, old));
            } else if file_type.is_file()
                && let Err(error) = move_snapshots_in(&layout, &old, &new)
            {
                tracing::warn!(%error, note = new, "could not move local history");
            }
        }
    }
}

/// Resolves the per-note recovery directory, validating the relative path.
fn note_directory(root: &Path, path: &str) -> Result<PathBuf, PlatformError> {
    note_directory_in(&VaultLayout::new(root)?, path)
}

fn note_directory_in(layout: &VaultLayout, path: &str) -> Result<PathBuf, PlatformError> {
    let candidate = Path::new(path);
    if path.is_empty()
        || candidate.is_absolute()
        || candidate
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(PlatformError::Config {
            message: format!("recovery path `{path}` is not vault-relative"),
        });
    }
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    let hash = hasher.finish();
    let mut slug = String::new();
    for character in path.chars().take(48) {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug = slug.trim_matches('_');
    let metadata = layout.metadata_dir();
    layout.ensure_real_directory_inside(&metadata)?;
    let recovery = metadata.join("recovery");
    layout.ensure_real_directory_inside(&recovery)?;
    let directory = recovery.join(format!("{slug}-{hash:016x}"));
    layout.ensure_real_directory_inside(&directory)?;
    Ok(directory)
}

/// Rejects ids that could escape the note directory.
fn snapshot_path(directory: &Path, id: &str) -> Result<PathBuf, PlatformError> {
    if id.is_empty()
        || !id
            .chars()
            .all(|character| character.is_ascii_digit() || character == '-')
    {
        return Err(PlatformError::Config {
            message: format!("invalid recovery snapshot id `{id}`"),
        });
    }
    let file = directory.join(format!("{id}.json"));
    match fs::symlink_metadata(&file) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(PlatformError::InvalidVaultPath {
                path: file,
                reason: "file must not be a symlink",
            });
        }
        Ok(metadata) if !metadata.is_file() => {
            return Err(PlatformError::Io {
                context: "read recovery snapshot",
                message: format!("path `{}` is not a regular file", file.display()),
            });
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(PlatformError::io("read recovery snapshot", &error)),
    }
    Ok(file)
}

/// Removes snapshots older than `keep_days`.
fn prune(directory: &Path, keep_days: u32) -> Result<(), PlatformError> {
    let keep_ms = u64::from(keep_days)
        .saturating_mul(24)
        .saturating_mul(60)
        .saturating_mul(60)
        .saturating_mul(1000);
    let cutoff = now_ms().saturating_sub(keep_ms);
    let entries = fs::read_dir(directory)
        .map_err(|error| PlatformError::io("read recovery directory", &error))?;
    for entry in entries {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file = entry.path();
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let created = id_timestamp(stem);
        if created.is_some_and(|created| created < cutoff) {
            let _removed = fs::remove_file(&file);
        }
    }
    Ok(())
}

/// Milliseconds since the Unix epoch, saturating at zero for a pre-epoch clock.
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Replaces `path` through a temporary file in the same directory.
fn write_atomic(path: &Path, contents: &str) -> Result<(), PlatformError> {
    let Some(directory) = path.parent() else {
        return Err(PlatformError::Config {
            message: format!("recovery path `{}` has no parent", path.display()),
        });
    };
    let mut temporary = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| PlatformError::io("create temporary recovery snapshot", &error))?;
    temporary
        .write_all(contents.as_bytes())
        .map_err(|error| PlatformError::io("write recovery snapshot", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush recovery snapshot", &error))?;
    temporary
        .persist(path)
        .map_err(|error| PlatformError::io("replace recovery snapshot", &error.error))?;
    Ok(())
}

#[cfg(test)]
#[allow(
    clippy::assert_is_empty,
    reason = "tests assert that symlinked snapshot files produce no listed snapshots"
)]
mod tests {
    #[cfg(unix)]
    use super::{clear_recovery_history, clear_snapshots, delete_snapshot, move_snapshots};
    use super::{latest_snapshot_ms, list_snapshots, read_snapshot, save_snapshot};
    #[cfg(unix)]
    use crate::error::PlatformError;
    use std::fs;

    #[test]
    fn snapshots_round_trip_and_prune() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join(".painit")).unwrap();
        let saved = save_snapshot(root, "notes/alpha.md", "# alpha\n", 7).unwrap();
        assert_eq!(saved.path, "notes/alpha.md");
        let listed = list_snapshots(root, "notes/alpha.md").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            listed.first().map(|entry| entry.id.as_str()),
            Some(saved.id.as_str())
        );
        assert_eq!(
            read_snapshot(root, "notes/alpha.md", &saved.id).unwrap(),
            "# alpha\n"
        );
    }

    #[test]
    fn crafted_ids_and_paths_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join(".painit")).unwrap();
        assert!(save_snapshot(root, "../escape.md", "", 7).is_err());
        let saved = save_snapshot(root, "note.md", "text", 7).unwrap();
        assert!(read_snapshot(root, "note.md", "../../etc/passwd").is_err());
        assert!(read_snapshot(root, "note.md", &saved.id).is_ok());
    }

    #[test]
    fn latest_snapshot_time_comes_from_file_names_without_reading_contents() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join(".painit")).unwrap();
        let saved = save_snapshot(root, "notes/alpha.md", "# alpha\n", 7).unwrap();
        assert_eq!(
            latest_snapshot_ms(root, "notes/alpha.md").unwrap(),
            Some(saved.created_ms)
        );
        let note_dir = fs::read_dir(root.join(".painit/recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let newer = saved.created_ms.saturating_add(10_000);
        fs::write(note_dir.join(format!("{newer}-1.json")), "not json").unwrap();
        assert_eq!(
            latest_snapshot_ms(root, "notes/alpha.md").unwrap(),
            Some(newer)
        );
        assert_eq!(
            list_snapshots(root, "notes/alpha.md").unwrap().len(),
            1,
            "listing still parses contents, so the broken file is skipped"
        );
        assert_eq!(latest_snapshot_ms(root, "missing.md").unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_recovery_directories_are_rejected() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("vault");
        let outside = directory.path().join("outside");
        fs::create_dir_all(root.join(".painit")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("kept.txt"), "keep").unwrap();
        let saved = save_snapshot(&root, "note.md", "text", 7).unwrap();
        let note_dir = fs::read_dir(root.join(".painit/recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        fs::remove_dir_all(&note_dir).unwrap();
        symlink(&outside, &note_dir).unwrap();

        assert!(list_snapshots(&root, "note.md").is_err());
        assert!(latest_snapshot_ms(&root, "note.md").is_err());
        assert!(read_snapshot(&root, "note.md", &saved.id).is_err());
        assert!(delete_snapshot(&root, "note.md", &saved.id).is_err());
        assert!(move_snapshots(&root, "note.md", "renamed.md").is_err());
        assert!(clear_snapshots(&root, "note.md").is_err());
        assert!(
            outside.join("kept.txt").is_file(),
            "the linked directory must be left untouched"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_recovery_root_is_rejected_even_inside_the_vault() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("vault");
        fs::create_dir_all(root.join(".painit/real-recovery")).unwrap();
        symlink(
            root.join(".painit/real-recovery"),
            root.join(".painit/recovery"),
        )
        .unwrap();

        assert!(save_snapshot(&root, "note.md", "text", 7).is_err());
        assert!(list_snapshots(&root, "note.md").is_err());
        let error = clear_recovery_history(&root).unwrap_err();
        assert!(matches!(error, PlatformError::InvalidVaultPath { .. }));
        assert!(!error.to_string().contains("escapes"), "{error}");
        assert!(root.join(".painit/real-recovery").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_snapshot_files_are_not_listed_read_or_deleted() {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("vault");
        fs::create_dir_all(root.join(".painit")).unwrap();
        let saved = save_snapshot(&root, "note.md", "text", 7).unwrap();
        let note_dir = fs::read_dir(root.join(".painit/recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let snapshot = note_dir.join(format!("{}.json", saved.id));
        let target = root.join(".painit/snapshot-target.json");
        fs::rename(&snapshot, &target).unwrap();
        symlink(&target, &snapshot).unwrap();

        assert!(list_snapshots(&root, "note.md").unwrap().is_empty());
        assert!(read_snapshot(&root, "note.md", &saved.id).is_err());
        let error = delete_snapshot(&root, "note.md", &saved.id).unwrap_err();
        assert!(matches!(error, PlatformError::InvalidVaultPath { .. }));
        assert!(!error.to_string().contains("escapes"), "{error}");
        assert!(target.is_file());
        assert!(snapshot.symlink_metadata().is_ok());
    }
}
