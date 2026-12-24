//! The reading view's audio player card.
//!
//! Playback runs in the desktop backend; this view polls it for the current
//! position while a file plays, so other windows and the player stay in step.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, IntoElement, Render, Task, Window, div, prelude::*, px, relative};

use crate::backend::UiBackend;
use crate::theme::{FONT_UI_SMALL, FONT_UI_SMALLER, RADIUS_M, RADIUS_S, Theme};

/// How often the card asks the backend where playback is.
const POLL_INTERVAL: Duration = Duration::from_millis(200);

/// One audio embed in the reading view.
pub struct AudioPlayerView {
    path: PathBuf,
    name: String,
    backend: Arc<dyn UiBackend>,
    theme: Theme,
    playing: bool,
    elapsed: Duration,
    duration: Option<Duration>,
    error: Option<String>,
    #[allow(
        dead_code,
        reason = "the handle keeps the polling task alive; it is never read"
    )]
    poll_task: Option<Task<()>>,
}

impl std::fmt::Debug for AudioPlayerView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AudioPlayerView")
            .field("path", &self.path)
            .field("name", &self.name)
            .field("playing", &self.playing)
            .field("elapsed", &self.elapsed)
            .field("duration", &self.duration)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl AudioPlayerView {
    /// Creates a player for the absolute audio file `path`.
    pub fn new(
        _cx: &mut Context<Self>,
        backend: Arc<dyn UiBackend>,
        path: PathBuf,
        theme: Theme,
    ) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self {
            path,
            name,
            backend,
            theme,
            playing: false,
            elapsed: Duration::ZERO,
            duration: None,
            error: None,
            poll_task: None,
        }
    }

    /// Applies a shell theme to the card.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    pub(crate) fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.playing {
            let _ = self.backend.stop_audio();
            self.playing = false;
            self.elapsed = Duration::ZERO;
            self.poll_task = None;
            cx.notify();
            return;
        }
        match self.backend.play_audio(&self.path) {
            Ok(()) => {
                self.playing = true;
                self.elapsed = Duration::ZERO;
                self.error = None;
                self.start_polling(cx);
            }
            Err(error) => {
                self.playing = false;
                self.error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    /// Stops playback this card started before the view is dropped.
    pub(crate) fn release(&mut self) {
        if !self.playing {
            return;
        }
        let playing = self
            .backend
            .audio_playback()
            .ok()
            .flatten()
            .is_some_and(|status| status.path == self.path);
        if playing {
            let _ = self.backend.stop_audio();
        }
        self.playing = false;
        self.elapsed = Duration::ZERO;
        self.poll_task = None;
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        self.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                let keep = this
                    .update(cx, |view, cx| {
                        if !view.playing {
                            return false;
                        }
                        match view.backend.audio_playback() {
                            Ok(Some(status)) if status.path == view.path => {
                                view.elapsed = status.elapsed;
                                view.duration = status.duration.or(view.duration);
                                view.error = None;
                                cx.notify();
                                true
                            }
                            Ok(_) => {
                                view.playing = false;
                                view.elapsed = Duration::ZERO;
                                cx.notify();
                                false
                            }
                            Err(error) => {
                                view.playing = false;
                                view.error = Some(error.to_string());
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
    }
}

impl Render for AudioPlayerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let glyph = if self.playing { "\u{25a0}" } else { "\u{25b6}" };
        let time = match self.duration {
            Some(total) => format!("{} / {}", clock(self.elapsed), clock(total)),
            None => clock(self.elapsed),
        };
        let progress = self
            .duration
            .filter(|total| !total.is_zero())
            .map_or(0.0, |total| {
                (self.elapsed.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
            });
        let mut card = div()
            .id(gpui::SharedString::from(format!(
                "audio-card-{}",
                self.path.display()
            )))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .my(px(6.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("audio-toggle")
                    .size(px(28.0))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .bg(theme.secondary_container)
                    .border_1()
                    .border_color(theme.border_focus)
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.hover))
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.primary)
                    .on_click(cx.listener(|this, _event, _window, cx| this.toggle(cx)))
                    .child(glyph),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(FONT_UI_SMALL))
                                    .text_color(theme.foreground)
                                    .child(self.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(time),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(px(2.0))
                            .bg(theme.surface_lowest)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(progress))
                                    .rounded(px(2.0))
                                    .bg(theme.accent),
                            ),
                    ),
            );
        if let Some(error) = &self.error {
            card = card.child(
                div()
                    .flex_shrink_0()
                    .max_w(px(180.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(error.clone()),
            );
        }
        card
    }
}

fn clock(duration: Duration) -> String {
    let total = duration.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Returns whether `path` names an audio file the player can offer.
#[must_use]
pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "3gp"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{clock, is_audio};
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn clock_prints_minutes_and_optional_hours() {
        assert_eq!(clock(Duration::ZERO), "0:00");
        assert_eq!(clock(Duration::from_secs(62)), "1:02");
        assert_eq!(clock(Duration::from_secs(3661)), "1:01:01");
    }

    #[test]
    fn audio_extensions_are_recognized() {
        assert!(is_audio(Path::new("sound.mp3")));
        assert!(is_audio(Path::new("Sound.FLAC")));
        assert!(!is_audio(Path::new("note.md")));
    }
}
