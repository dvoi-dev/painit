//! Shared shapes and path rules for a static HTML export of a whole vault.
//!
//! Rendering Markdown to HTML lives in `painit-ui`, which owns the block
//! parser; this module holds the data passed between the platform adapter that
//! reads the vault, the renderer, and the adapter that writes the output.

use std::fmt::Write as _;

/// One Markdown note read for a static HTML export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultExportNote {
    /// Vault-relative path of the Markdown file.
    pub path: String,
    /// Note title, taken from the file name.
    pub title: String,
    /// Markdown source.
    pub markdown: String,
}

/// The vault contents a static HTML export is rendered from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultExportInput {
    /// Markdown notes, sorted by path.
    pub notes: Vec<VaultExportNote>,
    /// Vault-relative paths of the non-Markdown files copied beside the pages.
    pub attachments: Vec<String>,
}

/// One rendered HTML file of a static export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultExportPage {
    /// Vault-relative output path, ending in `.html`.
    pub path: String,
    /// Complete HTML document.
    pub html: String,
}

/// What a finished vault export wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VaultExportSummary {
    /// HTML pages written, including the index page.
    pub pages: usize,
    /// Attachments copied beside the pages.
    pub attachments: usize,
    /// Bytes written in total.
    pub bytes: u64,
    /// Entries skipped because their path cannot be written safely.
    pub skipped: usize,
}

/// The HTML path a note is exported to: `Notes/Plan.md` becomes
/// `Notes/Plan.html`.
#[must_use]
pub fn html_path_for_note(note_path: &str) -> String {
    match note_path
        .len()
        .checked_sub(3)
        .and_then(|end| note_path.get(end..))
    {
        Some(extension) if extension.eq_ignore_ascii_case(".md") => {
            let stem = note_path.get(..note_path.len() - 3).unwrap_or(note_path);
            format!("{stem}.html")
        }
        _ => format!("{note_path}.html"),
    }
}

/// The href that reaches vault-relative `to` from the page at vault-relative
/// `from_page`, with each segment percent-encoded for HTML attributes.
///
/// `from_page` is the HTML page doing the linking. Both paths use `/`.
#[must_use]
pub fn relative_href(from_page: &str, to: &str) -> String {
    let from_dir: Vec<&str> = parent_segments(from_page);
    let target: Vec<&str> = to
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let mut common = 0;
    while common < from_dir.len()
        && common < target.len()
        && from_dir.get(common) == target.get(common)
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from_dir.len() {
        parts.push("..".to_owned());
    }
    for segment in target.iter().skip(common) {
        parts.push(encode_segment(segment));
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

fn parent_segments(page: &str) -> Vec<&str> {
    let segments: Vec<&str> = page.split('/').collect();
    let parent = segments
        .get(..segments.len().saturating_sub(1))
        .unwrap_or(&[]);
    parent
        .iter()
        .copied()
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let safe = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_'
                    | b'.'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            );
        if safe {
            out.push(char::from(byte));
        } else {
            out.push('%');
            let _ = write!(out, "{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_markdown_paths_to_html_paths() {
        assert_eq!(html_path_for_note("Plan.md"), "Plan.html");
        assert_eq!(html_path_for_note("Notes/Plan.md"), "Notes/Plan.html");
        assert_eq!(html_path_for_note("Notes/Plan.MD"), "Notes/Plan.html");
        assert_eq!(html_path_for_note("Notes/Plan"), "Notes/Plan.html");
    }

    #[test]
    fn builds_relative_hrefs_between_pages() {
        assert_eq!(
            relative_href("Notes/Plan.html", "Notes/Other.html"),
            "Other.html"
        );
        assert_eq!(
            relative_href("Notes/Plan.html", "Other.html"),
            "../Other.html"
        );
        assert_eq!(
            relative_href("index.html", "Notes/Plan.html"),
            "Notes/Plan.html"
        );
        assert_eq!(
            relative_href("Notes/Plan.html", "Notes/sub/Deep.html"),
            "sub/Deep.html"
        );
        assert_eq!(
            relative_href("Notes/Plan.html", "Notes/My Note.html"),
            "My%20Note.html"
        );
    }
}
