//! In-app application updates from GitHub Releases.
//!
//! [`check_for_update`] asks the release API for the newest tag and compares
//! it with the running version. [`install_update`] downloads the matching
//! release asset over HTTPS, verifies its SHA-256 checksum from the release's
//! `.sha256` file, and replaces either the running executable (`bin/painit`
//! from the archive) or the running `AppImage`. A replaced executable keeps
//! running from the old inode, so the caller only needs to restart the app.
//!
//! All functions are synchronous by design. Call them from a blocking worker,
//! never from a GPUI render callback and never inside an `async fn`.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use semver::Version;
use sha2::{Digest as _, Sha256};
use thiserror::Error;

/// GitHub API endpoint returning the newest published release.
pub const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/DamavoiZ/painit/releases/latest";

/// Environment variable a restarted instance reads to learn which process it
/// replaces, so it can wait for that process to release the single-instance
/// socket before taking over.
pub const RESTART_PARENT_ENV: &str = "PAINIT_RESTART_PID";

/// Largest release archive accepted from the download.
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
/// Largest single file allowed inside the release archive.
const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;
/// Largest API or checksum response accepted.
const MAX_TEXT_BYTES: u64 = 1024 * 1024;

/// Which release asset an installation must download and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallKind {
    /// A prefix tarball; only its `bin/painit` replaces the running binary.
    Tarball,
    /// A single-file `AppImage`; the image itself is replaced.
    AppImage,
}

/// Errors raised while checking for or installing an application update.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum UpdateError {
    /// The release server could not be reached or refused the request.
    #[error("could not reach the release server: {message}")]
    Network {
        /// Underlying transport or HTTP failure message.
        message: String,
    },
    /// The release server answered with something painit could not read.
    #[error("the release response was invalid: {message}")]
    Response {
        /// Explanation of the malformed response.
        message: String,
    },
    /// The server answered with more data than painit accepts.
    #[error("the release server sent more than {} MiB", limit / (1024 * 1024))]
    ResponseTooLarge {
        /// Byte limit that was exceeded.
        limit: u64,
    },
    /// The newest release has no asset for this platform and installation.
    #[error("the release has no asset named `{name}`")]
    MissingAsset {
        /// Asset name that was expected.
        name: String,
    },
    /// The downloaded archive could not be decoded.
    #[error("could not read the update archive: {message}")]
    Archive {
        /// Underlying tar or gzip failure message.
        message: String,
    },
    /// The downloaded asset did not match the published checksum.
    #[error("downloaded update failed its checksum (expected {expected}, got {actual})")]
    ChecksumMismatch {
        /// Published SHA-256 digest.
        expected: String,
        /// Digest of the downloaded bytes.
        actual: String,
    },
    /// The running installation could not be replaced.
    #[error("failed to {context} at {}: {message}", path.display())]
    Install {
        /// Short description of the operation that failed.
        context: &'static str,
        /// Path that could not be written.
        path: PathBuf,
        /// Operating-system error message.
        message: String,
    },
    /// This platform has no published release asset to install.
    #[error("application updates are not available on this platform yet")]
    UnsupportedPlatform,
}

/// One published painit release with the assets this platform installs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Semantic version without the `v` prefix, for example `0.13.0`.
    pub version: String,
    /// Release notes from GitHub.
    pub notes: String,
    /// Download URL of the asset matching the running installation.
    pub asset_url: String,
    /// Download URL of the asset's SHA-256 checksum line.
    pub checksum_url: String,
}

/// Outcome of asking GitHub for the newest release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheck {
    /// Version of the running binary.
    pub current_version: String,
    /// Version of the newest published release.
    pub latest_version: String,
    /// Release notes of the newest release.
    pub notes: String,
    /// Whether the newest release is newer than the running binary.
    pub available: bool,
}

/// A release that was written over the running installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledUpdate {
    /// Version now installed.
    pub version: String,
    /// Path that was replaced.
    pub path: PathBuf,
}

/// Detects how this binary was installed.
///
/// A process started from an `AppImage` runs from the image's mount; every
/// other installation replaces the running executable.
#[must_use]
pub fn install_kind() -> InstallKind {
    if appimage_path().is_some() {
        InstallKind::AppImage
    } else {
        InstallKind::Tarball
    }
}

/// Returns the path an update replaces: the `AppImage` when running from one,
/// the running executable otherwise.
///
/// # Errors
///
/// Returns [`UpdateError::Install`] when the running executable cannot be
/// located.
pub fn install_target() -> Result<PathBuf, UpdateError> {
    if let Some(appimage) = appimage_path() {
        return Ok(appimage);
    }
    std::env::current_exe()
        .map(replaced_executable_path)
        .map_err(|error| UpdateError::Install {
            context: "locate the running executable",
            path: PathBuf::from("painit"),
            message: error.to_string(),
        })
}

/// Starts the installed executable as a detached process.
///
/// The child inherits [`RESTART_PARENT_ENV`] with this process's id and no
/// standard streams, so it survives the quit that follows.
///
/// # Errors
///
/// Returns [`UpdateError::Install`] when the executable cannot be located or
/// spawned.
pub fn restart_installed() -> Result<(), UpdateError> {
    let target = install_target()?;
    let mut command = std::process::Command::new(&target);
    command
        .env(RESTART_PARENT_ENV, std::process::id().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
        .spawn()
        .map(|_child| ())
        .map_err(|error| UpdateError::Install {
            context: "restart painit",
            path: target,
            message: error.to_string(),
        })
}

/// Waits for the process named by [`RESTART_PARENT_ENV`] to exit so a
/// restarted instance does not hand its startup to the process it replaces.
///
/// Returns immediately when the variable is absent or unreadable. On Linux the
/// wait polls `/proc/<pid>` for up to five seconds.
pub fn wait_for_restart_parent() {
    let Some(pid) = std::env::var(RESTART_PARENT_ENV)
        .ok()
        .and_then(|raw| raw.parse::<u32>().ok())
    else {
        return;
    };
    #[cfg(target_os = "linux")]
    {
        let proc_path = PathBuf::from(format!("/proc/{pid}"));
        for _ in 0..100 {
            if !proc_path.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        std::thread::sleep(Duration::from_millis(800));
    }
}

/// Returns the path the running executable was started from.
///
/// Once an update has replaced the file, Linux reports the old inode as
/// `<path> (deleted)`; the new binary is at `<path>`.
fn replaced_executable_path(executable: PathBuf) -> PathBuf {
    if executable.exists() {
        return executable;
    }
    executable
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
        .map(PathBuf::from)
        .unwrap_or(executable)
}

fn appimage_path() -> Option<PathBuf> {
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let mount = PathBuf::from(std::env::var_os("APPDIR")?);
    running_appimage(image, &mount, &std::env::current_exe().ok()?)
}

/// Returns `image` only when `executable` runs from its `mount`.
///
/// Child processes inherit `APPIMAGE` and `APPDIR`, so painit started from a
/// terminal or editor that is itself an `AppImage` sees that program's image.
fn running_appimage(image: PathBuf, mount: &Path, executable: &Path) -> Option<PathBuf> {
    let mount = mount.canonicalize().ok()?;
    let executable = executable.canonicalize().ok()?;
    (image.is_file() && executable.starts_with(mount)).then_some(image)
}

/// Asks the release server for the newest version and compares it with
/// `current_version`.
///
/// # Errors
///
/// Returns [`UpdateError`] when the server cannot be reached, the response is
/// malformed, the platform has no release asset, or either version cannot be
/// parsed.
pub fn check_for_update(current_version: &str) -> Result<UpdateCheck, UpdateError> {
    ensure_supported_platform()?;
    let current = parse_version(current_version)?;
    let agent = agent()?;
    let release = fetch_release(&agent, install_kind())?;
    let latest = parse_version(&release.version)?;
    let available = latest > current;
    Ok(UpdateCheck {
        current_version: current.to_string(),
        latest_version: latest.to_string(),
        notes: release.notes,
        available,
    })
}

/// Downloads the newest release when it is newer than `current_version`,
/// verifies its checksum, and replaces the installation atomically.
///
/// Returns `Ok(None)` when `current_version` is already the newest release.
///
/// # Errors
///
/// Returns [`UpdateError`] when the release cannot be fetched, its checksum
/// does not match, the archive has no `bin/painit`, or the installation
/// cannot be replaced.
pub fn install_update(current_version: &str) -> Result<Option<InstalledUpdate>, UpdateError> {
    ensure_supported_platform()?;
    let current = parse_version(current_version)?;
    let kind = install_kind();
    let target = install_target()?;
    let agent = agent()?;
    let release = fetch_release(&agent, kind)?;
    let latest = parse_version(&release.version)?;
    if latest <= current {
        return Ok(None);
    }
    let checksum_bytes = fetch(&agent, &release.checksum_url, MAX_TEXT_BYTES)?;
    let checksum_text = text_response(&checksum_bytes)?;
    let expected = parse_checksum(&checksum_text)?;
    let archive = fetch(&agent, &release.asset_url, MAX_ARCHIVE_BYTES)?;
    verify_checksum(&archive, &expected)?;
    let replacement = match kind {
        InstallKind::Tarball => extract_binary(&archive)?,
        InstallKind::AppImage => archive,
    };
    replace_executable(&target, &replacement)?;
    Ok(Some(InstalledUpdate {
        version: latest.to_string(),
        path: target,
    }))
}

fn agent() -> Result<ureq::Agent, UpdateError> {
    crate::http::agent().map_err(|message| UpdateError::Network { message })
}

fn fetch_release(agent: &ureq::Agent, kind: InstallKind) -> Result<Release, UpdateError> {
    let bytes = fetch(agent, LATEST_RELEASE_URL, MAX_TEXT_BYTES)?;
    let text = text_response(&bytes)?;
    parse_release(&text, kind)
}

fn fetch(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let mut response = agent
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(network_error)?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => UpdateError::ResponseTooLarge { limit },
            other => network_error(other),
        })
}

fn network_error(error: ureq::Error) -> UpdateError {
    match error {
        ureq::Error::StatusCode(status) => UpdateError::Response {
            message: format!("the release server answered with HTTP {status}"),
        },
        other => UpdateError::Network {
            message: other.to_string(),
        },
    }
}

fn text_response(bytes: &[u8]) -> Result<String, UpdateError> {
    String::from_utf8(bytes.to_vec()).map_err(|error| UpdateError::Response {
        message: format!("the response is not UTF-8: {error}"),
    })
}

#[derive(Debug, serde::Deserialize)]
struct ReleaseBody {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<AssetBody>,
}

#[derive(Debug, serde::Deserialize)]
struct AssetBody {
    name: String,
    browser_download_url: String,
}

fn parse_release(json: &str, kind: InstallKind) -> Result<Release, UpdateError> {
    let body: ReleaseBody = serde_json::from_str(json).map_err(|error| UpdateError::Response {
        message: format!("could not parse the release document: {error}"),
    })?;
    let version = parse_version(&body.tag_name)?.to_string();
    let asset_name = asset_name(&version, kind);
    let checksum_name = format!("{asset_name}.sha256");
    let asset = find_asset(&body.assets, &asset_name)?;
    let checksum = find_asset(&body.assets, &checksum_name)?;
    Ok(Release {
        version,
        notes: body.body,
        asset_url: asset.browser_download_url.clone(),
        checksum_url: checksum.browser_download_url.clone(),
    })
}

fn find_asset<'a>(assets: &'a [AssetBody], name: &str) -> Result<&'a AssetBody, UpdateError> {
    assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| UpdateError::MissingAsset {
            name: name.to_owned(),
        })
}

fn asset_name(version: &str, kind: InstallKind) -> String {
    let extension = match kind {
        InstallKind::Tarball => ".tar.gz",
        InstallKind::AppImage => ".AppImage",
    };
    format!("painit-{version}-linux-x86_64{extension}")
}

const fn ensure_supported_platform() -> Result<(), UpdateError> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Ok(())
    } else {
        Err(UpdateError::UnsupportedPlatform)
    }
}

fn parse_version(text: &str) -> Result<Version, UpdateError> {
    let trimmed = text.trim();
    let trimmed = trimmed.strip_prefix('v').unwrap_or(trimmed);
    Version::parse(trimmed).map_err(|error| UpdateError::Response {
        message: format!("`{text}` is not a semantic version: {error}"),
    })
}

fn parse_checksum(text: &str) -> Result<[u8; 32], UpdateError> {
    let Some(token) = text.split_whitespace().next() else {
        return Err(UpdateError::Response {
            message: "the checksum file is empty".to_owned(),
        });
    };
    let raw = token.as_bytes();
    if raw.len() != 64 {
        return Err(UpdateError::Response {
            message: format!("`{token}` is not a SHA-256 digest"),
        });
    }
    let (pairs, _) = raw.as_chunks::<2>();
    let mut digest = [0u8; 32];
    for (slot, pair) in digest.iter_mut().zip(pairs) {
        let pair = std::str::from_utf8(pair).map_err(|error| UpdateError::Response {
            message: format!("`{token}` is not hexadecimal: {error}"),
        })?;
        *slot = u8::from_str_radix(pair, 16).map_err(|error| UpdateError::Response {
            message: format!("`{token}` is not hexadecimal: {error}"),
        })?;
    }
    Ok(digest)
}

fn verify_checksum(bytes: &[u8], expected: &[u8; 32]) -> Result<(), UpdateError> {
    let actual: [u8; 32] = Sha256::digest(bytes).into();
    if &actual == expected {
        Ok(())
    } else {
        Err(UpdateError::ChecksumMismatch {
            expected: hex_digest(expected),
            actual: hex_digest(&actual),
        })
    }
}

fn hex_digest(digest: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
}

fn extract_binary(archive: &[u8]) -> Result<Vec<u8>, UpdateError> {
    let decoder = GzDecoder::new(archive);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|error| UpdateError::Archive {
        message: error.to_string(),
    })?;
    for entry in entries {
        let mut entry = entry.map_err(|error| UpdateError::Archive {
            message: error.to_string(),
        })?;
        let path = entry.path().map_err(|error| UpdateError::Archive {
            message: error.to_string(),
        })?;
        if !path.ends_with("bin/painit") {
            continue;
        }
        if entry.size() > MAX_BINARY_BYTES {
            return Err(UpdateError::ResponseTooLarge {
                limit: MAX_BINARY_BYTES,
            });
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| UpdateError::Archive {
                message: error.to_string(),
            })?;
        return Ok(bytes);
    }
    Err(UpdateError::Archive {
        message: "the update archive has no bin/painit".to_owned(),
    })
}

fn replace_executable(target: &Path, bytes: &[u8]) -> Result<(), UpdateError> {
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| UpdateError::Install {
            context: "locate the installation directory",
            path: target.to_path_buf(),
            message: "the target has no parent directory".to_owned(),
        })?;
    let mut temp = tempfile::Builder::new()
        .prefix(".painit-update-")
        .tempfile_in(parent)
        .map_err(|error| install_error("create a temporary update file", parent, &error))?;
    temp.write_all(bytes)
        .map_err(|error| install_error("write the update", target, &error))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| install_error("flush the update", target, &error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o755))
            .map_err(|error| install_error("make the update executable", target, &error))?;
    }
    temp.persist(target)
        .map_err(|error| install_error("replace the executable", target, &error.error))?;
    Ok(())
}

fn install_error(context: &'static str, path: &Path, error: &std::io::Error) -> UpdateError {
    UpdateError::Install {
        context,
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use sha2::Digest as _;

    #[cfg(unix)]
    use super::replace_executable;
    use super::{
        InstallKind, UpdateError, extract_binary, parse_checksum, parse_release, parse_version,
        replaced_executable_path, running_appimage, verify_checksum,
    };

    fn release_json(tag: &str) -> String {
        let version = tag.strip_prefix('v').unwrap_or(tag);
        format!(
            r#"{{
  "tag_name": "{tag}",
  "body": "Faster startup and new Bases filters.",
  "assets": [
    {{
      "name": "painit-{version}-linux-x86_64.tar.gz",
      "browser_download_url": "https://github.com/DamavoiZ/painit/releases/download/{tag}/painit-{version}-linux-x86_64.tar.gz"
    }},
    {{
      "name": "painit-{version}-linux-x86_64.tar.gz.sha256",
      "browser_download_url": "https://github.com/DamavoiZ/painit/releases/download/{tag}/painit-{version}-linux-x86_64.tar.gz.sha256"
    }},
    {{
      "name": "painit-{version}-linux-x86_64.AppImage",
      "browser_download_url": "https://github.com/DamavoiZ/painit/releases/download/{tag}/painit-{version}-linux-x86_64.AppImage"
    }},
    {{
      "name": "painit-{version}-linux-x86_64.AppImage.sha256",
      "browser_download_url": "https://github.com/DamavoiZ/painit/releases/download/{tag}/painit-{version}-linux-x86_64.AppImage.sha256"
    }}
  ]
}}"#
        )
    }

    #[test]
    fn the_size_limit_error_names_the_limit_in_mib() {
        let error = UpdateError::ResponseTooLarge {
            limit: 256 * 1024 * 1024,
        };
        assert_eq!(
            error.to_string(),
            "the release server sent more than 256 MiB"
        );
    }

    #[test]
    fn versions_compare_without_the_release_prefix() {
        let current = parse_version("0.12.0").expect("current version");
        let latest = parse_version("v0.13.0").expect("latest version");
        assert!(latest > current);
        assert_eq!(parse_version("0.12.0").expect("version"), current);
        assert!(matches!(
            parse_version("beta"),
            Err(UpdateError::Response { .. })
        ));
    }

    #[test]
    fn parses_the_tarball_assets_of_the_latest_release() {
        let release =
            parse_release(&release_json("v0.13.0"), InstallKind::Tarball).expect("release");
        assert_eq!(release.version, "0.13.0");
        assert_eq!(release.notes, "Faster startup and new Bases filters.");
        assert_eq!(
            release.asset_url,
            "https://github.com/DamavoiZ/painit/releases/download/v0.13.0/painit-0.13.0-linux-x86_64.tar.gz"
        );
        assert_eq!(
            release.checksum_url,
            "https://github.com/DamavoiZ/painit/releases/download/v0.13.0/painit-0.13.0-linux-x86_64.tar.gz.sha256"
        );
    }

    #[test]
    fn parses_the_appimage_assets_of_the_latest_release() {
        let release =
            parse_release(&release_json("v0.13.0"), InstallKind::AppImage).expect("release");
        assert_eq!(
            release.asset_url,
            "https://github.com/DamavoiZ/painit/releases/download/v0.13.0/painit-0.13.0-linux-x86_64.AppImage"
        );
        assert_eq!(
            release.checksum_url,
            "https://github.com/DamavoiZ/painit/releases/download/v0.13.0/painit-0.13.0-linux-x86_64.AppImage.sha256"
        );
    }

    #[test]
    fn missing_release_assets_and_broken_json_are_reported() {
        let missing = parse_release(
            r#"{"tag_name":"v0.13.0","assets":[]}"#,
            InstallKind::Tarball,
        )
        .expect_err("missing asset");
        assert!(matches!(missing, UpdateError::MissingAsset { .. }));
        let broken = parse_release("not json", InstallKind::Tarball).expect_err("broken json");
        assert!(matches!(broken, UpdateError::Response { .. }));
    }

    #[test]
    fn parses_sha256sum_output_and_rejects_malformed_digests() {
        let digest = parse_checksum(
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  painit.tar.gz\n",
        )
        .expect("checksum");
        assert_eq!(
            hex(&digest),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(matches!(
            parse_checksum(""),
            Err(UpdateError::Response { .. })
        ));
        assert!(matches!(
            parse_checksum("abc"),
            Err(UpdateError::Response { .. })
        ));
        assert!(matches!(
            parse_checksum(
                "zz7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  painit.tar.gz"
            ),
            Err(UpdateError::Response { .. })
        ));
    }

    #[test]
    fn verifies_the_downloaded_bytes_against_the_checksum() {
        let payload = b"release archive bytes";
        let digest: [u8; 32] = sha2::Sha256::digest(payload).into();
        let expected =
            parse_checksum(&format!("{}  painit.tar.gz\n", hex(&digest))).expect("checksum line");
        assert_eq!(expected, digest);
        assert!(verify_checksum(payload, &expected).is_ok());
        let mismatch = verify_checksum(b"tampered", &expected).expect_err("mismatch");
        assert!(matches!(mismatch, UpdateError::ChecksumMismatch { .. }));
    }

    fn hex(digest: &[u8]) -> String {
        super::hex_digest(digest)
    }

    fn tar_gz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (path, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, path, *bytes)
                .expect("append archive entry");
        }
        builder
            .into_inner()
            .expect("finish tar")
            .finish()
            .expect("finish gzip")
    }

    #[test]
    fn extracts_only_the_binary_from_the_release_archive() {
        let archive = tar_gz(&[
            (
                "painit-0.13.0-linux-x86_64/share/licenses/painit/LICENSE",
                b"license",
            ),
            ("painit-0.13.0-linux-x86_64/bin/painit", b"new binary"),
        ]);
        assert_eq!(extract_binary(&archive).expect("binary"), b"new binary");
    }

    #[test]
    fn an_archive_without_a_binary_is_rejected() {
        let archive = tar_gz(&[("painit-0.13.0-linux-x86_64/README", b"readme")]);
        let error = extract_binary(&archive).expect_err("missing binary");
        assert!(matches!(error, UpdateError::Archive { .. }));
    }

    #[test]
    fn an_inherited_appimage_variable_is_ignored() {
        let workspace = tempfile::TempDir::new().expect("tempdir");
        let image = workspace.path().join("Editor.AppImage");
        let mount = workspace.path().join("mount");
        let own = mount.join("usr/bin/painit");
        let elsewhere = workspace.path().join("painit");
        std::fs::create_dir_all(mount.join("usr/bin")).expect("mount");
        for file in [&image, &own, &elsewhere] {
            std::fs::write(file, b"binary").expect("write file");
        }
        assert_eq!(running_appimage(image.clone(), &mount, &elsewhere), None);
        assert_eq!(running_appimage(image.clone(), &mount, &own), Some(image));
        let missing = workspace.path().join("Missing.AppImage");
        assert_eq!(running_appimage(missing, &mount, &own), None);
    }

    #[test]
    fn a_replaced_executable_resolves_to_the_new_file() {
        let workspace = tempfile::TempDir::new().expect("tempdir");
        let target = workspace.path().join("painit");
        std::fs::write(&target, b"new binary").expect("write binary");
        let reported = workspace.path().join("painit (deleted)");
        assert_eq!(replaced_executable_path(reported), target);
        assert_eq!(replaced_executable_path(target.clone()), target);
    }

    #[cfg(unix)]
    #[test]
    fn replaces_the_executable_atomically_and_makes_it_executable() {
        use std::os::unix::fs::PermissionsExt as _;

        let workspace = tempfile::TempDir::new().expect("tempdir");
        let target = workspace.path().join("painit");
        std::fs::write(&target, b"old binary").expect("write old binary");
        replace_executable(&target, b"new binary").expect("replace executable");
        assert_eq!(std::fs::read(&target).expect("read binary"), b"new binary");
        let mode = std::fs::metadata(&target)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        let leftovers: Vec<_> = std::fs::read_dir(workspace.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["painit".to_owned()]);
    }
}
