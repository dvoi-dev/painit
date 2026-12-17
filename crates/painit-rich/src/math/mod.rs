//! TeX math typeset into a drawing list.
//!
//! Adapted from Scoria (MIT, Copyright (c) 2026 ragtux), `crates/scoria-math`.
//! The engine, the font set and the display-list shape are Scoria's; the
//! differences here are the style argument ([`FormulaStyle`] instead of a
//! boolean), a bound on the input length, and the `painit` lint floor.
//!
//! Obsidian hands `$x$` and `$$x$$` to `MathJax`. painit hands them to `RaTeX`,
//! a `KaTeX`-compatible engine in Rust, and gets back glyphs, rules and paths
//! with absolute positions in em units; the app paints that list with GPUI at
//! whatever size the surrounding text has. The fonts are `KaTeX`'s (`fonts()`,
//! SIL OFL), because the engine's metrics are theirs.
//!
//! Typesetting is a pure function of the source and the style, so every result
//! is cached and the views ask for the same formula once per frame without
//! paying for it. A formula that fails to parse is cached too, with its
//! message. Work is bounded: input longer than [`MAX_TEX_LEN`] is rejected
//! instead of typeset, and the cache is cleared at [`CACHE_LIMIT`] entries.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_types::DisplayItem;

pub use crate::RichError as MathError;
pub use ratex_types::PathCommand;

/// Text style (`$x$`) or display style (`$$x$$`).
///
/// Replaces Scoria's `display: bool`: the engineering floor forbids boolean
/// parameters, and a named style reads better at every call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormulaStyle {
    /// A formula set in the line, sized to the surrounding text.
    Inline,
    /// A formula set on its own line, with limits above and below.
    Display,
}

impl FormulaStyle {
    /// The `RaTeX` style this maps to.
    const fn ratex(self) -> ratex_types::MathStyle {
        match self {
            Self::Inline => ratex_types::MathStyle::Text,
            Self::Display => ratex_types::MathStyle::Display,
        }
    }
}

/// A typeset formula. Coordinates are in em: multiply by the font size of the
/// surrounding text to get pixels. The origin is the top left corner of the
/// box; the baseline is at `y = height`.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    /// Width of the box, in em.
    pub width: f64,
    /// Height above the baseline, in em.
    pub height: f64,
    /// Depth below the baseline, in em.
    pub depth: f64,
    /// Drawing instructions in paint order.
    pub items: Vec<Item>,
}

impl Formula {
    /// Height and depth together.
    #[must_use]
    pub const fn total_height(&self) -> f64 {
        self.height + self.depth
    }

    /// Whether the formula has nothing to paint (an empty source).
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// One drawing instruction. A colour of `None` is the text colour: the engine
/// sets everything black unless the formula says otherwise (`\color{red}{x}`),
/// and black is what a theme repaints.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A character of one of the `KaTeX` faces, its baseline origin at `(x, y)`
    /// and its font size `size` em.
    Glyph {
        /// Left edge of the glyph's baseline origin, in em.
        x: f64,
        /// Baseline, in em from the top of the box.
        y: f64,
        /// Font size, in em.
        size: f64,
        /// `KaTeX` face the character is drawn from.
        face: Face,
        /// Character slot in that face.
        ch: char,
        /// Explicit colour, or `None` for the text colour.
        color: Option<Rgba>,
    },
    /// A horizontal rule: fraction bars, overlines, `\hline`.
    Line {
        /// Left edge, in em.
        x: f64,
        /// Top edge, in em.
        y: f64,
        /// Length, in em.
        width: f64,
        /// Thickness, in em.
        thickness: f64,
        /// Whether the rule is dashed (a `\hdashline` in a matrix).
        dashed: bool,
        /// Explicit colour, or `None` for the text colour.
        color: Option<Rgba>,
    },
    /// A filled rectangle (`\colorbox`, `\rule`).
    Rect {
        /// Left edge, in em.
        x: f64,
        /// Top edge, in em.
        y: f64,
        /// Width, in em.
        width: f64,
        /// Height, in em.
        height: f64,
        /// Explicit colour, or `None` for the text colour.
        color: Option<Rgba>,
    },
    /// A path in em units relative to `(x, y)`: radical signs, stretched
    /// delimiters, wide accents, cancel strokes. Stroked [`STROKE_WIDTH`] em
    /// wide when not filled.
    Path {
        /// Path origin, in em.
        x: f64,
        /// Path origin, in em.
        y: f64,
        /// Commands relative to the origin.
        commands: Vec<PathCommand>,
        /// Filled when `true`, stroked otherwise.
        fill: bool,
        /// Explicit colour, or `None` for the text colour.
        color: Option<Rgba>,
    },
}

/// The stroke of an unfilled [`Item::Path`], in em.
pub const STROKE_WIDTH: f64 = 0.0375;

/// An explicit formula colour, straight (not premultiplied) RGBA in `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    /// Red component.
    pub r: f32,
    /// Green component.
    pub g: f32,
    /// Blue component.
    pub b: f32,
    /// Alpha component.
    pub a: f32,
}

/// One of the `KaTeX` font files, named as the font system knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Face {
    /// The family name in the file, `KaTeX_Main`.
    pub family: &'static str,
    /// Whether the face is bold.
    pub bold: bool,
    /// Whether the face is italic.
    pub italic: bool,
}

/// The longest formula, in bytes, that will be typeset.
///
/// A formula is laid out on the UI thread the first time it is seen; the cap
/// keeps a hostile or accidental multi-megabyte `$$` span from stalling a
/// frame. A longer source renders as its error text.
pub const MAX_TEX_LEN: usize = 8 * 1024;

/// The number of cached formulas. A long session touches many; none costs more
/// than a millisecond to redo, so the cache is emptied rather than kept in
/// order when it grows past this.
pub const CACHE_LIMIT: usize = 4096;

/// The result of typesetting: the formula, or why it could not be set.
pub type Result = std::result::Result<Arc<Formula>, MathError>;

/// Typesets `tex` in [`FormulaStyle::Inline`] style (`$...$`).
///
/// # Errors
///
/// Returns [`MathError`] when `RaTeX` cannot parse or lay out the source, or when
/// the source is longer than [`MAX_TEX_LEN`].
pub fn typeset_inline(tex: &str) -> Result {
    typeset(tex, FormulaStyle::Inline)
}

/// Typesets `tex` in [`FormulaStyle::Display`] style (`$$...$$`).
///
/// # Errors
///
/// Returns [`MathError`] when `RaTeX` cannot parse or lay out the source, or when
/// the source is longer than [`MAX_TEX_LEN`].
pub fn typeset_block(tex: &str) -> Result {
    typeset(tex, FormulaStyle::Display)
}

/// Typesets `tex` in `style`. Cached: the second call with the same arguments
/// is a lookup.
///
/// # Errors
///
/// Returns [`MathError`] when `RaTeX` cannot parse or lay out the source, or when
/// the source is longer than [`MAX_TEX_LEN`].
pub fn typeset(tex: &str, style: FormulaStyle) -> Result {
    if tex.len() > MAX_TEX_LEN {
        return Err(MathError::new(format!(
            "formula is longer than {MAX_TEX_LEN} bytes"
        )));
    }
    let key = (tex.to_owned(), style);
    if let Some(hit) = cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return hit;
    }
    let result = typeset_uncached(tex, style);
    if let Ok(mut c) = cache().lock() {
        if c.len() >= CACHE_LIMIT {
            c.clear();
        }
        c.insert(key, result.clone());
    }
    result
}

type Cache = Mutex<HashMap<(String, FormulaStyle), Result>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn typeset_uncached(tex: &str, style: FormulaStyle) -> Result {
    let nodes = ratex_parser::parse(tex).map_err(|e| MathError::new(e.message))?;
    let options = LayoutOptions {
        style: style.ratex(),
        ..LayoutOptions::default()
    };
    let list = to_display_list(&layout(&nodes, &options));
    let items = list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::GlyphPath {
                x,
                y,
                scale,
                font,
                char_code,
                color,
            } => {
                let id = ratex_font::FontId::parse(font)?;
                // Bold and script letters are laid out by their Unicode
                // mathematical alphanumeric code point, but the KaTeX files
                // keep those glyphs at the ASCII letter they style.
                let ch = ratex_font::katex_ttf_glyph_char(id, *char_code);
                Some(Item::Glyph {
                    x: *x,
                    y: *y,
                    size: *scale,
                    face: face_of(id),
                    ch,
                    color: color_of(color),
                })
            }
            DisplayItem::Line {
                x,
                y,
                width,
                thickness,
                color,
                dashed,
            } => Some(Item::Line {
                x: *x,
                y: *y,
                width: *width,
                thickness: *thickness,
                dashed: *dashed,
                color: color_of(color),
            }),
            DisplayItem::Rect {
                x,
                y,
                width,
                height,
                color,
            } => Some(Item::Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                color: color_of(color),
            }),
            DisplayItem::Path {
                x,
                y,
                commands,
                fill,
                color,
            } => Some(Item::Path {
                x: *x,
                y: *y,
                commands: commands.clone(),
                fill: *fill,
                color: color_of(color),
            }),
        })
        .collect();
    Ok(Arc::new(Formula {
        width: list.width,
        height: list.height,
        depth: list.depth,
        items,
    }))
}

fn color_of(color: &ratex_types::Color) -> Option<Rgba> {
    if *color == ratex_types::Color::BLACK {
        None
    } else {
        Some(Rgba {
            r: color.r,
            g: color.g,
            b: color.b,
            a: color.a,
        })
    }
}

/// The face a `RaTeX` font id is drawn with. The CJK and emoji fallbacks have no
/// file of their own: they are drawn from the main face, which is what a
/// missing glyph in any face falls through to anyway.
const fn face_of(id: ratex_font::FontId) -> Face {
    use ratex_font::FontId::{
        AmsRegular, CaligraphicRegular, CjkFallback, CjkRegular, EmojiFallback, FrakturBold,
        FrakturRegular, MainBold, MainBoldItalic, MainItalic, MainRegular, MathBoldItalic,
        MathItalic, SansSerifBold, SansSerifItalic, SansSerifRegular, ScriptRegular, Size1Regular,
        Size2Regular, Size3Regular, Size4Regular, TypewriterRegular,
    };
    let (family, bold, italic) = match id {
        AmsRegular => ("KaTeX_AMS", false, false),
        CaligraphicRegular => ("KaTeX_Caligraphic", false, false),
        FrakturRegular => ("KaTeX_Fraktur", false, false),
        FrakturBold => ("KaTeX_Fraktur", true, false),
        MainRegular | CjkRegular | CjkFallback | EmojiFallback => ("KaTeX_Main", false, false),
        MainBold => ("KaTeX_Main", true, false),
        MainItalic => ("KaTeX_Main", false, true),
        MainBoldItalic => ("KaTeX_Main", true, true),
        MathItalic => ("KaTeX_Math", false, true),
        MathBoldItalic => ("KaTeX_Math", true, true),
        SansSerifRegular => ("KaTeX_SansSerif", false, false),
        SansSerifBold => ("KaTeX_SansSerif", true, false),
        SansSerifItalic => ("KaTeX_SansSerif", false, true),
        ScriptRegular => ("KaTeX_Script", false, false),
        Size1Regular => ("KaTeX_Size1", false, false),
        Size2Regular => ("KaTeX_Size2", false, false),
        Size3Regular => ("KaTeX_Size3", false, false),
        Size4Regular => ("KaTeX_Size4", false, false),
        TypewriterRegular => ("KaTeX_Typewriter", false, false),
    };
    Face {
        family,
        bold,
        italic,
    }
}

/// The `KaTeX` font files, SIL Open Font License, embedded at build time.
///
/// [`rasterize`] draws from them. They are not handed to the app's font
/// system: `GPUI`'s font database drops a face that has no `m` glyph, which is
/// every `KaTeX` size face, and the italic files carry no italic flag, so a
/// family lookup cannot tell them from the uprights.
#[must_use]
pub fn fonts() -> Vec<std::borrow::Cow<'static, [u8]>> {
    FONT_FILES
        .iter()
        .filter_map(|name| ratex_katex_fonts::ttf_bytes(name))
        .collect()
}

/// The file names behind [`fonts`].
pub const FONT_FILES: [&str; 20] = [
    "KaTeX_AMS-Regular.ttf",
    "KaTeX_Caligraphic-Bold.ttf",
    "KaTeX_Caligraphic-Regular.ttf",
    "KaTeX_Fraktur-Bold.ttf",
    "KaTeX_Fraktur-Regular.ttf",
    "KaTeX_Main-Bold.ttf",
    "KaTeX_Main-BoldItalic.ttf",
    "KaTeX_Main-Italic.ttf",
    "KaTeX_Main-Regular.ttf",
    "KaTeX_Math-BoldItalic.ttf",
    "KaTeX_Math-Italic.ttf",
    "KaTeX_SansSerif-Bold.ttf",
    "KaTeX_SansSerif-Italic.ttf",
    "KaTeX_SansSerif-Regular.ttf",
    "KaTeX_Script-Regular.ttf",
    "KaTeX_Size1-Regular.ttf",
    "KaTeX_Size2-Regular.ttf",
    "KaTeX_Size3-Regular.ttf",
    "KaTeX_Size4-Regular.ttf",
    "KaTeX_Typewriter-Regular.ttf",
];

/// The fonts' licence notice, for an About box or a bundle.
#[must_use]
pub const fn font_notice() -> &'static [u8] {
    // `ratex-katex-fonts` no longer serves its licence text (0.1.16 embeds only
    // the `.ttf` files), so the repository's copy of the SIL OFL is bundled here.
    include_bytes!("../../../../assets/fonts/OFL-KaTeX.txt")
}

impl Face {
    /// The file this face is drawn from.
    #[must_use]
    pub fn file(&self) -> &'static str {
        let style = match (self.bold, self.italic) {
            (false, false) => "Regular",
            (true, false) => "Bold",
            (false, true) => "Italic",
            (true, true) => "BoldItalic",
        };
        let family = self.family.strip_prefix("KaTeX_").unwrap_or(self.family);
        let expected = format!("KaTeX_{family}-{style}.ttf");
        FONT_FILES
            .iter()
            .copied()
            .find(|file| *file == expected)
            .unwrap_or("KaTeX_Main-Regular.ttf")
    }
}

/// A glyph's coverage, rasterized for one size and subpixel offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    /// Bitmap width in device pixels.
    pub width: u32,
    /// Bitmap height in device pixels.
    pub height: u32,
    /// Offset of the bitmap's top left corner from the glyph's baseline origin,
    /// in device pixels; `top` is negative for anything above the baseline.
    pub left: i32,
    /// Offset of the bitmap's top edge from the glyph's baseline origin, in
    /// device pixels.
    pub top: i32,
    /// `width * height` coverage values, rows top to bottom.
    pub coverage: Vec<u8>,
}

/// Rasterizes `ch` of `face` at `em_px` device pixels per em, with its origin
/// `subpixel_x` (0 to 1) right of a pixel edge. `None` when the face has no
/// such glyph or it has no ink (a space).
#[must_use]
pub fn rasterize(face: Face, ch: char, em_px: f32, subpixel_x: f32) -> Option<Bitmap> {
    use ab_glyph::{Font, PxScale};
    let font = parsed_font(face)?;
    let id = font.glyph_id(ch);
    if id.0 == 0 {
        return None;
    }
    // ab_glyph scales by the font's height (ascent minus descent), not its em;
    // convert so that one em is `em_px`.
    let per_em = font.units_per_em()?;
    let scale = PxScale::from(em_px * font.height_unscaled() / per_em);
    let glyph = id.with_scale_and_position(scale, ab_glyph::point(subpixel_x, 0.0));
    let outlined = font.outline_glyph(glyph)?;
    let bounds = outlined.px_bounds();
    let width = px_extent(bounds.max.x - bounds.min.x);
    let height = px_extent(bounds.max.y - bounds.min.y);
    if width == 0 || height == 0 {
        return None;
    }
    let len = usize::try_from(width).ok()? * usize::try_from(height).ok()?;
    let mut coverage = vec![0u8; len];
    outlined.draw(|x, y, c| {
        if x >= width || y >= height {
            return;
        }
        let Some(index) = y
            .checked_mul(width)
            .and_then(|i| i.checked_add(x))
            .and_then(|i| usize::try_from(i).ok())
        else {
            return;
        };
        if let Some(slot) = coverage.get_mut(index) {
            *slot = coverage_byte(c);
        }
    });
    Some(Bitmap {
        width,
        height,
        left: px_offset(bounds.min.x),
        top: px_offset(bounds.min.y),
        coverage,
    })
}

/// The horizontal advance of `ch` in `face`, in em; `None` when the face lacks
/// the glyph.
#[must_use]
pub fn advance(face: Face, ch: char) -> Option<f64> {
    use ab_glyph::Font;
    let font = parsed_font(face)?;
    let id = font.glyph_id(ch);
    if id.0 == 0 {
        return None;
    }
    Some(f64::from(font.h_advance_unscaled(id)) / f64::from(font.units_per_em()?))
}

// A glyph's pixel extents come from a face's em square and are small,
// non-negative counts; the offsets are their signed counterparts.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "glyph bitmap extents are clamped non-negative pixel counts bounded by the face size"
)]
const fn px_extent(value: f32) -> u32 {
    value.max(0.0).round() as u32
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "glyph offsets are bounded by the face's em square and fit in i32 device pixels"
)]
const fn px_offset(value: f32) -> i32 {
    value.round() as i32
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "coverage is clamped to 0..=1 and multiplied by 255, so the result fits in u8"
)]
fn coverage_byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn parsed_font(face: Face) -> Option<&'static ab_glyph::FontRef<'static>> {
    static FONTS: OnceLock<
        Mutex<HashMap<&'static str, Option<&'static ab_glyph::FontRef<'static>>>>,
    > = OnceLock::new();
    let fonts = FONTS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut fonts = fonts.lock().ok()?;
    let file = face.file();
    *fonts.entry(file).or_insert_with(|| {
        // The bytes are embedded in release builds and read from disk in debug
        // ones; either way they live for the rest of the process.
        let bytes: &'static [u8] = match ratex_katex_fonts::ttf_bytes(file)? {
            std::borrow::Cow::Borrowed(b) => b,
            std::borrow::Cow::Owned(v) => Box::leak(v.into_boxed_slice()),
        };
        let font = ab_glyph::FontRef::try_from_slice(bytes).ok()?;
        Some(Box::leak(Box::new(font)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fraction_has_two_glyphs_and_a_bar() {
        let f = typeset(r"\frac{a}{b}", FormulaStyle::Display).unwrap();
        let glyphs = f
            .items
            .iter()
            .filter(|i| matches!(i, Item::Glyph { .. }))
            .count();
        let bars = f
            .items
            .iter()
            .filter(|i| matches!(i, Item::Line { .. }))
            .count();
        assert_eq!((glyphs, bars), (2, 1));
        assert!(f.width > 0.4 && f.width < 1.0, "width {}", f.width);
        // The numerator sits above the baseline, the denominator below it.
        assert!(
            f.height > 0.9 && f.depth > 0.5,
            "{} / {}",
            f.height,
            f.depth
        );
    }

    #[test]
    fn text_style_keeps_a_sum_small() {
        let display = typeset(r"\sum_{i=0}^n i", FormulaStyle::Display).unwrap();
        let inline = typeset(r"\sum_{i=0}^n i", FormulaStyle::Inline).unwrap();
        assert!(inline.total_height() < display.total_height());
    }

    #[test]
    fn letters_are_italic_and_digits_upright() {
        let f = typeset("x2", FormulaStyle::Inline).unwrap();
        let faces: Vec<_> = f
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { face, ch, .. } => Some((*ch, *face)),
                _ => None,
            })
            .collect();
        assert_eq!(
            faces,
            vec![
                (
                    'x',
                    Face {
                        family: "KaTeX_Math",
                        bold: false,
                        italic: true
                    }
                ),
                (
                    '2',
                    Face {
                        family: "KaTeX_Main",
                        bold: false,
                        italic: false
                    }
                ),
            ]
        );
    }

    #[test]
    fn a_bold_letter_is_drawn_from_the_ascii_slot() {
        let f = typeset(r"\mathbf{A}", FormulaStyle::Inline).unwrap();
        assert!(matches!(
            f.items.first(),
            Some(Item::Glyph {
                face: Face { bold: true, .. },
                ch: 'A',
                ..
            })
        ));
    }

    #[test]
    fn a_radical_is_a_path_or_a_size_glyph() {
        let f = typeset(r"\sqrt{\frac{a}{b}}", FormulaStyle::Display).unwrap();
        assert!(
            f.items
                .iter()
                .any(|i| matches!(i, Item::Path { .. } | Item::Glyph { ch: '\u{221a}', .. }))
        );
    }

    #[test]
    fn colour_is_none_for_black_and_set_otherwise() {
        let f = typeset(r"\textcolor{red}{x} y", FormulaStyle::Inline).unwrap();
        let colours: Vec<_> = f
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Glyph { ch, color, .. } => Some((*ch, color.is_some())),
                _ => None,
            })
            .collect();
        assert_eq!(colours, vec![('x', true), ('y', false)]);
    }

    #[test]
    fn an_unclosed_brace_is_an_error_with_a_message() {
        let e = typeset(r"\frac{a}{", FormulaStyle::Display).unwrap_err();
        assert_ne!(e.message, "");
        assert_eq!(typeset(r"\frac{a}{", FormulaStyle::Display).unwrap_err(), e);
    }

    #[test]
    fn an_undefined_command_is_an_error() {
        let e = typeset(r"\nosuchcommand", FormulaStyle::Inline).unwrap_err();
        assert!(e.message.contains("nosuchcommand"), "{}", e.message);
    }

    #[test]
    fn an_oversized_formula_is_rejected_without_typesetting() {
        let source = "x".repeat(MAX_TEX_LEN + 1);
        let e = typeset(&source, FormulaStyle::Inline).unwrap_err();
        assert!(e.message.contains("longer than"), "{}", e.message);
    }

    #[test]
    fn the_cache_hands_back_the_same_formula() {
        let a = typeset("a+b", FormulaStyle::Inline).unwrap();
        let b = typeset("a+b", FormulaStyle::Inline).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(
            &a,
            &typeset("a+b", FormulaStyle::Display).unwrap()
        ));
    }

    #[test]
    fn every_font_file_is_embedded_truetype() {
        let fonts = fonts();
        assert_eq!(fonts.len(), FONT_FILES.len());
        for f in fonts {
            assert_eq!(f.get(..4), Some(&[0, 1, 0, 0][..]));
        }
        assert!(font_notice().starts_with(b"SIL OPEN FONT LICENSE"));
    }

    #[test]
    fn every_face_rasterizes_and_the_size_faces_are_tall() {
        let main = Face {
            family: "KaTeX_Main",
            bold: false,
            italic: false,
        };
        let x = rasterize(main, 'x', 16.0, 0.0).unwrap();
        assert!((6..=10).contains(&x.width), "{}", x.width);
        assert!(
            x.top < 0 && x.top + i32::try_from(x.height).unwrap() <= 1,
            "{} {}",
            x.top,
            x.height
        );
        assert!(x.coverage.iter().any(|&c| c > 128));
        // The italic file is a different drawing from the upright one.
        let italic = rasterize(
            Face {
                italic: true,
                ..main
            },
            'x',
            16.0,
            0.0,
        )
        .unwrap();
        assert_ne!(italic.coverage, x.coverage);
        // A size face holds the big parenthesis a matrix needs.
        let paren = rasterize(
            Face {
                family: "KaTeX_Size3",
                bold: false,
                italic: false,
            },
            '(',
            16.0,
            0.0,
        )
        .unwrap();
        assert!(paren.height > 30, "{}", paren.height);
        // And a space has no ink.
        assert!(rasterize(main, ' ', 16.0, 0.0).is_none());
        assert!(advance(main, 'x').is_some_and(|a| a > 0.4 && a < 0.6));
    }

    #[test]
    fn a_face_names_its_file() {
        let f = |family, bold, italic| {
            Face {
                family,
                bold,
                italic,
            }
            .file()
        };
        assert_eq!(f("KaTeX_Main", true, true), "KaTeX_Main-BoldItalic.ttf");
        assert_eq!(f("KaTeX_Math", false, true), "KaTeX_Math-Italic.ttf");
        assert_eq!(f("KaTeX_Size2", false, false), "KaTeX_Size2-Regular.ttf");
        assert_eq!(
            f("KaTeX_Caligraphic", true, false),
            "KaTeX_Caligraphic-Bold.ttf"
        );
    }

    #[test]
    fn an_empty_formula_typesets_to_nothing() {
        let f = typeset("", FormulaStyle::Inline).unwrap();
        assert!(f.is_empty());
    }

    #[test]
    fn environments_and_mhchem_parse() {
        for tex in [
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
            r"\ce{H2O}",
            r"\left( \sum_{i=0}^{n} i \right)",
            r"\hat{x} \vec{v} \overline{z} \underbrace{abc}_{3}",
            r"\text{if } x > 0",
        ] {
            typeset(tex, FormulaStyle::Display).unwrap();
        }
    }

    #[test]
    fn rasterize_writes_row_major_rows_not_transposed() {
        let main = Face {
            family: "KaTeX_Main",
            bold: false,
            italic: false,
        };
        let eq = rasterize(main, '=', 24.0, 0.0).unwrap();
        assert!(
            eq.width > eq.height,
            "expected '=' bitmap to be wider than tall: {}x{}",
            eq.width,
            eq.height
        );
        let row_max = |y: u32| -> u8 {
            let start = usize::try_from(y * eq.width).unwrap();
            let end = start + usize::try_from(eq.width).unwrap();
            eq.coverage
                .get(start..end)
                .unwrap_or(&[])
                .iter()
                .copied()
                .max()
                .unwrap_or(0)
        };
        let row_ink_cols = |y: u32| -> usize {
            let start = usize::try_from(y * eq.width).unwrap();
            let end = start + usize::try_from(eq.width).unwrap();
            eq.coverage
                .get(start..end)
                .unwrap_or(&[])
                .iter()
                .filter(|&&c| c > 64)
                .count()
        };
        let mid = eq.height / 2;
        assert!(
            (mid.saturating_sub(1)..=(mid + 1).min(eq.height - 1)).any(|y| row_max(y) == 0),
            "expected empty gap row separating the two bars of '='"
        );
        assert!(
            (0..mid).any(|y| row_ink_cols(y) > usize::try_from(eq.width / 2).unwrap()),
            "expected upper bar of '=' to span more than half the width"
        );
        assert!(
            (mid..eq.height).any(|y| row_ink_cols(y) > usize::try_from(eq.width / 2).unwrap()),
            "expected lower bar of '=' to span more than half the width"
        );

        let minus = rasterize(main, '-', 24.0, 0.0).unwrap();
        assert!(
            minus.width > minus.height,
            "expected '-' bitmap to be wider than tall: {}x{}",
            minus.width,
            minus.height
        );
        let inked_cols = (0..minus.width)
            .filter(|&x| {
                (0..minus.height).any(|y| {
                    let idx = usize::try_from(y * minus.width + x).unwrap();
                    minus.coverage.get(idx).copied().unwrap_or(0) > 64
                })
            })
            .count();
        assert!(
            inked_cols > usize::try_from(minus.width / 2).unwrap(),
            "expected '-' horizontal ink across most columns, got {inked_cols}/{}",
            minus.width
        );
    }
}
