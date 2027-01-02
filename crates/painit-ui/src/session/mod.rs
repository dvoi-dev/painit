//! Headless vault and workspace session backing the GPUI views.
//!
//! The session owns the domain state (vault, index, workspace tabs, drafts,
//! conflict tracking, plugin catalog) but contains no GPUI types. It is created
//! on the UI thread and is thoroughly testable in headless CI.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use painit_core::CorePlugins;
use painit_core::commands::CommandRegistry;
use painit_core::settings::CORE_PLUGINS;
use painit_core::text::FileText;
use painit_core::{
    AppearanceConfig, Backlink, CacheLoadStats, ConflictError, ConflictTracker, ContentDigest,
    Document, FileFingerprint, FullTextQuery, IndexCacheSnapshot, IndexError, Keychain, Note,
    NoteContent, NoteId, NotePath, NoteUpdate, PluginId, RenamePlan, ScannedNote, SearchDocument,
    SearchHit, SearchIndex, SearchQuery, SearchResult, SwitcherCandidate, SwitcherItem, Tab, TabId,
    UiEvent, UiPanel, Vault, VaultChange, VaultError, VaultId, VaultIndex, Workspace,
    WorkspaceError, notes_linking_into, notes_linking_to, plan_folder_move, plan_rename,
    rank_switcher, reconcile_notes_par,
};
use rayon::prelude::*;
use thiserror::Error;

use crate::backend::{
    BackendError, ChangeFeed, ObsidianPluginManifest, PluginCatalog, PluginInstall, PluginToggle,
    ThemeDefinition, UiBackend, VaultSettings, VaultTheme,
};

mod agent_write;
mod attachments;
mod composer;
mod diagnostics;
mod external;
mod folders;
mod git;
pub use git::GitRepository;
mod keymap;
mod lifecycle;
mod notes;
mod plugins;
mod queries;
mod recovery;
mod replace;
mod settings;
mod snippets;
mod tabs;

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

pub use agent_write::AgentWrite;
pub use composer::Extraction;
pub use diagnostics::compute_vault_diagnostics;
pub(crate) use queries::{backlinks_in, canvas_backlinks_for};
pub use replace::{
    EditOutcome, NoteDiffPreview, VaultEditJob, VaultEditPreview, VaultEditReport, VaultEditScope,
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
    /// A request was rejected before it reached the backend.
    #[error("{0}")]
    InvalidRequest(String),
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
    /// Vault-relative path of the note or canvas.
    pub path: String,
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

/// Whether closing a tab should drop the note's draft when no main-window tab uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftRetention {
    /// Drop the draft and conflict tracking when the last main-window tab closes.
    DropIfUnused,
    /// Keep the draft because another window still shows the note.
    Keep,
}

/// Notes affected by a batch of external filesystem changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExternalUpdate {
    /// Notes whose clean draft was refreshed from disk.
    pub reloaded: Vec<NoteId>,
    /// Notes removed from the vault.
    pub removed: Vec<NoteId>,
    /// Notes whose drafts and tabs moved, as `(old, new)` in event order.
    pub renamed: Vec<(NoteId, NoteId)>,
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
            && self.renamed.is_empty()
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
    /// Community plugin manifests listed read-only in Settings.
    pub obsidian_plugins: Vec<ObsidianPluginManifest>,
    /// Configuration loaded from `<vault>/.painit/`.
    pub settings: VaultSettings,
    /// Keychain loaded from the application configuration directory.
    pub keychain: Keychain,
    /// Why the keychain could not be loaded, when it could not.
    pub keychain_error: Option<String>,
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
            .field("obsidian_plugin_count", &self.obsidian_plugins.len())
            .field("settings_diagnostics", &self.settings.diagnostics)
            .field("secret_count", &self.keychain.names().count())
            .field("keychain_error", &self.keychain_error)
            .field("diagnostics", &self.diagnostics)
            .field("cache_meta", &self.cache_meta)
            .field("cache_stats", &self.cache_stats)
            .finish()
    }
}

/// In-memory draft for a note.
#[derive(Debug, Clone)]
struct Draft {
    /// The file's exact text.
    saved: NoteContent,
    /// `saved` as the editor shows it, with its line endings and byte order
    /// mark set aside so a save can put them back.
    file: FileText,
    /// The current text, in the editor's form.
    content: String,
    digest: ContentDigest,
    revision: u64,
}

impl Draft {
    fn new(content: NoteContent) -> Self {
        let digest = content.digest();
        let file = FileText::parse(content.as_str());
        Self {
            content: file.text().to_owned(),
            file,
            saved: content,
            digest,
            revision: 1,
        }
    }

    fn is_modified(&self) -> bool {
        self.content.as_str() != self.file.text()
    }

    /// The text to write to disk, in the file's own format.
    fn file_contents(&self) -> NoteContent {
        if self.is_modified() {
            NoteContent::new(self.file.encode(&self.content))
        } else {
            self.saved.clone()
        }
    }

    fn set_content(&mut self, content: String) {
        let content = editor_text(content);
        if self.content != content {
            self.content = content;
            self.revision = next_revision(self.revision);
        }
    }

    fn reload(&mut self, content: NoteContent) {
        let file = FileText::parse(content.as_str());
        if self.content != file.text() {
            self.revision = next_revision(self.revision);
        }
        self.digest = content.digest();
        file.text().clone_into(&mut self.content);
        self.file = file;
        self.saved = content;
    }

    /// Records that `content`, the current text, is what the file now holds.
    fn mark_saved(&mut self, content: NoteContent, digest: ContentDigest) {
        self.file = FileText::parse(content.as_str());
        self.saved = content;
        self.digest = digest;
    }
}

/// `text` in the editor's form: `\n` line endings and no byte order mark.
fn editor_text(text: String) -> String {
    if text.contains('\r') || text.starts_with('\u{feff}') {
        FileText::parse(&text).text().to_owned()
    } else {
        text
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
    keychain: Keychain,
    /// Why the keychain could not be loaded while the vault was opened.
    keychain_error: Option<String>,
    search: RefCell<SearchCache>,
    /// Bumped whenever a canvas is saved or reloaded so the search cache
    /// re-reads its text cards.
    canvas_generation: u64,
    cache_meta: BTreeMap<NoteId, NoteCacheMeta>,
    diagnostics: Vec<String>,
    /// Set while a vault-wide replacement writes in the background.
    replacing: Option<replace::Replacing>,
}

/// Prepared full-text index and the index generation it was built from.
#[derive(Debug, Default)]
struct SearchCache {
    generation: u64,
    canvas_generation: u64,
    index: SearchIndex,
    /// The text each prepared note had.
    notes: HashMap<NoteId, ContentDigest>,
    /// The file times each prepared canvas had, when known.
    canvases: HashMap<NoteId, Option<(u64, u64)>>,
}

/// Presentation-facing application session.
pub struct Session {
    backend: Arc<dyn UiBackend>,
    vault: Option<VaultContext>,
    ready_feed: Option<(PathBuf, Arc<dyn ChangeFeed>)>,
    workspace: Workspace,
    plugins: PluginCatalog,
    snippets: Vec<painit_core::snippet::Snippet>,
    obsidian_plugins: Vec<ObsidianPluginManifest>,
    commands: CommandRegistry,
    exclude_rules: painit_core::settings::ExcludeRules,
    theme: ThemeDefinition,
    vault_themes: Vec<VaultTheme>,
    css_snippets: Vec<String>,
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
        let plugins = backend.discover_plugins(None, &roots);
        let snippets = snippets::collect(backend.as_ref(), &plugins);
        let theme = plugins
            .active_theme()
            .and_then(|plugin| backend.theme_for(&plugin.id).ok())
            .unwrap_or_default();
        Self {
            backend,
            vault: None,
            workspace: Workspace::new(),
            plugins,
            snippets,
            obsidian_plugins: Vec::new(),
            commands: CommandRegistry::with_known_ids(),
            exclude_rules: painit_core::settings::ExcludeRules::default(),
            theme,
            vault_themes: Vec::new(),
            css_snippets: Vec::new(),
            status: "Ready".to_owned(),
            vault_epoch: 0,
            ready_feed: None,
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

    /// Counter that changes whenever the loaded plugin catalog changes.
    #[must_use]
    pub const fn plugin_generation(&self) -> u64 {
        self.plugin_generation
    }

    /// Returns the snippets of enabled declarative snippet packs in plugin id
    /// order.
    #[must_use]
    pub fn snippets(&self) -> &[painit_core::snippet::Snippet] {
        &self.snippets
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

    /// Returns the community plugin manifests found in the vault, listed
    /// read-only in Settings.
    #[must_use]
    pub fn obsidian_plugins(&self) -> &[ObsidianPluginManifest] {
        &self.obsidian_plugins
    }

    /// Returns the active color theme.
    #[must_use]
    pub const fn theme(&self) -> &ThemeDefinition {
        &self.theme
    }

    /// Returns the CSS themes installed in the open vault's `.painit/themes/`.
    #[must_use]
    pub fn vault_themes(&self) -> &[VaultTheme] {
        &self.vault_themes
    }

    /// Returns the CSS snippet names in the open vault's `.painit/snippets/`.
    #[must_use]
    pub fn css_snippets(&self) -> &[String] {
        &self.css_snippets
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
    ///
    /// A focused graph view or release notes tab is not a note and yields `None`.
    #[must_use]
    pub fn active_note(&self) -> Option<&NoteId> {
        self.workspace.focused_tab().map(Tab::note).filter(|note| {
            !painit_core::graph::is_graph_view_note(note)
                && !painit_core::update_notes::is_update_notes_note(note)
        })
    }

    /// Returns the vault's configuration directory name: `.obsidian` when the
    /// vault has one, otherwise painit's `.painit`.
    #[must_use]
    pub fn config_dir_name(&self) -> &'static str {
        self.vault_root().map_or(
            painit_core::settings::DEFAULT_CONFIG_DIR,
            crate::vault_files::config_dir_name,
        )
    }

    /// Keeps the in-memory `workspace.json` document in step with the layout
    /// painit just wrote to an Obsidian vault.
    pub fn sync_workspace_document(&mut self, document: &serde_json::Value) {
        let Some(context) = self.vault.as_mut() else {
            return;
        };
        let workspace = context
            .settings
            .workspace
            .get_or_insert_with(Default::default);
        let Some(object) = document.as_object() else {
            return;
        };
        for key in ["main", "active", "lastOpenFiles"] {
            if let Some(value) = object.get(key) {
                workspace.extra.insert(key.to_owned(), value.clone());
            }
        }
    }

    /// Returns the note content draft for a note.
    #[must_use]
    pub fn note_content(&self, note: &NoteId) -> Option<&str> {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(|draft| draft.content.as_str())
    }

    /// Returns the saved content for a note, in the editor's form.
    #[must_use]
    pub fn saved_content(&self, note: &NoteId) -> Option<&str> {
        self.vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(|draft| draft.file.text())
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
        let has_draft = self
            .vault
            .as_ref()
            .is_some_and(|context| context.drafts.contains_key(note));
        if has_draft {
            let loaded = self
                .vault
                .as_ref()
                .and_then(|context| context.index.note(note))
                .and_then(|indexed| indexed.content().cloned())
                .or_else(|| self.ensure_note_loaded(note).ok());
            if let Some(context) = self.vault.as_mut()
                && let Some(draft) = context.drafts.get_mut(note)
            {
                let content = loaded.unwrap_or_else(|| draft.saved.clone());
                draft.reload(content);
            }
        }
        self.mark_tabs_clean(note);
    }

    /// Removes a note's draft and conflict tracking.
    ///
    /// Callers use this after the last tab or window showing `note` in any
    /// window has closed, so no window can still reference the draft.
    pub fn forget_draft(&mut self, note: &NoteId) {
        if let Some(context) = self.vault.as_mut() {
            let _draft = context.drafts.remove(note);
            let _forgotten = context.conflicts.forget(note);
        }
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

    /// Ensures the Markdown body for `id` is hydrated in the active index and returns it.
    ///
    /// # Errors
    ///
    /// Returns an error message when no vault is open, `id` is not indexed, or
    /// reading the note from the backend fails.
    pub fn ensure_note_loaded(&mut self, id: &NoteId) -> Result<NoteContent, String> {
        self.ensure_note_loaded_with_error(id)
            .map_err(|error| error.to_string())
    }

    pub(super) fn ensure_note_loaded_with_error(
        &mut self,
        id: &NoteId,
    ) -> Result<NoteContent, SessionError> {
        let (root, path, expected_digest) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let indexed = context
                .index
                .note(id)
                .ok_or_else(|| SessionError::NoteNotFound(id.clone()))?;
            if let Some(content) = indexed.content() {
                return Ok(content.clone());
            }
            (
                context.vault.root().to_path_buf(),
                indexed.path().clone(),
                indexed.content_digest(),
            )
        };
        let content = self
            .backend
            .read_note(&root, &path)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            if content.digest() == expected_digest {
                let _hydrated = context.index.hydrate_content(id, content.clone());
            } else {
                let note = Note::new(path.clone(), content.clone());
                let document = Document::parse(content.as_str(), path.title());
                context.index.upsert_note(&note, &document)?;
                let _meta = context.cache_meta.remove(id);
            }
        }
        Ok(content)
    }

    /// Returns the paths of indexed notes whose bodies are not yet hydrated in memory.
    #[must_use]
    pub fn unloaded_note_paths(&self) -> Vec<NotePath> {
        self.vault
            .as_ref()
            .map_or_else(Vec::new, |context| context.index.unloaded_note_paths())
    }

    /// Hydrates unloaded note entries whose recorded digest still matches `content`.
    ///
    /// Notes that were already hydrated or whose content digest changed since
    /// reconciliation are skipped so stale background reads cannot overwrite newer
    /// state. Returns the number of notes hydrated.
    pub fn hydrate_loaded_bodies(&mut self, bodies: Vec<(NotePath, NoteContent)>) -> usize {
        let Some(context) = self.vault.as_mut() else {
            return 0;
        };
        let mut hydrated = 0_usize;
        for (path, content) in bodies {
            let id = NoteId::from_path(&path);
            let should_hydrate = context.index.note(&id).is_some_and(|indexed| {
                indexed.content().is_none() && indexed.content_digest() == content.digest()
            });
            if should_hydrate && context.index.hydrate_content(&id, content) {
                hydrated = hydrated.saturating_add(1);
            }
        }
        hydrated
    }

    /// Lazily reads and hydrates every still-unloaded note body in the active vault.
    pub fn ensure_all_bodies_loaded(&mut self) {
        let Some(root) = self
            .vault
            .as_ref()
            .map(|context| context.vault.root().to_path_buf())
        else {
            return;
        };
        let paths = self.unloaded_note_paths();
        if paths.is_empty() {
            return;
        }
        let bodies = read_note_bodies(self.backend.as_ref(), &root, paths);
        let _hydrated = self.hydrate_loaded_bodies(bodies);
    }

    /// Builds a serializable cache snapshot for the active vault and its index generation.
    #[must_use]
    pub fn index_cache_snapshot(&self) -> Option<(PathBuf, u64, IndexCacheSnapshot)> {
        let context = self.vault.as_ref()?;
        let notes: Vec<_> = context
            .index
            .notes()
            .map(|indexed| {
                let fingerprint = context
                    .cache_meta
                    .get(indexed.id())
                    .filter(|meta| meta.digest == indexed.content_digest())
                    .map_or_else(
                        || FileFingerprint::unknown(indexed.content_len()),
                        |meta| meta.fingerprint,
                    );
                indexed.to_cached(fingerprint)
            })
            .collect();
        Some((
            context.vault.root().to_path_buf(),
            context.index.generation(),
            IndexCacheSnapshot::new(notes),
        ))
    }
}

const PARALLEL_HYDRATE_THRESHOLD: usize = 16;

pub(crate) fn read_note_bodies(
    backend: &dyn UiBackend,
    root: &Path,
    paths: Vec<NotePath>,
) -> Vec<(NotePath, NoteContent)> {
    if paths.len() >= PARALLEL_HYDRATE_THRESHOLD {
        paths
            .into_par_iter()
            .filter_map(|path| {
                backend
                    .read_note(root, &path)
                    .ok()
                    .map(|content| (path, content))
            })
            .collect()
    } else {
        paths
            .into_iter()
            .filter_map(|path| {
                backend
                    .read_note(root, &path)
                    .ok()
                    .map(|content| (path, content))
            })
            .collect()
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
    let reconciled =
        reconcile_notes_par(&scan.notes, cached, |path| backend.read_note(&root, path));

    let mut diagnostics = scan.unread;
    diagnostics.extend(
        reconciled
            .read_errors
            .into_iter()
            .map(|(path, error)| format!("{}: {error}", path.as_str())),
    );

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

    let snapshot_to_persist = reconciled
        .should_persist
        .then(|| IndexCacheSnapshot::new(reconciled.entries.clone()));
    let stats = reconciled.stats;
    let (index, bulk_ok) = match VaultIndex::from_cached_with_contents(
        reconciled.entries,
        &scan.attachments,
        reconciled.loaded_contents,
    ) {
        Ok(index) => (index, true),
        Err(error) => (
            fallback_reconciled_index(
                backend,
                &root,
                &scan.notes,
                &scan.attachments,
                &mut diagnostics,
                &mut cache_meta,
                &error,
            ),
            false,
        ),
    };

    if bulk_ok
        && let Some(snapshot) = snapshot_to_persist
        && let Err(error) = backend.save_index_cache(&root, &snapshot)
    {
        tracing::warn!(
            %error,
            vault = %root.display(),
            "failed to persist vault index cache"
        );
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
    let plugins = backend.discover_plugins(Some(&root), &roots);
    let obsidian_plugins = backend.obsidian_plugin_manifests(Some(&root));
    let settings = backend.load_vault_settings(&root);
    let (keychain, keychain_error) = match backend.load_keychain(&root) {
        Ok(keychain) => (keychain, None),
        Err(error) => {
            tracing::warn!(%error, vault = %root.display(), "could not load the keychain");
            (Keychain::default(), Some(error.to_string()))
        }
    };
    Ok(VaultSnapshot {
        vault,
        index,
        plugins,
        obsidian_plugins,
        settings,
        keychain,
        keychain_error,
        diagnostics,
        cache_meta,
        cache_stats: stats,
    })
}

fn fallback_reconciled_index(
    backend: &dyn UiBackend,
    root: &Path,
    scanned: &[ScannedNote],
    attachments: &[String],
    diagnostics: &mut Vec<String>,
    cache_meta: &mut BTreeMap<NoteId, NoteCacheMeta>,
    error: &IndexError,
) -> VaultIndex {
    tracing::warn!(
        %error,
        vault = %root.display(),
        "bulk index load hit a conflict; falling back to per-note insertion"
    );
    let mut fallback = VaultIndex::new();
    for item in scanned {
        match backend.read_note(root, &item.path) {
            Ok(content) => {
                let note = Note::new(item.path.clone(), content);
                let document = Document::parse(note.content().as_str(), note.title());
                if let Err(insert_error) = fallback.upsert_note(&note, &document) {
                    diagnostics.push(format!("{}: {insert_error}", item.path.as_str()));
                    cache_meta.remove(note.id());
                }
            }
            Err(read_error) => {
                diagnostics.push(format!("{}: {read_error}", item.path.as_str()));
                cache_meta.remove(&NoteId::from_path(&item.path));
            }
        }
    }
    for attachment in attachments {
        let _inserted = fallback.insert_attachment(attachment);
    }
    fallback
}

/// Milliseconds since the Unix epoch, saturating at zero for a pre-epoch clock.
fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
        })
}
