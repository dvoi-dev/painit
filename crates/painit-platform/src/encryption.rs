//! Client-side note encryption using the age v1 format.
//!
//! Encrypting a note writes its ciphertext to `<note>.md.age` atomically and
//! removes the plaintext file, so only ciphertext stays in the vault and ends
//! up in Git. The vault's X25519 identity (`AGE-SECRET-KEY-1...`) lives in the
//! application configuration directory, keyed by the canonical vault path and
//! never inside the vault. Ciphertexts are standard age files, so the `age`
//! and `rage` command line tools can decrypt them with the exported key.
//!
#![allow(
    deprecated,
    reason = "age CLI interoperability uses classic X25519 keys; the crate marks their constructors deprecated in favour of post-quantum keys"
)]
//! Locked notes are ordinary non-Markdown attachments from the scanner's point
//! of view, which keeps them out of search, backlinks, and diagnostics.

use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use age::secrecy::ExposeSecret as _;
use age::x25519::{Identity, Recipient};
use painit_core::ContentDigest;

use crate::error::PlatformError;
use crate::fs_vault::{LOCAL_TRASH_DIRECTORY, VaultLayout, is_internal_directory_name};

/// Suffix appended to a note path while it is encrypted.
pub const ENCRYPTED_SUFFIX: &str = ".age";

/// Directory under the application configuration directory that holds vault keys.
pub const KEY_DIRECTORY: &str = "vault-keys";

/// Returns the encrypted path for a plaintext vault-relative note path.
#[must_use]
pub fn encrypted_path_for(relative: &str) -> String {
    format!("{relative}{ENCRYPTED_SUFFIX}")
}

/// Returns whether a vault-relative path names an encrypted note.
#[must_use]
pub fn is_encrypted_path(relative: &str) -> bool {
    has_suffix(relative, ".md.age")
}

/// Whether `name` ends in `suffix`, which is ASCII, in any letter case.
fn has_suffix(name: &str, suffix: &str) -> bool {
    name.len()
        .checked_sub(suffix.len())
        .and_then(|start| name.get(start..))
        .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
}

/// Returns the configuration-directory path of the key for `vault_root`.
#[must_use]
pub fn key_file_path(config_dir: &Path, vault_root: &Path) -> PathBuf {
    let canonical = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
    let digest = ContentDigest::of(canonical.to_string_lossy().as_bytes());
    config_dir
        .join(KEY_DIRECTORY)
        .join(format!("{}.agekey", digest.to_hex()))
}

/// Returns the public `age1...` recipient for the vault, creating its key when
/// no key exists yet.
///
/// # Errors
///
/// Returns [`PlatformError::Encryption`] when the key cannot be read, created,
/// or parsed, and [`PlatformError::Io`] when it cannot be written.
pub fn vault_recipient(config_dir: &Path, vault_root: &Path) -> Result<String, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    Ok(load_or_create_identity(config_dir, layout.root())?
        .to_public()
        .to_string())
}

/// Encrypts one note and removes its plaintext file.
///
/// Returns the vault-relative ciphertext path.
///
/// # Errors
///
/// Returns [`PlatformError::Encryption`] when the source is not a safe regular
/// note, the target already exists, or encryption fails, and
/// [`PlatformError::Io`] when reading or writing fails.
pub fn encrypt_note(
    config_dir: &Path,
    vault_root: &Path,
    relative: &str,
) -> Result<String, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let identity = load_or_create_identity(config_dir, layout.root())?;
    encrypt_note_with_identity(&layout, &identity, relative)
}

/// Decrypts one encrypted note and removes its ciphertext file.
///
/// Returns the restored vault-relative plaintext note path.
///
/// # Errors
///
/// Returns [`PlatformError::Encryption`] when the path is not an encrypted
/// note, the key is missing, the target already exists, or decryption fails,
/// and [`PlatformError::Io`] when reading or writing fails.
pub fn decrypt_note(
    config_dir: &Path,
    vault_root: &Path,
    relative: &str,
) -> Result<String, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let identity = read_identity(config_dir, layout.root())?;
    decrypt_note_with_identity(&layout, &identity, relative)
}

/// Encrypts every Markdown note below `folder` (the whole vault for an empty
/// folder path) and returns the created ciphertext paths in deterministic order.
///
/// Plaintext notes in `<vault>/.trash` are part of the vault for sync safety:
/// they are encrypted too, scoped to the folder (or all of them for the whole
/// vault), so `trashOption: local` cannot leave plaintext behind.
///
/// # Errors
///
/// Returns the first failure encountered; notes encrypted before it stay
/// encrypted, which is safe because each note's own conversion is atomic.
pub fn encrypt_folder(
    config_dir: &Path,
    vault_root: &Path,
    folder: &str,
) -> Result<Vec<String>, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let directory = resolve_folder(&layout, folder)?;
    let scope = folder_scope(folder);
    let identity = load_or_create_identity(config_dir, layout.root())?;
    let mut encrypted = Vec::new();
    let mut candidates = collect_files(&layout, &directory, ".md")?;
    for path in collect_trash_files(&layout, ".md")? {
        if path_in_scope(&path, scope.as_deref()) {
            candidates.push(path);
        }
    }
    candidates.sort();
    candidates.dedup();
    for path in candidates {
        encrypted.push(encrypt_note_with_identity(&layout, &identity, &path)?);
    }
    Ok(encrypted)
}

/// Decrypts every encrypted note below `folder` and returns the restored note
/// paths in deterministic order.
///
/// Encrypted notes in `<vault>/.trash` are included for the folder scope (or
/// all of them for the whole vault), mirroring [`encrypt_folder`].
///
/// # Errors
///
/// Returns the first failure encountered.
pub fn decrypt_folder(
    config_dir: &Path,
    vault_root: &Path,
    folder: &str,
) -> Result<Vec<String>, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let directory = resolve_folder(&layout, folder)?;
    let scope = folder_scope(folder);
    let mut candidates = collect_files(&layout, &directory, ".md.age")?;
    for path in collect_trash_files(&layout, ".md.age")? {
        if path_in_scope(&path, scope.as_deref()) {
            candidates.push(path);
        }
    }
    candidates.sort();
    candidates.dedup();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let identity = read_identity(config_dir, layout.root())?;
    let mut restored = Vec::new();
    for path in candidates {
        restored.push(decrypt_note_with_identity(&layout, &identity, &path)?);
    }
    Ok(restored)
}

/// Lists every encrypted note in the vault, including local-trash entries,
/// sorted by vault-relative path.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the vault cannot be read.
pub fn list_encrypted_notes(vault_root: &Path) -> Result<Vec<String>, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let mut files = collect_files(&layout, layout.root(), ".md.age")?;
    files.extend(collect_trash_files(&layout, ".md.age")?);
    files.sort();
    files.dedup();
    Ok(files)
}

fn load_or_create_identity(config_dir: &Path, root: &Path) -> Result<Identity, PlatformError> {
    let path = key_file_path(config_dir, root);
    if path.is_file() {
        return parse_identity_file(&path);
    }
    let identity = generate_identity();
    write_identity_file(&path, &identity)?;
    Ok(identity)
}

fn read_identity(config_dir: &Path, root: &Path) -> Result<Identity, PlatformError> {
    let path = key_file_path(config_dir, root);
    if !path.is_file() {
        return Err(PlatformError::Encryption {
            message: format!(
                "no encryption key for this vault; expected `{}`",
                path.display()
            ),
        });
    }
    parse_identity_file(&path)
}

fn generate_identity() -> Identity {
    Identity::generate()
}

fn parse_identity_file(path: &Path) -> Result<Identity, PlatformError> {
    let text = fs::read_to_string(path)
        .map_err(|error| PlatformError::io("read vault encryption key", &error))?;
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| PlatformError::Encryption {
            message: format!("encryption key `{}` is empty", path.display()),
        })?;
    line.parse::<Identity>()
        .map_err(|error| PlatformError::Encryption {
            message: format!("invalid encryption key `{}`: {error}", path.display()),
        })
}

fn write_identity_file(path: &Path, identity: &Identity) -> Result<(), PlatformError> {
    let Some(parent) = path.parent() else {
        return Err(PlatformError::Encryption {
            message: format!("key path `{}` has no parent", path.display()),
        });
    };
    fs::create_dir_all(parent)
        .map_err(|error| PlatformError::io("create vault key directory", &error))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| PlatformError::io("create temporary vault key", &error))?;
    temporary
        .write_all(identity.to_string().expose_secret().as_bytes())
        .map_err(|error| PlatformError::io("write vault key", &error))?;
    temporary
        .write_all(b"\n")
        .map_err(|error| PlatformError::io("write vault key", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush vault key", &error))?;
    restrict_permissions(temporary.path())?;
    temporary
        .persist(path)
        .map_err(|error| PlatformError::io("replace vault key", &error.error))?;
    Ok(())
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), PlatformError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| PlatformError::io("restrict vault key permissions", &error))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> Result<(), PlatformError> {
    Ok(())
}

fn encrypt_note_with_identity(
    layout: &VaultLayout,
    identity: &Identity,
    relative: &str,
) -> Result<String, PlatformError> {
    if is_encrypted_path(relative) {
        return Err(PlatformError::Encryption {
            message: format!("`{relative}` is already encrypted"),
        });
    }
    let source = resolve_file(layout, relative)?;
    ensure_regular_file(&source, relative)?;
    let target_relative = encrypted_path_for(relative);
    let target = resolve_file(layout, &target_relative)?;
    if target.exists() {
        return Err(PlatformError::Encryption {
            message: format!("`{target_relative}` already exists"),
        });
    }
    let plaintext =
        fs::read(&source).map_err(|error| PlatformError::io("read note to encrypt", &error))?;
    let recipient: Recipient = identity.to_public();
    let ciphertext =
        age::encrypt(&recipient, &plaintext).map_err(|error| PlatformError::Encryption {
            message: error.to_string(),
        })?;
    write_private(&target, &ciphertext)?;
    if let Err(error) = fs::remove_file(&source) {
        let _cleanup = fs::remove_file(&target);
        return Err(PlatformError::io("remove encrypted plaintext note", &error));
    }
    if let Err(error) = crate::recovery::clear_snapshots(layout.root(), relative) {
        tracing::warn!(
            %error,
            note = relative,
            "could not clear plaintext recovery snapshots after encrypting a note"
        );
    }
    Ok(target_relative)
}

fn decrypt_note_with_identity(
    layout: &VaultLayout,
    identity: &Identity,
    relative: &str,
) -> Result<String, PlatformError> {
    let plain = relative
        .len()
        .checked_sub(ENCRYPTED_SUFFIX.len())
        .filter(|_| has_suffix(relative, ENCRYPTED_SUFFIX))
        .and_then(|end| relative.get(..end));
    let Some(plain_relative) = plain else {
        return Err(PlatformError::Encryption {
            message: format!("`{relative}` is not an encrypted note"),
        });
    };
    let source = resolve_file(layout, relative)?;
    ensure_regular_file(&source, relative)?;
    let target = resolve_file(layout, plain_relative)?;
    if target.exists() {
        return Err(PlatformError::Encryption {
            message: format!("refusing to overwrite existing note `{plain_relative}`"),
        });
    }
    let ciphertext =
        fs::read(&source).map_err(|error| PlatformError::io("read encrypted note", &error))?;
    let plaintext =
        age::decrypt(identity, &ciphertext).map_err(|error| PlatformError::Encryption {
            message: error.to_string(),
        })?;
    if std::str::from_utf8(&plaintext).is_err() {
        return Err(PlatformError::Encryption {
            message: format!("decrypted `{plain_relative}` is not valid UTF-8 text"),
        });
    }
    write_private(&target, &plaintext)?;
    if let Err(error) = fs::remove_file(&source) {
        let _cleanup = fs::remove_file(&target);
        return Err(PlatformError::io("remove decrypted ciphertext", &error));
    }
    Ok(plain_relative.to_owned())
}

fn resolve_folder(layout: &VaultLayout, folder: &str) -> Result<PathBuf, PlatformError> {
    let trimmed = folder.trim().replace('\\', "/");
    let trimmed = trimmed.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(layout.root().to_path_buf());
    }
    if trimmed.split('/').any(is_internal_directory_name) {
        return Err(PlatformError::Encryption {
            message: format!("`{trimmed}` is an internal metadata folder"),
        });
    }
    let path = resolve_file(layout, trimmed)?;
    let metadata =
        fs::metadata(&path).map_err(|error| PlatformError::io("read folder to encrypt", &error))?;
    if !metadata.is_dir() {
        return Err(PlatformError::Encryption {
            message: format!("`{trimmed}` is not a folder"),
        });
    }
    Ok(path)
}

fn folder_scope(folder: &str) -> Option<String> {
    let normalized = folder.trim().replace('\\', "/");
    let trimmed = normalized.trim_matches('/');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn path_in_scope(path: &str, scope: Option<&str>) -> bool {
    let Some(folder) = scope else {
        return true;
    };
    let effective = path
        .strip_prefix(LOCAL_TRASH_DIRECTORY)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path);
    let mut actual_segments = effective.split('/');
    for expected in folder.split('/') {
        let Some(actual) = actual_segments.next() else {
            return false;
        };
        if actual != expected && !is_numbered_folder_name(actual, expected) {
            return false;
        }
    }
    actual_segments.next().is_some()
}

fn is_numbered_folder_name(actual: &str, expected: &str) -> bool {
    actual.strip_prefix(expected).is_some_and(|rest| {
        rest.strip_prefix(' ').is_some_and(|counter| {
            !counter.is_empty() && counter.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

fn collect_trash_files(layout: &VaultLayout, suffix: &str) -> Result<Vec<String>, PlatformError> {
    let trash = layout.root().join(LOCAL_TRASH_DIRECTORY);
    match fs::symlink_metadata(&trash) {
        Ok(metadata) if metadata.file_type().is_dir() => collect_files(layout, &trash, suffix),
        Ok(_) => Ok(Vec::new()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(PlatformError::io("inspect vault trash", &error)),
    }
}

fn resolve_file(layout: &VaultLayout, relative: &str) -> Result<PathBuf, PlatformError> {
    let path = Path::new(relative);
    if relative.is_empty() || path.is_absolute() {
        return Err(PlatformError::Encryption {
            message: format!("invalid vault path `{relative}`"),
        });
    }
    let mut target = layout.root().to_path_buf();
    for component in path.components() {
        match component {
            Component::Normal(part) => target.push(part),
            Component::CurDir => {}
            _ => {
                return Err(PlatformError::Encryption {
                    message: format!("vault path `{relative}` escapes the vault"),
                });
            }
        }
    }
    layout.ensure_inside(&target)?;
    Ok(target)
}

fn ensure_regular_file(path: &Path, relative: &str) -> Result<(), PlatformError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| PlatformError::io("read note metadata", &error))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(PlatformError::Encryption {
            message: format!("`{relative}` is not a regular file"),
        });
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), PlatformError> {
    let Some(parent) = path.parent() else {
        return Err(PlatformError::Encryption {
            message: format!("path `{}` has no parent", path.display()),
        });
    };
    let mut temporary = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| PlatformError::io("create temporary encrypted note", &error))?;
    temporary
        .write_all(bytes)
        .map_err(|error| PlatformError::io("write encrypted note", &error))?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| PlatformError::io("flush encrypted note", &error))?;
    temporary
        .persist(path)
        .map_err(|error| PlatformError::io("replace encrypted note", &error.error))?;
    Ok(())
}

/// Collects files below `directory` whose name ends with `suffix`, sorted by
/// vault-relative path.
fn collect_files(
    layout: &VaultLayout,
    directory: &Path,
    suffix: &str,
) -> Result<Vec<String>, PlatformError> {
    let mut files = Vec::new();
    collect_files_into(layout.root(), directory, suffix, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_files_into(
    root: &Path,
    directory: &Path,
    suffix: &str,
    out: &mut Vec<String>,
) -> Result<(), PlatformError> {
    let entries = fs::read_dir(directory)
        .map_err(|error| PlatformError::io("read folder while encrypting", &error))?;
    for entry in entries {
        let entry = entry
            .map_err(|error| PlatformError::io("read folder entry while encrypting", &error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| PlatformError::io("read entry type while encrypting", &error))?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if file_type.is_dir() {
            if is_internal_directory_name(&name) {
                continue;
            }
            collect_files_into(root, &path, suffix, out)?;
            continue;
        }
        if !file_type.is_file() || !has_suffix(&name, suffix) {
            continue;
        }
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        out.push(relative);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use tempfile::TempDir;

    use super::{
        ENCRYPTED_SUFFIX, decrypt_folder, decrypt_note, encrypt_folder, encrypt_note,
        encrypted_path_for, is_encrypted_path, key_file_path, list_encrypted_notes,
        vault_recipient,
    };

    fn vault() -> (TempDir, TempDir) {
        let config = TempDir::new().expect("config directory");
        let workspace = TempDir::new().expect("workspace");
        (config, workspace)
    }

    fn write_note(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("note parent");
        }
        fs::write(path, content).expect("write note");
    }

    #[test]
    fn encrypt_and_decrypt_round_trip_hides_plaintext() {
        let (config, workspace) = vault();
        write_note(
            workspace.path(),
            "Notes/Secret.md",
            "# Secret\n\nplain text\n",
        );

        let locked =
            encrypt_note(config.path(), workspace.path(), "Notes/Secret.md").expect("encrypt note");
        assert_eq!(locked, encrypted_path_for("Notes/Secret.md"));
        assert!(is_encrypted_path(&locked));
        assert!(!workspace.path().join("Notes/Secret.md").exists());
        let ciphertext = fs::read(workspace.path().join(&locked)).expect("ciphertext");
        assert!(!ciphertext.starts_with(b"# Secret"));
        assert!(
            !String::from_utf8_lossy(&ciphertext).contains("plain text"),
            "ciphertext must not expose note content"
        );
        assert_eq!(
            list_encrypted_notes(workspace.path()).expect("list"),
            vec!["Notes/Secret.md.age".to_owned()]
        );
        assert!(key_file_path(config.path(), workspace.path()).is_file());
        assert!(!workspace.path().join(".painit").join("vault-keys").exists());

        let restored =
            decrypt_note(config.path(), workspace.path(), &locked).expect("decrypt note");
        assert_eq!(restored, "Notes/Secret.md");
        assert!(!workspace.path().join(&locked).exists());
        assert_eq!(
            fs::read_to_string(workspace.path().join("Notes/Secret.md")).expect("plaintext"),
            "# Secret\n\nplain text\n"
        );
        assert_eq!(
            list_encrypted_notes(workspace.path()).expect("list"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn decrypt_fails_without_the_vault_key_and_never_overwrites() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Secret.md", "classified\n");
        let locked =
            encrypt_note(config.path(), workspace.path(), "Secret.md").expect("encrypt note");

        let other_config = TempDir::new().expect("other config");
        let missing_key = decrypt_note(other_config.path(), workspace.path(), &locked)
            .expect_err("no key must refuse");
        assert!(missing_key.to_string().contains("no encryption key"));
        assert!(workspace.path().join(&locked).is_file());

        fs::write(workspace.path().join("Secret.md"), "newer plaintext\n").expect("write note");
        let collision = decrypt_note(config.path(), workspace.path(), &locked)
            .expect_err("must not overwrite existing note");
        assert!(collision.to_string().contains("refusing to overwrite"));
        assert_eq!(
            fs::read_to_string(workspace.path().join("Secret.md")).expect("existing"),
            "newer plaintext\n"
        );
    }

    #[test]
    fn folders_encrypt_and_decrypt_recursively_and_skip_internal_directories() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Private/One.md", "one\n");
        write_note(workspace.path(), "Private/Deep/Two.md", "two\n");
        write_note(workspace.path(), "Public/Three.md", "three\n");
        write_note(workspace.path(), ".git/Four.md", "ignored\n");

        let locked = encrypt_folder(config.path(), workspace.path(), "Private").expect("encrypt");
        assert_eq!(
            locked,
            vec![
                "Private/Deep/Two.md.age".to_owned(),
                "Private/One.md.age".to_owned()
            ]
        );
        assert!(workspace.path().join("Public/Three.md").is_file());
        assert!(workspace.path().join(".git/Four.md").is_file());
        assert!(!workspace.path().join("Private/One.md").exists());

        let restored = decrypt_folder(config.path(), workspace.path(), "Private").expect("decrypt");
        assert_eq!(
            restored,
            vec![
                "Private/Deep/Two.md".to_owned(),
                "Private/One.md".to_owned()
            ]
        );
        assert_eq!(
            fs::read_to_string(workspace.path().join("Private/Deep/Two.md")).expect("two"),
            "two\n"
        );
        assert_eq!(
            list_encrypted_notes(workspace.path()).expect("list"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn local_trash_plaintext_is_encrypted_with_folder_and_whole_vault() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Visible.md", "visible\n");
        write_note(workspace.path(), ".trash/Notes/Deleted.md", "deleted\n");
        write_note(workspace.path(), ".trash/Notes 1/Older.md", "older\n");
        write_note(workspace.path(), ".trash/Other/Elsewhere.md", "elsewhere\n");

        let locked = encrypt_folder(config.path(), workspace.path(), "Notes").expect("encrypt");
        assert_eq!(
            locked,
            vec![
                ".trash/Notes 1/Older.md.age".to_owned(),
                ".trash/Notes/Deleted.md.age".to_owned(),
                "Notes/Visible.md.age".to_owned()
            ]
        );
        assert!(!workspace.path().join(".trash/Notes/Deleted.md").exists());
        assert!(
            !workspace.path().join(".trash/Notes 1/Older.md").exists(),
            "numbered trash folders from the encrypted folder are included"
        );
        assert_eq!(
            fs::read_to_string(workspace.path().join(".trash/Other/Elsewhere.md"))
                .expect("other trash folder stays plaintext"),
            "elsewhere\n"
        );

        let remaining =
            encrypt_folder(config.path(), workspace.path(), "").expect("encrypt whole vault");
        assert_eq!(remaining, vec![".trash/Other/Elsewhere.md.age".to_owned()]);
        assert!(!workspace.path().join(".trash/Other/Elsewhere.md").exists());
        assert_eq!(
            list_encrypted_notes(workspace.path()).expect("list"),
            vec![
                ".trash/Notes 1/Older.md.age".to_owned(),
                ".trash/Notes/Deleted.md.age".to_owned(),
                ".trash/Other/Elsewhere.md.age".to_owned(),
                "Notes/Visible.md.age".to_owned()
            ]
        );

        let restored =
            decrypt_folder(config.path(), workspace.path(), "").expect("decrypt whole vault");
        assert_eq!(
            restored,
            vec![
                ".trash/Notes 1/Older.md".to_owned(),
                ".trash/Notes/Deleted.md".to_owned(),
                ".trash/Other/Elsewhere.md".to_owned(),
                "Notes/Visible.md".to_owned()
            ]
        );
        assert_eq!(
            fs::read_to_string(workspace.path().join(".trash/Notes/Deleted.md"))
                .expect("restored trash note"),
            "deleted\n"
        );
        assert_eq!(
            list_encrypted_notes(workspace.path()).expect("list after decrypt"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn paths_escaping_the_vault_are_rejected() {
        let (config, workspace) = vault();
        let outside = workspace
            .path()
            .parent()
            .expect("parent")
            .join("outside.md");
        fs::write(&outside, "outside").expect("outside note");
        for relative in ["../outside.md", "/etc/passwd", "Notes/../../outside.md"] {
            let error = encrypt_note(config.path(), workspace.path(), relative)
                .expect_err("escape must be rejected");
            assert!(
                error.to_string().contains("escapes") || error.to_string().contains("invalid"),
                "{error}"
            );
        }
        assert!(outside.is_file());
    }

    #[test]
    fn internal_metadata_folders_cannot_be_encrypted() {
        let (config, workspace) = vault();
        write_note(workspace.path(), ".painit/notes.md", "metadata\n");
        let error = encrypt_folder(config.path(), workspace.path(), ".painit")
            .expect_err("internal folders must be refused");
        assert!(error.to_string().contains("internal metadata folder"));
        assert!(workspace.path().join(".painit/notes.md").is_file());
    }

    #[test]
    fn ciphertext_is_a_standard_age_file_for_the_vault_recipient() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Note.md", "hello age\n");
        let locked = encrypt_note(config.path(), workspace.path(), "Note.md").expect("encrypt");
        let bytes = fs::read(workspace.path().join(&locked)).expect("ciphertext");
        // age v1 files start with the version line.
        assert!(bytes.starts_with(b"age-encryption.org/v1\n"));
        let recipient = vault_recipient(config.path(), workspace.path()).expect("recipient");
        assert!(recipient.starts_with("age1"));
        assert!(locked.ends_with(ENCRYPTED_SUFFIX));
    }

    #[test]
    fn encrypting_a_note_removes_its_plaintext_recovery_snapshots() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Secret.md", "first version\n");
        crate::recovery::save_snapshot(workspace.path(), "Notes/Secret.md", "first version\n", 30)
            .expect("save snapshot");
        assert_ne!(
            crate::recovery::list_snapshots(workspace.path(), "Notes/Secret.md")
                .expect("list snapshots"),
            Vec::new()
        );

        let _locked =
            encrypt_note(config.path(), workspace.path(), "Notes/Secret.md").expect("encrypt");
        assert!(
            crate::recovery::list_snapshots(workspace.path(), "Notes/Secret.md")
                .expect("list snapshots")
                .is_empty(),
            "encrypted notes must not leave plaintext snapshots in .painit/recovery"
        );
    }

    #[cfg(unix)]
    #[test]
    fn key_file_is_private() {
        use std::os::unix::fs::PermissionsExt as _;

        let (config, workspace) = vault();
        write_note(workspace.path(), "Note.md", "hello\n");
        let _ = encrypt_note(config.path(), workspace.path(), "Note.md").expect("encrypt");
        let key = key_file_path(config.path(), workspace.path());
        let mode = fs::metadata(key)
            .expect("key metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
