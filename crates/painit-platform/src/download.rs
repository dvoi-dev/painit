//! Downloading external attachments referenced by notes.
//!
//! `editor:download-attachments` fetches remote images and files over HTTP(S)
//! and saves them into the vault. This module performs the fetch; the UI owns
//! naming, saving, and rewriting the note's links.
//!
//! All functions are synchronous by design. Call them from a blocking worker,
//! never from a GPUI render callback and never inside an `async fn`.

use crate::error::PlatformError;

/// Largest attachment file accepted from a remote URL.
pub const MAX_ATTACHMENT_BYTES: u64 = 128 * 1024 * 1024;

/// Bytes and response metadata for one downloaded attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    /// File contents.
    pub bytes: Vec<u8>,
    /// `Content-Type` response header, when the server sent one.
    pub content_type: Option<String>,
}

/// Fetches `url` and returns its bytes and content type.
///
/// # Errors
///
/// Returns [`PlatformError::Download`] when the URL is not HTTP(S), the server
/// cannot be reached, the response fails, or the body exceeds
/// [`MAX_ATTACHMENT_BYTES`].
pub fn download(url: &str) -> Result<Download, PlatformError> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(PlatformError::Download {
            message: format!("`{url}` is not an http or https URL"),
        });
    }
    let agent = crate::http::agent().map_err(|message| PlatformError::Download { message })?;
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| PlatformError::Download {
            message: error.to_string(),
        })?;
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(ToOwned::to_owned);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_ATTACHMENT_BYTES)
        .read_to_vec()
        .map_err(|error| match error {
            ureq::Error::BodyExceedsLimit(_) => PlatformError::Download {
                message: format!("the file is larger than {MAX_ATTACHMENT_BYTES} bytes"),
            },
            other => PlatformError::Download {
                message: other.to_string(),
            },
        })?;
    Ok(Download {
        bytes,
        content_type,
    })
}
