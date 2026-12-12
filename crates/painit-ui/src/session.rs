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
    AppearanceConfig, Backlink, ConflictError, ConflictTracker, ContentDigest, Document,
    FullTextQuery, IndexError, Note, NoteContent, NoteId, NotePath, NoteUpdate, PluginId,
    SearchDocument, SearchHit, SearchIndex, SearchQuery, SearchResult, SwitcherCandidate,
    SwitcherItem, Tab, TabId, UiEvent, UiPanel, Vault, VaultChange, VaultError, VaultId,
    VaultIndex, Workspace, WorkspaceError, plan_rename, rank_switcher,
};
use thiserror::Error;

use crate::backend::{
    ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend, VaultSettings,
};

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
    /// The backend reported a filesystem-level failure.
    #[error("vault I/O error: {0}")]
    Backend(String),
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

    /// Applies a fully loaded vault snapshot and resets the workspace.
    ///
    /// # Errors
    ///
    /// A watcher failure is not fatal: diagnostics record that external change
    /// watching is unavailable and the vault still opens.
    pub fn apply_snapshot(&mut self, snapshot: VaultSnapshot) -> Result<(), SessionError> {
        let root = snapshot.vault.root().to_path_buf();
        let feed = match self.backend.watch_vault(&root) {
            Ok(feed) => Some(feed),
            Err(error) => {
                tracing::warn!(%error, "vault watcher unavailable");
                None
            }
        };
        let mut diagnostics = snapshot.diagnostics;
        diagnostics.extend(snapshot.settings.diagnostics.iter().cloned());
        if feed.is_none() {
            diagnostics.push("external change watching is unavailable for this vault".to_owned());
        }
        self.workspace = Workspace::new();
        self.vault = Some(VaultContext {
            vault: snapshot.vault,
            index: snapshot.index,
            drafts: BTreeMap::new(),
            conflicts: ConflictTracker::new(),
            feed,
            settings: snapshot.settings,
            search: RefCell::new(SearchCache::default()),
            diagnostics,
        });
        self.vault_epoch = self.vault_epoch.wrapping_add(1);
        self.apply_plugin_catalog(snapshot.plugins);
        self.rebuild_commands();
        let note_count = self.vault.as_ref().map_or(0, |context| context.index.len());
        self.status = format!("Opened vault with {note_count} notes");
        Ok(())
    }

    /// Replaces the index with a fresh scan while preserving unsaved drafts.
    ///
    /// New external notes are added, clean drafts reload from disk, and dirty
    /// drafts survive with a `Modified` conflict when their disk digest moved.
    /// The watcher's known-note set is reseeded with the resulting index.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open and propagates
    /// index errors from the merge.
    pub fn apply_resync_snapshot(
        &mut self,
        snapshot: VaultSnapshot,
    ) -> Result<ExternalUpdate, SessionError> {
        let mut update = ExternalUpdate::default();
        update
            .diagnostics
            .extend(snapshot.diagnostics.iter().cloned());
        update
            .diagnostics
            .extend(snapshot.settings.diagnostics.iter().cloned());

        let incoming: Vec<(NoteId, Note, Document)> = snapshot
            .index
            .notes()
            .map(|indexed| {
                let note = Note::new(indexed.path().clone(), indexed.content().clone());
                let document = Document::parse(note.content().as_str(), note.title());
                (indexed.id().clone(), note, document)
            })
            .collect();
        let incoming_ids: BTreeSet<NoteId> = incoming.iter().map(|(id, _, _)| id.clone()).collect();

        let removed: Vec<(NotePath, NoteId)> = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .notes()
                .filter(|indexed| !incoming_ids.contains(indexed.id()))
                .map(|indexed| (indexed.path().clone(), indexed.id().clone()))
                .collect()
        };

        for (id, note, document) in incoming {
            let digest = note.digest();
            let path = note.path().clone();
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            let dirty = context.drafts.get(&id).is_some_and(Draft::is_modified);
            let draft_digest = context.drafts.get(&id).map(|draft| draft.digest);
            context.index.upsert_note(&note, &document)?;
            if dirty {
                if let Some(expected) = draft_digest
                    && expected != digest
                {
                    update.conflicts.push(ConflictNotice {
                        note: id,
                        path,
                        kind: ConflictKind::Modified,
                        expected,
                        observed: digest,
                    });
                }
            } else {
                if let Some(draft) = context.drafts.get_mut(&id) {
                    draft.reload(note.content().clone());
                    update.reloaded.push(id.clone());
                }
                context.conflicts.record_loaded(&id, digest);
            }
        }

        for (path, _id) in removed {
            self.apply_removed(&path, &mut update);
        }

        if let Some(context) = self.vault.as_ref()
            && let Some(feed) = context.feed.as_ref()
        {
            let paths: Vec<NotePath> = context
                .index
                .notes()
                .map(|indexed| indexed.path().clone())
                .collect();
            feed.reseed_known_notes(&paths);
        }
        if let Some(context) = self.vault.as_mut() {
            context.settings = snapshot.settings.clone();
        }
        self.rebuild_commands();
        if !update.is_empty() {
            self.status = "Resynced vault from disk".to_owned();
        }
        Ok(update)
    }

    fn refresh_theme(&mut self) {
        self.theme = self
            .plugins
            .active_theme()
            .and_then(|plugin| self.backend.theme_for(&plugin.id).ok())
            .unwrap_or_default();
    }

    /// Returns the plugin search roots for the active vault (if any) and global root.
    #[must_use]
    pub fn plugin_roots(&self) -> Vec<PathBuf> {
        self.backend.plugin_roots(self.vault_root())
    }

    /// Applies a discovered plugin catalog and refreshes the active theme.
    pub fn apply_plugin_catalog(&mut self, catalog: PluginCatalog) {
        self.plugins = catalog;
        self.plugin_generation = self.plugin_generation.wrapping_add(1);
        self.refresh_theme();
    }

    /// Applies a refreshed plugin catalog after an asynchronous plugin toggle.
    pub fn finish_plugin_toggle(
        &mut self,
        id: &PluginId,
        toggle: PluginToggle,
        catalog: PluginCatalog,
    ) {
        self.apply_plugin_catalog(catalog);
        self.status = match toggle {
            PluginToggle::Enable => format!("Enabled plugin {id}"),
            PluginToggle::Disable => format!("Disabled plugin {id}"),
        };
    }

    /// Discovers plugins for the active vault and global plugin roots.
    pub fn refresh_plugins(&mut self) {
        let roots = self.plugin_roots();
        let catalog = self.backend.discover_plugins(&roots);
        self.apply_plugin_catalog(catalog);
    }

    /// Opens a note in the focused pane, loading its draft if necessary.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotFound`] when the note is not indexed.
    pub fn open_note(&mut self, note: NoteId) -> Result<TabId, SessionError> {
        let (title, content) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let indexed = context
                .index
                .note(&note)
                .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
            (indexed.title().to_owned(), indexed.content().clone())
        };
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        let digest = content.digest();
        let newly_opened = match context.drafts.entry(note.clone()) {
            std::collections::btree_map::Entry::Occupied(_) => false,
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Draft::new(content));
                true
            }
        };
        if newly_opened {
            context.conflicts.record_loaded(&note, digest);
        }
        let tab = self.workspace.open_note(note, title)?;
        self.status = "Note opened".to_owned();
        Ok(tab)
    }

    /// Loads a draft for a note without opening a tab.
    pub fn ensure_draft(&mut self, note: &NoteId) {
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        let Some(indexed) = context.index.note(note) else {
            return;
        };
        let content = indexed.content().clone();
        let digest = content.digest();
        context
            .drafts
            .entry(note.clone())
            .or_insert_with(|| Draft::new(content));
        if !context.conflicts.is_tracking(note) {
            context.conflicts.record_loaded(note, digest);
        }
    }

    /// Updates the in-memory draft for a note and its dirty marker.
    ///
    /// Returns whether the note now has unsaved changes, so callers do not
    /// need a second dirty check after every edit.
    pub fn set_note_content(&mut self, note: &NoteId, content: String) -> bool {
        let Some(context) = self.vault.as_mut() else {
            return false;
        };
        let modified = {
            let Some(draft) = context.drafts.get_mut(note) else {
                return false;
            };
            draft.set_content(content);
            draft.is_modified()
        };
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                if modified {
                    tab.mark_modified();
                } else {
                    tab.mark_clean();
                }
            }
        }
        modified
    }

    /// Saves a note draft.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteNotOpen`] when no draft exists and
    /// [`SessionError::Backend`] when the write fails.
    pub fn save_note(
        &mut self,
        note: &NoteId,
        mode: SaveMode,
    ) -> Result<SaveOutcome, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let (path, content, digest) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let draft = context
                .drafts
                .get(note)
                .ok_or_else(|| SessionError::NoteNotOpen(note.clone()))?;
            let indexed = context
                .index
                .note(note)
                .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
            (
                indexed.path().clone(),
                NoteContent::new(draft.content.clone()),
                draft.digest,
            )
        };

        if mode == SaveMode::CheckConflict {
            match self
                .backend
                .note_metadata(&root, &path)
                .map_err(SessionError::Backend)?
            {
                Some(metadata) => {
                    let conflict = self.vault.as_ref().and_then(|context| {
                        match context.conflicts.check(note, metadata.digest) {
                            Err(ConflictError::ExternalModification {
                                expected, observed, ..
                            }) => Some((expected, observed)),
                            Err(ConflictError::Untracked(_)) if metadata.digest != digest => {
                                Some((digest, metadata.digest))
                            }
                            Ok(()) | Err(_) => None,
                        }
                    });
                    if let Some((expected, observed)) = conflict {
                        return Ok(SaveOutcome::Conflict {
                            path,
                            kind: ConflictKind::Modified,
                            expected,
                            observed,
                        });
                    }
                }
                None => {
                    return Ok(SaveOutcome::Conflict {
                        path,
                        kind: ConflictKind::Deleted,
                        expected: digest,
                        observed: ContentDigest::of(b""),
                    });
                }
            }
        }

        let new_digest = self
            .backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note_value = Note::new(path.clone(), content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note_value, &document)?;
            context.conflicts.acknowledge_save(note, new_digest);
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.saved = content;
                draft.digest = new_digest;
            }
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        self.status = format!("Saved {}", path.as_str());
        Ok(SaveOutcome::Saved(new_digest))
    }

    /// Reloads a note from disk, discarding local edits.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the file cannot be read.
    pub fn reload_note(&mut self, note: &NoteId) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let path = self
            .vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(|indexed| indexed.path().clone())
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let content = self
            .backend
            .read_note(&root, &path)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note_value = Note::new(path, content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note_value, &document)?;
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.reload(content);
            }
            context.conflicts.record_loaded(note, note_value.digest());
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        self.status = "Reloaded note from disk".to_owned();
        Ok(())
    }

    /// Resolves an external-modification conflict.
    ///
    /// `SaveCopy` writes the local version next to the original note and then
    /// reloads the externally modified file, so neither version is lost.
    /// Deletion conflicts discard the draft on `ReloadDisk`, recreate the file
    /// on `KeepLocal`, and preserve the draft as a copy before discarding on
    /// `SaveCopy`.
    ///
    /// # Errors
    ///
    /// Returns a [`SessionError`] when the write, copy, or reload fails.
    pub fn resolve_conflict(
        &mut self,
        note: &NoteId,
        resolution: ConflictResolution,
        kind: ConflictKind,
    ) -> Result<Option<NoteId>, SessionError> {
        match (kind, resolution) {
            (ConflictKind::Deleted, ConflictResolution::ReloadDisk) => {
                self.discard_deleted(note)?;
                Ok(None)
            }
            (ConflictKind::Deleted | ConflictKind::Modified, ConflictResolution::KeepLocal) => {
                let _outcome = self.save_note(note, SaveMode::Force)?;
                Ok(None)
            }
            (ConflictKind::Deleted, ConflictResolution::SaveCopy) => {
                let copy = self.save_conflict_copy(note)?;
                self.discard_deleted(note)?;
                Ok(Some(copy))
            }
            (ConflictKind::Modified, ConflictResolution::ReloadDisk) => {
                self.reload_note(note)?;
                Ok(None)
            }
            (ConflictKind::Modified, ConflictResolution::SaveCopy) => {
                let copy = self.save_conflict_copy(note)?;
                self.reload_note(note)?;
                Ok(Some(copy))
            }
        }
    }

    fn discard_deleted(&mut self, note: &NoteId) -> Result<(), SessionError> {
        let path = self
            .vault
            .as_ref()
            .and_then(|context| context.index.note(note))
            .map(|indexed| indexed.path().as_str().to_owned());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            let _removed = context.index.remove_note(note);
            let _draft = context.drafts.remove(note);
            let _forgotten = context.conflicts.forget(note);
        }
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            let _removed = self.workspace.close_tab(tab);
        }
        self.status = path.map_or_else(
            || "Discarded local draft".to_owned(),
            |path| format!("Discarded local draft for {path}"),
        );
        Ok(())
    }

    /// Writes the local draft to a unique `*.conflict-*.md` path.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the copy cannot be written.
    fn save_conflict_copy(&mut self, note: &NoteId) -> Result<NoteId, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let (path, content) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let draft = context
                .drafts
                .get(note)
                .ok_or_else(|| SessionError::NoteNotOpen(note.clone()))?;
            let indexed = context
                .index
                .note(note)
                .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
            (
                indexed.path().clone(),
                NoteContent::new(draft.content.clone()),
            )
        };

        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let stem = format!("{}.conflict-{seconds}", path.file_stem());
        let mut copy_path = path.with_file_stem(&stem)?;
        let mut counter = 0_u32;
        loop {
            let indexed = self
                .vault
                .as_ref()
                .is_some_and(|context| context.index.contains_path(&copy_path));
            // The index can lag the disk, so a conflict copy must never reuse a
            // path that already has an unindexed file.
            let on_disk = self
                .backend
                .note_metadata(&root, &copy_path)
                .map_err(SessionError::Backend)?
                .is_some();
            if !indexed && !on_disk {
                break;
            }
            counter = counter
                .checked_add(1)
                .ok_or_else(|| SessionError::Backend("too many conflict copies".to_owned()))?;
            let candidate = format!("{stem}-{counter}");
            copy_path = path.with_file_stem(&candidate)?;
        }

        self.backend
            .write_note(&root, &copy_path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), copy_path.title());
        let copy_note = Note::new(copy_path.clone(), content);
        let copy_id = copy_note.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&copy_note, &document)?;
            context
                .drafts
                .insert(copy_id.clone(), Draft::new(copy_note.content().clone()));
            context
                .conflicts
                .record_loaded(&copy_id, copy_note.digest());
        }
        self.status = format!("Saved conflict copy {}", copy_path.as_str());
        Ok(copy_id)
    }

    /// Creates a new note, populates it with a heading, and opens it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when the path is already indexed and
    /// [`SessionError::Backend`] when the write fails.
    pub fn create_note(&mut self, path: NotePath) -> Result<NoteId, SessionError> {
        let source = format!("# {}\n", path.title());
        self.create_note_with_content(path, source)
    }

    /// Creates a new note with exactly `source` and opens it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when the path is already indexed and
    /// [`SessionError::Backend`] when the write fails.
    pub fn create_note_with_content(
        &mut self,
        path: NotePath,
        source: String,
    ) -> Result<NoteId, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        if self
            .vault
            .as_ref()
            .is_some_and(|context| context.index.contains_path(&path))
        {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        let content = NoteContent::new(source);
        self.backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path.clone(), content);
        let note_id = note.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note, &document)?;
            context
                .drafts
                .insert(note_id.clone(), Draft::new(note.content().clone()));
            context.conflicts.record_loaded(&note_id, note.digest());
        }
        self.workspace
            .open_note(note_id.clone(), document.title.clone())?;
        self.status = format!("Created {}", path.as_str());
        Ok(note_id)
    }

    /// Creates a folder inside the open vault.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault and
    /// [`SessionError::Backend`] when the directory cannot be created.
    pub fn create_folder(&mut self, path: &str) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        self.backend
            .create_folder(context.vault.root(), path)
            .map_err(SessionError::Backend)?;
        self.status = format!("Created folder {path}");
        Ok(())
    }

    /// Deletes a folder and all notes and attachments inside it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault,
    /// [`SessionError::DirtyDelete`] when any note inside the folder has
    /// unsaved edits, [`SessionError::Backend`] when `path` is empty or the
    /// directory cannot be removed, and [`SessionError::Index`] when the index
    /// update fails.
    pub fn delete_folder(&mut self, path: &str) -> Result<usize, SessionError> {
        let normalized = path.trim_matches('/');
        if normalized.is_empty() {
            return Err(SessionError::Backend(
                "folder path cannot be empty".to_owned(),
            ));
        }
        let prefix = format!("{normalized}/");
        let (root, affected_notes) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let root = context.vault.root().to_path_buf();
            let notes: Vec<NoteId> = context
                .index
                .notes()
                .filter(|indexed| indexed.path().as_str().starts_with(&prefix))
                .map(|indexed| indexed.id().clone())
                .collect();
            (root, notes)
        };
        for note_id in &affected_notes {
            if self.is_dirty(note_id) {
                return Err(SessionError::DirtyDelete(note_id.clone()));
            }
        }
        self.backend
            .delete_folder(&root, normalized)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            for note_id in &affected_notes {
                context.index.remove_note(note_id)?;
                let _draft = context.drafts.remove(note_id);
                let _forgotten = context.conflicts.forget(note_id);
            }
            let affected_attachments: Vec<String> = context
                .index
                .attachments()
                .filter(|attachment| attachment.starts_with(&prefix))
                .map(ToOwned::to_owned)
                .collect();
            for attachment in affected_attachments {
                let _removed = context.index.remove_attachment(&attachment);
            }
        }
        for note_id in &affected_notes {
            let tabs = self.workspace.find_tabs_by_note(note_id);
            for tab in tabs {
                let _closed = self.workspace.close_tab(tab);
            }
        }
        let removed_count = affected_notes.len();
        self.status = format!("Deleted folder {normalized}");
        Ok(removed_count)
    }

    /// Renames a folder and remaps all indexed notes, drafts, conflict states,
    /// attachments, and open workspace tabs under it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault,
    /// [`SessionError::DirtyRename`] when any note inside the folder has
    /// unsaved edits, [`SessionError::Backend`] when `from` or `to` is invalid
    /// or the directory cannot be renamed, [`SessionError::Vault`] when a
    /// remapped note path is invalid, and [`SessionError::Index`] when the
    /// index update fails.
    pub fn rename_folder(&mut self, from: &str, to: &str) -> Result<usize, SessionError> {
        let from_norm = from.trim_matches('/');
        let to_norm = to.trim_matches('/');
        if from_norm.is_empty() || to_norm.is_empty() {
            return Err(SessionError::Backend(
                "folder path cannot be empty".to_owned(),
            ));
        }
        if to_norm == from_norm {
            return Err(SessionError::Backend(
                "new folder path must differ from the current path".to_owned(),
            ));
        }
        let from_prefix = format!("{from_norm}/");
        if to_norm.starts_with(&from_prefix) {
            return Err(SessionError::Backend(
                "cannot move a folder inside itself".to_owned(),
            ));
        }
        let to_prefix = format!("{to_norm}/");

        let (root, affected_notes) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let root = context.vault.root().to_path_buf();
            let mut notes = Vec::new();
            for indexed in context.index.notes() {
                if let Some(rest) = indexed.path().as_str().strip_prefix(&from_prefix) {
                    let next_path = NotePath::parse(&format!("{to_prefix}{rest}"))?;
                    notes.push((
                        indexed.id().clone(),
                        next_path,
                        indexed.content().as_str().to_owned(),
                    ));
                }
            }
            (root, notes)
        };

        for (note_id, _, _) in &affected_notes {
            if self.is_dirty(note_id) {
                return Err(SessionError::DirtyRename(note_id.clone()));
            }
        }

        self.backend
            .rename_folder(&root, from_norm, to_norm)
            .map_err(SessionError::Backend)?;

        let moved_count = affected_notes.len();
        let mut remapped_tabs = Vec::with_capacity(moved_count);
        if let Some(context) = self.vault.as_mut() {
            for (old_id, _, _) in &affected_notes {
                context.index.remove_note(old_id)?;
            }
            for (old_id, new_path, raw_content) in affected_notes {
                let note = Note::new(new_path.clone(), NoteContent::new(raw_content));
                let document = Document::parse(note.content().as_str(), new_path.title());
                let new_id = note.id().clone();
                let title = document.title.clone();
                context.index.upsert_note(&note, &document)?;
                if let Some(draft) = context.drafts.remove(&old_id) {
                    context.drafts.insert(new_id.clone(), draft);
                }
                if context.conflicts.forget(&old_id) {
                    context.conflicts.record_loaded(&new_id, note.digest());
                }
                remapped_tabs.push((old_id, new_id, title));
            }
            let affected_attachments: Vec<(String, String)> = context
                .index
                .attachments()
                .filter_map(|attachment| {
                    attachment
                        .strip_prefix(&from_prefix)
                        .map(|rest| (attachment.to_owned(), format!("{to_prefix}{rest}")))
                })
                .collect();
            for (old_attachment, new_attachment) in affected_attachments {
                let _removed = context.index.remove_attachment(&old_attachment);
                let _inserted = context.index.insert_attachment(&new_attachment);
            }
        }
        for (old_id, new_id, title) in &remapped_tabs {
            let _retargeted = self.workspace.retarget_tabs(old_id, new_id, title);
        }
        self.status = format!("Renamed folder {from_norm} to {to_norm}");
        Ok(moved_count)
    }

    /// Renames a note and rewrites incoming `[[wikilinks]]` atomically.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::DirtyRename`] when an affected note has unsaved
    /// changes, [`SessionError::Conflict`] when the rename cannot be planned, or
    /// [`SessionError::Backend`] when a write or rename fails.
    ///
    /// The file rename happens before link rewrites, and a failed link write
    /// triggers a best-effort rollback. If the backend also fails during that
    /// rollback, the watcher reconciles the remaining disk state on its next
    /// pass.
    pub fn rename_note(
        &mut self,
        from: &NoteId,
        new_path: NotePath,
    ) -> Result<NoteId, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let plan = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            plan_rename(&context.index, from, &new_path)?
        };
        let from_path = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .note(from)
                .ok_or_else(|| SessionError::NoteNotFound(from.clone()))?
                .path()
                .clone()
        };

        if self.is_dirty(from) {
            return Err(SessionError::DirtyRename(from.clone()));
        }
        for update in &plan.updates {
            if self.is_dirty(&update.note) {
                return Err(SessionError::DirtyRename(update.note.clone()));
            }
        }

        // Abort before touching the filesystem when any affected note was
        // edited or deleted externally since it was indexed, so a rename can
        // never silently overwrite someone else's work.
        let preflight = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let from_digest = context
                .index
                .note(from)
                .map(|indexed| indexed.content().digest())
                .ok_or_else(|| SessionError::NoteNotFound(from.clone()))?;
            let mut checks = Vec::with_capacity(plan.updates.len().saturating_add(1));
            checks.push((from.clone(), from_path.clone(), from_digest));
            for update in &plan.updates {
                if update.note == *from {
                    continue;
                }
                let path = context
                    .index
                    .note(&update.note)
                    .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?
                    .path()
                    .clone();
                checks.push((update.note.clone(), path, update.expected_digest));
            }
            checks
        };
        for (note, path, expected) in preflight {
            match self
                .backend
                .note_metadata(&root, &path)
                .map_err(SessionError::Backend)?
            {
                None => return Err(SessionError::NoteNotFound(note)),
                Some(metadata) => {
                    let check = if let Some(update) = plan.update_for(&note) {
                        update.verify_disk_digest(metadata.digest)
                    } else if metadata.digest == expected {
                        Ok(())
                    } else {
                        Err(ConflictError::ExternalModification {
                            note: note.clone(),
                            expected,
                            observed: metadata.digest,
                        })
                    };
                    if let Err(error) = check {
                        return Err(SessionError::Conflict(error));
                    }
                }
            }
        }

        self.backend
            .rename_note(&root, &from_path, &new_path)
            .map_err(SessionError::Backend)?;

        let mut applied: Vec<&NoteUpdate> = Vec::new();
        for update in &plan.updates {
            let path = if update.note == *from {
                new_path.clone()
            } else {
                let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
                context
                    .index
                    .note(&update.note)
                    .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?
                    .path()
                    .clone()
            };
            if let Err(error) = self.backend.write_note(&root, &path, &update.rewritten) {
                self.rollback_rename(&root, from, &from_path, &new_path, &applied);
                return Err(SessionError::Backend(error));
            }
            applied.push(update);
        }

        let (new_id, title, renamed_content) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let content = plan
                .update_for(from)
                .map(|update| update.rewritten.clone())
                .or_else(|| {
                    context
                        .index
                        .content(from)
                        .map(|source| NoteContent::new(source.to_owned()))
                })
                .ok_or_else(|| SessionError::NoteNotFound(from.clone()))?;
            let note = Note::new(new_path.clone(), content.clone());
            let document = Document::parse(content.as_str(), new_path.title());
            (note.id().clone(), document.title.clone(), (note, document))
        };

        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            let _removed = context.index.remove_note(from);
            context
                .index
                .upsert_note(&renamed_content.0, &renamed_content.1)?;
            for update in &plan.updates {
                if update.note == *from {
                    continue;
                }
                if let Some(indexed) = context.index.note(&update.note) {
                    let path = indexed.path().clone();
                    let note = Note::new(path, update.rewritten.clone());
                    let document = Document::parse(note.content().as_str(), note.title());
                    context.index.upsert_note(&note, &document)?;
                    if let Some(draft) = context.drafts.get_mut(&update.note) {
                        draft.reload(update.rewritten.clone());
                    }
                    if context.conflicts.is_tracking(&update.note) {
                        context
                            .conflicts
                            .acknowledge_save(&update.note, update.rewritten.digest());
                    }
                }
            }
            if let Some(draft) = context.drafts.remove(from) {
                context.drafts.insert(new_id.clone(), draft);
            }
            context.conflicts.forget(from);
            context
                .conflicts
                .record_loaded(&new_id, renamed_content.0.digest());
        }

        if self.workspace.retarget_tabs(from, &new_id, &title) == 0 {
            self.workspace.open_note(new_id.clone(), title)?;
        }
        self.status = format!("Renamed note to {}", new_path.as_str());
        Ok(new_id)
    }

    /// Deletes a note and closes every tab that showed it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::DirtyDelete`] when the note has unsaved edits,
    /// [`SessionError::NoteNotFound`] for an unindexed note, and
    /// [`SessionError::Backend`] when the file cannot be removed.
    pub fn delete_note(&mut self, note: &NoteId) -> Result<NotePath, SessionError> {
        let path = self
            .note_path(note)
            .cloned()
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        if self.is_dirty(note) {
            return Err(SessionError::DirtyDelete(note.clone()));
        }
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .remove_note(&root, &path)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.index.remove_note(note)?;
            let _draft = context.drafts.remove(note);
            let _forgotten = context.conflicts.forget(note);
        }
        let tabs = self.workspace.find_tabs_by_note(note);
        for tab in tabs {
            let _closed = self.workspace.close_tab(tab);
        }
        self.status = format!("Deleted {}", path.as_str());
        Ok(path)
    }

    /// Copies a note to `path` and opens the copy.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoteExists`] when `path` is already indexed,
    /// [`SessionError::NoteNotFound`] for an unindexed source, and
    /// [`SessionError::Backend`] when the copy cannot be written.
    pub fn duplicate_note(
        &mut self,
        note: &NoteId,
        path: NotePath,
    ) -> Result<NoteId, SessionError> {
        if self
            .vault
            .as_ref()
            .is_some_and(|context| context.index.contains_path(&path))
        {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        let content = self
            .note_content(note)
            .or_else(|| self.saved_content(note))
            .map(ToOwned::to_owned)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let content = NoteContent::new(content);
        self.backend
            .write_note(&root, &path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let copied = Note::new(path.clone(), content);
        let copied_id = copied.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&copied, &document)?;
            context
                .drafts
                .insert(copied_id.clone(), Draft::new(copied.content().clone()));
            context.conflicts.record_loaded(&copied_id, copied.digest());
        }
        self.workspace
            .open_note(copied_id.clone(), document.title.clone())?;
        self.status = format!("Duplicated to {}", path.as_str());
        Ok(copied_id)
    }

    fn rollback_rename(
        &self,
        root: &Path,
        from: &NoteId,
        from_path: &NotePath,
        new_path: &NotePath,
        applied: &[&NoteUpdate],
    ) {
        for update in applied.iter().rev() {
            let path = if update.note == *from {
                new_path.clone()
            } else {
                let path = self
                    .vault
                    .as_ref()
                    .and_then(|context| context.index.note(&update.note))
                    .map(|indexed| indexed.path().clone());
                let Some(path) = path else {
                    continue;
                };
                path
            };
            let _ = self.backend.write_note(root, &path, &update.original);
        }
        let _ = self.backend.rename_note(root, new_path, from_path);
    }

    /// Closes a tab.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Workspace`] when the tab does not exist.
    pub fn close_tab(&mut self, tab: TabId) -> Result<(), SessionError> {
        let removed = self.workspace.close_tab(tab)?;
        if !self
            .workspace
            .tabs()
            .any(|candidate| candidate.note() == removed.note())
        {
            if let Some(context) = self.vault.as_mut() {
                let _draft = context.drafts.remove(removed.note());
                let _forgotten = context.conflicts.forget(removed.note());
            }
        }
        Ok(())
    }

    /// Returns incoming backlinks for a note.
    #[must_use]
    pub fn backlinks(&self, note: &NoteId) -> Vec<Backlink> {
        self.vault
            .as_ref()
            .and_then(|context| context.index.backlinks(note).ok())
            .map_or_else(Vec::new, <[Backlink]>::to_vec)
    }

    /// Runs a full-text search.
    #[must_use]
    pub fn search(&self, query: &SearchQuery) -> Vec<SearchHit> {
        self.vault
            .as_ref()
            .map_or_else(Vec::new, |context| context.index.search(query))
    }

    /// Returns quick-switcher matches.
    #[must_use]
    pub fn quick_switch(&self, query: &str, limit: usize) -> Vec<NoteId> {
        let mut seen = BTreeSet::new();
        self.quick_switch_items(query, limit)
            .into_iter()
            .filter_map(|item| {
                let path = NotePath::parse(item.path.as_str()).ok()?;
                let note = NoteId::from_path(&path);
                seen.insert(note.clone()).then_some(note)
            })
            .collect()
    }

    /// Returns ordered quick-switcher rows for `query`.
    ///
    /// File names and frontmatter aliases are ranked by
    /// [`painit_core::rank_switcher`]; an empty query lists the notes open in
    /// the workspace first. Each row carries the byte ranges to highlight in its
    /// label.
    #[must_use]
    pub fn quick_switch_items(&self, query: &str, limit: usize) -> Vec<SwitcherItem> {
        let Some(context) = self.vault.as_ref() else {
            return Vec::new();
        };
        let candidates: Vec<SwitcherCandidate> = context
            .index
            .notes()
            .flat_map(|note| {
                let path = note.path().as_str();
                let mut rows = Vec::with_capacity(note.aliases().len().saturating_add(1));
                rows.push(SwitcherCandidate::file(path));
                rows.extend(
                    note.aliases()
                        .iter()
                        .map(|alias| SwitcherCandidate::alias(path, alias.clone())),
                );
                rows
            })
            .collect();
        let mut seen = BTreeSet::new();
        let mut recent: Vec<String> = self
            .workspace
            .tabs()
            .filter(|tab| seen.insert(tab.note().clone()))
            .map(|tab| tab.note().as_str().to_owned())
            .collect();
        if query.trim().is_empty() {
            for note in context.index.notes() {
                if seen.insert(note.id().clone()) {
                    recent.push(note.path().as_str().to_owned());
                }
            }
        }
        rank_switcher(&candidates, &recent, query, limit)
    }

    /// Runs a full-text query against the prepared [`SearchIndex`].
    ///
    /// The index is rebuilt lazily when the vault index changes, so repeated
    /// keystrokes do not re-fold note bodies.
    #[must_use]
    pub fn search_full_text(&self, query: &FullTextQuery) -> Vec<SearchResult> {
        self.full_text_index()
            .map_or_else(Vec::new, |index| index.search(query))
    }

    /// Returns the prepared full-text index, rebuilding it when stale.
    fn full_text_index(&self) -> Option<Ref<'_, SearchIndex>> {
        let context = self.vault.as_ref()?;
        let generation = context.index.generation();
        let stale = {
            let cache = context.search.borrow();
            cache.generation != generation
        };
        if stale {
            let mut prepared = SearchIndex::new();
            for note in context.index.notes() {
                prepared.upsert(
                    SearchDocument::new(
                        note.id().clone(),
                        note.title(),
                        note.path().as_str(),
                        note.content().as_str(),
                    )
                    .with_aliases(note.aliases().to_vec())
                    .with_tags(note.tags().iter().cloned()),
                );
            }
            let mut cache = context.search.borrow_mut();
            cache.index = prepared;
            cache.generation = generation;
        }
        Some(Ref::map(context.search.borrow(), |cache| &cache.index))
    }

    /// Returns the loaded per-vault configuration.
    #[must_use]
    pub fn vault_settings(&self) -> Option<&VaultSettings> {
        self.vault.as_ref().map(|context| &context.settings)
    }

    /// Returns the command registry built from the active vault's
    /// `.painit/hotkeys.json` and `core-plugins.json`.
    #[must_use]
    pub const fn commands(&self) -> &CommandRegistry {
        &self.commands
    }

    /// Rebuilds the command registry after the settings change.
    fn rebuild_commands(&mut self) {
        let hotkeys = self
            .vault
            .as_ref()
            .map(|context| context.settings.hotkeys.clone())
            .unwrap_or_default();
        let mut commands = CommandRegistry::with_overrides(&hotkeys);
        if let Some(plugins) = self
            .vault
            .as_ref()
            .and_then(|context| context.settings.core_plugins.as_ref())
        {
            commands.retain_enabled(|plugin_id| {
                CORE_PLUGINS
                    .iter()
                    .find(|plugin| plugin.id == plugin_id)
                    .is_some_and(|plugin| CorePlugins::is_enabled_or_default(Some(plugins), plugin))
            });
        }
        self.commands = commands;
    }

    /// Replaces the in-memory per-vault configuration and writes it back.
    ///
    /// Writes merge into `<vault>/.painit/*.json`, so unknown keys and
    /// unchanged values keep their bytes.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_vault_settings(&mut self, settings: VaultSettings) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .save_vault_settings(&root, &settings)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.settings = settings;
        }
        self.rebuild_commands();
        self.status = "Saved vault settings".to_owned();
        Ok(())
    }

    /// Updates the appearance document and writes it back.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_appearance(&mut self, appearance: AppearanceConfig) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.appearance = appearance;
        self.update_vault_settings(settings)
    }

    /// Updates the `app.json` document and writes it back.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_app(
        &mut self,
        app: painit_core::settings::AppConfig,
    ) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.app = app;
        self.update_vault_settings(settings)
    }

    /// Saves a local-history snapshot of a note when the configured interval
    /// has elapsed since the latest one.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault,
    /// [`SessionError::NoteNotFound`] for an unindexed note, and
    /// [`SessionError::Backend`] when the snapshot cannot be written.
    pub fn save_recovery_snapshot(&self, note: &NoteId) -> Result<bool, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let path = indexed.path().as_str().to_owned();
        let content = self
            .note_content(note)
            .or_else(|| self.saved_content(note))
            .unwrap_or_default()
            .to_owned();
        let config = self
            .vault_settings()
            .map(crate::backend::VaultSettings::file_recovery)
            .unwrap_or_default();
        let interval_ms = u64::try_from(
            std::time::Duration::from_secs_f64((config.interval_minutes() * 60.0).max(0.001))
                .as_millis(),
        )
        .unwrap_or(1);
        let now = unix_millis();
        if self
            .recovery_snapshots(note)
            .ok()
            .and_then(|snapshots| snapshots.first().map(|snapshot| snapshot.created_ms))
            .is_some_and(|created| now.saturating_sub(created) < interval_ms)
        {
            return Ok(false);
        }
        self.backend
            .save_recovery_snapshot(context.vault.root(), &path, &content, config.keep_days())
            .map_err(SessionError::Backend)?;
        Ok(true)
    }

    /// Lists local-history snapshots for a note, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the history cannot be read.
    pub fn recovery_snapshots(
        &self,
        note: &NoteId,
    ) -> Result<Vec<crate::backend::RecoverySnapshot>, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .list_recovery_snapshots(context.vault.root(), indexed.path().as_str())
            .map_err(SessionError::Backend)
    }

    /// Reads one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be read.
    pub fn read_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<String, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .read_recovery_snapshot(context.vault.root(), indexed.path().as_str(), id)
            .map_err(SessionError::Backend)
    }

    /// Deletes one local-history snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] or [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the snapshot cannot be removed.
    pub fn delete_recovery_snapshot(&self, note: &NoteId, id: &str) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let indexed = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        self.backend
            .delete_recovery_snapshot(context.vault.root(), indexed.path().as_str(), id)
            .map_err(SessionError::Backend)
    }

    /// Returns known tags and their note counts.
    #[must_use]
    pub fn tags(&self) -> Vec<(String, usize)> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .tags()
                .map(|(tag, count)| (tag.to_owned(), count))
                .collect()
        })
    }

    /// Returns every note path in the active vault.
    #[must_use]
    pub fn note_paths(&self) -> Vec<NotePath> {
        self.vault.as_ref().map_or_else(Vec::new, |context| {
            context
                .index
                .notes()
                .map(|note| note.path().clone())
                .collect()
        })
    }

    /// Returns note identifiers carrying a tag.
    #[must_use]
    pub fn notes_with_tag(&self, tag: &str) -> BTreeSet<NoteId> {
        self.vault
            .as_ref()
            .map_or_else(BTreeSet::new, |context| context.index.notes_with_tag(tag))
    }

    /// Applies external filesystem changes to the index and drafts.
    #[must_use]
    pub fn apply_external_changes(&mut self, changes: Vec<VaultChange>) -> ExternalUpdate {
        let mut update = ExternalUpdate::default();
        for change in changes {
            let result = match change {
                VaultChange::Created { path } | VaultChange::Modified { path } => {
                    self.apply_modified(&path, &mut update)
                }
                VaultChange::Removed { path } => {
                    self.apply_removed(&path, &mut update);
                    Ok(())
                }
                VaultChange::Renamed { from, to } => {
                    self.apply_renamed(&from, &to, &mut update);
                    Ok(())
                }
            };
            if let Err(error) = result {
                update.diagnostics.push(error.to_string());
            }
        }
        if !update.is_empty() {
            self.status = "Vault changed on disk".to_owned();
        }
        update
    }

    fn apply_modified(
        &mut self,
        path: &NotePath,
        update: &mut ExternalUpdate,
    ) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let content = self
            .backend
            .read_note(&root, path)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path.clone(), content.clone());
        let note_id = note.id().clone();
        let mut conflict = None;
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note, &document)?;
            if let Some(draft) = context.drafts.get_mut(&note_id) {
                if draft.is_modified() && draft.digest != content.digest() {
                    conflict = Some((draft.digest, content.digest()));
                } else if !draft.is_modified() {
                    draft.reload(content.clone());
                    context.conflicts.record_loaded(&note_id, note.digest());
                }
            }
        }
        if let Some((expected, observed)) = conflict {
            update.conflicts.push(ConflictNotice {
                note: note_id,
                path: path.clone(),
                kind: ConflictKind::Modified,
                expected,
                observed,
            });
        } else {
            self.retitle_tabs(&note_id, &document.title);
            update.reloaded.push(note_id);
        }
        Ok(())
    }

    fn apply_removed(&mut self, path: &NotePath, update: &mut ExternalUpdate) {
        let note_id = NoteId::from_path(path);
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        if let Some(draft) = context.drafts.get(&note_id)
            && draft.is_modified()
        {
            update.conflicts.push(ConflictNotice {
                note: note_id,
                path: path.clone(),
                kind: ConflictKind::Deleted,
                expected: draft.digest,
                observed: ContentDigest::of(b""),
            });
            return;
        }
        let _removed = context.index.remove_note(&note_id);
        let _draft = context.drafts.remove(&note_id);
        let _forgotten = context.conflicts.forget(&note_id);
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == &note_id)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            let _removed = self.workspace.close_tab(tab);
        }
        update.removed.push(note_id);
    }

    fn apply_renamed(&mut self, from: &NotePath, to: &NotePath, update: &mut ExternalUpdate) {
        let root = match self.vault.as_ref() {
            Some(context) => context.vault.root().to_path_buf(),
            None => return,
        };
        let old_id = NoteId::from_path(from);
        let content = match self.backend.read_note(&root, to) {
            Ok(content) => content,
            Err(error) => {
                update.diagnostics.push(error);
                return;
            }
        };
        let document = Document::parse(content.as_str(), to.title());
        let note = Note::new(to.clone(), content.clone());
        let new_id = note.id().clone();
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        let _removed = context.index.remove_note(&old_id);
        let upsert = context.index.upsert_note(&note, &document);
        if let Err(error) = upsert {
            update.diagnostics.push(error.to_string());
        }
        let mut conflict = None;
        if let Some(mut draft) = context.drafts.remove(&old_id) {
            if draft.is_modified() {
                conflict = Some((draft.digest, note.digest()));
            } else {
                draft.reload(content);
            }
            context.drafts.insert(new_id.clone(), draft);
        }
        context.conflicts.forget(&old_id);
        if let Some((expected, observed)) = conflict {
            context.conflicts.record_loaded(&new_id, expected);
            update.conflicts.push(ConflictNotice {
                note: new_id.clone(),
                path: to.clone(),
                kind: ConflictKind::Modified,
                expected,
                observed,
            });
        } else {
            context.conflicts.record_loaded(&new_id, note.digest());
        }

        if self
            .workspace
            .retarget_tabs(&old_id, &new_id, &document.title)
            == 0
        {
            let _opened = self.workspace.open_note(new_id.clone(), document.title);
        }
        if conflict.is_none() {
            update.reloaded.push(new_id);
        }
    }

    /// Enables or disables a plugin and refreshes command registrations.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin cannot be toggled.
    pub fn set_plugin_enabled(
        &mut self,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), SessionError> {
        let roots = self.plugin_roots();
        let catalog = self
            .backend
            .toggle_plugin_and_discover(id, toggle, &roots)
            .map_err(SessionError::Backend)?;
        self.finish_plugin_toggle(id, toggle, catalog);
        Ok(())
    }

    /// Runs a plugin command.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin traps or is missing.
    pub fn run_plugin_command(
        &mut self,
        id: &PluginId,
        command: &painit_core::CommandId,
    ) -> Result<(), SessionError> {
        self.backend
            .run_plugin_command(id, command)
            .map_err(SessionError::Backend)
    }

    /// Renders a plugin's declarative panel.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin cannot render.
    pub fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, SessionError> {
        self.backend
            .render_plugin_panel(id)
            .map_err(SessionError::Backend)
    }

    /// Routes a declarative UI event back to a plugin.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin traps.
    pub fn dispatch_plugin_event(
        &mut self,
        id: &PluginId,
        event: &UiEvent,
    ) -> Result<(), SessionError> {
        self.backend
            .dispatch_plugin_event(id, event)
            .map_err(SessionError::Backend)
    }

    fn retitle_tabs(&mut self, note: &NoteId, title: &str) {
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                tab.set_title(title);
            }
        }
    }

    fn mark_tabs_clean(&mut self, note: &NoteId) {
        let tab_ids: Vec<TabId> = self
            .workspace
            .tabs()
            .filter(|tab| tab.note() == note)
            .map(Tab::id)
            .collect();
        for tab in tab_ids {
            if let Some(tab) = self.workspace.tab_mut(tab) {
                tab.mark_clean();
            }
        }
    }
}

/// Loads a vault into an index on a background worker.
///
/// # Errors
///
/// Returns [`SessionError::Backend`] when scanning fails and
/// [`SessionError::Vault`] when the vault descriptor is invalid.
pub fn load_vault(backend: &dyn UiBackend, root: PathBuf) -> Result<VaultSnapshot, SessionError> {
    let paths = backend.scan_vault(&root).map_err(SessionError::Backend)?;
    let vault_id = VaultId::new(format!("vault:{}", root.display()))?;
    let vault = Vault::new(vault_id, &root)?;
    let mut index = VaultIndex::new();
    let mut diagnostics = Vec::new();
    for path in paths {
        match backend.read_note(&root, &path) {
            Ok(content) => {
                let note = Note::new(path.clone(), content);
                let document = Document::parse(note.content().as_str(), note.title());
                if let Err(error) = index.upsert_note(&note, &document) {
                    diagnostics.push(format!("{}: {error}", path.as_str()));
                }
            }
            Err(error) => diagnostics.push(format!("{}: {error}", path.as_str())),
        }
    }
    let roots = backend.plugin_roots(Some(&root));
    let plugins = backend.discover_plugins(&roots);
    let settings = backend.load_vault_settings(&root);
    Ok(VaultSnapshot {
        vault,
        index,
        plugins,
        settings,
        diagnostics,
    })
}

/// Milliseconds since the Unix epoch, saturating at zero for a pre-epoch clock.
fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use painit_core::{
        CommandId, ContentDigest, Document, Note, NoteContent, NoteFileMetadata, NoteId, NotePath,
        PluginId, UiEvent, UiPanel, Vault, VaultChangeBatch, VaultId, VaultIndex,
    };

    use super::{Session, SessionError, VaultSnapshot};
    use crate::backend::{
        ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend, VaultSettings,
    };

    #[derive(Debug, Default)]
    struct MockBackend {
        deleted_folders: Mutex<Vec<String>>,
        renamed_folders: Mutex<Vec<(String, String)>>,
        /// Number of upcoming `note_metadata` calls that report an existing file.
        metadata_present_calls: Mutex<usize>,
    }

    impl MockBackend {
        fn report_existing_metadata(&self, calls: usize) {
            *self.metadata_present_calls.lock().unwrap() = calls;
        }
    }

    #[derive(Debug)]
    struct NoopFeed;

    impl ChangeFeed for NoopFeed {
        fn drain(&self) -> Result<VaultChangeBatch, String> {
            Ok(VaultChangeBatch::default())
        }

        fn wait_changed(&self, _timeout: Duration) -> Result<VaultChangeBatch, String> {
            Ok(VaultChangeBatch::default())
        }

        fn reseed_known_notes(&self, _notes: &[NotePath]) {}
    }

    impl UiBackend for MockBackend {
        fn delete_folder(&self, _root: &Path, path: &str) -> Result<(), String> {
            self.deleted_folders.lock().unwrap().push(path.to_owned());
            Ok(())
        }

        fn rename_folder(&self, _root: &Path, from: &str, to: &str) -> Result<(), String> {
            self.renamed_folders
                .lock()
                .unwrap()
                .push((from.to_owned(), to.to_owned()));
            Ok(())
        }

        fn create_vault(&self, _root: &Path) -> Result<(), String> {
            Ok(())
        }

        fn scan_vault(&self, _root: &Path) -> Result<Vec<NotePath>, String> {
            Ok(Vec::new())
        }

        fn read_note(&self, _root: &Path, _path: &NotePath) -> Result<NoteContent, String> {
            Err("not used".to_owned())
        }

        fn write_note(
            &self,
            _root: &Path,
            _path: &NotePath,
            content: &NoteContent,
        ) -> Result<ContentDigest, String> {
            Ok(content.digest())
        }

        fn rename_note(
            &self,
            _root: &Path,
            _from: &NotePath,
            _to: &NotePath,
        ) -> Result<(), String> {
            Ok(())
        }

        fn remove_note(&self, _root: &Path, _path: &NotePath) -> Result<(), String> {
            Ok(())
        }

        fn note_metadata(
            &self,
            _root: &Path,
            _path: &NotePath,
        ) -> Result<Option<NoteFileMetadata>, String> {
            let present = {
                let mut remaining = self.metadata_present_calls.lock().unwrap();
                if *remaining == 0 {
                    false
                } else {
                    *remaining -= 1;
                    true
                }
            };
            if !present {
                return Ok(None);
            }
            Ok(Some(NoteFileMetadata {
                digest: ContentDigest::of(b"occupied"),
                len: 8,
                modified: None,
            }))
        }

        fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, String> {
            Ok(Arc::new(NoopFeed))
        }

        fn plugin_roots(&self, _vault_root: Option<&Path>) -> Vec<PathBuf> {
            Vec::new()
        }

        fn discover_plugins(&self, _roots: &[PathBuf]) -> PluginCatalog {
            PluginCatalog::default()
        }

        fn set_plugin_enabled(&self, _id: &PluginId, _toggle: PluginToggle) -> Result<(), String> {
            Err("not available".to_owned())
        }

        fn run_plugin_command(&self, _id: &PluginId, _command: &CommandId) -> Result<(), String> {
            Err("not available".to_owned())
        }

        fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, String> {
            Err("not available".to_owned())
        }

        fn dispatch_plugin_event(&self, _id: &PluginId, _event: &UiEvent) -> Result<(), String> {
            Err("not available".to_owned())
        }

        fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, String> {
            Err("not available".to_owned())
        }
    }

    fn insert_note(index: &mut VaultIndex, raw_path: &str, body: &str) -> NoteId {
        let path = NotePath::parse(raw_path).unwrap();
        let note = Note::new(path.clone(), NoteContent::new(body));
        let document = Document::parse(note.content().as_str(), path.title());
        let id = note.id().clone();
        index.upsert_note(&note, &document).unwrap();
        id
    }

    #[test]
    fn delete_folder_removes_notes_attachments_and_tabs_and_blocks_dirty_notes() {
        let backend = Arc::new(MockBackend::default());
        let mut session = Session::new(backend.clone());

        let mut index = VaultIndex::new();
        let alpha = insert_note(&mut index, "projects/alpha.md", "# Alpha\n");
        let beta = insert_note(&mut index, "projects/sub/beta.md", "# Beta\n");
        let other = insert_note(&mut index, "other.md", "# Other\n");
        assert!(index.insert_attachment("projects/diagram.png"));
        assert!(index.insert_attachment("assets/logo.png"));

        let vault = Vault::new(
            VaultId::new("vault:test").unwrap(),
            PathBuf::from("/mock-vault"),
        )
        .unwrap();
        session
            .apply_snapshot(VaultSnapshot {
                vault,
                index,
                plugins: PluginCatalog::default(),
                settings: VaultSettings::default(),
                diagnostics: Vec::new(),
            })
            .unwrap();

        session.open_note(alpha.clone()).unwrap();
        session.open_note(beta.clone()).unwrap();
        session.open_note(other.clone()).unwrap();

        assert!(session.set_note_content(&alpha, "unsaved edit".to_owned()));
        let dirty_result = session.delete_folder("projects");
        assert!(matches!(dirty_result, Err(SessionError::DirtyDelete(ref id)) if id == &alpha));
        assert!(backend.deleted_folders.lock().unwrap().is_empty());
        assert!(session.index().unwrap().contains(&alpha));

        session.discard_draft(&alpha);
        assert!(matches!(
            session.delete_folder("/"),
            Err(SessionError::Backend(_))
        ));

        let removed = session.delete_folder("/projects/").unwrap();
        assert_eq!(removed, 2);
        assert_eq!(
            *backend.deleted_folders.lock().unwrap(),
            vec!["projects".to_owned()]
        );
        let current_index = session.index().unwrap();
        assert!(!current_index.contains(&alpha));
        assert!(!current_index.contains(&beta));
        assert!(current_index.contains(&other));
        assert!(!current_index.contains_attachment("projects/diagram.png"));
        assert!(current_index.contains_attachment("assets/logo.png"));
        assert_eq!(session.workspace().find_tabs_by_note(&alpha), []);
        assert_eq!(session.workspace().find_tabs_by_note(&beta), []);
        assert_eq!(session.workspace().find_tabs_by_note(&other).len(), 1);
        assert_eq!(session.status(), "Deleted folder projects");
    }

    fn setup_folder_session() -> (Arc<MockBackend>, Session, NoteId, NoteId, NoteId) {
        let backend = Arc::new(MockBackend::default());
        let mut session = Session::new(backend.clone());

        let mut index = VaultIndex::new();
        let alpha = insert_note(&mut index, "projects/alpha.md", "# Alpha\n");
        let beta = insert_note(&mut index, "projects/sub/beta.md", "# Beta\n");
        let other = insert_note(&mut index, "other.md", "# Other\n");
        assert!(index.insert_attachment("projects/diagram.png"));
        assert!(index.insert_attachment("assets/logo.png"));

        let vault = Vault::new(
            VaultId::new("vault:test").unwrap(),
            PathBuf::from("/mock-vault"),
        )
        .unwrap();
        session
            .apply_snapshot(VaultSnapshot {
                vault,
                index,
                plugins: PluginCatalog::default(),
                settings: VaultSettings::default(),
                diagnostics: Vec::new(),
            })
            .unwrap();

        session.open_note(alpha.clone()).unwrap();
        session.open_note(beta.clone()).unwrap();
        session.open_note(other.clone()).unwrap();
        (backend, session, alpha, beta, other)
    }

    #[test]
    fn conflict_copy_skips_an_unindexed_file_on_disk() {
        let (backend, mut session, alpha, _beta, _other) = setup_folder_session();
        assert!(session.set_note_content(&alpha, "local draft".to_owned()));

        // The first candidate exists on disk but not in the index. The next
        // candidate must be used instead of overwriting it.
        backend.report_existing_metadata(1);
        let copy = session.save_conflict_copy(&alpha).expect("conflict copy");
        let path = session
            .index()
            .and_then(|index| index.note(&copy))
            .map(|note| note.path().as_str().to_owned())
            .expect("copy should be indexed");
        assert!(path.contains(".conflict-"), "{path}");
        assert!(path.ends_with("-1.md"), "{path}");
    }

    #[test]
    fn rename_folder_rejects_dirty_and_invalid_targets() {
        let (backend, mut session, alpha, _beta, _other) = setup_folder_session();

        assert!(session.set_note_content(&alpha, "unsaved edit".to_owned()));
        assert!(matches!(
            session.rename_folder("projects", "archive"),
            Err(SessionError::DirtyRename(ref id)) if id == &alpha
        ));
        assert!(backend.renamed_folders.lock().unwrap().is_empty());

        session.discard_draft(&alpha);
        assert!(matches!(
            session.rename_folder("projects", "projects/sub"),
            Err(SessionError::Backend(_))
        ));
        assert!(matches!(
            session.rename_folder("projects", "projects"),
            Err(SessionError::Backend(_))
        ));
    }

    #[test]
    fn rename_folder_updates_notes_tabs_and_attachments() {
        let (backend, mut session, alpha, beta, other) = setup_folder_session();

        let moved = session.rename_folder("/projects/", "/archive/").unwrap();
        assert_eq!(moved, 2);
        assert_eq!(
            *backend.renamed_folders.lock().unwrap(),
            vec![("projects".to_owned(), "archive".to_owned())]
        );

        let moved_alpha = NoteId::from_path(&NotePath::parse("archive/alpha.md").unwrap());
        let moved_beta = NoteId::from_path(&NotePath::parse("archive/sub/beta.md").unwrap());
        let current_index = session.index().unwrap();
        assert!(!current_index.contains(&alpha));
        assert!(!current_index.contains(&beta));
        assert!(current_index.contains(&moved_alpha));
        assert!(current_index.contains(&moved_beta));
        assert!(current_index.contains(&other));
        assert!(!current_index.contains_attachment("projects/diagram.png"));
        assert!(current_index.contains_attachment("archive/diagram.png"));
        assert!(current_index.contains_attachment("assets/logo.png"));
        assert_eq!(session.workspace().find_tabs_by_note(&alpha), []);
        assert_eq!(session.workspace().find_tabs_by_note(&beta), []);
        assert_eq!(session.workspace().find_tabs_by_note(&moved_alpha).len(), 1);
        assert_eq!(session.workspace().find_tabs_by_note(&moved_beta).len(), 1);
        assert_eq!(session.workspace().find_tabs_by_note(&other).len(), 1);
        assert_eq!(session.status(), "Renamed folder projects to archive");
    }
}
