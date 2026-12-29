#![allow(
    clippy::assert_is_empty,
    clippy::indexing_slicing,
    clippy::redundant_closure_for_method_calls,
    reason = "tests index fixed fixtures and assert on small collections"
)]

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
    BackendError, ChangeFeed, ObsidianPluginManifest, PluginCatalog, PluginToggle, ThemeDefinition,
    UiBackend, VaultSettings,
};

#[derive(Debug, Default)]
struct MockBackend {
    deleted_folders: Mutex<Vec<String>>,
    created_folders: Mutex<Vec<String>>,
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
    fn create_folder(&self, _root: &Path, path: &str) -> Result<(), BackendError> {
        self.created_folders.lock().unwrap().push(path.to_owned());
        Ok(())
    }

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
            obsidian_plugins: Vec::new(),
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
    assert_eq!(backend.deleted_folders.lock().unwrap().len(), 0);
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
            obsidian_plugins: Vec::new(),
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
fn a_snapshot_carries_obsidian_plugin_manifests_into_the_session() {
    let backend = Arc::new(MockBackend::default());
    let mut session = Session::new(backend);
    let manifest = ObsidianPluginManifest {
        folder: "dataview".to_owned(),
        id: "dataview".to_owned(),
        name: "Dataview".to_owned(),
        version: "0.5.67".to_owned(),
        min_app_version: Some("0.13.11".to_owned()),
        description: Some("Complex data views".to_owned()),
        author: Some("Michael Brenan".to_owned()),
        author_url: None,
        is_desktop_only: true,
    };
    let vault = Vault::new(
        VaultId::new("vault:test").unwrap(),
        PathBuf::from("/mock-vault"),
    )
    .unwrap();
    session
        .apply_snapshot(VaultSnapshot {
            vault,
            index: VaultIndex::new(),
            plugins: PluginCatalog::default(),
            obsidian_plugins: vec![manifest.clone()],
            settings: VaultSettings::default(),
            diagnostics: Vec::new(),
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
        })
        .unwrap();
    assert_eq!(session.obsidian_plugins(), std::slice::from_ref(&manifest));
}

#[test]
fn rename_folder_rejects_dirty_and_invalid_targets() {
    let (backend, mut session, alpha, _beta, _other) = setup_folder_session();

    assert!(session.set_note_content(&alpha, "unsaved edit".to_owned()));
    assert!(matches!(
        session.rename_folder("projects", "archive"),
        Err(SessionError::DirtyRename(ref id)) if id == &alpha
    ));
    assert_eq!(backend.renamed_folders.lock().unwrap().len(), 0);

    session.discard_draft(&alpha);
    assert!(matches!(
        session.rename_folder("projects", "projects/sub"),
        Err(SessionError::Backend(_))
    ));
    assert!(matches!(
        session.rename_folder("projects", "projects"),
        Err(SessionError::Backend(_))
    ));
    for bad in ["archive?", "bad:name", "trailing ", "back\\slash"] {
        assert!(
            matches!(
                session.rename_folder("projects", bad),
                Err(SessionError::Vault(_))
            ),
            "{bad:?} must be rejected"
        );
    }
    assert_eq!(backend.renamed_folders.lock().unwrap().len(), 0);
}

#[test]
fn create_folder_rejects_obsidian_forbidden_names() {
    let (backend, mut session, _alpha, _beta, _other) = setup_folder_session();
    for bad in ["bad?", "bad:name", "bad\\name", "trailing.", "CON"] {
        assert!(
            matches!(session.create_folder(bad), Err(SessionError::Vault(_))),
            "{bad:?} must be rejected"
        );
    }
    assert_eq!(backend.created_folders.lock().unwrap().len(), 0);
    session.create_folder("Untitled 1").expect("valid folder");
    assert_eq!(
        *backend.created_folders.lock().unwrap(),
        vec!["Untitled 1".to_owned()]
    );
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

#[derive(Debug, Default)]
struct MemoryVaultBackend {
    notes: Mutex<BTreeMap<NotePath, (String, painit_core::FileFingerprint)>>,
    attachments: Mutex<BTreeMap<String, String>>,
    attachment_times: Mutex<BTreeMap<String, (u64, u64)>>,
    cache: Mutex<Option<painit_core::IndexCacheSnapshot>>,
    read_calls: Mutex<Vec<NotePath>>,
}

impl MemoryVaultBackend {
    fn insert(&self, raw_path: &str, body: &str, mtime_secs: i64) {
        let path = NotePath::parse(raw_path).unwrap();
        let len = u64::try_from(body.len()).unwrap();
        let fp = painit_core::FileFingerprint {
            len,
            modified_secs: Some(mtime_secs),
            modified_nanos: Some(0),
        };
        self.notes
            .lock()
            .unwrap()
            .insert(path, (body.to_owned(), fp));
    }

    fn take_read_calls(&self) -> Vec<NotePath> {
        std::mem::take(&mut *self.read_calls.lock().unwrap())
    }

    fn insert_attachment(&self, path: &str, body: &str) {
        self.attachments
            .lock()
            .unwrap()
            .insert(path.to_owned(), body.to_owned());
        let mut times = self.attachment_times.lock().unwrap();
        let next = times.get(path).map_or(1, |(modified, _)| modified + 1);
        times.insert(path.to_owned(), (next, next));
    }
}

impl UiBackend for MemoryVaultBackend {
    fn create_vault(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    fn rename_folder(&self, _root: &Path, from: &str, to: &str) -> Result<(), BackendError> {
        let from_prefix = format!("{}/", from.trim_matches('/'));
        let to_prefix = format!("{}/", to.trim_matches('/'));
        let mut notes = self.notes.lock().unwrap();
        let moved: Vec<_> = notes
            .keys()
            .filter(|path| path.as_str().starts_with(&from_prefix))
            .cloned()
            .collect();
        for old_path in moved {
            if let Some(entry) = notes.remove(&old_path) {
                let rest = old_path.as_str().strip_prefix(&from_prefix).unwrap();
                let next_path = NotePath::parse(&format!("{to_prefix}{rest}")).unwrap();
                notes.insert(next_path, entry);
            }
        }
        drop(notes);
        Ok(())
    }

    fn scan_vault(&self, _root: &Path) -> Result<Vec<NotePath>, BackendError> {
        Ok(self.notes.lock().unwrap().keys().cloned().collect())
    }

    fn scan_vault_entries(&self, root: &Path) -> Result<crate::backend::VaultScan, BackendError> {
        Ok(crate::backend::VaultScan {
            notes: self.scan_vault(root)?,
            attachments: self.attachments.lock().unwrap().keys().cloned().collect(),
        })
    }

    fn scan_vault_fingerprints(
        &self,
        _root: &Path,
    ) -> Result<crate::backend::VaultFingerprintScan, BackendError> {
        let notes = self
            .notes
            .lock()
            .unwrap()
            .iter()
            .map(|(path, (_, fp))| painit_core::ScannedNote {
                path: path.clone(),
                fingerprint: Some(*fp),
            })
            .collect();
        Ok(crate::backend::VaultFingerprintScan {
            notes,
            attachments: self.attachments.lock().unwrap().keys().cloned().collect(),
            unread: Vec::new(),
        })
    }

    fn load_index_cache(&self, _root: &Path) -> Option<painit_core::IndexCacheSnapshot> {
        self.cache.lock().unwrap().clone()
    }

    fn save_index_cache(
        &self,
        _root: &Path,
        snapshot: &painit_core::IndexCacheSnapshot,
    ) -> Result<(), BackendError> {
        *self.cache.lock().unwrap() = Some(snapshot.clone());
        Ok(())
    }

    fn read_note(&self, _root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        self.read_calls.lock().unwrap().push(path.clone());
        self.notes
            .lock()
            .unwrap()
            .get(path)
            .map(|(body, _)| NoteContent::new(body.clone()))
            .ok_or_else(|| BackendError::NotFound {
                path: path.to_path_buf(),
            })
    }

    fn read_attachment_text(
        &self,
        _root: &Path,
        path: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(self.attachments.lock().unwrap().get(path).cloned())
    }

    fn file_times(&self, _root: &Path, path: &str) -> Option<(u64, u64)> {
        self.attachment_times.lock().unwrap().get(path).copied()
    }

    fn write_note(
        &self,
        _root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        let len = u64::try_from(content.as_str().len()).unwrap();
        let fp = painit_core::FileFingerprint {
            len,
            modified_secs: Some(9_000),
            modified_nanos: Some(0),
        };
        self.notes
            .lock()
            .unwrap()
            .insert(path.clone(), (content.as_str().to_owned(), fp));
        Ok(content.digest())
    }

    fn rename_note(
        &self,
        _root: &Path,
        from: &NotePath,
        to: &NotePath,
    ) -> Result<(), BackendError> {
        let mut notes = self.notes.lock().unwrap();
        let entry = notes.remove(from).ok_or_else(|| BackendError::NotFound {
            path: from.to_path_buf(),
        })?;
        notes.insert(to.clone(), entry);
        drop(notes);
        Ok(())
    }

    fn remove_note(&self, _root: &Path, path: &NotePath) -> Result<(), BackendError> {
        let _ = self.notes.lock().unwrap().remove(path);
        Ok(())
    }

    fn note_metadata(
        &self,
        _root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        Ok(self.notes.lock().unwrap().get(path).map(|(body, _)| {
            let content = NoteContent::new(body.clone());
            NoteFileMetadata {
                digest: content.digest(),
                len: u64::try_from(body.len()).unwrap(),
                modified: None,
            }
        }))
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        Ok(Arc::new(NoopFeed))
    }

    fn plugin_roots(&self, _vault_root: Option<&Path>) -> Vec<PathBuf> {
        Vec::new()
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
            message: "unused".to_owned(),
        })
    }

    fn run_plugin_command(&self, _id: &PluginId, _command: &CommandId) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "unused".to_owned(),
        })
    }

    fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "unused".to_owned(),
        })
    }

    fn dispatch_plugin_event(&self, _id: &PluginId, _event: &UiEvent) -> Result<(), BackendError> {
        Err(BackendError::InvalidRequest {
            message: "unused".to_owned(),
        })
    }

    fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        Err(BackendError::InvalidRequest {
            message: "unused".to_owned(),
        })
    }
}

#[test]
fn warm_cache_load_stays_unloaded_and_hydrates_lazily_on_open_and_query() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n\nAlpha body.\n", 10);
    backend.insert("beta.md", "# Beta\n\nLinks to [[alpha]] with #rust.\n", 20);
    backend.insert("gamma.md", "# Gamma\n\nUnique haystack needle.\n", 30);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let cold_snap = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    assert_eq!(cold_snap.cache_stats.parsed, 3);
    assert_eq!(backend.take_read_calls().len(), 3);
    let mut cold_session = Session::new(Arc::clone(&backend_dyn));
    cold_session.apply_snapshot(cold_snap).unwrap();
    let cold_hits = cold_session.search(&painit_core::SearchQuery::new("haystack"));
    let cold_ft = cold_session.search_full_text(&painit_core::FullTextQuery::new("haystack"));

    let warm_snap = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    assert_eq!(warm_snap.cache_stats.stat_hits, 3);
    assert_eq!(backend.take_read_calls(), Vec::new());

    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm_snap).unwrap();
    assert_eq!(session.unloaded_note_paths().len(), 3);

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta_path = NotePath::parse("beta.md").unwrap();
    let gamma = NoteId::new("gamma.md").unwrap();

    // Querying backlinks only reads the linking note (`beta.md`).
    let backlinks = session.backlinks(&alpha);
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backend.take_read_calls(), vec![beta_path]);

    // Opening alpha lazily reads only alpha.
    session.open_note(alpha.clone()).unwrap();
    assert_eq!(
        backend.take_read_calls(),
        vec![NotePath::parse("alpha.md").unwrap()]
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_some()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&gamma)
            .unwrap()
            .content()
            .is_none()
    );

    // Search and full-text search on a warm vault match cold load identically.
    assert_eq!(
        session.search(&painit_core::SearchQuery::new("haystack")),
        cold_hits
    );
    assert_eq!(
        session.search_full_text(&painit_core::FullTextQuery::new("haystack")),
        cold_ft
    );

    session.ensure_all_bodies_loaded();
    assert_eq!(session.unloaded_note_paths(), Vec::new());
}

#[test]
fn vault_replace_writes_drafts_reads_indexed_notes_and_skips_clean_ones() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n\nneedle and NEEDLE\n", 10);
    backend.insert("beta.md", "# Beta\n\nno match\n", 20);
    backend.insert("gamma.md", "# Gamma\n\nneedle on disk\n", 30);
    backend.insert("delta.md", "# Delta\n\nuntouched\n", 40);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");
    let snapshot = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    session.set_note_content(&alpha, "# Alpha\n\nneedle in draft\n".to_owned());

    let report = session
        .replace_in_vault("needle", "pin", painit_core::CaseSensitivity::Insensitive)
        .unwrap();
    assert_eq!(report.files_changed, 2);
    assert_eq!(report.changes, 2);
    assert_eq!(report.failures, Vec::<String>::new());
    assert!(report.changed.contains(&alpha));
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\npin in draft\n")
    );
    let notes = backend.notes.lock().unwrap();
    let alpha_body = notes
        .get(&NotePath::parse("alpha.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(alpha_body, Some("# Alpha\n\npin in draft\n"));
    let gamma_body = notes
        .get(&NotePath::parse("gamma.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(gamma_body, Some("# Gamma\n\npin on disk\n"));
    let delta_body = notes
        .get(&NotePath::parse("delta.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(delta_body, Some("# Delta\n\nuntouched\n"));
    drop(notes);

    let empty = session
        .replace_in_vault("", "x", painit_core::CaseSensitivity::Sensitive)
        .unwrap();
    assert_eq!(empty, super::VaultEditReport::default());
}

#[test]
fn hydrate_loaded_bodies_skips_hydrated_and_mismatched_digests() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n", 20);
    backend.insert("gamma.md", "# Gamma\n", 30);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    let gamma = NoteId::new("gamma.md").unwrap();
    session.open_note(alpha).unwrap();

    let hydrated = session.hydrate_loaded_bodies(vec![
        (
            NotePath::parse("alpha.md").unwrap(),
            NoteContent::new("# Alpha\n"),
        ),
        (
            NotePath::parse("beta.md").unwrap(),
            NoteContent::new("# Stale Beta\n"),
        ),
        (
            NotePath::parse("gamma.md").unwrap(),
            NoteContent::new("# Gamma\n"),
        ),
    ]);
    assert_eq!(hydrated, 1);
    assert!(
        session
            .index()
            .unwrap()
            .note(&beta)
            .unwrap()
            .content()
            .is_none()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&gamma)
            .unwrap()
            .content()
            .is_some()
    );
}

#[test]
fn rename_note_and_rename_folder_hydrate_unloaded_notes_and_detect_conflicts() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("projects/alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n\nSee [[alpha]].\n", 20);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("projects/alpha.md").unwrap();
    let beta_path = NotePath::parse("beta.md").unwrap();
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_none()
    );

    // External edit on unloaded beta blocks rename with a conflict.
    backend.insert("beta.md", "# Beta\n\nEdited externally [[alpha]].\n", 25);
    let conflict = session.rename_note(&alpha, NotePath::parse("projects/gamma.md").unwrap());
    assert!(matches!(conflict, Err(SessionError::Conflict(_))));

    // Reset beta to cached content and rename alpha -> projects/gamma.md.
    backend.insert("beta.md", "# Beta\n\nSee [[alpha]].\n", 20);
    let renamed = session
        .rename_note(&alpha, NotePath::parse("projects/gamma.md").unwrap())
        .unwrap();
    assert_eq!(renamed.as_str(), "projects/gamma.md");
    let rewritten_beta = backend.read_note(&root, &beta_path).unwrap();
    assert!(rewritten_beta.as_str().contains("[[projects/gamma]]"));

    // Rename folder with another unloaded note inside.
    let warm_again = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut folder_session = Session::new(Arc::clone(&backend_dyn));
    folder_session.apply_snapshot(warm_again).unwrap();
    let moved = folder_session.rename_folder("projects", "archive").unwrap();
    assert_eq!(moved, 1);
    assert!(
        folder_session
            .index()
            .unwrap()
            .contains(&NoteId::new("archive/gamma.md").unwrap())
    );
}

#[test]
fn apply_resync_snapshot_preserves_hydrated_content_on_stat_hit() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n", 20);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    let _ = backend.take_read_calls();

    let resync_snap = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    assert_eq!(resync_snap.cache_stats.stat_hits, 2);
    assert!(resync_snap.index.note(&alpha).unwrap().content().is_none());

    let _update = session.apply_resync_snapshot(resync_snap).unwrap();
    assert_eq!(backend.take_read_calls(), Vec::new());
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_some()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&beta)
            .unwrap()
            .content()
            .is_none()
    );
}

#[test]
fn compute_vault_diagnostics_reports_health_issues_from_the_backend() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "alpha.md",
        "---\ntitle: [broken\n---\n\nSee [[missing]].\n",
        1,
    );
    backend.insert("beta.md", "# Beta\n", 2);
    let root = PathBuf::from("/memory-vault");

    let health =
        super::compute_vault_diagnostics(backend.as_ref(), &root).expect("diagnostics scan");
    assert_eq!(health.count(painit_core::DiagnosticKind::BrokenLink), 1);
    assert_eq!(health.count(painit_core::DiagnosticKind::OrphanNote), 2);
    assert_eq!(
        health.count(painit_core::DiagnosticKind::InvalidFrontmatter),
        1
    );
}

#[test]
fn compute_vault_diagnostics_uses_canvas_and_base_attachment_references() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "index.md",
        "[Board](Board.canvas) and [Table](Table.base)\n",
        1,
    );
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"type":"file","file":"assets/pic.png"}]}"#,
    );
    backend.insert_attachment(
        "Table.base",
        "filters:\n  and:\n    - 'file.path == \"assets/report.pdf\"'\n",
    );
    backend.insert_attachment("assets/pic.png", "binary");
    backend.insert_attachment("assets/report.pdf", "binary");
    backend.insert_attachment("assets/unused.png", "binary");
    let root = PathBuf::from("/memory-vault");

    let health =
        super::compute_vault_diagnostics(backend.as_ref(), &root).expect("diagnostics scan");
    assert_eq!(
        health.count(painit_core::DiagnosticKind::UnusedAttachment),
        1
    );
    assert_eq!(
        health
            .issues()
            .iter()
            .find(|issue| issue.kind == painit_core::DiagnosticKind::UnusedAttachment)
            .map(|issue| issue.path.as_str()),
        Some("assets/unused.png")
    );
}

#[test]
fn closing_a_tab_can_keep_the_shared_draft_for_another_window() {
    use super::DraftRetention;
    use super::test_support::session_with;

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let tab = session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    session.close_tab_with(tab, DraftRetention::Keep).unwrap();
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\nEdited\n"),
        "a window still showing the note keeps its draft"
    );
    assert!(session.is_dirty(&alpha));

    let reopened = session.open_note(alpha.clone()).unwrap();
    session
        .close_tab_with(reopened, DraftRetention::DropIfUnused)
        .unwrap();
    assert!(session.note_content(&alpha).is_none());
}

#[test]
fn opening_in_the_active_tab_replaces_the_note_and_keeps_its_draft() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(
        &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    let tab = session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    let beta_tab = session.open_note_in_active_tab(beta.clone()).unwrap();
    assert_eq!(beta_tab, tab);
    assert_eq!(session.workspace().tab_count(), 1);
    assert_eq!(session.active_note(), Some(&beta));
    assert!(!session.workspace().tab(tab).unwrap().is_dirty());
    assert!(
        session.is_dirty(&alpha),
        "the replaced note keeps its unsaved draft"
    );

    let reopened = session.open_note_in_active_tab(alpha.clone()).unwrap();
    assert_eq!(reopened, tab);
    assert_eq!(session.active_note(), Some(&alpha));
    assert_eq!(session.note_content(&alpha), Some("# Alpha\n\nEdited\n"));
    assert!(
        session.workspace().tab(tab).unwrap().is_dirty(),
        "reopening the replaced note restores its dirty tab marker"
    );
}

#[test]
fn forgetting_a_draft_removes_the_draft_and_conflict_tracking() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    session.forget_draft(&alpha);
    assert!(session.note_content(&alpha).is_none());
    assert!(!session.is_dirty(&alpha));
    assert!(matches!(
        session.save_note(&alpha, super::SaveMode::CheckConflict),
        Err(SessionError::NoteNotOpen(_))
    ));
}

#[test]
fn quick_switch_orders_requested_open_notes_first_for_an_empty_query() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(
        &[
            ("alpha.md", "# Alpha\n"),
            ("beta.md", "# Beta\n"),
            ("gamma.md", "# Gamma\n"),
        ],
        VaultSettings::default(),
    );
    let gamma = NoteId::new("gamma.md").unwrap();
    session.open_note(NoteId::new("alpha.md").unwrap()).unwrap();

    let rows = session.quick_switch_items_with_open(&[gamma], "", 5);
    assert_eq!(rows.first().map(|row| row.path.as_str()), Some("gamma.md"));
}

#[test]
fn quick_switch_lists_unresolved_link_targets_deduped_for_non_empty_queries() {
    use super::test_support::session_with;
    use painit_core::SwitcherKind;

    let (_, session) = session_with(
        &[
            (
                "alpha.md",
                "# Alpha\n\n[[Missing Target]] [[missing target]] [[Alpha]]\n",
            ),
            (
                "other.md",
                "[[missing target]] [[missing target.md]] [[Another Missing]]\n",
            ),
            ("gamma.md", "[[Missing.md]]\n"),
        ],
        VaultSettings::default(),
    );

    let rows = session.quick_switch_items("missing", 10);
    let unresolved: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == SwitcherKind::Unresolved)
        .collect();
    let mut paths: Vec<&str> = unresolved.iter().map(|row| row.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["Another Missing", "Missing Target", "Missing.md"]);
    assert!(unresolved.iter().all(|row| !row.downranked));
    assert!(
        !rows.iter().any(|row| row.path == "missing target"),
        "case variants are deduped"
    );
    let missing = rows
        .iter()
        .find(|row| row.path == "Missing Target")
        .expect("unresolved row");
    assert_eq!(missing.label, "Missing Target");
    assert!(!missing.ranges.is_empty(), "fuzzy highlight ranges kept");

    let empty = session.quick_switch_items("", 10);
    assert!(
        empty.iter().all(|row| row.kind != SwitcherKind::Unresolved),
        "an empty query must not flood with unresolved targets"
    );
    assert_eq!(empty.first().map(|row| row.path.as_str()), Some("alpha.md"));

    let resolved = session.quick_switch_items("alpha", 10);
    assert!(
        resolved
            .iter()
            .all(|row| row.kind != SwitcherKind::Unresolved),
        "resolved targets are not unresolved rows"
    );
    assert!(
        resolved
            .iter()
            .any(|row| row.kind == SwitcherKind::File && row.path == "alpha.md")
    );
    assert_eq!(
        session.quick_switch("missing", 10),
        [] as [painit_core::NoteId; 0]
    );
}

#[test]
fn quick_switch_keeps_excluded_files_last_with_unresolved_targets() {
    use super::test_support::session_with;
    use painit_core::SwitcherKind;

    let mut settings = VaultSettings::default();
    settings.app.set_ignore_filters(vec!["Archive/".to_owned()]);
    let (_, session) = session_with(
        &[
            ("Topic.md", "[[Hidden Topic]]\n"),
            ("Beta.md", "# Beta\n"),
            ("Archive/b.md", "# Archive\n"),
        ],
        settings,
    );

    let rows = session.quick_switch_items("b", 10);
    assert_eq!(rows.first().map(|row| row.path.as_str()), Some("Beta.md"));
    let excluded = rows.last().expect("excluded row");
    assert_eq!(excluded.path, "Archive/b.md");

    let rows = session.quick_switch_items("hidden", 10);
    assert!(rows.iter().any(|row| {
        row.kind == SwitcherKind::Unresolved && row.path == "Hidden Topic" && !row.downranked
    }));
}

#[test]
fn quick_switch_respects_switcher_options() {
    use super::test_support::{add_attachment, session_with};
    use painit_core::SwitcherKind;
    use painit_core::settings::SwitcherConfig;

    let settings = VaultSettings {
        switcher: Some(SwitcherConfig {
            show_existing_only: Some(true),
            show_attachments: Some(false),
            show_all_file_types: Some(false),
            ..SwitcherConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (_, mut session) = session_with(&[("alpha.md", "[[Missing Target]]\n")], settings);
    add_attachment(&mut session, "Board.canvas");
    add_attachment(&mut session, "data.zip");

    let rows = session.quick_switch_items("missing", 10);
    assert!(rows.iter().all(|row| row.kind != SwitcherKind::Unresolved));
    let rows = session.quick_switch_items("board", 10);
    assert!(!rows.iter().any(|row| row.path == "Board.canvas"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_attachments = Some(true);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("board", 10);
    assert!(
        rows.iter()
            .any(|row| { row.kind == SwitcherKind::File && row.path == "Board.canvas" })
    );
    let rows = session.quick_switch_items("data", 10);
    assert!(!rows.iter().any(|row| row.path == "data.zip"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_all_file_types = Some(true);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("data", 10);
    assert!(rows.iter().any(|row| row.path == "data.zip"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_existing_only = Some(false);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("missing", 10);
    assert!(rows.iter().any(|row| row.kind == SwitcherKind::Unresolved));
}

#[test]
fn quick_switch_shows_common_attachments_without_switcher_file() {
    use super::test_support::{add_attachment, session_with};

    let (_, mut session) = session_with(&[("alpha.md", "alpha\n")], VaultSettings::default());
    add_attachment(&mut session, "Board.canvas");
    add_attachment(&mut session, "data.zip");
    let rows = session.quick_switch_items("board", 10);
    assert!(rows.iter().any(|row| row.path == "Board.canvas"));
    let rows = session.quick_switch_items("data", 10);
    assert!(!rows.iter().any(|row| row.path == "data.zip"));
}

#[test]
fn graph_tab_is_not_an_active_note_and_closes_cleanly() {
    use super::test_support::session_with;
    use painit_core::Tab;
    use painit_core::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE};

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    assert_eq!(session.active_note(), Some(&alpha));

    let graph = NoteId::new(GRAPH_VIEW_NOTE_ID).unwrap();
    let graph_tab = session
        .workspace_mut()
        .open_note(graph.clone(), GRAPH_VIEW_TITLE)
        .unwrap();
    assert_eq!(
        session.workspace().focused_tab().map(Tab::note),
        Some(&graph)
    );
    assert_eq!(session.active_note(), None);

    let reopened = session.open_note(alpha.clone()).unwrap();
    assert_eq!(
        reopened,
        session.workspace().find_tab_by_note(&alpha).unwrap()
    );
    assert_eq!(session.active_note(), Some(&alpha));

    session.close_tab(graph_tab).unwrap();
    assert_eq!(session.workspace().find_tabs_by_note(&graph), Vec::new());
}

#[test]
fn git_session_methods_validate_inputs_and_use_the_backend() {
    use super::test_support::session_with;

    let (backend, session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let git = session.git().unwrap();
    assert_eq!(git.status().unwrap(), None);
    let path = session.git_note_path(&alpha).unwrap();
    assert_eq!(git.history(&path).unwrap().len(), 0);
    assert!(matches!(
        git.commit("   "),
        Err(SessionError::InvalidRequest(_))
    ));
    assert!(matches!(git.init(), Err(SessionError::Backend(_))));
    assert!(matches!(
        session.git_note_path(&NoteId::new("missing.md").unwrap()),
        Err(SessionError::NoteNotFound(_))
    ));

    let empty = Session::new(backend);
    assert!(matches!(empty.git(), Err(SessionError::NoVault)));
}

#[test]
fn full_text_search_indexes_canvas_text_cards_and_frontmatter_properties() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "Status.md",
        "---\nstatus: Done\npriority: 5\n---\nbody needle\n",
        10,
    );
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"needle first"},{"id":"b","type":"text","x":0,"y":100,"width":120,"height":40,"text":"needle two"}]}"#,
    );
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let snapshot = super::load_vault(backend_dyn.as_ref(), PathBuf::from("/memory-vault")).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let ids = |query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids("[status:done]"), vec!["Status.md".to_owned()]);
    assert_eq!(ids("[priority:>3]"), vec!["Status.md".to_owned()]);
    assert_eq!(ids("[priority:>9]"), Vec::<String>::new());
    let needle = ids("needle");
    assert!(needle.contains(&"Status.md".to_owned()));
    assert!(needle.contains(&"Board.canvas".to_owned()));
    assert_eq!(ids("\"needle two\""), vec!["Board.canvas".to_owned()]);
    assert_eq!(ids("first needle two"), Vec::<String>::new());
    assert_eq!(ids("file:board two"), vec!["Board.canvas".to_owned()]);
    let hits = session.search_full_text(&painit_core::FullTextQuery::new("tag:#project"));
    assert_eq!(hits, Vec::new());
}

#[test]
fn full_text_search_refreshes_when_canvas_text_changes_on_disk() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"arterial route"}]}"#,
    );
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let snapshot = super::load_vault(backend_dyn.as_ref(), PathBuf::from("/memory-vault")).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let ids = |query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids("arterial"), vec!["Board.canvas".to_owned()]);

    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"venous route"}]}"#,
    );

    assert_eq!(ids("venous"), vec!["Board.canvas".to_owned()]);
    assert!(ids("arterial").is_empty());
}

#[test]
fn invalidating_a_canvas_refreshes_its_search_cards() {
    use super::test_support::{add_attachment, session_with};

    let (backend, mut session) = session_with(&[], VaultSettings::default());
    backend.seed_attachment(
        "Board.canvas",
        br#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"arterial route"}]}"#,
    );
    add_attachment(&mut session, "Board.canvas");
    let ids = |session: &Session, query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids(&session, "arterial"), vec!["Board.canvas".to_owned()]);

    backend.set_attachment_text(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"venous route"}]}"#,
    );

    // This backend reports no file times, so only the explicit hook can tell
    // the search cache the canvas moved.
    session.invalidate_canvas_search(&NoteId::new("Board.canvas").expect("canvas id"));

    assert_eq!(ids(&session, "venous"), vec!["Board.canvas".to_owned()]);
    assert!(ids(&session, "arterial").is_empty());
}

#[test]
fn replace_note_span_rewrites_only_the_expected_bytes() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("Alpha.md", "The Plan is here.\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("Alpha.md").expect("note id");
    let range = 4..8;
    assert!(matches!(
        session.replace_note_span(&alpha, range.clone(), "plan", "[[Plan]]"),
        Err(SessionError::InvalidRequest(_))
    ));
    session
        .replace_note_span(&alpha, range, "Plan", "[[Plan]]")
        .expect("replace mention");
    assert_eq!(
        backend.note("Alpha.md").as_deref(),
        Some("The [[Plan]] is here.\n")
    );
}

#[test]
fn all_properties_loads_unhydrated_bodies_before_aggregating() {
    use super::test_support::session_with;

    let (_backend, mut session) = session_with(
        &[("Alpha.md", "---\nstatus: done\n---\nbody\n")],
        VaultSettings::default(),
    );
    let entries = session.all_properties();
    assert_eq!(entries.len(), 1);
    let entry = entries.first().expect("one property entry");
    assert_eq!(entry.key, "status");
    assert_eq!(entry.count, 1);
    assert_eq!(entry.kind, "text");
}

#[test]
fn opening_a_vault_tells_the_watcher_which_notes_exist() {
    use super::test_support::session_with;

    let (backend, _session) = session_with(
        &[("Projects/plan.md", "# Plan\n"), ("inbox.md", "# Inbox\n")],
        VaultSettings::default(),
    );
    let seeded: Vec<String> = backend
        .reseeded
        .lock()
        .unwrap()
        .iter()
        .map(|path| path.as_str().to_owned())
        .collect();
    assert_eq!(seeded, ["Projects/plan.md", "inbox.md"]);
}

#[test]
fn an_own_save_is_not_reported_as_an_external_reload() {
    use super::SaveMode;
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let path = NotePath::parse("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned());
    session.save_note(&alpha, SaveMode::CheckConflict).unwrap();
    let echo = vec![VaultChange::Modified { path: path.clone() }];

    assert!(session.apply_external_changes(echo.clone()).is_empty());

    session.set_note_content(&alpha, "# Alpha\n\nEdited more\n".to_owned());
    assert!(session.apply_external_changes(echo.clone()).is_empty());
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\nEdited more\n")
    );

    session.save_note(&alpha, SaveMode::CheckConflict).unwrap();
    backend.set_note("alpha.md", "# External\n");
    let update = session.apply_external_changes(echo);
    assert_eq!(update.reloaded, std::slice::from_ref(&alpha));
    assert_eq!(session.note_content(&alpha), Some("# External\n"));
}

#[test]
fn a_resync_does_not_reload_unchanged_drafts() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    session.open_note(alpha).unwrap();
    session.open_note(beta.clone()).unwrap();
    backend.set_note("beta.md", "# Changed\n");

    let snapshot = super::load_vault(backend.as_ref(), PathBuf::from("/mock-vault")).unwrap();
    let update = session.apply_resync_snapshot(snapshot).unwrap();
    assert_eq!(update.reloaded, std::slice::from_ref(&beta));
    assert_eq!(session.note_content(&beta), Some("# Changed\n"));
}

#[test]
fn renamed_notes_move_without_opening_tabs() {
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) = session_with(
        &[
            ("Projects/one.md", "# One\n"),
            ("Projects/two.md", "# Two\n"),
        ],
        VaultSettings::default(),
    );
    let one = NoteId::new("Projects/one.md").unwrap();
    session.open_note(one).unwrap();
    let mut changes = Vec::new();
    for name in ["one.md", "two.md"] {
        let from = NotePath::parse(&format!("Projects/{name}")).unwrap();
        let to = NotePath::parse(&format!("Archive/{name}")).unwrap();
        backend
            .rename_note(Path::new("/mock-vault"), &from, &to)
            .unwrap();
        changes.push(VaultChange::Renamed { from, to });
    }

    let _update = session.apply_external_changes(changes.clone());
    let indexed: Vec<&str> = session
        .index()
        .unwrap()
        .notes()
        .map(|note| note.path().as_str())
        .collect();
    assert_eq!(indexed, ["Archive/one.md", "Archive/two.md"]);
    assert_eq!(session.workspace().tab_count(), 1);
    assert_eq!(
        session.active_note(),
        Some(&NoteId::new("Archive/one.md").unwrap())
    );

    // The same events again are what the watcher reports for a rename this
    // session made itself.
    let echoed = session.apply_external_changes(vec![changes.remove(0)]);
    assert!(echoed.is_empty());
    assert_eq!(session.workspace().tab_count(), 1);
}

#[test]
fn renaming_a_dirty_note_with_identical_content_moves_the_draft_without_a_conflict() {
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) = session_with(&[("a.md", "# A\n")], VaultSettings::default());
    let old = NoteId::new("a.md").unwrap();
    let new = NoteId::new("sub/a.md").unwrap();
    session.open_note(old.clone()).unwrap();
    session.set_note_content(&old, "# A\n\nUnsaved\n".to_owned());
    let from = NotePath::parse("a.md").unwrap();
    let to = NotePath::parse("sub/a.md").unwrap();
    backend
        .rename_note(Path::new("/mock-vault"), &from, &to)
        .unwrap();

    let update = session.apply_external_changes(vec![VaultChange::Renamed { from, to }]);

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&new), Some("# A\n\nUnsaved\n"));
    assert!(session.is_dirty(&new));
    assert_eq!(session.active_note(), Some(&new));
}

#[test]
fn renaming_a_note_updates_the_draft_that_links_to_itself() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("Old.md", "# Setup\n\nSee [[Old#Setup]].\n")],
        VaultSettings::default(),
    );
    let old = NoteId::new("Old.md").unwrap();
    session.open_note(old.clone()).unwrap();
    let new = session
        .rename_note(&old, NotePath::parse("New.md").unwrap())
        .unwrap();
    let on_disk = backend.note("New.md").unwrap();
    assert!(on_disk.contains("[[New#Setup]]"), "{on_disk}");
    assert_eq!(session.note_content(&new), Some(on_disk.as_str()));
    assert!(!session.is_dirty(&new));
}

#[test]
fn vault_theme_and_snippets_resolve_into_the_active_theme() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};
    use painit_core::AppearanceConfig;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.seed_vault_theme(
        "nord",
        "Nord",
        ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }",
    );
    backend.seed_css_snippet("wide-tables", ".theme-dark { --color-base-100: #eceff4; }");
    session.refresh_vault_themes();
    assert_eq!(session.vault_themes().len(), 1);
    let nord = session
        .vault_themes()
        .first()
        .expect("installed vault theme");
    assert_eq!(nord.id, "nord");
    assert_eq!(nord.name, "Nord");
    assert_eq!(session.css_snippets(), ["wide-tables".to_owned()]);

    let mut appearance = AppearanceConfig {
        css_theme: Some("nord".to_owned()),
        enabled_css_snippets: Some(vec!["wide-tables".to_owned()]),
        ..AppearanceConfig::default()
    };
    session.update_appearance(appearance.clone()).unwrap();
    assert_eq!(session.theme().name, "nord");
    assert_eq!(session.theme().sheets.len(), 2);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#2E3440").unwrap());
    assert_eq!(theme.accent, parse_color("#88C0D0").unwrap());
    assert_eq!(theme.foreground, parse_color("#ECEFF4").unwrap());

    appearance.css_theme = Some(String::new());
    appearance.enabled_css_snippets = None;
    session.update_appearance(appearance).unwrap();
    assert_eq!(session.theme().sheets.len(), 0);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#141414").unwrap());
}

#[test]
fn plugin_css_sheets_apply_without_a_selected_theme() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.set_plugin_css(vec![".theme-dark { --color-base-00: #2e3440; }".to_owned()]);
    session.refresh_theme();
    assert_eq!(session.theme().name, "Plugin styles");
    assert_eq!(session.theme().sheets.len(), 1);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#2E3440").unwrap());
}

#[test]
fn accent_color_overrides_active_theme_and_resets_cleanly() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};
    use painit_core::AppearanceConfig;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.seed_vault_theme(
        "nord",
        "Nord",
        ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }",
    );
    session.refresh_vault_themes();

    let mut appearance = AppearanceConfig {
        accent_color: Some("#3b82f6".to_owned()),
        ..AppearanceConfig::default()
    };
    session.update_appearance(appearance.clone()).unwrap();
    let default_with_accent = Theme::from_definition(session.theme());
    assert_eq!(
        default_with_accent.background,
        parse_color("#141414").unwrap()
    );
    assert_eq!(default_with_accent.accent, parse_color("#3B82F6").unwrap());
    assert_eq!(
        default_with_accent.on_primary,
        parse_color("#111111").unwrap()
    );

    appearance.css_theme = Some("nord".to_owned());
    session.update_appearance(appearance.clone()).unwrap();
    let nord_with_accent = Theme::from_definition(session.theme());
    assert_eq!(nord_with_accent.background, parse_color("#2E3440").unwrap());
    assert_eq!(nord_with_accent.accent, parse_color("#3B82F6").unwrap());

    appearance.accent_color = Some(String::new());
    session.update_appearance(appearance).unwrap();
    let nord_default = Theme::from_definition(session.theme());
    assert_eq!(nord_default.accent, parse_color("#88C0D0").unwrap());
}

#[test]
fn renames_update_markdown_links_and_links_through_a_folder() {
    let (memory, mut session) = super::test_support::session_with(
        &[
            ("Old/Note.md", "[[Old/Peer]]\n"),
            ("Old/Peer.md", "# Peer\n"),
            ("src.md", "[n](Old/Note.md) [[Old/Peer|p]] [[Peer]]\n"),
        ],
        VaultSettings::default(),
    );
    session.rename_folder("Old", "New").expect("folder rename");
    assert_eq!(
        memory.note("src.md").as_deref(),
        Some("[n](New/Note.md) [[New/Peer|p]] [[Peer]]\n")
    );
    assert_eq!(
        memory.note("New/Note.md").as_deref(),
        Some("[[New/Peer]]\n")
    );

    let note = NoteId::new("New/Note.md").unwrap();
    session
        .rename_note(&note, NotePath::parse("New/Other.md").unwrap())
        .expect("note rename");
    assert_eq!(
        memory.note("src.md").as_deref(),
        Some("[n](New/Other.md) [[New/Peer|p]] [[Peer]]\n")
    );
    let source = NoteId::new("src.md").unwrap();
    assert_eq!(
        session.index().and_then(|index| index.content(&source)),
        memory.note("src.md").as_deref()
    );
}

/// The rename would overwrite text the user has not saved.
#[test]
fn a_folder_rename_stops_at_an_unsaved_note_that_links_into_it() {
    let (memory, mut session) = super::test_support::session_with(
        &[("Old/Note.md", ""), ("src.md", "[[Old/Note]]\n")],
        VaultSettings::default(),
    );
    let source = NoteId::new("src.md").unwrap();
    session.open_note(source.clone()).unwrap();
    assert!(session.set_note_content(&source, "[[Old/Note]] draft".to_owned()));
    assert!(matches!(
        session.rename_folder("Old", "New"),
        Err(SessionError::DirtyRename(ref note)) if *note == source
    ));
    assert_eq!(memory.renamed_folders(), []);
}

#[test]
fn saving_an_edit_keeps_line_endings_and_the_byte_order_mark() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("a.md", "\u{feff}one\r\ntwo\r\n")],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    assert_eq!(session.note_content(&note), Some("one\ntwo\n"));
    assert!(!session.is_dirty(&note));

    session.set_note_content(&note, "one!\ntwo\n".to_owned());
    session
        .save_note(&note, super::SaveMode::CheckConflict)
        .unwrap();
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("\u{feff}one!\r\ntwo\r\n")
    );
    assert!(!session.is_dirty(&note));

    session.set_note_content(&note, "one\ntwo\n".to_owned());
    session
        .save_note(&note, super::SaveMode::CheckConflict)
        .unwrap();
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("\u{feff}one\r\ntwo\r\n")
    );
}

#[test]
fn extracting_from_a_windows_file_moves_the_selected_text() {
    use super::test_support::session_with;
    use painit_core::composer::{Placement, Replacement};

    let (backend, mut session) = session_with(
        &[("a.md", "one\r\ntwo\r\nthree\r\n")],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    let text = session.note_content(&note).unwrap();
    let start = text.find("three").unwrap();
    session
        .extract_from_note(
            &note,
            start..start + "three".len(),
            &NotePath::parse("b.md").unwrap(),
            Placement::Append,
            Replacement::None,
        )
        .unwrap();
    assert_eq!(
        backend.note("b.md").as_deref().map(str::trim),
        Some("three")
    );
    let rest = backend.note("a.md").unwrap();
    assert!(rest.starts_with("one\r\ntwo\r\n"), "{rest:?}");
    assert!(!rest.contains("three"));
}

#[test]
fn history_keeps_the_text_a_save_overwrites() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    assert!(!session.save_recovery_snapshot(&note).unwrap());

    session.set_note_content(&note, "gone\n".to_owned());
    assert!(session.save_recovery_snapshot(&note).unwrap());
    assert_eq!(backend.recovery_texts("a.md"), vec!["original\n"]);
}

#[test]
fn canvas_history_uses_paths_and_clears_the_whole_vault() {
    use super::test_support::session_with;

    let (backend, session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    let snapshot = r#"{"nodes":[],"edges":[]}"#;
    assert!(
        session
            .save_file_recovery_snapshot("Board.canvas", snapshot)
            .unwrap()
    );
    assert!(
        !session
            .save_file_recovery_snapshot("Board.canvas", "")
            .unwrap()
    );
    let entries = session.recovery_snapshots_for_path("Board.canvas").unwrap();
    assert_eq!(entries.len(), 1);
    let id = entries.first().expect("one snapshot").id.clone();
    assert_eq!(
        session
            .read_recovery_snapshot_for_path("Board.canvas", &id)
            .unwrap(),
        snapshot
    );
    assert_eq!(
        session.recovery_snapshots_for_path("a.md").unwrap(),
        Vec::new()
    );
    session.clear_recovery_history().unwrap();
    assert_eq!(
        session.recovery_snapshots_for_path("Board.canvas").unwrap(),
        Vec::new()
    );
    assert_eq!(backend.recovery_texts("Board.canvas"), Vec::<String>::new());
}

#[test]
fn snapshots_wait_for_the_configured_interval() {
    use super::test_support::session_with;

    let (_backend, session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    assert!(
        session
            .save_file_recovery_snapshot("Board.canvas", r#"{"nodes":[]}"#)
            .unwrap()
    );
    assert!(
        !session
            .save_file_recovery_snapshot("Board.canvas", r#"{"nodes":[1]}"#)
            .unwrap(),
        "the newest snapshot timestamp blocks another within the interval"
    );
}

#[test]
fn replace_in_vault_keeps_history_and_respects_the_disk() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Insensitive;

    let (backend, mut session) = session_with(
        &[
            ("a.md", "needle a\r\n"),
            ("b.md", "needle b\n"),
            ("c.md", "needle c\n"),
        ],
        VaultSettings::default(),
    );
    let (a, b, c) = (
        NoteId::new("a.md").unwrap(),
        NoteId::new("b.md").unwrap(),
        NoteId::new("c.md").unwrap(),
    );
    session.open_note(b.clone()).unwrap();
    session.open_note(c.clone()).unwrap();
    // Another program changes both open notes; only `c` has unsaved edits.
    backend.set_note("b.md", "needle b, changed elsewhere\n");
    session.set_note_content(&c, "needle c, my edit\n".to_owned());
    backend.set_note("c.md", "needle c, changed elsewhere\n");

    let scope = session.count_in_vault("needle", Insensitive).unwrap();
    assert_eq!((scope.files, scope.changes), (2, 2));
    let report = session
        .replace_in_vault("needle", "pin", Insensitive)
        .unwrap();

    assert_eq!(report.changed, vec![a.clone(), b]);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(backend.note("a.md").as_deref(), Some("pin a\r\n"));
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("pin b, changed elsewhere\n")
    );
    assert_eq!(
        backend.note("c.md").as_deref(),
        Some("needle c, changed elsewhere\n")
    );
    assert_eq!(session.note_content(&c), Some("needle c, my edit\n"));
    assert_eq!(backend.recovery_texts("a.md"), vec!["needle a\r\n"]);
    assert_eq!(backend.recovery_texts("c.md"), Vec::<String>::new());
}

#[test]
fn replace_status_uses_singular_and_plural_nouns() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Sensitive;

    let (_, mut session) = session_with(&[("a.md", "one\n")], VaultSettings::default());
    session.replace_in_vault("one", "two", Sensitive).unwrap();
    assert_eq!(session.status(), "Replaced 1 occurrence in 1 note");

    let (_, mut session) = session_with(
        &[("a.md", "one\n"), ("b.md", "one\n")],
        VaultSettings::default(),
    );
    session.replace_in_vault("one", "two", Sensitive).unwrap();
    assert_eq!(session.status(), "Replaced 2 occurrences in 2 notes");
}

#[test]
fn tag_and_property_renames_share_the_vault_edit_pipeline() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[
            (
                "a.md",
                "---\ntopics: [one]\ntags: [old]\n---\n#old #old/sub\n",
            ),
            ("b.md", "---\ntopics: [two]\n---\n#old\n"),
        ],
        VaultSettings::default(),
    );
    let tag_report = session.rename_tag_in_vault("old", "new").unwrap();
    assert_eq!(tag_report.files_changed, 2);
    assert_eq!(tag_report.changes, 4);
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("---\ntopics: [one]\ntags:\n  - new\n---\n#new #new/sub\n")
    );
    assert_eq!(backend.recovery_texts("a.md").len(), 1);
    assert_eq!(session.status(), "Renamed 4 tags in 2 notes");

    let property_report = session.rename_property_in_vault("topics", "tags").unwrap();
    assert_eq!(property_report.files_changed, 2);
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("---\ntags: [two]\n---\n#new\n")
    );
    assert!(
        backend
            .note("a.md")
            .unwrap()
            .contains("tags:\n  - new\n  - one"),
        "{:?}",
        backend.note("a.md")
    );
    assert_eq!(session.status(), "Renamed 2 properties in 2 notes");
}

#[test]
fn regex_replace_in_vault_expands_captures_and_rejects_bad_patterns() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Sensitive;

    let (backend, mut session) = session_with(
        &[("a.md", "item-12\n"), ("b.md", "no match\n")],
        VaultSettings::default(),
    );
    let report = session
        .regex_replace_in_vault(r"(\w+)-(\d+)", "$2:$1", Sensitive)
        .unwrap();
    assert_eq!(report.files_changed, 1);
    assert_eq!(report.changes, 1);
    assert_eq!(backend.note("a.md").as_deref(), Some("12:item\n"));
    assert!(matches!(
        session.regex_replace_in_vault("(", "", Sensitive),
        Err(super::SessionError::InvalidRequest(_))
    ));
}

#[test]
fn a_preview_counts_and_diffs_without_writing() {
    use std::sync::atomic::AtomicUsize;

    use super::test_support::session_with;
    use painit_core::{CaseSensitivity::Sensitive, RefactorRule};

    let (backend, session) = session_with(
        &[("a.md", "old\n"), ("b.md", "old\n")],
        VaultSettings::default(),
    );
    let job = session
        .edit_job(RefactorRule::literal("old", "new", Sensitive))
        .unwrap();
    let preview = job.preview(&AtomicUsize::new(0));
    assert_eq!((preview.files, preview.changes), (2, 2));
    assert_eq!(preview.notes.len(), 2);
    assert_eq!(preview.notes[0].path, "a.md");
    assert!(!preview.notes[0].diff.hunks.is_empty());
    assert_eq!(backend.note("a.md").as_deref(), Some("old\n"));
}

#[test]
fn renaming_a_heading_updates_links_across_notes() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[
            ("a.md", "# Plan\n## Steps\n"),
            ("b.md", "See [[a#Steps]]\n"),
        ],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    let report = session
        .rename_heading_in_vault(&note, "Steps", "Next")
        .unwrap();
    assert_eq!(report.files_changed, 2);
    assert_eq!(report.changes, 2);
    assert_eq!(backend.note("a.md").as_deref(), Some("# Plan\n## Next\n"));
    assert_eq!(backend.note("b.md").as_deref(), Some("See [[a#Next]]\n"));
    assert_eq!(session.status(), "Updated 2 heading references in 2 notes");
}

#[test]
fn composing_and_creating_never_overwrite_unseen_changes() {
    use super::test_support::session_with;
    use painit_core::composer::{Placement, Replacement};

    let (backend, mut session) = session_with(
        &[("a.md", "pick me\n"), ("b.md", "target\n")],
        VaultSettings::default(),
    );
    let (a, b) = (
        NotePath::parse("a.md").unwrap(),
        NotePath::parse("b.md").unwrap(),
    );
    let note = NoteId::from_path(&a);
    session.open_note(note.clone()).unwrap();
    backend.set_note("b.md", "target, changed elsewhere\n");
    backend.set_note("new.md", "not indexed yet\n");
    let new = NotePath::parse("new.md").unwrap();

    assert!(matches!(
        session.merge_note(&note, &b, Placement::Append),
        Err(SessionError::Conflict(_))
    ));
    for target in [&b, &new] {
        assert!(
            session
                .extract_from_note(&note, 0..4, target, Placement::Append, Replacement::None)
                .is_err()
        );
    }
    assert!(matches!(
        session.create_note_with_content(new.clone(), String::new()),
        Err(SessionError::NoteExists(_))
    ));
    assert!(matches!(
        session.duplicate_note(&note, new),
        Err(SessionError::NoteExists(_))
    ));
    assert_eq!(backend.note("a.md").as_deref(), Some("pick me\n"));
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("target, changed elsewhere\n")
    );
    assert_eq!(backend.note("new.md").as_deref(), Some("not indexed yet\n"));
}

#[test]
fn renames_leave_links_alone_when_the_vault_says_so() {
    let settings = VaultSettings {
        app: painit_core::settings::AppConfig {
            always_update_links: Some(false),
            ..Default::default()
        },
        ..VaultSettings::default()
    };
    let (memory, mut session) = super::test_support::session_with(
        &[
            ("Old/Note.md", "# Note\n"),
            ("src.md", "[n](Old/Note.md)\n"),
        ],
        settings,
    );
    session.rename_folder("Old", "New").expect("folder rename");
    let note = NoteId::new("New/Note.md").unwrap();
    session
        .rename_note(&note, NotePath::parse("New/Other.md").unwrap())
        .expect("note rename");
    assert!(memory.note("New/Other.md").is_some());
    assert_eq!(memory.note("src.md").as_deref(), Some("[n](Old/Note.md)\n"));
}

#[test]
fn search_follows_changed_removed_and_renamed_notes() {
    let (_, mut session) = super::test_support::session_with(
        &[
            ("a.md", "first\n"),
            ("b.md", "first\n"),
            ("c.md", "first\n"),
        ],
        VaultSettings::default(),
    );
    let found = |session: &Session, text: &str| {
        session
            .search_full_text(&painit_core::FullTextQuery::new(text))
            .into_iter()
            .map(|hit| hit.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(found(&session, "first"), ["a.md", "b.md", "c.md"]);
    let id = |path: &str| NoteId::new(path).unwrap();
    session.open_note(id("a.md")).unwrap();
    session.set_note_content(&id("a.md"), "second\n".to_owned());
    session
        .save_note(&id("a.md"), super::SaveMode::CheckConflict)
        .unwrap();
    session.delete_note(&id("b.md")).unwrap();
    session
        .rename_note(&id("c.md"), NotePath::parse("d.md").unwrap())
        .unwrap();
    assert_eq!(found(&session, "first"), ["d.md"]);
    assert_eq!(found(&session, "second"), ["a.md"]);
}

#[test]
fn opening_a_vault_names_plugins_that_wait_for_permission() {
    use crate::backend::{PluginCatalog, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let root = session.vault_root().unwrap().to_path_buf();
    let plugin = PluginSummary {
        id: PluginId::new("com.example.a").unwrap(),
        name: "A".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Wasm,
        kind: None,
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled: false,
        needs_permission: true,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    for (count, expected) in [
        (0, "Opened vault with 1 notes"),
        (
            1,
            "Opened vault with 1 notes. 1 plugin waits for your permission in Settings → Community plugins",
        ),
        (
            2,
            "Opened vault with 1 notes. 2 plugins wait for your permission in Settings → Community plugins",
        ),
    ] {
        let mut snapshot = super::load_vault(backend.as_ref(), root.clone()).unwrap();
        snapshot.plugins = PluginCatalog {
            plugins: vec![plugin.clone(); count],
            diagnostics: Vec::new(),
        };
        session.apply_snapshot(snapshot).unwrap();
        assert_eq!(session.status(), expected);
    }
}

#[test]
fn enabled_snippet_packs_are_collected_in_plugin_order() {
    use crate::backend::{PluginCatalog, PluginSnippet, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let first = PluginId::new("com.example.a").unwrap();
    let second = PluginId::new("com.example.b").unwrap();
    backend.set_plugin_snippets(
        first.as_str(),
        vec![
            PluginSnippet {
                trigger: ";todo".to_owned(),
                body: "- [ ] ".to_owned(),
                description: Some("Task".to_owned()),
            },
            PluginSnippet {
                trigger: ";a".to_owned(),
                body: "A".to_owned(),
                description: None,
            },
        ],
    );
    backend.set_plugin_snippets(
        second.as_str(),
        vec![
            PluginSnippet {
                trigger: ";todo".to_owned(),
                body: "- [x] ".to_owned(),
                description: None,
            },
            PluginSnippet {
                trigger: ";b".to_owned(),
                body: "B".to_owned(),
                description: None,
            },
        ],
    );
    let plugin = |id: PluginId, enabled: bool| PluginSummary {
        id,
        name: "Pack".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Declarative,
        kind: Some("snippets".to_owned()),
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled,
        needs_permission: false,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![plugin(second.clone(), true), plugin(first.clone(), false)],
        diagnostics: Vec::new(),
    });
    assert_eq!(session.snippets().len(), 2);
    assert_eq!(
        session.snippets()[0].body,
        "- [x] ",
        "only the enabled pack counts"
    );

    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![plugin(second, true), plugin(first, true)],
        diagnostics: Vec::new(),
    });
    let snippets = session.snippets();
    assert_eq!(snippets.len(), 3);
    assert_eq!(snippets[0].trigger, ";todo");
    assert_eq!(
        snippets[0].body, "- [ ] ",
        "the earlier plugin id keeps a repeated trigger"
    );
    assert_eq!(snippets[0].description.as_deref(), Some("Task"));
    assert_eq!(snippets[1].trigger, ";a");
    assert_eq!(snippets[2].trigger, ";b");
}

#[test]
fn enabled_keymap_plugins_bind_their_commands_in_the_registry() {
    use crate::backend::{PluginCatalog, PluginKeyBinding, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let id = PluginId::new("com.example.keymap").unwrap();
    backend.set_plugin_keymap(
        id.as_str(),
        vec![PluginKeyBinding {
            command: "editor:save".to_owned(),
            keys: vec!["<C-S-k>".to_owned()],
        }],
    );
    let plugin = PluginSummary {
        id,
        name: "Keymap".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Declarative,
        kind: Some("keymap".to_owned()),
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled: false,
        needs_permission: false,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    let catalog = PluginCatalog {
        plugins: vec![plugin.clone()],
        diagnostics: Vec::new(),
    };
    session.apply_plugin_catalog(catalog);
    session.rebuild_commands();
    let save = session.commands().get("editor:save-file").expect("save");
    assert_ne!(
        save.hotkeys.first().map(|hotkey| hotkey.key.as_str()),
        Some("K"),
        "a disabled keymap plugin must not bind anything"
    );

    let mut enabled = plugin;
    enabled.enabled = true;
    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![enabled],
        diagnostics: Vec::new(),
    });
    session.rebuild_commands();
    let save = session.commands().get("editor:save-file").expect("save");
    assert_eq!(save.hotkeys.len(), 1);
    assert_eq!(save.hotkeys[0].modifiers, ["Mod", "Shift"]);
    assert_eq!(save.hotkeys[0].key, "K");
    assert!(
        session.commands().to_hotkeys().is_empty(),
        "plugin bindings are not written back as user overrides"
    );
}

/// Applies renames on the mock disk and then reports them, as the watcher does.
#[cfg(test)]
fn rename_outside(
    backend: &super::test_support::MemoryBackend,
    session: &mut Session,
    renames: &[(&str, &str)],
) -> super::ExternalUpdate {
    let mut changes = Vec::new();
    for (from, to) in renames {
        let from = NotePath::parse(from).unwrap();
        let to = NotePath::parse(to).unwrap();
        backend
            .rename_note(Path::new("/mock-vault"), &from, &to)
            .unwrap();
        changes.push(painit_core::VaultChange::Renamed { from, to });
    }
    session.apply_external_changes(changes)
}

#[cfg(test)]
fn id(path: &str) -> NoteId {
    NoteId::new(path).unwrap()
}

#[test]
fn a_rename_onto_a_dirty_note_keeps_its_draft_and_raises_a_conflict() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("b.md")).unwrap();
    session.set_note_content(&id("b.md"), "typed in b\n".to_owned());

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("b.md")), Some("typed in b\n"));
    assert_eq!(update.conflicts.len(), 1);
    assert_eq!(update.conflicts[0].note, id("b.md"));
    assert!(matches!(
        session.save_note(&id("b.md"), super::SaveMode::CheckConflict),
        Ok(super::SaveOutcome::Conflict { .. })
    ));
    assert_eq!(backend.note("b.md").as_deref(), Some("from a\n"));
    assert_eq!(backend.recovery_texts("b.md"), ["from a\n"]);
}

#[test]
fn a_rename_of_an_open_clean_note_onto_a_dirty_one_keeps_the_draft() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("a.md")).unwrap();
    session.open_note(id("b.md")).unwrap();
    session.set_note_content(&id("b.md"), "typed in b\n".to_owned());

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("b.md")), Some("typed in b\n"));
    assert_eq!(update.conflicts.len(), 1);
    assert!(
        session
            .workspace()
            .find_tabs_by_note(&id("a.md"))
            .is_empty()
    );
    assert!(session.is_dirty(&id("b.md")));
}

#[test]
fn a_rename_of_a_dirty_note_onto_a_dirty_one_keeps_both_drafts() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    for note in ["a.md", "b.md"] {
        session.open_note(id(note)).unwrap();
        session.set_note_content(&id(note), format!("typed in {note}\n"));
    }

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("a.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("b.md")), Some("typed in b.md\n"));
    let kinds: Vec<_> = update
        .conflicts
        .iter()
        .map(|conflict| (conflict.note.clone(), conflict.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (id("a.md"), super::ConflictKind::Deleted),
            (id("b.md"), super::ConflictKind::Modified),
        ]
    );
}

#[test]
fn a_rename_onto_a_clean_open_note_reloads_it_and_keeps_its_old_text() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("b.md")).unwrap();

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert!(update.conflicts.is_empty());
    assert_eq!(session.note_content(&id("b.md")), Some("from a\n"));
    assert_eq!(backend.recovery_texts("b.md"), ["from b\n"]);
}

#[test]
fn chained_renames_move_an_unsaved_draft_to_the_last_name() {
    let (backend, mut session) =
        super::test_support::session_with(&[("z.md", "body\n")], VaultSettings::default());
    session.open_note(id("z.md")).unwrap();
    session.set_note_content(&id("z.md"), "typed\n".to_owned());

    let update = rename_outside(
        &backend,
        &mut session,
        &[("z.md", "y.md"), ("y.md", "x.md")],
    );

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("x.md")), Some("typed\n"));
    assert_eq!(session.active_note(), Some(&id("x.md")));
    let indexed: Vec<_> = session.index().unwrap().notes().map(|n| n.id()).collect();
    assert_eq!(indexed, [&id("x.md")]);
    assert_eq!(
        update.renamed,
        [(id("z.md"), id("y.md")), (id("y.md"), id("x.md"))]
    );
}

#[test]
fn renames_in_event_order_and_rotations_keep_each_draft_with_its_file() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    for note in ["a.md", "b.md"] {
        session.open_note(id(note)).unwrap();
        session.set_note_content(&id(note), format!("typed in {note}\n"));
    }

    let update = rename_outside(
        &backend,
        &mut session,
        &[("a.md", "t.md"), ("b.md", "a.md"), ("t.md", "b.md")],
    );

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("b.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("a.md")), Some("typed in b.md\n"));

    let update = rename_outside(
        &backend,
        &mut session,
        &[("b.md", "c.md"), ("a.md", "b.md")],
    );
    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("c.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("b.md")), Some("typed in b.md\n"));
}

#[test]
fn a_rename_whose_target_is_gone_still_moves_the_draft_and_tab() {
    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "body\n")], VaultSettings::default());
    session.open_note(id("a.md")).unwrap();
    session.set_note_content(&id("a.md"), "typed\n".to_owned());
    backend
        .remove_note(Path::new("/mock-vault"), &NotePath::parse("a.md").unwrap())
        .unwrap();

    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: NotePath::parse("a.md").unwrap(),
        to: NotePath::parse("b.md").unwrap(),
    }]);

    assert!(!update.diagnostics.is_empty());
    assert_eq!(session.note_content(&id("b.md")), Some("typed\n"));
    assert_eq!(session.active_note(), Some(&id("b.md")));
    assert!(session.index().unwrap().contains(&id("b.md")));
}

#[test]
fn a_replacement_holds_saves_and_keeps_text_typed_while_it_ran() {
    use std::sync::atomic::AtomicUsize;

    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "word\n"), ("b.md", "word\n"), ("c.md", "word\n")],
        VaultSettings::default(),
    );
    session.open_note(id("a.md")).unwrap();
    backend
        .failing_writes
        .lock()
        .unwrap()
        .insert("c.md".to_owned());
    let job = session
        .replace_job("word", "term", painit_core::CaseSensitivity::Sensitive)
        .unwrap();
    session.begin_edit(&job);

    session.set_note_content(&id("a.md"), "word typed\n".to_owned());
    assert!(
        session
            .save_note(&id("a.md"), super::SaveMode::Force)
            .is_err()
    );
    let outcomes = job.run(&AtomicUsize::new(0));
    let echo = session.apply_external_changes(vec![painit_core::VaultChange::Modified {
        path: NotePath::parse("a.md").unwrap(),
    }]);
    assert!(echo.conflicts.is_empty());
    let report = session.finish_edit(outcomes);

    assert_eq!(report.files_changed, 2);
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(session.note_content(&id("a.md")), Some("word typed\n"));
    assert_eq!(backend.note("a.md").as_deref(), Some("term\n"));
    assert_eq!(backend.note("c.md").as_deref(), Some("word\n"));
    assert!(matches!(
        session.save_note(&id("a.md"), super::SaveMode::CheckConflict),
        Ok(super::SaveOutcome::Conflict { .. })
    ));
}

#[test]
fn hidden_external_changes_do_not_enter_the_index() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    backend.set_note(".hidden.md", "hidden\n");
    backend.set_note(".obsidian/plugins/foo/README.md", "readme\n");
    let hidden = NotePath::parse(".hidden.md").unwrap();
    let vendor = NotePath::parse(".obsidian/plugins/foo/README.md").unwrap();

    let update = session.apply_external_changes(vec![
        painit_core::VaultChange::Created {
            path: hidden.clone(),
        },
        painit_core::VaultChange::Modified {
            path: vendor.clone(),
        },
    ]);
    assert!(update.is_empty(), "{update:?}");
    let index = session.index().expect("index");
    assert!(!index.contains(&NoteId::from_path(&hidden)));
    assert!(!index.contains(&NoteId::from_path(&vendor)));

    let visible = NotePath::parse("visible.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: visible.clone(),
        to: hidden.clone(),
    }]);
    assert!(update.reloaded.is_empty(), "{update:?}");
    assert_eq!(update.removed, vec![NoteId::from_path(&visible)]);
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&visible))
    );

    let restored = NotePath::parse("restored.md").unwrap();
    backend.set_note("restored.md", "restored\n");
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: hidden.clone(),
        to: restored.clone(),
    }]);
    assert!(
        update.reloaded.contains(&NoteId::from_path(&restored)),
        "{update:?}"
    );
    assert!(
        session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&restored))
    );
    assert_eq!(
        session
            .index()
            .expect("index")
            .content(&NoteId::from_path(&restored)),
        Some("restored\n")
    );
}

#[test]
fn hidden_local_writes_and_folder_moves_are_refused() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    let hidden_file = NotePath::parse(".hidden/note.md").unwrap();
    let hidden_name = NotePath::parse(".draft.md").unwrap();

    for target in [hidden_file.clone(), hidden_name.clone()] {
        assert!(matches!(
            session.create_note(target.clone()),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
        assert!(matches!(
            session.duplicate_note(
                &NoteId::from_path(&NotePath::parse("visible.md").unwrap()),
                target.clone()
            ),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
        assert!(matches!(
            session.rename_note(
                &NoteId::from_path(&NotePath::parse("visible.md").unwrap()),
                target.clone()
            ),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
    }
    assert!(matches!(
        session.create_folder(".archive"),
        Err(SessionError::Vault(
            painit_core::VaultError::InvalidFileName { .. }
        ))
    ));
    assert!(matches!(
        session.rename_folder("visible-dir", ".archive"),
        Err(SessionError::Vault(
            painit_core::VaultError::InvalidFileName { .. }
        ))
    ));

    assert!(backend.note(".hidden/note.md").is_none());
    assert!(backend.note(".draft.md").is_none());
    assert_eq!(backend.note("visible.md").as_deref(), Some("visible\n"));
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&hidden_file))
    );
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&hidden_name))
    );
}

#[test]
fn hidden_removed_events_are_skipped_without_touching_session() {
    let (_backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    let hidden = NotePath::parse(".hidden.md").unwrap();
    let before = session.status().to_owned();
    let update =
        session.apply_external_changes(vec![painit_core::VaultChange::Removed { path: hidden }]);
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);
}

#[test]
fn removing_an_untracked_note_does_not_report_it_removed() {
    let (_backend, mut session) =
        super::test_support::session_with(&[("tracked.md", "tracked\n")], VaultSettings::default());
    let untracked = NotePath::parse("never-indexed.md").unwrap();
    let before = session.status().to_owned();

    let update = session.apply_external_changes(vec![painit_core::VaultChange::Removed {
        path: untracked.clone(),
    }]);
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);

    let hidden_target = NotePath::parse(".hidden/moved.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: untracked,
        to: hidden_target,
    }]);
    assert!(update.removed.is_empty(), "{update:?}");
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);

    let tracked = NotePath::parse("tracked.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Removed {
        path: tracked.clone(),
    }]);
    assert_eq!(update.removed, vec![NoteId::from_path(&tracked)]);
}

#[test]
fn hidden_to_visible_chain_reads_final_target_once_without_diagnostics() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    backend.set_note("c.md", "final\n");
    let hidden_a = NotePath::parse(".hidden/a.md").unwrap();
    let b = NotePath::parse("b.md").unwrap();
    let c = NotePath::parse("c.md").unwrap();

    let update = session.apply_external_changes(vec![
        painit_core::VaultChange::Renamed {
            from: hidden_a,
            to: b.clone(),
        },
        painit_core::VaultChange::Renamed {
            from: b,
            to: c.clone(),
        },
    ]);

    assert!(update.diagnostics.is_empty(), "{update:?}");
    let index = session.index().expect("index");
    assert!(index.contains(&NoteId::from_path(&c)));
    assert_eq!(index.content(&NoteId::from_path(&c)), Some("final\n"));
}
