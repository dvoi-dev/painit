use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use painit_core::{
    CaseSensitivity, ContentDigest, Document, Note, NoteContent, NoteId, NotePath, replace_literal,
};

use super::{
    ConflictKind, ConflictNotice, Draft, ExternalUpdate, Session, SessionError, UiBackend,
};

/// Outcome of a vault-wide find and replace pass.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultReplaceReport {
    /// Number of notes whose content changed and was written.
    pub files_changed: usize,
    /// Total occurrences replaced across all notes.
    pub replacements: usize,
    /// Notes that were rewritten or reloaded.
    pub changed: Vec<NoteId>,
    /// Notes that could not be read or written, with the error text.
    pub failures: Vec<String>,
    /// Notes edited while the pass ran, whose drafts were left alone.
    pub conflicts: Vec<ConflictNotice>,
}

/// How much a vault-wide find and replace would change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VaultReplaceScope {
    /// Number of notes with at least one occurrence.
    pub files: usize,
    /// Total occurrences across all notes.
    pub occurrences: usize,
}

/// The notes a running replacement may write.
#[derive(Debug, Default)]
pub(super) struct Replacing {
    pending: BTreeSet<NoteId>,
    /// Watcher reports held back until the results are applied.
    deferred: BTreeSet<NotePath>,
}

/// A draft as it was when a replacement started.
struct DraftState {
    digest: ContentDigest,
    revision: u64,
    /// The text to work on, when the draft has unsaved edits.
    unsaved: Option<NoteContent>,
}

struct ReplaceItem {
    note: NoteId,
    path: NotePath,
    draft: Option<DraftState>,
}

/// Everything a replacement needs to run away from the UI thread.
pub struct VaultReplaceJob {
    backend: Arc<dyn UiBackend>,
    root: PathBuf,
    needle: String,
    replacement: String,
    case_sensitivity: CaseSensitivity,
    keep_days: u32,
    items: Vec<ReplaceItem>,
}

impl std::fmt::Debug for VaultReplaceJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VaultReplaceJob")
            .field("notes", &self.items.len())
            .finish_non_exhaustive()
    }
}

/// What happened to one note of a [`VaultReplaceJob`].
#[derive(Debug)]
pub struct ReplaceOutcome {
    note: NoteId,
    path: NotePath,
    /// Revision of the draft the job saw, when the note had one.
    revision: Option<u64>,
    /// The written text and its replacement count, `None` without a match.
    result: Result<Option<(NoteContent, usize)>, String>,
}

impl VaultReplaceJob {
    /// Number of notes the job looks at.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.items.len()
    }

    /// Counts the matches, writing nothing. `done` counts the notes finished.
    #[must_use]
    pub fn count(&self, done: &AtomicUsize) -> VaultReplaceScope {
        let mut scope = VaultReplaceScope::default();
        for item in &self.items {
            // A note that cannot be read is reported by the replacement itself.
            if let Ok((_, text)) = self.read(item) {
                let (_, count) =
                    replace_literal(text.as_str(), &self.needle, "", self.case_sensitivity);
                if count > 0 {
                    scope.files = scope.files.saturating_add(1);
                    scope.occurrences = scope.occurrences.saturating_add(count);
                }
            }
            done.fetch_add(1, Ordering::Relaxed);
        }
        scope
    }

    /// Writes the replacements. `done` counts the notes finished.
    #[must_use]
    pub fn run(&self, done: &AtomicUsize) -> Vec<ReplaceOutcome> {
        self.items
            .iter()
            .map(|item| {
                let result = self.replace(item);
                done.fetch_add(1, Ordering::Relaxed);
                ReplaceOutcome {
                    note: item.note.clone(),
                    path: item.path.clone(),
                    revision: item.draft.as_ref().map(|draft| draft.revision),
                    result,
                }
            })
            .collect()
    }

    /// The digest of the file and the text a replacement works on: unsaved
    /// edits when there are any, and otherwise the file as it is on disk.
    fn read(&self, item: &ReplaceItem) -> Result<(ContentDigest, NoteContent), String> {
        let on_disk = self
            .backend
            .read_note(&self.root, &item.path)
            .map_err(|error| error.to_string())?;
        let digest = on_disk.digest();
        let unsaved = item
            .draft
            .as_ref()
            .and_then(|draft| Some((draft.digest, draft.unsaved.as_ref()?)));
        match unsaved {
            Some((base, _)) if base != digest => {
                Err("it has unsaved edits and also changed on disk".to_owned())
            }
            Some((_, text)) => Ok((digest, text.clone())),
            None => Ok((digest, on_disk)),
        }
    }

    fn replace(&self, item: &ReplaceItem) -> Result<Option<(NoteContent, usize)>, String> {
        let (digest, text) = self.read(item)?;
        let (updated, count) = replace_literal(
            text.as_str(),
            &self.needle,
            &self.replacement,
            self.case_sensitivity,
        );
        if count == 0 {
            return Ok(None);
        }
        if !text.as_str().is_empty() {
            self.backend
                .save_recovery_snapshot(
                    &self.root,
                    item.path.as_str(),
                    text.as_str(),
                    self.keep_days,
                )
                .map_err(|error| error.to_string())?;
        }
        let now = self
            .backend
            .read_note(&self.root, &item.path)
            .map_err(|error| error.to_string())?;
        if now.digest() != digest {
            return Err("it changed on disk during the replacement".to_owned());
        }
        let updated = NoteContent::new(updated);
        self.backend
            .write_note(&self.root, &item.path, &updated)
            .map_err(|error| error.to_string())?;
        Ok(Some((updated, count)))
    }
}

impl Session {
    /// Collects what a vault-wide find and replace needs to run.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open.
    pub fn replace_job(
        &self,
        needle: &str,
        replacement: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<VaultReplaceJob, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let items = if needle.is_empty() {
            Vec::new()
        } else {
            context
                .index
                .notes()
                .filter(|indexed| !self.is_excluded(indexed.path().as_str()))
                .map(|indexed| ReplaceItem {
                    note: indexed.id().clone(),
                    path: indexed.path().clone(),
                    draft: context.drafts.get(indexed.id()).map(|draft| DraftState {
                        digest: draft.digest,
                        revision: draft.revision,
                        unsaved: draft.is_modified().then(|| Draft::file_contents(draft)),
                    }),
                })
                .collect()
        };
        Ok(VaultReplaceJob {
            backend: Arc::clone(&self.backend),
            root: context.vault.root().to_path_buf(),
            needle: needle.to_owned(),
            replacement: replacement.to_owned(),
            case_sensitivity,
            keep_days: self
                .vault_settings()
                .map(crate::backend::VaultSettings::file_recovery)
                .unwrap_or_default()
                .keep_days(),
            items,
        })
    }

    /// Keeps the session's own saves and watcher reloads off the notes of
    /// `job` until [`Self::finish_replace`].
    pub fn begin_replace(&mut self, job: &VaultReplaceJob) {
        if let Some(context) = self.vault.as_mut() {
            context.replacing = Some(Replacing {
                pending: job.items.iter().map(|item| item.note.clone()).collect(),
                deferred: BTreeSet::new(),
            });
        }
    }

    pub(super) fn is_being_replaced(&self, note: &NoteId) -> bool {
        self.vault
            .as_ref()
            .and_then(|context| context.replacing.as_ref())
            .is_some_and(|replacing| replacing.pending.contains(note))
    }

    /// Holds a watcher report back while a replacement may be writing `path`.
    pub(super) fn defer_while_replacing(&mut self, path: &NotePath) -> bool {
        let note = NoteId::from_path(path);
        self.vault
            .as_mut()
            .and_then(|context| context.replacing.as_mut())
            .filter(|replacing| replacing.pending.contains(&note))
            .is_some_and(|replacing| {
                replacing.deferred.insert(path.clone());
                true
            })
    }

    /// Takes what a replacement wrote into the index and drafts.
    ///
    /// A draft edited since the job started is kept with its old baseline and
    /// reported as a conflict.
    pub fn finish_replace(&mut self, outcomes: Vec<ReplaceOutcome>) -> VaultReplaceReport {
        let mut report = VaultReplaceReport::default();
        let deferred = self
            .vault
            .as_mut()
            .and_then(|context| context.replacing.take())
            .map(|replacing| replacing.deferred)
            .unwrap_or_default();
        for outcome in outcomes {
            match outcome.result {
                Ok(None) => {}
                Ok(Some((content, count))) => {
                    report.files_changed = report.files_changed.saturating_add(1);
                    report.replacements = report.replacements.saturating_add(count);
                    if let Err(error) = self.apply_replaced(
                        &outcome.note,
                        &outcome.path,
                        outcome.revision,
                        content,
                        &mut report,
                    ) {
                        report
                            .failures
                            .push(format!("{}: {error}", outcome.path.as_str()));
                    }
                }
                Err(error) => report
                    .failures
                    .push(format!("{}: {error}", outcome.path.as_str())),
            }
        }
        let mut external = ExternalUpdate::default();
        for path in deferred {
            if let Err(error) = self.apply_modified(&path, &mut external) {
                report.failures.push(error.to_string());
            }
        }
        report.changed.extend(external.reloaded);
        for conflict in external.conflicts {
            if report
                .conflicts
                .iter()
                .all(|seen| seen.note != conflict.note)
            {
                report.conflicts.push(conflict);
            }
        }

        self.status = if report.files_changed == 0 {
            "No occurrences replaced".to_owned()
        } else {
            format!(
                "Replaced {} {} in {} {}",
                report.replacements,
                if report.replacements == 1 {
                    "occurrence"
                } else {
                    "occurrences"
                },
                report.files_changed,
                if report.files_changed == 1 {
                    "note"
                } else {
                    "notes"
                }
            )
        };
        report
    }

    fn apply_replaced(
        &mut self,
        note: &NoteId,
        path: &NotePath,
        revision: Option<u64>,
        content: NoteContent,
        report: &mut VaultReplaceReport,
    ) -> Result<(), SessionError> {
        let digest = content.digest();
        let document = Document::parse(content.as_str(), path.title());
        let context = self.vault.as_mut().ok_or(SessionError::NoVault)?;
        if !context.index.contains(note) {
            return Ok(());
        }
        let value = Note::new(path.clone(), content.clone());
        context.index.upsert_note(&value, &document)?;
        context.cache_meta.remove(note);
        match context.drafts.get_mut(note) {
            // Loaded after the write.
            Some(draft) if draft.digest == digest => {}
            Some(draft) if draft.is_modified() && Some(draft.revision) != revision => {
                report.conflicts.push(ConflictNotice {
                    note: note.clone(),
                    path: path.as_str().to_owned(),
                    kind: ConflictKind::Modified,
                    expected: draft.digest,
                    observed: digest,
                });
            }
            Some(draft) => {
                draft.reload(content);
                context.conflicts.acknowledge_save(note, digest);
            }
            None => {}
        }
        report.changed.push(note.clone());
        self.retitle_tabs(note, &document.title);
        self.sync_dirty_markers(note);
        Ok(())
    }

    /// Counts what [`Self::replace_in_vault`] would replace, writing nothing.
    /// Blocks on file reads; the UI runs [`Self::replace_job`] instead.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open.
    pub fn count_in_vault(
        &self,
        needle: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<VaultReplaceScope, SessionError> {
        let job = self.replace_job(needle, "", case_sensitivity)?;
        Ok(job.count(&AtomicUsize::new(0)))
    }

    /// Replaces every literal occurrence of `needle` across the vault.
    /// Blocks on file I/O; the UI runs [`Self::replace_job`] instead.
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
        let job = self.replace_job(needle, replacement, case_sensitivity)?;
        self.begin_replace(&job);
        let outcomes = job.run(&AtomicUsize::new(0));
        Ok(self.finish_replace(outcomes))
    }
}
