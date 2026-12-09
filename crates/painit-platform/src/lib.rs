//! Operating-system and desktop adapters for `painit`.
//!
//! The crate isolates every platform-specific concern from the domain:
//!
//! - [`PlatformPaths`] resolves XDG, Windows, and macOS application directories.
//! - [`FsVault`] implements crash-safe note persistence and recursive scanning.
//! - [`VaultWatcher`] turns external filesystem changes into debounced,
//!   domain-typed [`painit_core::VaultChange`] events.
//! - [`DesktopEnvironment`] reports Linux Wayland/X11 session details and
//!   exposes non-GUI folder-picker and clipboard ports.
//!
//! All filesystem APIs are synchronous by design. Call them from a blocking
//! worker, never from a GPUI render callback and never inside an `async fn`.

pub mod desktop_env;
pub mod error;
pub mod fs_vault;
pub mod paths;
pub mod watcher;

pub use desktop_env::{
    Clipboard, DesktopEnvironment, DesktopServices, FolderPicker, SessionType,
    UnavailableClipboard, UnavailableFolderPicker,
};
pub use error::PlatformError;
pub use fs_vault::{FileDiagnostic, FileDiagnosticKind, FsVault, ScanReport, VaultLayout};
pub use paths::PlatformPaths;
pub use watcher::{VaultWatcher, WatcherOptions};
