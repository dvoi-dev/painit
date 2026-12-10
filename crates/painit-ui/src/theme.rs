//! Theme tokens for the painit shell.
//!
//! The palette, typography, and spacing are ported from Scoria's Obsidian
//! theme (`crates/scoria/src/theme`), which is distributed under the MIT
//! License, Copyright (c) 2026 ragtux:
//! <https://github.com/ragtux/scoria>.
//!
//! Values follow Obsidian 1.14's default dark theme as resolved by Scoria's
//! token registry, with the painit brand palette on top: deep obsidian
//! surfaces (`#23070c` / `#390b13`), an orange accent (`#fe5711`, hover
//! `#f3420e`), the shared hover wash of 6.7 percent white, and the shell
//! metrics (40 px headers, 34 px tabs, 25 px tree rows, 13 px UI text). A
//! declarative theme may still override any colour token by name; missing or
//! malformed tokens fall back to the values below.

use std::sync::OnceLock;

use gpui::{FontWeight, Hsla, hsla, rgb, rgba};

use crate::backend::ThemeDefinition;
use css::Cascade;
use registry::Tokens;

/// The CSS value grammar Obsidian's custom properties are written in.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::suboptimal_flops,
    reason = "Ported verbatim from Scoria (MIT, (c) 2026 ragtux); the parser is \
              unchanged so future upstream fixes apply cleanly"
)]
pub mod value;

/// The custom-property cascade over `:root`, `body` and the theme classes.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::suboptimal_flops,
    reason = "Ported verbatim from Scoria (MIT, (c) 2026 ragtux); the scanner is \
              unchanged so future upstream fixes apply cleanly"
)]
pub mod css;

/// The token registry, keyed by Obsidian's CSS custom properties.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::suboptimal_flops,
    reason = "Ported verbatim from Scoria (MIT, (c) 2026 ragtux); the registry is \
              unchanged so future upstream fixes apply cleanly"
)]
pub mod registry;

/// Obsidian's default declarations, generated from a probe of the app.
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::nursery,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::suboptimal_flops,
    reason = "Generated table ported verbatim from Scoria (MIT, (c) 2026 ragtux)"
)]
pub mod defaults;

/// Resolved color palette used by every painit view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Window and editor background (`--background-primary`).
    pub background: Hsla,
    /// Primary text (`--text-normal`).
    pub foreground: Hsla,
    /// Secondary and disabled text (`--text-muted`).
    pub muted: Hsla,
    /// De-emphasised chrome and counts (`--text-faint`).
    pub faint: Hsla,
    /// Interactive accent (`--interactive-accent`).
    pub accent: Hsla,
    /// Accent under the pointer (`--interactive-accent-hover`).
    pub accent_hover: Hsla,
    /// Sidebar and toolbar background (`--background-secondary`).
    pub panel: Hsla,
    /// Inset surface for code and metadata (`--background-primary-alt`).
    pub panel_alt: Hsla,
    /// Divider and outline colour (`--background-modifier-border`).
    pub border: Hsla,
    /// Divider between tabs and panes (`--tab-divider-color`).
    pub divider: Hsla,
    /// Strong outline for keyboard focus (`--background-modifier-border-focus`).
    pub border_focus: Hsla,
    /// Text selection wash (`--text-selection`).
    pub selection: Hsla,
    /// Selected navigation row (`--nav-item-background-selected`).
    pub selected: Hsla,
    /// Hover wash shared by rows, tabs, and icon buttons.
    pub hover: Hsla,
    /// Heading text (`--h1-color` inherits the primary text).
    pub heading: Hsla,
    /// Inline code and code-block text (`--code-normal`).
    pub code: Hsla,
    /// Inline code and code-block background (`--code-background`).
    pub code_background: Hsla,
    /// Link, tag, and highlighted text (`--text-accent`).
    pub link: Hsla,
    /// Error and conflict colour (`--color-red`).
    pub danger: Hsla,
    /// Success and save confirmation colour (`--color-green`).
    pub success: Hsla,
    /// Warning colour (`--color-orange`).
    pub warning: Hsla,
    /// Informational colour (`--color-blue`).
    pub info: Hsla,
}

impl Theme {
    /// Builds a theme from declarative tokens, falling back to the defaults for
    /// missing or malformed colors.
    #[must_use]
    pub fn from_definition(definition: &ThemeDefinition) -> Self {
        let default = Self::default();
        Self {
            background: token(definition, "background", default.background),
            foreground: token(definition, "foreground", default.foreground),
            muted: token(definition, "muted", default.muted),
            faint: token(definition, "faint", default.faint),
            accent: token(definition, "accent", default.accent),
            accent_hover: token(definition, "accent-hover", default.accent_hover),
            panel: token(definition, "panel", default.panel),
            panel_alt: token(definition, "panel-alt", default.panel_alt),
            border: token(definition, "border", default.border),
            divider: token(definition, "divider", default.divider),
            border_focus: token(definition, "border-focus", default.border_focus),
            selection: token(definition, "selection", default.selection),
            selected: token(definition, "selected", default.selected),
            hover: token(definition, "hover", default.hover),
            heading: token(definition, "heading", default.heading),
            code: token(definition, "code", default.code),
            code_background: token(definition, "code-background", default.code_background),
            link: token(definition, "link", default.link),
            danger: token(definition, "danger", default.danger),
            success: token(definition, "success", default.success),
            warning: token(definition, "warning", default.warning),
            info: token(definition, "info", default.info),
        }
    }
}

/// The brand accent, `(h, s%, l%)`: painit's orange, `#fe5711`.
const ACCENT: (f32, f32, f32) = (17.7, 99.2, 53.1);

/// Obsidian's own declarations, parsed once, with the brand accent declared
/// after them on `body` exactly as a theme's own accent channels would be.
fn base_cascade() -> &'static Cascade {
    static CASCADE: OnceLock<Cascade> = OnceLock::new();
    CASCADE.get_or_init(|| {
        let mut cascade = Cascade::new();
        for (selector, name, value) in defaults::DEFAULTS {
            cascade.declare(selector, name, value);
        }
        let (h, s, l) = ACCENT;
        cascade.declare("body", "--accent-h", &format!("{h}"));
        cascade.declare("body", "--accent-s", &format!("{s}%"));
        cascade.declare("body", "--accent-l", &format!("{l}%"));
        // The logo's obsidian surfaces replace Obsidian's neutral greys.
        for (name, value) in [
            ("--color-base-00", "#23070c"),
            ("--color-base-10", "#2b090f"),
            ("--color-base-20", "#390b13"),
            ("--color-base-30", "#4a171f"),
            ("--color-base-35", "#5a1d27"),
            ("--color-base-40", "#7a2a36"),
        ] {
            cascade.declare(".theme-dark", name, value);
        }
        cascade
    })
}

/// The default dark tokens, resolved once.
fn base_tokens() -> Option<&'static Tokens> {
    static DARK: OnceLock<Option<Tokens>> = OnceLock::new();
    DARK.get_or_init(|| {
        let resolved = base_cascade().table(true).resolve_all();
        Tokens::from_resolved(&resolved, None).ok()
    })
    .as_ref()
}

/// Reads one colour token, keeping `fallback` when the token is absent or
/// malformed.
fn token(definition: &ThemeDefinition, key: &str, fallback: Hsla) -> Hsla {
    definition
        .color(key)
        .and_then(parse_color)
        .unwrap_or(fallback)
}

impl Default for Theme {
    fn default() -> Self {
        base_tokens().map_or_else(Self::fallback, Self::from_tokens)
    }
}

impl Theme {
    /// The registry's default dark tokens as the view palette.
    fn from_tokens(tokens: &Tokens) -> Self {
        Self {
            background: tokens.background_primary,
            foreground: tokens.text_normal,
            muted: tokens.text_muted,
            faint: tokens.text_faint,
            accent: tokens.interactive_accent,
            accent_hover: tokens.interactive_accent_hover,
            panel: tokens.background_secondary,
            panel_alt: tokens.background_primary_alt,
            border: tokens.background_modifier_border,
            divider: tokens.tab_divider_color,
            border_focus: tokens.background_modifier_border_focus,
            selection: tokens.text_selection,
            selected: tokens.nav_item_background_selected,
            hover: tokens.background_modifier_hover,
            heading: tokens.text_normal,
            code: tokens.code_normal,
            code_background: tokens.code_background,
            link: tokens.text_accent,
            danger: tokens.color_red,
            success: tokens.color_green,
            warning: tokens.color_orange,
            info: tokens.color_blue,
        }
    }

    /// The literal palette used only if the generated defaults ever fail to
    /// resolve, so the shell still paints.
    fn fallback() -> Self {
        Self {
            // painit's obsidian surfaces and accent.
            background: rgb(0x23_07_0c).into(),
            foreground: rgb(0xda_da_da).into(),
            muted: rgb(0xb3_b3_b3).into(),
            faint: rgb(0x66_66_66).into(),
            accent: rgb(0xfe_57_11).into(),
            accent_hover: rgb(0xf3_42_0e).into(),
            panel: rgb(0x39_0b_13).into(),
            panel_alt: rgb(0x2b_09_0f).into(),
            border: rgb(0x4a_17_1f).into(),
            divider: rgb(0x5a_1d_27).into(),
            border_focus: rgb(0x7a_2a_36).into(),
            selection: rgba(0xfe_57_11_54).into(),
            selected: rgba(0xfe_57_11_26).into(),
            // --background-modifier-hover: a 6.7 percent white wash.
            hover: hsla(0., 0., 1., 0.067),
            // --h1-color is `inherit` in Obsidian; headings share body text.
            heading: rgb(0xda_da_da).into(),
            // --code-normal is --text-normal, on --code-background.
            code: rgb(0xda_da_da).into(),
            code_background: rgb(0x2b_09_0f).into(),
            // --text-accent on the dark theme is --color-accent-1.
            link: rgb(0xf3_42_0e).into(),
            // --color-red / --color-green / --color-orange / --color-blue.
            danger: rgb(0xfb_46_4c).into(),
            success: rgb(0x44_cf_6e).into(),
            warning: rgb(0xe9_97_3f).into(),
            info: rgb(0x02_7a_ff).into(),
        }
    }
}

/// Obsidian's interface sizes: the small UI text of tabs, rows and headers,
/// the smaller text of the status bar, and the body text of a note.
pub const FONT_UI_SMALLER: f32 = 12.;
/// The 13 px text of tabs, file-tree rows, and pane headers.
pub const FONT_UI_SMALL: f32 = 13.;
/// The 15 px text of buttons and prominent UI labels.
pub const FONT_UI_MEDIUM: f32 = 15.;
/// The 16 px body text of a note (`--font-text-size`).
pub const FONT_TEXT: f32 = 16.;

/// The height of the toolbar, tab strip, and sidebar headers.
pub const HEADER_HEIGHT: f32 = 40.;
/// The height of one tab, before its strip padding.
pub const TAB_HEIGHT: f32 = 34.;
/// The radius of a tab's top corners and its feet.
pub const TAB_CURVE: f32 = 10.;
/// The width of a sidebar.
pub const SIDEBAR_WIDTH: f32 = 300.;
/// The width of a ribbon button, and therefore of the window controls.
pub const RIBBON_WIDTH: f32 = 44.;
/// The size of a standard icon box.
pub const ICON_SIZE: f32 = 16.;
/// The height of a navigation or file-tree row.
pub const ROW_HEIGHT: f32 = 25.;
/// The 2 px gap below a navigation or file-tree row.
pub const ROW_GAP: f32 = 2.;
/// The left indent added per level of tree depth.
pub const TREE_INDENT: f32 = 17.;
/// The radius of a small control, such as a tab's inner box.
pub const RADIUS_S: f32 = 4.;
/// The radius of a navigation row.
pub const RADIUS_M: f32 = 8.;
/// The normal multiplier for body line height (`--line-height-normal`).
pub const LINE_HEIGHT_NORMAL: f32 = 1.5;

/// Heading sizes, weights, and line heights from Obsidian's `--h1-*` through
/// `--h6-*`, as a multiplier of [`FONT_TEXT`], a font weight, and a line
/// height multiplier.
pub const HEADINGS: [(f32, f32, f32); 6] = [
    (1.618, 700., 1.2),
    (1.462, 680., 1.2),
    (1.318, 660., 1.3),
    (1.188, 640., 1.4),
    (1.076, 620., 1.5),
    (1.0, 600., 1.5),
];

/// Resolves a heading level (1 through 6) to its size, weight, and line
/// height. Levels outside the range use the nearest heading.
#[must_use]
pub fn heading_style(level: u8) -> (f32, FontWeight, f32) {
    heading_style_scaled(level, 1.0)
}

/// Resolves a heading level at a scale relative to [`FONT_TEXT`].
///
/// `scale` is `1.0` for the default body size and grows or shrinks with a
/// vault's configured `appearance.json` base font size.
#[must_use]
pub fn heading_style_scaled(level: u8, scale: f32) -> (f32, FontWeight, f32) {
    let index = usize::from(level.clamp(1, 6)) - 1;
    let (ratio, weight, line_height) = HEADINGS.get(index).copied().unwrap_or((1.0, 600.0, 1.5));
    (FONT_TEXT * ratio * scale, FontWeight(weight), line_height)
}

/// Parses `#RRGGBB` and `#RRGGBBAA` color tokens.
#[must_use]
pub fn parse_color(value: &str) -> Option<Hsla> {
    let hex = value.trim().trim_start_matches('#');
    let value = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(rgb(value).into()),
        8 => Some(rgba(value).into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Theme, heading_style, parse_color};
    use crate::backend::ThemeDefinition;
    use gpui::FontWeight;

    #[test]
    fn valid_hex_colors_parse() {
        assert!(parse_color("#1e1e2e").is_some());
        assert!(parse_color("cdd6f4").is_some());
        assert!(parse_color("#89b4fa80").is_some());
        assert!(parse_color("#xyzxyz").is_none());
        assert!(parse_color("#12345").is_none());
    }

    #[test]
    fn declarative_theme_overrides_tokens() {
        let mut definition = ThemeDefinition::default();
        definition
            .colors
            .insert("background".to_owned(), "#000000".to_owned());
        let theme = Theme::from_definition(&definition);
        assert_eq!(
            theme.background,
            parse_color("#000000").unwrap_or(theme.background)
        );
    }

    #[test]
    fn defaults_are_the_painit_palette() {
        let theme = Theme::default();
        assert_eq!(
            theme.background,
            parse_color("#23070c").unwrap_or(theme.background)
        );
        assert_eq!(theme.panel, parse_color("#390b13").unwrap_or(theme.panel));
        assert!(theme.accent.h.mul_add(360., -17.7).abs() < 1.0);
        assert!(theme.accent.s > 0.98);
        assert_eq!(
            theme.foreground,
            parse_color("#dadada").unwrap_or(theme.foreground)
        );
    }

    #[test]
    fn heading_levels_clamp_to_the_table() {
        assert_eq!(heading_style(0), heading_style(1));
        assert_eq!(heading_style(7), heading_style(6));
        let (size, weight, line_height) = heading_style(1);
        assert_eq!(size, super::FONT_TEXT * 1.618);
        assert_eq!(weight, FontWeight::BOLD);
        assert!((line_height - 1.2).abs() < f32::EPSILON);
    }
}
