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

use super::*;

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
            keychain: painit_core::Keychain::default(),
            keychain_error: None,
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

mod edits;
mod folders;
mod hydration;
mod renames;
