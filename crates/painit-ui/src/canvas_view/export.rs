//! Export as image (`canvas:export-as-image`): the canvas rasterised to a
//! PNG without a window.
//!
//! The pinned GPUI cannot paint off screen, so the canvas is drawn here from
//! its model with the view's own geometry and the colours the view paints
//! with. The full canvas is exported: the nodes' bounds plus a 100-unit
//! margin, its background and dot grid, groups, edges, cards, and labels.

#![allow(
    clippy::redundant_pub_crate,
    clippy::many_single_char_names,
    clippy::suboptimal_flops,
    clippy::while_float,
    reason = "the renderer keeps textbook geometry names and its request is crate-visible through a private module"
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ab_glyph::{Font, FontRef, GlyphId, OutlineCurve};
use gpui::{Hsla, Rgba};
use painit_core::canvas::{
    ARROW, CARD_RADIUS, Color, EDGE_WIDTH, GRID, Point, Rect, anchor, arrow_head, bounds,
    edge_ends, edge_path, edge_stub, facing_side, side_normal,
};
use painit_core::settings::{Canvas, EndStyle, Node, NodeType, Side};
use tiny_skia::{FillRule, LineCap, Mask, Path as SkPath, PathBuilder, Pixmap, Stroke, Transform};

use super::{CanvasView, load_preview};

/// The margin around the nodes' bounds, canvas units.
const MARGIN: f64 = 100.0;
/// The longest side an export may have, pixels.
const MAX_SIDE: f64 = 16384.0;
/// The most pixels an export may hold, keeping the pixmap and its copies
/// within a bounded amount of memory.
const MAX_PIXELS: f64 = 16_000_000.0;
/// Card text and padding, canvas units (the view's `CARD_TEXT_SIZE`/`CARD_PAD`).
const CARD_TEXT_SIZE: f64 = 16.0;
const CARD_PAD: f64 = 16.0;
const CARD_LABEL_SIZE: f64 = 15.0;
const LABEL_LINE_HEIGHT: f64 = 1.3;
const LABEL_GAP: f64 = 4.0;
const LABEL_RADIUS: f64 = 4.0;
const GROUP_LABEL_SIZE: f64 = 22.5;
const GROUP_LABEL_PADDING: (f64, f64) = (8.0, 4.0);
const EDGE_LABEL_SIZE: f64 = 20.0;
const EDGE_LABEL_LINE: f64 = 26.0;
const EDGE_LABEL_PADDING: f64 = 6.0;
const DOT_RADIUS: f64 = 0.7;
const MIN_DOT_SPACING: f64 = 14.142_135_623_730_951;
const BORDER_WIDTH: f32 = 1.5;
const TINT_ALPHA: f32 = 0.12;
const GROUP_WASH_ALPHA: f32 = 0.25;

const REGULAR_BYTES: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");
const SEMIBOLD_BYTES: &[u8] = include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf");

/// Which bundled face to set text in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Weight {
    Regular,
    SemiBold,
}

struct Faces {
    regular: Option<FontRef<'static>>,
    semibold: Option<FontRef<'static>>,
}

impl Faces {
    fn new() -> Self {
        Self {
            regular: FontRef::try_from_slice(REGULAR_BYTES).ok(),
            semibold: FontRef::try_from_slice(SEMIBOLD_BYTES).ok(),
        }
    }

    fn font(&self, weight: Weight) -> Option<FontRef<'static>> {
        match weight {
            Weight::Regular => self.regular.clone(),
            Weight::SemiBold => self.semibold.clone().or_else(|| self.regular.clone()),
        }
    }
}

/// The scale a canvas of `width` by `height` units is exported at: one pixel
/// per unit, shrunk to fit the side and pixel caps.
fn export_ratio(width: f64, height: f64) -> f64 {
    let longest = width.max(height);
    let mut ratio = if longest > MAX_SIDE {
        MAX_SIDE / longest
    } else {
        1.0
    };
    let pixels = width * ratio * height * ratio;
    if pixels > MAX_PIXELS {
        ratio *= (MAX_PIXELS / pixels).sqrt();
    }
    ratio
}

/// The dot spacing in canvas units for an export at `ratio`, doubled until
/// dots are at least [`MIN_DOT_SPACING`] pixels apart on the image.
fn grid_spacing(ratio: f64) -> f64 {
    let mut spacing = GRID;
    let ratio = ratio.max(f64::MIN_POSITIVE);
    while spacing * ratio < MIN_DOT_SPACING {
        spacing *= 2.0;
    }
    spacing
}

/// Renders `canvas` as PNG bytes.
///
/// # Errors
///
/// Returns a diagnostic when the image has no size, a font fails to load, or
/// the PNG cannot be encoded.
pub(crate) fn export_png(
    canvas: &Canvas,
    theme: crate::theme::Theme,
    vault_root: &Path,
) -> Result<Vec<u8>, String> {
    let faces = Faces::new();
    let area = bounds(&canvas.nodes).unwrap_or_default().inflate(MARGIN);
    let width = area.width.max(1.0);
    let height = area.height.max(1.0);
    let ratio = export_ratio(width, height);
    let w = (width * ratio).round().max(1.0) as u32;
    let h = (height * ratio).round().max(1.0) as u32;
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| "the image has no size".to_owned())?;
    pixmap.fill(sk_color(theme.background, 1.0));
    let mut clip = Mask::new(w, h).ok_or_else(|| "the image has no size".to_owned())?;
    if let Some(path) = rounded_rect(0.0, 0.0, w as f32, h as f32, 0.0) {
        clip.fill_path(&path, FillRule::Winding, false, Transform::identity());
    }
    let mut raster = Raster {
        pixmap,
        faces,
        outlines: HashMap::new(),
    };
    let ctx = Ctx {
        canvas,
        area,
        ratio: ratio as f32,
        theme,
        vault_root,
        clip,
    };
    ctx.grid(&mut raster);
    ctx.groups(&mut raster);
    ctx.edges(&mut raster);
    ctx.cards(&mut raster);
    ctx.edge_labels(&mut raster);
    raster.encode_png()
}

impl CanvasView {
    /// The data a background export needs, or why the canvas cannot be
    /// exported.
    pub(crate) fn export_request(&self) -> Result<CanvasExportRequest, String> {
        if let Some(error) = &self.error {
            return Err(format!("This canvas could not be read: {error}"));
        }
        Ok(CanvasExportRequest {
            canvas: self.scene.canvas.clone(),
            theme: self.theme,
            root: self.files.root().to_path_buf(),
            target: free_png_path(&self.path),
            files: self.files.clone(),
        })
    }

    /// Exports the canvas as `<name>.png` beside the `.canvas` file, or as
    /// `<name> 1.png` and so on when that name is taken, and records the result
    /// in the status line.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the canvas is unreadable or the image cannot
    /// be rendered or written.
    pub fn export_image(&mut self, cx: &mut gpui::Context<Self>) -> Result<PathBuf, String> {
        if let Some(error) = &self.error {
            let message = format!("This canvas could not be read: {error}");
            self.status = Some(message.clone());
            cx.notify();
            return Err(message);
        }
        let target = free_png_path(&self.path);
        let result = (|| {
            let bytes = export_png(&self.scene.canvas, self.theme, self.files.root())?;
            self.files.replace(&target, &bytes)
        })();
        match result {
            Ok(()) => {
                let name = target.file_name().map_or_else(
                    || target.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                self.status = Some(format!("Exported {name}"));
                cx.notify();
                Ok(target)
            }
            Err(message) => {
                self.status = Some(message.clone());
                cx.notify();
                Err(message)
            }
        }
    }
}

/// What the UI thread hands to a background canvas export.
pub(crate) struct CanvasExportRequest {
    pub(crate) canvas: Canvas,
    pub(crate) theme: crate::theme::Theme,
    pub(crate) root: PathBuf,
    pub(crate) target: PathBuf,
    pub(crate) files: crate::vault_files::VaultFiles,
}

/// The first free `<name>.png` beside the canvas, numbered as pasted
/// attachments are. A dangling link counts as taken.
fn free_png_path(canvas: &Path) -> PathBuf {
    let stem = canvas
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    let name = painit_core::paste::unique_name(&stem, "png", |name| {
        canvas.with_file_name(name).symlink_metadata().is_ok()
    });
    canvas.with_file_name(name)
}

fn sk_color(hsla: Hsla, alpha_mul: f32) -> tiny_skia::Color {
    let rgba: Rgba = hsla.into();
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    tiny_skia::Color::from_rgba8(
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b),
        channel(rgba.a * alpha_mul),
    )
}

fn paint(color: Hsla, alpha_mul: f32) -> tiny_skia::Paint<'static> {
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(sk_color(color, alpha_mul));
    paint.anti_alias = true;
    paint
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<SkPath> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r <= 0.0 {
        return tiny_skia::Rect::from_xywh(x, y, w.max(0.01), h.max(0.01))
            .map(PathBuilder::from_rect);
    }
    let c = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

struct Raster {
    pixmap: Pixmap,
    faces: Faces,
    outlines: HashMap<(Weight, u16), Option<SkPath>>,
}

impl Raster {
    fn outline(&mut self, weight: Weight, id: u16) -> Option<SkPath> {
        let faces = &self.faces;
        self.outlines
            .entry((weight, id))
            .or_insert_with(|| {
                let font = faces.font(weight)?;
                let upem = font.units_per_em().unwrap_or(1000.0);
                let outline = font.outline(GlyphId(id))?;
                let mut pb = PathBuilder::new();
                let mut last: Option<ab_glyph::Point> = None;
                let p = |q: ab_glyph::Point| (q.x / upem, -q.y / upem);
                for curve in &outline.curves {
                    let start = match curve {
                        OutlineCurve::Line(a, _)
                        | OutlineCurve::Quad(a, _, _)
                        | OutlineCurve::Cubic(a, _, _, _) => *a,
                    };
                    if last != Some(start) {
                        if last.is_some() {
                            pb.close();
                        }
                        let (x, y) = p(start);
                        pb.move_to(x, y);
                    }
                    match curve {
                        OutlineCurve::Line(_, b) => {
                            let (x, y) = p(*b);
                            pb.line_to(x, y);
                            last = Some(*b);
                        }
                        OutlineCurve::Quad(_, c, b) => {
                            let (cx, cy) = p(*c);
                            let (x, y) = p(*b);
                            pb.quad_to(cx, cy, x, y);
                            last = Some(*b);
                        }
                        OutlineCurve::Cubic(_, c1, c2, b) => {
                            let (ax, ay) = p(*c1);
                            let (bx, by) = p(*c2);
                            let (x, y) = p(*b);
                            pb.cubic_to(ax, ay, bx, by, x, y);
                            last = Some(*b);
                        }
                    }
                }
                if last.is_some() {
                    pb.close();
                }
                pb.finish()
            })
            .clone()
    }

    fn measure(&self, weight: Weight, text: &str, size: f32) -> f32 {
        let Some(font) = self.faces.font(weight) else {
            return text.chars().count() as f32 * size * 0.5;
        };
        let mut width = 0.0;
        let mut last: Option<GlyphId> = None;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(previous) = last {
                width += font.kern_unscaled(previous, id);
            }
            width += font.h_advance_unscaled(id);
            last = Some(id);
        }
        let upem = font.units_per_em().unwrap_or(1000.0);
        width / upem * size
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "text drawing needs the face, position, colour, and clip together"
    )]
    fn draw_text(
        &mut self,
        weight: Weight,
        text: &str,
        size: f32,
        x: f32,
        baseline: f32,
        color: Hsla,
        clip: Option<&Mask>,
    ) {
        let Some(font) = self.faces.font(weight) else {
            return;
        };
        let paint = paint(color, 1.0);
        let mut pen = x;
        let mut last: Option<GlyphId> = None;
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(previous) = last {
                let upem = font.units_per_em().unwrap_or(1000.0);
                pen += font.kern_unscaled(previous, id) / upem * size;
            }
            if let Some(path) = self.outline(weight, id.0) {
                let transform = Transform::from_row(size, 0.0, 0.0, size, pen, baseline);
                self.pixmap
                    .fill_path(&path, &paint, FillRule::Winding, transform, clip);
            }
            let upem = font.units_per_em().unwrap_or(1000.0);
            pen += font.h_advance_unscaled(id) / upem * size;
            last = Some(id);
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "rounded rectangle drawing needs its box, radius, colour, alpha, and clip"
    )]
    fn fill_rounded(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Hsla,
        alpha: f32,
        clip: Option<&Mask>,
    ) {
        if let Some(path) = rounded_rect(x, y, w, h, radius) {
            self.pixmap.fill_path(
                &path,
                &paint(color, alpha),
                FillRule::Winding,
                Transform::identity(),
                clip,
            );
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "rounded rectangle stroking needs its box, radius, colour, width, and clip"
    )]
    fn stroke_rounded(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: Hsla,
        width: f32,
        clip: Option<&Mask>,
    ) {
        let half = width / 2.0;
        if let Some(path) = rounded_rect(
            x + half,
            y + half,
            (w - width).max(0.01),
            (h - width).max(0.01),
            (radius - half).max(0.0),
        ) {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pixmap.stroke_path(
                &path,
                &paint(color, 1.0),
                &stroke,
                Transform::identity(),
                clip,
            );
        }
    }

    fn encode_png(self) -> Result<Vec<u8>, String> {
        let mut data = Vec::with_capacity(self.pixmap.data().len());
        for pixel in self.pixmap.pixels() {
            let c = pixel.demultiply();
            data.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        let image = image::RgbaImage::from_raw(self.pixmap.width(), self.pixmap.height(), data)
            .ok_or_else(|| "the image has no size".to_owned())?;
        let mut out = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut out, image::ImageFormat::Png)
            .map_err(|error| error.to_string())?;
        Ok(out.into_inner())
    }
}

struct Ctx<'a> {
    canvas: &'a Canvas,
    area: Rect,
    ratio: f32,
    theme: crate::theme::Theme,
    vault_root: &'a Path,
    clip: Mask,
}

impl Ctx<'_> {
    fn px(&self, point: Point) -> (f32, f32) {
        (
            ((point.x - self.area.x) * f64::from(self.ratio)) as f32,
            ((point.y - self.area.y) * f64::from(self.ratio)) as f32,
        )
    }

    fn rect_px(&self, rect: &Rect) -> (f32, f32, f32, f32) {
        let (x, y) = self.px(Point::new(rect.x, rect.y));
        (
            x,
            y,
            rect.width as f32 * self.ratio,
            rect.height as f32 * self.ratio,
        )
    }

    fn color_of(&self, color: Option<&str>) -> Option<Hsla> {
        CanvasView::color_value(Color::parse(color), self.theme)
    }

    fn grid(&self, raster: &mut Raster) {
        let spacing = grid_spacing(f64::from(self.ratio));
        let radius = (DOT_RADIUS * f64::from(self.ratio)) as f32;
        let mut pb = PathBuilder::new();
        let mut y = (self.area.y / spacing).floor() * spacing;
        while y <= self.area.bottom() {
            let mut x = (self.area.x / spacing).floor() * spacing;
            while x <= self.area.right() {
                let (px, py) = self.px(Point::new(x, y));
                pb.push_circle(px, py, radius);
                x += spacing;
            }
            y += spacing;
        }
        if let Some(path) = pb.finish() {
            raster.pixmap.fill_path(
                &path,
                &paint(self.theme.border, 0.65),
                FillRule::Winding,
                Transform::identity(),
                Some(&self.clip),
            );
        }
    }

    fn frame_box(
        &self,
        raster: &mut Raster,
        rect: &Rect,
        ground: Option<Hsla>,
        color: Option<Hsla>,
    ) {
        let (x, y, w, h) = self.rect_px(rect);
        let radius = CARD_RADIUS as f32 * self.ratio;
        if let Some(ground) = ground {
            raster.fill_rounded(x, y, w, h, radius, ground, 1.0, Some(&self.clip));
        }
        let tint = color.unwrap_or(self.theme.border);
        if color.is_some() || ground.is_none() {
            let alpha = if ground.is_none() {
                GROUP_WASH_ALPHA
            } else {
                TINT_ALPHA
            };
            raster.fill_rounded(x, y, w, h, radius, tint, alpha, Some(&self.clip));
        }
        let border = color.unwrap_or(self.theme.border);
        raster.stroke_rounded(
            x,
            y,
            w,
            h,
            radius,
            border,
            BORDER_WIDTH * self.ratio,
            Some(&self.clip),
        );
    }

    fn wrap_lines(
        raster: &Raster,
        weight: Weight,
        text: &str,
        size: f32,
        width: f32,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for source in text.lines() {
            if source.is_empty() {
                out.push(String::new());
                continue;
            }
            let mut current = String::new();
            for word in source.split(' ') {
                let candidate = if current.is_empty() {
                    word.to_owned()
                } else {
                    format!("{current} {word}")
                };
                if current.is_empty() || raster.measure(weight, &candidate, size) <= width {
                    current = candidate;
                } else {
                    out.push(std::mem::take(&mut current));
                    current = word.to_owned();
                }
            }
            out.push(current);
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }

    fn groups(&self, raster: &mut Raster) {
        for node in &self.canvas.nodes {
            if node.kind != NodeType::Group {
                continue;
            }
            let rect = Rect::of(node);
            let color = self.color_of(node.color.as_deref());
            self.frame_box(
                raster,
                &rect,
                color.is_none().then_some(self.theme.panel),
                color,
            );
            let Some(label) = node.label.as_deref().filter(|label| !label.is_empty()) else {
                continue;
            };
            let size = GROUP_LABEL_SIZE as f32 * self.ratio;
            let pad = (
                GROUP_LABEL_PADDING.0 as f32 * self.ratio,
                GROUP_LABEL_PADDING.1 as f32 * self.ratio,
            );
            let (x, y, w, _) = self.rect_px(&rect);
            let width = raster
                .measure(Weight::SemiBold, label, size)
                .min(w - pad.0 * 2.0);
            let height = size + pad.1 * 2.0;
            let top = y - height - LABEL_GAP as f32 * self.ratio;
            raster.fill_rounded(
                x,
                top,
                width + pad.0 * 2.0,
                height,
                LABEL_RADIUS as f32 * self.ratio,
                self.theme.surface_high,
                1.0,
                Some(&self.clip),
            );
            raster.stroke_rounded(
                x,
                top,
                width + pad.0 * 2.0,
                height,
                LABEL_RADIUS as f32 * self.ratio,
                self.theme.border,
                self.ratio,
                Some(&self.clip),
            );
            let baseline = top + pad.1 + size * 0.82;
            raster.draw_text(
                Weight::Regular,
                label,
                size,
                x + pad.0,
                baseline,
                self.theme.muted,
                Some(&self.clip),
            );
        }
    }

    fn edges(&self, raster: &mut Raster) {
        let width = EDGE_WIDTH * self.ratio;
        for edge in &self.canvas.edges {
            let (Some(from), Some(to)) = (
                self.canvas
                    .nodes
                    .iter()
                    .find(|node| node.id == edge.from_node),
                self.canvas
                    .nodes
                    .iter()
                    .find(|node| node.id == edge.to_node),
            ) else {
                continue;
            };
            let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
            let from_side = edge
                .from_side
                .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
            let to_side = edge
                .to_side
                .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
            let color = self
                .color_of(edge.color.as_deref())
                .unwrap_or(self.theme.border);
            let path = edge_path(&from_rect, from_side, &to_rect, to_side);
            let mut pb = PathBuilder::new();
            let a = self.px(path.from);
            let c1 = self.px(path.c1);
            let c2 = self.px(path.c2);
            let b = self.px(path.to);
            pb.move_to(a.0, a.1);
            pb.cubic_to(c1.0, c1.1, c2.0, c2.1, b.0, b.1);
            if let Some(curve) = pb.finish() {
                let stroke = Stroke {
                    width,
                    line_cap: LineCap::Butt,
                    ..Stroke::default()
                };
                raster.pixmap.stroke_path(
                    &curve,
                    &paint(color, 1.0),
                    &stroke,
                    Transform::identity(),
                    Some(&self.clip),
                );
            }
            let (from_end, to_end) = edge_ends(edge);
            for (rect, side, end) in [
                (&from_rect, from_side, from_end),
                (&to_rect, to_side, to_end),
            ] {
                self.edge_end(raster, anchor(rect, side), side, end, width, color);
            }
        }
    }

    fn edge_end(
        &self,
        raster: &mut Raster,
        at: Point,
        side: Side,
        end: EndStyle,
        width: f32,
        color: Hsla,
    ) {
        let mut pb = PathBuilder::new();
        if end == EndStyle::Arrow {
            let normal = side_normal(side);
            let [tip, left, right] = arrow_head(at, Point::new(-normal.x, -normal.y), ARROW);
            let (tip, left, right) = (self.px(tip), self.px(left), self.px(right));
            pb.move_to(tip.0, tip.1);
            pb.line_to(left.0, left.1);
            pb.line_to(right.0, right.1);
            pb.close();
            if let Some(path) = pb.finish() {
                raster.pixmap.fill_path(
                    &path,
                    &paint(color, 1.0),
                    FillRule::Winding,
                    Transform::identity(),
                    Some(&self.clip),
                );
            }
        } else {
            let (a, b) = edge_stub(at, side);
            let (a, b) = (self.px(a), self.px(b));
            pb.move_to(a.0, a.1);
            pb.line_to(b.0, b.1);
            if let Some(path) = pb.finish() {
                let stroke = Stroke {
                    width,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                };
                raster.pixmap.stroke_path(
                    &path,
                    &paint(color, 1.0),
                    &stroke,
                    Transform::identity(),
                    Some(&self.clip),
                );
            }
        }
    }

    fn cards(&self, raster: &mut Raster) {
        for node in &self.canvas.nodes {
            if node.kind == NodeType::Group {
                continue;
            }
            let rect = Rect::of(node);
            let color = self.color_of(node.color.as_deref());
            self.frame_box(raster, &rect, Some(self.theme.panel_alt), color);
            let (x, y, w, h) = self.rect_px(&rect);
            let bw = BORDER_WIDTH * self.ratio;
            let Some(mut inner_mask) = Mask::new(self.clip.width(), self.clip.height()) else {
                continue;
            };
            if let Some(path) = rounded_rect(
                x + bw,
                y + bw,
                w - 2.0 * bw,
                h - 2.0 * bw,
                (CARD_RADIUS as f32 * self.ratio - bw).max(0.0),
            ) {
                inner_mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
            }
            for (mask, clip) in inner_mask.data_mut().iter_mut().zip(self.clip.data()) {
                *mask = ((u16::from(*mask) * u16::from(*clip)) / 255) as u8;
            }
            self.card_content(raster, node, x, y, w, h, &inner_mask);
            let label = match node.kind {
                NodeType::File => node.file.as_deref().map(|file| {
                    let name = file.rsplit('/').next().unwrap_or(file);
                    painit_core::strip_markdown_extension(name).to_owned()
                }),
                NodeType::Link => node.url.clone(),
                _ => None,
            };
            if let Some(label) = label.filter(|label| !label.is_empty()) {
                let size = CARD_LABEL_SIZE as f32 * self.ratio;
                let line = size * LABEL_LINE_HEIGHT as f32;
                let top = y - line - LABEL_GAP as f32 * self.ratio;
                let baseline = top + (line - size) / 2.0 + size * 0.82;
                raster.draw_text(
                    Weight::Regular,
                    &label,
                    size,
                    x,
                    baseline,
                    self.theme.muted,
                    Some(&self.clip),
                );
            }
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a card's content needs its node, its pixel box, and the raster it is drawn into"
    )]
    fn card_content(
        &self,
        raster: &mut Raster,
        node: &Node,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        clip: &Mask,
    ) {
        let pad = CARD_PAD as f32 * self.ratio;
        let size = CARD_TEXT_SIZE as f32 * self.ratio;
        let line_height = size * LABEL_LINE_HEIGHT as f32;
        let max_width = (w - 2.0 * pad).max(10.0);
        let lines: Vec<String> = match node.kind {
            NodeType::Text => {
                let text = node.text.as_deref().unwrap_or_default();
                if text.is_empty() {
                    let placeholder = "Empty card";
                    raster.draw_text(
                        Weight::Regular,
                        placeholder,
                        size,
                        x + pad,
                        y + pad + size * 0.82,
                        self.theme.faint,
                        Some(clip),
                    );
                    return;
                }
                Self::wrap_lines(raster, Weight::Regular, text, size, max_width)
            }
            NodeType::File => node.file.as_deref().map_or_else(Vec::new, |file| {
                load_preview(self.vault_root, file, node.subpath.as_deref())
                    .lines
                    .into_iter()
                    .map(|line| line.replace('\t', " "))
                    .collect()
            }),
            NodeType::Link => vec![
                node.url
                    .as_deref()
                    .map_or_else(|| "Empty link card".to_owned(), str::to_owned),
            ],
            NodeType::Group => Vec::new(),
        };
        let max_lines = ((h - 2.0 * pad) / line_height).floor().max(0.0) as usize;
        for (index, text) in lines.iter().take(max_lines).enumerate() {
            let baseline = y + pad + size * 0.82 + line_height * index as f32;
            let clipped = truncate_to_width(raster, Weight::Regular, text, size, max_width);
            raster.draw_text(
                Weight::Regular,
                &clipped,
                size,
                x + pad,
                baseline,
                self.theme.foreground,
                Some(clip),
            );
        }
    }

    fn edge_labels(&self, raster: &mut Raster) {
        for edge in &self.canvas.edges {
            let Some(label) = edge.label.as_deref().filter(|label| !label.is_empty()) else {
                continue;
            };
            let (Some(from), Some(to)) = (
                self.canvas
                    .nodes
                    .iter()
                    .find(|node| node.id == edge.from_node),
                self.canvas
                    .nodes
                    .iter()
                    .find(|node| node.id == edge.to_node),
            ) else {
                continue;
            };
            let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
            let from_side = edge
                .from_side
                .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
            let to_side = edge
                .to_side
                .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
            let mid = self.px(edge_path(&from_rect, from_side, &to_rect, to_side).midpoint());
            let size = EDGE_LABEL_SIZE as f32 * self.ratio;
            let line = EDGE_LABEL_LINE as f32 * self.ratio;
            let pad = EDGE_LABEL_PADDING as f32 * self.ratio;
            let width = raster.measure(Weight::Regular, label, size);
            let (w, h) = (width + pad * 2.0, line + pad * 2.0);
            let (x, y) = (mid.0 - w / 2.0, mid.1 - h / 2.0);
            raster.fill_rounded(
                x,
                y,
                w,
                h,
                LABEL_RADIUS as f32 * self.ratio,
                self.theme.panel_alt,
                1.0,
                Some(&self.clip),
            );
            let baseline = y + pad + (line - size) / 2.0 + size * 0.82;
            raster.draw_text(
                Weight::Regular,
                label,
                size,
                x + pad,
                baseline,
                self.theme.foreground,
                Some(&self.clip),
            );
        }
    }
}

/// Cuts `text` so it fits `width`, adding an ellipsis when truncated.
fn truncate_to_width(raster: &Raster, weight: Weight, text: &str, size: f32, width: f32) -> String {
    if raster.measure(weight, text, size) <= width || text.is_empty() {
        return text.to_owned();
    }
    let mut cut = String::new();
    for ch in text.chars() {
        let candidate = format!("{cut}{ch}…");
        if raster.measure(weight, &candidate, size) > width && !cut.is_empty() {
            break;
        }
        cut.push(ch);
    }
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::{MAX_PIXELS, MIN_DOT_SPACING, export_ratio, grid_spacing};

    #[test]
    fn a_large_canvas_is_bounded_in_side_and_pixels() {
        let small = export_ratio(400.0, 300.0);
        assert!((small - 1.0).abs() < f64::EPSILON);

        let wide = export_ratio(100_000.0, 10.0);
        assert!(100_000.0 * wide <= 16384.0 + 0.001);

        let huge = export_ratio(1_000_000.0, 1_000_000.0);
        let pixels = 1_000_000.0 * huge * 1_000_000.0 * huge;
        assert!(pixels <= MAX_PIXELS * 1.001, "{pixels}");
    }

    #[test]
    fn dot_spacing_scales_with_the_export_ratio() {
        for ratio in [1.0, 0.016, 0.001] {
            let spacing = grid_spacing(ratio);
            assert!(spacing * ratio >= MIN_DOT_SPACING);
            assert!((spacing / 2.0) * ratio < MIN_DOT_SPACING);
        }
    }
}
