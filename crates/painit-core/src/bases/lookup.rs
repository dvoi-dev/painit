//! Finding the file a path or link target names.

use std::collections::HashMap;
use std::sync::Arc;

use crate::bases::value::FileData;

/// The files of a view, indexed by every spelling that names one.
///
/// Matching ignores ASCII case. A full path resolves exactly. A bare file
/// name or stem prefers a file in the source note's folder, then the shortest
/// path, then path order — the same tie-break the vault index uses. After
/// that a target resolves the way a vault link does: without its `.md`,
/// relative to the source note, and, for a folder-qualified target, as the
/// end of a longer path.
#[derive(Debug, Default)]
pub struct FileLookup {
    names: HashMap<String, Vec<Arc<FileData>>>,
    paths: HashMap<String, Arc<FileData>>,
    /// Folder-qualified path endings; the shortest path wins.
    suffixes: HashMap<String, Arc<FileData>>,
}

impl FileLookup {
    pub fn new<'a>(files: impl IntoIterator<Item = &'a Arc<FileData>>) -> FileLookup {
        let mut lookup = FileLookup::default();
        for file in files {
            for spelling in [&file.path, &file.name, &file.basename] {
                lookup.add_name(&spelling.to_ascii_lowercase(), file);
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

    fn add_name(&mut self, spelling: &str, file: &Arc<FileData>) {
        let held = self.names.entry(spelling.to_string()).or_default();
        if !held.iter().any(|existing| existing.path == file.path) {
            held.push(Arc::clone(file));
        }
    }

    fn pick_name(&self, want: &str, source: &str) -> Option<Arc<FileData>> {
        let candidates = self.names.get(want)?;
        let source_folder = folder_of(source);
        candidates
            .iter()
            .min_by_key(|file| {
                let folder = folder_of(&file.path);
                let markdown = u8::from(!file.ext.eq_ignore_ascii_case("md"));
                let root = u8::from(!folder.is_empty());
                let same_folder = u8::from(!folder.eq_ignore_ascii_case(source_folder));
                (
                    markdown,
                    root,
                    same_folder,
                    file.path.len(),
                    file.path.to_ascii_lowercase(),
                    file.path.clone(),
                )
            })
            .cloned()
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
        if let Some(file) = self.pick_name(&want, source) {
            return Some(file);
        }
        let source = source.to_ascii_lowercase();
        let folder = folder_of(&source);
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

/// The file `path` is in, or `""` at the vault root.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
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

#[cfg(test)]
mod tests {
    use super::FileLookup;
    use crate::bases::value::FileData;
    use std::sync::Arc;

    fn note(path: &str) -> Arc<FileData> {
        let name = path.rsplit('/').next().unwrap_or(path);
        Arc::new(FileData {
            name: name.to_owned(),
            basename: name.strip_suffix(".md").unwrap_or(name).to_owned(),
            fullname: name.to_owned(),
            path: path.to_owned(),
            folder: path
                .rsplit_once('/')
                .map_or("/", |(folder, _)| folder)
                .to_owned(),
            ext: "md".to_owned(),
            ..FileData::default()
        })
    }

    #[test]
    fn bare_name_prefers_the_same_folder_then_the_shortest_path() {
        let files = [note("a/index.md"), note("b/index.md")];
        let lookup = FileLookup::new(files.iter());
        assert_eq!(
            lookup.get("index", "b/x.md").map(|file| file.path.clone()),
            Some("b/index.md".to_owned())
        );
        assert_eq!(
            lookup.get("index", "c/x.md").map(|file| file.path.clone()),
            Some("a/index.md".to_owned())
        );
    }

    #[test]
    fn bare_name_prefers_a_root_note_like_the_vault_index() {
        let files = [note("Archive/Note.md"), note("Note.md")];
        let lookup = FileLookup::new(files.iter());
        assert_eq!(
            lookup
                .get("Note", "Archive/x.md")
                .map(|file| file.path.clone()),
            Some("Note.md".to_owned())
        );
    }
}
