//! Builds and sorts the rows of the file explorer.

use super::*;

#[derive(Default)]
pub(super) struct FolderTreeNode {
    pub(super) subfolders: BTreeMap<String, Self>,
    pub(super) files: Vec<FileTreeLeaf>,
}

/// The six file-explorer sort orders, matching Obsidian's File explorer menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum FileSortOrder {
    /// File name, A to Z.
    #[default]
    NameAsc,
    /// File name, Z to A.
    NameDesc,
    /// Modified time, newest first.
    ModifiedNewest,
    /// Modified time, oldest first.
    ModifiedOldest,
    /// Created time, newest first.
    CreatedNewest,
    /// Created time, oldest first.
    CreatedOldest,
}

impl FileSortOrder {
    /// Every order in menu order.
    pub(super) const ALL: [Self; 6] = [
        Self::NameAsc,
        Self::NameDesc,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
        Self::CreatedNewest,
        Self::CreatedOldest,
    ];

    /// The label shown in the sort menu.
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::NameAsc => "File name (A to Z)",
            Self::NameDesc => "File name (Z to A)",
            Self::ModifiedNewest => "Modified time (new to old)",
            Self::ModifiedOldest => "Modified time (old to new)",
            Self::CreatedNewest => "Created time (new to old)",
            Self::CreatedOldest => "Created time (old to new)",
        }
    }

    /// Whether this order needs file timestamps.
    pub(super) const fn uses_times(self) -> bool {
        !matches!(self, Self::NameAsc | Self::NameDesc)
    }

    /// The string the persisted workspace state records.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::NameAsc => "alphabetical",
            Self::NameDesc => "alphabeticalReverse",
            Self::ModifiedNewest => "byModifiedTime",
            Self::ModifiedOldest => "byModifiedTimeReverse",
            Self::CreatedNewest => "byCreatedTime",
            Self::CreatedOldest => "byCreatedTimeReverse",
        }
    }

    /// Parses a stored sort order, returning `None` for unknown strings.
    pub(super) fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|order| order.as_str() == value)
    }

    /// The next order in the cycle.
    pub(super) const fn next(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::ModifiedNewest,
            Self::ModifiedNewest => Self::ModifiedOldest,
            Self::ModifiedOldest => Self::CreatedNewest,
            Self::CreatedNewest => Self::CreatedOldest,
            Self::CreatedOldest => Self::NameAsc,
        }
    }
}

pub(super) enum FileTreeLeaf {
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
    },
    External {
        path: String,
        note: NoteId,
        title: String,
        kind: ExternalKind,
    },
}

impl FileTreeLeaf {
    pub(super) fn title_and_path(&self) -> (&str, &str) {
        match self {
            Self::Note { path, title, .. } => (title.as_str(), path.as_str()),
            Self::External { path, title, .. } => (title.as_str(), path.as_str()),
        }
    }

    pub(super) fn cmp_natural(&self, other: &Self) -> std::cmp::Ordering {
        let (left_title, left_path) = self.title_and_path();
        let (right_title, right_path) = other.title_and_path();
        natural_cmp(left_title, right_title).then_with(|| natural_cmp(left_path, right_path))
    }
}

pub(super) fn natural_cmp(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_rest = left;
    let mut right_rest = right;

    while !left_rest.is_empty() && !right_rest.is_empty() {
        let left_is_digit = left_rest.as_bytes().first().is_some_and(u8::is_ascii_digit);
        let right_is_digit = right_rest
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_digit);

        if left_is_digit && right_is_digit {
            let left_len = left_rest.bytes().take_while(u8::is_ascii_digit).count();
            let right_len = right_rest.bytes().take_while(u8::is_ascii_digit).count();
            let (left_run, next_left) = left_rest.split_at(left_len);
            let (right_run, next_right) = right_rest.split_at(right_len);

            let left_trimmed = left_run.trim_start_matches('0');
            let right_trimmed = right_run.trim_start_matches('0');
            let ordering = left_trimmed
                .len()
                .cmp(&right_trimmed.len())
                .then_with(|| left_trimmed.cmp(right_trimmed))
                .then_with(|| left_run.len().cmp(&right_run.len()));
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = next_left;
            right_rest = next_right;
        } else {
            let mut left_chars = left_rest.chars();
            let mut right_chars = right_rest.chars();
            let Some(lc) = left_chars.next() else {
                break;
            };
            let Some(rc) = right_chars.next() else {
                break;
            };
            let ordering = lc.to_lowercase().cmp(rc.to_lowercase());
            if ordering != std::cmp::Ordering::Equal {
                return ordering;
            }
            left_rest = left_chars.as_str();
            right_rest = right_chars.as_str();
        }
    }

    left_rest
        .len()
        .cmp(&right_rest.len())
        .then_with(|| left.cmp(right))
}

pub(super) fn is_hidden_vault_path(path: &str) -> bool {
    path.split('/').any(|segment| segment.starts_with('.'))
}

pub(super) fn collect_ancestor_folders(dir_path: &str, out: &mut BTreeSet<String>) {
    let mut prefix = String::new();
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(segment);
        out.insert(prefix.clone());
    }
}

pub(super) fn ensure_folder_node<'a>(
    root: &'a mut FolderTreeNode,
    dir_path: &str,
) -> &'a mut FolderTreeNode {
    let mut current = root;
    for segment in dir_path
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty())
    {
        current = current.subfolders.entry(segment.to_owned()).or_default();
    }
    current
}

#[allow(
    clippy::too_many_arguments,
    reason = "the recursive tree walk carries the shared sort context alongside its node"
)]
pub(super) fn flatten_folder_node(
    node: &FolderTreeNode,
    prefix: &str,
    depth: usize,
    expanded_folders: &HashSet<String>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
    rows: &mut Vec<FileTreeRow>,
) {
    let mut subfolders: Vec<(&String, &FolderTreeNode)> = node.subfolders.iter().collect();
    subfolders.sort_by(|(left, _), (right, _)| natural_cmp(left, right));
    for (name, child) in subfolders {
        let folder_path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        let collapsed = !expanded_folders.contains(&folder_path);
        rows.push(FileTreeRow::Directory {
            path: folder_path.clone(),
            name: name.clone(),
            depth,
            collapsed,
        });
        if !collapsed {
            flatten_folder_node(
                child,
                &folder_path,
                depth + 1,
                expanded_folders,
                order,
                times,
                rows,
            );
        }
    }
    let mut files: Vec<&FileTreeLeaf> = node.files.iter().collect();
    sort_file_leaves(&mut files, order, times);
    for leaf in files {
        rows.push(match leaf {
            FileTreeLeaf::Note { path, note, title } => FileTreeRow::Note {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                depth,
            },
            FileTreeLeaf::External {
                path,
                note,
                title,
                kind,
            } => FileTreeRow::External {
                path: path.clone(),
                note: note.clone(),
                title: title.clone(),
                kind: *kind,
                depth,
            },
        });
    }
}

fn sort_file_leaves(
    files: &mut Vec<&FileTreeLeaf>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
) {
    let stamp = |leaf: &FileTreeLeaf| {
        times
            .get(leaf.title_and_path().1)
            .copied()
            .unwrap_or((0, 0))
    };
    let natural = |left: &FileTreeLeaf, right: &FileTreeLeaf| left.cmp_natural(right);
    match order {
        FileSortOrder::NameAsc => files.sort_by(|left, right| {
            natural(left, right).then_with(|| left.title_and_path().1.cmp(right.title_and_path().1))
        }),
        FileSortOrder::NameDesc => files.sort_by(|left, right| natural(right, left)),
        FileSortOrder::ModifiedNewest => files.sort_by(|left, right| {
            stamp(right)
                .0
                .cmp(&stamp(left).0)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::ModifiedOldest => files.sort_by(|left, right| {
            stamp(left)
                .0
                .cmp(&stamp(right).0)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::CreatedNewest => files.sort_by(|left, right| {
            stamp(right)
                .1
                .cmp(&stamp(left).1)
                .then_with(|| natural(left, right))
        }),
        FileSortOrder::CreatedOldest => files.sort_by(|left, right| {
            stamp(left)
                .1
                .cmp(&stamp(right).1)
                .then_with(|| natural(left, right))
        }),
    }
}

#[cfg(test)]
pub(super) fn build_file_tree_rows(
    notes: impl IntoIterator<Item = (NotePath, NoteId, String)>,
    externals: impl IntoIterator<Item = (String, NoteId, String, ExternalKind)>,
    created_folders: &BTreeSet<String>,
    expanded_folders: &HashSet<String>,
) -> Vec<FileTreeRow> {
    build_file_tree_rows_sorted(
        notes,
        externals,
        created_folders,
        expanded_folders,
        FileSortOrder::NameAsc,
        &HashMap::new(),
    )
}

pub(super) fn build_file_tree_rows_sorted(
    notes: impl IntoIterator<Item = (NotePath, NoteId, String)>,
    externals: impl IntoIterator<Item = (String, NoteId, String, ExternalKind)>,
    created_folders: &BTreeSet<String>,
    expanded_folders: &HashSet<String>,
    order: FileSortOrder,
    times: &HashMap<String, (u64, u64)>,
) -> Vec<FileTreeRow> {
    let mut root = FolderTreeNode::default();
    for (path, note, title) in notes {
        if is_hidden_vault_path(path.as_str()) {
            continue;
        }
        let parent = path.parent().unwrap_or_default().to_owned();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::Note { path, note, title });
    }
    for (path, note, title, kind) in externals {
        if is_hidden_vault_path(&path) {
            continue;
        }
        let parent = std::path::Path::new(&path)
            .parent()
            .map(|dir| dir.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        ensure_folder_node(&mut root, &parent)
            .files
            .push(FileTreeLeaf::External {
                path,
                note,
                title,
                kind,
            });
    }
    for folder in created_folders {
        if is_hidden_vault_path(folder) {
            continue;
        }
        let _ = ensure_folder_node(&mut root, folder);
    }
    let mut rows = Vec::new();
    flatten_folder_node(&root, "", 0, expanded_folders, order, times, &mut rows);
    rows
}
