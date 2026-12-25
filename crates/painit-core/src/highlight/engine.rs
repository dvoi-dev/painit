//! Prism's tokenizer, ported.
//!
//! A rendered code block is highlighted with Prism.js, so a theme
//! addresses `.token.keyword` and the token *names* are the compatibility
//! surface. Matching the names without matching the algorithm would not do:
//! Prism's output depends on the order its grammar's keys are declared in, on
//! a greedy pattern's right to reach across tokens already matched, and on the
//! rematch that follows when one does. This is a port of `matchGrammar` from
//! Prism's `components/prism-core.js`, so a grammar ported from the same
//! source produces the same tokens.
//!
//! Like Prism, it splices a doubly linked list, so a token costs the same in a
//! long block as in a short one. One structural difference, which does not
//! change the output: every node is a **byte range of the original text**
//! rather than a string. Prism only ever stores slices of the text it was given, so no
//! generality is lost, nothing is allocated per token, and the painter gets
//! the offsets it needs without measuring anything back.

use crate::highlight::compiled::{Compiled, compile};
use crate::highlight::grammar::Grammar;

/// A matched token, or a run of text no pattern claimed.
///
/// `Text` is Prism's bare string node; `Token` is its `Token`, whose
/// content is the tokens an `inside` grammar found, or a single `Text` when
/// the pattern had none. Every offset is into the text passed to
/// [`tokenize`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Text { start: usize, end: usize },
    Token(Token),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// The grammar key that matched: `keyword`, `string`, `comment`, …
    pub kind: &'static str,
    /// The pattern's `alias`, which Prism puts in the class list after the
    /// type and which a theme may address instead (`boolean important`).
    pub alias: &'static [&'static str],
    pub start: usize,
    pub end: usize,
    pub content: Vec<Node>,
}

impl Node {
    #[must_use]
    pub const fn start(&self) -> usize {
        match self {
            Self::Text { start, .. } => *start,
            Self::Token(token) => token.start,
        }
    }

    #[must_use]
    pub const fn end(&self) -> usize {
        match self {
            Self::Text { end, .. } => *end,
            Self::Token(token) => token.end,
        }
    }

    /// What Prism's `Token.length` counts: the source this node covers.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.end().saturating_sub(self.start())
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn shift(&mut self, by: usize) {
        match self {
            Self::Text { start, end } => {
                *start += by;
                *end += by;
            }
            Self::Token(t) => {
                t.start += by;
                t.end += by;
                for child in &mut t.content {
                    child.shift(by);
                }
            }
        }
    }
}

/// Prism's `_.tokenize(text, grammar)`.
#[must_use]
pub fn tokenize(text: &str, grammar: &'static Grammar) -> Vec<Node> {
    tokenize_compiled(text, compile(grammar), 0)
}

fn tokenize_compiled(text: &str, grammar: &'static Compiled, depth: usize) -> Vec<Node> {
    let mut list = NodeList::new(Node::Text {
        start: 0,
        end: text.len(),
    });
    let mut rematch = None;
    match_grammar(text, &mut list, grammar, END, 0, &mut rematch, depth);
    let mut list = list.into_vec();
    // An empty source leaves the one empty text node Prism also leaves;
    // dropping it keeps a painter from drawing a zero-width run.
    list.retain(|n| !n.is_empty());
    list
}

/// The link before the first and after the last node.
const END: usize = 0;

/// One place in a [`NodeList`]. The sentinel at [`END`] holds no node.
struct Slot {
    node: Option<Node>,
    prev: usize,
    next: usize,
}

/// Prism's linked list, kept in one vector. A node keeps its slot number for
/// as long as it is in the list.
struct NodeList {
    slots: Vec<Slot>,
    free: Vec<usize>,
    len: usize,
}

impl NodeList {
    fn new(node: Node) -> Self {
        let mut list = Self {
            slots: vec![Slot {
                node: None,
                prev: END,
                next: END,
            }],
            free: Vec::new(),
            len: 0,
        };
        list.insert_after(END, node);
        list
    }

    fn get(&self, slot: usize) -> Option<&Node> {
        self.slots.get(slot)?.node.as_ref()
    }

    fn next(&self, slot: usize) -> usize {
        self.slots.get(slot).map_or(END, |slot| slot.next)
    }

    fn prev(&self, slot: usize) -> usize {
        self.slots.get(slot).map_or(END, |slot| slot.prev)
    }

    fn link(&mut self, prev: usize, next: usize) {
        if let Some(slot) = self.slots.get_mut(prev) {
            slot.next = next;
        }
        if let Some(slot) = self.slots.get_mut(next) {
            slot.prev = prev;
        }
    }

    /// Inserts `node` behind `prev` and returns its slot.
    fn insert_after(&mut self, prev: usize, node: Node) -> usize {
        let next = self.next(prev);
        let slot = Slot {
            node: Some(node),
            prev,
            next,
        };
        let at = self.free.pop().unwrap_or(self.slots.len());
        if let Some(reused) = self.slots.get_mut(at) {
            *reused = slot;
        } else {
            self.slots.push(slot);
        }
        self.link(prev, at);
        self.link(at, next);
        self.len += 1;
        at
    }

    /// Removes up to `count` nodes from `slot` on.
    fn remove(&mut self, slot: usize, count: usize) {
        let prev = self.prev(slot);
        let mut at = slot;
        for _ in 0..count {
            if at == END {
                break;
            }
            let next = self.next(at);
            if let Some(slot) = self.slots.get_mut(at) {
                slot.node = None;
            }
            self.free.push(at);
            self.len -= 1;
            at = next;
        }
        self.link(prev, at);
    }

    /// The first node at or after `slot` that starts at `offset`. Empty nodes
    /// share their start with the next one, so the search begins at the first
    /// of a run before `slot`.
    fn find_start(&self, slot: usize, offset: usize) -> usize {
        let mut at = slot;
        while self
            .get(self.prev(at))
            .is_some_and(|node| node.start() >= offset)
        {
            at = self.prev(at);
        }
        while self.get(at).is_some_and(|node| node.start() != offset) {
            at = self.next(at);
        }
        at
    }

    fn into_vec(mut self) -> Vec<Node> {
        let mut nodes = Vec::with_capacity(self.len);
        let mut at = self.next(END);
        while at != END {
            let next = self.next(at);
            nodes.extend(self.slots.get_mut(at).and_then(|slot| slot.node.take()));
            at = next;
        }
        nodes
    }
}

/// Prism's `RematchOptions`: the pattern whose match began a nested run,
/// and how far into the text that run has already reached.
struct Rematch {
    cause: (usize, usize),
    reach: usize,
}

/// How deep `inside` grammars may nest before the engine gives up. Prism
/// has no such limit and relies on grammars being well founded; a ported
/// grammar with a cycle would otherwise take the stack with it.
const MAX_DEPTH: usize = 24;

/// Prism's `matchGrammar`.
///
/// `before` is the node before the first one to look at, which patterns may
/// replace. `start_pos` is the offset of that first node.
#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "a direct port of Prism's matchGrammar; splitting it would hide the control flow"
)]
fn match_grammar(
    text: &str,
    list: &mut NodeList,
    grammar: &'static Compiled,
    before: usize,
    start_pos: usize,
    rematch: &mut Option<Rematch>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    for (key_ix, (kind, patterns)) in grammar.entries.iter().enumerate() {
        let kind = *kind;
        for (j, pattern) in patterns.iter().enumerate() {
            // The pattern whose own match began this nested run: stop, or
            // it would match the same thing again for ever.
            if rematch.as_ref().is_some_and(|r| r.cause == (key_ix, j)) {
                return;
            }

            let mut current = list.next(before);
            let mut pos = start_pos;
            while let Some(node) = list.get(current) {
                if rematch.as_ref().is_some_and(|r| pos >= r.reach) {
                    break;
                }
                // Prism's "something went terribly wrong, ABORT": a grammar
                // that splits without consuming cannot make more nodes than
                // the text has bytes.
                if list.len > text.len() + 1 {
                    return;
                }
                if matches!(node, Node::Token(_)) {
                    pos += node.len();
                    current = list.next(current);
                    continue;
                }

                let mut remove_count = 1usize;
                // The slice the match is taken from — this node, or the
                // wider run a greedy match reached across — and where the
                // match sits inside it.
                let (slice_start, slice_end, found) = if pattern.greedy() {
                    // A greedy pattern matches against the whole text from
                    // here, so it may run past this node and over tokens
                    // already made.
                    let Some((from, to)) = pattern.find(text, pos) else {
                        break;
                    };
                    if from >= text.len() {
                        break;
                    }
                    // Walk to the node the match starts in.
                    let mut p = pos + node.len();
                    while from >= p {
                        current = list.next(current);
                        let Some(node) = list.get(current) else {
                            return;
                        };
                        p += node.len();
                    }
                    let Some(node) = list.get(current) else {
                        return;
                    };
                    p -= node.len();
                    pos = p;
                    // The match starts inside a token already made, which
                    // is not a place a new one may begin.
                    if matches!(node, Node::Token(_)) {
                        pos += node.len();
                        current = list.next(current);
                        continue;
                    }
                    // Walk to the last node the match covers. Prism keeps
                    // taking string nodes even past the match's end, which
                    // is what merges the run back together.
                    let mut k = current;
                    while let Some(node) = list.get(k)
                        && (p < to || matches!(node, Node::Text { .. }))
                    {
                        remove_count += 1;
                        p += node.len();
                        k = list.next(k);
                    }
                    remove_count -= 1;
                    (pos, p, Some((from, to)))
                } else {
                    // A plain pattern only ever sees this one node.
                    let slice_start = node.start();
                    let slice_end = node.end();
                    let found = text.get(slice_start..slice_end).and_then(|slice| {
                        pattern
                            .find(slice, 0)
                            .map(|(start, end)| (start + slice_start, end + slice_start))
                    });
                    (slice_start, slice_end, found)
                };

                let Some((from, to)) = found else {
                    pos += list.get(current).map_or(0, Node::len);
                    current = list.next(current);
                    continue;
                };

                let reach = pos.saturating_add(slice_end.saturating_sub(slice_start));
                if let Some(r) = rematch.as_mut() {
                    r.reach = r.reach.max(reach);
                }

                // Splice `before`, the token and `after` in place of the
                // nodes the match covered.
                let mut before_token = list.prev(current);
                list.remove(current, remove_count);
                if from > slice_start {
                    before_token = list.insert_after(
                        before_token,
                        Node::Text {
                            start: slice_start,
                            end: from,
                        },
                    );
                    pos += from - slice_start;
                }
                let content = pattern.inside.map_or_else(
                    || {
                        vec![Node::Text {
                            start: from,
                            end: to,
                        }]
                    },
                    |inside| {
                        let mut inner = text.get(from..to).map_or_else(Vec::new, |inner| {
                            tokenize_compiled(inner, compile(inside), depth + 1)
                        });
                        for node in &mut inner {
                            node.shift(from);
                        }
                        inner
                    },
                );
                current = list.insert_after(
                    before_token,
                    Node::Token(Token {
                        kind,
                        alias: pattern.alias,
                        start: from,
                        end: to,
                        content,
                    }),
                );
                if to < slice_end {
                    list.insert_after(
                        current,
                        Node::Text {
                            start: to,
                            end: slice_end,
                        },
                    );
                }

                if remove_count > 1 {
                    // A greedy match swallowed at least one token, so every
                    // pattern before this one has to be tried again over
                    // what the splice left.
                    let mut nested = Some(Rematch {
                        cause: (key_ix, j),
                        reach,
                    });
                    let token_prev = list.prev(current);
                    // Prism restarts at `currentNode.prev`, so the first
                    // node looked at again is the token just made.
                    match_grammar(text, list, grammar, token_prev, pos, &mut nested, depth + 1);
                    if let (Some(r), Some(n)) = (rematch.as_mut(), nested.as_ref()) {
                        r.reach = r.reach.max(n.reach);
                    }
                    // The nested run may have replaced the token with
                    // several nodes; find it again by where it starts.
                    current = list.next(token_prev);
                    if !matches!(list.get(current), Some(Node::Token(t)) if t.start == from) {
                        current = list.find_start(current, from);
                        if current == END {
                            break;
                        }
                    }
                }
                pos += list.get(current).map_or(0, Node::len);
                current = list.next(current);
            }
        }
    }
}

/// Prism's `Token.stringify`: the HTML a rendered block carries.
#[must_use]
pub fn to_html(text: &str, nodes: &[Node]) -> String {
    let mut out = String::new();
    write_html(text, nodes, &mut out);
    out
}

fn write_html(text: &str, nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text { start, end } => {
                escape_html(text.get(*start..*end).unwrap_or_default(), out);
            }
            Node::Token(t) => {
                out.push_str("<span class=\"token ");
                out.push_str(t.kind);
                for alias in t.alias {
                    out.push(' ');
                    out.push_str(alias);
                }
                out.push('"');
                let mut inner = String::new();
                write_html(text, &t.content, &mut inner);
                if t.kind == "entity" {
                    entity_title(&inner, out);
                }
                out.push('>');
                out.push_str(&inner);
                out.push_str("</span>");
            }
        }
    }
}

/// The `title` markup's `wrap` hook gives an entity: its own HTML with the
/// first `&amp;` taken back to `&`, which the browser then parses as an
/// attribute and serializes again. Only the entities Prism's own Markdown
/// decoder knows are decoded here — `amp`, `lt`, `gt`, `quot` and numeric
/// references — so a named one past those keeps its source; the title
/// changes no colour, and only the corpus reads it.
fn entity_title(inner: &str, out: &mut String) {
    let raw = inner.replacen("&amp;", "&", 1);
    out.push_str(" title=\"");
    for ch in decode_entities(&raw).chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(ch),
        }
    }
    out.push('"');
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(ix) = rest.find('&') {
        let Some(head) = rest.get(..ix) else {
            break;
        };
        out.push_str(head);
        let Some(tail) = rest.get(ix..) else {
            break;
        };
        rest = tail;
        let decoded = rest.find(';').and_then(|end| {
            let name = rest.get(1..end)?;
            let ch = match name.to_ascii_lowercase().as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                n if n.starts_with("#x") => n
                    .get(2..)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)),
                n if n.starts_with('#') => n
                    .get(1..)
                    .and_then(|digits| digits.parse().ok())
                    .and_then(char::from_u32),
                _ => None,
            }?;
            Some((ch, end + 1))
        });
        if let Some((ch, len)) = decoded {
            out.push(ch);
            rest = rest.get(len..).unwrap_or_default();
        } else {
            out.push('&');
            rest = rest.get(1..).unwrap_or_default();
        }
    }
    out.push_str(rest);
    out
}

/// What `innerHTML` gives back for a text node: the HTML serializer
/// escapes `&`, `<`, `>` and the no-break space, and leaves the quotes
/// alone (they are only special inside an attribute).
fn escape_html(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(ch),
        }
    }
}

/// A token as a painter sees it: where it is, and what it is called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: &'static str,
    pub alias: &'static [&'static str],
}

/// Every token in the tree, flattened. A token's own run comes before the
/// ones inside it, so a painter applying them in order ends on the
/// innermost — which is how the cascade resolves a nested span.
#[must_use]
pub fn spans(nodes: &[Node]) -> Vec<Span> {
    let mut out = Vec::new();
    flatten(nodes, &mut out);
    out
}

fn flatten(nodes: &[Node], out: &mut Vec<Span>) {
    for node in nodes {
        if let Node::Token(t) = node {
            out.push(Span {
                start: t.start,
                end: t.end,
                kind: t.kind,
                alias: t.alias,
            });
            flatten(&t.content, out);
        }
    }
}
