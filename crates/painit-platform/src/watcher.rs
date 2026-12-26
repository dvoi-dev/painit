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
//!
//! Ordering guarantee: within one batch every [`VaultChange::Renamed`] comes
//! first, in the order the renames happened and with each rename reported once,
//! followed by the created, modified, and removed notes. Chains and rotations
//! are not collapsed, so the target of one rename may already have moved on by
//! the time it is applied. A rotation through a name that is not a note cannot
//! be expressed as renames and is reported as modified notes instead.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind, RenameMode};
use notify::{Event, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use painit_core::{
    NotePath, ResyncRequirement, VaultChange, VaultChangeBatch, VaultChangeSource, VaultError,
};
use tracing::warn;

use crate::error::PlatformError;
use crate::fs_vault::{ScanReport, is_hidden_vault_path};

/// Configuration for [`VaultWatcher`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatcherOptions {
    debounce: Duration,
    max_batch_delay: Duration,
    max_batch_events: usize,
    raw_channel_capacity: usize,
    max_buffered_changes: usize,
    rename_window_ttl: u8,
}

impl WatcherOptions {
    /// Creates watcher options with the given quiet period.
    ///
    /// A burst of events is flushed once no new event arrives for `debounce`.
    /// A zero duration flushes every event individually.
    #[must_use]
    pub const fn new(debounce: Duration) -> Self {
        Self {
            debounce,
            max_batch_delay: debounce.saturating_mul(10),
            max_batch_events: 1024,
            raw_channel_capacity: 4096,
            max_buffered_changes: 4096,
            rename_window_ttl: 3,
        }
    }

    /// Returns the configured quiet period.
    #[must_use]
    pub const fn debounce(&self) -> Duration {
        self.debounce
    }

    /// Returns how long one batch may collect events before it is forced out.
    #[must_use]
    pub const fn max_batch_delay(&self) -> Duration {
        self.max_batch_delay
    }

    /// Returns the maximum number of raw events in one batch.
    #[must_use]
    pub const fn max_batch_events(&self) -> usize {
        self.max_batch_events
    }

    /// Returns the bounded raw event channel capacity.
    #[must_use]
    pub const fn raw_channel_capacity(&self) -> usize {
        self.raw_channel_capacity
    }

    /// Returns the maximum number of buffered changes.
    #[must_use]
    pub const fn max_buffered_changes(&self) -> usize {
        self.max_buffered_changes
    }

    /// Returns how many debounce windows an unmatched rename source is kept.
    #[must_use]
    pub const fn rename_window_ttl(&self) -> u8 {
        self.rename_window_ttl
    }
}

impl Default for WatcherOptions {
    fn default() -> Self {
        Self::new(Duration::from_millis(150))
    }
}

/// Coalesced change buffer shared between the worker and the UI thread.
#[derive(Debug, Default)]
struct WatcherBuffer {
    state: Mutex<BufferState>,
    changed: Condvar,
}

/// Shortest wait for the target of a rename while nothing else happens.
const MIN_RENAME_WINDOW: Duration = Duration::from_millis(50);

/// Maximum number of retained watcher diagnostics per batch.
const MAX_BUFFERED_ERRORS: usize = 16;

#[derive(Debug, Default)]
struct BufferState {
    changes: VecDeque<VaultChange>,
    errors: VecDeque<String>,
    resync: ResyncRequirement,
    events_lost: bool,
}

impl WatcherBuffer {
    fn lock(&self) -> std::sync::MutexGuard<'_, BufferState> {
        match self.state.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn push_changes(&self, changes: Vec<VaultChange>, max_buffered: usize) {
        if changes.is_empty() {
            return;
        }
        let mut state = self.lock();
        if max_buffered > 0 && state.changes.len().saturating_add(changes.len()) > max_buffered {
            let available = max_buffered.saturating_sub(state.changes.len());
            state.changes.extend(changes.into_iter().take(available));
            state.resync = ResyncRequirement::Required;
        } else {
            state.changes.extend(changes);
        }
        drop(state);
        self.changed.notify_all();
    }

    fn record_error(&self, message: String) {
        let mut state = self.lock();
        if !state.errors.iter().any(|existing| existing == &message)
            && state.errors.len() < MAX_BUFFERED_ERRORS
        {
            state.errors.push_back(message);
        }
        drop(state);
        self.changed.notify_all();
    }

    fn mark_resync_required(&self) {
        let mut state = self.lock();
        state.resync = ResyncRequirement::Required;
        drop(state);
        self.changed.notify_all();
    }

    /// Remembers that events are missing until the worker has caught up.
    fn mark_events_lost(&self) {
        self.lock().events_lost = true;
    }

    fn take_events_lost(&self) -> bool {
        std::mem::take(&mut self.lock().events_lost)
    }

    fn take_batch(state: &mut BufferState) -> VaultChangeBatch {
        VaultChangeBatch {
            changes: state.changes.drain(..).collect(),
            errors: state.errors.drain(..).collect(),
            resync: std::mem::take(&mut state.resync),
        }
    }

    fn drain(&self) -> VaultChangeBatch {
        let mut state = self.lock();
        let batch = Self::take_batch(&mut state);
        drop(state);
        batch
    }

    fn wait(&self, timeout: Duration) -> VaultChangeBatch {
        let mut state = self.lock();
        loop {
            if state.resync == ResyncRequirement::Required
                || !state.changes.is_empty()
                || !state.errors.is_empty()
            {
                break;
            }
            let (next, outcome) = self
                .changed
                .wait_timeout(state, timeout)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state = next;
            if outcome.timed_out() {
                break;
            }
        }
        let batch = Self::take_batch(&mut state);
        drop(state);
        batch
    }
}

/// Raw message sent from the notify callback to the debounce worker.
#[derive(Debug)]
enum RawMessage {
    Event(Event),
    Error(String),
    /// Wakes the worker after [`WatcherBuffer::mark_events_lost`].
    EventsLost,
}

/// The system watcher, shared with the worker until [`VaultWatcher`] is dropped.
type SharedWatcher = Arc<Mutex<Option<RecommendedWatcher>>>;

/// Waits until every folder announced so far is watched.
///
/// The backend announces a new folder first and starts watching it afterwards.
/// It answers requests between two rounds, so an answer means the round is over.
fn wait_until_watched(watcher: &SharedWatcher) {
    let slot = watcher.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(Err(error)) = slot.as_ref().map(Watcher::watched_paths) {
        warn!(%error, "vault watcher did not confirm its folders");
    }
}

/// Watches every folder whose creation was among the lost events.
fn watch_again(watcher: &SharedWatcher, root: &Path) -> Result<(), notify::Error> {
    let mut slot = watcher.lock().unwrap_or_else(PoisonError::into_inner);
    slot.as_mut().map_or(Ok(()), |watcher| {
        watcher.watch(root, RecursiveMode::Recursive)
    })
}

/// Pending state for one note inside a debounce batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingChange {
    Created,
    Modified,
    Removed,
}

/// Coalesces raw notify events across debounce windows.
#[derive(Debug)]
struct BatchAccumulator {
    queued_rename_from: VecDeque<PendingRenameFrom>,
    tracked_rename_from: BTreeMap<usize, PendingRenameFrom>,
    /// Renames in event order.
    renames: Vec<(NotePath, NotePath)>,
    /// Notes renamed to a name that is not a note, keyed by that name.
    parked: BTreeMap<PathBuf, NotePath>,
    /// The `From`/`To` pairs handled already, which the backend may repeat as
    /// `Both`. Only the newest is kept without a tracker or past a flush.
    paired: Vec<(Option<usize>, PathBuf, PathBuf)>,
    states: BTreeMap<NotePath, PendingChange>,
    /// Folders whose notes have to be read from disk, because files that were
    /// there before the folder was watched have no events.
    new_folders: BTreeSet<PathBuf>,
    rename_window_ttl: u8,
}

/// Kind of filesystem entry a pending rename source refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingEntryKind {
    File,
    Directory,
    Unknown,
}

impl PendingEntryKind {
    const fn matches(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::File, Self::File)
                | (Self::Directory, Self::Directory)
                | (Self::Unknown, _)
                | (_, Self::Unknown)
        )
    }
}

#[derive(Debug, Clone)]
struct PendingRenameFrom {
    path: PathBuf,
    note: Option<NotePath>,
    kind: PendingEntryKind,
    windows_remaining: u8,
}

impl BatchAccumulator {
    fn new(rename_window_ttl: u8) -> Self {
        Self {
            queued_rename_from: VecDeque::new(),
            tracked_rename_from: BTreeMap::new(),
            renames: Vec::new(),
            parked: BTreeMap::new(),
            paired: Vec::new(),
            states: BTreeMap::new(),
            new_folders: BTreeSet::new(),
            rename_window_ttl: rename_window_ttl.max(1),
        }
    }
    fn apply_event(&mut self, root: &Path, known: &mut HashSet<NotePath>, event: &Event) {
        match event.kind {
            EventKind::Create(_) => {
                for path in &event.paths {
                    if is_directory(path) {
                        self.new_folders.insert(path.clone());
                    } else if let Some(note) = note_path_from_event(root, path) {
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
                    let repeated = self
                        .paired
                        .iter()
                        .position(|(cookie, paired_from, paired_to)| {
                            *cookie == tracker && paired_from == from && paired_to == to
                        })
                        .map(|index| self.paired.remove(index))
                        .is_some();
                    if !repeated {
                        self.clear_pending_from(tracker, from);
                        let from_note = note_path_from_event(root, from);
                        self.apply_move(root, known, from, from_note, to);
                    }
                }
            }
            RenameMode::From => {
                let Some(path) = paths.first() else {
                    return;
                };
                let note = note_path_from_event(root, path);
                let kind = if is_directory(path) {
                    PendingEntryKind::Directory
                } else if note.is_some() {
                    PendingEntryKind::File
                } else {
                    PendingEntryKind::Unknown
                };
                let pending = PendingRenameFrom {
                    path: path.clone(),
                    note,
                    kind,
                    windows_remaining: self.rename_window_ttl,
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
                let target_kind = if is_directory(to_path) {
                    PendingEntryKind::Directory
                } else if to_note.is_some() {
                    PendingEntryKind::File
                } else {
                    PendingEntryKind::Unknown
                };
                if let Some(pending) = self.take_pending_from(tracker, target_kind) {
                    self.apply_move(root, known, &pending.path, pending.note, to_path);
                    if tracker.is_none() {
                        self.paired.retain(|(cookie, ..)| cookie.is_some());
                    }
                    self.paired.push((tracker, pending.path, to_path.clone()));
                } else if is_directory(to_path) {
                    // The matching From event may have landed in a previous
                    // debounce window. Importing the directory's notes keeps
                    // split directory moves from disappearing.
                    self.new_folders.insert(to_path.clone());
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

    /// Applies a rename whose source and target are both known.
    fn apply_move(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
        from: &Path,
        from_note: Option<NotePath>,
        to: &Path,
    ) {
        // A folder that has already moved on is only recognizable by its notes.
        let moved_folder = is_directory(to)
            || (fs::symlink_metadata(to).is_err()
                && directory_prefix(root, from).is_some_and(|prefix| {
                    known.iter().any(|note| note.as_str().starts_with(&prefix))
                }));
        if moved_folder {
            self.rename_directory(root, known, from, to);
            if is_directory(to) {
                self.new_folders.insert(to.to_path_buf());
            }
            return;
        }
        match (from_note, note_path_from_event(root, to)) {
            (Some(from_note), Some(to_note)) => self.record_rename(known, from_note, to_note),
            (Some(from_note), None) => {
                self.mark(known, from_note.clone(), PendingChange::Removed);
                self.parked.insert(to.to_path_buf(), from_note);
            }
            (None, Some(to_note)) => {
                if let Some(origin) = self.parked.remove(from) {
                    self.unpark(known, origin, to_note);
                } else {
                    self.mark_written(known, to_note);
                }
            }
            (None, None) => {
                if let Some(origin) = self.parked.remove(from) {
                    self.parked.insert(to.to_path_buf(), origin);
                } else {
                    self.remove_directory(root, known, from);
                }
            }
        }
    }

    /// Completes a rename of `origin` to `to` by way of a non-note name.
    fn unpark(&mut self, known: &mut HashSet<NotePath>, origin: NotePath, to: NotePath) {
        if !known.contains(&origin) {
            if self.states.get(&origin) != Some(&PendingChange::Removed) {
                self.mark_written(known, to);
            } else if origin == to {
                known.insert(to.clone());
                self.states.insert(to, PendingChange::Modified);
            } else {
                self.record_rename(known, origin, to);
            }
            return;
        }
        // Another note took the old name in the meantime. Renames cannot say
        // that, and applying them would overwrite one note with another.
        let mut target = origin;
        while let Some(index) = self.renames.iter().rposition(|(_, to)| *to == target) {
            let (from, taken) = self.renames.remove(index);
            self.states.insert(taken, PendingChange::Modified);
            known.insert(from.clone());
            self.states.insert(from.clone(), PendingChange::Modified);
            target = from;
        }
        self.mark_written(known, to);
    }

    /// Marks a note that now has new content on disk.
    fn mark_written(&mut self, known: &mut HashSet<NotePath>, note: NotePath) {
        let change = if known.contains(&note) {
            PendingChange::Modified
        } else {
            PendingChange::Created
        };
        self.mark(known, note, change);
    }

    fn take_pending_from(
        &mut self,
        tracker: Option<usize>,
        target_kind: PendingEntryKind,
    ) -> Option<PendingRenameFrom> {
        if let Some(tracker) = tracker
            && let Some(pending) = self.tracked_rename_from.remove(&tracker)
        {
            if pending.kind.matches(target_kind) {
                return Some(pending);
            }
            self.tracked_rename_from.insert(tracker, pending);
        }
        let position = self
            .queued_rename_from
            .iter()
            .position(|pending| pending.kind.matches(target_kind))?;
        self.queued_rename_from.remove(position)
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

        let mut moved: Vec<NotePath> = known
            .iter()
            .filter(|note| note.as_str().starts_with(&from_prefix))
            .cloned()
            .collect();
        moved.sort_unstable();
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
        self.remove_matching(root, known, directory, |_| true);
    }

    /// Removes the notes of `directory` that are no longer on disk.
    fn remove_missing(&mut self, root: &Path, known: &mut HashSet<NotePath>, directory: &Path) {
        self.remove_matching(root, known, directory, |note| {
            fs::symlink_metadata(root.join(note.as_str())).is_err()
        });
    }

    fn remove_matching(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
        directory: &Path,
        gone: impl Fn(&NotePath) -> bool,
    ) {
        let Some(prefix) = directory_prefix(root, directory) else {
            return;
        };
        let removed: Vec<NotePath> = known
            .iter()
            .filter(|note| note.as_str().starts_with(&prefix) && gone(note))
            .cloned()
            .collect();
        for note in removed {
            self.mark(known, note, PendingChange::Removed);
        }
    }

    /// Reads the notes of the folders that appeared in this window.
    fn import_new_folders(&mut self, root: &Path, known: &mut HashSet<NotePath>) {
        let mut previous: Option<PathBuf> = None;
        for folder in std::mem::take(&mut self.new_folders) {
            // Sorted, so a folder follows the one that contains it.
            if previous
                .as_ref()
                .is_some_and(|done| folder.starts_with(done))
            {
                continue;
            }
            if is_directory(&folder) {
                self.import_directory(root, known, &folder);
            }
            previous = Some(folder);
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
        log_import_problems(&report);

        let renamed: HashSet<NotePath> = self.renames.iter().map(|(_, to)| to.clone()).collect();
        for note in report.notes() {
            let Ok(note) = NotePath::parse(&format!("{prefix}{}", note.as_str())) else {
                continue;
            };
            if !known.contains(&note) {
                self.mark(known, note, PendingChange::Created);
            } else if !renamed.contains(&note) {
                // The folder replaced one of the same name.
                self.mark(known, note, PendingChange::Modified);
            }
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
        self.renames.push((from, to));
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
                    Some(PendingChange::Created) => {
                        self.states.remove(&note);
                    }
                    Some(PendingChange::Modified | PendingChange::Removed) | None => {
                        self.states.insert(note, PendingChange::Removed);
                    }
                }
            }
        }
    }

    /// Whether a rename source still waits for its target.
    fn has_pending_renames(&self) -> bool {
        !self.queued_rename_from.is_empty() || !self.tracked_rename_from.is_empty()
    }

    fn flush_window(&mut self, root: &Path, known: &mut HashSet<NotePath>) -> Vec<VaultChange> {
        self.import_new_folders(root, known);

        // Unmatched rename sources survive a few windows so a split
        // `From`/`To` pair is never lost at a debounce boundary. Expired
        // sources fall back to a regular removal.
        let mut expired = Vec::new();
        let mut kept = VecDeque::new();
        while let Some(mut pending) = self.queued_rename_from.pop_front() {
            if pending.windows_remaining <= 1 {
                expired.push(pending);
            } else {
                pending.windows_remaining = pending.windows_remaining.saturating_sub(1);
                kept.push_back(pending);
            }
        }
        self.queued_rename_from = kept;
        let tracked = std::mem::take(&mut self.tracked_rename_from);
        for (tracker, mut pending) in tracked {
            if pending.windows_remaining <= 1 {
                expired.push(pending);
            } else {
                pending.windows_remaining = pending.windows_remaining.saturating_sub(1);
                self.tracked_rename_from.insert(tracker, pending);
            }
        }
        for PendingRenameFrom { path, note, .. } in expired {
            if is_directory(&path) {
                // Moved away and back again, for example by undoing a deletion,
                // or replaced by a folder that lacks some of the notes.
                self.remove_missing(root, known, &path);
                continue;
            }
            if fs::symlink_metadata(&path).is_ok() {
                continue;
            }
            if let Some(note) = note {
                self.mark(known, note, PendingChange::Removed);
            } else {
                self.remove_directory(root, known, &path);
            }
        }

        self.parked.clear();
        self.paired.drain(..self.paired.len().saturating_sub(1));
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

#[cfg(test)]
fn flush_events(root: &Path, known: &mut HashSet<NotePath>, events: &[Event]) -> Vec<VaultChange> {
    let mut accumulator = BatchAccumulator::new(3);
    flush_window_with(&mut accumulator, root, known, events)
}

#[cfg(test)]
fn flush_window_with(
    accumulator: &mut BatchAccumulator,
    root: &Path,
    known: &mut HashSet<NotePath>,
    events: &[Event],
) -> Vec<VaultChange> {
    for event in events {
        accumulator.apply_event(root, known, event);
    }
    accumulator.flush_window(root, known)
}

fn note_path_from_event(root: &Path, path: &Path) -> Option<NotePath> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    let relative = relative.to_str()?;
    let note = NotePath::parse(relative).ok()?;
    if is_hidden_vault_path(note.as_str()) {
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
    if is_hidden_vault_path(&relative) {
        return None;
    }
    if relative.ends_with('/') {
        Some(relative)
    } else {
        Some(format!("{relative}/"))
    }
}

fn log_import_problems(report: &ScanReport) {
    for diagnostic in report.diagnostics() {
        warn!(
            path = %diagnostic.path().display(),
            kind = diagnostic.kind().label(),
            message = diagnostic.message(),
            "vault watcher directory import diagnostic"
        );
    }
}

/// Whether `path` is a folder itself. A link to one is not: its target is either
/// part of the vault already, or none of painit's business.
fn is_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// Returns whether a raw event can affect Markdown notes or directories.
fn should_forward_event(root: &Path, event: &Event) -> bool {
    match event.kind {
        EventKind::Access(_) | EventKind::Modify(ModifyKind::Metadata(_)) => false,
        // Renames, removals, and unclassified events must pass so directory
        // moves and note deletions are never inferred from extension checks.
        EventKind::Modify(ModifyKind::Name(_))
        | EventKind::Remove(_)
        | EventKind::Any
        | EventKind::Other => true,
        EventKind::Create(_)
        | EventKind::Modify(ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Other) => event
            .paths
            .iter()
            .any(|path| event_path_relevant(root, path)),
    }
}

fn event_path_relevant(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        // Paths outside the root still matter for rename pairing.
        return true;
    };
    if relative.to_str().is_some_and(is_hidden_vault_path) {
        return false;
    }
    // Most events target notes, so check the extension before paying for a
    // `stat` to distinguish directories from unrelated files.
    if relative
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
    {
        return true;
    }
    path.is_dir()
}

fn spawn_watcher_worker(
    root: PathBuf,
    receiver: Receiver<RawMessage>,
    watcher: SharedWatcher,
    buffer: Arc<WatcherBuffer>,
    options: WatcherOptions,
    mut known: HashSet<NotePath>,
    reseed: Arc<Mutex<Option<HashSet<NotePath>>>>,
) -> Result<JoinHandle<()>, PlatformError> {
    thread::Builder::new()
        .name("painit-vault-watcher".to_owned())
        .spawn(move || {
            let mut accumulator = BatchAccumulator::new(options.rename_window_ttl());
            loop {
                // A note moved out of the vault only sends its rename source.
                // Keep the windows running until that source has expired, or
                // the removal would wait for the next unrelated event.
                let first = if accumulator.has_pending_renames() {
                    match receiver.recv_timeout(options.debounce().max(MIN_RENAME_WINDOW)) {
                        Ok(message) => Some(message),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                } else {
                    match receiver.recv() {
                        Ok(message) => Some(message),
                        Err(_) => break,
                    }
                };
                let mut batch = Vec::new();
                let mut disconnected = false;
                match first {
                    Some(RawMessage::Event(event)) => batch.push(event),
                    Some(RawMessage::Error(message)) => {
                        buffer.record_error(message);
                        buffer.mark_resync_required();
                    }
                    Some(RawMessage::EventsLost) => {}
                    None => {
                        let changes = accumulator.flush_window(&root, &mut known);
                        buffer.push_changes(changes, options.max_buffered_changes());
                        continue;
                    }
                }

                let started = Instant::now();
                loop {
                    if batch.len() >= options.max_batch_events() {
                        buffer.mark_resync_required();
                        break;
                    }
                    let elapsed = started.elapsed();
                    if elapsed >= options.max_batch_delay() {
                        break;
                    }
                    let timeout = options
                        .debounce()
                        .min(options.max_batch_delay().saturating_sub(elapsed));
                    match receiver.recv_timeout(timeout) {
                        Ok(RawMessage::Event(event)) => batch.push(event),
                        Ok(RawMessage::Error(message)) => {
                            buffer.record_error(message);
                            buffer.mark_resync_required();
                        }
                        Ok(RawMessage::EventsLost) => {}
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }

                // Taken after the wait, so a reseed that arrived while the
                // worker was idle already applies to this batch.
                if let Some(replacement) = reseed.lock().ok().and_then(|mut slot| slot.take()) {
                    known = replacement;
                }
                if !batch.is_empty() {
                    for event in batch {
                        accumulator.apply_event(&root, &mut known, &event);
                    }
                    if !accumulator.new_folders.is_empty() {
                        wait_until_watched(&watcher);
                    }
                    let changes = accumulator.flush_window(&root, &mut known);
                    buffer.push_changes(changes, options.max_buffered_changes());
                }
                if buffer.take_events_lost() {
                    // First watch everything, then read everything: the other
                    // way round, a change in between would be lost as well.
                    if let Err(error) = watch_again(&watcher, &root) {
                        buffer.record_error(error.to_string());
                    }
                    buffer.mark_resync_required();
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
    watcher: SharedWatcher,
    worker: Option<JoinHandle<()>>,
    buffer: Arc<WatcherBuffer>,
    root: PathBuf,
    reseed: Arc<Mutex<Option<HashSet<NotePath>>>>,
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
        let reseed: Arc<Mutex<Option<HashSet<NotePath>>>> = Arc::new(Mutex::new(None));
        let (sender, receiver): (SyncSender<RawMessage>, Receiver<RawMessage>) =
            mpsc::sync_channel(options.raw_channel_capacity());
        let handler_root = root.clone();
        let handler_buffer = Arc::clone(&buffer);
        let handler = move |result: notify::Result<Event>| {
            let message = match result {
                Ok(event) if event.need_rescan() => {
                    // The kernel queue overflowed and events are missing.
                    handler_buffer.mark_events_lost();
                    RawMessage::EventsLost
                }
                Ok(event) => {
                    if !should_forward_event(&handler_root, &event) {
                        return;
                    }
                    RawMessage::Event(event)
                }
                Err(error) => RawMessage::Error(error.to_string()),
            };
            match sender.try_send(message) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => {
                    handler_buffer.mark_events_lost();
                    // Only needed if the worker emptied the channel just now.
                    let _ = sender.try_send(RawMessage::EventsLost);
                }
            }
        };

        // A link inside the vault can point anywhere, such as `/`. Its target is
        // either in the vault, and watched there, or none of painit's business.
        // Reading a note is no change, and such events only fill the queue.
        let config = notify::Config::default()
            .with_follow_symlinks(false)
            .with_event_kinds(
                EventKindMask::CREATE
                    | EventKindMask::REMOVE
                    | EventKindMask::MODIFY_DATA
                    | EventKindMask::MODIFY_NAME,
            );
        let mut watcher = RecommendedWatcher::new(handler, config).map_err(|error| {
            PlatformError::WatcherUnavailable {
                message: error.to_string(),
            }
        })?;
        watcher
            .watch(&root, RecursiveMode::Recursive)
            .map_err(|error| PlatformError::WatcherUnavailable {
                message: error.to_string(),
            })?;

        let watcher = Arc::new(Mutex::new(Some(watcher)));
        let worker = spawn_watcher_worker(
            root.clone(),
            receiver,
            Arc::clone(&watcher),
            Arc::clone(&buffer),
            options,
            known_notes.into_iter().collect(),
            Arc::clone(&reseed),
        )?;

        Ok(Self {
            watcher,
            worker: Some(worker),
            buffer,
            root,
            reseed,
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
    /// Returns [`VaultError::Io`] when the internal buffer cannot be locked.
    pub fn drain_changes(&self) -> Result<VaultChangeBatch, VaultError> {
        Ok(self.buffer.drain())
    }

    /// Replaces the set of known note paths without restarting the watcher.
    ///
    /// Use this after a full rescan so subsequent atomic saves are reported as
    /// modifications rather than creations.
    pub fn reseed_known_notes(&self, notes: impl IntoIterator<Item = NotePath>) {
        if let Ok(mut slot) = self.reseed.lock() {
            *slot = Some(notes.into_iter().collect());
        }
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
    pub fn wait_for_change(&self, timeout: Duration) -> Result<VaultChangeBatch, VaultError> {
        Ok(self.buffer.wait(timeout))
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
    fn drain_changes(&self) -> Result<VaultChangeBatch, VaultError> {
        Self::drain_changes(self)
    }
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        // Dropping the backend stops event delivery, which disconnects the
        // channel and lets the worker finish without a separate stop flag.
        let watcher = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        drop(watcher);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            warn!("vault watcher worker panicked");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;

    use painit_core::{NotePath, VaultChange};
    use tempfile::TempDir;

    use super::{VaultWatcher, WatcherOptions};

    fn note(path: &str) -> NotePath {
        NotePath::parse(path).expect("test note path should parse")
    }

    /// A folder that could not be watched stands in for one whose creation was
    /// among the lost events.
    #[cfg(unix)]
    #[test]
    fn lost_events_make_the_worker_watch_every_folder_again() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::time::Duration;

        let directory = TempDir::new().expect("temporary vault");
        let missed = directory.path().join("missed");
        fs::create_dir(&missed).expect("folder");
        fs::set_permissions(&missed, fs::Permissions::from_mode(0o000)).expect("lock folder");
        let watcher = VaultWatcher::new(
            directory.path(),
            WatcherOptions::new(Duration::from_millis(20)),
        )
        .expect("watcher");
        fs::set_permissions(&missed, fs::Permissions::from_mode(0o700)).expect("unlock folder");

        watcher.buffer.mark_events_lost();
        fs::write(directory.path().join("wake.md"), "w").expect("note");
        // The worker catches up at some point, and later notes are reported.
        let reported = (0..100).any(|index| {
            fs::write(missed.join(format!("{index}.md")), "a").expect("note");
            let batch = watcher
                .wait_for_change(Duration::from_millis(100))
                .expect("batch");
            batch.changes.iter().any(|change| {
                matches!(change, VaultChange::Created { path } if path.as_str().starts_with("missed/"))
            })
        });
        assert!(reported);
    }

    /// The events the inotify backend sends for one rename inside the vault.
    fn renamed(root: &std::path::Path, cookie: usize, from: &str, to: &str) -> [notify::Event; 3] {
        use notify::event::{ModifyKind, RenameMode};

        let event = |mode, paths| {
            let mut event = notify::Event::new(notify::EventKind::Modify(ModifyKind::Name(mode)))
                .set_tracker(cookie);
            event.paths = paths;
            event
        };
        let (from, to) = (root.join(from), root.join(to));
        [
            event(RenameMode::From, vec![from.clone()]),
            event(RenameMode::To, vec![to.clone()]),
            event(RenameMode::Both, vec![from, to]),
        ]
    }

    /// Flushes one window of renames; `files` is what is on disk afterwards.
    fn rename_changes(
        files: &[&str],
        known: &[&str],
        renames: &[(&str, &str)],
    ) -> Vec<VaultChange> {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            fs::write(path, "text").expect("file");
        }
        let events: Vec<notify::Event> = renames
            .iter()
            .enumerate()
            .flat_map(|(cookie, (from, to))| renamed(root, cookie, from, to))
            .collect();
        let mut known = known.iter().map(|path| note(path)).collect();
        super::flush_events(root, &mut known, &events)
    }

    fn moved(from: &str, to: &str) -> VaultChange {
        VaultChange::Renamed {
            from: note(from),
            to: note(to),
        }
    }

    #[test]
    fn rename_to_a_non_note_name_reports_the_removal() {
        for target in ["note.txt", "note.md.bak", ".trash/note.md"] {
            assert_eq!(
                rename_changes(&[target], &["note.md"], &[("note.md", target)]),
                vec![VaultChange::Removed {
                    path: note("note.md")
                }],
                "{target}"
            );
        }
    }

    #[test]
    fn chained_renames_keep_event_order() {
        assert_eq!(
            rename_changes(&["x.md"], &["z.md"], &[("z.md", "y.md"), ("y.md", "x.md")]),
            vec![moved("z.md", "y.md"), moved("y.md", "x.md")]
        );
        assert_eq!(
            rename_changes(
                &["b.md", "c.md"],
                &["a.md", "b.md"],
                &[("b.md", "c.md"), ("a.md", "b.md")]
            ),
            vec![moved("b.md", "c.md"), moved("a.md", "b.md")]
        );
    }

    #[test]
    fn repeated_rename_pairs_are_all_reported() {
        assert_eq!(
            rename_changes(
                &["y.md"],
                &["x.md"],
                &[("x.md", "y.md"), ("y.md", "x.md"), ("x.md", "y.md")]
            ),
            vec![
                moved("x.md", "y.md"),
                moved("y.md", "x.md"),
                moved("x.md", "y.md")
            ]
        );
    }

    #[test]
    fn rotation_through_a_temporary_note_keeps_event_order() {
        assert_eq!(
            rename_changes(
                &["a.md", "b.md"],
                &["a.md", "b.md"],
                &[("b.md", "tmp.md"), ("a.md", "b.md"), ("tmp.md", "a.md")]
            ),
            vec![
                moved("b.md", "tmp.md"),
                moved("a.md", "b.md"),
                moved("tmp.md", "a.md")
            ]
        );
    }

    #[test]
    fn rename_through_a_non_note_name_is_one_rename() {
        assert_eq!(
            rename_changes(
                &["b.md"],
                &["a.md"],
                &[("a.md", "a.part"), ("a.part", "a.tmp"), ("a.tmp", "b.md")]
            ),
            vec![moved("a.md", "b.md")]
        );
    }

    #[test]
    fn rotation_through_a_non_note_name_reports_modifications() {
        let changes = rename_changes(
            &["x.md", "y.md", "z.md"],
            &["x.md", "y.md", "z.md"],
            &[
                ("x.md", "swap"),
                ("y.md", "x.md"),
                ("z.md", "y.md"),
                ("swap", "z.md"),
            ],
        );
        assert_eq!(
            changes,
            ["x.md", "y.md", "z.md"]
                .map(|path| VaultChange::Modified { path: note(path) })
                .to_vec()
        );
    }

    #[test]
    fn folder_rotation_through_a_temporary_name_keeps_event_order() {
        let changes = rename_changes(
            &["one/b.md", "two/a.md"],
            &["one/a.md", "two/b.md"],
            &[("one", "tmp"), ("two", "one"), ("tmp", "two")],
        );
        let renames = [
            moved("one/a.md", "tmp/a.md"),
            moved("two/b.md", "one/b.md"),
            moved("tmp/a.md", "two/a.md"),
        ];
        assert_eq!(changes, renames);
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
            vec![moved("b.md", "y.md"), moved("a.md", "x.md")]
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
        let mut accumulator = super::BatchAccumulator::new(1);

        assert_eq!(
            super::flush_window_with(
                &mut accumulator,
                root,
                &mut known,
                std::slice::from_ref(&event)
            ),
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
    fn batch_pairs_split_directory_rename_across_windows() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir(root.join("old")).expect("old directory");
        fs::write(root.join("old/note.md"), "note").expect("old note");
        let mut known = HashSet::from([note("old/note.md")]);
        let mut accumulator = super::BatchAccumulator::new(3);
        let from_event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::From,
            )),
            paths: vec![root.join("old")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert_eq!(
            super::flush_window_with(
                &mut accumulator,
                root,
                &mut known,
                std::slice::from_ref(&from_event)
            ),
            vec![]
        );

        fs::rename(root.join("old"), root.join("new")).expect("rename directory");
        let to_event = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Name(
                notify::event::RenameMode::To,
            )),
            paths: vec![root.join("new")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert_eq!(
            super::flush_window_with(
                &mut accumulator,
                root,
                &mut known,
                std::slice::from_ref(&to_event)
            ),
            vec![VaultChange::Renamed {
                from: note("old/note.md"),
                to: note("new/note.md"),
            }]
        );
    }

    #[test]
    fn prefilter_drops_access_and_non_markdown_paths() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::write(root.join("note.md"), "note").expect("note");
        fs::write(root.join("image.png"), "png").expect("image");
        let access = notify::Event {
            kind: notify::EventKind::Access(notify::event::AccessKind::Any),
            paths: vec![root.join("note.md")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert!(!super::should_forward_event(root, &access));
        let image = notify::Event {
            kind: notify::EventKind::Create(notify::event::CreateKind::File),
            paths: vec![root.join("image.png")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert!(!super::should_forward_event(root, &image));
        let note = notify::Event {
            kind: notify::EventKind::Create(notify::event::CreateKind::File),
            paths: vec![root.join("note.md")],
            attrs: notify::event::EventAttributes::default(),
        };
        assert!(super::should_forward_event(root, &note));
    }

    #[test]
    fn hidden_file_events_are_ignored() {
        use notify::event::{CreateKind, DataChange, ModifyKind, RemoveKind};

        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::write(root.join(".hidden.md"), "hidden").expect("hidden note");
        fs::create_dir_all(root.join(".obsidian/plugins/dataview")).expect("plugin directory");
        fs::write(
            root.join(".obsidian/plugins/dataview/README.md"),
            "plugin readme",
        )
        .expect("plugin readme");

        for relative in [".hidden.md", ".obsidian/plugins/dataview/README.md"] {
            let path = root.join(relative);
            let event = |kind| notify::Event {
                kind,
                paths: vec![path.clone()],
                attrs: notify::event::EventAttributes::default(),
            };
            let create = event(notify::EventKind::Create(CreateKind::File));
            assert!(
                !super::should_forward_event(root, &create),
                "prefilter must drop {relative}"
            );
            let events = vec![
                create,
                event(notify::EventKind::Modify(ModifyKind::Data(
                    DataChange::Content,
                ))),
                event(notify::EventKind::Remove(RemoveKind::File)),
            ];
            assert_eq!(
                super::flush_events(root, &mut HashSet::new(), &events),
                Vec::new(),
                "{relative}"
            );
        }

        assert!(crate::fs_vault::is_hidden_vault_path(
            r"folder\.hidden\note.md"
        ));
        assert_eq!(
            super::note_path_from_event(root, &root.join(".hidden.md")),
            None
        );
        assert_eq!(
            super::directory_prefix(root, &root.join(".obsidian/plugins")),
            None
        );
    }

    #[test]
    fn hidden_folders_are_not_imported_or_retargeted() {
        use notify::event::CreateKind;

        for destination in [".hidden", ".obsidian/plugins"] {
            let directory = TempDir::new().expect("temporary vault");
            let root = directory.path();
            fs::create_dir_all(root.join(destination)).expect("hidden parent");

            let created = root.join(destination).join("created");
            fs::create_dir_all(&created).expect("created folder");
            fs::write(created.join("inside.md"), "inside").expect("created note");
            let create = notify::Event {
                kind: notify::EventKind::Create(CreateKind::Folder),
                paths: vec![created],
                attrs: notify::event::EventAttributes::default(),
            };
            assert!(
                !super::should_forward_event(root, &create),
                "{destination}: prefilter must drop hidden folder creation"
            );
            let mut known = HashSet::new();
            assert_eq!(
                super::flush_events(root, &mut known, std::slice::from_ref(&create)),
                Vec::new(),
                "{destination}"
            );
            assert!(known.is_empty(), "{destination}");

            let source = root.join("visible");
            fs::create_dir_all(&source).expect("visible folder");
            fs::write(source.join("note.md"), "note").expect("visible note");
            let target = root.join(destination).join("visible");
            fs::rename(&source, &target).expect("rename into hidden folder");
            let events = renamed(root, 1, "visible", &format!("{destination}/visible"));
            let mut known = HashSet::from([note("visible/note.md")]);
            assert_eq!(
                super::flush_events(root, &mut known, &events),
                vec![VaultChange::Removed {
                    path: note("visible/note.md")
                }],
                "{destination}"
            );
            assert!(known.is_empty(), "{destination}");
        }
    }

    #[test]
    fn folder_renamed_out_of_a_hidden_directory_is_imported() {
        let directory = TempDir::new().expect("temporary vault");
        let root = directory.path();
        fs::create_dir_all(root.join(".hidden/notes")).expect("hidden folder");
        fs::write(root.join(".hidden/notes/note.md"), "note").expect("hidden note");
        fs::rename(root.join(".hidden/notes"), root.join("notes")).expect("rename out of hidden");
        let events = renamed(root, 1, ".hidden/notes", "notes");
        let mut known = HashSet::new();
        assert_eq!(
            super::flush_events(root, &mut known, &events),
            vec![VaultChange::Created {
                path: note("notes/note.md")
            }]
        );
        assert!(known.contains(&note("notes/note.md")));
    }

    #[test]
    fn buffer_overflow_requires_resync_and_keeps_errors_bounded() {
        let buffer = super::WatcherBuffer::default();
        buffer.push_changes(
            vec![
                VaultChange::Created { path: note("a.md") },
                VaultChange::Created { path: note("b.md") },
            ],
            1,
        );
        for index in 0..40 {
            buffer.record_error(format!("error {index}"));
        }
        let batch = buffer.drain();
        assert_eq!(batch.changes.len(), 1);
        assert_eq!(batch.resync, painit_core::ResyncRequirement::Required);
        assert_eq!(batch.errors.len(), super::MAX_BUFFERED_ERRORS);
        assert_eq!(batch.errors.first().map(String::as_str), Some("error 0"));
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
    #[cfg_attr(
        target_os = "macos",
        ignore = "FSEvents coalesces create/remove on CI runners; covered on Linux and Windows"
    )]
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
                .expect("watcher should not fail")
                .changes;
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
