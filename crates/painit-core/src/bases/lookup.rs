//! Finding the file a path or link target names.

use std::collections::HashMap;
use std::sync::Arc;

use crate::bases::value::FileData;

/// The files of a view, indexed once by every spelling that names one.
///
/// Matching ignores ASCII case. A full path, file name or stem names the first
/// file that carries it. After that a target resolves the way a vault link
/// does: without its `.md`, relative to the source note, and, for a
/// folder-qualified target, as the end of a longer path.
#[derive(Debug, Default)]
pub struct FileLookup {
    names: HashMap<String, Arc<FileData>>,
    paths: HashMap<String, Arc<FileData>>,
    /// Folder-qualified path endings; the shortest path wins.
    suffixes: HashMap<String, Arc<FileData>>,
}

impl FileLookup {
    pub fn new<'a>(files: impl IntoIterator<Item = &'a Arc<FileData>>) -> FileLookup {
        let mut lookup = FileLookup::default();
        for file in files {
            for spelling in [&file.path, &file.name, &file.basename] {
                lookup
                    .names
                    .entry(spelling.to_ascii_lowercase())
                    .or_insert_with(|| Arc::clone(file));
            }
            let path = file.path.to_ascii_lowercase();
            lookup
                .paths
                .entry(path.clone())
                .or_insert_with(|| Arc::clone(file));
            for (at, _) in path.match_indices('/') {
                let tail = &path[at + 1..];
                if !tail.contains('/') {
                    break;
                }
                lookup.add_suffix(tail, file);
                if let Some(stem) = tail.strip_suffix(".md") {
                    lookup.add_suffix(stem, file);
                }
            }
        }
        lookup
    }

    fn add_suffix(&mut self, suffix: &str, file: &Arc<FileData>) {
        let held = self
            .suffixes
            .entry(suffix.to_string())
            .or_insert_with(|| Arc::clone(file));
        if file.path.len() < held.path.len() {
            *held = Arc::clone(file);
        }
    }

    /// The file `target` names when written in the note at `source`.
    pub fn get(&self, target: &str, source: &str) -> Option<Arc<FileData>> {
        let want = target.trim().replace('\\', "/").to_ascii_lowercase();
        if let Some(file) = self.names.get(&want) {
            return Some(Arc::clone(file));
        }
        let source = source.to_ascii_lowercase();
        let folder = source.rsplit_once('/').map_or("", |(folder, _)| folder);
        if want.starts_with("./") || want.starts_with("../") {
            return self.by_path(&join(folder, &want)?);
        }
        let absolute = want.starts_with('/');
        let want = want.trim_start_matches('/');
        if want.is_empty() {
            return None;
        }
        if let Some(file) = self.by_path(want) {
            return Some(file);
        }
        if absolute || !want.contains('/') {
            return None;
        }
        self.by_path(&join(folder, want)?)
            .or_else(|| self.suffixes.get(want).cloned())
    }

    fn by_path(&self, path: &str) -> Option<Arc<FileData>> {
        self.paths
            .get(path)
            .or_else(|| self.paths.get(&format!("{path}.md")))
            .cloned()
    }
}

/// `relative` taken from `folder`, or `None` when it climbs out of the vault.
fn join(folder: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for segment in relative.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            segment => parts.push(segment),
        }
    }
    Some(parts.join("/"))
}
