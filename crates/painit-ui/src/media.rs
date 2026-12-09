// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Media embed helpers shared by the reading view and the editor.
//!
//! Scoria's `media.rs` owns a full Chromium-style audio player; painit has no
//! audio backend yet, so this module keeps the parts the reading view needs
//! without pulling a codec or device dependency into `painit-ui`: the
//! Obsidian size syntax (`![[pic.png|300]]`, `![[pic.png|300x200]]`), media
//! kind from a file name, and the file-manager byte formatting used by the
//! video card.

/// The media an embed target names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    /// A raster or vector image Obsidian draws inline.
    Image,
    /// An audio file Obsidian plays with its `<audio controls>` player.
    Audio,
    /// A video file Obsidian plays with `<video controls>`.
    Video,
    /// A PDF.
    Pdf,
    /// Anything else: a note, canvas, base, or unsupported file.
    Other,
}

/// Extensions Obsidian treats as images in an embed.
const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "ico", "tif", "tiff",
];

/// Extensions Obsidian treats as audio.
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "3gp"];

/// Extensions Obsidian treats as video.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mov", "mkv", "avi", "m4v"];

/// Returns the media kind for `target`, ignoring any `#subpath`.
#[must_use]
pub fn kind_for(target: &str) -> MediaKind {
    let path = target.split('#').next().unwrap_or(target).trim();
    let extension = path
        .rsplit_once('.')
        .map_or_else(String::new, |(_, extension)| extension.to_ascii_lowercase());
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        MediaKind::Image
    } else if AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        MediaKind::Audio
    } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        MediaKind::Video
    } else if extension == "pdf" {
        MediaKind::Pdf
    } else {
        MediaKind::Other
    }
}

/// Whether `target` is an `http:` or `https:` URL.
#[must_use]
pub fn is_remote(target: &str) -> bool {
    let lower = target.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// `200` or `200x100` as `(width, height)`.
///
/// Only ASCII digits and a single `x` are accepted, matching Obsidian's size
/// hint; anything else is alt text.
#[must_use]
pub fn size_hint(value: &str) -> Option<(f32, Option<f32>)> {
    let value = value.trim();
    if value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'x')
    {
        return None;
    }
    let mut parts = value.split('x');
    let width = parts.next()?.parse::<f32>().ok()?;
    let height = match parts.next() {
        Some(height) => Some(height.parse::<f32>().ok()?),
        None => None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((width, height))
}

/// Splits an embed alias into alt text and an optional size.
///
/// `![[pic.png|alt|200x100]]` and `![alt|200x100](pic.png)` both read as
/// `("alt", Some(200), Some(100))`; the last size-looking part wins, and the
/// non-size parts stay alt text joined with `|`.
#[must_use]
pub fn alias_parts(alias: &str) -> (Option<String>, Option<f32>, Option<f32>) {
    let mut width = None;
    let mut height = None;
    let mut alt = Vec::new();
    for part in alias.split('|').map(str::trim) {
        match size_hint(part) {
            Some((candidate_width, candidate_height)) => {
                width = Some(candidate_width);
                height = candidate_height;
            }
            None if !part.is_empty() => alt.push(part),
            None => {}
        }
    }
    let alt = (!alt.is_empty()).then(|| alt.join("|"));
    (alt, width, height)
}

/// `45 KB`, `1.2 MB`: the size the way a file manager writes it.
#[allow(
    clippy::cast_precision_loss,
    reason = "File sizes are displayed with two significant figures; f64 is exact enough for \
              every size a file manager labels in KB or larger"
)]
#[must_use]
pub fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit = unit.saturating_add(1);
    }
    let unit = UNITS.get(unit).copied().unwrap_or("TB");
    if value < 10.0 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

/// The file name part of a vault path.
#[must_use]
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::{MediaKind, alias_parts, file_name, file_size, is_remote, kind_for, size_hint};

    #[test]
    fn size_hints_read_like_obsidian() {
        assert_eq!(size_hint("300"), Some((300.0, None)));
        assert_eq!(size_hint("300x200"), Some((300.0, Some(200.0))));
        assert_eq!(size_hint("wide"), None);
        assert_eq!(size_hint("300x"), None);
        assert_eq!(size_hint("300x200x100"), None);
        assert_eq!(size_hint(""), None);
    }

    #[test]
    fn an_alias_keeps_alt_text_and_the_last_size() {
        assert_eq!(
            alias_parts("alt|200x100"),
            (Some("alt".to_owned()), Some(200.0), Some(100.0))
        );
        assert_eq!(
            alias_parts("200|alt|300"),
            (Some("alt".to_owned()), Some(300.0), None)
        );
        assert_eq!(alias_parts("a|b"), (Some("a|b".to_owned()), None, None));
    }

    #[test]
    fn media_kinds_come_from_the_extension() {
        assert_eq!(kind_for("pic.png"), MediaKind::Image);
        assert_eq!(kind_for("tone.mp3"), MediaKind::Audio);
        assert_eq!(kind_for("clip.mp4"), MediaKind::Video);
        assert_eq!(kind_for("Field.pdf"), MediaKind::Pdf);
        assert_eq!(kind_for("Note.md"), MediaKind::Other);
        assert_eq!(kind_for("https://e.com/pic.webp"), MediaKind::Image);
        assert!(is_remote("https://e.com/pic.webp"));
        assert!(!is_remote("pic.png"));
    }

    #[test]
    fn byte_sizes_read_like_a_file_manager() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(45_659), "46 KB");
        assert_eq!(file_size(2_424), "2.4 KB");
        assert_eq!(file_size(1_234_567), "1.2 MB");
        assert_eq!(file_size(3_400_000_000), "3.4 GB");
    }

    #[test]
    fn names_are_the_last_path_component() {
        assert_eq!(file_name("Audio/Tone.mp3"), "Tone.mp3");
        assert_eq!(file_name("Tone.mp3"), "Tone.mp3");
    }
}
