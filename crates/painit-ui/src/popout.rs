// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Editable popout windows: a note opened beside the main workspace.
//!
//! Each popout is one GPUI window with its own [`TextArea`] over the shared
//! [`WorkspaceView`] draft. Edits go straight into the workspace session, so
//! tabs, conflict tracking, external reloads, and saves stay in step with the
//! main window. Closing a dirty popout asks before discarding.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, Subscription, WeakEntity, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, size,
};
use painit_core::NoteId;

use crate::preview::EmbedResolver;
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{
    FONT_UI_SMALL, FONT_UI_SMALLER, LINE_HEIGHT_NORMAL, RADIUS_L, RADIUS_S, TAB_HEIGHT, Theme,
};
use crate::workspace_view::{
    ActualSize, CloseTab, EditorCommandAction, EditorOptions, SaveNote, ToggleAlwaysOnTop,
    WorkspaceView, ZoomIn, ZoomOut,
};

/// The inner size a popout opens at, in logical pixels.
pub const POPOUT_SIZE: (f32, f32) = (1024.0, 800.0);

/// Current state of a popout note, derived from the shared workspace session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PopoutState {
    /// Title shown in the header and the window title bar.
    pub(crate) title: String,
    /// Current draft content, or `None` when no draft body is hydrated.
    pub(crate) content: Option<String>,
    /// Whether the shared draft has unsaved edits.
    pub(crate) dirty: bool,
}

/// Outcome of saving a popout note through the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PopoutSaveOutcome {
    /// The note was written to disk.
    Saved,
    /// The note changed or was removed on disk.
    Conflict(String),
    /// The write failed for another reason.
    Error(String),
}

/// Theme and editor settings shared by the main editor and every popout.
#[derive(Clone)]
pub(crate) struct PopoutEditorConfig {
    /// Active theme.
    pub(crate) theme: Theme,
    /// Base body font size in logical pixels.
    pub(crate) base_font_size: f32,
    /// Editor options from `.painit/app.json`.
    pub(crate) options: EditorOptions,
    /// Vault-backed resolver for Live Preview embeds.
    pub(crate) embed_source: Option<Rc<dyn EmbedResolver>>,
    /// Reads the clipboard formats GPUI does not expose.
    pub(crate) clipboard: Option<Arc<dyn Fn() -> crate::backend::NativeClipboard + Send + Sync>>,
}

impl std::fmt::Debug for PopoutEditorConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PopoutEditorConfig")
            .field("base_font_size", &self.base_font_size)
            .field("options", &self.options)
            .field("has_embed_source", &self.embed_source.is_some())
            .field("has_clipboard", &self.clipboard.is_some())
            .finish_non_exhaustive()
    }
}

/// Everything a new popout needs from the workspace at open time.
#[derive(Debug)]
pub(crate) struct PopoutInit {
    /// Note shown in the popout.
    pub(crate) note: NoteId,
    /// Initial title.
    pub(crate) title: String,
    /// Initial draft content.
    pub(crate) content: String,
    /// Whether the draft already has unsaved edits.
    pub(crate) dirty: bool,
    /// Workspace vault epoch the popout belongs to.
    pub(crate) vault_epoch: u64,
    /// Theme and editor settings.
    pub(crate) config: PopoutEditorConfig,
}

/// Whether a popout draft has unsaved edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopoutDirty {
    Clean,
    Modified,
}

impl PopoutDirty {
    const fn is_modified(self) -> bool {
        matches!(self, Self::Modified)
    }
}

impl From<bool> for PopoutDirty {
    fn from(modified: bool) -> Self {
        if modified {
            Self::Modified
        } else {
            Self::Clean
        }
    }
}

/// Modal prompt shown in a popout before closing unsaved edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopoutPrompt {
    Close,
}

/// What requesting a popout close should do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopoutCloseRequest {
    /// Close the window immediately.
    Close,
    /// Show the unsaved-changes prompt.
    Prompt,
    /// A prompt is already open.
    StayOpen,
}

/// Headless state machine behind one editable popout window.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PopoutModel {
    note: NoteId,
    title: String,
    content: String,
    dirty: PopoutDirty,
    status: String,
    prompt: Option<PopoutPrompt>,
}

impl PopoutModel {
    fn new(note: NoteId, title: String, content: String, dirty: PopoutDirty) -> Self {
        let status = Self::clean_status(dirty).to_owned();
        Self {
            note,
            title,
            content,
            dirty,
            status,
            prompt: None,
        }
    }

    const fn clean_status(dirty: PopoutDirty) -> &'static str {
        if dirty.is_modified() {
            "Unsaved changes"
        } else {
            "Ready"
        }
    }

    fn note(&self) -> &NoteId {
        &self.note
    }

    fn title(&self) -> &str {
        &self.title
    }

    fn content(&self) -> &str {
        &self.content
    }

    const fn dirty(&self) -> PopoutDirty {
        self.dirty
    }

    fn status(&self) -> &str {
        &self.status
    }

    const fn prompt_open(&self) -> bool {
        self.prompt.is_some()
    }

    fn window_title(&self) -> String {
        if self.dirty.is_modified() {
            format!("{} (unsaved)", self.title)
        } else {
            self.title.clone()
        }
    }

    fn set_note(&mut self, note: NoteId) {
        if self.note != note {
            self.note = note;
        }
    }

    fn edited(&mut self, content: String, dirty: PopoutDirty) {
        if self.content != content {
            self.content = content;
        }
        self.dirty = dirty;
        self.status = Self::clean_status(dirty).to_owned();
    }

    /// Applies a session snapshot and returns whether the editor must reload.
    fn apply_workspace_state(&mut self, state: &PopoutState) -> bool {
        if self.title != state.title {
            self.title.clone_from(&state.title);
        }
        let reload = if let Some(content) = &state.content
            && self.content != *content
        {
            self.content.clone_from(content);
            true
        } else {
            false
        };
        let was_dirty = self.dirty.is_modified();
        self.dirty = PopoutDirty::from(state.dirty);
        if state.dirty {
            if !self.prompt_open() {
                self.status = "Unsaved changes".to_owned();
            }
        } else {
            if self.prompt_open() {
                self.prompt = None;
            }
            if was_dirty {
                self.status = if reload {
                    "Changes discarded".to_owned()
                } else {
                    "Saved".to_owned()
                };
            } else if self.status == "Unsaved changes" {
                self.status = "Ready".to_owned();
            }
        }
        reload
    }

    fn mark_saved(&mut self) {
        self.dirty = PopoutDirty::Clean;
        self.prompt = None;
        self.status = "Saved".to_owned();
    }

    fn save_failed(&mut self, message: String) {
        self.prompt = None;
        self.status = message;
    }

    fn begin_close(&mut self) -> PopoutCloseRequest {
        if self.prompt.is_some() {
            return PopoutCloseRequest::StayOpen;
        }
        if self.dirty.is_modified() {
            self.prompt = Some(PopoutPrompt::Close);
            self.status = "Save changes before closing?".to_owned();
            PopoutCloseRequest::Prompt
        } else {
            PopoutCloseRequest::Close
        }
    }

    fn cancel_prompt(&mut self) {
        if self.prompt.take().is_some() {
            self.status = Self::clean_status(self.dirty).to_owned();
        }
    }
}

/// The note shown in an editable popout window.
pub struct PopoutView {
    workspace: WeakEntity<WorkspaceView>,
    focus_handle: FocusHandle,
    editor: Entity<TextArea>,
    model: PopoutModel,
    theme: Theme,
    width: crate::preview::PageWidth,
    editor_generation: u64,
    window_title: String,
    _subscription: Subscription,
    #[allow(
        dead_code,
        reason = "holds the window activation observer subscription for the view lifetime"
    )]
    activation_subscription: Option<Subscription>,
}

impl std::fmt::Debug for PopoutView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PopoutView")
            .field("title", &self.model.title())
            .field("note", &self.model.note())
            .field("dirty", &self.model.dirty())
            .finish_non_exhaustive()
    }
}

impl Focusable for PopoutView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PopoutView {
    /// Creates a popout editor over the shared workspace draft.
    pub(crate) fn new(
        cx: &mut Context<Self>,
        init: PopoutInit,
        workspace: WeakEntity<WorkspaceView>,
    ) -> Self {
        let PopoutInit {
            note,
            title,
            content,
            dirty,
            vault_epoch: _,
            config,
        } = init;
        let colors = TextAreaColors::from_theme(&config.theme);
        let theme = config.theme;
        let base = config.base_font_size;
        let options = config.options.clone();
        let width = options.reading.width;
        let embed_source = config.embed_source.clone();
        let clipboard = config.clipboard.clone();
        let initial_content = content.clone();
        let editor = cx.new(move |cx| {
            let mut area = TextArea::new(cx, InputMode::MultiLine, "", colors);
            area.set_key_context("PopoutEditor");
            area.set_theme(theme, cx);
            options.apply(&mut area, cx);
            area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
            area.set_embed_source(embed_source, cx);
            if let Some(reader) = clipboard {
                area.set_clipboard_reader(reader);
            }
            area.load_content_with_generation(initial_content, 1, cx);
            area
        });
        let subscription = cx.subscribe(
            &editor,
            |this: &mut Self, _editor, event: &TextAreaEvent, cx| this.on_editor_event(event, cx),
        );
        Self {
            workspace,
            focus_handle: cx.focus_handle(),
            editor,
            model: PopoutModel::new(note, title, content, PopoutDirty::from(dirty)),
            theme,
            width,
            editor_generation: 1,
            window_title: String::new(),
            _subscription: subscription,
            activation_subscription: None,
        }
    }

    /// Applies a theme after the vault's appearance changed.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        let colors = TextAreaColors::from_theme(&theme);
        self.editor.update(cx, |area, cx| {
            area.set_colors(colors, cx);
            area.set_theme(theme, cx);
        });
        cx.notify();
    }

    /// Applies theme, editor options, font metrics, and embeds in one update.
    pub(crate) fn apply_editor_config(
        &mut self,
        config: PopoutEditorConfig,
        cx: &mut Context<Self>,
    ) {
        let theme = config.theme;
        let base = config.base_font_size;
        let colors = TextAreaColors::from_theme(&theme);
        let options = config.options;
        let embed_source = config.embed_source;
        let clipboard = config.clipboard;
        self.theme = theme;
        self.width = options.reading.width;
        self.editor.update(cx, |area, cx| {
            area.set_colors(colors, cx);
            area.set_theme(theme, cx);
            options.apply(area, cx);
            area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
            area.set_embed_source(embed_source, cx);
            if let Some(reader) = clipboard {
                area.set_clipboard_reader(reader);
            }
        });
        cx.notify();
    }

    /// Applies the shared workspace state pushed by the main window.
    pub(crate) fn apply_workspace_state(
        &mut self,
        state: &PopoutState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt_was_open = self.model.prompt_open();
        if self.model.apply_workspace_state(state) {
            self.reload_editor_content(cx);
        }
        if prompt_was_open && !self.model.prompt_open() {
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    /// Points an already open popout at a renamed note.
    pub(crate) fn set_note_id(&mut self, note: NoteId, cx: &mut Context<Self>) {
        self.model.set_note(note);
        cx.notify();
    }

    fn reload_editor_content(&mut self, cx: &mut Context<Self>) {
        self.editor_generation = self.editor_generation.wrapping_add(1);
        let generation = self.editor_generation;
        let content = self.model.content().to_owned();
        self.editor.update(cx, |editor, cx| {
            editor.sync_content(&content, generation, cx);
        });
    }

    fn sync_model_from_workspace(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let state = workspace.read_with(cx, |ws, _| ws.popout_state(&note));
        if let Ok(Some(state)) = state {
            if self.model.apply_workspace_state(&state) {
                self.reload_editor_content(cx);
            }
            cx.notify();
        }
    }

    fn on_editor_event(&mut self, event: &TextAreaEvent, cx: &mut Context<Self>) {
        match event {
            TextAreaEvent::Changed { generation } => {
                if *generation != self.editor_generation {
                    return;
                }
                let content = self.editor.read(cx).content().to_owned();
                let workspace = self.workspace.clone();
                let note = self.model.note().clone();
                let modified = workspace.update(cx, |ws, cx| {
                    ws.popout_content_changed(&note, content.clone(), cx)
                });
                match modified {
                    Ok(modified) => {
                        self.model.edited(content, PopoutDirty::from(modified));
                    }
                    Err(_) => {
                        self.model
                            .save_failed("The vault workspace is no longer available".to_owned());
                    }
                }
                cx.notify();
            }
            TextAreaEvent::LinkActivated { target } => {
                if ["https://", "http://", "mailto:"]
                    .iter()
                    .any(|scheme| target.starts_with(scheme))
                {
                    cx.open_url(target);
                }
            }
            TextAreaEvent::PasteImage { extension, bytes } => {
                self.paste_image(extension, bytes, cx);
            }
            TextAreaEvent::PasteFiles { paths } => {
                self.paste_files(paths, cx);
            }
            TextAreaEvent::Submitted { .. } | TextAreaEvent::ContextMenuRequested { .. } => {}
        }
    }

    fn paste_image(&mut self, extension: &str, bytes: &[u8], cx: &mut Context<Self>) {
        if self.model.prompt_open() {
            return;
        }
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let result = match workspace.update(cx, |ws, cx| {
            ws.paste_image_embed(&note, extension, bytes, cx)
        }) {
            Ok(result) => result,
            Err(_) => Err("The vault workspace is no longer available".to_owned()),
        };
        self.apply_attachment_result(result, cx);
    }

    fn paste_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        if self.model.prompt_open() {
            return;
        }
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let result = match workspace.update(cx, |ws, cx| ws.paste_files_embed(&note, paths, cx)) {
            Ok(result) => result,
            Err(_) => Err("The vault workspace is no longer available".to_owned()),
        };
        self.apply_attachment_result(result, cx);
    }

    fn apply_attachment_result(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(embeds) if !embeds.is_empty() => {
                self.editor
                    .update(cx, |editor, cx| editor.insert_text(&embeds, cx));
            }
            Ok(_) => {}
            Err(message) => {
                self.model
                    .save_failed(format!("Could not attach: {message}"));
            }
        }
        cx.notify();
    }

    fn editor_command_action(
        &mut self,
        action: &EditorCommandAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor
            .update(cx, |editor, cx| action.command.apply(editor, cx));
        cx.notify();
    }

    fn on_external_paths_drop(
        &mut self,
        paths: &gpui::ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.model.prompt_open() {
            return;
        }
        let paths: Vec<std::path::PathBuf> = paths.paths().to_vec();
        if !paths.is_empty() {
            self.paste_files(&paths, cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        self.editor.update(cx, TextArea::commit_preedit);
        let content = self.editor.read(cx).content().to_owned();
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let _ = workspace.update(cx, |ws, cx| ws.popout_content_changed(&note, content, cx));
        let outcome = workspace.update(cx, |ws, cx| ws.popout_save(&note, cx));
        match outcome {
            Ok(PopoutSaveOutcome::Saved) => {
                self.model.mark_saved();
                self.sync_model_from_workspace(cx);
                true
            }
            Ok(PopoutSaveOutcome::Conflict(message) | PopoutSaveOutcome::Error(message)) => {
                self.model.save_failed(message);
                false
            }
            Err(_) => {
                self.model
                    .save_failed("The vault workspace is no longer available".to_owned());
                false
            }
        }
    }

    fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.editor.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    fn focus_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    fn focus_editor_click(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.model.prompt_open() {
            self.focus_editor(window, cx);
        }
    }

    fn notify_workspace_closed(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let _ = workspace.update(cx, |ws, _cx| ws.popout_closed(&note));
    }

    fn watch_window_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subscription = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.flush_on_focus_loss(cx);
            }
        });
        self.activation_subscription = Some(subscription);
    }

    fn flush_on_focus_loss(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, TextArea::commit_preedit);
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let content = self.editor.read(cx).content().to_owned();
        let _ = workspace.update(cx, |ws, cx| {
            let _modified = ws.popout_content_changed(&note, content, cx);
            let _clean = ws.flush_pending_edits(cx);
        });
        self.sync_model_from_workspace(cx);
        cx.notify();
    }

    fn request_close(&mut self, cx: &mut Context<Self>) -> PopoutCloseRequest {
        if self.model.prompt_open() {
            return PopoutCloseRequest::StayOpen;
        }
        if self.model.dirty().is_modified() && self.save(cx) {
            return PopoutCloseRequest::Close;
        }
        self.model.begin_close()
    }

    fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.request_close(cx) {
            PopoutCloseRequest::Close => {
                self.notify_workspace_closed(cx);
                true
            }
            PopoutCloseRequest::Prompt => {
                self.focus_root(window, cx);
                cx.notify();
                false
            }
            PopoutCloseRequest::StayOpen => false,
        }
    }

    fn close_from_user(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.request_close(cx) {
            PopoutCloseRequest::Close => {
                self.notify_workspace_closed(cx);
                window.remove_window();
            }
            PopoutCloseRequest::Prompt | PopoutCloseRequest::StayOpen => {
                self.focus_root(window, cx);
            }
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.model.prompt_open() {
            self.cancel_close(window, cx);
        }
    }

    fn cancel_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.cancel_prompt();
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn confirm_close_cancel(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_close(window, cx);
    }

    fn confirm_close_discard(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspace.clone();
        let note = self.model.note().clone();
        let _ = workspace.update(cx, |ws, cx| ws.popout_discard(&note, cx));
        self.notify_workspace_closed(cx);
        window.remove_window();
        cx.notify();
    }

    fn confirm_close_save(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.save(cx) {
            self.notify_workspace_closed(cx);
            window.remove_window();
        } else {
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn save_action(&mut self, _action: &SaveNote, window: &mut Window, cx: &mut Context<Self>) {
        let prompt_was_open = self.model.prompt_open();
        let _saved = self.save(cx);
        if prompt_was_open {
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn save_clicked(&mut self, _event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let prompt_was_open = self.model.prompt_open();
        let _saved = self.save(cx);
        if prompt_was_open {
            self.focus_editor(window, cx);
        }
        cx.notify();
    }

    fn close_action(&mut self, _action: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_from_user(window, cx);
    }

    fn close_clicked(&mut self, _event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.close_from_user(window, cx);
    }

    fn zoom_in_action(&mut self, _: &ZoomIn, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::zoom_in);
    }

    fn zoom_out_action(&mut self, _: &ZoomOut, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::zoom_out);
    }

    fn actual_size_action(&mut self, _: &ActualSize, _window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.workspace.update(cx, WorkspaceView::reset_zoom);
    }

    fn toggle_always_on_top_action(
        &mut self,
        _: &ToggleAlwaysOnTop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = !crate::zoom::always_on_top(window);
        let _applied = crate::zoom::set_always_on_top(window, crate::zoom::OnTop::from(on));
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn toggle_always_on_top_clicked(
        &mut self,
        _event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on = !crate::zoom::always_on_top(window);
        let _applied = crate::zoom::set_always_on_top(window, crate::zoom::OnTop::from(on));
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn popout_button(
        &self,
        id: &'static str,
        label: &'static str,
        tone: PopoutButton,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::AnyElement {
        let theme = self.theme;
        let button = div()
            .id(id)
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .on_click(handler)
            .child(label);
        match tone {
            PopoutButton::Primary => button
                .bg(theme.accent)
                .text_color(theme.on_primary)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.accent_hover).text_color(theme.on_primary)),
            PopoutButton::Secondary => button
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.secondary_container)
                        .border_color(theme.outline)
                        .text_color(theme.foreground)
                }),
            PopoutButton::Danger => button
                .bg(theme.danger)
                .text_color(theme.on_danger)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| style.bg(theme.danger.opacity(0.9))),
        }
        .into_any_element()
    }

    fn render_close_prompt(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme;
        let description = format!(
            "{} has unsaved changes. Save before closing this window?",
            self.model.title()
        );
        div()
            .id("popout-confirm-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(70.0))
            .bg(theme.surface_lowest.opacity(0.72))
            .child(
                div()
                    .id("popout-confirm-card")
                    .flex()
                    .flex_col()
                    .w(px(480.0))
                    .gap(px(10.0))
                    .p(px(20.0))
                    .rounded(px(RADIUS_L))
                    .bg(theme.surface_high)
                    .border_1()
                    .border_color(theme.border)
                    .shadow_lg()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Unsaved changes"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.foreground)
                            .child(description),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(self.popout_button(
                                "popout-unsaved-cancel",
                                "Cancel",
                                PopoutButton::Secondary,
                                cx.listener(Self::confirm_close_cancel),
                            ))
                            .child(self.popout_button(
                                "popout-unsaved-discard",
                                "Discard",
                                PopoutButton::Danger,
                                cx.listener(Self::confirm_close_discard),
                            ))
                            .child(self.popout_button(
                                "popout-unsaved-save",
                                "Save",
                                PopoutButton::Primary,
                                cx.listener(Self::confirm_close_save),
                            )),
                    ),
            )
            .into_any_element()
    }
}

/// Visual tone for popout header and dialog buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopoutButton {
    Primary,
    Secondary,
    Danger,
}

/// Opens an editable popout window for `init`.
///
/// The window opens asynchronously, as GPUI's window creation does. A failure
/// is logged and reported to the workspace, which clears the pending marker.
pub(crate) fn open_note_window(
    cx: &mut App,
    workspace: WeakEntity<WorkspaceView>,
    init: PopoutInit,
) {
    let note = init.note.clone();
    let title = init.title.clone();
    let vault_epoch = init.vault_epoch;
    let window_title = init.title.clone();
    let bounds = Bounds::centered(None, size(px(POPOUT_SIZE.0), px(POPOUT_SIZE.1)), cx);
    let view_workspace = workspace.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(window_title.clone().into()),
                ..gpui::TitlebarOptions::default()
            }),
            app_id: Some("dev.dvoi.painit.popout".to_owned()),
            window_min_size: Some(size(px(480.0), px(320.0))),
            ..WindowOptions::default()
        },
        move |window, cx| {
            window.set_window_title(&window_title);
            let view = cx.new(|cx| PopoutView::new(cx, init, view_workspace));
            let close_view = view.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                close_view
                    .update(cx, |view, cx| view.should_close(window, cx))
                    .unwrap_or(true)
            });
            view.update(cx, |view, cx| {
                view.watch_window_focus(window, cx);
                view.focus_editor(window, cx);
            });
            view
        },
    );
    cx.spawn(async move |cx| match task.await {
        Ok(handle) => {
            let registered = workspace.update(cx, |ws, cx| {
                ws.register_popout(note.clone(), handle, vault_epoch, cx);
            });
            if registered.is_err() {
                let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            } else {
                let _ = handle.update(cx, |_view, window, _cx| window.activate_window());
                cx.update(|cx| cx.activate(false));
            }
        }
        Err(error) => {
            tracing::warn!(%error, title = %title, "could not open the note popout window");
            let _ = workspace.update(cx, |ws, cx| {
                ws.popout_open_failed(&note, vault_epoch, cx);
            });
        }
    })
    .detach();
}

impl gpui::Render for PopoutView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desired_title = self.model.window_title();
        if self.window_title != desired_title {
            window.set_window_title(&desired_title);
            self.window_title = desired_title;
        }
        let theme = self.theme;
        let scroll = self.editor.read(cx).scroll_handle().clone();
        let title = self.model.title().to_owned();
        let dirty = self.model.dirty().is_modified();
        let status = self.model.status().to_owned();
        let prompt_open = self.model.prompt_open();
        let always_on_top = crate::zoom::always_on_top(window);

        let mut header = div()
            .h(px(TAB_HEIGHT))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .border_b_1()
            .border_color(theme.divider)
            .bg(theme.surface_lowest)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(title),
            );
        if dirty {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(FONT_UI_SMALLER))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.primary)
                        .child("Unsaved"),
                )
                .child(self.popout_button(
                    "popout-save",
                    "Save",
                    PopoutButton::Primary,
                    cx.listener(Self::save_clicked),
                ));
        }
        header = header.child(
            div()
                .id("popout-always-on-top")
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .text_size(px(FONT_UI_SMALLER))
                .text_color(if always_on_top {
                    theme.primary
                } else {
                    theme.muted
                })
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(Self::toggle_always_on_top_clicked))
                .child("Always on top"),
        );
        header = header.child(
            div()
                .id("popout-close")
                .px_2()
                .py(px(2.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                .on_click(cx.listener(Self::close_clicked))
                .child("×"),
        );

        let mut root = div()
            .id("popout-root")
            .key_context("Popout")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::save_action))
            .on_action(cx.listener(Self::close_action))
            .on_action(cx.listener(Self::zoom_in_action))
            .on_action(cx.listener(Self::zoom_out_action))
            .on_action(cx.listener(Self::actual_size_action))
            .on_action(cx.listener(Self::toggle_always_on_top_action))
            .on_action(cx.listener(Self::editor_command_action))
            .on_drop(cx.listener(Self::on_external_paths_drop))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::focus_editor_click))
            .flex()
            .flex_col()
            .size_full()
            .font_family(crate::fonts::UI_FONT)
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(header)
            .child(
                div()
                    .id("popout-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .bg(theme.background)
                    .child(
                        self.width
                            .limit(div().w_full())
                            .mx_auto()
                            .px(px(32.0))
                            .py(px(24.0))
                            .child(self.editor.clone()),
                    ),
            )
            .child(
                div()
                    .h(px(24.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(12.0))
                    .bg(theme.surface_lowest)
                    .border_t_1()
                    .border_color(theme.divider)
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(status),
            );
        if prompt_open {
            root = root.child(self.render_close_prompt(cx));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{PopoutCloseRequest, PopoutDirty, PopoutModel, PopoutState};
    use painit_core::NoteId;

    fn note() -> NoteId {
        NoteId::new("notes/alpha.md").expect("valid note id")
    }

    fn state(title: &str, content: Option<&str>, dirty: PopoutDirty) -> PopoutState {
        PopoutState {
            title: title.to_owned(),
            content: content.map(ToOwned::to_owned),
            dirty: dirty.is_modified(),
        }
    }

    #[test]
    fn popout_window_title_marks_unsaved_edits() {
        let clean = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Clean,
        );
        assert_eq!(clean.window_title(), "Alpha");
        let dirty = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Modified,
        );
        assert_eq!(dirty.window_title(), "Alpha (unsaved)");
        assert_eq!(dirty.status(), "Unsaved changes");
    }

    #[test]
    fn closing_a_clean_popout_closes_without_a_prompt() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Clean,
        );
        assert_eq!(model.begin_close(), PopoutCloseRequest::Close);
        assert!(!model.prompt_open());
    }

    #[test]
    fn closing_a_dirty_popout_prompts_and_can_be_cancelled() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Modified,
        );
        assert_eq!(model.begin_close(), PopoutCloseRequest::Prompt);
        assert!(model.prompt_open());
        assert_eq!(model.status(), "Save changes before closing?");
        assert_eq!(model.begin_close(), PopoutCloseRequest::StayOpen);
        model.cancel_prompt();
        assert!(!model.prompt_open());
        assert_eq!(model.status(), "Unsaved changes");
    }

    #[test]
    fn edits_leave_a_dirty_popout_prompting_until_reverted() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Clean,
        );
        model.edited("# Alpha\n\nBody\n".to_owned(), PopoutDirty::Modified);
        assert_eq!(model.content(), "# Alpha\n\nBody\n");
        assert_eq!(model.begin_close(), PopoutCloseRequest::Prompt);
        model.cancel_prompt();
        // Reverting to the saved text clears dirty state.
        model.edited("# Alpha\n".to_owned(), PopoutDirty::Clean);
        assert_eq!(model.begin_close(), PopoutCloseRequest::Close);
    }

    #[test]
    fn workspace_state_reloads_changed_content_and_clears_stale_prompt() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Old\n".to_owned(),
            PopoutDirty::Modified,
        );
        assert_eq!(model.begin_close(), PopoutCloseRequest::Prompt);
        let reload =
            model.apply_workspace_state(&state("Beta", Some("# New\n"), PopoutDirty::Clean));
        assert!(reload);
        assert_eq!(model.title(), "Beta");
        assert_eq!(model.content(), "# New\n");
        assert_eq!(model.status(), "Changes discarded");
        assert!(!model.prompt_open());
        assert!(
            !model.apply_workspace_state(&state("Beta", Some("# New\n"), PopoutDirty::Clean)),
            "unchanged state must not reload the editor"
        );
    }

    #[test]
    fn workspace_dirty_state_marks_a_clean_popout_as_unsaved() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Clean,
        );
        assert!(model.apply_workspace_state(&state(
            "Alpha",
            Some("# Edited\n"),
            PopoutDirty::Modified
        )));
        assert!(model.dirty().is_modified());
        assert_eq!(model.status(), "Unsaved changes");
        assert!(
            !model.apply_workspace_state(&state(
                "Alpha",
                Some("# Edited\n"),
                PopoutDirty::Modified
            )),
            "only a content change reloads"
        );
    }

    #[test]
    fn save_success_and_failure_update_status_and_prompt() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Modified,
        );
        model.begin_close();
        model.save_failed("The note changed on disk".to_owned());
        assert!(!model.prompt_open());
        assert_eq!(model.status(), "The note changed on disk");
        model.begin_close();
        model.mark_saved();
        assert!(!model.prompt_open());
        assert_eq!(model.status(), "Saved");
        assert_eq!(model.begin_close(), PopoutCloseRequest::Close);
    }

    #[test]
    fn renaming_updates_the_tracked_note_id() {
        let mut model = PopoutModel::new(
            note(),
            "Alpha".to_owned(),
            "# Alpha\n".to_owned(),
            PopoutDirty::Clean,
        );
        let renamed = NoteId::new("notes/beta.md").expect("valid note id");
        model.set_note(renamed.clone());
        assert_eq!(model.note(), &renamed);
    }
}
