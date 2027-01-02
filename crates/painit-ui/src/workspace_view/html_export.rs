//! `painit:export-html`: writes the active Markdown note as a standalone HTML
//! document beside it, under a free name so no existing file is replaced.

use gpui::Context;
use painit_core::strip_markdown_extension;

use super::WorkspaceView;
use crate::html_export::export_note_html;

impl WorkspaceView {
    /// Exports the active Markdown note as a standalone HTML file beside it,
    /// picking a free name so an existing file is never replaced.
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
        let Some(note_path) = self
            .session
            .vault_root()
            .and_then(|_| self.session.note_path(&note))
            .map(|path| path.as_str().to_owned())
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
        let stem = strip_markdown_extension(&note_path);
        let target = painit_core::paste::unique_name(stem, "html", |candidate| {
            self.vault_path_is_taken(candidate)
        });
        let html = export_note_html(&title, &content);
        self.status = format!("Exporting {target}…");
        match self.session.create_vault_file(&target, html.as_bytes()) {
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
