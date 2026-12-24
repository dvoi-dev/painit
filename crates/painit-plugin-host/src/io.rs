//! Bounded, symlink-rejecting file reads for untrusted plugin assets.
#![allow(
    clippy::redundant_pub_crate,
    reason = "helpers are crate-internal to the plugin host and shared by sibling modules"
)]

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use crate::error::PluginHostError;

/// Maximum size of a `plugin.toml` manifest.
pub(crate) const MANIFEST_MAX_BYTES: u64 = 64 * 1024;

/// Maximum size of a declarative theme, keymap, or snippet file.
pub(crate) const DECLARATIVE_MAX_BYTES: u64 = 1024 * 1024;

/// Maximum size of a compiled Wasm component.
pub(crate) const WASM_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// Maximum size of one CSS stylesheet declared in a plugin manifest.
pub(crate) const STYLE_MAX_BYTES: u64 = 512 * 1024;

/// Maximum size of a plugin's own `data.json` file.
pub(crate) const DATA_MAX_BYTES: u64 = 1024 * 1024;

fn not_a_file(path: &Path) -> PluginHostError {
    PluginHostError::Io {
        path: path.to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::InvalidInput,
            "plugin asset is not a regular file",
        ),
    }
}

/// Reads at most `max_bytes` from a regular, non-symlink file.
///
/// # Errors
///
/// Returns [`PluginHostError::FileTooLarge`] when the file exceeds the limit and
/// [`PluginHostError::Io`] for symlinks, non-files, or read failures.
pub(crate) fn read_bounded_bytes(path: &Path, max_bytes: u64) -> Result<Vec<u8>, PluginHostError> {
    let metadata = std::fs::symlink_metadata(path).map_err(|source| PluginHostError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.file_type().is_file() {
        return Err(not_a_file(path));
    }
    if metadata.len() > max_bytes {
        return Err(PluginHostError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes,
        });
    }
    let file = File::open(path).map_err(|source| PluginHostError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let opened = file.metadata().map_err(|source| PluginHostError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if !opened.is_file() {
        return Err(not_a_file(path));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|source| PluginHostError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(PluginHostError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes,
        });
    }
    Ok(bytes)
}

/// Reads a bounded regular file as UTF-8 text.
///
/// # Errors
///
/// Propagates [`read_bounded_bytes`] failures and reports invalid UTF-8 as
/// [`PluginHostError::Io`].
pub(crate) fn read_bounded_string(path: &Path, max_bytes: u64) -> Result<String, PluginHostError> {
    let bytes = read_bounded_bytes(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|error| PluginHostError::Io {
        path: path.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidData, error),
    })
}

/// Writes `bytes` to a regular, non-symlink file, replacing it atomically when
/// possible.
///
/// # Errors
///
/// Returns [`PluginHostError::FileTooLarge`] when the bytes exceed
/// [`DATA_MAX_BYTES`] and [`PluginHostError::Io`] for symlinks, directories, or
/// write failures.
pub(crate) fn write_plugin_data(path: &Path, bytes: &[u8]) -> Result<(), PluginHostError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > DATA_MAX_BYTES {
        return Err(PluginHostError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes: DATA_MAX_BYTES,
        });
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err(not_a_file(path));
            }
            if let Ok(existing) = read_bounded_bytes(path, DATA_MAX_BYTES)
                && existing == bytes
            {
                return Ok(());
            }
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(PluginHostError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| PluginHostError::Io {
            path: path.to_path_buf(),
            source: io::Error::new(io::ErrorKind::InvalidInput, "plugin data has no parent"),
        })?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("data.json");
    let temporary = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    if let Err(source) = std::fs::write(&temporary, bytes) {
        let _ = std::fs::remove_file(&temporary);
        return Err(PluginHostError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    if std::fs::rename(&temporary, path).is_err() {
        // Windows cannot atomically replace an existing file.
        let _ = std::fs::remove_file(path);
        if let Err(source) = std::fs::rename(&temporary, path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(PluginHostError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::{read_bounded_bytes, read_bounded_string};
    use crate::error::PluginHostError;

    #[test]
    fn reads_regular_files_within_the_limit() {
        let directory = TempDir::new().expect("temporary directory");
        let path = directory.path().join("asset.bin");
        fs::write(&path, b"hello").expect("asset should write");

        assert_eq!(
            read_bounded_bytes(&path, 5).expect("read"),
            b"hello".to_vec()
        );
        assert_eq!(read_bounded_string(&path, 5).expect("read string"), "hello");
    }

    #[test]
    fn rejects_files_above_the_limit() {
        let directory = TempDir::new().expect("temporary directory");
        let path = directory.path().join("asset.bin");
        fs::write(&path, b"hello").expect("asset should write");

        assert!(matches!(
            read_bounded_bytes(&path, 4),
            Err(PluginHostError::FileTooLarge { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_directories() {
        use std::os::unix::fs::symlink;

        let directory = TempDir::new().expect("temporary directory");
        let target = directory.path().join("target.bin");
        let link = directory.path().join("link.bin");
        fs::write(&target, b"hello").expect("target should write");
        symlink(&target, &link).expect("symlink should create");

        assert!(matches!(
            read_bounded_bytes(&link, 16),
            Err(PluginHostError::Io { .. })
        ));
        assert!(matches!(
            read_bounded_bytes(directory.path(), 16),
            Err(PluginHostError::Io { .. })
        ));
    }
}
