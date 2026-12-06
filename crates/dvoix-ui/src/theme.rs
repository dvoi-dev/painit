//! Theme tokens translated into GPUI colors.

use gpui::{Hsla, rgb, rgba};

use crate::backend::ThemeDefinition;

/// Resolved color palette used by every dvoix view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Window background.
    pub background: Hsla,
    /// Primary text.
    pub foreground: Hsla,
    /// Secondary and disabled text.
    pub muted: Hsla,
    /// Interactive accent.
    pub accent: Hsla,
    /// Sidebar and toolbar background.
    pub panel: Hsla,
    /// Divider and outline color.
    pub border: Hsla,
    /// Selection highlight.
    pub selection: Hsla,
    /// Heading text.
    pub heading: Hsla,
    /// Inline code and code-block text.
    pub code: Hsla,
    /// Error and conflict color.
    pub danger: Hsla,
    /// Success and save confirmation color.
    pub success: Hsla,
}

impl Theme {
    /// Builds a theme from declarative tokens, falling back to the defaults for
    /// missing or malformed colors.
    #[must_use]
    pub fn from_definition(definition: &ThemeDefinition) -> Self {
        let default = Self::default();
        Self {
            background: definition
                .color("background")
                .and_then(parse_color)
                .unwrap_or(default.background),
            foreground: definition
                .color("foreground")
                .and_then(parse_color)
                .unwrap_or(default.foreground),
            muted: definition
                .color("muted")
                .and_then(parse_color)
                .unwrap_or(default.muted),
            accent: definition
                .color("accent")
                .and_then(parse_color)
                .unwrap_or(default.accent),
            panel: definition
                .color("panel")
                .and_then(parse_color)
                .unwrap_or(default.panel),
            border: definition
                .color("border")
                .and_then(parse_color)
                .unwrap_or(default.border),
            selection: definition
                .color("selection")
                .and_then(parse_color)
                .unwrap_or(default.selection),
            heading: definition
                .color("heading")
                .and_then(parse_color)
                .unwrap_or(default.heading),
            code: definition
                .color("code")
                .and_then(parse_color)
                .unwrap_or(default.code),
            danger: definition
                .color("danger")
                .and_then(parse_color)
                .unwrap_or(default.danger),
            success: definition
                .color("success")
                .and_then(parse_color)
                .unwrap_or(default.success),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        let definition = ThemeDefinition::default();
        Self {
            background: definition
                .color("background")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x1e_1e_2e).into()),
            foreground: definition
                .color("foreground")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0xcd_d6_f4).into()),
            muted: definition
                .color("muted")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x6c_70_86).into()),
            accent: definition
                .color("accent")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x89_b4_fa).into()),
            panel: definition
                .color("panel")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x18_18_25).into()),
            border: definition
                .color("border")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x31_32_44).into()),
            selection: definition
                .color("selection")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0x45_47_5a).into()),
            heading: definition
                .color("heading")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0xcb_a6_f7).into()),
            code: definition
                .color("code")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0xa6_e3_a1).into()),
            danger: definition
                .color("danger")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0xf3_8b_a8).into()),
            success: definition
                .color("success")
                .and_then(parse_color)
                .unwrap_or_else(|| rgb(0xa6_e3_a1).into()),
        }
    }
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
    use super::{Theme, parse_color};
    use crate::backend::ThemeDefinition;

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
}
