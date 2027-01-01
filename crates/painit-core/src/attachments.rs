//! Remote attachments in a note.
//!
//! The `editor:download-attachments` command downloads every external image
//! and file linked from the active note into the vault. This module finds the
//! Markdown tokens that point at `http(s)` URLs and rewrites them after the
//! files have been saved as local attachments. It is UI-free so the scanner
//! and the rewriter can be tested without a window or a network.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::frontmatter::split_document;

/// Remote file extensions accepted in a plain Markdown link.
///
/// Images in Markdown image syntax (`![alt](url)`) are always downloaded;
/// links (`[text](url)`) are downloaded only when the URL names an attachment
/// rather than a web page.
const LINK_EXTENSIONS: &[&str] = &[
    // Images.
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "ico", "tif", "tiff",
    // Audio.
    "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "3gp", // Video.
    "mp4", "webm", "mov", "mkv", "avi", "m4v", // Documents and archives.
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "txt", "rtf", "epub", "zip",
];

/// A remote attachment referenced by a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAttachment {
    /// The `http` or `https` URL.
    pub url: String,
    /// Byte range of the URL itself in the note source.
    pub url_span: Range<usize>,
    /// Byte range of the whole Markdown token, from `!` or `[` through `)`.
    pub span: Range<usize>,
    /// Whether the token used Markdown image syntax (`![alt](url)`).
    pub embed: bool,
    /// The alt text or link label.
    pub label: String,
}

/// What a downloaded attachment becomes in the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentLinks {
    /// Replacement for an image embed, such as `![[image.png]]`.
    pub embed: String,
    /// Replacement for a plain link, such as `[[report.pdf]]`.
    pub link: String,
}

/// Returns every downloadable remote attachment in `source`, in document order.
///
/// Frontmatter, fenced code blocks, and inline code are skipped.
#[must_use]
pub fn external_attachments(source: &str) -> Vec<ExternalAttachment> {
    let split = split_document(source);
    let body_start = source.len().saturating_sub(split.body.len());
    let mut attachments = Vec::new();
    let mut fence = crate::markdown::FenceState::default();
    let mut offset = body_start;

    for line in split.body.split_inclusive('\n') {
        let line_start = offset;
        offset = offset.saturating_add(line.len());
        let body = line.trim_end_matches(['\n', '\r']);
        if fence.consumes(body) {
            continue;
        }
        scan_line(line, line_start, &mut attachments);
    }
    attachments
}

/// Replaces every remote attachment whose URL has an entry in `links`.
///
/// Tokens without a replacement stay byte-for-byte unchanged.
#[must_use]
pub fn rewrite_external_attachments(
    source: &str,
    links: &BTreeMap<String, AttachmentLinks>,
) -> String {
    let attachments = external_attachments(source);
    if attachments.is_empty() {
        return source.to_owned();
    }
    let mut output = String::with_capacity(source.len());
    let mut cursor = 0_usize;
    for attachment in attachments {
        let Some(replacement) = links.get(&attachment.url) else {
            continue;
        };
        let Some(before) = source.get(cursor..attachment.span.start) else {
            continue;
        };
        output.push_str(before);
        output.push_str(if attachment.embed {
            &replacement.embed
        } else {
            &replacement.link
        });
        cursor = attachment.span.end;
    }
    if let Some(rest) = source.get(cursor..) {
        output.push_str(rest);
    }
    output
}

/// Splits the last path segment of `url` into a file stem and extension.
///
/// Returns `None` when the URL has no usable file extension. Percent escapes
/// are decoded, and characters a vault file name cannot hold are replaced.
#[must_use]
pub fn url_stem_extension(url: &str) -> Option<(String, String)> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(last);
    let (stem, extension) = decoded.rsplit_once('.')?;
    let extension = extension.to_ascii_lowercase();
    if !valid_extension(&extension) {
        return None;
    }
    let stem = sanitize_stem(stem);
    Some((stem, extension))
}

/// Maps a response `Content-Type` to a file extension.
#[must_use]
pub fn extension_for_content_type(content_type: &str) -> Option<&'static str> {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    Some(match media.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "application/pdf" => "pdf",
        "audio/mpeg" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/aac" => "aac",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        _ => return None,
    })
}

/// Returns whether `url` is an `http` or `https` URL.
fn is_remote(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Replaces inline code bytes with spaces so a link inside backticks is not
/// mistaken for a real attachment.
fn mask_inline_code(line: &str) -> Vec<u8> {
    let mut masked = line.as_bytes().to_vec();
    let mut index = 0_usize;
    while index < masked.len() {
        if masked.get(index) != Some(&b'`') {
            index += 1;
            continue;
        }
        let run = masked.get(index..).map_or(0, |rest| {
            rest.iter().take_while(|byte| **byte == b'`').count()
        });
        let close = find_backtick_run(&masked, index.saturating_add(run), run);
        if let Some(close) = close {
            let end = close.saturating_add(run);
            for byte in masked.get_mut(index..end).into_iter().flatten() {
                *byte = b' ';
            }
            index = end;
        } else {
            index = index.saturating_add(run);
        }
    }
    masked
}

fn find_backtick_run(bytes: &[u8], from: usize, length: usize) -> Option<usize> {
    let mut index = from;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'`') {
            let run = bytes.get(index..).map_or(0, |rest| {
                rest.iter().take_while(|byte| **byte == b'`').count()
            });
            if run == length {
                return Some(index);
            }
            index = index.saturating_add(run);
        } else {
            index += 1;
        }
    }
    None
}

fn scan_line(line: &str, line_start: usize, out: &mut Vec<ExternalAttachment>) {
    let masked = mask_inline_code(line);
    let mut search = 0_usize;
    while let Some(relative) = masked
        .get(search..)
        .and_then(|rest| rest.iter().position(|byte| *byte == b'['))
    {
        let bracket = search.saturating_add(relative);
        let embed = bracket > 0
            && !is_escaped(&masked, bracket)
            && masked.get(bracket.saturating_sub(1)) == Some(&b'!')
            && !is_escaped(&masked, bracket.saturating_sub(1));
        let token_start = if embed {
            bracket.saturating_sub(1)
        } else {
            bracket
        };
        if is_escaped(&masked, bracket) {
            search = bracket.saturating_add(1);
            continue;
        }
        let label_start = bracket.saturating_add(1);
        let Some(close_relative) = masked
            .get(label_start..)
            .and_then(|rest| rest.iter().position(|byte| *byte == b']'))
        else {
            break;
        };
        let close = label_start.saturating_add(close_relative);
        if masked
            .get(label_start..close)
            .is_some_and(|label| label.contains(&b'['))
        {
            search = bracket.saturating_add(1);
            continue;
        }
        if masked.get(close.saturating_add(1)) != Some(&b'(') {
            search = close.saturating_add(1);
            continue;
        }
        let dest = close.saturating_add(2);
        let Some((url_start, url_end, token_end)) = parse_link(masked.as_slice(), dest) else {
            search = close.saturating_add(1);
            continue;
        };
        let Some(url) = line.get(url_start..url_end) else {
            search = token_end.max(close.saturating_add(1));
            continue;
        };
        if is_remote(url) && (embed || names_attachment(url)) {
            out.push(ExternalAttachment {
                url: url.to_owned(),
                url_span: line_start.saturating_add(url_start)..line_start.saturating_add(url_end),
                span: line_start.saturating_add(token_start)..line_start.saturating_add(token_end),
                embed,
                label: line.get(label_start..close).unwrap_or("").to_owned(),
            });
        }
        search = token_end.max(close.saturating_add(1));
    }
}

fn is_escaped(bytes: &[u8], at: usize) -> bool {
    if at == 0 {
        return false;
    }
    let backslashes = bytes.get(..at).map_or(0, |prefix| {
        prefix
            .iter()
            .rev()
            .take_while(|byte| **byte == b'\\')
            .count()
    });
    backslashes % 2 == 1
}

/// Parses a Markdown link destination and optional title starting after `(`.
///
/// Returns the URL range and the byte index just past the closing `)`.
fn parse_link(bytes: &[u8], start: usize) -> Option<(usize, usize, usize)> {
    let mut index = start;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    let (url_start, url_end) = if bytes.get(index) == Some(&b'<') {
        let inner_start = index.saturating_add(1);
        let close = bytes
            .get(inner_start..)?
            .iter()
            .position(|byte| *byte == b'>')?
            .saturating_add(inner_start);
        (inner_start, close)
    } else {
        let inner_start = index;
        let mut depth = 0_usize;
        while let Some(byte) = bytes.get(index) {
            match byte {
                b'\\' => index = index.saturating_add(1),
                b'(' => depth = depth.saturating_add(1),
                b')' if depth == 0 => break,
                b')' => depth = depth.saturating_sub(1),
                b' ' | b'\t' => break,
                _ => {}
            }
            index += 1;
        }
        (inner_start, index)
    };
    if url_start == url_end {
        return None;
    }
    // Step past the destination, then an optional title, then the closing `)`.
    index = url_end;
    while matches!(bytes.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    if bytes.get(index) == Some(&b')') {
        return Some((url_start, url_end, index.saturating_add(1)));
    }
    if let Some(&quote @ (b'"' | b'\'')) = bytes.get(index) {
        index += 1;
        while let Some(byte) = bytes.get(index) {
            if *byte == b'\\' {
                index = index.saturating_add(2);
                continue;
            }
            if *byte == quote {
                index += 1;
                break;
            }
            index += 1;
        }
        while matches!(bytes.get(index), Some(b' ' | b'\t')) {
            index += 1;
        }
        return (bytes.get(index) == Some(&b')')).then_some((url_start, url_end, index + 1));
    }
    // A bare destination may itself have ended at whitespace before `)`, or a
    // title in parentheses may follow it; accept the next closing `)`.
    while let Some(byte) = bytes.get(index) {
        if *byte == b')' {
            return Some((url_start, url_end, index.saturating_add(1)));
        }
        index += 1;
    }
    None
}

fn names_attachment(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let Some(extension) = path
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
    else {
        return false;
    };
    LINK_EXTENSIONS
        .iter()
        .any(|allowed| extension.1.eq_ignore_ascii_case(allowed))
}

pub(crate) fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0_usize;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'%')
            && let (Some(high), Some(low)) = (bytes.get(index + 1), bytes.get(index + 2))
            && let (Some(high), Some(low)) = (hex_value(*high), hex_value(*low))
        {
            decoded.push(high.saturating_mul(16).saturating_add(low));
            index = index.saturating_add(3);
            continue;
        }
        decoded.push(bytes.get(index).copied().unwrap_or_default());
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn valid_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.len() <= 8
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && !extension.eq_ignore_ascii_case("md")
}

fn sanitize_stem(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']'
                )
            {
                '-'
            } else {
                character
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else if is_reserved_device_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Whether Windows treats a file with this stem as a device, whatever follows
/// its first dot.
fn is_reserved_device_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem).trim_end();
    let upper = base.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|port| matches!(port.as_bytes(), [b'1'..=b'9']))
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "the tests index the fixed fixture they just parsed"
)]
mod tests {
    use super::{
        AttachmentLinks, extension_for_content_type, external_attachments,
        rewrite_external_attachments, url_stem_extension,
    };
    use std::collections::BTreeMap;

    #[test]
    fn link_syntax_and_device_names_are_replaced_in_file_names() {
        for (url, stem) in [
            ("https://e.com/Shot%20%231.png", "Shot -1"),
            ("https://e.com/a%5Bb%5D%5E.png", "a-b--"),
            ("https://e.com/CON.png", "_CON"),
            ("https://e.com/lpt1.tar.gz", "_lpt1.tar"),
            ("https://e.com/console.png", "console"),
        ] {
            assert_eq!(
                url_stem_extension(url).map(|(stem, _)| stem).as_deref(),
                Some(stem),
                "{url}"
            );
        }
    }

    #[test]
    fn images_and_attachment_links_are_found_and_web_pages_are_not() {
        let source = "\
---
cover: ![yaml](https://example.com/yaml.png)
---
![Photo](https://example.com/photo.png \"Title\")
[Report](https://example.com/files/report.pdf?download=1)
[Web](https://example.com/article)
`![code](https://example.com/code.png)`
```markdown
![fence](https://example.com/fence.png)
```
";
        let found = external_attachments(source);
        let urls: Vec<&str> = found
            .iter()
            .map(|attachment| attachment.url.as_str())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://example.com/photo.png",
                "https://example.com/files/report.pdf?download=1"
            ]
        );
        assert!(found[0].embed);
        assert_eq!(found[0].label, "Photo");
        assert!(!found[1].embed);
        assert_eq!(
            &source[found[0].span.clone()],
            "![Photo](https://example.com/photo.png \"Title\")"
        );
    }

    #[test]
    fn rewriting_swaps_only_downloaded_tokens() {
        let source = "![A](https://e.com/a.png)\n![B](https://e.com/b.png)\n";
        let mut links = BTreeMap::new();
        links.insert(
            "https://e.com/a.png".to_owned(),
            AttachmentLinks {
                embed: "![[a.png]]".to_owned(),
                link: "[[a.png]]".to_owned(),
            },
        );
        assert_eq!(
            rewrite_external_attachments(source, &links),
            "![[a.png]]\n![B](https://e.com/b.png)\n"
        );
    }

    #[test]
    fn fenced_code_follows_the_markdown_parser() {
        // A quoted fence ends with the quote, an indented backtick line is
        // indented code rather than a fence, and a backtick in a backtick
        // fence's info string means it is not a fence at all.
        let source = concat!(
            "> ```\n",
            "> ![quoted](https://example.com/quoted.png)\n",
            "![after quote](https://example.com/after.png)\n",
            "    ```\n",
            "    code\n",
            "![after indent](https://example.com/indent.png)\n",
            "```a`b\n",
            "![after info](https://example.com/info.png)\n",
        );
        let urls: Vec<String> = external_attachments(source)
            .into_iter()
            .map(|attachment| attachment.url)
            .collect();
        assert_eq!(
            urls,
            [
                "https://example.com/after.png",
                "https://example.com/indent.png",
                "https://example.com/info.png",
            ]
        );
    }

    #[test]
    fn file_names_come_from_the_url_or_content_type() {
        assert_eq!(
            url_stem_extension("https://e.com/path/My%20Photo.PNG?raw=1"),
            Some(("My Photo".to_owned(), "png".to_owned()))
        );
        assert_eq!(url_stem_extension("https://e.com/"), None);
        assert_eq!(url_stem_extension("https://e.com/file.md"), None);
        assert_eq!(
            extension_for_content_type("image/jpeg; charset=binary"),
            Some("jpg")
        );
        assert_eq!(extension_for_content_type("text/html"), None);
    }
}
