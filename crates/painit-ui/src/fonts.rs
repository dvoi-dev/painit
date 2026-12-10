//! The font families the interface names.
//!
//! GPUI looks a family up by its exact name: generic CSS names such as
//! `monospace` match nothing, and its own default family is not installed on
//! most Linux desktops, which silently drops bold, italic, and fixed-width
//! text. painit therefore names the bundled Inter faces for text and picks an
//! installed fixed-width family once at startup.

use std::sync::OnceLock;

use gpui::{App, SharedString};

/// The bundled interface and note family.
pub const UI_FONT: &str = crate::rich::mermaid::FONT_FAMILY;

/// Fixed-width families in order of preference.
const MONO_CANDIDATES: [&str; 14] = [
    "JetBrains Mono",
    "JetBrainsMono Nerd Font",
    "Fira Code",
    "Cascadia Code",
    "Source Code Pro",
    "IBM Plex Mono",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Menlo",
    "SF Mono",
    "Consolas",
    "Courier New",
];

static MONO_FONT: OnceLock<SharedString> = OnceLock::new();

/// Registers the bundled faces and resolves the fixed-width family.
///
/// Called by `launch_app` before the first window opens.
pub fn register(cx: &mut App) {
    crate::rich::mermaid::register_fonts(cx);
    let family = pick_mono(&cx.text_system().all_font_names());
    if family.is_none() {
        tracing::warn!("no known fixed-width font is installed; code uses the interface font");
    }
    let _ = MONO_FONT.set(SharedString::new_static(family.unwrap_or(UI_FONT)));
}

/// The fixed-width family for code.
#[must_use]
pub fn mono() -> SharedString {
    MONO_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::new_static(UI_FONT))
}

fn pick_mono(installed: &[String]) -> Option<&'static str> {
    MONO_CANDIDATES
        .into_iter()
        .find(|candidate| installed.iter().any(|name| name == candidate))
}

#[cfg(test)]
mod tests {
    use super::pick_mono;

    #[test]
    fn the_first_installed_candidate_wins() {
        let installed = ["Inter", "Liberation Mono", "Noto Sans Mono"].map(ToOwned::to_owned);
        assert_eq!(pick_mono(&installed), Some("Noto Sans Mono"));
        assert_eq!(pick_mono(&[]), None);
    }
}
