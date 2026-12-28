//! One window per vault: the handover a second `painit` makes.
//!
//! Each run that opens a vault binds a Unix socket named after that vault. A
//! later run finds it, sends the URI it was asked to open, and exits, so a file
//! manager, a second terminal, or a followed `painit://` link raises the window
//! already showing the vault instead of starting a second copy.
//!
//! The Unix socket lives in a folder only this user can write to:
//! `$XDG_RUNTIME_DIR` on Linux and `$TMPDIR` on macOS. A machine with neither
//! gets no handover rather than a socket in shared `/tmp`. Other platforms
//! start a window per launch for now. Once connected, the protocol is one URI
//! line and an `ok` answer; the window's UI thread drains the requests and
//! applies them in order.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use painit_ui::agent::{self, AgentQueue, AgentRequest, AgentResponse};
use painit_ui::startup::RequestQueue;
use painit_ui::wakeup::Wakeup;

use super::uri;

/// What [`forward`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forward {
    /// A running painit took the request; this process is finished.
    Handled,
    /// Nothing was listening for this vault: carry on and open a window.
    NoInstance,
}

/// The folder per-vault sockets live in, or `None` when the platform offers no
/// per-user one.
#[must_use]
pub fn socket_dir() -> Option<PathBuf> {
    if let Some(directory) = std::env::var_os("PAINIT_INSTANCE_DIR") {
        return Some(PathBuf::from(directory));
    }
    if cfg!(test) {
        // Tests must not depend on the login session or reach a real window.
        return Some(std::env::temp_dir().join(format!("painit-test-{}", std::process::id())));
    }
    if cfg!(windows) {
        Some(std::env::temp_dir().join("painit"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("TMPDIR").map(|tmp| PathBuf::from(tmp).join("painit"))
    } else {
        std::env::var_os("XDG_RUNTIME_DIR").map(|runtime| PathBuf::from(runtime).join("painit"))
    }
}

/// The socket a painit showing `vault` listens on.
#[must_use]
pub fn socket_for(vault: &Path) -> Option<PathBuf> {
    let path = socket_dir()?.join(format!("{:016x}.sock", vault_hash(vault)));
    (path.as_os_str().len() <= 100).then_some(path)
}

/// Creates the socket folder, kept to this user on Unix.
///
/// # Errors
///
/// Returns an I/O error when the folder cannot be created.
pub fn prepare(vault: &Path) -> std::io::Result<Option<PathBuf>> {
    let Some(path) = socket_for(vault) else {
        return Ok(None);
    };
    let Some(directory) = path.parent() else {
        return Ok(None);
    };
    std::fs::create_dir_all(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
    }
    Ok(Some(path))
}

fn vault_hash(vault: &Path) -> u64 {
    let path = std::fs::canonicalize(vault).unwrap_or_else(|_| vault.to_path_buf());
    let text = path.to_string_lossy();
    let text = if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.into_owned()
    };
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The socket of the window showing a vault whose folder name is `name`.
#[must_use]
pub fn socket_for_name(name: &str) -> Option<PathBuf> {
    let directory = socket_dir()?;
    for entry in std::fs::read_dir(directory).ok()? {
        let Ok(entry) = entry else {
            continue;
        };
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("name") {
            continue;
        }
        let Ok(folder) = std::fs::read_to_string(&path) else {
            continue;
        };
        if folder.trim().eq_ignore_ascii_case(name) {
            let socket = path.with_extension("sock");
            if socket.exists() {
                return Some(socket);
            }
        }
    }
    None
}

/// The most recently touched live socket, for a launch that named no vault.
#[must_use]
pub fn most_recent_socket() -> Option<PathBuf> {
    let directory = socket_dir()?;
    let sockets: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(directory)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("sock"))
        .filter_map(|path| {
            let modified = std::fs::metadata(&path).ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    select_most_recent_live_socket(sockets)
}

/// Picks the most recently touched socket that accepts a connection, skipping
/// stale socket files left behind by exited processes.
fn select_most_recent_live_socket(mut sockets: Vec<(SystemTime, PathBuf)>) -> Option<PathBuf> {
    sockets.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    sockets
        .into_iter()
        .map(|(_, path)| path)
        .find(|path| is_live(path))
}

/// The live socket for a vault path or folder name, or the most recently
/// touched live socket when neither is named.
#[must_use]
pub fn live_socket(vault: Option<&Path>, folder_name: Option<&str>) -> Option<PathBuf> {
    if let Some(vault) = vault {
        let socket = socket_for(vault)?;
        return is_live(&socket).then_some(socket);
    }
    if let Some(name) = folder_name {
        let socket = socket_for_name(name)?;
        return is_live(&socket).then_some(socket);
    }
    most_recent_socket()
}

fn is_live(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

/// Sends one structured query to the running painit and returns its answer.
///
/// # Errors
///
/// Returns a diagnostic when no painit is running for the selected vault, or
/// when the connection or the response is malformed.
pub fn send_agent_request(
    vault: Option<&Path>,
    folder_name: Option<&str>,
    request: &AgentRequest,
) -> Result<AgentResponse, String> {
    let Some(socket) = live_socket(vault, folder_name) else {
        let target = vault
            .map(|path| format!(" showing {}", path.display()))
            .or_else(|| folder_name.map(|name| format!(" showing {name}")))
            .unwrap_or_default();
        return Err(format!(
            "no running painit{target} is listening; start the app first"
        ));
    };
    let mut stream = std::os::unix::net::UnixStream::connect(&socket)
        .map_err(|error| format!("could not reach the running painit: {error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let line = serde_json::to_string(request)
        .map_err(|error| format!("could not encode the query: {error}"))?;
    stream
        .write_all(format!("{line}\n").as_bytes())
        .map_err(|error| format!("could not send the query: {error}"))?;
    let mut answer = String::new();
    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|error| format!("the running painit did not answer: {error}"))?;
    let answer = answer.trim();
    if answer.is_empty() {
        return Err("the running painit closed the connection without an answer".to_owned());
    }
    serde_json::from_str::<AgentResponse>(answer)
        .map_err(|error| format!("the running painit sent an invalid answer: {error}"))
}

/// Hands `uri` to the painit already showing `vault`, or says none is running.
///
/// # Errors
///
/// Returns a diagnostic when a socket is found but the running window refuses
/// or cannot take the request.
pub fn forward(uri: &str, vault: Option<&Path>) -> Result<Forward, String> {
    let socket = vault
        .and_then(socket_for)
        .or_else(|| {
            uri::parse(uri)
                .ok()
                .and_then(|parsed| parsed.vault().and_then(socket_for_name))
        })
        .or_else(most_recent_socket);
    let Some(socket) = socket else {
        return Ok(Forward::NoInstance);
    };
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&socket) else {
        return Ok(Forward::NoInstance);
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let line = format!("{}\n", uri.replace(['\n', '\r'], ""));
    stream
        .write_all(line.as_bytes())
        .map_err(|error| format!("could not hand the request over: {error}"))?;
    let mut answer = String::new();
    BufReader::new(stream)
        .read_line(&mut answer)
        .map_err(|error| format!("the open painit did not answer: {error}"))?;
    let answer = answer.trim();
    if answer == "ok" {
        Ok(Forward::Handled)
    } else if answer.is_empty() {
        Err("the open painit closed the connection without an answer".to_owned())
    } else {
        Err(answer.strip_prefix("error: ").unwrap_or(answer).to_owned())
    }
}

/// A listening instance for one vault.
#[derive(Debug)]
pub struct InstanceServer {
    socket: PathBuf,
    name_file: PathBuf,
    stop: Arc<AtomicBool>,
}

impl InstanceServer {
    /// Binds the vault's socket with the given request queue.
    ///
    /// A stale socket left behind by a crashed process is removed and bound
    /// again; a socket with a live listener returns `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the socket cannot be bound or the thread
    /// cannot be spawned.
    pub fn start_with_requests(
        vault: &Path,
        requests: &RequestQueue,
        agents: &AgentQueue,
        wakeup: &Wakeup,
    ) -> std::io::Result<Option<Self>> {
        let Some(socket) = prepare(vault)? else {
            return Ok(None);
        };
        let Some(listener) = bind_listener(&socket)? else {
            return Ok(None);
        };
        let name_file = socket.with_extension("name");
        let folder = vault
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let _ = std::fs::write(&name_file, folder);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_requests = Arc::clone(requests);
        let worker_agents = Arc::clone(agents);
        let worker_wakeup = wakeup.clone();
        let worker_stop = Arc::clone(&stop);
        let worker_vault = vault.to_path_buf();
        let fallback_name = vault
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        std::thread::Builder::new()
            .name("painit-instance".to_owned())
            .spawn(move || {
                while let Ok((stream, _address)) = listener.accept() {
                    if worker_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let vault = worker_vault.clone();
                    let name = fallback_name.clone();
                    let requests = Arc::clone(&worker_requests);
                    let agents = Arc::clone(&worker_agents);
                    let wakeup = worker_wakeup.clone();
                    let _ = std::thread::Builder::new()
                        .name("painit-instance-client".to_owned())
                        .spawn(move || {
                            accept_one(stream, &vault, &name, &requests, &agents, &wakeup);
                        });
                }
            })?;
        Ok(Some(Self {
            socket,
            name_file,
            stop,
        }))
    }
}

/// Binds `socket`, replacing a stale socket whose listener is gone.
fn bind_listener(socket: &Path) -> std::io::Result<Option<std::os::unix::net::UnixListener>> {
    match std::os::unix::net::UnixListener::bind(socket) {
        Ok(listener) => Ok(Some(listener)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            if std::os::unix::net::UnixStream::connect(socket).is_ok() {
                return Ok(None);
            }
            let _ = std::fs::remove_file(socket);
            let _ = std::fs::remove_file(socket.with_extension("name"));
            match std::os::unix::net::UnixListener::bind(socket) {
                Ok(listener) => Ok(Some(listener)),
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => Ok(None),
                Err(error) => Err(error),
            }
        }
        Err(error) => Err(error),
    }
}

/// Keeps one listening instance bound to the vault the window currently shows.
///
/// The composition root creates one supervisor per process, starts it with
/// the initial vault when there is one, and calls [`Self::set_vault`] whenever
/// the window opens or switches vaults.
#[derive(Debug)]
pub struct InstanceSupervisor {
    requests: RequestQueue,
    agents: AgentQueue,
    wakeup: Wakeup,
    server: Mutex<Option<InstanceServer>>,
}

impl InstanceSupervisor {
    /// Creates a supervisor that queues requests on `requests`.
    #[must_use]
    pub const fn new(requests: RequestQueue, agents: AgentQueue, wakeup: Wakeup) -> Self {
        Self {
            requests,
            agents,
            wakeup,
            server: Mutex::new(None),
        }
    }

    /// Rebinds the listener to `vault`, leaving a live listener for the same
    /// vault untouched.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the new socket cannot be bound.
    pub fn set_vault(&self, vault: &Path) -> std::io::Result<()> {
        let mut current = match self.server.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        // Compare sockets, not paths: the same vault opened through a link has
        // the same socket, and rebinding would remove the one in use.
        if current
            .as_ref()
            .is_some_and(|server| Some(&server.socket) == socket_for(vault).as_ref())
        {
            return Ok(());
        }
        let next =
            InstanceServer::start_with_requests(vault, &self.requests, &self.agents, &self.wakeup)?;
        *current = next;
        drop(current);
        Ok(())
    }
}

impl Drop for InstanceServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the listener thread blocked in `accept` so it can exit.
        let _ = std::os::unix::net::UnixStream::connect(&self.socket);
        let _ = std::fs::remove_file(&self.socket);
        let _ = std::fs::remove_file(&self.name_file);
    }
}

fn accept_one(
    stream: std::os::unix::net::UnixStream,
    vault: &Path,
    fallback_name: &str,
    requests: &RequestQueue,
    agents: &AgentQueue,
    wakeup: &Wakeup,
) {
    // macOS and BSD accepted sockets inherit the listener's non-blocking flag,
    // so restore blocking mode before reading the request.
    if stream.set_nonblocking(false).is_err() {
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    match BufReader::new(&stream).read_line(&mut line) {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }
    let trimmed = line.trim();
    let answer = if trimmed.starts_with('{') {
        let response = match serde_json::from_str::<AgentRequest>(trimmed) {
            Ok(request) => agent::submit_with_wakeup(agents, request, Some(wakeup))
                .unwrap_or_else(AgentResponse::err),
            Err(error) => AgentResponse::err(format!("invalid query: {error}")),
        };
        serde_json::to_string(&response)
            .unwrap_or_else(|error| format!("{{\"ok\":false,\"error\":\"{error}\"}}"))
    } else {
        match super::uri::apply(vault, fallback_name, trimmed) {
            Ok(Some(request)) => {
                let mut queue = match requests.lock() {
                    Ok(queue) => queue,
                    Err(poisoned) => poisoned.into_inner(),
                };
                queue.push_back(request);
                drop(queue);
                wakeup.notify();
                "ok".to_owned()
            }
            Ok(None) => "ok".to_owned(),
            Err(error) => format!("error: {error}"),
        }
    };
    let mut writer = stream;
    let _ = writer.write_all(format!("{answer}\n").as_bytes());
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::indexing_slicing,
        reason = "tests assert on fixed JSON response positions"
    )]

    use super::{prepare, socket_for_name};
    use crate::cli::uri;
    use painit_ui::StartupRequest;
    use painit_ui::agent;
    use painit_ui::startup::{self, RequestQueue};
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn agents() -> agent::AgentQueue {
        agent::queue()
    }

    fn wakeup() -> painit_ui::wakeup::Wakeup {
        painit_ui::wakeup::channel().0
    }

    #[test]
    fn open_and_search_become_startup_requests() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let request = uri::apply(&vault, "Notes", "painit://open?file=Daily")
            .expect("resolves")
            .expect("a request");
        assert_eq!(request.note.as_deref(), Some("Daily.md"));
        let request = uri::apply(&vault, "Notes", "obsidian://search?query=tag%3Ap")
            .expect("resolves")
            .expect("a request");
        assert_eq!(request.search.as_deref(), Some("tag:p"));
        let request = uri::apply(&vault, "Notes", "painit://open?action=daily")
            .expect("resolves")
            .expect("a request");
        assert!(request.daily);
        assert_eq!(request.note, None);
    }

    #[test]
    fn another_vault_is_refused() {
        let directory = tempfile::tempdir().expect("a temp dir");
        assert!(
            uri::apply(
                directory.path(),
                "Notes",
                "painit://open?file=A&vault=Other"
            )
            .is_err()
        );
    }

    #[test]
    fn a_new_note_is_written_and_silent_still_writes() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        assert!(
            uri::apply(
                &vault,
                "Notes",
                "painit://new?path=Sub%2FNew.md&content=hi&silent"
            )
            .expect("resolves")
            .is_none()
        );
        assert_eq!(
            std::fs::read_to_string(vault.join("Sub/New.md")).expect("written"),
            "hi"
        );
        let request = uri::apply(
            &vault,
            "Notes",
            "painit://new?path=Sub%2FNew.md&content=+more&append",
        )
        .expect("resolves")
        .expect("a request");
        assert_eq!(request.note.as_deref(), Some("Sub/New.md"));
        let edit = request.edit.expect("a change to confirm");
        assert_eq!(edit.note.as_str(), "Sub/New.md");
        assert_eq!(edit.applied_to("hi"), "hi+more");
        assert_eq!(
            std::fs::read_to_string(vault.join("Sub/New.md")).expect("untouched"),
            "hi"
        );
    }

    /// Any web page can open a `painit://` link.
    #[test]
    fn a_link_never_changes_an_existing_note_by_itself() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        std::fs::write(vault.join("Diary.md"), "years of work").expect("a note");
        for (flag, expected) in [
            ("overwrite", "x"),
            ("append", "years of workx"),
            ("prepend", "xyears of work"),
        ] {
            let raw = format!("painit://new?path=Diary.md&content=x&{flag}&silent");
            let request = uri::apply(&vault, "Notes", &raw)
                .expect("resolves")
                .expect("a request");
            assert_eq!(request.note, None, "silent does not open the note");
            let edit = request.edit.expect("a change to confirm");
            assert_eq!(edit.applied_to("years of work"), expected);
            assert_eq!(
                std::fs::read_to_string(vault.join("Diary.md")).expect("untouched"),
                "years of work"
            );
        }
    }

    #[test]
    fn a_parent_directory_escape_is_refused() {
        let directory = tempfile::tempdir().expect("a temp dir");
        assert!(
            uri::apply(
                directory.path(),
                "Notes",
                "painit://new?path=..%2FOutside.md&content=x"
            )
            .is_err()
        );
    }

    #[test]
    fn a_new_uri_cannot_write_outside_the_notes() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(vault.join(".git")).expect("a repository");
        std::fs::write(vault.join(".git/config"), "[core]\n").expect("a git config");
        for path in [
            ".git%2Fconfig",
            ".GIT%2Fconfig",
            ".git%2Fnote.md",
            "Sub%2F.git%2Fnote.md",
            ".painit%2Fapp.json",
            ".painit%2Fnote.md",
            ".trash%2Fnote.md",
            "run.sh",
        ] {
            let raw = format!("painit://new?path={path}&overwrite&silent&content=x");
            assert!(uri::apply(&vault, "Notes", &raw).is_err(), "{path}");
        }
        assert_eq!(
            std::fs::read_to_string(vault.join(".git/config")).expect("config"),
            "[core]\n"
        );
        assert!(!vault.join(".git/note.md").exists());
        assert!(!vault.join("run.sh").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_new_uri_does_not_follow_a_symlink_out_of_the_vault() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        let outside = directory.path().join("outside");
        std::fs::create_dir_all(&vault).expect("a vault");
        std::fs::create_dir_all(&outside).expect("an outside folder");
        std::os::unix::fs::symlink(&outside, vault.join("link")).expect("a symlink");
        assert!(uri::apply(&vault, "Notes", "painit://new?path=link%2FNew.md&content=x").is_err());
        assert!(!outside.join("New.md").exists());
    }

    #[test]
    fn a_dotted_note_name_gets_the_markdown_extension() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let request = uri::apply(
            directory.path(),
            "Notes",
            "painit://new?name=v1.2&content=x",
        )
        .expect("resolves")
        .expect("a request");
        assert_eq!(request.note.as_deref(), Some("v1.2.md"));
        assert!(directory.path().join("v1.2.md").is_file());
    }

    #[test]
    fn sockets_are_named_after_the_vault_and_can_be_found_by_name() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Probe Vault");
        std::fs::create_dir_all(&vault).expect("a vault");
        let socket = prepare(&vault)
            .expect("prepare the socket folder")
            .expect("a socket folder");
        assert!(socket.to_string_lossy().ends_with(".sock"));
        std::fs::write(&socket, b"probe").expect("socket placeholder");
        let name = socket.with_extension("name");
        std::fs::write(&name, "Probe Vault").expect("name file");
        assert_eq!(
            socket_for_name("probe vault").as_deref(),
            Some(socket.as_path())
        );
        let _ = std::fs::remove_file(name);
        let _ = std::fs::remove_file(socket);
    }

    #[test]
    fn a_second_launch_hands_a_uri_to_the_listening_window() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let queue = RequestQueue::default();
        let agents = agents();
        let _server =
            super::InstanceServer::start_with_requests(&vault, &queue, &agents, &wakeup())
                .expect("the socket binds")
                .expect("a server");
        let forwarded = super::forward("painit://open?file=Daily", Some(&vault)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
        let queued = startup::drain(&queue);
        assert_eq!(queued.len(), 1);
        assert_eq!(
            queued.first().and_then(|request| request.note.as_deref()),
            Some("Daily.md")
        );
    }

    #[test]
    fn a_forwarded_request_wakes_the_ui_thread() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let queue = RequestQueue::default();
        let agents = agents();
        let (wakeup, mut receiver) = painit_ui::wakeup::channel();
        let _server = super::InstanceServer::start_with_requests(&vault, &queue, &agents, &wakeup)
            .expect("the socket binds")
            .expect("a server");
        let forwarded = super::forward("painit://open?file=Daily", Some(&vault)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
        let deadline = Instant::now() + Duration::from_secs(5);
        while receiver.try_wait() != Some(true) {
            assert!(
                Instant::now() < deadline,
                "the listener did not wake the UI"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_stale_socket_is_replaced_by_a_new_server() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let socket = prepare(&vault)
            .expect("prepare the socket folder")
            .expect("a socket folder");
        let _ = std::fs::remove_file(&socket);
        {
            // A bound listener that is dropped without unlinking its path
            // leaves the socket file behind with nobody accepting on it.
            let listener = std::os::unix::net::UnixListener::bind(&socket)
                .expect("bind the placeholder socket");
            drop(listener);
        }
        assert!(socket.exists(), "the stale socket file remains");
        let queue = RequestQueue::default();
        let _server =
            super::InstanceServer::start_with_requests(&vault, &queue, &agents(), &wakeup())
                .expect("the stale socket is replaced")
                .expect("a server binds");
        let forwarded = super::forward("painit://open?file=Daily", Some(&vault)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
        let queued = startup::drain(&queue);
        assert_eq!(queued.len(), 1);
    }

    #[test]
    fn a_live_socket_is_not_replaced() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let queue = RequestQueue::default();
        let agents = agents();
        let _first = super::InstanceServer::start_with_requests(&vault, &queue, &agents, &wakeup())
            .expect("the socket binds")
            .expect("a server");
        let second = super::InstanceServer::start_with_requests(&vault, &queue, &agents, &wakeup())
            .expect("binding is attempted");
        assert!(second.is_none());
        let forwarded = super::forward("painit://open?file=Daily", Some(&vault)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
        let queued = startup::drain(&queue);
        assert_eq!(queued.len(), 1);
    }

    #[test]
    fn stale_socket_is_not_chosen_without_a_vault() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let socket = prepare(&vault)
            .expect("prepare the socket folder")
            .expect("a socket folder");
        let _ = std::fs::remove_file(&socket);
        {
            let listener = std::os::unix::net::UnixListener::bind(&socket)
                .expect("bind the placeholder socket");
            drop(listener);
        }
        assert!(socket.exists(), "the stale socket file remains");
        assert_ne!(
            super::most_recent_socket().as_deref(),
            Some(socket.as_path())
        );
        let _ = std::fs::remove_file(socket);
    }

    #[test]
    fn live_socket_selection_orders_and_skips_stale_sockets() {
        use std::time::{Duration, UNIX_EPOCH};

        let directory = tempfile::tempdir().expect("a temp dir");
        let live_path = directory.path().join("live.sock");
        let stale_path = directory.path().join("stale.sock");
        let _live_listener =
            std::os::unix::net::UnixListener::bind(&live_path).expect("bind live socket");
        {
            let listener =
                std::os::unix::net::UnixListener::bind(&stale_path).expect("bind stale socket");
            drop(listener);
        }
        assert!(stale_path.exists(), "stale socket file remains");

        let older = UNIX_EPOCH + Duration::from_secs(10);
        let newer = UNIX_EPOCH + Duration::from_secs(20);

        // Newer stale socket first in the input must still lose to the live one.
        assert_eq!(
            super::select_most_recent_live_socket(vec![
                (newer, stale_path.clone()),
                (older, live_path.clone()),
            ]),
            Some(live_path.clone())
        );
        assert_eq!(
            super::select_most_recent_live_socket(vec![
                (older, live_path.clone()),
                (newer, stale_path.clone()),
            ]),
            Some(live_path.clone())
        );
        // A live-only list must be selected, never return None.
        assert_eq!(
            super::select_most_recent_live_socket(vec![(older, live_path.clone())]),
            Some(live_path)
        );
        assert_eq!(
            super::select_most_recent_live_socket(vec![(newer, stale_path)]),
            None
        );
        assert_eq!(super::select_most_recent_live_socket(Vec::new()), None);
    }

    #[test]
    fn switching_vaults_rebinds_the_listener() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let first = directory.path().join("First");
        let second = directory.path().join("Second");
        std::fs::create_dir_all(&first).expect("a vault");
        std::fs::create_dir_all(&second).expect("a vault");
        let queue = RequestQueue::default();
        let supervisor = super::InstanceSupervisor::new(Arc::clone(&queue), agents(), wakeup());
        supervisor.set_vault(&first).expect("binds the first vault");
        let first_socket = super::socket_for(&first).expect("a socket path");
        assert!(first_socket.exists());

        supervisor.set_vault(&first).expect("same vault is a no-op");
        assert!(first_socket.exists());

        supervisor
            .set_vault(&second)
            .expect("binds the second vault");
        assert!(!first_socket.exists());
        let second_socket = super::socket_for(&second).expect("a socket path");
        assert!(second_socket.exists());
        let forwarded = super::forward("painit://open?file=Daily", Some(&second)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
        let queued = startup::drain(&queue);
        assert_eq!(queued.len(), 1);
        assert_eq!(
            queued.first().and_then(|request| request.note.as_deref()),
            Some("Daily.md")
        );
    }

    #[test]
    fn opening_the_same_vault_through_a_link_keeps_the_listener() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        let alias = directory.path().join("Alias");
        std::fs::create_dir_all(&vault).expect("a vault");
        std::os::unix::fs::symlink(&vault, &alias).expect("a link");
        let queue = RequestQueue::default();
        let supervisor = super::InstanceSupervisor::new(Arc::clone(&queue), agents(), wakeup());
        supervisor.set_vault(&vault).expect("binds the vault");
        supervisor.set_vault(&alias).expect("same vault");
        let forwarded = super::forward("painit://open?file=Daily", Some(&vault)).expect("sends");
        assert_eq!(forwarded, super::Forward::Handled);
    }

    #[test]
    fn agent_queries_are_answered_over_the_socket() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let queue = RequestQueue::default();
        let agents = agents();
        let _server =
            super::InstanceServer::start_with_requests(&vault, &queue, &agents, &wakeup())
                .expect("the socket binds")
                .expect("a server");
        let worker_agents = Arc::clone(&agents);
        let worker = std::thread::spawn(move || {
            for _ in 0..200 {
                let answered = agent::drain_with(&worker_agents, |request| {
                    agent::AgentResponse::ok(serde_json::json!({"method": request.method}))
                });
                if answered > 0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let request =
            agent::AgentRequest::new("search".to_owned(), serde_json::json!({"query": "needle"}));
        let response = super::send_agent_request(Some(&vault), None, &request).expect("answered");
        worker.join().expect("worker");
        assert!(response.ok, "{:?}", response.error);
        assert_eq!(
            response.result.expect("a result")["method"],
            serde_json::json!("search")
        );
    }

    #[test]
    fn a_nonblocking_accepted_stream_waits_for_the_request() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let (mut client, server) = std::os::unix::net::UnixStream::pair().expect("a socket pair");
        server
            .set_nonblocking(true)
            .expect("the accepted stream inherits non-blocking mode");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read timeout");
        let queue = RequestQueue::default();
        let handler_queue = Arc::clone(&queue);
        let handler_agents = agents();
        let handler_wakeup = wakeup();
        let handler = std::thread::spawn(move || {
            super::accept_one(
                server,
                &vault,
                "Notes",
                &handler_queue,
                &handler_agents,
                &handler_wakeup,
            );
        });
        // The client writes only after the server has started reading.
        std::thread::sleep(Duration::from_millis(50));
        client
            .write_all(b"painit://open?file=Daily\n")
            .expect("the request is sent");
        let mut answer = String::new();
        BufReader::new(&client)
            .read_line(&mut answer)
            .expect("the server answers");
        handler.join().expect("the handler finishes");
        assert_eq!(answer.trim(), "ok");
        let queued = startup::drain(&queue);
        assert_eq!(queued.len(), 1);
        assert_eq!(
            queued.first().and_then(|request| request.note.as_deref()),
            Some("Daily.md")
        );
    }

    #[test]
    fn a_forwarded_request_closed_without_an_answer_is_an_error() {
        let directory = tempfile::tempdir().expect("a temp dir");
        let vault = directory.path().join("Notes");
        std::fs::create_dir_all(&vault).expect("a vault");
        let socket = prepare(&vault)
            .expect("prepare the socket folder")
            .expect("a socket folder");
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("binds");
        let acceptor = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accepts");
            let mut request = String::new();
            let _ = BufReader::new(&stream).read_line(&mut request);
            drop(stream);
        });
        let error = super::forward("painit://open?file=Daily", Some(&vault))
            .expect_err("an empty answer is not success");
        acceptor.join().expect("the acceptor finishes");
        assert!(error.contains("without an answer"), "{error}");
    }

    #[test]
    fn draining_returns_every_request_in_order() {
        let queue = RequestQueue::default();
        queue
            .lock()
            .expect("queue")
            .push_back(StartupRequest::new(None, Some("A".into()), None));
        queue
            .lock()
            .expect("queue")
            .push_back(StartupRequest::new(None, Some("B".into()), None));
        assert_eq!(startup::drain(&queue).len(), 2);
        assert_eq!(startup::drain(&queue), Vec::new());
    }
}
