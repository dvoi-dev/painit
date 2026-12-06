//! Tier 1 declarative extension loaders.
//!
//! Themes, keymaps, and snippets are untrusted text files. They are deserialized
//! into strongly typed structures and validated before the UI or editor sees
//! them; no plugin code runs for Tier 1.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use dvoix_core::CommandId;
use serde::{Deserialize, Serialize};

use crate::error::PluginHostError;
use crate::manifest::{DeclarativeKind, PluginDescriptor};

/// A theme color palette.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeTokens {
    /// Human-readable theme name.
    pub name: String,
    /// Named color tokens such as `background` mapped to `#rrggbb` values.
    pub colors: BTreeMap<String, String>,
}

impl ThemeTokens {
    /// Validates the theme name, token names, and hexadecimal colors.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::InvalidDeclarative`] when a required value is
    /// empty or a color is not a supported `#rgb`, `#rgba`, `#rrggbb`, or
    /// `#rrggbbaa` literal.
    pub fn validate(&self, plugin: &dvoix_core::PluginId) -> Result<(), PluginHostError> {
        if self.name.trim().is_empty() {
            return Err(invalid(plugin, "theme `name` must not be empty"));
        }
        if self.colors.is_empty() {
            return Err(invalid(
                plugin,
                "theme must define at least one color token",
            ));
        }
        for (token, color) in &self.colors {
            if token.trim().is_empty() {
                return Err(invalid(plugin, "theme color token names must not be empty"));
            }
            if !is_hex_color(color) {
                return Err(invalid(
                    plugin,
                    format!("theme color `{token}` must be a hexadecimal color, found `{color}`"),
                ));
            }
        }
        Ok(())
    }
}

/// One keybinding override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyBinding {
    /// Command invoked by the binding.
    pub command: CommandId,
    /// One or more key chord strings such as `<C-s>`.
    pub keys: Vec<String>,
}

/// A bundle of keybinding overrides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keymap {
    /// Keybinding overrides declared by the plugin.
    pub bindings: Vec<KeyBinding>,
}

impl Keymap {
    /// Validates that every binding names at least one non-empty key chord.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::InvalidDeclarative`] for an empty keymap,
    /// zero keys on a binding, blank key chords, or control characters.
    pub fn validate(&self, plugin: &dvoix_core::PluginId) -> Result<(), PluginHostError> {
        if self.bindings.is_empty() {
            return Err(invalid(plugin, "keymap must define at least one binding"));
        }
        for binding in &self.bindings {
            if binding.keys.is_empty() {
                return Err(invalid(
                    plugin,
                    format!("keymap binding for `{}` has no keys", binding.command),
                ));
            }
            for key in &binding.keys {
                if key.trim().is_empty() {
                    return Err(invalid(plugin, "keymap key chords must not be empty"));
                }
                if key.chars().any(char::is_control) {
                    return Err(invalid(
                        plugin,
                        "keymap key chords must not contain control characters",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// One Markdown snippet expansion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snippet {
    /// Text typed in the editor to trigger expansion.
    pub trigger: String,
    /// Markdown inserted when the trigger fires.
    pub body: String,
    /// Optional Command Palette description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A bundle of Markdown snippets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnippetPack {
    /// Snippets declared by the plugin.
    pub snippets: Vec<Snippet>,
}

impl SnippetPack {
    /// Validates snippet triggers and bodies and rejects duplicate triggers.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::InvalidDeclarative`] for an empty pack, blank
    /// triggers or bodies, or duplicate triggers.
    pub fn validate(&self, plugin: &dvoix_core::PluginId) -> Result<(), PluginHostError> {
        if self.snippets.is_empty() {
            return Err(invalid(
                plugin,
                "snippet pack must define at least one snippet",
            ));
        }
        let mut triggers = BTreeSet::new();
        for snippet in &self.snippets {
            if snippet.trigger.trim().is_empty() {
                return Err(invalid(plugin, "snippet triggers must not be empty"));
            }
            if snippet.body.trim().is_empty() {
                return Err(invalid(
                    plugin,
                    format!("snippet `{}` has an empty body", snippet.trigger),
                ));
            }
            if !triggers.insert(snippet.trigger.as_str()) {
                return Err(invalid(
                    plugin,
                    format!("duplicate snippet trigger `{}`", snippet.trigger),
                ));
            }
        }
        Ok(())
    }
}

/// A validated Tier 1 declarative extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclarativeExtension {
    /// Theme color palette.
    Theme(ThemeTokens),
    /// Keybinding overrides.
    Keymap(Keymap),
    /// Markdown snippet expansions.
    Snippets(SnippetPack),
}

impl DeclarativeExtension {
    /// Returns the extension kind.
    #[must_use]
    pub const fn kind(&self) -> DeclarativeKind {
        match self {
            Self::Theme(_) => DeclarativeKind::Theme,
            Self::Keymap(_) => DeclarativeKind::Keymap,
            Self::Snippets(_) => DeclarativeKind::Snippets,
        }
    }
}

/// Loads and validates a declarative descriptor's entry point.
///
/// # Errors
///
/// Returns [`PluginHostError`] when the descriptor is not declarative, the file
/// cannot be read, the TOML or JSON syntax is invalid, the entry point is not a
/// supported format, or the typed extension fails validation.
#[allow(
    clippy::redundant_pub_crate,
    reason = "the loader is intentionally crate-internal but used by the host module"
)]
pub(crate) fn load(descriptor: &PluginDescriptor) -> Result<DeclarativeExtension, PluginHostError> {
    let plugin = descriptor.id();
    let kind =
        descriptor
            .declarative_kind()
            .ok_or_else(|| PluginHostError::MissingManifestField {
                plugin: plugin.to_string(),
                field: "kind",
                tier: "declarative",
            })?;
    let entry = descriptor
        .entry_point()
        .ok_or_else(|| PluginHostError::MissingManifestField {
            plugin: plugin.to_string(),
            field: "entry_point",
            tier: "declarative",
        })?;
    let text = fs::read_to_string(entry).map_err(|source| PluginHostError::Io {
        path: entry.to_path_buf(),
        source,
    })?;

    let extension = match kind {
        DeclarativeKind::Theme => {
            let theme: ThemeTokens = parse(entry, plugin, &text)?;
            theme.validate(plugin)?;
            DeclarativeExtension::Theme(theme)
        }
        DeclarativeKind::Keymap => {
            let keymap: Keymap = parse(entry, plugin, &text)?;
            keymap.validate(plugin)?;
            DeclarativeExtension::Keymap(keymap)
        }
        DeclarativeKind::Snippets => {
            let snippets: SnippetPack = parse(entry, plugin, &text)?;
            snippets.validate(plugin)?;
            DeclarativeExtension::Snippets(snippets)
        }
    };
    Ok(extension)
}

/// Parses `text` according to the entry point's file extension.
fn parse<T>(path: &Path, plugin: &dvoix_core::PluginId, text: &str) -> Result<T, PluginHostError>
where
    T: serde::de::DeserializeOwned,
{
    match path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("toml") => toml::from_str(text).map_err(|source| PluginHostError::Toml {
            path: path.to_path_buf(),
            source,
        }),
        Some("json") => serde_json::from_str(text).map_err(|source| PluginHostError::Json {
            path: path.to_path_buf(),
            source,
        }),
        _ => Err(PluginHostError::UnsupportedDeclarativeFormat {
            plugin: plugin.clone(),
            entry: path.to_path_buf(),
        }),
    }
}

/// Builds an invalid-declarative error with a static message.
fn invalid(plugin: &dvoix_core::PluginId, message: impl Into<String>) -> PluginHostError {
    PluginHostError::InvalidDeclarative {
        plugin: plugin.clone(),
        message: message.into(),
    }
}

/// Returns whether `value` is a supported hexadecimal color literal.
fn is_hex_color(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}
