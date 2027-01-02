//! Models for the backlinks, outline, tags, bookmarks, and properties panes.
//!
//! These panes can be built from a metadata cache and a mention finder.
//! painit already has the parsed index, so this module derives the same rows
//! directly from [`VaultIndex`] and `Document` without a second cache. The
//! mention finder folds each note once, matches every candidate name in a
//! single pass, and maps folded offsets back to source bytes (ASCII needs no
//! table), which keeps the whole-word, outside-link behavior while avoiding a
//! regex dependency.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;

use aho_corasick::AhoCorasick;
use painit_core::{
    Bookmark, Document, Frontmatter, MetadataValue, NoteContent, NoteId, VaultIndex,
    settings::TypesConfig,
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
#[derive(Debug, Clone)]
pub struct MentionFinder {
    names: Vec<(String, NoteId)>,
    matcher: Option<AhoCorasick>,
}

impl Default for MentionFinder {
    fn default() -> Self {
        Self::from_names(Vec::new())
    }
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
        Self::from_names(names)
    }

    /// Builds a finder for every note's title and aliases.
    #[must_use]
    pub fn for_all(index: &VaultIndex) -> Self {
        let mut names = Vec::new();
        let mut seen = HashSet::new();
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
        Self::from_names(names)
    }

    fn from_names(names: Vec<(String, NoteId)>) -> Self {
        let matcher = AhoCorasick::new(names.iter().map(|(name, _)| name.as_str())).ok();
        Self { names, matcher }
    }

    /// Returns every whole-word occurrence outside frontmatter, links, URLs,
    /// and code.
    #[must_use]
    pub fn find(&self, text: &str) -> Vec<FoundMention> {
        if self.names.is_empty() {
            return Vec::new();
        }
        let Some(matcher) = &self.matcher else {
            return Vec::new();
        };
        // Fold once, then match every candidate name in a single pass. Link
        // and fence syntax is case-invariant, so matches inside them are
        // dropped before any source map is built; ASCII notes map folded
        // offsets straight back to the source without a per-byte table.
        let folded = fold_text(text);
        let split = painit_core::split_document(&folded);
        let body_start = split
            .frontmatter
            .map_or(0, |_| folded.len().saturating_sub(split.body.len()));
        let mut fenced: Option<Vec<Range<usize>>> = None;
        let mut candidates = Vec::new();
        for found in matcher.find_overlapping_iter(&folded) {
            let regions =
                fenced.get_or_insert_with(|| painit_core::text::fence::code_ranges(&folded));
            if found.start() < body_start
                || regions.iter().any(|region| region.contains(&found.start()))
                || inside_url(&folded, found.start())
                || inside_link(&folded, found.start())
            {
                continue;
            }
            candidates.push((
                found.pattern().as_usize(),
                found.start(),
                found.end().saturating_sub(found.start()),
            ));
        }
        if candidates.is_empty() {
            return Vec::new();
        }
        let source = SourceMap::new(text);
        let mut found: Vec<FoundMention> = Vec::new();
        let mut seen = HashSet::new();
        for (pattern, at, len) in candidates {
            let Some((_, note)) = self.names.get(pattern) else {
                continue;
            };
            let Some(range) = source.source_range(at, len) else {
                continue;
            };
            if !word_bounded(text, &range) {
                continue;
            }
            if seen.insert((note.clone(), range.start)) {
                found.push(FoundMention {
                    note: note.clone(),
                    range,
                });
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

/// Case-folds `text` into one lowercase string.
fn fold_text(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let mut folded = String::with_capacity(text.len());
    for character in text.chars() {
        for lower in character.to_lowercase() {
            folded.push(lower);
        }
    }
    folded
}

/// Maps folded byte offsets back to source byte ranges.
///
/// ASCII text folds byte-for-byte, so it needs no table at all.
struct SourceMap {
    source: Option<Vec<Range<usize>>>,
}

impl SourceMap {
    fn new(text: &str) -> Self {
        if text.is_ascii() {
            return Self { source: None };
        }
        let mut source = Vec::with_capacity(text.len());
        for (at, character) in text.char_indices() {
            let range = at..at.saturating_add(character.len_utf8());
            for lower in character.to_lowercase() {
                source.resize(source.len() + lower.len_utf8(), range.clone());
            }
        }
        Self {
            source: Some(source),
        }
    }

    fn source_range(&self, at: usize, len: usize) -> Option<Range<usize>> {
        let Some(source) = &self.source else {
            return Some(at..at.checked_add(len)?);
        };
        let first = source.get(at)?;
        let last = at
            .checked_add(len)?
            .checked_sub(1)
            .and_then(|last| source.get(last))?;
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

/// Whether `at` sits inside a bare or bracketed URL.
fn inside_url(text: &str, at: usize) -> bool {
    let ends = |character: char| character.is_whitespace() || matches!(character, '<' | '>' | '"');
    let start = text
        .get(..at)
        .and_then(|before| before.char_indices().rfind(|(_, c)| ends(*c)))
        .map_or(0, |(index, c)| index.saturating_add(c.len_utf8()));
    let token = text
        .get(start..)
        .and_then(|rest| rest.split(ends).next())
        .unwrap_or_default();
    let scheme = token.find("://").map(|colon| {
        token.get(..colon).map_or(colon, |head| {
            head.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+.-".contains(c))
                .len()
        })
    });
    scheme
        .into_iter()
        .chain(token.find("www."))
        .any(|url| at >= start.saturating_add(url))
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
    /// The context shown, trimmed: the line, or with more context the lines
    /// either side joined by newlines.
    pub text: String,
    /// The matched name's range inside `text`.
    pub ranges: Vec<Range<usize>>,
    /// Byte offset in the source note to reveal on click.
    pub offset: usize,
    /// The matched name's byte range in the source note.
    pub source_range: Range<usize>,
    /// The note the mention names. Incoming mentions name the target note;
    /// outgoing mentions name the note the source mentions.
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

impl MentionSection {
    /// Drops the mentions in notes `excluded` names.
    #[must_use]
    pub fn without(mut self, excluded: impl Fn(&NoteId) -> bool) -> Self {
        let mut dropped = 0;
        self.groups.retain(|group| {
            let keep = !excluded(&group.note);
            if !keep {
                dropped += group.matches.len();
            }
            keep
        });
        self.count = self.count.saturating_sub(dropped);
        self
    }
}

/// Finds unlinked mentions of `target` in every other note.
#[must_use]
pub fn unlinked_incoming(index: &VaultIndex, target: &NoteId) -> MentionSection {
    unlinked_incoming_with_context(index, target, false)
}

/// Finds unlinked mentions of `target`, optionally including the non-blank
/// lines directly above and below each match.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects the wider context without a wrapper type"
)]
pub fn unlinked_incoming_with_context(
    index: &VaultIndex,
    target: &NoteId,
    extra: bool,
) -> MentionSection {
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
            matches.push(mention_match(
                content,
                mention.range,
                Some(target.clone()),
                extra,
            ));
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
    unlinked_outgoing_with_context(index, source, false)
}

/// Finds unlinked outgoing mentions, optionally including the non-blank lines
/// directly above and below each match.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects the wider context without a wrapper type"
)]
pub fn unlinked_outgoing_with_context(
    index: &VaultIndex,
    source: &NoteId,
    extra: bool,
) -> Vec<MentionMatch> {
    let finder = MentionFinder::for_all(index);
    unlinked_outgoing_with_finder(index, source, extra, &finder)
}

/// Finds unlinked outgoing mentions using a finder already built for `index`.
#[must_use]
pub fn unlinked_outgoing_with_finder(
    index: &VaultIndex,
    source: &NoteId,
    extra: bool,
    finder: &MentionFinder,
) -> Vec<MentionMatch> {
    let Some(note) = index.note(source) else {
        return Vec::new();
    };
    let Some(content) = note.content().map(NoteContent::as_str) else {
        return Vec::new();
    };
    let mut matches: Vec<MentionMatch> = finder
        .find(content)
        .into_iter()
        .filter(|mention| &mention.note != source)
        .take(MAX_MENTIONS)
        .map(|mention| mention_match(content, mention.range, Some(mention.note), extra))
        .collect();
    matches.sort_by_key(|mention| mention.offset);
    matches
}

/// Builds a renderable mention from a source range.
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects the wider context without a wrapper type"
)]
fn mention_match(
    text: &str,
    range: Range<usize>,
    target: Option<NoteId>,
    extra: bool,
) -> MentionMatch {
    let (snippet, mapped) = context_text(text, range.clone(), extra);
    MentionMatch {
        text: snippet,
        ranges: std::iter::once(mapped).collect(),
        offset: range.start,
        source_range: range,
        target,
    }
}

/// Returns the trimmed context around `range` in `text`: its line, or with
/// `extra` also the non-blank line directly above and below. The second value
/// is `range` moved into the returned text.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects the wider context without a wrapper type"
)]
pub fn context_text(text: &str, range: Range<usize>, extra: bool) -> (String, Range<usize>) {
    let len = text.len();
    let clamp = |at: usize| {
        let mut at = at.min(len);
        while at > 0 && !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let range = clamp(range.start)..clamp(range.end.max(range.start));
    let line_start = |at: usize| text[..at].rfind('\n').map_or(0, |ix| ix + 1);
    let line_end = |at: usize| text[at..].find('\n').map_or(len, |ix| at + ix);
    let mut start = line_start(range.start);
    let mut end = line_end(range.end);
    if extra {
        if start > 0 {
            let before = line_start(start.saturating_sub(1));
            if !text[before..start].trim().is_empty() {
                start = before;
            }
        }
        if end < len {
            let after = line_end((end + 1).min(len));
            if !text[end..after].trim().is_empty() {
                end = after;
            }
        }
    }
    let mut out = String::new();
    let mut mapped = 0..0;
    let mut at = start;
    let slice = text.get(start..end).unwrap_or_default();
    for (index, line) in slice.split('\n').enumerate() {
        let body = line.trim_end_matches('\r');
        let lead = body.len() - body.trim_start().len();
        let trimmed = body.trim();
        if index > 0 {
            out.push('\n');
        }
        let base = out.len();
        let map = |point: usize| base + point.saturating_sub(at + lead).min(trimmed.len());
        if range.start >= at && range.start <= at + line.len() {
            mapped.start = map(range.start);
        }
        if range.end >= at && range.end <= at + line.len() {
            mapped.end = map(range.end);
        }
        out.push_str(trimmed);
        at = at.saturating_add(line.len()).saturating_add(1);
    }
    if mapped.end < mapped.start {
        mapped.end = mapped.start;
    }
    (out, mapped)
}

/// Returns the trimmed line `line` (one-based) of `text`, with the non-blank
/// lines directly above and below it when `extra` is true.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects the wider context without a wrapper type"
)]
pub fn line_context(text: &str, line: u32, extra: bool) -> Option<String> {
    let target = usize::try_from(line.saturating_sub(1)).ok()?;
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let body = *lines.get(target)?;
    if !extra {
        return Some(body.trim().to_owned());
    }
    let start = if target > 0
        && lines
            .get(target - 1)
            .is_some_and(|line| !line.trim().is_empty())
    {
        target - 1
    } else {
        target
    };
    let end = if lines
        .get(target + 1)
        .is_some_and(|line| !line.trim().is_empty())
    {
        target + 1
    } else {
        target
    };
    let context = lines.get(start..=end)?;
    Some(
        context
            .iter()
            .map(|line| line.trim())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Returns the link the Link button writes over an unlinked mention: the
/// target in the vault's link format, keeping the mentioned text as the alias
/// when it differs from the path part.
#[must_use]
#[allow(
    clippy::fn_params_excessive_bools,
    reason = "One flag selects Markdown or wikilink output"
)]
pub fn link_for_mention(
    index: &VaultIndex,
    target: &NoteId,
    source: &NoteId,
    mentioned: &str,
    format: painit_core::suggest::LinkFormat,
    markdown_links: bool,
) -> Option<String> {
    let target_note = index.note(target)?;
    let source_note = index.note(source)?;
    let path = painit_core::suggest::links::link_path(
        index,
        target_note.path().as_str(),
        source_note.path(),
        format,
    );
    if markdown_links {
        let dest = format!("{path}.md");
        Some(format!("[{mentioned}]({})", dest.replace(' ', "%20")))
    } else if path == mentioned {
        Some(format!("[[{path}]]"))
    } else {
        Some(format!("[[{path}|{mentioned}]]"))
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

/// Returns display rows for a note's frontmatter with `types.json` overrides.
///
/// A known type name on a key replaces the inferred kind; unknown
/// names and keys not in the file keep the inferred kind.
#[must_use]
pub fn property_rows_with_types(
    frontmatter: &Frontmatter,
    types: Option<&TypesConfig>,
) -> Vec<PropertyRow> {
    let mut rows = property_rows(frontmatter);
    if let Some(types) = types {
        for row in &mut rows {
            if let Some(kind) = types.property_type(&row.key).and_then(property_type_kind) {
                row.kind = kind;
            }
        }
    }
    rows
}

/// Maps a `types.json` type name to the pane's kind label.
#[must_use]
pub const fn property_type_kind(name: &str) -> Option<&'static str> {
    match name.as_bytes() {
        b"text" | b"file" | b"folder" | b"property" => Some("text"),
        b"multitext" | b"aliases" => Some("list"),
        b"number" => Some("number"),
        b"checkbox" => Some("bool"),
        b"date" => Some("date"),
        b"datetime" => Some("datetime"),
        b"tags" => Some("tags"),
        _ => None,
    }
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
#[must_use]
pub const fn metadata_kind(value: &MetadataValue) -> &'static str {
    match value {
        MetadataValue::Null => "empty",
        MetadataValue::Bool(_) => "bool",
        MetadataValue::Integer(_) | MetadataValue::Float(_) => "number",
        MetadataValue::String(_) => "text",
        MetadataValue::Sequence(_) => "list",
        MetadataValue::Mapping(_) => "object",
    }
}

/// One property key used across the vault, as the All properties pane lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultPropertyEntry {
    /// The key in lowercase, merging different casings.
    pub key: String,
    /// Notes whose frontmatter carries the key.
    pub count: usize,
    /// The key's inferred type label.
    pub kind: &'static str,
}

/// One link in a `.canvas` card that resolves to a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasBacklink {
    /// Vault-relative path of the canvas file.
    pub source: String,
    /// Display name of the canvas file.
    pub title: String,
    /// A line from a text card holding the link; `None` for a file card.
    pub snippet: Option<String>,
    /// The raw target as written in the card.
    pub link_text: String,
}

/// Aggregates every frontmatter property key in the vault, merging casings,
/// with the number of notes using it and its inferred type. Entries sort by
/// frequency high to low, then key case-insensitively.
#[must_use]
pub fn all_properties(index: &VaultIndex) -> Vec<VaultPropertyEntry> {
    all_properties_with_types(index, None)
}

/// Aggregates every frontmatter property key in the vault like
/// [`all_properties`], applying `types.json` overrides to each key's kind.
#[must_use]
pub fn all_properties_with_types(
    index: &VaultIndex,
    types: Option<&TypesConfig>,
) -> Vec<VaultPropertyEntry> {
    let mut rows: Vec<(String, VaultPropertyEntry)> = Vec::new();
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    let mut insert = |key: &str, kind: &'static str| {
        let lowered = key.to_lowercase();
        match at.get(&lowered) {
            Some(&position) => {
                if let Some((_, entry)) = rows.get_mut(position) {
                    entry.count = entry.count.saturating_add(1);
                }
            }
            None => {
                at.insert(lowered, rows.len());
                rows.push((
                    key.to_lowercase(),
                    VaultPropertyEntry {
                        key: key.to_owned(),
                        count: 1,
                        kind,
                    },
                ));
            }
        }
    };
    for note in index.notes() {
        let Some(content) = note.content().map(NoteContent::as_str) else {
            continue;
        };
        let split = painit_core::split_document(content);
        let Some(yaml) = split.frontmatter else {
            continue;
        };
        let Ok(frontmatter) = painit_core::parse_yaml(yaml) else {
            continue;
        };
        if frontmatter.title.is_some() {
            insert("title", "text");
        }
        if !frontmatter.aliases.is_empty() {
            insert("aliases", "list");
        }
        if !frontmatter.tags.is_empty() {
            insert("tags", "tags");
        }
        for (key, value) in &frontmatter.metadata {
            insert(key, metadata_kind(value));
        }
    }
    let mut out: Vec<VaultPropertyEntry> = rows.into_iter().map(|(_, entry)| entry).collect();
    if let Some(types) = types {
        for entry in &mut out {
            if let Some(kind) = types.property_type(&entry.key).and_then(property_type_kind) {
                entry.kind = kind;
            }
        }
    }
    out.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.key.to_lowercase().cmp(&right.key.to_lowercase()))
            .then_with(|| left.key.cmp(&right.key))
    });
    out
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

/// How the Tags pane orders its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TagSortOrder {
    /// Tag names A to Z.
    Alphabetical,
    /// Tag names Z to A, the exact reverse of alphabetical.
    AlphabeticalReverse,
    /// Most-used tags first, ties broken A to Z.
    #[default]
    Frequency,
    /// Least-used tags first, ties broken A to Z.
    FrequencyReverse,
}

impl TagSortOrder {
    /// The `workspace.json` spelling of the order.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alphabetical => "alphabetical",
            Self::AlphabeticalReverse => "alphabeticalReverse",
            Self::Frequency => "frequency",
            Self::FrequencyReverse => "frequencyReverse",
        }
    }

    /// Reads a stored order, defaulting to name order.
    #[must_use]
    pub fn from_config(value: Option<&str>) -> Self {
        match value {
            Some("alphabetical") => Self::Alphabetical,
            Some("alphabeticalReverse") => Self::AlphabeticalReverse,
            Some("frequencyReverse") => Self::FrequencyReverse,
            _ => Self::Frequency,
        }
    }

    /// The short label the Tags pane shows on its sort chips.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Alphabetical => "A\u{2192}Z",
            Self::AlphabeticalReverse => "Z\u{2192}A",
            Self::Frequency => "Freq\u{2193}",
            Self::FrequencyReverse => "Freq\u{2191}",
        }
    }
}

/// The deepest a tag path nests in the tree. The rest of a longer path stays
/// together in the leaf at this depth, so a tag of thousands of segments
/// neither recurses thousands of levels nor builds thousands of full paths.
const MAX_TAG_DEPTH: usize = 32;

/// Builds a `/`-separated tag tree from `(tag, count)` pairs.
#[must_use]
pub fn tag_tree(tags: impl IntoIterator<Item = (String, usize)>) -> Vec<TagNode> {
    let mut roots: BTreeMap<String, TagBuilder> = BTreeMap::new();
    for (tag, count) in tags {
        let mut segments: Vec<String> = tag
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect();
        if segments.len() > MAX_TAG_DEPTH {
            let tail = segments.split_off(MAX_TAG_DEPTH - 1).join("/");
            segments.push(tail);
        }
        let mut segments = segments.into_iter();
        let Some(first) = segments.next() else {
            continue;
        };
        let root = roots.entry(first).or_default();
        root.insert(segments, count);
    }
    finish_tag_nodes("", roots)
}

/// Keeps the tags whose path contains `query`, along with their descendants
/// and the ancestors needed to reach them. A leading `#` is ignored.
#[must_use]
pub fn filter_tag_tree(nodes: &[TagNode], query: &str) -> Vec<TagNode> {
    let query = query.trim().trim_start_matches('#').to_lowercase();
    if query.is_empty() {
        return nodes.to_vec();
    }
    nodes
        .iter()
        .filter_map(|node| {
            if node.full.to_lowercase().contains(&query)
                || node.name.to_lowercase().contains(&query)
            {
                return Some(node.clone());
            }
            let children = filter_tag_tree(&node.children, &query);
            (!children.is_empty()).then(|| TagNode {
                name: node.name.clone(),
                full: node.full.clone(),
                count: node.count,
                children,
            })
        })
        .collect()
}

/// Orders a tag tree in place at every depth.
pub fn sort_tag_tree(nodes: &mut [TagNode], order: TagSortOrder) {
    for node in nodes.iter_mut() {
        sort_tag_tree(&mut node.children, order);
    }
    nodes.sort_by(|left, right| {
        let by_name = left
            .name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name));
        match order {
            TagSortOrder::Alphabetical => by_name,
            TagSortOrder::AlphabeticalReverse => by_name.reverse(),
            TagSortOrder::Frequency => right.count.cmp(&left.count).then(by_name),
            TagSortOrder::FrequencyReverse => left.count.cmp(&right.count).then(by_name),
        }
    });
}

/// Flattens a tag tree depth-first for display.
#[must_use]
pub fn flatten_tag_tree(nodes: &[TagNode]) -> Vec<(usize, TagNode)> {
    fn visit(nodes: &[TagNode], depth: usize, out: &mut Vec<(usize, TagNode)>) {
        for node in nodes {
            out.push((depth, node.clone()));
            visit(&node.children, depth.saturating_add(1), out);
        }
    }
    let mut out = Vec::new();
    visit(nodes, 0, &mut out);
    out
}

#[derive(Debug, Default)]
struct TagBuilder {
    own: usize,
    children: BTreeMap<String, TagBuilder>,
}

impl TagBuilder {
    fn insert(&mut self, mut segments: impl Iterator<Item = String>, count: usize) {
        match segments.next() {
            Some(segment) => self
                .children
                .entry(segment)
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
    clippy::assert_is_empty,
    clippy::format_push_string,
    clippy::indexing_slicing,
    clippy::redundant_closure_for_method_calls,
    reason = "tests index fixtures they just asserted on"
)]
mod tests {
    use painit_core::settings::Bookmark;
    use painit_core::{Document, Frontmatter, MetadataValue, Note, NoteId, NotePath, VaultIndex};

    use painit_core::suggest::LinkFormat;

    use super::{
        MentionFinder, TagSortOrder, all_properties, all_properties_with_types, bookmark_key,
        bookmark_rows, context_text, filter_tag_tree, flatten_tag_tree, line_context,
        link_for_mention, outline, property_rows, property_rows_with_types, sort_tag_tree,
        tag_tree, unlinked_incoming, unlinked_incoming_with_context,
        unlinked_outgoing_with_context,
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
        let finder = MentionFinder::from_names(vec![("plan".to_owned(), id("plan.md"))]);
        let found = finder.find(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].range.clone()], "Plan");
    }

    #[test]
    fn mentions_skip_every_kind_of_code_fence() {
        let finder = MentionFinder::from_names(vec![("alpha".to_owned(), id("Alpha.md"))]);
        // A fence inside a callout.
        assert!(
            finder.find("> ```\n> Alpha\n> ```\n").is_empty(),
            "a quoted fence hides its body"
        );
        // A longer fence whose body shows a shorter one.
        assert!(
            finder.find("````md\n```\nAlpha\n```\n````\n").is_empty(),
            "a three-backtick example does not close a four-backtick fence"
        );
        // A fence inside a list item.
        assert!(
            finder.find("- ```\n  Alpha\n  ```\n").is_empty(),
            "a fence in a list item hides its body"
        );
        // An inline code span is not a fence.
        let text = "```x``` y\nAlpha\n";
        let found = finder.find(text);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(&text[found[0].range.clone()], "Alpha");
    }

    #[test]
    fn mentions_match_every_candidate_name_in_one_pass() {
        let finder = MentionFinder::from_names(vec![
            ("plan".to_owned(), id("plan.md")),
            ("roadmap".to_owned(), id("roadmap.md")),
        ]);
        let text = "Plan now, then the Roadmap later.";
        let found = finder.find(text);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(&text[found[0].range.clone()], "Plan");
        assert_eq!(found[0].note, id("plan.md"));
        assert_eq!(&text[found[1].range.clone()], "Roadmap");
        assert_eq!(found[1].note, id("roadmap.md"));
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
    fn types_json_overrides_inferred_property_kinds() {
        use painit_core::settings::TypesConfig;

        let frontmatter = Frontmatter {
            title: Some("Title".to_owned()),
            aliases: vec!["Alias".to_owned()],
            tags: vec!["rust".to_owned()],
            metadata: std::collections::BTreeMap::from([
                ("draft".to_owned(), MetadataValue::String("42".to_owned())),
                (
                    "published".to_owned(),
                    MetadataValue::String("2026-01-01".to_owned()),
                ),
                ("rating".to_owned(), MetadataValue::Integer(5)),
                ("topics".to_owned(), MetadataValue::String("a".to_owned())),
            ]),
        };
        let mut types = TypesConfig::default();
        for (key, kind) in [
            ("aliases", "aliases"),
            ("draft", "text"),
            ("published", "date"),
            ("rating", "checkbox"),
            ("topics", "multitext"),
        ] {
            types.types.insert(key.to_owned(), kind.to_owned());
        }
        let rows = property_rows_with_types(&frontmatter, Some(&types));
        let kinds: std::collections::BTreeMap<&str, &str> = rows
            .iter()
            .map(|row| (row.key.as_str(), row.kind))
            .collect();
        assert_eq!(kinds["aliases"], "list");
        assert_eq!(kinds["draft"], "text");
        assert_eq!(kinds["published"], "date");
        assert_eq!(kinds["rating"], "bool");
        assert_eq!(kinds["topics"], "list");
        assert_eq!(kinds["title"], "text");

        let mut unknown = TypesConfig::default();
        unknown
            .types
            .insert("rating".to_owned(), "rainbow".to_owned());
        let rows = property_rows_with_types(&frontmatter, Some(&unknown));
        let rating = rows
            .iter()
            .find(|row| row.key == "rating")
            .expect("rating row");
        assert_eq!(rating.kind, "number");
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
    fn a_deeply_nested_tag_stays_bounded() {
        let deep = "a/".repeat(20_000);
        let tree = tag_tree([(deep, 1)]);
        assert_eq!(tree.len(), 1);
        let root = &tree[0];
        assert_eq!(root.count, 1);
        let mut depth = 1;
        let mut leaf = root;
        while let Some(child) = leaf.children.first() {
            depth += 1;
            leaf = child;
        }
        assert!(depth <= 32, "the tree nests {depth} levels deep");
        // The rest of the path is one leaf, and the tree still walks.
        assert!(leaf.name.contains("a/a/"), "the tail stays in one leaf");
        assert!(root.full.len() < 100, "no full path is built past the cap");
        assert_eq!(flatten_tag_tree(&tree).len(), depth);
        let mut sorted = tree.clone();
        sort_tag_tree(&mut sorted, TagSortOrder::Frequency);
        sort_tag_tree(&mut sorted, TagSortOrder::Alphabetical);
        assert_eq!(filter_tag_tree(&sorted, "a").len(), 1);
    }

    #[test]
    fn tag_tree_filters_keeps_ancestors_and_sorts_by_count() {
        let mut tree = tag_tree([
            ("project".to_owned(), 1),
            ("project/painit".to_owned(), 2),
            ("rust".to_owned(), 4),
        ]);
        let filtered = filter_tag_tree(&tree, "#painit");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].full, "project");
        assert_eq!(filtered[0].children.len(), 1);
        assert_eq!(filtered[0].children[0].full, "project/painit");
        assert!(filter_tag_tree(&tree, "missing").is_empty());
        assert_eq!(filter_tag_tree(&tree, "  ").len(), 2);

        sort_tag_tree(&mut tree, TagSortOrder::Frequency);
        assert_eq!(
            tree.iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["rust", "project"]
        );
        sort_tag_tree(&mut tree, TagSortOrder::FrequencyReverse);
        assert_eq!(
            tree.iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["project", "rust"]
        );
        sort_tag_tree(&mut tree, TagSortOrder::Alphabetical);
        assert_eq!(tree[0].name, "project");
        sort_tag_tree(&mut tree, TagSortOrder::AlphabeticalReverse);
        assert_eq!(tree[0].name, "rust");

        sort_tag_tree(&mut tree, TagSortOrder::Alphabetical);
        let flat = flatten_tag_tree(&tree);
        assert_eq!(
            flat.iter()
                .map(|(depth, node)| (*depth, node.full.as_str()))
                .collect::<Vec<_>>(),
            [(0, "project"), (1, "project/painit"), (0, "rust")]
        );

        let mut tied = tag_tree([("project".to_owned(), 3), ("rust".to_owned(), 3)]);
        sort_tag_tree(&mut tied, TagSortOrder::Frequency);
        assert_eq!(
            tied.iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["project", "rust"]
        );
        sort_tag_tree(&mut tied, TagSortOrder::FrequencyReverse);
        assert_eq!(
            tied.iter()
                .map(|node| node.name.as_str())
                .collect::<Vec<_>>(),
            ["project", "rust"]
        );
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
    fn context_text_adds_adjacent_non_blank_lines_when_requested() {
        let text = "intro\n\nabove\n  the plan line\nbelow\n\nfar";
        let at = text.find("plan").expect("plan");
        let (line, range) = context_text(text, at..at + 4, false);
        assert_eq!(line, "the plan line");
        assert_eq!(&line[range], "plan");

        let (snippet, mapped) = context_text(text, at..at + 4, true);
        assert_eq!(snippet, "above\nthe plan line\nbelow");
        assert_eq!(&snippet[mapped], "plan");

        let far = text.find("far").expect("far");
        let (snippet, mapped) = context_text(text, far..far + 3, true);
        assert_eq!(snippet, "far");
        assert_eq!(&snippet[mapped], "far");
    }

    #[test]
    fn line_context_reads_trimmed_lines_and_their_neighbours() {
        let text = "one\n\ntwo\n  three  \nfour\n";
        assert_eq!(line_context(text, 4, false).as_deref(), Some("three"));
        assert_eq!(
            line_context(text, 4, true).as_deref(),
            Some("two\nthree\nfour")
        );
        assert_eq!(line_context(text, 99, true), None);
    }

    #[test]
    fn mentions_keep_their_source_range_and_wider_context() {
        let index = index_with(&[
            ("Alpha.md", "# Alpha\n"),
            (
                "Beta.md",
                "# Beta\n\nintro\n\nabove\nAlpha line\nbelow\n\nfar\n",
            ),
        ]);
        let alpha = id("Alpha.md");
        let section = unlinked_incoming_with_context(&index, &alpha, true);
        let mention = &section.groups[0].matches[0];
        assert_eq!(mention.text, "above\nAlpha line\nbelow");
        assert_eq!(mention.ranges.len(), 1);
        assert_eq!(&mention.text[mention.ranges[0].clone()], "Alpha");
        assert_eq!(mention.target.as_ref(), Some(&alpha));
        let beta = index.content(&id("Beta.md")).expect("beta body");
        assert_eq!(&beta[mention.source_range.clone()], "Alpha");

        let outgoing = unlinked_outgoing_with_context(&index, &id("Beta.md"), true);
        assert_eq!(outgoing.len(), 1);
        assert_eq!(&beta[outgoing[0].source_range.clone()], "Alpha");
    }

    #[test]
    fn link_for_mention_keeps_the_mention_text_as_alias_when_needed() {
        let index = index_with(&[("Alpha.md", "# Alpha\n"), ("Sub/Plan.md", "# Plan\n")]);
        let alpha = id("Alpha.md");
        let plan = id("Sub/Plan.md");
        assert_eq!(
            link_for_mention(&index, &plan, &alpha, "Plan", LinkFormat::Shortest, false).as_deref(),
            Some("[[Plan]]")
        );
        assert_eq!(
            link_for_mention(&index, &plan, &alpha, "plan", LinkFormat::Shortest, false).as_deref(),
            Some("[[Plan|plan]]")
        );
        assert_eq!(
            link_for_mention(&index, &plan, &alpha, "Plan", LinkFormat::Shortest, true).as_deref(),
            Some("[Plan](Plan.md)")
        );
    }

    #[test]
    fn all_properties_merges_casings_and_lists_counts_and_types() {
        let index = index_with(&[
            (
                "A.md",
                "---\ntitle: A\nstatus: done\npriority: 3\ntags:\n  - rust\n---\nbody\n",
            ),
            ("B.md", "---\nStatus: open\naliases: [Bee]\n---\nbody\n"),
        ]);
        let entries = all_properties(&index);
        let keys: Vec<(&str, usize, &str)> = entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.count, entry.kind))
            .collect();
        assert_eq!(
            keys,
            [
                ("status", 2, "text"),
                ("aliases", 1, "list"),
                ("priority", 1, "number"),
                ("tags", 1, "tags"),
                ("title", 1, "text"),
            ]
        );
    }

    #[test]
    fn types_json_overrides_all_properties_kinds() {
        use painit_core::settings::TypesConfig;

        let index = index_with(&[("A.md", "---\nrating: 5\nstatus: done\n---\nbody\n")]);
        let mut types = TypesConfig::default();
        types
            .types
            .insert("rating".to_owned(), "checkbox".to_owned());
        types
            .types
            .insert("status".to_owned(), "multitext".to_owned());
        let entries = all_properties_with_types(&index, Some(&types));
        let kinds: std::collections::BTreeMap<&str, &str> = entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.kind))
            .collect();
        assert_eq!(kinds["rating"], "bool");
        assert_eq!(kinds["status"], "list");
    }

    #[test]
    #[ignore = "timing benchmark; run with --release -- --ignored --nocapture"]
    fn mentions_scale_on_the_5000_note_fixture() {
        use std::time::Instant;

        const NOTE_COUNT: usize = 5_000;
        const FOLDERS: usize = 50;
        const LINKS_PER_NOTE: usize = 5;
        const TOPICS: [&str; 8] = [
            "rust", "linux", "garden", "music", "travel", "reading", "cooking", "work",
        ];

        fn note_name(index: usize) -> String {
            format!("note-{index:04}")
        }

        fn note_path(index: usize) -> String {
            format!("folder-{:02}/{}.md", index % FOLDERS, note_name(index))
        }

        // Mirrors the generated vault in `painit-core/tests/vault_5000.rs`.
        fn note_source(index: usize) -> String {
            let topic = TOPICS[index % TOPICS.len()];
            let mut source = format!(
                "---\ntags: [{topic}, generated]\naliases: [alias-{index:04}]\n---\n\
                 # {name}\n\nIntro for {name} about {topic}. Unique token uniq{index:04}x.\n\n",
                name = note_name(index),
            );
            for section in 0..4 {
                source.push_str(&format!("## Section {section}\n\n"));
                for line in 0..5 {
                    source.push_str(&format!(
                        "Line {line} of section {section} in {name} covers shared vault text and #{topic}.\n",
                        name = note_name(index),
                    ));
                }
                source.push('\n');
            }
            source.push_str("## Links\n\n");
            if index != 0 {
                source.push_str("- [[note-0000]] is the hub\n");
            }
            for link in 1..LINKS_PER_NOTE {
                let target = 1 + (index * 7 + link * 13) % (NOTE_COUNT - 1);
                source.push_str(&format!(
                    "- see [[{}#Section {}]]\n",
                    note_name(target),
                    link % 4
                ));
            }
            source.push_str(&format!("- missing [[ghost-{index:04}]]\n"));
            source
        }

        let mut index = VaultIndex::new();
        for at in 0..NOTE_COUNT {
            let path = NotePath::parse(&note_path(at)).expect("path");
            let source = note_source(at);
            let document = Document::parse(&source, path.title());
            let note = Note::new(path.clone(), painit_core::NoteContent::new(source));
            index.upsert_note(&note, &document).expect("index");
        }
        let hub = NoteId::from_path(&NotePath::parse("folder-00/note-0000.md").expect("path"));
        let other = NoteId::from_path(&NotePath::parse("folder-34/note-1234.md").expect("path"));

        let start = Instant::now();
        let incoming_hub = unlinked_incoming(&index, &hub);
        let incoming_hub_time = start.elapsed();
        let start = Instant::now();
        let incoming_other = unlinked_incoming(&index, &other);
        let incoming_other_time = start.elapsed();
        let start = Instant::now();
        let outgoing = unlinked_outgoing_with_context(&index, &other, false);
        let outgoing_time = start.elapsed();
        let start = Instant::now();
        let finder = MentionFinder::for_all(&index);
        let finder_time = start.elapsed();

        let content = index.content(&other).expect("content");
        let start = Instant::now();
        let outgoing_direct = finder.find(content);
        let direct_time = start.elapsed();
        assert_eq!(
            outgoing_direct
                .iter()
                .filter(|mention| mention.note != other)
                .count(),
            outgoing.len()
        );
        println!(
            "mentions on 5000 notes: incoming hub {incoming_hub_time:?} ({} matches), \
             incoming note-1234 {incoming_other_time:?} ({} matches), \
             outgoing note-1234 {outgoing_time:?} ({} matches; finder {finder_time:?} + find {direct_time:?})",
            incoming_hub.count,
            incoming_other.count,
            outgoing.len()
        );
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

#[cfg(test)]
mod mention_tests {
    use super::{MentionFinder, NoteId, push_name};

    #[test]
    fn mentions_skip_frontmatter_and_urls() {
        let note = NoteId::new("Project.md").expect("note id");
        let mut names = Vec::new();
        push_name(&mut names, "Project", &note);
        let finder = MentionFinder::from_names(names);
        let text = "---\ntags: [project]\n---\nhttps://example.com/project\n\
                    <https://project.dev> www.project.org x (https://a.b/c_(project))\n\
                    The project.\n";
        let found = finder.find(text);
        let starts: Vec<usize> = found.iter().map(|mention| mention.range.start).collect();
        assert_eq!(starts, vec![text.rfind("project").expect("body mention")]);
    }
}
