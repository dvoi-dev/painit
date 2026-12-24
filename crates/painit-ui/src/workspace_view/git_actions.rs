use super::*;
use crate::session::GitRepository;

/// Where focus lands when the Git manager opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitOpenFocus {
    Manager,
    CommitMessage,
}

/// Selection state of one history row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitHistoryRowState {
    Selected,
    Unselected,
}

impl GitHistoryRowState {
    const fn is_selected(self) -> bool {
        matches!(self, Self::Selected)
    }
}

impl WorkspaceView {
    /// Opens the Git manager modal.
    pub(super) fn open_git(&mut self, cx: &mut Context<Self>) {
        self.open_git_with_focus(GitOpenFocus::Manager, cx);
    }

    /// Opens the Git manager with the commit message field focused.
    pub(super) fn open_git_commit(&mut self, cx: &mut Context<Self>) {
        self.open_git_with_focus(GitOpenFocus::CommitMessage, cx);
    }

    fn open_git_with_focus(&mut self, focus: GitOpenFocus, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.vault_root().is_none() {
            self.status = "Open a vault to use Git".to_owned();
            cx.notify();
            return;
        }
        if !self.session.core_plugin_enabled("git") {
            self.status = "The Git core plugin is disabled".to_owned();
            cx.notify();
            return;
        }
        if !self.flush_pending_edits(cx) {
            if self.conflict.is_none() {
                self.status = "Save changes before using Git".to_owned();
            }
            cx.notify();
            return;
        }
        self.refresh_git_state(cx);
        self.overlay = Overlay::Git;
        self.pending_focus = Some(match focus {
            GitOpenFocus::Manager => FocusTarget::Workspace,
            GitOpenFocus::CommitMessage => FocusTarget::GitCommit,
        });
        cx.notify();
    }

    /// Initializes a repository for the active vault and opens the manager.
    pub(super) fn init_git(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        self.initialize_git_repository(cx);
    }

    fn initialize_git_repository(&mut self, cx: &mut Context<Self>) {
        if self.session.vault_root().is_none() {
            self.status = "Open a vault to initialize Git".to_owned();
            cx.notify();
            return;
        }
        if !self.session.core_plugin_enabled("git") {
            self.status = "The Git core plugin is disabled".to_owned();
            cx.notify();
            return;
        }
        self.overlay = Overlay::Git;
        self.pending_focus = Some(FocusTarget::Workspace);
        self.run_git(
            GitActivity::Writing,
            GitRepository::init,
            |this, result, cx| {
                this.refresh_git_state(cx);
                this.status = match result {
                    Ok(()) => "Initialized Git repository".to_owned(),
                    Err(error) => error.to_string(),
                };
            },
            cx,
        );
    }

    /// Runs `work` in the background and hands its result to `done`, unless a
    /// newer request or another vault made it stale.
    fn run_git<T: Send + 'static>(
        &mut self,
        activity: GitActivity,
        work: impl FnOnce(&GitRepository) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.git_activity == GitActivity::Writing {
            self.status = "Git is still working".to_owned();
            cx.notify();
            return;
        }
        let git = match self.session.git() {
            Ok(git) => git,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        self.git_activity = activity;
        self.git_request = self.git_request.wrapping_add(1);
        let request = self.git_request;
        let epoch = self.session.cache_key().vault_epoch;
        let task = cx.background_spawn(async move { work(&git) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.git_request != request {
                    return;
                }
                this.git_activity = GitActivity::Idle;
                if this.session.cache_key().vault_epoch == epoch {
                    done(this, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Re-reads repository status and the active note's history and diff.
    fn refresh_git_state(&mut self, cx: &mut Context<Self>) {
        let note = self.session.active_note().cloned();
        let path = note
            .as_ref()
            .and_then(|note| self.session.git_note_path(note).ok());
        self.run_git(
            GitActivity::Reading,
            move |git| {
                let status = git.status();
                let details = path
                    .filter(|_| matches!(status, Ok(Some(_))))
                    .map(|path| (git.history(&path), git.diff(&path, None)));
                (status, details)
            },
            move |this, (status, details), _cx| {
                this.git_repo = match status {
                    Ok(Some(status)) => Some(GitRepoView::Repository(status)),
                    Ok(None) => Some(GitRepoView::NotRepository),
                    Err(error) => {
                        this.status = error.to_string();
                        None
                    }
                };
                this.git_note = note;
                this.git_history.clear();
                this.git_history_selection = None;
                this.git_diff = None;
                let Some((history, diff)) = details else {
                    return;
                };
                match history {
                    Ok(history) => this.git_history = history,
                    Err(error) => this.status = error.to_string(),
                }
                match diff {
                    Ok(diff) => this.git_diff = Some(diff),
                    Err(error) => this.status = error.to_string(),
                }
            },
            cx,
        );
    }

    fn refresh_git_clicked(&mut self, cx: &mut Context<Self>) {
        self.status = "Reading Git status…".to_owned();
        self.refresh_git_state(cx);
    }

    fn select_git_history(&mut self, selection: Option<usize>, cx: &mut Context<Self>) {
        let revision = match selection {
            Some(index) => match self.git_history.get(index) {
                Some(commit) => Some(commit.id.clone()),
                None => return,
            },
            None => None,
        };
        let Some(note) = self.git_note.clone() else {
            self.status = "Open a note to see its Git history".to_owned();
            cx.notify();
            return;
        };
        let path = match self.session.git_note_path(&note) {
            Ok(path) => path,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        self.git_history_selection = selection;
        self.run_git(
            GitActivity::Reading,
            move |git| git.diff(&path, revision.as_deref()),
            |this, diff, _cx| match diff {
                Ok(diff) => this.git_diff = Some(diff),
                Err(error) => {
                    this.git_diff = None;
                    this.status = error.to_string();
                }
            },
            cx,
        );
    }

    /// Commits every vault change with the message in the commit field.
    pub(super) fn submit_git_commit(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.overlay, Overlay::Git) {
            return;
        }
        let message = self.git_message_input.read(cx).content().to_owned();
        if message.trim().is_empty() {
            self.status = "Enter a commit message".to_owned();
            self.pending_focus = Some(FocusTarget::GitCommit);
            cx.notify();
            return;
        }
        if !self.flush_pending_edits(cx) {
            if self.conflict.is_none() {
                self.status = "Changes could not be saved before committing".to_owned();
            }
            if matches!(self.overlay, Overlay::Git) {
                self.pending_focus = Some(FocusTarget::GitCommit);
            }
            cx.notify();
            return;
        }
        let sent = message.clone();
        self.run_git(
            GitActivity::Writing,
            move |git| git.commit(&message),
            move |this, result, cx| match result {
                Ok(commit) => {
                    this.git_message_input.update(cx, |input, cx| {
                        // Keep what was typed since.
                        if input.content() == sent {
                            input.load_content(String::new(), cx);
                        }
                    });
                    this.refresh_git_state(cx);
                    this.status = format!("Committed {}", commit.short_id());
                    if matches!(this.overlay, Overlay::Git) {
                        this.pending_focus = Some(FocusTarget::GitCommit);
                    }
                }
                Err(error) => this.status = error.to_string(),
            },
            cx,
        );
    }

    pub(super) fn restore_git_version(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.git_note.clone() else {
            self.status = "Open a note to restore a version".to_owned();
            cx.notify();
            return;
        };
        let Some(index) = self.git_history_selection else {
            self.status = "Select a commit to restore".to_owned();
            cx.notify();
            return;
        };
        let Some(commit) = self.git_history.get(index).cloned() else {
            return;
        };
        let path = match self.session.git_note_path(&note) {
            Ok(path) => path,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let revision = commit.id.clone();
        let source = path.clone();
        self.run_git(
            GitActivity::Reading,
            move |git| git.version(&source, &revision),
            move |this, content, cx| {
                if !matches!(this.overlay, Overlay::Git) {
                    // Closing the manager cancels the restore.
                    return;
                }
                match content {
                    Ok(Some(content)) => match this.restore_note_text(&note, content, cx) {
                        Ok(()) => {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            this.status = format!("Restored {path} from {}", commit.short_id());
                        }
                        Err(error) => this.status = error.to_string(),
                    },
                    Ok(None) => {
                        "That version has no Markdown content".clone_into(&mut this.status);
                    }
                    Err(error) => this.status = error.to_string(),
                }
            },
            cx,
        );
    }

    fn open_git_status_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Ok(note_path) = NotePath::parse(&path) else {
            self.status = "Only notes open in the editor".to_owned();
            cx.notify();
            return;
        };
        let note = NoteId::from_path(&note_path);
        if self
            .session
            .index()
            .is_some_and(|index| index.note(&note).is_some())
        {
            self.overlay = Overlay::None;
            self.open_note(note, cx);
        } else {
            self.status = format!("{path} is not an openable note");
            cx.notify();
        }
    }

    pub(super) fn render_git(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let header = self.render_git_header(cx);
        div()
            .flex()
            .flex_col()
            .id("git-card")
            .w(px(1040.0))
            .h(px(620.0))
            .rounded(px(RADIUS_L))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .gap(px(10.0))
            .p(px(16.0))
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(12.0))
                    .child(self.render_git_left(cx))
                    .child(self.render_git_right(cx)),
            )
            .into_any_element()
    }

    fn render_git_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let (branch, detail) = match &self.git_repo {
            Some(GitRepoView::Repository(status)) => (
                status
                    .branch
                    .clone()
                    .unwrap_or_else(|| "Detached HEAD".to_owned()),
                status.head.as_deref().map_or_else(
                    || "No commits yet".to_owned(),
                    |head| format!("HEAD {}", painit_core::git::short_commit_id(head)),
                ),
            ),
            Some(GitRepoView::NotRepository) => ("Not a repository".to_owned(), String::new()),
            None if self.git_activity != GitActivity::Idle => {
                ("Reading…".to_owned(), String::new())
            }
            None => ("Unavailable".to_owned(), String::new()),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pb(px(8.0))
            .border_b_1()
            .border_color(theme.divider)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(IconName::GitBranch, 18.0, theme.primary))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Git"),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(theme.surface_highest)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.primary)
                            .child(branch),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(detail),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(self.styled_button(
                        "git-refresh",
                        "Refresh",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| this.refresh_git_clicked(cx)),
                    ))
                    .child(self.styled_button(
                        "git-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_git_left(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut column = div()
            .flex()
            .flex_col()
            .w(px(300.0))
            .flex_shrink_0()
            .min_h(px(0.0))
            .gap(px(8.0));
        match &self.git_repo {
            Some(GitRepoView::Repository(status)) => {
                let count = status.entries.len();
                column = column.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .text_size(px(FONT_UI_SMALLER))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.outline)
                        .child("Changes")
                        .child(count.to_string()),
                );
                if status.entries.is_empty() {
                    column = column.child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Working tree clean"),
                    );
                } else {
                    let mut list = div()
                        .id("git-changes")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.0))
                        .gap(px(2.0))
                        .overflow_y_scroll();
                    for (index, entry) in status.entries.iter().enumerate() {
                        list = list.child(self.render_git_change_row(index, entry, cx));
                    }
                    column = column.child(list);
                }
                column = column.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .pt(px(6.0))
                        .border_t_1()
                        .border_color(theme.divider)
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALLER))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.outline)
                                .child("Commit all changes"),
                        )
                        .child(self.recessed_input_well(self.git_message_input.clone()))
                        .child(self.styled_button(
                            "git-commit",
                            "Commit changes",
                            ButtonTone::Primary,
                            cx.listener(|this, _event, _window, cx| this.submit_git_commit(cx)),
                        )),
                );
            }
            Some(GitRepoView::NotRepository) => {
                column = column
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("This vault is not a Git repository yet."),
                    )
                    .child(self.styled_button(
                        "git-init",
                        "Initialize repository",
                        ButtonTone::Primary,
                        cx.listener(|this, _event, _window, cx| {
                            this.initialize_git_repository(cx);
                        }),
                    ));
            }
            None => {
                column = column.child(
                    div()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.danger)
                        .child("Git status is unavailable. Check that Git is installed."),
                );
            }
        }
        column.into_any_element()
    }

    fn render_git_change_row(
        &self,
        index: usize,
        entry: &GitStatusEntry,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let color = git_change_color(&theme, entry.kind);
        let openable = NotePath::parse(&entry.path)
            .ok()
            .map(|path| NoteId::from_path(&path))
            .is_some_and(|note| {
                self.session
                    .index()
                    .is_some_and(|index| index.note(&note).is_some())
            });
        let path = entry.path.clone();
        let mut row = div()
            .id(SharedString::from(format!("git-change-{index}")))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .child(
                div()
                    .w(px(18.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(color)
                    .child(entry.kind.badge()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(1.0))
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(entry.path.clone()),
                    )
                    .children(entry.original_path.as_ref().map(|original| {
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child(format!("from {original}"))
                    })),
            );
        if openable {
            row = row
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    this.open_git_status_file(path.clone(), cx);
                }));
        }
        row.into_any_element()
    }

    fn render_git_right(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let note_label = self.git_note.as_ref().map_or_else(
            || "No note open".to_owned(),
            |note| {
                self.session
                    .note_path(note)
                    .map_or_else(|| note.as_str().to_owned(), |path| path.as_str().to_owned())
            },
        );
        let has_history =
            matches!(self.git_repo, Some(GitRepoView::Repository(_))) && self.git_note.is_some();
        let mut history = div()
            .id("git-history")
            .flex()
            .flex_col()
            .max_h(px(176.0))
            .flex_shrink_0()
            .gap(px(2.0))
            .pb(px(6.0))
            .border_b_1()
            .border_color(theme.divider)
            .overflow_y_scroll();
        if has_history {
            let state = if self.git_history_selection.is_none() {
                GitHistoryRowState::Selected
            } else {
                GitHistoryRowState::Unselected
            };
            history = history.child(self.render_git_history_row(
                "git-history-working".to_owned(),
                "Uncommitted changes".to_owned(),
                "Working tree".to_owned(),
                state,
                None,
                cx,
            ));
            for (index, commit) in self.git_history.iter().enumerate() {
                let state = if self.git_history_selection == Some(index) {
                    GitHistoryRowState::Selected
                } else {
                    GitHistoryRowState::Unselected
                };
                history = history.child(self.render_git_history_row(
                    format!("git-history-{index}"),
                    commit.summary.clone(),
                    format!(
                        "{} · {} · {}",
                        commit.short_id(),
                        commit.author,
                        git_time(commit.timestamp)
                    ),
                    state,
                    Some(index),
                    cx,
                ));
            }
            if self.git_history.is_empty() {
                history = history.child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child("No commits touch this note yet"),
                );
            }
        } else {
            history = history.child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(
                        if matches!(self.git_repo, Some(GitRepoView::NotRepository)) {
                            "Initialize a repository to track this vault"
                        } else {
                            "Open a note to see its version history"
                        },
                    ),
            );
        }
        let mut actions = div()
            .flex()
            .flex_row()
            .justify_end()
            .flex_shrink_0()
            .gap(px(8.0));
        if self.git_history_selection.is_some() && has_history {
            actions = actions.child(self.styled_button(
                "git-restore",
                "Restore this version",
                ButtonTone::Primary,
                cx.listener(|this, _event, _window, cx| this.restore_git_version(cx)),
            ));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.outline)
                            .child("Version history"),
                    )
                    .child(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(note_label),
                    ),
            )
            .child(history)
            .child(self.render_git_diff_panel())
            .child(actions)
            .into_any_element()
    }

    fn render_git_history_row(
        &self,
        id: String,
        title: String,
        detail: String,
        state: GitHistoryRowState,
        selection: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let selected = state.is_selected();
        div()
            .id(SharedString::from(id))
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(if selected {
                theme.secondary_container
            } else {
                theme.panel_alt
            })
            .cursor_pointer()
            .when(!selected, |row| row.hover(|style| style.bg(theme.hover)))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.select_git_history(selection, cx);
            }))
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALLER))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.outline)
                    .child(detail),
            )
            .into_any_element()
    }

    fn render_git_diff_panel(&self) -> AnyElement {
        let theme = self.theme;
        let some_note = self.git_note.is_some();
        let Some(diff) = self.git_diff.as_ref() else {
            return div()
                .id("git-diff")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .p(px(10.0))
                .rounded(px(RADIUS_M))
                .bg(theme.surface_lowest)
                .border_1()
                .border_color(theme.border)
                .text_size(px(FONT_UI_SMALLER))
                .text_color(theme.muted)
                .child(if some_note {
                    "Select a version to view its diff"
                } else {
                    "No note history to show"
                })
                .into_any_element();
        };
        let mut body = div()
            .id("git-diff-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .overflow_x_scroll()
            .font_family(crate::fonts::mono());
        if diff.is_binary {
            body = body.child(
                div()
                    .p(px(8.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Binary file changed"),
            );
        } else if diff.hunks.is_empty() {
            body = body.child(
                div()
                    .p(px(8.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("No changes to show"),
            );
        } else {
            for hunk in &diff.hunks {
                body = body.child(
                    div()
                        .px(px(8.0))
                        .py(px(2.0))
                        .bg(theme.surface_highest)
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.primary)
                        .child(hunk.header()),
                );
                for line in &hunk.lines {
                    let (background, foreground, marker) = match line.kind {
                        DiffLineKind::Added => (
                            theme.success.opacity(0.12),
                            theme.success,
                            line.kind.marker(),
                        ),
                        DiffLineKind::Removed => {
                            (theme.danger.opacity(0.12), theme.danger, line.kind.marker())
                        }
                        DiffLineKind::Context => {
                            (theme.surface_lowest, theme.muted, line.kind.marker())
                        }
                    };
                    body = body.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .bg(background)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(foreground)
                            .child(
                                div()
                                    .w(px(34.0))
                                    .flex_shrink_0()
                                    .pr(px(6.0))
                                    .text_right()
                                    .text_color(theme.outline)
                                    .child(
                                        line.old_line
                                            .map_or_else(String::new, |number| number.to_string()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(34.0))
                                    .flex_shrink_0()
                                    .pr(px(6.0))
                                    .text_right()
                                    .text_color(theme.outline)
                                    .child(
                                        line.new_line
                                            .map_or_else(String::new, |number| number.to_string()),
                                    ),
                            )
                            .child(div().w(px(14.0)).flex_shrink_0().child(marker.to_string()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .whitespace_nowrap()
                                    .child(line.text.clone()),
                            ),
                    );
                }
            }
        }
        let old_label = if diff.old_path.is_some() {
            format!(
                "{} (renamed from {})",
                diff.path,
                diff.old_path.as_deref().unwrap_or_default()
            )
        } else {
            diff.path.clone()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(old_label),
                    )
                    .child(
                        div().flex_shrink_0().text_size(px(FONT_UI_SMALLER)).child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_color(theme.success)
                                        .child(format!("+{}", diff.additions)),
                                )
                                .child(
                                    div()
                                        .text_color(theme.danger)
                                        .child(format!("-{}", diff.deletions)),
                                ),
                        ),
                    ),
            )
            .child(
                div()
                    .id("git-diff")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .rounded(px(RADIUS_M))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(body),
            )
            .into_any_element()
    }
}

fn git_change_color(theme: &Theme, kind: GitChangeKind) -> gpui::Hsla {
    match kind {
        GitChangeKind::Added => theme.success,
        GitChangeKind::Modified => theme.warning,
        GitChangeKind::Deleted | GitChangeKind::Conflicted => theme.danger,
        GitChangeKind::Renamed => theme.primary,
        GitChangeKind::Untracked => theme.info,
    }
}
