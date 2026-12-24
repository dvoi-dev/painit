// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! `appearance.json`: theme, fonts, and interface options.
//!
//! The file is sparse like every other Obsidian configuration file: each field
//! is `None` when the key is absent, and unknown keys stay in
//! [`AppearanceConfig::extra`].

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `appearance.json`.
#[allow(
    clippy::struct_excessive_bools,
    reason = "mirrors Obsidian's appearance.json, one toggle per named key"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearanceConfig {
    /// `obsidian` (dark), `moonstone` (light), or `system`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Installed community theme name, empty for the default theme.
    #[serde(default, rename = "cssTheme", skip_serializing_if = "Option::is_none")]
    pub css_theme: Option<String>,
    /// Accent color as a CSS color string.
    #[serde(
        default,
        rename = "accentColor",
        skip_serializing_if = "Option::is_none"
    )]
    pub accent_color: Option<String>,
    /// Base font size in pixels.
    #[serde(
        default,
        rename = "baseFontSize",
        skip_serializing_if = "Option::is_none"
    )]
    pub base_font_size: Option<u32>,
    /// Whether Ctrl+wheel over a note changes the font size for the session.
    #[serde(
        default,
        rename = "baseFontSizeAction",
        skip_serializing_if = "Option::is_none"
    )]
    pub base_font_size_action: Option<bool>,
    /// Interface font families, joined by bare commas, such as
    /// `Segoe UI,Arial`.
    #[serde(
        default,
        rename = "interfaceFontFamily",
        skip_serializing_if = "Option::is_none"
    )]
    pub interface_font_family: Option<String>,
    /// Text font families, joined by bare commas.
    #[serde(
        default,
        rename = "textFontFamily",
        skip_serializing_if = "Option::is_none"
    )]
    pub text_font_family: Option<String>,
    /// Monospace font families, joined by bare commas.
    #[serde(
        default,
        rename = "monospaceFontFamily",
        skip_serializing_if = "Option::is_none"
    )]
    pub monospace_font_family: Option<String>,
    /// CSS snippet file names that are enabled.
    #[serde(
        default,
        rename = "enabledCssSnippets",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled_css_snippets: Option<Vec<String>>,
    /// Whether the view header is shown.
    #[serde(
        default,
        rename = "showViewHeader",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_view_header: Option<bool>,
    /// Whether the ribbon is shown.
    #[serde(
        default,
        rename = "showRibbon",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_ribbon: Option<bool>,
    /// Whether the high-contrast accessibility palette is enabled.
    #[serde(
        default,
        rename = "highContrast",
        skip_serializing_if = "Option::is_none"
    )]
    pub high_contrast: Option<bool>,
    /// Whether native menus are used.
    #[serde(
        default,
        rename = "nativeMenus",
        skip_serializing_if = "Option::is_none"
    )]
    pub native_menus: Option<bool>,
    /// Whether the window is translucent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translucency: Option<bool>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::AppearanceConfig;
    use crate::settings::{parse_config, write_config};

    #[test]
    fn appearance_json_round_trips_the_bytes_obsidian_writes() {
        let observed = "{\n  \"theme\": \"obsidian\",\n  \"baseFontSize\": 16,\n  \"interfaceFontFamily\": \"Segoe UI,Arial\",\n  \"enabledCssSnippets\": [\n    \"wide-tables\"\n  ],\n  \"futureKey\": true\n}";
        let config: AppearanceConfig = parse_config(observed).unwrap();
        assert_eq!(config.base_font_size, Some(16));
        assert_eq!(
            config.interface_font_family.as_deref(),
            Some("Segoe UI,Arial")
        );
        assert_eq!(
            config.enabled_css_snippets,
            Some(vec!["wide-tables".to_string()])
        );
        assert_eq!(write_config(Some(observed), &config).unwrap(), observed);
    }

    #[test]
    fn a_fresh_appearance_file_writes_nothing() {
        assert_eq!(
            write_config(None, &AppearanceConfig::default()).unwrap(),
            "{}"
        );
    }

    #[test]
    fn high_contrast_round_trips_with_its_camel_case_key() {
        let observed = "{\"highContrast\": true}";
        let config: AppearanceConfig = parse_config(observed).unwrap();
        assert_eq!(config.high_contrast, Some(true));
        assert_eq!(
            write_config(Some(observed), &config).unwrap(),
            "{\n  \"highContrast\": true\n}"
        );
    }
}
