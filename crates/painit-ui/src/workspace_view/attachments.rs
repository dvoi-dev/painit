//! Paste and drop of images and attachments into the active note.
//!
//! GPUI delivers the clipboard payload and the dropped paths; this module asks
//! the session to write them under the configured attachment folder, registers
//! them in the index, and inserts the resulting embeds at the editor's cursor.

use std::io::Cursor;
use std::path::PathBuf;

use painit_core::attachments::{
    AttachmentLinks, extension_for_content_type, external_attachments,
    rewrite_external_attachments, url_stem_extension,
};
use painit_core::paste::{self, Civil, Incoming};

use crate::backend::DownloadedFile;
use crate::workspace_window::PopoutSaveOutcome;

use super::*;

impl WorkspaceView {
    /// Handles files dropped onto the workspace from a file manager.
    pub(super) fn on_external_paths_drop(
        &mut self,
        paths: &gpui::ExternalPaths,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.vault().is_none()
            || !matches!(self.overlay, Overlay::None)
            || self.conflict.is_some()
        {
            return;
        }
        let paths: Vec<PathBuf> = paths.paths().to_vec();
        self.import_attachment_files(&paths, cx);
    }

    /// Handles an image copied to the system clipboard.
    pub(super) fn on_pasted_image(
        &mut self,
        extension: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.attachable_note() else {
            self.status = "Open a note to paste an image into".to_owned();
            cx.notify();
            return;
        };
        match self.save_pasted_image(&note, extension, bytes, cx) {
            Ok(path) => {
                if self.insert_attachments(&note, std::slice::from_ref(&path), cx) {
                    self.status = format!("Attached {path}");
                }
            }
            Err(error) => self.status = format!("Could not attach the image: {error}"),
        }
        cx.notify();
    }

    /// Handles local files copied in a file manager.
    pub(super) fn on_pasted_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.import_attachment_files(paths, cx);
    }

    fn import_attachment_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let Some(note) = self.attachable_note() else {
            self.status = "Open a note to attach files to".to_owned();
            cx.notify();
            return;
        };
        let SavedAttachments { saved, failures } = self.save_attachment_files(&note, paths, cx);
        if !saved.is_empty() && self.insert_attachments(&note, &saved, cx) {
            self.status = saved_status(&saved);
        }
        if let Some(first) = failures.first() {
            self.status = if saved.is_empty() {
                format!("Could not attach: {first}")
            } else {
                format!("{} · {first}", self.status)
            };
        }
        cx.notify();
    }

    /// Saves a clipboard image for `note`, refreshes embed sources, and
    /// returns the attachment path.
    fn save_pasted_image(
        &mut self,
        note: &NoteId,
        extension: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let png = png_bytes(extension, bytes)?;
        let (stem, ext) = paste::saved_name(Incoming::ClipboardImage, civil_now());
        let path = self
            .session
            .save_attachment_bytes(note, &stem, &ext, &png)
            .map_err(|error| error.to_string())?;
        self.refresh_embed_sources(cx);
        Ok(path)
    }

    /// Saves dropped or copied files for `note`, refreshing embed sources when
    /// at least one file was written.
    fn save_attachment_files(
        &mut self,
        note: &NoteId,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> SavedAttachments {
        let mut saved = Vec::new();
        let mut failures = Vec::new();
        for source in paths {
            let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
                failures.push("a dropped file has no readable name".to_owned());
                continue;
            };
            let (stem, extension) = paste::saved_name(Incoming::File(name), civil_now());
            match self
                .session
                .save_attachment_file(note, source, &stem, &extension)
            {
                Ok(path) => saved.push(path),
                Err(error) => failures.push(format!("{}: {error}", source.display())),
            }
        }
        if !saved.is_empty() {
            self.refresh_embed_sources(cx);
        }
        SavedAttachments { saved, failures }
    }

    /// Saves a clipboard image from a secondary window and returns the embed to insert
    /// there.
    pub(crate) fn paste_image_embed(
        &mut self,
        note: &NoteId,
        extension: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let path = self.save_pasted_image(note, extension, bytes, cx)?;
        self.status = format!("Attached {path}");
        cx.notify();
        Ok(self.embeds_for(note, std::slice::from_ref(&path)))
    }

    /// Saves dropped or copied files from a secondary window and returns the embeds to
    /// insert there.
    pub(crate) fn paste_files_embed(
        &mut self,
        note: &NoteId,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        if paths.is_empty() {
            return Err("No files to attach".to_owned());
        }
        let SavedAttachments { saved, failures } = self.save_attachment_files(note, paths, cx);
        if saved.is_empty() {
            let message = failures
                .first()
                .cloned()
                .unwrap_or_else(|| "No files to attach".to_owned());
            self.status = format!("Could not attach: {message}");
            cx.notify();
            return Err(message);
        }
        self.status = saved_status(&saved);
        let embeds = self.embeds_for(note, &saved);
        if let Some(first) = failures.first() {
            self.status = format!("{} · {first}", self.status);
        }
        cx.notify();
        Ok(embeds)
    }

    /// Returns the active Markdown note that can receive an editor insertion.
    pub(super) fn attachable_note(&self) -> Option<NoteId> {
        let note = self.session.active_note().cloned()?;
        if external_kind(std::path::Path::new(note.as_str())).is_some() {
            return None;
        }
        (self.loaded_note.as_ref() == Some(&note)).then_some(note)
    }

    /// Inserts a PDF quote with its link into the active Markdown note, or
    /// opens the last Markdown note and appends it there.
    pub(super) fn insert_pdf_quote(&mut self, text: String, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        if let Some(note) = self.attachable_note() {
            if self.insert_quote(&note, &text, false, cx) {
                self.report_quote_inserted(&note, cx);
            }
            cx.notify();
            return;
        }
        let target = self.last_markdown_note.clone().filter(|note| {
            self.session
                .index()
                .is_some_and(|index| index.contains(note))
        });
        let Some(target) = target else {
            self.status = "Open a note to insert the quote".to_owned();
            cx.notify();
            return;
        };
        self.reveal_note_for_quote(target.clone(), cx);
        if self.insert_quote(&target, &text, true, cx) {
            self.report_quote_inserted(&target, cx);
        }
        cx.notify();
    }

    fn report_quote_inserted(&mut self, note: &NoteId, cx: &mut Context<Self>) {
        let title = self
            .session
            .note_title(note)
            .unwrap_or(note.as_str())
            .to_owned();
        let status = format!("Inserted quote into {title}");
        self.status = status.clone();
        // The editor's deferred change event sets the status to "Unsaved
        // changes"; restore the quote result after it runs.
        let workspace = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = workspace.update(cx, |this, cx| {
                this.status = status;
                cx.notify();
            });
        });
    }

    /// Opens `note` in the focused pane and focuses the editor.
    fn reveal_note_for_quote(&mut self, note: NoteId, cx: &mut Context<Self>) {
        self.commit_active_preedit(cx);
        match self.session.open_note(note.clone()) {
            Ok(tab) => {
                self.apply_default_view(tab);
                self.file_selection = Some(note);
                self.overlay = Overlay::None;
                self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                self.pending_focus = Some(FocusTarget::Editor);
                self.status = self.session.status().to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    /// Inserts `text` into the loaded note at the caret, or appends it after
    /// a blank line when `append` is set.
    fn insert_quote(
        &mut self,
        note: &NoteId,
        text: &str,
        append: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loaded_note.as_ref() != Some(note) {
            return false;
        }
        self.commit_active_preedit(cx);
        let mut insert = text.to_owned();
        if append {
            let content = self.editor.read(cx).content().to_owned();
            let end = content.len();
            if !content.is_empty() {
                if content.ends_with('\n') {
                    insert.insert(0, '\n');
                } else {
                    insert.insert_str(0, "\n\n");
                }
            }
            insert.push('\n');
            self.editor
                .update(cx, |editor, cx| editor.set_selection(end, end, cx));
        }
        self.editor
            .update(cx, |editor, cx| editor.insert_text(&insert, cx));
        self.pending_focus = Some(FocusTarget::Editor);
        true
    }

    /// Inserts embeds for `attachments` at the editor's cursor and returns
    /// whether anything was inserted.
    pub(super) fn insert_attachments(
        &mut self,
        note: &NoteId,
        attachments: &[String],
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loaded_note.as_ref() != Some(note) {
            return false;
        }
        let text = self.embeds_for(note, attachments);
        if text.is_empty() {
            return false;
        }
        self.commit_active_preedit(cx);
        self.editor
            .update(cx, |editor, cx| editor.insert_text(&text, cx));
        self.pending_focus = Some(FocusTarget::Editor);
        true
    }

    fn embeds_for(&self, note: &NoteId, attachments: &[String]) -> String {
        let embeds: Vec<String> = attachments
            .iter()
            .map(|path| self.session.attachment_embed(note, path))
            .collect();
        paste::joined_embeds(&embeds)
    }

    /// Downloads every remote image and attachment linked from the active
    /// note, saves it in the vault, and rewrites the links to local files.
    pub(super) fn download_attachments(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "No note is open".to_owned();
            cx.notify();
            return;
        };
        if self.canvas_views.contains_key(&note)
            || self.bases_views.contains_key(&note)
            || self.pdf_views.contains_key(&note)
        {
            self.status = "This view is not Markdown".to_owned();
            cx.notify();
            return;
        }
        self.editor.update(cx, TextArea::commit_preedit);
        let content = self.editor.read(cx).content().to_owned();
        let urls = unique_attachment_urls(&content);
        if urls.is_empty() {
            self.status = "No external attachments in this note".to_owned();
            cx.notify();
            return;
        }
        self.status = format!("Downloading {} attachment(s)…", urls.len());
        let vault_epoch = self.session.cache_key().vault_epoch;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move {
            urls.into_iter()
                .map(|url| {
                    let result = backend.download(&url);
                    (url, result)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_download_attachments(&note, vault_epoch, results, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_download_attachments(
        &mut self,
        note: &NoteId,
        vault_epoch: u64,
        results: Vec<(String, Result<DownloadedFile, BackendError>)>,
        cx: &mut Context<Self>,
    ) {
        if self.session.cache_key().vault_epoch != vault_epoch {
            self.status = "Download cancelled: the vault changed".to_owned();
            cx.notify();
            return;
        }
        let mut links = BTreeMap::new();
        let mut saved = 0_usize;
        let mut failures: Vec<String> = Vec::new();
        for (url, result) in results {
            match result {
                Ok(file) => {
                    let (stem, extension) = attachment_name(&url, file.content_type.as_deref());
                    match self
                        .session
                        .save_attachment_bytes(note, &stem, &extension, &file.bytes)
                    {
                        Ok(path) => {
                            links.insert(
                                url,
                                AttachmentLinks {
                                    embed: self.session.attachment_embed(note, &path),
                                    link: self.session.attachment_link(note, &path),
                                },
                            );
                            saved = saved.saturating_add(1);
                        }
                        Err(error) => failures.push(format!("{url}: {error}")),
                    }
                }
                Err(error) => failures.push(format!("{url}: {error}")),
            }
        }
        if saved > 0 {
            self.refresh_embed_sources(cx);
        }
        let mut rewrote = false;
        let mut rewrite_failure: Option<String> = None;
        if !links.is_empty() {
            if self.session.active_note() == Some(note) && self.loaded_note.as_ref() == Some(note) {
                let content = self.editor.read(cx).content().to_owned();
                let updated = rewrite_external_attachments(&content, &links);
                if updated != content {
                    let cursor = self.editor.read(cx).cursor_offset().min(updated.len());
                    self.editor.update(cx, |editor, cx| {
                        editor.set_content(updated, cx);
                        editor.set_selection(cursor, cursor, cx);
                    });
                    self.sync_active_editor_draft(cx);
                    self.pending_focus = Some(FocusTarget::Editor);
                    rewrote = true;
                }
            } else {
                self.session.ensure_draft(note);
                let content = self
                    .session
                    .note_content(note)
                    .or_else(|| self.session.saved_content(note))
                    .map(ToOwned::to_owned);
                if let Some(content) = content {
                    let updated = rewrite_external_attachments(&content, &links);
                    if updated != content {
                        let _modified = self.session.set_note_content(note, updated);
                        match self.popout_save(note, cx) {
                            PopoutSaveOutcome::Saved => rewrote = true,
                            PopoutSaveOutcome::Conflict(message)
                            | PopoutSaveOutcome::Error(message) => {
                                rewrite_failure = Some(message);
                            }
                        }
                        self.preview_cache.remove(note);
                        self.sync_workspace_windows_from_session(cx);
                    }
                }
            }
        }
        let mut status = download_status(saved, failures.first().map(String::as_str));
        if let Some(message) = rewrite_failure {
            status = format!("{status} · {message}");
        }
        self.status = status.clone();
        if rewrote {
            // The editor's deferred change event sets the status to
            // "Unsaved changes"; restore the download result after it runs.
            let workspace = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = workspace.update(cx, |this, cx| {
                    this.status = status;
                    cx.notify();
                });
            });
        }
        cx.notify();
    }
}

fn unique_attachment_urls(source: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    external_attachments(source)
        .into_iter()
        .map(|attachment| attachment.url)
        .filter(|url| seen.insert(url.clone()))
        .collect()
}

fn attachment_name(url: &str, content_type: Option<&str>) -> (String, String) {
    if let Some((stem, extension)) = url_stem_extension(url) {
        return (stem, extension);
    }
    let extension = content_type
        .and_then(extension_for_content_type)
        .unwrap_or("bin")
        .to_owned();
    ("attachment".to_owned(), extension)
}

fn download_status(saved: usize, failure: Option<&str>) -> String {
    let saved_label = if saved == 1 {
        "Downloaded 1 attachment".to_owned()
    } else {
        format!("Downloaded {saved} attachments")
    };
    match (saved, failure) {
        (0, Some(error)) => format!("Could not download attachments: {error}"),
        (0, None) => "No attachments downloaded".to_owned(),
        (_, None) => saved_label,
        (_, Some(error)) => format!("{saved_label} · {error}"),
    }
}

struct SavedAttachments {
    saved: Vec<String>,
    failures: Vec<String>,
}

fn saved_status(saved: &[String]) -> String {
    if saved.len() == 1 {
        format!(
            "Attached {}",
            saved.first().map(String::as_str).unwrap_or_default()
        )
    } else {
        format!("Attached {} files", saved.len())
    }
}

fn civil_now() -> Civil {
    let at = local_now();
    Civil {
        year: i32::from(at.year()),
        month: u32::try_from(at.month()).unwrap_or(1),
        day: u32::try_from(at.day()).unwrap_or(1),
        hour: u32::try_from(at.hour()).unwrap_or(0),
        minute: u32::try_from(at.minute()).unwrap_or(0),
        second: u32::try_from(at.second()).unwrap_or(0),
    }
}

/// Returns the file stem an audio recording is saved under.
pub(super) fn recording_stem() -> String {
    let at = civil_now();
    format!(
        "Recording {:04}-{:02}-{:02} {:02}.{:02}.{:02}",
        at.year, at.month, at.day, at.hour, at.minute, at.second
    )
}

/// Returns PNG bytes for a clipboard image, re-encoding other formats because
/// a pasted image is always saved as `.png`.
fn png_bytes(extension: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    if extension.eq_ignore_ascii_case("png") {
        return Ok(bytes.to_vec());
    }
    let decoded = image::load_from_memory(bytes)
        .map_err(|error| format!("unsupported image data: {error}"))?;
    let mut encoded = Cursor::new(Vec::new());
    decoded
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|error| format!("could not encode PNG: {error}"))?;
    Ok(encoded.into_inner())
}
