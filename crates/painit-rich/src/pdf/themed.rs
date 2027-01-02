//! "Adapt to theme": a page recoloured for a dark theme.
//!
//! In a dark theme the page's own ground becomes the view's
//! `--pdf-background` (`#1C1C1C`); every colour the content draws keeps its
//! hue and saturation and has its HSL lightness turned over —
//! black text 255, grey `#666666` 153, the `#808080` fill 127, pure red and
//! blue unchanged, `#008000` green `(127, 255, 127)`; and an image is left
//! as it is. An image mask (`/ImageMask true`, a stencil) is not an image in
//! that sense: it is painted with the content's own fill colour, which is
//! turned over like any other colour of the page, so it is left out of the
//! image boxes. Turning lightness over with hue and saturation kept is adding
//! `1 - max - min` to every channel, which is what [`invert_lightness`] does.
//! In the light theme the toggle changes nothing.

use hayro::hayro_interpret::hayro_syntax::page::Page;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::kurbo::{Affine, BezPath, Point, Rect};
use hayro::vello_cpu::Pixmap;

use crate::pdf::Bitmap;

/// How a page is recoloured: the ground it is drawn on, as straight RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Theming {
    pub background: [u8; 3],
}

/// One colour with its HSL lightness turned over, hue and saturation kept.
pub fn invert_lightness(rgb: [u8; 3]) -> [u8; 3] {
    let max = i32::from(*rgb.iter().max().unwrap_or(&0));
    let min = i32::from(*rgb.iter().min().unwrap_or(&0));
    let shift = 255 - max - min;
    rgb.map(|c| (i32::from(c) + shift).clamp(0, 255) as u8)
}

#[derive(Default)]
struct ImageDevice {
    areas: Vec<[f32; 4]>,
}

impl<'a> Device<'a> for ImageDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(
        &mut self,
        _: &hayro::hayro_interpret::font::GlyphRun<'_, 'a>,
        _: DrawProps<'a>,
        _: &DrawMode,
    ) {
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // A stencil mask is painted with the content's fill colour, not with
        // pixels of its own: its box holds the page's colours, which are
        // turned over, so it is not an image here.
        if matches!(image, Image::Stencil(_)) {
            return;
        }
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
            .map(|(x, y)| props.transform * Point::new(x, y));
        let xs = corners.map(|p| p.x as f32);
        let ys = corners.map(|p| p.y as f32);
        let fold = |v: [f32; 4], f: fn(f32, f32) -> f32, init: f32| v.into_iter().fold(init, f);
        self.areas.push([
            fold(xs, f32::min, f32::MAX),
            fold(ys, f32::min, f32::MAX),
            fold(xs, f32::max, f32::MIN),
            fold(ys, f32::max, f32::MIN),
        ]);
    }
}

/// Where the page draws raster images, as pixel boxes `[x0, y0, x1, y1]`
/// under `transform` (page space to pixels). Stencil-mask images are left
/// out: they paint the page's own colours.
pub(crate) fn image_areas(
    page: &Page<'_>,
    settings: &InterpreterSettings,
    transform: Affine,
    width: u32,
    height: u32,
) -> Vec<[f32; 4]> {
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        transform,
        Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
        &cache,
        page.xref(),
        settings.clone(),
    );
    let mut device = ImageDevice::default();
    interpret_page(page, &mut context, &mut device);
    device.areas
}

/// Pixels whose centre falls inside any image box, indexed row-major. Marking
/// the boxes costs `O(pixels + image area)` instead of testing every image
/// box at every pixel.
pub(crate) fn image_mask(width: u32, height: u32, images: &[[f32; 4]]) -> Vec<bool> {
    let total = (width as usize) * (height as usize);
    let mut mask = vec![false; total];
    if total == 0 {
        return mask;
    }
    for area in images {
        if area.iter().any(|value| value.is_nan()) {
            continue;
        }
        let columns = pixel_span(area[0], area[2], width);
        let rows = pixel_span(area[1], area[3], height);
        let (Some(columns), Some(rows)) = (columns, rows) else {
            continue;
        };
        let width = width as usize;
        for row in rows {
            let start = row as usize * width + columns.start as usize;
            let end = start + (columns.end - columns.start) as usize;
            mask[start..end].fill(true);
        }
    }
    mask
}

/// The pixel indices whose centres (`index + 0.5`) lie in `[start, end]`.
fn pixel_span(start: f32, end: f32, len: u32) -> Option<std::ops::Range<u32>> {
    if start.is_nan() || end.is_nan() {
        return None;
    }
    let len = len as f32;
    let first = (start - 0.5).ceil().clamp(0.0, len) as u32;
    let last = ((end - 0.5).floor() + 1.0).clamp(0.0, len) as u32;
    (first < last).then_some(first..last)
}

/// A page rendered over transparency, recoloured and laid on the ground.
pub(crate) fn recolour(
    pixmap: &Pixmap,
    width: u32,
    height: u32,
    theming: Theming,
    images: &[[f32; 4]],
) -> Bitmap {
    let bg = theming.background.map(u32::from);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    let mask = image_mask(width, height, images);
    for (ix, pixel) in pixmap.data().iter().enumerate() {
        let a = u32::from(pixel.a);
        if a == 0 {
            rgba.extend_from_slice(&[bg[0] as u8, bg[1] as u8, bg[2] as u8, 255]);
            continue;
        }
        let straight =
            [pixel.r, pixel.g, pixel.b].map(|c| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8);
        let in_image = mask.get(ix).copied().unwrap_or(false);
        let colour = if in_image {
            straight
        } else {
            invert_lightness(straight)
        };
        let mix = |c: u8, g: u32| ((u32::from(c) * a + g * (255 - a) + 127) / 255) as u8;
        rgba.extend_from_slice(&[
            mix(colour[0], bg[0]),
            mix(colour[1], bg[1]),
            mix(colour[2], bg[2]),
            255,
        ]);
    }
    Bitmap {
        width,
        height,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::{image_mask, invert_lightness, recolour};
    use crate::pdf::Theming;
    use hayro::vello_cpu::Pixmap;
    use hayro::vello_cpu::color::PremulRgba8;

    #[test]
    fn lightness_turns_over_as_observed() {
        assert_eq!(invert_lightness([0, 0, 0]), [255, 255, 255]);
        assert_eq!(invert_lightness([102, 102, 102]), [153, 153, 153]);
        assert_eq!(invert_lightness([128, 128, 128]), [127, 127, 127]);
        assert_eq!(invert_lightness([255, 0, 0]), [255, 0, 0]);
        assert_eq!(invert_lightness([0, 0, 255]), [0, 0, 255]);
        assert_eq!(invert_lightness([0, 128, 0]), [127, 255, 127]);
    }

    #[test]
    fn image_mask_marks_pixel_centres_inside_boxes() {
        let mask = image_mask(6, 4, &[[0.5, 0.5, 2.5, 1.5]]);
        for y in 0..4 {
            for x in 0..6 {
                let inside = (0..=2).contains(&x) && (0..=1).contains(&y);
                assert_eq!(mask[y * 6 + x], inside, "pixel ({x}, {y})");
            }
        }

        assert!(
            image_mask(6, 4, &[[f32::NAN, 0.0, 2.0, 1.0]])
                .iter()
                .all(|bit| !bit)
        );
        assert!(
            image_mask(6, 4, &[[-10.0, -10.0, -1.0, -1.0]])
                .iter()
                .all(|bit| !bit)
        );
        assert!(
            image_mask(
                6,
                4,
                &[[
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                    f32::INFINITY,
                    f32::INFINITY
                ]]
            )
            .iter()
            .all(|bit| *bit)
        );
    }

    #[test]
    fn recolour_leaves_image_pixels_and_inverts_the_rest() {
        let mut pixmap = Pixmap::new(4, 1);
        for pixel in pixmap.data_mut() {
            *pixel = PremulRgba8 {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            };
        }
        let bitmap = recolour(
            &pixmap,
            4,
            1,
            Theming {
                background: [0, 0, 0],
            },
            &[[1.0, 0.0, 2.5, 1.0]],
        );
        assert_eq!(&bitmap.rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&bitmap.rgba[4..8], &[255, 255, 255, 255]);
        assert_eq!(&bitmap.rgba[8..12], &[255, 255, 255, 255]);
        assert_eq!(&bitmap.rgba[12..16], &[0, 0, 0, 255]);
    }
}
