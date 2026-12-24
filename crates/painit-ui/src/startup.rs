//! What a command line or `painit://` URI asks the window to open at startup.
//!
//! The CLI lives in `painit-app`, but the running window is a `painit-ui`
//! type. This small value crosses that boundary: the composition root resolves
//! a path argument into a vault and a note, then [`crate::launch_app`] hands
//! the request to [`crate::WorkspaceView::apply_startup_request`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use painit_core::NotePath;

/// Requests received from a second launch, waiting for the UI thread.
pub type RequestQueue = Arc<Mutex<VecDeque<StartupRequest>>>;

/// Called after the window finishes opening or switching to a vault.
pub type VaultListener = Arc<dyn Fn(&Path) + Send + Sync>;

/// How a link combines its text with a note that already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkEditMode {
    /// Add the text at the end.
    Append,
    /// Add the text at the start of the body, below any properties.
    Prepend,
    /// Replace everything.
    Overwrite,
}

/// A change to an existing note that a `painit://` link asks for.
///
/// Any web page can open such a link, so the window shows it to the user
/// instead of applying it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEdit {
    /// The note to change.
    pub note: NotePath,
    /// The text the link carries.
    pub content: String,
    /// What to do with the text.
    pub mode: LinkEditMode,
}

impl LinkEdit {
    /// The note's text after the change.
    #[must_use]
    pub fn applied_to(&self, current: &str) -> String {
        match self.mode {
            LinkEditMode::Append => format!("{current}{}", self.content),
            LinkEditMode::Overwrite => self.content.clone(),
            LinkEditMode::Prepend => {
                let body = painit_core::split_document(current).body;
                let start = current.len().saturating_sub(body.len());
                let (properties, body) = current.split_at_checked(start).unwrap_or(("", current));
                format!("{properties}{}{body}", self.content)
            }
        }
    }
}

/// One startup action: a vault, a note inside it, and an optional search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupRequest {
    /// Vault to open when the window does not have it already.
    pub vault: Option<PathBuf>,
    /// Vault-relative note path, or a note name the index resolves.
    pub note: Option<String>,
    /// Search query to put in the Search pane.
    pub search: Option<String>,
    /// Open today's daily note, creating it when it does not exist.
    pub daily: bool,
    /// A change to an existing note, applied only after the user agrees.
    pub edit: Option<LinkEdit>,
}

impl StartupRequest {
    /// Creates a request from its parts.
    #[must_use]
    pub fn new(vault: Option<PathBuf>, note: Option<String>, search: Option<String>) -> Self {
        Self {
            vault,
            note,
            search,
            daily: false,
            edit: None,
        }
    }

    /// Opens today's daily note.
    #[must_use]
    pub fn with_daily(mut self) -> Self {
        self.daily = true;
        self
    }

    /// Adds a change the user has to confirm.
    #[must_use]
    pub fn with_edit(mut self, edit: LinkEdit) -> Self {
        self.edit = Some(edit);
        self
    }

    /// Whether the request asks for nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.vault.is_none()
            && self.note.is_none()
            && self.search.is_none()
            && !self.daily
            && self.edit.is_none()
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
