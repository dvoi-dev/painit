//! `workspace:export-pdf`: writes the active Markdown note as a PDF beside it,
//! under a free name so no existing file is replaced.

use super::*;

impl WorkspaceView {
    /// Exports the active Markdown note using `app.json`'s `pdfExportSettings`.
    pub(super) fn export_active_pdf(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let Some(note) = self.session.active_note().cloned() else {
            self.status = "Open a Markdown note to export it to PDF".to_owned();
            cx.notify();
            return;
        };
        if self.canvas_views.contains_key(&note)
            || self.bases_views.contains_key(&note)
            || self.pdf_views.contains_key(&note)
        {
            self.status = "Only Markdown notes can be exported to PDF".to_owned();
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
        let settings = self
            .session
            .vault_settings()
            .and_then(|settings| settings.app.pdf_export_settings.clone());
        let stem = note_path
            .strip_suffix(".md")
            .unwrap_or(&note_path)
            .to_owned();
        self.status = format!("Exporting {stem}.pdf…");
        let task = cx.background_spawn(async move {
            painit_core::export_note_pdf_with_report(&title, &content, settings.as_ref())
        });
        cx.spawn(async move |this, cx| {
            let export = task.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_pdf_export(&root, &stem, &export, cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_pdf_export(
        &mut self,
        root: &std::path::Path,
        stem: &str,
        export: &painit_core::PdfExport,
        cx: &mut Context<Self>,
    ) {
        if self.session.vault_root() != Some(root) {
            "Could not export PDF: the vault changed".clone_into(&mut self.status);
            cx.notify();
            return;
        }
        let target = painit_core::paste::unique_name(stem, "pdf", |candidate| {
            self.vault_path_is_taken(candidate)
        });
        match self.session.create_vault_file(&target, &export.bytes) {
            Ok(()) => {
                self.refresh_embed_sources(cx);
                self.sidebar_cache.file_tree.key = None;
                self.status = exported_status(&target, export);
            }
            Err(error) => self.status = format!("Could not export PDF: {error}"),
        }
        cx.notify();
    }
}

/// The export's status line, naming characters the PDF could not hold.
fn exported_status(target: &str, export: &painit_core::PdfExport) -> String {
    if export.lost_characters.is_empty() {
        return format!("Exported {target}");
    }
    let shown: String = export.lost_characters.iter().take(10).collect();
    format!(
        "Exported {target}, but {} characters have no font and appear as \"?\": {shown}",
        export.lost_characters.len()
    )
}
