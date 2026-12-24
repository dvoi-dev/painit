//! Mermaid diagrams laid out into a drawing list.
//!
//! A ```` ```mermaid ```` fence is rendered with Pele, an MIT-licensed
//! Mermaid renderer (Pele 1.13.0, `lib/pele.min.js`).
//! painit lays the same
//! fence out with limu, a Rust port of Pele whose tests compare its numbers
//! with Pele's own, and turns limu's scene into the drawing list here: filled
//! and stroked paths and anchored text runs, in CSS pixels, with the colours
//! of a [`Theme`] already settled. The UI paints the list with GPUI; nothing
//! here knows about a toolkit.
//!
//! Layout depends on the source, the width the note gives the diagram and the
//! faces text is measured in; painting depends on the theme as well. Pele
//! measures text in the face the diagram is drawn in, which by default is
//! Inter, so layout here shapes text in whatever the host hands [`set_fonts`]
//! and a painter sets each run in the same face from the run's anchor, as the
//! browser sets an SVG `<text>` from its `text-anchor`.
//!
//! Every result is cached, a diagram that does not parse with its message:
//! the views ask for the same diagram every frame. The cache is bounded, the
//! least recently used going first, so no note can grow it without limit. A
//! view reads it with [`cached`] and lays out with [`render`] off the UI
//! thread.
//!
//! # Differences from the reference implementation
//!
//! - The engine's error is the crate's shared [`RichError`], so every rich
//!   block renders failures the same way.
//! - Lock poisoning is recovered rather than unwrapped, and the width and
//!   colour keys are built without unchecked casts: the original crate used
//!   `as` here, which painit's lint floor forbids.

#![allow(
    clippy::many_single_char_names,
    clippy::indexing_slicing,
    clippy::suboptimal_flops,
    clippy::struct_excessive_bools,
    clippy::missing_const_for_fn,
    clippy::use_self,
    reason = "The Pele-derived geometry, theme literals and span flags keep Scoria's shape so \
              upstream fixes apply cleanly; the short names mirror Pele's own formulae"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

mod fonts;

pub use fonts::{Fonts, set_fonts};

use limu::layout::Options as LayoutOptions;
use limu::scene::style::{Cap, Color, Ink, Join, Look, Theme as LimuTheme};
use limu::scene::text::Face;
use limu::scene::{Align, Canvas, Path, Pen, Point, Run, Step, TextPaint};

use crate::RichError;

/// The size text is set at in a diagram with no size of its own: Pele's 16.
pub const FONT_SIZE: f64 = 16.0;

/// How many diagrams are kept laid out.
const CACHE_LIMIT: usize = 512;

/// The granularity of the widths a diagram too wide for its note is laid out
/// for, in CSS pixels.
pub const WIDTH_STEP: f64 = 32.0;

/// A colour, straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Alpha, 255 is opaque.
    pub a: u8,
}

impl Rgba {
    /// An opaque colour.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r, g, b, a: 255 }
    }

    /// An opaque colour from `0xRRGGBB`.
    #[must_use]
    pub const fn hex(v: u32) -> Rgba {
        let [_, r, g, b] = v.to_be_bytes();
        Rgba::rgb(r, g, b)
    }

    fn of(c: Color) -> Rgba {
        Rgba {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }

    fn color(self) -> Color {
        Color::new(self.r, self.g, self.b, self.a)
    }
}

/// The colours a diagram is drawn in: the `--mermaid-*` variables,
/// which are handed to Pele as `--pele-*`. Each is one of the theme's own
/// variables:
///
/// | field | variable | Theme variable |
/// | --- | --- | --- |
/// | `background` | `--mermaid-background` | `--background-primary` |
/// | `text` | `--mermaid-text-color` | `--text-normal` |
/// | `muted` | `--mermaid-muted-color` | `--text-muted` |
/// | `line` | `--mermaid-line-color` | `--text-normal` |
/// | `surface` | `--mermaid-surface` | `--background-secondary` |
/// | `surface_alt` | `--mermaid-surface-alt` | `--background-primary-alt` |
/// | `border` | `--mermaid-border-color` | `--background-modifier-border-hover` |
/// | `accent` | `--mermaid-accent` | `--interactive-accent` |
/// | `critical` | `--mermaid-critical` | `--color-red` |
/// | `error` | `--mermaid-error` | `--text-error` |
/// | `series` | `--mermaid-color-1..8` | `--color-blue`, `-orange`, `-green`, `-red`, `-cyan`, `-yellow`, `-purple`, `-pink` |
/// | `radius` | `--mermaid-radius` | `--radius-s` |
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// The block's background.
    pub background: Rgba,
    /// Primary labels.
    pub text: Rgba,
    /// Secondary labels.
    pub muted: Rgba,
    /// Links and outlines.
    pub line: Rgba,
    /// Node fills.
    pub surface: Rgba,
    /// Alternate node fills.
    pub surface_alt: Rgba,
    /// Node borders.
    pub border: Rgba,
    /// Highlighted nodes and edges.
    pub accent: Rgba,
    /// Destructive highlights.
    pub critical: Rgba,
    /// An error's colour.
    pub error: Rgba,
    /// The eight categorical colours diagrams number their series with.
    pub series: [Rgba; 8],
    /// Corner radius, in CSS pixels.
    pub radius: f64,
}

impl Theme {
    /// Light base theme, as its computed variables read.
    #[must_use]
    pub fn light() -> Theme {
        Theme {
            background: Rgba::hex(0xff_ffff),
            text: Rgba::hex(0x22_2222),
            muted: Rgba::hex(0x5c_5c5c),
            line: Rgba::hex(0x22_2222),
            surface: Rgba::hex(0xf6_f6f6),
            surface_alt: Rgba::hex(0xfa_fafa),
            border: Rgba::hex(0xda_dada),
            accent: Rgba::hex(0x98_73f7),
            critical: Rgba::hex(0xe9_3147),
            error: Rgba::hex(0xe9_3147),
            series: [
                Rgba::hex(0x08_6ddd),
                Rgba::hex(0xec_7500),
                Rgba::hex(0x08_b94e),
                Rgba::hex(0xe9_3147),
                Rgba::hex(0x00_bfbc),
                Rgba::hex(0xe0_ac00),
                Rgba::hex(0x78_52ee),
                Rgba::hex(0xd5_3984),
            ],
            radius: 4.0,
        }
    }

    /// Dark base theme.
    #[must_use]
    pub fn dark() -> Theme {
        Theme {
            background: Rgba::hex(0x1c_1c1c),
            text: Rgba::hex(0xda_dada),
            muted: Rgba::hex(0xb3_b3b3),
            line: Rgba::hex(0xda_dada),
            surface: Rgba::hex(0x28_2828),
            surface_alt: Rgba::hex(0x23_2323),
            border: Rgba::hex(0x3f_3f3f),
            accent: Rgba::hex(0x8a_5cf5),
            critical: Rgba::hex(0xfb_464c),
            error: Rgba::hex(0xfb_464c),
            series: [
                Rgba::hex(0x02_7aff),
                Rgba::hex(0xe9_973f),
                Rgba::hex(0x44_cf6e),
                Rgba::hex(0xfb_464c),
                Rgba::hex(0x53_dfdd),
                Rgba::hex(0xe0_de71),
                Rgba::hex(0xa8_82ff),
                Rgba::hex(0xfa_99cd),
            ],
            radius: 4.0,
        }
    }

    fn limu(&self) -> LimuTheme {
        LimuTheme {
            bg: self.background.color(),
            fg: self.text.color(),
            muted: self.muted.color(),
            line: self.line.color(),
            surface: self.surface.color(),
            surface_alt: self.surface_alt.color(),
            border: self.border.color(),
            accent: self.accent.color(),
            critical: self.critical.color(),
            series: self.series.map(Rgba::color),
            radius: self.radius,
            stroke_width: 1.0,
        }
    }

    fn key(&self) -> Vec<u32> {
        let c = |c: Rgba| u32::from_be_bytes([c.r, c.g, c.b, c.a]);
        let mut k = vec![
            c(self.background),
            c(self.text),
            c(self.muted),
            c(self.line),
            c(self.surface),
            c(self.surface_alt),
            c(self.border),
            c(self.accent),
            c(self.critical),
            c(self.error),
        ];
        k.extend(self.series.map(c));
        let [a, b, c, d, e, f, g, h] = self.radius.to_bits().to_be_bytes();
        k.push(u32::from_be_bytes([a, b, c, d]));
        k.push(u32::from_be_bytes([e, f, g, h]));
        k
    }
}

/// A diagram laid out and coloured: its size in CSS pixels at
/// [`FONT_SIZE`], and what to draw, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagram {
    /// The kind of diagram, as limu names it: "flowchart", "sequence"...
    pub kind: String,
    /// Width in CSS pixels.
    pub width: f64,
    /// Height in CSS pixels.
    pub height: f64,
    /// What to draw, in order.
    pub shapes: Vec<Shape>,
}

/// One thing drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A path, filled and then stroked, with what is given of the two. A
    /// path under a rotation has had it applied to its points already.
    Path {
        /// The path's steps.
        segments: Vec<Segment>,
        /// The fill, if any.
        fill: Option<Rgba>,
        /// The stroke, if any.
        stroke: Option<Stroke>,
    },
    /// A line of text: its spans set one after another in the painter's
    /// faces from `x` as `anchor` says, on the baseline `y`.
    Text(TextRun),
}

/// A step of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    /// Start a new subpath at the point.
    Move(f64, f64),
    /// A straight line to the point.
    Line(f64, f64),
    /// A quadratic curve: control point, then end point.
    Quad(f64, f64, f64, f64),
    /// A cubic curve: two control points, then end point.
    Cubic(f64, f64, f64, f64, f64, f64),
    /// Close the subpath.
    Close,
}

/// A stroked path's pen.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    /// The pen's colour.
    pub color: Rgba,
    /// Width in CSS pixels.
    pub width: f64,
    /// Dash and gap lengths in turn; empty is solid.
    pub dash: Vec<f64>,
    /// How an open end is drawn.
    pub cap: LineCap,
    /// How a corner is drawn.
    pub join: LineJoin,
}

/// How a stroke ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCap {
    /// Straight across the end.
    Butt,
    /// A half circle.
    Round,
    /// A half square.
    Square,
}

/// How a stroke corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    /// A pointed corner.
    Miter,
    /// A rounded corner.
    Round,
    /// A cut corner.
    Bevel,
}

/// Where a text run starts relative to its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// The run starts at the anchor.
    Start,
    /// The run is centred on the anchor.
    Middle,
    /// The run ends at the anchor.
    End,
}

/// One line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    /// The anchor's x, in CSS pixels.
    pub x: f64,
    /// The baseline's y, in CSS pixels.
    pub y: f64,
    /// Where the anchor sits in the run.
    pub anchor: Anchor,
    /// The styled pieces, set one after another.
    pub spans: Vec<TextSpan>,
    /// The run's colour.
    pub color: Rgba,
    /// Degrees clockwise about `(x, y)`, for the few labels a diagram turns
    /// (an axis title); 0 for nearly all.
    pub rotate: f64,
}

/// One styled piece of a text run.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    /// The text.
    pub text: String,
    /// Size in CSS pixels.
    pub size: f64,
    /// Whether it is bold.
    pub bold: bool,
    /// Whether it is italic.
    pub italic: bool,
    /// Whether it is monospaced.
    pub mono: bool,
    /// Whether it is underlined.
    pub underline: bool,
    /// How wide layout measured the span (the measurer's advances), for a
    /// painter that wants to place spans where layout left room for them.
    pub measured: f64,
    /// A sub- or superscript's shift of the baseline, in CSS pixels down.
    pub shift: f64,
}

/// Lays out `source` for a note that gives it `max_width` pixels and draws
/// it in `theme`. Cached on all three.
///
/// A diagram whose own size fits is that layout whatever the width. A wider
/// one is laid out for `max_width` rounded down to a multiple of
/// [`WIDTH_STEP`], so dragging a divider does not lay it out at every pixel.
/// The result may still be wider than asked; a painter shrinks it.
///
/// Layout can take long: a UI thread asks [`cached`] and calls this on a
/// background one.
///
/// # Errors
///
/// Returns [`RichError`] carrying Pele's message when the source is not a
/// diagram or does not parse.
pub fn render(source: &str, max_width: f64, theme: &Theme) -> Result {
    let natural = layout(source, f64::INFINITY, theme);
    match narrowed(&natural, max_width) {
        Some(width) => layout(source, width, theme),
        None => natural,
    }
}

/// What [`render`] would return, if that needs no layout.
#[must_use]
pub fn cached(source: &str, max_width: f64, theme: &Theme) -> Option<Result> {
    let natural = lookup(&key(source, f64::INFINITY, theme))?;
    match narrowed(&natural, max_width) {
        Some(width) => lookup(&key(source, width, theme)),
        None => Some(natural),
    }
}

/// The width a diagram has to be laid out again for, or `None` when its own
/// layout serves.
fn narrowed(natural: &Result, max_width: f64) -> Option<f64> {
    let diagram = natural.as_ref().ok()?;
    (diagram.width > max_width).then(|| (max_width / WIDTH_STEP).floor().max(1.0) * WIDTH_STEP)
}

fn key(source: &str, width: f64, theme: &Theme) -> CacheKey {
    (source.to_owned(), width.to_bits(), theme.key())
}

fn layout(source: &str, width: f64, theme: &Theme) -> Result {
    let key = key(source, width, theme);
    if let Some(hit) = lookup(&key) {
        return hit;
    }
    let out = render_uncached(source, width, theme);
    lock_cache().insert(key, out.clone(), CACHE_LIMIT);
    out
}

fn lookup(key: &CacheKey) -> Option<Result> {
    lock_cache().get(key)
}

fn lock_cache() -> MutexGuard<'static, Lru<CacheKey, Result>> {
    static CACHE: OnceLock<Mutex<Lru<CacheKey, Result>>> = OnceLock::new();
    CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A map that drops what was used longest ago once it is full.
#[derive(Debug)]
struct Lru<K, V> {
    entries: HashMap<K, (u64, V)>,
    clock: u64,
}

impl<K, V> Default for Lru<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }
}

impl<K: Clone + Eq + std::hash::Hash, V: Clone> Lru<K, V> {
    fn get(&mut self, key: &K) -> Option<V> {
        self.clock += 1;
        let (used, value) = self.entries.get_mut(key)?;
        *used = self.clock;
        Some(value.clone())
    }

    fn insert(&mut self, key: K, value: V, limit: usize) {
        if self.entries.len() >= limit && !self.entries.contains_key(&key) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        self.clock += 1;
        self.entries.insert(key, (self.clock, value));
    }
}

/// A laid-out diagram or Pele's message.
pub type Result = std::result::Result<Arc<Diagram>, MermaidError>;

/// The engine's error, the crate's shared [`RichError`].
pub type MermaidError = RichError;

type CacheKey = (String, u64, Vec<u32>);

fn render_uncached(source: &str, max_width: f64, theme: &Theme) -> Result {
    thread_local! {
        static SHAPER: Option<fonts::Shaper> = fonts::fonts().map(fonts::Shaper::new);
    }
    let scene = SHAPER.with(|shaper| {
        let mut opts = LayoutOptions {
            max_width,
            ..LayoutOptions::default()
        };
        if let Some(shaper) = shaper {
            opts.measurer = shaper;
        }
        limu::layout(source, &opts)
    });
    let scene = scene.map_err(|e| RichError::new(e.to_string()))?;
    let look = Look::new(theme.limu());
    let mut list = List::default();
    limu::scene::draw(&scene, &look, &mut list);
    Ok(Arc::new(Diagram {
        kind: scene.diagram.clone(),
        width: scene.width,
        height: scene.height,
        shapes: list.shapes,
    }))
}

/// A limu canvas that records what it is asked to draw.
#[derive(Default)]
struct List {
    shapes: Vec<Shape>,
    /// The rotations in force, innermost last: degrees and centre.
    turns: Vec<(f64, Point)>,
}

impl List {
    fn turn(&self, x: f64, y: f64) -> (f64, f64) {
        let (mut x, mut y) = (x, y);
        for (deg, c) in self.turns.iter().rev() {
            let (s, k) = deg.to_radians().sin_cos();
            let (dx, dy) = (x - c.x, y - c.y);
            x = c.x + dx * k - dy * s;
            y = c.y + dx * s + dy * k;
        }
        (x, y)
    }

    fn segments(&self, path: &Path) -> Vec<Segment> {
        let p = |q: Point| self.turn(q.x, q.y);
        path.steps()
            .map(|s| match s {
                Step::MoveTo(a) => {
                    let (x, y) = p(a);
                    Segment::Move(x, y)
                }
                Step::LineTo(a) => {
                    let (x, y) = p(a);
                    Segment::Line(x, y)
                }
                Step::QuadTo(c, a) => {
                    let ((cx, cy), (x, y)) = (p(c), p(a));
                    Segment::Quad(cx, cy, x, y)
                }
                Step::CubeTo(c1, c2, a) => {
                    let ((ax, ay), (bx, by), (x, y)) = (p(c1), p(c2), p(a));
                    Segment::Cubic(ax, ay, bx, by, x, y)
                }
                Step::Close => Segment::Close,
            })
            .collect()
    }
}

fn ink(i: Option<&Ink>) -> Option<Rgba> {
    i.filter(|i| i.visible()).map(|i| Rgba::of(i.color))
}

fn stroke(pen: Option<&Pen<'_>>) -> Option<Stroke> {
    let pen = pen.filter(|p| p.ink.visible() && p.width > 0.0)?;
    Some(Stroke {
        color: Rgba::of(pen.ink.color),
        width: pen.width,
        dash: pen.dash.to_vec(),
        cap: match pen.cap {
            Cap::Butt => LineCap::Butt,
            Cap::Round => LineCap::Round,
            Cap::Square => LineCap::Square,
        },
        join: match pen.join {
            Join::Miter => LineJoin::Miter,
            Join::Round => LineJoin::Round,
            Join::Bevel => LineJoin::Bevel,
        },
    })
}

impl Canvas for List {
    fn begin_rotate(&mut self, degrees: f64, about: Point) {
        self.turns.push((degrees, about));
    }

    fn end_rotate(&mut self) {
        self.turns.pop();
    }

    fn path(&mut self, path: &Path, fill: Option<&Ink>, pen: Option<&Pen<'_>>) {
        let (fill, stroke) = (ink(fill), stroke(pen));
        if fill.is_none() && stroke.is_none() {
            return;
        }
        self.shapes.push(Shape::Path {
            segments: self.segments(path),
            fill,
            stroke,
        });
    }

    fn text(&mut self, run: &Run<'_>) {
        // A halo is the stroke some labels get under them; the painters here
        // cannot stroke glyphs, and the label reads without it.
        let TextPaint::Fill(ink) = run.paint else {
            return;
        };
        if !ink.visible() {
            return;
        }
        let (x, y) = self.turn(run.at.x, run.at.y);
        let rotate: f64 = self.turns.iter().map(|t| t.0).sum();
        let spans = run
            .spans
            .iter()
            .filter(|s| !s.text.is_empty())
            .map(|s| {
                let size = s.face.size_at(run.size);
                let shift = if s.face.contains(Face::SUB) {
                    run.size * 0.2
                } else if s.face.contains(Face::SUP) {
                    -run.size * 0.35
                } else {
                    0.0
                };
                TextSpan {
                    text: s.text.clone(),
                    size,
                    bold: s.face.contains(Face::BOLD),
                    italic: s.face.contains(Face::ITALIC),
                    mono: s.face.contains(Face::MONO),
                    underline: s.face.contains(Face::UNDERLINE),
                    measured: s.width,
                    shift,
                }
            })
            .collect::<Vec<_>>();
        if spans.is_empty() {
            return;
        }
        self.shapes.push(Shape::Text(TextRun {
            x,
            y,
            anchor: match run.anchor {
                Align::Start => Anchor::Start,
                Align::Middle => Anchor::Middle,
                Align::End => Anchor::End,
            },
            spans,
            color: Rgba::of(ink.color),
            rotate,
        }));
    }
}

/// Whether a fence's info string is a Mermaid diagram: its first word is
/// `mermaid`, the info string a diagram fence uses.
#[must_use]
pub fn is_mermaid(language: Option<&str>) -> bool {
    language.is_some_and(|l| l.split_whitespace().next() == Some("mermaid"))
}

#[cfg(test)]
mod tests;
