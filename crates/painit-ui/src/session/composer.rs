//! Note Composer operations wired into the desktop session.
//!
//! The byte-level merge, extraction, and heading rules live in
//! `painit_core::composer`. This module owns the vault writes, link redirects,
//! index/draft updates, and tab handling around those plans.

use std::ops::Range;

use painit_core::composer::{self, ExtractOptions, Placement, Replacement, Rewrite};
use painit_core::suggest::{LinkFormat, Options as LinkOptions};
use painit_core::text::FileText;
use painit_core::{
    ConflictError, Document, IndexedNote, Note, NoteContent, NoteId, NotePath, plan_link_redirect,
};

use super::{Draft, Session, SessionError, editor_text};

/// Result of extracting text or a heading into another note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extraction {
    /// The destination note.
    pub target: NoteId,
    /// The source note's text after the extraction, with its link left behind.
    pub source_text: String,
    /// Byte offset in `source_text` where the caret lands.
    pub caret: usize,
}

impl Session {
    /// Returns the vault's link format options from `app.json`.
    fn composer_link_options(&self) -> LinkOptions {
        let Some(settings) = self.vault_settings() else {
            return LinkOptions {
                format: LinkFormat::Shortest,
                markdown_links: false,
            };
        };
        LinkOptions {
            format: LinkFormat::from_config(settings.app.new_link_format.as_deref()),
            markdown_links: settings.app.use_markdown_links.unwrap_or(false),
        }
    }

    /// A note's current text in the editor's form, which is what selections
    /// and carets count in.
    fn current_note_text(&mut self, note: &NoteId) -> Result<String, SessionError> {
        if let Some(text) = self.note_content(note) {
            return Ok(text.to_owned());
        }
        self.ensure_note_loaded_with_error(note)
            .map(|content| editor_text(content.into_string()))
    }

    /// Fails when `note` changed on disk since it was read, so that a rewrite
    /// never drops another program's changes.
    pub(super) fn check_unchanged_on_disk(
        &self,
        note: &NoteId,
        path: &NotePath,
    ) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let expected = context
            .drafts
            .get(note)
            .map(|draft| draft.digest)
            .or_else(|| context.index.note(note).map(IndexedNote::content_digest))
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?;
        let observed = self
            .backend
            .note_metadata(context.vault.root(), path)
            .map_err(SessionError::Backend)?
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?
            .digest;
        if observed != expected {
            return Err(SessionError::Conflict(
                ConflictError::ExternalModification {
                    note: note.clone(),
                    expected,
                    observed,
                },
            ));
        }
        Ok(())
    }

    /// Checks a composer target: an existing note must be unchanged on disk,
    /// and a new one must not land on a file the index does not know.
    fn check_target(&self, note: &NoteId, path: &NotePath) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        if context.index.contains_path(path) {
            self.check_unchanged_on_disk(note, path)
        } else {
            self.refuse_existing_file(context.vault.root(), path)
        }
    }

    /// `text` as `note` stores it: with the file's own line endings and byte
    /// order mark. A note that does not exist yet gets neither.
    fn in_file_format(&mut self, note: &NoteId, text: String) -> NoteContent {
        let draft = self
            .vault
            .as_ref()
            .and_then(|context| context.drafts.get(note))
            .map(|draft| draft.file.clone());
        let file = draft.unwrap_or_else(|| {
            let raw = self.ensure_note_loaded_with_error(note).unwrap_or_default();
            FileText::parse(raw.as_str())
        });
        NoteContent::new(file.encode(&editor_text(text)))
    }

    /// Replaces the byte `range` of `note` with `replacement`, provided the
    /// bytes there still equal `expected`.
    ///
    /// Used by the Link button on an unlinked mention in another note. The
    /// active note is edited through its buffer by the caller; this path
    /// writes the note directly and refreshes the index, draft, and tabs.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`],
    /// [`SessionError::InvalidRequest`] when the note has unsaved edits or the
    /// bytes at `range` changed, or [`SessionError::Backend`] when the write
    /// fails.
    pub fn replace_note_span(
        &mut self,
        note: &NoteId,
        range: Range<usize>,
        expected: &str,
        replacement: &str,
    ) -> Result<(), SessionError> {
        if self
            .vault
            .as_ref()
            .is_some_and(|context| context.drafts.get(note).is_some_and(Draft::is_modified))
        {
            return Err(SessionError::InvalidRequest(format!(
                "{} has unsaved edits; not linked",
                note.as_str()
            )));
        }
        let path = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .index
            .note(note)
            .ok_or_else(|| SessionError::NoteNotFound(note.clone()))?
            .path()
            .clone();
        self.check_unchanged_on_disk(note, &path)?;
        let text = self.current_note_text(note)?;
        if text.get(range.clone()) != Some(expected) {
            return Err(SessionError::InvalidRequest(format!(
                "{} changed; not linked",
                note.as_str()
            )));
        }
        let mut updated = text;
        updated.replace_range(range, replacement);
        let updated = self.in_file_format(note, updated);
        let _title = self.write_composed_note(note, &path, updated)?;
        Ok(())
    }

    /// Writes `content` to `note` at `path`, updates the index, draft, conflict
    /// baseline, and tab title, and marks the note clean.
    fn write_composed_note(
        &mut self,
        note: &NoteId,
        path: &NotePath,
        content: NoteContent,
    ) -> Result<String, SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        let digest = self
            .backend
            .write_note(&root, path, &content)
            .map_err(SessionError::Backend)?;
        let document = Document::parse(content.as_str(), path.title());
        let title = document.title.clone();
        let value = Note::new(path.clone(), content.clone());
        {
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&value, &document)?;
            let _meta = context.cache_meta.remove(note);
            context.conflicts.acknowledge_save(note, digest);
            match context.drafts.get_mut(note) {
                Some(draft) => draft.reload(content),
                None => {
                    let _previous = context.drafts.insert(note.clone(), Draft::new(content));
                }
            }
            if !context.conflicts.is_tracking(note) {
                context.conflicts.record_loaded(note, value.digest());
            }
        }
        self.retitle_tabs(note, &title);
        self.mark_tabs_clean(note);
        Ok(title)
    }

    /// Merges `source` into another note, placing the source body at the top or
    /// bottom, rewriting links that pointed at `source`, and deleting `source`.
    ///
    /// When `target_path` is an existing note it receives the merged text; when
    /// it is new it is created from the source only. Returns the target note.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`],
    /// [`SessionError::DirtyRename`] when another rewritten note has unsaved
    /// edits, or [`SessionError::Backend`] when a write or delete fails.
    pub fn merge_note(
        &mut self,
        source: &NoteId,
        target_path: &NotePath,
        place: Placement,
    ) -> Result<NoteId, SessionError> {
        let source_path = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .note(source)
                .ok_or_else(|| SessionError::NoteNotFound(source.clone()))?
                .path()
                .clone()
        };
        if target_path == &source_path {
            return Err(SessionError::InvalidRequest(
                "A note cannot be merged into itself".to_owned(),
            ));
        }
        let target_id = NoteId::from_path(target_path);
        let target_exists = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .index
            .contains_path(target_path);

        self.check_unchanged_on_disk(source, &source_path)?;
        self.check_target(&target_id, target_path)?;
        self.ensure_all_bodies_loaded();
        let mut source_text = self.current_note_text(source)?;
        let target_text = if target_exists {
            self.current_note_text(&target_id)?
        } else {
            String::new()
        };
        if self.is_dirty(source) {
            self.sync_index_from_text(source, &source_path, &source_text)?;
        }
        if target_exists && self.is_dirty(&target_id) {
            self.sync_index_from_text(&target_id, target_path, &target_text)?;
        }

        let redirect = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            plan_link_redirect(&context.index, source, target_path)?
        };
        if let Some(update) = redirect
            .updates
            .iter()
            .find(|update| update.note == *source)
        {
            source_text = editor_text(update.rewritten.as_str().to_owned());
        }
        let mut rewrites = Vec::with_capacity(redirect.updates.len());
        for update in &redirect.updates {
            if update.note == *source {
                continue;
            }
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            let path = context
                .index
                .note(&update.note)
                .map_or_else(String::new, |indexed| indexed.path().as_str().to_owned());
            if path.is_empty() {
                continue;
            }
            if update.note != *source && update.note != target_id && self.is_dirty(&update.note) {
                return Err(SessionError::DirtyRename(update.note.clone()));
            }
            if update.note != target_id {
                let rewritten = context
                    .index
                    .note(&update.note)
                    .ok_or_else(|| SessionError::NoteNotFound(update.note.clone()))?;
                self.check_unchanged_on_disk(&update.note, rewritten.path())?;
            }
            rewrites.push(Rewrite {
                old_path: path,
                text: update.rewritten.as_str().to_owned(),
                links: update.replacements.len(),
            });
        }

        let plan = composer::plan_merge(
            source_path.as_str(),
            &source_text,
            target_path.as_str(),
            &target_text,
            place,
            None,
            &rewrites,
        );
        let merged = self.in_file_format(&target_id, plan.target);
        let title = self.write_composed_note(&target_id, target_path, merged)?;

        for rewrite in &plan.others {
            let Ok(path) = NotePath::parse(&rewrite.old_path) else {
                continue;
            };
            let note = NoteId::from_path(&path);
            let _title =
                self.write_composed_note(&note, &path, NoteContent::new(rewrite.text.clone()))?;
        }

        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .remove_note(&root, &source_path)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.index.remove_note(source)?;
            let _meta = context.cache_meta.remove(source);
            let _draft = context.drafts.remove(source);
            let _forgotten = context.conflicts.forget(source);
        }
        let tabs = self.workspace.find_tabs_by_note(source);
        for tab in tabs {
            let _closed = self.workspace.close_tab(tab);
        }
        let _opened = self.workspace.open_note(target_id.clone(), title)?;
        self.status = format!(
            "Merged {} into {}",
            source_path.as_str(),
            target_path.as_str()
        );
        Ok(target_id)
    }

    /// Refreshes one index entry from the draft content before planning so a
    /// dirty note's links participate in the composer's redirect.
    fn sync_index_from_text(
        &mut self,
        note: &NoteId,
        path: &NotePath,
        text: &str,
    ) -> Result<(), SessionError> {
        let content = NoteContent::new(text.to_owned());
        let document = Document::parse(content.as_str(), path.title());
        let value = Note::new(path.clone(), content);
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        context.index.upsert_note(&value, &document)?;
        let _meta = context.cache_meta.remove(note);
        Ok(())
    }

    /// Extracts `range` of `source` into `target_path`.
    ///
    /// A missing target note is created in `target_path`; an existing one joins
    /// its current text using the merge rules. The source receives the link,
    /// embed, or nothing according to `replacement`, and the target tab opens.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`], [`SessionError::NoteNotFound`],
    /// [`SessionError::InvalidRequest`] for an empty or out-of-bounds range or
    /// a target equal to the source, or [`SessionError::Backend`] when a write
    /// fails.
    #[allow(
        clippy::too_many_arguments,
        reason = "extraction takes the source, range, target path, placement, and replacement separately"
    )]
    pub fn extract_from_note(
        &mut self,
        source: &NoteId,
        range: Range<usize>,
        expected_text: &str,
        target_path: &NotePath,
        place: Placement,
        replacement: Replacement,
    ) -> Result<Extraction, SessionError> {
        let source_path = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            context
                .index
                .note(source)
                .ok_or_else(|| SessionError::NoteNotFound(source.clone()))?
                .path()
                .clone()
        };
        if target_path == &source_path {
            return Err(SessionError::InvalidRequest(
                "The extracted text must go into a different note".to_owned(),
            ));
        }
        let source_text = self.current_note_text(source)?;
        if range.is_empty()
            || range.start > range.end
            || range.end > source_text.len()
            || !source_text.is_char_boundary(range.start)
            || !source_text.is_char_boundary(range.end)
        {
            return Err(SessionError::InvalidRequest(
                "Select text inside the note to extract".to_owned(),
            ));
        }
        if source_text.get(range.clone()) != Some(expected_text) {
            return Err(SessionError::InvalidRequest(
                "The note changed; select the text again".to_owned(),
            ));
        }
        let target_id = NoteId::from_path(target_path);
        let target_exists = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .index
            .contains_path(target_path);
        self.check_unchanged_on_disk(source, &source_path)?;
        self.check_target(&target_id, target_path)?;
        let target_text = if target_exists {
            Some(self.current_note_text(&target_id)?)
        } else {
            None
        };

        if !target_exists {
            let placeholder = Note::new(target_path.clone(), NoteContent::new(""));
            let document = Document::parse("", target_path.title());
            let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
            context.index.upsert_note(&placeholder, &document)?;
        }

        let options = ExtractOptions {
            replacement,
            link: self.composer_link_options(),
            template: None,
        };
        let plan = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            composer::plan_extract(
                &source_path,
                &source_text,
                range,
                target_path,
                target_text.as_deref(),
                place,
                &context.index,
                &options,
            )
        };
        let extracted = self.in_file_format(&target_id, plan.target_text.clone());
        let target_title = match self.write_composed_note(&target_id, target_path, extracted) {
            Ok(title) => title,
            Err(error) => {
                if !target_exists && let Some(context) = self.vault.as_mut() {
                    let _ = context.index.remove_note(&target_id);
                }
                return Err(error);
            }
        };
        let source_after = plan.applied(&source_text);
        let remaining = self.in_file_format(source, source_after.clone());
        let _source_title = self.write_composed_note(source, &source_path, remaining)?;
        let _opened = self.workspace.open_note(target_id.clone(), target_title)?;
        self.status = format!("Extracted into {}", target_path.as_str());
        Ok(Extraction {
            target: target_id,
            source_text: source_after,
            caret: plan.caret(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::session_with;
    use super::super::{NoteId, SessionError, VaultSettings};
    use painit_core::NotePath;
    use painit_core::composer::{Placement, Replacement};

    fn note_id(raw: &str) -> NoteId {
        NoteId::new(raw).expect("note id")
    }

    fn path(raw: &str) -> NotePath {
        NotePath::parse(raw).expect("path")
    }

    #[test]
    fn merging_rewrites_links_and_deletes_the_source() {
        let (backend, mut session) = session_with(
            &[
                ("source.md", "Source body\n"),
                ("target.md", "# Target\n[[source]]\n"),
                ("other.md", "Link [[source#Part|here]]\n"),
            ],
            VaultSettings::default(),
        );
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();

        let target = session
            .merge_note(&source, &path("target.md"), Placement::Append)
            .unwrap();
        assert_eq!(target, note_id("target.md"));
        assert_eq!(
            backend.note("target.md").as_deref(),
            Some("# Target\n[[target]]\n\nSource body\n")
        );
        assert_eq!(
            backend.note("other.md").as_deref(),
            Some("Link [[target#Part|here]]\n")
        );
        assert!(!backend.has_note("source.md"));
        assert_eq!(session.workspace().find_tabs_by_note(&source), Vec::new());
        assert_eq!(session.workspace().find_tabs_by_note(&target).len(), 1);
        assert!(
            session
                .workspace()
                .focused_tab()
                .is_some_and(|tab| tab.note() == &target)
        );
        assert!(session.index().unwrap().contains(&target));
        assert!(!session.index().unwrap().contains(&source));
    }

    #[test]
    fn merging_into_a_new_note_prepends_when_asked() {
        let (backend, mut session) =
            session_with(&[("source.md", "Source body\n")], VaultSettings::default());
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();

        let target = session
            .merge_note(&source, &path("created.md"), Placement::Prepend)
            .unwrap();
        assert_eq!(
            backend.note("created.md").as_deref(),
            Some("Source body\n\n")
        );
        assert!(!backend.has_note("source.md"));
        assert_eq!(session.workspace().find_tabs_by_note(&target).len(), 1);
    }

    #[test]
    fn extracting_a_selection_creates_the_note_and_leaves_a_link() {
        let (backend, mut session) = session_with(
            &[("source.md", "before\nPICK ME\nafter\n")],
            VaultSettings::default(),
        );
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();

        let extraction = session
            .extract_from_note(
                &source,
                7..14,
                "PICK ME",
                &path("extracted.md"),
                Placement::Append,
                Replacement::Link,
            )
            .unwrap();
        assert_eq!(extraction.target, note_id("extracted.md"));
        assert_eq!(backend.note("extracted.md").as_deref(), Some("PICK ME"));
        assert_eq!(
            backend.note("source.md").as_deref(),
            Some("before\n[[extracted]]\nafter\n")
        );
        assert_eq!(extraction.source_text, "before\n[[extracted]]\nafter\n");
        assert!(
            session
                .workspace()
                .focused_tab()
                .is_some_and(|tab| tab.note() == &extraction.target)
        );
        assert!(session.index().unwrap().contains(&note_id("extracted.md")));
    }

    #[test]
    fn extracting_into_an_existing_note_joins_by_the_merge_rule() {
        let (backend, mut session) = session_with(
            &[
                ("source.md", "before\nPICK ME\nafter\n"),
                ("target.md", "existing target\n"),
            ],
            VaultSettings::default(),
        );
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();

        let extraction = session
            .extract_from_note(
                &source,
                7..14,
                "PICK ME",
                &path("target.md"),
                Placement::Append,
                Replacement::Embed,
            )
            .unwrap();
        assert_eq!(
            backend.note("target.md").as_deref(),
            Some("existing target\n\nPICK ME")
        );
        assert_eq!(
            backend.note("source.md").as_deref(),
            Some("before\n![[target]]\nafter\n")
        );
        assert_eq!(extraction.target, note_id("target.md"));
    }

    #[test]
    fn extracting_refuses_when_the_source_text_changed_under_the_range() {
        let (backend, mut session) = session_with(
            &[("source.md", "intro\nMOVE\nkeep\n")],
            VaultSettings::default(),
        );
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();
        session.set_note_content(&source, "added\nintro\nMOVE\nkeep\n".to_owned());
        let result = session.extract_from_note(
            &source,
            6..10,
            "MOVE",
            &path("target.md"),
            Placement::Append,
            Replacement::Link,
        );
        match result {
            Err(SessionError::InvalidRequest(message)) => {
                assert!(message.contains("changed"), "{message}");
            }
            _ => panic!("expected InvalidRequest for a changed source"),
        }
        assert!(!backend.has_note("target.md"));
        assert!(backend.note("source.md").unwrap().contains("MOVE"));
    }

    #[test]
    fn extracting_without_a_selection_is_rejected() {
        let (_, mut session) = session_with(&[("source.md", "body\n")], VaultSettings::default());
        let source = note_id("source.md");
        session.open_note(source.clone()).unwrap();
        let result = session.extract_from_note(
            &source,
            2..2,
            "",
            &path("target.md"),
            Placement::Append,
            Replacement::Link,
        );
        assert!(matches!(result, Err(SessionError::InvalidRequest(_))));
    }
}
