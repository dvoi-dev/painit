//! End-to-end session tests for the Phase 3 desktop composition layer.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "integration tests fail loudly when fixtures or assertions are invalid"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use dvoix_core::VaultStorage as _;
use dvoix_core::{
    ContentDigest, NoteContent, NoteFileMetadata, NoteId, NotePath, PluginId, UiEvent, UiPanel,
    VaultChange,
};
use dvoix_platform::FsVault;
use dvoix_ui::backend::{ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend};
use dvoix_ui::session::{ConflictResolution, SaveMode, SaveOutcome, Session, load_vault};
use tempfile::TempDir;

#[derive(Debug)]
struct TestBackend;

impl UiBackend for TestBackend {
    fn create_vault(&self, root: &Path) -> Result<(), String> {
        fs::create_dir_all(root).map_err(|error| error.to_string())?;
        fs::create_dir_all(root.join(".dvoix")).map_err(|error| error.to_string())
    }

    fn scan_vault(&self, root: &Path) -> Result<Vec<NotePath>, String> {
        let vault = FsVault::new(root).map_err(|error| error.to_string())?;
        dvoix_core::VaultScanner::scan(&vault).map_err(|error| error.to_string())
    }

    fn read_note(&self, root: &Path, path: &NotePath) -> Result<NoteContent, String> {
        FsVault::new(root)
            .map_err(|error| error.to_string())?
            .read(path)
            .map_err(|error| error.to_string())
    }

    fn write_note(
        &self,
        root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, String> {
        FsVault::new(root)
            .map_err(|error| error.to_string())?
            .write_atomically(path, content)
            .map_err(|error| error.to_string())
    }

    fn rename_note(&self, root: &Path, from: &NotePath, to: &NotePath) -> Result<(), String> {
        FsVault::new(root)
            .map_err(|error| error.to_string())?
            .rename(from, to)
            .map_err(|error| error.to_string())
    }

    fn remove_note(&self, root: &Path, path: &NotePath) -> Result<(), String> {
        FsVault::new(root)
            .map_err(|error| error.to_string())?
            .remove(path)
            .map_err(|error| error.to_string())
    }

    fn note_metadata(&self, root: &Path, path: &NotePath) -> Result<NoteFileMetadata, String> {
        FsVault::new(root)
            .map_err(|error| error.to_string())?
            .metadata(path)
            .map_err(|error| error.to_string())
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, String> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, vault_root: Option<&Path>) -> Vec<PathBuf> {
        vault_root
            .map(|root| vec![root.join(".dvoix").join("plugins")])
            .unwrap_or_default()
    }

    fn discover_plugins(&self, _roots: &[PathBuf]) -> PluginCatalog {
        PluginCatalog::default()
    }

    fn set_plugin_enabled(&self, _id: &PluginId, _toggle: PluginToggle) -> Result<(), String> {
        Err("plugins are not available in this test backend".to_owned())
    }

    fn run_plugin_command(
        &self,
        _id: &PluginId,
        _command: &dvoix_core::CommandId,
    ) -> Result<(), String> {
        Err("plugins are not available in this test backend".to_owned())
    }

    fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, String> {
        Err("plugins are not available in this test backend".to_owned())
    }

    fn dispatch_plugin_event(&self, _id: &PluginId, _event: &UiEvent) -> Result<(), String> {
        Err("plugins are not available in this test backend".to_owned())
    }

    fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, String> {
        Err("plugins are not available in this test backend".to_owned())
    }
}

#[derive(Debug)]
struct NoopFeed;

impl ChangeFeed for NoopFeed {
    fn drain(&self) -> Result<Vec<VaultChange>, String> {
        Ok(Vec::new())
    }
}

fn fixture_vault() -> (TempDir, Arc<dyn UiBackend>) {
    let directory = TempDir::new().expect("temporary vault");
    fs::create_dir_all(directory.path().join(".dvoix")).expect("metadata directory");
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
        session.search(&dvoix_core::SearchQuery::new("tag")).len(),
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
    assert!(matches!(outcome, SaveOutcome::Conflict { .. }));

    session
        .resolve_conflict(&alpha, ConflictResolution::SaveCopy)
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
        .resolve_conflict(&alpha, ConflictResolution::KeepLocal)
        .expect("keep local version");
    assert_eq!(read(directory.path(), "alpha.md"), "local wins\n");
}
