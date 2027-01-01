//! Vault health checks: broken wikilinks, orphan notes, unused attachments,
//! and malformed frontmatter.
//!
//! The analysis is pure: it reads the in-memory [`VaultIndex`] plus a map of
//! note sources and never touches the filesystem, so the same code runs in
//! headless tests and on a background worker in the desktop app.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::attachments::percent_decode;
use crate::frontmatter::{parse_yaml, split_document};
use crate::index::{ResolvedTarget, VaultIndex};
use crate::markdown::{FenceState, WikiLink, parse_wikilink_body};
use crate::note::NoteId;

/// Category of one vault health finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagnosticKind {
    /// A `[[wikilink]]` or embed that resolves to no note or attachment.
    BrokenLink,
    /// A note with no incoming links from any other note.
    OrphanNote,
    /// A non-Markdown attachment no note links or embeds.
    UnusedAttachment,
    /// A note whose YAML frontmatter is malformed or unterminated.
    InvalidFrontmatter,
}

impl DiagnosticKind {
    /// Every kind in report order.
    pub const ALL: [Self; 4] = [
        Self::BrokenLink,
        Self::OrphanNote,
        Self::UnusedAttachment,
        Self::InvalidFrontmatter,
    ];

    /// Returns a short human-readable label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::BrokenLink => "Broken link",
            Self::OrphanNote => "Orphan note",
            Self::UnusedAttachment => "Unused attachment",
            Self::InvalidFrontmatter => "Invalid frontmatter",
        }
    }
}

impl fmt::Display for DiagnosticKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One finding reported by [`diagnose_vault`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultDiagnostic {
    /// Category of the finding.
    pub kind: DiagnosticKind,
    /// Vault-relative path of the note or attachment the finding belongs to.
    pub path: String,
    /// Human-readable detail, such as the unresolved link target.
    pub message: String,
    /// One-based source line when the finding is tied to a line.
    pub line: Option<u32>,
}

/// Result of a vault health check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultHealth {
    issues: Vec<VaultDiagnostic>,
}

impl VaultHealth {
    /// Returns every finding in deterministic order.
    #[must_use]
    pub fn issues(&self) -> &[VaultDiagnostic] {
        &self.issues
    }

    /// Returns how many findings of `kind` were reported.
    #[must_use]
    pub fn count(&self, kind: DiagnosticKind) -> usize {
        self.issues
            .iter()
            .filter(|issue| issue.kind == kind)
            .count()
    }

    /// Returns whether the vault has no findings.
    #[must_use]
    pub const fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }

    /// Returns the total number of findings.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.issues.len()
    }
}

/// Checks a vault index and its note sources for common health problems.
///
/// `contents` holds raw Markdown keyed by [`NoteId`]; notes missing from the
/// map are still checked for links, orphans, and attachment usage, but their
/// frontmatter cannot be validated.
#[must_use]
pub fn diagnose_vault(index: &VaultIndex, contents: &BTreeMap<NoteId, String>) -> VaultHealth {
    diagnose_vault_with_attachments(index, contents, &BTreeMap::new())
}

/// Checks a vault index, note sources, and text attachment sources for common
/// health problems.
///
/// `attachment_contents` holds readable non-Markdown files keyed by
/// vault-relative path, typically `.canvas` and `.base` files. References from
/// those files count as attachment usage just like references from notes.
#[must_use]
pub fn diagnose_vault_with_attachments(
    index: &VaultIndex,
    contents: &BTreeMap<NoteId, String>,
    attachment_contents: &BTreeMap<String, String>,
) -> VaultHealth {
    let mut issues = Vec::new();
    let mut used_attachments = BTreeSet::new();

    for note in index.notes() {
        let id = note.id();
        let path = note.path().as_str().to_owned();

        collect_broken_links(index, id, &path, &mut issues);
        collect_orphan(index, id, &path, &mut issues);
        collect_invalid_frontmatter(contents.get(id), &path, &mut issues);
        collect_used_attachments(index, id, &mut used_attachments);
        if let Some(source) = contents.get(id) {
            collect_text_attachment_references(
                index,
                note.path().parent(),
                source,
                &mut used_attachments,
            );
        }
    }
    for (owner, source) in attachment_contents {
        collect_attachment_source_references(index, owner, source, &mut used_attachments);
    }

    for attachment in index.attachments() {
        if is_encrypted_note(attachment) || used_attachments.contains(attachment) {
            continue;
        }
        issues.push(VaultDiagnostic {
            kind: DiagnosticKind::UnusedAttachment,
            path: attachment.to_owned(),
            message: "Not referenced by any note, canvas, or base file".to_owned(),
            line: None,
        });
    }

    issues.sort_by(|left, right| {
        left.kind
            .cmp(&right.kind)
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| left.message.cmp(&right.message))
    });
    issues.dedup();
    VaultHealth { issues }
}

fn collect_broken_links(
    index: &VaultIndex,
    id: &NoteId,
    path: &str,
    issues: &mut Vec<VaultDiagnostic>,
) {
    let Ok(unresolved) = index.unresolved_links(id) else {
        return;
    };
    for link in unresolved {
        // A same-note `[[#Heading]]` has an empty target; it is not a missing
        // file even when the heading is absent.
        if link.target.trim().is_empty() {
            continue;
        }
        issues.push(VaultDiagnostic {
            kind: DiagnosticKind::BrokenLink,
            path: path.to_owned(),
            message: format!("Unresolved link {}", format_link(link)),
            line: Some(link.line),
        });
    }
}

fn format_link(link: &WikiLink) -> String {
    let mut text = format!("[[{}", link.target);
    if let Some(heading) = link.heading.as_deref() {
        text.push('#');
        text.push_str(heading);
    }
    text.push_str("]]");
    text
}

fn collect_orphan(index: &VaultIndex, id: &NoteId, path: &str, issues: &mut Vec<VaultDiagnostic>) {
    let Ok(sources) = index.backlink_sources(id) else {
        return;
    };
    if sources.iter().any(|source| source != id) {
        return;
    }
    issues.push(VaultDiagnostic {
        kind: DiagnosticKind::OrphanNote,
        path: path.to_owned(),
        message: "No incoming links from other notes".to_owned(),
        line: None,
    });
}

fn collect_invalid_frontmatter(
    source: Option<&String>,
    path: &str,
    issues: &mut Vec<VaultDiagnostic>,
) {
    let Some(source) = source else {
        return;
    };
    let split = split_document(source);
    if split.unterminated {
        issues.push(VaultDiagnostic {
            kind: DiagnosticKind::InvalidFrontmatter,
            path: path.to_owned(),
            message: "Frontmatter has no closing delimiter".to_owned(),
            line: Some(1),
        });
        return;
    }
    let Some(yaml) = split.frontmatter else {
        return;
    };
    if let Err(error) = parse_yaml(yaml) {
        issues.push(VaultDiagnostic {
            kind: DiagnosticKind::InvalidFrontmatter,
            path: path.to_owned(),
            message: error.to_string(),
            line: Some(1),
        });
    }
}

fn collect_used_attachments(index: &VaultIndex, id: &NoteId, used: &mut BTreeSet<String>) {
    let Ok(targets) = index.outgoing_targets(id) else {
        return;
    };
    for (_link, target) in targets {
        if let Some(ResolvedTarget::Attachment(path)) = target {
            used.insert(path.clone());
        }
    }
    // Markdown links and embeds, with their destinations decoded.
    let owner_parent = id.as_str().rsplit_once('/').map(|(parent, _)| parent);
    let file_links = index.note(id).map_or(&[][..], |note| note.file_links());
    for target in file_links {
        mark_attachment_target(index, owner_parent, target, used);
    }
}

/// Collects attachment references from Markdown links, HTML attributes,
/// reference-style link definitions, and wikilinks in note or attachment
/// text.
fn collect_text_attachment_references(
    index: &VaultIndex,
    owner_parent: Option<&str>,
    source: &str,
    used: &mut BTreeSet<String>,
) {
    let targets = markdown_link_targets(source)
        .into_iter()
        .chain(html_attribute_targets(source))
        .chain(reference_definition_targets(source))
        .chain(wikilink_targets(source));
    for target in targets {
        mark_attachment_target(index, owner_parent, &target, used);
    }
}

/// Collects attachment references from `.canvas` JSON or `.base` YAML text.
fn collect_attachment_source_references(
    index: &VaultIndex,
    owner: &str,
    source: &str,
    used: &mut BTreeSet<String>,
) {
    let owner_parent = owner.rsplit_once('/').map(|(parent, _)| parent);
    let extension = owner
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    let mut strings = Vec::new();
    match extension.as_deref() {
        Some("canvas") => {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(source) {
                collect_json_strings(&value, &mut strings);
            }
        }
        Some("base") => {
            if let Ok(value) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(source) {
                collect_yaml_strings(&value, &mut strings);
            }
        }
        _ => {}
    }
    if strings.is_empty() {
        strings.push(source.to_owned());
    }
    for text in &strings {
        mark_attachment_target(index, owner_parent, text, used);
        collect_text_attachment_references(index, owner_parent, text, used);
        for quoted in quoted_substrings(text) {
            mark_attachment_target(index, owner_parent, &quoted, used);
        }
    }
}

fn collect_json_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(text) => out.push(text.clone()),
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_strings(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for item in map.values() {
                collect_json_strings(item, out);
            }
        }
        _ => {}
    }
}

fn collect_yaml_strings(value: &serde_yaml_ng::Value, out: &mut Vec<String>) {
    match value {
        serde_yaml_ng::Value::String(text) => out.push(text.clone()),
        serde_yaml_ng::Value::Sequence(items) => {
            for item in items {
                collect_yaml_strings(item, out);
            }
        }
        serde_yaml_ng::Value::Mapping(map) => {
            for item in map.values() {
                collect_yaml_strings(item, out);
            }
        }
        _ => {}
    }
}

fn quoted_substrings(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<(char, String)> = None;
    for character in source.chars() {
        if let Some((quote, mut buffer)) = current.take() {
            if character == quote {
                out.push(buffer);
            } else {
                buffer.push(character);
                current = Some((quote, buffer));
            }
        } else if character == '"' || character == '\'' {
            current = Some((character, String::new()));
        }
    }
    out
}

fn wikilink_targets(source: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = source;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            break;
        };
        let inner = &rest[..end];
        rest = &rest[end + 2..];
        let target = parse_wikilink_body(inner).target;
        if !target.is_empty() {
            targets.push(target);
        }
    }
    targets
}

fn reference_definition_targets(source: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut fences = FenceState::default();
    for line in source.lines() {
        if fences.consumes(line) {
            continue;
        }
        let Some(rest) = line.trim_start().strip_prefix('[') else {
            continue;
        };
        let Some((label, destination)) = rest.split_once("]:") else {
            continue;
        };
        if label.trim().is_empty() {
            continue;
        }
        if let Some(target) = normalize_markdown_destination(destination.trim()) {
            targets.push(target);
        }
    }
    targets
}

const HTML_ATTRIBUTES: [&str; 4] = ["src", "href", "poster", "data"];

fn html_attribute_targets(source: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut fences = FenceState::default();
    let mut outside = String::new();
    for line in source.lines() {
        if fences.consumes(line) {
            scan_html_attributes(&outside, &mut targets);
            outside.clear();
            continue;
        }
        if !outside.is_empty() {
            outside.push('\n');
        }
        outside.push_str(line);
    }
    scan_html_attributes(&outside, &mut targets);
    targets
}

/// Scans one run of non-fenced lines, so a tag may wrap onto later lines.
fn scan_html_attributes(source: &str, targets: &mut Vec<String>) {
    let mut rest = source;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else {
            break;
        };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        if tag.starts_with('/') || tag.starts_with('!') {
            continue;
        }
        extract_html_attribute_targets(tag, targets);
    }
}

fn extract_html_attribute_targets(tag: &str, targets: &mut Vec<String>) {
    let lower = tag.to_ascii_lowercase();
    for attribute in HTML_ATTRIBUTES {
        let mut cursor = 0;
        while let Some(offset) = lower[cursor..].find(attribute) {
            let start = cursor + offset;
            let end = start + attribute.len();
            cursor = end;
            if !is_html_attribute_boundary(lower.as_bytes(), start, end) {
                continue;
            }
            let Some(value) = tag[end..].trim_start().strip_prefix('=') else {
                continue;
            };
            if let Some(value) = parse_html_attribute_value(value.trim_start())
                && !value.is_empty()
            {
                targets.push(value);
            }
        }
    }
}

fn is_html_attribute_boundary(bytes: &[u8], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).and_then(|index| bytes.get(index));
    let before_ok = before.is_none_or(|byte| !is_html_attribute_char(*byte));
    let after_ok = bytes
        .get(end)
        .is_none_or(|byte| !is_html_attribute_char(*byte));
    before_ok && after_ok
}

const fn is_html_attribute_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn parse_html_attribute_value(value: &str) -> Option<String> {
    let first = value.chars().next()?;
    if first == '"' || first == '\'' {
        let inside = &value[first.len_utf8()..];
        let end = inside.find(first)?;
        Some(inside[..end].to_owned())
    } else {
        let end = value
            .find(|character: char| {
                character.is_whitespace() || character == '/' || character == '>'
            })
            .unwrap_or(value.len());
        let raw = &value[..end];
        (!raw.is_empty()).then(|| raw.to_owned())
    }
}

fn mark_attachment_target(
    index: &VaultIndex,
    owner_parent: Option<&str>,
    target: &str,
    used: &mut BTreeSet<String>,
) {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.contains("://")
        || trimmed.starts_with("mailto:")
        || trimmed.starts_with("data:")
    {
        return;
    }
    let path = trimmed.split_once('#').map_or(trimmed, |(path, _)| path);
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    let path = path.replace('\\', "/");
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        return;
    }
    let decoded = percent_decode(path);
    for spelling in [path, decoded.as_str()] {
        let relative = resolve_relative_target(owner_parent, spelling);
        for candidate in [Some(spelling.to_owned()), relative] {
            if let Some(candidate) = candidate
                && index.contains_attachment(&candidate)
            {
                used.insert(candidate);
                return;
            }
        }
    }
    // Canvas and wikilink references often use only the attachment file name.
    if !path.contains('/') {
        for attachment in index.attachments() {
            let name = attachment
                .rsplit_once('/')
                .map_or(attachment, |(_, name)| name);
            if name.eq_ignore_ascii_case(path) || name.eq_ignore_ascii_case(&decoded) {
                used.insert(attachment.to_owned());
            }
        }
    }
}

/// Extracts link destinations from inline Markdown links outside fenced code.
fn markdown_link_targets(source: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut fences = FenceState::default();
    for line in source.lines() {
        if fences.consumes(line) {
            continue;
        }
        let bytes = line.as_bytes();
        let mut cursor = 0;
        while let Some(offset) = line[cursor..].find("](") {
            let close_bracket = cursor + offset;
            let start = close_bracket + 2;
            let Some(end_offset) = line[start..].find(')') else {
                break;
            };
            let raw = line[start..start + end_offset].trim();
            if let Some(target) = normalize_markdown_destination(raw) {
                targets.push(target);
            }
            cursor = start + end_offset + 1;
            if cursor >= bytes.len() {
                break;
            }
        }
    }
    targets
}

fn normalize_markdown_destination(raw: &str) -> Option<String> {
    let (raw, angled) = match raw.strip_prefix('<').and_then(|rest| rest.split_once('>')) {
        Some((inside, rest)) => (inside, Some(rest)),
        None => (raw, None),
    };
    let raw = if angled.is_some() {
        raw.trim()
    } else {
        raw.split_once(char::is_whitespace)
            .map_or(raw, |(dest, _)| dest)
            .trim()
    };
    if raw.is_empty()
        || raw.starts_with('#')
        || raw.contains("://")
        || raw.starts_with("mailto:")
        || raw.starts_with("data:")
    {
        return None;
    }
    let path = raw
        .split_once('#')
        .map_or(raw, |(path, _)| path)
        .replace('\\', "/");
    if path.is_empty() {
        return None;
    }
    Some(path)
}

fn resolve_relative_target(note_parent: Option<&str>, target: &str) -> Option<String> {
    let mut segments: Vec<&str> = note_parent
        .into_iter()
        .flat_map(|parent| parent.split('/'))
        .filter(|segment| !segment.is_empty())
        .collect();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            other => segments.push(other),
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

fn is_encrypted_note(path: &str) -> bool {
    path.ends_with(".md.age")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        DiagnosticKind, diagnose_vault, diagnose_vault_with_attachments, html_attribute_targets,
        markdown_link_targets,
    };
    use crate::index::VaultIndex;
    use crate::markdown::Document;
    use crate::note::{Note, NoteContent, NoteId, NotePath};

    fn add_note(
        index: &mut VaultIndex,
        contents: &mut BTreeMap<NoteId, String>,
        raw_path: &str,
        body: &str,
    ) -> NoteId {
        let path = NotePath::parse(raw_path).expect("valid note path");
        let note = Note::new(path.clone(), NoteContent::new(body));
        let document = Document::parse(note.content().as_str(), path.title());
        let id = note.id().clone();
        index.upsert_note(&note, &document).expect("index note");
        contents.insert(id.clone(), body.to_owned());
        id
    }

    #[test]
    fn reports_every_finding_kind_in_deterministic_order() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "alpha.md",
            "---\ntitle: Alpha\n---\n\nLinks [[beta]] and [[missing]].\n![[used.png]]\n",
        );
        add_note(
            &mut index,
            &mut contents,
            "beta.md",
            "---\ntitle: Beta\n---\n\nBack to [[alpha]].\n",
        );
        add_note(
            &mut index,
            &mut contents,
            "orphan.md",
            "---\ntitle: [broken\n---\n\nNo links here.\n",
        );
        add_note(
            &mut index,
            &mut contents,
            "loose-frontmatter.md",
            "---\ntitle: Never closes\n",
        );
        assert!(index.insert_attachment("Assets/used.png"));
        assert!(index.insert_attachment("Assets/unused.png"));
        assert!(index.insert_attachment("Notes/Secret.md.age"));

        let health = diagnose_vault(&index, &contents);

        assert_eq!(health.count(DiagnosticKind::BrokenLink), 1);
        let broken = health
            .issues()
            .iter()
            .find(|issue| issue.kind == DiagnosticKind::BrokenLink)
            .expect("broken link");
        assert_eq!(broken.path, "alpha.md");
        assert!(broken.message.contains("[[missing]]"));
        assert_eq!(broken.line, Some(5));

        let orphans: Vec<_> = health
            .issues()
            .iter()
            .filter(|issue| issue.kind == DiagnosticKind::OrphanNote)
            .map(|issue| issue.path.as_str())
            .collect();
        assert_eq!(orphans, ["loose-frontmatter.md", "orphan.md"]);
        assert_eq!(health.count(DiagnosticKind::UnusedAttachment), 1);
        assert_eq!(
            health
                .issues()
                .iter()
                .find(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
                .map(|issue| issue.path.as_str()),
            Some("Assets/unused.png"),
            "encrypted notes are not reported as unused attachments"
        );
        assert_eq!(health.count(DiagnosticKind::InvalidFrontmatter), 2);
        assert_eq!(health.total(), 6);
    }

    #[test]
    fn markdown_links_mark_attachments_as_used() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "notes/alpha.md",
            "![chart](../assets/chart.png) and [pdf](/assets/paper.pdf)\n",
        );
        assert!(index.insert_attachment("assets/chart.png"));
        assert!(index.insert_attachment("assets/paper.pdf"));
        assert!(index.insert_attachment("assets/other.png"));

        let health = diagnose_vault(&index, &contents);
        assert_eq!(health.count(DiagnosticKind::UnusedAttachment), 1);
        assert_eq!(
            health
                .issues()
                .iter()
                .find(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
                .map(|issue| issue.path.as_str()),
            Some("assets/other.png")
        );
    }

    #[test]
    fn html_tags_and_reference_definitions_mark_attachments_as_used() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "notes/alpha.md",
            "<img src=\"../assets/photo.png\" alt=\"photo\">\n\n[report][ref]\n\n[ref]: ../assets/report.pdf\n",
        );
        assert!(index.insert_attachment("assets/photo.png"));
        assert!(index.insert_attachment("assets/report.pdf"));
        assert!(index.insert_attachment("assets/unused.png"));

        let health = diagnose_vault(&index, &contents);
        assert_eq!(health.count(DiagnosticKind::UnusedAttachment), 1);
        assert_eq!(
            health
                .issues()
                .iter()
                .find(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
                .map(|issue| issue.path.as_str()),
            Some("assets/unused.png")
        );
    }

    #[test]
    fn percent_encoded_destinations_mark_attachments_as_used() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "notes/alpha.md",
            "![](../my%20photo.png) [p](paper%20(1).pdf)\n<img src=\"a%20b.png\">\n\n\
             [r]: ref%20file.pdf \"t\"\n",
        );
        for path in [
            "my photo.png",
            "notes/paper (1).pdf",
            "notes/a b.png",
            "notes/ref file.pdf",
        ] {
            assert!(index.insert_attachment(path));
        }

        let health = diagnose_vault(&index, &contents);
        assert_eq!(health.count(DiagnosticKind::UnusedAttachment), 0);
        // Without note bodies, only the indexed Markdown links are known.
        let health = diagnose_vault(&index, &BTreeMap::new());
        let unused: Vec<_> = health
            .issues()
            .iter()
            .filter(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
            .map(|issue| issue.path.as_str())
            .collect();
        assert_eq!(unused, ["notes/a b.png"]);
    }

    #[test]
    fn canvas_and_base_references_mark_attachments_as_used() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "index.md",
            "[Board](Board.canvas) and [Table](Table.base)\n",
        );
        assert!(index.insert_attachment("Board.canvas"));
        assert!(index.insert_attachment("Table.base"));
        assert!(index.insert_attachment("assets/canvas.png"));
        assert!(index.insert_attachment("assets/canvas-text.png"));
        assert!(index.insert_attachment("assets/base.pdf"));
        assert!(index.insert_attachment("assets/unused.png"));
        let attachment_contents = BTreeMap::from([
            (
                "Board.canvas".to_owned(),
                r#"{"nodes":[{"type":"file","file":"assets/canvas.png"},{"type":"text","text":"![](assets/canvas-text.png)"}]}"#
                    .to_owned(),
            ),
            (
                "Table.base".to_owned(),
                "filters:\n  and:\n    - 'file.path == \"assets/base.pdf\"'\n".to_owned(),
            ),
        ]);

        let health = diagnose_vault_with_attachments(&index, &contents, &attachment_contents);
        assert_eq!(health.count(DiagnosticKind::UnusedAttachment), 1);
        assert_eq!(
            health
                .issues()
                .iter()
                .find(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
                .map(|issue| issue.path.as_str()),
            Some("assets/unused.png")
        );
    }

    #[test]
    fn markdown_link_destinations_ignore_code_blocks_and_external_urls() {
        let source = "```md\n![x](ignored.png)\n```\n![a](one.png)\n[t](https://example.com/a)\n[u](<two words.png> \"title\")\n[ref](page.md#section)\n";
        let targets = markdown_link_targets(source);
        assert_eq!(targets, ["one.png", "two words.png", "page.md"]);
    }

    #[test]
    fn html_attributes_inside_code_blocks_do_not_mark_attachments_used() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(
            &mut index,
            &mut contents,
            "notes/code.md",
            "```html\n<img src=\"../assets/ignored.png\">\n```\n<img src=\"../assets/used.png\">\n",
        );
        assert!(index.insert_attachment("assets/ignored.png"));
        assert!(index.insert_attachment("assets/used.png"));
        let health = diagnose_vault(&index, &contents);
        let unused: Vec<_> = health
            .issues()
            .iter()
            .filter(|issue| issue.kind == DiagnosticKind::UnusedAttachment)
            .map(|issue| issue.path.as_str())
            .collect();
        assert_eq!(unused, ["assets/ignored.png"]);
    }

    #[test]
    fn multiline_html_attributes_are_seen_outside_code_blocks_only() {
        let source = "<img\n  src=\"../assets/used.png\"\n  alt=\"photo\">\n```html\n<img\n  src=\"../assets/ignored.png\">\n```\n";
        assert_eq!(html_attribute_targets(source), ["../assets/used.png"]);
    }

    #[test]
    fn clean_vault_reports_no_issues() {
        let mut index = VaultIndex::new();
        let mut contents = BTreeMap::new();
        add_note(&mut index, &mut contents, "a.md", "[[b]]\n");
        add_note(&mut index, &mut contents, "b.md", "[[a]]\n");
        let health = diagnose_vault(&index, &contents);
        assert!(health.is_clean(), "{health:?}");
    }
}
