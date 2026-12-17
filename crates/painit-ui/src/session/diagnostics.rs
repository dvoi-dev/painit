use super::{
    BTreeMap, Document, Note, NoteContent, NoteId, Path, SessionError, UiBackend, VaultIndex,
};

/// Runs the vault health check against the files on disk.
///
/// The scan reads every note source so frontmatter can be validated, rebuilds a
/// temporary index for accurate link resolution, reads small `.canvas` and
/// `.base` text attachments so references from them count as usage, and
/// delegates the analysis to [`painit_core::diagnose_vault_with_attachments`].
/// Call it from a background worker, never from a render callback.
///
/// # Errors
///
/// Returns [`SessionError::Backend`] or [`SessionError::Index`] when the vault
/// cannot be scanned or indexed.
pub fn compute_vault_diagnostics(
    backend: &dyn UiBackend,
    root: &Path,
) -> Result<painit_core::VaultHealth, SessionError> {
    let scan = backend.scan_vault_entries(root)?;
    let mut index = VaultIndex::new();
    let mut contents = BTreeMap::new();
    for path in scan.notes {
        let content: NoteContent = backend.read_note(root, &path)?;
        let note = Note::new(path.clone(), content.clone());
        let document = Document::parse(content.as_str(), path.title());
        let id: NoteId = note.id().clone();
        index.upsert_note(&note, &document)?;
        contents.insert(id, content.into_string());
    }
    let mut attachment_contents = BTreeMap::new();
    for attachment in &scan.attachments {
        let lower = attachment.to_ascii_lowercase();
        if lower.ends_with(".canvas") || lower.ends_with(".base") {
            if let Some(text) = backend.read_attachment_text(root, attachment)? {
                attachment_contents.insert(attachment.clone(), text);
            }
        }
        let _inserted = index.insert_attachment(attachment);
    }
    Ok(painit_core::diagnose_vault_with_attachments(
        &index,
        &contents,
        &attachment_contents,
    ))
}
