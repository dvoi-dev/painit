//! Cached contents of the sidebar panes and the keys that make them stale.

#![allow(
    clippy::redundant_pub_crate,
    reason = "crate-visible cache keys live in this private module"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use super::{
    Backlink, CanvasBacklink, CommandId, ExternalKind, FileSortOrder, FootnoteSummary, HashMap,
    MentionMatch, MentionSection, NoteId, NotePath, OnOff, OutlineEntry, PaletteEntry, PaletteMode,
    ParsedMarkdown, PluginId, PropertyRow, SearchResult, SearchSortOrder, TagNode, UiBackend,
    UiPanel, VaultCacheKey, VaultIndex, VaultPropertyEntry,
};

/// Owned view of the vault index shared with background sidebar jobs.
pub(super) struct SidebarJobSnapshot {
    pub(super) index: VaultIndex,
    pub(super) excluded: HashSet<NoteId>,
    pub(super) backend: Arc<dyn UiBackend>,
    pub(super) root: Option<PathBuf>,
}

impl std::fmt::Debug for SidebarJobSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SidebarJobSnapshot")
            .field("notes", &self.index.len())
            .finish_non_exhaustive()
    }
}

/// One rendered declarative plugin panel.
#[derive(Debug, Clone)]
pub(super) struct PanelState {
    pub(super) plugin: PluginId,
    pub(super) panel: UiPanel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaletteCacheKey {
    pub(super) vault: VaultCacheKey,
    pub(super) mode: PaletteMode,
    pub(super) query: String,
}

/// Plugin catalog state and active note path that decide command availability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PluginCommandAvailabilityKey {
    pub(super) vault_epoch: u64,
    pub(super) plugin_generation: u64,
    pub(super) active_path: Option<String>,
}

/// Whether each plugin command is available for the checked active note.
pub(super) type PluginCommandAvailability = BTreeMap<PluginId, BTreeMap<CommandId, bool>>;

/// Availability snapshot computed off the UI thread and the inputs it covers.
#[derive(Debug, Clone)]
pub(super) struct CachedCommandAvailability {
    pub(super) key: PluginCommandAvailabilityKey,
    pub(super) availability: Arc<PluginCommandAvailability>,
}

#[derive(Debug, Default)]
pub(super) struct PaletteCache {
    pub(super) key: Option<PaletteCacheKey>,
    pub(super) entries: Vec<PaletteEntry>,
    /// Plugin command checks last completed in the background.
    pub(super) command_availability: Option<CachedCommandAvailability>,
    pub(super) command_availability_pending: Option<PluginCommandAvailabilityKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct IndexCacheKey {
    pub(super) vault_epoch: u64,
    pub(super) index_generation: u64,
}

impl IndexCacheKey {
    pub(super) const fn from_vault_key(key: VaultCacheKey) -> Self {
        Self {
            vault_epoch: key.vault_epoch,
            index_generation: key.index_generation,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileTreeCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) collapsed_version: u64,
    pub(super) sort: FileSortOrder,
    pub(super) unsupported: OnOff,
}

#[derive(Debug, Default)]
pub(super) struct FileTreeCache {
    pub(super) key: Option<FileTreeCacheKey>,
    pub(super) rows: Vec<FileTreeRow>,
}

/// One row in the virtualized file tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FileTreeRow {
    Directory {
        path: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    Note {
        path: NotePath,
        note: NoteId,
        title: String,
        depth: usize,
    },
    External {
        path: String,
        note: NoteId,
        title: String,
        kind: ExternalKind,
        depth: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SearchCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) query: String,
    pub(super) tag_filter: Option<String>,
    pub(super) folder_filter: Option<String>,
    pub(super) sort: SearchSortOrder,
    pub(super) excluded: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct SearchCache {
    pub(super) key: Option<SearchCacheKey>,
    pub(super) hits: Vec<SearchResult>,
    pub(super) error: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct TagsCache {
    pub(super) key: Option<IndexCacheKey>,
    pub(super) tags: Vec<(String, usize)>,
    pub(super) tree: Vec<TagNode>,
}

/// The Calendar pane's month and the index state it was read for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CalendarCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) year: i16,
    pub(super) month: i8,
    pub(super) format: String,
    pub(super) folder: String,
}

#[derive(Debug, Default)]
pub(super) struct CalendarCache {
    pub(super) key: Option<CalendarCacheKey>,
    pub(super) grid: Option<painit_core::periodic::MonthGrid>,
    /// Dates whose daily note exists, as `(year, month, day)`.
    pub(super) existing: BTreeSet<(i16, i8, i8)>,
}

/// File times by note, and the index state they were read for.
pub(super) type BacklinkTimes = (Option<IndexCacheKey>, HashMap<NoteId, (u64, u64)>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MentionCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) note: NoteId,
    pub(super) extra_context: bool,
}

#[derive(Debug, Default)]
pub(super) struct MentionCache {
    pub(super) incoming_key: Option<MentionCacheKey>,
    pub(super) outgoing_key: Option<MentionCacheKey>,
    pub(super) incoming_pending: Option<MentionCacheKey>,
    pub(super) outgoing_pending: Option<MentionCacheKey>,
    pub(super) incoming: MentionSection,
    pub(super) outgoing: Vec<MentionMatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BacklinkCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) note: NoteId,
}

#[derive(Debug, Default)]
pub(super) struct BacklinkCache {
    pub(super) key: Option<BacklinkCacheKey>,
    pub(super) pending: Option<BacklinkCacheKey>,
    pub(super) backlinks: Vec<Backlink>,
    pub(super) canvas_backlinks: Vec<CanvasBacklink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FootnoteCacheKey {
    pub(super) vault_epoch: u64,
    pub(super) note: NoteId,
    pub(super) revision: u64,
}

#[derive(Debug, Default)]
pub(super) struct FootnoteCache {
    pub(super) key: Option<FootnoteCacheKey>,
    pub(super) entries: Vec<FootnoteSummary>,
}

#[derive(Debug, Default)]
pub(super) struct SidebarCache {
    pub(super) file_tree: FileTreeCache,
    pub(super) search: SearchCache,
    pub(super) tags: TagsCache,
    pub(super) calendar: CalendarCache,
    pub(super) backlinks: BacklinkCache,
    pub(super) mentions: MentionCache,
    pub(super) footnotes: FootnoteCache,
    pub(super) doc_backlinks: HashMap<NoteId, DocBacklinkCache>,
    pub(super) doc_backlinks_pending: HashMap<NoteId, DocBacklinkCacheKey>,
    pub(super) all_properties_key: Option<IndexCacheKey>,
    pub(super) all_properties_pending: Option<IndexCacheKey>,
    pub(super) all_properties: Vec<VaultPropertyEntry>,
    pub(super) index_snapshot: Option<(IndexCacheKey, Arc<SidebarJobSnapshot>)>,
}

/// Cached note statistics shown in the status bar.
#[derive(Debug, Clone)]
pub(super) struct StatusStatistics {
    pub(super) vault_epoch: u64,
    pub(super) note: NoteId,
    pub(super) revision: u64,
    pub(super) stats: painit_core::text::TextStatistics,
}

/// Notes and mentions cached for in-document backlinks blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DocBacklinkCacheKey {
    pub(super) index: IndexCacheKey,
    pub(super) note: NoteId,
    pub(super) extra_context: bool,
}

#[derive(Debug, Default)]
pub(super) struct DocBacklinkCache {
    pub(super) key: Option<DocBacklinkCacheKey>,
    pub(super) backlinks: Vec<Backlink>,
    pub(super) mentions: MentionSection,
}

/// Parsed active note used by the properties and outline panes.
#[derive(Debug, Clone)]
pub(super) struct PaneDocument {
    pub(super) vault_epoch: u64,
    pub(super) note: NoteId,
    pub(super) revision: u64,
    pub(super) rows: Vec<PropertyRow>,
    pub(super) outline: Vec<OutlineEntry>,
}

/// Inputs that change a built backlinks group list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BacklinkGroupsKey {
    pub(super) index: IndexCacheKey,
    pub(super) extra: bool,
    pub(super) query: String,
    pub(super) sort: FileSortOrder,
    pub(super) links: Option<BacklinkCacheKey>,
    pub(super) mentions: Option<MentionCacheKey>,
    pub(super) doc: Option<DocBacklinkCacheKey>,
}

#[derive(Debug, Clone)]
pub(super) struct CachedPreview {
    pub(super) vault_epoch: u64,
    pub(super) revision: u64,
    pub(super) plugins: u64,
    pub(super) source_path: Option<String>,
    pub(super) options: crate::preview::ReadingOptions,
    /// Whether `parsed` came from plugin-transformed Markdown.
    pub(super) transformed: bool,
    pub(super) parsed: ParsedMarkdown,
}

/// Inputs that decide one note's Wasm-transformed Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkdownTransformKey {
    pub(super) vault_epoch: u64,
    pub(super) plugin_generation: u64,
    pub(super) note: NoteId,
    pub(super) revision: u64,
    /// Content digest for notes without a draft, which have no revision.
    pub(super) content_digest: Option<[u8; 32]>,
    pub(super) source_path: Option<String>,
}

/// Plugin-transformed Markdown cached for one note revision.
#[derive(Debug, Clone)]
pub(super) struct CachedMarkdownTransform {
    pub(super) key: MarkdownTransformKey,
    pub(super) transformed: Arc<String>,
}

/// The transform key a preview was parsed with and its text once ready.
#[derive(Debug, Clone)]
pub(crate) struct MarkdownTransformLookup {
    pub(super) key: MarkdownTransformKey,
    pub(crate) transformed: Option<Arc<String>>,
}

/// Cached Markdown transforms and the jobs still computing them.
#[derive(Debug, Default)]
pub(super) struct MarkdownTransformCache {
    pub(super) entries: HashMap<NoteId, CachedMarkdownTransform>,
    pub(super) pending: HashMap<NoteId, MarkdownTransformKey>,
}
