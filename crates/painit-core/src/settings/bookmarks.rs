//! `.painit/bookmarks.json`, the Bookmarks core plugin's file.
//!
//! The file is `{"items": [...]}`, two-space indented, no trailing newline,
//! with new items appended at the end. Every item carries `type` then `ctime`
//! (Unix milliseconds) and then what its type needs. An item is kept as the
//! JSON object it was read as, so an item this crate did not touch is written
//! back key for key, unknown keys included; only items this crate makes are
//! laid out here, in the order the format writes them.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value, json};

/// One bookmark: a `file` (optionally to a `#Heading` or `#^block`), a
/// `search`, the `graph`, a `folder`, a `url`, or a `group` of bookmarks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark(Map<String, Value>);

impl Bookmark {
    fn new(kind: &str, ctime: i64) -> Self {
        let mut map = Map::new();
        map.insert("type".into(), json!(kind));
        map.insert("ctime".into(), json!(ctime));
        Self(map)
    }

    fn with_title(mut self, title: Option<&str>) -> Self {
        if let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) {
            self.0.insert("title".into(), json!(title));
        }
        self
    }

    /// A note, or a heading or block in one when `subpath` is `#Heading`
    /// or `#^id`.
    #[must_use]
    pub fn file(path: &str, subpath: Option<&str>, title: Option<&str>, ctime: i64) -> Self {
        let mut b = Self::new("file", ctime);
        b.0.insert("path".into(), json!(path));
        if let Some(sub) = subpath.filter(|s| !s.is_empty()) {
            b.0.insert("subpath".into(), json!(sub));
        }
        b.with_title(title)
    }

    #[must_use]
    pub fn folder(path: &str, title: Option<&str>, ctime: i64) -> Self {
        let mut b = Self::new("folder", ctime);
        b.0.insert("path".into(), json!(path));
        b.with_title(title)
    }

    #[must_use]
    pub fn search(query: &str, title: Option<&str>, ctime: i64) -> Self {
        let mut b = Self::new("search", ctime);
        b.0.insert("query".into(), json!(query));
        b.with_title(title)
    }

    /// The graph with its whole option set, as the format saves it: the title
    /// is always written (`Untitled Graph` when the field was left alone).
    #[must_use]
    pub fn graph(title: &str, options: Value, ctime: i64) -> Self {
        let mut b = Self::new("graph", ctime);
        b.0.insert(
            "title".into(),
            json!(if title.trim().is_empty() {
                "Untitled Graph"
            } else {
                title.trim()
            }),
        );
        b.0.insert("options".into(), options);
        b
    }

    /// A `url` item, as the plugin API adds one (the UI path is unprobed).
    #[must_use]
    pub fn website(url: &str, title: Option<&str>, ctime: i64) -> Self {
        let mut b = Self::new("url", ctime);
        b.0.insert("url".into(), json!(url));
        b.with_title(title)
    }

    /// A group: `items` before `title`, as "Bookmark all tabs" writes it.
    #[must_use]
    pub fn group(title: Option<&str>, items: Vec<Self>, ctime: i64) -> Self {
        let mut b = Self::new("group", ctime);
        b.0.insert(
            "items".into(),
            Value::Array(items.into_iter().map(|i| Value::Object(i.0)).collect()),
        );
        b.with_title(title)
    }

    #[must_use]
    pub fn from_value(value: &Value) -> Option<Self> {
        value.as_object().map(|m| Self(m.clone()))
    }

    #[must_use]
    pub fn as_value(&self) -> Value {
        Value::Object(self.0.clone())
    }

    fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(Value::as_str)
    }

    #[must_use]
    pub fn kind(&self) -> &str {
        self.str("type").unwrap_or("")
    }

    #[must_use]
    pub fn ctime(&self) -> i64 {
        self.0.get("ctime").and_then(Value::as_i64).unwrap_or(0)
    }

    #[must_use]
    pub fn path(&self) -> Option<&str> {
        self.str("path")
    }

    #[must_use]
    pub fn subpath(&self) -> Option<&str> {
        self.str("subpath")
    }

    #[must_use]
    pub fn query(&self) -> Option<&str> {
        self.str("query")
    }

    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.str("url")
    }

    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.str("title")
    }

    /// A group's bookmarks; empty for anything else.
    #[must_use]
    pub fn items(&self) -> Vec<Self> {
        self.0
            .get("items")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items.iter().filter_map(Self::from_value).collect()
            })
    }

    /// A title typed on the row or in "Edit bookmark": written as `title`,
    /// in its place when the item has one and after everything else when
    /// it has not — `Beta.md` renamed on the row came back
    /// `type, ctime, path, title` (2026-11-07 probe, `s12`).
    pub fn set_title(&mut self, title: &str) {
        self.0.insert("title".into(), json!(title));
    }

    /// Takes the title out, so the item shows its default name again.
    pub fn clear_title(&mut self) {
        self.0.shift_remove("title");
    }

    pub fn set_items(&mut self, items: Vec<Self>) {
        self.0.insert(
            "items".into(),
            Value::Array(items.into_iter().map(|i| Value::Object(i.0)).collect()),
        );
    }

    /// Whether this is the plain bookmark of `path` — the whole note, not a
    /// heading or block in it.
    #[must_use]
    pub fn is_file(&self, path: &str) -> bool {
        self.kind() == "file" && self.path() == Some(path) && self.subpath().is_none()
    }

    /// What the pane shows: the title when one was given, else what the format
    /// falls back to — `Note`, `Note#Heading`, `Note#^id`, the query, the
    /// folder path, the url.
    #[must_use]
    pub fn display_title(&self) -> String {
        if let Some(title) = self.title().filter(|t| !t.is_empty()) {
            return title.to_string();
        }
        match self.kind() {
            "file" => {
                let path = self.path().unwrap_or("");
                let name = path.rsplit('/').next().unwrap_or(path);
                let name = crate::note::strip_markdown_extension(name);
                format!("{name}{}", self.subpath().unwrap_or(""))
            }
            "folder" => self.path().unwrap_or("").to_string(),
            "search" => self.query().unwrap_or("").to_string(),
            "url" => self.url().unwrap_or("").to_string(),
            "graph" => "Untitled Graph".to_string(),
            _ => String::new(),
        }
    }
}

/// The file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bookmarks {
    pub items: Vec<Bookmark>,
    /// Keys beside `items`, kept for the round trip.
    extra: Map<String, Value>,
}

impl Bookmarks {
    #[must_use]
    pub fn from_value(value: &Value) -> Self {
        let Some(object) = value.as_object() else {
            return Self::default();
        };
        let items = object
            .get("items")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items.iter().filter_map(Bookmark::from_value).collect()
            });
        let extra = object
            .iter()
            .filter(|(k, _)| k.as_str() != "items")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Self { items, extra }
    }

    #[must_use]
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert(
            "items".into(),
            Value::Array(self.items.iter().map(Bookmark::as_value).collect()),
        );
        for (k, v) in &self.extra {
            object.insert(k.clone(), v.clone());
        }
        Value::Object(object)
    }

    /// The bytes the format writes: two-space indented, no trailing newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.to_value())
            .unwrap_or_else(|_| "{\n  \"items\": []\n}".into())
    }

    pub fn push(&mut self, item: Bookmark) {
        self.items.push(item);
    }

    /// Whether `path` has a plain file bookmark anywhere, groups included.
    #[must_use]
    pub fn has_file(&self, path: &str) -> bool {
        fn any(items: &[Bookmark], path: &str) -> bool {
            items
                .iter()
                .any(|i| i.is_file(path) || (i.kind() == "group" && any(&i.items(), path)))
        }
        any(&self.items, path)
    }

    /// Takes out the plain file bookmark of `path` that was added last
    /// (the one a lookup by path lands on), wherever it sits.
    /// Returns whether one was found.
    #[must_use]
    pub fn remove_last_file(&mut self, path: &str) -> bool {
        fn remove(items: &mut Vec<Bookmark>, path: &str) -> bool {
            // Groups first in reverse order, so the deepest latest member
            // goes before an earlier top-level one.
            for ix in (0..items.len()).rev() {
                let Some(item) = items.get_mut(ix) else {
                    continue;
                };
                if item.kind() == "group" {
                    let mut members = item.items();
                    if remove(&mut members, path) {
                        item.set_items(members);
                        return true;
                    }
                } else if item.is_file(path) {
                    items.remove(ix);
                    return true;
                }
            }
            false
        }
        remove(&mut self.items, path)
    }

    /// The bookmark at `at`, a path of indexes into groups.
    #[must_use]
    pub fn get(&self, at: &[usize]) -> Option<Bookmark> {
        let (first, rest) = at.split_first()?;
        let mut item = self.items.get(*first)?.clone();
        for ix in rest {
            item = item.items().get(*ix)?.clone();
        }
        Some(item)
    }

    /// Changes the bookmark at `at` in place; false when there is none.
    pub fn update_at(&mut self, at: &[usize], change: impl FnOnce(&mut Bookmark)) -> bool {
        fn update(
            items: &mut [Bookmark],
            at: &[usize],
            change: impl FnOnce(&mut Bookmark),
        ) -> bool {
            match at {
                [] => false,
                [ix] => items.get_mut(*ix).is_some_and(|item| {
                    change(item);
                    true
                }),
                [ix, rest @ ..] => {
                    let Some(group) = items.get_mut(*ix) else {
                        return false;
                    };
                    let mut members = group.items();
                    let done = update(&mut members, rest, change);
                    if done {
                        group.set_items(members);
                    }
                    done
                }
            }
        }
        update(&mut self.items, at, change)
    }

    /// Puts `item` at `at`: the last index is its position in the list the
    /// rest of the path names (the top level, or a group's items), clamped
    /// to that list's end. False when the path does not name a group.
    pub fn insert_at(&mut self, at: &[usize], item: Bookmark) -> bool {
        fn insert(items: &mut Vec<Bookmark>, at: &[usize], item: Bookmark) -> bool {
            match at {
                [] => false,
                [ix] => {
                    items.insert((*ix).min(items.len()), item);
                    true
                }
                [ix, rest @ ..] => {
                    let Some(group) = items.get_mut(*ix).filter(|g| g.kind() == "group") else {
                        return false;
                    };
                    let mut members = group.items();
                    let done = insert(&mut members, rest, item);
                    if done {
                        group.set_items(members);
                    }
                    done
                }
            }
        }
        insert(&mut self.items, at, item)
    }

    /// Moves the bookmark at `from` so it lands at `to`, where `to` is an
    /// insertion path read against the list *before* the move (what a drop
    /// indicator points at). A group cannot go inside itself. Returns the
    /// path the item ends up at, or `None` when nothing moved.
    pub fn move_item(&mut self, from: &[usize], to: &[usize]) -> Option<Vec<usize>> {
        if from.is_empty() || to.is_empty() || to.starts_with(from) && to.len() > from.len() {
            return None;
        }
        // Taking `from` out shifts every later sibling, and anything inside
        // them, one place up.
        let mut target = to.to_vec();
        let depth = from.len() - 1;
        let shifted = target.len() > depth
            && target.get(..depth) == from.get(..depth)
            && target
                .get(depth)
                .zip(from.get(depth))
                .is_some_and(|(target_index, from_index)| target_index > from_index);
        if shifted && let Some(index) = target.get_mut(depth) {
            *index = index.saturating_sub(1);
        }
        let item = self.remove_at(from)?;
        if self.insert_at(&target, item.clone()) {
            Some(target)
        } else {
            self.insert_at(from, item);
            None
        }
    }

    /// Whether any `file` or `folder` item points at `path` or inside it,
    /// so a rename that touches no bookmark writes nothing.
    #[must_use]
    pub fn has_path_under(&self, path: &str) -> bool {
        self.clone().rename_path(path, path)
    }

    /// Follows a rename: every `file` and `folder` item whose path is `from`,
    /// or lies inside it when `from` is a folder, takes the new path, its
    /// subpath, title and key order untouched. Covers a note renamed and moved,
    /// its heading and block bookmarks, a folder renamed and moved with a note
    /// inside it in a group, and an attachment; a delete is left alone. Returns
    /// whether anything changed.
    pub fn rename_path(&mut self, from: &str, to: &str) -> bool {
        fn walk(items: &mut [Bookmark], from: &str, to: &str) -> bool {
            let mut changed = false;
            for item in items.iter_mut() {
                match item.kind() {
                    "file" | "folder" => {
                        let Some(path) = item.path() else { continue };
                        let new = if path == from {
                            Some(to.to_string())
                        } else {
                            path.strip_prefix(from)
                                .filter(|rest| rest.starts_with('/'))
                                .map(|rest| format!("{to}{rest}"))
                        };
                        if let Some(new) = new {
                            item.0.insert("path".into(), json!(new));
                            changed = true;
                        }
                    }
                    "group" => {
                        let mut members = item.items();
                        if walk(&mut members, from, to) {
                            item.set_items(members);
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
            changed
        }
        walk(&mut self.items, from, to)
    }

    /// Removes the bookmark at `at`, a path of indexes into groups.
    pub fn remove_at(&mut self, at: &[usize]) -> Option<Bookmark> {
        fn remove(items: &mut Vec<Bookmark>, at: &[usize]) -> Option<Bookmark> {
            match at {
                [] => None,
                [ix] => (*ix < items.len()).then(|| items.remove(*ix)),
                [ix, rest @ ..] => {
                    let group = items.get_mut(*ix)?;
                    let mut members = group.items();
                    let removed = remove(&mut members, rest)?;
                    group.set_items(members);
                    Some(removed)
                }
            }
        }
        remove(&mut self.items, at)
    }
}

impl Serialize for Bookmarks {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Bookmarks {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::from_value(&value))
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::use_self,
    reason = "tests index fixed fixtures and name concrete types for readability"
)]
mod tests {
    use super::*;

    /// The file captured on 2026-10-20 after the probe's commands,
    /// key order and all.
    const OBSERVED: &str = r##"{
  "items": [
    {
      "type": "file",
      "ctime": 1792522156931,
      "path": "A.md"
    },
    {
      "type": "file",
      "ctime": 1792522164382,
      "path": "A.md",
      "subpath": "#Second heading"
    },
    {
      "type": "search",
      "ctime": 1792522171543,
      "query": "alpha"
    },
    {
      "type": "group",
      "ctime": 1792522177407,
      "items": [
        {
          "type": "file",
          "ctime": 1792522176901,
          "path": "B.md"
        },
        {
          "type": "file",
          "ctime": 1792522176901,
          "path": "A.md"
        }
      ],
      "title": "October 20, 2026 1:49 PM"
    },
    {
      "type": "folder",
      "path": "sub",
      "ctime": 1792522178621,
      "pluginKey": true
    }
  ]
}"##;

    #[test]
    fn the_observed_file_round_trips_byte_for_byte() {
        let parsed: Bookmarks = serde_json::from_str(OBSERVED).unwrap();
        assert_eq!(parsed.items.len(), 5);
        assert_eq!(parsed.to_json(), OBSERVED);
    }

    #[test]
    fn new_items_take_obsidians_key_order() {
        let keys = |b: &Bookmark| b.0.keys().cloned().collect::<Vec<_>>();
        assert_eq!(
            keys(&Bookmark::file("A.md", Some("#^b56db2"), None, 1)),
            ["type", "ctime", "path", "subpath"]
        );
        assert_eq!(
            keys(&Bookmark::file("A.md", None, Some("  "), 1)),
            ["type", "ctime", "path"]
        );
        assert_eq!(
            keys(&Bookmark::search("alpha", None, 1)),
            ["type", "ctime", "query"]
        );
        assert_eq!(
            keys(&Bookmark::graph("", json!({}), 1)),
            ["type", "ctime", "title", "options"]
        );
        assert_eq!(
            keys(&Bookmark::group(Some("Today"), vec![], 1)),
            ["type", "ctime", "items", "title"]
        );
        assert_eq!(
            Bookmark::graph(" ", json!({}), 1).title(),
            Some("Untitled Graph")
        );
    }

    #[test]
    fn display_titles_fall_back_the_way_the_pane_shows_them() {
        assert_eq!(
            Bookmark::file("sub/A.md", None, None, 1).display_title(),
            "A"
        );
        assert_eq!(
            Bookmark::file("sub/A.MD", None, None, 1).display_title(),
            "A"
        );
        assert_eq!(
            Bookmark::file("sub/A.md.md", None, None, 1).display_title(),
            "A.md"
        );
        assert_eq!(
            Bookmark::file("A.md", Some("#^b56db2"), None, 1).display_title(),
            "A#^b56db2"
        );
        assert_eq!(
            Bookmark::file("A.md", None, Some("Mine"), 1).display_title(),
            "Mine"
        );
        assert_eq!(Bookmark::search("alpha", None, 1).display_title(), "alpha");
        assert_eq!(Bookmark::folder("sub", None, 1).display_title(), "sub");
    }

    #[test]
    fn removing_the_last_file_bookmark_reaches_into_groups_and_leaves_the_older_one() {
        let mut parsed: Bookmarks = serde_json::from_str(OBSERVED).unwrap();
        assert!(parsed.has_file("A.md"));
        assert!(parsed.remove_last_file("A.md"));
        // The copy inside the group went; the top-level one and the heading stayed.
        assert_eq!(parsed.items[3].items().len(), 1);
        assert!(parsed.items[0].is_file("A.md"));
        assert!(parsed.remove_last_file("A.md"));
        assert!(!parsed.has_file("A.md"));
        assert!(!parsed.remove_last_file("A.md"));
        assert_eq!(
            parsed
                .remove_at(&[2, 0])
                .map(|b| b.path().unwrap().to_string()),
            Some("B.md".into())
        );
        assert!(parsed.remove_at(&[9]).is_none());
    }

    /// The probe's vault, cut down: Alpha, Gamma, then Group one holding
    /// Beta and a nested group.
    fn sample() -> Bookmarks {
        let mut b = Bookmarks::default();
        b.push(Bookmark::file("Alpha.md", None, None, 1));
        b.push(Bookmark::file("Gamma.md", None, None, 2));
        b.push(Bookmark::group(
            Some("Group one"),
            vec![
                Bookmark::file("Beta.md", None, None, 3),
                Bookmark::group(Some("Nested"), vec![], 4),
            ],
            5,
        ));
        b
    }

    fn titles(items: &[Bookmark]) -> Vec<String> {
        items.iter().map(Bookmark::display_title).collect()
    }

    /// A title typed on the row lands after `path` on an item that had
    /// none, which is the order written for `Beta.md` renamed on its
    /// row, and replaces a group's title where it stands.
    #[test]
    fn a_title_set_on_a_row_goes_last_or_stays_in_place() {
        let mut b = sample();
        assert!(b.update_at(&[2, 0], |i| i.set_title("Beta renamed")));
        let beta = b.get(&[2, 0]).unwrap().as_value();
        let keys: Vec<&String> = beta.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["type", "ctime", "path", "title"]);
        assert!(b.update_at(&[2], |i| i.set_title("Renamed group")));
        let group = b.get(&[2]).unwrap().as_value();
        let keys: Vec<&String> = group.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["type", "ctime", "items", "title"]);
        assert_eq!(b.get(&[2, 0]).unwrap().display_title(), "Beta renamed");
        assert!(!b.update_at(&[7], |i| i.set_title("x")));
    }

    /// Dropped above a row, an item takes that row's place; dropped on a
    /// group it becomes the group's first member, which is where
    /// `Image.png` landed when the probe dropped it on "Group one".
    #[test]
    fn a_drop_above_a_row_or_onto_a_group_lands_where_obsidian_put_it() {
        let mut b = sample();
        assert_eq!(b.move_item(&[1], &[0]), Some(vec![0]));
        assert_eq!(titles(&b.items), ["Gamma", "Alpha", "Group one"]);
        let mut b = sample();
        assert_eq!(b.move_item(&[0], &[2, 0]), Some(vec![1, 0]));
        assert_eq!(titles(&b.items), ["Gamma", "Group one"]);
        assert_eq!(titles(&b.items[1].items()), ["Alpha", "Beta", "Nested"]);
        // Out of a group to the top level, below everything.
        let mut b = sample();
        assert_eq!(b.move_item(&[2, 0], &[3]), Some(vec![3]));
        assert_eq!(titles(&b.items), ["Alpha", "Gamma", "Group one", "Beta"]);
        // Later in the same list: the gap it leaves is closed first.
        let mut b = sample();
        assert_eq!(b.move_item(&[0], &[2]), Some(vec![1]));
        assert_eq!(titles(&b.items), ["Gamma", "Alpha", "Group one"]);
    }

    #[test]
    fn a_group_cannot_be_dropped_inside_itself() {
        let mut b = sample();
        let before = b.clone();
        assert_eq!(b.move_item(&[2], &[2, 1, 0]), None);
        assert_eq!(b.move_item(&[2], &[2, 0]), None);
        assert_eq!(b, before);
    }

    /// A file dragged in from the Files pane is a new item at the drop.
    #[test]
    fn an_item_inserted_at_a_drop_takes_that_place() {
        let mut b = sample();
        assert!(b.insert_at(&[1], Bookmark::file("New.md", None, None, 9)));
        assert!(b.insert_at(&[3, 2], Bookmark::file("Deep.md", None, None, 9)));
        assert!(b.insert_at(&[99], Bookmark::file("End.md", None, None, 9)));
        assert!(!b.insert_at(&[0, 0], Bookmark::file("Not a group.md", None, None, 9)));
        assert_eq!(
            titles(&b.items),
            ["Alpha", "New", "Gamma", "Group one", "End"]
        );
        assert_eq!(titles(&b.items[3].items()), ["Beta", "Nested", "Deep"]);
    }

    /// The probe's transitions, byte for byte: a rename rewrites `path` in
    /// place and nothing else, inside groups too, and a folder takes the
    /// notes under it along.
    #[test]
    fn a_rename_rewrites_the_paths_obsidian_rewrote() {
        let before = r##"{
  "items": [
    {
      "type": "file",
      "ctime": 1,
      "path": "Note.md",
      "subpath": "#^blk",
      "title": "Titled block"
    },
    {
      "type": "folder",
      "ctime": 2,
      "path": "Folder"
    },
    {
      "type": "group",
      "ctime": 3,
      "items": [
        {
          "type": "file",
          "ctime": 4,
          "path": "Folder/Inner.md"
        }
      ],
      "title": "G"
    },
    {
      "type": "file",
      "ctime": 5,
      "path": "Folderish.md"
    }
  ]
}"##;
        let mut b: Bookmarks = serde_json::from_str(before).unwrap();
        assert!(b.rename_path("Note.md", "Dest/Renamed.md"));
        assert!(b.rename_path("Folder", "Dest/Folder2"));
        assert!(!b.rename_path("Absent.md", "Elsewhere.md"));
        let after = before
            .replace("\"Note.md\"", "\"Dest/Renamed.md\"")
            .replace("\"Folder\"", "\"Dest/Folder2\"")
            .replace("\"Folder/Inner.md\"", "\"Dest/Folder2/Inner.md\"");
        assert_eq!(b.to_json(), after);
    }
}
