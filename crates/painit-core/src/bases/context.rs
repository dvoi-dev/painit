// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! What a statement is evaluated against.
//!
//! A row's context is the note the row stands for, the base file the view
//! lives in, and the base's own formulas. Nothing here reads a vault: the host
//! fills a [`FileData`] in and answers lookups, so the crate stays free of
//! `scoria-vault` and of gpui.

use std::sync::Arc;

use chrono::NaiveDateTime;
use indexmap::IndexMap;

use crate::bases::value::{FileData, Value};

/// The host's side of evaluation.
pub trait Context {
    /// The row's file.
    fn file(&self) -> Option<Arc<FileData>>;

    /// The base file. **`this` is the base file, not the row** — observed, and
    /// the one thing about the namespaces that is easy to get backwards.
    fn base_file(&self) -> Option<Arc<FileData>>;

    /// A formula of the base, by name, as its statement source. Names are
    /// case-insensitive.
    fn formula(&self, name: &str) -> Option<String>;

    /// A file for a path or a link target, for `file()` and `asFile()`.
    fn lookup_file(&self, path: &str) -> Option<Arc<FileData>>;

    /// `now()`. Injectable so a test is not a clock race.
    fn now(&self) -> NaiveDateTime;

    /// `random()`.
    fn random(&self) -> f64 {
        0.0
    }

    /// The row's frontmatter, which a bare ident resolves against and which
    /// `note` is an Object of. Defaults to the row file's own properties.
    fn properties(&self) -> IndexMap<String, Value> {
        self.file()
            .map(|f| f.properties.clone())
            .unwrap_or_default()
    }

    /// One frontmatter property, case-insensitively.
    fn property(&self, name: &str) -> Option<Value> {
        let props = self.properties();
        lookup_property(&props, name)
    }
}

/// A case-insensitive lookup in a property map. Every *name* in the language is
/// case-insensitive; values are not.
pub fn lookup_ci(map: &IndexMap<String, Value>, name: &str) -> Option<Value> {
    if let Some(v) = map.get(name) {
        return Some(v.clone());
    }
    map.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

/// Looks a property up by name, walking dotted segments through nested
/// objects when no top-level key carries the whole name.
///
/// A literal key with a dot wins: Obsidian accepts `"a.b"` as a frontmatter
/// key and the property id `note.a.b` must keep finding it. Only when that
/// key is absent does `a.b` mean the `b` entry of the `a` object.
pub fn lookup_property(map: &IndexMap<String, Value>, name: &str) -> Option<Value> {
    if let Some(value) = lookup_ci(map, name) {
        return Some(value);
    }
    let (first, rest) = name.split_once('.')?;
    let mut value = lookup_ci(map, first)?;
    for segment in rest.split('.') {
        let Value::Object(entries) = value else {
            return None;
        };
        value = lookup_ci(&entries, segment)?;
    }
    Some(value)
}

/// A context built from values in memory: what a test uses, and what the view
/// can fill a row with.
#[derive(Debug, Clone, Default)]
pub struct SimpleContext {
    pub file: Option<Arc<FileData>>,
    pub base_file: Option<Arc<FileData>>,
    pub formulas: IndexMap<String, String>,
    pub files: Vec<Arc<FileData>>,
    pub now: Option<NaiveDateTime>,
    pub random: f64,
}

impl SimpleContext {
    pub fn new() -> SimpleContext {
        SimpleContext::default()
    }

    pub fn with_file(mut self, file: FileData) -> SimpleContext {
        self.file = Some(Arc::new(file));
        self
    }

    pub fn with_now(mut self, now: NaiveDateTime) -> SimpleContext {
        self.now = Some(now);
        self
    }

    pub fn with_formula(mut self, name: &str, statement: &str) -> SimpleContext {
        self.formulas
            .insert(name.to_string(), statement.to_string());
        self
    }

    pub fn with_vault_file(mut self, file: FileData) -> SimpleContext {
        self.files.push(Arc::new(file));
        self
    }
}

impl Context for SimpleContext {
    fn file(&self) -> Option<Arc<FileData>> {
        self.file.clone()
    }

    fn base_file(&self) -> Option<Arc<FileData>> {
        self.base_file.clone()
    }

    fn formula(&self, name: &str) -> Option<String> {
        self.formulas
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn lookup_file(&self, path: &str) -> Option<Arc<FileData>> {
        let want = path.trim();
        self.files
            .iter()
            .find(|f| {
                f.path.eq_ignore_ascii_case(want)
                    || f.name.eq_ignore_ascii_case(want)
                    || f.basename.eq_ignore_ascii_case(want)
            })
            .cloned()
            .or_else(|| {
                self.file
                    .iter()
                    .find(|f| {
                        f.path.eq_ignore_ascii_case(want) || f.name.eq_ignore_ascii_case(want)
                    })
                    .cloned()
            })
    }

    fn now(&self) -> NaiveDateTime {
        self.now
            .unwrap_or_else(|| chrono::Local::now().naive_local())
    }

    fn random(&self) -> f64 {
        self.random
    }
}

#[cfg(test)]
mod tests {
    use super::lookup_property;
    use crate::bases::Value;
    use indexmap::IndexMap;

    fn object(entries: &[(&str, Value)]) -> Value {
        Value::Object(
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        )
    }

    #[test]
    fn dotted_names_walk_nested_objects() {
        let mut map = IndexMap::new();
        map.insert(
            "meta".to_owned(),
            object(&[("status", Value::Str("done".to_owned()))]),
        );
        assert_eq!(
            lookup_property(&map, "meta.status"),
            Some(Value::Str("done".to_owned()))
        );
        assert_eq!(lookup_property(&map, "meta.missing"), None);
    }

    #[test]
    fn a_literal_dotted_key_wins_over_traversal() {
        let mut map = IndexMap::new();
        map.insert("note.status".to_owned(), Value::Str("literal".to_owned()));
        map.insert(
            "note".to_owned(),
            object(&[("status", Value::Str("nested".to_owned()))]),
        );
        assert_eq!(
            lookup_property(&map, "note.status"),
            Some(Value::Str("literal".to_owned()))
        );
    }
}
