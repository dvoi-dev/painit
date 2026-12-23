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
                    Err(create_error) if create_error.kind() == io::ErrorKind::AlreadyExists => {}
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
                    Err(create_error) if create_error.kind() == io::ErrorKind::AlreadyExists => {}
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

pub(super) fn storage_write(root: &Path, path: &NotePath, bytes: &[u8]) -> Result<(), VaultError> {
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
    let mut file =
        fs::File::open(&target).map_err(|error| super::vault_io_for_path(target.clone(), error))?;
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
