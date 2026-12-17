//! External-modification conflict tracking and atomic rename planning.
//!
//! Two responsibilities live here because both protect user data:
//!
//! - [`ConflictTracker`] compares the digest recorded at load time with the
//!   digest observed on disk before a save.
//! - [`plan_rename`] computes every affected `[[wikilink]]` update across the
//!   vault so a rename never leaves links silently pointing at the old name.

use std::collections::BTreeMap;

use crate::error::ConflictError;
use crate::index::{IndexedNote, VaultIndex};
use crate::markdown::WikiLink;
use crate::note::{ContentDigest, NoteContent, NoteId, NotePath};

/// Tracks load-time content digests for open notes.
#[derive(Debug, Clone, Default)]
pub struct ConflictTracker {
    loaded: BTreeMap<NoteId, ContentDigest>,
}

impl ConflictTracker {
    /// Creates an empty tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the digest observed when a note was loaded.
    pub fn record_loaded(&mut self, note: &NoteId, digest: ContentDigest) {
        let _previous = self.loaded.insert(note.clone(), digest);
    }

    /// Stops tracking a note, returning whether it was tracked.
    pub fn forget(&mut self, note: &NoteId) -> bool {
        self.loaded.remove(note).is_some()
    }

    /// Records the digest of a successful save.
    pub fn acknowledge_save(&mut self, note: &NoteId, digest: ContentDigest) {
        let _previous = self.loaded.insert(note.clone(), digest);
    }

    /// Returns whether a note is tracked.
    #[must_use]
    pub fn is_tracking(&self, note: &NoteId) -> bool {
        self.loaded.contains_key(note)
    }

    /// Returns the number of tracked notes.
    #[must_use]
    pub fn tracked_count(&self) -> usize {
        self.loaded.len()
    }

    /// Verifies that a note has not changed on disk since it was loaded.
    ///
    /// # Errors
    ///
    /// Returns [`ConflictError::Untracked`] for notes that were never recorded
    /// and [`ConflictError::ExternalModification`] when the disk digest differs.
    pub fn check(&self, note: &NoteId, disk: ContentDigest) -> Result<(), ConflictError> {
        let expected = self
            .loaded
            .get(note)
            .copied()
            .ok_or_else(|| ConflictError::Untracked(note.clone()))?;
        if expected == disk {
            Ok(())
        } else {
            Err(ConflictError::ExternalModification {
                note: note.clone(),
                expected,
                observed: disk,
            })
        }
    }

    /// Verifies a note against disk content.
    ///
    /// # Errors
    ///
    /// Same conditions as [`Self::check`].
    pub fn check_content(
        &self,
        note: &NoteId,
        disk_content: &NoteContent,
    ) -> Result<(), ConflictError> {
        self.check(note, disk_content.digest())
    }
}

/// One rewritten wikilink inside a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkReplacement {
    /// One-based line number containing the link.
    pub line: u32,
    /// Original link text including delimiters.
    pub old: String,
    /// Replacement link text including delimiters.
    pub new: String,
}

/// A note whose content changes as part of a rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteUpdate {
    /// Note that must be rewritten.
    pub note: NoteId,
    /// Digest observed when the rename was planned.
    ///
    /// Callers must verify this against the latest on-disk metadata before
    /// writing so an external edit is never silently overwritten.
    pub expected_digest: ContentDigest,
    /// Content before the rename.
    pub original: NoteContent,
    /// Content after the rename.
    pub rewritten: NoteContent,
    /// Individual link replacements for diagnostics and undo.
    pub replacements: Vec<LinkReplacement>,
}

impl NoteUpdate {
    /// Verifies that the note on disk still matches the planned state.
    ///
    /// # Errors
    ///
    /// Returns [`ConflictError::ExternalModification`] when the observed digest
    /// differs from the digest recorded at planning time.
    pub fn verify_disk_digest(&self, observed: ContentDigest) -> Result<(), ConflictError> {
        if observed == self.expected_digest {
            Ok(())
        } else {
            Err(ConflictError::ExternalModification {
                note: self.note.clone(),
                expected: self.expected_digest,
                observed,
            })
        }
    }
}

/// Complete set of link rewrites required to rename a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePlan {
    /// Identifier of the note being renamed.
    pub from: NoteId,
    /// New vault-relative path.
    pub to: NotePath,
    /// Notes whose content must change.
    pub updates: Vec<NoteUpdate>,
}

impl RenamePlan {
    /// Returns whether no note content needs to change.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.updates.is_empty()
    }

    /// Returns the number of affected notes.
    #[must_use]
    pub const fn affected_notes(&self) -> usize {
        self.updates.len()
    }

    /// Returns the planned update for a note.
    #[must_use]
    pub fn update_for(&self, note: &NoteId) -> Option<&NoteUpdate> {
        self.updates.iter().find(|update| &update.note == note)
    }
}

/// Computes all `[[wikilink]]` rewrites required to rename `from` to `to`.
///
/// Links that reference the old note by path, file stem, title, or alias are
/// rewritten to the new canonical path without the `.md` extension. Heading
/// fragments, display aliases, and embed markers are preserved. Self-links such
/// as `[[#Heading]]` stay self-referential and are not rewritten.
///
/// # Errors
///
/// Returns [`ConflictError::NoteNotFound`] when `from` is not indexed and
/// [`ConflictError::TargetExists`] when `to` is occupied by another note.
pub fn plan_rename(
    index: &VaultIndex,
    from: &NoteId,
    to: &NotePath,
) -> Result<RenamePlan, ConflictError> {
    plan_redirect(index, from, to, RenameTarget::MustBeFree)
}

/// Whether a redirect may target an already existing note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenameTarget {
    /// Renaming: another note at `to` would be overwritten.
    MustBeFree,
    /// Merging: the target note already exists and receives the links.
    MayExist,
}

/// Computes the link rewrites for merging `from` into the existing note `to`.
///
/// Unlike [`plan_rename`], the target is allowed to exist; a note that links to
/// `from` is rewritten to point at `to`. Callers that delete `from` should skip
/// `from`'s own update because the note itself is removed.
///
/// # Errors
///
/// Returns [`ConflictError::NoteNotFound`] when `from` is not indexed.
pub fn plan_link_redirect(
    index: &VaultIndex,
    from: &NoteId,
    to: &NotePath,
) -> Result<RenamePlan, ConflictError> {
    plan_redirect(index, from, to, RenameTarget::MayExist)
}

fn plan_redirect(
    index: &VaultIndex,
    from: &NoteId,
    to: &NotePath,
    target: RenameTarget,
) -> Result<RenamePlan, ConflictError> {
    if !index.contains(from) {
        return Err(ConflictError::NoteNotFound(from.clone()));
    }
    let new_id = NoteId::from_path(to);
    if target == RenameTarget::MustBeFree && new_id != *from && index.contains_path(to) {
        return Err(ConflictError::TargetExists(to.as_str().to_owned()));
    }
    if new_id == *from && target == RenameTarget::MustBeFree {
        return Ok(RenamePlan {
            from: from.clone(),
            to: to.clone(),
            updates: Vec::new(),
        });
    }

    let mut updates = Vec::new();
    for note in index.notes() {
        let links = index
            .outgoing_links(note.id())
            .map_err(|_| ConflictError::NoteNotFound(note.id().clone()))?;
        if let Some(update) = rewrite_note(note, from, to, &links) {
            updates.push(update);
        }
    }

    Ok(RenamePlan {
        from: from.clone(),
        to: to.clone(),
        updates,
    })
}

/// Rewrites links in one note that resolve to `from`.
fn rewrite_note(
    note: &IndexedNote,
    from: &NoteId,
    to: &NotePath,
    links: &[(&WikiLink, Option<&NoteId>)],
) -> Option<NoteUpdate> {
    let mut per_line: BTreeMap<u32, Vec<&WikiLink>> = BTreeMap::new();
    for (link, target) in links {
        if target != &Some(from) {
            continue;
        }
        if link.target.trim().is_empty() || link.span.end <= link.span.start {
            continue;
        }
        per_line.entry(link.line).or_default().push(*link);
    }
    if per_line.is_empty() {
        return None;
    }

    let target = to.link_target();
    let old_path = NotePath::parse(from.as_str()).ok();
    let content = note.content()?;
    let source = content.as_str();
    let mut rewritten = String::with_capacity(source.len());
    let mut replacements = Vec::new();

    for (index, segment) in source.split_inclusive('\n').enumerate() {
        let line_number = u32::try_from(index).map_or(u32::MAX, |offset| offset.saturating_add(1));
        let (without_newline, newline) = segment
            .strip_suffix('\n')
            .map_or((segment, ""), |line| (line, "\n"));
        let (line, carriage_return) = without_newline
            .strip_suffix('\r')
            .map_or((without_newline, ""), |line| (line, "\r"));

        match per_line.get(&line_number) {
            Some(links_on_line) => {
                let (rewritten_line, mut edits) =
                    rewrite_line(line, links_on_line, target, old_path.as_ref(), line_number)?;
                rewritten.push_str(&rewritten_line);
                replacements.append(&mut edits);
            }
            None => rewritten.push_str(line),
        }
        rewritten.push_str(carriage_return);
        rewritten.push_str(newline);
    }

    if replacements.is_empty() {
        return None;
    }

    Some(NoteUpdate {
        note: note.id().clone(),
        expected_digest: content.digest(),
        original: content.clone(),
        rewritten: NoteContent::new(rewritten),
        replacements,
    })
}

/// Rewrites all affected links on one line.
///
/// Returns `None` when any span is out of bounds or does not sit on a UTF-8
/// character boundary. Callers abort the whole note rewrite in that case so a
/// malformed span can never silently drop text.
fn rewrite_line(
    line: &str,
    links: &[&WikiLink],
    target: &str,
    old_path: Option<&NotePath>,
    line_number: u32,
) -> Option<(String, Vec<LinkReplacement>)> {
    let mut ordered = links.to_vec();
    ordered.sort_by_key(|link| link.span.start);

    let mut rewritten = String::with_capacity(line.len());
    let mut replacements = Vec::new();
    let mut cursor = 0;

    for link in ordered {
        let start = link.span.start;
        let end = link.span.end;
        if start < cursor || end <= start {
            return None;
        }
        if end > line.len() {
            return None;
        }
        rewritten.push_str(line.get(cursor..start)?);
        let replacement = render_link(link, target, old_path);
        let old = line.get(start..end)?;
        replacements.push(LinkReplacement {
            line: line_number,
            old: old.to_owned(),
            new: replacement.clone(),
        });
        rewritten.push_str(&replacement);
        cursor = end;
    }
    rewritten.push_str(line.get(cursor..)?);

    Some((rewritten, replacements))
}

/// Renders a link with a new target while preserving its other components.
fn render_link(link: &WikiLink, target: &str, old_path: Option<&NotePath>) -> String {
    let mut rendered = String::new();
    if link.embed {
        rendered.push('!');
    }
    rendered.push_str("[[");
    rendered.push_str(target);
    if let Some(heading) = &link.heading {
        rendered.push('#');
        rendered.push_str(heading);
    }
    if let Some(alias) = &link.alias {
        rendered.push('|');
        rendered.push_str(alias);
    } else if old_path.is_some_and(|old_path| displays_title_or_alias(link, old_path)) {
        // The link text was a title or alias, not a path or stem. Keep it as
        // Obsidian does when the canonical target changes.
        rendered.push('|');
        rendered.push_str(link.target.trim());
    }
    rendered.push_str("]]");
    rendered
}

/// Returns whether `link` named the note by title or alias rather than by path.
fn displays_title_or_alias(link: &WikiLink, old_path: &NotePath) -> bool {
    let target = link.target.trim();
    !target.eq_ignore_ascii_case(old_path.link_target())
        && !target.eq_ignore_ascii_case(old_path.file_stem())
        && !target.eq_ignore_ascii_case(old_path.as_str())
}

#[cfg(test)]
mod tests {
    use super::{ConflictTracker, plan_link_redirect, plan_rename, rewrite_line};
    use crate::error::ConflictError;
    use crate::index::VaultIndex;
    use crate::markdown::{Document, LinkSpan, WikiLink};
    use crate::note::{ContentDigest, Note, NoteContent, NoteId, NotePath};

    fn parse(path: &str, source: &str) -> (Note, Document) {
        let path = NotePath::parse(path).expect("test path");
        let note = Note::new(path.clone(), NoteContent::new(source));
        let document = Document::parse(source, path.title());
        (note, document)
    }

    fn insert(index: &mut VaultIndex, path: &str, source: &str) -> NoteId {
        let (note, document) = parse(path, source);
        index
            .upsert_note(&note, &document)
            .expect("note should index");
        note.id().clone()
    }

    #[test]
    fn tracker_detects_external_modifications() {
        let mut tracker = ConflictTracker::new();
        let note = NoteId::new("alpha.md").expect("note id");
        let loaded = ContentDigest::of(b"original");
        tracker.record_loaded(&note, loaded);

        assert!(tracker.check(&note, loaded).is_ok());
        assert!(matches!(
            tracker.check(&note, ContentDigest::of(b"changed")),
            Err(ConflictError::ExternalModification { .. })
        ));

        tracker.acknowledge_save(&note, ContentDigest::of(b"changed"));
        assert!(tracker.check(&note, ContentDigest::of(b"changed")).is_ok());
        assert!(tracker.forget(&note));
        assert!(matches!(
            tracker.check(&note, loaded),
            Err(ConflictError::Untracked(_))
        ));
    }

    #[test]
    fn plan_rewrites_every_link_form_and_preserves_suffixes() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "notes/old.md", "# Old\n");
        insert(
            &mut index,
            "source.md",
            "See [[old]], [[notes/old#Section|Alias]], ![[old]], and [[#Self]].\n\
             Unrelated [[other]].\n",
        );

        let to = NotePath::parse("archive/new.md").expect("path");
        let plan = plan_rename(&index, &target, &to).expect("plan");
        assert_eq!(plan.affected_notes(), 1);

        let update = plan
            .update_for(&NoteId::new("source.md").expect("id"))
            .expect("source update");
        assert_eq!(update.replacements.len(), 3);
        assert_eq!(
            update.rewritten.as_str(),
            "See [[archive/new]], [[archive/new#Section|Alias]], ![[archive/new]], and [[#Self]].\n\
             Unrelated [[other]].\n"
        );
        assert_eq!(update.replacements.first().map(|r| r.line), Some(1));
    }

    #[test]
    fn title_and_alias_links_keep_their_display_text() {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "notes/old.md", "# Old Title\n");
        insert(
            &mut index,
            "source.md",
            "See [[Old Title]], [[Old Title#Section]], and [[old|Custom]].\n",
        );

        let to = NotePath::parse("archive/new.md").expect("path");
        let plan = plan_rename(&index, &target, &to).expect("plan");
        let update = plan
            .update_for(&NoteId::new("source.md").expect("id"))
            .expect("source update");
        assert_eq!(
            update.rewritten.as_str(),
            "See [[archive/new|Old Title]], [[archive/new#Section|Old Title]], and [[archive/new|Custom]].\n"
        );
    }

    #[test]
    fn rename_plan_rejects_occupied_targets_and_missing_notes() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "body\n");
        insert(&mut index, "beta.md", "body\n");

        let occupied = NotePath::parse("beta.md").expect("path");
        assert!(matches!(
            plan_rename(&index, &alpha, &occupied),
            Err(ConflictError::TargetExists(_))
        ));

        let missing = NoteId::new("missing.md").expect("id");
        let target = NotePath::parse("new.md").expect("path");
        assert!(matches!(
            plan_rename(&index, &missing, &target),
            Err(ConflictError::NoteNotFound(_))
        ));
    }

    #[test]
    fn renaming_to_the_same_path_needs_no_updates() {
        let mut index = VaultIndex::new();
        let alpha = insert(&mut index, "alpha.md", "[[alpha]]\n");
        let path = NotePath::parse("alpha.md").expect("path");
        let plan = plan_rename(&index, &alpha, &path).expect("plan");
        assert!(plan.is_empty());
    }

    #[test]
    fn a_link_redirect_may_target_an_existing_note() {
        let mut index = VaultIndex::new();
        let source = insert(&mut index, "source.md", "body\n");
        insert(&mut index, "target.md", "[[source]]\n");
        insert(&mut index, "other.md", "See [[source#Part|here]].\n");
        let path = NotePath::parse("target.md").expect("path");

        let plan = plan_link_redirect(&index, &source, &path).expect("redirect");
        let target_id = NoteId::from_path(&path);
        assert_eq!(
            plan.update_for(&target_id)
                .map(|update| update.rewritten.as_str()),
            Some("[[target]]\n")
        );
        assert_eq!(
            plan.update_for(&NoteId::new("other.md").expect("id"))
                .map(|update| update.rewritten.as_str()),
            Some("See [[target#Part|here]].\n")
        );
        assert!(plan.update_for(&source).is_none());
    }

    fn bom_rewrite(source: &str) -> String {
        let mut index = VaultIndex::new();
        let target = insert(&mut index, "old.md", "# Old\n");
        insert(&mut index, "source.md", source);
        let to = NotePath::parse("archive/new.md").expect("path");
        let plan = plan_rename(&index, &target, &to).expect("plan");
        let update = plan
            .update_for(&NoteId::new("source.md").expect("id"))
            .expect("source update");
        update.rewritten.as_str().to_owned()
    }

    #[test]
    fn leading_bom_is_preserved_and_links_stay_intact() {
        assert_eq!(
            bom_rewrite("\u{feff}[[old]]\n"),
            "\u{feff}[[archive/new]]\n"
        );
        assert_eq!(
            bom_rewrite("\u{feff}[[old]]\r\nnext\n"),
            "\u{feff}[[archive/new]]\r\nnext\n"
        );
        assert_eq!(
            bom_rewrite("\u{feff}\u{65e5} [[old]]\n"),
            "\u{feff}\u{65e5} [[archive/new]]\n"
        );
        assert_eq!(
            bom_rewrite("\u{feff}# Heading\n[[old]]\n"),
            "\u{feff}# Heading\n[[archive/new]]\n"
        );
    }

    #[test]
    fn unterminated_frontmatter_keeps_bom_and_rewrites_body_links() {
        assert_eq!(
            bom_rewrite("\u{feff}---\ntitle: x\n[[old]]\n"),
            "\u{feff}---\ntitle: x\n[[archive/new]]\n"
        );
    }

    #[test]
    fn rewrite_line_rejects_spans_that_split_a_character() {
        let source_line = "\u{feff}\u{65e5} [[old]]";
        let wiki = WikiLink {
            target: "old".to_owned(),
            heading: None,
            alias: None,
            line: 1,
            column: 2,
            span: LinkSpan { start: 4, end: 7 },
            embed: false,
        };
        assert!(rewrite_line(source_line, &[&wiki], "new", None, 1).is_none());
    }

    #[test]
    fn rewrite_line_rejects_out_of_bounds_spans() {
        let source_line = "[[old]]";
        let wiki = WikiLink {
            target: "old".to_owned(),
            heading: None,
            alias: None,
            line: 1,
            column: 1,
            span: LinkSpan { start: 0, end: 99 },
            embed: false,
        };
        assert!(rewrite_line(source_line, &[&wiki], "new", None, 1).is_none());
    }
}
