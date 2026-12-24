//! Text measured as Pele measures it: shaped in the face the
//! diagram is drawn in. Pele asks the browser's canvas for each run's width,
//! and on desktop the diagram is drawn in Inter (its `--pele-font`
//! names the system faces first, but Chromium resolves none of
//! `ui-sans-serif`, `-apple-system`, `system-ui` there to anything ahead of
//! the Inter it bundles: the node boxes came out the same with the face
//! forced to Inter). Bold is `--bold-weight`, 600.
//!
//! # Differences from the reference implementation
//!
//! - Glyph advances are summed as `i64` and converted with a checked
//!   narrowing, so a pathological label cannot overflow the sum or use an
//!   unchecked `as` cast.
//! - The loader uses `OnceLock` exactly as the source does, but a missing
//!   face falls back to the regular one rather than failing layout.

#![allow(
    clippy::redundant_pub_crate,
    clippy::use_self,
    reason = "The measurer keeps Scoria's private-module shape so upstream fixes apply cleanly"
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use limu::scene::text::{Face, Measurer};

/// How many measured runs are remembered before starting over: every label
/// ever typed would otherwise stay.
const MEMO_LIMIT: usize = 16_384;

/// The faces a diagram's text is measured in, as font files. The host hands
/// over the Inter it bundles; a face that is missing measures in the regular
/// one.
#[derive(Clone, Copy, Debug)]
pub struct Fonts {
    /// Regular text.
    pub regular: &'static [u8],
    /// Bold text, semibold weight.
    pub bold: Option<&'static [u8]>,
    /// Italic text.
    pub italic: Option<&'static [u8]>,
    /// Bold italic text.
    pub bold_italic: Option<&'static [u8]>,
    /// Monospaced text.
    pub mono: Option<&'static [u8]>,
}

static FONTS: OnceLock<Fonts> = OnceLock::new();

/// Sets the faces every later layout measures in. The first call wins: a
/// layout already cached was measured in them.
pub fn set_fonts(fonts: Fonts) {
    let _ = FONTS.set(fonts);
}

pub(crate) fn fonts() -> Option<&'static Fonts> {
    FONTS.get()
}

/// One font face parsed by `HarfRust`, with its shaping cache.
struct ShapeFace {
    font: harfrust::FontRef<'static>,
    data: harfrust::ShaperData,
}

impl ShapeFace {
    fn from_bytes(bytes: &'static [u8]) -> Option<Self> {
        let font = harfrust::FontRef::new(bytes).ok()?;
        let data = harfrust::ShaperData::new(&font);
        Some(Self { font, data })
    }
}

/// Measures with `HarfRust` over the faces, memoised per run.
pub(crate) struct Shaper {
    faces: [Option<ShapeFace>; 5],
    memo: RefCell<HashMap<(String, u8, u64), f64>>,
}

impl Shaper {
    pub(crate) fn new(f: &Fonts) -> Shaper {
        let face = |b: Option<&'static [u8]>| b.and_then(ShapeFace::from_bytes);
        Shaper {
            faces: [
                face(Some(f.regular)),
                face(f.bold),
                face(f.italic),
                face(f.bold_italic),
                face(f.mono),
            ],
            memo: RefCell::new(HashMap::new()),
        }
    }

    fn face(&self, f: Face) -> Option<&ShapeFace> {
        let i = if f.contains(Face::MONO) {
            4
        } else {
            match (f.contains(Face::BOLD), f.contains(Face::ITALIC)) {
                (false, false) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (true, true) => 3,
            }
        };
        self.faces[i]
            .as_ref()
            .or_else(|| {
                // Bold italic falls back to bold, then to the regular face.
                if i == 3 { self.faces[1].as_ref() } else { None }
            })
            .or(self.faces[0].as_ref())
    }

    /// The advance of `s` at 1 px, in the face for `f`.
    fn unit_width(&self, s: &str, f: Face) -> f64 {
        let Some(face) = self.face(f) else {
            return 0.0;
        };
        let shaper = face.data.shaper(&face.font).build();
        let mut buf = harfrust::UnicodeBuffer::new();
        buf.push_str(s);
        buf.guess_segment_properties();
        let glyphs = shaper.shape(buf, harfrust::ShapeOptions::new());
        let units = glyphs
            .glyph_positions()
            .iter()
            .fold(0_i64, |sum, p| sum.saturating_add(i64::from(p.x_advance)));
        let units = units.clamp(0, i64::from(i32::MAX));
        let units_per_em = shaper.units_per_em();
        if units_per_em <= 0 {
            return 0.0;
        }
        f64::from(i32::try_from(units).unwrap_or(i32::MAX)) / f64::from(units_per_em)
    }
}

impl Measurer for Shaper {
    fn width(&self, s: &str, size: f64, f: Face) -> f64 {
        if s.is_empty() {
            return 0.0;
        }
        let bits = f.bits() & (Face::BOLD | Face::ITALIC | Face::MONO).bits();
        let key = (s.to_owned(), bits, 0);
        if let Some(w) = self.memo.borrow().get(&key) {
            return w * size;
        }
        let w = self.unit_width(s, f);
        let mut memo = self.memo.borrow_mut();
        if memo.len() >= MEMO_LIMIT {
            memo.clear();
        }
        memo.insert(key, w);
        w * size
    }
}
