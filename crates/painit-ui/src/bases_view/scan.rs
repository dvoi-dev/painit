#![allow(
    clippy::redundant_pub_crate,
    reason = "the scan helpers are shared with the agent query module while the Bases view keeps them crate-private"
)]

use super::*;
use painit_core::bases::funcs::time::parse_date;
use painit_core::settings::{TYPES_FILE, parse_config};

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
    scan_view(base, view_ix, base_path, vault_root).map(|scanned| scanned.table)
}

/// A table with what the view needs beside it, all read off the UI thread.
pub(super) struct Scanned {
    pub table: Table,
    /// The declared property types the rows were typed by.
    pub types: TypesConfig,
    /// Each row's card image, resolved inside the vault.
    pub images: Vec<Option<PathBuf>>,
}

pub(super) fn scan_view(
    base: &Base,
    view_ix: usize,
    base_path: &Path,
    vault_root: &Path,
) -> Option<Scanned> {
    if base.views.is_empty() && view_ix > 0 {
        return None;
    }
    let types = load_types(vault_root);
    let mut files = collect_files(vault_root, &types);
    let base_file = base_file_data(base_path, vault_root);
    if let Some(base_file) = base_file.clone() {
        files.push(base_file);
    }
    let env = Env {
        files,
        base_file,
        now: jiff::Zoned::now().datetime(),
    };
    let table = build(base, view_ix, &env);
    let images = table
        .rows
        .iter()
        .map(|row| image_path(row, vault_root))
        .collect();
    Some(Scanned {
        table,
        types,
        images,
    })
}

fn image_path(row: &Row, root: &Path) -> Option<PathBuf> {
    let path = match &row.image.as_ref()?.value {
        Value::Link(link) => link.path.as_str(),
        Value::File(file) => file.path.as_str(),
        Value::Str(path) => path.as_str(),
        _ => return None,
    };
    if path.trim().is_empty() {
        None
    } else {
        crate::vault_files::resolve(root, Path::new(path))
    }
}

/// The vault's `types.json`, or no declared types when it is missing or
/// unreadable.
fn load_types(root: &Path) -> TypesConfig {
    let file = Path::new(crate::vault_files::config_dir_name(root)).join(TYPES_FILE);
    crate::vault_files::read_regular_text(root, &file, crate::vault_files::MAX_CONFIG_BYTES)
        .and_then(|text| parse_config(&text).ok())
        .unwrap_or_default()
}

fn collect_files(root: &Path, types: &TypesConfig) -> Vec<Arc<FileData>> {
    let mut paths = Vec::new();
    walk(root, root, 0, &mut paths);
    paths.sort();
    let notes: Vec<ScannedNote> = paths
        .into_iter()
        .take(MAX_FILES)
        .filter_map(|path| scan_file(&path, root, types))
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
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let Some(is_dir) = crate::vault_files::scan_entry_is_dir(root, &path, file_type) else {
            continue;
        };
        if is_dir {
            walk(root, &path, depth + 1, out);
        } else if crate::vault_files::has_markdown_extension(name.as_ref()) {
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
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let Some(is_dir) = crate::vault_files::scan_entry_is_dir(root, &path, file_type) else {
            continue;
        };
        if is_dir {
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

fn scan_file(path: &Path, root: &Path, types: &TypesConfig) -> Option<ScannedNote> {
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
        // A note is named without its extension; other files keep theirs.
        name: basename.clone(),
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
        properties: yaml_properties(&document, types),
    };
    Some(ScannedNote {
        data,
        document,
        content,
    })
}

pub(super) fn yaml_properties(document: &Document, types: &TypesConfig) -> IndexMap<String, Value> {
    let mut map = IndexMap::new();
    for (key, value) in &document.frontmatter.metadata {
        let dates = !matches!(
            types.property_type(key),
            Some("text" | "multitext" | "tags" | "aliases")
        );
        map.insert(key.clone(), convert(value, dates));
    }
    // `parse_yaml` lifts `title`, `tags` and `aliases` out of the metadata, so
    // they go back in here: a `title` column has to read the note's title, and
    // an empty cell would let an edit replace the real one.
    if let Some(title) = &document.frontmatter.title {
        map.entry("title".to_owned())
            .or_insert_with(|| Value::Str(title.clone()));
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

/// A frontmatter value as the query engine sees it. A string holding an ISO
/// date or date-time is a Date, unless `dates` is off because the property is
/// declared as text.
fn convert(value: &MetadataValue, dates: bool) -> Value {
    match value {
        MetadataValue::Null => Value::Null,
        MetadataValue::Bool(value) => Value::Bool(*value),
        MetadataValue::Integer(value) => Value::Number(*value as f64),
        MetadataValue::Float(value) => Value::Number(*value),
        MetadataValue::String(value) => {
            if let Some(link) = frontmatter_link(value) {
                Value::Link(link)
            } else {
                dates
                    .then(|| iso_date(value))
                    .flatten()
                    .map_or_else(|| Value::Str(value.clone()), Value::Date)
            }
        }
        MetadataValue::Sequence(items) => {
            Value::List(items.iter().map(|item| convert(item, dates)).collect())
        }
        MetadataValue::Mapping(entries) => Value::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), convert(value, dates)))
                .collect(),
        ),
    }
}

#[cfg(test)]
pub(super) fn bases_value(value: &MetadataValue) -> Value {
    convert(value, true)
}

/// A frontmatter string that is exactly one `[[target|alias]]` wikilink.
fn frontmatter_link(value: &str) -> Option<LinkValue> {
    let inner = value.trim().strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.contains(['[', ']']) {
        return None;
    }
    let parts = painit_core::markdown::parse_wikilink_body(inner);
    (!parts.target.is_empty()).then_some(LinkValue {
        path: parts.target,
        display: parts.alias,
    })
}

/// `value` as a Date when it is exactly `YYYY-MM-DD`, optionally with a time.
/// A string with a zone stays text: a Date has none, so an edit would drop it.
fn iso_date(value: &str) -> Option<DateValue> {
    let zoned = value
        .get(10..)
        .is_some_and(|time| time.contains(['Z', 'z', '+', '-']));
    if value.trim() != value || zoned {
        return None;
    }
    parse_date(value)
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
        .map_or_else(|| "/".to_owned(), |(folder, _)| folder.to_owned())
}

#[cfg(test)]
mod tests {
    use super::collect_files;
    use painit_core::settings::TypesConfig;

    #[test]
    fn collect_files_uses_case_insensitive_markdown_and_skips_symlinked_directories() {
        let directory = tempfile::tempdir().expect("vault");
        let root = directory.path();
        std::fs::create_dir_all(root.join("folder")).expect("folder");
        std::fs::write(root.join("folder/note.md"), "# Note\n").expect("note");
        std::fs::write(root.join("upper.MD"), "# Upper\n").expect("uppercase note");
        std::fs::write(root.join(".hidden.md"), "# Hidden\n").expect("hidden note");
        std::fs::create_dir_all(root.join("real")).expect("real folder");
        std::fs::write(root.join("real/inside.md"), "# Inside\n").expect("inside note");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            symlink(root.join("real"), root.join("linked-folder")).expect("folder link");
            let outside = tempfile::tempdir().expect("outside");
            std::fs::write(outside.path().join("secret.md"), "# Secret\n").expect("secret");
            symlink(outside.path(), root.join("escaped-folder")).expect("escaped folder link");
            symlink(root.join("folder/note.md"), root.join("linked-file.md")).expect("file link");
        }

        let mut paths: Vec<String> = collect_files(root, &TypesConfig::default())
            .into_iter()
            .map(|file| file.path.clone())
            .collect();
        paths.sort();
        #[cfg(unix)]
        let expected_files = [
            "folder/note.md",
            "linked-file.md",
            "real/inside.md",
            "upper.MD",
        ];
        #[cfg(not(unix))]
        let expected_files = ["folder/note.md", "real/inside.md", "upper.MD"];
        let mut expected: Vec<String> = expected_files.into_iter().map(str::to_owned).collect();
        expected.sort();
        assert_eq!(paths, expected);
    }

    #[test]
    fn a_frontmatter_wikilink_is_a_link_property_and_file_link() {
        use painit_core::bases::Value;

        let directory = tempfile::tempdir().expect("vault");
        let root = directory.path();
        std::fs::write(root.join("Project.md"), "# Project\n").expect("project");
        std::fs::write(
            root.join("task.md"),
            "---\nproject: \"[[Project|Proj]]\"\nother: \"[[Project]] and more\"\n---\n# Task\n",
        )
        .expect("task");

        let files = collect_files(root, &TypesConfig::default());
        let task = files
            .iter()
            .find(|file| file.name == "task")
            .expect("task file");
        assert!(
            task.links
                .iter()
                .any(|link| link.path == "Project" && link.display.as_deref() == Some("Proj"))
        );
        assert!(matches!(
            task.properties.get("project"),
            Some(Value::Link(link)) if link.path == "Project" && link.display.as_deref() == Some("Proj")
        ));
        assert!(matches!(
            task.properties.get("other"),
            Some(Value::Str(text)) if text == "[[Project]] and more"
        ));
    }
}

// ---- writing ---------------------------------------------------------------
