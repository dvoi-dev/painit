//! Installing plugin packages from ZIP archives and URLs.
//!
//! Plugin packages are ZIP archives that hold a `plugin.toml` manifest either
//! at the archive root or inside exactly one top-level folder, which is how
//! GitHub release archives are usually packed. Extraction validates entry
//! paths through [`ZipReader`] and enforces the package size limits before it
//! writes anything to disk.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use painit_core::backup::{BackupError, ZipReader};

use crate::error::PlatformError;

/// Largest ZIP archive accepted over the network or from disk.
pub const MAX_PLUGIN_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// Most files one extracted plugin package may contain.
pub const MAX_PLUGIN_ARCHIVE_FILES: usize = 1024;

/// Largest total uncompressed size one extracted plugin package may contain.
pub const MAX_PLUGIN_ARCHIVE_UNPACKED_BYTES: u64 = 64 * 1024 * 1024;

/// Result of extracting one plugin package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPlugin {
    /// Canonical (or absolute) path of the folder inside `target` that holds plugin.toml.
    pub directory: PathBuf,
    /// Files written.
    pub files: usize,
    /// Uncompressed bytes written.
    pub bytes: u64,
}

/// Downloads an http(s) URL into memory, capped at [`MAX_PLUGIN_ARCHIVE_BYTES`].
///
/// # Errors
///
/// Returns [`PlatformError::Download`] when the URL is not HTTP(S), the server
/// cannot be reached, the response fails, or the body exceeds
/// [`MAX_PLUGIN_ARCHIVE_BYTES`].
pub fn download_plugin_zip(url: &str) -> Result<Vec<u8>, PlatformError> {
    let download = crate::download::fetch(url, MAX_PLUGIN_ARCHIVE_BYTES)?;
    Ok(download.bytes)
}

/// Extracts a plugin ZIP into `target`.
///
/// `target` is created if missing and should be an empty temporary directory.
/// The archive must hold `plugin.toml` at its root or inside exactly one
/// top-level folder. When a single top-level folder holds the manifest, files
/// outside that folder (such as `__MACOSX/` entries and `.DS_Store`) are
/// ignored.
///
/// # Errors
///
/// Returns [`PlatformError::Backup`] when the bytes are not a ZIP archive, the
/// archive has no `plugin.toml` or more than one, the package exceeds
/// [`MAX_PLUGIN_ARCHIVE_BYTES`], [`MAX_PLUGIN_ARCHIVE_FILES`], or
/// [`MAX_PLUGIN_ARCHIVE_UNPACKED_BYTES`], or extraction fails.
pub fn extract_plugin_zip(bytes: &[u8], target: &Path) -> Result<ExtractedPlugin, PlatformError> {
    extract_plugin_zip_with_limits(
        bytes,
        target,
        MAX_PLUGIN_ARCHIVE_FILES,
        MAX_PLUGIN_ARCHIVE_UNPACKED_BYTES,
    )
}

fn extract_plugin_zip_with_limits(
    bytes: &[u8],
    target: &Path,
    max_files: usize,
    max_unpacked: u64,
) -> Result<ExtractedPlugin, PlatformError> {
    extract_plugin_zip_with_bounds(
        bytes,
        target,
        MAX_PLUGIN_ARCHIVE_BYTES,
        max_files,
        max_unpacked,
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "one call carries the archive and its four explicit limits"
)]
fn extract_plugin_zip_with_bounds(
    bytes: &[u8],
    target: &Path,
    max_archive: u64,
    max_files: usize,
    max_unpacked: u64,
) -> Result<ExtractedPlugin, PlatformError> {
    let archive_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if archive_length > max_archive {
        return Err(archive_error(format!(
            "the plugin archive is larger than {max_archive} bytes"
        )));
    }
    let mut reader = ZipReader::open(Cursor::new(bytes)).map_err(archive_read_error)?;
    let root = plugin_root(reader.entries())?;
    let prefix = if root.is_empty() {
        String::new()
    } else {
        format!("{root}/")
    };
    let selected = select_entries(reader.entries(), &prefix, max_files, max_unpacked)?;
    let directory = if root.is_empty() {
        target.to_path_buf()
    } else {
        target.join(&root)
    };
    std::fs::create_dir_all(&directory).map_err(|error| {
        archive_error(format!(
            "could not create `{}`: {error}",
            directory.display()
        ))
    })?;
    let mut bytes_written = 0u64;
    for (index, relative) in &selected {
        let data = reader.read_entry(*index).map_err(archive_read_error)?;
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        bytes_written = bytes_written
            .checked_add(size)
            .ok_or_else(|| archive_error("the plugin archive is too large to unpack"))?;
        if bytes_written > max_unpacked {
            return Err(archive_error(format!(
                "the plugin archive unpacks to more than {max_unpacked} bytes"
            )));
        }
        write_plugin_file(&directory, relative, &data)?;
    }
    Ok(ExtractedPlugin {
        directory,
        files: selected.len(),
        bytes: bytes_written,
    })
}

fn plugin_root(entries: &[painit_core::backup::ZipEntry]) -> Result<String, PlatformError> {
    let mut candidates = BTreeSet::new();
    for entry in entries {
        if entry.is_directory() {
            continue;
        }
        let path = entry.path();
        if is_ignored_path(path) {
            continue;
        }
        if path == "plugin.toml" {
            candidates.insert(String::new());
        } else if let Some(prefix) = path.strip_suffix("/plugin.toml")
            && !prefix.is_empty()
            && !prefix.contains('/')
        {
            candidates.insert(prefix.to_owned());
        }
    }
    let mut candidates = candidates.into_iter();
    let Some(first) = candidates.next() else {
        return Err(archive_error("the archive contains no plugin.toml"));
    };
    if candidates.next().is_some() {
        return Err(archive_error(
            "the archive contains more than one plugin.toml",
        ));
    }
    Ok(first)
}

fn select_entries(
    entries: &[painit_core::backup::ZipEntry],
    prefix: &str,
    max_files: usize,
    max_unpacked: u64,
) -> Result<Vec<(usize, String)>, PlatformError> {
    let mut selected = Vec::new();
    let mut total = 0u64;
    for (index, entry) in entries.iter().enumerate() {
        if entry.is_directory() {
            continue;
        }
        let path = entry.path();
        if is_ignored_path(path) {
            continue;
        }
        let relative = if prefix.is_empty() {
            path
        } else {
            let Some(remainder) = path.strip_prefix(prefix) else {
                continue;
            };
            remainder
        };
        if relative.is_empty() {
            continue;
        }
        if selected.len() >= max_files {
            return Err(archive_error(format!(
                "the plugin archive contains more than {max_files} files"
            )));
        }
        total = total
            .checked_add(entry.size())
            .ok_or_else(|| archive_error("the plugin archive is too large to unpack"))?;
        if total > max_unpacked {
            return Err(archive_error(format!(
                "the plugin archive unpacks to more than {max_unpacked} bytes"
            )));
        }
        selected.push((index, relative.to_owned()));
    }
    Ok(selected)
}

fn is_ignored_path(path: &str) -> bool {
    path == "__MACOSX"
        || path.starts_with("__MACOSX/")
        || path.rsplit('/').next() == Some(".DS_Store")
}

fn write_plugin_file(target: &Path, relative: &str, data: &[u8]) -> Result<(), PlatformError> {
    let path = target.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            archive_error(format!("could not create `{}`: {error}", parent.display()))
        })?;
    }
    std::fs::write(&path, data)
        .map_err(|error| archive_error(format!("could not write `{}`: {error}", path.display())))
}

fn archive_error(message: impl Into<String>) -> PlatformError {
    PlatformError::Backup {
        message: message.into(),
    }
}

fn archive_read_error(error: BackupError) -> PlatformError {
    match error {
        BackupError::NotZip => archive_error("the file is not a valid plugin ZIP archive"),
        other => archive_error(format!("could not read the plugin archive: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::thread::JoinHandle;

    use painit_core::backup::ZipWriter;
    use tempfile::tempdir;

    use super::{
        MAX_PLUGIN_ARCHIVE_BYTES, MAX_PLUGIN_ARCHIVE_FILES, MAX_PLUGIN_ARCHIVE_UNPACKED_BYTES,
        download_plugin_zip, extract_plugin_zip, extract_plugin_zip_with_bounds,
        extract_plugin_zip_with_limits,
    };
    use crate::error::PlatformError;

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (path, data) in files {
            writer.add_file(path, data).expect("add test file");
        }
        writer.finish().expect("finish archive").into_inner()
    }

    fn serve_once(status: &str, body: Vec<u8>) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let address = listener.local_addr().expect("test listener address");
        let status = status.to_owned();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept test connection");
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let headers = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(headers.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        });
        (address, handle)
    }

    #[test]
    fn root_manifest_extracts_every_file() {
        let bytes = zip(&[
            ("plugin.toml", b"id = \"demo\"\n".as_slice()),
            ("main.wasm", b"\0asm".as_slice()),
            ("assets/icon.txt", b"icon".as_slice()),
        ]);
        let temp = tempdir().expect("temp dir");
        let target = temp.path().join("target");
        let extracted = extract_plugin_zip(&bytes, &target).expect("extract plugin");
        assert_eq!(extracted.directory, target);
        assert_eq!(extracted.files, 3);
        assert_eq!(extracted.bytes, 12 + 4 + 4, "uncompressed bytes written");
        assert!(target.join("plugin.toml").is_file());
        assert_eq!(
            std::fs::read(target.join("assets/icon.txt")).expect("read icon"),
            b"icon"
        );
    }

    #[test]
    fn single_top_level_folder_is_selected_and_junk_is_ignored() {
        let bytes = zip(&[
            ("my-plugin/plugin.toml", b"id = \"demo\"\n".as_slice()),
            ("my-plugin/README.md", b"readme".as_slice()),
            ("__MACOSX/my-plugin/._plugin.toml", b"junk".as_slice()),
            ("__MACOSX/plugin.toml", b"junk".as_slice()),
            (".DS_Store", b"junk".as_slice()),
            ("other/README.md", b"ignored".as_slice()),
        ]);
        let temp = tempdir().expect("temp dir");
        let target = temp.path().join("target");
        let extracted = extract_plugin_zip(&bytes, &target).expect("extract plugin");
        assert_eq!(extracted.directory, target.join("my-plugin"));
        assert!(extracted.directory.is_dir());
        assert_eq!(extracted.files, 2);
        assert_eq!(extracted.bytes, 12 + 6);
        assert_eq!(
            std::fs::read(extracted.directory.join("README.md")).expect("read readme"),
            b"readme"
        );
        assert!(!target.join("__MACOSX").exists());
        assert!(!target.join(".DS_Store").exists());
        assert!(!target.join("other").exists());
    }

    #[test]
    fn ambiguous_manifest_roots_are_rejected() {
        let bytes = zip(&[
            ("one/plugin.toml", b"a".as_slice()),
            ("two/plugin.toml", b"b".as_slice()),
        ]);
        let temp = tempdir().expect("temp dir");
        let error = extract_plugin_zip(&bytes, &temp.path().join("target"))
            .expect_err("two roots must fail");
        assert!(
            error.to_string().contains("more than one plugin.toml"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn missing_manifest_is_rejected() {
        let bytes = zip(&[("README.md", b"readme".as_slice())]);
        let temp = tempdir().expect("temp dir");
        let error = extract_plugin_zip(&bytes, &temp.path().join("target"))
            .expect_err("missing manifest must fail");
        assert!(
            error.to_string().contains("no plugin.toml"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn unpacked_size_limit_is_enforced_before_writing() {
        let bytes = zip(&[
            ("plugin.toml", b"12345".as_slice()),
            ("data.bin", b"0123456789".as_slice()),
        ]);
        let temp = tempdir().expect("temp dir");
        let target = temp.path().join("target");
        let error = extract_plugin_zip_with_limits(&bytes, &target, 16, 8)
            .expect_err("oversized package must fail");
        assert!(
            error.to_string().contains("unpacks to more than 8 bytes"),
            "unexpected error: {error}"
        );
        assert!(!target.exists(), "nothing should be written");
    }

    #[test]
    fn file_count_limit_is_enforced() {
        let bytes = zip(&[
            ("plugin.toml", b"a".as_slice()),
            ("a.txt", b"b".as_slice()),
            ("b.txt", b"c".as_slice()),
        ]);
        let temp = tempdir().expect("temp dir");
        let error = extract_plugin_zip_with_limits(&bytes, &temp.path().join("target"), 2, 1024)
            .expect_err("too many files must fail");
        assert!(
            error.to_string().contains("more than 2 files"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn archive_size_limit_is_enforced() {
        let bytes = zip(&[("plugin.toml", b"a".as_slice())]);
        let temp = tempdir().expect("temp dir");
        let error =
            extract_plugin_zip_with_bounds(&bytes, &temp.path().join("target"), 4, 16, 1024)
                .expect_err("oversized archive must fail");
        assert!(
            error.to_string().contains("larger than 4 bytes"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn constants_match_the_documented_limits() {
        const {
            assert!(MAX_PLUGIN_ARCHIVE_BYTES == 64 * 1024 * 1024);
            assert!(MAX_PLUGIN_ARCHIVE_UNPACKED_BYTES == 64 * 1024 * 1024);
            assert!(MAX_PLUGIN_ARCHIVE_FILES == 1024);
        }
    }

    #[test]
    fn non_zip_bytes_are_rejected() {
        let temp = tempdir().expect("temp dir");
        let error = extract_plugin_zip(b"this is not a zip archive", &temp.path().join("target"))
            .expect_err("non-zip bytes must fail");
        assert!(
            error.to_string().contains("not a valid plugin ZIP archive"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn download_rejects_non_http_urls_without_network_access() {
        let error =
            download_plugin_zip("file:///tmp/plugin.zip").expect_err("non-http URL must fail");
        assert!(
            error.to_string().contains("not an http or https URL"),
            "unexpected error: {error}"
        );
        let error = download_plugin_zip("ftp://example.com/plugin.zip").expect_err("ftp must fail");
        assert!(error.to_string().contains("not an http or https URL"));
    }

    #[test]
    fn download_plugin_zip_round_trips_an_http_zip() {
        let body = zip(&[("plugin.toml", b"id = \"demo\"\n".as_slice())]);
        let (address, server) = serve_once("200 OK", body.clone());
        let downloaded = download_plugin_zip(&format!("http://{address}/plugin.zip"))
            .expect("download plugin zip");
        server.join().expect("server thread");
        assert_eq!(downloaded, body);
    }

    #[test]
    fn download_plugin_zip_rejects_http_error_status() {
        let (address, server) = serve_once("404 Not Found", b"not found".to_vec());
        let error = download_plugin_zip(&format!("http://{address}/plugin.zip"))
            .expect_err("404 response must fail");
        server.join().expect("server thread");
        assert!(
            matches!(error, PlatformError::Download { .. }),
            "unexpected error: {error}"
        );
        assert!(
            error.to_string().contains("404"),
            "unexpected error: {error}"
        );
    }
}
