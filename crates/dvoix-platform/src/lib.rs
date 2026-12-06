//! Operating-system and desktop adapters for `dvoix`.
//!
//! The crate isolates every platform-specific concern from the domain:
//!
//! - [`PlatformPaths`] resolves XDG, Windows, and macOS application directories.
//! - [`DesktopEnvironment`] reports Linux Wayland/X11 session details and
//!   exposes non-GUI folder-picker and clipboard ports.
//!
//! All filesystem APIs are synchronous by design. Call them from a blocking
//! worker, never from a GPUI render callback and never inside an `async fn`.

pub mod desktop_env;
pub mod error;
pub mod paths;

pub use desktop_env::{
    Clipboard, DesktopEnvironment, DesktopServices, FolderPicker, SessionType,
    UnavailableClipboard, UnavailableFolderPicker,
};
pub use error::PlatformError;
pub use paths::PlatformPaths;
