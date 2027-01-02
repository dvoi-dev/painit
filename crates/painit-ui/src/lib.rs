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

pub(crate) mod a11y;
pub mod agent;
pub mod audio_view;
pub mod backend;
pub mod bases_view;
pub mod canvas_view;
pub mod code_highlight;
pub mod debug_info;
pub mod declarative;
pub mod editor_fold;
pub mod editor_line;
pub mod editor_lines;
pub mod editor_preview;
pub mod editor_widgets;
pub mod fonts;
pub mod graph_view;
pub mod help;
pub mod html_export;
pub mod icons;
pub mod media;
pub mod panes;
pub mod preview;
pub mod rich;
pub mod session;
pub mod settings_window;
pub mod slash_popover;
pub mod slides_view;
pub mod startup;
pub mod suggest_popover;
pub mod text_area;
pub mod theme;
pub mod vault_export;
pub mod vault_files;
pub mod wakeup;
pub mod workspace_view;
pub mod workspace_window;
pub(crate) mod zoom;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use painit_core::commands::{self, CommandRegistry};
use thiserror::Error;

use crate::backend::UiBackend;
pub use crate::backend::{
    BackendError, ChangeFeed, NativeClipboard, PluginCatalog, PluginCommand, PluginSummary,
    PluginTier, PluginToggle, ThemeDefinition, UiBackend as UiBackendTrait, VaultFingerprintScan,
    VaultScan, VaultTheme,
};
pub use crate::session::{
    ConflictKind, ConflictNotice, ConflictResolution, ExternalUpdate, SaveMode, SaveOutcome,
    Session, SessionError, VaultSnapshot,
};
pub use crate::startup::{LinkEdit, LinkEditMode, StartupRequest};
pub use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
pub use crate::theme::Theme;
pub use crate::vault_export::render_vault_export;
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
    launch_app_with_startup(metadata, backend, options, StartupRequest::default(), None)
}

/// Launches the desktop interface with a startup request and the queue a
/// second launch hands over.
///
/// The request is applied once the window exists. A request already queued is
/// applied as the UI thread drains it, and the window is raised for each one.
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
pub fn launch_app_with_startup(
    metadata: painit_core::AppMetadata,
    backend: Arc<dyn UiBackend>,
    options: AppOptions,
    startup: StartupRequest,
    requests: Option<crate::startup::RequestQueue>,
) -> Result<(), UiError> {
    let startup_error = Arc::new(Mutex::new(None::<UiError>));
    let error_slot = Arc::clone(&startup_error);
    let title = metadata.name();

    let app = gpui::Application::with_platform(crate::zoom::ZoomPlatform::wrap(
        gpui_platform::current_platform(false),
    ))
    .with_assets(crate::icons::IconAssets);
    app.run(move |cx| {
        crate::fonts::register(cx);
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
        let vault_listener = options.vault_listener.clone();
        let agent_queue = options.agent_queue.clone();
        let mut wakeup = options.wakeup;
        cx.spawn(async move |cx| {
            let result = cx
                .open_window(window_options, move |window, cx| {
                    window.set_window_title(title);
                    let view = cx.new(|cx| {
                        let mut view = WorkspaceView::new(cx, Arc::clone(&backend));
                        view.set_vault_listener(vault_listener);
                        view
                    });
                    let close_view = view.clone();
                    view.update(cx, |view, cx| view.watch_window_focus(window, cx));
                    view.update(cx, WorkspaceView::check_for_updates_on_startup);
                    window.on_window_should_close(cx, move |_window, cx| {
                        close_view.update(cx, WorkspaceView::request_close_window)
                    });
                    if let Some(path) = initial_vault {
                        view.update(cx, |view, cx| view.open_initial_vault(path, cx));
                    }
                    if !startup.is_empty() {
                        view.update(cx, |view, cx| view.apply_startup_request(startup, cx));
                    }
                    view
                })
                .await;

            match result {
                Ok(handle) => {
                    if let Some(requests) = requests {
                        cx.spawn(async move |cx| {
                            loop {
                                if let Some(receiver) = wakeup.as_mut() {
                                    if !receiver.wait().await {
                                        break;
                                    }
                                } else {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(50))
                                        .await;
                                }
                                let queued = crate::startup::drain(&requests);
                                let had_requests = !queued.is_empty();
                                let mut alive = true;
                                for request in queued {
                                    alive &= handle
                                        .update(cx, |view, _window, cx| {
                                            view.apply_startup_request(request, cx);
                                        })
                                        .is_ok();
                                }
                                if alive && let Some(queue) = agent_queue.as_ref() {
                                    alive = handle
                                        .update(cx, |view, _window, cx| {
                                            let _ = view.drain_agent_requests(queue, cx);
                                        })
                                        .is_ok();
                                }
                                if !alive {
                                    break;
                                }
                                if had_requests {
                                    cx.update(|cx| cx.activate(false));
                                }
                            }
                        })
                        .detach();
                    }
                    cx.update(|cx| cx.activate(false));
                }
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

    take_error(&startup_error).map_or(Ok(()), Err)
}

/// Builds the built-in editor and workspace key bindings.
fn builtin_key_bindings() -> Vec<KeyBinding> {
    use graph_view::CancelValueEdit;
    use text_area::{
        Backspace, Copy, Cut, Delete, DeleteWordLeft, DeleteWordRight, End, Home, InsertNewline,
        InsertTab, MoveDocumentEnd, MoveDocumentStart, MoveDown, MoveLeft, MovePageDown,
        MovePageUp, MoveParagraphDown, MoveParagraphUp, MoveRight, MoveUp, MoveWordLeft,
        MoveWordRight, Paste, Redo, SelectAll, SelectDocumentEnd, SelectDocumentStart, SelectDown,
        SelectEnd, SelectHome, SelectLeft, SelectPageDown, SelectPageUp, SelectParagraphDown,
        SelectParagraphUp, SelectRight, SelectUp, SelectWordLeft, SelectWordRight, Undo,
    };
    use workspace_view::{
        ActualSize, CloseOverlay, ConflictKeepLocal, ConflictReload, ConflictSaveCopy,
        FileTreeDown, FileTreeOpen, FileTreeUp, FocusNext, FocusNextRegion, FocusPrevious,
        FocusPreviousRegion, PaletteCreate, PaletteDown, PaletteUp, QuickSwitch, SettingsDown,
        SettingsUp, SidebarListDown, SidebarListOpen, SidebarListUp, SuggestAccept,
        SuggestAcceptInside, SuggestDown, SuggestTyped, SuggestUp, TabSwitcherConfirm,
        TabSwitcherDown, TabSwitcherUp, ToggleSelectedPlugin, ZoomIn, ZoomOut,
    };

    // A heap-allocated Vec: on Windows `KeyBinding` is large enough that an
    // inline array of this size trips clippy::large_stack_arrays.
    #[allow(
        unused_mut,
        reason = "macOS adds Command bindings to this built-in list"
    )]
    let mut bindings = vec![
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
        KeyBinding::new("shift-delete", Cut, None),
        KeyBinding::new("ctrl-insert", Copy, None),
        KeyBinding::new("shift-insert", Paste, None),
        KeyBinding::new("shift-backspace", Backspace, None),
        // Word navigation and deletion.
        KeyBinding::new("ctrl-left", MoveWordLeft, None),
        KeyBinding::new("alt-left", MoveWordLeft, None),
        KeyBinding::new("ctrl-right", MoveWordRight, None),
        KeyBinding::new("alt-right", MoveWordRight, None),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, None),
        KeyBinding::new("alt-shift-left", SelectWordLeft, None),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, None),
        KeyBinding::new("alt-shift-right", SelectWordRight, None),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, None),
        KeyBinding::new("alt-backspace", DeleteWordLeft, None),
        KeyBinding::new("ctrl-delete", DeleteWordRight, None),
        KeyBinding::new("alt-delete", DeleteWordRight, None),
        // Paragraph navigation.
        KeyBinding::new("ctrl-up", MoveParagraphUp, None),
        KeyBinding::new("ctrl-down", MoveParagraphDown, None),
        KeyBinding::new("ctrl-shift-up", SelectParagraphUp, None),
        KeyBinding::new("ctrl-shift-down", SelectParagraphDown, None),
        // Line and document boundaries.
        KeyBinding::new("home", Home, None),
        KeyBinding::new("end", End, None),
        KeyBinding::new("shift-home", SelectHome, None),
        KeyBinding::new("shift-end", SelectEnd, None),
        KeyBinding::new("ctrl-home", MoveDocumentStart, None),
        KeyBinding::new("ctrl-end", MoveDocumentEnd, None),
        KeyBinding::new("ctrl-shift-home", SelectDocumentStart, None),
        KeyBinding::new("ctrl-shift-end", SelectDocumentEnd, None),
        // Page navigation.
        KeyBinding::new("pageup", MovePageUp, None),
        KeyBinding::new("pagedown", MovePageDown, None),
        KeyBinding::new("shift-pageup", SelectPageUp, None),
        KeyBinding::new("shift-pagedown", SelectPageDown, None),
        KeyBinding::new("enter", InsertNewline, None),
        KeyBinding::new("tab", InsertTab, None),
        KeyBinding::new("escape", CancelValueEdit, Some("GraphValue")),
        KeyBinding::new("ctrl-z", Undo, None),
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("ctrl-shift-z", Redo, None),
        KeyBinding::new("cmd-shift-z", Redo, None),
        KeyBinding::new("ctrl-y", Redo, None),
        // The editor suggester owns Enter, Tab, Shift+Enter, and the arrows.
        KeyBinding::new("enter", SuggestAccept, Some("Editor")),
        KeyBinding::new("tab", SuggestAcceptInside, Some("Editor")),
        KeyBinding::new("shift-enter", SuggestTyped, Some("Editor")),
        KeyBinding::new("up", SuggestUp, Some("Editor")),
        KeyBinding::new("down", SuggestDown, Some("Editor")),
        // Workspace and command shortcuts come from the vault CommandRegistry.
        // Secondary workspace window shortcuts.
        KeyBinding::new("ctrl-t", QuickSwitch, Some("WorkspaceWindow")),
        KeyBinding::new("cmd-t", QuickSwitch, Some("WorkspaceWindow")),
        KeyBinding::new("escape", CloseOverlay, Some("WorkspaceWindow")),
        KeyBinding::new("up", PaletteUp, Some("WindowPicker")),
        KeyBinding::new("down", PaletteDown, Some("WindowPicker")),
        KeyBinding::new("escape", CloseOverlay, Some("Workspace")),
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
        // Keyboard focus traversal. The editor keeps Tab for indentation;
        // everywhere else Tab moves to the next control and Shift-Tab back.
        KeyBinding::new("tab", FocusNext, Some("Workspace && !Editor")),
        KeyBinding::new("shift-tab", FocusPrevious, Some("Workspace && !Editor")),
        KeyBinding::new("tab", FocusNext, Some("WorkspaceWindow && !WindowEditor")),
        KeyBinding::new(
            "shift-tab",
            FocusPrevious,
            Some("WorkspaceWindow && !WindowEditor"),
        ),
        // F6 cycles the primary workspace regions from anywhere, including the
        // editor, so keyboard users can leave the editor without a mouse.
        KeyBinding::new("f6", FocusNextRegion, Some("Workspace")),
        KeyBinding::new("shift-f6", FocusPreviousRegion, Some("Workspace")),
        // Tags panel and backlinks pane navigation.
        KeyBinding::new("up", SidebarListUp, Some("TagList")),
        KeyBinding::new("down", SidebarListDown, Some("TagList")),
        KeyBinding::new("enter", SidebarListOpen, Some("TagList")),
        KeyBinding::new("up", SidebarListUp, Some("BacklinkList")),
        KeyBinding::new("down", SidebarListDown, Some("BacklinkList")),
        KeyBinding::new("enter", SidebarListOpen, Some("BacklinkList")),
        // Palette navigation.
        KeyBinding::new("up", PaletteUp, Some("PaletteInput")),
        KeyBinding::new("down", PaletteDown, Some("PaletteInput")),
        KeyBinding::new("shift-enter", PaletteCreate, Some("PaletteInput")),
        // Tab switcher navigation.
        KeyBinding::new("up", TabSwitcherUp, Some("TabSwitcher")),
        KeyBinding::new("down", TabSwitcherDown, Some("TabSwitcher")),
        KeyBinding::new("enter", TabSwitcherConfirm, Some("TabSwitcher")),
    ];
    #[cfg(target_os = "macos")]
    {
        use text_area::DeleteToLineStart;
        bindings.extend([
            KeyBinding::new("cmd-left", Home, None),
            KeyBinding::new("cmd-right", End, None),
            KeyBinding::new("cmd-shift-left", SelectHome, None),
            KeyBinding::new("cmd-shift-right", SelectEnd, None),
            KeyBinding::new("cmd-up", MoveDocumentStart, None),
            KeyBinding::new("cmd-down", MoveDocumentEnd, None),
            KeyBinding::new("cmd-shift-up", SelectDocumentStart, None),
            KeyBinding::new("cmd-shift-down", SelectDocumentEnd, None),
            KeyBinding::new("cmd-backspace", DeleteToLineStart, None),
        ]);
    }
    // Window zoom accelerators match the View menu rather than hotkeys.json:
    // Ctrl+= / Ctrl+- / Ctrl+0, and Cmd on macOS, act on the focused window.
    // A canvas or graph keeps these keys for its own zoom.
    for context in ["Workspace", "WorkspaceWindow"] {
        bindings.extend([
            KeyBinding::new("ctrl-=", ZoomIn, Some(context)),
            KeyBinding::new("ctrl-shift-=", ZoomIn, Some(context)),
            KeyBinding::new("ctrl--", ZoomOut, Some(context)),
            KeyBinding::new("ctrl-0", ActualSize, Some(context)),
            KeyBinding::new("cmd-=", ZoomIn, Some(context)),
            KeyBinding::new("cmd-shift-=", ZoomIn, Some(context)),
            KeyBinding::new("cmd--", ZoomOut, Some(context)),
            KeyBinding::new("cmd-0", ActualSize, Some(context)),
        ]);
    }
    bindings
}

/// Registers the global editor and workspace key bindings.
fn bind_keys(cx: &mut App) {
    cx.bind_keys(builtin_key_bindings());
}

/// Replaces the keymap with the built-in bindings plus every supported command
/// from the vault's [`CommandRegistry`].
///
/// The registry already holds defaults folded together with
/// `.painit/hotkeys.json`, so a user override is bound here and takes
/// precedence over the built-ins. Commands painit does not implement and keys
/// GPUI cannot name are skipped.
pub(crate) fn bind_vault_hotkeys(cx: &mut App, commands: Option<&CommandRegistry>) {
    cx.clear_key_bindings();
    bind_keys(cx);
    let Some(commands) = commands else {
        return;
    };
    let bindings: Vec<KeyBinding> = {
        let app: &App = cx;
        commands_in_binding_order(commands)
            .into_iter()
            .flat_map(|command| {
                command
                    .hotkeys
                    .iter()
                    .filter_map(move |hotkey| command_binding(&command.id, hotkey, app))
            })
            .collect()
    };
    if !bindings.is_empty() {
        cx.bind_keys(bindings);
    }
}

/// Default bindings first, then the user's overrides. GPUI gives the later
/// binding precedence, so a key the user assigned to one command is not
/// shadowed by another command's default.
fn commands_in_binding_order(
    commands: &painit_core::commands::CommandRegistry,
) -> Vec<&painit_core::commands::Command> {
    let mut ordered: Vec<_> = commands.iter().collect();
    ordered.sort_by_key(|command| command.custom);
    ordered
}

/// Builds one GPUI binding from a registered command and its binding.
fn command_binding(command: &str, hotkey: &painit_core::Hotkey, cx: &App) -> Option<KeyBinding> {
    let action = command_action(command)?;
    let stroke = commands::keystroke(hotkey)?;
    let context_name = command_context(command);
    let context = gpui::KeyBindingContextPredicate::parse(context_name)
        .ok()
        .map(Into::into);
    KeyBinding::load(&stroke, action, context, false, None, cx).ok()
}

/// Returns the GPUI context predicate a command's bindings apply to.
fn command_context(command: &str) -> &'static str {
    if workspace_view::editor_command_for(command).is_some() {
        return "Editor";
    }
    match command {
        "window:zoom-in"
        | "window:zoom-out"
        | "window:reset-zoom"
        | "window:toggle-always-on-top"
        | "editor:save-file"
        | "workspace:close"
        | "markdown:toggle-preview"
        | "switcher:open"
        | "workspace:next-tab"
        | "workspace:previous-tab"
        | "workspace:split-vertical"
        | "workspace:split-horizontal" => "Workspace || WorkspaceWindow",
        "workspace:close-window" => "WorkspaceWindow",
        _ => "Workspace",
    }
}

/// Maps a supported command id to its workspace action.
fn command_action(command: &str) -> Option<Box<dyn gpui::Action>> {
    use workspace_view::{
        ActualSize, BookmarkActive, CloseTab, CloseWorkspaceWindow, CommandPalette,
        EncryptCurrentNote, EncryptFolder, FindInNote, FocusFileTree, GotoTab1, GotoTab2, GotoTab3,
        GotoTab4, GotoTab5, GotoTab6, GotoTab7, GotoTab8, InsertCurrentDate, InsertCurrentTime,
        NewNote, NextTab, OpenGraph, OpenHelp, OpenSettings, OpenVault, PreviousTab, QuickSwitch,
        ReloadApp, RemoveBookmark, RenameActiveNote, ReplaceInNote, SaveNote, ShowAllProperties,
        ShowBacklinks, ShowBookmarks, ShowEncryptedFiles, ShowFootnotes, ShowOutline,
        ShowProperties, ShowTags, SplitDown, SplitRight, ToggleAlwaysOnTop, ToggleFocusMode,
        ToggleLeftSidebar, TogglePin, TogglePlugins, TogglePreview, ToggleRightSidebar,
        ToggleStackedTabs, ToggleTypewriterMode, VaultDiagnostics, ZoomIn, ZoomOut,
    };

    if let Some(editor) = workspace_view::editor_command_for(command) {
        return Some(Box::new(workspace_view::EditorCommandAction {
            command: editor,
        }));
    }

    let action: Box<dyn gpui::Action> = match command {
        "window:zoom-in" => Box::new(ZoomIn),
        "window:zoom-out" => Box::new(ZoomOut),
        "window:reset-zoom" => Box::new(ActualSize),
        "window:toggle-always-on-top" => Box::new(ToggleAlwaysOnTop),
        "app:reload" => Box::new(ReloadApp),
        "switcher:open" => Box::new(QuickSwitch),
        "command-palette:open" => Box::new(CommandPalette),
        "editor:save-file" => Box::new(SaveNote),
        "markdown:toggle-preview" => Box::new(TogglePreview),
        "app:open-vault" => Box::new(OpenVault),
        "app:open-settings" => Box::new(OpenSettings),
        "app:toggle-left-sidebar" => Box::new(ToggleLeftSidebar),
        "app:toggle-right-sidebar" => Box::new(ToggleRightSidebar),
        "editor:open-search" => Box::new(FindInNote),
        "editor:open-search-replace" => Box::new(ReplaceInNote),
        "file-explorer:focus" => Box::new(FocusFileTree),
        "file-explorer:new-file" => Box::new(NewNote),
        "workspace:close" => Box::new(CloseTab),
        "workspace:next-tab" => Box::new(NextTab),
        "workspace:previous-tab" => Box::new(PreviousTab),
        "workspace:split-vertical" => Box::new(SplitRight),
        "workspace:split-horizontal" => Box::new(SplitDown),
        "workspace:edit-file-title" => Box::new(RenameActiveNote),
        "bookmarks:bookmark-current-view" => Box::new(BookmarkActive),
        "bookmarks:unbookmark-current-view" => Box::new(RemoveBookmark),
        "backlink:open" | "backlink:open-backlinks" => Box::new(ShowBacklinks),
        "outline:open" | "outline:open-for-current" => Box::new(ShowOutline),
        "tag-pane:open" => Box::new(ShowTags),
        "properties:open" => Box::new(ShowAllProperties),
        "properties:open-local" => Box::new(ShowProperties),
        "bookmarks:open" => Box::new(ShowBookmarks),
        "footnotes:open" => Box::new(ShowFootnotes),
        "insert-current-date" => Box::new(InsertCurrentDate),
        "insert-current-time" => Box::new(InsertCurrentTime),
        "graph:open" => Box::new(OpenGraph),
        "workspace:toggle-pin" => Box::new(TogglePin),
        "workspace:toggle-stacked-tabs" => Box::new(ToggleStackedTabs),
        "app:open-help" => Box::new(OpenHelp),
        "painit:vault-diagnostics" => Box::new(VaultDiagnostics),
        "painit:encrypt-note" => Box::new(EncryptCurrentNote),
        "painit:encrypt-folder" => Box::new(EncryptFolder),
        "painit:show-encrypted" => Box::new(ShowEncryptedFiles),
        "workspace:goto-tab-1" => Box::new(GotoTab1),
        "workspace:goto-tab-2" => Box::new(GotoTab2),
        "workspace:goto-tab-3" => Box::new(GotoTab3),
        "workspace:goto-tab-4" => Box::new(GotoTab4),
        "workspace:goto-tab-5" => Box::new(GotoTab5),
        "workspace:goto-tab-6" => Box::new(GotoTab6),
        "workspace:goto-tab-7" => Box::new(GotoTab7),
        "workspace:goto-tab-8" => Box::new(GotoTab8),
        "note-composer:merge-file" => Box::new(workspace_view::MergeFile),
        "note-composer:split-file" => Box::new(workspace_view::ExtractSelection),
        "note-composer:extract-heading" => Box::new(workspace_view::ExtractHeading),
        "workspace:close-window" => Box::new(CloseWorkspaceWindow),
        "painit:toggle-focus-mode" => Box::new(ToggleFocusMode),
        "painit:toggle-typewriter-mode" => Box::new(ToggleTypewriterMode),
        "painit:toggle-plugins" => Box::new(TogglePlugins),
        _ => return workspace_view::core_command_action_for(command),
    };
    Some(action)
}

/// Delay before requesting quit after the last window closes.
///
/// GPUI's X11 backend can still hold a `RefCell` borrow while dispatching the
/// window-close event. Calling `App::quit` synchronously at that point panics
/// with `RefCell already borrowed`, so a short yield lets the event dispatch
/// finish before the quit signal is sent.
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

#[cfg(test)]
mod tests {
    use super::{builtin_key_bindings, command_action, commands_in_binding_order};

    #[test]
    fn supported_command_ids_map_to_actions() {
        assert!(command_action("switcher:open").is_some());
        assert!(command_action("workspace:split-vertical").is_some());
        assert!(command_action("bookmarks:open").is_some());
        assert!(command_action("bookmarks:bookmark-current-search").is_some());
        assert!(command_action("graph:open").is_some());
        assert!(command_action("file-explorer:focus").is_some());
        assert!(command_action("editor:toggle-bold").is_some());
        assert!(command_action("editor:toggle-highlight-blue").is_some());
        assert!(command_action("editor:table-row-after").is_some());
        assert!(command_action("note-composer:merge-file").is_some());
        assert!(command_action("note-composer:split-file").is_some());
        assert!(command_action("note-composer:extract-heading").is_some());
        assert!(command_action("workspace:close-window").is_some());
        assert!(command_action("painit:toggle-focus-mode").is_some());
        assert!(command_action("painit:toggle-typewriter-mode").is_some());
        assert!(command_action("painit:toggle-plugins").is_some());
        assert!(command_action("workspace:goto-last-tab").is_some());
        assert!(command_action("app:show-tab-switcher").is_some());
        assert!(command_action("app:show-debug-info").is_some());
        assert!(command_action("daily-notes").is_some());
        assert!(command_action("unknown:command").is_none());
    }

    #[test]
    fn user_hotkeys_bind_after_default_bindings() {
        use painit_core::commands::CommandRegistry;
        use painit_core::settings::{Hotkey, Hotkeys};

        let mut overrides = Hotkeys::new();
        overrides.insert(
            "app:open-settings".to_owned(),
            vec![Hotkey {
                modifiers: vec!["Mod".to_owned()],
                key: "O".to_owned(),
            }],
        );
        let commands = CommandRegistry::with_overrides(&overrides);
        let ordered: Vec<&str> = commands_in_binding_order(&commands)
            .into_iter()
            .map(|command| command.id.as_str())
            .collect();
        let custom = ordered
            .iter()
            .position(|id| *id == "app:open-settings")
            .expect("override command");
        let default = ordered
            .iter()
            .position(|id| *id == "switcher:open")
            .expect("default command");
        assert!(
            custom > default,
            "the user's binding must come after the default it replaces"
        );
    }

    #[test]
    fn standard_editing_keys_resolve_in_text_area_and_editor_contexts() {
        use crate::text_area::{
            DeleteWordLeft, DeleteWordRight, MoveDocumentEnd, MoveDocumentStart, MovePageDown,
            MovePageUp, MoveParagraphDown, MoveParagraphUp, MoveWordLeft, MoveWordRight,
            SelectHome, SelectWordLeft,
        };
        use gpui::{Action, KeyContext, Keymap, Keystroke};

        fn resolved(
            keymap: &Keymap,
            keys: &'static str,
            context: &str,
            expected: &dyn Action,
        ) -> bool {
            let stroke = Keystroke::parse(keys).expect("keystroke parses");
            let context = KeyContext::parse(context).expect("context parses");
            let (matches, _) = keymap.bindings_for_input(&[stroke], &[context]);
            matches
                .first()
                .is_some_and(|binding| binding.action().partial_eq(expected))
        }

        let keymap = Keymap::new(builtin_key_bindings());
        for context in ["TextArea", "Editor"] {
            assert!(resolved(&keymap, "ctrl-left", context, &MoveWordLeft));
            assert!(resolved(&keymap, "ctrl-right", context, &MoveWordRight));
            assert!(resolved(
                &keymap,
                "ctrl-shift-left",
                context,
                &SelectWordLeft
            ));
            assert!(resolved(&keymap, "ctrl-up", context, &MoveParagraphUp));
            assert!(resolved(&keymap, "ctrl-down", context, &MoveParagraphDown));
            assert!(resolved(&keymap, "ctrl-home", context, &MoveDocumentStart));
            assert!(resolved(&keymap, "ctrl-end", context, &MoveDocumentEnd));
            assert!(resolved(
                &keymap,
                "ctrl-backspace",
                context,
                &DeleteWordLeft
            ));
            assert!(resolved(&keymap, "ctrl-delete", context, &DeleteWordRight));
            assert!(resolved(&keymap, "shift-home", context, &SelectHome));
            assert!(resolved(&keymap, "pageup", context, &MovePageUp));
            assert!(resolved(&keymap, "pagedown", context, &MovePageDown));
        }
        assert!(resolved(&keymap, "alt-left", "Editor", &MoveWordLeft));

        #[cfg(target_os = "macos")]
        {
            use crate::text_area::{DeleteToLineStart, End, Home, SelectDocumentStart, SelectEnd};
            assert!(resolved(&keymap, "cmd-left", "TextArea", &Home));
            assert!(resolved(&keymap, "cmd-right", "TextArea", &End));
            assert!(resolved(&keymap, "cmd-shift-left", "TextArea", &SelectHome));
            assert!(resolved(&keymap, "cmd-shift-right", "TextArea", &SelectEnd));
            assert!(resolved(&keymap, "cmd-up", "TextArea", &MoveDocumentStart));
            assert!(resolved(&keymap, "cmd-down", "TextArea", &MoveDocumentEnd));
            assert!(resolved(
                &keymap,
                "cmd-shift-up",
                "TextArea",
                &SelectDocumentStart
            ));
            assert!(resolved(
                &keymap,
                "cmd-backspace",
                "TextArea",
                &DeleteToLineStart
            ));
        }
        #[cfg(not(target_os = "macos"))]
        assert!(!resolved(&keymap, "cmd-left", "TextArea", &MoveWordLeft));
    }

    #[test]
    fn quick_switch_palette_input_shift_enter_resolves_to_create() {
        use crate::text_area::InsertNewline;
        use crate::workspace_view::{PaletteCreate, PaletteDown, PaletteUp};
        use gpui::{Action, KeyContext, Keymap, Keystroke};

        let keymap = Keymap::new(builtin_key_bindings());
        let resolved = |keys: &'static str, expected: &dyn Action| -> bool {
            let stroke = Keystroke::parse(keys).expect("keystroke parses");
            let context = KeyContext::parse("PaletteInput").expect("context parses");
            let (matches, _) = keymap.bindings_for_input(&[stroke], &[context]);
            matches
                .first()
                .is_some_and(|binding| binding.action().partial_eq(expected))
        };
        assert!(resolved("shift-enter", &PaletteCreate));
        assert!(resolved("up", &PaletteUp));
        assert!(resolved("down", &PaletteDown));
        assert!(resolved("enter", &InsertNewline));
        assert!(!resolved("shift-enter", &PaletteDown));
    }
}
