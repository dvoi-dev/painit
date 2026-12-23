// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Prism's tokenizer, ported.
//!
//! Obsidian highlights a rendered code block with Prism.js, so a theme
//! addresses `.token.keyword` and the token *names* are the compatibility
//! surface (see Scoria's `docs/scoria/Theming.md`). Matching the names without
//! matching the algorithm would not do: Prism's output depends on the order
//! its grammar's keys are declared in, on a greedy pattern's right to reach
//! across tokens already matched, and on the rematch that follows when one
//! does. This is a port of `matchGrammar` from Prism's
//! `components/prism-core.js`, so a grammar ported from the same source
//! produces the same tokens.
//!
//! Two structural differences, neither of which changes the output.
//!
//! Prism splices a doubly linked list; this is a `Vec` with the same splice
//! points, which is an index where Prism has a pointer and is what the rest
//! of the crate wants to walk afterwards anyway.
//!
//! And every node is a **byte range of the original text** rather than a
//! string. Prism only ever stores slices of the text it was given, so no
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
    let mut list = vec![Node::Text {
        start: 0,
        end: text.len(),
    }];
    let mut rematch = None;
    match_grammar(text, &mut list, grammar, 0, 0, &mut rematch, depth);
    // An empty source leaves the one empty text node Prism also leaves;
    // dropping it keeps a painter from drawing a zero-width run.
    list.retain(|n| !n.is_empty());
    list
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
/// `start_ix` is the **first node to look at**, where Prism passes the one
/// before it and immediately takes `startNode.next` — Prism's list has a
/// head sentinel and a `Vec` has not. `start_pos` is that node's offset.
#[allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "a direct port of Prism's matchGrammar; splitting it would hide the control flow"
)]
fn match_grammar(
    text: &str,
    list: &mut Vec<Node>,
    grammar: &'static Compiled,
    start_ix: usize,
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

            let mut current = start_ix;
            let mut pos = start_pos;
            while current < list.len() {
                if rematch.as_ref().is_some_and(|r| pos >= r.reach) {
                    break;
                }
                // Prism's "something went terribly wrong, ABORT": a grammar
                // that splits without consuming cannot make more nodes than
                // the text has bytes.
                if list.len() > text.len() + 1 {
                    return;
                }
                if list
                    .get(current)
                    .is_some_and(|node| matches!(node, Node::Token(_)))
                {
                    pos += list.get(current).map_or(0, Node::len);
                    current += 1;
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
                    let mut p = pos + list.get(current).map_or(0, Node::len);
                    while from >= p {
                        current += 1;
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
                        current += 1;
                        continue;
                    }
                    // Walk to the last node the match covers. Prism keeps
                    // taking string nodes even past the match's end, which
                    // is what merges the run back together.
                    let mut k = current;
                    while k < list.len()
                        && (p < to
                            || list
                                .get(k)
                                .is_some_and(|node| matches!(node, Node::Text { .. })))
                    {
                        remove_count += 1;
                        p += list.get(k).map_or(0, Node::len);
                        k += 1;
                    }
                    remove_count -= 1;
                    (pos, p, Some((from, to)))
                } else {
                    // A plain pattern only ever sees this one node.
                    let Some(node) = list.get(current) else {
                        return;
                    };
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
                    current += 1;
                    continue;
                };

                let reach = pos.saturating_add(slice_end.saturating_sub(slice_start));
                if let Some(r) = rematch.as_mut() {
                    r.reach = r.reach.max(reach);
                }

                // Splice `before`, the token and `after` in place of the
                // nodes the match covered.
                let mut fresh: Vec<Node> = Vec::with_capacity(3);
                if from > slice_start {
                    fresh.push(Node::Text {
                        start: slice_start,
                        end: from,
                    });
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
                let token_in_fresh = fresh.len();
                fresh.push(Node::Token(Token {
                    kind,
                    alias: pattern.alias,
                    start: from,
                    end: to,
                    content,
                }));
                if to < slice_end {
                    fresh.push(Node::Text {
                        start: to,
                        end: slice_end,
                    });
                }
                list.splice(
                    current..current.saturating_add(remove_count).min(list.len()),
                    fresh,
                );
                current += token_in_fresh;

                if remove_count > 1 {
                    // A greedy match swallowed at least one token, so every
                    // pattern before this one has to be tried again over
                    // what the splice left.
                    let mut nested = Some(Rematch {
                        cause: (key_ix, j),
                        reach,
                    });
                    // Prism restarts at `currentNode.prev`, so the first
                    // node looked at again is the token just made.
                    match_grammar(text, list, grammar, current, pos, &mut nested, depth + 1);
                    if let (Some(r), Some(n)) = (rematch.as_mut(), nested.as_ref()) {
                        r.reach = r.reach.max(n.reach);
                    }
                    // The nested run may have replaced the token with
                    // several nodes; find it again by where it starts.
                    if !matches!(list.get(current), Some(Node::Token(t)) if t.start == from) {
                        match list.iter().position(|n| n.start() == from) {
                            Some(ix) => current = ix,
                            None => break,
                        }
                    }
                }
                pos += list.get(current).map_or(0, Node::len);
                current += 1;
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
