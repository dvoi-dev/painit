use super::*;
use painit_core::DiagnosticKind;
use std::path::Path;

impl WorkspaceView {
    pub(super) fn refresh_recent_vaults(&mut self) {
        let current = self
            .session
            .vault_root()
            .and_then(|root| std::fs::canonicalize(root).ok());
        self.recent_vaults = self
            .backend
            .recent_vaults()
            .into_iter()
            .filter(|path| current.as_deref() != Some(path.as_path()))
            .collect();
    }

    #[allow(
        clippy::unused_self,
        reason = "GPUI click listeners receive the view as `self`; the picker outcome is applied asynchronously"
    )]
    pub(super) fn browse_vault_clicked(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open vault folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(error)) => {
                    let _ = this.update_in(cx, |this, _window, cx| {
                        this.status = format!("Native folder picker unavailable: {error}");
                        cx.notify();
                    });
                    return;
                }
            };
            let Some(path) = picked else {
                return;
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                this.begin_open_vault(path, cx);
            });
        })
        .detach();
    }

    pub(super) fn open_diagnostics(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            self.status = "Open a vault to run diagnostics".to_owned();
            cx.notify();
            return;
        };
        self.overlay = Overlay::Diagnostics;
        self.diagnostics = None;
        self.diagnostics_loading = true;
        self.pending_focus = Some(FocusTarget::Workspace);
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move {
            crate::session::compute_vault_diagnostics(backend.as_ref(), &root)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                this.diagnostics_loading = false;
                match result {
                    Ok(health) => this.diagnostics = Some(health),
                    Err(error) => {
                        this.status = format!("Diagnostics failed: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn vault_diagnostics_action(
        &mut self,
        _: &VaultDiagnostics,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_diagnostics(cx);
    }

    pub(super) fn encrypt_current_note(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a note to encrypt".to_owned();
            cx.notify();
            return;
        };
        let Some(path) = self
            .session
            .note_path(&note)
            .map(|path| path.as_str().to_owned())
        else {
            self.status = "The active note is not indexed".to_owned();
            cx.notify();
            return;
        };
        if self.session.is_dirty(&note) {
            self.save_active(cx);
            if self.conflict.is_some() || self.session.is_dirty(&note) {
                self.status = "Save the note before encrypting it".to_owned();
                cx.notify();
                return;
            }
        }
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            return;
        };
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        self.status = format!("Encrypting {path}…");
        let task = cx.background_spawn(async move { backend.encrypt_note(&root, &path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                match result {
                    Ok(locked) => {
                        this.status = format!("Encrypted {locked}");
                        this.request_resync(cx);
                    }
                    Err(error) => {
                        this.status = format!("Could not encrypt note: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn encrypt_current_note_action(
        &mut self,
        _: &EncryptCurrentNote,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.encrypt_current_note(cx);
    }

    pub(super) fn open_encrypt_folder_dialog(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.vault_root().is_none() {
            self.status = "Open a vault to encrypt a folder".to_owned();
            cx.notify();
            return;
        }
        self.open_dialog(DialogMode::EncryptFolder, cx);
    }

    pub(super) fn encrypt_folder_action(
        &mut self,
        _: &EncryptFolder,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_encrypt_folder_dialog(cx);
    }

    pub(super) fn start_encrypt_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        if self.has_unsaved_changes() {
            self.status = "Save or close unsaved notes before encrypting a folder".to_owned();
            cx.notify();
            return;
        }
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            self.status = "Open a vault to encrypt a folder".to_owned();
            cx.notify();
            return;
        };
        let folder = folder.trim().trim_matches('/').replace('\\', "/");
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        self.status = if folder.is_empty() {
            "Encrypting every note in the vault…".to_owned()
        } else {
            format!("Encrypting {folder}…")
        };
        let task_folder = folder.clone();
        let task = cx.background_spawn(async move { backend.encrypt_folder(&root, &task_folder) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                match result {
                    Ok(locked) => {
                        let count = locked.len();
                        let noun = if count == 1 { "note" } else { "notes" };
                        this.status = format!("Encrypted {count} {noun}");
                        if count > 0 {
                            this.request_resync(cx);
                        }
                    }
                    Err(error) => {
                        this.status = format!("Could not encrypt folder: {error}");
                        this.refresh_encrypted_files(cx);
                        this.request_resync(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn open_encrypted_files(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if self.session.vault_root().is_none() {
            self.status = "Open a vault to see encrypted files".to_owned();
            cx.notify();
            return;
        }
        self.overlay = Overlay::EncryptedFiles;
        self.encrypted_files.clear();
        self.encrypted_loading = true;
        self.pending_focus = Some(FocusTarget::Workspace);
        self.refresh_encrypted_files(cx);
    }

    pub(super) fn show_encrypted_files_action(
        &mut self,
        _: &ShowEncryptedFiles,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_encrypted_files(cx);
    }

    pub(super) fn refresh_encrypted_files(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            return;
        };
        self.encrypted_loading = true;
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { backend.list_encrypted_notes(&root) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                this.encrypted_loading = false;
                match result {
                    Ok(files) => this.encrypted_files = files,
                    Err(error) => this.status = format!("Could not list encrypted notes: {error}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn decrypt_encrypted_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            return;
        };
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        self.status = format!("Decrypting {path}…");
        let task = cx.background_spawn(async move { backend.decrypt_note(&root, &path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                match result {
                    Ok(restored) => {
                        this.status = format!("Decrypted {restored}");
                        if !restored.starts_with(".trash/") {
                            this.pending_note = Some(restored);
                        }
                        this.refresh_encrypted_files(cx);
                        this.request_resync(cx);
                    }
                    Err(error) => {
                        this.status = format!("Could not decrypt note: {error}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn decrypt_all_encrypted(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            return;
        };
        let epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        self.status = "Decrypting encrypted notes…".to_owned();
        let task = cx.background_spawn(async move { backend.decrypt_folder(&root, "") });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != epoch {
                    return;
                }
                match result {
                    Ok(restored) => {
                        let count = restored.len();
                        let noun = if count == 1 { "note" } else { "notes" };
                        this.status = format!("Decrypted {count} {noun}");
                        this.refresh_encrypted_files(cx);
                        if count > 0 {
                            this.request_resync(cx);
                        }
                    }
                    Err(error) => {
                        this.status = format!("Could not decrypt notes: {error}");
                        this.refresh_encrypted_files(cx);
                        this.request_resync(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_diagnostics(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(8.0));
        if self.diagnostics_loading {
            body = body.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("Scanning vault…"),
            );
        } else if let Some(health) = &self.diagnostics {
            let summary: Vec<String> = DiagnosticKind::ALL
                .iter()
                .map(|kind| format!("{}: {}", kind.label(), health.count(*kind)))
                .collect();
            body = body.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(summary.join(" · ")),
            );
            if health.is_clean() {
                body = body.child(
                    div()
                        .py(px(12.0))
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.success)
                        .child("No issues found. The vault looks healthy."),
                );
            } else {
                let mut list = div()
                    .id("diagnostics-list")
                    .w_full()
                    .min_w(px(0.0))
                    .max_h(px(400.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0));
                for (index, issue) in health.issues().iter().enumerate() {
                    let kind_color = match issue.kind {
                        DiagnosticKind::BrokenLink | DiagnosticKind::InvalidFrontmatter => {
                            theme.danger
                        }
                        DiagnosticKind::OrphanNote => theme.warning,
                        DiagnosticKind::UnusedAttachment => theme.info,
                    };
                    let line = issue
                        .line
                        .map_or_else(String::new, |line| format!(" · line {line}"));
                    let mut row = div()
                        .id(SharedString::from(format!("diagnostic-row-{index}")))
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(RADIUS_S))
                        .bg(theme.surface_high)
                        .text_size(px(FONT_UI_SMALLER));
                    if issue.kind != DiagnosticKind::UnusedAttachment {
                        let path = issue.path.clone();
                        row = row
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(cx.listener(move |this, _event, _window, cx| {
                                this.overlay = Overlay::None;
                                this.open_note_at_path(&path, cx);
                            }));
                    }
                    row = row
                        .child(
                            div()
                                .w(px(132.0))
                                .flex_shrink_0()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(kind_color)
                                .child(issue.kind.label()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(theme.foreground)
                                .child(issue.path.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_color(theme.muted)
                                .child(format!("{}{}", issue.message, line)),
                        );
                    list = list.child(row);
                }
                body = body.child(list);
            }
        } else {
            body = body.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No diagnostics were loaded."),
            );
        }
        self.dialog_card("diagnostics-card", "Vault diagnostics", 820.0)
            .gap(px(10.0))
            .max_h(px(600.0))
            .p(px(16.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Vault health"),
                    )
                    .child(self.styled_button(
                        "diagnostics-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Checks broken wikilinks, orphan notes, unused attachments, and invalid frontmatter."),
            )
            .child(body)
            .into_any_element()
    }

    pub(super) fn render_encrypted_files(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut body = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(6.0));
        if self.encrypted_loading {
            body = body.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("Reading encrypted notes…"),
            );
        } else if self.encrypted_files.is_empty() {
            body = body.child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child("No encrypted notes in this vault. Use “Vault: Encrypt current note” or “Vault: Encrypt folder...” to lock notes."),
            );
        } else {
            let encrypted_count = self.encrypted_files.len();
            let mut header = div()
                .w_full()
                .flex()
                .flex_row()
                .justify_between()
                .items_center();
            header = header.child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(format!(
                        "{encrypted_count} encrypted {}",
                        if encrypted_count == 1 {
                            "note"
                        } else {
                            "notes"
                        }
                    )),
            );
            header = header.child(self.styled_button(
                "decrypt-all",
                "Decrypt all",
                ButtonTone::Secondary,
                cx.listener(|this, _event, _window, cx| this.decrypt_all_encrypted(cx)),
            ));
            body = body.child(header);
            let mut list = div()
                .id("encrypted-list")
                .w_full()
                .min_w(px(0.0))
                .max_h(px(400.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.0));
            for (index, path) in self.encrypted_files.iter().enumerate() {
                let decrypt_path = path.clone();
                let row = div()
                    .id(SharedString::from(format!("encrypted-row-{index}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_high)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.foreground)
                            .child(path.clone()),
                    )
                    .child(self.styled_button(
                        SharedString::from(format!("decrypt-{index}")),
                        "Decrypt",
                        ButtonTone::Secondary,
                        cx.listener(move |this, _event, _window, cx| {
                            this.decrypt_encrypted_file(decrypt_path.clone(), cx);
                        }),
                    ));
                list = list.child(row);
            }
            body = body.child(list);
        }
        self.dialog_card("encrypted-card", "Encrypted files", 680.0)
            .gap(px(10.0))
            .max_h(px(580.0))
            .p(px(16.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.divider)
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.foreground)
                            .child("Encrypted files"),
                    )
                    .child(self.styled_button(
                        "encrypted-close",
                        "Close",
                        ButtonTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.overlay = Overlay::None;
                            this.pending_focus = Some(this.note_focus_target());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Locked notes are stored as age ciphertext (<note>.md.age). Keys stay outside the vault in the application configuration directory."),
            )
            .child(body)
            .into_any_element()
    }
}
