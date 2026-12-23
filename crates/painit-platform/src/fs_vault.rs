//! Crash-safe filesystem storage and recursive vault scanning.
//!
//! [`FsVault`] implements the synchronous [`VaultStorage`] and [`VaultScanner`]
//! ports. Callers run these methods on a blocking worker, never inside a GPUI
//! render callback and never inside an `async fn`.
//!
//! Writes follow the same-directory temporary file, `sync_all`, atomic rename
//! sequence. Scans skip `.git` and `.painit`, guard against symlink cycles, and
//! report permission, non-UTF-8, and escaped-symlink problems as non-fatal
//! diagnostics. Storage operations additionally refuse symlinked parents and
//! symlinked targets, so a vault entry can never read, write, rename, or delete
//! content outside the canonical vault root.
//!
//! [`FsVault::scan_report`] preserves those diagnostics and returns partial
//! results. The portable [`VaultScanner::scan`] trait fails with
//! [`VaultError::Io`] when an entry could not be read, so trait-only callers
//! cannot mistake unreadable notes for deletions.

use std::collections::HashSet;
use std::fs;
use std::io;
#[cfg(not(unix))]
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use painit_core::settings::TrashOption;
use painit_core::{
    ContentDigest, FileFingerprint, NoteContent, NoteFileMetadata, NotePath, ScannedNote,
    VaultError, VaultScanner, VaultStorage,
};
use rayon::prelude::*;
use tracing::warn;

use crate::error::PlatformError;

/// Directory names that hold application-internal data and must never be
/// scanned as notes.
pub(crate) const LOCAL_TRASH_DIRECTORY: &str = ".trash";

const INTERNAL_DIRECTORIES: [&str; 3] = [".git", ".painit", LOCAL_TRASH_DIRECTORY];

/// Returns whether `name` denotes an application-internal directory.
///
/// The scanner, folder validation, and watcher all use this one predicate so
/// membership cannot diverge between platforms or code paths.
#[must_use]
pub fn is_internal_directory_name(name: &str) -> bool {
    INTERNAL_DIRECTORIES
        .iter()
        .any(|internal| name.eq_ignore_ascii_case(internal))
}

/// Maximum directory nesting depth accepted by the scanner.
///
/// The limit is defence in depth against pathological trees; symlink cycles are
/// detected independently through canonical directory tracking.
const MAX_SCAN_DEPTH: usize = 64;

/// Minimum number of plain, non-hidden top-level subdirectories before scanning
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

    /// Returns the vault metadata directory (`<vault>/.painit`).
    #[must_use]
    pub fn metadata_dir(&self) -> PathBuf {
        self.root.join(".painit")
    }

    /// Returns the vault-local plugin directory (`<vault>/.painit/plugins`).
    #[must_use]
    pub fn plugins_dir(&self) -> PathBuf {
        self.metadata_dir().join("plugins")
    }

    /// Creates the metadata and plugin directories after verifying that every
    /// existing component stays inside the vault root.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::VaultPathEscape`] when a symlinked `.painit`
    /// component resolves outside the vault, and [`PlatformError::Io`] when the
    /// directories cannot be created or resolved.
    pub fn ensure_directories(&self) -> Result<(), PlatformError> {
        ensure_layout_directories(&self.root)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscoveredDirKind {
    PlainVisible,
    SymlinkOrHidden,
}

#[derive(Debug)]
struct DiscoveredDir {
    path: PathBuf,
    canonical: PathBuf,
    depth: usize,
    kind: DiscoveredDirKind,
}

struct ScanContext<'a> {
    root: &'a Path,
    visited: &'a Mutex<HashSet<PathBuf>>,
}

impl ScanContext<'_> {
    fn mark_visited(&self, canonical: PathBuf) -> bool {
        self.visited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(canonical)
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
        let root_canonical = match fs::canonicalize(root) {
            Ok(canonical) => canonical,
            Err(error) => {
                report
                    .diagnostics
                    .push(FileDiagnostic::from_io(root.to_path_buf(), &error));
                return Ok(report);
            }
        };

        let visited = Mutex::new(HashSet::from([root_canonical.clone()]));
        let ctx = ScanContext {
            root,
            visited: &visited,
        };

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
        let mut root_pending = Vec::new();
        let mut top_level_subdirs = Vec::new();

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    root_buffer
                        .diagnostics
                        .push(FileDiagnostic::from_io(root.to_path_buf(), &error));
                    continue;
                }
            };
            if let Some(dir) = collect_entry(&ctx, &entry, &root_canonical, 0, &mut root_buffer) {
                match dir.kind {
                    DiscoveredDirKind::PlainVisible => {
                        top_level_subdirs.push((dir.path, dir.canonical, dir.depth));
                    }
                    DiscoveredDirKind::SymlinkOrHidden => {
                        root_pending.push((dir.path, dir.canonical, dir.depth));
                    }
                }
            }
        }

        if !root_pending.is_empty() {
            scan_pending(&ctx, root_pending, &mut root_buffer);
        }
        report.merge(root_buffer);

        let subdir_buffers: Vec<ScanBuffer> = if top_level_subdirs.len() >= PARALLEL_SCAN_THRESHOLD
        {
            top_level_subdirs
                .par_iter()
                .map(|(directory, canonical, depth)| {
                    scan_subtree(&ctx, directory, canonical, *depth)
                })
                .collect()
        } else {
            top_level_subdirs
                .iter()
                .map(|(directory, canonical, depth)| {
                    scan_subtree(&ctx, directory, canonical, *depth)
                })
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
    /// [`VaultError::Io`] when the root cannot be read or a link forms a loop.
    pub fn scan_with_fingerprints(&self) -> Result<FingerprintScan, VaultError> {
        let report = self.scan_report()?;
        check_scan_diagnostics(&report, |diagnostic| {
            diagnostic.kind() == FileDiagnosticKind::SymlinkLoop || diagnostic.path() == self.root()
        })?;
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

fn scan_subtree(
    ctx: &ScanContext<'_>,
    directory: &Path,
    canonical: &Path,
    depth: usize,
) -> ScanBuffer {
    let mut buffer = ScanBuffer::default();
    let pending = vec![(directory.to_path_buf(), canonical.to_path_buf(), depth)];
    scan_pending(ctx, pending, &mut buffer);
    buffer
}

fn scan_pending(
    ctx: &ScanContext<'_>,
    mut pending: Vec<(PathBuf, PathBuf, usize)>,
    buffer: &mut ScanBuffer,
) {
    while let Some((directory, canonical_parent, depth)) = pending.pop() {
        if depth > MAX_SCAN_DEPTH {
            buffer.diagnostics.push(FileDiagnostic::new(
                directory,
                FileDiagnosticKind::DepthLimit,
                format!("directory nesting exceeds {MAX_SCAN_DEPTH} levels"),
            ));
            continue;
        }

        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(directory, &error));
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    buffer
                        .diagnostics
                        .push(FileDiagnostic::from_io(directory.clone(), &error));
                    continue;
                }
            };
            if let Some(dir) = collect_entry(ctx, &entry, &canonical_parent, depth, buffer) {
                pending.push((dir.path, dir.canonical, dir.depth));
            }
        }
    }
}

fn collect_entry(
    ctx: &ScanContext<'_>,
    entry: &fs::DirEntry,
    canonical_parent: &Path,
    depth: usize,
    buffer: &mut ScanBuffer,
) -> Option<DiscoveredDir> {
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
            Err(error) => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                return None;
            }
        },
        EntryLinkKind::Regular => file_type.is_dir(),
    };

    if is_dir {
        let (path, canonical, kind) =
            collect_directory_entry(ctx, path, name, link_kind, canonical_parent, buffer)?;
        return Some(DiscoveredDir {
            path,
            canonical,
            depth: depth.saturating_add(1),
            kind,
        });
    }

    collect_file_entry(ctx, entry, path, name, link_kind, buffer);
    None
}

#[cfg_attr(
    not(unix),
    allow(
        unused_variables,
        reason = "Windows re-canonicalizes each directory instead of deriving the child path"
    )
)]
fn collect_directory_entry(
    ctx: &ScanContext<'_>,
    path: PathBuf,
    name: &str,
    link_kind: EntryLinkKind,
    canonical_parent: &Path,
    buffer: &mut ScanBuffer,
) -> Option<(PathBuf, PathBuf, DiscoveredDirKind)> {
    if is_internal_directory_name(name) {
        return None;
    }

    // Only symlinked directories can alias another subtree, so a plain
    // directory's canonical path can be derived from its parent without
    // a `canonicalize` syscall.
    let canonical = match link_kind {
        EntryLinkKind::Symlink => match fs::canonicalize(&path) {
            Ok(canonical) => canonical,
            Err(error) => {
                buffer
                    .diagnostics
                    .push(FileDiagnostic::from_io(path, &error));
                return None;
            }
        },
        EntryLinkKind::Regular => {
            #[cfg(unix)]
            {
                canonical_parent.join(name)
            }
            #[cfg(not(unix))]
            {
                match fs::canonicalize(&path) {
                    Ok(canonical) => canonical,
                    Err(error) => {
                        buffer
                            .diagnostics
                            .push(FileDiagnostic::from_io(path, &error));
                        return None;
                    }
                }
            }
        }
    };

    if !canonical.starts_with(ctx.root) {
        buffer.diagnostics.push(FileDiagnostic::new(
            path,
            FileDiagnosticKind::EscapedSymlink,
            "symlink target resolves outside the vault root",
        ));
        return None;
    }
    if !ctx.mark_visited(canonical.clone()) {
        buffer.diagnostics.push(FileDiagnostic::new(
            path,
            FileDiagnosticKind::SymlinkLoop,
            "directory was already visited through another path",
        ));
        return None;
    }

    let kind = if matches!(link_kind, EntryLinkKind::Regular) && !name.starts_with('.') {
        DiscoveredDirKind::PlainVisible
    } else {
        DiscoveredDirKind::SymlinkOrHidden
    };
    Some((path, canonical, kind))
}

fn collect_file_entry(
    ctx: &ScanContext<'_>,
    entry: &fs::DirEntry,
    path: PathBuf,
    name: &str,
    link_kind: EntryLinkKind,
    buffer: &mut ScanBuffer,
) {
    let is_markdown = is_markdown_name(name);
    if !is_markdown && name.starts_with('.') {
        return;
    }

    if matches!(link_kind, EntryLinkKind::Symlink) {
        match fs::canonicalize(&path) {
            Ok(canonical) if !canonical.starts_with(ctx.root) => {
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

    let Ok(relative) = path.strip_prefix(ctx.root) else {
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
    } else {
        let normalized = relative.replace('\\', "/");
        if !normalized
            .split('/')
            .any(|segment| segment.starts_with('.'))
        {
            buffer.attachments.push(normalized);
        }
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
                    | FileDiagnosticKind::SymlinkLoop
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

fn is_markdown_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

fn vault_io_for_path(path: PathBuf, error: io::Error) -> VaultError {
    match error.kind() {
        io::ErrorKind::NotFound => VaultError::NotFound { path },
        io::ErrorKind::AlreadyExists => VaultError::AlreadyExists { path },
        _ => VaultError::Io(error),
    }
}

#[cfg(unix)]
mod unix_fs {
    use std::fs::File;
    use std::io::{self, Read as _, Write as _};
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use painit_core::{ContentDigest, FileFingerprint, NoteFileMetadata, NotePath, VaultError};
    use rustix::fs::{
        AtFlags, FileType, Mode, OFlags, RenameFlags, fchmod, fsync, mkdirat, open, openat,
        renameat, renameat_with, statat, unlinkat,
    };
    use rustix::io::Errno;

    use super::{DirOpenMode, ExistingFile};
    use crate::error::PlatformError;

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn target_path(root: &Path, path: &NotePath) -> PathBuf {
        root.join(path.to_path_buf())
    }

    fn permission_denied(path: &Path, reason: &str) -> VaultError {
        VaultError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("path `{}` {reason}", path.display()),
        ))
    }

    fn vault_error(path: &Path, error: Errno) -> VaultError {
        match error {
            Errno::NOENT => VaultError::NotFound {
                path: path.to_path_buf(),
            },
            Errno::LOOP | Errno::NOTDIR => {
                permission_denied(path, "resolves through a symlink and is not allowed")
            }
            Errno::ISDIR => VaultError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("path `{}` has the wrong file type", path.display()),
            )),
            Errno::EXIST => VaultError::AlreadyExists {
                path: path.to_path_buf(),
            },
            other => VaultError::Io(io::Error::from(other)),
        }
    }

    fn open_root(root: &Path) -> Result<OwnedFd, VaultError> {
        open(root, DIR_FLAGS, Mode::empty()).map_err(|error| vault_error(root, error))
    }

    fn open_parent(
        root: &Path,
        path: &NotePath,
        mode: DirOpenMode,
    ) -> Result<(OwnedFd, String), VaultError> {
        let (parents, file_name) = match path.as_str().rsplit_once('/') {
            Some((parents, file_name)) => (parents.split('/').collect::<Vec<_>>(), file_name),
            None => (Vec::new(), path.as_str()),
        };
        let mut current = open_root(root)?;
        let mut walked = root.to_path_buf();
        for component in parents {
            walked.push(component);
            current = match openat(&current, component, DIR_FLAGS, Mode::empty()) {
                Ok(directory) => directory,
                Err(Errno::NOENT) if matches!(mode, DirOpenMode::CreateIfMissing) => {
                    match mkdirat(&current, component, Mode::from_bits_truncate(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(error) => return Err(vault_error(&walked, error)),
                    }
                    openat(&current, component, DIR_FLAGS, Mode::empty())
                        .map_err(|error| vault_error(&walked, error))?
                }
                Err(error) => return Err(vault_error(&walked, error)),
            };
        }
        Ok((current, file_name.to_owned()))
    }

    /// Creates a temporary file next to its target. A file that replaces an
    /// existing one stays private until it takes over that file's `replaced`
    /// permissions; a new one gets the user's default permissions.
    fn create_temporary(
        parent: &OwnedFd,
        replaced: Option<Mode>,
    ) -> Result<(OwnedFd, String), VaultError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let mode = Mode::from_bits_truncate(if replaced.is_some() { 0o600 } else { 0o666 });
        for _ in 0..16_u32 {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let name = format!(".painit-tmp-{}-{counter}.tmp", std::process::id());
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match openat(parent, &name, flags, mode) {
                Ok(file) => return Ok((file, name)),
                Err(Errno::EXIST) => {}
                Err(error) => {
                    return Err(VaultError::Io(io::Error::other(format!(
                        "could not create a temporary note file: {error}"
                    ))));
                }
            }
        }
        Err(VaultError::Io(io::Error::other(
            "could not allocate a unique temporary note file",
        )))
    }

    struct TempFileGuard<'a> {
        parent: &'a OwnedFd,
        name: String,
        armed: bool,
    }

    impl TempFileGuard<'_> {
        const fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for TempFileGuard<'_> {
        fn drop(&mut self) {
            if self.armed {
                let _ = unlinkat(self.parent, self.name.as_str(), AtFlags::empty());
            }
        }
    }

    pub(super) fn storage_read(root: &Path, path: &NotePath) -> Result<Vec<u8>, VaultError> {
        let target = target_path(root, path);
        let (parent, file_name) = open_parent(root, path, DirOpenMode::ExistingOnly)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let descriptor = openat(&parent, file_name.as_str(), flags, Mode::empty())
            .map_err(|error| vault_error(&target, error))?;
        let mut file = File::from(descriptor);
        let metadata = file.metadata().map_err(VaultError::Io)?;
        if !metadata.is_file() {
            return Err(wrong_file_type(&target));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(VaultError::Io)?;
        Ok(bytes)
    }

    pub(super) fn storage_write(
        root: &Path,
        path: &NotePath,
        bytes: &[u8],
    ) -> Result<(), VaultError> {
        let target = target_path(root, path);
        let (parent, file_name) = open_parent(root, path, DirOpenMode::CreateIfMissing)?;

        let existing_mode = match statat(&parent, file_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                let file_type = FileType::from_raw_mode(stat.st_mode);
                if file_type.is_symlink() {
                    return Err(permission_denied(
                        &target,
                        "is a symlink and cannot be replaced",
                    ));
                }
                if !file_type.is_file() {
                    return Err(wrong_file_type(&target));
                }
                Some(Mode::from_raw_mode(stat.st_mode))
            }
            Err(Errno::NOENT) => None,
            Err(error) => return Err(vault_error(&target, error)),
        };

        let (temporary_descriptor, temporary_name) = create_temporary(&parent, existing_mode)?;
        let mut guard = TempFileGuard {
            parent: &parent,
            name: temporary_name,
            armed: true,
        };
        let mut temporary = File::from(temporary_descriptor);
        if let Some(mode) = existing_mode {
            fchmod(&temporary, mode).map_err(|error| vault_error(&target, error))?;
        }
        temporary.write_all(bytes).map_err(VaultError::Io)?;
        temporary.flush().map_err(VaultError::Io)?;
        temporary.sync_all().map_err(VaultError::Io)?;
        drop(temporary);

        renameat(&parent, guard.name.as_str(), &parent, file_name.as_str())
            .map_err(|error| vault_error(&target, error))?;
        guard.disarm();
        fsync(&parent).map_err(|error| vault_error(&target, error))?;
        Ok(())
    }

    /// Checks that `file_name` may be written. Returns the permissions of the
    /// file it replaces, or `None` when there is no such file yet.
    fn replaceable_mode(
        parent: &OwnedFd,
        file_name: &str,
        target: &Path,
        existing: ExistingFile,
    ) -> Result<Option<Mode>, PlatformError> {
        let stat = match statat(parent, file_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => {
                return Err(PlatformError::io(
                    "read vault attachment metadata",
                    &io::Error::from(error),
                ));
            }
        };
        let file_type = FileType::from_raw_mode(stat.st_mode);
        if file_type.is_symlink() {
            return Err(PlatformError::VaultPathEscape {
                path: target.to_path_buf(),
            });
        }
        if existing == ExistingFile::Refuse || !file_type.is_file() {
            return Err(PlatformError::Io {
                context: "write vault attachment",
                message: format!("path `{}` already exists", target.display()),
            });
        }
        Ok(Some(Mode::from_raw_mode(stat.st_mode)))
    }

    pub(super) fn storage_write_attachment(
        root: &Path,
        relative: &Path,
        bytes: &[u8],
        existing: ExistingFile,
    ) -> Result<(), PlatformError> {
        let Some(relative) = relative.to_str() else {
            return Err(PlatformError::VaultPathEscape {
                path: relative.to_path_buf(),
            });
        };
        let mut parts: Vec<&str> = relative.split('/').collect();
        let Some(file_name) = parts.pop() else {
            return Err(PlatformError::VaultPathEscape {
                path: PathBuf::from(relative),
            });
        };
        let mut current = open(root, DIR_FLAGS, Mode::empty())
            .map_err(|error| PlatformError::io("open vault root", &io::Error::from(error)))?;
        let mut walked = root.to_path_buf();
        for component in parts {
            if component.is_empty() || component == "." || component == ".." {
                return Err(PlatformError::VaultPathEscape {
                    path: PathBuf::from(relative),
                });
            }
            walked.push(component);
            current = match openat(&current, component, DIR_FLAGS, Mode::empty()) {
                Ok(directory) => directory,
                Err(Errno::NOENT) => {
                    match mkdirat(&current, component, Mode::from_bits_truncate(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(error) => {
                            return Err(PlatformError::io(
                                "create vault attachment folder",
                                &io::Error::from(error),
                            ));
                        }
                    }
                    openat(&current, component, DIR_FLAGS, Mode::empty())
                        .map_err(|error| attachment_path_error(&walked, error))?
                }
                Err(error) => return Err(attachment_path_error(&walked, error)),
            };
        }
        let target = walked.join(file_name);
        let replaced_mode = replaceable_mode(&current, file_name, &target, existing)?;
        let (temporary_descriptor, temporary_name) = create_temporary(&current, replaced_mode)
            .map_err(|error| PlatformError::Io {
                context: "create attachment temporary file",
                message: error.to_string(),
            })?;
        let mut guard = TempFileGuard {
            parent: &current,
            name: temporary_name,
            armed: true,
        };
        let mut temporary = File::from(temporary_descriptor);
        if let Some(mode) = replaced_mode {
            fchmod(&temporary, mode).map_err(|error| {
                PlatformError::io("set vault file permissions", &io::Error::from(error))
            })?;
        }
        temporary
            .write_all(bytes)
            .map_err(|error| PlatformError::io("write vault attachment", &error))?;
        temporary
            .flush()
            .map_err(|error| PlatformError::io("flush vault attachment", &error))?;
        temporary
            .sync_all()
            .map_err(|error| PlatformError::io("sync vault attachment", &error))?;
        drop(temporary);
        let persisted = match existing {
            ExistingFile::Refuse => {
                rename_no_replace_at(&current, guard.name.as_str(), &current, file_name)
            }
            ExistingFile::Replace => renameat(&current, guard.name.as_str(), &current, file_name),
        };
        match persisted {
            Ok(()) => guard.disarm(),
            Err(Errno::EXIST) => {
                return Err(PlatformError::Io {
                    context: "write vault attachment",
                    message: format!("path `{}` already exists", target.display()),
                });
            }
            Err(error) => {
                return Err(PlatformError::io(
                    "persist vault attachment",
                    &io::Error::from(error),
                ));
            }
        }
        fsync(&current)
            .map_err(|error| PlatformError::io("sync vault attachment", &io::Error::from(error)))?;
        Ok(())
    }

    fn attachment_path_error(path: &Path, error: Errno) -> PlatformError {
        match error {
            Errno::LOOP | Errno::NOTDIR | Errno::ISDIR => PlatformError::VaultPathEscape {
                path: path.to_path_buf(),
            },
            other => PlatformError::io("open vault attachment folder", &io::Error::from(other)),
        }
    }

    pub(super) fn storage_remove(root: &Path, path: &NotePath) -> Result<(), VaultError> {
        let target = target_path(root, path);
        let (parent, file_name) = open_parent(root, path, DirOpenMode::ExistingOnly)?;
        match statat(&parent, file_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                let file_type = FileType::from_raw_mode(stat.st_mode);
                if file_type.is_symlink() {
                    return Err(permission_denied(
                        &target,
                        "is a symlink and cannot be removed",
                    ));
                }
                if !file_type.is_file() {
                    return Err(wrong_file_type(&target));
                }
            }
            Err(error) => return Err(vault_error(&target, error)),
        }
        unlinkat(&parent, file_name.as_str(), AtFlags::empty())
            .map_err(|error| vault_error(&target, error))
    }

    pub(super) fn storage_rename(
        root: &Path,
        from: &NotePath,
        to: &NotePath,
    ) -> Result<(), VaultError> {
        let source = target_path(root, from);
        let target = target_path(root, to);
        let (from_parent, from_name) = open_parent(root, from, DirOpenMode::ExistingOnly)?;
        let (to_parent, to_name) = open_parent(root, to, DirOpenMode::CreateIfMissing)?;

        match statat(&from_parent, from_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => {
                let file_type = FileType::from_raw_mode(stat.st_mode);
                if file_type.is_symlink() {
                    return Err(permission_denied(
                        &source,
                        "is a symlink and cannot be renamed",
                    ));
                }
                if !file_type.is_file() {
                    return Err(wrong_file_type(&source));
                }
            }
            Err(error) => return Err(vault_error(&source, error)),
        }

        match statat(&to_parent, to_name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) if FileType::from_raw_mode(stat.st_mode).is_symlink() => {
                return Err(permission_denied(
                    &target,
                    "is a symlink and cannot be replaced",
                ));
            }
            Ok(_) | Err(Errno::NOENT) => {}
            Err(error) => return Err(vault_error(&target, error)),
        }

        rename_no_replace_at(&from_parent, &from_name, &to_parent, &to_name).map_err(|error| {
            match error {
                // A destination collision is attributed to the target, while a
                // source that vanished after the pre-check belongs to `from`.
                Errno::EXIST => VaultError::AlreadyExists {
                    path: target.clone(),
                },
                Errno::NOENT => VaultError::NotFound {
                    path: source.clone(),
                },
                other => vault_error(&target, other),
            }
        })
    }

    pub(super) fn storage_metadata(
        root: &Path,
        path: &NotePath,
    ) -> Result<NoteFileMetadata, VaultError> {
        let target = target_path(root, path);
        let (parent, file_name) = open_parent(root, path, DirOpenMode::ExistingOnly)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let descriptor = openat(&parent, file_name.as_str(), flags, Mode::empty())
            .map_err(|error| vault_error(&target, error))?;
        let mut file = File::from(descriptor);
        let metadata = file.metadata().map_err(VaultError::Io)?;
        if !metadata.is_file() {
            return Err(wrong_file_type(&target));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(VaultError::Io)?;
        Ok(NoteFileMetadata {
            digest: ContentDigest::of(&bytes),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    pub(super) fn storage_fingerprint(
        root: &Path,
        path: &NotePath,
    ) -> Result<FileFingerprint, VaultError> {
        let target = target_path(root, path);
        let (parent, file_name) = open_parent(root, path, DirOpenMode::ExistingOnly)?;
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let descriptor = openat(&parent, file_name.as_str(), flags, Mode::empty())
            .map_err(|error| vault_error(&target, error))?;
        let file = File::from(descriptor);
        let metadata = file.metadata().map_err(VaultError::Io)?;
        if !metadata.is_file() {
            return Err(wrong_file_type(&target));
        }
        Ok(FileFingerprint::from_system_time(
            metadata.len(),
            metadata.modified().ok(),
        ))
    }

    pub(super) fn ensure_layout_directories(root: &Path) -> Result<(), PlatformError> {
        let mut current = open(root, DIR_FLAGS, Mode::empty())
            .map_err(|error| PlatformError::io("open vault root", &io::Error::from(error)))?;
        let mut walked = root.to_path_buf();
        for component in [".painit", "plugins"] {
            walked.push(component);
            current = match openat(&current, component, DIR_FLAGS, Mode::empty()) {
                Ok(directory) => directory,
                Err(Errno::NOENT) => {
                    match mkdirat(&current, component, Mode::from_bits_truncate(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(error) => {
                            return Err(PlatformError::io(
                                "create vault metadata directories",
                                &io::Error::from(error),
                            ));
                        }
                    }
                    openat(&current, component, DIR_FLAGS, Mode::empty()).map_err(|error| {
                        PlatformError::io(
                            "create vault metadata directories",
                            &io::Error::from(error),
                        )
                    })?
                }
                Err(Errno::LOOP | Errno::NOTDIR) => {
                    return Err(PlatformError::VaultPathEscape { path: walked });
                }
                Err(error) => {
                    return Err(PlatformError::io(
                        "create vault metadata directories",
                        &io::Error::from(error),
                    ));
                }
            };
        }
        Ok(())
    }

    fn wrong_file_type(path: &Path) -> VaultError {
        VaultError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path `{}` is not a regular file", path.display()),
        ))
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "redox"
    ))]
    fn rename_no_replace_at(
        from_parent: &OwnedFd,
        from_name: &str,
        to_parent: &OwnedFd,
        to_name: &str,
    ) -> Result<(), Errno> {
        match renameat_with(
            from_parent,
            from_name,
            to_parent,
            to_name,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(()),
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
                match statat(to_parent, to_name, AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(_) => Err(Errno::EXIST),
                    Err(Errno::NOENT) => renameat(from_parent, from_name, to_parent, to_name),
                    Err(error) => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "redox"
    )))]
    fn rename_no_replace_at(
        from_parent: &OwnedFd,
        from_name: &str,
        to_parent: &OwnedFd,
        to_name: &str,
    ) -> Result<(), Errno> {
        match statat(to_parent, to_name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => Err(Errno::EXIST),
            Err(Errno::NOENT) => renameat(from_parent, from_name, to_parent, to_name),
            Err(error) => Err(error),
        }
    }
}

#[cfg(unix)]
use unix_fs::{
    ensure_layout_directories, storage_fingerprint, storage_metadata, storage_read, storage_remove,
    storage_rename, storage_write,
};

#[cfg(not(unix))]
mod portable_fs {
    use std::fs;
    use std::io::{self, Read as _, Write as _};
    use std::path::{Path, PathBuf};

    use painit_core::{ContentDigest, FileFingerprint, NoteFileMetadata, NotePath, VaultError};
    use tempfile::Builder;

    use super::DirOpenMode;
    use crate::error::PlatformError;

    fn target_path(root: &Path, path: &NotePath) -> PathBuf {
        root.join(path.to_path_buf())
    }

    fn permission_denied(path: &Path, reason: &str) -> VaultError {
        VaultError::Io(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("path `{}` {reason}", path.display()),
        ))
    }

    fn wrong_file_type(path: &Path) -> VaultError {
        VaultError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path `{}` is not a regular file", path.display()),
        ))
    }

    fn verify_inside(root: &Path, target: &Path, mode: DirOpenMode) -> Result<(), VaultError> {
        let relative = target
            .strip_prefix(root)
            .map_err(|_| permission_denied(target, "is outside the vault root"))?;
        let mut current = root.to_path_buf();
        let components: Vec<_> = relative.components().collect();
        for (index, component) in components.iter().enumerate() {
            current.push(component.as_os_str());
            let last = index + 1 == components.len();
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(permission_denied(
                            &current,
                            "is a symlink and is not allowed",
                        ));
                    }
                    if !last && !metadata.is_dir() {
                        return Err(VaultError::Io(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("path `{}` is not a directory", current.display()),
                        )));
                    }
                    if last && metadata.is_dir() {
                        return Err(wrong_file_type(&current));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound && !last => {
                    if matches!(mode, DirOpenMode::ExistingOnly) {
                        return Err(VaultError::NotFound {
                            path: current.clone(),
                        });
                    }
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(create_error) => return Err(VaultError::Io(create_error)),
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(VaultError::Io(error)),
            }
        }
        Ok(())
    }

    fn ensure_directory_inside(root: &Path, components: &[&str]) -> Result<(), VaultError> {
        let mut current = root.to_path_buf();
        for component in components {
            current.push(component);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(permission_denied(
                            &current,
                            "is a symlink and is not allowed",
                        ));
                    }
                    if !metadata.is_dir() {
                        return Err(VaultError::Io(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("path `{}` is not a directory", current.display()),
                        )));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    match fs::create_dir(&current) {
                        Ok(()) => {}
                        Err(create_error)
                            if create_error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(create_error) => return Err(VaultError::Io(create_error)),
                    }
                }
                Err(error) => return Err(VaultError::Io(error)),
            }
        }
        Ok(())
    }

    pub(super) fn storage_read(root: &Path, path: &NotePath) -> Result<Vec<u8>, VaultError> {
        let target = target_path(root, path);
        verify_inside(root, &target, DirOpenMode::ExistingOnly)?;
        fs::read(&target).map_err(|error| super::vault_io_for_path(target, error))
    }

    pub(super) fn storage_write(
        root: &Path,
        path: &NotePath,
        bytes: &[u8],
    ) -> Result<(), VaultError> {
        let target = target_path(root, path);
        verify_inside(root, &target, DirOpenMode::CreateIfMissing)?;
        let parent = target.parent().ok_or_else(|| {
            VaultError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "note path has no parent directory",
            ))
        })?;
        let mut temporary = Builder::new()
            .prefix(".painit-tmp-")
            .suffix(".tmp")
            .tempfile_in(parent)?;
        temporary.write_all(bytes)?;
        temporary.flush()?;
        temporary.as_file().sync_all()?;
        if let Ok(existing) = fs::symlink_metadata(&target) {
            if existing.file_type().is_symlink() {
                return Err(permission_denied(
                    &target,
                    "is a symlink and cannot be replaced",
                ));
            }
            fs::set_permissions(temporary.path(), existing.permissions())?;
        }
        temporary
            .persist(&target)
            .map_err(|error| VaultError::Io(error.error))?;
        Ok(())
    }

    pub(super) fn storage_remove(root: &Path, path: &NotePath) -> Result<(), VaultError> {
        let target = target_path(root, path);
        verify_inside(root, &target, DirOpenMode::ExistingOnly)?;
        fs::remove_file(&target).map_err(|error| super::vault_io_for_path(target, error))
    }

    pub(super) fn storage_rename(
        root: &Path,
        from: &NotePath,
        to: &NotePath,
    ) -> Result<(), VaultError> {
        let source = target_path(root, from);
        let target = target_path(root, to);
        verify_inside(root, &source, DirOpenMode::ExistingOnly)?;
        verify_inside(root, &target, DirOpenMode::CreateIfMissing)?;
        rename_with_precheck(&source, &target).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => VaultError::AlreadyExists { path: target },
            io::ErrorKind::NotFound => VaultError::NotFound { path: source },
            _ => VaultError::Io(error),
        })
    }

    pub(super) fn storage_metadata(
        root: &Path,
        path: &NotePath,
    ) -> Result<NoteFileMetadata, VaultError> {
        let target = target_path(root, path);
        verify_inside(root, &target, DirOpenMode::ExistingOnly)?;
        let mut file = fs::File::open(&target)
            .map_err(|error| super::vault_io_for_path(target.clone(), error))?;
        // Read metadata from the open handle so an atomic save between two
        // path lookups cannot produce a torn length/digest pair.
        let metadata = file
            .metadata()
            .map_err(|error| super::vault_io_for_path(target.clone(), error))?;
        if !metadata.is_file() {
            return Err(wrong_file_type(&target));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| super::vault_io_for_path(target, error))?;
        Ok(NoteFileMetadata {
            digest: ContentDigest::of(&bytes),
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    pub(super) fn storage_fingerprint(
        root: &Path,
        path: &NotePath,
    ) -> Result<FileFingerprint, VaultError> {
        let target = target_path(root, path);
        verify_inside(root, &target, DirOpenMode::ExistingOnly)?;
        let metadata = fs::symlink_metadata(&target)
            .map_err(|error| super::vault_io_for_path(target.clone(), error))?;
        if metadata.file_type().is_symlink() {
            return Err(permission_denied(
                &target,
                "is a symlink and is not allowed",
            ));
        }
        if !metadata.is_file() {
            return Err(wrong_file_type(&target));
        }
        Ok(FileFingerprint::from_system_time(
            metadata.len(),
            metadata.modified().ok(),
        ))
    }

    pub(super) fn ensure_layout_directories(root: &Path) -> Result<(), PlatformError> {
        ensure_directory_inside(root, &[".painit"])
            .and_then(|()| ensure_directory_inside(root, &[".painit", "plugins"]))
            .map_err(|error| PlatformError::Io {
                context: "create vault metadata directories",
                message: error.to_string(),
            })
    }

    #[cfg(windows)]
    fn rename_with_precheck(source: &Path, target: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        fn wide(path: &Path) -> Vec<u16> {
            path.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        let source = wide(source);
        let target = wide(target);
        // MOVEFILE_REPLACE_EXISTING is deliberately omitted, so the call fails
        // instead of overwriting a file created after the index was read.
        // SAFETY: both pointers reference NUL-terminated UTF-16 buffers that
        // stay alive for the duration of the call. Miri cannot execute Windows
        // Win32 FFI calls; verified via `cargo check --target x86_64-pc-windows-gnu`.
        let result = unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) };
        if result == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(not(windows))]
    fn rename_with_precheck(source: &Path, target: &Path) -> io::Result<()> {
        // `std::fs::rename` replaces an existing destination on platforms
        // without a safe no-replace wrapper. The pre-check is best effort.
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
}

#[cfg(not(unix))]
use portable_fs::{
    ensure_layout_directories, storage_fingerprint, storage_metadata, storage_read, storage_remove,
    storage_rename, storage_write,
};

/// Creates a folder inside a vault, rejecting absolute paths, traversal, and
/// internal directories.
///
/// # Errors
///
/// Returns [`PlatformError::VaultPathEscape`] when the target escapes the vault
/// or names an internal directory, [`PlatformError::InvalidVaultRoot`] for a bad
/// root, or [`PlatformError::Io`] when the directory cannot be created.
pub fn create_folder(root: &Path, relative: &str) -> Result<(), PlatformError> {
    let layout = VaultLayout::new(root)?;
    let candidate = validate_folder_relative(relative)?;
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
/// and [`PlatformError::Io`] when the file already exists or cannot be
/// written.
pub fn write_attachment(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), PlatformError> {
    let candidate = validate_attachment_relative(relative)?;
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
/// vault, is a symlink, or names an internal file other than a `.painit` JSON
/// document, and [`PlatformError::Io`] when the write fails.
pub fn replace_vault_file(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), PlatformError> {
    let config_document = relative.strip_prefix(".painit/").is_some_and(|name| {
        !name.contains(['/', '\\']) && Path::new(name).extension().is_some_and(|end| end == "json")
    });
    let candidate = if config_document {
        PathBuf::from(relative)
    } else {
        validate_attachment_relative(relative)?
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
    let to_rel = validate_folder_relative(to)?;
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
mod tests {
    use std::fs;

    use painit_core::settings::TrashOption;
    use painit_core::{NoteContent, NotePath, VaultStorage};
    use tempfile::TempDir;

    #[cfg(unix)]
    use super::FileDiagnosticKind;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    use super::xdg_reveal_target;
    use super::{
        FingerprintScan, FsVault, VaultLayout, copy_attachment, create_folder,
        default_open_command, delete_folder, open_in_default_app, read_attachment_text,
        rename_folder, reveal_command, show_in_file_manager, vault_entry_exists, write_attachment,
    };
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
        fs::create_dir_all(directory.path().join("notes")).expect("notes");
        fs::write(directory.path().join(".git/hidden.md"), "hidden").expect("hidden note");
        fs::write(directory.path().join(".trash/trashed.md"), "trashed").expect("trash note");
        fs::write(directory.path().join(".GIT/upper.md"), "upper").expect("upper note");
        fs::write(directory.path().join(".painit/plugins/plugin.md"), "plugin")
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
            assert!(matches!(
                vault.scan_with_fingerprints(),
                Err(painit_core::VaultError::Io(_))
            ));
            assert!(matches!(
                vault.scan_with_attachments(),
                Err(painit_core::VaultError::Io(_))
            ));
        }

        #[cfg(not(unix))]
        {
            assert!(first.is_clean());
            let (scanned, attachments) = vault
                .scan_with_fingerprints()
                .expect("clean scan_with_fingerprints");
            assert_eq!(scanned.len(), expected_notes.len());
            assert_eq!(attachments, first.attachments());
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
}
