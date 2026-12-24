//! Link resolution and the name, path, and tag tables it depends on.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::IndexError;
use crate::markdown::{WikiLink, split_alias};
use crate::note::NoteId;

use super::{Backlink, BacklinkEdge, IndexedNote, ResolvedTarget, VaultIndex};

/// Read-only view of the name and path tables used to resolve links.
pub(super) struct LinkLookup<'a> {
    pub(super) notes: &'a BTreeMap<NoteId, IndexedNote>,
    pub(super) path_to_id: &'a FxHashMap<Arc<str>, NoteId>,
    pub(super) path_index: &'a FxHashMap<String, IdBucket>,
    pub(super) stem_index: &'a FxHashMap<String, IdBucket>,
    pub(super) title_index: &'a FxHashMap<String, IdBucket>,
    pub(super) alias_index: &'a FxHashMap<String, IdBucket>,
    pub(super) attachments: &'a BTreeSet<String>,
    pub(super) resolver: &'a LinkPathResolver,
}

impl LinkLookup<'_> {
    pub(super) fn resolve_from(&self, target: &str, source_path: &str) -> Option<ResolvedTarget> {
        let path = wikilink_target_slice(target);
        if let Some(resolved_path) = self.resolver.resolve(path, source_path) {
            if let Some(id) = self.path_to_id.get(resolved_path) {
                return Some(ResolvedTarget::Note(id.clone()));
            }
            if self.attachments.contains(resolved_path) {
                return Some(ResolvedTarget::Attachment(resolved_path.to_owned()));
            }
        }

        let explicit_path = path.starts_with('/')
            || path.starts_with("./")
            || path.starts_with("../")
            || path.contains('/');
        if explicit_path {
            return None;
        }
        let key = normalize_name_cow(path);
        if key.is_empty() {
            return None;
        }
        for index in [self.title_index, self.alias_index] {
            if let Some(ids) = index.get(key.as_ref()) {
                return ids.pick_note(self.notes).map(ResolvedTarget::Note);
            }
        }
        // Path/stem tiers remain a fallback for names the resolver rejects,
        // such as a bare `.md` target typed without its stem.
        for index in [self.path_index, self.stem_index] {
            if let Some(ids) = index.get(key.as_ref()) {
                return ids.pick_note(self.notes).map(ResolvedTarget::Note);
            }
        }
        None
    }
}

pub(super) fn wikilink_target_slice(body: &str) -> &str {
    let without_alias = split_alias(body).0.trim();
    without_alias
        .split_once('#')
        .map_or(without_alias, |(path, _)| path.trim())
}

/// Mutable backlink and pending-link maps populated during link resolution.
pub(super) struct BacklinkTargets<'a> {
    pub(super) backlinks: &'a mut FxHashMap<NoteId, Vec<BacklinkEdge>>,
    pub(super) pending: &'a mut FxHashMap<String, BTreeSet<NoteId>>,
    pub(super) pending_by_source: &'a mut FxHashMap<NoteId, BTreeSet<String>>,
    pub(super) resolved_by_key: &'a mut FxHashMap<String, BTreeSet<NoteId>>,
}

pub(super) struct BulkNoteOutcome {
    id: NoteId,
    resolved: Vec<Option<ResolvedTarget>>,
    backlink_edges: Vec<(NoteId, BacklinkEdge)>,
    pending_keys: Vec<String>,
}

fn resolve_single_link(
    lookup: &LinkLookup<'_>,
    entry: &IndexedNote,
    link: &WikiLink,
) -> Option<ResolvedTarget> {
    if link.target.trim().is_empty() {
        if link.heading.is_some() {
            lookup.resolve_from("", entry.path.as_str())
        } else {
            None
        }
    } else {
        lookup.resolve_from(&link.target, entry.path.as_str())
    }
}

pub(super) fn resolve_entry_bulk(lookup: &LinkLookup<'_>, entry: &IndexedNote) -> BulkNoteOutcome {
    let mut resolved = Vec::with_capacity(entry.links.len());
    let mut backlink_edges = Vec::new();
    let mut pending_keys = Vec::new();

    for (idx, link) in entry.links.iter().enumerate() {
        let target = resolve_single_link(lookup, entry, link);
        match &target {
            Some(ResolvedTarget::Note(target_id)) => {
                backlink_edges.push((
                    target_id.clone(),
                    BacklinkEdge {
                        source: entry.id.clone(),
                        line: link.line,
                        link_index: u32::try_from(idx).unwrap_or(u32::MAX),
                    },
                ));
            }
            Some(ResolvedTarget::Attachment(_)) => {}
            None => {
                pending_keys.extend(lookup_keys(&link.target, entry.path.as_str()));
            }
        }
        resolved.push(target);
    }

    BulkNoteOutcome {
        id: entry.id.clone(),
        resolved,
        backlink_edges,
        pending_keys,
    }
}

pub(super) fn resolve_links_for_entry(
    lookup: &LinkLookup<'_>,
    targets: &mut BacklinkTargets<'_>,
    entry: &IndexedNote,
) -> Vec<Option<ResolvedTarget>> {
    let mut resolved = Vec::with_capacity(entry.links.len());
    for (idx, link) in entry.links.iter().enumerate() {
        let target = resolve_single_link(lookup, entry, link);
        let keys = lookup_keys(&link.target, entry.path.as_str());
        match &target {
            Some(ResolvedTarget::Note(target_id)) => {
                let edge = BacklinkEdge {
                    source: entry.id.clone(),
                    line: link.line,
                    link_index: u32::try_from(idx).unwrap_or(u32::MAX),
                };
                // Keep each target's edges sorted on insert. Re-sorting the
                // whole list per source made incremental indexing quadratic
                // for hub notes with thousands of backlinks.
                let edges = targets.backlinks.entry(target_id.clone()).or_default();
                let at = edges.partition_point(|existing| *existing <= edge);
                edges.insert(at, edge);
                for key in &keys {
                    targets
                        .resolved_by_key
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                }
            }
            Some(ResolvedTarget::Attachment(_)) => {
                for key in &keys {
                    targets
                        .resolved_by_key
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                }
            }
            None => {
                for key in &keys {
                    targets
                        .pending
                        .entry(key.clone())
                        .or_default()
                        .insert(entry.id.clone());
                    targets
                        .pending_by_source
                        .entry(entry.id.clone())
                        .or_default()
                        .insert(key.clone());
                }
            }
        }
        resolved.push(target);
    }
    resolved
}

#[derive(Debug, Clone)]
pub(super) enum IdBucket {
    Single(NoteId),
    Multiple(BTreeSet<NoteId>),
}

impl IdBucket {
    fn insert(&mut self, id: NoteId) {
        match self {
            Self::Single(existing) => {
                if *existing != id {
                    let existing = existing.clone();
                    *self = Self::Multiple(BTreeSet::from([existing, id]));
                }
            }
            Self::Multiple(ids) => {
                ids.insert(id);
            }
        }
    }

    fn remove(&mut self, id: &NoteId) -> bool {
        match self {
            Self::Single(existing) => existing == id,
            Self::Multiple(ids) => {
                ids.remove(id);
                if ids.is_empty() {
                    return true;
                }
                if ids.len() == 1
                    && let Some(only) = ids.pop_first()
                {
                    *self = Self::Single(only);
                }
                false
            }
        }
    }

    /// Chooses the shortest path, then the smallest identifier, from this bucket.
    fn pick_note(&self, notes: &BTreeMap<NoteId, IndexedNote>) -> Option<NoteId> {
        match self {
            Self::Single(id) => Some(id.clone()),
            Self::Multiple(ids) => ids
                .iter()
                .min_by_key(|id| {
                    let (len, lower) = notes.get(*id).map_or((0, ""), |note| {
                        (note.path.as_str().len(), &*note.path_lower)
                    });
                    (len, lower, *id)
                })
                .cloned(),
        }
    }
}

pub(super) struct PathAndTagTables {
    pub(super) path_to_id: FxHashMap<Arc<str>, NoteId>,
    pub(super) resolver: LinkPathResolver,
    pub(super) tag_index: BTreeMap<String, BTreeSet<NoteId>>,
}

pub(super) struct NameTables {
    pub(super) paths: FxHashMap<String, IdBucket>,
    pub(super) stems: FxHashMap<String, IdBucket>,
    pub(super) titles: FxHashMap<String, IdBucket>,
    pub(super) aliases: FxHashMap<String, IdBucket>,
}

pub(super) fn build_path_and_tag_tables(
    entries: &[IndexedNote],
    attachment_count: usize,
) -> Result<PathAndTagTables, IndexError> {
    let mut path_to_id: FxHashMap<Arc<str>, NoteId> = FxHashMap::default();
    path_to_id.reserve(entries.len());
    let mut resolver = LinkPathResolver::default();
    resolver.reserve(entries.len().saturating_add(attachment_count));
    let mut tag_index = BTreeMap::new();

    for entry in entries {
        if let Some(existing) = path_to_id.get(entry.path.as_str()) {
            return Err(IndexError::PathConflict {
                path: entry.path.as_str().to_owned(),
                existing: existing.clone(),
            });
        }
        insert_entry_tags(&mut tag_index, entry);
        path_to_id.insert(entry.id.as_arc(), entry.id.clone());
        resolver.insert_arc(
            entry.id.as_arc(),
            Arc::clone(&entry.path_lower),
            ResolverKind::Markdown,
        );
    }

    Ok(PathAndTagTables {
        path_to_id,
        resolver,
        tag_index,
    })
}

pub(super) fn build_name_tables(entries: &[IndexedNote]) -> NameTables {
    let mut paths = FxHashMap::default();
    paths.reserve(entries.len());
    let mut stems = FxHashMap::default();
    stems.reserve(entries.len());
    let mut titles = FxHashMap::default();
    titles.reserve(entries.len());
    let mut aliases = FxHashMap::default();

    for entry in entries {
        insert_entry_name_keys(&mut paths, &mut stems, &mut titles, &mut aliases, entry);
    }

    NameTables {
        paths,
        stems,
        titles,
        aliases,
    }
}

pub(super) fn apply_bulk_outcomes(index: &mut VaultIndex, outcomes: Vec<BulkNoteOutcome>) {
    let mut backlinks: FxHashMap<NoteId, Vec<BacklinkEdge>> = FxHashMap::default();
    backlinks.reserve(index.notes.len());
    let mut pending: FxHashMap<String, BTreeSet<NoteId>> = FxHashMap::default();
    let mut pending_by_source: FxHashMap<NoteId, BTreeSet<String>> = FxHashMap::default();
    let mut mismatched: Vec<(NoteId, Vec<Option<ResolvedTarget>>)> = Vec::new();

    for (entry, outcome) in index.notes.values_mut().zip(outcomes) {
        let BulkNoteOutcome {
            id,
            resolved,
            backlink_edges,
            pending_keys,
        } = outcome;
        if entry.id == id {
            entry.resolved = resolved;
        } else {
            mismatched.push((id.clone(), resolved));
        }
        for (target_id, edge) in backlink_edges {
            backlinks.entry(target_id).or_default().push(edge);
        }
        if !pending_keys.is_empty() {
            let source_pending = pending_by_source.entry(id.clone()).or_default();
            for key in pending_keys {
                if source_pending.insert(key.clone()) {
                    pending.entry(key).or_default().insert(id.clone());
                }
            }
        }
    }

    for (id, resolved) in mismatched {
        if let Some(target_entry) = index.notes.get_mut(&id) {
            target_entry.resolved = resolved;
        }
    }

    for incoming in backlinks.values_mut() {
        incoming.sort_unstable();
    }
    index.backlinks = backlinks;
    index.pending = pending;
    index.pending_by_source = pending_by_source;
}

pub(super) fn path_name_key(path_lower: &str) -> &str {
    path_lower.strip_suffix(".md").unwrap_or(path_lower).trim()
}

pub(super) fn stem_name_key(path_lower: &str) -> &str {
    let stem = basename_no_ext(path_lower);
    stem.strip_suffix(".md").unwrap_or(stem).trim()
}

pub(super) fn insert_entry_name_keys(
    path_index: &mut FxHashMap<String, IdBucket>,
    stem_index: &mut FxHashMap<String, IdBucket>,
    title_index: &mut FxHashMap<String, IdBucket>,
    alias_index: &mut FxHashMap<String, IdBucket>,
    entry: &IndexedNote,
) {
    insert_key_str(path_index, path_name_key(&entry.path_lower), &entry.id);
    insert_key_str(stem_index, stem_name_key(&entry.path_lower), &entry.id);
    insert_key_owned(title_index, normalize_name(&entry.title), &entry.id);
    for alias in &entry.aliases {
        insert_key_owned(alias_index, normalize_name(alias), &entry.id);
    }
}

pub(super) fn insert_entry_tags(
    tag_index: &mut BTreeMap<String, BTreeSet<NoteId>>,
    entry: &IndexedNote,
) {
    for tag in &entry.tags_lower {
        if let Some(bucket) = tag_index.get_mut(tag) {
            bucket.insert(entry.id.clone());
        } else {
            tag_index.insert(tag.clone(), BTreeSet::from([entry.id.clone()]));
        }
    }
}

/// Inserts `id` into a name index bucket, moving an owned `key` on miss.
fn insert_key_owned(index: &mut FxHashMap<String, IdBucket>, key: String, id: &NoteId) {
    if key.is_empty() {
        return;
    }
    if let Some(bucket) = index.get_mut(&key) {
        bucket.insert(id.clone());
    } else {
        index.insert(key, IdBucket::Single(id.clone()));
    }
}

/// Inserts `id` into a name index bucket, allocating `key` only on miss.
fn insert_key_str(index: &mut FxHashMap<String, IdBucket>, key: &str, id: &NoteId) {
    if key.is_empty() {
        return;
    }
    if let Some(bucket) = index.get_mut(key) {
        bucket.insert(id.clone());
    } else {
        index.insert(key.to_owned(), IdBucket::Single(id.clone()));
    }
}

/// Removes `id` from a name index bucket, pruning empty buckets.
pub(super) fn remove_bucket_key(index: &mut FxHashMap<String, IdBucket>, key: &str, id: &NoteId) {
    let empty = index.get_mut(key).is_some_and(|bucket| bucket.remove(id));
    if empty {
        index.remove(key);
    }
}

/// Removes `id` from a pending/resolved-by-key bucket, pruning empty buckets.
pub(super) fn remove_key(index: &mut FxHashMap<String, BTreeSet<NoteId>>, key: &str, id: &NoteId) {
    let empty = index.get_mut(key).is_some_and(|ids| {
        ids.remove(id);
        ids.is_empty()
    });
    if empty {
        index.remove(key);
    }
}

/// Returns every normalized name key a note can be resolved by.
pub(super) fn match_keys(entry: &IndexedNote) -> BTreeSet<String> {
    let mut keys = vec![
        path_name_key(&entry.path_lower).to_owned(),
        stem_name_key(&entry.path_lower).to_owned(),
        normalize_name(&entry.title),
    ];
    keys.extend(entry.aliases.iter().map(|alias| normalize_name(alias)));
    keys.retain(|key| !key.is_empty());
    keys.into_iter().collect()
}

/// Normalized name keys split by resolution tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TierKeys {
    pub(super) path: String,
    pub(super) stem: String,
    pub(super) title: String,
    pub(super) aliases: BTreeSet<String>,
}

impl TierKeys {
    pub(super) fn from_entry(entry: &IndexedNote) -> Self {
        Self {
            path: path_name_key(&entry.path_lower).to_owned(),
            stem: stem_name_key(&entry.path_lower).to_owned(),
            title: normalize_name(&entry.title),
            aliases: entry
                .aliases
                .iter()
                .map(|alias| normalize_name(alias))
                .filter(|key| !key.is_empty())
                .collect(),
        }
    }
}

/// Moves one note between two keys in a single tier and records the change.
pub(super) fn sync_name_key(
    index: &mut FxHashMap<String, IdBucket>,
    id: &NoteId,
    old_key: &str,
    new_key: &str,
    removed: &mut BTreeSet<String>,
    added: &mut BTreeSet<String>,
) {
    if old_key == new_key {
        return;
    }
    if !old_key.is_empty() {
        remove_bucket_key(index, old_key, id);
        removed.insert(old_key.to_owned());
    }
    if !new_key.is_empty() {
        insert_key_str(index, new_key, id);
        added.insert(new_key.to_owned());
    }
}

/// Diffs the alias tier so `title <-> aliases` swaps are detected.
pub(super) fn sync_alias_keys(
    index: &mut FxHashMap<String, IdBucket>,
    id: &NoteId,
    old_keys: &BTreeSet<String>,
    new_keys: &BTreeSet<String>,
    removed: &mut BTreeSet<String>,
    added: &mut BTreeSet<String>,
) {
    for key in old_keys.difference(new_keys) {
        remove_bucket_key(index, key, id);
        removed.insert(key.clone());
    }
    for key in new_keys.difference(old_keys) {
        insert_key_str(index, key, id);
        added.insert(key.clone());
    }
}

/// Extensions tried when a wikilink omits one, in resolution order.
const LINK_RESOLUTION_EXTENSIONS: &[&str] = &[
    "md", "canvas", "base", "pdf", "bmp", "png", "jpg", "jpeg", "gif", "svg", "webp", "avif",
    "mp3", "wav", "m4a", "3gp", "flac", "ogg", "oga", "opus", "mp4", "webm", "ogv", "mov", "mkv",
];

#[derive(Debug, Clone)]
struct ResolverEntry {
    path: Arc<str>,
    path_lower: Arc<str>,
    folder_len: usize,
    is_markdown: bool,
}

impl ResolverEntry {
    fn folder_lower(&self) -> &str {
        self.path_lower.get(..self.folder_len).unwrap_or("")
    }
}

#[derive(Debug, Clone)]
enum ResolverBucket {
    Single(ResolverEntry),
    Multiple(Vec<ResolverEntry>),
}

impl ResolverBucket {
    fn push(&mut self, entry: ResolverEntry) {
        match self {
            Self::Single(existing) => {
                let first = existing.clone();
                *self = Self::Multiple(vec![first, entry]);
            }
            Self::Multiple(entries) => {
                entries.push(entry);
            }
        }
    }

    fn remove(&mut self, path: &str) -> bool {
        match self {
            Self::Single(existing) => existing.path.as_ref() == path,
            Self::Multiple(entries) => {
                entries.retain(|candidate| candidate.path.as_ref() != path);
                if entries.is_empty() {
                    return true;
                }
                if entries.len() == 1
                    && let Some(only) = entries.pop()
                {
                    *self = Self::Single(only);
                }
                false
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResolverKind {
    Markdown,
    Attachment,
}

/// Paths that differ only in case, in sorted order.
#[derive(Debug)]
enum CaseVariants {
    One(Arc<str>),
    Many(Vec<Arc<str>>),
}

impl CaseVariants {
    fn add(&mut self, path: Arc<str>) {
        match self {
            Self::One(first) => {
                let mut paths = vec![Arc::clone(first), path];
                paths.sort();
                *self = Self::Many(paths);
            }
            Self::Many(paths) => {
                let at = paths.partition_point(|existing| *existing < path);
                paths.insert(at, path);
            }
        }
    }

    /// Removes `path` and returns whether no variant is left.
    fn remove(&mut self, path: &str) -> bool {
        match self {
            Self::One(only) => only.as_ref() == path,
            Self::Many(paths) => {
                paths.retain(|candidate| candidate.as_ref() != path);
                paths.is_empty()
            }
        }
    }

    /// The variant spelled like `written`, a path with or without its
    /// extension, or else the first one.
    fn pick(&self, written: &str) -> Option<&str> {
        match self {
            Self::One(only) => Some(only),
            Self::Many(paths) => paths
                .iter()
                .find(|path| {
                    path.strip_prefix(written)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                })
                .or_else(|| paths.first())
                .map(AsRef::as_ref),
        }
    }
}

/// Path indexes implementing the link path resolution rules.
#[derive(Debug, Default)]
pub(super) struct LinkPathResolver {
    /// Original-case vault-relative paths.
    files: FxHashSet<Arc<str>>,
    /// Lowercased path -> original paths.
    by_lower: FxHashMap<Arc<str>, CaseVariants>,
    /// Lowercased basename without extension -> pre-lowercased resolver entries.
    by_basename: FxHashMap<String, ResolverBucket>,
}

impl LinkPathResolver {
    fn reserve(&mut self, additional: usize) {
        self.files.reserve(additional);
        self.by_lower.reserve(additional);
        self.by_basename.reserve(additional);
    }

    pub(super) fn insert_arc(&mut self, path: Arc<str>, path_lower: Arc<str>, kind: ResolverKind) {
        if path.is_empty() || !self.files.insert(Arc::clone(&path)) {
            return;
        }
        let folder_len = path_lower.rfind('/').unwrap_or(0);
        let basename_key = basename_no_ext(&path_lower).to_owned();
        if let Some(variants) = self.by_lower.get_mut(&path_lower) {
            variants.add(Arc::clone(&path));
        } else {
            self.by_lower.insert(
                Arc::clone(&path_lower),
                CaseVariants::One(Arc::clone(&path)),
            );
        }
        let entry = ResolverEntry {
            path,
            path_lower,
            folder_len,
            is_markdown: matches!(kind, ResolverKind::Markdown),
        };
        if let Some(bucket) = self.by_basename.get_mut(&basename_key) {
            bucket.push(entry);
        } else {
            self.by_basename
                .insert(basename_key, ResolverBucket::Single(entry));
        }
    }

    pub(super) fn insert(&mut self, path: &str) {
        let normalized = normalize_path(path);
        if normalized.is_empty() || self.files.contains(normalized.as_str()) {
            return;
        }
        let kind = if is_markdown_path(&normalized) {
            ResolverKind::Markdown
        } else {
            ResolverKind::Attachment
        };
        let lower = (!is_ascii_lowercase(&normalized)).then(|| normalized.to_lowercase());
        let path_arc: Arc<str> = Arc::from(normalized);
        let path_lower_arc = lower.map_or_else(|| Arc::clone(&path_arc), Arc::from);
        self.insert_arc(path_arc, path_lower_arc, kind);
    }

    pub(super) fn remove(&mut self, path: &str) {
        let path = normalize_path_cow(path);
        if !self.files.remove(path.as_ref()) {
            return;
        }
        let lower = to_lowercase_cow(path.as_ref());
        if self
            .by_lower
            .get_mut(lower.as_ref())
            .is_some_and(|variants| variants.remove(path.as_ref()))
        {
            self.by_lower.remove(lower.as_ref());
        }
        let key = to_lowercase_cow(basename_no_ext(path.as_ref()));
        let empty = self
            .by_basename
            .get_mut(key.as_ref())
            .is_some_and(|bucket| bucket.remove(path.as_ref()));
        if empty {
            self.by_basename.remove(key.as_ref());
        }
    }

    pub(super) fn exact(&self, path: &str) -> Option<&str> {
        let normalized = normalize_path_cow(path);
        let lowered = to_lowercase_cow(normalized.as_ref());
        self.by_lower
            .get(lowered.as_ref())
            .and_then(|variants| variants.pick(normalized.as_ref()))
    }

    fn with_extensions(&self, stem: &str) -> Option<&str> {
        let stem = normalize_path_cow(stem);
        if has_known_extension(stem.as_ref())
            && let Some(found) = self.exact(stem.as_ref())
        {
            return Some(found);
        }
        let stem_lower = to_lowercase_cow(stem.as_ref());
        let mut candidate = String::with_capacity(stem_lower.len().saturating_add(8));
        candidate.push_str(stem_lower.as_ref());
        candidate.push('.');
        let prefix_len = candidate.len();
        for extension in LINK_RESOLUTION_EXTENSIONS {
            candidate.truncate(prefix_len);
            candidate.push_str(extension);
            if let Some(variants) = self.by_lower.get(candidate.as_str()) {
                return variants.pick(stem.as_ref());
            }
        }
        None
    }

    /// Resolves a link path written in `source_path`, without any subpath.
    fn resolve(&self, target: &str, source_path: &str) -> Option<&str> {
        let trimmed = target.trim();
        let raw: Cow<'_, str> = if trimmed.contains('\\') {
            Cow::Owned(trimmed.replace('\\', "/"))
        } else {
            Cow::Borrowed(trimmed)
        };
        if raw.is_empty() {
            return self.exact(source_path);
        }
        if let Some(absolute) = raw.strip_prefix('/') {
            return self.with_extensions(absolute);
        }
        if raw.starts_with("./") || raw.starts_with("../") || raw == "." || raw == ".." {
            let joined = join_relative(folder_of(source_path), &raw)?;
            return self.with_extensions(&joined);
        }
        let target = normalize_path_cow(&raw);
        if target.contains('/') {
            if let Some(found) = self.with_extensions(&target) {
                return Some(found);
            }
            let joined = join_relative(folder_of(source_path), &target)?;
            return self.with_extensions(&joined);
        }
        // `Chapter 1.1` may be a whole name, or a name with an extension.
        match target.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() => {
                let file = || self.by_name(stem, Some(extension), source_path);
                let name = || self.by_name(&target, None, source_path);
                if has_known_extension(extension) {
                    file().or_else(name)
                } else {
                    name().or_else(file)
                }
            }
            _ => self.by_name(&target, None, source_path),
        }
    }

    /// Finds the best file called `name`, restricted to one extension when the
    /// link gives it.
    fn by_name(&self, name: &str, extension: Option<&str>, source_path: &str) -> Option<&str> {
        let bucket = self.by_basename.get(to_lowercase_cow(name).as_ref())?;
        let extension = extension.map(to_lowercase_cow);
        let candidates = match bucket {
            ResolverBucket::Single(only) => {
                return match extension.as_deref() {
                    Some(extension) if !matches_dot_extension(&only.path_lower, extension) => None,
                    _ => Some(&*only.path),
                };
            }
            ResolverBucket::Multiple(candidates) => candidates,
        };

        let source_norm = normalize_path_cow(source_path);
        let source_folder = to_lowercase_cow(folder_of(source_norm.as_ref()));
        candidates
            .iter()
            .filter(|entry| {
                extension
                    .as_deref()
                    .is_none_or(|extension| matches_dot_extension(&entry.path_lower, extension))
            })
            .min_by_key(|entry| {
                let markdown = u8::from(!(extension.is_none() && entry.is_markdown));
                let entry_folder = entry.folder_lower();
                let root = u8::from(!entry_folder.is_empty());
                let same_folder = u8::from(entry_folder != source_folder.as_ref());
                (
                    markdown,
                    root,
                    same_folder,
                    entry.path.len(),
                    &*entry.path_lower,
                )
            })
            .map(|entry| &*entry.path)
    }
}

pub(super) fn is_ascii_lowercase(text: &str) -> bool {
    text.is_ascii() && text.bytes().all(|byte| !byte.is_ascii_uppercase())
}

fn to_lowercase_cow(text: &str) -> Cow<'_, str> {
    if is_ascii_lowercase(text) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.to_lowercase())
    }
}

fn normalize_path_cow(path: &str) -> Cow<'_, str> {
    if !path.contains('\\') && !path.starts_with('/') && !path.ends_with('/') {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(normalize_path(path))
    }
}

fn matches_dot_extension(path_lower: &str, ext_lower: &str) -> bool {
    path_lower
        .strip_suffix(ext_lower)
        .is_some_and(|stem| stem.ends_with('.'))
}

/// Returns whether a path or extension is one the vault recognizes.
fn has_known_extension(path_or_extension: &str) -> bool {
    let extension = path_or_extension
        .rsplit_once('.')
        .map_or(path_or_extension, |(_, extension)| extension);
    LINK_RESOLUTION_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// Returns whether a path ends in `.md`, ignoring case.
pub(super) fn is_markdown_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(stem, extension)| !stem.is_empty() && extension.eq_ignore_ascii_case("md"))
}

/// Normalizes a vault path for resolution: `/` separators, no outer slashes.
pub(super) fn normalize_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

/// Returns whether `path` is a relative, traversal-free vault path.
pub(super) fn is_safe_vault_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path
            .split('/')
            .any(|component| component.is_empty() || component == "." || component == "..")
}

/// Returns the file name without folder or extension.
fn basename_no_ext(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Returns the folder part of a vault path (`""` at the root).
fn folder_of(path: &str) -> &str {
    path.rfind('/')
        .map_or("", |index| path.get(..index).unwrap_or(""))
}

/// Removes the final extension from a path, if it has one.
fn strip_final_extension(path: &str) -> Option<&str> {
    match path.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.contains('/') => Some(stem),
        _ => None,
    }
}

/// Joins `relative` onto `folder`, resolving `.` and `..`; `None` outside the vault.
fn join_relative(folder: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for segment in relative.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Returns the lookup keys that can make a link resolve to `path`.
pub(super) fn path_lookup_keys(path: &str) -> BTreeSet<String> {
    let normalized = normalize_path(path).to_lowercase();
    let mut keys = BTreeSet::new();
    if normalized.is_empty() {
        return keys;
    }
    keys.insert(normalized.clone());
    if let Some(without_extension) = strip_final_extension(&normalized) {
        keys.insert(without_extension.to_owned());
    }
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    keys.insert(name.to_owned());
    keys.insert(basename_no_ext(name).to_owned());
    keys
}

/// Returns every key a pending link can later match against an added file.
pub(super) fn lookup_keys(target: &str, source_path: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let key = normalize_name(target);
    if !key.is_empty() {
        keys.insert(key);
    }
    let raw = target.trim().replace('\\', "/");
    let normalized = normalize_path(&raw);
    if !normalized.is_empty() {
        keys.extend(path_lookup_keys(&normalized));
    }
    if (raw.starts_with("./") || raw.starts_with("../") || raw == "." || raw == "..")
        && let Some(joined) = join_relative(folder_of(source_path), &raw)
    {
        keys.extend(path_lookup_keys(&joined));
    }
    keys
}

/// Normalizes a raw wikilink target or name key.
///
/// Lowercasing follows Unicode simple case mapping, not full case folding:
/// Greek final sigma (`ς`) and `σ` stay distinct, as do `ß` and `ss`. Targets
/// that differ only by such a mapping are treated as different notes.
fn normalize_name_cow(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim().trim_start_matches("./").trim_start_matches('/');
    let trimmed = trimmed.strip_suffix(".md").unwrap_or(trimmed).trim();
    if !trimmed.contains('\\')
        && !trimmed.starts_with('/')
        && trimmed.is_ascii()
        && trimmed.bytes().all(|byte| !byte.is_ascii_uppercase())
    {
        return Cow::Borrowed(trimmed);
    }
    Cow::Owned(normalize_name(raw))
}

pub(super) fn normalize_name(raw: &str) -> String {
    let normalized = raw.trim().trim_start_matches("./").replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    let lowered = normalized.to_lowercase();
    let without_extension = lowered.strip_suffix(".md").unwrap_or(&lowered);
    without_extension.trim().to_owned()
}

/// Normalizes a tag for case-insensitive lookup.
///
/// Like [`normalize_name`], this uses Unicode lowercasing rather than full
/// case folding.
pub(super) fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').to_lowercase()
}

/// Builds a backlink record for one resolved link.
pub(super) fn make_backlink(entry: &IndexedNote, link: &WikiLink, snippet: String) -> Backlink {
    Backlink {
        source: entry.id.clone(),
        source_path: entry.path.clone(),
        line: link.line,
        snippet,
        heading: link.heading.clone(),
        block_id: link.block_id().map(str::to_owned),
        embed: link.embed,
        link_text: link.target.clone(),
    }
}
