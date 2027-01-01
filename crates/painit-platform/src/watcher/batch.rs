//! Coalescing raw filesystem events into typed vault changes.
#![allow(clippy::wildcard_imports, reason = "shares the watcher's imports")]

use super::*;

/// Pending state for one note inside a debounce batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingChange {
    Created,
    Modified,
    Removed,
}

/// Coalesces raw notify events across debounce windows.
#[derive(Debug)]
pub(super) struct BatchAccumulator {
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
    /// Notes that already existed when this batch first saw them, so a
    /// remove-then-recreate is a modification rather than a creation.
    known_before_batch: BTreeSet<NotePath>,
    /// Folders whose notes have to be read from disk, because files that were
    /// there before the folder was watched have no events.
    pub(super) new_folders: BTreeSet<PathBuf>,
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
    pub(super) fn new(rename_window_ttl: u8) -> Self {
        Self {
            queued_rename_from: VecDeque::new(),
            tracked_rename_from: BTreeMap::new(),
            renames: Vec::new(),
            parked: BTreeMap::new(),
            paired: Vec::new(),
            states: BTreeMap::new(),
            known_before_batch: BTreeSet::new(),
            new_folders: BTreeSet::new(),
            rename_window_ttl: rename_window_ttl.max(1),
        }
    }
    pub(super) fn apply_event(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
        event: &Event,
    ) {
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
        if !self.states.contains_key(&note) && known.contains(&note) {
            self.known_before_batch.insert(note.clone());
        }
        let existed_before = self.known_before_batch.contains(&note);
        match change {
            PendingChange::Created => {
                known.insert(note.clone());
                let entry = self.states.entry(note).or_insert(PendingChange::Created);
                if *entry == PendingChange::Removed {
                    *entry = if existed_before {
                        PendingChange::Modified
                    } else {
                        PendingChange::Created
                    };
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
                    *entry = if existed_before {
                        PendingChange::Modified
                    } else {
                        PendingChange::Created
                    };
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
    pub(super) fn has_pending_renames(&self) -> bool {
        !self.queued_rename_from.is_empty() || !self.tracked_rename_from.is_empty()
    }

    pub(super) fn flush_window(
        &mut self,
        root: &Path,
        known: &mut HashSet<NotePath>,
    ) -> Vec<VaultChange> {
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
        self.known_before_batch.clear();
        changes
    }
}
