//! Keychain access supplied to WebAssembly plugin imports.
//!
//! The host checks the `secrets:read` capability before it calls a
//! [`PluginSecrets`]. The composition root supplies a platform-backed adapter;
//! tests and standalone hosts use [`MemorySecrets`], which is empty unless a
//! test inserts a secret.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Mutex;

/// Keychain storage visible to the capability-checked plugin imports.
pub trait PluginSecrets: std::fmt::Debug + Send + Sync {
    /// Returns the value of the secret named `name`, or `None` when the user
    /// did not add one. Names match ignoring ASCII case and surrounding
    /// whitespace.
    fn read(&self, name: &str) -> Option<String>;
}

/// In-memory secrets used by tests and hosts without a keychain.
#[derive(Default)]
pub struct MemorySecrets {
    secrets: Mutex<BTreeMap<String, String>>,
}

impl fmt::Debug for MemorySecrets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = self
            .secrets
            .lock()
            .map_or_else(|_| Vec::new(), |secrets| secrets.keys().cloned().collect());
        formatter
            .debug_struct("MemorySecrets")
            .field("names", &names)
            .finish()
    }
}

impl MemorySecrets {
    /// Creates an empty secret store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a secret directly, bypassing core validation.
    pub fn insert(&self, name: impl AsRef<str>, value: impl Into<String>) {
        if let Ok(mut secrets) = self.secrets.lock() {
            secrets.insert(normalize(name.as_ref()), value.into());
        }
    }
}

fn normalize(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

impl PluginSecrets for MemorySecrets {
    fn read(&self, name: &str) -> Option<String> {
        self.secrets.lock().ok()?.get(&normalize(name)).cloned()
    }
}
