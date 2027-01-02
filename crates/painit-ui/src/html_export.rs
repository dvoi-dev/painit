//! Standalone HTML rendering of Markdown notes.
//!
//! The same renderer backs `painit:export-html` for one note and the static
//! HTML export of a whole vault. A caller-supplied resolver turns wikilinks
//! and relative links into hrefs; without one, wikilinks stay spans and links
//! keep their original target.

use std::fmt::Write as _;

use painit_core::markdown::{CalloutFold, HighlightColor};

use crate::preview::{
    Embed, HtmlStyle, HtmlTableRow, InlineSpan, ListItem, ListMarker, MarkdownBlock,
    ParsedMarkdown, TableAlignment, TaskState, parse_markdown,
};

/// Stylesheet embedded in exported HTML so the file reads well offline.
const EXPORT_CSS: &str = r#"
:root { color-scheme: light dark; }
body {
  margin: 0 auto;
  max-width: 48rem;
  padding: 2rem 1rem;
  font-family: system-ui, -apple-system, "Segoe UI", sans-serif;
  line-height: 1.6;
  color: #1f2328;
  background: #ffffff;
}
article > :first-child { margin-top: 0; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; margin: 1.5em 0 0.5em; }
a { color: #0969da; }
code, pre {
  font-family: ui-monospace, "SFMono-Regular", Consolas, monospace;
  background: #f6f8fa;
  border-radius: 4px;
}
code { padding: 0.15em 0.35em; }
pre { padding: 0.9rem; overflow-x: auto; }
pre code { padding: 0; background: transparent; }
blockquote {
  margin: 1rem 0;
  padding: 0.1rem 1rem;
  border-left: 4px solid #d0d7de;
  color: #59636e;
}
table { border-collapse: collapse; margin: 1rem 0; }
th, td { border: 1px solid #d0d7de; padding: 0.4rem 0.6rem; }
.tag, .wikilink, .embed, .block-ref { color: #59636e; }
mark { padding: 0 0.15em; border-radius: 3px; }
.callout { border-left: 4px solid #0969da; padding: 0.2rem 1rem; margin: 1rem 0; }
.callout-title { font-weight: 600; }
.callout-heading { border-left: 4px solid #0969da; padding: 0.1rem 0.8rem; }
.callout-inline { border: 1px solid #0969da; border-radius: 999px; padding: 0.05em 0.5em; color: #0969da; font-size: 0.9em; }
.footnotes { margin-top: 2rem; font-size: 0.9em; }
.missing-attachment { color: #9a6700; }
@media (prefers-color-scheme: dark) {
  body { color: #e6edf3; background: #0d1117; }
  a { color: #58a6ff; }
  code, pre { background: #161b22; }
  blockquote { border-color: #30363d; color: #8b949e; }
  th, td { border-color: #30363d; }
  .tag, .wikilink, .embed, .block-ref { color: #8b949e; }
  .callout { border-color: #58a6ff; }
  .callout-heading { border-color: #58a6ff; }
  .callout-inline { border-color: #58a6ff; color: #58a6ff; }
}
"#;

/// Serializes a Markdown source string into a complete HTML document.
#[must_use]
pub fn export_note_html(title: &str, source: &str) -> String {
    export_note_html_with(title, source, &|_| None)
}

/// Serializes a Markdown note, asking `resolve` for hrefs of wikilinks and
/// links. A `None` answer leaves the wikilink a span and the link as written.
#[must_use]
pub fn export_note_html_with(
    title: &str,
    source: &str,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> String {
    let parsed = parse_markdown(source);
    render_document(title, &parsed, resolve)
}

/// Serializes an already parsed note into a complete HTML document.
#[must_use]
pub fn render_document(
    title: &str,
    parsed: &ParsedMarkdown,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> String {
    let mut body = String::with_capacity(parsed.blocks().len().saturating_mul(96));
    render_blocks(&mut body, parsed.blocks(), resolve);
    html_document(title, &body)
}

/// Wraps an HTML body in the exported document shell and stylesheet.
#[must_use]
pub fn html_document(title: &str, body: &str) -> String {
    let mut out = String::with_capacity(body.len() + 2048);
    out.push_str(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>",
    );
    escape_into(&mut out, title);
    out.push_str("</title>\n<style>");
    out.push_str(EXPORT_CSS);
    out.push_str("</style>\n</head>\n<body>\n<article>\n");
    out.push_str(body);
    out.push_str("</article>\n</body>\n</html>\n");
    out
}

pub fn escape_into(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

fn has_safe_scheme(url: &str, allowed_prefixes: &[&str]) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if allowed_prefixes
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    let before = trimmed.split(['/', '?', '#']).next().unwrap_or_default();
    !before.contains(':')
}

fn safe_href(url: &str) -> bool {
    has_safe_scheme(
        url,
        &["http://", "https://", "mailto:", "obsidian://", "painit://"],
    )
}

/// Allows `http(s)`, vault-relative paths, and base64 raster data images.
///
/// Active or document data formats such as `data:text/html` and
/// `data:image/svg+xml` are refused, as are `file:` and drive-letter prefixes
/// (`C:` parses as a URL scheme).
fn safe_image_src(url: &str) -> bool {
    const RASTER_DATA_PREFIXES: [&str; 4] = [
        "data:image/png;base64,",
        "data:image/jpeg;base64,",
        "data:image/gif;base64,",
        "data:image/webp;base64,",
    ];
    if has_safe_scheme(url, &["http://", "https://"]) {
        return true;
    }
    let lower = url.trim().to_ascii_lowercase();
    RASTER_DATA_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn sanitize_class(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .map(|ch| ch.to_ascii_lowercase())
        .collect()
}

fn alignment_style(alignment: TableAlignment) -> Option<&'static str> {
    match alignment {
        TableAlignment::None => None,
        TableAlignment::Left => Some("left"),
        TableAlignment::Center => Some("center"),
        TableAlignment::Right => Some("right"),
    }
}

fn highlight_class(color: Option<HighlightColor>) -> &'static str {
    match color {
        None => "",
        Some(HighlightColor::Red) => "mark-red",
        Some(HighlightColor::Orange) => "mark-orange",
        Some(HighlightColor::Yellow) => "mark-yellow",
        Some(HighlightColor::Green) => "mark-green",
        Some(HighlightColor::Blue) => "mark-blue",
        Some(HighlightColor::Purple) => "mark-purple",
    }
}

fn render_blocks(
    out: &mut String,
    blocks: &[MarkdownBlock],
    resolve: &dyn Fn(&str) -> Option<String>,
) {
    for block in blocks {
        match block {
            MarkdownBlock::Blank => {}
            MarkdownBlock::HorizontalRule => out.push_str("<hr>\n"),
            MarkdownBlock::Math { tex } => {
                out.push_str("<div class=\"math\">$$");
                escape_into(out, tex);
                out.push_str("$$</div>\n");
            }
            MarkdownBlock::Heading { level, inlines } => {
                let level = (*level).clamp(1, 6);
                let _ = write!(out, "<h{level}>");
                render_inlines(out, inlines, resolve);
                let _ = writeln!(out, "</h{level}>");
            }
            MarkdownBlock::CalloutHeading {
                level,
                type_name,
                metadata,
                title,
            } => {
                let level = (*level).clamp(1, 6);
                let kind = sanitize_class(type_name);
                let _ = write!(
                    out,
                    "<h{level} class=\"callout-heading callout-{kind}\" data-callout=\""
                );
                escape_into(out, type_name);
                if let Some(metadata) = metadata.first() {
                    out.push_str("\" data-callout-metadata=\"");
                    escape_into(out, metadata);
                }
                out.push_str("\">");
                if title.is_empty() {
                    escape_into(
                        out,
                        &painit_core::markdown::callout_default_title(type_name),
                    );
                } else {
                    render_inlines(out, title, resolve);
                }
                let _ = writeln!(out, "</h{level}>");
            }
            MarkdownBlock::CodeBlock { language, lines } => {
                out.push_str("<pre><code");
                if let Some(language) = language
                    && !language.is_empty()
                {
                    let class = language.split_whitespace().next().unwrap_or_default();
                    out.push_str(" class=\"language-");
                    escape_into(out, class);
                    out.push('"');
                }
                out.push('>');
                escape_into(out, &lines.join("\n"));
                out.push_str("</code></pre>\n");
            }
            MarkdownBlock::Blockquote { inlines } => {
                out.push_str("<blockquote><p>");
                render_inlines(out, inlines, resolve);
                out.push_str("</p></blockquote>\n");
            }
            MarkdownBlock::Callout {
                type_name,
                title,
                fold,
                blocks,
                ..
            } => {
                let kind = sanitize_class(type_name);
                let class = if kind.is_empty() {
                    "callout".to_owned()
                } else {
                    format!("callout callout-{kind}")
                };
                let title = if title.is_empty() {
                    painit_core::markdown::callout_default_title(type_name)
                } else {
                    title.clone()
                };
                if let Some(fold) = fold {
                    let open = if *fold == CalloutFold::Expanded {
                        " open"
                    } else {
                        ""
                    };
                    let _ = write!(out, "<details class=\"{class}\"{open}><summary>");
                    escape_into(out, &title);
                    out.push_str("</summary>\n");
                    render_blocks(out, blocks, resolve);
                    out.push_str("</details>\n");
                } else {
                    let _ = write!(out, "<div class=\"{class}\"><div class=\"callout-title\">");
                    escape_into(out, &title);
                    out.push_str("</div>\n");
                    render_blocks(out, blocks, resolve);
                    out.push_str("</div>\n");
                }
            }
            MarkdownBlock::Table {
                header,
                alignments,
                rows,
            } => {
                out.push_str("<table><thead><tr>");
                for (index, cell) in header.iter().enumerate() {
                    out.push_str("<th");
                    if let Some(alignment) = alignments.get(index)
                        && let Some(style) = alignment_style(*alignment)
                    {
                        let _ = write!(out, " style=\"text-align: {style}\"");
                    }
                    out.push('>');
                    render_inlines(out, cell, resolve);
                    out.push_str("</th>");
                }
                out.push_str("</tr></thead><tbody>");
                for row in rows {
                    out.push_str("<tr>");
                    for (index, cell) in row.iter().enumerate() {
                        out.push_str("<td");
                        if let Some(alignment) = alignments.get(index)
                            && let Some(style) = alignment_style(*alignment)
                        {
                            let _ = write!(out, " style=\"text-align: {style}\"");
                        }
                        out.push('>');
                        render_inlines(out, cell, resolve);
                        out.push_str("</td>");
                    }
                    out.push_str("</tr>");
                }
                out.push_str("</tbody></table>\n");
            }
            MarkdownBlock::Embed(embed) => {
                out.push_str("<p class=\"embed-block\">");
                render_embed(out, embed, resolve);
                out.push_str("</p>\n");
            }
            MarkdownBlock::Footnotes { notes } => {
                out.push_str("<section class=\"footnotes\"><ol>");
                for note in notes {
                    let _ = write!(out, "<li id=\"fn-{}\">", note.number);
                    render_blocks(out, &note.blocks, resolve);
                    out.push_str("</li>");
                }
                out.push_str("</ol></section>\n");
            }
            MarkdownBlock::List { items } => {
                if let Some(first) = items.first() {
                    let consumed = render_list_items(out, items, 0, first.indent_level, resolve);
                    debug_assert_eq!(consumed, items.len());
                }
            }
            MarkdownBlock::Paragraph { inlines } => {
                out.push_str("<p>");
                render_inlines(out, inlines, resolve);
                out.push_str("</p>\n");
            }
            MarkdownBlock::Details {
                open,
                summary,
                blocks,
                ..
            } => {
                out.push_str("<details");
                if *open {
                    out.push_str(" open");
                }
                out.push_str("><summary>");
                render_inlines(out, summary, resolve);
                out.push_str("</summary>\n");
                render_blocks(out, blocks, resolve);
                out.push_str("</details>\n");
            }
            MarkdownBlock::Preformatted { text } => {
                out.push_str("<pre>");
                escape_into(out, text);
                out.push_str("</pre>\n");
            }
            MarkdownBlock::HtmlTable { caption, rows } => {
                out.push_str("<table>");
                if let Some(caption) = caption {
                    out.push_str("<caption>");
                    render_inlines(out, caption, resolve);
                    out.push_str("</caption>");
                }
                out.push_str("<tbody>");
                for row in rows {
                    render_html_table_row(out, row, resolve);
                }
                out.push_str("</tbody></table>\n");
            }
            MarkdownBlock::HtmlBlock { blocks } => {
                out.push_str("<div class=\"html-block\">\n");
                render_blocks(out, blocks, resolve);
                out.push_str("</div>\n");
            }
        }
    }
}

fn render_html_table_row(
    out: &mut String,
    row: &HtmlTableRow,
    resolve: &dyn Fn(&str) -> Option<String>,
) {
    out.push_str("<tr>");
    for cell in &row.cells {
        let tag = if cell.header { "th" } else { "td" };
        let _ = write!(out, "<{tag}");
        if cell.colspan > 1 {
            let _ = write!(out, " colspan=\"{}\"", cell.colspan);
        }
        if cell.rowspan > 1 {
            let _ = write!(out, " rowspan=\"{}\"", cell.rowspan);
        }
        if let Some(style) = alignment_style(cell.alignment) {
            let _ = write!(out, " style=\"text-align: {style}\"");
        }
        out.push('>');
        render_inlines(out, &cell.inlines, resolve);
        let _ = write!(out, "</{tag}>");
    }
    out.push_str("</tr>");
}

fn render_list_items(
    out: &mut String,
    items: &[ListItem],
    start: usize,
    base_indent: usize,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> usize {
    let ordered = matches!(
        items.get(start).map(|item| item.marker),
        Some(ListMarker::Ordered(_))
    );
    let tag = if ordered { "ol" } else { "ul" };
    let _ = write!(out, "<{tag}");
    if let Some(ListMarker::Ordered(number)) = items.get(start).map(|item| item.marker)
        && number != 1
    {
        let _ = write!(out, " start=\"{number}\"");
    }
    out.push('>');
    let mut index = start;
    while let Some(item) = items.get(index) {
        if item.indent_level < base_indent {
            break;
        }
        if item.indent_level > base_indent {
            index = render_list_items(out, items, index, item.indent_level, resolve);
            continue;
        }
        out.push_str("<li>");
        match item.task {
            Some(TaskState::Checked) => {
                out.push_str("<input type=\"checkbox\" disabled checked> ");
            }
            Some(TaskState::Unchecked) => {
                out.push_str("<input type=\"checkbox\" disabled> ");
            }
            Some(TaskState::Custom(marker)) => {
                let _ = write!(
                    out,
                    "<span class=\"task-custom\">[{}]</span> ",
                    escape_char(marker)
                );
            }
            None => {}
        }
        render_inlines(out, &item.inlines, resolve);
        let next = index.saturating_add(1);
        if let Some(child) = items.get(next)
            && child.indent_level > base_indent
        {
            index = render_list_items(out, items, next, child.indent_level, resolve);
        } else {
            index = next;
        }
        out.push_str("</li>");
    }
    let _ = write!(out, "</{tag}>");
    index
}

fn escape_char(ch: char) -> String {
    let mut out = String::new();
    escape_into(&mut out, &ch.to_string());
    out
}

fn render_inlines(
    out: &mut String,
    inlines: &[InlineSpan],
    resolve: &dyn Fn(&str) -> Option<String>,
) {
    for span in inlines {
        match span {
            InlineSpan::Text(text) => escape_into(out, text),
            InlineSpan::Code(code) => {
                out.push_str("<code>");
                escape_into(out, code);
                out.push_str("</code>");
            }
            InlineSpan::Math { tex, display } => {
                if *display {
                    out.push_str("<span class=\"math\">$$");
                    escape_into(out, tex);
                    out.push_str("$$</span>");
                } else {
                    out.push_str("<span class=\"math\">$");
                    escape_into(out, tex);
                    out.push_str("$</span>");
                }
            }
            InlineSpan::Bold(text) => {
                out.push_str("<strong>");
                escape_into(out, text);
                out.push_str("</strong>");
            }
            InlineSpan::Italic(text) => {
                out.push_str("<em>");
                escape_into(out, text);
                out.push_str("</em>");
            }
            InlineSpan::Strike(text) => {
                out.push_str("<del>");
                escape_into(out, text);
                out.push_str("</del>");
            }
            InlineSpan::Highlight { text, color } => {
                let class = highlight_class(*color);
                if class.is_empty() {
                    out.push_str("<mark>");
                } else {
                    let _ = write!(out, "<mark class=\"{class}\">");
                }
                escape_into(out, text);
                out.push_str("</mark>");
            }
            InlineSpan::Tag(tag) => {
                out.push_str("<span class=\"tag\">");
                escape_into(out, tag);
                out.push_str("</span>");
            }
            InlineSpan::WikiLink { target, label } => {
                let text = if label.is_empty() {
                    target.as_str()
                } else {
                    label.as_str()
                };
                if let Some(href) = resolved_href(resolve, target) {
                    out.push_str("<a class=\"wikilink\" href=\"");
                    escape_into(out, &href);
                    out.push_str("\" rel=\"noopener\">");
                    escape_into(out, text);
                    out.push_str("</a>");
                } else {
                    out.push_str("<span class=\"wikilink\" data-target=\"");
                    escape_into(out, target);
                    out.push_str("\">");
                    escape_into(out, text);
                    out.push_str("</span>");
                }
            }
            InlineSpan::Link { text, url } => {
                let href =
                    resolved_href(resolve, url).or_else(|| safe_href(url).then(|| url.clone()));
                if let Some(href) = href {
                    out.push_str("<a href=\"");
                    escape_into(out, &href);
                    out.push_str("\" rel=\"noopener\">");
                    escape_into(out, text);
                    out.push_str("</a>");
                } else {
                    escape_into(out, text);
                }
            }
            InlineSpan::Embed(embed) => render_embed(out, embed, resolve),
            InlineSpan::FootnoteRef { number, .. } => {
                let _ = write!(
                    out,
                    "<sup class=\"footnote-ref\"><a href=\"#fn-{number}\">[{number}]</a></sup>"
                );
            }
            InlineSpan::BlockRef(id) => {
                out.push_str("<span class=\"block-ref\">^");
                escape_into(out, id);
                out.push_str("</span>");
            }
            InlineSpan::Html { style, children } => {
                render_html_style(out, style, children, resolve);
            }
            InlineSpan::Image { src, alt, title } => {
                if let Some(src) = resolved_image_src(resolve, src) {
                    out.push_str("<img src=\"");
                    escape_into(out, &src);
                    out.push_str("\" alt=\"");
                    escape_into(out, alt);
                    out.push('"');
                    if let Some(title) = title {
                        out.push_str(" title=\"");
                        escape_into(out, title);
                        out.push('"');
                    }
                    out.push('>');
                } else {
                    out.push_str("<span class=\"missing-attachment\">");
                    escape_into(out, alt);
                    out.push_str("</span>");
                }
            }
            InlineSpan::LineBreak => out.push_str("<br>"),
            InlineSpan::Callout {
                type_name,
                metadata,
                text,
            } => {
                let kind = sanitize_class(type_name);
                let _ = write!(
                    out,
                    "<span class=\"callout-inline callout-{kind}\" data-callout=\""
                );
                escape_into(out, type_name);
                if let Some(metadata) = metadata.first() {
                    out.push_str("\" data-callout-metadata=\"");
                    escape_into(out, metadata);
                }
                out.push_str("\">");
                if text.is_empty() {
                    escape_into(
                        out,
                        &painit_core::markdown::callout_default_title(type_name),
                    );
                } else {
                    escape_into(out, text);
                }
                out.push_str("</span>");
            }
        }
    }
}

fn render_embed(out: &mut String, embed: &Embed, resolve: &dyn Fn(&str) -> Option<String>) {
    if embed.image
        && let Some(src) = resolved_image_src(resolve, embed.target.as_str())
    {
        out.push_str("<img src=\"");
        escape_into(out, &src);
        out.push_str("\" alt=\"");
        escape_into(out, embed.label.as_deref().unwrap_or_default());
        out.push('"');
        if let Some(width) = embed.width {
            let _ = write!(out, " width=\"{width}\"");
        }
        if let Some(height) = embed.height {
            let _ = write!(out, " height=\"{height}\"");
        }
        out.push('>');
    } else {
        let label = embed
            .label
            .as_deref()
            .filter(|label| !label.is_empty())
            .unwrap_or(embed.target.as_str());
        if let Some(href) = resolved_href(resolve, embed.target.as_str()) {
            out.push_str("<a class=\"embed\" href=\"");
            escape_into(out, &href);
            out.push_str("\" rel=\"noopener\">");
            escape_into(out, label);
            out.push_str("</a>");
        } else {
            out.push_str("<span class=\"embed\">");
            escape_into(out, label);
            out.push_str("</span>");
        }
    }
}

/// Asks `resolve` for an href and keeps it only when the scheme is safe.
fn resolved_href(resolve: &dyn Fn(&str) -> Option<String>, raw: &str) -> Option<String> {
    resolve(raw).filter(|href| safe_href(href))
}

/// Resolves an image source, falling back to the original when it is safe.
fn resolved_image_src(resolve: &dyn Fn(&str) -> Option<String>, raw: &str) -> Option<String> {
    resolve(raw)
        .filter(|href| safe_image_src(href))
        .or_else(|| safe_image_src(raw).then(|| raw.to_owned()))
}

fn render_html_style(
    out: &mut String,
    style: &HtmlStyle,
    children: &[InlineSpan],
    resolve: &dyn Fn(&str) -> Option<String>,
) {
    let mut closing: Vec<&str> = Vec::new();
    if style.sup {
        out.push_str("<sup>");
        closing.push("</sup>");
    }
    if style.sub {
        out.push_str("<sub>");
        closing.push("</sub>");
    }
    if style.small {
        out.push_str("<small>");
        closing.push("</small>");
    }
    if style.bold {
        out.push_str("<strong>");
        closing.push("</strong>");
    }
    if style.italic {
        out.push_str("<em>");
        closing.push("</em>");
    }
    if style.underline {
        out.push_str("<u>");
        closing.push("</u>");
    }
    if style.strike {
        out.push_str("<del>");
        closing.push("</del>");
    }
    render_inlines(out, children, resolve);
    for tag in closing.into_iter().rev() {
        out.push_str(tag);
    }
}

#[cfg(test)]
mod tests {
    use super::export_note_html;

    #[test]
    fn html_export_renders_markdown_blocks_and_escapes_html() {
        let source = "# Alpha\n\nBody with **bold**, *italic*, `code`, and <script>alert(1)</script>.\n\n- [x] done\n- [ ] todo\n\n| Key | Value |\n| --- | ---: |\n| a | 1 |\n\n```rust\nfn main() {}\n```\n\n> [!note] Read me\n> Callout body\n\nSee [[Note|Alias]] and [Site](https://example.com).\n\n[^1]: Footnote body\n\nA note with a footnote[^1].\n";
        let html = export_note_html("Alpha & Co", source);

        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<title>Alpha &amp; Co</title>"));
        assert!(html.contains("<h1>Alpha</h1>"));
        assert!(html.contains("<strong>bold</strong>"));
        assert!(html.contains("<em>italic</em>"));
        assert!(html.contains("<code>code</code>"));
        assert!(html.contains("alert(1)"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("<input type=\"checkbox\" disabled checked> done"));
        assert!(html.contains("<td style=\"text-align: right\"> 1 </td>"));
        assert!(html.contains("<pre><code class=\"language-rust\">fn main() {}</code></pre>"));
        assert!(html.contains("<div class=\"callout-title\">Read me</div>"));
        assert!(html.contains("data-target=\"Note\">Alias</span>"));
        assert!(html.contains("<a href=\"https://example.com\" rel=\"noopener\">Site</a>"));
        assert!(html.contains("id=\"fn-1\""));
        assert!(html.contains("<sup class=\"footnote-ref\"><a href=\"#fn-1\">[1]</a></sup>"));
    }

    #[test]
    fn html_export_drops_unsafe_link_schemes() {
        let html = export_note_html("Safe", "[click](javascript:alert(1))");
        assert!(html.contains("click"));
        assert!(!html.contains("javascript:"));
        assert!(!html.contains("<a "));
    }

    #[test]
    fn html_export_drops_unsafe_image_sources() {
        let source = "![blocked](javascript:alert(1))\n\n![data](data:text/html,boom)\n\n![remote](https://example.com/image.png)\n\n![[local.png]]";
        let html = export_note_html("Safe", source);

        assert!(!html.contains("javascript:"));
        assert!(!html.contains("data:text"));
        assert!(html.contains("blocked"));
        assert!(html.contains("data"));
        assert!(html.contains("<img src=\"https://example.com/image.png\" alt=\"remote\">"));
        assert!(html.contains("<img src=\"local.png\" alt=\"\">"));
    }

    #[test]
    fn html_export_filters_raw_html_img_sources_and_escapes_attributes() {
        // Inline raw <img> elements produce InlineSpan::Image, unlike standalone
        // Markdown images above, which produce block embeds.
        let source = concat!(
            "Before <img src=\"javascript:alert(1)\" alt=\"bad scheme\"> middle ",
            "<img src=\"data:text/html,boom\" alt=\"data html\"> ",
            "<img src=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=\" alt=\"svg\"> ",
            "<img src=\"https://example.com/ok.png\" alt=\"ok\" ",
            "title=\"x&quot; onerror=&quot;alert(1)\" onerror=\"alert(2)\"> after"
        );
        let html = export_note_html("Safe", source);

        assert!(!html.contains("javascript:"), "{html}");
        assert!(!html.contains("data:text"), "{html}");
        assert!(!html.contains("data:image/svg"), "{html}");
        assert!(!html.contains("onerror=\""), "{html}");
        assert!(html.contains("<span class=\"missing-attachment\">bad scheme</span>"));
        assert!(html.contains("<span class=\"missing-attachment\">data html</span>"));
        assert!(html.contains("<span class=\"missing-attachment\">svg</span>"));
        assert!(html.contains("<img src=\"https://example.com/ok.png\" alt=\"ok\""));
    }

    #[test]
    fn html_export_allows_raster_data_images_and_refuses_drive_letters() {
        let source = concat!(
            "Inline <img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"pixel\"> text\n\n",
            "![block pixel](data:image/webp;base64,UklGRg==)\n\n",
            "Inline <img src=\"data:image/svg+xml;base64,PHN2Zz4=\" alt=\"svg\"> text\n\n",
            "Drive <img src=\"C:/Users/me/pic.png\" alt=\"drive\">"
        );
        let html = export_note_html("Data images", source);

        assert!(html.contains("<img src=\"data:image/png;base64,iVBORw0KGgo=\" alt=\"pixel\">"));
        assert!(html.contains("<img src=\"data:image/webp;base64,UklGRg==\" alt=\"block pixel\">"));
        assert!(!html.contains("data:image/svg+xml"));
        assert!(!html.contains("C:/Users"));
        assert!(html.contains("<span class=\"missing-attachment\">drive</span>"));
    }
}
