//! Application update checks and installation requested from the About tab.
//!
//! The backend performs every network and filesystem operation on a GPUI
//! background worker, so the settings tab stays responsive while a release is
//! checked or downloaded.

use super::*;
use crate::backend::AppUpdateInstalled;

impl WorkspaceView {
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
                self.update_state = UpdateState::Available(info);
            }
            Ok(info) => {
                self.status = format!("painit {} is up to date", info.latest_version);
                self.update_state = UpdateState::UpToDate {
                    latest: info.latest_version,
                };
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
                    version: installed.version,
                    target: installed.target,
                };
            }
            Err(error) => {
                let message = error.to_string();
                self.status = format!("Update failed: {message}");
                self.update_state = UpdateState::Failed { message };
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
                self.update_state = UpdateState::Failed { message };
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{AppContext as _, Entity, TestAppContext};

    use crate::backend::{AppUpdateInfo, AppUpdateInstalled, UiBackend, VaultSettings};
    use crate::session::test_support::{MemoryBackend, session_with};
    use crate::workspace_view::{Overlay, UpdateState, WorkspaceView};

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
}
