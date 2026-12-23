#![allow(
    clippy::redundant_pub_crate,
    reason = "the scan helpers are shared with the agent query module while the Bases view keeps them crate-private"
)]

use super::*;

pub(crate) fn resolve_path(path: &Path, vault_root: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        vault_root.join(path)
    }
}

pub(crate) fn load_base(path: &Path) -> (Base, Option<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => match Base::from_yaml(&text) {
            Ok(base) => (base, None),
            Err(error) => (Base::default(), Some(error.to_string())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Base::default(), None),
        Err(error) => (
            Base::default(),
            Some(format!("could not read {}: {error}", path.display())),
        ),
    }
}

pub(crate) fn build_table(
    base: &Base,
    view_ix: usize,
    base_path: &Path,
    vault_root: &Path,
) -> Option<Table> {
    if base.views.is_empty() && view_ix > 0 {
        return None;
    }
    let mut files = collect_files(vault_root);
    let base_file = base_file_data(base_path, vault_root);
    if let Some(base_file) = base_file.clone() {
        files.push(base_file);
    }
    let env = Env {
        files,
        base_file,
        now: jiff::Zoned::now().datetime(),
    };
    Some(build(base, view_ix, &env))
}

fn collect_files(root: &Path) -> Vec<Arc<FileData>> {
    let mut paths = Vec::new();
    walk(root, root, 0, &mut paths);
    paths.sort();
    let notes: Vec<ScannedNote> = paths
        .into_iter()
        .take(MAX_FILES)
        .filter_map(|path| scan_file(&path, root))
        .collect();
    let mut index = VaultIndex::new();
    let mut ids = Vec::with_capacity(notes.len());
    for note in &notes {
        match NotePath::parse(&note.data.path) {
            Ok(path) => {
                let id = NoteId::from_path(&path);
                let indexed = Note::new(path, NoteContent::new(note.content.clone()));
                let _ = index.upsert_note(&indexed, &note.document);
                ids.push(Some(id));
            }
            Err(_) => ids.push(None),
        }
    }
    notes
        .into_iter()
        .zip(ids)
        .map(|(mut note, id)| {
            if let Some(id) = id
                && let Ok(sources) = index.backlink_sources(&id)
            {
                note.data.backlinks = sources
                    .into_iter()
                    .map(|source| {
                        let path = source.as_str().to_owned();
                        LinkValue {
                            display: Some(last_segment(&path).to_owned()),
                            path,
                        }
                    })
                    .collect();
            }
            Arc::new(note.data)
        })
        .collect()
}

struct ScannedNote {
    data: FileData,
    document: Document,
    content: String,
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_symlink() && crate::vault_files::resolve(root, &path).is_none() {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, depth + 1, out);
        } else if path.extension().is_some_and(|extension| extension == "md") {
            out.push(path);
        }
    }
}

/// Lists every `.base` file under `root`, as sorted vault-relative paths.
pub(crate) fn list_bases(root: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    walk_bases(root, root, 0, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .take(MAX_FILES)
        .map(|path| relative(&path, root))
        .collect()
}

fn walk_bases(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_symlink() && crate::vault_files::resolve(root, &path).is_none() {
            continue;
        }
        if path.is_dir() {
            walk_bases(root, &path, depth + 1, out);
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("base"))
        {
            out.push(path);
        }
    }
}

fn base_file_data(path: &Path, root: &Path) -> Option<Arc<FileData>> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Arc::new(FileData {
        name: path.file_name()?.to_string_lossy().into_owned(),
        basename: path.file_stem()?.to_string_lossy().into_owned(),
        fullname: path.file_name()?.to_string_lossy().into_owned(),
        path: relative(path, root),
        folder: parent_folder(path, root),
        ext: "base".to_owned(),
        size: metadata.len() as f64,
        ctime: created(&metadata),
        mtime: modified(&metadata),
        tags: Vec::new(),
        links: Vec::new(),
        embeds: Vec::new(),
        backlinks: Vec::new(),
        properties: IndexMap::new(),
    }))
}

fn scan_file(path: &Path, root: &Path) -> Option<ScannedNote> {
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.len() > MAX_FILE_BYTES {
        return None;
    }
    let content = std::fs::read_to_string(path).ok()?;
    let basename = path.file_stem()?.to_string_lossy().into_owned();
    let document = Document::parse(&content, &basename);
    let mut links = Vec::new();
    let mut embeds = Vec::new();
    for link in &document.links {
        let value = LinkValue {
            path: link.target.clone(),
            display: link.alias.clone(),
        };
        if link.embed {
            embeds.push(value);
        } else {
            links.push(value);
        }
    }
    let data = FileData {
        name: path.file_name()?.to_string_lossy().into_owned(),
        basename,
        fullname: path.file_name()?.to_string_lossy().into_owned(),
        path: relative(path, root),
        folder: parent_folder(path, root),
        ext: "md".to_owned(),
        size: metadata.len() as f64,
        ctime: created(&metadata),
        mtime: modified(&metadata),
        tags: document
            .tags
            .iter()
            .map(|tag| format!("#{}", tag.name))
            .collect(),
        links,
        embeds,
        backlinks: Vec::new(),
        properties: yaml_properties(&document),
    };
    Some(ScannedNote {
        data,
        document,
        content,
    })
}

fn yaml_properties(document: &Document) -> IndexMap<String, Value> {
    let mut map = IndexMap::new();
    for (key, value) in &document.frontmatter.metadata {
        map.insert(key.clone(), bases_value(value));
    }
    if !document.frontmatter.tags.is_empty() {
        map.entry("tags".to_owned()).or_insert_with(|| {
            Value::List(
                document
                    .frontmatter
                    .tags
                    .iter()
                    .map(|tag| Value::Str(tag.clone()))
                    .collect(),
            )
        });
    }
    if !document.frontmatter.aliases.is_empty() {
        map.entry("aliases".to_owned()).or_insert_with(|| {
            Value::List(
                document
                    .frontmatter
                    .aliases
                    .iter()
                    .map(|alias| Value::Str(alias.clone()))
                    .collect(),
            )
        });
    }
    map
}

pub(super) fn bases_value(value: &MetadataValue) -> Value {
    match value {
        MetadataValue::Null => Value::Null,
        MetadataValue::Bool(value) => Value::Bool(*value),
        MetadataValue::Integer(value) => Value::Number(*value as f64),
        MetadataValue::Float(value) => Value::Number(*value),
        MetadataValue::String(value) => Value::Str(value.clone()),
        MetadataValue::Sequence(items) => Value::List(items.iter().map(bases_value).collect()),
        MetadataValue::Mapping(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), bases_value(value)))
                .collect(),
        ),
    }
}

fn created(metadata: &std::fs::Metadata) -> Option<DateValue> {
    metadata
        .created()
        .ok()
        .or_else(|| metadata.modified().ok())
        .and_then(|time| jiff::Zoned::try_from(time).ok())
        .map(|zoned| DateValue {
            at: zoned.datetime(),
            has_time: true,
        })
}

fn modified(metadata: &std::fs::Metadata) -> Option<DateValue> {
    metadata
        .modified()
        .ok()
        .and_then(|time| jiff::Zoned::try_from(time).ok())
        .map(|zoned| DateValue {
            at: zoned.datetime(),
            has_time: true,
        })
}

pub(super) fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub(super) fn parent_folder(path: &Path, root: &Path) -> String {
    let relative = relative(path, root);
    relative
        .rsplit_once('/')
        .map_or_else(String::new, |(folder, _)| folder.to_owned())
}

// ---- writing ---------------------------------------------------------------
