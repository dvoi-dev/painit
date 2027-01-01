//! Evaluating compiled full-text expressions against prepared documents.

use std::ops::Range;

use fancy_regex::Regex;

use crate::frontmatter::MetadataValue;

use super::normalize_tag;
use super::query::{CaseMode, CompiledNode, PropertyCompare, SearchScope};
use super::{SearchDocument, Structure, TaskLine};

/// Score added for repeated occurrences, capped so one noisy field cannot
/// dominate the result.
pub(super) fn occurrence_bonus(count: usize) -> u32 {
    if count > 5 {
        50
    } else {
        u32::try_from(count).map_or(0, |count| count.saturating_mul(10))
    }
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) fn path_in_folder(path: &str, folder: &str) -> bool {
    let path = path.to_lowercase();
    let prefix = format!("{}/", folder.to_lowercase());
    path.starts_with(&prefix)
}

pub(super) fn tags_contain(tags: &[String], wanted: &str) -> bool {
    let wanted = normalize_tag(wanted);
    if wanted.is_empty() {
        return true;
    }
    let child_prefix = format!("{wanted}/");
    tags.iter()
        .any(|present| present == &wanted || present.starts_with(&child_prefix))
}

/// A document view for one evaluation, either a whole note, a canvas file, or
/// one canvas text card.
pub(super) struct SearchableView<'a> {
    pub(super) document: &'a SearchDocument,
    pub(super) name: &'a str,
    pub(super) tags: &'a [String],
    pub(super) structure: &'a Structure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ScopeKind {
    /// Whole note: bare terms match title, aliases, path, and content.
    Note,
    /// Canvas file: bare terms match only the file name.
    CanvasFile,
    /// One part of a document: bare terms match only this text.
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RangeTarget {
    Title,
    Alias,
    Path,
    Name,
    Content,
    Discard,
}

#[derive(Clone, Copy)]
pub(super) struct EvalScope<'a> {
    pub(super) text: &'a str,
    pub(super) base: usize,
    pub(super) kind: ScopeKind,
    pub(super) target: RangeTarget,
    /// Every part of a canvas, for a negation outside a field: it must hold for
    /// all of them. `None` everywhere else.
    pub(super) parts: Option<&'a [CanvasPart<'a>]>,
}

/// The file name of a canvas, or one of its text cards.
pub(super) struct CanvasPart<'a> {
    pub(super) view: SearchableView<'a>,
    pub(super) text: &'a str,
    pub(super) base: usize,
    pub(super) kind: ScopeKind,
}

impl<'a> CanvasPart<'a> {
    pub(super) const fn scope(&self, parts: &'a [Self]) -> EvalScope<'a> {
        EvalScope {
            text: self.text,
            base: self.base,
            kind: self.kind,
            target: RangeTarget::Content,
            parts: Some(parts),
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct MatchAccumulator {
    pub(super) title: Vec<Range<usize>>,
    pub(super) alias: Vec<Range<usize>>,
    pub(super) path: Vec<Range<usize>>,
    pub(super) content: Vec<Range<usize>>,
    pub(super) name_hit: bool,
    pub(super) tag: usize,
    pub(super) property: usize,
}

impl MatchAccumulator {
    pub(super) fn extend(&mut self, other: Self) {
        self.title.extend(other.title);
        self.alias.extend(other.alias);
        self.path.extend(other.path);
        self.content.extend(other.content);
        self.name_hit |= other.name_hit;
        self.tag = self.tag.saturating_add(other.tag);
        self.property = self.property.saturating_add(other.property);
    }

    fn push(&mut self, target: RangeTarget, range: Range<usize>) {
        match target {
            RangeTarget::Title => self.title.push(range),
            RangeTarget::Alias => self.alias.push(range),
            RangeTarget::Path => self.path.push(range),
            RangeTarget::Name => self.name_hit = true,
            RangeTarget::Content => self.content.push(range),
            RangeTarget::Discard => {}
        }
    }
}

pub(super) fn eval_node(
    node: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let found = eval_inner(node, view, scope, case, hits);
    if found && let Some(name) = property_name(node) {
        hits.property = hits.property.saturating_add(1);
        if let Some(range) = property_key_range(&view.document.content, name) {
            hits.content.push(range);
        }
    }
    found
}

fn property_name(node: &CompiledNode) -> Option<&str> {
    match node {
        CompiledNode::HasProperty(name)
        | CompiledNode::PropertyEmpty(name)
        | CompiledNode::PropertyBool(name, _)
        | CompiledNode::PropertyCompare(name, _, _)
        | CompiledNode::PropertyMatch(name, _) => Some(name),
        _ => None,
    }
}

fn eval_inner(
    node: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    match node {
        CompiledNode::All(children) => {
            if children.is_empty() {
                return false;
            }
            let mut local = MatchAccumulator::default();
            for child in children {
                if !eval_node(child, view, scope, case, &mut local) {
                    return false;
                }
            }
            hits.extend(local);
            true
        }
        CompiledNode::Any(children) => {
            let mut any = false;
            for child in children {
                let mut local = MatchAccumulator::default();
                if eval_node(child, view, scope, case, &mut local) {
                    any = true;
                    hits.extend(local);
                }
            }
            any
        }
        CompiledNode::Not(child) => {
            let mut local = MatchAccumulator::default();
            match scope.parts {
                Some(parts) => !parts
                    .iter()
                    .any(|part| eval_node(child, &part.view, part.scope(parts), case, &mut local)),
                None => !eval_node(child, view, scope, case, &mut local),
            }
        }
        CompiledNode::Text {
            insensitive,
            sensitive,
        } => {
            let regex = match case {
                CaseMode::Insensitive => insensitive,
                CaseMode::Sensitive => sensitive,
            };
            let mut found = find_all(regex, scope.text, scope.base, scope.target, hits);
            match scope.kind {
                ScopeKind::Note => {
                    found |= find_all(regex, &view.document.title, 0, RangeTarget::Title, hits);
                    for alias in &view.document.aliases {
                        found |= find_all(regex, alias, 0, RangeTarget::Alias, hits);
                    }
                    found |= find_all(regex, &view.document.path, 0, RangeTarget::Path, hits);
                    if view.name != view.document.title {
                        found |= find_all(regex, view.name, 0, RangeTarget::Name, hits);
                    }
                }
                ScopeKind::CanvasFile => {
                    found |= find_all(regex, &view.document.title, 0, RangeTarget::Title, hits);
                }
                ScopeKind::Text => {}
            }
            found || regex.as_str().is_empty()
        }
        CompiledNode::Case(mode, child) => eval_node(child, view, scope, *mode, hits),
        CompiledNode::Tag(tag) => {
            let found = tags_contain(view.tags, tag);
            if found {
                hits.tag = hits.tag.saturating_add(1);
                tag_occurrences(tag, scope.text, scope.base, &mut hits.content);
            }
            found
        }
        CompiledNode::Field(field, child) => eval_field(*field, child, view, scope, case, hits),
        CompiledNode::HasProperty(_)
        | CompiledNode::PropertyEmpty(_)
        | CompiledNode::PropertyBool(_, _)
        | CompiledNode::PropertyCompare(_, _, _)
        | CompiledNode::PropertyMatch(_, _) => eval_property(node, view, case),
    }
}

fn eval_property(node: &CompiledNode, view: &SearchableView<'_>, case: CaseMode) -> bool {
    match node {
        CompiledNode::HasProperty(name) => property_value(view.document, name).is_some(),
        CompiledNode::PropertyEmpty(name) => {
            property_value(view.document, name).is_some_and(|value| property_is_empty(&value))
        }
        CompiledNode::PropertyBool(name, wanted) => {
            let text = if *wanted { "true" } else { "false" };
            property_value(view.document, name).is_some_and(|value| {
                property_strings(&value)
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(text))
            })
        }
        CompiledNode::PropertyCompare(name, compare, rhs) => property_value(view.document, name)
            .is_some_and(|value| {
                property_strings(&value)
                    .iter()
                    .any(|lhs| compare_property(lhs, rhs) == Some(*compare))
            }),
        CompiledNode::PropertyMatch(name, child) => property_value(view.document, name)
            .is_some_and(|value| {
                property_strings(&value).iter().any(|text| {
                    let mut local = MatchAccumulator::default();
                    let value_scope = EvalScope {
                        text,
                        base: 0,
                        kind: ScopeKind::Text,
                        target: RangeTarget::Discard,
                        parts: None,
                    };
                    eval_node(child, view, value_scope, case, &mut local)
                })
            }),
        _ => false,
    }
}

fn eval_field(
    field: SearchScope,
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    match field {
        SearchScope::Content => {
            let content_scope = EvalScope {
                kind: ScopeKind::Text,
                ..scope
            };
            eval_node(child, view, content_scope, case, hits)
        }
        SearchScope::Title => eval_named_scope(
            child,
            view,
            &view.document.title,
            RangeTarget::Title,
            case,
            hits,
        ),
        SearchScope::File => {
            let mut local = MatchAccumulator::default();
            let title_found = eval_named_scope(
                child,
                view,
                &view.document.title,
                RangeTarget::Title,
                case,
                &mut local,
            );
            let name_found =
                eval_named_scope(child, view, view.name, RangeTarget::Name, case, &mut local);
            if title_found || name_found {
                hits.extend(local);
                true
            } else {
                false
            }
        }
        SearchScope::Path => eval_named_scope(
            child,
            view,
            &view.document.path,
            RangeTarget::Path,
            case,
            hits,
        ),
        SearchScope::Tag => eval_tag_field(child, view, case, hits),
        SearchScope::Line => eval_line_field(child, view, scope, case, hits),
        SearchScope::Block => {
            eval_ranges(child, view, scope, view.structure.blocks.iter(), case, hits)
        }
        SearchScope::Section => eval_ranges(
            child,
            view,
            scope,
            view.structure.sections.iter(),
            case,
            hits,
        ),
        SearchScope::Task | SearchScope::TaskTodo | SearchScope::TaskDone => {
            let wanted = match field {
                SearchScope::TaskTodo => Some(false),
                SearchScope::TaskDone => Some(true),
                _ => None,
            };
            let ranges = view
                .structure
                .tasks
                .iter()
                .filter(|task| wanted.is_none_or(|want| task.done == want))
                .map(|task| &task.range);
            eval_ranges(child, view, scope, ranges, case, hits)
        }
    }
}

fn eval_tag_field(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let found = view.tags.iter().any(|tag| {
        let mut local = MatchAccumulator::default();
        let tag_scope = EvalScope {
            text: tag,
            base: 0,
            kind: ScopeKind::Text,
            target: RangeTarget::Discard,
            parts: None,
        };
        eval_node(child, view, tag_scope, case, &mut local)
    });
    if found {
        hits.tag = hits.tag.saturating_add(1);
    }
    found
}

fn eval_line_field(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let mut any = false;
    let mut at: usize = 0;
    for line in scope.text.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let line_scope = EvalScope {
            text: trimmed,
            base: scope.base.saturating_add(at),
            kind: ScopeKind::Text,
            target: scope.target,
            parts: None,
        };
        let mut local = MatchAccumulator::default();
        if eval_node(child, view, line_scope, case, &mut local) {
            any = true;
            hits.extend(local);
        }
        at = at.saturating_add(line.len());
    }
    any
}

fn eval_named_scope(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    text: &str,
    target: RangeTarget,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let named_scope = EvalScope {
        text,
        base: 0,
        kind: ScopeKind::Text,
        target,
        parts: None,
    };
    eval_node(child, view, named_scope, case, hits)
}

fn eval_ranges<'r>(
    child: &CompiledNode,
    view: &SearchableView<'_>,
    scope: EvalScope<'_>,
    ranges: impl Iterator<Item = &'r Range<usize>>,
    case: CaseMode,
    hits: &mut MatchAccumulator,
) -> bool {
    let mut any = false;
    for range in ranges {
        let Some(text) = scope.text.get(range.clone()) else {
            continue;
        };
        let range_scope = EvalScope {
            text,
            base: scope.base.saturating_add(range.start),
            kind: ScopeKind::Text,
            target: scope.target,
            parts: None,
        };
        let mut local = MatchAccumulator::default();
        if eval_node(child, view, range_scope, case, &mut local) {
            any = true;
            hits.extend(local);
        }
    }
    any
}

fn find_all(
    regex: &Regex,
    text: &str,
    base: usize,
    target: RangeTarget,
    hits: &mut MatchAccumulator,
) -> bool {
    if regex.as_str().is_empty() {
        return true;
    }
    let mut found = false;
    for matched in regex.find_iter(text).flatten() {
        found = true;
        if matched.end() > matched.start() {
            hits.push(
                target,
                base.saturating_add(matched.start())..base.saturating_add(matched.end()),
            );
        }
    }
    found
}

/// A frontmatter property value, borrowed from the document.
enum PropertyValue<'a> {
    Metadata(&'a MetadataValue),
    Text(&'a str),
    List(&'a [String]),
}

fn property_value<'a>(document: &'a SearchDocument, name: &str) -> Option<PropertyValue<'a>> {
    if name.eq_ignore_ascii_case("title") {
        return document
            .frontmatter
            .title
            .as_deref()
            .map(PropertyValue::Text);
    }
    if name.eq_ignore_ascii_case("aliases") || name.eq_ignore_ascii_case("alias") {
        let aliases = if document.frontmatter.aliases.is_empty() {
            document.aliases.as_slice()
        } else {
            document.frontmatter.aliases.as_slice()
        };
        return (!aliases.is_empty()).then_some(PropertyValue::List(aliases));
    }
    if name.eq_ignore_ascii_case("tags") || name.eq_ignore_ascii_case("tag") {
        let tags = if document.frontmatter.tags.is_empty() {
            document.tags.as_slice()
        } else {
            document.frontmatter.tags.as_slice()
        };
        return (!tags.is_empty()).then_some(PropertyValue::List(tags));
    }
    document
        .frontmatter
        .metadata
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| PropertyValue::Metadata(value))
}

fn property_is_empty(value: &PropertyValue<'_>) -> bool {
    match value {
        PropertyValue::Text(text) => text.trim().is_empty(),
        PropertyValue::List(items) => items.is_empty(),
        PropertyValue::Metadata(metadata) => metadata_is_empty(metadata),
    }
}

fn metadata_is_empty(value: &MetadataValue) -> bool {
    match value {
        MetadataValue::Null => true,
        MetadataValue::String(text) => text.trim().is_empty(),
        MetadataValue::Sequence(items) => items.is_empty(),
        MetadataValue::Mapping(map) => map.is_empty(),
        MetadataValue::Bool(_) | MetadataValue::Integer(_) | MetadataValue::Float(_) => false,
    }
}

fn property_strings(value: &PropertyValue<'_>) -> Vec<String> {
    match value {
        PropertyValue::Text(text) => vec![(*text).to_owned()],
        PropertyValue::List(items) => items.to_vec(),
        PropertyValue::Metadata(metadata) => metadata_strings(metadata),
    }
}

fn metadata_strings(value: &MetadataValue) -> Vec<String> {
    match value {
        MetadataValue::Null => vec![String::new()],
        MetadataValue::Bool(flag) => vec![flag.to_string()],
        MetadataValue::Integer(number) => vec![number.to_string()],
        MetadataValue::Float(number) => vec![number.to_string()],
        MetadataValue::String(text) => vec![text.clone()],
        MetadataValue::Sequence(items) => items.iter().flat_map(metadata_strings).collect(),
        MetadataValue::Mapping(map) => map.values().flat_map(metadata_strings).collect(),
    }
}

fn compare_property(lhs: &str, rhs: &str) -> Option<PropertyCompare> {
    let ordering = match (lhs.trim().parse::<f64>(), rhs.trim().parse::<f64>()) {
        (Ok(left), Ok(right)) => left.partial_cmp(&right)?,
        _ => lhs.trim().cmp(rhs.trim()),
    };
    match ordering {
        std::cmp::Ordering::Greater => Some(PropertyCompare::Greater),
        std::cmp::Ordering::Less => Some(PropertyCompare::Less),
        std::cmp::Ordering::Equal => None,
    }
}

/// The key as written on its own frontmatter line, so a property hit has a
/// line to show and highlights the key, matching the result rows.
fn property_key_range(content: &str, name: &str) -> Option<Range<usize>> {
    let split = crate::frontmatter::split_document(content);
    let _ = split.frontmatter?;
    let frontmatter_len = content.len().saturating_sub(split.body.len());
    let frontmatter = content.get(..frontmatter_len)?;
    let last = name.rsplit('.').next().unwrap_or(name);
    let dotted = name.contains('.');
    let mut at: usize = 0;
    for line in frontmatter.split_inclusive('\n') {
        let body_line = line.trim_end_matches(['\n', '\r']);
        let trimmed = body_line.trim_start();
        let lead = body_line.len().saturating_sub(trimmed.len());
        if let Some(colon) = trimmed.find(':') {
            let raw_key = trimmed.get(..colon)?.trim();
            let quote = raw_key
                .chars()
                .next()
                .filter(|quote| matches!(*quote, '"' | '\''))
                .filter(|quote| raw_key.len() >= 2 && raw_key.ends_with(*quote));
            let key = quote.map_or(raw_key, |quote| raw_key.trim_matches(quote));
            let matches = if lead == 0 {
                key.eq_ignore_ascii_case(name) || (dotted && key.eq_ignore_ascii_case(last))
            } else {
                dotted && key.eq_ignore_ascii_case(last)
            };
            if matches && let Some(key_at) = body_line.find(raw_key) {
                let quote_len = usize::from(quote.is_some());
                let start = at.saturating_add(key_at).saturating_add(quote_len);
                let end = at
                    .saturating_add(key_at)
                    .saturating_add(raw_key.len())
                    .saturating_sub(quote_len);
                return Some(start..end);
            }
        }
        at = at.saturating_add(line.len());
    }
    None
}

/// Highlights where a matched tag is written: inline `#tag` and `#tag/sub`,
/// and the bare name on a frontmatter `tags:` line or its list items.
pub(super) fn tag_occurrences(tag: &str, text: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let tag = normalize_tag(tag);
    if tag.is_empty() {
        return;
    }
    let mut at = 0;
    while let Some(relative) = text.get(at..).and_then(|rest| rest.find('#')) {
        let hash = at.saturating_add(relative);
        let previous = text
            .get(..hash)
            .and_then(|before| before.chars().next_back());
        let boundary = previous.is_none_or(|character| {
            !character.is_alphanumeric() && character != '_' && character != '/' && character != '#'
        });
        let candidate_start = hash.saturating_add(1);
        let candidate_len = tag_candidate_len(text.get(candidate_start..).unwrap_or(""));
        let candidate_end = candidate_start.saturating_add(candidate_len);
        if boundary && let Some(candidate) = text.get(candidate_start..candidate_end) {
            let lower = candidate.to_lowercase();
            if lower == tag || lower.starts_with(&format!("{tag}/")) {
                out.push(base.saturating_add(hash)..base.saturating_add(candidate_end));
            }
        }
        at = hash.saturating_add(1);
    }

    let split = crate::frontmatter::split_document(text);
    let Some(frontmatter) = split.frontmatter else {
        return;
    };
    let tag_chars: Vec<char> = tag.chars().collect();
    // Offsets are into `text`: the YAML starts after the opening fence line.
    let mut line_at = text.find('\n').map_or(0, |end| end.saturating_add(1));
    for line in frontmatter.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        if trimmed.starts_with("tags:") || trimmed.starts_with("tag:") || trimmed.starts_with("- ")
        {
            let mut search_at = 0;
            while let Some((start, end)) = find_folded(body, &tag_chars, search_at) {
                let before_ok = body
                    .get(..start)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_none_or(|character| {
                        !character.is_alphanumeric() && character != '_' && character != '/'
                    });
                let full_end = end.saturating_add(tag_candidate_len(body.get(end..).unwrap_or("")));
                let after_ok = body
                    .get(full_end..)
                    .and_then(|rest| rest.chars().next())
                    .is_none_or(|character| {
                        !character.is_alphanumeric() && character != '_' && character != '/'
                    });
                if before_ok && after_ok {
                    let include_hash =
                        start > 0 && body.as_bytes().get(start.saturating_sub(1)) == Some(&b'#');
                    let shown_start = if include_hash {
                        start.saturating_sub(1)
                    } else {
                        start
                    };
                    out.push(
                        base.saturating_add(line_at).saturating_add(shown_start)
                            ..base.saturating_add(line_at).saturating_add(full_end),
                    );
                }
                let step = body
                    .get(start..)
                    .and_then(|rest| rest.chars().next())
                    .map_or(1, char::len_utf8);
                search_at = start.saturating_add(step);
            }
        }
        line_at = line_at.saturating_add(line.len());
    }
}

/// Finds `needle` (lowercase characters) in `text` from byte offset `from`,
/// ignoring case, and returns the source byte range of the match.
///
/// Lowercasing a character can yield several characters, so the match is
/// compared character by character instead of searching a lowercased copy;
/// the offsets then always land on source character boundaries.
fn find_folded(text: &str, needle: &[char], from: usize) -> Option<(usize, usize)> {
    if needle.is_empty() {
        return None;
    }
    'candidates: for (start, _) in text.char_indices().skip_while(|(index, _)| *index < from) {
        let mut next = 0usize;
        let mut end = start;
        for character in text.get(start..).unwrap_or("").chars() {
            end = end.saturating_add(character.len_utf8());
            for lower in character.to_lowercase() {
                if needle.get(next).copied() != Some(lower) {
                    continue 'candidates;
                }
                next = next.saturating_add(1);
                if next == needle.len() {
                    return Some((start, end));
                }
            }
        }
        // No characters remain for any match starting at or after here.
        break;
    }
    None
}

fn tag_candidate_len(text: &str) -> usize {
    crate::markdown::tag_name_len(text)
}

pub(super) fn parse_structure(content: &str) -> Structure {
    let split = crate::frontmatter::split_document(content);
    let body_first_line = split.body_first_line;
    let mut lines: Vec<(usize, &str, bool)> = Vec::new();
    let mut at: usize = 0;
    for (index, raw) in content.split_inclusive('\n').enumerate() {
        let body = raw.trim_end_matches(['\n', '\r']);
        let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
        lines.push((at, body, line_number >= body_first_line));
        at = at.saturating_add(raw.len());
    }

    let mut sections = Vec::new();
    let mut section_start = 0;
    for (offset, body, in_body) in &lines {
        if *in_body && is_heading(body) {
            if *offset > section_start {
                sections.push(section_start..*offset);
            }
            section_start = *offset;
        }
    }
    sections.push(section_start..content.len());

    let mut blocks = Vec::new();
    let mut tasks = Vec::new();
    let mut index = 0;
    let mut fence: Option<char> = None;
    while let Some(&(offset, body, in_body)) = lines.get(index) {
        if !in_body {
            index = index.saturating_add(1);
            continue;
        }
        let trimmed = body.trim();
        if fence.is_some() {
            if is_fence_closer(trimmed, fence) {
                fence = None;
            }
            index = index.saturating_add(1);
            continue;
        }
        if let Some(marker) = fence_open(body) {
            let start = offset;
            let mut end = offset.saturating_add(body.len());
            fence = Some(marker);
            index = index.saturating_add(1);
            while let Some(&(next_offset, next_body, next_in_body)) = lines.get(index) {
                end = next_offset.saturating_add(next_body.len());
                if next_in_body && is_fence_closer(next_body.trim(), fence) {
                    fence = None;
                    index = index.saturating_add(1);
                    break;
                }
                index = index.saturating_add(1);
            }
            blocks.push(start..end);
            continue;
        }
        if trimmed.is_empty() {
            index = index.saturating_add(1);
            continue;
        }
        if is_heading(body) {
            blocks.push(offset..offset.saturating_add(body.len()));
            index = index.saturating_add(1);
            continue;
        }
        let start = offset;
        let mut end = offset.saturating_add(body.len());
        if let Some(task) = task_line(body, offset) {
            tasks.push(task);
        }
        index = index.saturating_add(1);
        while let Some(&(next_offset, next_body, next_in_body)) = lines.get(index) {
            if !next_in_body
                || next_body.trim().is_empty()
                || fence_open(next_body).is_some()
                || is_heading(next_body)
            {
                break;
            }
            end = next_offset.saturating_add(next_body.len());
            if let Some(task) = task_line(next_body, next_offset) {
                tasks.push(task);
            }
            index = index.saturating_add(1);
        }
        blocks.push(start..end);
    }

    Structure {
        blocks,
        sections,
        tasks,
    }
}

fn is_heading(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if hashes == 0 || hashes > 6 {
        return false;
    }
    let rest = trimmed.get(hashes..).unwrap_or("");
    rest.is_empty() || rest.starts_with([' ', '\t'])
}

fn fence_open(line: &str) -> Option<char> {
    let trimmed = line.trim_start();
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let count = trimmed
        .chars()
        .take_while(|character| *character == marker)
        .count();
    (count >= 3).then_some(marker)
}

fn is_fence_closer(line: &str, fence: Option<char>) -> bool {
    let Some(marker) = fence else {
        return false;
    };
    let trimmed = line.trim();
    let count = trimmed
        .chars()
        .take_while(|character| *character == marker)
        .count();
    count >= 3 && trimmed.chars().all(|character| character == marker)
}

fn task_line(line: &str, offset: usize) -> Option<TaskLine> {
    let trimmed = line.trim_start();
    let lead = line.len().saturating_sub(trimmed.len());
    let rest = if let Some(after) = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('*'))
        .or_else(|| trimmed.strip_prefix('+'))
    {
        after.strip_prefix([' ', '\t'])?
    } else {
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let after = trimmed.get(digits..)?.strip_prefix('.')?;
        after.strip_prefix([' ', '\t'])?
    };
    let rest = rest.trim_start();
    let after_open = rest.strip_prefix('[')?;
    let mut chars = after_open.chars();
    let state = chars.next()?;
    let after_state = chars.as_str().strip_prefix(']')?;
    if !after_state.is_empty() && !after_state.starts_with([' ', '\t']) {
        return None;
    }
    Some(TaskLine {
        range: offset.saturating_add(lead)..offset.saturating_add(line.len()),
        done: state != ' ',
    })
}

/// Sorts and merges overlapping or adjacent byte ranges.
pub(super) fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::{merge_ranges, tag_occurrences};

    #[test]
    fn frontmatter_tag_occurrences_include_overlapping_matches() {
        let text = "---\ntags:\n  - a.a.a\n---\n";
        let mut ranges = Vec::new();
        tag_occurrences("a.a", text, 0, &mut ranges);
        assert_eq!(ranges.len(), 2);
        assert_eq!(
            merge_ranges(ranges),
            vec![text.find("a.a.a").unwrap()..text.find("a.a.a").unwrap() + 5]
        );
    }
}
