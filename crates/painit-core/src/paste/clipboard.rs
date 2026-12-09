// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The clipboard formats a GUI toolkit does not read, as the app gets them as
//! bytes from the desktop: a file manager's `text/uri-list`, and `text/html`.

/// Which byte order a UTF-16 clipboard payload uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    /// Little-endian UTF-16.
    Little,
    /// Big-endian UTF-16.
    Big,
}

/// Returns the local files a `text/uri-list` names, in order, each path's bytes
/// percent-decoded.
///
/// `file:///home/a/My%20Pic.png` is `/home/a/My Pic.png`; `file://localhost/x`
/// is `/x`. Comments (`#`), blank lines, and any URI that is not a local
/// `file:` one are left out.
#[must_use]
pub fn uri_list_paths(list: &str) -> Vec<Vec<u8>> {
    list.lines()
        .map(|line| line.trim_end_matches('\r').trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|uri| {
            let scheme = uri.get(..7)?;
            if !scheme.eq_ignore_ascii_case("file://") {
                return None;
            }
            let rest = uri.get(7..)?;
            let slash = rest.find('/')?;
            let host = rest.get(..slash).unwrap_or_default();
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return None;
            }
            Some(percent_decode(rest.get(slash..).unwrap_or_default()))
        })
        .collect()
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes.get(index) == Some(&b'%') && index + 2 < bytes.len() {
            let high = bytes.get(index + 1).copied().and_then(hex_digit);
            let low = bytes.get(index + 2).copied().and_then(hex_digit);
            if let (Some(high), Some(low)) = (high, low) {
                out.push(high.saturating_mul(16).saturating_add(low));
                index += 3;
                continue;
            }
        }
        if let Some(byte) = bytes.get(index) {
            out.push(*byte);
        }
        index += 1;
    }
    out
}

fn hex_digit(byte: u8) -> Option<u8> {
    char::from(byte)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

/// Returns clipboard text as a string: UTF-16 when it opens with a byte-order
/// mark (Firefox has offered `text/html` that way on X11), UTF-8 otherwise, a
/// bad sequence replaced rather than refused.
#[must_use]
#[allow(
    clippy::indexing_slicing,
    reason = "the match arms prove the byte-order mark length before slicing"
)]
pub fn decode_text(bytes: &[u8]) -> String {
    match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, ByteOrder::Little),
        [0xfe, 0xff, rest @ ..] => utf16(rest, ByteOrder::Big),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn utf16(bytes: &[u8], order: ByteOrder) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs
        .iter()
        .map(|pair| match order {
            ByteOrder::Little => u16::from_le_bytes(*pair),
            ByteOrder::Big => u16::from_be_bytes(*pair),
        })
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::{ByteOrder, decode_text, uri_list_paths};

    #[test]
    fn a_uri_list_gives_its_local_files_decoded() {
        let list = "# copied by a file manager\r\nfile:///home/a/My%20Pic.png\r\n\
                    file://localhost/tmp/notes.txt\r\nhttps://example.com/x.png\r\n\
                    file://otherhost/share/x\r\n\r\nfile:///tmp/caf%C3%A9.md\n";
        let paths: Vec<String> = uri_list_paths(list)
            .into_iter()
            .map(|path| String::from_utf8(path).expect("UTF-8 fixture"))
            .collect();
        assert_eq!(
            paths,
            ["/home/a/My Pic.png", "/tmp/notes.txt", "/tmp/café.md"]
        );
    }

    #[test]
    fn a_stray_percent_is_kept() {
        assert_eq!(uri_list_paths("file:///a%2"), vec![b"/a%2".to_vec()]);
        assert_eq!(uri_list_paths("file:///a%zz"), vec![b"/a%zz".to_vec()]);
        assert_eq!(uri_list_paths("file:///50%25"), vec![b"/50%".to_vec()]);
    }

    #[test]
    fn clipboard_text_decodes_by_its_mark() {
        assert_eq!(decode_text(b"<b>x</b>"), "<b>x</b>");
        assert_eq!(decode_text(b"\xef\xbb\xbf<b>x</b>"), "<b>x</b>");
        assert_eq!(decode_text(b"\xff\xfe<\x00b\x00>\x00"), "<b>");
        assert_eq!(decode_text(b"\xfe\xff\x00<\x00b\x00>"), "<b>");
        assert_eq!(ByteOrder::Little, ByteOrder::Little);
    }
}
