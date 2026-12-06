//! Debounced filesystem watcher for open vault directories.
//!
//! The watcher runs on a dedicated thread: the kernel backend pushes raw
//! [`notify`] events into a channel, and a coalescing worker turns bursts into
//! typed [`VaultChange`] values. The UI thread only drains a mutex-protected
//! buffer, so no lock is ever held across an `.await` point and no filesystem
//! call runs on the render path.
//!
//! Rename events are paired by the backend's tracker cookie when available and
//! fall back to FIFO pairing otherwise. Directory renames rewrite the prefixes
//! of notes seeded through [`VaultWatcher::with_known_notes`].

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use dvoix_core::{NotePath, VaultChange, VaultChangeSource, VaultError};
use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tracing::warn;

use crate::error::PlatformError;

/// Configuration for [`VaultWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatcherOptions {
    debounce: Duration,
}

impl WatcherOptions {
    /// Creates watcher options with the given quiet period.
    ///
    /// A burst of events is flushed once no new event arrives for `debounce`.
    /// A zero duration flushes every event individually.
    #[must_use]
    pub const fn new(debounce: Duration) -> Self {
        Self { debounce }
    }

    /// Returns the configured quiet period.
    #[must_use]
    pub const fn debounce(&self) -> Duration {
        self.debounce
    }
}

impl Default for WatcherOptions {
    fn default() -> Self {
        Self {
            debounce: Duration::from_millis(150),
        }
    }
}

/// Coalesced change buffer shared between the worker and the UI thread.
#[derive(Debug, Default)]
struct WatcherBuffer {
    state: Mutex<BufferState>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct BufferState {
    changes: Vec<VaultChange>,
    error: Option<String>,
}

impl WatcherBuffer {
    fn lock(&self) -> std::sync::MutexGuard<'_, BufferState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn push_changes(&self, changes: Vec<VaultChange>) {
        if changes.is_empty() {
            return;
        }
        let mut state = self.lock();
        state.changes.extend(changes);
        drop(state);
        self.changed.notify_all();
    }

    fn record_error(&self, message: String) {
        let mut state = self.lock();
        state.error = Some(message);
        drop(state);
        self.changed.notify_all();
    }

    fn drain(&self) -> Result<Vec<VaultChange>, VaultError> {
        let mut state = self.lock();
        if let Some(message) = state.error.take() {
            return Err(vault_io(message));
        }
        Ok(std::mem::take(&mut state.changes))
    }

    fn wait(&self, timeout: Duration) -> Result<Vec<VaultChange>, VaultError> {
        let mut state = self.lock();
        loop {
            if state.error.is_some() || !state.changes.is_empty() {
                break;
            }
            let (next, outcome) = self
                .changed
                .wait_timeout(state, timeout)
                .map_err(|_| vault_io("vault watcher buffer lock was poisoned".to_owned()))?;
            state = next;
            if outcome.timed_out() {
                break;
            }
        }
        drop(state);
        self.drain()
    }
}

/// Raw message sent from the notify callback to the debounce worker.
#[derive(Debug)]
enum RawMessage {
    Event(Event),
    Error(String),
}

/// Pending state for one note inside a debounce batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingChange {
    Created,
    Modified,
    Removed,
}

/// Coalesces raw notify events from a single debounce window.
#[derive(Debug, Default)]
struct BatchAccumulator {
    queued_rename_from: VecDeque<PendingRenameFrom>,
    tracked_rename_from: BTreeMap<usize, PendingRenameFrom>,
    renames: BTreeSet<(NotePath, NotePath)>,
    states: BTreeMap<NotePath, PendingChange>,
}

#[derive(Debug, Clone)]
struct PendingRenameFrom {
    path: PathBuf,
    note: Option<NotePath>,
}

impl BatchAccumulator {
    fn apply_event(&mut self, root: &Path, known: &mut HashSet<NotePath>, event: &Event) {
        match event.kind {
            EventKind::Create(_) => {
                for path in &event.paths {
                    if let Some(note) = note_path_from_event(root, path) {
                        self.mark(known, note, PendingChange::Created);
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(mode)) => {
                self.apply_rename(root, known, &event.paths, mode, event.tracker());
            }
            EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Other) => {
                for path in &event.paths {
                    if let Some(note) = note_path_from_event(root, path) {
                        self.mark(known, note, PendingChange::Modified);
                    }
                }
            }
            EventKind::Remove(_) => {
                for path in &event.paths {
                    if let Some(note) = note_path_from_event(root, path) {
                        self.mark(known, note, PendingChange::Removed);
                    }
                }
            }
            EventKind::Access(_)
            | EventKind::Any
            | EventKind::Other
            | EventKind::Modify(ModifyKind::Metadata(_)) => {}
        }
    }

    fn apply_rename(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
        paths: &[PathBuf],
        mode: RenameMode,
        tracker: Option<usize>,
    ) {
        match mode {
            RenameMode::Both => {
                if let [from, to] = paths {
                    self.clear_pending_from(tracker, from);
                    if is_directory(to) {
                        self.rename_directory(root, known, from, to);
                        self.import_directory(root, known, to);
                    } else if let Some(to_note) = note_path_from_event(root, to) {
                        if let Some(from_note) = note_path_from_event(root, from) {
                            self.record_rename(known, from_note, to_note);
                        }
                    } else if let Some(from_note) = note_path_from_event(root, from) {
                        self.mark(known, from_note, PendingChange::Removed);
                    } else if directory_prefix(root, from).is_some() {
                        self.remove_directory(root, known, from);
                    } else {
                        // Temporary or otherwise non-note path outside the vault.
                    }
                }
            }
            RenameMode::From => {
                let Some(path) = paths.first() else {
                    return;
                };
                let pending = PendingRenameFrom {
                    path: path.clone(),
                    note: note_path_from_event(root, path),
                };
                if let Some(tracker) = tracker {
                    self.tracked_rename_from.insert(tracker, pending);
                } else {
                    self.queued_rename_from.push_back(pending);
                }
            }
            RenameMode::To => {
                let Some(to_path) = paths.first() else {
                    return;
                };
                let to_note = note_path_from_event(root, to_path);
                if let Some(pending) = self.take_pending_from(tracker) {
                    if is_directory(to_path) {
                        self.rename_directory(root, known, &pending.path, to_path);
                        self.import_directory(root, known, to_path);
                    } else if let Some(from_note) = pending.note {
                        if let Some(to_note) = to_note {
                            self.record_rename(known, from_note, to_note);
                        } else {
                            self.mark(known, from_note, PendingChange::Removed);
                        }
                    } else if let Some(to_note) = to_note {
                        let change = if known.contains(&to_note) {
                            PendingChange::Modified
                        } else {
                            PendingChange::Created
                        };
                        self.mark(known, to_note, change);
                    } else if directory_prefix(root, &pending.path).is_some() {
                        self.remove_directory(root, known, &pending.path);
                    }
                } else if is_directory(to_path) {
                    // The matching From event may have landed in a previous
                    // debounce window. Importing the directory's notes keeps
                    // split directory moves from disappearing.
                    self.import_directory(root, known, to_path);
                } else if let Some(to_note) = to_note {
                    // Atomic saves replace the target through a temporary file,
                    // which backends report as a standalone rename target.
                    let change = if known.contains(&to_note) {
                        PendingChange::Modified
                    } else {
                        PendingChange::Created
                    };
                    self.mark(known, to_note, change);
                }
            }
            RenameMode::Any | RenameMode::Other => {
                for path in paths {
                    if let Some(note) = note_path_from_event(root, path) {
                        self.mark(known, note, PendingChange::Modified);
                    }
                }
            }
        }
    }

    fn take_pending_from(&mut self, tracker: Option<usize>) -> Option<PendingRenameFrom> {
        if let Some(tracker) = tracker {
            return self.tracked_rename_from.remove(&tracker);
        }
        self.queued_rename_from.pop_front()
    }

    fn clear_pending_from(&mut self, tracker: Option<usize>, from: &Path) {
        if let Some(tracker) = tracker {
            self.tracked_rename_from.remove(&tracker);
        }
        if let Some(index) = self
            .queued_rename_from
            .iter()
            .position(|pending| pending.path == from)
        {
            self.queued_rename_from.remove(index);
        }
    }

    fn rename_directory(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
        from_dir: &Path,
        to_dir: &Path,
    ) {
        let Some(from_prefix) = directory_prefix(root, from_dir) else {
            return;
        };
        let Some(to_prefix) = directory_prefix(root, to_dir) else {
            self.remove_directory(root, known, from_dir);
            return;
        };
        if from_prefix == to_prefix {
            return;
        }

        let moved: Vec<NotePath> = known
            .iter()
            .filter(|note| note.as_str().starts_with(&from_prefix))
            .cloned()
            .collect();
        for note in moved {
            let Some(suffix) = note.as_str().strip_prefix(&from_prefix) else {
                continue;
            };
            let candidate = format!("{to_prefix}{suffix}");
            if let Ok(to_note) = NotePath::parse(&candidate) {
                self.record_rename(known, note, to_note);
            }
        }
    }

    fn remove_directory(&mut self, root: &Path, known: &mut HashSet<NotePath>, directory: &Path) {
        let Some(prefix) = directory_prefix(root, directory) else {
            return;
        };
        let removed: Vec<NotePath> = known
            .iter()
            .filter(|note| note.as_str().starts_with(&prefix))
            .cloned()
            .collect();
        for note in removed {
            self.mark(known, note, PendingChange::Removed);
        }
    }

    fn import_directory(&mut self, root: &Path, known: &mut HashSet<NotePath>, directory: &Path) {
        let Some(prefix) = directory_prefix(root, directory) else {
            return;
        };
        let vault = match crate::FsVault::new(directory) {
            Ok(vault) => vault,
            Err(error) => {
                warn!(
                    path = %directory.display(),
                    %error,
                    "vault watcher could not import renamed directory"
                );
                return;
            }
        };
        let report = match vault.scan_report() {
            Ok(report) => report,
            Err(error) => {
                warn!(
                    path = %directory.display(),
                    %error,
                    "vault watcher could not scan renamed directory"
                );
                return;
            }
        };
        for diagnostic in report.diagnostics() {
            warn!(
                path = %diagnostic.path().display(),
                kind = diagnostic.kind().label(),
                message = diagnostic.message(),
                "vault watcher directory import diagnostic"
            );
        }

        let imported: Vec<NotePath> = report
            .notes()
            .iter()
            .filter_map(|note| {
                let candidate = format!("{prefix}{}", note.as_str());
                NotePath::parse(&candidate).ok()
            })
            .filter(|note| !known.contains(note))
            .collect();
        for note in imported {
            self.mark(known, note, PendingChange::Created);
        }
    }

    fn record_rename(&mut self, known: &mut HashSet<NotePath>, from: NotePath, to: NotePath) {
        if from == to {
            return;
        }
        known.remove(&from);
        known.insert(to.clone());
        self.states.remove(&from);
        self.states.remove(&to);
        self.renames.insert((from, to));
    }

    fn mark(&mut self, known: &mut HashSet<NotePath>, note: NotePath, change: PendingChange) {
        match change {
            PendingChange::Created => {
                known.insert(note.clone());
                let entry = self.states.entry(note).or_insert(PendingChange::Created);
                if *entry == PendingChange::Removed {
                    *entry = PendingChange::Created;
                }
            }
            PendingChange::Modified => {
                let existed = known.contains(&note);
                known.insert(note.clone());
                let entry = self.states.entry(note).or_insert(if existed {
                    PendingChange::Modified
                } else {
                    PendingChange::Created
                });
                if *entry == PendingChange::Removed {
                    *entry = PendingChange::Created;
                }
            }
            PendingChange::Removed => {
                known.remove(&note);
                match self.states.get(&note) {
                    Some(PendingChange::Created | PendingChange::Removed) => {
                        self.states.remove(&note);
                    }
                    Some(PendingChange::Modified) | None => {
                        self.states.insert(note, PendingChange::Removed);
                    }
                }
            }
        }
    }

    fn finish(&mut self, root: &Path, known: &mut HashSet<NotePath>) -> Vec<VaultChange> {
        let mut pending: Vec<PendingRenameFrom> = std::mem::take(&mut self.queued_rename_from)
            .into_iter()
            .collect();
        pending.extend(std::mem::take(&mut self.tracked_rename_from).into_values());
        for PendingRenameFrom { path, note } in pending {
            if let Some(note) = note {
                self.mark(known, note, PendingChange::Removed);
            } else {
                self.remove_directory(root, known, &path);
            }
        }

        let mut changes = Vec::with_capacity(self.renames.len() + self.states.len());
        for (from, to) in std::mem::take(&mut self.renames) {
            changes.push(VaultChange::Renamed { from, to });
        }
        for (path, change) in std::mem::take(&mut self.states) {
            changes.push(match change {
                PendingChange::Created => VaultChange::Created { path },
                PendingChange::Modified => VaultChange::Modified { path },
                PendingChange::Removed => VaultChange::Removed { path },
            });
        }
        changes
    }
}

fn flush_events(root: &Path, known: &mut HashSet<NotePath>, events: &[Event]) -> Vec<VaultChange> {
    let mut accumulator = BatchAccumulator::default();
    for event in events {
        accumulator.apply_event(root, known, event);
    }
    accumulator.finish(root, known)
}

fn note_path_from_event(root: &Path, path: &Path) -> Option<NotePath> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let relative = relative.to_str()?;
    let note = NotePath::parse(relative).ok()?;
    if note
        .as_str()
        .split('/')
        .any(|component| component == ".git" || component == ".dvoix")
    {
        return None;
    }
    Some(note)
}

fn directory_prefix(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let relative = relative.to_str()?.replace('\\', "/");
    if relative
        .split('/')
        .any(|component| component == ".git" || component == ".dvoix")
    {
        return None;
    }
    if relative.ends_with('/') {
        Some(relative)
    } else {
        Some(format!("{relative}/"))
    }
}

fn is_directory(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn spawn_watcher_worker(
    root: PathBuf,
    receiver: Receiver<RawMessage>,
    buffer: Arc<WatcherBuffer>,
    debounce: Duration,
    mut known: HashSet<NotePath>,
) -> Result<JoinHandle<()>, PlatformError> {
    thread::Builder::new()
        .name("dvoix-vault-watcher".to_owned())
        .spawn(move || {
            while let Ok(first) = receiver.recv() {
                let mut batch = Vec::new();
                let mut disconnected = false;
                match first {
                    RawMessage::Event(event) => batch.push(event),
                    RawMessage::Error(message) => buffer.record_error(message),
                }

                loop {
                    match receiver.recv_timeout(debounce) {
                        Ok(RawMessage::Event(event)) => batch.push(event),
                        Ok(RawMessage::Error(message)) => buffer.record_error(message),
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }

                if !batch.is_empty() {
                    buffer.push_changes(flush_events(&root, &mut known, &batch));
                }
                if disconnected {
                    break;
                }
            }
        })
        .map_err(|error| PlatformError::io("spawn vault watcher worker", &error))
}

/// Debounced recursive watcher for a vault directory.
pub struct VaultWatcher {
    watcher: Option<RecommendedWatcher>,
    worker: Option<JoinHandle<()>>,
    buffer: Arc<WatcherBuffer>,
    root: PathBuf,
}

impl VaultWatcher {
    /// Starts watching an existing vault directory.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::InvalidVaultRoot`] when `root` is not a
    /// directory, [`PlatformError::WatcherUnavailable`] when the operating
    /// system backend cannot be created, and [`PlatformError::Io`] when the
    /// root cannot be resolved or the worker thread cannot start.
    pub fn new(root: impl AsRef<Path>, options: WatcherOptions) -> Result<Self, PlatformError> {
        Self::with_known_notes(root, std::iter::empty(), options)
    }

    /// Starts watching an existing vault with an initial set of known notes.
    ///
    /// Seeding the notes already present in the vault lets later atomic saves be
    /// reported as [`VaultChange::Modified`] instead of
    /// [`VaultChange::Created`]. Pass the paths returned by
    /// [`crate::FsVault::scan_report`] or the loaded vault index.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::InvalidVaultRoot`] when `root` is not a
    /// directory, [`PlatformError::WatcherUnavailable`] when the operating
    /// system backend cannot be created, and [`PlatformError::Io`] when the
    /// root cannot be resolved or the worker thread cannot start.
    pub fn with_known_notes(
        root: impl AsRef<Path>,
        known_notes: impl IntoIterator<Item = NotePath>,
        options: WatcherOptions,
    ) -> Result<Self, PlatformError> {
        let root = root.as_ref();
        let metadata = fs::metadata(root)
            .map_err(|error| PlatformError::io("read vault root metadata", &error))?;
        if !metadata.is_dir() {
            return Err(PlatformError::InvalidVaultRoot {
                path: root.to_path_buf(),
                reason: "vault root must be a directory",
            });
        }
        let root = fs::canonicalize(root)
            .map_err(|error| PlatformError::io("resolve vault root", &error))?;

        let buffer = Arc::new(WatcherBuffer::default());
        let (sender, receiver) = mpsc::channel();
        let handler = move |result: notify::Result<Event>| {
            let message = match result {
                Ok(event) => RawMessage::Event(event),
                Err(error) => RawMessage::Error(error.to_string()),
            };
            if sender.send(message).is_err() {
                // The worker has already stopped; dropping the watcher is in progress.
            }
        };

        let mut watcher = notify::recommended_watcher(handler).map_err(|error| {
            PlatformError::WatcherUnavailable {
                message: error.to_string(),
            }
        })?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|error| PlatformError::WatcherUnavailable {
                message: error.to_string(),
            })?;

        let worker = spawn_watcher_worker(
            root.clone(),
            receiver,
            Arc::clone(&buffer),
            options.debounce(),
            known_notes.into_iter().collect(),
        )?;

        Ok(Self {
            watcher: Some(watcher),
            worker: Some(worker),
            buffer,
            root,
        })
    }

    /// Returns the canonical watched vault root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Drains all changes observed since the previous call.
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::Io`] when the backend reported a terminal failure.
    pub fn drain_changes(&self) -> Result<Vec<VaultChange>, VaultError> {
        self.buffer.drain()
    }

    /// Waits up to `timeout` for the next debounced batch, then drains it.
    ///
    /// A timeout without changes returns an empty vector. This helper is
    /// intended for startup tests and for workers that prefer blocking over
    /// polling; the UI thread should normally call [`Self::drain_changes`].
    ///
    /// # Errors
    ///
    /// Returns [`VaultError::Io`] when the backend reported a terminal failure
    /// or the internal buffer lock was poisoned.
    pub fn wait_for_change(&self, timeout: Duration) -> Result<Vec<VaultChange>, VaultError> {
        self.buffer.wait(timeout)
    }
}

impl fmt::Debug for VaultWatcher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VaultWatcher")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl VaultChangeSource for VaultWatcher {
    fn drain_changes(&self) -> Result<Vec<VaultChange>, VaultError> {
        Self::drain_changes(self)
    }
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        // Dropping the backend stops event delivery, which disconnects the
        // channel and lets the worker finish without a separate stop flag.
        self.watcher.take();
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            warn!("vault watcher worker panicked");
        }
    }
}

fn vault_io(message: String) -> VaultError {
    VaultError::Io(std::io::Error::other(message))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;

    use dvoix_core::{NotePath, VaultChange};
    use tempfile::TempDir;

    use super::{VaultWatcher, WatcherOptions};

    fn note(path: &str) -> NotePath {
        NotePath::parse(path).expect("test note path should parse")
    }

    #[test]
    fn batch_coalesces_create_modify_and_remove() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let note_file = root.join("note.md");
        fs::write(&note_file, "hello").expect("note");

        let event = |kind| notify::Event {
            kind,
            paths: vec![note_file.clone()],
            attrs: notify::event::EventAttributes::default(),
        };
        let events = vec![
            event(notify::EventKind::Create(notify::event::CreateKind::File)),
            event(notify::EventKind::Modify(notify::event::ModifyKind::Data(
                notify::event::DataChange::Content,
            ))),
        ];
        let changes = super::flush_events(root, &mut HashSet::new(), &events);
        assert_eq!(
            changes,
            vec![VaultChange::Created {
                path: note("note.md")
            }]
        );

        let removal = vec![event(notify::EventKind::Remove(
            notify::event::RemoveKind::File,
        ))];
        assert_eq!(
            super::flush_events(root, &mut HashSet::new(), &removal),
            vec![VaultChange::Removed {
                path: note("note.md")
            }]
        );
    }

    #[test]
    fn batch_pairs_rename_events_into_one_change() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let from_file = root.join("from.md");
        let to_file = root.join("to.md");
        fs::write(&from_file, "content").expect("source file");

        let event = |mode, paths| notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(mode)),
            paths,
            attrs: notify::event::EventAttributes::default(),
        };
        let events = vec![
            event(notify::event::RenameMode::From, vec![from_file.clone()]),
            event(notify::event::RenameMode::To, vec![to_file.clone()]),
            event(notify::event::RenameMode::Both, vec![from_file, to_file]),
        ];

        assert_eq!(
            super::flush_events(root, &mut HashSet::new(), &events),
            vec![VaultChange::Renamed {
                from: note("from.md"),
                to: note("to.md"),
            }]
        );
    }

    #[test]
    fn batch_pairs_concurrent_renames_by_tracker() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let event = |mode, paths, tracker: Option<usize>| {
            let mut attrs = notify::event::EventAttributes::default();
            if let Some(tracker) = tracker {
                attrs.set_tracker(tracker);
            }
            notify::Event {
                kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(mode)),
                paths,
                attrs,
            }
        };
        let a = root.join("a.md");
        let b = root.join("b.md");
        let x = root.join("x.md");
        let y = root.join("y.md");
        let events = vec![
            event(notify::event::RenameMode::From, vec![a.clone()], Some(1)),
            event(notify::event::RenameMode::From, vec![b.clone()], Some(2)),
            event(notify::event::RenameMode::To, vec![y.clone()], Some(2)),
            event(notify::event::RenameMode::To, vec![x.clone()], Some(1)),
            event(notify::event::RenameMode::Both, vec![a, x], Some(1)),
            event(notify::event::RenameMode::Both, vec![b, y], Some(2)),
        ];

        assert_eq!(
            super::flush_events(root, &mut HashSet::new(), &events),
            vec![
                VaultChange::Renamed {
                    from: note("a.md"),
                    to: note("x.md"),
                },
                VaultChange::Renamed {
                    from: note("b.md"),
                    to: note("y.md"),
                },
            ]
        );
    }

    #[test]
    fn batch_pairs_concurrent_renames_without_trackers_in_order() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let event = |mode, paths| notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(mode)),
            paths,
            attrs: notify::event::EventAttributes::default(),
        };
        let events = vec![
            event(notify::event::RenameMode::From, vec![root.join("a.md")]),
            event(notify::event::RenameMode::From, vec![root.join("b.md")]),
            event(notify::event::RenameMode::To, vec![root.join("x.md")]),
            event(notify::event::RenameMode::To, vec![root.join("y.md")]),
        ];

        assert_eq!(
            super::flush_events(root, &mut HashSet::new(), &events),
            vec![
                VaultChange::Renamed {
                    from: note("a.md"),
                    to: note("x.md"),
                },
                VaultChange::Renamed {
                    from: note("b.md"),
                    to: note("y.md"),
                },
            ]
        );
    }

    #[test]
    fn batch_rewrites_known_notes_for_directory_rename() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir(root.join("renamed")).expect("renamed directory");
        let from_file = root.join("folder");
        let to_file = root.join("renamed");
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::Both,
            )),
            paths: vec![from_file, to_file],
            attrs: notify::event::EventAttributes::default(),
        };
        let mut known = HashSet::from([
            note("folder/one.md"),
            note("folder/two.md"),
            note("elsewhere.md"),
        ]);

        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![
                VaultChange::Renamed {
                    from: note("folder/one.md"),
                    to: note("renamed/one.md"),
                },
                VaultChange::Renamed {
                    from: note("folder/two.md"),
                    to: note("renamed/two.md"),
                },
            ]
        );
        assert!(!known.contains(&note("folder/one.md")));
        assert!(known.contains(&note("renamed/one.md")));
        assert!(known.contains(&note("elsewhere.md")));
    }

    #[test]
    fn batch_removes_known_notes_for_directory_removal() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::From,
            )),
            paths: vec![root.join("folder")],
            attrs: notify::event::EventAttributes::default(),
        };
        let mut known = HashSet::from([note("folder/one.md"), note("elsewhere.md")]);

        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Removed {
                path: note("folder/one.md"),
            }]
        );
        assert!(!known.contains(&note("folder/one.md")));
        assert!(known.contains(&note("elsewhere.md")));
    }

    #[test]
    fn batch_removes_known_notes_when_directory_moves_out_of_vault() {
        let directory = TempDir::new().expect("temporary vault");
        let outside = TempDir::new().expect("outside directory");
        let root = directory.path();
        fs::create_dir(outside.path().join("moved")).expect("outside moved directory");
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::Both,
            )),
            paths: vec![root.join("moved"), outside.path().join("moved")],
            attrs: notify::event::EventAttributes::default(),
        };
        let mut known = HashSet::from([note("moved/note.md"), note("elsewhere.md")]);

        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Removed {
                path: note("moved/note.md"),
            }]
        );
        assert!(!known.contains(&note("moved/note.md")));
        assert!(known.contains(&note("elsewhere.md")));
    }

    #[test]
    fn batch_removes_note_moved_out_of_vault() {
        let directory = TempDir::new().expect("temporary vault");
        let outside = TempDir::new().expect("outside directory");
        let root = directory.path();
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::Both,
            )),
            paths: vec![root.join("note.md"), outside.path().join("note.md")],
            attrs: notify::event::EventAttributes::default(),
        };
        let mut known = HashSet::from([note("note.md")]);

        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Removed {
                path: note("note.md"),
            }]
        );
        assert!(known.is_empty());
    }

    #[test]
    fn batch_imports_directory_moved_into_vault() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir(root.join("incoming")).expect("incoming directory");
        fs::write(root.join("incoming/note.md"), "note").expect("incoming note");
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::To,
            )),
            paths: vec![root.join("incoming")],
            attrs: notify::event::EventAttributes::default(),
        };
        let mut known = HashSet::new();

        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Created {
                path: note("incoming/note.md"),
            }]
        );
        assert!(known.contains(&note("incoming/note.md")));
    }

    #[test]
    fn batch_imports_directory_after_split_rename() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let mut known = HashSet::from([note("old/note.md")]);
        let from_event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::From,
            )),
            paths: vec![root.join("old")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&from_event)),
            vec![VaultChange::Removed {
                path: note("old/note.md"),
            }]
        );

        fs::create_dir(root.join("new")).expect("new directory");
        fs::write(root.join("new/note.md"), "note").expect("moved note");
        let to_event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::To,
            )),
            paths: vec![root.join("new")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&to_event)),
            vec![VaultChange::Created {
                path: note("new/note.md"),
            }]
        );
    }

    #[test]
    fn batch_drops_notes_created_and_removed_in_one_window() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let note_file = root.join("ephemeral.md");
        let event = |kind| notify::Event {
            kind,
            paths: vec![note_file.clone()],
            attrs: notify::event::EventAttributes::default(),
        };
        let events = [
            event(notify::EventKind::Create(notify::event::CreateKind::File)),
            event(notify::EventKind::Remove(notify::event::RemoveKind::File)),
        ];

        assert_eq!(
            super::flush_events(root, &mut HashSet::new(), &events),
            Vec::new()
        );
    }

    #[test]
    fn standalone_rename_target_is_created_or_modified() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        let target = root.join("note.md");
        let event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::To,
            )),
            paths: vec![target],
            attrs: notify::event::EventAttributes::default(),
        };

        let mut known = HashSet::new();
        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Created {
                path: note("note.md")
            }]
        );
        assert!(known.contains(&note("note.md")));

        let mut known = HashSet::from([note("note.md")]);
        assert_eq!(
            super::flush_events(root, &mut known, std::slice::from_ref(&event)),
            vec![VaultChange::Modified {
                path: note("note.md")
            }]
        );
    }

    #[test]
    fn watcher_reports_created_and_removed_notes() {
        let directory = TempDir::new().expect("temporary vault");
        let watcher = VaultWatcher::new(
            directory.path(),
            WatcherOptions::new(std::time::Duration::from_millis(50)),
        )
        .expect("watcher should start");

        let note_path = directory.path().join("inbox.md");
        fs::write(&note_path, "# Inbox\n").expect("write note");

        wait_until(&watcher, |changes| {
            changes.iter().any(|change| {
                matches!(change, VaultChange::Created { path } if path.as_str() == "inbox.md")
            })
        });
        fs::remove_file(&note_path).expect("remove note");
        wait_until(&watcher, |changes| {
            changes.iter().any(|change| {
                matches!(change, VaultChange::Removed { path } if path.as_str() == "inbox.md")
            })
        });
    }

    fn wait_until(
        watcher: &VaultWatcher,
        predicate: impl Fn(&[VaultChange]) -> bool,
    ) -> Vec<VaultChange> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let changes = watcher
                .wait_for_change(std::time::Duration::from_millis(250))
                .expect("watcher should not fail");
            if predicate(&changes) {
                return changes;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for watcher event"
            );
        }
    }
}
