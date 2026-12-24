//! What embeds read from the vault, loaded off the UI thread and kept until
//! the file or its draft changes.
//!
//! Rendering asks on every frame and gets what is known right now. A missing
//! or outdated entry starts one background load, which repaints the windows
//! when it lands; until then an outdated value stays on screen.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, AsyncApp};
use painit_core::canvas::minimap::Minimap;

use super::{ParsedMarkdown, ReadingOptions, parse_note};
use crate::vault_files::{self, MAX_EMBED_BYTES};

/// What a `.canvas` embed has to draw.
#[derive(Debug, Clone)]
pub enum CanvasEmbed {
    /// The file is still being read.
    Loading,
    /// The file is missing, unreadable or has no cards.
    Empty,
    /// The picture.
    Ready(Arc<Minimap>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Note(PathBuf, String, ReadingOptions),
    Canvas(PathBuf, String),
    /// Where a vault file is on disk.
    Absolute(PathBuf, String),
    /// The same, only when a file is there.
    File(PathBuf, String),
}

#[derive(Debug, Clone)]
enum Value {
    Note(Arc<str>, Arc<ParsedMarkdown>),
    Canvas(Option<Arc<Minimap>>),
    Path(Option<PathBuf>),
}

#[derive(Debug, Default)]
struct Slot {
    value: Option<Value>,
    /// The draft revision `value` was made from; `0` is the file on disk.
    revision: u64,
    fresh: bool,
    /// The load in flight: its request number and revision.
    loading: Option<(u64, u64)>,
}

#[derive(Debug, Default)]
struct State {
    slots: HashMap<Key, Slot>,
    requests: u64,
}

/// The embed cache of one application window.
pub struct EmbedCache {
    app: AsyncApp,
    state: Rc<RefCell<State>>,
}

impl std::fmt::Debug for EmbedCache {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EmbedCache")
            .field("entries", &self.state.borrow().slots.len())
            .finish_non_exhaustive()
    }
}

impl EmbedCache {
    /// Creates an empty cache that loads on `app`'s executors.
    #[must_use]
    pub fn new(app: AsyncApp) -> Self {
        Self {
            app,
            state: Rc::default(),
        }
    }

    /// The parsed note at `path` under `root`, or `None` until first loaded.
    /// `draft` is the revision and text of unsaved edits, shown instead of the
    /// file.
    pub(crate) fn note(
        &self,
        root: &Path,
        path: &str,
        options: ReadingOptions,
        draft: Option<(u64, &str)>,
    ) -> Option<Arc<ParsedMarkdown>> {
        self.note_entry(root, path, options, draft)
            .map(|(_, parsed)| parsed)
    }

    /// The number of lines in the file at `path`, or `None` until loaded.
    pub(crate) fn note_lines(&self, root: &Path, path: &str) -> Option<usize> {
        self.note_entry(root, path, ReadingOptions::default(), None)
            .map(|(text, _)| text.split('\n').count())
    }

    fn note_entry(
        &self,
        root: &Path,
        path: &str,
        options: ReadingOptions,
        draft: Option<(u64, &str)>,
    ) -> Option<(Arc<str>, Arc<ParsedMarkdown>)> {
        let key = Key::Note(root.to_owned(), path.to_owned(), options);
        let revision = draft.map_or(0, |(revision, _)| revision);
        let value = self.fetch(key, revision, || {
            let draft: Option<Arc<str>> = draft.map(|(_, text)| text.into());
            let (root, path) = (root.to_owned(), path.to_owned());
            Box::new(move |previous| {
                let text = draft.unwrap_or_else(|| {
                    vault_files::read_text(&root, Path::new(&path), MAX_EMBED_BYTES)
                        .unwrap_or_default()
                        .into()
                });
                match previous {
                    // The same text keeps its parse, and with it the folds.
                    Some(Value::Note(old, parsed)) if old == text => Value::Note(old, parsed),
                    _ => {
                        let parsed = Arc::new(parse_note(&text, options));
                        Value::Note(text, parsed)
                    }
                }
            })
        });
        match value {
            Some(Value::Note(text, parsed)) => Some((text, parsed)),
            _ => None,
        }
    }

    /// The picture of the canvas at `path` under `root`.
    pub(crate) fn canvas(&self, root: &Path, path: &str) -> CanvasEmbed {
        let key = Key::Canvas(root.to_owned(), path.to_owned());
        let value = self.fetch(key, 0, || {
            let (root, path) = (root.to_owned(), path.to_owned());
            Box::new(move |_| {
                Value::Canvas(
                    vault_files::read_text(&root, Path::new(&path), MAX_EMBED_BYTES)
                        .and_then(|text| crate::canvas_view::minimap_of(&text))
                        .map(Arc::new),
                )
            })
        });
        match value {
            Some(Value::Canvas(Some(minimap))) => CanvasEmbed::Ready(minimap),
            Some(_) => CanvasEmbed::Empty,
            None => CanvasEmbed::Loading,
        }
    }

    /// [`vault_files::resolve`], answered off the UI thread.
    pub(crate) fn absolute(&self, root: &Path, path: &str) -> Option<PathBuf> {
        self.path(Key::Absolute(root.to_owned(), path.to_owned()), false)
    }

    /// Whether a file is at `path` under `root`; `false` until known.
    pub(crate) fn is_file(&self, root: &Path, path: &str) -> bool {
        self.path(Key::File(root.to_owned(), path.to_owned()), true)
            .is_some()
    }

    fn path(&self, key: Key, must_exist: bool) -> Option<PathBuf> {
        let (Key::Absolute(root, path) | Key::File(root, path)) = &key else {
            return None;
        };
        let (root, path) = (root.clone(), path.clone());
        let value = self.fetch(key, 0, || {
            Box::new(move |_| {
                Value::Path(
                    vault_files::resolve(&root, Path::new(&path))
                        .filter(|path| !must_exist || path.is_file()),
                )
            })
        });
        match value {
            Some(Value::Path(path)) => path,
            _ => None,
        }
    }

    /// Returns what `key` holds, and starts `loader` unless that is current.
    fn fetch(
        &self,
        key: Key,
        revision: u64,
        loader: impl FnOnce() -> Box<dyn FnOnce(Option<Value>) -> Value + Send>,
    ) -> Option<Value> {
        let mut state = self.state.borrow_mut();
        let request = state.requests.wrapping_add(1);
        let slot = state.slots.entry(key.clone()).or_default();
        let value = slot.value.clone();
        let current = slot.fresh && slot.revision == revision;
        if current || slot.loading.is_some_and(|(_, loading)| loading == revision) {
            return value;
        }
        slot.loading = Some((request, revision));
        state.requests = request;
        drop(state);
        let load = loader();
        let previous = value.clone();
        let task = self.app.background_spawn(async move { load(previous) });
        let state = Rc::downgrade(&self.state);
        self.app
            .spawn(async move |cx| {
                let loaded = task.await;
                let Some(state) = state.upgrade() else {
                    return;
                };
                {
                    let mut state = state.borrow_mut();
                    let Some(slot) = state.slots.get_mut(&key) else {
                        return;
                    };
                    if slot.loading != Some((request, revision)) {
                        return;
                    }
                    *slot = Slot {
                        value: Some(loaded),
                        revision,
                        fresh: true,
                        loading: None,
                    };
                }
                cx.refresh();
            })
            .detach();
        value
    }

    /// Marks what was read from any of `changed` vault paths as outdated. A
    /// path ending in `/` stands for everything under it.
    pub(crate) fn invalidate(&self, changed: &[String]) {
        let affects = |file: &str| {
            changed.iter().any(|path| {
                if path.ends_with('/') {
                    file.starts_with(path.as_str())
                } else {
                    file == path
                }
            })
        };
        let mut any = false;
        for (key, slot) in &mut self.state.borrow_mut().slots {
            let outdated = match key {
                Key::Note(_, path, _) | Key::Canvas(_, path) => affects(path),
                // A link may name a file by less than its path.
                Key::Absolute(..) | Key::File(..) => !changed.is_empty(),
            };
            if outdated {
                slot.fresh = false;
                slot.loading = None;
                any = true;
            }
        }
        if any {
            self.repaint();
        }
    }

    /// Marks everything as outdated, after changes whose paths are unknown.
    pub(crate) fn invalidate_all(&self) {
        let mut any = false;
        for slot in self.state.borrow_mut().slots.values_mut() {
            slot.fresh = false;
            slot.loading = None;
            any = true;
        }
        if any {
            self.repaint();
        }
    }

    /// Draws the windows again, so outdated entries are asked for. Deferred,
    /// as the caller may be in the middle of an update.
    fn repaint(&self) {
        self.app.spawn(async |cx| cx.refresh()).detach();
    }

    /// Forgets everything, when the vault closes.
    pub(crate) fn clear(&self) {
        self.state.borrow_mut().slots.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::TestAppContext;

    use super::{CanvasEmbed, EmbedCache, ReadingOptions};

    #[gpui::test]
    fn embeds_load_off_the_ui_thread_and_follow_the_file_and_its_draft(cx: &mut TestAppContext) {
        let vault = tempfile::tempdir().expect("vault");
        let root = vault.path();
        std::fs::create_dir(root.join("dir")).expect("folder");
        let file = root.join("dir/Note.md");
        std::fs::write(&file, "> [!tip]- Hidden\n> body\n").expect("note");
        std::fs::write(
            root.join("B.canvas"),
            r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":10,"height":10,"text":"a"}],"edges":[]}"#,
        )
        .expect("canvas");
        let cache = cx.update(|cx| EmbedCache::new(cx.to_async()));
        let options = ReadingOptions::default();
        let note = |draft| cache.note(root, "dir/Note.md", options, draft);
        let text = |draft| format!("{:?}", note(draft).map(|parsed| parsed.blocks().to_vec()));

        // Nothing is read on the calling thread.
        assert!(note(None).is_none());
        assert!(matches!(
            cache.canvas(root, "B.canvas"),
            CanvasEmbed::Loading
        ));
        assert!(!cache.is_file(root, "B.canvas"));
        cx.run_until_parked();
        assert!(matches!(
            cache.canvas(root, "B.canvas"),
            CanvasEmbed::Ready(_)
        ));
        assert!(cache.is_file(root, "B.canvas"));

        // One parse serves every frame, so the folds in it survive.
        let first = note(None).expect("loaded");
        assert!(Arc::ptr_eq(&first, &note(None).expect("cached")));
        cache.invalidate(&["dir/".to_owned()]);
        let _stale = note(None);
        cx.run_until_parked();
        assert!(Arc::ptr_eq(&first, &note(None).expect("unchanged")));

        std::fs::write(&file, "changed\n").expect("note");
        assert!(text(None).contains("Hidden"));
        cache.invalidate(&["dir/Note.md".to_owned()]);
        // The old parse stays up while the new one loads.
        assert!(text(None).contains("Hidden"));
        cx.run_until_parked();
        assert!(text(None).contains("changed"));

        let _old = note(Some((1, "draft one")));
        cx.run_until_parked();
        assert!(text(Some((1, "draft one"))).contains("draft one"));
        let _old = note(Some((2, "draft two")));
        cx.run_until_parked();
        assert!(text(Some((2, "draft two"))).contains("draft two"));
        let _old = note(None);
        cx.run_until_parked();
        assert!(text(None).contains("changed"));

        std::fs::remove_file(root.join("B.canvas")).expect("remove");
        cache.invalidate_all();
        let _stale = cache.canvas(root, "B.canvas");
        cx.run_until_parked();
        assert!(matches!(cache.canvas(root, "B.canvas"), CanvasEmbed::Empty));
    }
}
