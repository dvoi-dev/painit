//! Copied rich text (`text/html`) as Markdown: what a paste writes when
//! `autoConvertHtml` is on, held to the reference output.
//!
//! The HTML is parsed by html5ever, the WHATWG parser, so a browser's
//! fragment (Chromium's `<meta charset='utf-8'>` and fragment markers, an
//! unclosed `<li>`) is recovered the way the page itself was. That is HTML
//! input, not Markdown: the Markdown parser is not involved.
//!
//! The output, in short:
//!
//! - Blocks (`p`, `div`, headings, lists, quotes, tables, `pre`, `hr`) are a
//!   blank line apart, and the result is trimmed of leading newlines and
//!   trailing whitespace. `<br>` is a hard break, two spaces and a newline.
//! - Headings are ATX (`## Two`); `<hr>` is `---`.
//! - `b`/`strong` are `**`, `i`/`em` are `_`, `del`/`s` are `~~`, `mark` is
//!   `==`; spaces just inside a mark go outside it, and an empty one writes
//!   nothing. Other inline elements write their text alone.
//! - `<code>` is a code span whose backtick run is the shortest the text does
//!   not contain; `<pre><code>` is a fenced block with a `language-x` class.
//! - A link is `[text](href "title")`, the href's spaces as `%20`; an anchor
//!   without an href writes its text. An image is `![alt](src "title")`.
//! - Lists use `- ` and `1. `, children indented four spaces; a task item's
//!   checkbox is `[x] ` or `[ ] `.
//! - Tables are pipe tables with no padding, the alignment row from the header
//!   cells' `align`, and a cell's `|` escaped.
//! - Nothing is escaped: `*stars*` and `[[wiki]]` in the text stay as they are.
//!   Entities are decoded, a no-break space kept as U+00A0.
//! - `script`, `style`, `noscript`, comments, `iframe`, `video`, and the
//!   document head write nothing.

#![allow(
    clippy::indexing_slicing,
    reason = "the DOM walk indexes fixed child positions it has just checked"
)]

use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

/// Returns the Markdown written for the copied `html`.
#[must_use]
pub fn to_markdown(html: &str) -> String {
    let dom =
        html5ever::parse_document(RcDom::default(), html5ever::ParseOpts::default()).one(html);
    let mut texts = Vec::new();
    let body = find_body(&dom.document).map(|body| build_children(&body, 0, &mut texts));
    let Some(children) = body else {
        return String::new();
    };
    let root = Element {
        name: "body".to_owned(),
        attrs: Vec::new(),
        children,
    };
    collapse_whitespace(&root, &mut texts);
    let out = Converter { texts: &texts }.children(&root, Context::default());
    trim_output(&out)
}

// ----- the tree ---------------------------------------------------------------

enum Node {
    Element(Element),
    /// An index into the text arena, so the whitespace pass can rewrite text
    /// while it walks the tree.
    Text(usize),
}

struct Element {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// The `body` of the parsed document, which is `document > html > body`.
fn find_body(document: &Handle) -> Option<Handle> {
    child_element(&child_element(document, "html")?, "body")
}

fn child_element(handle: &Handle, wanted: &str) -> Option<Handle> {
    handle
        .children
        .borrow()
        .iter()
        .find(
            |child| matches!(&child.data, NodeData::Element { name, .. } if &*name.local == wanted),
        )
        .cloned()
}

/// The elements whose content never reaches the Markdown.
const DROPPED: &[&str] = &[
    "script", "style", "noscript", "template", "head", "title", "meta", "link", "iframe", "video",
    "audio", "object", "embed", "canvas", "svg", "math", "select", "button", "textarea",
];

/// How deeply elements may nest before the rest is read as their text, so
/// hostile markup cannot overflow the stack or copy without bound.
const MAX_DEPTH: usize = 128;

fn build_children(handle: &Handle, depth: usize, texts: &mut Vec<String>) -> Vec<Node> {
    let mut out = Vec::new();
    for child in handle.children.borrow().iter() {
        match &child.data {
            NodeData::Text { contents } => {
                texts.push(contents.borrow().to_string());
                out.push(Node::Text(texts.len() - 1));
            }
            NodeData::Element { name, attrs, .. } => {
                let name = name.local.to_string();
                if DROPPED.contains(&name.as_str()) {
                    continue;
                }
                let attrs = attrs
                    .borrow()
                    .iter()
                    .map(|attribute| {
                        (
                            attribute.name.local.to_string(),
                            attribute.value.to_string(),
                        )
                    })
                    .collect();
                let children = if depth < MAX_DEPTH {
                    build_children(child, depth + 1, texts)
                } else {
                    flatten(child, texts)
                };
                out.push(Node::Element(Element {
                    name,
                    attrs,
                    children,
                }));
            }
            _ => {}
        }
    }
    out
}

/// Every text under `handle`, in order, without recursion.
fn flatten(handle: &Handle, texts: &mut Vec<String>) -> Vec<Node> {
    let mut out = Vec::new();
    let mut pending: Vec<Handle> = handle.children.borrow().iter().rev().cloned().collect();
    while let Some(node) = pending.pop() {
        match &node.data {
            NodeData::Text { contents } => {
                texts.push(contents.borrow().to_string());
                out.push(Node::Text(texts.len() - 1));
            }
            NodeData::Element { name, .. } if !DROPPED.contains(&&*name.local) => {
                if is_block(&name.local) || &*name.local == "br" {
                    texts.push(" ".to_owned());
                    out.push(Node::Text(texts.len() - 1));
                }
                pending.extend(node.children.borrow().iter().rev().cloned());
            }
            _ => {}
        }
    }
    out
}

const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "html",
    "legend",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "output",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

const VOIDS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn is_block(name: &str) -> bool {
    BLOCKS.contains(&name)
}

fn is_void(name: &str) -> bool {
    VOIDS.contains(&name)
}

// ----- whitespace ---------------------------------------------------------------

/// HTML's whitespace rule, applied to the text before it is converted: a run of
/// spaces, tabs, and newlines is one space; a space that follows another, or
/// opens a block, goes; a space before a block boundary or a `<br>` goes. A
/// no-break space is not whitespace here. `pre` keeps its text exactly.
fn collapse_whitespace(root: &Element, texts: &mut [String]) {
    #[derive(Default)]
    struct State {
        prev: Option<usize>,
        keep_leading: bool,
    }
    fn strip_trailing(texts: &mut [String], state: &mut State) {
        if let Some(previous) = state.prev.take()
            && texts[previous].ends_with(' ')
        {
            texts[previous].pop();
        }
    }
    fn walk(element: &Element, texts: &mut [String], state: &mut State) {
        for child in &element.children {
            match child {
                Node::Text(index) => {
                    let mut text = collapse_run(&texts[*index]);
                    let after_space = state
                        .prev
                        .is_none_or(|previous| texts[previous].ends_with(' '));
                    if after_space && !state.keep_leading && text.starts_with(' ') {
                        text.remove(0);
                    }
                    texts[*index] = text;
                    if !texts[*index].is_empty() {
                        state.prev = Some(*index);
                        state.keep_leading = false;
                    }
                }
                Node::Element(child) => {
                    let name = child.name.as_str();
                    if is_block(name) || name == "br" {
                        strip_trailing(texts, state);
                        state.keep_leading = false;
                    } else if is_void(name) {
                        state.prev = None;
                        state.keep_leading = true;
                    }
                    if name == "pre" {
                        state.prev = None;
                        state.keep_leading = false;
                        continue;
                    }
                    walk(child, texts, state);
                    if is_block(name) {
                        strip_trailing(texts, state);
                        state.keep_leading = false;
                    }
                }
            }
        }
    }
    let mut state = State::default();
    walk(root, texts, &mut state);
    strip_trailing(texts, &mut state);
}

fn collapse_run(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_whitespace = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0c') {
            if !in_whitespace {
                out.push(' ');
            }
            in_whitespace = true;
        } else {
            out.push(character);
            in_whitespace = false;
        }
    }
    out
}

// ----- conversion ---------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Context {
    /// Inside `pre`: text is written as it stands.
    pre: bool,
}

struct Converter<'a> {
    texts: &'a [String],
}

impl Converter<'_> {
    fn children(&self, element: &Element, mode: Context) -> String {
        let mut out = String::new();
        // The list items seen so far, which number an ordered list.
        let mut items = 0;
        for (index, child) in element.children.iter().enumerate() {
            let piece = match child {
                Node::Text(text) => self.text(*text, mode),
                Node::Element(child) => {
                    let piece = self.element(child, element, index, items, mode);
                    items += i64::from(child.name == "li");
                    piece
                }
            };
            join(&mut out, &piece);
        }
        out
    }

    fn text(&self, index: usize, mode: Context) -> String {
        let text = &self.texts[index];
        if mode.pre {
            text.replace("\r\n", "\n")
        } else {
            text.clone()
        }
    }

    /// Returns the text of `element` and everything in it, markup ignored.
    fn plain(&self, element: &Element) -> String {
        let mut out = String::new();
        for child in &element.children {
            match child {
                Node::Text(index) => out.push_str(&self.texts[*index]),
                Node::Element(child) if child.name == "br" => out.push('\n'),
                Node::Element(child) => out.push_str(&self.plain(child)),
            }
        }
        out
    }

    fn element(
        &self,
        element: &Element,
        parent: &Element,
        index: usize,
        items: i64,
        mode: Context,
    ) -> String {
        let name = element.name.as_str();
        match name {
            "br" => "  \n".to_owned(),
            "hr" => "\n\n---\n\n".to_owned(),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = usize::from(name.as_bytes()[1].saturating_sub(b'0'));
                let content = self.children(element, mode);
                format!("\n\n{} {content}\n\n", "#".repeat(level))
            }
            "b" | "strong" => self.delimited(element, "**", mode),
            "i" | "em" => self.delimited(element, "_", mode),
            "del" | "s" => self.delimited(element, "~~", mode),
            "mark" => self.delimited(element, "==", mode),
            "code" if !mode.pre => code_span(&self.children(element, mode)),
            "pre" => self.pre(element),
            "a" => self.link(element, mode),
            "img" => image(element),
            "input" => {
                if element
                    .attr("type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("checkbox"))
                    && parent.name == "li"
                {
                    if element.attr("checked").is_some() {
                        "[x] ".to_owned()
                    } else {
                        "[ ] ".to_owned()
                    }
                } else {
                    String::new()
                }
            }
            "ul" | "ol" => {
                let content = self.children(element, mode);
                let last_in_item =
                    parent.name == "li" && !has_content_after(parent, index, self.texts);
                if last_in_item {
                    format!("\n{content}")
                } else {
                    format!("\n\n{content}\n\n")
                }
            }
            "li" => self.list_item(element, parent, index, items, mode),
            "blockquote" => {
                let content = self.children(element, mode);
                let content = trim_newlines(&content);
                let quoted: Vec<String> = content
                    .split('\n')
                    .map(|line| format!("> {line}"))
                    .collect();
                format!("\n\n{}\n\n", quoted.join("\n"))
            }
            "table" => self.table(element, mode),
            _ if is_block(name) => {
                let content = self.children(element, mode);
                format!("\n\n{content}\n\n")
            }
            _ => self.children(element, mode),
        }
    }

    /// `**x**`, `_x_`: the spaces just inside move outside, and an empty mark
    /// writes nothing.
    fn delimited(&self, element: &Element, delimiter: &str, mode: Context) -> String {
        let content = self.children(element, mode);
        if content.trim().is_empty() {
            return String::new();
        }
        let inner = content.trim_matches(' ');
        let lead = &content[..content.len() - content.trim_start_matches(' ').len()];
        let trail = &content[content.trim_end_matches(' ').len()..];
        format!("{lead}{delimiter}{inner}{delimiter}{trail}")
    }

    fn pre(&self, element: &Element) -> String {
        let code = element.children.iter().find_map(|child| match child {
            Node::Element(child) if child.name == "code" => Some(child),
            _ => None,
        });
        let only_code = code.is_some()
            && element.children.iter().all(|child| match child {
                Node::Element(child) => child.name == "code",
                Node::Text(index) => self.texts[*index].trim().is_empty(),
            });
        match code {
            Some(code) if only_code => {
                let language = code
                    .attr("class")
                    .and_then(|class| {
                        class
                            .split_whitespace()
                            .find_map(|word| word.strip_prefix("language-"))
                    })
                    .unwrap_or("");
                let text = self.plain(code).replace("\r\n", "\n");
                let text = text.strip_suffix('\n').unwrap_or(&text);
                let fence = "`".repeat(fence_len(text));
                format!("\n\n{fence}{language}\n{text}\n{fence}\n\n")
            }
            _ => {
                let content = self.children(element, Context { pre: true });
                format!("\n\n{content}\n\n")
            }
        }
    }

    fn link(&self, element: &Element, mode: Context) -> String {
        let content = self.children(element, mode);
        let Some(href) = element.attr("href").filter(|href| !href.is_empty()) else {
            return content;
        };
        let href = destination(href);
        let title = element
            .attr("title")
            .map_or_default(|title| format!(" \"{}\"", title.replace('"', "\\\"")));
        format!("[{content}]({href}{title})")
    }

    fn list_item(
        &self,
        element: &Element,
        parent: &Element,
        index: usize,
        items: i64,
        mode: Context,
    ) -> String {
        let prefix = if parent.name == "ol" {
            let start = parent
                .attr("start")
                .and_then(|start| start.trim().parse::<i64>().ok())
                .unwrap_or(1);
            format!("{}. ", start.saturating_add(items))
        } else {
            "- ".to_owned()
        };
        let content = self.children(element, mode);
        let content = content.trim_start_matches('\n');
        let trimmed = content.trim_end_matches('\n');
        let content = if trimmed.len() < content.len() {
            format!("{trimmed}\n")
        } else {
            trimmed.to_owned()
        };
        let content = content.replace('\n', "\n    ");
        let more_after = has_content_after(parent, index, self.texts);
        let newline = if more_after && !content.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        format!("{prefix}{content}{newline}")
    }

    fn table(&self, element: &Element, mode: Context) -> String {
        let mut rows: Vec<&Element> = Vec::new();
        collect_rows(element, &mut rows);
        if rows.is_empty() {
            return String::new();
        }
        let line = |row: &Element| -> String {
            let mut parts: Vec<String> = Vec::new();
            for cell in cells(row) {
                let content = self.children(cell, mode);
                parts.push(content.trim().replace('\n', "<br>").replace('|', "\\|"));
                let span = cell
                    .attr("colspan")
                    .and_then(|span| span.trim().parse::<usize>().ok())
                    .unwrap_or(1)
                    // The limit HTML itself puts on a span.
                    .min(1000);
                for _ in 1..span {
                    parts.push("   ".to_owned());
                }
            }
            format!("|{}|", parts.join("|"))
        };
        let first = rows[0];
        let first_cells = cells(first);
        let header_row = !first_cells.is_empty()
            && (first_cells.iter().all(|cell| cell.name == "th") || in_thead(element, first));
        let mut out = Vec::new();
        let (header, body) = if header_row {
            (line(first), &rows[1..])
        } else {
            let blank = vec!["   "; first_cells.len()].join("|");
            (format!("|{blank}|"), &rows[..])
        };
        let aligns: Vec<&str> = if header_row {
            first_cells
                .iter()
                .map(
                    |cell| match cell.attr("align").map(str::to_ascii_lowercase) {
                        Some(align) if align == "left" => ":--",
                        Some(align) if align == "center" => ":-:",
                        Some(align) if align == "right" => "--:",
                        _ => "---",
                    },
                )
                .collect()
        } else {
            vec!["---"; first_cells.len()]
        };
        out.push(header);
        out.push(format!("|{}|", aligns.join("|")));
        for row in body {
            out.push(line(row));
        }
        format!("\n\n{}\n\n", out.join("\n"))
    }
}

/// Returns a row's `td` and `th` cells.
fn cells(row: &Element) -> Vec<&Element> {
    row.children
        .iter()
        .filter_map(|child| match child {
            Node::Element(child) if child.name == "td" || child.name == "th" => Some(child),
            _ => None,
        })
        .collect()
}

fn collect_rows<'a>(element: &'a Element, rows: &mut Vec<&'a Element>) {
    for child in &element.children {
        if let Node::Element(child) = child {
            match child.name.as_str() {
                "tr" => rows.push(child),
                "thead" | "tbody" | "tfoot" => collect_rows(child, rows),
                _ => {}
            }
        }
    }
}

fn in_thead(table: &Element, row: &Element) -> bool {
    table.children.iter().any(|child| match child {
        Node::Element(child) if child.name == "thead" => child
            .children
            .iter()
            .any(|candidate| matches!(candidate, Node::Element(candidate) if std::ptr::eq(candidate, row))),
        _ => false,
    })
}

/// Returns whether anything is left in `parent` after its child `index`: an
/// element, or text the whitespace pass kept.
fn has_content_after(parent: &Element, index: usize, texts: &[String]) -> bool {
    parent.children[index + 1..]
        .iter()
        .any(|child| match child {
            Node::Element(_) => true,
            Node::Text(index) => !texts[*index].is_empty(),
        })
}

fn image(element: &Element) -> String {
    let Some(src) = element.attr("src").filter(|src| !src.is_empty()) else {
        return String::new();
    };
    let src = destination(src);
    let alt = element.attr("alt").unwrap_or("");
    let title = element
        .attr("title")
        .map_or_default(|title| format!(" \"{}\"", title.replace('"', "\\\"")));
    format!("![{alt}]({src}{title})")
}

/// Returns a link's or image's destination: trimmed, its spaces as `%20`, and
/// its parentheses escaped. Anything else (`"`, `<`, non-ASCII, an escape
/// already there) stays.
fn destination(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for character in url.trim().chars() {
        match character {
            ' ' => out.push_str("%20"),
            '(' | ')' => {
                out.push('\\');
                out.push(character);
            }
            _ => out.push(character),
        }
    }
    out
}

/// Returns a code span around `text`: the shortest backtick run the text does
/// not hold, with a space inside each end when the text starts or ends with a
/// backtick.
fn code_span(text: &str) -> String {
    let mut runs: Vec<usize> = Vec::new();
    let mut run = 0;
    for character in text.chars() {
        if character == '`' {
            run += 1;
        } else if run > 0 {
            runs.push(run);
            run = 0;
        }
    }
    if run > 0 {
        runs.push(run);
    }
    let mut count = 1;
    while runs.contains(&count) {
        count += 1;
    }
    let ticks = "`".repeat(count);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

/// Returns three backticks, or one more than the longest run of three or more
/// that opens a line of `code`.
fn fence_len(code: &str) -> usize {
    let mut length = 3;
    for line in code.split('\n') {
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            continue;
        }
        let run = trimmed
            .chars()
            .take_while(|&character| character == '`')
            .count();
        if run >= length {
            length = run + 1;
        }
    }
    length
}

/// Appends `piece` to `out`: the newlines where they meet are the larger of
/// the two sides' runs, two at most. In place, so many siblings stay linear.
fn join(out: &mut String, piece: &str) {
    let left = out.trim_end_matches('\n').len();
    let right = piece.trim_start_matches('\n');
    let newlines = (out.len() - left).max(piece.len() - right.len()).min(2);
    out.truncate(left);
    out.extend(std::iter::repeat_n('\n', newlines));
    out.push_str(right);
}

fn trim_newlines(text: &str) -> &str {
    text.trim_start_matches('\n').trim_end_matches('\n')
}

/// No newline or tab at the start, no whitespace at the end.
fn trim_output(text: &str) -> String {
    let text = text.trim_start_matches(['\t', '\r', '\n']);
    text.trim_end_matches([' ', '\t', '\r', '\n']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::{code_span, destination, fence_len, join, to_markdown};

    #[test]
    fn a_code_span_takes_the_shortest_run_its_text_lacks() {
        assert_eq!(code_span("x"), "`x`");
        assert_eq!(code_span("a`b"), "``a`b``");
        assert_eq!(code_span("``x"), "` ``x `");
        assert_eq!(code_span("a ` b `` c"), "```a ` b `` c```");
    }

    #[test]
    fn a_fence_outgrows_the_fences_inside() {
        assert_eq!(fence_len("plain"), 3);
        assert_eq!(fence_len("```\ninner\n```"), 4);
        assert_eq!(fence_len("x\n`````"), 6);
        assert_eq!(fence_len("a ````"), 3);
        assert_eq!(fence_len("  ```"), 4);
    }

    #[test]
    fn pieces_meet_at_two_newlines_at_most() {
        let joined = |left: &str, right: &str| {
            let mut out = left.to_owned();
            join(&mut out, right);
            out
        };
        assert_eq!(joined("a", "b"), "ab");
        assert_eq!(joined("a\n\n", "\n\nb"), "a\n\nb");
        assert_eq!(joined("a\n", "b"), "a\nb");
        assert_eq!(joined("a\n\n\n\n", "b"), "a\n\nb");
        assert_eq!(joined("", "\n\nb"), "\n\nb");
    }

    #[test]
    fn a_long_flat_page_converts_in_linear_time() {
        let blocks = "<p>some words of an ordinary paragraph</p>".repeat(40_000);
        let items = "<li>item</li>".repeat(40_000);
        let started = std::time::Instant::now();
        let markdown = to_markdown(&format!("{blocks}<ol start=\"3\">{items}</ol>"));
        // Quadratic joining takes minutes here; the bound is deliberately wide.
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
        assert!(markdown.ends_with("\n40001. item\n40002. item"));
    }

    #[test]
    fn deep_nesting_keeps_the_text() {
        let html = format!("{}deep{}", "<div>".repeat(5_000), "</div>".repeat(5_000));
        assert_eq!(to_markdown(&html), "deep");
    }

    #[test]
    fn a_destination_escapes_spaces_and_parentheses_only() {
        assert_eq!(destination(" https://e.com/a b "), "https://e.com/a%20b");
        assert_eq!(
            destination("https://e.com/a_(b)"),
            "https://e.com/a_\\(b\\)"
        );
        assert_eq!(
            destination("https://e.com/caf\u{e9}?x=%20y"),
            "https://e.com/caf\u{e9}?x=%20y"
        );
    }

    #[test]
    fn nothing_in_gives_nothing_out() {
        assert_eq!(to_markdown(""), "");
        assert_eq!(to_markdown("<!-- only a comment -->"), "");
        assert_eq!(to_markdown("<script>x()</script>"), "");
    }

    #[test]
    fn blocks_are_a_blank_line_apart_and_inline_marks_are_markdown() {
        assert_eq!(
            to_markdown("<p>Hello <b> bold </b> and <i>it</i></p><p>Two</p>"),
            "Hello **bold** and _it_\n\nTwo"
        );
        assert_eq!(
            to_markdown("<h2>Two</h2><ul><li>a</li><li>b</li></ul>"),
            "## Two\n\n- a\n- b"
        );
        assert_eq!(
            to_markdown("<a href=\"https://e.com/a b\">x</a>"),
            "[x](https://e.com/a%20b)"
        );
        assert_eq!(
            to_markdown(
                "<table><tr><th>A</th><th align=\"right\">B</th></tr><tr><td>1</td><td>2</td></tr></table>"
            ),
            "|A|B|\n|---|--:|\n|1|2|"
        );
    }

    #[test]
    fn a_pre_code_block_gets_a_fence_and_language() {
        assert_eq!(
            to_markdown("<pre><code class=\"language-rust\">fn main() {}</code></pre>"),
            "```rust\nfn main() {}\n```"
        );
    }
}
