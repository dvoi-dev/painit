//! `backlink.json` and `workspace.json`: the Backlinks plugin option and
//! persisted per-pane UI state.
//!
//! Both documents follow Obsidian's sparse JSON shape: a missing key means
//! the default, and unknown keys survive in each type's `extra` map.

use std::collections::BTreeMap;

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
}
