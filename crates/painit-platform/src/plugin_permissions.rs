//! Which Wasm plugins the user allowed, kept outside every vault (ADR-0011).
//!
//! A vault can carry plugins and list them as enabled. That list is only a
//! wish: a plugin runs when this file, in the application data directory,
//! holds a permission for exactly its files and capabilities.

use std::fs;
use std::path::Path;

use painit_core::{CapabilitySet, ContentDigest, PluginId};
use serde::{Deserialize, Serialize};

use crate::error::PlatformError;
use crate::vault_config::write_atomic;

/// File in the application data directory that holds the permissions.
pub const PLUGIN_PERMISSIONS_FILE: &str = "plugin-permissions.json";

/// The user's consent to run one version of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermission {
    /// Plugin identifier.
    pub plugin: PluginId,
    /// Digest of the plugin's manifest and entry file.
    pub digest: ContentDigest,
    /// Capabilities the user agreed to.
    pub capabilities: CapabilitySet,
}

/// Every permission the user gave on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermissions {
    permissions: Vec<PluginPermission>,
}

impl PluginPermissions {
    /// Returns whether the user allowed exactly `wanted`.
    #[must_use]
    pub fn allow(&self, wanted: &PluginPermission) -> bool {
        self.permissions.contains(wanted)
    }
}

/// Loads the permissions, which are empty when none were given yet.
///
/// # Errors
///
/// Returns [`PlatformError::Io`] when the file cannot be read and
/// [`PlatformError::Config`] when it is not valid. No plugin is allowed then.
pub fn load_plugin_permissions(data_dir: &Path) -> Result<PluginPermissions, PlatformError> {
    let path = data_dir.join(PLUGIN_PERMISSIONS_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PluginPermissions::default());
        }
        Err(error) => return Err(PlatformError::io("read plugin permissions", &error)),
    };
    serde_json::from_str(&text).map_err(|error| PlatformError::Config {
        message: format!("{}: {error}", path.display()),
    })
}

/// Records `permission` for later starts.
///
/// # Errors
///
/// Returns the errors of [`load_plugin_permissions`], so that a damaged file is
/// not overwritten, and [`PlatformError::Io`] when the file cannot be written.
pub fn save_plugin_permission(
    data_dir: &Path,
    permission: PluginPermission,
) -> Result<(), PlatformError> {
    let mut permissions = load_plugin_permissions(data_dir)?;
    if permissions.allow(&permission) {
        return Ok(());
    }
    permissions.permissions.push(permission);
    let rendered =
        serde_json::to_string_pretty(&permissions).map_err(|error| PlatformError::Config {
            message: error.to_string(),
        })?;
    fs::create_dir_all(data_dir)
        .map_err(|error| PlatformError::io("create application data directory", &error))?;
    write_atomic(&data_dir.join(PLUGIN_PERMISSIONS_FILE), &rendered)
}

#[cfg(test)]
mod tests {
    use painit_core::{Capability, CapabilitySet, ContentDigest, PluginId};

    use super::{
        PLUGIN_PERMISSIONS_FILE, PluginPermission, load_plugin_permissions, save_plugin_permission,
    };

    #[test]
    fn a_permission_covers_one_version_with_its_capabilities() {
        let data = tempfile::tempdir().expect("data directory");
        let data = data.path().join("painit");
        let allowed = PluginPermission {
            plugin: PluginId::new("com.example.a").expect("plugin id"),
            digest: ContentDigest::of(b"one"),
            capabilities: CapabilitySet::new([Capability::VaultRead]),
        };
        assert!(
            !load_plugin_permissions(&data)
                .expect("no file yet")
                .allow(&allowed)
        );
        save_plugin_permission(&data, allowed.clone()).expect("save");
        save_plugin_permission(&data, allowed.clone()).expect("save again");

        let permissions = load_plugin_permissions(&data).expect("load");
        assert_eq!(permissions.permissions.len(), 1);
        assert!(permissions.allow(&allowed));
        let mut other = allowed.clone();
        other.plugin = PluginId::new("com.example.b").expect("plugin id");
        assert!(!permissions.allow(&other));
        let mut changed = allowed.clone();
        changed.digest = ContentDigest::of(b"two");
        assert!(!permissions.allow(&changed));
        let mut greedy = allowed;
        greedy.capabilities.grant(Capability::VaultWrite);
        assert!(!permissions.allow(&greedy));
    }

    #[test]
    fn a_damaged_file_allows_nothing_and_is_kept() {
        let data = tempfile::tempdir().expect("data directory");
        let file = data.path().join(PLUGIN_PERMISSIONS_FILE);
        std::fs::write(&file, "{").expect("write");
        assert!(load_plugin_permissions(data.path()).is_err());
        let permission = PluginPermission {
            plugin: PluginId::new("com.example.a").expect("plugin id"),
            digest: ContentDigest::of(b"one"),
            capabilities: CapabilitySet::default(),
        };
        assert!(save_plugin_permission(data.path(), permission).is_err());
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "{");
    }
}
