//! Attachment import planning and vault writes for the desktop shell.
//!
//! The pure naming and folder rules live in `painit_core::paste`; this module
//! resolves a free vault path against the index, writes the bytes or copies a
//! dropped file through the backend, and registers the new attachment so links
//! resolve immediately.

use std::path::Path;

use painit_core::paste;
use painit_core::suggest::{self, LinkFormat, Options as LinkOptions};

use super::{BackendError, NoteId, Session, SessionError, VaultIndex};

impl Session {
    /// Returns the vault-relative path a new attachment named from
    /// `stem`/`extension` would take for `note`, without writing it.
    ///
    /// The configured `attachmentFolderPath` and collision numbering rules are
    /// applied.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open.
    pub fn attachment_path_for(
        &self,
        note: &NoteId,
        stem: &str,
        extension: &str,
    ) -> Result<String, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let note_path = context
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?
            .path();
        let folder = paste::folder_for(
            context.settings.app.attachment_folder_path.as_deref(),
            note_path.as_str(),
        );
        let index = &context.index;
        let name = paste::unique_name(stem, extension, |candidate| {
            index_path_taken(index, &join_folder(&folder, candidate))
        });
        Ok(join_folder(&folder, &name))
    }

    /// Saves `bytes` as a new attachment for `note`.
    ///
    /// Returns the vault-relative path the attachment was written to.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the write fails.
    pub fn save_attachment_bytes(
        &mut self,
        note: &NoteId,
        stem: &str,
        extension: &str,
        bytes: &[u8],
    ) -> Result<String, SessionError> {
        Self::ensure_attachment_extension(extension)?;
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let path = self.attachment_path_for(note, stem, extension)?;
        self.backend
            .write_attachment(&root, &path, bytes)
            .map_err(SessionError::Backend)?;
        self.register_attachment(&path)
    }

    /// Copies the local file at `source` into the vault as a new attachment for
    /// `note`.
    ///
    /// Returns the vault-relative path the attachment was written to.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`], or
    /// [`SessionError::Backend`] when the copy fails.
    pub fn save_attachment_file(
        &mut self,
        note: &NoteId,
        source: &Path,
        stem: &str,
        extension: &str,
    ) -> Result<String, SessionError> {
        Self::ensure_attachment_extension(extension)?;
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let path = self.attachment_path_for(note, stem, extension)?;
        self.backend
            .copy_attachment(&root, source, &path)
            .map_err(SessionError::Backend)?;
        self.register_attachment(&path)
    }

    /// Writes a new non-Markdown vault file at an explicit vault-relative path
    /// and registers it as an attachment.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::Backend`] when the
    /// write fails or the path is already taken, or a registration error when
    /// the path is not a valid vault attachment path.
    pub fn create_vault_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .write_attachment(&root, path, bytes)
            .map_err(SessionError::Backend)?;
        let _registered = self.register_attachment(path)?;
        self.status = format!("Created {path}");
        Ok(())
    }

    fn ensure_attachment_extension(extension: &str) -> Result<(), SessionError> {
        if extension.eq_ignore_ascii_case("md") {
            return Err(SessionError::InvalidRequest(
                "Markdown files are notes and cannot be saved as attachments".to_owned(),
            ));
        }
        Ok(())
    }

    fn register_attachment(&mut self, path: &str) -> Result<String, SessionError> {
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        if context.index.insert_attachment(path) || context.index.contains_attachment(path) {
            Ok(path.to_owned())
        } else {
            Err(SessionError::Backend(BackendError::InvalidRequest {
                message: format!("attachment path `{path}` is not a valid vault attachment path"),
            }))
        }
    }

    /// Returns the embed link a paste or drop writes for `attachment` inside
    /// `note`, following the vault's link format settings.
    #[must_use]
    pub fn attachment_embed(&self, note: &NoteId, attachment: &str) -> String {
        self.attachment_link_for(note, attachment, suggest::Kind::Embed)
    }

    /// Returns the plain link a downloaded attachment replaces its remote
    /// link with, following the vault's link format settings.
    #[must_use]
    pub fn attachment_link(&self, note: &NoteId, attachment: &str) -> String {
        self.attachment_link_for(note, attachment, suggest::Kind::Link)
    }

    fn attachment_link_for(&self, note: &NoteId, attachment: &str, kind: suggest::Kind) -> String {
        let fallback = if kind.is_embed() {
            format!("![[{attachment}]]")
        } else {
            format!("[[{attachment}]]")
        };
        let Some(context) = self.vault.as_ref() else {
            return fallback;
        };
        let Some(source) = context.index.note(note).map(painit_core::IndexedNote::path) else {
            return fallback;
        };
        let options = LinkOptions {
            format: LinkFormat::from_config(context.settings.app.new_link_format.as_deref()),
            markdown_links: context.settings.app.use_markdown_links.unwrap_or(false),
        };
        suggest::file_link(&context.index, attachment, source, kind, options)
    }
}

fn join_folder(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn index_path_taken(index: &VaultIndex, path: &str) -> bool {
    index.contains_attachment(path)
        || index
            .notes()
            .any(|note| note.path().as_str().eq_ignore_ascii_case(path))
        || index
            .attachments()
            .any(|attachment| attachment.eq_ignore_ascii_case(path))
}

#[cfg(test)]
mod tests {
    use super::super::test_support::session_with;
    use super::super::{NoteId, SessionError, VaultSettings};

    fn note_id(raw: &str) -> NoteId {
        NoteId::new(raw).expect("note id")
    }

    #[test]
    fn attachments_follow_the_configured_folder_and_number_collisions() {
        let mut settings = VaultSettings::default();
        settings.app.attachment_folder_path = Some("Assets".to_owned());
        let (backend, mut session) = session_with(&[("notes/one.md", "# One\n")], settings);
        let note = note_id("notes/one.md");
        session.open_note(note.clone()).unwrap();

        let first = session
            .save_attachment_bytes(&note, "Pasted image 20261025103803", "png", b"png-one")
            .unwrap();
        assert_eq!(first, "Assets/Pasted image 20261025103803.png");
        assert_eq!(
            backend.attachment(&first).as_deref(),
            Some(b"png-one".as_slice())
        );
        assert!(session.index().unwrap().contains_attachment(&first));

        let second = session
            .save_attachment_bytes(&note, "Pasted image 20261025103803", "png", b"png-two")
            .unwrap();
        assert_eq!(second, "Assets/Pasted image 20261025103803 1.png");
        assert_eq!(
            backend.attachment(&second).as_deref(),
            Some(b"png-two".as_slice())
        );

        let embed = session.attachment_embed(&note, &first);
        assert_eq!(embed, "![[Pasted image 20261025103803.png]]");
    }

    #[test]
    fn a_relative_attachment_folder_sits_next_to_the_note() {
        let mut settings = VaultSettings::default();
        settings.app.attachment_folder_path = Some("./attachments".to_owned());
        let (_, mut session) = session_with(&[("notes/sub/one.md", "# One\n")], settings);
        let note = note_id("notes/sub/one.md");
        session.open_note(note.clone()).unwrap();
        let path = session
            .save_attachment_bytes(&note, "diagram", "png", b"png")
            .unwrap();
        assert_eq!(path, "notes/sub/attachments/diagram.png");
    }

    #[test]
    fn markdown_files_are_not_saved_as_attachments() {
        let (_, mut session) = session_with(&[("one.md", "# One\n")], VaultSettings::default());
        let note = note_id("one.md");
        session.open_note(note.clone()).unwrap();
        let result = session.save_attachment_bytes(&note, "other", "md", b"# Other\n");
        assert!(matches!(result, Err(SessionError::InvalidRequest(_))));
    }
}
