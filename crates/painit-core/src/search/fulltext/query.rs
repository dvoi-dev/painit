//! Search query syntax: the expression tree, parser, and compiled matcher.

use fancy_regex::{Regex, RegexBuilder};

use super::normalize_tag;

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
pub(super) enum CaseMode {
    Insensitive,
    Sensitive,
}

#[derive(Debug, Clone)]
pub(super) struct SearchProgram {
    expr: SearchExpr,
    pub(super) root: CompiledNode,
}

impl SearchProgram {
    pub(super) fn new(input: &str) -> Result<Self, SearchError> {
        let expr = parse_search(input);
        let root = compile_expr(&expr)?;
        Ok(Self { expr, root })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.expr.is_empty()
    }
}

#[derive(Debug, Clone)]
pub(super) enum CompiledNode {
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
