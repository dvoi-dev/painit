//! Native clipboard reads for the formats GPUI does not hand over: rich HTML
//! from a browser and local files copied by a file manager.
//!
//! Wayland is read through `wl-paste` and X11 through `xclip`; the preferred
//! tool for the detected session is tried first and the other is the fallback,
//! so a Wayland session with `XWayland` or an X11 session with `wl-clipboard` both
//! work. A missing tool or an unavailable selection format is simply `None`,
//! never an error the paste path has to handle.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use painit_core::paste::{decode_text, uri_list_paths};

use crate::desktop_env::{DesktopEnvironment, SessionType};

/// One clipboard selection format read from the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardFormat {
    /// Plain text (`text/plain;charset=utf-8`).
    Text,
    /// Rich HTML (`text/html`).
    Html,
    /// Local files copied by a file manager (`text/uri-list`).
    UriList,
}

impl ClipboardFormat {
    /// The MIME type requested from the clipboard tool.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Text => "text/plain;charset=utf-8",
            Self::Html => "text/html",
            Self::UriList => "text/uri-list",
        }
    }
}

/// Which command-line clipboard tool to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    /// `wl-paste` from wl-clipboard.
    WlPaste,
    /// `xclip` from X11.
    Xclip,
}

fn preferred_tools() -> [Tool; 2] {
    match DesktopEnvironment::detect().session() {
        SessionType::X11 => [Tool::Xclip, Tool::WlPaste],
        SessionType::Wayland | SessionType::Windows | SessionType::MacOs | SessionType::Unknown => {
            [Tool::WlPaste, Tool::Xclip]
        }
    }
}

fn command(tool: Tool, format: ClipboardFormat) -> Command {
    match tool {
        Tool::WlPaste => {
            let mut command = Command::new("wl-paste");
            command.arg("--type").arg(format.mime());
            command
        }
        Tool::Xclip => {
            let mut command = Command::new("xclip");
            let target = match format {
                ClipboardFormat::Text => "UTF8_STRING",
                ClipboardFormat::Html | ClipboardFormat::UriList => format.mime(),
            };
            command
                .arg("-selection")
                .arg("clipboard")
                .arg("-t")
                .arg(target)
                .arg("-out");
            command
        }
    }
}

fn read_bytes(format: ClipboardFormat) -> Option<Vec<u8>> {
    for tool in preferred_tools() {
        let Ok(output) = command(tool, format)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        else {
            continue;
        };
        if output.status.success() && !output.stdout.is_empty() {
            return Some(output.stdout);
        }
    }
    None
}

/// Reads rich HTML from the system clipboard, decoded from the bytes the
/// desktop serves (UTF-16 with a byte-order mark included).
#[must_use]
pub fn read_clipboard_html() -> Option<String> {
    let bytes = read_bytes(ClipboardFormat::Html)?;
    let html = decode_text(&bytes);
    (!html.is_empty()).then_some(html)
}

/// Reads plain text from the system clipboard.
#[must_use]
pub fn read_clipboard_text() -> Option<String> {
    let bytes = read_bytes(ClipboardFormat::Text)?;
    let text = decode_text(&bytes);
    (!text.is_empty()).then_some(text)
}

/// Reads the local files a file manager copied to the system clipboard.
#[must_use]
pub fn read_clipboard_files() -> Vec<PathBuf> {
    let Some(bytes) = read_bytes(ClipboardFormat::UriList) else {
        return Vec::new();
    };
    parse_uri_list(&decode_text(&bytes))
}

/// Converts a `text/uri-list` document into local paths.
#[must_use]
pub fn parse_uri_list(list: &str) -> Vec<PathBuf> {
    uri_list_paths(list)
        .into_iter()
        .map(path_from_bytes)
        .collect()
}

fn path_from_bytes(bytes: Vec<u8>) -> PathBuf {
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        PathBuf::from(OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{ClipboardFormat, parse_uri_list};

    #[test]
    fn formats_request_the_mime_types_desktops_use() {
        assert_eq!(ClipboardFormat::Text.mime(), "text/plain;charset=utf-8");
        assert_eq!(ClipboardFormat::Html.mime(), "text/html");
        assert_eq!(ClipboardFormat::UriList.mime(), "text/uri-list");
    }

    #[test]
    fn a_uri_list_becomes_decoded_paths() {
        let paths = parse_uri_list(
            "# copied\r\nfile:///home/a/My%20Pic.png\r\nfile://localhost/tmp/notes.txt\r\n",
        );
        let display: Vec<String> = paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        assert_eq!(display, ["/home/a/My Pic.png", "/tmp/notes.txt"]);
        assert_eq!(
            parse_uri_list("https://example.com/a"),
            Vec::<std::path::PathBuf>::new()
        );
    }
}
