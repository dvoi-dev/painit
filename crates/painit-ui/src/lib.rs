#![allow(
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::needless_pass_by_value,
    clippy::needless_pass_by_ref_mut,
    clippy::assigning_clones,
    clippy::redundant_clone,
    clippy::option_if_let_else,
    clippy::single_match,
    clippy::map_unwrap_or,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::use_self,
    clippy::if_same_then_else,
    clippy::collapsible_if,
    clippy::struct_excessive_bools,
    clippy::manual_let_else,
    clippy::redundant_closure,
    clippy::missing_const_for_fn,
    clippy::derive_partial_eq_without_eq,
    clippy::single_match_else,
    reason = "GPUI view state and event payloads are intentionally explicit; the presentation \
              layer favors readable view code over pedantic micro-lints"
)]

//! GPUI presentation layer for `painit`.
//!
//! The crate exposes a single [`launch_app`] entry point. All operating-system
//! and plugin-runtime work is delegated to a [`UiBackend`] supplied by
//! `painit-app`, keeping the GPUI layer focused on presentation and direct
//! domain state.

pub mod backend;
pub mod declarative;
pub mod preview;
pub mod session;
pub mod text_area;
pub mod theme;
pub mod workspace_view;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use thiserror::Error;

use crate::backend::UiBackend;
pub use crate::backend::{
    ChangeFeed, PluginCatalog, PluginCommand, PluginSummary, PluginTier, PluginToggle,
    ThemeDefinition, UiBackend as UiBackendTrait,
};
pub use crate::session::{
    ConflictKind, ConflictNotice, ConflictResolution, ExternalUpdate, SaveMode, SaveOutcome,
    Session, SessionError, VaultSnapshot,
};
pub use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
pub use crate::theme::Theme;
pub use crate::workspace_view::{AppOptions, WorkspaceView};

/// Errors raised while launching the desktop interface.
#[derive(Debug, Error)]
pub enum UiError {
    /// The platform refused to create the main application window.
    #[error("failed to open the main painit window: {message}")]
    WindowOpen {
        /// Diagnostic message reported by the platform backend.
        message: String,
    },
}

/// Embedded 256px window icon rasterized from `assets/branding/painit-logo.svg`.
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/painit-256.png");

/// Decodes the embedded PNG into the RGBA buffer GPUI uses for X11 window icons.
fn window_icon() -> Option<Arc<image::RgbaImage>> {
    match image::load_from_memory_with_format(WINDOW_ICON_PNG, image::ImageFormat::Png) {
        Ok(decoded) => Some(Arc::new(decoded.into_rgba8())),
        Err(error) => {
            tracing::warn!(?error, "failed to decode the embedded window icon");
            None
        }
    }
}

/// Launches the primary `painit` window and blocks until it is closed.
///
/// # Errors
///
/// Returns [`UiError::WindowOpen`] when GPUI cannot create the main window.
///
/// # Panics
///
/// GPUI's platform initialization may panic when no display server or usable
/// GPU backend is available. That panic originates inside GPUI and cannot be
/// recovered from this wrapper.
pub fn launch_app(
    metadata: painit_core::AppMetadata,
    backend: Arc<dyn UiBackend>,
    options: AppOptions,
) -> Result<(), UiError> {
    let startup_error = Arc::new(Mutex::new(None::<UiError>));
    let error_slot = Arc::clone(&startup_error);
    let title = metadata.name();

    gpui_platform::application().run(move |cx| {
        bind_keys(cx);
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                request_quit(cx);
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..TitlebarOptions::default()
            }),
            app_id: Some("dev.dvoi.painit".to_owned()),
            icon: window_icon(),
            window_min_size: Some(size(px(720.0), px(480.0))),
            ..WindowOptions::default()
        };

        let initial_vault = options.initial_vault.clone();
        cx.spawn(async move |cx| {
            let result = cx
                .open_window(window_options, move |window, cx| {
                    window.set_window_title(title);
                    let view = cx.new(|cx| WorkspaceView::new(cx, Arc::clone(&backend)));
                    let close_view = view.clone();
                    window.on_window_should_close(cx, move |_window, cx| {
                        let should_intercept = {
                            let view = close_view.read(cx);
                            view.has_unsaved_changes() || view.has_active_conflict()
                        };
                        if should_intercept {
                            close_view.update(cx, WorkspaceView::request_close_window);
                            false
                        } else {
                            true
                        }
                    });
                    if let Some(path) = initial_vault {
                        view.update(cx, |view, cx| view.open_initial_vault(path, cx));
                    }
                    view
                })
                .await;

            match result {
                Ok(_handle) => cx.update(|cx| cx.activate(false)),
                Err(error) => {
                    store_error(
                        &error_slot,
                        UiError::WindowOpen {
                            message: error.to_string(),
                        },
                    );
                    cx.update(|cx| request_quit(cx));
                }
            }
        })
        .detach();
    });

    take_error(&startup_error).map_or_else(|| Ok(()), Err)
}

/// Registers the global editor and workspace key bindings.
fn bind_keys(cx: &mut App) {
    use text_area::{
        Backspace, Copy, Cut, Delete, End, Home, InsertNewline, InsertTab, MoveDown, MoveLeft,
        MoveRight, MoveUp, Paste, Redo, SelectAll, SelectDown, SelectLeft, SelectRight, SelectUp,
        Undo,
    };
    use workspace_view::{
        AcceptLink, CloseOverlay, CloseTab, CommandPalette, ConflictKeepLocal, ConflictReload,
        ConflictSaveCopy, FileTreeDown, FileTreeOpen, FileTreeUp, FindInNote, FocusFileTree,
        NewNote, NextTab, OpenSettings, OpenVault, PaletteDown, PaletteUp, PreviousTab,
        QuickSwitch, RenameActiveNote, ReplaceInNote, SaveNote, SettingsDown, SettingsUp,
        SplitDown, SplitRight, ToggleLeftSidebar, TogglePlugins, TogglePreview, ToggleRightSidebar,
        ToggleSelectedPlugin,
    };

    cx.bind_keys([
        // Text editing, available in every text area.
        KeyBinding::new("backspace", Backspace, None),
        KeyBinding::new("delete", Delete, None),
        KeyBinding::new("left", MoveLeft, None),
        KeyBinding::new("right", MoveRight, None),
        KeyBinding::new("up", MoveUp, None),
        KeyBinding::new("down", MoveDown, None),
        KeyBinding::new("shift-left", SelectLeft, None),
        KeyBinding::new("shift-right", SelectRight, None),
        KeyBinding::new("shift-up", SelectUp, None),
        KeyBinding::new("shift-down", SelectDown, None),
        KeyBinding::new("ctrl-a", SelectAll, None),
        KeyBinding::new("cmd-a", SelectAll, None),
        KeyBinding::new("ctrl-v", Paste, None),
        KeyBinding::new("cmd-v", Paste, None),
        KeyBinding::new("ctrl-c", Copy, None),
        KeyBinding::new("cmd-c", Copy, None),
        KeyBinding::new("ctrl-x", Cut, None),
        KeyBinding::new("cmd-x", Cut, None),
        KeyBinding::new("home", Home, None),
        KeyBinding::new("end", End, None),
        KeyBinding::new("enter", InsertNewline, None),
        KeyBinding::new("ctrl-z", Undo, None),
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("ctrl-shift-z", Redo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("ctrl-y", Redo, None),
        // Tab accepts a wikilink completion in the editor.
        KeyBinding::new("tab", AcceptLink, Some("Editor")),
        KeyBinding::new("tab", InsertTab, None),
        // Workspace shortcuts.
        KeyBinding::new("ctrl-p", CommandPalette, Some("Workspace")),
        KeyBinding::new("cmd-p", CommandPalette, Some("Workspace")),
        KeyBinding::new("ctrl-k", QuickSwitch, Some("Workspace")),
        KeyBinding::new("cmd-k", QuickSwitch, Some("Workspace")),
        KeyBinding::new("ctrl-s", SaveNote, Some("Workspace")),
        KeyBinding::new("cmd-s", SaveNote, Some("Workspace")),
        KeyBinding::new("ctrl-e", TogglePreview, Some("Workspace")),
        KeyBinding::new("cmd-e", TogglePreview, Some("Workspace")),
        KeyBinding::new("ctrl-b", ToggleLeftSidebar, Some("Workspace")),
        KeyBinding::new("ctrl-alt-b", ToggleRightSidebar, Some("Workspace")),
        KeyBinding::new("ctrl-n", NewNote, Some("Workspace")),
        KeyBinding::new("cmd-n", NewNote, Some("Workspace")),
        KeyBinding::new("ctrl-\\", SplitRight, Some("Workspace")),
        KeyBinding::new("ctrl-shift-\\", SplitDown, Some("Workspace")),
        KeyBinding::new("ctrl-g", FocusFileTree, Some("Workspace")),
        KeyBinding::new("ctrl-w", CloseTab, Some("Workspace")),
        KeyBinding::new("cmd-w", CloseTab, Some("Workspace")),
        KeyBinding::new("ctrl-,", OpenSettings, Some("Workspace")),
        KeyBinding::new("ctrl-shift-p", TogglePlugins, Some("Workspace")),
        KeyBinding::new("ctrl-f", FindInNote, Some("Workspace")),
        KeyBinding::new("cmd-f", FindInNote, Some("Workspace")),
        KeyBinding::new("ctrl-h", ReplaceInNote, Some("Workspace")),
        KeyBinding::new("escape", CloseOverlay, Some("Workspace")),
        KeyBinding::new("ctrl-shift-o", OpenVault, Some("Workspace")),
        KeyBinding::new("ctrl-tab", NextTab, Some("Workspace")),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some("Workspace")),
        KeyBinding::new("f2", RenameActiveNote, Some("Workspace")),
        KeyBinding::new("ctrl-1", ConflictReload, Some("Workspace")),
        KeyBinding::new("cmd-1", ConflictReload, Some("Workspace")),
        KeyBinding::new("ctrl-2", ConflictKeepLocal, Some("Workspace")),
        KeyBinding::new("cmd-2", ConflictKeepLocal, Some("Workspace")),
        KeyBinding::new("ctrl-3", ConflictSaveCopy, Some("Workspace")),
        KeyBinding::new("cmd-3", ConflictSaveCopy, Some("Workspace")),
        KeyBinding::new("ctrl-1", ConflictReload, Some("Conflict")),
        KeyBinding::new("cmd-1", ConflictReload, Some("Conflict")),
        KeyBinding::new("ctrl-2", ConflictKeepLocal, Some("Conflict")),
        KeyBinding::new("cmd-2", ConflictKeepLocal, Some("Conflict")),
        KeyBinding::new("ctrl-3", ConflictSaveCopy, Some("Conflict")),
        KeyBinding::new("cmd-3", ConflictSaveCopy, Some("Conflict")),
        KeyBinding::new("escape", CloseOverlay, Some("Conflict")),
        // Settings and plugin manager keyboard navigation.
        KeyBinding::new("up", SettingsUp, Some("Settings")),
        KeyBinding::new("down", SettingsDown, Some("Settings")),
        KeyBinding::new("enter", ToggleSelectedPlugin, Some("Settings")),
        // File tree and tab-strip navigation.
        KeyBinding::new("up", FileTreeUp, Some("FileTree")),
        KeyBinding::new("down", FileTreeDown, Some("FileTree")),
        KeyBinding::new("enter", FileTreeOpen, Some("FileTree")),
        // Palette navigation.
        KeyBinding::new("up", PaletteUp, Some("PaletteInput")),
        KeyBinding::new("down", PaletteDown, Some("PaletteInput")),
    ]);
}

/// Delay before requesting quit after the last window closes.
///
/// GPUI 0.2.2's X11 backend can still hold a `RefCell` borrow while dispatching
/// the window-close event. Calling `App::quit` synchronously at that point
/// panics with `RefCell already borrowed`, so a short yield lets the event
/// dispatch finish before the quit signal is sent. Revisit once GPUI fixes the
/// X11 close path.
const QUIT_AFTER_CLOSE_DELAY: Duration = Duration::from_millis(50);

fn request_quit(cx: &App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(QUIT_AFTER_CLOSE_DELAY).await;
        // A window may have opened while waiting; only quit if none remain.
        cx.update(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        });
    })
    .detach();
}

fn store_error(slot: &Mutex<Option<UiError>>, error: UiError) {
    match slot.lock() {
        Ok(mut guard) => *guard = Some(error),
        Err(poisoned) => *poisoned.into_inner() = Some(error),
    }
}

fn take_error(slot: &Mutex<Option<UiError>>) -> Option<UiError> {
    match slot.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    }
}
