// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! A popout window: a note shown beside the main workspace.
//!
//! Scoria's popout is a root split of the workspace's tab groups. painit's
//! workspace does not yet own several windows, so this is the smaller useful
//! piece: one note opened in its own GPUI window, titled like the note, in the
//! reading view. Closing the window or pressing Escape closes only that window.

use std::rc::Rc;

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};

use crate::preview::{LinkHandler, render_markdown};
use crate::theme::{CONTENT_MAX_WIDTH, FONT_UI_SMALLER, RADIUS_S, TAB_HEIGHT, Theme};

/// The inner size a popout opens at, in logical pixels.
pub const POPOUT_SIZE: (f32, f32) = (1024.0, 800.0);

/// The note shown in a popout window.
pub struct PopoutView {
    focus_handle: FocusHandle,
    title: String,
    source: String,
    theme: Theme,
}

impl std::fmt::Debug for PopoutView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PopoutView")
            .field("title", &self.title)
            .field("bytes", &self.source.len())
            .finish_non_exhaustive()
    }
}

impl Focusable for PopoutView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl PopoutView {
    /// Creates a popout for one note snapshot.
    pub fn new(title: String, source: String, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            title,
            source,
            theme,
        }
    }

    /// Applies a theme after the vault's appearance changed.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    fn key_down(
        _this: &mut Self,
        event: &KeyDownEvent,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            window.remove_window();
        }
    }
}

/// Opens `source` in a new window titled `title`.
///
/// The window opens asynchronously, as GPUI's window creation does; a failure
/// is logged and the main workspace is left alone. The note is a snapshot:
/// edits made after the window opens are not reflected in it.
pub fn open_note_window(cx: &mut App, title: String, source: String, theme: Theme) {
    let bounds = Bounds::centered(None, size(px(POPOUT_SIZE.0), px(POPOUT_SIZE.1)), cx);
    let window_title = title.clone();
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
            cx.new(|cx| PopoutView::new(title, source, theme, cx))
        },
    );
    cx.spawn(async move |cx| {
        if let Err(error) = task.await {
            tracing::warn!(%error, "could not open the note popout window");
        } else {
            cx.update(|cx| cx.activate(false));
        }
    })
    .detach();
}

impl gpui::Render for PopoutView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let on_link: LinkHandler = Rc::new(|_, _| {});
        div()
            .key_context("Popout")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .font_family(crate::fonts::UI_FONT)
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                div()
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
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .id("popout-close")
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .cursor_pointer()
                            .text_color(theme.muted)
                            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
                            .on_click(cx.listener(|_this, _event, window, _cx| {
                                window.remove_window();
                            }))
                            .child("×"),
                    ),
            )
            .child(
                div()
                    .id("popout-body")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .overflow_y_scroll()
                    .bg(theme.background)
                    .child(
                        div().w_full().flex().flex_col().items_center().child(
                            div()
                                .w_full()
                                .max_w(px(CONTENT_MAX_WIDTH))
                                .child(render_markdown(&self.source, &theme, &on_link)),
                        ),
                    ),
            )
    }
}
