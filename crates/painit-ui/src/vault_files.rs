//! The files a view may touch inside the open vault.
//!
//! Notes, canvases and bases name other files, and a vault can come from
//! someone else. Every such name goes through [`resolve`], and every write
//! goes through [`crate::UiBackend::replace_file`], so neither can leave the
//! vault.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::backend::UiBackend;

/// The largest note an embed inlines.
pub(crate) const MAX_EMBED_BYTES: u64 = 4 * 1024 * 1024;

/// Returns whether `value` ends in a Markdown extension, ignoring case.
pub(crate) fn has_markdown_extension(value: &str) -> bool {
    value
        .rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Returns whether any `/` or `\` separated segment starts with a dot.
pub(crate) fn is_hidden_vault_path(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|segment| segment.starts_with('.'))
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
}
