//! Cached contents of the sidebar panes and the keys that make them stale.

use std::collections::BTreeSet;

use super::{
    Backlink, CanvasBacklink, ExternalKind, FileSortOrder, FootnoteSummary, HashMap, MentionMatch,
    MentionSection, NoteId, NotePath, OnOff, OutlineEntry, PaletteEntry, PaletteMode,
    ParsedMarkdown, PluginId, PropertyRow, SearchResult, SearchSortOrder, TagNode, UiPanel,
    VaultCacheKey, VaultPropertyEntry,
};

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

#[derive(Debug, Default)]
pub(super) struct PaletteCache {
    pub(super) key: Option<PaletteCacheKey>,
    pub(super) entries: Vec<PaletteEntry>,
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
    pub(super) outgoing_finder: Option<(IndexCacheKey, crate::panes::MentionFinder)>,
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
    pub(super) backlinks: Vec<Backlink>,
    pub(super) canvas_backlinks: Vec<CanvasBacklink>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FootnoteCacheKey {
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
    pub(super) all_properties_key: Option<IndexCacheKey>,
    pub(super) all_properties: Vec<VaultPropertyEntry>,
}

/// Cached note statistics shown in the status bar.
#[derive(Debug, Clone)]
pub(super) struct StatusStatistics {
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
    pub(super) note: NoteId,
    pub(super) revision: u64,
    pub(super) rows: Vec<PropertyRow>,
    pub(super) outline: Vec<OutlineEntry>,
}

#[derive(Debug, Clone)]
pub(super) struct CachedPreview {
    pub(super) revision: u64,
    pub(super) plugins: u64,
    pub(super) options: crate::preview::ReadingOptions,
    pub(super) parsed: ParsedMarkdown,
}
