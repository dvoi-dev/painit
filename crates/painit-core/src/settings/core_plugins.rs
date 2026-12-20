// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! `core-plugins.json`: which core plugins are enabled.
//!
//! Current Obsidian builds write a map of plugin id to enabled; older builds
//! wrote an array of enabled ids. Both are accepted. The map keeps the file's
//! order, because Obsidian writes plugins in its own registration order rather
//! than alphabetically.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// `core-plugins.json`, in either shape Obsidian has written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CorePlugins {
    /// Current builds: plugin id to enabled state.
    Map(IndexMap<String, bool>),
    /// Older builds: the ids that are enabled.
    List(Vec<String>),
}

impl CorePlugins {
    /// Whether the file enables `id`.
    ///
    /// A map says so explicitly; a list enables exactly the ids it names.
    #[must_use]
    pub fn is_enabled(&self, id: &str) -> bool {
        match self {
            Self::Map(map) => map.get(id).copied().unwrap_or(false),
            Self::List(list) => list.iter().any(|enabled| enabled == id),
        }
    }

    /// Enabled state from the file, or the fresh-vault default when the file
    /// does not mention the plugin.
    ///
    /// A list can only name enabled plugins, so an unlisted plugin is off,
    /// exactly as `is_enabled` reports it.
    #[must_use]
    pub fn is_enabled_or_default(this: Option<&Self>, plugin: &CorePlugin) -> bool {
        match this {
            Some(Self::Map(map)) => map.get(plugin.id).copied().unwrap_or(plugin.default_on),
            Some(Self::List(list)) => list.iter().any(|enabled| enabled == plugin.id),
            None => plugin.default_on,
        }
    }
}

/// A core plugin as Obsidian's Core plugins tab lists it, and whether a fresh
/// vault has it on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorePlugin {
    /// Stable plugin id, as used in `core-plugins.json`.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// One-line description.
    pub description: &'static str,
    /// Whether a fresh vault enables the plugin.
    pub default_on: bool,
}

/// The core plugins in the order Obsidian's Core plugins tab shows them.
pub const CORE_PLUGINS: &[CorePlugin] = &[
    CorePlugin {
        id: "audio-recorder",
        name: "Audio recorder",
        description: "Record audio notes and save them as attachments.",
        default_on: false,
    },
    CorePlugin {
        id: "backlink",
        name: "Backlinks",
        description: "Show links from other files to the current file. Backlinks can be shown in a separate view or at the bottom of the current file.",
        default_on: true,
    },
    CorePlugin {
        id: "bases",
        name: "Bases",
        description: "Create custom views that let you edit, sort, and filter files using their properties.",
        default_on: true,
    },
    CorePlugin {
        id: "bookmarks",
        name: "Bookmarks",
        description: "Save shortcuts to files, searches, headings, and graphs.",
        default_on: true,
    },
    CorePlugin {
        id: "canvas",
        name: "Canvas",
        description: "Arrange and connect notes on an infinite canvas.",
        default_on: true,
    },
    CorePlugin {
        id: "command-palette",
        name: "Command palette",
        description: "Use Cmd/Ctrl+P and begin typing to invoke a command.",
        default_on: true,
    },
    CorePlugin {
        id: "daily-notes",
        name: "Daily notes",
        description: "Create or open today's daily note.",
        default_on: true,
    },
    CorePlugin {
        id: "file-recovery",
        name: "File recovery",
        description: "Restore recent snapshots to recover from accidental data loss. Snapshots are only saved for Markdown files.",
        default_on: true,
    },
    CorePlugin {
        id: "file-explorer",
        name: "Files",
        description: "Browse the files and folders in your vault.",
        default_on: true,
    },
    CorePlugin {
        id: "footnotes",
        name: "Footnotes view",
        description: "Show a list of footnotes from the current note.",
        default_on: false,
    },
    CorePlugin {
        id: "git",
        name: "Git",
        description: "Track vault changes in Git and browse per-note version history and diffs.",
        default_on: true,
    },
    CorePlugin {
        id: "graph",
        name: "Graph view",
        description: "Visualize the relationships between your notes.",
        default_on: true,
    },
    CorePlugin {
        id: "note-composer",
        name: "Note composer",
        description: "Merge two notes or split one into two.",
        default_on: true,
    },
    CorePlugin {
        id: "outgoing-link",
        name: "Outgoing links",
        description: "Show outgoing links and detect unlinked mentions of other notes in the current note.",
        default_on: true,
    },
    CorePlugin {
        id: "outline",
        name: "Outline",
        description: "Show the table of contents for the current note.",
        default_on: true,
    },
    CorePlugin {
        id: "page-preview",
        name: "Page preview",
        description: "Hover an internal link to preview its content. In editor mode, press Ctrl/Cmd while hovering.",
        default_on: true,
    },
    CorePlugin {
        id: "properties",
        name: "Properties view",
        description: "Show the metadata for your files in the sidebar.",
        default_on: true,
    },
    CorePlugin {
        id: "publish",
        name: "Publish",
        description: "Host your notes online as a website, wiki or documentation.",
        default_on: false,
    },
    CorePlugin {
        id: "switcher",
        name: "Quick switcher",
        description: "Jump to other files with your keyboard.",
        default_on: true,
    },
    CorePlugin {
        id: "random-note",
        name: "Random note",
        description: "Open a random note to rediscover or review.",
        default_on: false,
    },
    CorePlugin {
        id: "global-search",
        name: "Search",
        description: "Search for a keyword in all the notes.",
        default_on: true,
    },
    CorePlugin {
        id: "slash-command",
        name: "Slash commands",
        description: "Trigger commands in the editor by using the forward slash key.",
        default_on: false,
    },
    CorePlugin {
        id: "slides",
        name: "Slides",
        description: "Create a presentation by using \"---\" to separate slides.",
        default_on: false,
    },
    CorePlugin {
        id: "sync",
        name: "Sync",
        description: "Synchronize your files through Obsidian Sync.",
        default_on: true,
    },
    CorePlugin {
        id: "tag-pane",
        name: "Tags view",
        description: "Show a list of all tags and their number of occurrences.",
        default_on: true,
    },
    CorePlugin {
        id: "templates",
        name: "Templates",
        description: "Insert template content from a folder of template files.",
        default_on: true,
    },
    CorePlugin {
        id: "zk-prefixer",
        name: "Unique note creator",
        description: "Create notes with unique timestamp prefixes, for workflows like zettelkasten or slip box.",
        default_on: false,
    },
    CorePlugin {
        id: "webviewer",
        name: "Web viewer",
        description: "Open external links to web pages inside Obsidian.",
        default_on: false,
    },
    CorePlugin {
        id: "word-count",
        name: "Word count",
        description: "Show word count in the status bar.",
        default_on: true,
    },
    CorePlugin {
        id: "workspaces",
        name: "Workspaces",
        description: "Save and load workspace layouts.",
        default_on: false,
    },
];

#[cfg(test)]
mod tests {
    use super::{CORE_PLUGINS, CorePlugin, CorePlugins};
    use crate::settings::parse_config;

    fn plugin(id: &str) -> CorePlugin {
        *CORE_PLUGINS
            .iter()
            .find(|plugin| plugin.id == id)
            .expect("the table should contain the plugin")
    }

    #[test]
    fn the_map_shape_reads_and_keeps_order() {
        let plugins: CorePlugins = parse_config(r#"{"backlink":false,"canvas":true}"#).unwrap();
        assert!(!plugins.is_enabled("backlink"));
        assert!(plugins.is_enabled("canvas"));
        assert!(!plugins.is_enabled("graph"));
        assert!(matches!(plugins, CorePlugins::Map(_)));
        if let CorePlugins::Map(map) = &plugins {
            assert_eq!(
                map.keys().map(String::as_str).collect::<Vec<_>>(),
                ["backlink", "canvas"]
            );
        }
    }

    #[test]
    fn the_list_shape_enables_only_the_ids_it_names() {
        let plugins: CorePlugins = parse_config(r#"["backlink","canvas"]"#).unwrap();
        assert!(plugins.is_enabled("backlink"));
        assert!(!plugins.is_enabled("graph"));
    }

    #[test]
    fn a_missing_file_falls_back_to_each_plugins_default() {
        assert!(CorePlugins::is_enabled_or_default(
            None,
            &plugin("backlink")
        ));
        assert!(!CorePlugins::is_enabled_or_default(
            None,
            &plugin("workspaces")
        ));
        let map: CorePlugins = parse_config(r#"{"backlink":false}"#).unwrap();
        assert!(!CorePlugins::is_enabled_or_default(
            Some(&map),
            &plugin("backlink")
        ));
        assert!(CorePlugins::is_enabled_or_default(
            Some(&map),
            &plugin("canvas")
        ));
        assert!(plugin("git").default_on);
        assert!(CorePlugins::is_enabled_or_default(None, &plugin("git")));
    }

    #[test]
    fn every_plugin_has_a_unique_id() {
        let mut ids: Vec<&str> = CORE_PLUGINS.iter().map(|plugin| plugin.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CORE_PLUGINS.len());
    }
}
