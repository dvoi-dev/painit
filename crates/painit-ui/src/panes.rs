// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Models for the backlinks, outline, tags, bookmarks, and properties panes.
//!
//! Scoria's panes (MIT, (c) 2026 ragtux) build these from a metadata cache and a
//! regex-backed mention finder. painit already has the parsed index, so this
//! module derives the same rows directly from [`VaultIndex`] and `Document`
//! without a second cache. The mention finder scans Unicode-folded text with a
//! source-byte map instead of compiling a regex per vault, which keeps the
//! whole-word, outside-link behavior while avoiding the `regex` dependency.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use painit_core::{
    Bookmark, Document, Frontmatter, MetadataValue, NoteContent, NoteId, VaultIndex,
};

/// The most unlinked mentions one section lists.
pub const MAX_MENTIONS: usize = 200;

// ---------------------------------------------------------------------------
// Unlinked mentions
// ---------------------------------------------------------------------------

/// One occurrence of a note name outside a link or code span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMention {
    /// The note the matched name belongs to.
    pub note: NoteId,
    /// Byte range of the name in the source text.
    pub range: Range<usize>,
}

/// A matcher for note titles and aliases.
#[derive(Debug, Clone, Default)]
pub struct MentionFinder {
    names: Vec<(String, NoteId)>,
}

impl MentionFinder {
    /// Builds a finder for one note's title and aliases.
    #[must_use]
    pub fn for_target(index: &VaultIndex, target: &NoteId) -> Self {
        let Some(note) = index.note(target) else {
            return Self::default();
        };
        let mut names = Vec::new();
        push_name(&mut names, note.title(), target);
        for alias in note.aliases() {
            push_name(&mut names, alias, target);
        }
        Self { names }
    }

    /// Builds a finder for every note's title and aliases.
    #[must_use]
    pub fn for_all(index: &VaultIndex) -> Self {
        let mut names = Vec::new();
        let mut seen = BTreeSet::new();
        for note in index.notes() {
            for name in
                std::iter::once(note.title()).chain(note.aliases().iter().map(String::as_str))
            {
                let folded = name.trim().to_lowercase();
                if folded.chars().count() < 2 || !seen.insert(folded.clone()) {
                    continue;
                }
                names.push((folded, note.id().clone()));
            }
        }
        Self { names }
    }

    /// Returns every whole-word occurrence outside `[[links]]` and code.
    #[must_use]
    pub fn find(&self, text: &str) -> Vec<FoundMention> {
        if self.names.is_empty() {
            return Vec::new();
        }
        let folded = FoldedText::new(text);
        let fenced = fenced_ranges(text);
        let mut found: Vec<FoundMention> = Vec::new();
        let mut seen = BTreeSet::new();
        for (name, note) in &self.names {
            for (at, _) in folded.folded.match_indices(name) {
                let Some(range) = folded.source_range(at, name.len()) else {
                    continue;
                };
                if !word_bounded(text, &range) || inside_link(text, range.start) {
                    continue;
                }
                if fenced.iter().any(|region| region.contains(&range.start)) {
                    continue;
                }
                if seen.insert((note.clone(), range.start)) {
                    found.push(FoundMention {
                        note: note.clone(),
                        range,
                    });
                }
            }
        }
        found.sort_by(|left, right| {
            left.range
                .start
                .cmp(&right.range.start)
                .then_with(|| left.note.cmp(&right.note))
        });
        found
    }
}

/// Adds one name when it is long enough to be meaningful.
fn push_name(names: &mut Vec<(String, NoteId)>, name: &str, note: &NoteId) {
    let folded = name.trim().to_lowercase();
    if folded.chars().count() >= 2 && !names.iter().any(|(existing, _)| existing == &folded) {
        names.push((folded, note.clone()));
    }
}

/// Case-folded text paired with the source byte range of every folded byte.
struct FoldedText {
    folded: String,
    source: Vec<Range<usize>>,
}

impl FoldedText {
    fn new(text: &str) -> Self {
        let mut folded = String::with_capacity(text.len());
        let mut source = Vec::with_capacity(text.len());
        for (at, character) in text.char_indices() {
            for lower in character.to_lowercase() {
                folded.push(lower);
            }
            source.resize(folded.len(), at..at.saturating_add(character.len_utf8()));
        }
        Self { folded, source }
    }

    fn source_range(&self, at: usize, len: usize) -> Option<Range<usize>> {
        let first = self.source.get(at)?;
        let last = at
            .checked_add(len)?
            .checked_sub(1)
            .and_then(|last| self.source.get(last))?;
        Some(first.start..last.end)
    }
}

/// Returns whether the range stands on word boundaries.
fn word_bounded(text: &str, range: &Range<usize>) -> bool {
    let before = text
        .get(..range.start)
        .and_then(|text| text.chars().next_back());
    let after = text.get(range.end..).and_then(|text| text.chars().next());
    before.is_none_or(|character| !is_word_char(character))
        && after.is_none_or(|character| !is_word_char(character))
}

/// Returns whether `character` may be part of a name.
fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// Returns byte ranges covered by fenced code blocks.
fn fenced_ranges(text: &str) -> Vec<Range<usize>> {
    let mut regions = Vec::new();
    let mut open: Option<(u8, usize)> = None;
    let mut offset: usize = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let marker = trimmed.bytes().next();
        let len = trimmed
            .bytes()
            .take_while(|byte| Some(*byte) == marker)
            .count();
        if len >= 3 && matches!(marker, Some(b'`' | b'~')) {
            match open {
                Some((open_marker, start)) if open_marker == marker.unwrap_or(open_marker) => {
                    regions.push(start..offset.saturating_add(line.len()));
                    open = None;
                }
                None => open = Some((marker.unwrap_or(b'`'), offset)),
                Some(_) => {}
            }
        }
        offset = offset.saturating_add(line.len());
    }
    if let Some((_, start)) = open {
        regions.push(start..text.len());
    }
    regions
}

/// Whether `at` sits inside a wikilink, markdown link text, destination, or
/// inline code span on its line.
fn inside_link(text: &str, at: usize) -> bool {
    let line_start = text
        .get(..at)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |ix| ix + 1);
    let line_end = text
        .get(at..)
        .and_then(|after| after.find('\n'))
        .map_or(text.len(), |ix| at.saturating_add(ix));
    let Some(line) = text.get(line_start..line_end) else {
        return false;
    };
    let at = at.saturating_sub(line_start);
    inside_link_on_line(line, at)
}

/// The line-local implementation of [`inside_link`].
fn inside_link_on_line(line: &str, at: usize) -> bool {
    let before = line.get(..at).unwrap_or_default();
    let after = line.get(at..).unwrap_or_default();
    if let Some(open) = before.rfind("[[")
        && !before.get(open..).unwrap_or_default().contains("]]")
        && after.contains("]]")
    {
        return true;
    }
    if before.matches('`').count() % 2 == 1 && after.contains('`') {
        return true;
    }
    if let Some(open) = before.rfind('[')
        && !before.get(open..).unwrap_or_default().contains(']')
        && after.contains("](")
    {
        return true;
    }
    if let Some(open) = before.rfind("](")
        && !before.get(open..).unwrap_or_default().contains(')')
        && after.contains(')')
    {
        return true;
    }
    false
}

/// One unlinked mention with the line it sits on, ready to render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionMatch {
    /// The line, trimmed.
    pub text: String,
    /// The matched name's range inside `text`.
    pub ranges: Vec<Range<usize>>,
    /// Byte offset in the source note to reveal on click.
    pub offset: usize,
    /// For outgoing mentions, the note the name belongs to.
    pub target: Option<NoteId>,
}

/// One note's unlinked mentions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MentionGroup {
    /// The note that contains the mentions.
    pub note: NoteId,
    /// Display label for that note.
    pub label: String,
    /// Matches in document order.
    pub matches: Vec<MentionMatch>,
}

/// The unlinked-mentions section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MentionSection {
    /// One group per note.
    pub groups: Vec<MentionGroup>,
    /// Total matches before the cap.
    pub count: usize,
    /// Whether matches were dropped at [`MAX_MENTIONS`].
    pub capped: bool,
}

/// Finds unlinked mentions of `target` in every other note.
#[must_use]
pub fn unlinked_incoming(index: &VaultIndex, target: &NoteId) -> MentionSection {
    let finder = MentionFinder::for_target(index, target);
    let mut groups: Vec<MentionGroup> = Vec::new();
    let mut count = 0_usize;
    for note in index.notes().filter(|note| note.id() != target) {
        let Some(content) = note.content().map(NoteContent::as_str) else {
            continue;
        };
        let found = finder.find(content);
        if found.is_empty() {
            continue;
        }
        let mut matches = Vec::new();
        for mention in found {
            if count >= MAX_MENTIONS {
                break;
            }
            matches.push(mention_match(content, mention.range, None));
            count = count.saturating_add(1);
        }
        if !matches.is_empty() {
            groups.push(MentionGroup {
                note: note.id().clone(),
                label: note.title().to_owned(),
                matches,
            });
        }
    }
    let total = groups.iter().map(|group| group.matches.len()).sum();
    MentionSection {
        groups,
        count: total,
        capped: total >= MAX_MENTIONS,
    }
}

/// Finds names in `source` that point at other notes but are not linked.
#[must_use]
pub fn unlinked_outgoing(index: &VaultIndex, source: &NoteId) -> Vec<MentionMatch> {
    let Some(note) = index.note(source) else {
        return Vec::new();
    };
    let Some(content) = note.content().map(NoteContent::as_str) else {
        return Vec::new();
    };
    let finder = MentionFinder::for_all(index);
    let mut matches: Vec<MentionMatch> = finder
        .find(content)
        .into_iter()
        .filter(|mention| &mention.note != source)
        .take(MAX_MENTIONS)
        .map(|mention| mention_match(content, mention.range, Some(mention.note)))
        .collect();
    matches.sort_by_key(|mention| mention.offset);
    matches
}

/// Builds a renderable mention from a source range.
fn mention_match(text: &str, range: Range<usize>, target: Option<NoteId>) -> MentionMatch {
    let line_start = text
        .get(..range.start)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |ix| ix + 1);
    let line_end = text
        .get(range.end..)
        .and_then(|after| after.find('\n'))
        .map_or(text.len(), |ix| range.end.saturating_add(ix));
    let line = text.get(line_start..line_end).unwrap_or_default();
    let trimmed = line.trim();
    let trim_start = line.len().saturating_sub(line.trim_start().len());
    let start = range
        .start
        .saturating_sub(line_start)
        .saturating_sub(trim_start);
    let end = range
        .end
        .saturating_sub(line_start)
        .saturating_sub(trim_start);
    let start = start.min(trimmed.len());
    let end = end.min(trimmed.len()).max(start);
    MentionMatch {
        text: trimmed.to_owned(),
        ranges: std::iter::once(start..end).collect(),
        offset: range.start,
        target,
    }
}

// ---------------------------------------------------------------------------
// Outline and properties
// ---------------------------------------------------------------------------

/// One heading in the outline pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    /// Heading depth from 1 to 6.
    pub level: u8,
    /// Heading text.
    pub text: String,
    /// One-based source line.
    pub line: u32,
}

/// Returns the note outline in document order.
#[must_use]
pub fn outline(document: &Document) -> Vec<OutlineEntry> {
    document
        .headings
        .iter()
        .map(|heading| OutlineEntry {
            level: heading.level.number(),
            text: heading.text.clone(),
            line: heading.line,
        })
        .collect()
}

/// One frontmatter row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyRow {
    /// The YAML key.
    pub key: String,
    /// The displayed value.
    pub value: String,
    /// A short type label for the row gutter.
    pub kind: &'static str,
}

/// Returns display rows for a note's frontmatter, typed keys first.
#[must_use]
pub fn property_rows(frontmatter: &Frontmatter) -> Vec<PropertyRow> {
    let mut rows = Vec::new();
    if let Some(title) = &frontmatter.title {
        rows.push(PropertyRow {
            key: "title".to_owned(),
            value: title.clone(),
            kind: "text",
        });
    }
    if !frontmatter.aliases.is_empty() {
        rows.push(PropertyRow {
            key: "aliases".to_owned(),
            value: frontmatter.aliases.join(", "),
            kind: "list",
        });
    }
    if !frontmatter.tags.is_empty() {
        rows.push(PropertyRow {
            key: "tags".to_owned(),
            value: frontmatter
                .tags
                .iter()
                .map(|tag| format!("#{tag}"))
                .collect::<Vec<_>>()
                .join(" "),
            kind: "tags",
        });
    }
    for (key, value) in &frontmatter.metadata {
        rows.push(PropertyRow {
            key: key.clone(),
            value: metadata_text(value),
            kind: metadata_kind(value),
        });
    }
    rows
}

/// Renders a metadata value compactly.
fn metadata_text(value: &MetadataValue) -> String {
    match value {
        MetadataValue::Null => String::new(),
        MetadataValue::Bool(value) => value.to_string(),
        MetadataValue::Integer(value) => value.to_string(),
        MetadataValue::Float(value) => value.to_string(),
        MetadataValue::String(value) => value.clone(),
        MetadataValue::Sequence(values) => values
            .iter()
            .map(metadata_text)
            .collect::<Vec<_>>()
            .join(", "),
        MetadataValue::Mapping(values) => values
            .iter()
            .map(|(key, value)| format!("{key}: {}", metadata_text(value)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Returns the gutter label for a metadata value.
const fn metadata_kind(value: &MetadataValue) -> &'static str {
    match value {
        MetadataValue::Null => "empty",
        MetadataValue::Bool(_) => "bool",
        MetadataValue::Integer(_) | MetadataValue::Float(_) => "number",
        MetadataValue::String(_) => "text",
        MetadataValue::Sequence(_) => "list",
        MetadataValue::Mapping(_) => "object",
    }
}

// ---------------------------------------------------------------------------
// Tags tree
// ---------------------------------------------------------------------------

/// One tag tree node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagNode {
    /// Segment name shown at this depth.
    pub name: String,
    /// Full tag path (`project/painit`).
    pub full: String,
    /// Notes carrying this tag or a child tag.
    pub count: usize,
    /// Child segments in name order.
    pub children: Vec<TagNode>,
}

/// Builds a `/`-separated tag tree from `(tag, count)` pairs.
#[must_use]
pub fn tag_tree(tags: impl IntoIterator<Item = (String, usize)>) -> Vec<TagNode> {
    let mut roots: BTreeMap<String, TagBuilder> = BTreeMap::new();
    for (tag, count) in tags {
        let mut segments = tag.split('/').filter(|segment| !segment.is_empty());
        let Some(first) = segments.next() else {
            continue;
        };
        let root = roots.entry(first.to_owned()).or_default();
        root.insert(segments, count);
    }
    finish_tag_nodes("", roots)
}

#[derive(Debug, Default)]
struct TagBuilder {
    own: usize,
    children: BTreeMap<String, TagBuilder>,
}

impl TagBuilder {
    fn insert<'a>(&mut self, mut segments: impl Iterator<Item = &'a str>, count: usize) {
        match segments.next() {
            Some(segment) => self
                .children
                .entry(segment.to_owned())
                .or_default()
                .insert(segments, count),
            None => self.own = self.own.saturating_add(count),
        }
    }

    fn total(&self) -> usize {
        self.own
            .saturating_add(self.children.values().map(TagBuilder::total).sum())
    }
}

/// Converts the builder tree into display nodes.
fn finish_tag_nodes(parent: &str, children: BTreeMap<String, TagBuilder>) -> Vec<TagNode> {
    children
        .into_iter()
        .map(|(name, builder)| {
            let full = if parent.is_empty() {
                name.clone()
            } else {
                format!("{parent}/{name}")
            };
            TagNode {
                count: builder.total(),
                children: finish_tag_nodes(&full, builder.children),
                name,
                full,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Bookmarks
// ---------------------------------------------------------------------------

/// One visible bookmark row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkRow {
    /// Index path into groups.
    pub at: Vec<usize>,
    /// Stable fold key.
    pub key: String,
    /// Nesting depth.
    pub depth: usize,
    /// The bookmark.
    pub item: Bookmark,
    /// Whether a group has members.
    pub has_children: bool,
    /// Whether a group is folded.
    pub collapsed: bool,
}

/// Returns the stable fold key for a bookmark at `at`.
#[must_use]
pub fn bookmark_key(at: &[usize], item: &Bookmark) -> String {
    let path = at
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join("/");
    format!("{path}:{}", item.ctime())
}

/// Flattens the bookmark tree, honoring folds and a case-insensitive filter.
#[must_use]
pub fn bookmark_rows(
    items: &[Bookmark],
    collapsed: &BTreeSet<String>,
    query: &str,
) -> Vec<BookmarkRow> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut at = Vec::new();
    walk_bookmarks(items, &mut at, 0, collapsed, &query, &mut rows);
    rows
}

/// Recursively appends visible rows.
fn walk_bookmarks(
    items: &[Bookmark],
    at: &mut Vec<usize>,
    depth: usize,
    collapsed: &BTreeSet<String>,
    query: &str,
    rows: &mut Vec<BookmarkRow>,
) -> bool {
    let mut any = false;
    for (index, item) in items.iter().enumerate() {
        at.push(index);
        let key = bookmark_key(at, item);
        let members = if item.kind() == "group" {
            item.items()
        } else {
            Vec::new()
        };
        let folded = query.is_empty() && collapsed.contains(&key);
        let row_index = rows.len();
        rows.push(BookmarkRow {
            at: at.clone(),
            key: key.clone(),
            depth,
            item: item.clone(),
            has_children: !members.is_empty(),
            collapsed: folded,
        });
        let child_match = item.kind() == "group"
            && !folded
            && walk_bookmarks(
                &members,
                at,
                depth.saturating_add(1),
                collapsed,
                query,
                rows,
            );
        let matches =
            query.is_empty() || item.display_title().to_lowercase().contains(query) || child_match;
        if matches {
            any = true;
        } else {
            rows.truncate(row_index);
        }
        at.pop();
    }
    any
}

/// Returns the glyph shown for a bookmark kind.
#[must_use]
pub fn bookmark_icon(kind: &str) -> &'static str {
    match kind {
        "file" => "◇",
        "folder" => "▸",
        "search" => "⌕",
        "graph" => "◉",
        "url" => "↗",
        "group" => "▾",
        _ => "•",
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index fixtures they just asserted on"
)]
mod tests {
    use painit_core::settings::Bookmark;
    use painit_core::{Document, Frontmatter, MetadataValue, Note, NoteId, NotePath, VaultIndex};

    use super::{
        MentionFinder, bookmark_key, bookmark_rows, outline, property_rows, tag_tree,
        unlinked_incoming,
    };

    fn id(path: &str) -> NoteId {
        NoteId::new(path).expect("note id")
    }

    fn index_with(notes: &[(&str, &str)]) -> VaultIndex {
        let mut index = VaultIndex::new();
        for (path, source) in notes {
            let path = NotePath::parse(path).expect("note path");
            let note = Note::new(path.clone(), painit_core::NoteContent::new(*source));
            let document = Document::parse(source, note.title());
            index.upsert_note(&note, &document).expect("index note");
        }
        index
    }

    #[test]
    fn mentions_are_whole_words_outside_links_and_code() {
        let text = "Plan is here.\nSee [[Plan]] and `Plan`.\nAlso Plans and other words.";
        let finder = MentionFinder {
            names: vec![("plan".to_owned(), id("plan.md"))],
        };
        let found = finder.find(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].range.clone()], "Plan");
    }

    #[test]
    fn unlinked_incoming_groups_by_note_and_skips_the_target() {
        let index = index_with(&[
            ("Alpha.md", "# Alpha\n\nAlpha is mentioned here."),
            ("Beta.md", "# Beta\n\nNothing."),
            ("Gamma.md", "# Gamma\n\nAlpha once more."),
        ]);
        let alpha = id("Alpha.md");
        let section = unlinked_incoming(&index, &alpha);
        assert_eq!(section.groups.len(), 1);
        assert_eq!(section.count, 1);
        assert!(
            section
                .groups
                .iter()
                .all(|group| group.matches[0].ranges[0].start < group.matches[0].text.len())
        );
    }

    #[test]
    fn outline_preserves_levels_and_lines() {
        let document = Document::parse("# One\ntext\n## Two\n", "Note");
        let entries = outline(&document);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].level, 1);
        assert_eq!(entries[1].level, 2);
        assert_eq!(entries[1].line, 3);
    }

    #[test]
    fn properties_show_typed_and_metadata_rows() {
        let frontmatter = Frontmatter {
            title: Some("Title".to_owned()),
            aliases: vec!["Alias".to_owned()],
            tags: vec!["rust".to_owned()],
            metadata: std::collections::BTreeMap::from([(
                "rating".to_owned(),
                MetadataValue::Integer(5),
            )]),
        };
        let rows = property_rows(&frontmatter);
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["title", "aliases", "tags", "rating"]);
        assert_eq!(rows[3].kind, "number");
    }

    #[test]
    fn tag_tree_nests_segments_and_sums_counts() {
        let tree = tag_tree([
            ("project".to_owned(), 1),
            ("project/painit".to_owned(), 2),
            ("rust".to_owned(), 3),
        ]);
        let project = tree
            .iter()
            .find(|node| node.name == "project")
            .expect("project node");
        assert_eq!(project.count, 3);
        assert_eq!(project.children[0].full, "project/painit");
        assert_eq!(tree.len(), 2);
    }

    #[test]
    fn bookmark_rows_respect_folds_and_filter() {
        let mut group = Bookmark::group(Some("Group"), Vec::new(), 2);
        group.set_items(vec![Bookmark::file("Alpha.md", None, None, 1)]);
        let items = vec![group, Bookmark::file("Beta.md", None, None, 3)];
        let rows = bookmark_rows(&items, &std::collections::BTreeSet::new(), "");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].depth, 1);

        let collapsed = std::collections::BTreeSet::from([bookmark_key(&[0], &items[0])]);
        let folded = bookmark_rows(&items, &collapsed, "");
        assert_eq!(folded.len(), 2);

        let filtered = bookmark_rows(&items, &std::collections::BTreeSet::new(), "alph");
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[1].item.path(), Some("Alpha.md"));
    }

    #[test]
    fn unlinked_mentions_skip_unloaded_notes() {
        let path_a = NotePath::parse("Alpha.md").expect("alpha path");
        let path_b = NotePath::parse("Beta.md").expect("beta path");
        let content_a = painit_core::NoteContent::new("# Alpha\n");
        let doc_a = Document::parse(content_a.as_str(), "Alpha");
        let len_a = u64::try_from(content_a.as_str().len()).expect("len fits u64");
        let cached_a = painit_core::CachedNote::from_document(
            path_a,
            painit_core::FileFingerprint::unknown(len_a),
            content_a.digest(),
            len_a,
            &doc_a,
        );
        let content_b = painit_core::NoteContent::new("# Beta\n\nAlpha is mentioned here.\n");
        let doc_b = Document::parse(content_b.as_str(), "Beta");
        let len_b = u64::try_from(content_b.as_str().len()).expect("len fits u64");
        let cached_b = painit_core::CachedNote::from_document(
            path_b,
            painit_core::FileFingerprint::unknown(len_b),
            content_b.digest(),
            len_b,
            &doc_b,
        );
        let mut index = VaultIndex::from_cached(vec![cached_a, cached_b], &[]).expect("index");
        let alpha = id("Alpha.md");
        let beta = id("Beta.md");

        assert_eq!(unlinked_incoming(&index, &alpha).count, 0);
        assert_eq!(super::unlinked_outgoing(&index, &beta), Vec::new());

        assert!(index.hydrate_content(&beta, content_b));
        assert_eq!(unlinked_incoming(&index, &alpha).count, 1);
        assert_eq!(super::unlinked_outgoing(&index, &beta).len(), 1);
    }
}
