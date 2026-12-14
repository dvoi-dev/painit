use super::{
    BTreeMap, BTreeSet, ConflictKind, ConflictNotice, ConflictTracker, Document, Draft,
    ExternalUpdate, Note, NoteId, NotePath, PathBuf, PluginCatalog, PluginId, PluginToggle,
    RefCell, SearchCache, Session, SessionError, VaultContext, VaultSnapshot, Workspace,
};

impl Session {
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
            cache_meta: snapshot.cache_meta,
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
            if let Some(meta) = snapshot.cache_meta.get(&id).copied() {
                context.cache_meta.insert(id.clone(), meta);
            } else {
                context.cache_meta.remove(&id);
            }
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
        self.rebuild_commands();
        if !update.is_empty() {
            self.status = "Resynced vault from disk".to_owned();
        }
        Ok(update)
    }

    pub(super) fn refresh_theme(&mut self) {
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
}
