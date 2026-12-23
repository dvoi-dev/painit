use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use painit_core::{ContentDigest, FileFingerprint, NoteFileMetadata, NotePath, VaultError};
use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, RenameFlags, fchmod, fsync, mkdirat, open, openat, renameat,
    renameat_with, statat, unlinkat,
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

pub(super) fn storage_write(root: &Path, path: &NotePath, bytes: &[u8]) -> Result<(), VaultError> {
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
                    PlatformError::io("create vault metadata directories", &io::Error::from(error))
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
