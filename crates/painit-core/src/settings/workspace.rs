//! `backlink.json` and `workspace.json`: the Backlinks plugin option and
//! persisted per-pane UI state.
//!
//! Both documents follow Obsidian's sparse JSON shape: a missing key means
//! the default, and unknown keys survive in each type's `extra` map.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `backlink.json`: the Backlinks core plugin's options.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklinkConfig {
    /// Whether new note tabs show the backlinks block at the bottom.
    #[serde(
        default,
        rename = "backlinkInDocument",
        skip_serializing_if = "Option::is_none"
    )]
    pub backlink_in_document: Option<bool>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BacklinkConfig {
    /// Whether new tabs show backlinks at the bottom of notes.
    #[must_use]
    pub fn backlinks_in_document(&self) -> bool {
        self.backlink_in_document.unwrap_or(false)
    }
}

/// One pane's persisted state. Every field is optional so only values the
/// user changed are written, and unknown keys survive untouched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneState {
    /// Whether every result group starts collapsed.
    #[serde(
        default,
        rename = "collapseAll",
        skip_serializing_if = "Option::is_none"
    )]
    pub collapse_all: Option<bool>,
    /// Whether matches show the surrounding lines as well.
    #[serde(
        default,
        rename = "extraContext",
        skip_serializing_if = "Option::is_none"
    )]
    pub extra_context: Option<bool>,
    /// The sort order, matching the Files view's names.
    #[serde(default, rename = "sortOrder", skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<String>,
    /// Whether the pane shows nested items, such as the Tags pane hierarchy.
    #[serde(
        default,
        rename = "useHierarchy",
        skip_serializing_if = "Option::is_none"
    )]
    pub use_hierarchy: Option<bool>,
    /// Whether the filter field is on screen.
    #[serde(
        default,
        rename = "showSearch",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_search: Option<bool>,
    /// The text in the filter field.
    #[serde(
        default,
        rename = "searchQuery",
        skip_serializing_if = "Option::is_none"
    )]
    pub search_query: Option<String>,
    /// Whether the linked mentions section is folded.
    #[serde(
        default,
        rename = "backlinkCollapsed",
        skip_serializing_if = "Option::is_none"
    )]
    pub backlink_collapsed: Option<bool>,
    /// Whether the unlinked mentions section is folded.
    #[serde(
        default,
        rename = "unlinkedCollapsed",
        skip_serializing_if = "Option::is_none"
    )]
    pub unlinked_collapsed: Option<bool>,
    /// Whether this pane shows backlinks in its own document.
    ///
    /// Used by a note's in-document backlinks block; absent for panes that
    /// always show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<bool>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// `workspace.json`: persisted per-pane UI state for the vault.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// Pane state by a stable pane key, such as `backlinks` or
    /// `document:Notes/Plan.md`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub panes: BTreeMap<String, PaneState>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl WorkspaceConfig {
    /// Returns the stored state for `key`.
    #[must_use]
    pub fn pane(&self, key: &str) -> Option<&PaneState> {
        self.panes.get(key)
    }

    /// Stores `state` for `key`, replacing an earlier one.
    pub fn set_pane(&mut self, key: impl Into<String>, state: PaneState) {
        self.panes.insert(key.into(), state);
    }

    /// Returns the command ids hidden from the left ribbon.
    ///
    /// Obsidian keeps ribbon customisation in `workspace.json`: a
    /// `left-ribbon` pane (or top-level key) carries `hiddenItems`, whose keys
    /// are command ids the user removed from the ribbon. Both a map of
    /// `id -> true` and a list of ids are accepted so files written by
    /// different Obsidian versions still round-trip into the rail state.
    #[must_use]
    pub fn ribbon_hidden_items(&self) -> BTreeSet<String> {
        let mut hidden = BTreeSet::new();
        for pane_key in ["left-ribbon", "leftRibbon", "ribbon"] {
            if let Some(pane) = self.panes.get(pane_key)
                && let Some(items) = pane
                    .extra
                    .get("hiddenItems")
                    .or_else(|| pane.extra.get("hidden_items"))
            {
                collect_hidden_items(items, &mut hidden);
            }
            if let Some(value) = self.extra.get(pane_key)
                && let Some(items) = value
                    .get("hiddenItems")
                    .or_else(|| value.get("hidden_items"))
            {
                collect_hidden_items(items, &mut hidden);
            }
        }
        if let Some(items) = self
            .extra
            .get("hiddenItems")
            .or_else(|| self.extra.get("hidden_items"))
        {
            collect_hidden_items(items, &mut hidden);
        }
        hidden
    }

    /// Returns whether any command id in `command_ids` is hidden from the ribbon.
    #[must_use]
    pub fn ribbon_hides(&self, command_ids: &[&str]) -> bool {
        let hidden = self.ribbon_hidden_items();
        command_ids.iter().any(|command| hidden.contains(*command))
    }
}

fn collect_hidden_items(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, entry) in map {
                let hidden = match entry {
                    Value::Bool(hidden) => *hidden,
                    Value::String(text) => text == "true" || text == "1",
                    Value::Object(details) => details
                        .get("hidden")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    _ => false,
                };
                if hidden {
                    out.insert(key.clone());
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Some(id) = item.as_str() {
                    out.insert(id.to_owned());
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{BacklinkConfig, PaneState, WorkspaceConfig};
    use crate::settings::{parse_config, write_config};

    #[test]
    fn backlink_config_round_trips_and_keeps_unknown_keys() {
        let text = concat!(
            "{\n",
            "  \"backlinkInDocument\": true,\n",
            "  \"futureKey\": {\n",
            "    \"nested\": [\n",
            "      1,\n",
            "      2\n",
            "    ]\n",
            "  }\n",
            "}"
        );
        let config: BacklinkConfig = parse_config(text).unwrap();
        assert!(config.backlinks_in_document());
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let defaults = BacklinkConfig::default();
        assert!(!defaults.backlinks_in_document());
    }

    #[test]
    fn workspace_pane_state_round_trips_with_obsidian_keys() {
        let text = concat!(
            "{\n",
            "  \"panes\": {\n",
            "    \"backlinks\": {\n",
            "      \"collapseAll\": true,\n",
            "      \"extraContext\": true,\n",
            "      \"sortOrder\": \"byModifiedTime\",\n",
            "      \"showSearch\": true,\n",
            "      \"searchQuery\": \"plan\",\n",
            "      \"backlinkCollapsed\": false,\n",
            "      \"unlinkedCollapsed\": true\n",
            "    }\n",
            "  },\n",
            "  \"future\": 1\n",
            "}"
        );
        let config: WorkspaceConfig = parse_config(text).unwrap();
        let pane = config.pane("backlinks").expect("backlinks pane");
        assert_eq!(pane.collapse_all, Some(true));
        assert_eq!(pane.extra_context, Some(true));
        assert_eq!(pane.sort_order.as_deref(), Some("byModifiedTime"));
        assert_eq!(pane.show_search, Some(true));
        assert_eq!(pane.search_query.as_deref(), Some("plan"));
        assert_eq!(pane.backlink_collapsed, Some(false));
        assert_eq!(pane.unlinked_collapsed, Some(true));
        assert_eq!(write_config(Some(text), &config).unwrap(), text);

        let mut changed = config.clone();
        changed.set_pane(
            "document:Notes/A.md",
            PaneState {
                extra_context: Some(true),
                ..PaneState::default()
            },
        );
        let rendered = write_config(Some(text), &changed).unwrap();
        assert!(rendered.contains("\"document:Notes/A.md\""));
    }

    #[test]
    fn tag_pane_state_round_trips_with_obsidian_keys() {
        let text = concat!(
            "{\n",
            "  \"panes\": {\n",
            "    \"tags\": {\n",
            "      \"sortOrder\": \"frequency\",\n",
            "      \"useHierarchy\": false,\n",
            "      \"showSearch\": true,\n",
            "      \"searchQuery\": \"com\"\n",
            "    }\n",
            "  }\n",
            "}"
        );
        let config: WorkspaceConfig = parse_config(text).unwrap();
        let pane = config.pane("tags").expect("tags pane");
        assert_eq!(pane.sort_order.as_deref(), Some("frequency"));
        assert_eq!(pane.use_hierarchy, Some(false));
        assert_eq!(pane.show_search, Some(true));
        assert_eq!(pane.search_query.as_deref(), Some("com"));
        assert_eq!(write_config(Some(text), &config).unwrap(), text);
    }

    #[test]
    fn ribbon_hidden_items_read_from_workspace_panes_and_top_level() {
        let text = concat!(
            "{\n",
            "  \"panes\": {\n",
            "    \"left-ribbon\": {\n",
            "      \"hiddenItems\": {\n",
            "        \"graph:open\": true,\n",
            "        \"app:open-help\": false\n",
            "      }\n",
            "    }\n",
            "  },\n",
            "  \"leftRibbon\": {\n",
            "    \"hiddenItems\": [\n",
            "      \"command-palette:open\"\n",
            "    ]\n",
            "  }\n",
            "}"
        );
        let config: WorkspaceConfig = parse_config(text).unwrap();
        assert!(config.ribbon_hides(&["graph:open"]));
        assert!(!config.ribbon_hides(&["app:open-help"]));
        assert!(config.ribbon_hides(&["command-palette:open"]));
        assert!(!config.ribbon_hides(&["bookmarks:open"]));
        assert_eq!(write_config(Some(text), &config).unwrap(), text);
    }
}
