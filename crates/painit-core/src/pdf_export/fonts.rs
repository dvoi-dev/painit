//! Which font draws each character, and how wide it is.
//!
//! `WinAnsiEncoding` characters use the standard faces every viewer has. Others
//! use the bundled Inter face, embedded only when a note needs it. What Inter
//! has no glyph for is drawn as `?` and reported.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::LazyLock;

use super::metrics;

/// The face for characters outside `WinAnsiEncoding`.
const FALLBACK_BYTES: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");

static FALLBACK: LazyLock<Option<ttf_parser::Face<'static>>> =
    LazyLock::new(|| ttf_parser::Face::parse(FALLBACK_BYTES, 0).ok());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Font {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Font {
    pub(super) const fn pdf_name(self) -> &'static str {
        match self {
            Self::Regular => "F1",
            Self::Bold => "F2",
            Self::Italic => "F3",
            Self::BoldItalic => "F4",
            Self::Mono => "F5",
        }
    }
}

/// How one character is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Glyph {
    /// A code in the standard faces.
    Standard(u8),
    /// A glyph of the embedded face.
    Embedded(u16),
    /// Invisible: controls and zero-width marks.
    Skip,
    /// No font has it.
    Lost,
}

pub(super) fn glyph(ch: char) -> Glyph {
    if ch.is_control()
        || matches!(ch, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
    {
        return Glyph::Skip;
    }
    if let Some(code) = win_ansi(ch) {
        return Glyph::Standard(code);
    }
    FALLBACK
        .as_ref()
        .and_then(|face| face.glyph_index(ch))
        .map_or(Glyph::Lost, |id| Glyph::Embedded(id.0))
}

/// Returns the `WinAnsiEncoding` code of `ch`.
fn win_ansi(ch: char) -> Option<u8> {
    let special = match ch {
        ' '..='~' | '\u{a0}'..='\u{ff}' => return u8::try_from(ch).ok(),
        '\u{20ac}' => 0x80,
        '\u{201a}' => 0x82,
        '\u{192}' => 0x83,
        '\u{201e}' => 0x84,
        '\u{2026}' => 0x85,
        '\u{2020}' => 0x86,
        '\u{2021}' => 0x87,
        '\u{2c6}' => 0x88,
        '\u{2030}' => 0x89,
        '\u{160}' => 0x8a,
        '\u{2039}' => 0x8b,
        '\u{152}' => 0x8c,
        '\u{17d}' => 0x8e,
        '\u{2018}' => 0x91,
        '\u{2019}' => 0x92,
        '\u{201c}' => 0x93,
        '\u{201d}' => 0x94,
        '\u{2022}' => 0x95,
        '\u{2013}' => 0x96,
        '\u{2014}' => 0x97,
        '\u{2dc}' => 0x98,
        '\u{2122}' => 0x99,
        '\u{161}' => 0x9a,
        '\u{203a}' => 0x9b,
        '\u{153}' => 0x9c,
        '\u{17e}' => 0x9e,
        '\u{178}' => 0x9f,
        _ => return None,
    };
    Some(special)
}

fn standard_advance(font: Font, code: u8) -> f32 {
    let table = match font {
        Font::Mono => return 0.6,
        Font::Regular | Font::Italic => &metrics::REGULAR,
        Font::Bold | Font::BoldItalic => &metrics::BOLD,
    };
    let width = usize::from(code)
        .checked_sub(32)
        .and_then(|index| table.get(index))
        .copied()
        .unwrap_or_default();
    f32::from(width) / 1000.0
}

/// Scales a value in the embedded face's units to thousandths of an em.
fn per_mille(face: &ttf_parser::Face<'_>, value: i32) -> i32 {
    value.saturating_mul(1000) / i32::from(face.units_per_em().max(1))
}

fn embedded_width(id: u16) -> i32 {
    FALLBACK.as_ref().map_or(0, |face| {
        let advance = face.glyph_hor_advance(ttf_parser::GlyphId(id));
        per_mille(face, i32::from(advance.unwrap_or_default()))
    })
}

/// Returns the advance of `ch` in ems.
pub(super) fn advance(font: Font, ch: char) -> f32 {
    match glyph(ch) {
        Glyph::Standard(code) => standard_advance(font, code),
        Glyph::Embedded(id) => embedded_width(id) as f32 / 1000.0,
        Glyph::Skip => 0.0,
        Glyph::Lost => standard_advance(font, b'?'),
    }
}

/// Returns the five objects of the embedded font, numbered from `first`: the
/// `Type0` font the pages name, its descendant, descriptor, file, and the map
/// back to text. `used` holds every glyph the pages draw.
pub(super) fn embedded_objects(first: usize, used: &BTreeMap<u16, char>) -> Vec<Vec<u8>> {
    let Some(face) = FALLBACK.as_ref() else {
        return Vec::new();
    };
    let (descendant, descriptor, file, unicode) = (first + 1, first + 2, first + 3, first + 4);
    let mut widths = String::new();
    for &id in used.keys() {
        let _ = write!(widths, "{id} [{}] ", embedded_width(id));
    }
    let bbox = face.global_bounding_box();
    let scaled = |value: i16| per_mille(face, i32::from(value));
    let cap_height = face.capital_height().unwrap_or_else(|| face.ascender());

    let mut font_file = format!(
        "<< /Length {len} /Length1 {len} >>\nstream\n",
        len = FALLBACK_BYTES.len()
    )
    .into_bytes();
    font_file.extend_from_slice(FALLBACK_BYTES);
    font_file.extend_from_slice(b"\nendstream");

    vec![
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /Inter-Regular /Encoding /Identity-H /DescendantFonts [{descendant} 0 R] /ToUnicode {unicode} 0 R >>"
        )
        .into_bytes(),
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Inter-Regular /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {descriptor} 0 R /CIDToGIDMap /Identity /W [{}] >>",
            widths.trim_end()
        )
        .into_bytes(),
        format!(
            "<< /Type /FontDescriptor /FontName /Inter-Regular /Flags 32 /FontBBox [{} {} {} {}] /ItalicAngle 0 /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file} 0 R >>",
            scaled(bbox.x_min),
            scaled(bbox.y_min),
            scaled(bbox.x_max),
            scaled(bbox.y_max),
            scaled(face.ascender()),
            scaled(face.descender()),
            scaled(cap_height),
        )
        .into_bytes(),
        font_file,
        to_unicode(used),
    ]
}

fn to_unicode(used: &BTreeMap<u16, char>) -> Vec<u8> {
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &char)> = used.iter().collect();
    // A `bfchar` block holds at most 100 entries.
    for chunk in entries.chunks(100) {
        let _ = writeln!(map, "{} beginbfchar", chunk.len());
        for (id, ch) in chunk {
            let _ = write!(map, "<{id:04X}> <");
            for unit in ch.encode_utf16(&mut [0; 2]) {
                let _ = write!(map, "{unit:04X}");
            }
            map.push_str(">\n");
        }
        map.push_str("endbfchar\n");
    }
    map.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend");
    format!("<< /Length {} >>\nstream\n{map}\nendstream", map.len()).into_bytes()
}
