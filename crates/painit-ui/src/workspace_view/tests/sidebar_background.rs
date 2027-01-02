//! Background sidebar cache regression tests.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use painit_core::{
    ContentDigest, NoteContent, NoteFileMetadata, NotePath, PluginId, UiEvent, UiPanel,
};

use crate::backend::{
    BackendError, ChangeFeed, PluginCatalog, PluginToggle, ThemeDefinition, UiBackend,
};

use super::*;

#[derive(Debug)]
struct NoopFeed;

impl ChangeFeed for NoopFeed {
    fn drain(&self) -> Result<painit_core::VaultChangeBatch, String> {
        Ok(painit_core::VaultChangeBatch::default())
    }

    fn wait_changed(&self, _timeout: Duration) -> Result<painit_core::VaultChangeBatch, String> {
        Ok(painit_core::VaultChangeBatch::default())
    }

    fn reseed_known_notes(&self, _notes: &[NotePath]) {}
}

#[derive(Debug, Default)]
struct CountingBackend {
    notes: Mutex<BTreeMap<NotePath, (String, painit_core::FileFingerprint)>>,
    attachments: Mutex<BTreeMap<String, String>>,
    cache: Mutex<Option<painit_core::IndexCacheSnapshot>>,
    read_calls: Mutex<Vec<NotePath>>,
}

impl CountingBackend {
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
}

impl UiBackend for CountingBackend {
    fn create_vault(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    fn scan_vault(&self, _root: &Path) -> Result<Vec<NotePath>, BackendError> {
        Ok(self.notes.lock().unwrap().keys().cloned().collect())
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
            attachments: Vec::new(),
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
        let entry = {
            let mut notes = self.notes.lock().unwrap();
            notes.remove(from).ok_or_else(|| BackendError::NotFound {
                path: from.to_path_buf(),
            })?
        };
        self.notes.lock().unwrap().insert(to.clone(), entry);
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

    fn run_plugin_command(
        &self,
        _id: &PluginId,
        _command: &painit_core::CommandId,
    ) -> Result<(), BackendError> {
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

/// A warm cache leaves bodies unloaded. Refreshing the sidebars must not read
/// them on the UI thread, and an unchanged key must not read them again.
#[gpui::test]
fn sidebar_refreshes_read_unhydrated_bodies_off_the_ui_thread_once(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::session::{Session, load_vault};

    let backend = Arc::new(CountingBackend::default());
    backend.insert("Topic.md", "# Topic\n", 1);
    backend.insert(
        "Alpha.md",
        "---\nstatus: draft\n---\nAlpha refers to topic here.\n",
        2,
    );
    backend.insert(
        "Beta.md",
        "---\nstatus: done\n---\nBeta mentions topic too.\n",
        3,
    );
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");
    let cold = load_vault(backend_dyn.as_ref(), root.clone()).expect("cold snapshot");
    assert_eq!(cold.cache_stats.parsed, 3);
    let _ = backend.take_read_calls();
    let warm = load_vault(backend_dyn.as_ref(), root).expect("warm snapshot");
    assert_eq!(warm.cache_stats.stat_hits, 3);
    assert!(backend.take_read_calls().is_empty());

    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).expect("apply snapshot");
    assert_eq!(session.unloaded_note_paths().len(), 3);
    let topic = NoteId::new("Topic.md").expect("topic");
    session.open_note(topic.clone()).expect("open topic");
    let _ = backend.take_read_calls();

    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, Arc::clone(&backend_dyn));
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.right_visible = true;
        view.note_pane = NotePane::Backlinks;
        view
    });
    view.update(cx, |view, cx| {
        view.refresh_sidebar_cache_in_background(cx);
        assert!(view.sidebar_cache.mentions.incoming_pending.is_some());
    });
    assert!(
        backend.take_read_calls().is_empty(),
        "the UI thread must not read note bodies"
    );
    cx.run_until_parked();
    let reads = backend.take_read_calls();
    assert_eq!(
        reads.len(),
        2,
        "background job reads both source notes: {reads:?}"
    );
    view.read_with(cx, |view, _| {
        assert!(view.sidebar_cache.mentions.incoming_pending.is_none());
        assert!(view.sidebar_cache.mentions.incoming_key.is_some());
        assert_eq!(view.sidebar_cache.mentions.incoming.count, 2);
    });

    // An unchanged key does not read or scan again.
    view.update(cx, |view, cx| {
        view.refresh_sidebar_cache_in_background(cx);
    });
    cx.run_until_parked();
    assert!(
        backend.take_read_calls().is_empty(),
        "an unchanged key must not read bodies again"
    );
    view.read_with(cx, |view, _| {
        assert_eq!(view.sidebar_cache.mentions.incoming.count, 2);
    });

    // All properties hydrates in its own background job too.
    view.update(cx, |view, cx| {
        view.note_pane = NotePane::AllProperties;
        view.refresh_sidebar_cache_in_background(cx);
        assert!(view.sidebar_cache.all_properties_pending.is_some());
    });
    assert!(backend.take_read_calls().is_empty());
    cx.run_until_parked();
    let reads = backend.take_read_calls();
    assert_eq!(
        reads.len(),
        2,
        "all properties reads both unhydrated notes: {reads:?}"
    );
    view.read_with(cx, |view, _| {
        assert!(view.sidebar_cache.all_properties_pending.is_none());
        let status = view
            .sidebar_cache
            .all_properties
            .iter()
            .find(|entry| entry.key == "status")
            .expect("status property");
        assert_eq!(status.count, 2);
    });
    view.update(cx, |view, cx| {
        view.refresh_sidebar_cache_in_background(cx);
    });
    cx.run_until_parked();
    assert!(
        backend.take_read_calls().is_empty(),
        "cached all properties does not read again"
    );
}
