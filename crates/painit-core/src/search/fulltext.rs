//! Full-text search expressions, evaluation, and the in-memory index.

use std::collections::BTreeMap;
use std::ops::Range;

use fancy_regex::{Regex, RegexBuilder};

use crate::frontmatter::{Frontmatter, MetadataValue};
use crate::index::CaseSensitivity;
use crate::note::NoteId;

/// Maximum number of match lines attached to one full-text result.
pub const MAX_SNIPPET_LINES: usize = 3;

/// Narrowest snippet window, in bytes, around the first hit on a line.
const SNIPPET_WIDTH: usize = 160;

/// Lead-in bytes kept before the first hit on a snippet line.
const SNIPPET_LEAD: usize = 40;

/// What a snippet starts with when its line was cut on the left.
const ELLIPSIS: &str = "\u{2026}";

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

/// The field an expression is restricted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchScope {
    /// The note title, or the file name for `file:`.
    Title,
    /// The file name.
    File,
    /// The full vault path.
    Path,
    /// The note body.
    Content,
    /// A note tag.
    Tag,
    /// One line of the body.
    Line,
    /// One Markdown block.
    Block,
    /// One heading section.
    Section,
    /// One task list item.
    Task,
    /// One open task list item.
    TaskTodo,
    /// One completed task list item.
    TaskDone,
}

impl SearchScope {
    fn from_prefix(prefix: &str) -> Option<Self> {
        Some(match prefix {
            "file" => Self::File,
            "title" => Self::Title,
            "path" => Self::Path,
            "content" => Self::Content,
            "tag" => Self::Tag,
            "line" => Self::Line,
            "block" => Self::Block,
            "section" => Self::Section,
            "task" => Self::Task,
            "task-todo" => Self::TaskTodo,
            "task-done" => Self::TaskDone,
            _ => return None,
        })
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Title => "Match title",
            Self::File => "Match file name",
            Self::Path => "Match file path",
            Self::Content => "Match file content",
            Self::Tag => "Match tag",
            Self::Line => "Match line",
            Self::Block => "Match block",
            Self::Section => "Match section",
            Self::Task => "Match task",
            Self::TaskTodo => "Match task (todo)",
            Self::TaskDone => "Match task (done)",
        }
    }
}

/// Direction of a property comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyCompare {
    /// `[name:>value]`.
    Greater,
    /// `[name:<value]`.
    Less,
}

/// Parsed full-text search expression.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchExpr {
    /// Every child matches; an empty group matches nothing.
    All(Vec<Self>),
    /// Any child matches.
    Any(Vec<Self>),
    /// The child does not match.
    Not(Box<Self>),
    /// A bare word.
    Text(String),
    /// A quoted phrase.
    Exact(String),
    /// `/pattern/flags`.
    Regex {
        /// Regular expression source.
        pattern: String,
        /// Flag letters (`i`, `m`, `s`).
        flags: String,
    },
    /// `match-case:`.
    CaseSensitive(Box<Self>),
    /// `ignore-case:`.
    CaseInsensitive(Box<Self>),
    /// `scope:term`.
    Field(SearchScope, Box<Self>),
    /// `[name]`.
    HasProperty(String),
    /// `[name:null]`.
    PropertyEmpty(String),
    /// `[name:true]` or `[name:false]`.
    PropertyBool(String, bool),
    /// `[name:>value]` or `[name:<value]`.
    PropertyCompare(String, PropertyCompare, String),
    /// `[name:value]`, matching the value as a query.
    PropertyMatch(String, Box<Self>),
}

impl SearchExpr {
    /// Renders the tree in Obsidian's "Explain search terms" format.
    #[must_use]
    pub fn explain(&self) -> String {
        let mut out = String::new();
        self.explain_into(&mut out, 0);
        out
    }

    fn explain_into(&self, out: &mut String, depth: usize) {
        let indent = "  ".repeat(depth);
        let mut line = |text: &str| {
            out.push_str(&indent);
            out.push_str(text);
            out.push('\n');
        };
        match self {
            Self::All(children) => {
                line("Match all of");
                for child in children {
                    child.explain_into(out, depth.saturating_add(1));
                }
            }
            Self::Any(children) => {
                line("Match any of");
                for child in children {
                    child.explain_into(out, depth.saturating_add(1));
                }
            }
            Self::Not(child) => {
                line("Excluding");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::Text(text) => line(&format!("Matches text: \"{text}\"")),
            Self::Exact(text) => line(&format!("Contains exact text: {text}")),
            Self::Regex { pattern, flags } => {
                line(&format!("Matches regex: /{pattern}/{flags}"));
            }
            Self::CaseSensitive(child) => {
                line("Case sensitive");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::CaseInsensitive(child) => {
                line("Case insensitive");
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::Field(field, child) => {
                line(field.label());
                child.explain_into(out, depth.saturating_add(1));
            }
            Self::HasProperty(name) => line(&format!("Contains property: {name}")),
            Self::PropertyEmpty(name) => line(&format!("Is empty: {name}")),
            Self::PropertyBool(name, true) => line(&format!("Is true: {name}")),
            Self::PropertyBool(name, false) => line(&format!("Is false: {name}")),
            Self::PropertyCompare(name, PropertyCompare::Greater, value) => {
                line(&format!("Greater than: {name} > {value}"));
            }
            Self::PropertyCompare(name, PropertyCompare::Less, value) => {
                line(&format!("Less than: {name} < {value}"));
            }
            Self::PropertyMatch(name, child) => {
                line(&format!("Contains property: {name}"));
                child.explain_into(out, depth.saturating_add(1));
            }
        }
    }

    /// Whether the expression holds no term able to match anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::All(children) | Self::Any(children) => children.iter().all(Self::is_empty),
            Self::Not(child)
            | Self::CaseSensitive(child)
            | Self::CaseInsensitive(child)
            | Self::Field(_, child)
            | Self::PropertyMatch(_, child) => child.is_empty(),
            Self::Text(text) | Self::Exact(text) => text.is_empty(),
            Self::Regex { pattern, .. } => pattern.is_empty(),
            Self::HasProperty(name) | Self::PropertyEmpty(name) | Self::PropertyBool(name, _) => {
                name.is_empty()
            }
            Self::PropertyCompare(name, _, value) => name.is_empty() || value.is_empty(),
        }
    }
}

/// Parses a query string. Never fails: half-typed input is read as far as it
/// goes, the way Obsidian's search field does while typing.
#[must_use]
pub fn parse_search(input: &str) -> SearchExpr {
    let mut parser = QueryParser {
        chars: input.chars().collect(),
        pos: 0,
        nesting: 0,
    };
    let first = parser.or(None);
    parser.skip_ws();
    if parser.pos < parser.chars.len() {
        parser.pos = parser.pos.saturating_add(1);
        let rest = parser.or(None);
        return simplify_expr(SearchExpr::All(vec![first, rest]));
    }
    simplify_expr(first)
}

/// Returns the "Explain search terms" tree for `input`.
#[must_use]
pub fn explain_search(input: &str) -> String {
    parse_search(input).explain()
}

/// Flattens single-child groups and nested groups of the same kind.
fn simplify_expr(expr: SearchExpr) -> SearchExpr {
    match expr {
        SearchExpr::All(children) => {
            let mut flat = Vec::new();
            for child in children.into_iter().map(simplify_expr) {
                match child {
                    SearchExpr::All(inner) if !inner.is_empty() => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.len() == 1 {
                flat.pop().unwrap_or_else(|| SearchExpr::All(Vec::new()))
            } else {
                SearchExpr::All(flat)
            }
        }
        SearchExpr::Any(children) => {
            let mut flat = Vec::new();
            for child in children.into_iter().map(simplify_expr) {
                match child {
                    SearchExpr::Any(inner) => flat.extend(inner),
                    other => flat.push(other),
                }
            }
            if flat.len() == 1 {
                flat.pop().unwrap_or_else(|| SearchExpr::Any(Vec::new()))
            } else {
                SearchExpr::Any(flat)
            }
        }
        SearchExpr::Not(child) => SearchExpr::Not(Box::new(simplify_expr(*child))),
        SearchExpr::CaseSensitive(child) => {
            SearchExpr::CaseSensitive(Box::new(simplify_expr(*child)))
        }
        SearchExpr::CaseInsensitive(child) => {
            SearchExpr::CaseInsensitive(Box::new(simplify_expr(*child)))
        }
        SearchExpr::Field(field, child) => {
            SearchExpr::Field(field, Box::new(simplify_expr(*child)))
        }
        SearchExpr::PropertyMatch(name, child) => {
            SearchExpr::PropertyMatch(name, Box::new(simplify_expr(*child)))
        }
        other => other,
    }
}

/// How deep groups, negations and scopes may nest in a query. Parsing and
/// matching both recurse once per level.
const MAX_QUERY_NESTING: usize = 64;

struct QueryParser {
    chars: Vec<char>,
    pos: usize,
    nesting: usize,
}

impl QueryParser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos.saturating_add(offset)).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn at_terminator(&self, close: Option<char>) -> bool {
        match (self.peek(), close) {
            (None, _) => true,
            (Some(found), Some(close)) if found == close => true,
            _ => false,
        }
    }

    fn at_keyword(&self, word: &str) -> bool {
        for (index, expected) in word.chars().enumerate() {
            if self.peek_at(index) != Some(expected) {
                return false;
            }
        }
        self.peek_at(word.chars().count())
            .is_none_or(|found| found.is_whitespace() || found == '(' || found == ')')
    }

    fn at_or(&self) -> bool {
        self.at_keyword("OR")
    }

    fn nothing_follows(&self, offset: usize, close: Option<char>) -> bool {
        let mut index = offset;
        while self.peek_at(index).is_some_and(char::is_whitespace) {
            index = index.saturating_add(1);
        }
        match (self.peek_at(index), close) {
            (None, _) => true,
            (Some(found), Some(close)) => found == close,
            _ => false,
        }
    }

    fn at_dangling_and(&self, close: Option<char>) -> bool {
        self.at_keyword("AND") && self.nothing_follows(3, close)
    }

    fn or(&mut self, close: Option<char>) -> SearchExpr {
        let mut branches = vec![self.and(close)];
        loop {
            self.skip_ws();
            if self.at_or() {
                self.pos = self.pos.saturating_add(2);
                branches.push(self.and(close));
            } else {
                break;
            }
        }
        if branches.len() == 1 {
            branches
                .pop()
                .unwrap_or_else(|| SearchExpr::All(Vec::new()))
        } else {
            SearchExpr::Any(branches)
        }
    }

    fn and(&mut self, close: Option<char>) -> SearchExpr {
        let mut terms = Vec::new();
        loop {
            self.skip_ws();
            if self.at_terminator(close) || self.at_or() {
                break;
            }
            if close.is_none() && self.peek() == Some(')') {
                self.pos = self.pos.saturating_add(1);
                continue;
            }
            if self.at_dangling_and(close) {
                self.pos = self.pos.saturating_add(3);
                terms.push(SearchExpr::All(Vec::new()));
                continue;
            }
            match self.unary(close) {
                Some(term) => terms.push(term),
                None => break,
            }
        }
        SearchExpr::All(terms)
    }

    fn unary(&mut self, close: Option<char>) -> Option<SearchExpr> {
        if self.nesting >= MAX_QUERY_NESTING {
            // Nothing past this depth can be meant: drop the rest of the query.
            self.pos = self.chars.len();
            return None;
        }
        self.nesting = self.nesting.saturating_add(1);
        let term = self.unary_term(close);
        self.nesting = self.nesting.saturating_sub(1);
        term
    }

    fn unary_term(&mut self, close: Option<char>) -> Option<SearchExpr> {
        if self.peek() == Some('-') {
            if self.nothing_follows(1, close) {
                self.pos = self.pos.saturating_add(1);
                self.skip_ws();
                return None;
            }
            self.pos = self.pos.saturating_add(1);
            return self.unary(close).map_or_else(
                || Some(SearchExpr::Text("-".to_owned())),
                |child| Some(SearchExpr::Not(Box::new(child))),
            );
        }
        self.primary(close)
    }

    fn primary(&mut self, close: Option<char>) -> Option<SearchExpr> {
        match self.peek()? {
            '(' => {
                self.pos = self.pos.saturating_add(1);
                let inner = self.or(Some(')'));
                if self.peek() == Some(')') {
                    self.pos = self.pos.saturating_add(1);
                }
                Some(inner)
            }
            '"' => {
                self.pos = self.pos.saturating_add(1);
                Some(SearchExpr::Exact(self.quoted()))
            }
            '/' => {
                self.pos = self.pos.saturating_add(1);
                Some(self.regex())
            }
            '[' => {
                self.pos = self.pos.saturating_add(1);
                Some(self.property())
            }
            _ => self.word(close),
        }
    }

    fn regex(&mut self) -> SearchExpr {
        let mut pattern = String::new();
        let mut closed = false;
        while let Some(found) = self.peek() {
            self.pos = self.pos.saturating_add(1);
            if found == '\\' {
                pattern.push(found);
                if let Some(next) = self.peek() {
                    pattern.push(next);
                    self.pos = self.pos.saturating_add(1);
                }
            } else if found == '/' {
                closed = true;
                break;
            } else {
                pattern.push(found);
            }
        }
        let mut flags = String::new();
        if closed {
            while let Some(found) = self.peek() {
                if found.is_ascii_alphabetic() {
                    flags.push(found);
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
        }
        SearchExpr::Regex { pattern, flags }
    }

    fn quoted(&mut self) -> String {
        let mut out = String::new();
        while let Some(found) = self.peek() {
            self.pos = self.pos.saturating_add(1);
            match found {
                '\\' if self.peek() == Some('"') => {
                    out.push('"');
                    self.pos = self.pos.saturating_add(1);
                }
                '"' => break,
                other => out.push(other),
            }
        }
        out
    }

    fn word(&mut self, close: Option<char>) -> Option<SearchExpr> {
        let start = self.pos;
        let mut word = String::new();
        while let Some(found) = self.peek() {
            if found.is_whitespace() || found == '(' || found == ')' || Some(found) == close {
                break;
            }
            if found == ':' {
                let prefix = word.as_str();
                let is_prefix = SearchScope::from_prefix(prefix).is_some()
                    || prefix == "match-case"
                    || prefix == "ignore-case";
                if is_prefix {
                    self.pos = self.pos.saturating_add(1);
                    let inner = self
                        .unary(close)
                        .unwrap_or_else(|| SearchExpr::Text(String::new()));
                    return Some(match prefix {
                        "match-case" => SearchExpr::CaseSensitive(Box::new(inner)),
                        "ignore-case" => SearchExpr::CaseInsensitive(Box::new(inner)),
                        other => {
                            let field = SearchScope::from_prefix(other)?;
                            SearchExpr::Field(field, Box::new(inner))
                        }
                    });
                }
            }
            if found == '"' && word.is_empty() {
                break;
            }
            word.push(found);
            self.pos = self.pos.saturating_add(1);
        }
        if word.is_empty() {
            if self.pos == start {
                self.pos = self.pos.saturating_add(1);
            }
            return None;
        }
        Some(SearchExpr::Text(word))
    }

    fn property(&mut self) -> SearchExpr {
        let mut name = String::new();
        while let Some(found) = self.peek() {
            if found == ']' || found == ':' {
                break;
            }
            name.push(found);
            self.pos = self.pos.saturating_add(1);
        }
        let name = name.trim().trim_matches('"').trim().to_owned();
        match self.peek() {
            Some(']') => {
                self.pos = self.pos.saturating_add(1);
                SearchExpr::HasProperty(name)
            }
            Some(':') => {
                self.pos = self.pos.saturating_add(1);
                self.skip_ws();
                let value_start = self.pos;
                let value = self.or(Some(']'));
                let raw: String = self
                    .chars
                    .get(value_start..self.pos)
                    .map_or_else(String::new, |slice| slice.iter().collect());
                if self.peek() == Some(']') {
                    self.pos = self.pos.saturating_add(1);
                }
                let raw = raw.trim();
                if raw == "null" {
                    SearchExpr::PropertyEmpty(name)
                } else if raw == "true" {
                    SearchExpr::PropertyBool(name, true)
                } else if raw == "false" {
                    SearchExpr::PropertyBool(name, false)
                } else if let Some(value) = raw.strip_prefix('>') {
                    SearchExpr::PropertyCompare(
                        name,
                        PropertyCompare::Greater,
                        value.trim().to_owned(),
                    )
                } else if let Some(value) = raw.strip_prefix('<') {
                    SearchExpr::PropertyCompare(
                        name,
                        PropertyCompare::Less,
                        value.trim().to_owned(),
                    )
                } else {
                    SearchExpr::PropertyMatch(name, Box::new(value))
                }
            }
            _ => SearchExpr::HasProperty(name),
        }
    }
}

/// An error while compiling a full-text query.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    /// A `/pattern/` could not be compiled.
    #[error("invalid regex: {0}")]
    Regex(String),
}

/// Returns a diagnostic for a query that cannot be compiled, such as one with
/// an invalid regular expression.
#[must_use]
pub fn search_query_error(input: &str) -> Option<String> {
    SearchProgram::new(input)
        .err()
        .map(|error| error.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseMode {
    Insensitive,
    Sensitive,
}

#[derive(Debug, Clone)]
struct SearchProgram {
    expr: SearchExpr,
    root: CompiledNode,
}

impl SearchProgram {
    fn new(input: &str) -> Result<Self, SearchError> {
        let expr = parse_search(input);
        let root = compile_expr(&expr)?;
        Ok(Self { expr, root })
    }

    fn is_empty(&self) -> bool {
        self.expr.is_empty()
    }
}

#[derive(Debug, Clone)]
enum CompiledNode {
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Text {
        insensitive: Regex,
        sensitive: Regex,
    },
    Tag(String),
    Field(SearchScope, Box<Self>),
    Case(CaseMode, Box<Self>),
    HasProperty(String),
    PropertyEmpty(String),
    PropertyBool(String, bool),
    PropertyCompare(String, PropertyCompare, String),
    PropertyMatch(String, Box<Self>),
}

fn compile_expr(expr: &SearchExpr) -> Result<CompiledNode, SearchError> {
    Ok(match expr {
        SearchExpr::All(children) => CompiledNode::All(
            children
                .iter()
                .map(compile_expr)
                .collect::<Result<_, _>>()?,
        ),
        SearchExpr::Any(children) => CompiledNode::Any(
            children
                .iter()
                .map(compile_expr)
                .collect::<Result<_, _>>()?,
        ),
        SearchExpr::Not(child) => CompiledNode::Not(Box::new(compile_expr(child)?)),
        SearchExpr::Text(text) | SearchExpr::Exact(text) => compile_literal(text)?,
        SearchExpr::Regex { pattern, flags } => {
            let build = |insensitive: CaseMode| {
                RegexBuilder::new(pattern)
                    .case_insensitive(
                        matches!(insensitive, CaseMode::Insensitive) || flags.contains('i'),
                    )
                    .multi_line(flags.contains('m'))
                    .dot_matches_new_line(flags.contains('s'))
                    .build()
                    .map_err(|error: fancy_regex::Error| SearchError::Regex(error.to_string()))
            };
            CompiledNode::Text {
                insensitive: build(CaseMode::Insensitive)?,
                sensitive: build(CaseMode::Sensitive)?,
            }
        }
        SearchExpr::CaseSensitive(child) => {
            CompiledNode::Case(CaseMode::Sensitive, Box::new(compile_expr(child)?))
        }
        SearchExpr::CaseInsensitive(child) => {
            CompiledNode::Case(CaseMode::Insensitive, Box::new(compile_expr(child)?))
        }
        SearchExpr::Field(SearchScope::Tag, child) => match child.as_ref() {
            SearchExpr::Text(tag) | SearchExpr::Exact(tag) => CompiledNode::Tag(normalize_tag(tag)),
            other => CompiledNode::Field(SearchScope::Tag, Box::new(compile_expr(other)?)),
        },
        SearchExpr::Field(field, child) => {
            CompiledNode::Field(*field, Box::new(compile_expr(child)?))
        }
        SearchExpr::HasProperty(name) => CompiledNode::HasProperty(name.to_lowercase()),
        SearchExpr::PropertyEmpty(name) => CompiledNode::PropertyEmpty(name.to_lowercase()),
        SearchExpr::PropertyBool(name, value) => {
            CompiledNode::PropertyBool(name.to_lowercase(), *value)
        }
        SearchExpr::PropertyCompare(name, compare, value) => {
            CompiledNode::PropertyCompare(name.to_lowercase(), *compare, value.clone())
        }
        SearchExpr::PropertyMatch(name, child) => {
            CompiledNode::PropertyMatch(name.to_lowercase(), Box::new(compile_expr(child)?))
        }
    })
}

fn compile_literal(text: &str) -> Result<CompiledNode, SearchError> {
    let escaped = fancy_regex::escape(text);
    let build = |case: CaseMode| {
        RegexBuilder::new(&escaped)
            .case_insensitive(matches!(case, CaseMode::Insensitive))
            .build()
            .map_err(|error: fancy_regex::Error| SearchError::Regex(error.to_string()))
    };
    Ok(CompiledNode::Text {
        insensitive: build(CaseMode::Insensitive)?,
        sensitive: build(CaseMode::Sensitive)?,
    })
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
        let whole_view = SearchableView {
            document: &self.document,
            name,
            tags: &[],
            structure: &whole_structure,
        };
        let mut hits = MatchAccumulator::default();
        let matched = if program.is_empty() {
            false
        } else {
            let scope = EvalScope {
                text: "",
                base: 0,
                kind: ScopeKind::CanvasFile,
                target: RangeTarget::Content,
            };
            eval_node(&program.root, &whole_view, scope, base_case, &mut hits)
        };

        let mut joined = String::new();
        let mut bases = Vec::with_capacity(self.cards.len());
        for card in &self.cards {
            if !joined.is_empty() {
                joined.push('\n');
            }
            bases.push(joined.len());
            joined.push_str(&card.text);
        }

        let mut card_matched = false;
        for (card, base) in self.cards.iter().zip(bases.iter().copied()) {
            if !filters.iter().all(|tag| tags_contain(&card.tags, tag)) {
                continue;
            }
            if program.is_empty() {
                if !filters.is_empty() {
                    card_matched = true;
                    for tag in filters {
                        tag_occurrences(tag, &card.text, base, &mut hits.content);
                    }
                }
                continue;
            }
            let view = SearchableView {
                document: &self.document,
                name,
                tags: &card.tags,
                structure: &card.structure,
            };
            let scope = EvalScope {
                text: &card.text,
                base,
                kind: ScopeKind::Text,
                target: RangeTarget::Content,
            };
            let mut local = MatchAccumulator::default();
            if eval_node(&program.root, &view, scope, base_case, &mut local) {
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

/// Score added for repeated occurrences, capped so one noisy field cannot
/// dominate the result.
fn occurrence_bonus(count: usize) -> u32 {
    if count > 5 {
        50
    } else {
        u32::try_from(count).map_or(0, |count| count.saturating_mul(10))
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn path_in_folder(path: &str, folder: &str) -> bool {
    let path = path.to_lowercase();
    let prefix = format!("{}/", folder.to_lowercase());
    path.starts_with(&prefix)
}

fn tags_contain(tags: &[String], wanted: &str) -> bool {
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
struct SearchableView<'a> {
    document: &'a SearchDocument,
    name: &'a str,
    tags: &'a [String],
    structure: &'a Structure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    /// Whole note: bare terms match title, aliases, path, and content.
    Note,
    /// Canvas file: bare terms match only the file name.
    CanvasFile,
    /// One part of a document: bare terms match only this text.
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeTarget {
    Title,
    Alias,
    Path,
    Name,
    Content,
    Discard,
}

#[derive(Clone, Copy)]
struct EvalScope<'a> {
    text: &'a str,
    base: usize,
    kind: ScopeKind,
    target: RangeTarget,
}

#[derive(Debug, Default)]
struct MatchAccumulator {
    title: Vec<Range<usize>>,
    alias: Vec<Range<usize>>,
    path: Vec<Range<usize>>,
    content: Vec<Range<usize>>,
    name_hit: bool,
    tag: usize,
    property: usize,
}

impl MatchAccumulator {
    fn extend(&mut self, other: Self) {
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

fn eval_node(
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
            !eval_node(child, view, scope, case, &mut local)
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
/// line to show and highlights the key, matching Obsidian's result rows.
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
            let key = raw_key.trim_matches('"');
            let matches = if lead == 0 {
                key.eq_ignore_ascii_case(name) || (dotted && key.eq_ignore_ascii_case(last))
            } else {
                dotted && key.eq_ignore_ascii_case(last)
            };
            if matches && let Some(key_at) = body_line.find(raw_key) {
                let quote = usize::from(raw_key.starts_with('"'));
                let start = at.saturating_add(key_at).saturating_add(quote);
                let end = at
                    .saturating_add(key_at)
                    .saturating_add(raw_key.len())
                    .saturating_sub(quote);
                return Some(start..end);
            }
        }
        at = at.saturating_add(line.len());
    }
    None
}

/// Highlights where a matched tag is written: inline `#tag` and `#tag/sub`,
/// and the bare name on a frontmatter `tags:` line or its list items.
fn tag_occurrences(tag: &str, text: &str, base: usize, out: &mut Vec<Range<usize>>) {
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
    let mut line_at = 0;
    for line in frontmatter.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let trimmed = body.trim_start();
        if trimmed.starts_with("tags:") || trimmed.starts_with("tag:") || trimmed.starts_with("- ")
        {
            let mut search_at = 0;
            while let Some(found) = body.get(search_at..).and_then(|rest| rest.find(&tag)) {
                let start = search_at.saturating_add(found);
                let before_ok = body
                    .get(..start)
                    .and_then(|prefix| prefix.chars().next_back())
                    .is_none_or(|character| {
                        !character.is_alphanumeric() && character != '_' && character != '/'
                    });
                let end = start.saturating_add(tag.len());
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
                search_at = start.saturating_add(1);
            }
        }
        line_at = line_at.saturating_add(line.len());
    }
}

fn tag_candidate_len(text: &str) -> usize {
    text.char_indices()
        .take_while(|(_, character)| {
            character.is_alphanumeric() || matches!(character, '_' | '-' | '/')
        })
        .map(|(at, character)| at.saturating_add(character.len_utf8()))
        .last()
        .unwrap_or(0)
}

fn parse_structure(content: &str) -> Structure {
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

/// Normalizes a tag by dropping a leading `#` and trailing `/` and folding
/// case.
fn normalize_tag(tag: &str) -> String {
    tag.trim()
        .trim_start_matches('#')
        .trim_end_matches('/')
        .to_lowercase()
}

/// Sorts and merges overlapping or adjacent byte ranges.
fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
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

/// Clamps `at` into `text` and rounds it down to a character boundary.
fn floor_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_sub(1);
    }
    at
}

/// Clamps `at` into `text` and rounds it up to a character boundary.
fn ceil_byte(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at = at.saturating_add(1);
    }
    at
}

/// Groups hit ranges by line and windows each hit line around its first hit.
///
/// Ranges are byte offsets into `text`. Each returned snippet has a few words
/// of lead-in and an ellipsis when the line was cut, and its ranges are
/// rewritten against the snippet. The line number is one-based. Every line
/// also carries the non-blank lines directly above and below it, for the
/// expandable ±1 line context in the Search pane.
// Adapted from Scoria (MIT, (c) 2026 ragtux).
#[must_use]
pub fn match_lines(text: &str, ranges: &[Range<usize>]) -> Vec<MatchLine> {
    let entries: Vec<(usize, usize, &str)> = {
        let mut entries = Vec::new();
        let mut at: usize = 0;
        for raw in text.split_inclusive('\n') {
            let body = raw.trim_end_matches(['\n', '\r']);
            entries.push((at, raw.len(), body));
            at = at.saturating_add(raw.len());
        }
        entries
    };

    let mut lines = Vec::new();
    let mut range_index = 0;
    for (index, &(line_start, raw_len, body)) in entries.iter().enumerate() {
        let line_end = line_start.saturating_add(raw_len);
        let mut hits: Vec<Range<usize>> = Vec::new();
        while let Some(range) = ranges.get(range_index) {
            if range.start >= line_end {
                break;
            }
            let start = floor_byte(body, range.start.saturating_sub(line_start));
            let end = ceil_byte(body, range.end.saturating_sub(line_start));
            if end > start {
                hits.push(start..end);
            }
            if range.end <= line_end {
                range_index = range_index.saturating_add(1);
            } else {
                break;
            }
        }

        if let Some(first_hit) = hits.first() {
            let first = first_hit.start;
            let mut window_start = floor_byte(body, first.saturating_sub(SNIPPET_LEAD));
            if window_start > 0
                && let Some(lead_in) = body.get(window_start..first)
                && let Some((at, whitespace)) = lead_in
                    .char_indices()
                    .find(|(_, character)| character.is_whitespace())
            {
                window_start = window_start
                    .saturating_add(at)
                    .saturating_add(whitespace.len_utf8());
            }
            let window_end = ceil_byte(body, window_start.saturating_add(SNIPPET_WIDTH));
            let window = body.get(window_start..window_end).unwrap_or("");
            let snippet = window.trim_start();
            let base = window_start.saturating_add(window.len().saturating_sub(snippet.len()));
            let (prefix, shift) = if window_start > 0 {
                (ELLIPSIS, ELLIPSIS.len())
            } else {
                ("", 0)
            };

            let mut line_snippet = String::with_capacity(prefix.len() + snippet.len());
            line_snippet.push_str(prefix);
            line_snippet.push_str(snippet);
            let before = context_line(index.checked_sub(1).and_then(|at| entries.get(at)));
            let after = context_line(entries.get(index.saturating_add(1)));
            let line_number = u32::try_from(index.saturating_add(1)).unwrap_or(u32::MAX);
            lines.push(MatchLine {
                line: line_number,
                offset: line_start,
                snippet: line_snippet,
                ranges: hits
                    .iter()
                    .filter(|hit| hit.start >= base && hit.end <= window_end)
                    .filter_map(|hit| {
                        let start = hit.start.checked_sub(base)?.checked_add(shift)?;
                        let end = hit.end.checked_sub(base)?.checked_add(shift)?;
                        Some(start..end)
                    })
                    .collect(),
                before,
                after,
            });
        }

        if range_index >= ranges.len() {
            break;
        }
    }
    lines
}

fn context_line(entry: Option<&(usize, usize, &str)>) -> Option<String> {
    let (_, _, body) = entry?;
    let trimmed = body.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
