//! Note writes requested by the local CLI and MCP server.
//!
//! The running window owns the index, drafts, and local history, so an agent
//! write goes through the session instead of touching the vault on its own.
//! Every change to an existing note snapshots the earlier text to local
//! history first. A note with unsaved edits is refused rather than
//! overwritten, and so is one whose file changed on disk since the session
//! cached it.

use super::{Document, Note, NoteContent, NoteId, NotePath, Session, SessionError};

/// What a local CLI or MCP write did to a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentWrite {
    /// Vault-relative path of the note.
    pub path: NotePath,
    /// Whether the note's text changed.
    pub changed: bool,
    /// Whether the earlier text was saved to local history.
    pub snapshot: bool,
    /// Byte length of the resulting text.
    pub bytes: usize,
    /// The note's text after the write.
    pub content: String,
}

impl Session {
    /// Returns the text a local write tool may change, refusing a note with
    /// unsaved edits or a cached copy that changed on disk since the session
    /// read it.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`] for
    /// an unindexed note or one removed from disk,
    /// [`SessionError::InvalidRequest`] when the note has unsaved edits or a
    /// vault-wide replacement is running,
    /// [`SessionError::Conflict`] with
    /// [`painit_core::ConflictError::ExternalModification`] when the file
    /// changed on disk since the session cached it, or
    /// [`SessionError::Backend`] when an unloaded note cannot be read.
    pub fn agent_editable_text(&mut self, note: &NoteId) -> Result<String, SessionError> {
        let path = self
            .note_path(note)
            .cloned()
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        painit_core::validate_visible_note_path(&path)?;
        if self.is_being_replaced(note) {
            return Err(SessionError::InvalidRequest(
                "a vault-wide replacement is running; the note is written when it ends".to_owned(),
            ));
        }
        if self.is_dirty(note) {
            return Err(SessionError::InvalidRequest(format!(
                "note `{}` has unsaved edits; save it before a CLI or MCP write",
                path.as_str()
            )));
        }
        let content = self.ensure_note_loaded_with_error(note)?;
        self.check_unchanged_on_disk(note, &path)?;
        Ok(content.as_str().to_owned())
    }

    /// Checks that a new note can be created at `path`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without a vault,
    /// [`SessionError::InvalidRequest`] while a vault-wide replacement is
    /// running, [`SessionError::NoteExists`] when the path is indexed or
    /// already holds a file, or a path validation error for a hidden or
    /// otherwise invalid path.
    pub fn agent_check_note_absent(&self, path: &NotePath) -> Result<(), SessionError> {
        painit_core::validate_visible_note_path(path)?;
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        if context.replacing.is_some() {
            return Err(SessionError::InvalidRequest(
                "a vault-wide replacement is running; the note is created when it ends".to_owned(),
            ));
        }
        if context.index.contains_path(path) {
            return Err(SessionError::NoteExists(path.as_str().to_owned()));
        }
        self.refuse_existing_file(context.vault.root(), path)
    }

    /// Creates a note without opening a tab, for local CLI and MCP writes.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::agent_check_note_absent`], plus
    /// [`SessionError::Backend`] when the write fails and
    /// [`SessionError::Index`] when the index update fails.
    pub fn agent_create_note(
        &mut self,
        path: NotePath,
        content: String,
    ) -> Result<AgentWrite, SessionError> {
        self.agent_check_note_absent(&path)?;
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let note_content = NoteContent::new(content.clone());
        self.backend
            .write_note(&root, &path, &note_content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(note_content.as_str(), path.title());
        let note = Note::new(path.clone(), note_content);
        let note_id = note.id().clone();
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note, &document)?;
            context.cache_meta.remove(&note_id);
            context.conflicts.record_loaded(&note_id, note.digest());
        }
        self.status = format!("Created {}", path.as_str());
        Ok(AgentWrite {
            path,
            changed: true,
            snapshot: false,
            bytes: content.len(),
            content,
        })
    }

    /// Replaces a note's text, saving the earlier text to local history first.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`],
    /// [`SessionError::InvalidRequest`] when the note has unsaved edits or a
    /// replacement is running, [`SessionError::Conflict`] when the file changed
    /// on disk since the session cached it, [`SessionError::Backend`] when the
    /// snapshot or write fails, and [`SessionError::Index`] when the index
    /// update fails.
    pub fn agent_replace_note(
        &mut self,
        note: &NoteId,
        content: String,
    ) -> Result<AgentWrite, SessionError> {
        let path = self
            .note_path(note)
            .cloned()
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let current = self.agent_editable_text(note)?;
        if current == content {
            return Ok(AgentWrite {
                path,
                changed: false,
                snapshot: false,
                bytes: content.len(),
                content,
            });
        }
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.snapshot_file_text(path.as_str(), &current)?;
        let snapshot = !current.is_empty();
        let note_content = NoteContent::new(content.clone());
        let new_digest = self
            .backend
            .write_note(&root, &path, &note_content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(note_content.as_str(), path.title());
        let note_value = Note::new(path.clone(), note_content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&note_value, &document)?;
            context.cache_meta.remove(note);
            context.conflicts.acknowledge_save(note, new_digest);
            if let Some(draft) = context.drafts.get_mut(note) {
                draft.reload(note_content);
            }
        }
        self.retitle_tabs(note, &document.title);
        self.mark_tabs_clean(note);
        self.status = format!("Wrote {}", path.as_str());
        Ok(AgentWrite {
            path,
            changed: true,
            snapshot,
            bytes: content.len(),
            content,
        })
    }
}
