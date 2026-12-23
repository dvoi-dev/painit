use std::path::Path;

use painit_core::{
    CaseSensitivity, Document, Note, NoteContent, NoteId, NotePath, replace_literal,
};

use super::{Draft, Session, SessionError};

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

/// How much a vault-wide find and replace would change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VaultReplaceScope {
    /// Number of notes with at least one occurrence.
    pub files: usize,
    /// Total occurrences across all notes.
    pub occurrences: usize,
}

impl Session {
    /// Counts what [`Self::replace_in_vault`] would replace, writing nothing.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open.
    pub fn count_in_vault(
        &self,
        needle: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<VaultReplaceScope, SessionError> {
        let root = self.vault_root().ok_or(SessionError::NoVault)?;
        let mut scope = VaultReplaceScope::default();
        for (note, path) in self.indexed_notes() {
            // A note that cannot be read is reported by the replacement itself.
            let Ok(content) = self.replaceable_text(root, &note, &path) else {
                continue;
            };
            let (_, count) = replace_literal(content.as_str(), needle, "", case_sensitivity);
            if count > 0 {
                scope.files = scope.files.saturating_add(1);
                scope.occurrences = scope.occurrences.saturating_add(count);
            }
        }
        Ok(scope)
    }

    /// Replaces every literal occurrence of `needle` across the vault.
    ///
    /// Open drafts are searched and written too, so unsaved edits are not lost.
    /// Local history keeps each note's previous text, and a draft whose file
    /// changed on disk in the meantime is left alone. Each rewritten note is
    /// re-indexed, and its open tabs become clean. Notes that could not be
    /// rewritten are listed in [`VaultReplaceReport::failures`] and do not
    /// abort the pass.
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
            .vault_root()
            .ok_or(SessionError::NoVault)?
            .to_path_buf();

        let mut report = VaultReplaceReport::default();
        for (note, path) in self.indexed_notes() {
            let outcome = self
                .replaceable_text(&root, &note, &path)
                .and_then(|content| {
                    let (updated, count) =
                        replace_literal(content.as_str(), needle, replacement, case_sensitivity);
                    if count > 0 {
                        self.snapshot_text(&path, content.as_str())?;
                        self.write_replaced(&root, &note, &path, NoteContent::new(updated))?;
                    }
                    Ok(count)
                });
            match outcome {
                Ok(0) => {}
                Ok(count) => {
                    report.files_changed = report.files_changed.saturating_add(1);
                    report.replacements = report.replacements.saturating_add(count);
                    report.changed.push(note);
                }
                Err(error) => report.failures.push(format!("{}: {error}", path.as_str())),
            }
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

    fn indexed_notes(&self) -> Vec<(NoteId, NotePath)> {
        self.index().map_or_else(Vec::new, |index| {
            index
                .notes()
                .filter(|indexed| !self.is_excluded(indexed.path().as_str()))
                .map(|indexed| (indexed.id().clone(), indexed.path().clone()))
                .collect()
        })
    }

    /// The text a replacement works on: unsaved edits when there are any, and
    /// otherwise the file as it is on disk right now.
    fn replaceable_text(
        &self,
        root: &Path,
        note: &NoteId,
        path: &NotePath,
    ) -> Result<NoteContent, SessionError> {
        let on_disk = self
            .backend
            .read_note(root, path)
            .map_err(SessionError::Backend)?;
        let draft = self
            .vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .filter(|draft| draft.is_modified());
        let Some(draft) = draft else {
            return Ok(on_disk);
        };
        if draft.digest != on_disk.digest() {
            return Err(SessionError::InvalidRequest(
                "it has unsaved edits and also changed on disk".to_owned(),
            ));
        }
        Ok(Draft::file_contents(draft))
    }

    fn write_replaced(
        &mut self,
        root: &Path,
        note: &NoteId,
        path: &NotePath,
        content: NoteContent,
    ) -> Result<(), SessionError> {
        let digest = self
            .backend
            .write_note(root, path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let value = Note::new(path.clone(), content.clone());
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        context.index.upsert_note(&value, &document)?;
        context.cache_meta.remove(note);
        context.conflicts.acknowledge_save(note, digest);
        if let Some(draft) = context.drafts.get_mut(note) {
            draft.reload(content);
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        Ok(())
    }
}
