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
