//! Linux Wayland/X11 awareness and non-GUI desktop integration ports.
//!
//! GPUI owns the live window, native file picker, and clipboard on the UI
//! thread. This module exposes small, testable ports for the remaining
//! composition-root and headless paths, plus session diagnostics that the app
//! can log before creating a window.

use std::fmt::Debug;
use std::path::PathBuf;
use std::sync::Arc;

use crate::error::PlatformError;

/// Desktop session protocol detected for the current process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SessionType {
    /// A Wayland compositor session.
    Wayland,
    /// An X11 session.
    X11,
    /// A native Windows session.
    Windows,
    /// A native macOS session.
    MacOs,
    /// No display-server information was available.
    #[default]
    Unknown,
}

impl SessionType {
    /// Returns a short human-readable label for diagnostics.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wayland => "Wayland",
            Self::X11 => "X11",
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Unknown => "unknown",
        }
    }
}

/// Detected desktop environment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DesktopEnvironment {
    session: SessionType,
}

impl DesktopEnvironment {
    /// Detects the session from the current process environment.
    #[must_use]
    pub fn detect() -> Self {
        Self {
            session: detect_session(),
        }
    }

    /// Creates an environment for an explicitly known session.
    ///
    /// This is primarily useful for tests and for composition roots that already
    /// inspected the environment themselves.
    #[must_use]
    pub const fn with_session(session: SessionType) -> Self {
        Self { session }
    }

    /// Returns the detected session type.
    #[must_use]
    pub const fn session(&self) -> SessionType {
        self.session
    }

    /// Returns whether the session uses the Wayland protocol.
    #[must_use]
    pub const fn is_wayland(&self) -> bool {
        matches!(self.session, SessionType::Wayland)
    }

    /// Returns whether the session uses the X11 protocol.
    #[must_use]
    pub const fn is_x11(&self) -> bool {
        matches!(self.session, SessionType::X11)
    }

    /// Returns whether the platform is Linux-like and needs a display server.
    #[must_use]
    pub const fn is_linux_desktop(&self) -> bool {
        matches!(self.session, SessionType::Wayland | SessionType::X11)
    }
}

fn detect_session() -> SessionType {
    if cfg!(target_os = "windows") {
        return SessionType::Windows;
    }
    if cfg!(target_os = "macos") {
        return SessionType::MacOs;
    }

    let xdg_session =
        std::env::var_os("XDG_SESSION_TYPE").map(|value| value.to_string_lossy().into_owned());
    session_from_hints(
        xdg_session.as_deref(),
        SessionHints {
            wayland_display: std::env::var_os("WAYLAND_DISPLAY")
                .is_some_and(|value| !value.is_empty()),
            wayland_socket: std::env::var_os("WAYLAND_SOCKET")
                .is_some_and(|value| !value.is_empty()),
            display: std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty()),
        },
    )
}

/// Non-authoritative environment hints consulted when `XDG_SESSION_TYPE` is unset.
#[derive(Debug, Clone, Copy, Default)]
struct SessionHints {
    wayland_display: bool,
    wayland_socket: bool,
    display: bool,
}

/// Resolves the session type from environment hints.
///
/// An explicit `XDG_SESSION_TYPE` value is authoritative: an unrecognized value
/// such as `tty` or `mir` does
/// not fall through to a stale `DISPLAY`.
fn session_from_hints(xdg_session: Option<&str>, hints: SessionHints) -> SessionType {
    if let Some(session) = xdg_session.filter(|value| !value.trim().is_empty()) {
        if session.eq_ignore_ascii_case("wayland") {
            return SessionType::Wayland;
        }
        if session.eq_ignore_ascii_case("x11") {
            return SessionType::X11;
        }
        return SessionType::Unknown;
    }
    if hints.wayland_display || hints.wayland_socket {
        SessionType::Wayland
    } else if hints.display {
        SessionType::X11
    } else {
        SessionType::Unknown
    }
}

/// Port for a native folder-selection dialog.
///
/// Implementations must be safe to call from a blocking worker. GPUI supplies
/// the interactive implementation; [`UnavailableFolderPicker`] is the headless
/// fallback used by tests and composition roots without a GUI.
pub trait FolderPicker: Debug + Send + Sync {
    /// Shows a folder picker and returns the chosen folder.
    ///
    /// Returns `Ok(None)` when the user cancels the dialog.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::UnsupportedDesktopFeature`] when no native
    /// picker is available in the current environment.
    fn pick_folder(&self) -> Result<Option<PathBuf>, PlatformError>;
}

/// Folder picker used when no native dialog is available.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableFolderPicker;

impl FolderPicker for UnavailableFolderPicker {
    fn pick_folder(&self) -> Result<Option<PathBuf>, PlatformError> {
        Err(PlatformError::UnsupportedDesktopFeature {
            feature: "native folder picker",
        })
    }
}

/// Port for plain-text clipboard access.
///
/// Implementations must be safe to call from a blocking worker. GPUI supplies
/// the interactive implementation; [`UnavailableClipboard`] is the headless
/// fallback.
pub trait Clipboard: Debug + Send + Sync {
    /// Reads the current clipboard text.
    ///
    /// Returns `Ok(None)` when the clipboard does not contain text.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::UnsupportedDesktopFeature`] when no clipboard
    /// backend is available in the current environment.
    fn read_text(&self) -> Result<Option<String>, PlatformError>;

    /// Replaces the clipboard with `text`.
    ///
    /// # Errors
    ///
    /// Returns [`PlatformError::UnsupportedDesktopFeature`] when no clipboard
    /// backend is available in the current environment.
    fn write_text(&self, text: &str) -> Result<(), PlatformError>;
}

/// Clipboard used when no native backend is available.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnavailableClipboard;

impl Clipboard for UnavailableClipboard {
    fn read_text(&self) -> Result<Option<String>, PlatformError> {
        Err(PlatformError::UnsupportedDesktopFeature {
            feature: "system clipboard",
        })
    }

    fn write_text(&self, _text: &str) -> Result<(), PlatformError> {
        Err(PlatformError::UnsupportedDesktopFeature {
            feature: "system clipboard",
        })
    }
}

/// Bundle of desktop integration ports used by the composition root.
#[derive(Debug, Clone)]
pub struct DesktopServices {
    environment: DesktopEnvironment,
    folder_picker: Arc<dyn FolderPicker>,
    clipboard: Arc<dyn Clipboard>,
}

impl DesktopServices {
    /// Creates a service bundle from concrete adapters.
    #[must_use]
    pub fn new(
        environment: DesktopEnvironment,
        folder_picker: Arc<dyn FolderPicker>,
        clipboard: Arc<dyn Clipboard>,
    ) -> Self {
        Self {
            environment,
            folder_picker,
            clipboard,
        }
    }

    /// Creates a headless bundle with unsupported desktop integrations.
    #[must_use]
    pub fn headless() -> Self {
        Self::new(
            DesktopEnvironment::detect(),
            Arc::new(UnavailableFolderPicker),
            Arc::new(UnavailableClipboard),
        )
    }

    /// Returns the detected desktop environment.
    #[must_use]
    pub const fn environment(&self) -> DesktopEnvironment {
        self.environment
    }

    /// Returns the configured folder picker.
    #[must_use]
    pub fn folder_picker(&self) -> &dyn FolderPicker {
        self.folder_picker.as_ref()
    }

    /// Returns the configured clipboard.
    #[must_use]
    pub fn clipboard(&self) -> &dyn Clipboard {
        self.clipboard.as_ref()
    }

    /// Selects a folder through the configured picker.
    ///
    /// # Errors
    ///
    /// Propagates [`PlatformError`] from the configured picker.
    pub fn select_folder(&self) -> Result<Option<PathBuf>, PlatformError> {
        self.folder_picker.pick_folder()
    }

    /// Reads clipboard text through the configured backend.
    ///
    /// # Errors
    ///
    /// Propagates [`PlatformError`] from the configured clipboard.
    pub fn clipboard_text(&self) -> Result<Option<String>, PlatformError> {
        self.clipboard.read_text()
    }

    /// Writes clipboard text through the configured backend.
    ///
    /// # Errors
    ///
    /// Propagates [`PlatformError`] from the configured clipboard.
    pub fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        self.clipboard.write_text(text)
    }
}

impl Default for DesktopServices {
    fn default() -> Self {
        Self::headless()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Clipboard, DesktopEnvironment, DesktopServices, FolderPicker, SessionHints, SessionType,
        UnavailableClipboard, UnavailableFolderPicker, session_from_hints,
    };
    use crate::error::PlatformError;

    #[test]
    fn explicit_sessions_report_linux_desktop_state() {
        let wayland = DesktopEnvironment::with_session(SessionType::Wayland);
        assert!(wayland.is_wayland());
        assert!(!wayland.is_x11());
        assert!(wayland.is_linux_desktop());

        let x11 = DesktopEnvironment::with_session(SessionType::X11);
        assert!(x11.is_x11());
        assert!(x11.is_linux_desktop());

        let headless = DesktopEnvironment::with_session(SessionType::Unknown);
        assert!(!headless.is_linux_desktop());
        assert_eq!(headless.session().label(), "unknown");
    }

    #[test]
    fn session_hints_prefer_explicit_values_and_wayland_sockets() {
        assert_eq!(
            session_from_hints(
                Some("wayland"),
                SessionHints {
                    display: true,
                    ..SessionHints::default()
                }
            ),
            SessionType::Wayland
        );
        assert_eq!(
            session_from_hints(
                Some("x11"),
                SessionHints {
                    wayland_display: true,
                    ..SessionHints::default()
                }
            ),
            SessionType::X11
        );
        // A stale DISPLAY must not override an explicit non-graphical session.
        assert_eq!(
            session_from_hints(
                Some("tty"),
                SessionHints {
                    display: true,
                    ..SessionHints::default()
                }
            ),
            SessionType::Unknown
        );
        assert_eq!(
            session_from_hints(
                None,
                SessionHints {
                    wayland_socket: true,
                    display: true,
                    ..SessionHints::default()
                }
            ),
            SessionType::Wayland
        );
        assert_eq!(
            session_from_hints(
                None,
                SessionHints {
                    display: true,
                    ..SessionHints::default()
                }
            ),
            SessionType::X11
        );
    }

    #[test]
    fn detection_returns_a_known_variant() {
        let environment = DesktopEnvironment::detect();
        assert!(matches!(
            environment.session(),
            SessionType::Wayland
                | SessionType::X11
                | SessionType::Windows
                | SessionType::MacOs
                | SessionType::Unknown
        ));
    }

    #[test]
    fn unavailable_adapters_report_unsupported_features() {
        assert!(matches!(
            UnavailableFolderPicker.pick_folder(),
            Err(PlatformError::UnsupportedDesktopFeature { .. })
        ));
        assert!(matches!(
            UnavailableClipboard.read_text(),
            Err(PlatformError::UnsupportedDesktopFeature { .. })
        ));
        assert!(matches!(
            UnavailableClipboard.write_text("hello"),
            Err(PlatformError::UnsupportedDesktopFeature { .. })
        ));
    }

    #[test]
    fn headless_services_delegate_to_fallbacks() {
        let services = DesktopServices::headless();
        assert!(services.select_folder().is_err());
        assert!(services.clipboard_text().is_err());
        assert!(services.set_clipboard_text("hello").is_err());
    }
}
