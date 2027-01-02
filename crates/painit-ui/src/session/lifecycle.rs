use std::sync::Arc;

use super::{
    BTreeMap, BTreeSet, ConflictKind, ConflictNotice, ConflictTracker, ContentDigest, Document,
    Draft, ExternalUpdate, Note, NoteCacheMeta, NoteContent, NoteId, NotePath, Path, PathBuf,
    PluginCatalog, PluginId, PluginToggle, RefCell, SearchCache, Session, SessionError,
    ThemeDefinition, VaultContext, VaultSnapshot, Workspace,
};
use crate::backend::ChangeFeed;

struct IncomingResyncNote {
    id: NoteId,
    path: NotePath,
    digest: ContentDigest,
    incoming_content: Option<NoteContent>,
    meta: Option<NoteCacheMeta>,
}

impl Session {
    /// Hands over a watcher that was started in the background for the vault at
    /// `root`, for the next [`Session::apply_snapshot`]. Registering every
    /// folder of a large vault takes too long for the UI thread.
    pub fn set_ready_feed(&mut self, root: PathBuf, feed: Arc<dyn ChangeFeed>) {
        self.ready_feed = Some((root, feed));
    }

    /// Applies a fully loaded vault snapshot and resets the workspace.
    ///
    /// # Errors
    ///
    /// A watcher failure is not fatal: diagnostics record that external change
    /// watching is unavailable and the vault still opens.
    pub fn apply_snapshot(&mut self, snapshot: VaultSnapshot) -> Result<(), SessionError> {
        let root = snapshot.vault.root().to_path_buf();
        let ready = self.ready_feed.take().filter(|(path, _)| *path == root);
        let feed = match ready {
            Some((_, feed)) => Some(feed),
            None => match self.backend.watch_vault(&root) {
                Ok(feed) => Some(feed),
                Err(error) => {
                    tracing::warn!(%error, "vault watcher unavailable");
                    None
                }
            },
        };
        if let Some(feed) = &feed {
            // The watcher needs the known notes to report what a folder rename
            // or removal outside the app did to them.
            let paths: Vec<NotePath> = snapshot
                .index
                .notes()
                .map(|indexed| indexed.path().clone())
                .collect();
            feed.reseed_known_notes(&paths);
        }
        let mut diagnostics = snapshot.diagnostics;
        diagnostics.extend(snapshot.settings.diagnostics.iter().cloned());
        if feed.is_none() {
            diagnostics.push("external change watching is unavailable for this vault".to_owned());
        }
        self.workspace = Workspace::new();
        self.vault = Some(VaultContext {
            replacing: None,
            vault: snapshot.vault,
            index: snapshot.index,
            drafts: BTreeMap::new(),
            conflicts: ConflictTracker::new(),
            feed,
            settings: snapshot.settings,
            keychain: snapshot.keychain,
            keychain_error: snapshot.keychain_error,
            search: RefCell::new(SearchCache::default()),
            canvas_generation: 0,
            cache_meta: snapshot.cache_meta,
            diagnostics,
        });
        self.vault_epoch = self.vault_epoch.wrapping_add(1);
        self.refresh_exclude_rules();
        self.apply_plugin_catalog(snapshot.plugins);
        self.obsidian_plugins = snapshot.obsidian_plugins;
        self.refresh_vault_themes();
        self.rebuild_commands();
        let note_count = self.vault.as_ref().map_or(0, |context| context.index.len());
        self.status = format!("Opened vault with {note_count} notes");
        let waiting = self.plugins.waiting();
        if waiting > 0 {
            let plugins = if waiting == 1 {
                "1 plugin waits".to_owned()
            } else {
                format!("{waiting} plugins wait")
            };
            self.status.push_str(". ");
            self.status.push_str(&plugins);
            self.status
                .push_str(" for your permission in Settings → Community plugins");
        }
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
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let mut update = ExternalUpdate::default();
        update
            .diagnostics
            .extend(snapshot.diagnostics.iter().cloned());
        update
            .diagnostics
            .extend(snapshot.settings.diagnostics.iter().cloned());

        let incoming: Vec<IncomingResyncNote> = snapshot
            .index
            .notes()
            .map(|indexed| {
                let id = indexed.id().clone();
                IncomingResyncNote {
                    meta: snapshot.cache_meta.get(&id).copied(),
                    id,
                    path: indexed.path().clone(),
                    digest: indexed.content_digest(),
                    incoming_content: indexed.content().cloned(),
                }
            })
            .collect();
        let incoming_ids: BTreeSet<NoteId> = incoming.iter().map(|item| item.id.clone()).collect();

        let removed: Vec<(NotePath, NoteId)> = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .notes()
                .filter(|indexed| !incoming_ids.contains(indexed.id()))
                .map(|indexed| (indexed.path().clone(), indexed.id().clone()))
                .collect()
        };

        for item in incoming {
            self.apply_resync_note(&root, item, &mut update)?;
        }

        for (path, _id) in removed {
            // Created while the scan ran.
            if matches!(self.backend.note_metadata(&root, &path), Ok(Some(_))) {
                continue;
            }
            self.apply_removed(&path, &mut update);
        }

        let incoming_attachments: BTreeSet<String> = snapshot
            .index
            .attachments()
            .map(ToOwned::to_owned)
            .collect();
        let removed_attachments: Vec<String> = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .attachments()
                .filter(|attachment| !incoming_attachments.contains(*attachment))
                .map(ToOwned::to_owned)
                .collect()
        };
        if let Some(context) = self.vault.as_mut() {
            for attachment in removed_attachments {
                let _removed = context.index.remove_attachment(&attachment);
            }
            for attachment in incoming_attachments {
                let _inserted = context.index.insert_attachment(&attachment);
            }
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
        self.refresh_exclude_rules();
        self.rebuild_commands();
        if !update.is_empty() {
            self.status = "Resynced vault from disk".to_owned();
        }
        Ok(update)
    }

    fn apply_resync_note(
        &mut self,
        root: &Path,
        item: IncomingResyncNote,
        update: &mut ExternalUpdate,
    ) -> Result<(), SessionError> {
        let IncomingResyncNote {
            id,
            path,
            mut digest,
            incoming_content,
            mut meta,
        } = item;
        let (old_matches, preserved_content, needs_draft_reload) = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let old_entry = context.index.note(&id);
            let old_matches =
                old_entry.is_some_and(|old| old.path() == &path && old.content_digest() == digest);
            let preserved = old_entry
                .filter(|old| old.content_digest() == digest)
                .and_then(|old| old.content().cloned());
            let clean_draft = context
                .drafts
                .get(&id)
                .is_some_and(|draft| !draft.is_modified());
            (old_matches, preserved, clean_draft)
        };

        let (needs_upsert, resolved_content) = if old_matches {
            let content = if incoming_content.is_some() {
                incoming_content
            } else if preserved_content.is_some() {
                preserved_content
            } else if needs_draft_reload {
                self.backend.read_note(root, &path).ok()
            } else {
                None
            };
            (false, content)
        } else {
            // The scan ran in the background, and the note may have been saved
            // since: what is on disk now counts.
            match self.backend.read_note(root, &path) {
                Ok(content) => {
                    if content.digest() != digest {
                        digest = content.digest();
                        meta = None;
                    }
                    (true, Some(content))
                }
                Err(error) => {
                    update
                        .diagnostics
                        .push(format!("{}: {error}", path.as_str()));
                    return Ok(());
                }
            }
        };

        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        if needs_upsert && let Some(content) = resolved_content.as_ref() {
            let note = Note::new(path.clone(), content.clone());
            let document = Document::parse(note.content().as_str(), note.title());
            context.index.upsert_note(&note, &document)?;
        }
        if let Some(meta) = meta {
            context.cache_meta.insert(id.clone(), meta);
        } else {
            context.cache_meta.remove(&id);
        }

        let dirty = context.drafts.get(&id).is_some_and(Draft::is_modified);
        let draft_digest = context.drafts.get(&id).map(|draft| draft.digest);
        if dirty {
            if let Some(expected) = draft_digest
                && expected != digest
            {
                update.conflicts.push(ConflictNotice {
                    note: id,
                    path: path.as_str().to_owned(),
                    kind: ConflictKind::Modified,
                    expected,
                    observed: digest,
                });
            }
        } else {
            if let Some(draft) = context.drafts.get_mut(&id)
                && draft.digest != digest
            {
                let reload_content = resolved_content.unwrap_or_else(|| draft.saved.clone());
                draft.reload(reload_content);
                update.reloaded.push(id.clone());
            }
            context.conflicts.record_loaded(&id, digest);
        }
        Ok(())
    }

    pub(super) fn refresh_theme(&mut self) {
        let plugin_sheets = self.backend.plugin_css_sheets();
        let themed = self.vault_theme_definition().or_else(|| {
            self.plugins
                .active_theme()
                .and_then(|plugin| self.backend.theme_for(&plugin.id).ok())
        });
        let mut definition = match themed {
            Some(mut definition) => {
                definition.sheets.extend(plugin_sheets);
                definition
            }
            None if plugin_sheets.is_empty() => ThemeDefinition::default(),
            None => ThemeDefinition::cascading("Plugin styles".to_owned(), plugin_sheets),
        };
        if let Some(accent) = self
            .vault_settings()
            .and_then(|settings| settings.appearance.accent_color.as_deref())
            .and_then(crate::theme::accent_overrides)
        {
            for (key, value) in accent {
                definition.colors.insert(key.to_owned(), value);
            }
        }
        if self
            .vault_settings()
            .and_then(|settings| settings.appearance.high_contrast)
            .unwrap_or(false)
        {
            for (key, value) in crate::theme::high_contrast_colors() {
                definition.colors.insert(key.to_owned(), value.to_owned());
            }
            definition.name = "High contrast".to_owned();
        }
        self.theme = definition;
    }

    /// The theme selected in `appearance.json` plus enabled snippets, as CSS
    /// sheets for the token cascade.
    fn vault_theme_definition(&self) -> Option<ThemeDefinition> {
        let root = self.vault_root()?;
        let appearance = &self.vault_settings()?.appearance;
        let selected = appearance
            .css_theme
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty());
        let mut sheets = Vec::new();
        if let Some(id) = selected
            && let Ok(Some(css)) = self.backend.read_vault_theme_css(root, id)
        {
            sheets.push(css);
        }
        for snippet in appearance.enabled_css_snippets.as_deref().unwrap_or(&[]) {
            let snippet = snippet.trim();
            if snippet.is_empty() {
                continue;
            }
            if let Ok(Some(css)) = self.backend.read_css_snippet(root, snippet) {
                sheets.push(css);
            }
        }
        if sheets.is_empty() {
            return None;
        }
        let name = selected.unwrap_or("CSS snippets").to_owned();
        Some(ThemeDefinition::cascading(name, sheets))
    }

    /// Rescans `.painit/themes/` and `.painit/snippets/` and re-applies the
    /// active theme.
    pub fn refresh_vault_themes(&mut self) {
        let root = self.vault_root().map(Path::to_path_buf);
        let (themes, snippets) = root.map_or_else(
            || (Vec::new(), Vec::new()),
            |root| {
                (
                    self.backend.list_vault_themes(&root).unwrap_or_default(),
                    self.backend.list_css_snippets(&root).unwrap_or_default(),
                )
            },
        );
        self.vault_themes = themes;
        self.css_snippets = snippets;
        self.refresh_theme();
    }

    /// Returns the plugin search roots for the active vault (if any) and global root.
    #[must_use]
    pub fn plugin_roots(&self) -> Vec<PathBuf> {
        self.backend.plugin_roots(self.vault_root())
    }

    /// Applies a discovered plugin catalog and refreshes the active theme.
    pub fn apply_plugin_catalog(&mut self, catalog: PluginCatalog) {
        self.plugins = catalog;
        self.snippets = super::snippets::collect(self.backend.as_ref(), &self.plugins);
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
        self.rebuild_commands();
        self.status = match toggle {
            PluginToggle::Enable => format!("Enabled plugin {id}"),
            PluginToggle::Disable => format!("Disabled plugin {id}"),
        };
    }

    /// Discovers plugins for the active vault and global plugin roots.
    pub fn refresh_plugins(&mut self) {
        let roots = self.plugin_roots();
        let catalog = self.backend.discover_plugins(self.vault_root(), &roots);
        self.apply_plugin_catalog(catalog);
        self.rebuild_commands();
    }
}
