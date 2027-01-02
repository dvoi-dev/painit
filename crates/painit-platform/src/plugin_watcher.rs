//! Debounced filesystem watcher for plugin development roots.
//!
//! A notify backend pushes raw events into a channel, and a dedicated worker
//! thread coalesces bursts before publishing the changed paths into a
//! mutex-protected buffer. The render thread never touches the filesystem; it
//! only drains or waits on the buffer.

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use tracing::warn;

use crate::error::PlatformError;

/// Maximum number of changed paths kept in the shared buffer.
const MAX_BUFFERED_PATHS: usize = 256;

/// Bounded capacity of the raw event channel between backend and worker.
const RAW_CHANNEL_CAPACITY: usize = 4096;

/// Upper bound on how long a debounce window may collect events.
const MIN_MAX_BATCH_DELAY: Duration = Duration::from_millis(50);

/// Debounce window used when the caller asks for a zero debounce: events that
/// are already queued are coalesced, then the batch is flushed promptly.
const ZERO_DEBOUNCE_BATCH_DELAY: Duration = Duration::from_millis(10);

/// Raw message sent from the notify callback to the debounce worker.
#[derive(Debug)]
enum RawMessage {
    Paths(Vec<PathBuf>),
    Error(String),
}

/// Shared buffer state between the worker and callers.
#[derive(Debug, Default)]
struct BufferState {
    paths: Vec<PathBuf>,
    closed: bool,
}

/// Coalesced change buffer with a condition variable for blocking waits.
#[derive(Debug, Default)]
struct ChangeBuffer {
    state: Mutex<BufferState>,
    changed: Condvar,
}

impl ChangeBuffer {
    fn lock(&self) -> MutexGuard<'_, BufferState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut state = self.lock();
        let mut pushed = false;
        for path in paths {
            if state.paths.len() >= MAX_BUFFERED_PATHS {
                break;
            }
            if !state.paths.contains(&path) {
                state.paths.push(path);
                pushed = true;
            }
        }
        drop(state);
        if pushed {
            self.changed.notify_all();
        }
    }

    fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        drop(state);
        self.changed.notify_all();
    }

    fn drain(&self) -> Vec<PathBuf> {
        let mut state = self.lock();
        std::mem::take(&mut state.paths)
    }

    fn wait(&self, timeout: Duration) -> Vec<PathBuf> {
        let start = Instant::now();
        let mut remaining = timeout;
        let mut state = self.lock();
        loop {
            if !state.paths.is_empty() || state.closed || remaining.is_zero() {
                break;
            }
            let (next, outcome) = self
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            state = next;
            if outcome.timed_out() {
                break;
            }
            remaining = timeout.saturating_sub(start.elapsed());
        }
        std::mem::take(&mut state.paths)
    }
}

/// Debounced filesystem watcher for plugin development roots.
pub struct PluginWatcher {
    watcher: Option<RecommendedWatcher>,
    worker: Option<JoinHandle<()>>,
    buffer: Arc<ChangeBuffer>,
    roots: Vec<PathBuf>,
}

impl PluginWatcher {
    /// Starts watching every existing root recursively. A missing root whose
    /// parent folder exists is watched through that parent so creating the root
    /// or a file inside it is still observed.
    ///
    /// `debounce` coalesces bursts (for example 200 ms); zero is allowed.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::WatcherUnavailable`] when the operating-system
    /// backend cannot be created, no root has an existing ancestor, or no root
    /// could be watched, and [`PlatformError::Io`] when the worker thread
    /// cannot start.
    pub fn new(roots: &[PathBuf], debounce: Duration) -> Result<Self, PlatformError> {
        let mut resolved: Vec<(PathBuf, PathBuf)> = Vec::new();
        for root in roots {
            if let Some(pair) = resolve_root(root) {
                resolved.push(pair);
            } else {
                warn!(
                    path = %root.display(),
                    "plugin watcher found no existing ancestor for root"
                );
            }
        }
        if resolved.is_empty() {
            return Err(PlatformError::WatcherUnavailable {
                message: "no plugin root has an existing ancestor".to_owned(),
            });
        }

        let mut watch_targets: Vec<PathBuf> = Vec::new();
        for (target, _) in &resolved {
            if !watch_targets.contains(target) {
                watch_targets.push(target.clone());
            }
        }
        watch_targets.sort_by_key(|path| path.components().count());

        let match_roots: Arc<Vec<PathBuf>> = Arc::new(
            resolved
                .iter()
                .map(|(_, root)| root.clone())
                .collect::<Vec<_>>(),
        );

        let buffer = Arc::new(ChangeBuffer::default());
        let (sender, receiver): (SyncSender<RawMessage>, Receiver<RawMessage>) =
            mpsc::sync_channel(RAW_CHANNEL_CAPACITY);

        let handler_roots = Arc::clone(&match_roots);
        let handler = move |result: notify::Result<Event>| {
            let message = match result {
                Ok(event) => {
                    let paths = relevant_paths(&handler_roots, &event);
                    if paths.is_empty() {
                        return;
                    }
                    RawMessage::Paths(paths)
                }
                Err(error) => RawMessage::Error(error.to_string()),
            };
            match sender.try_send(message) {
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
                Err(TrySendError::Full(_)) => {
                    warn!("plugin watcher event queue is full; dropping event");
                }
            }
        };

        let config = notify::Config::default().with_follow_symlinks(false);
        let mut watcher = RecommendedWatcher::new(handler, config).map_err(|error| {
            PlatformError::WatcherUnavailable {
                message: error.to_string(),
            }
        })?;

        let mut active_targets: Vec<PathBuf> = Vec::new();
        for target in watch_targets {
            if active_targets
                .iter()
                .any(|existing| target.starts_with(existing))
            {
                continue;
            }
            match watcher.watch(&target, RecursiveMode::Recursive) {
                Ok(()) => active_targets.push(target),
                Err(error) => warn!(
                    path = %target.display(),
                    %error,
                    "plugin watcher could not watch path"
                ),
            }
        }
        if active_targets.is_empty() {
            return Err(PlatformError::WatcherUnavailable {
                message: "no plugin root could be watched".to_owned(),
            });
        }

        let worker_buffer = Arc::clone(&buffer);
        let worker = thread::Builder::new()
            .name("painit-plugin-watcher".to_owned())
            .spawn(move || run_worker(&receiver, &worker_buffer, debounce))
            .map_err(|error| PlatformError::io("spawn plugin watcher worker", &error))?;

        Ok(Self {
            watcher: Some(watcher),
            worker: Some(worker),
            buffer,
            roots: match_roots.as_ref().clone(),
        })
    }

    /// Blocks up to `timeout` until at least one change batch arrives, then
    /// returns the unique changed paths, or an empty vector on timeout. The
    /// batch is drained, so successive calls wait for new changes.
    #[must_use]
    pub fn wait_changed(&self, timeout: Duration) -> Vec<PathBuf> {
        self.buffer.wait(timeout)
    }

    /// Non-blocking drain of changed paths observed so far.
    #[must_use]
    pub fn drain_changed(&self) -> Vec<PathBuf> {
        self.buffer.drain()
    }
}

impl fmt::Debug for PluginWatcher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PluginWatcher")
            .field("roots", &self.roots)
            .finish_non_exhaustive()
    }
}

impl Drop for PluginWatcher {
    fn drop(&mut self) {
        // Dropping the backend stops event delivery, which disconnects the
        // channel and lets the worker exit without a separate stop flag.
        let watcher = self.watcher.take();
        drop(watcher);
        if let Some(worker) = self.worker.take()
            && worker.join().is_err()
        {
            warn!("plugin watcher worker panicked");
        }
        self.buffer.close();
    }
}

/// Drains raw messages into a debounced batch and publishes changed paths.
fn run_worker(receiver: &Receiver<RawMessage>, buffer: &ChangeBuffer, debounce: Duration) {
    let max_batch_delay = if debounce.is_zero() {
        ZERO_DEBOUNCE_BATCH_DELAY
    } else {
        debounce.saturating_mul(10).max(MIN_MAX_BATCH_DELAY)
    };

    while let Ok(first) = receiver.recv() {
        let mut pending: Vec<PathBuf> = Vec::new();
        let mut disconnected = false;
        collect_message(first, &mut pending);

        let started = Instant::now();
        loop {
            let elapsed = started.elapsed();
            if elapsed >= max_batch_delay {
                break;
            }
            let wait = debounce.min(max_batch_delay.saturating_sub(elapsed));
            match receiver.recv_timeout(wait) {
                Ok(message) => collect_message(message, &mut pending),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }

        buffer.push(pending);
        if disconnected {
            break;
        }
    }
    buffer.close();
}

fn collect_message(message: RawMessage, pending: &mut Vec<PathBuf>) {
    match message {
        RawMessage::Paths(paths) => pending.extend(paths),
        RawMessage::Error(error) => warn!(%error, "plugin watcher callback error"),
    }
}

/// Returns the event paths that affect any watched plugin root.
fn relevant_paths(roots: &[PathBuf], event: &Event) -> Vec<PathBuf> {
    match event.kind {
        EventKind::Create(_)
        | EventKind::Remove(_)
        | EventKind::Modify(
            ModifyKind::Any | ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Other,
        ) => {}
        _ => return Vec::new(),
    }
    event
        .paths
        .iter()
        .filter(|path| is_relevant_path(roots, path))
        .cloned()
        .collect()
}

/// Whether `path` is a plugin source change rather than private plugin data
/// (`data.json` and its atomic-write temporary) or Git metadata (`.git`).
fn is_relevant_path(roots: &[PathBuf], path: &Path) -> bool {
    if !roots.iter().any(|root| path.starts_with(root)) {
        return false;
    }
    let name = path.file_name().and_then(|name| name.to_str());
    if name == Some("data.json")
        || name.is_some_and(|name| {
            name.starts_with(".data.json.")
                && std::path::Path::new(name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))
        })
    {
        return false;
    }
    !path
        .components()
        .any(|component| component.as_os_str() == ".git")
}

/// Resolves a requested root into `(watch_target, root_for_matching)`.
///
/// An existing root is watched directly. A missing root is watched through its
/// existing parent directory, while matching still uses the normalized
/// requested root path.
fn resolve_root(root: &Path) -> Option<(PathBuf, PathBuf)> {
    let normalized = absolutize(root)?;
    if fs::metadata(&normalized).is_ok_and(|metadata| metadata.is_dir()) {
        let canonical = fs::canonicalize(&normalized).ok()?;
        return Some((canonical.clone(), canonical));
    }

    // Only the direct parent is watched for a missing root. Walking up to a
    // distant existing ancestor (such as `~/.local/share`) would put a large
    // unrelated tree under a recursive watch.
    let parent = normalized.parent()?;
    fs::metadata(parent).ok()?;
    let canonical = fs::canonicalize(parent).ok()?;
    let suffix = normalized.strip_prefix(parent).ok()?;
    let resolved = canonical.join(suffix);
    Some((canonical, resolved))
}

/// Makes a relative path absolute and removes `.` and `..` components.
fn absolutize(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    Some(normalize_lexically(&absolute))
}

fn normalize_lexically(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = result.pop();
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

#[cfg(test)]
#[allow(
    clippy::assert_is_empty,
    reason = "the watcher tests assert that non-empty change batches arrive"
)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use tempfile::TempDir;

    use super::{MAX_BUFFERED_PATHS, PluginWatcher};

    /// Polls a few batches until `predicate` matches a changed path.
    fn wait_for(watcher: &PluginWatcher, mut predicate: impl FnMut(&Path) -> bool) -> Vec<PathBuf> {
        let mut seen = Vec::new();
        for _ in 0..10 {
            let batch = watcher.wait_changed(Duration::from_secs(2));
            if batch.is_empty() {
                continue;
            }
            seen.extend(batch);
            if seen.iter().any(|path| predicate(path)) {
                break;
            }
        }
        seen
    }

    fn canonical_base(dir: &TempDir) -> PathBuf {
        fs::canonicalize(dir.path()).expect("canonical temporary directory")
    }

    #[test]
    fn writing_a_file_is_reported_and_then_drained() {
        let dir = TempDir::new().expect("temporary directory");
        let root = canonical_base(&dir).join("plugins");
        fs::create_dir(&root).expect("plugin root");

        let watcher = PluginWatcher::new(std::slice::from_ref(&root), Duration::from_millis(200))
            .expect("plugin watcher");
        fs::write(root.join("hello.js"), "x").expect("file");

        let changed = wait_for(&watcher, |path| {
            path.file_name().and_then(|name| name.to_str()) == Some("hello.js")
        });
        assert!(
            changed
                .iter()
                .any(|path| path.ends_with("hello.js") || path.starts_with(&root)),
            "expected hello.js or the root to be reported, got {changed:?}"
        );

        assert!(
            watcher.wait_changed(Duration::from_millis(100)).is_empty(),
            "drained batch should leave the buffer empty"
        );
    }

    #[test]
    fn missing_root_is_observed_through_its_parent() {
        let dir = TempDir::new().expect("temporary directory");
        let root = canonical_base(&dir).join("plugins");

        let watcher = PluginWatcher::new(std::slice::from_ref(&root), Duration::from_millis(100))
            .expect("plugin watcher");
        fs::create_dir(&root).expect("plugin root");
        fs::write(root.join("manifest.json"), "{}").expect("file");

        let changed = wait_for(&watcher, |path| {
            path == root || path.file_name().and_then(|name| name.to_str()) == Some("manifest.json")
        });
        assert!(
            changed.iter().any(|path| path == &root
                || path.file_name().and_then(|name| name.to_str()) == Some("manifest.json")),
            "expected the created root or its file, got {changed:?}"
        );
    }

    #[test]
    fn burst_of_changes_produces_a_bounded_non_empty_set() {
        let dir = TempDir::new().expect("temporary directory");
        let root = canonical_base(&dir).join("plugins");
        fs::create_dir(&root).expect("plugin root");

        let watcher = PluginWatcher::new(std::slice::from_ref(&root), Duration::from_millis(50))
            .expect("plugin watcher");
        for index in 0..20 {
            fs::write(root.join(format!("file{index}.js")), "x").expect("file");
        }

        let changed = wait_for(&watcher, |path| {
            path.file_name().and_then(|name| name.to_str()) == Some("file0.js")
        });
        assert!(!changed.is_empty());
        assert!(changed.len() <= MAX_BUFFERED_PATHS);
    }

    #[test]
    fn plugin_data_and_git_changes_are_ignored() {
        let dir = TempDir::new().expect("temporary directory");
        let root = canonical_base(&dir).join("plugins");
        fs::create_dir(&root).expect("plugin root");
        let watcher = PluginWatcher::new(std::slice::from_ref(&root), Duration::from_millis(50))
            .expect("plugin watcher");

        fs::create_dir(root.join(".git")).expect("git folder");
        fs::write(root.join(".git/index"), "x").expect("git file");
        fs::write(root.join("data.json"), "{}").expect("plugin data");
        let temporary = root.join(".data.json.1.tmp");
        fs::write(&temporary, "{}").expect("plugin data temp file");
        fs::rename(&temporary, root.join("data.json")).expect("replace plugin data");
        assert!(
            watcher.wait_changed(Duration::from_millis(500)).is_empty(),
            "private plugin data and git metadata must not trigger a reload"
        );

        fs::write(root.join("plugin.toml"), "id = \"demo\"").expect("plugin manifest");
        let changed = wait_for(&watcher, |path| {
            path.file_name().and_then(|name| name.to_str()) == Some("plugin.toml")
        });
        assert!(changed.iter().any(|path| path.ends_with("plugin.toml")));
    }

    #[test]
    fn empty_root_list_is_rejected() {
        let result = PluginWatcher::new(&[], Duration::from_millis(20));
        assert!(result.is_err());
    }

    #[test]
    fn dropping_the_watcher_stops_the_worker() {
        let dir = TempDir::new().expect("temporary directory");
        let root = canonical_base(&dir).join("plugins");
        fs::create_dir(&root).expect("plugin root");

        let watcher = PluginWatcher::new(std::slice::from_ref(&root), Duration::from_millis(20))
            .expect("plugin watcher");
        fs::write(root.join("file.js"), "x").expect("file");
        drop(watcher);
    }
}
