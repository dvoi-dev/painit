//! Static HTML export of a whole vault.
//!
//! Each Markdown note becomes an HTML page at the same vault-relative path
//! with an `.html` extension, and an index page lists every note. Wikilinks
//! and relative links between notes are rewritten to the exported pages, and
//! embeds and images point at the copied attachments. Locked notes and hidden
//! files are not part of the export.

use std::collections::{HashMap, HashSet};

use painit_core::{
    VaultExportInput, VaultExportPage, html_path_for_note, relative_href, strip_markdown_extension,
};

use crate::html_export::{escape_into, export_note_html_with, html_document};

/// Renders every note of `input` into HTML pages, ending with an index page.
///
/// The output is deterministic for equal input: notes keep their sorted order
/// and the index page is last.
#[must_use]
pub fn render_vault_export(input: &VaultExportInput) -> Vec<VaultExportPage> {
    let note_pages = assign_page_paths(input);
    let index = ExportIndex::new(input, &note_pages);
    let mut pages: Vec<VaultExportPage> = Vec::with_capacity(input.notes.len() + 1);
    for note in &input.notes {
        let Some(page_path) = note_pages.get(&note.path) else {
            continue;
        };
        let note_dir = parent_dir(&note.path);
        let resolver = |raw: &str| index.resolve(page_path, note_dir, raw);
        let html = export_note_html_with(&note.title, &note.markdown, &resolver);
        pages.push(VaultExportPage {
            path: page_path.clone(),
            html,
        });
    }
    let index_name = unique_index_name(&note_pages);
    let html = render_index(&index_name, input, &note_pages);
    pages.push(VaultExportPage {
        path: index_name,
        html,
    });
    pages
}

fn unique_index_name(note_pages: &HashMap<String, String>) -> String {
    let used: HashSet<&str> = note_pages.values().map(String::as_str).collect();
    if !used.contains("index.html") {
        return "index.html".to_owned();
    }
    if !used.contains("vault-index.html") {
        return "vault-index.html".to_owned();
    }
    let mut suffix = 2usize;
    loop {
        let candidate = format!("vault-index-{suffix}.html");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}

/// Assigns each note a unique HTML output path, adding a suffix when two
/// note paths differ only by extension case.
fn assign_page_paths(input: &VaultExportInput) -> HashMap<String, String> {
    let mut used: HashSet<String> = HashSet::new();
    let mut pages = HashMap::new();
    for note in &input.notes {
        let base = html_path_for_note(&note.path);
        let page = if used.insert(base.clone()) {
            base
        } else {
            let stem = base.strip_suffix(".html").unwrap_or(&base);
            let mut suffix = 2usize;
            loop {
                let candidate = format!("{stem}-{suffix}.html");
                if used.insert(candidate.clone()) {
                    break candidate;
                }
                suffix = suffix.saturating_add(1);
            }
        };
        pages.insert(note.path.clone(), page);
    }
    pages
}

fn render_index(
    index_name: &str,
    input: &VaultExportInput,
    note_pages: &HashMap<String, String>,
) -> String {
    let mut body = String::from("<nav class=\"vault-index\">\n<h1>Vault index</h1>\n<ul>\n");
    for note in &input.notes {
        let page = note_pages
            .get(&note.path)
            .cloned()
            .unwrap_or_else(|| html_path_for_note(&note.path));
        let href = relative_href(index_name, &page);
        let label = strip_markdown_extension(&note.path);
        body.push_str("<li><a href=\"");
        escape_into(&mut body, &href);
        body.push_str("\">");
        escape_into(&mut body, label);
        body.push_str("</a></li>\n");
    }
    body.push_str("</ul>\n</nav>\n");
    html_document("Vault index", &body)
}

/// Lookup tables that turn link targets into exported paths.
#[derive(Debug, Default)]
struct ExportIndex {
    /// Note path without `.md`, lowercase, to its HTML page path.
    note_by_path: HashMap<String, String>,
    /// Note file stem, lowercase, to every matching HTML page path.
    note_by_stem: HashMap<String, Vec<String>>,
    /// Attachment path, lowercase, to its vault-relative path.
    attachment_by_path: HashMap<String, String>,
    /// Attachment file name, lowercase, to every matching attachment path.
    attachment_by_name: HashMap<String, Vec<String>>,
}

impl ExportIndex {
    fn new(input: &VaultExportInput, note_pages: &HashMap<String, String>) -> Self {
        let mut index = Self::default();
        for note in &input.notes {
            let Some(page) = note_pages.get(&note.path).cloned() else {
                continue;
            };
            let path_key = note_path_key(&note.path);
            index.note_by_path.insert(path_key, page.clone());
            let stem_key = strip_markdown_extension(file_name(&note.path)).to_lowercase();
            index.note_by_stem.entry(stem_key).or_default().push(page);
        }
        for page in index.note_by_stem.values_mut() {
            page.sort();
        }
        for attachment in &input.attachments {
            index
                .attachment_by_path
                .insert(attachment.to_lowercase(), attachment.clone());
            let name_key = file_name(attachment).to_lowercase();
            index
                .attachment_by_name
                .entry(name_key)
                .or_default()
                .push(attachment.clone());
        }
        for paths in index.attachment_by_name.values_mut() {
            paths.sort();
        }
        index
    }

    fn resolve(&self, page: &str, note_dir: &str, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // A scheme before the first path or anchor delimiter is an external
        // URL; the renderer keeps those as written.
        let before_delimiter = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
        if before_delimiter.contains(':') {
            return None;
        }
        let (path_part, fragment) = match trimmed.split_once('#') {
            Some((path, fragment)) => (path, Some(fragment)),
            None => (trimmed, None),
        };
        let path_part = path_part.split('?').next().unwrap_or(path_part);
        if path_part.is_empty() {
            return None;
        }
        let decoded = decode_percent(path_part);
        let normalized = normalize_relative(note_dir, &decoded);
        let path_key = note_path_key(&normalized);
        if let Some(html) = self.note_by_path.get(&path_key) {
            return Some(with_fragment(relative_href(page, html), fragment));
        }
        if let Some(attachment) = self.attachment_by_path.get(&normalized.to_lowercase()) {
            return Some(with_fragment(relative_href(page, attachment), fragment));
        }
        let name = file_name(&decoded);
        if let Some(candidates) = self.note_by_stem.get(&note_path_key(name)) {
            let chosen = choose_candidate(candidates, note_dir);
            return Some(with_fragment(relative_href(page, &chosen), fragment));
        }
        if let Some(candidates) = self.attachment_by_name.get(&name.to_lowercase())
            && let Some(chosen) = candidates.first()
        {
            return Some(with_fragment(relative_href(page, chosen), fragment));
        }
        None
    }
}

fn note_path_key(path: &str) -> String {
    strip_markdown_extension(path).to_lowercase()
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn normalize_relative(note_dir: &str, target: &str) -> String {
    let combined = if let Some(root_relative) = target.strip_prefix('/') {
        root_relative.to_owned()
    } else if note_dir.is_empty() {
        target.to_owned()
    } else {
        format!("{note_dir}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for segment in combined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn choose_candidate(candidates: &[String], note_dir: &str) -> String {
    if let Some(same_folder) = candidates
        .iter()
        .find(|candidate| parent_dir(candidate) == note_dir)
    {
        return same_folder.clone();
    }
    candidates.first().cloned().unwrap_or_default()
}

fn with_fragment(mut href: String, fragment: Option<&str>) -> String {
    if let Some(fragment) = fragment
        && !fragment.is_empty()
    {
        href.push('#');
        href.push_str(fragment);
    }
    href
}

fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while let Some(byte) = bytes.get(index).copied() {
        if byte == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(index + 1).and_then(|byte| hex_value(*byte)),
                bytes.get(index + 2).and_then(|byte| hex_value(*byte)),
            )
        {
            out.push((high << 4) | low);
            index = index.saturating_add(3);
            continue;
        }
        out.push(byte);
        index = index.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use painit_core::{VaultExportInput, VaultExportNote};

    fn note(path: &str, markdown: &str) -> VaultExportNote {
        let title = strip_markdown_extension(path)
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .to_owned();
        VaultExportNote {
            path: path.to_owned(),
            title,
            markdown: markdown.to_owned(),
        }
    }

    fn page<'a>(pages: &'a [VaultExportPage], path: &str) -> &'a str {
        pages
            .iter()
            .find(|page| page.path == path)
            .map(|page| page.html.as_str())
            .expect("exported page")
    }

    #[test]
    fn rewrites_wikilinks_and_relative_links_to_exported_pages() {
        let input = VaultExportInput {
            notes: vec![
                note(
                    "index.md",
                    "See [[Alpha]] and [[Notes/Deep|deep]] and [other](Notes/Other.md) and [web](https://example.com).\n",
                ),
                note("Alpha.md", "Back to [[index]].\n"),
                note("Notes/Deep.md", "Up to [[Alpha]].\n"),
                note(
                    "Notes/Other.md",
                    "Link to [[Deep#Heading]] and ![pic](assets/pic.png).\n",
                ),
            ],
            attachments: vec!["assets/pic.png".to_owned()],
        };
        let pages = render_vault_export(&input);
        assert_eq!(pages.len(), 5);
        let alpha = page(&pages, "Alpha.html");
        assert!(
            alpha.contains("<a class=\"wikilink\" href=\"index.html\" rel=\"noopener\">index</a>")
        );
        let deep = page(&pages, "Notes/Deep.html");
        assert!(
            deep.contains(
                "<a class=\"wikilink\" href=\"../Alpha.html\" rel=\"noopener\">Alpha</a>"
            )
        );
        let other = page(&pages, "Notes/Other.html");
        assert!(
            other.contains(
                "<a class=\"wikilink\" href=\"Deep.html#Heading\" rel=\"noopener\">Deep &gt; Heading</a>"
            ),
            "{other}"
        );
        assert!(other.contains("<img src=\"../assets/pic.png\" alt=\"pic\">"));
        let index_page = page(&pages, "index.html");
        assert!(
            index_page
                .contains("<a class=\"wikilink\" href=\"Alpha.html\" rel=\"noopener\">Alpha</a>")
        );
        assert!(
            index_page.contains(
                "<a class=\"wikilink\" href=\"Notes/Deep.html\" rel=\"noopener\">deep</a>"
            )
        );
        assert!(index_page.contains("<a href=\"Notes/Other.html\" rel=\"noopener\">other</a>"));
        assert!(index_page.contains("<a href=\"https://example.com\" rel=\"noopener\">web</a>"));
        // The index page lists notes with their vault paths.
        let listing = page(&pages, "vault-index.html");
        assert!(listing.contains("Notes/Deep"));
    }

    #[test]
    fn resolves_attachment_names_and_unresolved_links_stay_spans() {
        let input = VaultExportInput {
            notes: vec![
                note("A.md", "![[pixel.png]]\n\n[[Missing]]\n"),
                note("B.md", "[[A]]\n"),
            ],
            attachments: vec!["assets/pixel.png".to_owned()],
        };
        let pages = render_vault_export(&input);
        let a = page(&pages, "A.html");
        assert!(a.contains("<img src=\"assets/pixel.png\" alt=\"\">"));
        assert!(a.contains("<span class=\"wikilink\" data-target=\"Missing\">Missing</span>"));
        let b = page(&pages, "B.html");
        assert!(b.contains("href=\"A.html\""));
    }

    #[test]
    fn disambiguates_duplicate_note_stems_by_folder() {
        let input = VaultExportInput {
            notes: vec![
                note("Projects/Plan.md", "See [[Plan]].\n"),
                note("Archive/Plan.md", "Archived.\n"),
                note("Plan.md", "Root plan.\n"),
            ],
            attachments: Vec::new(),
        };
        let pages = render_vault_export(&input);
        let projects = page(&pages, "Projects/Plan.html");
        assert!(projects.contains("href=\"Plan.html\""), "{projects}");
        assert!(!projects.contains("../Plan.html"), "{projects}");
        assert!(pages.iter().any(|page| page.path == "index.html"));
    }

    #[test]
    fn index_page_avoids_a_note_named_index() {
        let input = VaultExportInput {
            notes: vec![
                note("index.md", "# Home\n"),
                note("vault-index.md", "# Listing\n"),
                note("Other.md", "x\n"),
            ],
            attachments: Vec::new(),
        };
        let pages = render_vault_export(&input);
        assert!(pages.iter().any(|page| page.path == "index.html"));
        assert!(pages.iter().any(|page| page.path == "vault-index.html"));
        assert!(pages.iter().any(|page| page.path == "vault-index-2.html"));
    }

    #[test]
    fn resolves_percent_encoded_and_dot_relative_links() {
        let input = VaultExportInput {
            notes: vec![
                note(
                    "Notes/My Note.md",
                    "See [up](../Other.md) and [space](My%20Note.md).\n",
                ),
                note("Other.md", "x\n"),
            ],
            attachments: Vec::new(),
        };
        let pages = render_vault_export(&input);
        let page = page(&pages, "Notes/My Note.html");
        assert!(page.contains("href=\"../Other.html\""), "{page}");
        assert!(page.contains("href=\"My%20Note.html\""), "{page}");
    }
}
