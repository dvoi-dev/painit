// Adapted from Scoria (MIT, (c) 2026 ragtux).
//! Mermaid diagrams on screen: paints what `painit-rich` lays out.
//!
//! A ```` ```mermaid ```` fence is drawn as Obsidian 1.15 draws it with Pele:
//! the diagram at its own size, left-aligned in the block, shrunk to the
//! block's width when it is wider (Pele's `max-width: 100%; height: auto`),
//! laid out again for the width the block gives it (Pele turns a wide `LR`
//! diagram to run down and wraps long text to fit). Paths go through GPUI's
//! tessellator, filled and stroked; text is shaped in the interface face
//! (Inter, which is also what layout measured it in) and set from each run's
//! anchor. A fence that does not lay out shows Pele's message in the
//! monospace face at 0.8 em in `--text-error`, the way Obsidian shows it.
//!
//! # Bounded work
//!
//! Layout is synchronous here because GPUI asks an element for its size during
//! layout: there is no placeholder to swap in while a background task runs.
//! The work is bounded instead: every diagram, width and theme is cached in
//! `painit-rich`, so a frame lays out only diagrams it has not seen and a
//! note's whole set costs one pass. [`render`] is also public so a caller may
//! warm the cache from `App::background_executor` while a note is parsed.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "Geometry is f64 CSS pixels from limu; GPUI takes f32 device pixels, and \
              diagram bounds and colours are non-negative and bounded"
)]

use std::borrow::Cow;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, FillOptions, FillRule, Font,
    FontStyle, FontWeight, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId,
    ParentElement, PathBuilder, PathStyle, Pixels, Point, SharedString, Size, StrikethroughStyle,
    Style, Styled, TextAlign, TextRun, UnderlineStyle, Window, div, point, px, size,
};
use painit_rich::mermaid::{
    Anchor, Diagram, LineCap, LineJoin, MermaidError, Rgba, Segment, Shape,
};

use crate::theme::{FONT_TEXT, Theme};

/// The family diagrams are drawn in: the Inter faces bundled in `assets/`.
pub const FONT_FAMILY: &str = "Inter";

/// The bottom gap an inline `<svg>` leaves under itself in its line box:
/// Obsidian's block measured 6 px taller than its diagram, every case.
pub const BOTTOM_GAP: f32 = 6.;

const INTER_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf");
const INTER_ITALIC: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Italic.ttf");
const INTER_BOLD_ITALIC: &[u8] = include_bytes!("../../../../assets/fonts/Inter-BoldItalic.ttf");

/// Whether a fence's info string asks for a Mermaid diagram.
#[must_use]
pub fn is_mermaid(language: Option<&str>) -> bool {
    painit_rich::mermaid::is_mermaid(language)
}

/// Hands GPUI the Inter faces and the measurer the same faces, once, before
/// any diagram is drawn. Layout and painting then agree on every advance.
///
/// Called by `launch_app`; a second call keeps the first registration.
pub fn register_fonts(cx: &mut App) {
    let faces: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(INTER_REGULAR),
        Cow::Borrowed(INTER_SEMIBOLD),
        Cow::Borrowed(INTER_ITALIC),
        Cow::Borrowed(INTER_BOLD_ITALIC),
    ];
    if let Err(error) = cx.text_system().add_fonts(faces) {
        tracing::warn!(%error, "could not register the bundled Inter faces");
    }
    painit_rich::mermaid::set_fonts(painit_rich::mermaid::Fonts {
        regular: INTER_REGULAR,
        bold: Some(INTER_SEMIBOLD),
        italic: Some(INTER_ITALIC),
        bold_italic: Some(INTER_BOLD_ITALIC),
        mono: None,
    });
}

/// The diagram colours of a painit theme.
///
/// Obsidian's `--mermaid-*` variables are the theme's own tokens. painit's
/// [`Theme`] exposes the semantic colours; the eight categorical series keep
/// Obsidian's probe palette, picked for a light or dark background.
#[must_use]
pub fn colors(theme: &Theme) -> painit_rich::mermaid::Theme {
    let background = rgba(theme.background);
    let series = if is_dark(background) {
        painit_rich::mermaid::Theme::dark().series
    } else {
        painit_rich::mermaid::Theme::light().series
    };
    painit_rich::mermaid::Theme {
        background,
        text: rgba(theme.foreground),
        muted: rgba(theme.muted),
        line: rgba(theme.foreground),
        surface: rgba(theme.panel),
        surface_alt: rgba(theme.panel_alt),
        border: rgba(theme.border),
        accent: rgba(theme.accent),
        critical: rgba(theme.danger),
        error: rgba(theme.danger),
        series,
        radius: 4.0,
    }
}

/// Lays a fence out for the whole note width, cached in `painit-rich`.
///
/// # Errors
///
/// Returns the engine's message when the fence is not a diagram or does not
/// parse.
pub fn render(source: &str, theme: &Theme) -> std::result::Result<Arc<Diagram>, MermaidError> {
    painit_rich::mermaid::render(source, f64::INFINITY, &colors(theme))
}

/// The block a fence is drawn as: the diagram, or Pele's error message.
///
/// `scale` is the reading view's body-size multiplier, so the error text
/// follows the note's font size; the diagram itself is Pele's 16 px, scaled
/// only to fit the block's width.
#[must_use]
pub fn block(source: &str, theme: &Theme, scale: f32) -> AnyElement {
    let colors = colors(theme);
    // Layout fails or succeeds whatever the width: ask once at no limit to
    // know which, and draw the error here, where it can be text.
    match painit_rich::mermaid::render(source, f64::INFINITY, &colors) {
        Err(error) => error_card(&error.message, theme, scale),
        Ok(_) => div()
            .w_full()
            .pb(px(BOTTOM_GAP))
            .child(
                DiagramElement {
                    source: Arc::from(source),
                    colors: Arc::new(colors),
                }
                .into_any_element(),
            )
            .into_any_element(),
    }
}

/// Pele's message as Obsidian shows it: `.pele-error`, the monospace face at
/// 0.8 em, `--mermaid-error`, lines kept and wrapped.
fn error_card(message: &str, theme: &Theme, scale: f32) -> AnyElement {
    let size = FONT_TEXT * 0.8 * scale;
    div()
        .w_full()
        .font_family(crate::fonts::mono())
        .text_size(px(size))
        .line_height(px(size * 1.5))
        .text_color(theme.danger)
        .children(message.split('\n').map(|line| {
            div()
                .min_h(px(size * 1.5))
                .child(SharedString::from(line.to_owned()))
        }))
        .into_any_element()
}

/// A diagram as an element: laid out for the width it is given and shrunk to
/// it when it is still wider.
#[derive(Debug)]
pub struct DiagramElement {
    source: Arc<str>,
    colors: Arc<painit_rich::mermaid::Theme>,
}

/// The size a diagram takes in `width`: its own, or scaled down to fit.
fn fitted(source: &str, colors: &painit_rich::mermaid::Theme, width: Option<f32>) -> Size<Pixels> {
    let max = width.map_or(f64::INFINITY, f64::from);
    match painit_rich::mermaid::render(source, max, colors) {
        Ok(diagram) => {
            let k = fit_scale(&diagram, width);
            size(px(diagram.width as f32 * k), px(diagram.height as f32 * k))
        }
        Err(_) => size(px(0.), px(0.)),
    }
}

fn fit_scale(diagram: &Diagram, width: Option<f32>) -> f32 {
    match width {
        Some(width) if (diagram.width as f32) > width && diagram.width > 0. => {
            (width / diagram.width as f32).max(0.01)
        }
        _ => 1.,
    }
}

impl Element for DiagramElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            flex_shrink: 0.,
            ..Style::default()
        };
        let source = self.source.clone();
        let colors = self.colors.clone();
        let id = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known
                .width
                .map(f32::from)
                .or_else(|| match available.width {
                    AvailableSpace::Definite(width) => Some(f32::from(width)),
                    // Asked for its narrowest: nothing it could not shrink to.
                    AvailableSpace::MinContent => Some(0.),
                    AvailableSpace::MaxContent => None,
                });
            fitted(&source, &colors, width)
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // Laid out for the width it was given; the bounds say what that came
        // to (a fitted diagram fills them).
        let Ok(natural) = painit_rich::mermaid::render(&self.source, f64::INFINITY, &self.colors)
        else {
            return;
        };
        let given = f32::from(bounds.size.width);
        let diagram = if (natural.width as f32) > given + 0.5 {
            match painit_rich::mermaid::render(&self.source, f64::from(given), &self.colors) {
                Ok(diagram) => diagram,
                Err(_) => return,
            }
        } else {
            natural
        };
        let k = fit_scale(&diagram, Some(given));
        paint_diagram(&diagram, bounds.origin, k, window, cx);
    }
}

/// Paints `diagram` with its top left at `origin`, `k` pixels per CSS pixel.
pub fn paint_diagram(
    diagram: &Diagram,
    origin: Point<Pixels>,
    k: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let at = |x: f64, y: f64| point(origin.x + px(x as f32 * k), origin.y + px(y as f32 * k));
    for shape in &diagram.shapes {
        match shape {
            Shape::Path {
                segments,
                fill,
                stroke,
            } => {
                if let Some(fill) = fill {
                    // SVG fills by the non-zero rule; GPUI's default is even-odd.
                    let mut builder =
                        PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
                            fill_rule: FillRule::NonZero,
                        }));
                    trace(&mut builder, segments, &at);
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, hsla(*fill));
                    }
                }
                if let Some(stroke) = stroke {
                    let width = stroke.width as f32 * k;
                    let options = gpui::StrokeOptions {
                        line_width: width,
                        line_cap: match stroke.cap {
                            LineCap::Butt => gpui::LineCap::Butt,
                            LineCap::Round => gpui::LineCap::Round,
                            LineCap::Square => gpui::LineCap::Square,
                        },
                        line_join: match stroke.join {
                            LineJoin::Miter => gpui::LineJoin::Miter,
                            LineJoin::Round => gpui::LineJoin::Round,
                            LineJoin::Bevel => gpui::LineJoin::Bevel,
                        },
                        miter_limit: 4.0,
                    };
                    let mut builder =
                        PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
                    if !stroke.dash.is_empty() {
                        let dash: Vec<Pixels> =
                            stroke.dash.iter().map(|v| px(*v as f32 * k)).collect();
                        builder = builder.dash_array(&dash);
                    }
                    trace(&mut builder, segments, &at);
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, hsla(stroke.color));
                    }
                }
            }
            Shape::Text(run) => paint_text_run(run, &at, k, window, cx),
        }
    }
}

/// Paints one anchored text run.
#[allow(
    clippy::let_underscore_must_use,
    reason = "GPUI reports a shape failure through the Result; the next frame retries"
)]
fn paint_text_run(
    run: &painit_rich::mermaid::TextRun,
    at: &impl Fn(f64, f64) -> Point<Pixels>,
    k: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let mut text = String::new();
    let mut runs = Vec::with_capacity(run.spans.len());
    // One shaping per run, each span its own font; the sizes of a run's spans
    // differ only for a sub- or superscript, which is shaped at the run's
    // first size (GPUI shapes one size).
    let size = run.spans.first().map_or(16., |span| span.size);
    for span in &run.spans {
        text.push_str(&span.text);
        runs.push(TextRun {
            len: span.text.len(),
            font: Font {
                family: SharedString::from(FONT_FAMILY),
                weight: if span.bold {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                },
                style: if span.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                },
                ..Font::default()
            },
            color: hsla(run.color),
            background_color: None,
            underline: span.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(hsla(run.color)),
                wavy: false,
            }),
            strikethrough: None::<StrikethroughStyle>,
        });
    }
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text), px(size as f32 * k), &runs, None);
    let width = line.width;
    let offset = match run.anchor {
        Anchor::Start => px(0.),
        Anchor::Middle => width / 2.,
        Anchor::End => width,
    };
    let base = at(run.x, run.y);
    let line_height = line.ascent + line.descent;
    let shift = run.spans.first().map_or(0., |span| span.shift) as f32 * k;
    let origin = point(base.x - offset, base.y - line.ascent + px(shift));
    let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
}

fn trace(builder: &mut PathBuilder, segments: &[Segment], at: &impl Fn(f64, f64) -> Point<Pixels>) {
    for segment in segments {
        match *segment {
            // A move ends the figure before it open, as SVG's does.
            Segment::Move(x, y) => builder.move_to(at(x, y)),
            Segment::Line(x, y) => builder.line_to(at(x, y)),
            Segment::Quad(cx, cy, x, y) => builder.curve_to(at(x, y), at(cx, cy)),
            Segment::Cubic(ax, ay, bx, by, x, y) => {
                builder.cubic_bezier_to(at(x, y), at(ax, ay), at(bx, by));
            }
            Segment::Close => builder.close(),
        }
    }
}

fn rgba(color: Hsla) -> Rgba {
    let color = gpui::Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    Rgba {
        r: channel(color.r),
        g: channel(color.g),
        b: channel(color.b),
        a: channel(color.a),
    }
}

fn hsla(color: Rgba) -> Hsla {
    gpui::Rgba {
        r: f32::from(color.r) / 255.,
        g: f32::from(color.g) / 255.,
        b: f32::from(color.b) / 255.,
        a: f32::from(color.a) / 255.,
    }
    .into()
}

/// Whether a background is dark, by the Rec. 709 luminance Pele's palette is
/// read against.
fn is_dark(color: Rgba) -> bool {
    let channel = |value: u8| {
        let value = f32::from(value) / 255.;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (channel(color.r), channel(color.g), channel(color.b));
    0.2126_f32.mul_add(r, 0.7152_f32.mul_add(g, 0.0722_f32 * b)) < 0.5
}

#[cfg(test)]
mod tests {
    use super::{block, colors, is_mermaid};
    use crate::theme::Theme;

    #[test]
    fn a_mermaid_info_string_is_recognised() {
        assert!(is_mermaid(Some("mermaid")));
        assert!(is_mermaid(Some("mermaid title")));
        assert!(!is_mermaid(Some("mmd")));
        assert!(!is_mermaid(None));
    }

    #[test]
    fn a_theme_maps_to_diagram_colours() {
        let light = colors(&Theme::default());
        assert_eq!(light.background.a, 255);
        assert!(light.radius > 0.0);
    }

    #[test]
    fn a_broken_fence_builds_an_error_card() {
        // Pele's message is data, never a panic: the card is buildable here
        // without a window.
        let _ = block("notADiagram", &Theme::default(), 1.0);
    }

    #[test]
    fn a_diagram_fence_builds_a_diagram_block() {
        let _ = block("flowchart LR\n    A --> B", &Theme::default(), 1.0);
    }
}
