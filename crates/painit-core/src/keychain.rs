//! Vault secrets that plugins may read.
//!
//! A keychain is a list of named secrets such as API keys and passwords. The
//! values are never written into the vault: the platform crate stores the
//! document in the application configuration directory, and plugins read one
//! secret at a time through the `secrets:read` capability.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum length of a secret name in characters.
pub const MAX_SECRET_NAME_CHARS: usize = 128;

/// Maximum size of a secret value in bytes.
pub const MAX_SECRET_VALUE_BYTES: usize = 16 * 1024;

/// One named secret.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretEntry {
    /// Display name plugins pass to `read-secret`.
    pub name: String,
    /// The secret itself.
    pub value: String,
}

impl fmt::Debug for SecretEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretEntry")
            .field("name", &self.name)
            .field("value", &"<redacted>")
            .finish()
    }
}

/// All secrets added for one vault, in the order the user added them.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keychain {
    /// The secrets, each with a name unique ignoring ASCII case.
    pub secrets: Vec<SecretEntry>,
}

impl fmt::Debug for Keychain {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Keychain")
            .field("secrets", &self.secrets)
            .finish()
    }
}

impl Keychain {
    /// An empty keychain.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the value of the secret named `name`, ignoring ASCII case and
    /// surrounding whitespace in `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        let name = name.trim();
        self.secrets
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .map(|entry| entry.value.as_str())
    }

    /// Returns whether a secret named `name` exists.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Returns the secret names in display order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.secrets.iter().map(|entry| entry.name.as_str())
    }

    /// Returns whether no secrets have been added.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// Adds a secret, or replaces the value of an existing secret whose name
    /// matches ignoring ASCII case. Replacing keeps the position and updates
    /// the spelling of the name.
    ///
    /// # Errors
    ///
    /// Returns [`KeychainError`] when the name is empty, too long, or contains
    /// control characters, or when the value is too large.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), KeychainError> {
        let name = validate_name(name)?;
        validate_value(value)?;
        if let Some(entry) = self
            .secrets
            .iter_mut()
            .find(|entry| entry.name.eq_ignore_ascii_case(&name))
        {
            entry.name = name;
            entry.value.clear();
            entry.value.push_str(value);
        } else {
            self.secrets.push(SecretEntry {
                name,
                value: value.to_owned(),
            });
        }
        Ok(())
    }

    /// Removes the secret named `name` and returns whether one was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let name = name.trim();
        let before = self.secrets.len();
        self.secrets
            .retain(|entry| !entry.name.eq_ignore_ascii_case(name));
        self.secrets.len() != before
    }

    /// Returns the stored name matching `name`, ignoring ASCII case.
    #[must_use]
    pub fn canonical_name(&self, name: &str) -> Option<&str> {
        let name = name.trim();
        self.secrets
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(name))
            .map(|entry| entry.name.as_str())
    }
}

/// Returns the trimmed name, or why it cannot be stored.
///
/// # Errors
///
/// Returns [`KeychainError`] for an empty, overlong, or control-containing
/// name.
pub fn validate_name(name: &str) -> Result<String, KeychainError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(KeychainError::EmptyName);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(KeychainError::NameControlCharacter);
    }
    if trimmed.chars().count() > MAX_SECRET_NAME_CHARS {
        return Err(KeychainError::NameTooLong);
    }
    Ok(trimmed.to_owned())
}

/// Returns an error when `value` exceeds the byte limit.
///
/// # Errors
///
/// Returns [`KeychainError::ValueTooLong`] when the value is too large.
pub const fn validate_value(value: &str) -> Result<(), KeychainError> {
    if value.len() > MAX_SECRET_VALUE_BYTES {
        return Err(KeychainError::ValueTooLong);
    }
    Ok(())
}

/// Why a secret could not be stored.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeychainError {
    /// The name was empty or only whitespace.
    #[error("Enter a name for the secret")]
    EmptyName,
    /// The name contained a control character.
    #[error("Secret names cannot contain control characters")]
    NameControlCharacter,
    /// The name exceeded [`MAX_SECRET_NAME_CHARS`].
    #[error("Secret names can be at most {MAX_SECRET_NAME_CHARS} characters")]
    NameTooLong,
    /// The value exceeded [`MAX_SECRET_VALUE_BYTES`].
    #[error("Secret values can be at most 16 KiB")]
    ValueTooLong,
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "the tests index the keychain entries they just stored"
)]
mod tests {
    use super::*;

    #[test]
    fn secrets_round_trip_through_json() {
        let mut keychain = Keychain::new();
        keychain.set("API key", "sk-test").expect("valid secret");
        keychain.set("Password", "hunter2").expect("valid secret");
        let json = serde_json::to_string(&keychain).expect("serialize");
        let parsed: Keychain = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, keychain);
        assert_eq!(parsed.get("API key"), Some("sk-test"));
        assert_eq!(
            parsed.names().collect::<Vec<_>>(),
            vec!["API key", "Password"]
        );
    }

    #[test]
    fn a_missing_document_is_an_empty_keychain() {
        let parsed: Keychain = serde_json::from_str("{}").expect("deserialize");
        assert!(parsed.is_empty());
        assert_eq!(parsed.get("anything"), None);
    }

    #[test]
    fn names_match_ignoring_case_and_whitespace() {
        let mut keychain = Keychain::new();
        keychain.set("API Key", "a").expect("valid secret");
        assert_eq!(keychain.get("api key"), Some("a"));
        assert_eq!(keychain.get("  Api Key "), Some("a"));
        assert_eq!(keychain.canonical_name("api key"), Some("API Key"));
        assert!(keychain.contains("API KEY"));
    }

    #[test]
    fn setting_an_existing_name_replaces_it_in_place() {
        let mut keychain = Keychain::new();
        keychain.set("first", "1").expect("valid secret");
        keychain.set("second", "2").expect("valid secret");
        keychain.set("SECOND", "updated").expect("valid secret");
        assert_eq!(keychain.secrets.len(), 2);
        assert_eq!(keychain.secrets[1].name, "SECOND");
        assert_eq!(keychain.secrets[1].value, "updated");
        assert_eq!(keychain.get("second"), Some("updated"));
    }

    #[test]
    fn empty_secrets_are_allowed_but_empty_names_are_not() {
        let mut keychain = Keychain::new();
        assert_eq!(keychain.set("token", ""), Ok(()));
        assert_eq!(keychain.get("token"), Some(""));
        assert_eq!(keychain.set("   ", "value"), Err(KeychainError::EmptyName));
    }

    #[test]
    fn removing_a_secret_reports_whether_one_was_found() {
        let mut keychain = Keychain::new();
        keychain.set("Token", "t").expect("valid secret");
        assert!(keychain.remove("token"));
        assert!(!keychain.remove("token"));
        assert!(keychain.is_empty());
    }

    #[test]
    fn invalid_names_and_oversized_values_are_rejected() {
        let mut keychain = Keychain::new();
        assert_eq!(
            keychain.set("line\nbreak", "value"),
            Err(KeychainError::NameControlCharacter)
        );
        let long_name = "n".repeat(MAX_SECRET_NAME_CHARS + 1);
        assert_eq!(
            keychain.set(&long_name, "value"),
            Err(KeychainError::NameTooLong)
        );
        let long_value = "v".repeat(MAX_SECRET_VALUE_BYTES + 1);
        assert_eq!(
            keychain.set("name", &long_value),
            Err(KeychainError::ValueTooLong)
        );
        assert!(keychain.is_empty());
    }

    #[test]
    fn names_are_trimmed_before_storing() {
        let mut keychain = Keychain::new();
        keychain.set("  Token  ", "t").expect("valid secret");
        assert_eq!(keychain.secrets[0].name, "Token");
    }

    #[test]
    fn debug_output_redacts_secret_values() {
        let mut keychain = Keychain::new();
        keychain
            .set("Token", "super-secret-value")
            .expect("valid secret");
        let debug = format!("{keychain:?}");
        assert!(debug.contains("Token"), "{debug}");
        assert!(!debug.contains("super-secret-value"), "{debug}");
        assert!(format!("{:?}", keychain.secrets[0]).contains("<redacted>"));
    }
}
