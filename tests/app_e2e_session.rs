//! End-to-end session tests for the desktop composition layer.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "integration tests fail loudly when fixtures or assertions are invalid"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use painit_core::VaultStorage as _;
use painit_core::{
    CacheLoadStats, CapabilitySet, ContentDigest, FileFingerprint, FullTextQuery,
    IndexCacheSnapshot, NoteContent, NoteFileMetadata, NoteId, NotePath, PluginId, SplitAxis, Tab,
    UiEvent, UiPanel, VaultChange, VaultChangeBatch,
};
use painit_platform::{FsVault, IndexCacheStore, VaultLayout};
use painit_ui::backend::{
    BackendError, ChangeFeed, PluginCatalog, PluginSummary, PluginTier, PluginToggle,
    ThemeDefinition, UiBackend, VaultFingerprintScan, VaultScan, VaultSettings, VaultTheme,
};
use painit_ui::session::{
    ConflictKind, ConflictResolution, SaveMode, SaveOutcome, Session, SessionError, VaultCacheKey,
    load_vault,
};
use tempfile::TempDir;

fn platform_error(error: &painit_platform::PlatformError) -> BackendError {
    BackendError::InvalidRequest {
        message: error.to_string(),
    }
}

/// Presents the UI's settings value as the platform's configuration.
fn test_vault_config(settings: &VaultSettings) -> painit_platform::VaultConfig {
    painit_platform::VaultConfig {
        app: settings.app.clone(),
        appearance: settings.appearance.clone(),
        hotkeys: settings.hotkeys.clone(),
        core_plugins: settings.core_plugins.clone(),
        bookmarks: settings.bookmarks.clone(),
        daily_notes: settings.daily_notes.clone(),
        zk_prefixer: settings.zk_prefixer.clone(),
        file_recovery: settings.file_recovery.clone(),
        workspaces: settings.workspaces.clone(),
        templates: settings.templates.clone(),
        backlink: settings.backlink.clone(),
        workspace: settings.workspace.clone(),
        command_palette: settings.command_palette.clone(),
        switcher: settings.switcher.clone(),
        types: settings.types.clone(),
        callouts: settings.callouts.clone(),
        diagnostics: Vec::new(),
    }
}

#[derive(Debug)]
struct TestBackend;

impl UiBackend for TestBackend {
    fn create_vault(&self, root: &Path) -> Result<(), BackendError> {
        VaultLayout::create(root)
            .map(|_| ())
            .map_err(|error| BackendError::InvalidPath {
                message: error.to_string(),
            })
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError> {
        let vault = FsVault::new(root).map_err(|error| platform_error(&error))?;
        painit_core::VaultScanner::scan(&vault).map_err(BackendError::from)
    }

    fn scan_vault_entries(&self, root: &Path) -> Result<VaultScan, BackendError> {
        let vault = FsVault::new(root).map_err(|error| platform_error(&error))?;
        let (notes, attachments) = vault.scan_with_attachments().map_err(BackendError::from)?;
        Ok(VaultScan { notes, attachments })
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        FsVault::new(root)
            .map_err(|error| platform_error(&error))?
            .read(path)
            .map_err(BackendError::from)
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        FsVault::new(root)
            .map_err(|error| platform_error(&error))?
            .write_atomically(path, content)
            .map_err(BackendError::from)
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        FsVault::new(root)
            .map_err(|error| platform_error(&error))?
            .rename(from, to)
            .map_err(BackendError::from)
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError> {
        FsVault::new(root)
            .map_err(|error| platform_error(&error))?
            .remove(path)
            .map_err(BackendError::from)
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        match FsVault::new(root)
            .map_err(|error| platform_error(&error))?
            .metadata(path)
        {
            Ok(metadata) => Ok(Some(metadata)),
            Err(painit_core::VaultError::NotFound { .. }) => Ok(None),
            Err(error) => Err(BackendError::from(error)),
        }
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        vault_root.map_or_default(|root| vec![root.join(".painit").join("plugins")])
    }

    fn discover_plugins(&self, _vault_root: Option<&Path>, _roots: &[PathBuf]) -> PluginCatalog {
        PluginCatalog::default()
    }

    fn set_plugin_enabled(
        &self,
        _vault_root: Option<&Path>,
        _id: &PluginId,
        _toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "plugins are not available in this test backend".to_owned(),
        })
    }

    fn run_plugin_command(
        &self,
        _id: &PluginId,
        _command: &painit_core::CommandId,
    ) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "plugins are not available in this test backend".to_owned(),
        })
    }

    fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "plugins are not available in this test backend".to_owned(),
        })
    }

    fn dispatch_plugin_event(&self, _id: &PluginId, _event: &UiEvent) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "plugins are not available in this test backend".to_owned(),
        })
    }

    fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "plugins are not available in this test backend".to_owned(),
        })
    }

    fn load_vault_settings(&self, root: &Path) -> VaultSettings {
        match painit_platform::load_vault_config(root) {
            Ok(config) => VaultSettings {
                app: config.app,
                appearance: config.appearance,
                hotkeys: config.hotkeys,
                core_plugins: config.core_plugins,
                bookmarks: config.bookmarks,
                daily_notes: config.daily_notes,
                zk_prefixer: config.zk_prefixer,
                file_recovery: config.file_recovery,
                workspaces: config.workspaces,
                templates: config.templates,
                backlink: config.backlink,
                workspace: config.workspace,
                command_palette: config.command_palette,
                switcher: config.switcher,
                types: config.types,
                callouts: config.callouts,
                diagnostics: config.diagnostics,
            },
            Err(error) => VaultSettings {
                diagnostics: vec![error.to_string()],
                ..VaultSettings::default()
            },
        }
    }

    fn save_vault_settings(
        &self,
        root: &Path,
        previous: &VaultSettings,
        settings: &VaultSettings,
    ) -> Result<VaultSettings, BackendError> {
        painit_platform::write_changed_vault_config(
            root,
            &test_vault_config(previous),
            &test_vault_config(settings),
        )
        .map_err(|error| platform_error(&error))?;
        Ok(self.load_vault_settings(root))
    }

    fn list_vault_themes(&self, root: &Path) -> Result<Vec<VaultTheme>, BackendError> {
        painit_platform::list_vault_themes(root)
            .map(|themes| {
                themes
                    .into_iter()
                    .map(|theme| VaultTheme {
                        id: theme.id,
                        name: theme.name,
                        author: theme.author,
                        version: theme.version,
                    })
                    .collect()
            })
            .map_err(|error| platform_error(&error))
    }

    fn list_css_snippets(&self, root: &Path) -> Result<Vec<String>, BackendError> {
        painit_platform::list_css_snippets(root).map_err(|error| platform_error(&error))
    }

    fn read_vault_theme_css(&self, root: &Path, id: &str) -> Result<Option<String>, BackendError> {
        painit_platform::read_vault_theme_css(root, id).map_err(|error| platform_error(&error))
    }

    fn read_css_snippet(&self, root: &Path, name: &str) -> Result<Option<String>, BackendError> {
        painit_platform::read_css_snippet(root, name).map_err(|error| platform_error(&error))
    }
}

#[derive(Debug)]
struct NoopFeed;

impl ChangeFeed for NoopFeed {
    fn drain(&self) -> Result<VaultChangeBatch, String> {
        Ok(VaultChangeBatch::default())
    }

    fn wait_changed(&self, _timeout: std::time::Duration) -> Result<VaultChangeBatch, String> {
        Ok(VaultChangeBatch::default())
    }

    fn reseed_known_notes(&self, _notes: &[NotePath]) {}
}

#[derive(Debug)]
struct FailingWriteBackend {
    fail_path: &'static str,
}

impl UiBackend for FailingWriteBackend {
    fn create_vault(&self, root: &Path) -> Result<(), BackendError> {
        TestBackend.create_vault(root)
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError> {
        TestBackend.scan_vault(root)
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        TestBackend.read_note(root, path)
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        if path.as_str() == self.fail_path {
            return Err(BackendError::Io {
                context: "simulate a link-rewrite failure",
                message: "write rejected by the test backend".to_owned(),
            });
        }
        TestBackend.write_note(root, path, content)
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        TestBackend.rename_note(root, from, to)
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError> {
        TestBackend.remove_note(root, path)
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        TestBackend.note_metadata(root, path)
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        TestBackend.plugin_roots(vault_root)
    }

    fn discover_plugins(&self, vault_root: Option<&Path>, roots: &[PathBuf]) -> PluginCatalog {
        TestBackend.discover_plugins(vault_root, roots)
    }

    fn set_plugin_enabled(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        TestBackend.set_plugin_enabled(vault_root, id, toggle)
    }

    fn run_plugin_command(
        &self,
        id: &PluginId,
        command: &painit_core::CommandId,
    ) -> Result<(), BackendError> {
        TestBackend.run_plugin_command(id, command)
    }

    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, BackendError> {
        TestBackend.render_plugin_panel(id)
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError> {
        TestBackend.dispatch_plugin_event(id, event)
    }

    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        TestBackend.theme_for(id)
    }
}

fn fixture_vault() -> (TempDir, Arc<dyn UiBackend>) {
    let directory = TempDir::new().expect("temporary vault");
    VaultLayout::new(directory.path())
        .expect("layout")
        .ensure_directories()
        .expect("metadata directories");
    fs::write(
        directory.path().join("alpha.md"),
        "# Alpha\n\nA note with #tag and a [[beta]] link.\n",
    )
    .expect("write alpha");
    fs::write(
        directory.path().join("beta.md"),
        "# Beta\n\nBack to [[alpha]] and [[alpha#Alpha]].\n",
    )
    .expect("write beta");
    let backend: Arc<dyn UiBackend> = Arc::new(TestBackend);
    (directory, backend)
}

fn open_session(directory: &TempDir, backend: &Arc<dyn UiBackend>) -> Session {
    let snapshot =
        load_vault(backend.as_ref(), directory.path().to_path_buf()).expect("load vault snapshot");
    let mut session = Session::new(Arc::clone(backend));
    session.apply_snapshot(snapshot).expect("apply snapshot");
    session
}

fn read(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name)).expect("read fixture note")
}

#[test]
fn vault_session_covers_edit_save_search_backlinks_and_rename() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);

    let alpha = NoteId::new("alpha.md").expect("note id");
    let beta = NoteId::new("beta.md").expect("note id");

    assert_eq!(session.index().expect("index").len(), 2);
    assert_eq!(
        session.search(&painit_core::SearchQuery::new("tag")).len(),
        1
    );
    assert_eq!(session.quick_switch("bet", 4), vec![beta]);
    assert_eq!(session.tags().len(), 1);

    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    assert_eq!(session.active_note(), Some(&alpha));
    assert_eq!(session.backlinks(&alpha).len(), 2);

    let edited = "# Alpha\n\nEdited locally with #tag.\n\nStill links to [[beta]].\n";
    session.set_note_content(&alpha, edited.to_owned());
    assert!(session.is_dirty(&alpha));
    let outcome = session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save alpha");
    assert!(matches!(outcome, SaveOutcome::Saved(_)));
    assert!(!session.is_dirty(&alpha));
    assert_eq!(read(directory.path(), "alpha.md"), edited);

    let outcome = session.rename_note(&alpha, NotePath::parse("gamma.md").expect("gamma path"));
    assert!(outcome.is_ok(), "rename should rewrite incoming links");
    let gamma = NoteId::new("gamma.md").expect("gamma id");
    assert!(session.index().expect("index").contains(&gamma));
    let beta_source = read(directory.path(), "beta.md");
    assert!(
        beta_source.contains("[[gamma]]"),
        "beta should link to gamma"
    );
    assert!(!beta_source.contains("[[alpha]]"));
    assert!(directory.path().join("gamma.md").exists());
}

#[test]
fn failed_link_rewrite_rolls_back_the_file_rename() {
    let (directory, _) = fixture_vault();
    let backend: Arc<dyn UiBackend> = Arc::new(FailingWriteBackend {
        fail_path: "alpha.md",
    });
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let beta = NoteId::new("beta.md").expect("note id");
    let original_alpha = read(directory.path(), "alpha.md");

    let result = session.rename_note(&beta, NotePath::parse("gamma.md").expect("gamma path"));
    assert!(result.is_err(), "the failing link rewrite must fail");
    assert!(directory.path().join("beta.md").exists());
    assert!(!directory.path().join("gamma.md").exists());
    assert_eq!(read(directory.path(), "alpha.md"), original_alpha);
    assert!(session.index().expect("index").contains(&alpha));
    assert!(session.index().expect("index").contains(&beta));
}

#[test]
fn rename_refuses_to_overwrite_an_externally_edited_backlink() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");

    fs::write(
        directory.path().join("beta.md"),
        "# Beta\n\nEdited externally, still links to [[alpha]].\n",
    )
    .expect("external edit");
    let external_beta = read(directory.path(), "beta.md");

    let result = session.rename_note(&alpha, NotePath::parse("gamma.md").expect("gamma path"));
    assert!(
        matches!(result, Err(SessionError::Conflict(_))),
        "external backlink edit must block the rename"
    );
    assert!(directory.path().join("alpha.md").exists());
    assert!(!directory.path().join("gamma.md").exists());
    assert_eq!(read(directory.path(), "beta.md"), external_beta);
}

#[test]
fn rename_refuses_to_overwrite_an_externally_edited_source() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");

    fs::write(
        directory.path().join("alpha.md"),
        "# Alpha\n\nEdited externally.\n",
    )
    .expect("external edit");
    let external_alpha = read(directory.path(), "alpha.md");

    let result = session.rename_note(&alpha, NotePath::parse("gamma.md").expect("gamma path"));
    assert!(matches!(result, Err(SessionError::Conflict(_))));
    assert_eq!(read(directory.path(), "alpha.md"), external_alpha);
    assert!(!directory.path().join("gamma.md").exists());
}

#[test]
fn rename_keeps_open_backlink_drafts_in_sync_with_the_conflict_tracker() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let beta = NoteId::new("beta.md").expect("note id");

    session.open_note(beta.clone()).expect("open beta");
    session
        .rename_note(&alpha, NotePath::parse("gamma.md").expect("gamma path"))
        .expect("rename should succeed");

    session.set_note_content(&beta, "# Beta\n\nEdited after rename.\n".to_owned());
    let outcome = session
        .save_note(&beta, SaveMode::CheckConflict)
        .expect("save should succeed");
    assert!(
        matches!(outcome, SaveOutcome::Saved(_)),
        "the rewritten draft must not report a stale conflict"
    );
}

#[test]
fn rename_retargets_tabs_in_every_pane() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let gamma = NoteId::new("gamma.md").expect("gamma id");

    session.open_note(alpha.clone()).expect("open alpha");
    let pane = session
        .workspace_mut()
        .split(
            SplitAxis::Horizontal,
            Some((alpha.clone(), "Alpha".to_owned())),
        )
        .expect("split pane");
    let split_tab = session
        .workspace()
        .find_tab_in_pane(pane, &alpha)
        .expect("alpha tab in the split pane");

    session
        .rename_note(&alpha, NotePath::parse("gamma.md").expect("gamma path"))
        .expect("rename should succeed");

    assert_eq!(session.workspace().find_tabs_by_note(&gamma).len(), 2);
    assert_eq!(session.workspace().find_tabs_by_note(&alpha).len(), 0);
    assert_eq!(
        session.workspace().tab(split_tab).map(Tab::note),
        Some(&gamma)
    );
}

#[test]
fn partial_link_rewrites_are_rolled_back_when_a_later_write_fails() {
    let (directory, _) = fixture_vault();
    fs::write(
        directory.path().join("zeta.md"),
        "# Zeta\n\nAlso links to [[beta]].\n",
    )
    .expect("write zeta");
    let backend: Arc<dyn UiBackend> = Arc::new(FailingWriteBackend {
        fail_path: "zeta.md",
    });
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let beta = NoteId::new("beta.md").expect("note id");
    let original_alpha = read(directory.path(), "alpha.md");
    let original_zeta = read(directory.path(), "zeta.md");

    let result = session.rename_note(&beta, NotePath::parse("delta.md").expect("delta path"));
    assert!(result.is_err(), "the later link rewrite must fail");
    assert!(directory.path().join("beta.md").exists());
    assert!(!directory.path().join("delta.md").exists());
    assert_eq!(read(directory.path(), "alpha.md"), original_alpha);
    assert_eq!(read(directory.path(), "zeta.md"), original_zeta);
    assert!(session.index().expect("index").contains(&alpha));
    assert!(session.index().expect("index").contains(&beta));
}

#[test]
fn external_edits_produce_conflicts_and_preserve_both_versions() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");

    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::write(directory.path().join("alpha.md"), "external version\n").expect("external edit");

    let outcome = session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save should report a conflict");
    match outcome {
        SaveOutcome::Conflict { path, kind, .. } => {
            assert_eq!(path.as_str(), "alpha.md");
            assert_eq!(kind, ConflictKind::Modified);
        }
        SaveOutcome::Saved(_) => panic!("external edit must be a conflict"),
    }

    session
        .resolve_conflict(&alpha, ConflictResolution::SaveCopy, ConflictKind::Modified)
        .expect("save conflict copy");
    assert_eq!(read(directory.path(), "alpha.md"), "external version\n");
    assert!(
        fs::read_dir(directory.path())
            .expect("read vault")
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .any(|name| name.starts_with("alpha.conflict-")),
        "a conflict copy must be written"
    );

    session.set_note_content(&alpha, "local wins\n".to_owned());
    fs::write(directory.path().join("alpha.md"), "external again\n").expect("external edit");
    session
        .resolve_conflict(
            &alpha,
            ConflictResolution::KeepLocal,
            ConflictKind::Modified,
        )
        .expect("keep local version");
    assert_eq!(read(directory.path(), "alpha.md"), "local wins\n");
}

#[test]
fn save_reports_external_deletion_with_the_real_path() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");

    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::remove_file(directory.path().join("alpha.md")).expect("remove alpha");

    let outcome = session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save should report a deletion conflict");
    match outcome {
        SaveOutcome::Conflict { path, kind, .. } => {
            assert_eq!(path.as_str(), "alpha.md");
            assert_eq!(kind, ConflictKind::Deleted);
        }
        SaveOutcome::Saved(_) => panic!("external deletion must be a conflict"),
    }
}

#[test]
fn resync_adds_new_external_notes_and_preserves_dirty_drafts() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let gamma = NoteId::new("gamma.md").expect("gamma id");

    session.open_note(alpha.clone()).expect("open alpha");
    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::write(directory.path().join("alpha.md"), "external version\n").expect("external edit");
    fs::write(directory.path().join("gamma.md"), "# Gamma\n").expect("external note");

    let snapshot = load_vault(backend.as_ref(), directory.path().to_path_buf())
        .expect("rescan should load the vault");
    let update = session
        .apply_resync_snapshot(snapshot)
        .expect("resync should merge");

    assert!(session.index().expect("index").contains(&gamma));
    assert_eq!(update.conflicts.len(), 1, "dirty draft must conflict");
    assert!(session.is_dirty(&alpha));
    assert_eq!(session.note_content(&alpha), Some("local draft\n"));
}

#[test]
fn dirty_notes_can_be_listed_and_discarded() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    session.open_note(alpha.clone()).expect("open alpha");
    let original = session.note_content(&alpha).map(ToOwned::to_owned);
    session.set_note_content(&alpha, "local draft\n".to_owned());
    assert_eq!(session.dirty_notes(), vec![alpha.clone()]);
    assert!(session.has_dirty_notes());

    session.discard_draft(&alpha);
    assert!(!session.has_dirty_notes());
    assert_eq!(
        session.note_content(&alpha).map(ToOwned::to_owned),
        original
    );
}

#[test]
fn reopening_a_conflicted_note_does_not_reset_the_conflict_baseline() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let path = NotePath::parse("alpha.md").expect("note path");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");

    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::write(directory.path().join("alpha.md"), "external version\n").expect("external edit");
    let update = session.apply_external_changes(vec![VaultChange::Modified { path }]);
    assert_eq!(
        update.conflicts.len(),
        1,
        "watcher must report the conflict"
    );

    let _tab = session.open_note(alpha.clone()).expect("reopen alpha");
    let outcome = session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save should still detect the conflict");
    assert!(matches!(outcome, SaveOutcome::Conflict { .. }));
}

#[test]
fn dirty_deletion_keeps_the_local_draft_until_resolved() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let path = NotePath::parse("alpha.md").expect("note path");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");

    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::remove_file(directory.path().join("alpha.md")).expect("remove alpha");
    let update = session.apply_external_changes(vec![VaultChange::Removed { path }]);
    assert_eq!(update.conflicts.len(), 1, "deletion must be a conflict");
    assert!(update.removed.is_empty(), "the draft must stay open");
    assert!(
        session.is_dirty(&alpha),
        "the local draft must be preserved"
    );

    session
        .resolve_conflict(&alpha, ConflictResolution::KeepLocal, ConflictKind::Deleted)
        .expect("keep the local draft");
    assert_eq!(read(directory.path(), "alpha.md"), "local draft\n");
}

#[test]
fn deleted_conflict_can_discard_or_preserve_the_local_draft() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let path = NotePath::parse("alpha.md").expect("note path");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::remove_file(directory.path().join("alpha.md")).expect("remove alpha");
    let _update = session.apply_external_changes(vec![VaultChange::Removed { path }]);

    session
        .resolve_conflict(
            &alpha,
            ConflictResolution::ReloadDisk,
            ConflictKind::Deleted,
        )
        .expect("discard the local draft");
    assert!(!session.index().expect("index").contains(&alpha));
    assert_eq!(session.active_note(), None);

    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let path = NotePath::parse("alpha.md").expect("note path");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::remove_file(directory.path().join("alpha.md")).expect("remove alpha");
    let _update = session.apply_external_changes(vec![VaultChange::Removed { path }]);

    let copy = session
        .resolve_conflict(&alpha, ConflictResolution::SaveCopy, ConflictKind::Deleted)
        .expect("preserve the local draft")
        .expect("a copy should be written");
    assert!(copy.as_str().starts_with("alpha.conflict-"));
    assert!(!session.index().expect("index").contains(&alpha));
    assert_eq!(read(directory.path(), copy.as_str()), "local draft\n");
}

#[test]
fn dirty_external_rename_keeps_the_local_draft_until_resolved() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");
    let from = NotePath::parse("alpha.md").expect("note path");
    let to = NotePath::parse("renamed.md").expect("renamed path");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");

    session.set_note_content(&alpha, "local draft\n".to_owned());
    fs::rename(
        directory.path().join("alpha.md"),
        directory.path().join("renamed.md"),
    )
    .expect("external rename");
    fs::write(
        directory.path().join("renamed.md"),
        "external after rename\n",
    )
    .expect("external edit after rename");
    let update = session.apply_external_changes(vec![VaultChange::Renamed { from, to }]);
    let renamed = NoteId::new("renamed.md").expect("renamed id");
    assert_eq!(update.conflicts.len(), 1, "rename must be a conflict");
    assert!(session.is_dirty(&renamed), "the local draft must move");

    let outcome = session
        .save_note(&renamed, SaveMode::CheckConflict)
        .expect("save should report the rename conflict");
    assert!(matches!(outcome, SaveOutcome::Conflict { .. }));

    session
        .resolve_conflict(
            &renamed,
            ConflictResolution::KeepLocal,
            ConflictKind::Modified,
        )
        .expect("keep the local draft");
    assert_eq!(read(directory.path(), "renamed.md"), "local draft\n");
}

#[cfg(unix)]
#[test]
fn create_vault_rejects_escaped_metadata_symlink() {
    use std::os::unix::fs::symlink;

    let directory = TempDir::new().expect("temporary parent");
    let outside = TempDir::new().expect("outside directory");
    let root = directory.path().join("vault");
    fs::create_dir(&root).expect("vault root");
    symlink(outside.path(), root.join(".painit")).expect("escape symlink");

    assert!(TestBackend.create_vault(&root).is_err());
    assert_eq!(
        fs::read_dir(outside.path())
            .expect("outside directory")
            .count(),
        0
    );
}

#[derive(Debug)]
struct CountingPluginBackend {
    discover_calls: AtomicUsize,
    theme_enabled: AtomicBool,
    plugin_id: PluginId,
}

impl CountingPluginBackend {
    const fn new(plugin_id: PluginId, initial: PluginToggle) -> Self {
        Self {
            discover_calls: AtomicUsize::new(0),
            theme_enabled: AtomicBool::new(matches!(initial, PluginToggle::Enable)),
            plugin_id,
        }
    }

    fn catalog(&self) -> PluginCatalog {
        PluginCatalog {
            plugins: vec![PluginSummary {
                id: self.plugin_id.clone(),
                name: "Nord Theme".to_owned(),
                version: "1.0.0".to_owned(),
                tier: PluginTier::Declarative,
                kind: Some("theme".to_owned()),
                description: None,
                capabilities: CapabilitySet::default(),
                enabled: self.theme_enabled.load(Ordering::SeqCst),
                needs_permission: false,
                commands: Vec::new(),
                details: Vec::new(),
                diagnostics: Vec::new(),
            }],
            diagnostics: Vec::new(),
        }
    }
}

impl UiBackend for CountingPluginBackend {
    fn create_vault(&self, root: &Path) -> Result<(), BackendError> {
        TestBackend.create_vault(root)
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError> {
        TestBackend.scan_vault(root)
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        TestBackend.read_note(root, path)
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        TestBackend.write_note(root, path, content)
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        TestBackend.rename_note(root, from, to)
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError> {
        TestBackend.remove_note(root, path)
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        TestBackend.note_metadata(root, path)
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        TestBackend.plugin_roots(vault_root)
    }

    fn discover_plugins(&self, _vault_root: Option<&Path>, _roots: &[PathBuf]) -> PluginCatalog {
        self.discover_calls.fetch_add(1, Ordering::SeqCst);
        self.catalog()
    }

    fn set_plugin_enabled(
        &self,
        _vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        if id != &self.plugin_id {
            return Err(BackendError::PluginUnavailable { plugin: id.clone() });
        }
        self.theme_enabled
            .store(toggle == PluginToggle::Enable, Ordering::SeqCst);
        Ok(())
    }

    fn run_plugin_command(
        &self,
        id: &PluginId,
        command: &painit_core::CommandId,
    ) -> Result<(), BackendError> {
        TestBackend.run_plugin_command(id, command)
    }

    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, BackendError> {
        TestBackend.render_plugin_panel(id)
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError> {
        TestBackend.dispatch_plugin_event(id, event)
    }

    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        if id != &self.plugin_id {
            return Err(BackendError::Plugin {
                plugin: id.clone(),
                message: format!("plugin `{id}` is not a theme"),
            });
        }
        let mut colors = BTreeMap::new();
        colors.insert("background".to_owned(), "#2e3440".to_owned());
        Ok(ThemeDefinition::new("Nord".to_owned(), colors))
    }
}

#[test]
fn note_revision_tracks_draft_edits_unchanged_writes_discard_and_reload() {
    let (directory, backend) = fixture_vault();
    let mut session = open_session(&directory, &backend);
    let alpha = NoteId::new("alpha.md").expect("note id");

    assert_eq!(session.note_revision(&alpha), 0);

    let tab = session.open_note(alpha.clone()).expect("open alpha");
    assert_eq!(session.note_revision(&alpha), 1);

    // Reopening an already-open note does not recreate the draft.
    let _tab_again = session.open_note(alpha.clone()).expect("reopen alpha");
    assert_eq!(session.note_revision(&alpha), 1);

    // Identical writes keep the revision stable; actual changes bump it.
    let initial = session
        .note_content(&alpha)
        .expect("initial content")
        .to_owned();
    session.set_note_content(&alpha, initial);
    assert_eq!(session.note_revision(&alpha), 1);

    session.set_note_content(&alpha, "edited draft\n".to_owned());
    assert_eq!(session.note_revision(&alpha), 2);
    session.set_note_content(&alpha, "edited draft\n".to_owned());
    assert_eq!(session.note_revision(&alpha), 2);

    // Saving persists content without mutating the draft text or bumping revision.
    session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save alpha");
    assert_eq!(session.note_revision(&alpha), 2);

    // Discarding local edits restores the saved text and advances revision.
    session.set_note_content(&alpha, "dirty before discard\n".to_owned());
    assert_eq!(session.note_revision(&alpha), 3);
    session.discard_draft(&alpha);
    assert_eq!(session.note_revision(&alpha), 4);

    // Reloading changed disk content advances revision; unchanged resync preserves it.
    fs::write(directory.path().join("alpha.md"), "disk v2\n").expect("external write");
    session.reload_note(&alpha).expect("reload alpha");
    assert_eq!(session.note_revision(&alpha), 5);

    let snapshot =
        load_vault(backend.as_ref(), directory.path().to_path_buf()).expect("resync load");
    session
        .apply_resync_snapshot(snapshot)
        .expect("resync apply");
    assert_eq!(session.note_revision(&alpha), 5);

    // Closing the last tab removes the draft and resets revision to 0.
    session.close_tab(tab).expect("close alpha tab");
    assert_eq!(session.note_revision(&alpha), 0);
}

#[test]
fn cache_key_distinguishes_two_vaults_with_identical_note_counts() {
    let (vault_one, backend_one) = fixture_vault();
    let (vault_two, backend_two) = fixture_vault();

    let mut session = Session::new(Arc::clone(&backend_one));
    let initial_key = session.cache_key();
    assert_eq!(
        initial_key,
        VaultCacheKey {
            vault_epoch: 0,
            index_generation: 0,
            plugin_generation: 1,
        }
    );

    let snap_one =
        load_vault(backend_one.as_ref(), vault_one.path().to_path_buf()).expect("load vault one");
    session.apply_snapshot(snap_one).expect("apply vault one");
    let key_one = session.cache_key();
    assert_eq!(key_one.vault_epoch, 1);
    assert_eq!(key_one.index_generation, session.vault_generation());

    let snap_two =
        load_vault(backend_two.as_ref(), vault_two.path().to_path_buf()).expect("load vault two");
    session.apply_snapshot(snap_two).expect("apply vault two");
    let key_two = session.cache_key();

    assert_eq!(key_one.index_generation, key_two.index_generation);
    assert_ne!(key_one, key_two);
    assert_eq!(key_two.vault_epoch, 2);

    let gamma = NotePath::parse("gamma.md").expect("note path");
    session.create_note(gamma).expect("create gamma");
    let key_after_create = session.cache_key();
    assert_ne!(key_after_create.index_generation, key_two.index_generation);
    assert_eq!(key_after_create.vault_epoch, key_two.vault_epoch);
}

#[test]
fn load_vault_discovers_plugins_into_snapshot_and_apply_plugin_catalog_updates_session() {
    let (directory, _) = fixture_vault();
    let theme_id = PluginId::new("theme.nord").expect("plugin id");
    let backend = Arc::new(CountingPluginBackend::new(
        theme_id.clone(),
        PluginToggle::Disable,
    ));
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();

    let mut session = Session::new(Arc::clone(&backend_dyn));
    assert_eq!(backend.discover_calls.load(Ordering::SeqCst), 1);
    let gen_before = session.cache_key().plugin_generation;

    // Background load_vault discovers plugins into the snapshot; apply_snapshot does not re-scan.
    let snapshot =
        load_vault(backend_dyn.as_ref(), directory.path().to_path_buf()).expect("load snapshot");
    assert_eq!(backend.discover_calls.load(Ordering::SeqCst), 2);
    assert_eq!(snapshot.plugins.plugins.len(), 1);
    assert_eq!(session.theme().name, "painit dark");

    session.apply_snapshot(snapshot).expect("apply snapshot");
    assert_eq!(backend.discover_calls.load(Ordering::SeqCst), 2);
    assert_eq!(session.plugins().plugins.len(), 1);
    let gen_after_snapshot = session.cache_key().plugin_generation;
    assert!(gen_after_snapshot > gen_before);

    // Async toggle + apply_plugin_catalog / finish_plugin_toggle updates catalog, generation, and theme.
    let roots = session.plugin_roots();
    let toggled = backend_dyn
        .toggle_plugin_and_discover(
            session.vault_root(),
            &theme_id,
            PluginToggle::Enable,
            &roots,
        )
        .expect("toggle theme plugin");
    assert_eq!(backend.discover_calls.load(Ordering::SeqCst), 3);

    session.finish_plugin_toggle(&theme_id, PluginToggle::Enable, toggled);
    assert_eq!(session.theme().name, "Nord");
    assert_eq!(session.status(), "Enabled plugin theme.nord");
    assert!(session.cache_key().plugin_generation > gen_after_snapshot);

    let gen_before_catalog = session.cache_key().plugin_generation;
    session.apply_plugin_catalog(PluginCatalog::default());
    assert_eq!(session.plugins(), &PluginCatalog::default());
    assert_eq!(session.theme().name, "painit dark");
    assert!(session.cache_key().plugin_generation > gen_before_catalog);
}

#[test]
fn load_vault_and_resync_register_and_reconcile_attachments() {
    let (directory, backend) = fixture_vault();
    fs::create_dir_all(directory.path().join("Boards")).expect("boards dir");
    fs::create_dir_all(directory.path().join("Views")).expect("views dir");
    fs::write(directory.path().join("Boards/ideas.canvas"), "{}").expect("canvas");
    fs::write(directory.path().join("Views/reading.base"), "views: []").expect("base");

    let mut session = open_session(&directory, &backend);
    let attachments: Vec<&str> = session.index().expect("index").attachments().collect();
    assert_eq!(
        attachments,
        vec!["Boards/ideas.canvas", "Views/reading.base"]
    );

    fs::remove_file(directory.path().join("Boards/ideas.canvas")).expect("remove canvas");
    fs::create_dir_all(directory.path().join("Assets")).expect("assets dir");
    fs::write(directory.path().join("Assets/diagram.png"), "png").expect("png");

    let resync_snapshot =
        load_vault(backend.as_ref(), directory.path().to_path_buf()).expect("resync load");
    session
        .apply_resync_snapshot(resync_snapshot)
        .expect("resync apply");

    let updated: Vec<&str> = session.index().expect("index").attachments().collect();
    assert_eq!(updated, vec!["Assets/diagram.png", "Views/reading.base"]);
}

#[derive(Debug)]
struct CountingCacheBackend {
    store: IndexCacheStore,
    read_calls: AtomicUsize,
    read_paths: Mutex<Vec<NotePath>>,
    save_calls: AtomicUsize,
    load_errors: AtomicUsize,
}

impl CountingCacheBackend {
    fn new(cache_dir: &Path) -> Self {
        Self {
            store: IndexCacheStore::new(cache_dir.to_path_buf()),
            read_calls: AtomicUsize::new(0),
            read_paths: Mutex::new(Vec::new()),
            save_calls: AtomicUsize::new(0),
            load_errors: AtomicUsize::new(0),
        }
    }

    fn reset_counts(&self) {
        self.read_calls.store(0, Ordering::SeqCst);
        self.read_paths.lock().expect("read_paths lock").clear();
        self.save_calls.store(0, Ordering::SeqCst);
        self.load_errors.store(0, Ordering::SeqCst);
    }

    fn read_paths(&self) -> Vec<NotePath> {
        self.read_paths.lock().expect("read_paths lock").clone()
    }
}

impl UiBackend for CountingCacheBackend {
    fn create_vault(&self, root: &Path) -> Result<(), BackendError> {
        TestBackend.create_vault(root)
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, BackendError> {
        TestBackend.scan_vault(root)
    }

    fn scan_vault_entries(&self, root: &Path) -> Result<VaultScan, BackendError> {
        TestBackend.scan_vault_entries(root)
    }

    fn scan_vault_fingerprints(&self, root: &Path) -> Result<VaultFingerprintScan, BackendError> {
        let vault = FsVault::new(root).map_err(|error| platform_error(&error))?;
        let scan = vault.scan_with_fingerprints().map_err(BackendError::from)?;
        Ok(VaultFingerprintScan {
            notes: scan.notes,
            attachments: scan.attachments,
            unread: scan.unread,
        })
    }

    fn load_index_cache(&self, root: &Path) -> Option<IndexCacheSnapshot> {
        self.store.load(root).unwrap_or_else(|_| {
            self.load_errors.fetch_add(1, Ordering::SeqCst);
            None
        })
    }

    fn save_index_cache(
        &self,
        root: &Path,
        snapshot: &IndexCacheSnapshot,
    ) -> Result<(), BackendError> {
        self.save_calls.fetch_add(1, Ordering::SeqCst);
        let needs_hydration = snapshot
            .notes
            .iter()
            .any(|entry| !entry.fingerprint.has_timestamp());
        if !needs_hydration {
            return self
                .store
                .save(root, snapshot)
                .map_err(|error| platform_error(&error));
        }
        let vault = FsVault::new(root).map_err(|error| platform_error(&error))?;
        let mut hydrated = snapshot.clone();
        for entry in &mut hydrated.notes {
            if !entry.fingerprint.has_timestamp()
                && let Ok(meta) = vault.metadata(&entry.path)
                && meta.digest == entry.digest
            {
                entry.fingerprint = FileFingerprint::from_system_time(meta.len, meta.modified);
            }
        }
        self.store
            .save(root, &hydrated)
            .map_err(|error| platform_error(&error))
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        self.read_calls.fetch_add(1, Ordering::SeqCst);
        self.read_paths
            .lock()
            .expect("read_paths lock")
            .push(path.clone());
        TestBackend.read_note(root, path)
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        TestBackend.write_note(root, path, content)
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), BackendError> {
        TestBackend.rename_note(root, from, to)
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), BackendError> {
        TestBackend.remove_note(root, path)
    }

    fn note_metadata(
        &self,
        root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        TestBackend.note_metadata(root, path)
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        TestBackend.plugin_roots(vault_root)
    }

    fn discover_plugins(&self, vault_root: Option<&Path>, roots: &[PathBuf]) -> PluginCatalog {
        TestBackend.discover_plugins(vault_root, roots)
    }

    fn set_plugin_enabled(
        &self,
        vault_root: Option<&Path>,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        TestBackend.set_plugin_enabled(vault_root, id, toggle)
    }

    fn run_plugin_command(
        &self,
        id: &PluginId,
        command: &painit_core::CommandId,
    ) -> Result<(), BackendError> {
        TestBackend.run_plugin_command(id, command)
    }

    fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, BackendError> {
        TestBackend.render_plugin_panel(id)
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError> {
        TestBackend.dispatch_plugin_event(id, event)
    }

    fn theme_for(&self, id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        TestBackend.theme_for(id)
    }
}

#[test]
fn persistent_index_cache_cold_warm_and_search_work_without_rereading_notes() {
    let (vault_dir, _) = fixture_vault();
    let cache_dir = TempDir::new().expect("cache dir");
    let backend = Arc::new(CountingCacheBackend::new(cache_dir.path()));
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let alpha = NoteId::new("alpha.md").expect("alpha id");

    let cold = load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("cold load");
    assert_eq!(
        cold.cache_stats,
        CacheLoadStats {
            stat_hits: 0,
            digest_hits: 0,
            parsed: 2,
            removed: 0,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 2);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 1);

    let mut cold_session = Session::new(Arc::clone(&backend_dyn));
    cold_session.apply_snapshot(cold).expect("apply cold");
    assert_eq!(cold_session.unloaded_note_paths(), Vec::new());
    let cold_hits = cold_session.search_full_text(&FullTextQuery::new("tag"));
    let cold_search = cold_session.search(&painit_core::SearchQuery::new("Back"));
    let cold_backlinks = cold_session.backlinks(&alpha);
    let cold_tags = cold_session.tags();
    assert_eq!(cold_hits.len(), 1);
    assert_eq!(cold_search.len(), 1);
    assert_eq!(cold_backlinks.len(), 2);
    assert_eq!(cold_tags.len(), 1);

    backend.reset_counts();
    let warm = load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("warm load");
    assert_eq!(
        warm.cache_stats,
        CacheLoadStats {
            stat_hits: 2,
            digest_hits: 0,
            parsed: 0,
            removed: 0,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 0);
    assert!(warm.index.generation() > 0);
    assert!(warm.index.notes().all(|note| note.content().is_none()));

    let mut warm_session = Session::new(Arc::clone(&backend_dyn));
    warm_session.apply_snapshot(warm).expect("apply warm");
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(warm_session.unloaded_note_paths().len(), 2);
    assert_eq!(warm_session.tags(), cold_tags);
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(warm_session.backlinks(&alpha), cold_backlinks);
    assert_eq!(
        warm_session.search_full_text(&FullTextQuery::new("tag")),
        cold_hits
    );
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("Back")),
        cold_search
    );
    backend.reset_counts();
    assert_eq!(
        warm_session.search_full_text(&FullTextQuery::new("tag")),
        cold_hits
    );
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("Back")),
        cold_search
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
}

fn mutate_reconcile_vault(root: &Path) {
    let alpha_file = fs::OpenOptions::new()
        .write(true)
        .open(root.join("alpha.md"))
        .expect("open alpha for mtime update");
    let past = SystemTime::now()
        .checked_sub(Duration::from_secs(3600))
        .expect("past timestamp");
    alpha_file.set_modified(past).expect("set modified time");
    drop(alpha_file);

    fs::write(
        root.join("beta.md"),
        "# Beta Updated\n\nNow links to [[keep]] and [[delta]].\n",
    )
    .expect("rewrite beta");
    fs::write(
        root.join("delta.md"),
        "# Delta\n\nFreshly created with #fresh.\n",
    )
    .expect("write delta");
    fs::remove_file(root.join("gamma.md")).expect("remove gamma");
}

#[test]
fn persistent_index_cache_reconciles_external_modify_add_delete_and_touch() {
    let (vault_dir, _) = fixture_vault();
    fs::write(
        vault_dir.path().join("keep.md"),
        "# Keep\n\nUnchanged note.\n",
    )
    .expect("write keep");
    fs::write(
        vault_dir.path().join("gamma.md"),
        "# Gamma\n\nWill be deleted externally.\n",
    )
    .expect("write gamma");

    let cache_dir = TempDir::new().expect("cache dir");
    let backend = Arc::new(CountingCacheBackend::new(cache_dir.path()));
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();

    let cold = load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("cold load");
    assert_eq!(cold.cache_stats.parsed, 4);
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 4);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 1);

    // Touch alpha without changing bytes -> digest hit; modify beta, add delta, remove gamma.
    mutate_reconcile_vault(vault_dir.path());

    backend.reset_counts();
    let reloaded =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("reload");
    assert_eq!(
        reloaded.cache_stats,
        CacheLoadStats {
            stat_hits: 1,
            digest_hits: 1,
            parsed: 2,
            removed: 1,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 3);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 1);

    let alpha = NoteId::new("alpha.md").expect("alpha id");
    let keep = NoteId::new("keep.md").expect("keep id");
    let delta = NoteId::new("delta.md").expect("delta id");
    let beta = NoteId::new("beta.md").expect("beta id");
    let gamma = NoteId::new("gamma.md").expect("gamma id");
    assert_eq!(
        reloaded.index.note(&beta).expect("beta").title(),
        "Beta Updated"
    );
    assert!(reloaded.index.contains(&delta));
    assert!(!reloaded.index.contains(&gamma));
    assert!(
        reloaded
            .index
            .note(&keep)
            .expect("keep")
            .content()
            .is_none()
    );
    for hydrated_id in [&alpha, &beta, &delta] {
        assert!(
            reloaded
                .index
                .note(hydrated_id)
                .expect("hydrated note")
                .content()
                .is_some()
        );
    }

    backend.reset_counts();
    let third =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("third load");
    assert_eq!(
        third.cache_stats,
        CacheLoadStats {
            stat_hits: 4,
            digest_hits: 0,
            parsed: 0,
            removed: 0,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 0);
    assert!(third.index.notes().all(|note| note.content().is_none()));
}

#[test]
fn persistent_index_cache_recovers_from_corrupt_cache_and_persists_live_saves() {
    let (vault_dir, _) = fixture_vault();
    let cache_dir = TempDir::new().expect("cache dir");
    let backend = Arc::new(CountingCacheBackend::new(cache_dir.path()));
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let alpha = NoteId::new("alpha.md").expect("alpha id");

    let _cold =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("cold load");
    let cache_file = backend.store.cache_path(vault_dir.path());
    fs::write(&cache_file, b"corrupt-index-cache-bytes").expect("corrupt cache file");

    backend.reset_counts();
    let recovered =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("recover load");
    assert_eq!(backend.load_errors.load(Ordering::SeqCst), 1);
    assert_eq!(recovered.cache_stats.parsed, 2);
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 2);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 1);

    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(recovered).expect("apply recovered");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    let edited = "# Alpha\n\nSaved inside session with #live.\n";
    session.set_note_content(&alpha, edited.to_owned());
    let outcome = session
        .save_note(&alpha, SaveMode::CheckConflict)
        .expect("save alpha");
    assert!(matches!(outcome, SaveOutcome::Saved(_)));

    let (root, _generation, snapshot) = session
        .index_cache_snapshot()
        .expect("session index cache snapshot");
    backend_dyn
        .save_index_cache(&root, &snapshot)
        .expect("flush live save to index cache");

    backend.reset_counts();
    let reopened =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("reopen");
    assert_eq!(backend.load_errors.load(Ordering::SeqCst), 0);
    assert_eq!(
        reopened.cache_stats,
        CacheLoadStats {
            stat_hits: 2,
            digest_hits: 0,
            parsed: 0,
            removed: 0,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 0);

    let reopened_alpha = reopened.index.note(&alpha).expect("alpha");
    assert!(reopened_alpha.content().is_none());
    assert_eq!(
        reopened_alpha.content_digest(),
        NoteContent::new(edited).digest()
    );
    assert!(reopened_alpha.tags().contains("live"));

    let mut reopened_session = Session::new(Arc::clone(&backend_dyn));
    reopened_session
        .apply_snapshot(reopened)
        .expect("apply reopened");
    assert_eq!(reopened_session.unloaded_note_paths().len(), 2);

    let _tab = reopened_session
        .open_note(alpha.clone())
        .expect("open alpha lazily");
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 1);
    assert_eq!(reopened_session.note_content(&alpha), Some(edited));
    assert_eq!(
        reopened_session
            .index()
            .expect("index")
            .note(&alpha)
            .expect("alpha")
            .content()
            .map(NoteContent::as_str),
        Some(edited)
    );
}

fn populate_lazy_hydration_vault(root: &Path) {
    VaultLayout::new(root)
        .expect("layout")
        .ensure_directories()
        .expect("metadata directories");
    fs::create_dir_all(root.join("folder")).expect("folder dir");
    fs::write(
        root.join("target.md"),
        "---\ntitle: Target Hub\naliases: [Hub]\ntags: [core]\n---\n# Target Hub\n\nCentral destination with unique_target_phrase.\n",
    )
    .expect("write target");
    fs::write(
        root.join("linker_one.md"),
        "# Linker One\n\nFirst link [[target]] and [[target#Target Hub|custom alias]].\n",
    )
    .expect("write linker_one");
    fs::write(
        root.join("folder/linker_two.md"),
        "# Linker Two\n\nSecond link [[Target Hub]] with #topic and needle_in_linker.\n",
    )
    .expect("write linker_two");
    fs::write(
        root.join("standalone.md"),
        "# Standalone Note\n\nUnlinked note with obsidian_search_needle and [[appendix]].\n",
    )
    .expect("write standalone");
    fs::write(
        root.join("appendix.md"),
        "# Appendix Note\n\nAnother unlinked note with #misc tag.\n",
    )
    .expect("write appendix");
}

fn warm_session_with_zero_reads(
    vault_root: &Path,
    backend: &Arc<CountingCacheBackend>,
    expected_notes: usize,
) -> Session {
    let backend_dyn: Arc<dyn UiBackend> = Arc::clone(backend) as Arc<dyn UiBackend>;
    backend.reset_counts();
    let warm = load_vault(backend_dyn.as_ref(), vault_root.to_path_buf()).expect("warm load");
    assert_eq!(
        warm.cache_stats,
        CacheLoadStats {
            stat_hits: expected_notes,
            digest_hits: 0,
            parsed: 0,
            removed: 0,
        }
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(backend.read_paths(), Vec::new());
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 0);
    assert!(warm.index.notes().all(|note| note.content().is_none()));

    let mut session = Session::new(backend_dyn);
    session.apply_snapshot(warm).expect("apply warm");
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(session.unloaded_note_paths().len(), expected_notes);
    session
}

struct ColdQueryBaselines {
    backlinks: Vec<painit_core::Backlink>,
    search_body: Vec<painit_core::SearchHit>,
    search_title: Vec<painit_core::SearchHit>,
    search_tagged: Vec<painit_core::SearchHit>,
    search_empty: Vec<painit_core::SearchHit>,
    full_text: Vec<painit_core::SearchResult>,
    tags: Vec<(String, usize)>,
}

fn capture_cold_baselines(
    vault_root: &Path,
    backend: &Arc<CountingCacheBackend>,
    target_id: &NoteId,
) -> ColdQueryBaselines {
    let backend_dyn: Arc<dyn UiBackend> = Arc::clone(backend) as Arc<dyn UiBackend>;
    let cold = load_vault(backend_dyn.as_ref(), vault_root.to_path_buf()).expect("cold load");
    assert_eq!(cold.cache_stats.parsed, 5);
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 5);
    assert_eq!(backend.save_calls.load(Ordering::SeqCst), 1);

    let mut cold_session = Session::new(backend_dyn);
    cold_session.apply_snapshot(cold).expect("apply cold");
    assert_eq!(cold_session.unloaded_note_paths(), Vec::new());

    let backlinks = cold_session.backlinks(target_id);
    assert_eq!(backlinks.len(), 3);
    assert!(
        backlinks
            .iter()
            .all(|backlink| !backlink.snippet.is_empty())
    );
    ColdQueryBaselines {
        backlinks,
        search_body: cold_session.search(&painit_core::SearchQuery::new("obsidian_search_needle")),
        search_title: cold_session.search(&painit_core::SearchQuery::new("Target Hub")),
        search_tagged: cold_session
            .search(&painit_core::SearchQuery::new("needle_in_linker").with_tag("topic")),
        search_empty: cold_session.search(&painit_core::SearchQuery::new("").with_tag("misc")),
        full_text: cold_session.search_full_text(&FullTextQuery::new("obsidian_search_needle")),
        tags: cold_session.tags(),
    }
}

#[test]
fn warm_cache_open_hydrates_lazily_on_open_backlinks_and_search() {
    let vault_dir = TempDir::new().expect("vault dir");
    populate_lazy_hydration_vault(vault_dir.path());
    let cache_dir = TempDir::new().expect("cache dir");
    let backend = Arc::new(CountingCacheBackend::new(cache_dir.path()));

    let target_path = NotePath::parse("target.md").expect("target path");
    let linker_one_path = NotePath::parse("linker_one.md").expect("linker_one path");
    let linker_two_path = NotePath::parse("folder/linker_two.md").expect("linker_two path");
    let standalone_path = NotePath::parse("standalone.md").expect("standalone path");
    let appendix_path = NotePath::parse("appendix.md").expect("appendix path");

    let target_id = NoteId::from_path(&target_path);
    let standalone_id = NoteId::from_path(&standalone_path);
    let appendix_id = NoteId::from_path(&appendix_path);

    let cold = capture_cold_baselines(vault_dir.path(), &backend, &target_id);

    // (a) Warm cache open executes 0 reads and leaves all 5 notes unloaded.
    let mut warm_session = warm_session_with_zero_reads(vault_dir.path(), &backend, 5);

    // (c) backlinks(&id) lazily reads ONLY the unloaded linking source notes.
    backend.reset_counts();
    assert_eq!(warm_session.backlinks(&target_id), cold.backlinks);
    let mut backlink_reads = backend.read_paths();
    backlink_reads.sort();
    assert_eq!(
        backlink_reads,
        vec![linker_two_path.clone(), linker_one_path.clone()]
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 2);

    backend.reset_counts();
    assert_eq!(warm_session.backlinks(&standalone_id), Vec::new());
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);

    // (b) open_note(&id) lazily reads 1 note from disk and hydrates it.
    backend.reset_counts();
    warm_session
        .open_note(appendix_id.clone())
        .expect("open appendix");
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.read_paths(), vec![appendix_path]);
    assert!(
        warm_session
            .index()
            .expect("index")
            .note(&appendix_id)
            .expect("appendix")
            .content()
            .is_some()
    );
    assert_eq!(warm_session.unloaded_note_paths().len(), 4);

    // (d) search(...) / full_text_index() match cold load identically after warm cache open.
    backend.reset_counts();
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("").with_tag("misc")),
        cold.search_empty
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);

    backend.reset_counts();
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("obsidian_search_needle")),
        cold.search_body
    );
    let mut search_reads = backend.read_paths();
    search_reads.sort();
    assert_eq!(
        search_reads,
        vec![
            linker_two_path,
            linker_one_path,
            standalone_path,
            target_path
        ]
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 4);

    backend.reset_counts();
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("Target Hub")),
        cold.search_title
    );
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("needle_in_linker").with_tag("topic")),
        cold.search_tagged
    );
    assert_eq!(
        warm_session.search_full_text(&FullTextQuery::new("obsidian_search_needle")),
        cold.full_text
    );
    assert_eq!(warm_session.tags(), cold.tags);
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn warm_cache_rename_lazily_rewrites_unloaded_linking_notes_like_cold_open() {
    let vault_dir = TempDir::new().expect("vault dir");
    populate_lazy_hydration_vault(vault_dir.path());
    let cache_dir = TempDir::new().expect("cache dir");
    let backend = Arc::new(CountingCacheBackend::new(cache_dir.path()));
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();

    let target_path = NotePath::parse("target.md").expect("target path");
    let linker_one_path = NotePath::parse("linker_one.md").expect("linker_one path");
    let linker_two_path = NotePath::parse("folder/linker_two.md").expect("linker_two path");
    let standalone_path = NotePath::parse("standalone.md").expect("standalone path");
    let appendix_path = NotePath::parse("appendix.md").expect("appendix path");
    let target_id = NoteId::from_path(&target_path);

    let _cold =
        load_vault(backend_dyn.as_ref(), vault_dir.path().to_path_buf()).expect("cold load");
    let mut warm_session = warm_session_with_zero_reads(vault_dir.path(), &backend, 5);

    let moved_path = NotePath::parse("archive/target_moved.md").expect("moved path");
    backend.reset_counts();
    let warm_moved_id = warm_session
        .rename_note(&target_id, moved_path.clone())
        .expect("warm rename");
    let mut rename_reads = backend.read_paths();
    rename_reads.sort();
    assert_eq!(
        rename_reads,
        vec![linker_two_path, linker_one_path, target_path]
    );
    assert_eq!(backend.read_calls.load(Ordering::SeqCst), 3);

    let mut remaining_unloaded = warm_session.unloaded_note_paths();
    remaining_unloaded.sort();
    assert_eq!(remaining_unloaded, vec![appendix_path, standalone_path]);

    let warm_linker_one = read(vault_dir.path(), "linker_one.md");
    assert!(warm_linker_one.contains("[[archive/target_moved]]"));
    assert!(warm_linker_one.contains("[[archive/target_moved#Target Hub|custom alias]]"));
    assert!(!warm_linker_one.contains("[[target]]"));

    let warm_linker_two = read(vault_dir.path(), "folder/linker_two.md");
    assert!(warm_linker_two.contains("[[archive/target_moved|Target Hub]]"));

    let cold_vault_dir = TempDir::new().expect("cold vault dir");
    populate_lazy_hydration_vault(cold_vault_dir.path());
    let cold_backend: Arc<dyn UiBackend> = Arc::new(TestBackend);
    let mut cold_session = open_session(&cold_vault_dir, &cold_backend);
    let cold_moved_id = cold_session
        .rename_note(&target_id, moved_path)
        .expect("cold rename");

    assert_eq!(warm_moved_id, cold_moved_id);
    for relative in [
        "archive/target_moved.md",
        "linker_one.md",
        "folder/linker_two.md",
        "standalone.md",
        "appendix.md",
    ] {
        assert_eq!(
            read(vault_dir.path(), relative),
            read(cold_vault_dir.path(), relative),
            "post-rename file mismatch for {relative}"
        );
    }
    assert_eq!(
        warm_session.backlinks(&warm_moved_id),
        cold_session.backlinks(&cold_moved_id)
    );
    assert_eq!(
        warm_session.search(&painit_core::SearchQuery::new("target_moved")),
        cold_session.search(&painit_core::SearchQuery::new("target_moved"))
    );
    assert_eq!(
        warm_session.search_full_text(&FullTextQuery::new("target_moved")),
        cold_session.search_full_text(&FullTextQuery::new("target_moved"))
    );
}

#[test]
fn vault_themes_and_snippets_apply_from_dot_painit() {
    let (directory, backend) = fixture_vault();
    let root = directory.path();
    fs::create_dir_all(root.join(".painit/themes/nord")).expect("theme directory");
    fs::write(
        root.join(".painit/themes/nord/theme.css"),
        ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }",
    )
    .expect("theme css");
    fs::write(
        root.join(".painit/themes/nord/manifest.json"),
        r#"{"name": "Nord"}"#,
    )
    .expect("theme manifest");
    fs::create_dir_all(root.join(".painit/snippets")).expect("snippets directory");
    fs::write(
        root.join(".painit/snippets/wide-tables.css"),
        ".theme-dark { --color-base-100: #eceff4; }",
    )
    .expect("snippet css");

    let mut session = open_session(&directory, &backend);
    assert_eq!(session.vault_themes().len(), 1);
    assert_eq!(session.vault_themes()[0].id, "nord");
    assert_eq!(session.vault_themes()[0].name, "Nord");
    assert_eq!(session.css_snippets(), ["wide-tables".to_owned()]);

    let mut appearance = session
        .vault_settings()
        .expect("open vault settings")
        .appearance
        .clone();
    appearance.css_theme = Some("nord".to_owned());
    appearance.enabled_css_snippets = Some(vec!["wide-tables".to_owned()]);
    session
        .update_appearance(appearance)
        .expect("save appearance");

    let theme = painit_ui::Theme::from_definition(session.theme());
    assert_eq!(
        theme.background,
        painit_ui::theme::parse_color("#2E3440").expect("hex")
    );
    assert_eq!(
        theme.accent,
        painit_ui::theme::parse_color("#88C0D0").expect("hex")
    );
    assert_eq!(
        theme.foreground,
        painit_ui::theme::parse_color("#ECEFF4").expect("hex")
    );
    let saved = read(root, ".painit/appearance.json");
    assert!(saved.contains("\"cssTheme\": \"nord\""), "{saved}");
    assert!(saved.contains("\"wide-tables\""), "{saved}");
}
