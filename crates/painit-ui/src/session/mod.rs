//! Headless vault and workspace session backing the GPUI views.
//!
//! The session owns the domain state (vault, index, workspace tabs, drafts,
//! conflict tracking, plugin catalog) but contains no GPUI types. It is created
//! on the UI thread and is thoroughly testable in headless CI.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use painit_core::CorePlugins;
use painit_core::commands::CommandRegistry;
use painit_core::settings::CORE_PLUGINS;
use painit_core::{
    AppearanceConfig, Backlink, CacheLoadStats, ConflictError, ConflictTracker, ContentDigest,
    Document, FileFingerprint, FullTextQuery, IndexCacheSnapshot, IndexError, Note, NoteContent,
    NoteId, NotePath, NoteUpdate, PluginId, SearchDocument, SearchHit, SearchIndex, SearchQuery,
    SearchResult, SwitcherCandidate, SwitcherItem, Tab, TabId, UiEvent, UiPanel, Vault,
    VaultChange, VaultError, VaultId, VaultIndex, Workspace, WorkspaceError, plan_rename,
    rank_switcher, reconcile_notes,
};
use thiserror::Error;

use crate::backend::{
    BackendError, ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend,
    VaultSettings,
};

mod external;
mod folders;
mod lifecycle;
mod notes;
mod plugins;
mod queries;
mod recovery;
mod settings;
mod tabs;

#[cfg(test)]
mod tests;

/// Errors raised by session operations.
#[derive(Debug, Error)]
pub enum SessionError {
    /// No vault has been opened yet.
    #[error("no vault is open")]
    NoVault,
    /// A note is not present in the active vault index.
    #[error("note `{0}` is not indexed")]
    NoteNotFound(NoteId),
    /// A note has no in-memory draft because it was never opened.
    #[error("note `{0}` has no open draft")]
    NoteNotOpen(NoteId),
    /// A note already occupies the requested path.
    #[error("a note already exists at `{0}`")]
    NoteExists(String),
    /// A note cannot be renamed while an affected note has unsaved edits.
    #[error("save all open notes before renaming `{0}`")]
    DirtyRename(NoteId),
    /// A note cannot be deleted while it or an open copy has unsaved edits.
    #[error("save the note before deleting `{0}`")]
    DirtyDelete(NoteId),
    /// The backend reported a filesystem, configuration, or plugin failure.
    #[error(transparent)]
    Backend(#[from] BackendError),
    /// A vault domain operation failed.
    #[error(transparent)]
    Vault(#[from] VaultError),
    /// A vault index operation failed.
    #[error(transparent)]
    Index(#[from] IndexError),
    /// A workspace layout operation failed.
    #[error(transparent)]
    Workspace(#[from] WorkspaceError),
    /// Rename or conflict planning failed.
    #[error(transparent)]
    Conflict(#[from] ConflictError),
}

/// Behaviour of a save operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    /// Refuse to overwrite a note that changed on disk since it was loaded.
    CheckConflict,
    /// Overwrite the on-disk note with the local draft.
    Force,
}

/// Result of saving a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    /// The draft was written and the digest was updated.
    Saved(ContentDigest),
    /// The note changed or was deleted on disk since it was loaded.
    Conflict {
        /// Vault-relative path of the conflicting note.
        path: NotePath,
        /// Whether the disk copy changed or was deleted.
        kind: ConflictKind,
        /// Digest recorded when the note was loaded or last saved.
        expected: ContentDigest,
        /// Digest currently observed on disk.
        observed: ContentDigest,
    },
}

/// User choice for an external-modification conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    /// Overwrite the on-disk note with the local draft.
    KeepLocal,
    /// Discard the local draft and reload the on-disk note.
    ReloadDisk,
    /// Preserve the local draft as a separate conflict copy, then reload.
    SaveCopy,
}

/// A note whose on-disk version changed while a local draft was open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictNotice {
    /// Note identifier.
    pub note: NoteId,
    /// Vault-relative path.
    pub path: NotePath,
    /// Whether the disk copy changed or was deleted.
    pub kind: ConflictKind,
    /// Digest recorded when the note was loaded.
    pub expected: ContentDigest,
    /// Digest currently observed on disk.
    pub observed: ContentDigest,
}

/// Kind of external change that produced a conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    /// The note content changed on disk.
    Modified,
    /// The note file was removed on disk.
    Deleted,
}

/// Notes affected by a batch of external filesystem changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalUpdate {
    /// Notes whose clean draft was refreshed from disk.
    pub reloaded: Vec<NoteId>,
    /// Notes removed from the vault.
    pub removed: Vec<NoteId>,
    /// Notes that need user conflict resolution.
    pub conflicts: Vec<ConflictNotice>,
    /// Non-fatal diagnostics.
    pub diagnostics: Vec<String>,
}

impl ExternalUpdate {
    /// Returns whether the update requires UI attention.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.reloaded.is_empty()
            && self.removed.is_empty()
            && self.conflicts.is_empty()
            && self.diagnostics.is_empty()
    }
}

/// Cache key identifying the active vault, index, and plugin catalog state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VaultCacheKey {
    /// Monotonic epoch incremented on every [`Session::apply_snapshot`].
    pub vault_epoch: u64,
    /// Active vault index generation, or `0` when no vault is open.
    pub index_generation: u64,
    /// Monotonic generation incremented whenever the plugin catalog changes.
    pub plugin_generation: u64,
}

/// On-disk digest and fingerprint tracked per indexed note for cache persistence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteCacheMeta {
    /// SHA-256 digest of the note's content when indexed or saved.
    pub digest: ContentDigest,
    /// Last observed file length and modification timestamp.
    pub fingerprint: FileFingerprint,
}

/// Loaded vault snapshot produced on a background worker.
pub struct VaultSnapshot {
    /// Vault descriptor.
    pub vault: Vault,
    /// Fully populated index.
    pub index: VaultIndex,
    /// Discovered plugin catalog for the vault and global plugin roots.
    pub plugins: PluginCatalog,
    /// Configuration loaded from `<vault>/.painit/`.
    pub settings: VaultSettings,
    /// Non-fatal notes that could not be read.
    pub diagnostics: Vec<String>,
    /// Per-note fingerprint and digest metadata from cache reconciliation.
    pub cache_meta: BTreeMap<NoteId, NoteCacheMeta>,
    /// Cache hit/miss statistics observed while loading the snapshot.
    pub cache_stats: CacheLoadStats,
}

impl std::fmt::Debug for VaultSnapshot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VaultSnapshot")
            .field("vault", &self.vault)
            .field("note_count", &self.index.len())
            .field("plugin_count", &self.plugins.plugins.len())
            .field("settings_diagnostics", &self.settings.diagnostics)
            .field("diagnostics", &self.diagnostics)
            .field("cache_meta", &self.cache_meta)
            .field("cache_stats", &self.cache_stats)
            .finish()
    }
}

/// In-memory draft for a note.
#[derive(Debug, Clone)]
struct Draft {
    saved: NoteContent,
    content: String,
    digest: ContentDigest,
    revision: u64,
}

impl Draft {
    fn new(content: NoteContent) -> Self {
        let digest = content.digest();
        Self {
            saved: content.clone(),
            content: content.into_string(),
            digest,
            revision: 1,
        }
    }

    fn is_modified(&self) -> bool {
        self.content.as_str() != self.saved.as_str()
    }

    fn set_content(&mut self, content: String) {
        if self.content != content {
            self.content = content;
            self.revision = next_revision(self.revision);
        }
    }

    fn reload(&mut self, content: NoteContent) {
        if self.content != content.as_str() {
            self.revision = next_revision(self.revision);
        }
        self.digest = content.digest();
        self.content = content.as_str().to_owned();
        self.saved = content;
    }
}

const fn next_revision(current: u64) -> u64 {
    let next = current.wrapping_add(1);
    if next == 0 { 1 } else { next }
}

/// One open vault and its index, drafts, and watcher.
struct VaultContext {
    vault: Vault,
    index: VaultIndex,
    drafts: BTreeMap<NoteId, Draft>,
    conflicts: ConflictTracker,
    feed: Option<Arc<dyn ChangeFeed>>,
    settings: VaultSettings,
    search: RefCell<SearchCache>,
    cache_meta: BTreeMap<NoteId, NoteCacheMeta>,
    diagnostics: Vec<String>,
}

/// Prepared full-text index and the index generation it was built from.
#[derive(Debug, Default)]
struct SearchCache {
    generation: u64,
    index: SearchIndex,
}

/// Presentation-facing application session.
pub struct Session {
    backend: Arc<dyn UiBackend>,
    vault: Option<VaultContext>,
    workspace: Workspace,
    plugins: PluginCatalog,
    commands: CommandRegistry,
    theme: ThemeDefinition,
    status: String,
    vault_epoch: u64,
    plugin_generation: u64,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Session")
            .field("vault", &self.vault.as_ref().map(|context| &context.vault))
            .field("tab_count", &self.workspace.tab_count())
            .field("plugin_count", &self.plugins.plugins.len())
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Creates a session with no open vault.
    #[must_use]
    pub fn new(backend: Arc<dyn UiBackend>) -> Self {
        let roots = backend.plugin_roots(None);
        let plugins = backend.discover_plugins(&roots);
        let theme = plugins
            .active_theme()
            .and_then(|plugin| backend.theme_for(&plugin.id).ok())
            .unwrap_or_default();
        Self {
            backend,
            vault: None,
            workspace: Workspace::new(),
            plugins,
            commands: CommandRegistry::with_known_ids(),
            theme,
            status: "Ready".to_owned(),
            vault_epoch: 0,
            plugin_generation: 1,
        }
    }

    /// Returns the backend used by the session.
    #[must_use]
    pub fn backend(&self) -> &Arc<dyn UiBackend> {
        &self.backend
    }

    /// Returns the open vault descriptor.
    #[must_use]
    pub fn vault(&self) -> Option<&Vault> {
        self.vault.as_ref().map(|context| &context.vault)
    }

    /// Returns the open vault root.
    #[must_use]
    pub fn vault_root(&self) -> Option<&Path> {
        self.vault.as_ref().map(|context| context.vault.root())
    }

    /// Returns the vault-relative path of an indexed note.
    #[must_use]
    pub fn note_path(&self, note: &NoteId) -> Option<&NotePath> {
        self.vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(painit_core::index::IndexedNote::path)
    }

    /// Replaces the workspace layout, keeping the vault and its drafts.
    pub fn replace_workspace(&mut self, workspace: Workspace) {
        self.workspace = workspace;
        self.status = "Workspace loaded".to_owned();
    }

    /// Returns the active workspace.
    #[must_use]
    pub const fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    /// Returns the active workspace mutably.
    pub const fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspace
    }

    /// Returns the active vault index.
    #[must_use]
    pub fn index(&self) -> Option<&VaultIndex> {
        self.vault.as_ref().map(|context| &context.index)
    }

    /// Returns the current index generation, or `0` without a vault.
    #[must_use]
    pub fn vault_generation(&self) -> u64 {
        self.index().map_or(0, VaultIndex::generation)
    }

    /// Returns a cache key covering the vault epoch, index generation, and plugin generation.
    #[must_use]
    pub fn cache_key(&self) -> VaultCacheKey {
        VaultCacheKey {
            vault_epoch: self.vault_epoch,
            index_generation: self.vault_generation(),
            plugin_generation: self.plugin_generation,
        }
    }

    /// Returns the content revision for an open draft, or `0` when none is loaded.
    #[must_use]
    pub fn note_revision(&self, id: &NoteId) -> u64 {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(id))
            .map_or(0, |draft| draft.revision)
    }

    /// Returns the discovered plugin catalog.
    #[must_use]
    pub const fn plugins(&self) -> &PluginCatalog {
        &self.plugins
    }

    /// Returns the active color theme.
    #[must_use]
    pub const fn theme(&self) -> &ThemeDefinition {
        &self.theme
    }

    /// Returns the current status line.
    #[must_use]
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Replaces the status line.
    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = status.into();
    }

    /// Returns non-fatal diagnostics for the active vault.
    #[must_use]
    pub fn diagnostics(&self) -> &[String] {
        self.vault
            .as_ref()
            .map_or(&[], |context| context.diagnostics.as_slice())
    }

    /// Returns the watcher feed for the active vault, if watching succeeded.
    #[must_use]
    pub fn change_feed(&self) -> Option<Arc<dyn ChangeFeed>> {
        self.vault
            .as_ref()
            .and_then(|context| context.feed.as_ref().map(Arc::clone))
    }

    /// Returns the identifier of the focused tab's note.
    #[must_use]
    pub fn active_note(&self) -> Option<&NoteId> {
        self.workspace.focused_tab().map(Tab::note)
    }

    /// Returns the note content draft for a note.
    #[must_use]
    pub fn note_content(&self, note: &NoteId) -> Option<&str> {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(|draft| draft.content.as_str())
    }

    /// Returns the saved content for a note.
    #[must_use]
    pub fn saved_content(&self, note: &NoteId) -> Option<&str> {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(|draft| draft.saved.as_str())
    }

    /// Returns whether a note has unsaved edits.
    #[must_use]
    pub fn is_dirty(&self, note: &NoteId) -> bool {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .is_some_and(Draft::is_modified)
    }

    /// Returns every note with unsaved local edits.
    #[must_use]
    pub fn dirty_notes(&self) -> Vec<NoteId> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .drafts
                .iter()
                .filter(|(_, draft)| draft.is_modified())
                .map(|(note, _)| note.clone())
                .collect()
        })
    }

    /// Returns whether any open draft has unsaved edits.
    #[must_use]
    pub fn has_dirty_notes(&self) -> bool {
        !self.dirty_notes().is_empty()
    }

    /// Drops the local draft for `note`, restoring the indexed content.
    pub fn discard_draft(&mut self, note: &NoteId) {
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        if let Some(indexed) = context.index.note(note) {
            let content = indexed.content().clone();
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.reload(content);
            }
        }
        self.mark_tabs_clean(note);
    }

    /// Drops every unsaved draft.
    pub fn discard_all_drafts(&mut self) {
        for note in self.dirty_notes() {
            self.discard_draft(&note);
        }
    }

    /// Returns the display title for a note.
    #[must_use]
    pub fn note_title(&self, note: &NoteId) -> Option<&str> {
        self.vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(painit_core::IndexedNote::title)
    }

    /// Builds a serializable cache snapshot for the active vault and its index generation.
    #[must_use]
    pub fn index_cache_snapshot(&self) -> Option<(PathBuf, u64, IndexCacheSnapshot)> {
        let context = self.vault.as_ref()?;
        let notes: Vec<_> = context
            .index
            .notes()
            .map(|indexed| {
                let (fingerprint, digest) = context.cache_meta.get(indexed.id()).map_or_else(
                    || {
                        let len =
                            u64::try_from(indexed.content().as_str().len()).unwrap_or(u64::MAX);
                        (FileFingerprint::unknown(len), indexed.content().digest())
                    },
                    |meta| (meta.fingerprint, meta.digest),
                );
                indexed.to_cached(fingerprint, digest)
            })
            .collect();
        Some((
            context.vault.root().to_path_buf(),
            context.index.generation(),
            IndexCacheSnapshot::new(notes),
        ))
    }
}

/// Loads a vault into an index on a background worker.
///
/// # Errors
///
/// Returns [`SessionError::Backend`] when scanning fails and
/// [`SessionError::Vault`] when the vault descriptor is invalid.
pub fn load_vault(backend: &dyn UiBackend, root: PathBuf) -> Result<VaultSnapshot, SessionError> {
    let scan = backend
        .scan_vault_fingerprints(&root)
        .map_err(SessionError::Backend)?;
    let vault_id = VaultId::new(format!("vault:{}", root.display()))?;
    let vault = Vault::new(vault_id, &root)?;

    let cached = backend.load_index_cache(&root);
    let reconciled = reconcile_notes(&scan.notes, cached, |path| backend.read_note(&root, path));

    let mut diagnostics: Vec<String> = reconciled
        .read_errors
        .into_iter()
        .map(|(path, error)| format!("{}: {error}", path.as_str()))
        .collect();

    let mut cache_meta = BTreeMap::new();
    for entry in &reconciled.entries {
        cache_meta.insert(
            NoteId::from_path(&entry.path),
            NoteCacheMeta {
                digest: entry.digest,
                fingerprint: entry.fingerprint,
            },
        );
    }

    let index = build_reconciled_index(
        &root,
        &reconciled.entries,
        &scan.attachments,
        &mut diagnostics,
        &mut cache_meta,
    );

    let stats = reconciled.stats;
    if reconciled.should_persist {
        let snapshot = IndexCacheSnapshot::new(reconciled.entries);
        if let Err(error) = backend.save_index_cache(&root, &snapshot) {
            tracing::warn!(
                %error,
                vault = %root.display(),
                "failed to persist vault index cache"
            );
        }
    }

    tracing::info!(
        vault = %root.display(),
        notes = index.len(),
        stat_hits = stats.stat_hits,
        digest_hits = stats.digest_hits,
        parsed = stats.parsed,
        removed = stats.removed,
        "loaded vault index"
    );

    let roots = backend.plugin_roots(Some(&root));
    let plugins = backend.discover_plugins(&roots);
    let settings = backend.load_vault_settings(&root);
    Ok(VaultSnapshot {
        vault,
        index,
        plugins,
        settings,
        diagnostics,
        cache_meta,
        cache_stats: stats,
    })
}

fn build_reconciled_index(
    root: &Path,
    entries: &[painit_core::CachedNote],
    attachments: &[String],
    diagnostics: &mut Vec<String>,
    cache_meta: &mut BTreeMap<NoteId, NoteCacheMeta>,
) -> VaultIndex {
    match VaultIndex::from_cached(entries, attachments) {
        Ok(index) => index,
        Err(error) => {
            tracing::warn!(
                %error,
                vault = %root.display(),
                "bulk index load hit a conflict; falling back to per-note insertion"
            );
            let mut fallback = VaultIndex::new();
            for entry in entries {
                let note = Note::new(entry.path.clone(), NoteContent::new(entry.content.clone()));
                let document = Document::parse(note.content().as_str(), note.title());
                if let Err(insert_error) = fallback.upsert_note(&note, &document) {
                    diagnostics.push(format!("{}: {insert_error}", entry.path.as_str()));
                    cache_meta.remove(note.id());
                }
            }
            for attachment in attachments {
                let _inserted = fallback.insert_attachment(attachment);
            }
            fallback
        }
    }
}

/// Milliseconds since the Unix epoch, saturating at zero for a pre-epoch clock.
fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}
