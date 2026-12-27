//! Application update checks, installation, and the corner update prompt.
//!
//! The backend performs every network and filesystem operation on a GPUI
//! background worker, so the settings tab and the corner prompt stay
//! responsive while a release is checked or downloaded.

use super::*;
use crate::backend::AppUpdateInstalled;

impl WorkspaceView {
    /// Checks for a newer release once when the app starts.
    ///
    /// A failed check stays silent so an offline start shows no error; the
    /// About tab can retry. A newer release opens the corner prompt that asks
    /// whether to install it.
    pub(crate) fn check_for_updates_on_startup(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.update_state, UpdateState::Idle) {
            return;
        }
        self.update_state = UpdateState::Checking;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { backend.check_app_update() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_startup_update_check(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_startup_update_check(&mut self, result: Result<AppUpdateInfo, BackendError>) {
        match result {
            Ok(info) if info.available => {
                self.update_state = UpdateState::Available(info.clone());
                self.update_prompt = UpdatePrompt::Available(info);
            }
            Ok(info) => {
                self.update_state = UpdateState::UpToDate {
                    latest: info.latest_version,
                };
            }
            Err(_) => {
                self.update_state = UpdateState::Idle;
            }
        }
    }

    /// Asks the backend for the newest release and updates the About tab.
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.update_state,
            UpdateState::Checking | UpdateState::Installing { .. } | UpdateState::Installed { .. }
        ) {
            return;
        }
        self.update_state = UpdateState::Checking;
        self.status = "Checking for updates…".to_owned();
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { backend.check_app_update() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_update_check(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_update_check(&mut self, result: Result<AppUpdateInfo, BackendError>) {
        match result {
            Ok(info) if info.available => {
                self.status = format!("painit {} is available", info.latest_version);
                self.update_state = UpdateState::Available(info.clone());
                self.update_prompt = UpdatePrompt::Available(info);
            }
            Ok(info) => {
                self.status = format!("painit {} is up to date", info.latest_version);
                self.update_state = UpdateState::UpToDate {
                    latest: info.latest_version,
                };
                self.update_prompt = UpdatePrompt::Hidden;
            }
            Err(error) => {
                let message = error.to_string();
                self.status = format!("Update check failed: {message}");
                self.update_state = UpdateState::Failed { message };
            }
        }
    }

    /// Downloads and installs the available release.
    pub(super) fn install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Available(info) = self.update_state.clone() else {
            return;
        };
        let version = info.latest_version;
        self.update_state = UpdateState::Installing {
            version: version.clone(),
        };
        if matches!(self.update_prompt, UpdatePrompt::Available(_)) {
            self.update_prompt = UpdatePrompt::Installing {
                version: version.clone(),
            };
        }
        self.status = format!("Installing painit {version}…");
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { backend.install_app_update() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_update_install(result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_update_install(&mut self, result: Result<AppUpdateInstalled, BackendError>) {
        match result {
            Ok(installed) => {
                self.status = format!("painit {} installed. Restart to use it.", installed.version);
                self.update_state = UpdateState::Installed {
                    version: installed.version.clone(),
                    target: installed.target,
                };
                if matches!(self.update_prompt, UpdatePrompt::Installing { .. }) {
                    self.update_prompt = UpdatePrompt::Installed {
                        version: installed.version,
                    };
                }
            }
            Err(error) => {
                let message = error.to_string();
                self.status = format!("Update failed: {message}");
                self.update_state = UpdateState::Failed {
                    message: message.clone(),
                };
                if matches!(self.update_prompt, UpdatePrompt::Installing { .. }) {
                    self.update_prompt = UpdatePrompt::Failed { message };
                }
            }
        }
    }

    /// Starts the freshly installed executable and quits this process.
    pub(super) fn restart_after_update(&mut self, cx: &mut Context<Self>) {
        let UpdateState::Installed { version, .. } = self.update_state.clone() else {
            return;
        };
        let route = super::audio_actions::CloseRoute::Restart;
        if !self.save_recordings_before_close(route, cx) {
            return;
        }
        if !self.flush_pending_edits(cx) {
            "Some changes could not be saved. Save or discard them, then restart."
                .clone_into(&mut self.status);
            cx.notify();
            return;
        }
        self.flush_window_state_now(cx);
        self.flush_index_cache_now();
        match self.backend.restart_app() {
            Ok(()) => {
                self.status = format!("Restarting painit {version}");
                cx.quit();
            }
            Err(error) => {
                let message = format!("{error}. Restart painit manually to use the update.");
                self.status = message.clone();
                self.update_state = UpdateState::Failed {
                    message: message.clone(),
                };
                if matches!(self.update_prompt, UpdatePrompt::Installed { .. }) {
                    self.update_prompt = UpdatePrompt::Failed { message };
                }
                cx.notify();
            }
        }
    }

    /// Hides the corner update prompt for this session.
    pub(super) fn dismiss_update_prompt(&mut self, cx: &mut Context<Self>) {
        self.update_prompt = UpdatePrompt::Hidden;
        cx.notify();
    }

    /// The small corner card that asks whether to install an available update.
    pub(super) fn render_update_prompt(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let (title, body, actions) = match &self.update_prompt {
            UpdatePrompt::Hidden => return div().into_any_element(),
            UpdatePrompt::Available(info) => (
                "Update available".to_owned(),
                format!(
                    "painit {} is available. Install it now?",
                    info.latest_version
                ),
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "update-prompt-install",
                        "Install",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.install_update(cx)),
                    ))
                    .child(self.styled_button(
                        "update-prompt-dismiss",
                        "Not now",
                        ButtonTone::Ghost,
                        cx.listener(|this, _event, _window, cx| this.dismiss_update_prompt(cx)),
                    ))
                    .into_any_element(),
            ),
            UpdatePrompt::Installing { version } => (
                "Installing update".to_owned(),
                format!("Downloading and installing painit {version}…"),
                div().into_any_element(),
            ),
            UpdatePrompt::Installed { version } => (
                "Update installed".to_owned(),
                format!("painit {version} is installed. Restart to use it."),
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "update-prompt-restart",
                        "Restart painit",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| this.restart_after_update(cx)),
                    ))
                    .child(self.styled_button(
                        "update-prompt-later",
                        "Later",
                        ButtonTone::Ghost,
                        cx.listener(|this, _event, _window, cx| this.dismiss_update_prompt(cx)),
                    ))
                    .into_any_element(),
            ),
            UpdatePrompt::Failed { message } => (
                "Update failed".to_owned(),
                message.clone(),
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.styled_button(
                        "update-prompt-dismiss",
                        "Dismiss",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| this.dismiss_update_prompt(cx)),
                    ))
                    .into_any_element(),
            ),
        };
        div()
            .id("update-prompt")
            .absolute()
            .right(px(16.0))
            .bottom(px(36.0))
            .w(px(320.0))
            .occlude()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.outline)
            .shadow_lg()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(|_this, _event, _window, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::Sparkles, 15.0, theme.primary))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(body),
            )
            .child(actions)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{AppContext as _, Entity, TestAppContext};

    use crate::backend::{AppUpdateInfo, AppUpdateInstalled, UiBackend, VaultSettings};
    use crate::session::test_support::{MemoryBackend, session_with};
    use crate::workspace_view::{Overlay, UpdatePrompt, UpdateState, WorkspaceView};

    fn build_view(
        cx: &mut TestAppContext,
        check: Result<AppUpdateInfo, String>,
        install: Result<AppUpdateInstalled, String>,
    ) -> (Entity<WorkspaceView>, Arc<MemoryBackend>) {
        let (memory, session) =
            session_with(&[("notes/alpha.md", "# Alpha\n")], VaultSettings::default());
        memory.seed_update_check(check);
        memory.seed_update_install(install);
        let backend: Arc<dyn UiBackend> = memory.clone();
        let view = cx.new(|cx| {
            let mut view = WorkspaceView::new(cx, backend);
            view.session = session;
            view.overlay = Overlay::None;
            view.pending_focus = None;
            view
        });
        (view, memory)
    }

    fn available_info() -> AppUpdateInfo {
        AppUpdateInfo {
            current_version: "0.12.0".to_owned(),
            latest_version: "0.13.0".to_owned(),
            notes: "Faster startup.".to_owned(),
            available: true,
        }
    }

    fn installed_update() -> AppUpdateInstalled {
        AppUpdateInstalled {
            version: "0.13.0".to_owned(),
            target: "/home/user/.local/bin/painit".to_owned(),
        }
    }

    #[gpui::test]
    fn checking_then_installing_and_restarting_walks_the_update_states(cx: &mut TestAppContext) {
        let (view, memory) = build_view(
            cx,
            Ok(available_info()),
            Ok(AppUpdateInstalled {
                version: "0.13.0".to_owned(),
                target: "/home/user/.local/bin/painit".to_owned(),
            }),
        );
        view.update(cx, WorkspaceView::check_for_updates);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.update_state, UpdateState::Available(available_info()));
            assert!(view.status.contains("0.13.0"), "{}", view.status);
        });
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_state,
                UpdateState::Installed {
                    version: "0.13.0".to_owned(),
                    target: "/home/user/.local/bin/painit".to_owned(),
                }
            );
            assert!(view.status.contains("Restart"), "{}", view.status);
        });
        view.update(cx, WorkspaceView::restart_after_update);
        assert_eq!(memory.restart_count(), 1);
    }

    #[gpui::test]
    fn a_current_installation_reports_up_to_date_and_does_not_install(cx: &mut TestAppContext) {
        let info = AppUpdateInfo {
            current_version: "0.12.0".to_owned(),
            latest_version: "0.12.0".to_owned(),
            notes: String::new(),
            available: false,
        };
        let (view, memory) = build_view(
            cx,
            Ok(info),
            Ok(AppUpdateInstalled {
                version: "0.12.0".to_owned(),
                target: "/bin/painit".to_owned(),
            }),
        );
        view.update(cx, WorkspaceView::check_for_updates);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_state,
                UpdateState::UpToDate {
                    latest: "0.12.0".to_owned(),
                }
            );
            assert!(view.status.contains("up to date"), "{}", view.status);
        });
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_state,
                UpdateState::UpToDate {
                    latest: "0.12.0".to_owned(),
                }
            );
        });
        assert_eq!(memory.restart_count(), 0);
    }

    #[gpui::test]
    fn a_failed_check_is_shown_in_the_about_tab(cx: &mut TestAppContext) {
        let (view, _memory) = build_view(
            cx,
            Err("could not reach the release server".to_owned()),
            Err("unused".to_owned()),
        );
        view.update(cx, WorkspaceView::check_for_updates);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_state,
                UpdateState::Failed {
                    message: "could not reach the release server".to_owned(),
                }
            );
            assert!(
                view.status.contains("Update check failed"),
                "{}",
                view.status
            );
        });
    }

    #[gpui::test]
    fn a_failed_restart_keeps_the_installed_update_and_says_to_restart_manually(
        cx: &mut TestAppContext,
    ) {
        let (view, memory) = build_view(
            cx,
            Ok(available_info()),
            Ok(AppUpdateInstalled {
                version: "0.13.0".to_owned(),
                target: "/home/user/.local/bin/painit".to_owned(),
            }),
        );
        memory.seed_restart_error("permission denied");
        view.update(cx, WorkspaceView::check_for_updates);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::restart_after_update);
        view.read_with(cx, |view, _| {
            assert!(
                matches!(
                    &view.update_state,
                    UpdateState::Failed { message }
                        if message.contains("permission denied") && message.contains("manually")
                ),
                "unexpected update state: {:?}",
                view.update_state
            );
        });
        assert_eq!(memory.restart_count(), 0);
    }

    #[gpui::test]
    fn a_startup_check_with_a_newer_release_opens_the_corner_prompt(cx: &mut TestAppContext) {
        let (view, _memory) = build_view(cx, Ok(available_info()), Ok(installed_update()));
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.update_state, UpdateState::Available(available_info()));
            assert_eq!(
                view.update_prompt,
                UpdatePrompt::Available(available_info())
            );
            assert_eq!(view.status, "Ready");
        });
    }

    #[gpui::test]
    fn a_startup_check_that_finds_nothing_new_stays_silent(cx: &mut TestAppContext) {
        let info = AppUpdateInfo {
            current_version: "0.12.0".to_owned(),
            latest_version: "0.12.0".to_owned(),
            notes: String::new(),
            available: false,
        };
        let (view, _memory) = build_view(cx, Ok(info), Ok(installed_update()));
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_state,
                UpdateState::UpToDate {
                    latest: "0.12.0".to_owned(),
                }
            );
            assert_eq!(view.update_prompt, UpdatePrompt::Hidden);
            assert_eq!(view.status, "Ready");
        });
    }

    #[gpui::test]
    fn a_failed_startup_check_stays_silent(cx: &mut TestAppContext) {
        let (view, _memory) = build_view(
            cx,
            Err("could not reach the release server".to_owned()),
            Err("unused".to_owned()),
        );
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.update_state, UpdateState::Idle);
            assert_eq!(view.update_prompt, UpdatePrompt::Hidden);
            assert_eq!(view.status, "Ready");
        });
    }

    #[gpui::test]
    fn dismissing_the_corner_prompt_keeps_the_update_available(cx: &mut TestAppContext) {
        let (view, _memory) = build_view(cx, Ok(available_info()), Ok(installed_update()));
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::dismiss_update_prompt);
        view.read_with(cx, |view, _| {
            assert_eq!(view.update_prompt, UpdatePrompt::Hidden);
            assert_eq!(view.update_state, UpdateState::Available(available_info()));
        });
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(matches!(view.update_state, UpdateState::Installed { .. }));
            assert_eq!(view.update_prompt, UpdatePrompt::Hidden);
        });
    }

    #[gpui::test]
    fn installing_from_the_corner_prompt_walks_to_restart(cx: &mut TestAppContext) {
        let (view, memory) = build_view(cx, Ok(available_info()), Ok(installed_update()));
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_prompt,
                UpdatePrompt::Installed {
                    version: "0.13.0".to_owned(),
                }
            );
        });
        view.update(cx, WorkspaceView::restart_after_update);
        assert_eq!(memory.restart_count(), 1);
    }

    #[gpui::test]
    fn a_failed_install_from_the_corner_prompt_shows_the_error_until_dismissed(
        cx: &mut TestAppContext,
    ) {
        let (view, _memory) = build_view(
            cx,
            Ok(available_info()),
            Err("permission denied".to_owned()),
        );
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::install_update);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_prompt,
                UpdatePrompt::Failed {
                    message: "permission denied".to_owned(),
                }
            );
        });
        view.update(cx, WorkspaceView::dismiss_update_prompt);
        view.read_with(cx, |view, _| {
            assert_eq!(view.update_prompt, UpdatePrompt::Hidden);
        });
    }

    #[gpui::test]
    fn a_manual_check_asks_again_after_the_corner_prompt_was_dismissed(cx: &mut TestAppContext) {
        let (view, _memory) = build_view(cx, Ok(available_info()), Ok(installed_update()));
        view.update(cx, WorkspaceView::check_for_updates_on_startup);
        cx.run_until_parked();
        view.update(cx, WorkspaceView::dismiss_update_prompt);
        view.update(cx, WorkspaceView::check_for_updates);
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.update_prompt,
                UpdatePrompt::Available(available_info())
            );
        });
    }
}
