use painit_core::{
    CaseSensitivity, Document, Note, NoteContent, NoteId, NotePath, replace_literal,
};

use super::{Session, SessionError};

/// Outcome of a vault-wide find and replace pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultReplaceReport {
    /// Number of notes whose content changed and was written.
    pub files_changed: usize,
    /// Total occurrences replaced across all notes.
    pub replacements: usize,
    /// Notes that were rewritten.
    pub changed: Vec<NoteId>,
    /// Notes that could not be read or written, with the error text.
    pub failures: Vec<String>,
}

impl Session {
    /// Replaces every literal occurrence of `needle` across the vault.
    ///
    /// Open drafts are searched and written too, so unsaved edits are not lost.
    /// Each rewritten note is written through the backend and re-indexed, and
    /// its open tabs become clean. Notes that fail to read or write are listed
    /// in [`VaultReplaceReport::failures`] and do not abort the pass.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open. An empty needle
    /// is a no-op that returns an empty report.
    pub fn replace_in_vault(
        &mut self,
        needle: &str,
        replacement: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<VaultReplaceReport, SessionError> {
        if needle.is_empty() {
            return Ok(VaultReplaceReport::default());
        }
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();

        let mut report = VaultReplaceReport::default();
        let mut candidates: Vec<(NoteId, NotePath, String, usize)> = Vec::new();
        {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            for indexed in context.index.notes() {
                let note = indexed.id().clone();
                let path = indexed.path().clone();
                let content = if let Some(draft) = context.drafts.get(&note) {
                    draft.content.clone()
                } else {
                    match self.backend.read_note(&root, &path) {
                        Ok(content) => content.into_string(),
                        Err(error) => {
                            report.failures.push(format!("{}: {error}", path.as_str()));
                            continue;
                        }
                    }
                };
                let (updated, count) =
                    replace_literal(&content, needle, replacement, case_sensitivity);
                if count > 0 {
                    candidates.push((note, path, updated, count));
                }
            }
        }

        for (note, path, updated, count) in candidates {
            let content = NoteContent::new(updated);
            let digest = match self.backend.write_note(&root, &path, &content) {
                Ok(digest) => digest,
                Err(error) => {
                    report.failures.push(format!("{}: {error}", path.as_str()));
                    continue;
                }
            };
            let document = Document::parse(content.as_str(), path.title());
            let note_value = Note::new(path.clone(), content.clone());
            let Some(context) = self.vault.as_mut() else {
                return Err(SessionError::NoVault);
            };
            if let Err(error) = context.index.upsert_note(&note_value, &document) {
                report.failures.push(format!("{}: {error}", path.as_str()));
                continue;
            }
            context.cache_meta.remove(&note);
            context.conflicts.acknowledge_save(&note, digest);
            if let Some(draft) = context.drafts.get_mut(&note) {
                draft.reload(content.clone());
            }
            self.retitle_tabs(&note, &document.title);
            self.mark_tabs_clean(&note);
            report.files_changed = report.files_changed.saturating_add(1);
            report.replacements = report.replacements.saturating_add(count);
            report.changed.push(note);
        }

        self.status = if report.files_changed == 0 {
            "No occurrences replaced".to_owned()
        } else {
            format!(
                "Replaced {} occurrence(s) in {} note(s)",
                report.replacements, report.files_changed
            )
        };
        Ok(report)
    }
}
