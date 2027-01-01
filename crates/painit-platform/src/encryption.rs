//! Client-side note encryption using the age v1 format.
//!
//! Encrypting a note writes its ciphertext to `<note>.md.age` atomically and
//! removes the plaintext file, so only ciphertext stays in the vault and ends
//! up in Git. The vault's X25519 identity (`AGE-SECRET-KEY-1...`) lives in the
//! application configuration directory, never inside the vault. Its file is
//! named after the vault path it was created for, and the vault records the
//! public recipient, so the key is found again after the vault moves. An
//! existing key file is never overwritten. Ciphertexts are standard age files, so the `age`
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

/// Vault-relative file that records the public `age1...` recipient in use.
const RECIPIENT_FILE: &str = ".painit/encryption-recipient";

/// Extension of the key files in [`KEY_DIRECTORY`].
const KEY_EXTENSION: &str = "agekey";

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

/// Returns the configuration-directory path at which a new key for `vault_root`
/// is created. A moved vault keeps using the key file of its old path.
#[must_use]
pub fn key_file_path(config_dir: &Path, vault_root: &Path) -> PathBuf {
    let canonical = fs::canonicalize(vault_root).unwrap_or_else(|_| vault_root.to_path_buf());
    let digest = ContentDigest::of(canonical.to_string_lossy().as_bytes());
    config_dir
        .join(KEY_DIRECTORY)
        .join(format!("{}.agekey", digest.to_hex()))
}

/// Returns the public `age1...` recipient for the vault, creating its key when
/// no key exists yet and no encrypted note depends on a missing one.
///
/// # Errors
///
/// Returns [`PlatformError::Encryption`] when the key cannot be read, created,
/// or parsed, and [`PlatformError::Io`] when it cannot be written.
pub fn vault_recipient(config_dir: &Path, vault_root: &Path) -> Result<String, PlatformError> {
    let layout = VaultLayout::new(vault_root)?;
    let identity = encryption_identity(config_dir, &layout)?;
    Ok(identity.to_public().to_string())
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
    let identity = encryption_identity(config_dir, &layout)?;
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
    let keys = LocalKeys::load(config_dir, layout.root())?;
    decrypt_note_with_keys(&layout, &keys, relative)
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
    let scope = folder_scope(layout.root(), &directory);
    let identity = encryption_identity(config_dir, &layout)?;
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
    crate::recovery::clear_snapshots_matching(layout.root(), |path| {
        has_suffix(path, ".md") && path_in_scope(path, scope.as_deref())
    })?;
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
    let scope = folder_scope(layout.root(), &directory);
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
    let keys = LocalKeys::load(config_dir, layout.root())?;
    let mut restored = Vec::new();
    for path in candidates {
        restored.push(decrypt_note_with_keys(&layout, &keys, &path)?);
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
    encrypted_notes(&VaultLayout::new(vault_root)?)
}

fn encrypted_notes(layout: &VaultLayout) -> Result<Vec<String>, PlatformError> {
    let mut files = collect_files(layout, layout.root(), ".md.age")?;
    files.extend(collect_trash_files(layout, ".md.age")?);
    files.sort();
    files.dedup();
    Ok(files)
}

/// The identities available on this machine.
struct LocalKeys {
    /// The key file named after the current vault path.
    own_path: PathBuf,
    own: Option<Identity>,
    /// Keys named after other paths, among them this vault's before a move.
    others: Vec<Identity>,
}

impl LocalKeys {
    fn load(config_dir: &Path, root: &Path) -> Result<Self, PlatformError> {
        let own_path = key_file_path(config_dir, root);
        // A damaged key of this vault is an error, never a reason to replace it.
        let own = if own_path.exists() {
            Some(parse_identity_file(&own_path)?)
        } else {
            None
        };
        let directory = config_dir.join(KEY_DIRECTORY);
        let mut paths = Vec::new();
        match fs::read_dir(&directory) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry
                        .map_err(|error| PlatformError::io("read vault key directory", &error))?
                        .path();
                    if path != own_path && path.extension().is_some_and(|end| end == KEY_EXTENSION)
                    {
                        paths.push(path);
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(PlatformError::io("read vault key directory", &error)),
        }
        paths.sort();
        let others = paths
            .iter()
            .filter_map(|path| match parse_identity_file(path) {
                Ok(identity) => Some(identity),
                Err(error) => {
                    tracing::warn!(%error, "skipping an unreadable encryption key");
                    None
                }
            })
            .collect();
        Ok(Self {
            own_path,
            own,
            others,
        })
    }

    fn all(&self) -> impl Iterator<Item = &Identity> {
        self.own.iter().chain(&self.others)
    }
}

/// Returns the identity to encrypt with and records its recipient in the vault.
///
/// A new key is only created when no encrypted note depends on a missing one.
fn encryption_identity(config_dir: &Path, layout: &VaultLayout) -> Result<Identity, PlatformError> {
    let recipient_path = resolve_file(layout, RECIPIENT_FILE)?;
    let recorded = read_recipient(&recipient_path)?;
    let keys = LocalKeys::load(config_dir, layout.root())?;
    let matching = keys
        .all()
        .find(|key| recorded.as_deref() == Some(key.to_public().to_string().as_str()));
    let identity = match matching {
        Some(identity) => identity.clone(),
        None => unrecorded_identity(layout, &keys, recorded.as_deref())?,
    };
    let recipient = identity.to_public().to_string();
    if recorded.as_deref() != Some(recipient.as_str()) {
        if let Some(parent) = recipient_path.parent() {
            create_dir_all_durable(parent)?;
        }
        write_private(&recipient_path, format!("{recipient}\n").as_bytes())?;
    }
    Ok(identity)
}

/// Picks the identity when no local key matches a recorded recipient.
fn unrecorded_identity(
    layout: &VaultLayout,
    keys: &LocalKeys,
    recorded: Option<&str>,
) -> Result<Identity, PlatformError> {
    let encrypted = encrypted_notes(layout)?;
    if encrypted.is_empty() {
        if let Some(identity) = &keys.own {
            return Ok(identity.clone());
        }
        let identity = generate_identity();
        write_identity_file(&keys.own_path, &identity)?;
        return Ok(identity);
    }
    // Vaults locked before the recipient was recorded: the notes name the key.
    if recorded.is_none() {
        for identity in keys.all() {
            for relative in &encrypted {
                let path = resolve_file(layout, relative)?;
                if ensure_regular_file(&path, relative).is_ok()
                    && fs::read(&path).is_ok_and(|bytes| opens(identity, &bytes))
                {
                    return Ok(identity.clone());
                }
            }
        }
        if let Some(identity) = &keys.own {
            return Ok(identity.clone());
        }
    }
    let wanted = recorded.map_or_else(String::new, |recipient| {
        format!(" for the public key {recipient}")
    });
    Err(PlatformError::Encryption {
        message: format!(
            "no encryption key for this vault{wanted}, but it holds encrypted notes. \
             Copy the key file that locked them into `{}` and try again; \
             a new key was not created",
            keys.own_path.parent().unwrap_or(&keys.own_path).display()
        ),
    })
}

fn read_recipient(path: &Path) -> Result<Option<String>, PlatformError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PlatformError::io("read vault recipient", &error)),
    };
    let line = text.trim();
    let recipient = line
        .parse::<Recipient>()
        .map_err(|error| PlatformError::Encryption {
            message: format!("invalid recipient in `{}`: {error}", path.display()),
        })?;
    Ok(Some(recipient.to_string()))
}

/// Whether `identity` can unwrap the header of the age file in `ciphertext`.
fn opens(identity: &Identity, ciphertext: &[u8]) -> bool {
    age::Decryptor::new(ciphertext).is_ok_and(|decryptor| {
        decryptor
            .decrypt(std::iter::once(identity as &dyn age::Identity))
            .is_ok()
    })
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
    create_dir_all_durable(parent)?;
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
        .persist_noclobber(path)
        .map_err(|error| PlatformError::io("create vault key", &error.error))?;
    sync_directory(parent)?;
    Ok(())
}

/// Creates `directory` and its missing ancestors, flushing each new directory
/// entry to disk so a key file cannot appear before its folder does.
fn create_dir_all_durable(directory: &Path) -> Result<(), PlatformError> {
    let mut missing = Vec::new();
    let mut current = directory.to_path_buf();
    while !current.as_os_str().is_empty() {
        match fs::symlink_metadata(&current) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                missing.push(current.clone());
                let Some(parent) = current.parent() else {
                    break;
                };
                current = parent.to_path_buf();
            }
            Err(error) => return Err(PlatformError::io("inspect vault key directory", &error)),
        }
    }
    fs::create_dir_all(directory)
        .map_err(|error| PlatformError::io("create vault key directory", &error))?;
    for created in &missing {
        if let Some(parent) = created
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            sync_directory(parent)?;
        }
    }
    Ok(())
}

/// Flushes a directory entry so a completed rename survives a crash.
#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), PlatformError> {
    let directory = fs::File::open(path)
        .map_err(|error| PlatformError::io("open directory to flush", &error))?;
    directory
        .sync_all()
        .map_err(|error| PlatformError::io("flush directory", &error))
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "keeps the Unix signature; directory handles cannot be synced the same way on Windows"
)]
fn sync_directory(_path: &Path) -> Result<(), PlatformError> {
    Ok(())
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), PlatformError> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| PlatformError::io("restrict vault key permissions", &error))
}

#[cfg(not(unix))]
#[allow(
    clippy::missing_const_for_fn,
    clippy::unnecessary_wraps,
    reason = "keeps the Unix signature; Windows inherits the file's default permissions"
)]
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
    let source_permissions = fs::metadata(&source)
        .map_err(|error| PlatformError::io("read note permissions", &error))?
        .permissions();
    let plaintext =
        fs::read(&source).map_err(|error| PlatformError::io("read note to encrypt", &error))?;
    let recipient: Recipient = identity.to_public();
    let ciphertext =
        age::encrypt(&recipient, &plaintext).map_err(|error| PlatformError::Encryption {
            message: error.to_string(),
        })?;
    write_new_private(&target, &ciphertext, source_permissions)?;
    if let Err(error) = fs::remove_file(&source) {
        let _cleanup = fs::remove_file(&target);
        return Err(PlatformError::io("remove encrypted plaintext note", &error));
    }
    crate::recovery::clear_snapshots(layout.root(), relative)?;
    if let Some(original) = relative
        .strip_prefix(LOCAL_TRASH_DIRECTORY)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        crate::recovery::clear_snapshots(layout.root(), original)?;
    }
    Ok(target_relative)
}

fn decrypt_note_with_keys(
    layout: &VaultLayout,
    keys: &LocalKeys,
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
    let source_permissions = fs::metadata(&source)
        .map_err(|error| PlatformError::io("read encrypted note permissions", &error))?
        .permissions();
    let ciphertext =
        fs::read(&source).map_err(|error| PlatformError::io("read encrypted note", &error))?;
    if let Err(error) = age::Decryptor::new(ciphertext.as_slice()) {
        return Err(PlatformError::Encryption {
            message: format!("`{relative}` is not a readable age file: {error}"),
        });
    }
    // Each note names its own key, so a vault locked with several still opens.
    let Some(identity) = keys.all().find(|key| opens(key, &ciphertext)) else {
        return Err(PlatformError::Encryption {
            message: format!(
                "no encryption key for this vault opens `{relative}`; copy the key file \
                 that locked it into `{}`",
                keys.own_path.parent().unwrap_or(&keys.own_path).display()
            ),
        });
    };
    let plaintext =
        age::decrypt(identity, &ciphertext).map_err(|error| PlatformError::Encryption {
            message: error.to_string(),
        })?;
    if std::str::from_utf8(&plaintext).is_err() {
        return Err(PlatformError::Encryption {
            message: format!("decrypted `{plain_relative}` is not valid UTF-8 text"),
        });
    }
    write_new_private(&target, &plaintext, source_permissions)?;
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

/// The folder scope relative to the vault root, derived from the resolved
/// directory so spellings like `./Notes` and `Notes//Sub` match trash entries.
fn folder_scope(root: &Path, directory: &Path) -> Option<String> {
    let relative = directory.strip_prefix(root).ok()?;
    let segments: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    (!segments.is_empty()).then(|| segments.join("/"))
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
    write_private_with(path, bytes, None, true)
}

/// Writes a new encrypted or decrypted note without replacing a file that
/// appeared after the caller's existence check, keeping the original mode.
fn write_new_private(
    path: &Path,
    bytes: &[u8],
    permissions: fs::Permissions,
) -> Result<(), PlatformError> {
    write_private_with(path, bytes, Some(permissions), false)
}

fn write_private_with(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
    replace: bool,
) -> Result<(), PlatformError> {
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
    if let Some(permissions) = permissions {
        temporary
            .as_file()
            .set_permissions(permissions)
            .map_err(|error| PlatformError::io("set note permissions", &error))?;
    }
    if replace {
        temporary
            .persist(path)
            .map_err(|error| PlatformError::io("replace encrypted note", &error.error))?;
    } else {
        temporary
            .persist_noclobber(path)
            .map_err(|error| PlatformError::io("create encrypted note", &error.error))?;
    }
    sync_directory(parent)?;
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
        ENCRYPTED_SUFFIX, KEY_DIRECTORY, RECIPIENT_FILE, decrypt_folder, decrypt_note,
        encrypt_folder, encrypt_note, encrypted_path_for, generate_identity, is_encrypted_path,
        key_file_path, list_encrypted_notes, vault_recipient, write_identity_file,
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

    fn key_count(config: &Path) -> usize {
        fs::read_dir(config.join(KEY_DIRECTORY)).map_or(0, Iterator::count)
    }

    /// Renames the vault folder, as a user tidying up would.
    fn moved(workspace: &TempDir) -> (std::path::PathBuf, std::path::PathBuf) {
        let (old, new) = (
            workspace.path().join("Notes"),
            workspace.path().join("notes-moved"),
        );
        fs::rename(&old, &new).expect("move vault");
        (old, new)
    }

    #[test]
    fn a_moved_vault_keeps_its_key_with_or_without_a_recorded_recipient() {
        for recorded in [true, false] {
            let (config, workspace) = vault();
            let old = workspace.path().join("Notes");
            write_note(&old, "One.md", "one\n");
            write_note(&old, "Two.md", "two\n");
            encrypt_note(config.path(), &old, "One.md").expect("encrypt");
            let recipient = vault_recipient(config.path(), &old).expect("recipient");
            if !recorded {
                fs::remove_file(old.join(RECIPIENT_FILE)).expect("legacy vault");
            }
            let (_, new) = moved(&workspace);

            encrypt_note(config.path(), &new, "Two.md").expect("encrypt after move");
            assert_eq!(key_count(config.path()), 1, "no second key: {recorded}");
            assert_eq!(
                fs::read_to_string(new.join(RECIPIENT_FILE)).expect("recipient file"),
                format!("{recipient}\n")
            );
            let restored = decrypt_folder(config.path(), &new, "").expect("decrypt all");
            assert_eq!(restored, ["One.md", "Two.md"]);
        }
    }

    #[test]
    fn no_new_key_is_created_while_notes_need_a_missing_one() {
        for recorded in [true, false] {
            let (config, workspace) = vault();
            write_note(workspace.path(), "Locked.md", "locked\n");
            write_note(workspace.path(), "Open.md", "open\n");
            encrypt_note(config.path(), workspace.path(), "Locked.md").expect("encrypt");
            if !recorded {
                fs::remove_file(workspace.path().join(RECIPIENT_FILE)).expect("legacy vault");
            }

            // Another machine, which has no key yet.
            let other = TempDir::new().expect("other config");
            let errors = [
                encrypt_note(other.path(), workspace.path(), "Open.md").expect_err("note"),
                encrypt_folder(other.path(), workspace.path(), "").expect_err("folder"),
                vault_recipient(other.path(), workspace.path()).expect_err("recipient"),
            ];
            for error in errors {
                assert!(error.to_string().contains("was not created"), "{error}");
            }
            assert_eq!(key_count(other.path()), 0);
            assert!(workspace.path().join("Open.md").is_file());
        }
    }

    #[test]
    fn a_new_key_is_recorded_once_no_note_needs_the_old_one() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Note.md", "text\n");
        let locked = encrypt_note(config.path(), workspace.path(), "Note.md").expect("encrypt");
        decrypt_note(config.path(), workspace.path(), &locked).expect("decrypt");
        let first = fs::read_to_string(workspace.path().join(RECIPIENT_FILE)).expect("first");

        let other = TempDir::new().expect("other config");
        let second = vault_recipient(other.path(), workspace.path()).expect("new key");
        assert_ne!(first.trim(), second);
        let recorded = fs::read_to_string(workspace.path().join(RECIPIENT_FILE)).expect("recorded");
        assert_eq!(recorded, format!("{second}\n"));
        assert!(!recorded.contains("SECRET"));
    }

    #[test]
    fn a_vault_locked_with_two_keys_decrypts_completely() {
        let (config, workspace) = vault();
        let elsewhere = TempDir::new().expect("first location");
        write_note(elsewhere.path(), "First.md", "first\n");
        encrypt_note(config.path(), elsewhere.path(), "First.md").expect("first key");
        write_note(workspace.path(), "Second.md", "second\n");
        encrypt_note(config.path(), workspace.path(), "Second.md").expect("second key");
        fs::rename(
            elsewhere.path().join("First.md.age"),
            workspace.path().join("First.md.age"),
        )
        .expect("merge vaults");

        assert_eq!(key_count(config.path()), 2);
        let restored = decrypt_folder(config.path(), workspace.path(), "").expect("decrypt all");
        assert_eq!(restored, ["First.md", "Second.md"]);
    }

    #[test]
    fn an_existing_key_file_is_never_overwritten() {
        let (config, workspace) = vault();
        let path = key_file_path(config.path(), workspace.path());
        write_note(config.path(), "vault-keys/placeholder", "");
        fs::write(&path, "damaged\n").expect("damaged key");
        write_note(workspace.path(), "Note.md", "text\n");

        let error = encrypt_note(config.path(), workspace.path(), "Note.md").expect_err("refuse");
        assert!(
            error.to_string().contains("invalid encryption key"),
            "{error}"
        );
        write_identity_file(&path, &generate_identity()).expect_err("no clobber");
        assert_eq!(fs::read_to_string(&path).expect("key"), "damaged\n");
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

    #[test]
    fn encrypting_a_folder_clears_snapshots_of_deleted_notes() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Secret.md", "first version\n");
        crate::recovery::save_snapshot(workspace.path(), "Notes/Secret.md", "first version\n", 30)
            .expect("save snapshot");
        let path = painit_core::NotePath::parse("Notes/Secret.md").expect("note path");
        crate::trash::delete_note(
            workspace.path(),
            &path,
            painit_core::settings::TrashOption::Local,
        )
        .expect("delete note");
        assert!(workspace.path().join(".trash/Notes/Secret.md").is_file());

        encrypt_folder(config.path(), workspace.path(), "").expect("encrypt vault");
        assert!(
            crate::recovery::list_snapshots(workspace.path(), "Notes/Secret.md")
                .expect("list snapshots")
                .is_empty(),
            "deleted notes must not keep plaintext snapshots after encryption"
        );
        assert!(
            workspace
                .path()
                .join(".trash/Notes/Secret.md.age")
                .is_file()
        );
    }

    #[test]
    fn encrypting_a_trash_note_clears_snapshots_of_its_original_path() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Secret.md", "first version\n");
        let path = painit_core::NotePath::parse("Notes/Secret.md").expect("note path");
        crate::trash::delete_note(
            workspace.path(),
            &path,
            painit_core::settings::TrashOption::Local,
        )
        .expect("delete note");
        crate::recovery::save_snapshot(workspace.path(), "Notes/Secret.md", "first version\n", 30)
            .expect("save snapshot");

        encrypt_note(config.path(), workspace.path(), ".trash/Notes/Secret.md")
            .expect("encrypt trash note");
        assert!(
            crate::recovery::list_snapshots(workspace.path(), "Notes/Secret.md")
                .expect("list snapshots")
                .is_empty(),
            "encrypting a trashed note must clear its original path's snapshots"
        );
    }

    #[test]
    fn folder_spellings_still_include_trash_notes() {
        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Visible.md", "visible\n");
        write_note(workspace.path(), ".trash/Notes/Deleted.md", "deleted\n");

        let locked = encrypt_folder(config.path(), workspace.path(), "./Notes").expect("encrypt");
        assert_eq!(
            locked,
            vec![
                ".trash/Notes/Deleted.md.age".to_owned(),
                "Notes/Visible.md.age".to_owned()
            ]
        );
        assert!(!workspace.path().join(".trash/Notes/Deleted.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn encrypt_and_decrypt_preserve_note_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let (config, workspace) = vault();
        write_note(workspace.path(), "Notes/Shared.md", "shared\n");
        let plain = workspace.path().join("Notes/Shared.md");
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).expect("mode");

        let locked =
            encrypt_note(config.path(), workspace.path(), "Notes/Shared.md").expect("encrypt note");
        let locked_path = workspace.path().join(&locked);
        assert_eq!(
            fs::metadata(&locked_path)
                .expect("mode")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        decrypt_note(config.path(), workspace.path(), &locked).expect("decrypt note");
        assert_eq!(
            fs::metadata(&plain).expect("mode").permissions().mode() & 0o777,
            0o644
        );
    }

    #[cfg(unix)]
    #[test]
    fn durable_directory_creation_flushes_ancestors_and_reports_missing_paths() {
        let outside = TempDir::new().expect("outside");
        let nested = outside.path().join("a/b/c");
        super::create_dir_all_durable(&nested).expect("create nested directories");
        assert!(nested.is_dir());
        assert!(super::sync_directory(&outside.path().join("missing")).is_err());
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
