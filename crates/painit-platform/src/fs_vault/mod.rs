//! Crash-safe filesystem storage and recursive vault scanning.
//!
//! [`FsVault`] implements the synchronous [`VaultStorage`] and [`VaultScanner`]
//! ports. Callers run these methods on a blocking worker, never inside a GPUI
//! render callback and never inside an `async fn`.
//!
//! Writes follow the same-directory temporary file, `sync_all`, atomic rename
//! sequence. Scans skip all dot-prefixed hidden entries (including `.git`,
//! `.painit`, and `.obsidian`), follow no symlinked folder, and report
//! permission, non-UTF-8,
//! and escaped-symlink problems as non-fatal diagnostics. Storage operations
//! additionally refuse symlinked parents and
//! symlinked targets, so a vault entry can never read, write, rename, or delete
//! content outside the canonical vault root.
//!
//! [`FsVault::scan_report`] preserves those diagnostics and returns partial
//! results. The portable [`VaultScanner::scan`] trait fails with
//! [`VaultError::Io`] when an entry could not be read, so trait-only callers
//! cannot mistake unreadable notes for deletions.

use std::fs;
use std::io;
#[cfg(not(unix))]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use painit_core::settings::{DEFAULT_CONFIG_DIR, OBSIDIAN_CONFIG_DIR, TrashOption};
use painit_core::{
    ContentDigest, FileFingerprint, NoteContent, NoteFileMetadata, NotePath, ScannedNote,
    VaultError, VaultScanner, VaultStorage, has_markdown_extension,
};
use rayon::prelude::*;
use tracing::warn;

use crate::error::PlatformError;

pub use painit_core::is_hidden_vault_path;

/// Directory names that hold application-internal data and must never be
/// scanned as notes.
pub(crate) const LOCAL_TRASH_DIRECTORY: &str = ".trash";

const INTERNAL_DIRECTORIES: [&str; 4] = [
    ".git",
    DEFAULT_CONFIG_DIR,
    OBSIDIAN_CONFIG_DIR,
    LOCAL_TRASH_DIRECTORY,
];

/// Full path of `path` under the vault `root`.
fn target_path(root: &Path, path: &NotePath) -> PathBuf {
    root.join(path.to_path_buf())
}

/// A permission error naming the path and the reason it was refused.
fn permission_denied(path: &Path, reason: &str) -> VaultError {
    VaultError::Io(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("path `{}` {reason}", path.display()),
    ))
}

/// An invalid-input error for a path that is not a regular file.
fn wrong_file_type(path: &Path) -> VaultError {
    VaultError::Io(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("path `{}` is not a regular file", path.display()),
    ))
}

/// Returns whether `name` denotes an application-internal directory that
/// folder validation and vault path guards must block.
///
/// The scanner and watcher use [`is_hidden_vault_path`], which subsumes these
/// names and every other dot-prefixed path. Every entry in
/// `INTERNAL_DIRECTORIES` starts with a dot, so the subsumption is structural.
#[must_use]
pub fn is_internal_directory_name(name: &str) -> bool {
    INTERNAL_DIRECTORIES
        .iter()
        .any(|internal| name.eq_ignore_ascii_case(internal))
}

/// Maximum directory nesting depth accepted by the scanner.
///
/// The limit is defence in depth against pathological trees. Symlinked folders
/// are never followed, so they cannot form a cycle.
const MAX_SCAN_DEPTH: usize = 64;

/// Minimum number of top-level subdirectories before scanning
/// fans out across `rayon` worker threads.
const PARALLEL_SCAN_THRESHOLD: usize = 4;

/// Whether directory traversal may create missing vault directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirOpenMode {
    /// Every parent directory must already exist.
    ExistingOnly,
    /// Missing parent directories are created inside the vault root.
    CreateIfMissing,
}

/// What an attachment write does when the target already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExistingFile {
    /// Fail and leave the file alone.
    Refuse,
    /// Replace the regular file, keeping its permissions.
    Replace,
}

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

    /// Creates a vault root when it does not exist and initializes its metadata
    /// directories.
    ///
    /// The root is validated with [`VaultLayout::new`] before any directory is
    /// created, so an existing regular file, a dangling symlink, or a symlink
    /// that does not resolve to a directory is rejected instead of being
    /// overwritten.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::InvalidVaultRoot`] when `root` is empty or not a
    /// directory, [`PlatformError::VaultPathEscape`] when a `.painit` component
    /// resolves outside the vault, and [`PlatformError::Io`] when the root or
    /// metadata directories cannot be created or resolved.
    pub fn create(root: impl Into<PathBuf>) -> Result<Self, PlatformError> {
        let root = root.into();
        if root.as_os_str().is_empty() {
            return Err(PlatformError::InvalidVaultRoot {
                path: root,
                reason: "vault root must not be empty",
            });
        }

        match fs::symlink_metadata(&root) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    match fs::metadata(&root) {
                        Ok(target) if target.is_dir() => {}
                        Ok(_) => {
                            return Err(PlatformError::InvalidVaultRoot {
                                path: root,
                                reason: "vault root symlink must resolve to a directory",
                            });
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            return Err(PlatformError::InvalidVaultRoot {
                                path: root,
                                reason: "vault root symlink does not resolve",
                            });
                        }
                        Err(error) => {
                            return Err(PlatformError::io("resolve vault root symlink", &error));
                        }
                    }
                } else if !metadata.is_dir() {
                    return Err(PlatformError::InvalidVaultRoot {
                        path: root,
                        reason: "vault root must be a directory",
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(&root)
                    .map_err(|error| PlatformError::io("create vault root", &error))?;
            }
            Err(error) => {
                return Err(PlatformError::io("read vault root metadata", &error));
            }
        }

        let layout = Self::new(root)?;
        layout.ensure_directories()?;
        Ok(layout)
    }

    /// Returns the canonical vault root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns painit's own metadata directory (`<vault>/.painit`).
    ///
    /// This holds painit-only data such as installed plugins, recovery
    /// snapshots, and the encryption recipient. Obsidian-compatible settings
    /// live in [`VaultLayout::config_dir`] instead.
    #[must_use]
    pub fn metadata_dir(&self) -> PathBuf {
        self.root.join(DEFAULT_CONFIG_DIR)
    }

    /// Returns the vault's configuration directory.
    ///
    /// A vault that already has a real `.obsidian/` directory uses it, so an
    /// existing Obsidian vault opens with its settings, workspace, and graph
    /// and painit writes changes back where Obsidian reads them. Every other
    /// vault uses painit's own `.painit/`. A symlinked or non-directory
    /// `.obsidian` is ignored so painit never follows a link out of the vault.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when the selected directory
    /// resolves outside the vault.
    pub fn config_dir(&self) -> Result<PathBuf, PlatformError> {
        let obsidian = self.root.join(OBSIDIAN_CONFIG_DIR);
        match fs::symlink_metadata(&obsidian) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
                self.ensure_inside(&obsidian)?;
                Ok(obsidian)
            }
            _ => Ok(self.metadata_dir()),
        }
    }

    /// Returns the vault-local plugin directory (`<vault>/.painit/plugins`).
    #[must_use]
    pub fn plugins_dir(&self) -> PathBuf {
        self.metadata_dir().join("plugins")
    }

    /// Creates the configuration directory, plus painit's plugin directory
    /// when the vault uses `.painit/`, after verifying that every existing
    /// component stays inside the vault root.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when a symlinked
    /// configuration component resolves outside the vault, and
    /// [`PlatformError::Io`] when the directories cannot be created or
    /// resolved.
    pub fn ensure_directories(&self) -> Result<(), PlatformError> {
        if self.config_dir()? == self.root.join(OBSIDIAN_CONFIG_DIR) {
            ensure_layout_directories(&self.root, &[OBSIDIAN_CONFIG_DIR])
        } else {
            self.ensure_metadata_directories()
        }
    }

    /// Creates painit's own `.painit/` and `.painit/plugins/` directories
    /// without touching an Obsidian configuration directory.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when a symlinked `.painit`
    /// component resolves outside the vault, and [`PlatformError::Io`] when the
    /// directories cannot be created or resolved.
    pub fn ensure_metadata_directories(&self) -> Result<(), PlatformError> {
        ensure_layout_directories(&self.root, &[DEFAULT_CONFIG_DIR, "plugins"])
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
                    if fs::symlink_metadata(current)
                        .is_ok_and(|metadata| metadata.file_type().is_symlink())
                    {
                        return Err(PlatformError::VaultPathEscape {
                            path: current.to_path_buf(),
                        });
                    }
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

    /// Ensures `path` is either absent or a real, non-symlink directory inside
    /// the vault.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when `path` resolves outside
    /// the vault, [`PlatformError::InvalidVaultPath`] when `path` itself is a
    /// symlink, and [`PlatformError::Io`] when it is a regular file or its
    /// metadata cannot be read.
    pub fn ensure_real_directory_inside(&self, path: &Path) -> Result<(), PlatformError> {
        self.ensure_inside(path)?;
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                Err(PlatformError::InvalidVaultPath {
                    path: path.to_path_buf(),
                    reason: "directory must not be a symlink",
                })
            }
            Ok(metadata) if !metadata.is_dir() => Err(PlatformError::Io {
                context: "validate vault directory",
                message: format!("path `{}` is not a directory", path.display()),
            }),
            Ok(_) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(PlatformError::io("read vault directory metadata", &error)),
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
    /// A symlink leads to a directory of the same vault, possibly in a loop.
    SymlinkLoop,
    /// A symlink resolved outside the vault root.
    EscapedSymlink,
    /// The directory tree exceeded `MAX_SCAN_DEPTH`.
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
            Self::EscapedSymlink => "escaped symlink",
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
    /// Discovered Markdown notes paired with any stat fingerprint observed during scanning.
    pub scanned_notes: Vec<ScannedNote>,
    attachments: Vec<String>,
    diagnostics: Vec<FileDiagnostic>,
}

impl ScanReport {
    /// Returns the discovered Markdown notes in deterministic path order.
    #[must_use]
    pub fn notes(&self) -> &[NotePath] {
        &self.notes
    }

    /// Returns discovered Markdown notes paired with any stat fingerprint observed during scanning.
    #[must_use]
    pub fn scanned_notes(&self) -> &[ScannedNote] {
        &self.scanned_notes
    }

    /// Returns the discovered non-Markdown attachments in deterministic path order.
    #[must_use]
    pub fn attachments(&self) -> &[String] {
        &self.attachments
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

    /// Consumes the report and returns its notes, attachments, and diagnostics.
    #[must_use]
    pub fn into_scan_parts(self) -> (Vec<NotePath>, Vec<String>, Vec<FileDiagnostic>) {
        (self.notes, self.attachments, self.diagnostics)
    }

    fn merge(&mut self, mut buffer: ScanBuffer) {
        self.notes.append(&mut buffer.notes);
        self.scanned_notes.append(&mut buffer.scanned_notes);
        self.attachments.append(&mut buffer.attachments);
        self.diagnostics.append(&mut buffer.diagnostics);
    }

    fn sort_deterministically(&mut self) {
        self.notes.sort();
        self.scanned_notes
            .sort_by(|left, right| left.path.cmp(&right.path));
        self.attachments.sort();
        self.diagnostics.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then(left.kind.cmp(&right.kind))
                .then_with(|| left.message.cmp(&right.message))
        });
    }
}

#[derive(Debug, Default)]
struct ScanBuffer {
    notes: Vec<NotePath>,
    scanned_notes: Vec<ScannedNote>,
    attachments: Vec<String>,
    diagnostics: Vec<FileDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryLinkKind {
    Regular,
    Symlink,
}

/// A folder that still has to be scanned, and how deep it is nested.
#[derive(Debug)]
struct PendingDir {
    path: PathBuf,
    depth: usize,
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
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                report
                    .diagnostics
                    .push(FileDiagnostic::from_io(root.to_path_buf(), &error));
                return Ok(report);
            }
        };

        let mut root_buffer = ScanBuffer::default();
        let mut folders = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => folders.extend(collect_entry(root, &entry, 0, &mut root_buffer)),
                Err(error) => root_buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(root.to_path_buf(), &error)),
            }
        }
        report.merge(root_buffer);

        let subdir_buffers: Vec<ScanBuffer> = if folders.len() >= PARALLEL_SCAN_THRESHOLD {
            folders
                .into_par_iter()
                .map(|folder| scan_subtree(root, folder))
                .collect()
        } else {
            folders
                .into_iter()
                .map(|folder| scan_subtree(root, folder))
                .collect()
        };

        for buffer in subdir_buffers {
            report.merge(buffer);
        }

        report.sort_deterministically();
        Ok(report)
    }

    /// Scans the vault for both Markdown notes and non-Markdown attachments.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the vault root disappeared and
    /// [`VaultError::Io`] when any part of the vault cannot be read.
    pub fn scan_with_attachments(&self) -> Result<(Vec<NotePath>, Vec<String>), VaultError> {
        let report = self.scan_report()?;
        check_scan_diagnostics(&report, |_| true)?;
        let (notes, attachments, _) = report.into_scan_parts();
        Ok((notes, attachments))
    }

    /// Scans the vault for Markdown notes with stat fingerprints and non-Markdown attachments.
    ///
    /// One unreadable folder must not keep the rest of the vault closed, so
    /// what could not be read is listed in [`FingerprintScan::unread`].
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the vault root disappeared and
    /// [`VaultError::Io`] when the root cannot be read.
    pub fn scan_with_fingerprints(&self) -> Result<FingerprintScan, VaultError> {
        let report = self.scan_report()?;
        check_scan_diagnostics(&report, |diagnostic| diagnostic.path() == self.root())?;
        let unread = report
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                matches!(
                    diagnostic.kind(),
                    FileDiagnosticKind::PermissionDenied
                        | FileDiagnosticKind::Io
                        | FileDiagnosticKind::DepthLimit
                )
            })
            .map(|diagnostic| {
                let path = diagnostic
                    .path()
                    .strip_prefix(self.root())
                    .unwrap_or_else(|_| diagnostic.path());
                format!(
                    "{}: {} ({})",
                    path.display(),
                    diagnostic.message(),
                    diagnostic.kind().label()
                )
            })
            .collect();
        Ok(FingerprintScan {
            notes: report.scanned_notes,
            attachments: report.attachments,
            unread,
        })
    }

    /// Reads only `(len, modified)` metadata for `path` without hashing file bytes.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::NotFound`] when the note does not exist and
    /// [`VaultError::Io`] when metadata cannot be read or `path` is a symlink.
    pub fn note_fingerprint(&self, path: &NotePath) -> Result<FileFingerprint, VaultError> {
        storage_fingerprint(self.root(), path)
    }
}

/// What [`FsVault::scan_with_fingerprints`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FingerprintScan {
    /// Markdown notes with their stat fingerprints.
    pub notes: Vec<ScannedNote>,
    /// Every other file, vault-relative with `/`.
    pub attachments: Vec<String>,
    /// Folders and files that could not be read, with the reason.
    pub unread: Vec<String>,
}

fn scan_subtree(root: &Path, folder: PendingDir) -> ScanBuffer {
    let mut buffer = ScanBuffer::default();
    let mut pending = vec![folder];
    while let Some(PendingDir { path, depth }) = pending.pop() {
        if depth > MAX_SCAN_DEPTH {
            buffer.diagnostics.push(FileDiagnostic::new(
                path,
                FileDiagnosticKind::DepthLimit,
                format!("directory nesting exceeds {MAX_SCAN_DEPTH} levels"),
            ));
            continue;
        }

        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                continue;
            }
        };

        for entry in entries {
            match entry {
                Ok(entry) => pending.extend(collect_entry(root, &entry, depth, &mut buffer)),
                Err(error) => buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path.clone(), &error)),
            }
        }
    }
    buffer
}

/// Records a file in `buffer` and returns a folder that has to be scanned.
fn collect_entry(
    root: &Path,
    entry: &fs::DirEntry,
    depth: usize,
    buffer: &mut ScanBuffer,
) -> Option<PendingDir> {
    let path = entry.path();
    let file_name = entry.file_name();
    let Some(name) = file_name.to_str() else {
        buffer.diagnostics.push(FileDiagnostic::new(
            path,
            FileDiagnosticKind::NonUtf8Path,
            "file name is not valid UTF-8",
        ));
        return None;
    };
    // Hidden files and folders are not part of the vault model. Check the one
    // entry name with `starts_with('.')` so a backslash inside a Unix file name
    // is not treated as a path separator.
    if name.starts_with('.') {
        return None;
    }

    let file_type = match entry.file_type() {
        Ok(file_type) => file_type,
        Err(error) => {
            buffer
                .diagnostics
                .push(FileDiagnostic::from_io(path, &error));
            return None;
        }
    };

    // A non-symlink entry's type is already known from the directory read,
    // so avoid an extra `stat` per file. Symlinks must be followed to learn
    // what they point at.
    let link_kind = if file_type.is_symlink() {
        EntryLinkKind::Symlink
    } else {
        EntryLinkKind::Regular
    };
    let is_dir = match link_kind {
        EntryLinkKind::Symlink => match fs::metadata(&path) {
            Ok(metadata) => metadata.is_dir(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                buffer.diagnostics.push(FileDiagnostic::new(
                    path,
                    FileDiagnosticKind::EscapedSymlink,
                    "symlink target does not resolve inside the vault",
                ));
                return None;
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                return None;
            }
            Err(error) => {
                // A link to itself, or several that lead to each other.
                buffer.diagnostics.push(FileDiagnostic::new(
                    path,
                    FileDiagnosticKind::SymlinkLoop,
                    error.to_string(),
                ));
                return None;
            }
        },
        EntryLinkKind::Regular => file_type.is_dir(),
    };

    if is_dir {
        if link_kind == EntryLinkKind::Symlink {
            buffer.diagnostics.push(linked_folder(root, path));
            return None;
        }
        return Some(PendingDir {
            path,
            depth: depth.saturating_add(1),
        });
    }

    collect_file_entry(root, entry, path, name, link_kind, buffer);
    None
}

/// Explains why the scan does not follow the link at `path`.
///
/// A folder of the vault is scanned where it really is, and notes cannot be
/// opened through a link. Following none also means that no loop can occur.
fn linked_folder(root: &Path, path: PathBuf) -> FileDiagnostic {
    match fs::canonicalize(&path) {
        Ok(target) if target.starts_with(root) => FileDiagnostic::new(
            path,
            FileDiagnosticKind::SymlinkLoop,
            "the link leads to a folder that the vault already contains",
        ),
        Ok(_) => FileDiagnostic::new(
            path,
            FileDiagnosticKind::EscapedSymlink,
            "symlink target resolves outside the vault root",
        ),
        Err(error) => FileDiagnostic::from_io(path, &error),
    }
}

fn collect_file_entry(
    root: &Path,
    entry: &fs::DirEntry,
    path: PathBuf,
    name: &str,
    link_kind: EntryLinkKind,
    buffer: &mut ScanBuffer,
) {
    let is_markdown = has_markdown_extension(name);

    if matches!(link_kind, EntryLinkKind::Symlink) {
        match fs::canonicalize(&path) {
            Ok(canonical) if !canonical.starts_with(root) => {
                buffer.diagnostics.push(FileDiagnostic::new(
                    path,
                    FileDiagnosticKind::EscapedSymlink,
                    "symlink target resolves outside the vault root",
                ));
                return;
            }
            Ok(_) => {}
            Err(error) => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                return;
            }
        }
    }

    let Ok(relative) = path.strip_prefix(root) else {
        buffer.diagnostics.push(FileDiagnostic::new(
            path,
            FileDiagnosticKind::InvalidNotePath,
            "note is outside the vault root",
        ));
        return;
    };
    let Some(relative) = relative.to_str() else {
        buffer.diagnostics.push(FileDiagnostic::new(
            path,
            FileDiagnosticKind::NonUtf8Path,
            "note path is not valid UTF-8",
        ));
        return;
    };
    if is_markdown {
        match NotePath::parse(relative) {
            Ok(note) => {
                let fingerprint = if matches!(link_kind, EntryLinkKind::Regular)
                    && let Ok(metadata) = entry.metadata()
                    && metadata.is_file()
                {
                    Some(FileFingerprint::from_system_time(
                        metadata.len(),
                        metadata.modified().ok(),
                    ))
                } else {
                    None
                };
                buffer.scanned_notes.push(ScannedNote {
                    path: note.clone(),
                    fingerprint,
                });
                buffer.notes.push(note);
            }
            Err(error) => {
                buffer.diagnostics.push(FileDiagnostic::new(
                    path,
                    FileDiagnosticKind::InvalidNotePath,
                    error.to_string(),
                ));
            }
        }
    } else if !name.starts_with('.') {
        // `collect_entry` already rejected every hidden ancestor folder.
        let normalized = relative.replace('\\', "/");
        buffer.attachments.push(normalized);
    }
}

/// Logs every scan problem and fails on the first unread part of the vault that
/// `blocks` names.
fn check_scan_diagnostics(
    report: &ScanReport,
    blocks: impl Fn(&FileDiagnostic) -> bool,
) -> Result<(), VaultError> {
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
                    | FileDiagnosticKind::DepthLimit
            )
            && blocks(diagnostic)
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
    Ok(())
}

impl VaultScanner for FsVault {
    fn scan(&self) -> Result<Vec<NotePath>, VaultError> {
        self.scan_with_attachments().map(|(notes, _)| notes)
    }
}

impl VaultStorage for FsVault {
    fn read(&self, path: &NotePath) -> Result<NoteContent, VaultError> {
        let bytes = storage_read(self.root(), path)?;
        let source = String::from_utf8(bytes).map_err(|_| VaultError::NotUtf8 {
            path: self.root().join(path.to_path_buf()),
        })?;
        Ok(NoteContent::new(source))
    }

    fn write_atomically(
        &self,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, VaultError> {
        storage_write(self.root(), path, content.as_str().as_bytes())?;
        Ok(content.digest())
    }

    fn remove(&self, path: &NotePath) -> Result<(), VaultError> {
        storage_remove(self.root(), path)
    }

    fn rename(&self, from: &NotePath, to: &NotePath) -> Result<(), VaultError> {
        storage_rename(self.root(), from, to)
    }

    fn metadata(&self, path: &NotePath) -> Result<NoteFileMetadata, VaultError> {
        storage_metadata(self.root(), path)
    }
}

fn vault_io_for_path(path: PathBuf, error: io::Error) -> VaultError {
    match error.kind() {
        io::ErrorKind::NotFound => VaultError::NotFound { path },
        io::ErrorKind::AlreadyExists => VaultError::AlreadyExists { path },
        _ => VaultError::Io(error),
    }
}

#[cfg(not(unix))]
mod portable_fs;
#[cfg(unix)]
mod unix_fs;

#[cfg(unix)]
use unix_fs::{
    ensure_layout_directories, storage_fingerprint, storage_metadata, storage_read, storage_remove,
    storage_rename, storage_write,
};

#[cfg(not(unix))]
use portable_fs::{
    ensure_layout_directories, storage_fingerprint, storage_metadata, storage_read, storage_remove,
    storage_rename, storage_write,
};

/// Creates a folder inside a vault, rejecting absolute paths, traversal,
/// internal directories, and hidden dot-prefixed directories.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when the target escapes the vault
/// or names an internal directory, [`PlatformError::InvalidVaultPath`] for a
/// hidden folder name, [`PlatformError::InvalidVaultRoot`] for a bad root, or
/// [`PlatformError::Io`] when the directory cannot be created.
pub fn create_folder(root: &Path, relative: &str) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_folder_target_relative(relative)?;
    let target = layout.root().join(candidate);
    layout.ensure_inside(&target)?;
    fs::create_dir_all(&target).map_err(|error| PlatformError::io("create vault folder", &error))
}

/// Writes a non-Markdown attachment (or any non-note vault file) inside
/// `root`, creating missing parent folders and refusing to overwrite a file
/// that already exists.
///
/// The bytes go through a same-directory temporary file, `sync_all`, and a
/// no-clobber persist, matching the crash-safety of note writes without ever
/// replacing a user file.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when `relative` is empty,
/// absolute, traverses out of the vault, or names an internal directory,
/// [`PlatformError::InvalidVaultPath`] for a hidden path,
/// and [`PlatformError::Io`] when the file already exists or cannot be
/// written.
pub fn write_attachment(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), PlatformError> {
    let candidate = validate_attachment_write_relative(relative)?;
    write_vault_file(root, &candidate, bytes, ExistingFile::Refuse)
}

/// Writes a vault file the app owns the content of, replacing an existing one.
///
/// This is how canvases, exported pictures, bases and the JSON documents next
/// to `app.json` in `.painit` are saved. It is as crash-safe as
/// [`write_attachment`] and never follows a symlink out of the vault.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when `relative` leaves the
/// vault, is a symlink, or names an internal file other than a `.painit` or
/// `.obsidian` JSON document, and [`PlatformError::Io`] when the write fails.
pub fn replace_vault_file(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), PlatformError> {
    let config_document = [DEFAULT_CONFIG_DIR, OBSIDIAN_CONFIG_DIR]
        .iter()
        .any(|directory| {
            relative
                .strip_prefix(directory)
                .and_then(|rest| rest.strip_prefix('/'))
                .is_some_and(|name| {
                    !name.contains(['/', '\\'])
                        && Path::new(name).extension().is_some_and(|end| end == "json")
                })
        });
    let candidate = if config_document {
        PathBuf::from(relative)
    } else {
        validate_attachment_write_relative(relative)?
    };
    write_vault_file(root, &candidate, bytes, ExistingFile::Replace)
}

fn write_vault_file(
    root: &Path,
    candidate: &Path,
    bytes: &[u8],
    existing: ExistingFile,
) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let target = layout.root().join(candidate);
    layout.ensure_inside(&target)?;
    #[cfg(unix)]
    {
        unix_fs::storage_write_attachment(layout.root(), candidate, bytes, existing)
    }
    #[cfg(not(unix))]
    {
        if let Some(parent) = candidate.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(layout.root().join(parent))
                .map_err(|error| PlatformError::io("create vault folder", &error))?;
            layout.ensure_inside(&target)?;
        }
        match fs::symlink_metadata(&target) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(PlatformError::VaultPathEscape { path: target });
                }
                if existing == ExistingFile::Refuse || !metadata.is_file() {
                    return Err(PlatformError::Io {
                        context: "write vault attachment",
                        message: format!("path `{}` already exists", target.display()),
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(PlatformError::io("read vault attachment metadata", &error));
            }
        }
        let Some(parent) = target.parent() else {
            return Err(PlatformError::VaultPathEscape { path: target });
        };
        let mut temporary = tempfile::Builder::new()
            .prefix(".painit-tmp-")
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|error| PlatformError::io("create attachment temporary file", &error))?;
        temporary
            .write_all(bytes)
            .map_err(|error| PlatformError::io("write vault attachment", &error))?;
        temporary
            .flush()
            .map_err(|error| PlatformError::io("flush vault attachment", &error))?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|error| PlatformError::io("sync vault attachment", &error))?;
        let persisted = match existing {
            ExistingFile::Refuse => temporary.persist_noclobber(&target),
            ExistingFile::Replace => temporary.persist(&target),
        };
        persisted.map_err(|error| PlatformError::io("persist vault attachment", &error.error))?;
        Ok(())
    }
}

/// Reads a non-Markdown vault file as UTF-8 text when it fits within
/// `max_bytes`.
///
/// Returns `Ok(None)` when the file is missing, is not a regular file, is a
/// symlink, exceeds `max_bytes`, or is not valid UTF-8. Callers use this to
/// inspect text attachments such as `.canvas` and `.base` files without
/// pulling large or binary files into memory.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when `relative` is empty,
/// absolute, traverses out of the vault, or names an internal directory,
/// [`PlatformError::InvalidVaultRoot`] for a bad root, and
/// [`PlatformError::Io`] when reading fails.
pub fn read_attachment_text(
    root: &Path,
    relative: &str,
    max_bytes: u64,
) -> Result<Option<String>, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_attachment_relative(relative)?;
    let target = layout.root().join(&candidate);
    let metadata = match fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read vault attachment metadata", &error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() || metadata.len() > max_bytes {
        return Ok(None);
    }
    layout.ensure_inside(&target)?;
    let bytes =
        fs::read(&target).map_err(|error| PlatformError::io("read vault attachment", &error))?;
    Ok(String::from_utf8(bytes).ok())
}

/// Reports whether a vault-relative file or folder exists without following a
/// final symlink.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when `relative` escapes the
/// vault or names an internal directory, [`PlatformError::InvalidVaultRoot`]
/// for a bad vault root, and [`PlatformError::Io`] when metadata cannot be
/// read.
pub fn vault_entry_exists(root: &Path, relative: &str) -> Result<bool, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_attachment_relative(relative)?;
    let target = layout.root().join(candidate);
    layout.ensure_inside(&target)?;
    match fs::symlink_metadata(&target) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PlatformError::io("read vault path metadata", &error)),
    }
}

/// Returns `(modified, created)` Unix milliseconds for a vault file.
///
/// `created` falls back to `modified` when the filesystem does not expose a
/// birth time. Returns `Ok(None)` for missing files, symlinks, and directories.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] for an invalid path and
/// [`PlatformError::Io`] when the file metadata cannot be read.
pub fn file_times(root: &Path, relative: &str) -> Result<Option<(u64, u64)>, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_attachment_relative(relative)?;
    let target = layout.root().join(&candidate);
    let metadata = match fs::symlink_metadata(&target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read vault file timestamps", &error)),
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Ok(None);
    }
    layout.ensure_inside(&target)?;
    let modified = metadata.modified().ok().map_or(0, time_millis);
    let created = metadata.created().ok().map_or(modified, time_millis);
    Ok(Some((modified, created)))
}

fn time_millis(time: std::time::SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).ok().map_or(0, |duration| {
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Copies an existing local file into `root` at `relative`, refusing to
/// overwrite an existing target.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] for an invalid target path and
/// [`PlatformError::Io`] when `source` cannot be read or the target cannot be
/// written.
pub fn copy_attachment(root: &Path, source: &Path, relative: &str) -> Result<(), PlatformError> {
    let bytes =
        fs::read(source).map_err(|error| PlatformError::io("read source attachment", &error))?;
    write_attachment(root, relative, &bytes)
}

fn validate_attachment_write_relative(relative: &str) -> Result<PathBuf, PlatformError> {
    let candidate = validate_attachment_relative(relative)?;
    if is_hidden_vault_path(&relative.replace('\\', "/")) {
        return Err(PlatformError::InvalidVaultPath {
            path: candidate,
            reason: "attachment path must not name a hidden file or folder",
        });
    }
    Ok(candidate)
}

fn validate_attachment_relative(relative: &str) -> Result<PathBuf, PlatformError> {
    let normalized = relative.replace('\\', "/");
    let candidate = Path::new(&normalized);
    if normalized.is_empty()
        || candidate.is_absolute()
        || candidate
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
        || candidate.components().any(|component| {
            matches!(component, std::path::Component::Normal(segment)
                if segment.to_str().is_some_and(is_internal_directory_name))
        })
    {
        return Err(PlatformError::VaultPathEscape {
            path: candidate.to_path_buf(),
        });
    }
    Ok(candidate.to_path_buf())
}

fn validate_folder_target_relative(relative: &str) -> Result<&Path, PlatformError> {
    let candidate = validate_folder_relative(relative)?;
    if relative
        .split(['/', '\\'])
        .any(|segment| segment.starts_with('.'))
    {
        return Err(PlatformError::InvalidVaultPath {
            path: candidate.to_path_buf(),
            reason: "folder path must not name a hidden folder",
        });
    }
    Ok(candidate)
}

fn validate_folder_relative(relative: &str) -> Result<&Path, PlatformError> {
    let candidate = Path::new(relative);
    if relative.is_empty()
        || candidate.is_absolute()
        || candidate
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err(PlatformError::VaultPathEscape {
            path: candidate.to_path_buf(),
        });
    }
    if candidate.components().any(|component| {
        matches!(component, std::path::Component::Normal(segment)
            if segment.to_str().is_some_and(is_internal_directory_name))
    }) {
        return Err(PlatformError::VaultPathEscape {
            path: candidate.to_path_buf(),
        });
    }
    Ok(candidate)
}

/// Deletes a folder and all of its contents inside a vault, rejecting
/// traversal, internal directories, and symlinks, and following `trashOption`.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when the target escapes the vault,
/// names an internal directory, or is a symlink, [`PlatformError::InvalidVaultRoot`]
/// for a bad root, or [`PlatformError::Io`] when the directory is missing or
/// cannot be removed.
pub fn delete_folder(
    root: &Path,
    relative: &str,
    option: TrashOption,
) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_folder_relative(relative)?;
    let target = layout.root().join(candidate);
    layout.ensure_inside(&target)?;
    if target == layout.root() {
        return Err(PlatformError::VaultPathEscape { path: target });
    }
    let meta = fs::symlink_metadata(&target)
        .map_err(|error| PlatformError::io("delete vault folder", &error))?;
    if meta.file_type().is_symlink() {
        return Err(PlatformError::VaultPathEscape { path: target });
    }
    if !meta.is_dir() {
        return Err(PlatformError::io(
            "delete vault folder",
            &io::Error::new(io::ErrorKind::NotFound, "folder not found"),
        ));
    }
    match option {
        TrashOption::None => fs::remove_dir_all(&target)
            .map_err(|error| PlatformError::io("delete vault folder", &error)),
        TrashOption::Local => crate::trash::move_folder_to_local_trash(&layout, relative, &target),
        TrashOption::System => crate::trash::move_to_system_trash(&target),
    }
}

/// Renames or moves a folder inside a vault, rejecting traversal, internal
/// directories, symlinks, existing targets, and moves into its own descendant.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when either path escapes the
/// vault, names an internal directory, is a symlink, or moves a folder into
/// itself, [`PlatformError::InvalidVaultRoot`] for a bad root, or
/// [`PlatformError::Io`] when the source is missing, the target exists, or the
/// directory cannot be renamed.
pub fn rename_folder(root: &Path, from: &str, to: &str) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let from_rel = validate_folder_relative(from)?;
    let to_rel = validate_folder_target_relative(to)?;
    if from == to || from_rel == to_rel {
        return Ok(());
    }
    if to.starts_with(&format!("{from}/")) || to_rel.starts_with(from_rel) {
        return Err(PlatformError::VaultPathEscape {
            path: PathBuf::from(to),
        });
    }
    let source = layout.root().join(from_rel);
    let target = layout.root().join(to_rel);
    layout.ensure_inside(&source)?;
    layout.ensure_inside(&target)?;
    let meta = fs::symlink_metadata(&source)
        .map_err(|error| PlatformError::io("rename vault folder", &error))?;
    if meta.file_type().is_symlink() {
        return Err(PlatformError::VaultPathEscape { path: source });
    }
    if !meta.is_dir() {
        return Err(PlatformError::io(
            "rename vault folder",
            &io::Error::new(io::ErrorKind::NotFound, "folder not found"),
        ));
    }
    if target.exists() {
        return Err(PlatformError::io(
            "rename vault folder",
            &io::Error::new(io::ErrorKind::AlreadyExists, "target folder already exists"),
        ));
    }
    if let Some(parent) = target.parent()
        && parent != layout.root()
    {
        layout.ensure_inside(parent)?;
        fs::create_dir_all(parent)
            .map_err(|error| PlatformError::io("rename vault folder", &error))?;
    }
    fs::rename(&source, &target)
        .map_err(|error| PlatformError::io("rename vault folder", &error))?;
    crate::recovery::move_folder_snapshots(layout.root(), from, to);
    Ok(())
}

/// Opens a vault file or folder in the operating system's default app.
///
/// The path is validated against the vault root before the desktop opener is
/// spawned.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] for an invalid or escaping path,
/// [`PlatformError::Io`] when the target is missing or the opener cannot start,
/// or [`PlatformError::InvalidVaultRoot`] for a bad root.
pub fn open_in_default_app(root: &Path, relative: &str) -> Result<(), PlatformError> {
    let target = resolve_vault_entry(root, relative, AllowRoot::No)?;
    let mut command = default_open_command(&target);
    spawn_detached(&mut command, "open file in default app")
}

/// Reveals a vault file or folder in the operating system's file manager.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] for an invalid or escaping path,
/// [`PlatformError::Io`] when the target is missing or the file manager cannot
/// start, or [`PlatformError::InvalidVaultRoot`] for a bad root.
pub fn show_in_file_manager(root: &Path, relative: &str) -> Result<(), PlatformError> {
    let target = resolve_vault_entry(root, relative, AllowRoot::Yes)?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let target = xdg_reveal_target(&target);
    let mut command = reveal_command(&target);
    spawn_detached(&mut command, "show file in system explorer")
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn xdg_reveal_target(target: &Path) -> PathBuf {
    if target.is_dir() {
        target.to_path_buf()
    } else {
        target
            .parent()
            .map_or_else(|| target.to_path_buf(), Path::to_path_buf)
    }
}

fn resolve_vault_entry(
    root: &Path,
    relative: &str,
    allow_root: AllowRoot,
) -> Result<PathBuf, PlatformError> {
    let layout = VaultLayout::new(root)?;
    let normalized = relative.replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    if trimmed.is_empty() {
        return match allow_root {
            AllowRoot::Yes => Ok(layout.root().to_path_buf()),
            AllowRoot::No => Err(PlatformError::VaultPathEscape {
                path: PathBuf::from(relative),
            }),
        };
    }
    let candidate = validate_attachment_relative(trimmed)?;
    let target = layout.root().join(candidate);
    layout.ensure_inside(&target)?;
    let metadata = fs::symlink_metadata(&target)
        .map_err(|error| PlatformError::io("read vault entry metadata", &error))?;
    if metadata.file_type().is_symlink() {
        return Err(PlatformError::VaultPathEscape { path: target });
    }
    Ok(target)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AllowRoot {
    Yes,
    No,
}

fn default_open_command(target: &Path) -> std::process::Command {
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        let _ = command.arg(target);
        command
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("cmd");
        let _ = command.args(["/C", "start", ""]).arg(target);
        command
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut command = std::process::Command::new("xdg-open");
        let _ = command.arg(target);
        command
    }
}

fn reveal_command(target: &Path) -> std::process::Command {
    #[cfg(target_os = "macos")]
    {
        let mut command = std::process::Command::new("open");
        let _ = command.arg("-R").arg(target);
        command
    }
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("explorer");
        let _ = command.arg(format!("/select,{}", target.display()));
        command
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut command = std::process::Command::new("xdg-open");
        let _ = command.arg(target);
        command
    }
}

fn spawn_detached(
    command: &mut std::process::Command,
    context: &'static str,
) -> Result<(), PlatformError> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| PlatformError::io(context, &error))
}

#[cfg(test)]
mod tests;
