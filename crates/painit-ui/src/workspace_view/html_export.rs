//! `painit:export-html`: writes the active Markdown note as a standalone HTML
//! document beside it.

use gpui::Context;
use painit_core::strip_markdown_extension;

use super::WorkspaceView;
use crate::backend::BackendError;
use crate::html_export::export_note_html;

impl WorkspaceView {
    /// Exports the active Markdown note as a standalone HTML file beside it.
    pub(super) fn export_active_html(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a Markdown note to export it to HTML".to_owned();
            cx.notify();
            return;
        };
        if self.canvas_views.contains_key(&note)
            || self.bases_views.contains_key(&note)
            || self.pdf_views.contains_key(&note)
        {
            self.status = "Only Markdown notes can be exported to HTML".to_owned();
            cx.notify();
            return;
        }
        let Some((root, note_path)) = self
            .session
            .vault_root()
            .map(std::path::Path::to_path_buf)
            .zip(
                self.session
                    .note_path(&note)
                    .map(|path| path.as_str().to_owned()),
            )
        else {
            self.status = "No vault is open".to_owned();
            cx.notify();
            return;
        };
        let title = self
            .session
            .note_path(&note)
            .map_or_else(|| note.as_str().to_owned(), |path| path.title().to_owned());
        let content = self
            .session
            .note_content(&note)
            .map(str::to_owned)
            .or_else(|| {
                (self.loaded_note.as_ref() == Some(&note))
                    .then(|| self.editor.read(cx).content().to_owned())
            })
            .unwrap_or_default();
        let target = format!("{}.html", strip_markdown_extension(&note_path));
        let html = export_note_html(&title, &content);
        self.status = format!("Exporting {target}…");
        self.finish_html_export(&root, &target, html.as_bytes(), cx);
    }

    fn finish_html_export(
        &mut self,
        root: &std::path::Path,
        target: &str,
        bytes: &[u8],
        cx: &mut Context<Self>,
    ) {
        let result = if self.vault_path_is_taken(target) {
            self.backend.replace_file(root, target, bytes)
        } else {
            self.session
                .create_vault_file(target, bytes)
                .map_err(|error| BackendError::InvalidRequest {
                    message: error.to_string(),
                })
        };
        match result {
            Ok(()) => {
                self.refresh_embed_sources(cx);
                self.sidebar_cache.file_tree.key = None;
                self.status = format!("Exported {target}");
            }
            Err(error) => self.status = format!("Could not export HTML: {error}"),
        }
        cx.notify();
    }
}
