//! Theme tokens for the painit shell.
//!
//! The palette, typography, and spacing are ported from Scoria's Obsidian
//! theme (`crates/scoria/src/theme`), which is distributed under the MIT
//! License, Copyright (c) 2026 ragtux:
//! <https://github.com/ragtux/scoria>.
//!
//! Values follow Obsidian 1.14's default dark theme as resolved by Scoria's
//! token registry, with the painit monochrome dark palette on top: neutral
//! charcoal surfaces (`#141414` / `#1B1B1B` / `#202020`), a neutral light
//! accent (`#E0E0E0`, hover `#FFFFFF`), the shared hover wash
//! `rgba(255, 255, 255, 0.08)`, and the shell metrics (40 px headers, 34 px
//! tabs, 25 px tree rows, 13 px UI text). Semantic status colours remain
//! tinted so errors, warnings, diffs, and callouts stay distinguishable. A
//! declarative theme may still override any colour token by name; missing or
//! malformed tokens fall back to the values below.

use std::sync::OnceLock;

use gpui::{FontWeight, Hsla, Rgba, rgb, rgba};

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
    /// Window and editor background (`--background-primary`, `surface`).
    pub background: Hsla,
    /// Lowest recessed surface for code blocks and deep insets (`surface-container-lowest`).
    pub surface_lowest: Hsla,
    /// Elevated container surface for cards and popovers (`surface-container-high`).
    pub surface_high: Hsla,
    /// Highest container surface for active menus and modals (`surface-container-highest`).
    pub surface_highest: Hsla,
    /// Primary text (`--text-normal`, `on-surface`).
    pub foreground: Hsla,
    /// Secondary and disabled text (`--text-muted`, `on-surface-variant`).
    pub muted: Hsla,
    /// De-emphasised chrome and counts (`--text-faint`, `outline`).
    pub faint: Hsla,
    /// Subtle structural outline for borders and controls (`outline`).
    pub outline: Hsla,
    /// Primary accent foreground and link colour (`primary`).
    pub primary: Hsla,
    /// Text and icons rendered on top of [`Theme::primary`] (`on-primary`).
    pub on_primary: Hsla,
    /// Filled primary container surface (`primary-container`).
    pub primary_container: Hsla,
    /// Text and icons rendered on top of [`Theme::primary_container`] (`on-primary-container`).
    pub on_primary_container: Hsla,
    /// Secondary accent foreground colour (`secondary`).
    pub secondary: Hsla,
    /// Secondary container surface for active navigation pills (`secondary-container`).
    pub secondary_container: Hsla,
    /// Interactive accent (`--interactive-accent`).
    pub accent: Hsla,
    /// Accent under the pointer (`--interactive-accent-hover`).
    pub accent_hover: Hsla,
    /// Sidebar and toolbar background (`--background-secondary`, `surface-container-low`).
    pub panel: Hsla,
    /// Inset surface for panels and metadata (`--background-primary-alt`, `surface-container`).
    pub panel_alt: Hsla,
    /// Divider and outline colour (`--background-modifier-border`, `outline-variant`).
    pub border: Hsla,
    /// Divider between tabs and panes (`--tab-divider-color`, `outline-variant`).
    pub divider: Hsla,
    /// Strong outline for keyboard focus (`--background-modifier-border-focus`, `outline`).
    pub border_focus: Hsla,
    /// Text selection wash (`--text-selection`).
    pub selection: Hsla,
    /// Selected navigation row (`--nav-item-background-selected`).
    pub selected: Hsla,
    /// Hover wash shared by rows, tabs, and icon buttons (`--background-modifier-hover`).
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
    /// Text and icons rendered on top of [`Theme::danger`] (`on-error`).
    pub on_danger: Hsla,
    /// Success and save confirmation colour (`--color-green`).
    pub success: Hsla,
    /// Warning colour (`--color-orange`).
    pub warning: Hsla,
    /// Informational colour (`--color-blue`).
    pub info: Hsla,
}

impl Theme {
    /// Builds a theme from vault CSS sheets and declarative tokens, falling
    /// back to the defaults for missing or malformed colors.
    ///
    /// CSS sheets are read into the same cascade as painit's defaults, so
    /// Obsidian custom properties like `--color-base-00` propagate through
    /// `var()` chains before the named tokens are applied on top.
    #[must_use]
    pub fn from_definition(definition: &ThemeDefinition) -> Self {
        let default = if definition.sheets.is_empty() {
            Self::default()
        } else {
            Self::from_sheets(&definition.sheets)
        };
        Self {
            background: token(definition, "background", default.background),
            surface_lowest: token(definition, "surface-lowest", default.surface_lowest),
            surface_high: token(definition, "surface-high", default.surface_high),
            surface_highest: token(definition, "surface-highest", default.surface_highest),
            foreground: token(definition, "foreground", default.foreground),
            muted: token(definition, "muted", default.muted),
            faint: token(definition, "faint", default.faint),
            outline: token(definition, "outline", default.outline),
            primary: token(definition, "primary", default.primary),
            on_primary: token(definition, "on-primary", default.on_primary),
            primary_container: token(definition, "primary-container", default.primary_container),
            on_primary_container: token(
                definition,
                "on-primary-container",
                default.on_primary_container,
            ),
            secondary: token(definition, "secondary", default.secondary),
            secondary_container: token(
                definition,
                "secondary-container",
                default.secondary_container,
            ),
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
            on_danger: token(definition, "on-danger", default.on_danger),
            success: token(definition, "success", default.success),
            warning: token(definition, "warning", default.warning),
            info: token(definition, "info", default.info),
        }
    }

    /// Resolves the default dark cascade with `sheets` appended in order.
    fn from_sheets(sheets: &[String]) -> Self {
        let mut cascade = base_cascade().clone();
        let mut sheet_cascade = Cascade::new();
        for sheet in sheets {
            cascade.add_css(sheet);
            sheet_cascade.add_css(sheet);
        }
        let resolved = cascade.table(true).resolve_all();
        let sheet_on_accent = sheet_cascade.declares("--text-on-accent");
        Tokens::from_resolved(&resolved, base_tokens()).map_or_else(
            |_| Self::fallback(),
            |tokens| Self::from_tokens_with(&tokens, sheet_on_accent),
        )
    }
}

/// Named color tokens for the high-contrast accessibility palette.
pub(crate) fn high_contrast_colors() -> [(&'static str, &'static str); 33] {
    [
        ("background", "#000000"),
        ("surface-lowest", "#000000"),
        ("surface-high", "#111111"),
        ("surface-highest", "#222222"),
        ("foreground", "#FFFFFF"),
        ("muted", "#E6E6E6"),
        ("faint", "#CCCCCC"),
        ("outline", "#FFFFFF"),
        ("primary", "#FFFFFF"),
        ("on-primary", "#000000"),
        ("primary-container", "#333333"),
        ("on-primary-container", "#FFFFFF"),
        ("secondary", "#FFFFFF"),
        ("secondary-container", "#333333"),
        ("accent", "#FFFF00"),
        ("accent-hover", "#FFFFFF"),
        ("panel", "#0A0A0A"),
        ("panel-alt", "#151515"),
        ("border", "#FFFFFF"),
        ("divider", "#FFFFFF"),
        ("border-focus", "#FFFF00"),
        ("selection", "#6666FF"),
        ("selected", "#333333"),
        ("hover", "#333333"),
        ("heading", "#FFFFFF"),
        ("code", "#FFFFFF"),
        ("code-background", "#000000"),
        ("link", "#66CCFF"),
        ("danger", "#FF8080"),
        ("on-danger", "#000000"),
        ("success", "#80FF80"),
        ("warning", "#FFFF66"),
        ("info", "#80CCFF"),
    ]
}

/// The default neutral accent, `(h, s%, l%)`: monochrome `#E0E0E0`.
const ACCENT: (f32, f32, f32) = (0.0, 0.0, 87.843_14);

/// Obsidian's own declarations, parsed once, with the monochrome dark
/// palette declared on `.theme-dark` after them.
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
        // Monochrome tonal surfaces, text, outlines, and accents.
        for (name, value) in [
            ("--color-base-00", "#141414"),
            ("--color-base-05", "#0F0F0F"),
            ("--color-base-10", "#202020"),
            ("--color-base-20", "#1B1B1B"),
            ("--color-base-25", "#262626"),
            ("--color-base-30", "#303030"),
            ("--color-base-35", "#404040"),
            ("--color-base-40", "#8C8C8C"),
            ("--color-base-50", "#8C8C8C"),
            ("--color-base-70", "#B0B0B0"),
            ("--color-base-100", "#E6E6E6"),
            ("--background-modifier-border", "#404040"),
            ("--tab-divider-color", "#404040"),
            ("--background-modifier-border-focus", "#8C8C8C"),
            ("--code-background", "#0F0F0F"),
            ("--text-selection", "rgba(255, 255, 255, 0.2)"),
            ("--nav-item-background-selected", "#363636"),
            ("--background-modifier-hover", "rgba(255, 255, 255, 0.08)"),
            ("--color-red", "#FFB4AB"),
            ("--color-green", "#7DD99A"),
            ("--color-orange", "#FFB86C"),
            ("--color-blue", "#8CC2FF"),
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

/// Turns a fully desaturated colour's hue to zero so plain greys compare
/// equal however they were spelled.
fn neutral_hue(color: Hsla) -> Hsla {
    if color.s <= f32::EPSILON {
        Hsla { h: 0.0, ..color }
    } else {
        color
    }
}

/// Picks the ink that stays readable on `accent`: near-black on light
/// accents and white on dark ones.
fn contrasting_ink(accent: Hsla) -> Hsla {
    if relative_luminance(accent) > 0.179 {
        rgb(0x11_11_11).into()
    } else {
        rgb(0xff_ff_ff).into()
    }
}

impl Default for Theme {
    fn default() -> Self {
        base_tokens().map_or_else(Self::fallback, Self::from_tokens)
    }
}

impl Theme {
    /// The registry's default dark tokens as the view palette.
    fn from_tokens(tokens: &Tokens) -> Self {
        Self::from_tokens_with(tokens, false)
    }

    /// The registry tokens as the view palette. `sheet_on_accent` is true
    /// when a CSS sheet declared `--text-on-accent`, which then wins over
    /// the ink chosen from the accent's luminance.
    fn from_tokens_with(tokens: &Tokens, sheet_on_accent: bool) -> Self {
        Self {
            background: tokens.background_primary,
            surface_lowest: tokens.color_base_05,
            surface_high: tokens.color_base_25,
            surface_highest: tokens.color_base_30,
            foreground: tokens.text_normal,
            muted: tokens.text_muted,
            faint: tokens.text_faint,
            outline: tokens.background_modifier_border_focus,
            primary: neutral_hue(tokens.text_accent),
            on_primary: if sheet_on_accent {
                tokens.text_on_accent
            } else {
                contrasting_ink(tokens.interactive_accent)
            },
            primary_container: rgb(0x40_40_40).into(),
            on_primary_container: rgb(0xf5_f5_f5).into(),
            secondary: neutral_hue(tokens.text_accent),
            secondary_container: tokens.nav_item_background_selected,
            accent: neutral_hue(tokens.interactive_accent),
            accent_hover: neutral_hue(tokens.interactive_accent_hover),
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
            link: neutral_hue(tokens.text_accent),
            danger: tokens.color_red,
            on_danger: rgb(0x69_00_05).into(),
            success: tokens.color_green,
            warning: tokens.color_orange,
            info: tokens.color_blue,
        }
    }

    /// The literal palette used only if the generated defaults ever fail to
    /// resolve, so the shell still paints.
    fn fallback() -> Self {
        Self {
            background: rgb(0x14_14_14).into(),
            surface_lowest: rgb(0x0f_0f_0f).into(),
            surface_high: rgb(0x26_26_26).into(),
            surface_highest: rgb(0x30_30_30).into(),
            foreground: rgb(0xe6_e6_e6).into(),
            muted: rgb(0xb0_b0_b0).into(),
            faint: rgb(0x8c_8c_8c).into(),
            outline: rgb(0x8c_8c_8c).into(),
            primary: rgb(0xff_ff_ff).into(),
            on_primary: rgb(0x11_11_11).into(),
            primary_container: rgb(0x40_40_40).into(),
            on_primary_container: rgb(0xf5_f5_f5).into(),
            secondary: rgb(0xff_ff_ff).into(),
            secondary_container: rgb(0x36_36_36).into(),
            accent: rgb(0xe0_e0_e0).into(),
            accent_hover: rgb(0xff_ff_ff).into(),
            panel: rgb(0x1b_1b_1b).into(),
            panel_alt: rgb(0x20_20_20).into(),
            border: rgb(0x40_40_40).into(),
            divider: rgb(0x40_40_40).into(),
            border_focus: rgb(0x8c_8c_8c).into(),
            selection: Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 0.2,
            }
            .into(),
            selected: rgb(0x36_36_36).into(),
            hover: Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 0.08,
            }
            .into(),
            heading: rgb(0xe6_e6_e6).into(),
            code: rgb(0xe6_e6_e6).into(),
            code_background: rgb(0x0f_0f_0f).into(),
            link: rgb(0xff_ff_ff).into(),
            danger: rgb(0xff_b4_ab).into(),
            on_danger: rgb(0x69_00_05).into(),
            success: rgb(0x7d_d9_9a).into(),
            warning: rgb(0xff_b8_6c).into(),
            info: rgb(0x8c_c2_ff).into(),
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
/// The height of the second header row: the explorer strip and the pane
/// header, which share it so their bottom dividers form one line.
pub const SUBHEADER_HEIGHT: f32 = 30.;
/// The height of one tab, before its strip padding.
pub const TAB_HEIGHT: f32 = 34.;
/// Narrowest a tab shrinks to when the strip is crowded.
pub const TAB_MIN_WIDTH: f32 = 56.;
/// Widest a tab grows before its title truncates.
pub const TAB_MAX_WIDTH: f32 = 220.;
/// The radius of a tab's top corners and its feet.
pub const TAB_CURVE: f32 = 10.;
/// The width of a sidebar.
pub const SIDEBAR_WIDTH: f32 = 300.;
/// The width of a ribbon button, and therefore of the window controls.
pub const RIBBON_WIDTH: f32 = 44.;
/// The width of the left navigation rail.
pub const RAIL_WIDTH: f32 = 44.;
/// The maximum readable line width for note content.
pub const CONTENT_MAX_WIDTH: f32 = 820.;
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
/// The radius of a large container, card, or modal.
pub const RADIUS_L: f32 = 12.;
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

/// Normalizes `#RGB`, `RGB`, `#RRGGBB`, or `RRGGBB` to uppercase `#RRGGBB`.
#[must_use]
pub fn normalize_hex_color(value: &str) -> Option<String> {
    let hex = value.trim().trim_start_matches('#');
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let mut out = String::with_capacity(7);
            out.push('#');
            for byte in hex.bytes() {
                let ch = char::from(byte.to_ascii_uppercase());
                out.push(ch);
                out.push(ch);
            }
            Some(out)
        }
        6 => Some(format!("#{}", hex.to_ascii_uppercase())),
        _ => None,
    }
}

/// Computes derived theme colour token overrides for a custom accent hex color.
///
/// Picks high-contrast foreground ink (`#111111` or `#FFFFFF`) automatically
/// using relative luminance and lifts very dark accents slightly for link and
/// label readability on dark surfaces.
#[must_use]
pub fn accent_overrides(value: &str) -> Option<Vec<(&'static str, String)>> {
    let normalized = normalize_hex_color(value)?;
    let accent = parse_color(&normalized)?;
    let luminance = relative_luminance(accent);
    let on_primary = if luminance > 0.179 {
        "#111111".to_owned()
    } else {
        "#FFFFFF".to_owned()
    };
    let hover = Hsla {
        l: if accent.l < 0.85 {
            (accent.l + 0.08).clamp(0.0, 1.0)
        } else {
            (accent.l - 0.12).clamp(0.0, 1.0)
        },
        ..accent
    };
    let link_color = if luminance >= 0.16 {
        accent
    } else {
        Hsla {
            l: accent.l.max(0.68).clamp(0.0, 1.0),
            ..accent
        }
    };
    let link_hex = format_rgb_hex(link_color);
    Some(vec![
        ("accent", normalized),
        ("accent-hover", format_rgb_hex(hover)),
        ("on-primary", on_primary),
        ("primary", link_hex.clone()),
        ("secondary", link_hex.clone()),
        ("link", link_hex),
        ("selection", format_rgba_hex(accent, 0x3d)),
    ])
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    let r = srgb_to_linear(rgba.r);
    let g = srgb_to_linear(rgba.g);
    let b = srgb_to_linear(rgba.b);
    0.0722_f32.mul_add(b, 0.7152_f32.mul_add(g, 0.2126 * r))
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channel is clamped to 0.0..=1.0 and scaled to 0.0..=255.0 before conversion"
)]
fn channel_u8(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn format_rgb_hex(color: Hsla) -> String {
    let rgba = Rgba::from(color);
    format!(
        "#{:02X}{:02X}{:02X}",
        channel_u8(rgba.r),
        channel_u8(rgba.g),
        channel_u8(rgba.b)
    )
}

fn format_rgba_hex(color: Hsla, alpha: u8) -> String {
    let rgba = Rgba::from(color);
    format!(
        "#{:02X}{:02X}{:02X}{alpha:02X}",
        channel_u8(rgba.r),
        channel_u8(rgba.g),
        channel_u8(rgba.b)
    )
}

#[cfg(test)]
mod tests {
    use super::{CONTENT_MAX_WIDTH, RADIUS_L, RAIL_WIDTH, Theme, heading_style, parse_color};
    use crate::backend::ThemeDefinition;
    use gpui::{FontWeight, Hsla, Rgba};

    fn hex(value: &str) -> Hsla {
        parse_color(value).expect("valid hex literal in test")
    }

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
        for (key, value) in [
            ("background", "#000000"),
            ("surface-lowest", "#111111"),
            ("surface-high", "#222222"),
            ("surface-highest", "#333333"),
            ("outline", "#444444"),
            ("primary", "#555555"),
            ("on-primary", "#666666"),
            ("primary-container", "#777777"),
            ("on-primary-container", "#888888"),
            ("secondary", "#999999"),
            ("secondary-container", "#aaaaaa"),
            ("on-danger", "#bbbbbb"),
        ] {
            definition.colors.insert(key.to_owned(), value.to_owned());
        }
        let theme = Theme::from_definition(&definition);
        assert_eq!(theme.background, hex("#000000"));
        assert_eq!(theme.surface_lowest, hex("#111111"));
        assert_eq!(theme.surface_high, hex("#222222"));
        assert_eq!(theme.surface_highest, hex("#333333"));
        assert_eq!(theme.outline, hex("#444444"));
        assert_eq!(theme.primary, hex("#555555"));
        assert_eq!(theme.on_primary, hex("#666666"));
        assert_eq!(theme.primary_container, hex("#777777"));
        assert_eq!(theme.on_primary_container, hex("#888888"));
        assert_eq!(theme.secondary, hex("#999999"));
        assert_eq!(theme.secondary_container, hex("#aaaaaa"));
        assert_eq!(theme.on_danger, hex("#bbbbbb"));
    }

    #[test]
    fn css_sheets_override_obsidian_tokens() {
        let definition = ThemeDefinition::cascading(
            "Nord".to_owned(),
            vec![
                ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }"
                    .to_owned(),
                ".theme-dark { --color-base-100: #eceff4; }".to_owned(),
            ],
        );
        let theme = Theme::from_definition(&definition);
        assert_eq!(theme.background, hex("#2E3440"));
        assert_eq!(theme.accent, hex("#88C0D0"));
        assert_eq!(theme.foreground, hex("#ECEFF4"));
        // A token no sheet mentioned keeps the monochrome default.
        assert_eq!(theme.danger, hex("#FFB4AB"));
    }

    #[test]
    fn accent_channels_and_color_accent_reach_the_shell() {
        let definition = ThemeDefinition::cascading(
            "Blue".to_owned(),
            vec![".theme-dark { --accent-h: 210; --accent-s: 80%; --accent-l: 60%; }".to_owned()],
        );
        let theme = Theme::from_definition(&definition);
        let expected_hue = 210.0_f32 / 360.0;
        assert!((theme.accent.h - expected_hue).abs() < 1e-5);
        assert!((theme.accent.s - 0.8).abs() < 1e-5);
        assert!((theme.accent.l - 0.6).abs() < 1e-5);
        assert_ne!(theme.accent_hover, theme.accent);
        assert!((theme.accent_hover.h - 207.0_f32 / 360.0).abs() < 1e-5);
        assert_eq!(theme.link, theme.accent_hover);
        assert_ne!(theme.accent, hex("#E0E0E0"));

        let definition = ThemeDefinition::cascading(
            "Purple".to_owned(),
            vec![".theme-dark { --color-accent: #483699; }".to_owned()],
        );
        let theme = Theme::from_definition(&definition);
        assert_eq!(theme.accent, hex("#483699"));
    }

    #[test]
    fn css_on_accent_text_colour_wins_over_luminance() {
        let declared = ThemeDefinition::cascading(
            "Purple".to_owned(),
            vec![
                ".theme-dark { --interactive-accent: #483699; --text-on-accent: #ffffff; }"
                    .to_owned(),
            ],
        );
        let theme = Theme::from_definition(&declared);
        assert_eq!(theme.accent, hex("#483699"));
        assert_eq!(theme.on_primary, hex("#FFFFFF"));

        let luminance = ThemeDefinition::cascading(
            "Purple".to_owned(),
            vec![".theme-dark { --interactive-accent: #483699; }".to_owned()],
        );
        let theme = Theme::from_definition(&luminance);
        assert_eq!(theme.on_primary, hex("#FFFFFF"));

        let light = ThemeDefinition::cascading(
            "Light".to_owned(),
            vec![".theme-dark { --interactive-accent: #F0F0F0; }".to_owned()],
        );
        let theme = Theme::from_definition(&light);
        assert_eq!(theme.on_primary, hex("#111111"));
    }

    #[test]
    fn malformed_theme_tokens_keep_the_default_palette() {
        let definition = ThemeDefinition::cascading(
            "Broken".to_owned(),
            vec![".theme-dark { --color-base-00: not-a-colour; }".to_owned()],
        );
        let theme = Theme::from_definition(&definition);
        assert_eq!(theme.background, hex("#141414"));
    }

    #[test]
    fn defaults_are_the_monochrome_palette() {
        let theme = Theme::default();
        let opaque_checks = [
            ("background", theme.background, "#141414"),
            ("surface_lowest", theme.surface_lowest, "#0F0F0F"),
            ("panel", theme.panel, "#1B1B1B"),
            ("panel_alt", theme.panel_alt, "#202020"),
            ("surface_high", theme.surface_high, "#262626"),
            ("surface_highest", theme.surface_highest, "#303030"),
            ("foreground", theme.foreground, "#E6E6E6"),
            ("heading", theme.heading, "#E6E6E6"),
            ("code", theme.code, "#E6E6E6"),
            ("code_background", theme.code_background, "#0F0F0F"),
            ("muted", theme.muted, "#B0B0B0"),
            ("border", theme.border, "#404040"),
            ("divider", theme.divider, "#404040"),
            ("outline", theme.outline, "#8C8C8C"),
            ("faint", theme.faint, "#8C8C8C"),
            ("border_focus", theme.border_focus, "#8C8C8C"),
            ("primary", theme.primary, "#FFFFFF"),
            ("link", theme.link, "#FFFFFF"),
            ("on_primary", theme.on_primary, "#111111"),
            ("primary_container", theme.primary_container, "#404040"),
            (
                "on_primary_container",
                theme.on_primary_container,
                "#F5F5F5",
            ),
            ("secondary", theme.secondary, "#FFFFFF"),
            ("secondary_container", theme.secondary_container, "#363636"),
            ("selected", theme.selected, "#363636"),
            ("accent", theme.accent, "#E0E0E0"),
            ("accent_hover", theme.accent_hover, "#FFFFFF"),
            ("danger", theme.danger, "#FFB4AB"),
            ("on_danger", theme.on_danger, "#690005"),
            ("success", theme.success, "#7DD99A"),
            ("warning", theme.warning, "#FFB86C"),
            ("info", theme.info, "#8CC2FF"),
        ];
        for (name, actual, expected) in opaque_checks {
            assert_eq!(actual, hex(expected), "mismatch for {name}");
        }
        assert_eq!(
            theme.selection,
            Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 0.2,
            }
            .into()
        );
        assert_eq!(
            theme.hover,
            Rgba {
                r: 1.,
                g: 1.,
                b: 1.,
                a: 0.08,
            }
            .into()
        );
    }

    #[test]
    fn fallback_matches_default_theme() {
        assert_eq!(Theme::default(), Theme::fallback());
    }

    #[test]
    fn default_theme_definition_resolves_to_monochrome() {
        let theme = Theme::from_definition(&ThemeDefinition::default());
        assert_eq!(theme.background, hex("#141414"));
        assert_eq!(theme.surface_lowest, hex("#0F0F0F"));
        assert_eq!(theme.panel, hex("#1B1B1B"));
        assert_eq!(theme.panel_alt, hex("#202020"));
        assert_eq!(theme.surface_high, hex("#262626"));
        assert_eq!(theme.surface_highest, hex("#303030"));
        assert_eq!(theme.selection, hex("#FFFFFF33"));
        assert_eq!(theme.hover, hex("#FFFFFF14"));
        assert_eq!(theme.on_danger, hex("#690005"));
    }

    #[test]
    fn layout_constants_are_exported() {
        assert!((RADIUS_L - 12.).abs() < f32::EPSILON);
        assert!((RAIL_WIDTH - 44.).abs() < f32::EPSILON);
        assert!((CONTENT_MAX_WIDTH - 820.).abs() < f32::EPSILON);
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

    #[test]
    fn normalize_hex_color_accepts_rgb_and_rrggbb() {
        assert_eq!(
            super::normalize_hex_color("#abc").as_deref(),
            Some("#AABBCC")
        );
        assert_eq!(
            super::normalize_hex_color(" 3b82f6 ").as_deref(),
            Some("#3B82F6")
        );
        assert_eq!(super::normalize_hex_color("#3B82F680"), None);
        assert_eq!(super::normalize_hex_color("#12345"), None);
        assert_eq!(super::normalize_hex_color("not-a-color"), None);
    }

    #[test]
    fn accent_overrides_pick_contrasting_ink_and_keep_surfaces() {
        let mut definition = ThemeDefinition::default();
        for (key, value) in super::accent_overrides("#e0e0e0").expect("valid light accent") {
            definition.colors.insert(key.to_owned(), value);
        }
        let light = Theme::from_definition(&definition);
        assert_eq!(light.accent, hex("#E0E0E0"));
        assert_eq!(light.on_primary, hex("#111111"));
        assert_eq!(light.background, hex("#141414"));
        assert_eq!(light.panel, hex("#1B1B1B"));

        let mut dark_def = ThemeDefinition::default();
        for (key, value) in super::accent_overrides("#1d4ed8").expect("valid dark accent") {
            dark_def.colors.insert(key.to_owned(), value);
        }
        let dark = Theme::from_definition(&dark_def);
        assert_eq!(dark.accent, hex("#1D4ED8"));
        assert_eq!(dark.on_primary, hex("#FFFFFF"));
        assert!(dark.link.l >= 0.68 - 0.01);
        assert_eq!(dark.selection, hex("#1D4ED83D"));
        assert_ne!(dark.accent_hover, dark.accent);
    }
}
