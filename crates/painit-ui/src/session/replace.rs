use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use painit_core::git::{FileDiff, diff_text};
use painit_core::{
    CaseSensitivity, ContentDigest, Document, Note, NoteContent, NoteId, NotePath, RefactorRule,
};

use super::{
    ConflictKind, ConflictNotice, Draft, ExternalUpdate, Session, SessionError, UiBackend,
};

/// Changed notes whose diffs a preview shows.
const MAX_PREVIEW_NOTES: usize = 20;
/// Diff lines a single previewed note shows before it is shortened.
const MAX_PREVIEW_DIFF_LINES: usize = 160;

/// Outcome of a vault-wide edit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultEditReport {
    /// Number of notes whose content changed and was written.
    pub files_changed: usize,
    /// Total occurrences or properties changed across all notes.
    pub changes: usize,
    /// Notes that were rewritten or reloaded.
    pub changed: Vec<NoteId>,
    /// Notes that could not be read or written, with the error text.
    pub failures: Vec<String>,
    /// Notes edited while the pass ran, whose drafts were left alone.
    pub conflicts: Vec<ConflictNotice>,
}

/// How much a vault-wide edit would change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VaultEditScope {
    /// Number of notes the edit changes.
    pub files: usize,
    /// Total changes across all notes.
    pub changes: usize,
}

/// One changed note's diff in a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteDiffPreview {
    /// Vault-relative path of the note.
    pub path: String,
    /// Number of changes the rule makes in the note.
    pub changes: usize,
    /// Line diff between the note before and after the edit.
    pub diff: FileDiff,
    /// Whether the diff was shortened for display.
    pub truncated: bool,
}

/// What a vault-wide edit would change, with diffs for the first few notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultEditPreview {
    /// Number of notes the edit changes.
    pub files: usize,
    /// Total changes across all notes.
    pub changes: usize,
    /// Diffs of the first [`MAX_PREVIEW_NOTES`] changed notes.
    pub notes: Vec<NoteDiffPreview>,
}

/// The notes a running edit may write.
#[derive(Debug, Default)]
pub(super) struct Replacing {
    pending: BTreeSet<NoteId>,
    /// Watcher reports held back until the results are applied.
    deferred: BTreeSet<NotePath>,
    /// The rule the pass runs, for wording the outcome.
    rule: Option<RefactorRule>,
}

/// A draft as it was when an edit started.
struct DraftState {
    digest: ContentDigest,
    revision: u64,
    /// The text to work on, when the draft has unsaved edits.
    unsaved: Option<NoteContent>,
}

struct EditItem {
    note: NoteId,
    path: NotePath,
    draft: Option<DraftState>,
}

/// Everything a vault-wide edit needs to run away from the UI thread.
pub struct VaultEditJob {
    backend: Arc<dyn UiBackend>,
    root: PathBuf,
    rule: RefactorRule,
    keep_days: u32,
    items: Vec<EditItem>,
}

impl std::fmt::Debug for VaultEditJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("VaultEditJob")
            .field("rule", &self.rule)
            .field("notes", &self.items.len())
            .finish_non_exhaustive()
    }
}

/// What happened to one note of a [`VaultEditJob`].
#[derive(Debug)]
pub struct EditOutcome {
    note: NoteId,
    path: NotePath,
    /// Revision of the draft the job saw, when the note had one.
    revision: Option<u64>,
    /// The written text and its change count, `None` without a change.
    result: Result<Option<(NoteContent, usize)>, String>,
}

impl VaultEditJob {
    /// The rule this job applies.
    #[must_use]
    pub const fn rule(&self) -> &RefactorRule {
        &self.rule
    }

    /// Number of notes the job looks at.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.items.len()
    }

    /// Counts the changes, writing nothing. `done` counts the notes finished.
    #[must_use]
    pub fn count(&self, done: &AtomicUsize) -> VaultEditScope {
        let mut scope = VaultEditScope::default();
        for item in &self.items {
            // A note that cannot be read is reported by the edit itself.
            if let Ok((_, text)) = self.read(item)
                && let Ok(Some((_, count))) = self.rule.apply(&item.note, text.as_str())
            {
                scope.files = scope.files.saturating_add(1);
                scope.changes = scope.changes.saturating_add(count);
            }
            done.fetch_add(1, Ordering::Relaxed);
        }
        scope
    }

    /// Counts the changes and builds a diff preview, writing nothing. `done`
    /// counts the notes finished.
    #[must_use]
    pub fn preview(&self, done: &AtomicUsize) -> VaultEditPreview {
        let mut preview = VaultEditPreview::default();
        for item in &self.items {
            if let Ok((_, text)) = self.read(item)
                && let Ok(Some((updated, count))) = self.rule.apply(&item.note, text.as_str())
            {
                preview.files = preview.files.saturating_add(1);
                preview.changes = preview.changes.saturating_add(count);
                if preview.notes.len() < MAX_PREVIEW_NOTES {
                    let mut diff = diff_text(
                        item.path.as_str(),
                        Some(text.as_str()),
                        Some(&updated),
                        "before",
                        "after",
                    );
                    let truncated = shorten_diff(&mut diff, MAX_PREVIEW_DIFF_LINES);
                    preview.notes.push(NoteDiffPreview {
                        path: item.path.as_str().to_owned(),
                        changes: count,
                        diff,
                        truncated,
                    });
                }
            }
            done.fetch_add(1, Ordering::Relaxed);
        }
        preview
    }

    /// Writes the edits. `done` counts the notes finished.
    #[must_use]
    pub fn run(&self, done: &AtomicUsize) -> Vec<EditOutcome> {
        self.items
            .iter()
            .map(|item| {
                let result = self.edit(item);
                done.fetch_add(1, Ordering::Relaxed);
                EditOutcome {
                    note: item.note.clone(),
                    path: item.path.clone(),
                    revision: item.draft.as_ref().map(|draft| draft.revision),
                    result,
                }
            })
            .collect()
    }

    /// The digest of the file and the text an edit works on: unsaved edits
    /// when there are any, and otherwise the file as it is on disk.
    fn read(&self, item: &EditItem) -> Result<(ContentDigest, NoteContent), String> {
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

    fn edit(&self, item: &EditItem) -> Result<Option<(NoteContent, usize)>, String> {
        let (digest, text) = self.read(item)?;
        let Some((updated, count)) = self
            .rule
            .apply(&item.note, text.as_str())
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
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

/// Drops diff lines past `budget`, reporting whether anything was cut.
fn shorten_diff(diff: &mut FileDiff, budget: usize) -> bool {
    let mut remaining = budget;
    let mut truncated = false;
    let mut kept_hunks = Vec::with_capacity(diff.hunks.len());
    for mut hunk in std::mem::take(&mut diff.hunks) {
        if remaining == 0 {
            truncated = true;
            continue;
        }
        if hunk.lines.len() > remaining {
            hunk.lines.truncate(remaining);
            truncated = true;
        }
        remaining = remaining.saturating_sub(hunk.lines.len());
        kept_hunks.push(hunk);
    }
    diff.hunks = kept_hunks;
    truncated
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
    ) -> Result<VaultEditJob, SessionError> {
        self.edit_job(RefactorRule::literal(needle, replacement, case_sensitivity))
    }

    /// Collects what a vault-wide edit needs to run.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open.
    pub fn edit_job(&self, rule: RefactorRule) -> Result<VaultEditJob, SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let items = if rule.is_noop() {
            Vec::new()
        } else {
            context
                .index
                .notes()
                .filter(|indexed| !self.is_excluded(indexed.path().as_str()))
                .map(|indexed| EditItem {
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
        Ok(VaultEditJob {
            backend: Arc::clone(&self.backend),
            root: context.vault.root().to_path_buf(),
            rule,
            keep_days: self
                .vault_settings()
                .map(crate::backend::VaultSettings::file_recovery)
                .unwrap_or_default()
                .keep_days(),
            items,
        })
    }

    /// Keeps the session's own saves and watcher reloads off the notes of
    /// `job` until [`Self::finish_edit`].
    pub fn begin_edit(&mut self, job: &VaultEditJob) {
        if let Some(context) = self.vault.as_mut() {
            context.replacing = Some(Replacing {
                pending: job.items.iter().map(|item| item.note.clone()).collect(),
                deferred: BTreeSet::new(),
                rule: Some(job.rule.clone()),
            });
        }
    }

    pub(super) fn is_being_replaced(&self, note: &NoteId) -> bool {
        self.vault
            .as_ref()
            .and_then(|context| context.replacing.as_ref())
            .is_some_and(|replacing| replacing.pending.contains(note))
    }

    /// Holds a watcher report back while an edit may be writing `path`.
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

    /// Takes what an edit wrote into the index and drafts.
    ///
    /// A draft edited since the job started is kept with its old baseline and
    /// reported as a conflict.
    pub fn finish_edit(&mut self, outcomes: Vec<EditOutcome>) -> VaultEditReport {
        let mut report = VaultEditReport::default();
        let replacing = self
            .vault
            .as_mut()
            .and_then(|context| context.replacing.take());
        let rule = replacing
            .as_ref()
            .and_then(|replacing| replacing.rule.clone());
        let deferred = replacing.map_or_else(BTreeSet::new, |replacing| replacing.deferred);
        for outcome in outcomes {
            match outcome.result {
                Ok(None) => {}
                Ok(Some((content, count))) => {
                    report.files_changed = report.files_changed.saturating_add(1);
                    report.changes = report.changes.saturating_add(count);
                    if let Err(error) = self.apply_edited(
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

        self.status = match rule {
            Some(rule) => rule.describe(report.files_changed, report.changes),
            None => "No changes made".to_owned(),
        };
        report
    }

    fn apply_edited(
        &mut self,
        note: &NoteId,
        path: &NotePath,
        revision: Option<u64>,
        content: NoteContent,
        report: &mut VaultEditReport,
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
    ) -> Result<VaultEditScope, SessionError> {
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
    /// rewritten are listed in [`VaultEditReport::failures`] and do not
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
    ) -> Result<VaultEditReport, SessionError> {
        self.run_edit(RefactorRule::literal(needle, replacement, case_sensitivity))
    }

    /// Replaces every regular expression match across the vault, expanding
    /// `$1` to `$9` capture groups. Blocks on file I/O.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open and
    /// [`SessionError::InvalidRequest`] when the pattern does not compile.
    pub fn regex_replace_in_vault(
        &mut self,
        pattern: &str,
        replacement: &str,
        case_sensitivity: CaseSensitivity,
    ) -> Result<VaultEditReport, SessionError> {
        let rule = RefactorRule::regex(pattern, replacement, case_sensitivity)
            .map_err(|error| SessionError::InvalidRequest(error.to_string()))?;
        self.run_edit(rule)
    }

    /// Renames (or merges) a tag across the vault. Blocks on file I/O.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open and
    /// [`SessionError::InvalidRequest`] when a tag name is invalid.
    pub fn rename_tag_in_vault(
        &mut self,
        from: &str,
        to: &str,
    ) -> Result<VaultEditReport, SessionError> {
        let rule = RefactorRule::tag(from, to)
            .map_err(|error| SessionError::InvalidRequest(error.to_string()))?;
        self.run_edit(rule)
    }

    /// Renames (or merges) a frontmatter property across the vault. Blocks on
    /// file I/O.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open and
    /// [`SessionError::InvalidRequest`] when a property name is invalid.
    pub fn rename_property_in_vault(
        &mut self,
        from: &str,
        to: &str,
    ) -> Result<VaultEditReport, SessionError> {
        let rule = RefactorRule::property(from, to)
            .map_err(|error| SessionError::InvalidRequest(error.to_string()))?;
        self.run_edit(rule)
    }

    /// Renames a heading in `note` and updates every `[[Note#Heading]]` link.
    /// Blocks on file I/O.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] when no vault is open,
    /// [`SessionError::NoteNotFound`] when `note` is not indexed, and
    /// [`SessionError::InvalidRequest`] when a heading is empty.
    pub fn rename_heading_in_vault(
        &mut self,
        note: &NoteId,
        from: &str,
        to: &str,
    ) -> Result<VaultEditReport, SessionError> {
        let rule = {
            let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
            RefactorRule::heading(&context.index, note, from, to).map_err(|error| match error {
                painit_core::RefactorError::NoteNotFound(note) => SessionError::NoteNotFound(note),
                other => SessionError::InvalidRequest(other.to_string()),
            })?
        };
        self.run_edit(rule)
    }

    /// Runs `rule` over every note and applies it, blocking on file I/O.
    fn run_edit(&mut self, rule: RefactorRule) -> Result<VaultEditReport, SessionError> {
        if rule.is_noop() {
            return Ok(VaultEditReport::default());
        }
        let job = self.edit_job(rule)?;
        self.begin_edit(&job);
        let outcomes = job.run(&AtomicUsize::new(0));
        Ok(self.finish_edit(outcomes))
    }
}
