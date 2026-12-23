// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! `graph.json`: the graph view's filters, groups, display, and force
//! settings.
//!
//! The file lives in a vault's `.painit/` directory and keeps Obsidian's
//! shapes, so a value read from an existing vault applies unchanged. Unknown
//! keys, including the panel's `collapse-*` flags, are kept in `extra` so a
//! write does not drop a setting this crate does not know.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::settings::{ConfigError, render_config};

/// File name of `graph.json` inside the configuration directory.
pub const GRAPH_FILE: &str = "graph.json";

/// A color in `graph.json`: alpha plus a packed `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GraphColor {
    /// Alpha, 0 to 1.
    #[serde(default = "one")]
    pub a: f32,
    /// Packed `0xRRGGBB`.
    #[serde(default)]
    pub rgb: u32,
}

impl GraphColor {
    /// Creates an opaque color from a packed `0xRRGGBB`.
    #[must_use]
    pub const fn rgb(rgb: u32) -> Self {
        Self { a: 1.0, rgb }
    }
}

/// Returns `1.0` for a `GraphColor` without an `a` key.
const fn one() -> f32 {
    1.0
}

/// One entry of `colorGroups`: nodes matching a search query get a color.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraphColorGroup {
    /// The query matched against the note, or `#tag` for a tag.
    #[serde(default)]
    pub query: String,
    /// The color assigned to the first matching group.
    pub color: GraphColor,
    /// Unknown keys, kept in the file's order.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

/// `graph.json`: the global graph's filters, groups, display, and force
/// settings.
///
/// Every field is optional because Obsidian writes the file sparsely: a key
/// appears only once its value differs from the default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GraphConfig {
    /// The search filter that narrows the note set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// Whether tags become nodes.
    #[serde(default, rename = "showTags", skip_serializing_if = "Option::is_none")]
    pub show_tags: Option<bool>,
    /// Whether notes connect to folder nodes. A painit extension: folders are
    /// not part of Obsidian's graph, so the key is unknown there and preserved
    /// as-is.
    #[serde(
        default,
        rename = "showFolders",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_folders: Option<bool>,
    /// Whether attachments become nodes.
    #[serde(
        default,
        rename = "showAttachments",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_attachments: Option<bool>,
    /// Whether unresolved links become nodes.
    #[serde(
        default,
        rename = "hideUnresolved",
        skip_serializing_if = "Option::is_none"
    )]
    pub hide_unresolved: Option<bool>,
    /// Whether notes without an edge stay in the graph.
    #[serde(
        default,
        rename = "showOrphans",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_orphans: Option<bool>,
    /// Search queries and the colors their matching notes take.
    #[serde(default, rename = "colorGroups", skip_serializing_if = "Vec::is_empty")]
    pub color_groups: Vec<GraphColorGroup>,
    /// Whether edges draw an arrowhead.
    #[serde(default, rename = "showArrow", skip_serializing_if = "Option::is_none")]
    pub show_arrow: Option<bool>,
    /// How soon node labels fade out while zoomed away.
    #[serde(
        default,
        rename = "textFadeMultiplier",
        skip_serializing_if = "Option::is_none"
    )]
    pub text_fade_multiplier: Option<f32>,
    /// Node size multiplier.
    #[serde(
        default,
        rename = "nodeSizeMultiplier",
        skip_serializing_if = "Option::is_none"
    )]
    pub node_size_multiplier: Option<f32>,
    /// Link thickness multiplier.
    #[serde(
        default,
        rename = "lineSizeMultiplier",
        skip_serializing_if = "Option::is_none"
    )]
    pub line_size_multiplier: Option<f32>,
    /// The force pulling nodes toward the center.
    #[serde(
        default,
        rename = "centerStrength",
        skip_serializing_if = "Option::is_none"
    )]
    pub center_strength: Option<f32>,
    /// The force pushing nodes apart.
    #[serde(
        default,
        rename = "repelStrength",
        skip_serializing_if = "Option::is_none"
    )]
    pub repel_strength: Option<f32>,
    /// The force pulling linked nodes together.
    #[serde(
        default,
        rename = "linkStrength",
        skip_serializing_if = "Option::is_none"
    )]
    pub link_strength: Option<f32>,
    /// The distance a link tries to keep between its nodes.
    #[serde(
        default,
        rename = "linkDistance",
        skip_serializing_if = "Option::is_none"
    )]
    pub link_distance: Option<f32>,
    /// The saved camera scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    /// Whether the settings panel is collapsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close: Option<bool>,
    /// `collapse-*` flags and any key newer than this crate.
    #[serde(flatten)]
    pub extra: IndexMap<String, Value>,
}

impl GraphConfig {
    /// Returns whether tags become nodes.
    #[must_use]
    pub fn show_tags(&self) -> bool {
        self.show_tags.unwrap_or(false)
    }

    /// Returns whether notes connect to folder nodes.
    #[must_use]
    pub fn show_folders(&self) -> bool {
        self.show_folders.unwrap_or(false)
    }

    /// Returns whether attachments become nodes.
    #[must_use]
    pub fn show_attachments(&self) -> bool {
        self.show_attachments.unwrap_or(false)
    }

    /// Returns whether unresolved links are left out.
    #[must_use]
    pub fn hide_unresolved(&self) -> bool {
        self.hide_unresolved.unwrap_or(false)
    }

    /// Returns whether notes without an edge stay in the graph.
    #[must_use]
    pub fn show_orphans(&self) -> bool {
        self.show_orphans.unwrap_or(true)
    }

    /// Returns whether a `collapse-*` panel section is collapsed. Obsidian
    /// opens every section collapsed in a fresh vault.
    #[must_use]
    pub fn collapsed(&self, key: &str) -> bool {
        self.extra.get(key).and_then(Value::as_bool).unwrap_or(true)
    }

    /// Returns the config as the complete `graph.json` document Obsidian
    /// writes, defaults included and in its key order.
    #[must_use]
    pub fn full_document(&self) -> Value {
        let number = |value: Option<f32>, default: f32| value.unwrap_or(default);
        json!({
            "collapse-filter": self.collapsed("collapse-filter"),
            "search": self.search.clone().unwrap_or_default(),
            "showTags": self.show_tags(),
            "showFolders": self.show_folders(),
            "showAttachments": self.show_attachments(),
            "hideUnresolved": self.hide_unresolved(),
            "showOrphans": self.show_orphans(),
            "collapse-color-groups": self.collapsed("collapse-color-groups"),
            "colorGroups": self.color_groups,
            "collapse-display": self.collapsed("collapse-display"),
            "showArrow": self.show_arrow.unwrap_or(false),
            "textFadeMultiplier": number(self.text_fade_multiplier, 0.0),
            "nodeSizeMultiplier": number(self.node_size_multiplier, 1.0),
            "lineSizeMultiplier": number(self.line_size_multiplier, 1.0),
            "collapse-forces": self.collapsed("collapse-forces"),
            "centerStrength": number(self.center_strength, 0.518_713_26),
            "repelStrength": number(self.repel_strength, 10.0),
            "linkStrength": number(self.link_strength, 1.0),
            "linkDistance": number(self.link_distance, 250.0),
            "scale": number(self.scale, 1.0),
            "close": self.close.unwrap_or(false),
        })
    }

    /// Renders the config as `graph.json` text, two-space indented and
    /// without a trailing newline.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Json`] when the value cannot be serialized.
    pub fn render(&self) -> Result<String, ConfigError> {
        render_config(self)
    }
}

/// Parses `graph.json` text, keeping unknown keys in [`GraphConfig::extra`].
///
/// # Errors
///
/// Returns [`ConfigError::Json`] when the text is not valid JSON.
pub fn parse(text: &str) -> Result<GraphConfig, ConfigError> {
    crate::settings::parse_config(text)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index the fixed group list they just asserted on"
)]
mod tests {
    use super::{GRAPH_FILE, GraphColor, GraphColorGroup, parse};
    use crate::settings::DEFAULT_CONFIG_DIR;

    #[test]
    fn the_file_lives_in_the_painit_directory() {
        assert_eq!(GRAPH_FILE, "graph.json");
        assert_eq!(DEFAULT_CONFIG_DIR, ".painit");
    }

    #[test]
    fn sparse_keys_read_with_their_defaults() {
        let config = parse(
            r#"{"search":"alpha","showTags":true,"showOrphans":false,"collapse-filter":false}"#,
        )
        .expect("valid graph.json");
        assert_eq!(config.search.as_deref(), Some("alpha"));
        assert!(config.show_tags());
        assert!(!config.show_folders());
        assert!(!config.show_attachments());
        assert!(!config.hide_unresolved());
        assert!(!config.show_orphans());
        assert!(!config.collapsed("collapse-filter"));
        assert!(config.collapsed("collapse-forces"));
    }

    #[test]
    fn unknown_keys_round_trip() {
        let text = r#"{"search":"","futureKey":{"nested":1},"collapse-display":false}"#;
        let config = parse(text).expect("valid graph.json");
        assert_eq!(
            config
                .extra
                .get("futureKey")
                .and_then(|value| value.get("nested"))
                .and_then(serde_json::Value::as_i64),
            Some(1)
        );
        let rendered = config.render().expect("renders");
        assert!(rendered.contains("\"futureKey\""));
        assert!(rendered.contains("\"collapse-display\": false"));
    }

    #[test]
    fn a_full_document_has_every_observed_key() {
        let mut config =
            parse(r##"{"colorGroups":[{"query":"#project","color":{"a":0.5,"rgb":15132390}}]}"##)
                .expect("valid graph.json");
        config.search = Some("alpha".to_owned());
        let document = config.full_document();
        for key in [
            "collapse-filter",
            "search",
            "showTags",
            "showAttachments",
            "hideUnresolved",
            "showOrphans",
            "collapse-color-groups",
            "colorGroups",
            "collapse-display",
            "showArrow",
            "textFadeMultiplier",
            "nodeSizeMultiplier",
            "lineSizeMultiplier",
            "collapse-forces",
            "centerStrength",
            "repelStrength",
            "linkStrength",
            "linkDistance",
            "scale",
            "close",
        ] {
            assert!(document.get(key).is_some(), "missing {key}");
        }
        assert_eq!(document.get("search"), Some(&serde_json::json!("alpha")));
        assert_eq!(document.get("showOrphans"), Some(&serde_json::json!(true)));
    }

    #[test]
    fn color_groups_keep_the_file_order_and_alias() {
        let config = parse(
            r##"{"colorGroups":[{"query":"#a","color":{"rgb":1}},{"query":"#b","color":{"a":0.25,"rgb":2}}]}"##,
        )
        .expect("valid graph.json");
        assert_eq!(config.color_groups.len(), 2);
        assert_eq!(config.color_groups[0].color, GraphColor::rgb(1));
        assert_eq!(
            config.color_groups[1],
            GraphColorGroup {
                query: "#b".to_owned(),
                color: GraphColor { a: 0.25, rgb: 2 },
                extra: indexmap::IndexMap::new(),
            }
        );
    }
}
