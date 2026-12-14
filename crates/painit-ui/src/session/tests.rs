use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use painit_core::{
    CacheLoadStats, CommandId, ContentDigest, Document, Note, NoteContent, NoteFileMetadata,
    NoteId, NotePath, PluginId, UiEvent, UiPanel, Vault, VaultChangeBatch, VaultId, VaultIndex,
};

use super::{Session, SessionError, VaultSnapshot};
use crate::backend::{
    BackendError, ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend,
    VaultSettings,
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
    fn delete_folder(&self, _root: &Path, path: &str) -> Result<(), BackendError> {
        self.deleted_folders.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    fn rename_folder(&self, _root: &Path, from: &str, to: &str) -> Result<(), BackendError> {
        self.renamed_folders
            .lock()
            .unwrap()
            .push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    fn create_vault(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    fn scan_vault(&self, _root: &Path) -> Result<Vec<NotePath>, BackendError> {
        Ok(Vec::new())
    }

    fn read_note(&self, _root: &Path, _path: &NotePath) -> Result<NoteContent, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
    }

    fn write_note(
        &self,
        _root: &Path,
        _path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        Ok(content.digest())
    }

    fn rename_note(
        &self,
        _root: &Path,
        _from: &NotePath,
        _to: &NotePath,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    fn remove_note(&self, _root: &Path, _path: &NotePath) -> Result<(), BackendError> {
        Ok(())
    }

    fn note_metadata(
        &self,
        _root: &Path,
        _path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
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

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, _vault_root: Option<&Path>) -> Vec<PathBuf> {
        Vec::new()
    }

    fn discover_plugins(&self, _roots: &[PathBuf]) -> PluginCatalog {
        PluginCatalog::default()
    }

    fn set_plugin_enabled(
        &self,
        _id: &PluginId,
        _toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
    }

    fn run_plugin_command(&self, _id: &PluginId, _command: &CommandId) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
    }

    fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
    }

    fn dispatch_plugin_event(&self, _id: &PluginId, _event: &UiEvent) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
    }

    fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "the mock backend does not implement this operation".to_owned(),
        })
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
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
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
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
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
