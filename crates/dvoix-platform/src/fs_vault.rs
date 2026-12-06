//! Crash-safe filesystem storage and recursive vault scanning.
//!
//! [`FsVault`] implements the synchronous [`VaultStorage`] and [`VaultScanner`]
//! ports. Callers run these methods on a blocking worker, never inside a GPUI
//! render callback and never inside an `async fn`.
//!
//! Writes follow the same-directory temporary file, `sync_all`, atomic rename
//! sequence. Scans skip `.git` and `.dvoix`, guard against symlink cycles, and
//! report permission or non-UTF-8 problems as non-fatal diagnostics.
//!
//! [`FsVault::scan_report`] preserves those diagnostics and returns partial
//! results. The portable [`VaultScanner::scan`] trait fails with
//! [`VaultError::Io`] when an entry could not be read, so trait-only callers
//! cannot mistake unreadable notes for deletions.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use dvoix_core::{
    ContentDigest, NoteContent, NoteFileMetadata, NotePath, VaultError, VaultScanner, VaultStorage,
};
use tempfile::Builder;
use tracing::warn;

use crate::error::PlatformError;

/// Directory names that hold application-internal data and must never be
/// scanned as notes.
const INTERNAL_DIRECTORIES: [&str; 2] = [".git", ".dvoix"];

/// Maximum directory nesting depth accepted by the scanner.
///
/// The limit is defence in depth against pathological trees; symlink cycles are
/// detected independently through canonical directory tracking.
const MAX_SCAN_DEPTH: usize = 64;

/// Validated layout of a vault directory.
///
/// The root is canonicalized at construction so later containment checks cannot
/// be confused by a relative path or a symlinked vault entry point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultLayout {
    root: PathBuf,
}

impl VaultLayout {
    /// Validates and canonicalizes a vault root.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::InvalidVaultRoot`] when `root` is empty or not a
    /// directory, and [`PlatformError::Io`] when the root cannot be resolved.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, PlatformError> {
        let root = root.into();
        if root.as_os_str().is_empty() {
            return Err(PlatformError::InvalidVaultRoot {
                path: root,
                reason: "vault root must not be empty",
            });
        }
        let metadata = fs::metadata(&root)
            .map_err(|error| PlatformError::io("read vault root metadata", &error))?;
        if !metadata.is_dir() {
            return Err(PlatformError::InvalidVaultRoot {
                path: root,
                reason: "vault root must be a directory",
            });
        }
        let root = fs::canonicalize(&root)
            .map_err(|error| PlatformError::io("resolve vault root", &error))?;
        Ok(Self { root })
    }

    /// Returns the canonical vault root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the vault metadata directory (`<vault>/.dvoix`).
    #[must_use]
    pub fn metadata_dir(&self) -> PathBuf {
        self.root.join(".dvoix")
    }

    /// Returns the vault-local plugin directory (`<vault>/.dvoix/plugins`).
    #[must_use]
    pub fn plugins_dir(&self) -> PathBuf {
        self.metadata_dir().join("plugins")
    }

    /// Creates the metadata and plugin directories after verifying that every
    /// existing component stays inside the vault root.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when a symlinked `.dvoix`
    /// component resolves outside the vault, and [`PlatformError::Io`] when the
    /// directories cannot be created or resolved.
    pub fn ensure_directories(&self) -> Result<(), PlatformError> {
        let metadata_dir = self.metadata_dir();
        let plugins_dir = self.plugins_dir();

        self.ensure_inside(&metadata_dir)?;
        match plugins_dir.try_exists() {
            Ok(true) => self.ensure_inside(&plugins_dir)?,
            Ok(false) => {}
            Err(error) => {
                return Err(PlatformError::io("check vault plugin directory", &error));
            }
        }

        fs::create_dir_all(&plugins_dir)
            .map_err(|error| PlatformError::io("create vault metadata directories", &error))?;

        self.ensure_inside(&metadata_dir)?;
        self.ensure_inside(&plugins_dir)
    }

    /// Resolves the nearest existing ancestor of `path` and verifies that it
    /// stays inside the vault root.
    ///
    /// This accepts not-yet-created paths, which lets callers validate a target
    /// before creating its parent directories.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when the resolved ancestor
    /// leaves the vault, and [`PlatformError::Io`] when resolution fails for
    /// reasons other than the path not existing yet.
    pub fn ensure_inside(&self, path: &Path) -> Result<(), PlatformError> {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.root.join(path)
        };
        let mut current = candidate.as_path();
        loop {
            match fs::canonicalize(current) {
                Ok(canonical) => {
                    return if canonical.starts_with(&self.root) {
                        Ok(())
                    } else {
                        Err(PlatformError::VaultPathEscape { path: canonical })
                    };
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    current = current
                        .parent()
                        .ok_or_else(|| PlatformError::VaultPathEscape {
                            path: candidate.clone(),
                        })?;
                }
                Err(error) => {
                    return Err(PlatformError::io("resolve vault path", &error));
                }
            }
        }
    }
}

/// Typed, non-fatal problem encountered while scanning a vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileDiagnosticKind {
    /// The scanner was not allowed to read a directory or entry.
    PermissionDenied,
    /// A file or directory name was not valid UTF-8.
    NonUtf8Path,
    /// A `.md` file did not satisfy [`NotePath`] invariants.
    InvalidNotePath,
    /// A symlink cycle or already-visited directory was encountered.
    SymlinkLoop,
    /// The directory tree exceeded [`MAX_SCAN_DEPTH`].
    DepthLimit,
    /// Another filesystem error occurred for this individual entry.
    Io,
}

impl FileDiagnosticKind {
    /// Returns a short stable label for logs and UI diagnostics.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PermissionDenied => "permission denied",
            Self::NonUtf8Path => "non-UTF-8 path",
            Self::InvalidNotePath => "invalid note path",
            Self::SymlinkLoop => "symlink loop",
            Self::DepthLimit => "depth limit",
            Self::Io => "I/O error",
        }
    }
}

/// A non-fatal problem reported for a single scanned entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiagnostic {
    path: PathBuf,
    kind: FileDiagnosticKind,
    message: String,
}

impl FileDiagnostic {
    fn new(path: PathBuf, kind: FileDiagnosticKind, message: impl Into<String>) -> Self {
        Self {
            path,
            kind,
            message: message.into(),
        }
    }

    fn from_io(path: PathBuf, error: &io::Error) -> Self {
        let kind = if error.kind() == io::ErrorKind::PermissionDenied {
            FileDiagnosticKind::PermissionDenied
        } else {
            FileDiagnosticKind::Io
        };
        Self::new(path, kind, error.to_string())
    }

    /// Returns the entry that produced the diagnostic.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the typed diagnostic category.
    #[must_use]
    pub const fn kind(&self) -> FileDiagnosticKind {
        self.kind
    }

    /// Returns the human-readable detail.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// Result of a vault scan with non-fatal diagnostics preserved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    notes: Vec<NotePath>,
    diagnostics: Vec<FileDiagnostic>,
}

impl ScanReport {
    /// Returns the discovered Markdown notes in deterministic path order.
    #[must_use]
    pub fn notes(&self) -> &[NotePath] {
        &self.notes
    }

    /// Returns non-fatal diagnostics for entries that could not be scanned.
    #[must_use]
    pub fn diagnostics(&self) -> &[FileDiagnostic] {
        &self.diagnostics
    }

    /// Returns whether the scan completed without any diagnostics.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.diagnostics.is_empty()
    }

    /// Consumes the report and returns its notes and diagnostics.
    #[must_use]
    pub fn into_parts(self) -> (Vec<NotePath>, Vec<FileDiagnostic>) {
        (self.notes, self.diagnostics)
    }
}

/// Filesystem-backed vault implementing the storage and scanner ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsVault {
    layout: VaultLayout,
}

impl FsVault {
    /// Opens an existing vault directory.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::InvalidVaultRoot`] when the root is empty or not
    /// a directory, and [`PlatformError::Io`] when it cannot be resolved.
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, PlatformError> {
        Ok(Self {
            layout: VaultLayout::new(root)?,
        })
    }

    /// Returns the canonical vault root.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.layout.root()
    }

    /// Returns the validated vault layout.
    #[must_use]
    pub const fn layout(&self) -> &VaultLayout {
        &self.layout
    }

    /// Scans the vault and preserves non-fatal diagnostics.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the vault root disappeared and
    /// [`VaultError::Io`] when the root itself cannot be read or is not a
    /// directory. Problems with individual entries are returned as
    /// [`ScanReport::diagnostics`] instead.
    pub fn scan_report(&self) -> Result<ScanReport, VaultError> {
        let root = self.root();
        let metadata =
            fs::metadata(root).map_err(|error| vault_io_for_path(root.to_path_buf(), error))?;
        if !metadata.is_dir() {
            return Err(VaultError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "vault root is not a directory",
            )));
        }

        let mut report = ScanReport::default();
        let mut visited = HashSet::new();
        match fs::canonicalize(root) {
            Ok(canonical) => {
                visited.insert(canonical);
            }
            Err(error) => {
                report
                    .diagnostics
                    .push(FileDiagnostic::from_io(root.to_path_buf(), &error));
                return Ok(report);
            }
        }

        let mut pending = vec![(root.to_path_buf(), 0_usize)];
        while let Some((directory, depth)) = pending.pop() {
            if depth > MAX_SCAN_DEPTH {
                report.diagnostics.push(FileDiagnostic::new(
                    directory,
                    FileDiagnosticKind::DepthLimit,
                    format!("directory nesting exceeds {MAX_SCAN_DEPTH} levels"),
                ));
                continue;
            }

            let entries = match fs::read_dir(&directory) {
                Ok(entries) => entries,
                Err(error) => {
                    report
                        .diagnostics
                        .push(FileDiagnostic::from_io(directory, &error));
                    continue;
                }
            };

            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(error) => {
                        report
                            .diagnostics
                            .push(FileDiagnostic::from_io(directory.clone(), &error));
                        continue;
                    }
                };
                self.collect_entry(&entry, depth, &mut visited, &mut report, &mut pending);
            }
        }

        report.notes.sort();
        report
            .diagnostics
            .sort_by(|left, right| left.path.cmp(&right.path).then(left.kind.cmp(&right.kind)));
        Ok(report)
    }

    fn collect_entry(
        &self,
        entry: &fs::DirEntry,
        depth: usize,
        visited: &mut HashSet<PathBuf>,
        report: &mut ScanReport,
        pending: &mut Vec<(PathBuf, usize)>,
    ) {
        let path = entry.path();
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            report.diagnostics.push(FileDiagnostic::new(
                path,
                FileDiagnosticKind::NonUtf8Path,
                "file name is not valid UTF-8",
            ));
            return;
        };

        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                report
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                return;
            }
        };

        let metadata = if file_type.is_symlink() {
            match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    report
                        .diagnostics
                        .push(FileDiagnostic::from_io(path, &error));
                    return;
                }
            }
        } else {
            match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    report
                        .diagnostics
                        .push(FileDiagnostic::from_io(path, &error));
                    return;
                }
            }
        };

        if metadata.is_dir() {
            if INTERNAL_DIRECTORIES
                .iter()
                .any(|internal| name.eq_ignore_ascii_case(internal))
            {
                return;
            }
            match fs::canonicalize(&path) {
                Ok(canonical) => {
                    if !visited.insert(canonical) {
                        report.diagnostics.push(FileDiagnostic::new(
                            path,
                            FileDiagnosticKind::SymlinkLoop,
                            "directory was already visited through another path",
                        ));
                        return;
                    }
                }
                Err(error) => {
                    report
                        .diagnostics
                        .push(FileDiagnostic::from_io(path, &error));
                    return;
                }
            }
            pending.push((path, depth.saturating_add(1)));
            return;
        }

        if !is_markdown_name(name) {
            return;
        }

        let Ok(relative) = path.strip_prefix(self.root()) else {
            report.diagnostics.push(FileDiagnostic::new(
                path,
                FileDiagnosticKind::InvalidNotePath,
                "note is outside the vault root",
            ));
            return;
        };
        let Some(relative) = relative.to_str() else {
            report.diagnostics.push(FileDiagnostic::new(
                path,
                FileDiagnosticKind::NonUtf8Path,
                "note path is not valid UTF-8",
            ));
            return;
        };
        match NotePath::parse(relative) {
            Ok(note) => report.notes.push(note),
            Err(error) => {
                report.diagnostics.push(FileDiagnostic::new(
                    path,
                    FileDiagnosticKind::InvalidNotePath,
                    error.to_string(),
                ));
            }
        }
    }
}

impl VaultScanner for FsVault {
    fn scan(&self) -> Result<Vec<NotePath>, VaultError> {
        let report = self.scan_report()?;
        let mut blocking = None;
        for diagnostic in report.diagnostics() {
            warn!(
                path = %diagnostic.path().display(),
                kind = diagnostic.kind().label(),
                message = diagnostic.message(),
                "vault scan diagnostic"
            );
            if blocking.is_none()
                && matches!(
                    diagnostic.kind(),
                    FileDiagnosticKind::PermissionDenied
                        | FileDiagnosticKind::Io
                        | FileDiagnosticKind::SymlinkLoop
                        | FileDiagnosticKind::DepthLimit
                )
            {
                blocking = Some((
                    diagnostic.path().to_path_buf(),
                    diagnostic.kind(),
                    diagnostic.message().to_owned(),
                ));
            }
        }
        if let Some((path, kind, message)) = blocking {
            return Err(VaultError::Io(io::Error::other(format!(
                "vault scan could not fully read `{}` ({}): {message}; use `FsVault::scan_report` for partial results",
                path.display(),
                kind.label()
            ))));
        }
        let (notes, _) = report.into_parts();
        Ok(notes)
    }
}

impl VaultStorage for FsVault {
    fn read(&self, path: &NotePath) -> Result<NoteContent, VaultError> {
        let target = self.root().join(path.to_path_buf());
        let bytes = fs::read(&target).map_err(|error| vault_io_for_path(target, error))?;
        let source = String::from_utf8(bytes).map_err(|error| {
            VaultError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("note `{path}` is not valid UTF-8: {error}"),
            ))
        })?;
        Ok(NoteContent::new(source))
    }

    fn write_atomically(
        &self,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, VaultError> {
        let target = self.root().join(path.to_path_buf());
        let parent = target.parent().ok_or_else(|| {
            VaultError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "note path has no parent directory",
            ))
        })?;
        fs::create_dir_all(parent)?;

        let mut temporary = Builder::new()
            .prefix(".dvoix-tmp-")
            .suffix(".tmp")
            .tempfile_in(parent)?;
        temporary.write_all(content.as_str().as_bytes())?;
        temporary.flush()?;
        temporary.as_file().sync_all()?;

        if let Ok(existing) = fs::metadata(&target) {
            fs::set_permissions(temporary.path(), existing.permissions())?;
        }

        temporary
            .persist(&target)
            .map_err(|error| VaultError::Io(error.error))?;

        // Renaming is durable only once the directory entry is flushed on Unix.
        #[cfg(unix)]
        {
            fs::File::open(parent)?.sync_all()?;
        }

        Ok(content.digest())
    }

    fn remove(&self, path: &NotePath) -> Result<(), VaultError> {
        let target = self.root().join(path.to_path_buf());
        fs::remove_file(&target).map_err(|error| vault_io_for_path(target, error))
    }

    fn rename(&self, from: &NotePath, to: &NotePath) -> Result<(), VaultError> {
        let source = self.root().join(from.to_path_buf());
        let target = self.root().join(to.to_path_buf());

        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        rename_no_replace(&source, &target).map_err(|error| vault_io_for_path(source, error))
    }

    fn metadata(&self, path: &NotePath) -> Result<NoteFileMetadata, VaultError> {
        let target = self.root().join(path.to_path_buf());
        let metadata =
            fs::metadata(&target).map_err(|error| vault_io_for_path(target.clone(), error))?;
        let bytes = fs::read(&target).map_err(|error| vault_io_for_path(target, error))?;
        Ok(NoteFileMetadata {
            digest: ContentDigest::of(&bytes),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

fn is_markdown_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

fn vault_io_for_path(path: PathBuf, error: io::Error) -> VaultError {
    if error.kind() == io::ErrorKind::NotFound {
        VaultError::NotFound { path }
    } else {
        VaultError::Io(error)
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "redox"
))]
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;

    match renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(error)
            if error == Errno::INVAL || error == Errno::NOSYS || error == Errno::OPNOTSUPP =>
        {
            // Some network and FUSE filesystems do not implement
            // `RENAME_NOREPLACE`; fall back to the best-effort pre-check.
            rename_with_precheck(source, target)
        }
        Err(error) => Err(io::Error::from(error)),
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "redox"
)))]
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    rename_with_precheck(source, target)
}

fn rename_with_precheck(source: &Path, target: &Path) -> io::Result<()> {
    // `std::fs::rename` replaces an existing destination on platforms without
    // a safe no-replace wrapper. The pre-check is best effort on those targets.
    match fs::symlink_metadata(target) {
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "rename target already exists",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::rename(source, target)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use dvoix_core::{NoteContent, NotePath, VaultStorage};
    use tempfile::TempDir;

    use super::{FileDiagnosticKind, FsVault, VaultLayout};

    fn note(path: &str) -> NotePath {
        NotePath::parse(path).expect("test note path should parse")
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
        fs::create_dir_all(directory.path().join(".dvoix/plugins")).expect(".dvoix");
        fs::create_dir_all(directory.path().join("notes")).expect("notes");
        fs::write(directory.path().join(".git/hidden.md"), "hidden").expect("hidden note");
        fs::write(directory.path().join(".dvoix/plugins/plugin.md"), "plugin")
            .expect("plugin note");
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
        fs::write(directory.path().join(invalid_name), "invalid").expect("invalid name");

        let vault = FsVault::new(directory.path()).expect("vault should open");
        let report = vault.scan_report().expect("scan should succeed");
        assert_eq!(report.notes(), &[note("loop/note.md")]);
        assert!(
            report
                .diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.kind() == FileDiagnosticKind::SymlinkLoop)
        );
        assert!(
            report
                .diagnostics()
                .iter()
                .any(|diagnostic| { diagnostic.kind() == FileDiagnosticKind::NonUtf8Path })
        );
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
        let outside = TempDir::new().expect("outside directory");
        let layout = VaultLayout::new(directory.path()).expect("layout");

        assert!(layout.ensure_inside(&layout.metadata_dir()).is_ok());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let escape = directory.path().join(".dvoix");
            symlink(outside.path(), &escape).expect("escape symlink");
            assert!(matches!(
                layout.ensure_directories(),
                Err(crate::PlatformError::VaultPathEscape { .. })
            ));
        }
    }
}
