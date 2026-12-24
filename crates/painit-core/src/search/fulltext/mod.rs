//! Full-text search documents and the in-memory index.
//!
//! Query parsing lives in `query`, evaluation in `evaluate`, and result
//! snippet windowing in `snippets`.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::frontmatter::Frontmatter;
use crate::index::CaseSensitivity;
use crate::note::NoteId;

mod evaluate;
mod query;
mod snippets;

use evaluate::{
    CanvasPart, EvalScope, MatchAccumulator, RangeTarget, ScopeKind, SearchableView, eval_node,
    file_name, merge_ranges, occurrence_bonus, parse_structure, path_in_folder, tag_occurrences,
    tags_contain,
};
use query::{CaseMode, SearchProgram};
pub use query::{
    PropertyCompare, SearchError, SearchExpr, SearchScope, explain_search, parse_search,
    search_query_error,
};
pub use snippets::match_lines;

/// Maximum number of match lines attached to one full-text result.
pub const MAX_SNIPPET_LINES: usize = 3;

/// Normalizes a tag by dropping a leading `#` and trailing `/` and folding
/// case.
fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .trim_end_matches('/')
        .to_lowercase()
}

/// One line of context shown under a full-text result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchLine {
    /// One-based line number in the source text.
    pub line: u32,
    /// Byte offset of the line in the source text, for scrolling.
    pub offset: usize,
    /// The line trimmed and windowed around its first hit.
    pub snippet: String,
    /// Hit ranges inside `snippet`.
    pub ranges: Vec<Range<usize>>,
    /// Trimmed line directly above the match, when it is not blank.
    pub before: Option<String>,
    /// Trimmed line directly below the match, when it is not blank.
    pub after: Option<String>,
}

/// Field that produced the strongest part of a full-text match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    /// Note title.
    Title,
    /// Frontmatter alias.
    Alias,
    /// Frontmatter property query.
    Property,
    /// Tag filter.
    Tag,
    /// Vault-relative path.
    Path,
    /// Body content.
    Content,
    /// Empty query returning every note.
    All,
}

impl SearchField {
    /// Priority used to keep the strongest field of a multi-term match.
    const fn priority(self) -> u8 {
        match self {
            Self::Title => 6,
            Self::Alias => 5,
            Self::Property => 4,
            Self::Tag => 3,
            Self::Path => 2,
            Self::Content => 1,
            Self::All => 0,
        }
    }
}

/// Full-text and metadata search request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullTextQuery {
    /// Query text. Supports boolean `OR` and parentheses, quoted phrases,
    /// `-term` exclusions, `/regex/flags`, `match-case:` / `ignore-case:`,
    /// scoped operators (`file:`, `path:`, `content:`, `tag:`, `line:`,
    /// `block:`, `section:`, `task:`, `task-todo:`, `task-done:`), and
    /// frontmatter property queries such as `[status:done]`.
    pub text: String,
    /// Tags that must all be present on a matching note.
    pub tags: Vec<String>,
    /// Restricts hits to notes inside this vault-relative folder.
    pub folder: Option<String>,
    /// Case handling for literal matching.
    pub case_sensitivity: CaseSensitivity,
    /// Maximum number of hits; `0` means unlimited.
    pub limit: usize,
}

impl FullTextQuery {
    /// Creates a case-insensitive query with no tag filter and no limit.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tags: Vec::new(),
            folder: None,
            case_sensitivity: CaseSensitivity::Insensitive,
            limit: 0,
        }
    }

    /// Requires a tag to be present.
    #[must_use]
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Restricts results to notes inside `folder` and its subfolders.
    #[must_use]
    pub fn with_folder(mut self, folder: impl Into<String>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// Overrides case handling.
    #[must_use]
    pub const fn with_case_sensitivity(mut self, case_sensitivity: CaseSensitivity) -> Self {
        self.case_sensitivity = case_sensitivity;
        self
    }

    /// Caps the number of returned hits.
    #[must_use]
    pub const fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
}

impl From<crate::index::SearchQuery> for FullTextQuery {
    fn from(query: crate::index::SearchQuery) -> Self {
        Self {
            text: query.text,
            tags: query.tags,
            folder: None,
            case_sensitivity: query.case_sensitivity,
            limit: query.limit,
        }
    }
}

/// One document stored in a [`SearchIndex`].
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDocument {
    /// Stable note identifier.
    pub id: NoteId,
    /// Display title.
    pub title: String,
    /// Vault-relative path.
    pub path: String,
    /// Frontmatter aliases in declaration order.
    pub aliases: Vec<String>,
    /// Tags declared by the note, without `#` and lowercased.
    pub tags: Vec<String>,
    /// Full note content, or the empty string for a canvas file.
    pub content: String,
    /// Parsed frontmatter, backing property queries. Defaults when absent.
    pub frontmatter: Frontmatter,
    /// Whether the document is a `.canvas` file searched card by card.
    pub canvas: bool,
    /// Text card contents of a canvas, in file order. Empty for notes.
    pub cards: Vec<String>,
}

impl SearchDocument {
    /// Creates a document with no aliases, tags, frontmatter, or cards.
    #[must_use]
    pub fn new(
        id: NoteId,
        title: impl Into<String>,
        path: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            path: path.into(),
            aliases: Vec::new(),
            tags: Vec::new(),
            content: content.into(),
            frontmatter: Frontmatter::default(),
            canvas: false,
            cards: Vec::new(),
        }
    }

    /// Creates the document for an indexed note whose text is `body`.
    #[must_use]
    pub fn for_note(note: &crate::index::IndexedNote, body: &str) -> Self {
        let frontmatter = crate::frontmatter::split_document(body)
            .frontmatter
            .map_or_else(Frontmatter::default, |yaml| {
                crate::frontmatter::parse_yaml(yaml).unwrap_or_default()
            });
        Self::new(note.id().clone(), note.title(), note.path().as_str(), body)
            .with_aliases(note.aliases().to_vec())
            .with_tags(note.tags().iter().cloned())
            .with_frontmatter(frontmatter)
    }

    /// Adds aliases to the document.
    #[must_use]
    pub fn with_aliases(mut self, aliases: impl IntoIterator<Item = String>) -> Self {
        self.aliases = aliases.into_iter().collect();
        self
    }

    /// Adds tags to the document. Tags are normalized when the document is
    /// inserted into a [`SearchIndex`].
    #[must_use]
    pub fn with_tags(mut self, tags: impl IntoIterator<Item = String>) -> Self {
        self.tags = tags.into_iter().collect();
        self
    }

    /// Attaches parsed frontmatter for property queries.
    #[must_use]
    pub fn with_frontmatter(mut self, frontmatter: Frontmatter) -> Self {
        self.frontmatter = frontmatter;
        self
    }

    /// Marks this document as a canvas and records its text cards.
    #[must_use]
    pub fn with_cards(mut self, cards: impl IntoIterator<Item = String>) -> Self {
        self.canvas = true;
        self.cards = cards.into_iter().collect();
        self
    }

    /// Marks this document as a canvas even when it has no text cards.
    #[must_use]
    pub const fn with_canvas(mut self) -> Self {
        self.canvas = true;
        self
    }
}

/// A ranked full-text result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// Matching note identifier.
    pub id: NoteId,
    /// Matching vault-relative path.
    pub path: String,
    /// Resolved note title.
    pub title: String,
    /// Relative score; higher is a better match.
    pub score: u32,
    /// Strongest field that matched.
    pub matched_field: SearchField,
    /// Matching byte ranges inside the title.
    pub name_ranges: Vec<Range<usize>>,
    /// Matching byte ranges inside the note content, sorted and merged.
    pub content_ranges: Vec<Range<usize>>,
    /// Up to [`MAX_SNIPPET_LINES`] content lines around the first hits.
    pub lines: Vec<MatchLine>,
}

/// In-memory full-text index for one vault.
///
/// The index owns a prepared copy of every [`SearchDocument`], including the
/// structural ranges used by scoped operators, so repeated queries do not
/// re-parse note bodies.
#[derive(Debug, Default)]
pub struct SearchIndex {
    documents: BTreeMap<NoteId, PreparedDocument>,
}

impl SearchIndex {
    /// Creates an empty index.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of indexed documents.
    #[must_use]
    pub fn len(&self) -> usize {
        self.documents.len()
    }

    /// Returns whether the index holds no documents.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    /// Removes every document.
    pub fn clear(&mut self) {
        self.documents.clear();
    }

    /// Returns a stored document.
    #[must_use]
    pub fn get(&self, id: &NoteId) -> Option<&SearchDocument> {
        self.documents.get(id).map(|prepared| &prepared.document)
    }

    /// Iterates over stored documents in identifier order.
    pub fn documents(&self) -> impl Iterator<Item = &SearchDocument> {
        self.documents.values().map(|prepared| &prepared.document)
    }

    /// Inserts or replaces a document, returning the previous document.
    pub fn upsert(&mut self, document: SearchDocument) -> Option<SearchDocument> {
        let id = document.id.clone();
        let prepared = PreparedDocument::new(document);
        self.documents
            .insert(id, prepared)
            .map(|previous| previous.document)
    }

    /// Removes a document, returning it when it was present.
    pub fn remove(&mut self, id: &NoteId) -> Option<SearchDocument> {
        self.documents.remove(id).map(|prepared| prepared.document)
    }

    /// Runs a full-text and metadata search.
    #[must_use]
    pub fn search(&self, query: &FullTextQuery) -> Vec<SearchResult> {
        let Ok(program) = SearchProgram::new(&query.text) else {
            return Vec::new();
        };
        let filters: Vec<String> = query
            .tags
            .iter()
            .map(|tag| normalize_tag(tag))
            .filter(|tag| !tag.is_empty())
            .collect();
        let base_case = match query.case_sensitivity {
            CaseSensitivity::Sensitive => CaseMode::Sensitive,
            CaseSensitivity::Insensitive => CaseMode::Insensitive,
        };
        let folder = query
            .folder
            .as_deref()
            .map(|folder| folder.trim_matches('/'))
            .filter(|folder| !folder.is_empty());

        let mut results = Vec::new();
        for prepared in self.documents.values() {
            if folder.is_some_and(|folder| !path_in_folder(&prepared.document.path, folder)) {
                continue;
            }
            if let Some(result) = prepared.evaluate(&program, &filters, base_case) {
                results.push(result);
            }
        }

        results.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.title.len().cmp(&right.title.len()))
                .then_with(|| left.id.cmp(&right.id))
        });
        if query.limit > 0 {
            results.truncate(query.limit);
        }
        results
    }
}

/// A task list line inside a document.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskLine {
    range: Range<usize>,
    done: bool,
}

/// Structural ranges of one Markdown text, for scoped operators.
#[derive(Debug, Default)]
struct Structure {
    blocks: Vec<Range<usize>>,
    sections: Vec<Range<usize>>,
    tasks: Vec<TaskLine>,
}

/// One prepared canvas text card.
#[derive(Debug)]
struct PreparedCard {
    text: String,
    tags: Vec<String>,
    structure: Structure,
}

/// A note prepared for repeated [`NoteQuery`] checks.
#[derive(Debug)]
pub struct SearchableNote(PreparedDocument);

impl SearchableNote {
    /// Prepares `document`.
    #[must_use]
    pub fn new(document: SearchDocument) -> Self {
        Self(PreparedDocument::new(document))
    }
}

impl PartialEq for SearchableNote {
    fn eq(&self, other: &Self) -> bool {
        self.0.document == other.0.document
    }
}

/// A search query that answers yes or no for one note at a time.
#[derive(Debug)]
pub struct NoteQuery(Option<SearchProgram>);

impl NoteQuery {
    /// Compiles `query`. One with an invalid regular expression matches
    /// nothing, as in search.
    #[must_use]
    pub fn new(query: &str) -> Self {
        Self(SearchProgram::new(query).ok())
    }

    /// Whether `note` matches.
    #[must_use]
    pub fn matches(&self, note: &SearchableNote) -> bool {
        self.0.as_ref().is_some_and(|program| {
            note.0
                .evaluate(program, &[], CaseMode::Insensitive)
                .is_some()
        })
    }
}

/// A document with pre-parsed structure ready for matching.
#[derive(Debug)]
struct PreparedDocument {
    document: SearchDocument,
    normalized_tags: Vec<String>,
    structure: Structure,
    cards: Vec<PreparedCard>,
}

impl PreparedDocument {
    fn new(document: SearchDocument) -> Self {
        let normalized_tags = document.tags.iter().map(|tag| normalize_tag(tag)).collect();
        let structure = if document.canvas {
            Structure::default()
        } else {
            parse_structure(&document.content)
        };
        let cards = document
            .cards
            .iter()
            .map(|card| {
                let tags = crate::markdown::Document::parse(card, "")
                    .tags
                    .iter()
                    .map(|tag| normalize_tag(&tag.name))
                    .collect();
                PreparedCard {
                    text: card.clone(),
                    tags,
                    structure: parse_structure(card),
                }
            })
            .collect();
        Self {
            document,
            normalized_tags,
            structure,
            cards,
        }
    }

    fn has_all_tags(&self, filters: &[String]) -> bool {
        filters
            .iter()
            .all(|tag| tags_contain(&self.normalized_tags, tag))
    }

    fn evaluate(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if self.document.canvas {
            self.evaluate_canvas(program, filters, base_case)
        } else {
            self.evaluate_note(program, filters, base_case)
        }
    }

    fn evaluate_note(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if !self.has_all_tags(filters) {
            return None;
        }
        let content = self.document.content.as_str();
        let mut hits = MatchAccumulator::default();
        if program.is_empty() {
            if filters.is_empty() {
                return None;
            }
            hits.tag = filters.len();
            for tag in filters {
                tag_occurrences(tag, content, 0, &mut hits.content);
            }
            return Some(self.finish(hits, content));
        }
        let view = SearchableView {
            document: &self.document,
            name: file_name(&self.document.path),
            tags: &self.normalized_tags,
            structure: &self.structure,
        };
        let scope = EvalScope {
            text: content,
            base: 0,
            kind: ScopeKind::Note,
            target: RangeTarget::Content,
            parts: None,
        };
        if !eval_node(&program.root, &view, scope, base_case, &mut hits) {
            return None;
        }
        Some(self.finish(hits, content))
    }

    fn evaluate_canvas(
        &self,
        program: &SearchProgram,
        filters: &[String],
        base_case: CaseMode,
    ) -> Option<SearchResult> {
        if program.is_empty() && filters.is_empty() {
            return None;
        }
        let name = file_name(&self.document.path);
        let whole_structure = Structure::default();
        let mut joined = String::new();
        let mut bases = Vec::with_capacity(self.cards.len());
        for card in &self.cards {
            if !joined.is_empty() {
                joined.push('\n');
            }
            bases.push(joined.len());
            joined.push_str(&card.text);
        }

        let mut parts = vec![CanvasPart {
            view: SearchableView {
                document: &self.document,
                name,
                tags: &[],
                structure: &whole_structure,
            },
            text: "",
            base: 0,
            kind: ScopeKind::CanvasFile,
        }];
        parts.extend(
            self.cards
                .iter()
                .zip(bases.iter().copied())
                .map(|(card, base)| CanvasPart {
                    view: SearchableView {
                        document: &self.document,
                        name,
                        tags: &card.tags,
                        structure: &card.structure,
                    },
                    text: &card.text,
                    base,
                    kind: ScopeKind::Text,
                }),
        );

        let mut hits = MatchAccumulator::default();
        let matched = !program.is_empty()
            && parts.first().is_some_and(|whole| {
                eval_node(
                    &program.root,
                    &whole.view,
                    whole.scope(&parts),
                    base_case,
                    &mut hits,
                )
            });

        let mut card_matched = false;
        for (card, part) in self.cards.iter().zip(parts.iter().skip(1)) {
            if !filters.iter().all(|tag| tags_contain(&card.tags, tag)) {
                continue;
            }
            if program.is_empty() {
                if !filters.is_empty() {
                    card_matched = true;
                    for tag in filters {
                        tag_occurrences(tag, &card.text, part.base, &mut hits.content);
                    }
                }
                continue;
            }
            let mut local = MatchAccumulator::default();
            if eval_node(
                &program.root,
                &part.view,
                part.scope(&parts),
                base_case,
                &mut local,
            ) {
                card_matched = true;
                hits.extend(local);
            }
        }
        if !matched && !card_matched {
            return None;
        }
        Some(self.finish(hits, &joined))
    }

    fn finish(&self, hits: MatchAccumulator, content_text: &str) -> SearchResult {
        let name_ranges = merge_ranges(hits.title);
        let content_ranges = merge_ranges(hits.content);
        let mut lines = if content_ranges.is_empty() {
            Vec::new()
        } else {
            match_lines(content_text, &content_ranges)
        };
        lines.truncate(MAX_SNIPPET_LINES);

        let mut score: u32 = 0;
        let mut matched_field = SearchField::All;
        let improve = |candidate: SearchField, current: &mut SearchField| {
            if candidate.priority() > current.priority() {
                *current = candidate;
            }
        };
        if !name_ranges.is_empty() {
            score = score
                .saturating_add(260)
                .saturating_add(occurrence_bonus(name_ranges.len()));
            improve(SearchField::Title, &mut matched_field);
        }
        if !hits.alias.is_empty() {
            score = score
                .saturating_add(220)
                .saturating_add(occurrence_bonus(hits.alias.len()));
            improve(SearchField::Alias, &mut matched_field);
        }
        if !hits.path.is_empty() {
            score = score
                .saturating_add(180)
                .saturating_add(occurrence_bonus(hits.path.len()));
            improve(SearchField::Path, &mut matched_field);
        }
        if hits.name_hit {
            score = score.saturating_add(200);
            improve(SearchField::Title, &mut matched_field);
        }
        if hits.property > 0 {
            score = score
                .saturating_add(250)
                .saturating_add(occurrence_bonus(hits.property));
            improve(SearchField::Property, &mut matched_field);
        }
        if hits.tag > 0 {
            score = score
                .saturating_add(300)
                .saturating_add(occurrence_bonus(hits.tag));
            improve(SearchField::Tag, &mut matched_field);
        }
        if !content_ranges.is_empty() {
            score = score
                .saturating_add(100)
                .saturating_add(occurrence_bonus(content_ranges.len()));
            improve(SearchField::Content, &mut matched_field);
        }

        SearchResult {
            id: self.document.id.clone(),
            path: self.document.path.clone(),
            title: self.document.title.clone(),
            score,
            matched_field,
            name_ranges,
            content_ranges,
            lines,
        }
    }
}
