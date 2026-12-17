//! What a command line or `painit://` URI asks the window to open at startup.
//!
//! The CLI lives in `painit-app`, but the running window is a `painit-ui`
//! type. This small value crosses that boundary: the composition root resolves
//! a path argument into a vault and a note, then [`crate::launch_app`] hands
//! the request to [`crate::WorkspaceView::apply_startup_request`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Requests received from a second launch, waiting for the UI thread.
pub type RequestQueue = Arc<Mutex<VecDeque<StartupRequest>>>;

/// Called after the window finishes opening or switching to a vault.
pub type VaultListener = Arc<dyn Fn(&Path) + Send + Sync>;

/// One startup action: a vault, a note inside it, and an optional search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupRequest {
    /// Vault to open when the window does not have it already.
    pub vault: Option<PathBuf>,
    /// Vault-relative note path, or a note name the index resolves.
    pub note: Option<String>,
    /// Search query to put in the Search pane.
    pub search: Option<String>,
}

impl StartupRequest {
    /// Creates a request from its parts.
    #[must_use]
    pub fn new(vault: Option<PathBuf>, note: Option<String>, search: Option<String>) -> Self {
        Self {
            vault,
            note,
            search,
        }
    }

    /// Whether the request asks for nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vault.is_none() && self.note.is_none() && self.search.is_none()
    }

    /// Fills in the vault this request should open, keeping an existing one.
    #[must_use]
    pub fn with_vault(mut self, vault: PathBuf) -> Self {
        if self.vault.is_none() {
            self.vault = Some(vault);
        }
        self
    }
}

/// Drains queued requests in order, recovering a poisoned queue.
#[must_use]
pub fn drain(queue: &RequestQueue) -> Vec<StartupRequest> {
    let mut queue = match queue.lock() {
        Ok(queue) => queue,
        Err(poisoned) => poisoned.into_inner(),
    };
    queue.drain(..).collect()
}
