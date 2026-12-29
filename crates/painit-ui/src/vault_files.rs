//! The files a view may touch inside the open vault.
//!
//! Notes, canvases and bases name other files, and a vault can come from
//! someone else. Every such name goes through [`resolve`], and every write
//! goes through [`crate::UiBackend::replace_file`], so neither can leave the
//! vault.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use painit_core::settings::{DEFAULT_CONFIG_DIR, OBSIDIAN_CONFIG_DIR};

use crate::backend::UiBackend;

pub(crate) use painit_core::{
    has_markdown_extension, is_hidden_vault_path, strip_markdown_extension,
};

/// The largest note an embed inlines.
pub(crate) const MAX_EMBED_BYTES: u64 = 4 * 1024 * 1024;

/// Largest JSON configuration document a view reads directly.
pub(crate) const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Returns the vault's configuration directory name: `.obsidian` when the
/// vault has a real `.obsidian` directory, otherwise painit's `.painit`.
///
/// A symlinked or non-directory `.obsidian` is ignored, matching the platform
/// layout so a view never reads through a link the backend would refuse.
#[must_use]
pub(crate) fn config_dir_name(root: &Path) -> &'static str {
    match std::fs::symlink_metadata(root.join(OBSIDIAN_CONFIG_DIR)) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            OBSIDIAN_CONFIG_DIR
        }
        _ => DEFAULT_CONFIG_DIR,
    }
}

/// Turns a name written in vault content into a path below `root`.
///
/// Returns `None` for an absolute path elsewhere, for `..`, and for a symlink
/// that leads out of the vault. The file itself does not have to exist.
#[must_use]
pub(crate) fn resolve(root: &Path, name: &Path) -> Option<PathBuf> {
    let relative = if name.is_absolute() {
        name.strip_prefix(root).ok()?
    } else {
        name
    };
    let mut parts = relative.components().peekable();
    parts.peek()?;
    if !parts.all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        return None;
    }
    let path = root.join(relative);
    let canonical_root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // In-memory test backends may use a placeholder root that does not
            // exist on disk. With no real root, the lexical checks above are
            // all that can apply.
            let root_missing = std::fs::symlink_metadata(root)
                .is_err_and(|metadata_error| metadata_error.kind() == std::io::ErrorKind::NotFound);
            return root_missing.then_some(path);
        }
        Err(_) => return None,
    };
    let mut current = path.as_path();
    loop {
        match current.canonicalize() {
            Ok(real) => {
                return real.starts_with(&canonical_root).then_some(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::symlink_metadata(current)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink())
                {
                    return None;
                }
                current = current.parent()?;
            }
            Err(_) => return None,
        }
    }
}

/// Reads a vault file as text, or `None` when it is outside the vault, larger
/// than `max_bytes`, or not text.
#[must_use]
pub(crate) fn read_text(root: &Path, name: &Path, max_bytes: u64) -> Option<String> {
    let path = resolve(root, name)?;
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Reads a non-symlink regular vault file as text within `max_bytes`.
///
/// Unlike [`read_text`], this refuses symlinked files even when their target
/// stays inside the vault. Use it for `.painit` configuration documents.
pub(crate) fn read_regular_text(root: &Path, name: &Path, max_bytes: u64) -> Option<String> {
    let path = resolve(root, name)?;
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > max_bytes {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Returns whether a scan entry is a real directory, rejecting symlinked
/// directories but allowing symlinked files that resolve inside the vault.
///
/// Returns `None` for symlinks that escape the vault or do not resolve, and for
/// symlinked directories. Shared by Bases and PDF bare-name embed lookup.
pub(crate) fn scan_entry_is_dir(
    root: &Path,
    path: &Path,
    file_type: std::fs::FileType,
) -> Option<bool> {
    if !file_type.is_symlink() {
        return Some(file_type.is_dir());
    }
    let resolved = resolve(root, path)?;
    (!resolved.is_dir()).then_some(false)
}

/// The open vault as a view sees it: where it is, and how to save into it.
#[derive(Clone)]
pub struct VaultFiles {
    root: PathBuf,
    backend: Arc<dyn UiBackend>,
}

impl std::fmt::Debug for VaultFiles {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VaultFiles")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl VaultFiles {
    /// Returns the files of the vault at `root`.
    #[must_use]
    pub fn new(root: PathBuf, backend: Arc<dyn UiBackend>) -> Self {
        Self { root, backend }
    }

    /// The vault folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the path of one document in the vault's configuration
    /// directory.
    #[must_use]
    pub(crate) fn config_path(&self, file: &str) -> PathBuf {
        self.root.join(config_dir_name(&self.root)).join(file)
    }

    /// Writes a file inside the vault, replacing the one that is there.
    ///
    /// # Errors
    ///
    /// Returns a message for the user when `path` is outside the vault or the
    /// write fails.
    pub fn replace(&self, path: &Path, bytes: &[u8]) -> Result<(), String> {
        let relative = path
            .strip_prefix(&self.root)
            .ok()
            .and_then(Path::to_str)
            .ok_or_else(|| format!("{} is outside the vault", path.display()))?;
        self.backend
            .replace_file(&self.root, &relative.replace('\\', "/"), bytes)
            .map_err(|error| format!("could not write {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[cfg(unix)]
    use super::{read_regular_text, scan_entry_is_dir};
    use super::{read_text, resolve};

    #[test]
    fn names_from_a_vault_stay_inside_it() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(directory.path().join("secret.md"), "secret").unwrap();
        std::fs::write(root.join("note.md"), "note").unwrap();
        for refused in ["/etc/passwd", "../secret.md", "a/../../secret.md", ""] {
            assert_eq!(resolve(&root, Path::new(refused)), None, "{refused}");
        }
        assert_eq!(
            read_text(&root, Path::new("note.md"), 10).as_deref(),
            Some("note")
        );
        assert_eq!(
            read_text(&root, &root.join("note.md"), 10).as_deref(),
            Some("note")
        );
        assert_eq!(read_text(&root, Path::new("note.md"), 3), None);
        assert!(resolve(&root, Path::new("not/there/yet.canvas")).is_some());
        let missing_root = directory.path().join("mock-vault");
        assert!(resolve(&missing_root, Path::new("Board.canvas")).is_some());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(directory.path().join("secret.md"), root.join("link.md"))
                .unwrap();
            assert_eq!(resolve(&root, Path::new("link.md")), None);
            let outside = directory.path().join("outside");
            std::fs::create_dir(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, root.join("escaped")).unwrap();
            assert_eq!(resolve(&root, Path::new("escaped/missing.md")), None);
            assert_eq!(resolve(&root, Path::new("escaped/deeper/missing.md")), None);
            std::os::unix::fs::symlink(outside.join("absent.md"), root.join("dangling.md"))
                .unwrap();
            assert_eq!(resolve(&root, Path::new("dangling.md")), None);
        }
    }

    #[cfg(unix)]
    #[test]
    fn regular_text_and_scan_dir_helpers_reject_symlinks_and_cycles() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("vault");
        std::fs::create_dir_all(root.join("real-dir")).unwrap();
        std::fs::write(root.join("real-dir/file.txt"), "ok").unwrap();
        std::os::unix::fs::symlink(root.join("real-dir"), root.join("linked-dir")).unwrap();
        std::os::unix::fs::symlink(root.join("real-dir/file.txt"), root.join("linked-file.txt"))
            .unwrap();

        // In-vault symlinked file resolves for embeds, not for config JSON.
        assert_eq!(
            read_text(&root, Path::new("linked-file.txt"), 10).as_deref(),
            Some("ok")
        );
        assert_eq!(
            read_regular_text(&root, Path::new("linked-file.txt"), 10),
            None
        );
        assert_eq!(
            read_regular_text(&root, Path::new("real-dir/file.txt"), 10).as_deref(),
            Some("ok")
        );
        assert_eq!(
            read_regular_text(&root, Path::new("real-dir/file.txt"), 1),
            None
        );

        let kind = |name: &str| {
            std::fs::read_dir(&root)
                .unwrap()
                .map(|entry| entry.unwrap())
                .find(|entry| entry.file_name().to_string_lossy() == name)
                .unwrap()
                .file_type()
                .unwrap()
        };
        assert_eq!(
            scan_entry_is_dir(&root, &root.join("real-dir"), kind("real-dir")),
            Some(true)
        );
        assert_eq!(
            scan_entry_is_dir(&root, &root.join("linked-dir"), kind("linked-dir")),
            None
        );
        assert_eq!(
            scan_entry_is_dir(
                &root,
                &root.join("linked-file.txt"),
                kind("linked-file.txt")
            ),
            Some(false)
        );
    }
}
