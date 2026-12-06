//! GPUI presentation layer for `dvoix`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dvoix_core::AppMetadata;
use gpui::{
    AppContext as _, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled,
    Timer, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, rgb, size,
};
use thiserror::Error;

/// Errors raised while launching the desktop interface.
#[derive(Debug, Error)]
pub enum UiError {
    /// The platform refused to create the main application window.
    #[error("failed to open the main dvoix window: {message}")]
    WindowOpen {
        /// Diagnostic message reported by the platform backend.
        message: String,
    },
}

/// Launches the primary `dvoix` window and blocks until it is closed.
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
pub fn launch_app(metadata: AppMetadata) -> Result<(), UiError> {
    let startup_error = Arc::new(Mutex::new(None::<UiError>));
    let error_slot = Arc::clone(&startup_error);
    let title = metadata.name();

    Application::new().run(move |cx| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                request_quit(cx);
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(900.0), px(600.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                ..TitlebarOptions::default()
            }),
            app_id: Some("dvoix".to_owned()),
            window_min_size: Some(size(px(480.0), px(320.0))),
            ..WindowOptions::default()
        };

        match cx.open_window(options, |window, cx| {
            window.set_window_title(title);
            cx.new(|_| DvoixRoot)
        }) {
            Ok(_handle) => cx.activate(false),
            Err(error) => {
                store_error(
                    &error_slot,
                    UiError::WindowOpen {
                        message: error.to_string(),
                    },
                );
                request_quit(cx);
            }
        }
    });

    take_error(&startup_error).map_or_else(|| Ok(()), Err)
}

struct DvoixRoot;

impl Render for DvoixRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .items_center()
            .justify_center()
            .bg(rgb(0x1e_1e_2e))
            .text_color(rgb(0xcd_d6_f4))
            .child("dvoix")
    }
}

/// Delay before requesting quit after the last window closes.
///
/// GPUI 0.2.2's X11 backend can still hold a `RefCell` borrow while dispatching
/// the window-close event. Calling `App::quit` synchronously at that point
/// panics with `RefCell already borrowed`, so a short yield lets the event
/// dispatch finish before the quit signal is sent. Revisit once GPUI fixes the
/// X11 close path.
const QUIT_AFTER_CLOSE_DELAY: Duration = Duration::from_millis(50);

fn request_quit(cx: &gpui::App) {
    cx.spawn(async move |cx| {
        Timer::after(QUIT_AFTER_CLOSE_DELAY).await;
        // A window may have opened while waiting; only quit if none remain.
        drop(cx.update(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        }));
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
