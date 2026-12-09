//! Headless vault and workspace session backing the GPUI views.
//!
//! The session owns the domain state (vault, index, workspace tabs, drafts,
//! conflict tracking, plugin catalog) but contains no GPUI types. It is created
//! on the UI thread and is thoroughly testable in headless CI.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use painit_core::{
    Backlink, ConflictError, ConflictTracker, ContentDigest, Document, IndexError, Note,
    NoteContent, NoteId, NotePath, NoteUpdate, PluginId, SearchHit, SearchQuery, Tab, TabId,
    UiEvent, UiPanel, Vault, VaultChange, VaultError, VaultId, VaultIndex, Workspace,
    WorkspaceError, plan_rename,
};
use thiserror::Error;

use crate::backend::{ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend};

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
    diagnostics: Vec<String>,
}

/// Presentation-facing application session.
pub struct Session {
    backend: Arc<dyn UiBackend>,
    vault: Option<VaultContext>,
    workspace: Workspace,
    plugins: PluginCatalog,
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
    /// Returns [`SessionError::Backend`] when the watcher cannot start.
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
            diagnostics,
        });
        self.vault_epoch = self.vault_epoch.wrapping_add(1);
        self.apply_plugin_catalog(snapshot.plugins);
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
        while self
            .vault
            .as_ref()
            .is_some_and(|context| context.index.contains_path(&copy_path))
        {
            counter = counter.saturating_add(1);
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
        let source = format!("# {}\n", path.title());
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
                .unwrap_or_else(|| NoteContent::new("# Renamed\n"));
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
        self.vault
            .as_ref()
            .map_or_else(Vec::new, |context| context.index.quick_switch(query, limit))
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
    Ok(VaultSnapshot {
        vault,
        index,
        plugins,
        diagnostics,
    })
}
