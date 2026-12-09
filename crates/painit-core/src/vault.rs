//! Vault-level domain models.
//!
//! A [`Vault`] pairs an opaque [`VaultId`] with the OS directory that contains
//! the user's Markdown files. The model deliberately performs no I/O: storage
//! and scanning behavior live behind the traits in [`crate::ports`].

use std::path::{Path, PathBuf};

use crate::error::VaultError;
use crate::note::VaultId;

/// Metadata describing a vault that has been opened by the application.
///
/// The `root` directory is retained so platform adapters can resolve note
/// paths, but domain logic treats it as opaque and never inspects the
/// filesystem directly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vault {
    id: VaultId,
    name: String,
    root: PathBuf,
}

impl Vault {
    /// Creates a vault descriptor.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::EmptyPath`] when `root` is empty.
    pub fn new(id: VaultId, root: impl Into<PathBuf>) -> Result<Self, VaultError> {
        let root = root.into();
        if root.as_os_str().is_empty() {
            return Err(VaultError::EmptyPath);
        }
        let name = root.file_name().map_or_else(
            || "vault".to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        Ok(Self { id, name, root })
    }

    /// Overrides the display name derived from the root directory.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !name.trim().is_empty() {
            self.name = name;
        }
        self
    }

    /// Returns the vault identifier.
    #[must_use]
    pub const fn id(&self) -> &VaultId {
        &self.id
    }

    /// Returns the display name used by the vault switcher.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the vault root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a validated note path against the vault root.
    ///
    /// [`crate::note::NotePath`] guarantees that the input is a logical
    /// relative path without traversal components, drive prefixes, or Windows
    /// alternate data stream separators, so joining cannot lexically escape the
    /// vault root. Operating-system indirection through symlinks is not part of
    /// this domain guarantee; `painit-platform` (`VaultLayout` and `FsVault`)
    /// enforces symlink containment at the filesystem boundary.
    #[must_use]
    pub fn resolve(&self, path: &crate::note::NotePath) -> PathBuf {
        self.root.join(path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::Vault;
    use crate::error::VaultError;
    use crate::note::{NotePath, VaultId};

    #[test]
    fn vault_requires_a_non_empty_root() {
        let id = VaultId::new("primary").expect("id should be valid");
        assert!(matches!(Vault::new(id, ""), Err(VaultError::EmptyPath)));
    }

    #[test]
    fn vault_derives_a_display_name_and_resolves_notes() {
        let id = VaultId::new("primary").expect("id should be valid");
        let vault = Vault::new(id, "/home/user/Notes").expect("vault should be valid");
        assert_eq!(vault.name(), "Notes");

        let path = NotePath::parse("daily/today.md").expect("path should parse");
        assert_eq!(
            vault.resolve(&path),
            std::path::PathBuf::from("/home/user/Notes/daily/today.md")
        );

        let renamed = vault.with_name("Personal");
        assert_eq!(renamed.name(), "Personal");
        let ignored = renamed.with_name("   ");
        assert_eq!(ignored.name(), "Personal");
    }

    #[test]
    fn vault_identifiers_reject_empty_values() {
        assert!(matches!(
            VaultId::new(""),
            Err(VaultError::InvalidVaultId(_))
        ));
        assert!(matches!(
            VaultId::new("line\nbreak"),
            Err(VaultError::InvalidVaultId(_))
        ));
    }
}
