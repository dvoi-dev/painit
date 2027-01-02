//! Per-vault keychain storage.
//!
//! Secrets are never written into the vault, because the vault is what gets
//! synced and shared. The keychain of a vault lives in the application
//! configuration directory under `keychains/`, in a file named after a digest
//! of the canonical vault path, and is readable only by the current user on
//! Unix. The document is small and replaced atomically, so a crash during a
//! save never leaves a half-written keychain.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use painit_core::ContentDigest;
use painit_core::keychain::{Keychain, MAX_SECRET_VALUE_BYTES};

use crate::error::PlatformError;

/// Directory under the application configuration directory that holds keychains.
pub const KEYCHAIN_DIRECTORY: &str = "keychains";

/// Largest keychain document read from disk. The limit keeps a corrupt or
/// planted file from exhausting memory; the core model bounds each secret.
const MAX_KEYCHAIN_BYTES: u64 = 4 * 1024 * 1024;

/// Returns the configuration-directory path of the keychain for `vault_root`.
#[must_use]
pub fn keychain_file_path(config_dir: &Path, vault_root: &Path) -> PathBuf {
    let canonical = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
    let digest = ContentDigest::of(canonical.to_string_lossy().as_bytes());
    config_dir
        .join(KEYCHAIN_DIRECTORY)
        .join(format!("{}.json", digest.to_hex()))
}

/// Reads the keychain of `vault_root`, or an empty keychain when none was
/// saved yet.
///
/// # Errors
///
/// Returns [`PlatformError::Keychain`] when the file cannot be read, is too
/// large, or is not valid JSON.
pub fn load_keychain(config_dir: &Path, vault_root: &Path) -> Result<Keychain, PlatformError> {
    let path = keychain_file_path(config_dir, vault_root);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Keychain::default());
        }
        Err(error) => return Err(PlatformError::io("read keychain metadata", &error)),
    };
    if metadata.len() > MAX_KEYCHAIN_BYTES {
        return Err(PlatformError::Keychain {
            message: format!("keychain `{}` is too large", path.display()),
        });
    }
    let text =
        fs::read_to_string(&path).map_err(|error| PlatformError::io("read keychain", &error))?;
    let keychain: Keychain =
        serde_json::from_str(&text).map_err(|error| PlatformError::Keychain {
            message: format!("keychain `{}` is not valid JSON: {error}", path.display()),
        })?;
    if let Some(entry) = keychain
        .secrets
        .iter()
        .find(|entry| entry.value.len() > MAX_SECRET_VALUE_BYTES)
    {
        return Err(PlatformError::Keychain {
            message: format!(
                "keychain `{}` holds an oversized value for `{}`",
                path.display(),
                entry.name
            ),
        });
    }
    Ok(keychain)
}

/// Writes the keychain of `vault_root` whole, replacing any previous document.
///
/// # Errors
///
/// Returns [`PlatformError::Keychain`] when the document cannot be rendered and
/// [`PlatformError::Io`] when the directory or file cannot be written.
pub fn save_keychain(
    config_dir: &Path,
    vault_root: &Path,
    keychain: &Keychain,
) -> Result<(), PlatformError> {
    if let Some(entry) = keychain
        .secrets
        .iter()
        .find(|entry| entry.value.len() > MAX_SECRET_VALUE_BYTES)
    {
        return Err(PlatformError::Keychain {
            message: format!("secret `{}` is too large", entry.name),
        });
    }
    let rendered =
        serde_json::to_string_pretty(keychain).map_err(|error| PlatformError::Keychain {
            message: format!("could not render keychain: {error}"),
        })?;
    let path = keychain_file_path(config_dir, vault_root);
    // An existing document that cannot be read must not be replaced by the
    // caller's partial in-memory copy; the load error explains why.
    if path.exists() {
        load_keychain(config_dir, vault_root)?;
    }
    let Some(parent) = path.parent() else {
        return Err(PlatformError::Keychain {
            message: format!("keychain path `{}` has no parent", path.display()),
        });
    };
    fs::create_dir_all(parent)
        .map_err(|error| PlatformError::io("create keychain directory", &error))?;
    restrict_directory(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| PlatformError::io("create temporary keychain", &error))?;
    temporary
        .write_all(rendered.as_bytes())
        .map_err(|error| PlatformError::io("write keychain", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush keychain", &error))?;
    restrict_file_permissions(temporary.path())?;
    temporary
        .persist(&path)
        .map_err(|error| PlatformError::io("replace keychain", &error.error))?;
    Ok(())
}

#[cfg(unix)]
fn restrict_file_permissions(path: &Path) -> Result<(), PlatformError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| PlatformError::io("restrict keychain permissions", &error))
}

#[cfg(not(unix))]
#[allow(
    clippy::missing_const_for_fn,
    clippy::unnecessary_wraps,
    reason = "keeps the Unix signature; Windows inherits the file's default permissions"
)]
fn restrict_file_permissions(_path: &Path) -> Result<(), PlatformError> {
    Ok(())
}

#[cfg(unix)]
fn restrict_directory(path: &Path) -> Result<(), PlatformError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| PlatformError::io("restrict keychain directory permissions", &error))
}

#[cfg(not(unix))]
#[allow(
    clippy::missing_const_for_fn,
    clippy::unnecessary_wraps,
    reason = "keeps the Unix signature; Windows inherits the directory's default permissions"
)]
fn restrict_directory(_path: &Path) -> Result<(), PlatformError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::{KEYCHAIN_DIRECTORY, keychain_file_path, load_keychain, save_keychain};
    use painit_core::keychain::Keychain;

    fn vault() -> (TempDir, TempDir) {
        let config = TempDir::new().expect("config directory");
        let workspace = TempDir::new().expect("workspace");
        (config, workspace)
    }

    #[test]
    fn absent_keychain_is_empty() {
        let (config, workspace) = vault();
        let keychain = load_keychain(config.path(), workspace.path()).expect("load keychain");
        assert!(keychain.is_empty());
    }

    #[test]
    fn secrets_round_trip_and_stay_outside_the_vault() {
        let (config, workspace) = vault();
        let mut keychain = Keychain::new();
        keychain.set("API key", "sk-test").expect("valid secret");
        save_keychain(config.path(), workspace.path(), &keychain).expect("save keychain");

        let loaded = load_keychain(config.path(), workspace.path()).expect("load keychain");
        assert_eq!(loaded.get("API key"), Some("sk-test"));
        let path = keychain_file_path(config.path(), workspace.path());
        assert!(path.starts_with(config.path().join(KEYCHAIN_DIRECTORY)));
        assert!(
            !path.starts_with(workspace.path()),
            "the keychain must never live inside the vault"
        );
        let entries: Vec<_> = fs::read_dir(workspace.path())
            .expect("read workspace")
            .collect();
        assert!(entries.is_empty(), "saving must not write into the vault");
    }

    #[test]
    fn saving_refuses_to_replace_an_unreadable_document() {
        let (config, workspace) = vault();
        let path = keychain_file_path(config.path(), workspace.path());
        fs::create_dir_all(path.parent().expect("keychain parent")).expect("create directory");
        fs::write(&path, "{").expect("write damaged keychain");
        let mut keychain = Keychain::new();
        keychain.set("API key", "sk-test").expect("valid secret");
        assert!(save_keychain(config.path(), workspace.path(), &keychain).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read keychain"), "{");
    }

    #[test]
    fn saving_replaces_the_previous_document() {
        let (config, workspace) = vault();
        let mut keychain = Keychain::new();
        keychain.set("first", "1").expect("valid secret");
        keychain.set("second", "2").expect("valid secret");
        save_keychain(config.path(), workspace.path(), &keychain).expect("save keychain");
        assert!(keychain.remove("first"));
        save_keychain(config.path(), workspace.path(), &keychain).expect("save keychain");

        let loaded = load_keychain(config.path(), workspace.path()).expect("load keychain");
        assert_eq!(loaded.get("first"), None);
        assert_eq!(loaded.get("second"), Some("2"));
    }

    #[test]
    fn each_vault_keeps_its_own_keychain() {
        let (config, first) = vault();
        let second = TempDir::new().expect("second workspace");
        let mut keychain = Keychain::new();
        keychain.set("Token", "first-vault").expect("valid secret");
        save_keychain(config.path(), first.path(), &keychain).expect("save keychain");

        let loaded = load_keychain(config.path(), second.path()).expect("load keychain");
        assert!(loaded.is_empty());
    }

    #[test]
    fn a_corrupt_document_is_reported() {
        let (config, workspace) = vault();
        let path = keychain_file_path(config.path(), workspace.path());
        fs::create_dir_all(path.parent().expect("parent")).expect("create directory");
        fs::write(&path, "{not json").expect("write corrupt keychain");
        let error = load_keychain(config.path(), workspace.path()).expect_err("corrupt keychain");
        assert!(matches!(
            error,
            crate::error::PlatformError::Keychain { .. }
        ));
    }

    #[test]
    fn an_oversized_value_is_rejected_on_save() {
        let (config, workspace) = vault();
        let mut keychain = Keychain::new();
        let oversized = "v".repeat(painit_core::keychain::MAX_SECRET_VALUE_BYTES + 1);
        keychain.set("name", &oversized).expect_err("too large");
        keychain.secrets.push(painit_core::keychain::SecretEntry {
            name: "name".to_owned(),
            value: oversized,
        });
        let error =
            save_keychain(config.path(), workspace.path(), &keychain).expect_err("too large");
        assert!(matches!(
            error,
            crate::error::PlatformError::Keychain { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_keychain_file_is_private() {
        use std::os::unix::fs::PermissionsExt as _;

        fn _assert_path(_: &Path) {}

        let (config, workspace) = vault();
        let mut keychain = Keychain::new();
        keychain.set("Token", "t").expect("valid secret");
        save_keychain(config.path(), workspace.path(), &keychain).expect("save keychain");
        let path = keychain_file_path(config.path(), workspace.path());
        let mode = fs::metadata(&path)
            .expect("keychain metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
