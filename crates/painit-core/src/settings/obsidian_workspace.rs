//! Converts between Obsidian's `workspace.json` layout and painit's compact
//! workspace layout.
//!
//! Obsidian stores the main area as a tree of `split`, `tabs`, and `leaf`
//! nodes. painit stores the same shape as `{"type":"leaf",...}` and
//! `{"type":"split",...}` values, which the UI writes with
//! `workspace_node_value` and restores with `restore_workspace_node`. Keeping
//! the conversion here makes it testable without a window or a filesystem.
//!
//! The conversion is deliberately tolerant: leaves painit cannot show (search,
//! file explorer, empty tabs) are skipped, and unknown keys in an existing
//! `workspace.json` document are preserved when painit writes its layout back.

use serde_json::{Map, Value, json};

use crate::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE};
use crate::note::has_markdown_extension;

/// Converts an Obsidian `workspace.json` document into painit's workspace
/// layout value.
///
/// Returns `None` when the document has no `main` tree or no open tabs painit
/// can show.
#[must_use]
pub fn obsidian_workspace_layout(document: &Value) -> Option<Value> {
    let main = document.get("main")?;
    let active = document.get("active").and_then(Value::as_str);
    obsidian_workspace_main_layout(main, active)
}

/// Converts one Obsidian `main` node into painit's workspace layout value.
///
/// `active` is the id of Obsidian's active leaf, when the document names one.
#[must_use]
pub fn obsidian_workspace_main_layout(main: &Value, active: Option<&str>) -> Option<Value> {
    convert_obsidian_node(main, active)
}

/// Converts painit's workspace layout value into an Obsidian `main` node.
///
/// The result is always a `split` node, matching the shape Obsidian writes for
/// its main area.
#[must_use]
pub fn obsidian_workspace_main(painit_root: &Value, active_note: Option<&str>) -> Value {
    obsidian_main(painit_root, active_note).0
}

/// Builds the `main` split and returns it with the focused leaf's id.
fn obsidian_main(painit_root: &Value, active_note: Option<&str>) -> (Value, Option<String>) {
    let mut ids = ObsidianIds::default();
    let mut active_leaf = None;
    let node = painit_node_to_obsidian(painit_root, active_note, &mut ids, &mut active_leaf);
    let main = match node.get("type").and_then(Value::as_str) {
        Some("split") => node,
        _ => json!({
            "id": ids.next(),
            "type": "split",
            "children": [node],
            "direction": "vertical",
        }),
    };
    (main, active_leaf)
}

/// Updates an Obsidian `workspace.json` document with painit's main workspace
/// layout, preserving every key painit does not own.
///
/// `document` is the file as it is on disk, or `None` when it does not exist.
/// `active_note` is the note in painit's focused tab, used to mark the active
/// Obsidian leaf and to order `lastOpenFiles`.
#[must_use]
pub fn update_obsidian_workspace(
    document: Option<&Value>,
    painit_root: &Value,
    active_note: Option<&str>,
) -> Value {
    let mut updated = match document {
        Some(Value::Object(object)) => Value::Object(object.clone()),
        _ => Value::Object(Map::new()),
    };
    let (main, active_leaf) = obsidian_main(painit_root, active_note);
    let Some(object) = updated.as_object_mut() else {
        return updated;
    };
    object.insert("main".to_owned(), main);
    if let Some(active) = active_leaf {
        object.insert("active".to_owned(), Value::String(active));
    }
    let recent = recent_files(object.get("lastOpenFiles"), painit_root, active_note);
    if !recent.is_empty() {
        object.insert(
            "lastOpenFiles".to_owned(),
            Value::Array(recent.into_iter().map(Value::String).collect()),
        );
    }
    updated
}

/// Converts one Obsidian node into painit's layout value.
fn convert_obsidian_node(node: &Value, active: Option<&str>) -> Option<Value> {
    match node.get("type").and_then(Value::as_str)? {
        "split" => {
            let children = node.get("children")?.as_array()?;
            let mut converted = children
                .iter()
                .filter_map(|child| convert_obsidian_node(child, active));
            let first = converted.next()?;
            let rest: Vec<Value> = converted.collect();
            if rest.is_empty() {
                return Some(first);
            }
            // Obsidian's `vertical` split draws a vertical divider, so its
            // children sit side by side; painit calls that a horizontal split.
            let axis = match node.get("direction").and_then(Value::as_str) {
                Some("horizontal") => "vertical",
                _ => "horizontal",
            };
            let mut result = rest.last()?.clone();
            for child in rest.iter().rev().skip(1) {
                result = json!({
                    "type": "split",
                    "axis": axis,
                    "first": child,
                    "second": result,
                });
            }
            Some(json!({
                "type": "split",
                "axis": axis,
                "first": first,
                "second": result,
            }))
        }
        "tabs" => {
            let children = node.get("children")?.as_array()?;
            let current = node.get("currentTab").and_then(Value::as_u64);
            let current = current.and_then(|index| usize::try_from(index).ok());
            convert_obsidian_tabs(children, active, current.unwrap_or(0))
        }
        "leaf" => convert_obsidian_tabs(std::slice::from_ref(node), active, 0),
        _ => None,
    }
}

/// Converts the leaves of one Obsidian `tabs` node into a painit leaf.
fn convert_obsidian_tabs(leaves: &[Value], active: Option<&str>, current: usize) -> Option<Value> {
    let mut tabs = Vec::new();
    let mut active_index = None;
    let mut current_index = None;
    for (position, leaf) in leaves.iter().enumerate() {
        let Some(tab) = convert_obsidian_leaf(leaf) else {
            continue;
        };
        let is_active = leaf.get("id").and_then(Value::as_str) == active
            || leaf
                .get("state")
                .and_then(|state| state.get("active"))
                .and_then(Value::as_bool)
                == Some(true);
        if is_active {
            active_index = Some(tabs.len());
        }
        if position == current {
            current_index = Some(tabs.len());
        }
        tabs.push(tab);
    }
    if tabs.is_empty() {
        return None;
    }
    Some(json!({
        "type": "leaf",
        "active": active_index.or(current_index).unwrap_or(0),
        "tabs": tabs,
    }))
}

/// Converts one Obsidian leaf into a painit tab.
fn convert_obsidian_leaf(leaf: &Value) -> Option<Value> {
    let state = leaf.get("state")?;
    let kind = state.get("type").and_then(Value::as_str)?;
    let inner = state.get("state");
    let (note, view) = match kind {
        "markdown" => {
            let file = inner?.get("file").and_then(Value::as_str)?;
            let view = if inner
                .and_then(|state| state.get("mode"))
                .and_then(Value::as_str)
                == Some("preview")
            {
                "preview"
            } else {
                "source"
            };
            (file.to_owned(), view)
        }
        "canvas" | "bases" | "pdf" => {
            let file = inner?.get("file").and_then(Value::as_str)?;
            (file.to_owned(), "source")
        }
        "graph" => (GRAPH_VIEW_NOTE_ID.to_owned(), "source"),
        _ => return None,
    };
    let title = state
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map_or_else(|| default_title(&note), str::to_owned);
    Some(json!({
        "note": note,
        "title": title,
        "view": view,
    }))
}

/// The title painit shows when an Obsidian leaf carries none.
fn default_title(note: &str) -> String {
    if note == GRAPH_VIEW_NOTE_ID {
        GRAPH_VIEW_TITLE.to_owned()
    } else {
        note.to_owned()
    }
}

/// Deterministic 16-character hex ids, the shape Obsidian writes.
#[derive(Debug, Default)]
struct ObsidianIds(u64);

impl ObsidianIds {
    fn next(&mut self) -> String {
        self.0 = self.0.saturating_add(1);
        format!("{:016x}", self.0)
    }
}

/// Converts one painit layout node into an Obsidian node.
fn painit_node_to_obsidian(
    node: &Value,
    active_note: Option<&str>,
    ids: &mut ObsidianIds,
    active_leaf: &mut Option<String>,
) -> Value {
    match node.get("type").and_then(Value::as_str) {
        Some("split") => {
            let direction = match node.get("axis").and_then(Value::as_str) {
                Some("vertical") => "horizontal",
                _ => "vertical",
            };
            let first = node.get("first").unwrap_or(&Value::Null);
            let second = node.get("second").unwrap_or(&Value::Null);
            json!({
                "id": ids.next(),
                "type": "split",
                "children": [
                    painit_node_to_obsidian(first, active_note, ids, active_leaf),
                    painit_node_to_obsidian(second, active_note, ids, active_leaf),
                ],
                "direction": direction,
            })
        }
        _ => painit_leaf_to_obsidian(node, active_note, ids, active_leaf),
    }
}

/// Converts one painit leaf into an Obsidian `tabs` node.
fn painit_leaf_to_obsidian(
    node: &Value,
    active_note: Option<&str>,
    ids: &mut ObsidianIds,
    active_leaf: &mut Option<String>,
) -> Value {
    let tabs: &[Value] = node
        .get("tabs")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let active = node
        .get("active")
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok())
        .or_else(|| {
            active_note.and_then(|note| {
                tabs.iter()
                    .position(|tab| tab.get("note").and_then(Value::as_str) == Some(note))
            })
        });
    let mut leaves = Vec::new();
    let mut current = 0;
    for (index, tab) in tabs.iter().enumerate() {
        let Some(note_id) = tab.get("note").and_then(Value::as_str) else {
            continue;
        };
        let title = tab
            .get("title")
            .and_then(Value::as_str)
            .map_or_else(|| default_title(note_id), str::to_owned);
        let view = tab.get("view").and_then(Value::as_str).unwrap_or("source");
        let is_active = active == Some(index);
        let id = ids.next();
        if is_active {
            current = leaves.len();
            // Every group has a visible tab; the focused note's one wins.
            if active_leaf.is_none() || active_note == Some(note_id) {
                *active_leaf = Some(id.clone());
            }
        }
        let (kind, inner, icon) = obsidian_leaf_state(note_id, view);
        leaves.push(json!({
            "id": id,
            "type": "leaf",
            "state": {
                "type": kind,
                "state": inner,
                "title": title,
                "icon": icon,
                "active": is_active,
            },
        }));
    }
    if leaves.is_empty() {
        let id = ids.next();
        return json!({
            "id": id,
            "type": "leaf",
            "state": {
                "type": "empty",
                "state": {},
                "title": "New tab",
                "icon": "lucide-file",
            },
        });
    }
    json!({
        "id": ids.next(),
        "type": "tabs",
        "children": leaves,
        "currentTab": current,
    })
}

/// Returns the Obsidian state type, inner state, and icon for one painit tab.
fn obsidian_leaf_state(note: &str, view: &str) -> (&'static str, Value, &'static str) {
    if note == GRAPH_VIEW_NOTE_ID {
        return ("graph", json!({}), "lucide-git-fork");
    }
    if has_extension(note, "canvas") {
        return ("canvas", json!({"file": note}), "lucide-layout-dashboard");
    }
    if has_extension(note, "base") {
        return ("bases", json!({"file": note}), "lucide-database");
    }
    if has_extension(note, "pdf") {
        return ("pdf", json!({"file": note}), "lucide-file-text");
    }
    let preview = view == "preview";
    (
        "markdown",
        json!({
            "file": note,
            "mode": if preview { "preview" } else { "source" },
            // `true` is Obsidian's raw source mode; painit edits in Live Preview.
            "source": false,
        }),
        "lucide-file",
    )
}

/// Whether `note` ends in `extension`, ignoring case.
fn has_extension(note: &str, extension: &str) -> bool {
    std::path::Path::new(note)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

/// Builds the updated `lastOpenFiles` list: open Markdown notes first, then
/// the existing history, without duplicates.
fn recent_files(
    existing: Option<&Value>,
    painit_root: &Value,
    active_note: Option<&str>,
) -> Vec<String> {
    let mut recent = Vec::new();
    if let Some(active) = active_note.filter(|note| is_markdown_note(note)) {
        recent.push(active.to_owned());
    }
    collect_markdown_notes(painit_root, &mut recent);
    if let Some(entries) = existing.and_then(Value::as_array) {
        for entry in entries {
            if let Some(path) = entry.as_str() {
                recent.push(path.to_owned());
            }
        }
    }
    let mut unique = Vec::new();
    for path in recent {
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    unique.truncate(10);
    unique
}

/// Appends the Markdown notes open in a painit layout, in tab order.
fn collect_markdown_notes(node: &Value, out: &mut Vec<String>) {
    match node.get("type").and_then(Value::as_str) {
        Some("split") => {
            if let Some(first) = node.get("first") {
                collect_markdown_notes(first, out);
            }
            if let Some(second) = node.get("second") {
                collect_markdown_notes(second, out);
            }
        }
        _ => {
            if let Some(tabs) = node.get("tabs").and_then(Value::as_array) {
                for tab in tabs {
                    if let Some(note) = tab.get("note").and_then(Value::as_str)
                        && is_markdown_note(note)
                    {
                        out.push(note.to_owned());
                    }
                }
            }
        }
    }
}

/// Whether `note` is a Markdown note rather than a view or attachment.
fn is_markdown_note(note: &str) -> bool {
    note != GRAPH_VIEW_NOTE_ID && has_markdown_extension(note)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index the fixed JSON fixtures they construct"
)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        obsidian_workspace_layout, obsidian_workspace_main, obsidian_workspace_main_layout,
        update_obsidian_workspace,
    };
    use crate::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE};

    fn obsidian_document() -> Value {
        json!({
            "main": {
                "id": "main",
                "type": "split",
                "direction": "vertical",
                "children": [
                    {
                        "id": "left-tabs",
                        "type": "tabs",
                        "children": [
                            {
                                "id": "alpha-leaf",
                                "type": "leaf",
                                "state": {
                                    "type": "markdown",
                                    "state": {"file": "Notes/Alpha.md", "mode": "source", "source": true},
                                    "title": "Alpha",
                                    "active": true
                                }
                            },
                            {
                                "id": "beta-leaf",
                                "type": "leaf",
                                "state": {
                                    "type": "markdown",
                                    "state": {"file": "Notes/Beta.md", "mode": "preview", "source": false},
                                    "title": "Beta"
                                }
                            }
                        ]
                    },
                    {
                        "id": "right-split",
                        "type": "split",
                        "direction": "horizontal",
                        "children": [
                            {
                                "id": "board-leaf",
                                "type": "leaf",
                                "state": {
                                    "type": "canvas",
                                    "state": {"file": "Boards/ideas.canvas"},
                                    "title": "ideas"
                                }
                            },
                            {
                                "id": "graph-leaf",
                                "type": "leaf",
                                "state": {"type": "graph", "state": {}, "title": "Graph"}
                            }
                        ]
                    }
                ]
            },
            "left": {"id": "left", "type": "split", "children": [], "direction": "vertical"},
            "active": "alpha-leaf",
            "lastOpenFiles": ["Notes/Gamma.md", "Notes/Alpha.md"]
        })
    }

    #[test]
    fn an_obsidian_workspace_becomes_painits_layout() {
        let layout = obsidian_workspace_layout(&obsidian_document()).expect("layout");
        assert_eq!(layout["type"], "split");
        assert_eq!(layout["axis"], "horizontal");
        let left = &layout["first"];
        assert_eq!(left["type"], "leaf");
        assert_eq!(left["active"], 0);
        assert_eq!(left["tabs"][0]["note"], "Notes/Alpha.md");
        assert_eq!(left["tabs"][0]["view"], "source");
        assert_eq!(left["tabs"][1]["note"], "Notes/Beta.md");
        assert_eq!(left["tabs"][1]["view"], "preview");
        let right = &layout["second"];
        assert_eq!(right["type"], "split");
        assert_eq!(right["axis"], "vertical");
        assert_eq!(right["first"]["tabs"][0]["note"], "Boards/ideas.canvas");
        assert_eq!(right["second"]["tabs"][0]["note"], GRAPH_VIEW_NOTE_ID);
        assert_eq!(right["second"]["tabs"][0]["title"], "Graph");
    }

    #[test]
    fn a_workspace_without_showable_tabs_is_none() {
        let document = json!({
            "main": {
                "id": "main",
                "type": "split",
                "direction": "vertical",
                "children": [{
                    "id": "search",
                    "type": "leaf",
                    "state": {"type": "search", "state": {}}
                }]
            }
        });
        assert!(obsidian_workspace_layout(&document).is_none());
        assert!(obsidian_workspace_layout(&json!({})).is_none());
    }

    #[test]
    fn a_painit_layout_becomes_an_obsidian_main_tree() {
        let painit = json!({
            "type": "split",
            "axis": "horizontal",
            "first": {
                "type": "leaf",
                "active": 1,
                "tabs": [
                    {"note": "Notes/Alpha.md", "title": "Alpha", "view": "source"},
                    {"note": "Notes/Beta.md", "title": "Beta", "view": "preview"}
                ]
            },
            "second": {
                "type": "leaf",
                "active": 0,
                "tabs": [
                    {"note": GRAPH_VIEW_NOTE_ID, "title": GRAPH_VIEW_TITLE, "view": "source"}
                ]
            }
        });
        let main = obsidian_workspace_main(&painit, Some("Notes/Beta.md"));
        assert_eq!(main["type"], "split");
        assert_eq!(main["direction"], "vertical");
        let left = &main["children"][0];
        assert_eq!(left["type"], "tabs");
        assert_eq!(left["children"][0]["state"]["type"], "markdown");
        assert_eq!(
            left["children"][0]["state"]["state"]["file"],
            "Notes/Alpha.md"
        );
        assert_eq!(left["children"][0]["state"]["state"]["source"], false);
        assert_eq!(left["children"][1]["state"]["state"]["mode"], "preview");
        assert_eq!(left["children"][1]["state"]["active"], true);
        let right = &main["children"][1];
        assert_eq!(right["children"][0]["state"]["type"], "graph");
        assert_eq!(right["children"][0]["state"]["title"], GRAPH_VIEW_TITLE);
    }

    #[test]
    fn updating_a_document_keeps_other_keys_and_refreshes_recent_files() {
        let existing = obsidian_document();
        let painit = json!({
            "type": "leaf",
            "active": 0,
            "tabs": [
                {"note": "Notes/Beta.md", "title": "Beta", "view": "source"},
                {"note": "Boards/ideas.canvas", "title": "ideas", "view": "source"}
            ]
        });
        let updated = update_obsidian_workspace(Some(&existing), &painit, Some("Notes/Beta.md"));
        assert_eq!(updated["left"], existing["left"]);
        assert_eq!(updated["main"]["type"], "split");
        assert_eq!(updated["main"]["children"][0]["type"], "tabs");
        let active = updated["active"].as_str().expect("active leaf id");
        assert_eq!(updated["main"]["children"][0]["children"][0]["id"], active);
        assert_eq!(
            updated["lastOpenFiles"],
            json!(["Notes/Beta.md", "Notes/Gamma.md", "Notes/Alpha.md"])
        );
    }

    #[test]
    fn a_saved_obsidian_workspace_layout_converts_from_main() {
        let saved = json!({
            "main": {
                "id": "main",
                "type": "split",
                "direction": "vertical",
                "children": [{
                    "id": "tabs",
                    "type": "tabs",
                    "children": [{
                        "id": "leaf",
                        "type": "leaf",
                        "state": {
                            "type": "markdown",
                            "state": {"file": "Notes/Alpha.md", "mode": "source"},
                            "title": "Alpha"
                        }
                    }]
                }]
            }
        });
        let layout = obsidian_workspace_layout(&saved).expect("saved layout");
        assert_eq!(layout["tabs"][0]["note"], "Notes/Alpha.md");
        assert_eq!(
            obsidian_workspace_main_layout(&saved["main"], None).expect("main"),
            layout
        );
    }

    #[test]
    fn each_tab_group_keeps_its_visible_tab_and_the_focused_one_is_active() {
        let leaf = |notes: [&str; 2]| {
            json!({
                "type": "leaf",
                "active": 1,
                "tabs": [{"note": notes[0]}, {"note": notes[1]}]
            })
        };
        let painit = json!({
            "type": "split",
            "axis": "horizontal",
            "first": leaf(["a.md", "b.md"]),
            "second": leaf(["c.md", "d.md"])
        });
        let written = update_obsidian_workspace(None, &painit, Some("b.md"));
        let groups = &written["main"]["children"];
        assert_eq!(groups[0]["currentTab"], 1);
        assert_eq!(groups[1]["currentTab"], 1);
        assert_eq!(written["active"], groups[0]["children"][1]["id"]);
        let read = obsidian_workspace_layout(&written).expect("layout");
        assert_eq!(read["first"]["active"], 1);
        assert_eq!(read["second"]["active"], 1);
    }

    #[test]
    fn an_empty_painit_workspace_writes_an_empty_obsidian_leaf() {
        let painit = json!({"type": "leaf", "active": 0, "tabs": []});
        let main = obsidian_workspace_main(&painit, None);
        assert_eq!(main["type"], "split");
        assert_eq!(main["children"][0]["state"]["type"], "empty");
    }
}
