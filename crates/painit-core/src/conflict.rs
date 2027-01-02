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
use crate::markdown::{Document, LinkSpan, WikiLink, markdown_links};
use crate::note::{ContentDigest, NoteContent, NoteId, NotePath};
use crate::settings::{Canvas, NodeType};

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

/// Computes all link rewrites required to rename `from` to `to`.
///
/// Wikilinks and Markdown links that reference the old note by path, file stem,
/// title, or alias are rewritten to its new path. Heading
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

    let moved = |path: &str| (path == from.as_str()).then(|| to.as_str().to_owned());
    Ok(RenamePlan {
        from: from.clone(),
        to: to.clone(),
        updates: relink(index, &moved, BareNames::Rewrite),
    })
}

/// Computes the link rewrites for moving everything below one folder.
///
/// Both prefixes end in `/`. A link that names a file without its folder still
/// finds it afterwards, so it stays as written. [`NoteUpdate::note`] is the
/// note's identity before the move.
#[must_use]
pub fn plan_folder_move(index: &VaultIndex, from: &str, to: &str) -> Vec<NoteUpdate> {
    let moved = |path: &str| path.strip_prefix(from).map(|rest| format!("{to}{rest}"));
    relink(index, &moved, BareNames::Keep)
}


/// Rewrites the cards of a `.canvas` file after a note is renamed.
///
/// Returns the new canvas JSON when a file card or a wikilink in a text card
/// pointed at the renamed note, or `None` when nothing changed.
#[must_use]
pub fn canvas_update_for_rename(
    text: &str,
    index: &VaultIndex,
    canvas_path: &str,
    from: &str,
    to: &str,
) -> Option<String> {
    let moved = |path: &str| (path == from).then(|| to.to_owned());
    relink_canvas(text, index, canvas_path, &moved, BareNames::Rewrite)
}

/// Rewrites the cards of a `.canvas` file after a folder is moved.
#[must_use]
pub fn canvas_update_for_folder_move(
    text: &str,
    index: &VaultIndex,
    canvas_path: &str,
    from_prefix: &str,
    to_prefix: &str,
) -> Option<String> {
    let moved = |path: &str| {
        path.strip_prefix(from_prefix)
            .map(|rest| format!("{to_prefix}{rest}"))
    };
    relink_canvas(text, index, canvas_path, &moved, BareNames::Keep)
}

fn relink_canvas(
    text: &str,
    index: &VaultIndex,
    canvas_path: &str,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Option<String> {
    let mut canvas = Canvas::from_json(text).ok()?;
    let mut changed = false;
    for node in &mut canvas.nodes {
        match node.kind {
            NodeType::File => {
                let Some(file) = node.file.as_deref() else {
                    continue;
                };
                if let Some(rewritten) = rewrite_canvas_file(index, file, canvas_path, moved) {
                    node.file = Some(rewritten);
                    changed = true;
                }
            }
            NodeType::Text => {
                let Some(card) = node.text.as_deref() else {
                    continue;
                };
                if let Some(rewritten) =
                    rewrite_canvas_text(card, index, canvas_path, moved, bare)
                {
                    node.text = Some(rewritten);
                    changed = true;
                }
            }
            NodeType::Link | NodeType::Group => {}
        }
    }
    changed.then(|| canvas.to_json())
}

fn rewrite_canvas_file(
    index: &VaultIndex,
    written: &str,
    canvas_path: &str,
    moved: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let written = written.trim();
    let resolved = index.resolve_link_from_path(written, canvas_path)?;
    let target = moved(resolved.path())?;
    Some(target)
}

fn rewrite_canvas_text(
    text: &str,
    index: &VaultIndex,
    canvas_path: &str,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Option<String> {
    let document = Document::parse(text, "");
    if document.links.is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut per_line: BTreeMap<u32, Vec<Edit>> = BTreeMap::new();
    for link in &document.links {
        if link.span.end <= link.span.start {
            continue;
        }
        let Some(resolved) = index.resolve_link_from_path(&link.target, canvas_path) else {
            continue;
        };
        let from = resolved.path().to_owned();
        let Some(to) = moved(&from) else {
            continue;
        };
        let written = link.target.trim().replace('\\', "/").to_lowercase();
        let is_bare = !written.contains('/');
        if bare == BareNames::Keep && is_bare {
            continue;
        }
        let Some(line) = usize::try_from(link.line)
            .ok()
            .and_then(|number| lines.get(number.checked_sub(1)?))
            .copied()
        else {
            continue;
        };
        let reach = Reach {
            from,
            to,
            relative: false,
        };
        let Some(rewritten) = render_link(link, line, &reach) else {
            continue;
        };
        per_line.entry(link.line).or_default().push(Edit {
            span: link.span,
            text: rewritten,
        });
    }
    if per_line.is_empty() {
        return None;
    }
    let mut rewritten = String::with_capacity(text.len());
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            rewritten.push('\n');
        }
        let number = u32::try_from(index).map_or(u32::MAX, |offset| offset.saturating_add(1));
        match per_line.remove(&number) {
            Some(edits) => {
                let (text, _) = rewrite_line(line, edits, number)?;
                rewritten.push_str(&text);
            }
            None => rewritten.push_str(line),
        }
    }
    Some(rewritten)
}

/// Lists the notes whose links [`plan_rename`] would rewrite, without needing
/// their bodies. Callers load those bodies before they plan.
#[must_use]
pub fn notes_linking_to(index: &VaultIndex, from: &NoteId, to: &NotePath) -> Vec<NoteId> {
    let moved = |path: &str| (path == from.as_str()).then(|| to.as_str().to_owned());
    affected(index, &moved, BareNames::Rewrite)
}

/// Lists the notes whose links [`plan_folder_move`] would rewrite.
#[must_use]
pub fn notes_linking_into(index: &VaultIndex, from: &str, to: &str) -> Vec<NoteId> {
    let moved = |path: &str| path.strip_prefix(from).map(|rest| format!("{to}{rest}"));
    affected(index, &moved, BareNames::Keep)
}

fn affected(
    index: &VaultIndex,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Vec<NoteId> {
    index
        .notes()
        .filter(|note| {
            let breaks = |path: &str| reach(index, path, note.path(), moved, bare).is_some();
            note.links().iter().any(|link| breaks(&link.target))
                || note.file_links().iter().any(|path| breaks(path))
        })
        .map(|note| note.id().clone())
        .collect()
}

/// What happens to a link that names its target without a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BareNames {
    /// The name itself changes, so the link has to.
    Rewrite,
    /// Only the folder changes.
    Keep,
}

/// One replacement of a byte range inside a line.
struct Edit {
    span: LinkSpan,
    text: String,
}

/// Rewrites every link that `moved` would break. `moved` returns the new path
/// of a vault file, or `None` for a file that stays where it is.
fn relink(
    index: &VaultIndex,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Vec<NoteUpdate> {
    index
        .notes()
        .filter_map(|note| rewrite_note(index, note, moved, bare))
        .collect()
}

/// How one link reaches its target.
struct Reach {
    /// Vault path of the target before the move.
    from: String,
    /// Vault path of the target after the move.
    to: String,
    /// The link is written relative to the folder of its note.
    relative: bool,
}

/// Resolves `written`, a link path in the note at `source`. Returns `None` when
/// the link leads nowhere or still works after the move.
fn reach(
    index: &VaultIndex,
    written: &str,
    source: &NotePath,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Option<Reach> {
    let written = written.trim();
    if written.is_empty() {
        return None;
    }
    let from = index.resolve_link_from(written, source)?.path().to_owned();
    let normal = written.replace('\\', "/").to_lowercase();
    let from_lower = from.to_lowercase();
    let whole = normal.trim_start_matches('/');
    let from_root = whole == from_lower
        || from_lower
            .strip_prefix(whole)
            .is_some_and(|rest| rest.starts_with('.') && !rest.contains('/'));
    let relative = normal.starts_with("./")
        || normal.starts_with("../")
        || (whole.contains('/') && !from_root);
    let target = moved(&from);
    let home = folder(source.as_str());
    let source_moves = moved(source.as_str())
        .is_some_and(|to| relative_path(folder(&to), &from) != relative_path(home, &from));
    let is_bare = !whole.contains('/');
    let breaks = match &target {
        Some(_) => bare == BareNames::Rewrite || !is_bare,
        None => false,
    };
    if !(breaks || relative && source_moves) {
        return None;
    }
    Some(Reach {
        to: target.unwrap_or_else(|| from.clone()),
        from,
        relative,
    })
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Writes `target` as seen from `folder`, both vault paths.
fn relative_path(folder: &str, target: &str) -> String {
    let mut here = folder.split('/').filter(|part| !part.is_empty()).peekable();
    let mut there = target.split('/').peekable();
    while let (Some(left), Some(right)) = (here.peek(), there.peek()) {
        if left != right {
            break;
        }
        let _shared = (here.next(), there.next());
    }
    let mut parts: Vec<&str> = here.map(|_| "..").collect();
    parts.extend(there);
    parts.join("/")
}

/// Escapes a path for a Markdown link destination outside `<>`.
fn encode_destination(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for character in path.chars() {
        match character {
            '%' => out.push_str("%25"),
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '#' => out.push_str("%23"),
            other => out.push(other),
        }
    }
    out
}

/// Rewrites the links of one note, or returns `None` when all of them still
/// work.
fn rewrite_note(
    index: &VaultIndex,
    note: &IndexedNote,
    moved: &dyn Fn(&str) -> Option<String>,
    bare: BareNames,
) -> Option<NoteUpdate> {
    let content = note.content()?;
    let source = content.as_str();
    let mut per_line: BTreeMap<u32, Vec<Edit>> = BTreeMap::new();
    let lines: Vec<&str> = source.split('\n').collect();
    let line_text = |number: u32| {
        usize::try_from(number)
            .ok()
            .and_then(|number| lines.get(number.checked_sub(1)?))
            .copied()
    };

    for link in note.links() {
        if link.span.end <= link.span.start {
            continue;
        }
        let Some(reach) = reach(index, &link.target, note.path(), moved, bare) else {
            continue;
        };
        let line = line_text(link.line)?;
        let text = render_link(link, line, &reach)?;
        per_line.entry(link.line).or_default().push(Edit {
            span: link.span,
            text,
        });
    }
    let home = moved(note.path().as_str()).unwrap_or_else(|| note.path().as_str().to_owned());
    if !note.file_links().is_empty() {
        for link in markdown_links(source) {
            let Some(reach) = reach(index, &link.path, note.path(), moved, bare) else {
                continue;
            };
            let mut path = if reach.relative {
                relative_path(folder(&home), &reach.to)
            } else {
                reach.to
            };
            if !has_markdown_extension(&link.path) && has_markdown_extension(&path) {
                path.truncate(path.len().saturating_sub(3));
            }
            if link.path.starts_with("./") && !path.starts_with("../") {
                path.insert_str(0, "./");
            } else if link.path.starts_with('/') {
                path.insert(0, '/');
            }
            per_line.entry(link.line).or_default().push(Edit {
                span: link.span,
                text: if link.bracketed {
                    path
                } else {
                    encode_destination(&path)
                },
            });
        }
    }
    if per_line.is_empty() {
        return None;
    }

    let mut rewritten = String::with_capacity(source.len());
    let mut replacements = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            rewritten.push('\n');
        }
        let number = u32::try_from(index).map_or(u32::MAX, |offset| offset.saturating_add(1));
        match per_line.remove(&number) {
            Some(edits) => {
                let (text, mut made) = rewrite_line(line, edits, number)?;
                rewritten.push_str(&text);
                replacements.append(&mut made);
            }
            None => rewritten.push_str(line),
        }
    }

    Some(NoteUpdate {
        note: note.id().clone(),
        expected_digest: content.digest(),
        original: content.clone(),
        rewritten: NoteContent::new(rewritten),
        replacements,
    })
}

fn has_markdown_extension(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("md"))
}

/// Applies the edits of one line.
///
/// Returns `None` when any span is out of bounds or does not sit on a UTF-8
/// character boundary. Callers abort the whole note rewrite in that case so a
/// malformed span can never silently drop text.
fn rewrite_line(
    line: &str,
    mut edits: Vec<Edit>,
    line_number: u32,
) -> Option<(String, Vec<LinkReplacement>)> {
    edits.sort_by_key(|edit| edit.span.start);

    let mut rewritten = String::with_capacity(line.len());
    let mut replacements = Vec::new();
    let mut cursor = 0;

    for edit in edits {
        let LinkSpan { start, end } = edit.span;
        if start < cursor || end <= start {
            return None;
        }
        rewritten.push_str(line.get(cursor..start)?);
        rewritten.push_str(&edit.text);
        replacements.push(LinkReplacement {
            line: line_number,
            old: line.get(start..end)?.to_owned(),
            new: edit.text,
        });
        cursor = end;
    }
    rewritten.push_str(line.get(cursor..)?);

    Some((rewritten, replacements))
}

/// Renders a wikilink with its new target. Everything after the target stays
/// as written, which keeps the `\|` a table cell needs.
fn render_link(link: &WikiLink, row: &str, reach: &Reach) -> Option<String> {
    let written = row.get(link.span.start..link.span.end)?;
    let open = written.find("[[")?.checked_add(2)?;
    let body = written.get(open..written.len().checked_sub(2)?)?;
    let target_end = body
        .find(['#', '|'])
        .map_or(body.len(), |at| match body.as_bytes().get(at) {
            Some(b'|') if body.get(..at).is_some_and(|text| text.ends_with('\\')) => {
                at.saturating_sub(1)
            }
            _ => at,
        });
    let rest = body.get(target_end..)?;
    let target = if has_markdown_extension(&reach.to) {
        reach.to.get(..reach.to.len().checked_sub(3)?)?
    } else {
        reach.to.as_str()
    };
    let mut rendered = format!("{}{target}{rest}", written.get(..open)?);
    if link.alias.is_none()
        && NotePath::parse(&reach.from)
            .is_ok_and(|old_path| displays_title_or_alias(link, &old_path))
    {
        // The link text was a title or alias, not a path or stem. Keep it as
        // written when the canonical target changes.
        rendered.push_str(if is_table_row(row) { "\\|" } else { "|" });
        rendered.push_str(link.target.trim());
    }
    rendered.push_str("]]");
    Some(rendered)
}

/// Whether a line has a `|` that is not part of a wikilink.
fn is_table_row(line: &str) -> bool {
    line.split("[[").enumerate().any(|(index, part)| {
        let outside = if index == 0 {
            part
        } else {
            part.split_once("]]").map_or("", |(_, after)| after)
        };
        outside.contains('|')
    })
}

/// Returns whether `link` named the note by title or alias rather than by path.
fn displays_title_or_alias(link: &WikiLink, old_path: &NotePath) -> bool {
    let target = link.target.trim();
    let name = target
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(target);
    let stem = if has_markdown_extension(name) {
        name.get(..name.len().saturating_sub(3)).unwrap_or(name)
    } else {
        name
    };
    !stem.to_lowercase().eq(&old_path.file_stem().to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::{
        ConflictTracker, Edit, plan_folder_move, plan_link_redirect, plan_rename, rewrite_line,
    };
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
        assert!(
            rewrite_line(
                source_line,
                vec![Edit {
                    span: wiki.span,
                    text: "[[new]]".to_owned()
                }],
                1
            )
            .is_none()
        );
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
        assert!(
            rewrite_line(
                source_line,
                vec![Edit {
                    span: wiki.span,
                    text: "[[new]]".to_owned()
                }],
                1
            )
            .is_none()
        );
    }

    /// Renames `from` and returns the new text of `src.md`, or `None` when it
    /// stays as it is.
    fn renamed(notes: &[(&str, &str)], from: &str, to: &str) -> Option<String> {
        let mut index = VaultIndex::new();
        for (path, source) in notes {
            insert(&mut index, path, source);
        }
        let from = NoteId::new(from).expect("id");
        let plan = plan_rename(&index, &from, &NotePath::parse(to).expect("path")).expect("plan");
        plan.updates
            .into_iter()
            .find(|update| update.note.as_str().ends_with("src.md"))
            .map(|update| update.rewritten.into_string())
    }

    #[test]
    fn probe_rename_leaves_prose_alone() {
        let src = "[[Alice]]: Robert will do it\n[^1]: Robert said so\n[Note]: Robert is away\n";
        assert_eq!(
            renamed(&[("Robert.md", ""), ("src.md", src)], "Robert.md", "Bob.md"),
            None
        );
    }

    #[test]
    fn a_link_in_a_table_keeps_its_escaped_pipe() {
        let table = "| a | b |\n| --- | --- |\n| [[Old\\|Label]] | [[Old Title]] |\n";
        assert_eq!(
            renamed(
                &[("Old.md", "# Old Title\n"), ("src.md", table)],
                "Old.md",
                "New.md"
            )
            .as_deref(),
            Some("| a | b |\n| --- | --- |\n| [[New\\|Label]] | [[New\\|Old Title]] |\n")
        );
    }

    #[test]
    fn a_name_with_a_dot_is_not_mistaken_for_an_extension() {
        let notes = [
            ("Chapter 1.md", ""),
            ("Chapter 1.1.md", ""),
            ("src.md", "see [[Chapter 1.1]]\n"),
        ];
        assert_eq!(renamed(&notes, "Chapter 1.md", "Intro.md"), None);
        assert_eq!(
            renamed(&notes, "Chapter 1.1.md", "Chapter 1.2.md").as_deref(),
            Some("see [[Chapter 1.2]]\n")
        );
    }

    #[test]
    fn markdown_links_follow_a_rename() {
        let source = "[a](Old.md) ![b](Old.md#Part) [c](<Old.md>) `[d](Old.md)`\n\
                      [e](https://e.com/Old.md) [f](Other.md)\n\
                      ```\n[g](Old.md)\n```\n[h]: Old.md\n";
        assert_eq!(
            renamed(
                &[("Old.md", ""), ("Other.md", ""), ("src.md", source)],
                "Old.md",
                "sub/New (1).md"
            )
            .as_deref(),
            Some(
                "[a](sub/New%20%281%29.md) ![b](sub/New%20%281%29.md#Part) \
                 [c](<sub/New (1).md>) `[d](Old.md)`\n\
                 [e](https://e.com/Old.md) [f](Other.md)\n\
                 ```\n[g](Old.md)\n```\n[h]: sub/New%20%281%29.md\n"
            )
        );
    }

    #[test]
    fn relative_links_follow_the_note_they_are_in() {
        let notes = [
            ("a/src.md", "[x](../b/Other%20one.md) [[../b/Other one]]\n"),
            ("b/Other one.md", ""),
        ];
        assert_eq!(
            renamed(&notes, "a/src.md", "src.md").as_deref(),
            Some("[x](b/Other%20one.md) [[b/Other one]]\n")
        );
        assert_eq!(renamed(&notes, "a/src.md", "c/src.md"), None);
        assert_eq!(
            renamed(&notes, "b/Other one.md", "c/d/One.md").as_deref(),
            Some("[x](../c/d/One.md) [[c/d/One]]\n")
        );
    }

    #[test]
    fn a_folder_move_rewrites_only_links_that_name_the_folder() {
        let mut index = VaultIndex::new();
        insert(&mut index, "Old/Note.md", "[[Old/Peer]] [p](Peer.md)\n");
        insert(&mut index, "Old/Peer.md", "");
        insert(
            &mut index,
            "src.md",
            "[[Note]] [[Old/Note|n]] ![[Old/pic.png]] [n](Old/Note.md)\n",
        );
        assert!(index.insert_attachment("Old/pic.png"));
        let updates = plan_folder_move(&index, "Old/", "New/Deep/");
        let text = |note: &str| {
            updates
                .iter()
                .find(|update| update.note.as_str() == note)
                .map(|update| update.rewritten.as_str())
        };
        assert_eq!(
            text("src.md"),
            Some("[[Note]] [[New/Deep/Note|n]] ![[New/Deep/pic.png]] [n](New/Deep/Note.md)\n")
        );
        assert_eq!(
            text("Old/Note.md"),
            Some("[[New/Deep/Peer]] [p](Peer.md)\n")
        );
    }
}
