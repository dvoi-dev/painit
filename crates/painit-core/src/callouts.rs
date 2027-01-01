//! Callout Studio: custom callout definitions, palettes, metadata words, and
//! the three callout formats (block, heading, inline).
//!
//! A callout is written in one of three shapes:
//!
//! - Block: `> [!example] Title`
//! - Heading: `## [!example] Title`
//! - Inline: `[!example]` or `[!example]{Text}`
//!
//! Any shape may carry metadata after a `|`, for example `[!note|pink]`, which
//! recolours just that callout with the matching palette. Definitions and
//! palettes are stored per vault in `callouts.json`; this module owns the
//! model, parsing, import/export, and vault-wide scans, and stays free of UI
//! and filesystem dependencies.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::markdown::callout_default_title;

/// The Obsidian callout palette names and their default colours.
///
/// These seven colours are what Obsidian's default callout styles use. Each
/// palette carries the metadata words that select it on a single callout, so
/// `[!note|pink]` and `[!note|red]` resolve even before a vault customises
/// anything.
const BUILTIN_PALETTES: &[(&str, &[&str], &str, &str, &str)] = &[
    ("Blue", &["blue", "info"], "#3b82f6", "#3b82f61f", "#93c5fd"),
    (
        "Cyan",
        &["cyan", "teal", "turquoise"],
        "#06b6d4",
        "#06b6d41f",
        "#67e8f9",
    ),
    (
        "Green",
        &["green", "success"],
        "#10b981",
        "#10b9811f",
        "#6ee7b7",
    ),
    (
        "Orange",
        &["orange", "warning"],
        "#f59e0b",
        "#f59e0b1f",
        "#fcd34d",
    ),
    (
        "Red",
        &["red", "pink", "crimson"],
        "#ef4444",
        "#ef44441f",
        "#fca5a5",
    ),
    (
        "Purple",
        &["purple", "violet", "magenta"],
        "#a855f7",
        "#a855f71f",
        "#d8b4fe",
    ),
    (
        "Yellow",
        &["yellow", "amber"],
        "#eab308",
        "#eab3081f",
        "#fde047",
    ),
    (
        "Gray",
        &["gray", "grey", "muted"],
        "#9ca3af",
        "#9ca3af1f",
        "#d1d5db",
    ),
];

/// Built-in callout definitions: id, display name, aliases, palette, icon.
const BUILTIN_CALLOUTS: &[(&str, &str, &[&str], &str, &str)] = &[
    ("note", "Note", &[], "Blue", "pencil"),
    (
        "abstract",
        "Abstract",
        &["summary", "tldr"],
        "Cyan",
        "file-text",
    ),
    ("info", "Info", &[], "Blue", "info"),
    ("todo", "Todo", &[], "Blue", "check-circle"),
    ("tip", "Tip", &["hint", "important"], "Cyan", "sparkles"),
    (
        "success",
        "Success",
        &["check", "done"],
        "Green",
        "check-circle",
    ),
    (
        "question",
        "Question",
        &["help", "faq"],
        "Yellow",
        "help-circle",
    ),
    (
        "warning",
        "Warning",
        &["caution", "attention"],
        "Orange",
        "alert-triangle",
    ),
    (
        "failure",
        "Failure",
        &["fail", "missing"],
        "Red",
        "alert-circle",
    ),
    ("danger", "Danger", &["error"], "Red", "alert-circle"),
    ("bug", "Bug", &[], "Red", "alert-circle"),
    ("example", "Example", &[], "Purple", "file-text"),
    ("quote", "Quote", &["cite"], "Gray", "quote"),
];

/// Errors raised while reading or importing callout configuration.
#[derive(Debug, Error)]
pub enum CalloutError {
    /// The document is not valid JSON, or a value could not be rendered.
    #[error("invalid callout JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// A definition is missing a required field or uses an invalid id.
    #[error("{0}")]
    Invalid(String),
}

/// One callout format a definition can be offered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CalloutFormat {
    /// `> [!type] Title`
    Block,
    /// `## [!type] Title`
    Heading,
    /// `[!type]` or `[!type]{Text}`
    Inline,
}

impl CalloutFormat {
    /// A short user-facing label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Heading => "Heading",
            Self::Inline => "Inline",
        }
    }
}

/// Which formats a callout definition is offered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalloutFormats {
    /// `> [!type]` block callouts.
    #[serde(default = "default_true")]
    pub block: bool,
    /// `## [!type]` heading callouts.
    #[serde(default = "default_true")]
    pub heading: bool,
    /// `[!type]` inline callouts.
    #[serde(default = "default_true")]
    pub inline: bool,
}

const fn default_true() -> bool {
    true
}

impl Default for CalloutFormats {
    fn default() -> Self {
        Self {
            block: true,
            heading: true,
            inline: true,
        }
    }
}

impl CalloutFormats {
    /// Whether `format` is enabled.
    #[must_use]
    pub const fn allows(self, format: CalloutFormat) -> bool {
        match format {
            CalloutFormat::Block => self.block,
            CalloutFormat::Heading => self.heading,
            CalloutFormat::Inline => self.inline,
        }
    }
}

/// The three colours a callout style paints with.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalloutColors {
    /// Accent colour: border, icons, and title text.
    pub accent: String,
    /// Tinted background wash.
    pub background: String,
    /// Optional body text colour; the theme foreground is used when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl CalloutColors {
    /// Builds a palette from one accent colour, tinting the background.
    #[must_use]
    pub fn from_accent(accent: &str) -> Self {
        let accent = accent.trim();
        let background = if accent.len() == 7 && accent.starts_with('#') {
            format!("{accent}1f")
        } else {
            accent.to_owned()
        };
        Self {
            accent: accent.to_owned(),
            background,
            text: None,
        }
    }
}

/// One callout colour palette and the metadata words that select it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalloutPalette {
    /// Display name, such as `Comic red`.
    pub name: String,
    /// Metadata words that select this palette, such as `comic-red`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Light-theme accent colour.
    pub accent: String,
    /// Light-theme background colour.
    pub background: String,
    /// Optional light-theme text colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Optional dark-theme colours; the light colours are reused when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark: Option<CalloutColors>,
}

impl CalloutPalette {
    /// The palette's own name and metadata words, lowercased.
    fn matches_word(&self, word: &str) -> bool {
        let word = word.trim();
        self.name.eq_ignore_ascii_case(word)
            || self
                .words
                .iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(word))
    }

    /// The colours for a dark or light surface.
    #[must_use]
    pub fn colors(&self, dark: bool) -> CalloutColors {
        if dark && let Some(colors) = &self.dark {
            return colors.clone();
        }
        CalloutColors {
            accent: self.accent.clone(),
            background: self.background.clone(),
            text: self.text.clone(),
        }
    }
}

/// One callout type: its id, aliases, palette, icon, and formats.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalloutDefinition {
    /// The type written after `[!`, such as `example`.
    pub id: String,
    /// Display name used when a callout has no title.
    pub name: String,
    /// Alternative ids that resolve to this callout.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Palette name or metadata word.
    pub palette: String,
    /// Icon name from the embedded icon set, or an emoji.
    pub icon: String,
    /// Formats the callout is offered in.
    #[serde(default)]
    pub formats: CalloutFormats,
}

impl CalloutDefinition {
    /// Whether `name` matches this definition's id or one of its aliases.
    #[must_use]
    pub fn matches_name(&self, name: &str) -> bool {
        self.id.eq_ignore_ascii_case(name)
            || self
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    }

    /// Validates the definition's id and required fields.
    ///
    /// # Errors
    ///
    /// Returns [`CalloutError::Invalid`] when the id is empty or contains
    /// characters that cannot appear in `[!id]`.
    pub fn validate(&self) -> Result<(), CalloutError> {
        if !is_valid_callout_type(&self.id) {
            return Err(CalloutError::Invalid(format!(
                "invalid callout id `{}`: use letters, digits, `-` or `_`",
                self.id
            )));
        }
        if self.name.trim().is_empty() {
            return Err(CalloutError::Invalid(format!(
                "callout `{}` needs a name",
                self.id
            )));
        }
        Ok(())
    }
}

/// Per-vault Callout Studio configuration (`callouts.json`).
///
/// Built-in definitions and palettes are implicit: a definition in
/// [`Self::callouts`] with a built-in id overrides that built-in, and an id in
/// [`Self::disabled`] removes one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalloutConfig {
    /// Custom and overriding callout definitions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callouts: Vec<CalloutDefinition>,
    /// Custom palettes added on top of the built-in seven.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub palettes: Vec<CalloutPalette>,
    /// Callout id used for unknown types; `note` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    /// Built-in callout ids the user removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CalloutConfig {
    /// Builds the runtime registry with built-ins, overrides, and palettes.
    #[must_use]
    pub fn registry(&self) -> CalloutRegistry {
        let mut definitions = builtin_definitions();
        for custom in &self.callouts {
            let custom_id = custom.id.trim();
            if custom_id.is_empty() {
                continue;
            }
            if let Some(existing) = definitions
                .iter_mut()
                .find(|definition| definition.id.eq_ignore_ascii_case(custom_id))
            {
                *existing = custom.clone();
            } else {
                definitions.push(custom.clone());
            }
        }
        definitions.retain(|definition| {
            !self
                .disabled
                .iter()
                .any(|disabled| disabled.eq_ignore_ascii_case(&definition.id))
        });
        let mut palettes = builtin_palettes();
        for palette in &self.palettes {
            if let Some(existing) = palettes.iter_mut().find(|builtin| {
                !palette.name.trim().is_empty()
                    && builtin.name.eq_ignore_ascii_case(palette.name.trim())
            }) {
                *existing = palette.clone();
            } else {
                palettes.push(palette.clone());
            }
        }
        CalloutRegistry {
            definitions,
            palettes,
            fallback: self
                .fallback
                .as_deref()
                .map(str::trim)
                .filter(|fallback| !fallback.is_empty())
                .unwrap_or("note")
                .to_owned(),
        }
    }

    /// Adds a definition, replacing an override with the same id.
    ///
    /// # Errors
    ///
    /// Returns [`CalloutError::Invalid`] when the definition fails validation.
    pub fn upsert_definition(&mut self, definition: CalloutDefinition) -> Result<(), CalloutError> {
        definition.validate()?;
        let id = definition.id.clone();
        if let Some(existing) = self
            .callouts
            .iter_mut()
            .find(|existing| existing.id.eq_ignore_ascii_case(&id))
        {
            *existing = definition;
        } else {
            self.callouts.push(definition);
        }
        self.disabled
            .retain(|disabled| !disabled.eq_ignore_ascii_case(&id));
        Ok(())
    }

    /// Removes a definition: a custom one disappears, a built-in is disabled.
    pub fn remove_definition(&mut self, id: &str) {
        self.callouts
            .retain(|definition| !definition.id.eq_ignore_ascii_case(id));
        if is_builtin_callout(id)
            && !self
                .disabled
                .iter()
                .any(|disabled| disabled.eq_ignore_ascii_case(id))
        {
            self.disabled.push(id.to_owned());
        }
    }

    /// Restores one definition to its built-in form.
    pub fn reset_definition(&mut self, id: &str) {
        self.callouts
            .retain(|definition| !definition.id.eq_ignore_ascii_case(id));
        self.disabled
            .retain(|disabled| !disabled.eq_ignore_ascii_case(id));
    }

    /// Clears every custom definition, palette, fallback, and removal.
    pub fn reset_all(&mut self) {
        self.callouts.clear();
        self.palettes.clear();
        self.fallback = None;
        self.disabled.clear();
    }

    /// Returns the custom definition that overrides or adds `id`, if any.
    #[must_use]
    pub fn custom_definition(&self, id: &str) -> Option<&CalloutDefinition> {
        self.callouts
            .iter()
            .find(|definition| definition.id.eq_ignore_ascii_case(id))
    }

    /// Serialises the configuration as pretty JSON for backups.
    ///
    /// # Errors
    ///
    /// Returns [`CalloutError::Json`] when serialisation fails.
    pub fn to_json(&self) -> Result<String, CalloutError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Generates a CSS snippet for the block callouts, matching Obsidian's
    /// `.callout[data-callout]` structure.
    #[must_use]
    #[allow(
        clippy::format_push_string,
        reason = "the generated CSS is built as a set of small blocks for readability"
    )]
    pub fn css_snippet(&self) -> String {
        let registry = self.registry();
        let mut out = String::from("/* Callout Studio styles generated by painit */\n");
        for definition in registry.definitions() {
            let colors = registry.resolve_for(&definition.id, &[], false).colors;
            let dark = registry.resolve_for(&definition.id, &[], true).colors;
            let accent = &colors.accent;
            let background = &colors.background;
            out.push_str(&format!(
                ".callout[data-callout=\"{}\"] {{\n  --callout-color: {accent};\n  --callout-icon: {};\n  background-color: {background};\n}}\n\
                 .callout[data-callout=\"{}\"] .callout-title,\n.callout[data-callout=\"{}\"] .callout-icon {{\n  color: {accent};\n}}\n",
                definition.id, definition.icon, definition.id, definition.id
            ));
            if dark != colors {
                out.push_str(&format!(
                    ".theme-dark .callout[data-callout=\"{}\"] {{\n  --callout-color: {};\n  background-color: {};\n}}\n\
                     .theme-dark .callout[data-callout=\"{}\"] .callout-title,\n.theme-dark .callout[data-callout=\"{}\"] .callout-icon {{\n  color: {};\n}}\n",
                    definition.id, dark.accent, dark.background, definition.id, definition.id, dark.accent
                ));
            }
        }
        out
    }
}

/// An import from a Callout Studio backup or another callout plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalloutImport {
    /// The imported configuration.
    pub config: CalloutConfig,
    /// How many callout definitions were read.
    pub definitions: usize,
    /// How many palettes were read.
    pub palettes: usize,
}

/// Reads Callout Studio JSON, a Callout Manager export, or an Admonition
/// settings file.
///
/// # Errors
///
/// Returns [`CalloutError::Json`] when `text` is not JSON, and
/// [`CalloutError::Invalid`] when no callout data can be found.
pub fn import_callouts(text: &str) -> Result<CalloutImport, CalloutError> {
    let value: Value = serde_json::from_str(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| CalloutError::Invalid("expected a JSON object".to_owned()))?;

    // Native backup: `{ "callouts": [...], "palettes": [...] }`.
    if object
        .get("callouts")
        .is_some_and(|value| value.is_array() || value.is_null())
    {
        let config: CalloutConfig = serde_json::from_value(value)?;
        let definitions = config.callouts.len();
        let palettes = config.palettes.len();
        return Ok(CalloutImport {
            config,
            definitions,
            palettes,
        });
    }

    // Admonition: `{ "admonitions": [ { "type": ..., "title": ..., "icon": ..., "color": ... } ] }`.
    if let Some(admonitions) = object.get("admonitions").and_then(Value::as_array) {
        let config = import_admonitions(admonitions);
        let definitions = config.callouts.len();
        let palettes = config.palettes.len();
        return Ok(CalloutImport {
            config,
            definitions,
            palettes,
        });
    }

    // Callout Manager: `{ "callouts": { "id": { "name", "icon", "color" } } }`.
    if let Some(callouts) = object.get("callouts").and_then(Value::as_object) {
        let config = import_callout_manager(callouts);
        let definitions = config.callouts.len();
        let palettes = config.palettes.len();
        return Ok(CalloutImport {
            config,
            definitions,
            palettes,
        });
    }

    Err(CalloutError::Invalid(
        "no callouts, palettes, or admonitions found in the JSON".to_owned(),
    ))
}

/// Converts an Admonition settings `admonitions` array into a callout config.
fn import_admonitions(entries: &[Value]) -> CalloutConfig {
    let mut config = CalloutConfig::default();
    for entry in entries {
        let Some(fields) = entry.as_object() else {
            continue;
        };
        let Some(id) = fields.get("type").and_then(Value::as_str) else {
            continue;
        };
        let id = id.trim();
        if !is_valid_callout_type(id) {
            continue;
        }
        let name = fields
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map_or_else(|| callout_default_title(id), str::to_owned);
        let icon = fields
            .get("icon")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|icon| !icon.is_empty())
            .unwrap_or("pencil");
        let (palette, palette_entry) = palette_from_color_field(fields, "color", id);
        if let Some(palette) = palette_entry {
            config.palettes.push(palette);
        }
        config.callouts.push(CalloutDefinition {
            id: id.to_owned(),
            name,
            aliases: Vec::new(),
            palette,
            icon: icon.to_owned(),
            formats: CalloutFormats::default(),
        });
    }
    config
}

/// Converts a Callout Manager callout map into a callout config.
fn import_callout_manager(entries: &Map<String, Value>) -> CalloutConfig {
    let mut config = CalloutConfig::default();
    for (id, entry) in entries {
        let id = id.trim();
        if !is_valid_callout_type(id) {
            continue;
        }
        let Some(fields) = entry.as_object() else {
            continue;
        };
        let name = fields
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(|| callout_default_title(id), str::to_owned);
        let icon = fields
            .get("icon")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|icon| !icon.is_empty())
            .unwrap_or("pencil");
        let aliases =
            fields
                .get("aliases")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |aliases| {
                    aliases
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|alias| is_valid_callout_type(alias))
                        .map(str::to_owned)
                        .collect()
                });
        let (palette, palette_entry) = palette_from_color_field(fields, "color", id);
        if let Some(palette) = palette_entry {
            config.palettes.push(palette);
        }
        config.callouts.push(CalloutDefinition {
            id: id.to_owned(),
            name,
            aliases,
            palette,
            icon: icon.to_owned(),
            formats: CalloutFormats::default(),
        });
    }
    config
}

/// Reads a `color` field as either `#rrggbb`, `rgb(r, g, b)`, or a palette name.
///
/// Returns the palette name to store on the definition and, for a literal
/// colour, a palette entry to add.
fn palette_from_color_field(
    fields: &Map<String, Value>,
    key: &str,
    id: &str,
) -> (String, Option<CalloutPalette>) {
    let Some(raw) = fields.get(key).and_then(Value::as_str).map(str::trim) else {
        return ("Blue".to_owned(), None);
    };
    let accent = hex_color_from_css(raw);
    if let Some(accent) = accent {
        let name = format!("{id} color");
        let palette = CalloutPalette {
            name: name.clone(),
            words: vec![id.to_owned()],
            accent: accent.clone(),
            background: format!("{accent}1f"),
            text: None,
            dark: None,
        };
        return (name, Some(palette));
    }
    (raw.to_owned(), None)
}

/// Converts `#rgb`, `#rrggbb`, `rgb(r, g, b)`, or `rgba(...)` to `#rrggbb`.
fn hex_color_from_css(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if let Some(body) = raw
        .strip_prefix("rgb(")
        .or_else(|| raw.strip_prefix("rgba("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = body.split(',').map(str::trim);
        let mut channels = [0u8; 3];
        for channel in &mut channels {
            let value: u16 = parts.next()?.parse().ok()?;
            *channel = u8::try_from(value.min(255)).ok()?;
        }
        return Some(format!(
            "#{:02x}{:02x}{:02x}",
            channels[0], channels[1], channels[2]
        ));
    }
    let hex = raw.trim_start_matches('#');
    if !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let mut out = String::from("#");
            for ch in hex.chars() {
                out.push(ch);
                out.push(ch);
            }
            Some(out.to_ascii_lowercase())
        }
        6 => Some(format!("#{}", hex.to_ascii_lowercase())),
        _ => None,
    }
}

/// The resolved look of one callout after applying definitions, palettes, and
/// metadata words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCallout {
    /// The type as written.
    pub type_name: String,
    /// The matching definition id, or the fallback id for an unknown type.
    pub definition_id: String,
    /// Display name shown when the callout has no title.
    pub display_name: String,
    /// Icon name or emoji.
    pub icon: String,
    /// Palette label that supplied the colours.
    pub palette: String,
    /// Colours to paint with.
    pub colors: CalloutColors,
    /// Whether the written type matched a definition or alias.
    pub known: bool,
}

/// Runtime callout definitions and palettes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CalloutRegistry {
    definitions: Vec<CalloutDefinition>,
    palettes: Vec<CalloutPalette>,
    fallback: String,
}

impl Default for CalloutRegistry {
    fn default() -> Self {
        Self::builtin()
    }
}

impl CalloutRegistry {
    /// Builds the registry with only the built-in definitions and palettes.
    #[must_use]
    pub fn builtin() -> Self {
        Self {
            definitions: builtin_definitions(),
            palettes: builtin_palettes(),
            fallback: "note".to_owned(),
        }
    }

    /// Returns every enabled definition in canonical order.
    #[must_use]
    pub fn definitions(&self) -> &[CalloutDefinition] {
        &self.definitions
    }

    /// Returns every palette.
    #[must_use]
    pub fn palettes(&self) -> &[CalloutPalette] {
        &self.palettes
    }

    /// Returns the fallback callout id.
    #[must_use]
    pub fn fallback(&self) -> &str {
        &self.fallback
    }

    /// Finds a definition by id or alias.
    #[must_use]
    pub fn definition(&self, name: &str) -> Option<&CalloutDefinition> {
        self.definitions
            .iter()
            .find(|definition| definition.matches_name(name))
    }

    /// Returns the palette metadata words and names.
    #[must_use]
    pub fn metadata_words(&self) -> Vec<&str> {
        let mut words: Vec<&str> = Vec::new();
        for palette in &self.palettes {
            if !palette.name.trim().is_empty() {
                words.push(palette.name.trim());
            }
            for word in &palette.words {
                if !word.trim().is_empty() && !words.contains(&word.trim()) {
                    words.push(word.trim());
                }
            }
        }
        words
    }

    /// Resolves a written type and its metadata words into colours and icon.
    #[must_use]
    pub fn resolve(&self, type_name: &str, metadata: &[String]) -> ResolvedCallout {
        self.resolve_for(type_name, metadata, true)
    }

    /// Resolves a written type and its metadata words for a dark or light
    /// surface, selecting a palette's dark colours when it defines them.
    #[must_use]
    #[allow(
        clippy::option_if_let_else,
        reason = "the definition and fallback tuples read clearer as a match than nested map_or_else"
    )]
    pub fn resolve_for(&self, type_name: &str, metadata: &[String], dark: bool) -> ResolvedCallout {
        let written = type_name.trim();
        let definition = self.definition(written);
        let known = definition.is_some();
        let fallback_definition = self
            .definition(&self.fallback)
            .or_else(|| self.definitions.first());
        let (definition_id, display_name, icon, palette_name) = match definition {
            Some(definition) => (
                definition.id.clone(),
                if definition.name.trim().is_empty() {
                    callout_default_title(&definition.id)
                } else {
                    definition.name.clone()
                },
                definition.icon.clone(),
                definition.palette.clone(),
            ),
            None => match fallback_definition {
                Some(fallback) => (
                    fallback.id.clone(),
                    callout_default_title(written),
                    fallback.icon.clone(),
                    fallback.palette.clone(),
                ),
                None => (
                    "note".to_owned(),
                    callout_default_title(written),
                    "pencil".to_owned(),
                    "Blue".to_owned(),
                ),
            },
        };
        let mut palette = palette_name.clone();
        let mut colors = self.palette(&palette_name).map_or_else(
            || {
                hex_color_from_css(&palette_name).map_or_else(default_palette_colors, |accent| {
                    CalloutColors::from_accent(&accent)
                })
            },
            |palette| palette.colors(dark),
        );
        for word in metadata {
            let word = word.trim();
            if word.is_empty() {
                continue;
            }
            if let Some(found) = self.palette(word) {
                palette.clone_from(&found.name);
                colors = found.colors(dark);
                break;
            }
            if let Some(accent) = hex_color_from_css(word) {
                palette.clear();
                palette.push_str(word);
                colors = CalloutColors::from_accent(&accent);
                break;
            }
        }
        ResolvedCallout {
            type_name: written.to_owned(),
            definition_id,
            display_name,
            icon,
            palette,
            colors,
            known,
        }
    }

    /// Finds a palette by name, id, or metadata word.
    #[must_use]
    pub fn palette(&self, word: &str) -> Option<&CalloutPalette> {
        let word = word.trim();
        if word.is_empty() {
            return None;
        }
        self.palettes
            .iter()
            .find(|palette| palette.matches_word(word))
    }
}

/// Fallback colours when a definition names an unknown palette.
fn default_palette_colors() -> CalloutColors {
    CalloutColors {
        accent: "#3b82f6".to_owned(),
        background: "#3b82f61f".to_owned(),
        text: Some("#93c5fd".to_owned()),
    }
}

/// The built-in callout definitions.
fn builtin_definitions() -> Vec<CalloutDefinition> {
    BUILTIN_CALLOUTS
        .iter()
        .map(|(id, name, aliases, palette, icon)| CalloutDefinition {
            id: (*id).to_owned(),
            name: (*name).to_owned(),
            aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
            palette: (*palette).to_owned(),
            icon: (*icon).to_owned(),
            formats: CalloutFormats::default(),
        })
        .collect()
}

/// The built-in palettes.
fn builtin_palettes() -> Vec<CalloutPalette> {
    BUILTIN_PALETTES
        .iter()
        .map(|(name, words, accent, background, text)| CalloutPalette {
            name: (*name).to_owned(),
            words: words.iter().map(|word| (*word).to_owned()).collect(),
            accent: (*accent).to_owned(),
            background: (*background).to_owned(),
            text: Some((*text).to_owned()),
            dark: None,
        })
        .collect()
}

/// Whether `id` names one of the built-in callout definitions.
#[must_use]
pub fn is_builtin_callout(id: &str) -> bool {
    BUILTIN_CALLOUTS
        .iter()
        .any(|(builtin_id, ..)| builtin_id.eq_ignore_ascii_case(id.trim()))
}

/// Whether `name` can be written between `[!` and `]`.
#[must_use]
pub fn is_valid_callout_type(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}

/// Parsed `[!type|metadata]` marker at the start of `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalloutMarker {
    /// The type exactly as written, trimmed.
    pub type_name: String,
    /// Metadata words after `|`, trimmed and split on whitespace or commas.
    pub metadata: Vec<String>,
    /// Fold state in the character immediately after `]`, when present.
    pub fold: Option<crate::markdown::CalloutFold>,
    /// Byte length of `[!type|metadata]` including brackets.
    pub len: usize,
    /// Byte length of the marker plus an optional fold character.
    pub full_len: usize,
}

/// Parses a `[!type|metadata]` marker at the start of `text`.
#[must_use]
pub fn parse_marker(text: &str) -> Option<CalloutMarker> {
    let rest = text.strip_prefix("[!")?;
    let close = rest.find(']')?;
    let body = rest.get(..close)?;
    if body.contains('[') || body.contains(']') {
        return None;
    }
    let mut parts = body.split('|');
    let type_name = parts.next()?.trim();
    if !is_valid_callout_type(type_name) {
        return None;
    }
    let mut metadata = Vec::new();
    for part in parts {
        for word in part.split([' ', ',', '\t']).map(str::trim) {
            if !word.is_empty() {
                metadata.push(word.to_owned());
            }
        }
    }
    let mut full_len = 2usize.saturating_add(close).saturating_add(1);
    let fold = match rest
        .get(close.saturating_add(1)..)
        .and_then(|tail| tail.chars().next())
    {
        Some('-') => Some(crate::markdown::CalloutFold::Collapsed),
        Some('+') => Some(crate::markdown::CalloutFold::Expanded),
        _ => None,
    };
    if fold.is_some() {
        full_len = full_len.saturating_add(1);
    }
    Some(CalloutMarker {
        type_name: type_name.to_owned(),
        metadata,
        fold,
        len: 2usize.saturating_add(close).saturating_add(1),
        full_len,
    })
}

/// One callout use found in a note by [`scan_callouts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalloutUsage {
    /// Block, heading, or inline.
    pub format: CalloutFormat,
    /// Type as written.
    pub type_name: String,
    /// Metadata words after `|`.
    pub metadata: Vec<String>,
    /// Header title or inline text, when the callout carries one.
    pub title: String,
    /// One-based source line.
    pub line: u32,
    /// One-based character column where the marker starts.
    pub column: u32,
    /// Byte offset of the marker in the source.
    pub start: usize,
    /// Byte offset just past the marker in the source.
    pub end: usize,
}

/// Finds every block, heading, and inline callout in `source`.
///
/// Code fences, inline code, and frontmatter are skipped.
#[must_use]
pub fn scan_callouts(source: &str) -> Vec<CalloutUsage> {
    let split = crate::split_document(source);
    let body_offset = source.len().saturating_sub(split.body.len());
    let mut usages = Vec::new();
    let mut fence = crate::markdown::FenceState::default();
    let mut line_offset = body_offset;
    for (index, raw_line) in split.body.split('\n').enumerate() {
        let current_offset = line_offset;
        line_offset = line_offset.saturating_add(raw_line.len()).saturating_add(1);
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_number = split
            .body_first_line
            .saturating_add(u32::try_from(index).unwrap_or(u32::MAX));
        // The Markdown parser's fence state knows about longer closing runs,
        // info strings, indentation and fences inside blockquotes.
        if fence.consumes(line) {
            continue;
        }
        if let Some(usage) = block_usage(line, line_number, current_offset) {
            usages.push(usage);
            continue;
        }
        if let Some(usage) = heading_usage(line, line_number, current_offset) {
            usages.push(usage);
            continue;
        }
        usages.extend(inline_usages(line, line_number, current_offset));
    }
    usages
}

/// Finds a block callout on `line` and records its title.
fn block_usage(line: &str, line_number: u32, line_offset: usize) -> Option<CalloutUsage> {
    let mut offset = 0usize;
    let mut saw_quote = false;
    loop {
        let rest = line.get(offset..)?;
        let trimmed = rest.trim_start_matches([' ', '\t']);
        offset = offset.saturating_add(rest.len().saturating_sub(trimmed.len()));
        if !trimmed.starts_with('>') {
            break;
        }
        saw_quote = true;
        offset = offset.saturating_add(1);
        if line
            .get(offset..)
            .is_some_and(|tail| tail.starts_with([' ', '\t']))
        {
            offset = offset.saturating_add(1);
        }
    }
    if !saw_quote {
        return None;
    }
    let rest = line.get(offset..)?;
    let marker = parse_marker(rest)?;
    let tail = rest.get(marker.full_len..).unwrap_or("");
    let title = tail.trim().to_owned();
    Some(CalloutUsage {
        format: CalloutFormat::Block,
        type_name: marker.type_name,
        metadata: marker.metadata,
        title,
        line: line_number,
        column: char_column(line, offset),
        start: line_offset.saturating_add(offset),
        end: line_offset
            .saturating_add(offset)
            .saturating_add(marker.len),
    })
}

/// Finds a heading callout on `line`, such as `## [!example] Title`.
fn heading_usage(line: &str, line_number: u32, line_offset: usize) -> Option<CalloutUsage> {
    let trimmed = line.trim_start();
    let leading = line.len().saturating_sub(trimmed.len());
    let hashes = trimmed.bytes().take_while(|byte| *byte == b'#').count();
    if hashes == 0
        || hashes > 6
        || !trimmed
            .get(hashes..)
            .is_some_and(|rest| rest.starts_with([' ', '\t']))
    {
        return None;
    }
    let after = trimmed.get(hashes..)?;
    let text = after.trim_start();
    let marker_offset = leading
        .saturating_add(hashes)
        .saturating_add(after.len().saturating_sub(text.len()));
    let marker = parse_marker(text)?;
    let tail = text.get(marker.full_len..).unwrap_or("");
    Some(CalloutUsage {
        format: CalloutFormat::Heading,
        type_name: marker.type_name,
        metadata: marker.metadata,
        title: tail.trim().to_owned(),
        line: line_number,
        column: char_column(line, marker_offset),
        start: line_offset.saturating_add(marker_offset),
        end: line_offset
            .saturating_add(marker_offset)
            .saturating_add(marker.len),
    })
}

/// Finds inline callouts on `line`, skipping inline code spans.
fn inline_usages(line: &str, line_number: u32, line_offset: usize) -> Vec<CalloutUsage> {
    let mut usages = Vec::new();
    let bytes = line.as_bytes();
    let mut index = 0usize;
    while index < line.len() {
        if bytes.get(index) == Some(&b'`') {
            let run = line
                .get(index..)
                .map_or(0, |rest| rest.chars().take_while(|ch| *ch == '`').count());
            let closing = line
                .get(index.saturating_add(run)..)
                .and_then(|rest| rest.find(&"`".repeat(run)))
                .map(|offset| {
                    index
                        .saturating_add(run)
                        .saturating_add(offset)
                        .saturating_add(run)
                });
            index = closing.unwrap_or_else(|| index.saturating_add(run.max(1)));
            continue;
        }
        if !line.get(index..).is_some_and(|rest| rest.starts_with("[!")) {
            index = next_char_boundary(line, index);
            continue;
        }
        let Some(rest) = line.get(index..) else {
            break;
        };
        let Some(marker) = parse_marker(rest) else {
            index = next_char_boundary(line, index);
            continue;
        };
        let mut consumed = marker.len;
        let title = rest
            .get(consumed..)
            .and_then(|tail| tail.strip_prefix('{'))
            .and_then(|tail| tail.find('}').map(|close| tail.get(..close).unwrap_or("")))
            .map_or_else(|| callout_default_title(&marker.type_name), str::to_owned);
        if rest
            .get(consumed..)
            .is_some_and(|tail| tail.starts_with('{') && tail.contains('}'))
            && let Some(tail) = rest.get(consumed..).and_then(|tail| tail.strip_prefix('{'))
            && let Some(close) = tail.find('}')
        {
            consumed = consumed
                .saturating_add(1)
                .saturating_add(close)
                .saturating_add(1);
        }
        usages.push(CalloutUsage {
            format: CalloutFormat::Inline,
            type_name: marker.type_name,
            metadata: marker.metadata,
            title,
            line: line_number,
            column: char_column(line, index),
            start: line_offset.saturating_add(index),
            end: line_offset.saturating_add(index).saturating_add(marker.len),
        });
        index = index.saturating_add(consumed.max(1));
    }
    usages
}

/// Advances one UTF-8 character past `index`.
fn next_char_boundary(text: &str, index: usize) -> usize {
    text.get(index..)
        .and_then(|rest| rest.chars().next())
        .map_or_else(
            || index.saturating_add(1),
            |ch| index.saturating_add(ch.len_utf8()),
        )
}

/// Converts a byte offset within a line to a one-based character column.
fn char_column(line: &str, offset: usize) -> u32 {
    let characters = line
        .get(..offset)
        .map_or(offset, |prefix| prefix.chars().count());
    u32::try_from(characters)
        .unwrap_or(u32::MAX)
        .saturating_add(1)
}

/// Replaces every callout type `from` with `to` in `source`.
///
/// Matching is case-insensitive on the written id and includes aliases of
/// `from` only when `from` names a built-in callout.
#[must_use]
pub fn replace_callout_type(source: &str, from: &str, to: &str) -> String {
    let from = from.trim();
    let to = to.trim();
    if !is_valid_callout_type(from) || !is_valid_callout_type(to) {
        return source.to_owned();
    }
    // A built-in callout's aliases name the same type, so changing `abstract`
    // also rewrites a written `summary` or `tldr`. An alias used as `from`
    // only matches itself: it does not name the built-in it belongs to.
    let aliases: &[&str] = BUILTIN_CALLOUTS
        .iter()
        .find(|(id, ..)| id.eq_ignore_ascii_case(from))
        .map_or(&[][..], |(_, _, aliases, ..)| aliases);
    let matches = |written: &str| {
        written.eq_ignore_ascii_case(from)
            || aliases
                .iter()
                .any(|alias| written.eq_ignore_ascii_case(alias))
    };
    let mut out = source.to_owned();
    let mut usages = scan_callouts(source);
    usages.sort_by_key(|usage| std::cmp::Reverse(usage.start));
    for usage in usages {
        if matches(&usage.type_name) {
            let Some(marker) = out.get(usage.start..usage.end) else {
                continue;
            };
            let Some(offset) = marker.find(&usage.type_name) else {
                continue;
            };
            let type_start = usage.start.saturating_add(offset);
            let type_end = type_start.saturating_add(usage.type_name.len());
            let Some(prefix) = out.get(..type_start) else {
                continue;
            };
            let Some(suffix) = out.get(type_end..) else {
                continue;
            };
            out = format!("{prefix}{to}{suffix}");
        }
    }
    out
}

/// Rewrites a note with every callout converted to plain Markdown.
///
/// Block callouts lose their header line and blockquote prefix, heading
/// callouts keep their heading and drop the `[!type]` marker, and inline
/// callouts become their custom text or default title.
#[must_use]
pub fn convert_callouts_to_plain(source: &str) -> String {
    let usages = scan_callouts(source);
    if usages.is_empty() {
        return source.to_owned();
    }
    // Work line by line so block callouts can drop their header and unquote
    // their body while inline callouts are rewritten in place.
    let mut lines: Vec<String> = source.split('\n').map(str::to_owned).collect();
    let mut line_offsets = Vec::with_capacity(lines.len());
    let mut offset = 0usize;
    for line in &lines {
        line_offsets.push(offset);
        offset = offset.saturating_add(line.len()).saturating_add(1);
    }
    // Process in reverse offset order so earlier spans stay valid.
    for usage in usages.iter().rev() {
        let Some(line_index) = line_offsets
            .iter()
            .rposition(|line_offset| *line_offset <= usage.start)
        else {
            continue;
        };
        let Some(line) = lines.get(line_index).cloned() else {
            continue;
        };
        match usage.format {
            CalloutFormat::Block => {
                // Replace the header line: drop it, and strip a quote marker
                // from the body lines that follow.
                if let Some((_, body)) = lines.get(line_index + 1..).map(|rest| {
                    let mut body = Vec::new();
                    for line in rest {
                        if !line.trim_start().starts_with('>') {
                            break;
                        }
                        body.push(strip_quote_prefix(line).to_owned());
                    }
                    (line, body)
                }) {
                    lines.remove(line_index);
                    for (body_index, stripped) in body.iter().enumerate() {
                        if let Some(slot) = lines.get_mut(line_index.saturating_add(body_index)) {
                            slot.clone_from(stripped);
                        }
                    }
                } else if let Some(slot) = lines.get_mut(line_index) {
                    slot.clear();
                }
            }
            CalloutFormat::Heading => {
                let line_offset = line_offsets.get(line_index).copied().unwrap_or(0);
                let start = usage.start.saturating_sub(line_offset);
                let end = usage.end.saturating_sub(line_offset);
                if let Some(prefix) = line.get(..start)
                    && let Some(suffix) = line.get(end..)
                {
                    let suffix = suffix.trim_start();
                    let rewritten = if suffix.is_empty() {
                        prefix.trim_end().to_owned()
                    } else {
                        format!("{prefix}{suffix}")
                    };
                    if let Some(slot) = lines.get_mut(line_index) {
                        *slot = rewritten;
                    }
                }
            }
            CalloutFormat::Inline => {
                let line_offset = line_offsets.get(line_index).copied().unwrap_or(0);
                let start = usage.start.saturating_sub(line_offset);
                let end = usage.end.saturating_sub(line_offset);
                if let Some(prefix) = line.get(..start)
                    && let Some(suffix) = line.get(end..)
                {
                    if suffix.starts_with('{')
                        && let Some(close) = suffix.find('}')
                    {
                        let inner = suffix.get(1..close).unwrap_or("");
                        let rewritten = format!(
                            "{prefix}{inner}{}",
                            suffix.get(close.saturating_add(1)..).unwrap_or("")
                        );
                        if let Some(slot) = lines.get_mut(line_index) {
                            *slot = rewritten;
                        }
                        continue;
                    }
                    let rewritten = format!("{prefix}{}{suffix}", usage.title);
                    if let Some(slot) = lines.get_mut(line_index) {
                        *slot = rewritten;
                    }
                }
            }
        }
    }
    lines.join("\n")
}

/// Strips one blockquote marker from `line`.
fn strip_quote_prefix(line: &str) -> &str {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed.strip_prefix('>') else {
        return line;
    };
    rest.strip_prefix(' ').unwrap_or(rest)
}

/// Lists the distinct callout types used in `source`.
#[must_use]
pub fn callout_types_in(source: &str) -> BTreeSet<String> {
    scan_callouts(source)
        .into_iter()
        .map(|usage| usage.type_name.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "the tests index the fixture they just scanned or imported"
)]
mod tests {
    use super::{
        CalloutColors, CalloutConfig, CalloutDefinition, CalloutFormat, CalloutFormats,
        CalloutPalette, CalloutRegistry, convert_callouts_to_plain, import_callouts, parse_marker,
        replace_callout_type, scan_callouts,
    };

    #[test]
    fn marker_parses_type_metadata_and_fold() {
        let marker = parse_marker("[!note|pink|light]+ Title").expect("marker");
        assert_eq!(marker.type_name, "note");
        assert_eq!(marker.metadata, ["pink", "light"]);
        assert_eq!(marker.len, "[!note|pink|light]".len());
        assert!(marker.fold.is_some());
        assert!(parse_marker("[!my type]").is_none());
        assert!(parse_marker("[!]").is_none());
        assert!(parse_marker("[!note").is_none());
    }

    #[test]
    fn registry_resolves_builtins_aliases_and_metadata_palettes() {
        let registry = CalloutRegistry::builtin();
        let resolved = registry.resolve("warning", &[]);
        assert!(resolved.known);
        assert_eq!(resolved.definition_id, "warning");
        assert_eq!(resolved.palette, "Orange");
        let alias = registry.resolve("faq", &[]);
        assert_eq!(alias.definition_id, "question");
        let recolored = registry.resolve("note", &["pink".to_owned()]);
        assert_eq!(recolored.colors.accent, "#ef4444");
        let unknown = registry.resolve("custom-thing", &[]);
        assert!(!unknown.known);
        assert_eq!(unknown.definition_id, "note");
        assert_eq!(unknown.display_name, "Custom thing");
        // A valid hex metadata word recolours the callout; invalid hex text
        // is not a colour and leaves the definition's palette in place.
        let hex = registry.resolve("note", &["#ff0000".to_owned()]);
        assert_eq!(hex.palette, "#ff0000");
        assert_eq!(hex.colors.accent, "#ff0000");
        let invalid = registry.resolve("note", &["#zzzzzz".to_owned()]);
        assert_eq!(invalid.palette, "Blue");
        assert_eq!(invalid.colors.accent, "#3b82f6");
    }

    #[test]
    fn config_overrides_adds_and_removes_definitions() {
        let mut config = CalloutConfig::default();
        config
            .upsert_definition(CalloutDefinition {
                id: "comic".to_owned(),
                name: "Comic".to_owned(),
                aliases: vec!["special".to_owned()],
                palette: "Purple".to_owned(),
                icon: "sparkles".to_owned(),
                formats: CalloutFormats::default(),
            })
            .expect("valid definition");
        let registry = config.registry();
        assert_eq!(registry.resolve("special", &[]).definition_id, "comic");
        assert!(registry.metadata_words().len() >= 8);
        config.remove_definition("warning");
        let registry = config.registry();
        assert!(!registry.resolve("warning", &[]).known);
        config.reset_definition("warning");
        assert!(config.registry().resolve("warning", &[]).known);
    }

    #[test]
    fn palettes_choose_light_or_dark_colours() {
        let mut config = CalloutConfig::default();
        config.palettes.push(CalloutPalette {
            name: "Comic".to_owned(),
            words: vec!["comic".to_owned()],
            accent: "#111111".to_owned(),
            background: "#ffffff".to_owned(),
            text: None,
            dark: Some(CalloutColors {
                accent: "#eeeeee".to_owned(),
                background: "#000000".to_owned(),
                text: None,
            }),
        });
        config
            .upsert_definition(CalloutDefinition {
                id: "comic".to_owned(),
                name: "Comic".to_owned(),
                aliases: Vec::new(),
                palette: "Comic".to_owned(),
                icon: "sparkles".to_owned(),
                formats: CalloutFormats::default(),
            })
            .expect("valid definition");
        let registry = config.registry();
        assert_eq!(
            registry.resolve_for("comic", &[], false).colors.accent,
            "#111111"
        );
        assert_eq!(
            registry.resolve_for("comic", &[], true).colors.accent,
            "#eeeeee"
        );
        assert_eq!(
            registry
                .resolve_for("note", &["comic".to_owned()], false)
                .colors
                .accent,
            "#111111"
        );
        let css = config.css_snippet();
        assert!(css.contains("--callout-color: #111111"));
        assert!(css.contains(".theme-dark .callout[data-callout=\"comic\"]"));
        assert!(css.contains("--callout-color: #eeeeee"));
    }

    #[test]
    fn a_custom_palette_replaces_the_builtin_of_the_same_name() {
        let mut config = CalloutConfig::default();
        config.palettes.push(CalloutPalette {
            name: "Blue".to_owned(),
            words: vec!["blue".to_owned()],
            accent: "#010203".to_owned(),
            background: "#0102031f".to_owned(),
            text: None,
            dark: None,
        });
        let registry = config.registry();
        assert_eq!(
            registry.resolve("note", &[]).colors.accent,
            "#010203",
            "a note uses the overridden Blue palette"
        );
        assert_eq!(
            registry
                .palettes()
                .iter()
                .filter(|palette| palette.name.eq_ignore_ascii_case("Blue"))
                .count(),
            1,
            "the built-in Blue is replaced rather than duplicated"
        );
    }

    #[test]
    fn scanning_finds_all_three_formats_and_skips_code() {
        let source = concat!(
            "> [!example] A title\n",
            "> body\n",
            "## [!tip] Heading callout\n",
            "Text [!note] and [!warning|pink]{Watch out} here\n",
            "`[!note]` in code\n",
            "```\n",
            "> [!danger] fenced\n",
            "```\n",
        );
        let usages = scan_callouts(source);
        let formats: Vec<_> = usages.iter().map(|usage| usage.format).collect();
        assert_eq!(
            formats,
            [
                CalloutFormat::Block,
                CalloutFormat::Heading,
                CalloutFormat::Inline,
                CalloutFormat::Inline,
            ]
        );
        assert_eq!(usages[0].title, "A title");
        assert_eq!((usages[0].line, usages[0].column), (1, 3));
        assert_eq!(usages[1].title, "Heading callout");
        assert_eq!((usages[1].line, usages[1].column), (3, 4));
        assert_eq!(usages[2].type_name, "note");
        assert_eq!(usages[3].metadata, ["pink"]);
    }

    #[test]
    fn replacing_and_converting_rewrites_every_format() {
        let source = "> [!note] Title\n> body\n\n## [!tip] Head\n\nHi [!note|pink]{there}!\n";
        let replaced = replace_callout_type(source, "note", "comic");
        assert!(replaced.contains("> [!comic] Title"));
        assert!(replaced.contains("Hi [!comic|pink]{there}!"));
        let plain = convert_callouts_to_plain(source);
        assert_eq!(plain, "body\n\n## Head\n\nHi there!\n");
    }

    #[test]
    fn scanning_skips_quoted_and_longer_closed_fences() {
        let source = concat!(
            "```\n",
            "> [!note] code\n",
            "````\n",
            "> [!tip] real\n",
            "\n",
            "> ```\n",
            "> [!danger] quoted code\n",
            "> ```\n",
            "\n",
            "[!note] inline\n",
        );
        let usages = scan_callouts(source);
        let written: Vec<_> = usages
            .iter()
            .map(|usage| (usage.format, usage.type_name.as_str()))
            .collect();
        assert_eq!(
            written,
            [
                (CalloutFormat::Block, "tip"),
                (CalloutFormat::Inline, "note")
            ]
        );
    }

    #[test]
    fn replacing_a_builtin_rewrites_its_aliases_but_an_alias_only_matches_itself() {
        let source = "> [!abstract] A\n> [!summary] B\n\n[!tldr] C\n";
        let replaced = replace_callout_type(source, "abstract", "comic");
        assert_eq!(replaced, "> [!comic] A\n> [!comic] B\n\n[!comic] C\n");
        // An alias as the source type is not a built-in id, so the id and the
        // other aliases of the same built-in keep their names.
        let only = replace_callout_type(source, "summary", "comic");
        assert_eq!(only, "> [!abstract] A\n> [!comic] B\n\n[!tldr] C\n");
    }

    #[test]
    fn import_reads_native_callout_manager_and_admonition() {
        let native =
            r#"{"callouts":[{"id":"comic","name":"Comic","palette":"Red","icon":"sparkles"}]}"#;
        let imported = import_callouts(native).expect("native");
        assert_eq!(imported.definitions, 1);
        let manager =
            r##"{"callouts":{"comic":{"name":"Comic","icon":"sparkles","color":"#ea580c"}}}"##;
        let imported = import_callouts(manager).expect("manager");
        assert_eq!(imported.definitions, 1);
        assert_eq!(imported.config.callouts[0].palette, "comic color");
        let admonition = r#"{"admonitions":[{"type":"comic","title":"Comic","icon":"sparkles","color":"rgb(234, 88, 12)"}]}"#;
        let imported = import_callouts(admonition).expect("admonition");
        assert_eq!(imported.definitions, 1);
    }
}
