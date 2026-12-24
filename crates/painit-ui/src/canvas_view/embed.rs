//! The picture a `![[Board.canvas]]` embed draws in a note.
//!
//! An embed draws a canvas as a scaled outline of its groups, edges, and
//! cards rather than as a live canvas. `painit_core::canvas::minimap` computes
//! the shapes and their view box; this module lays the picture out at the
//! available width (up to [`EMBED_MAX_HEIGHT`]) and paints it in the reading
//! view's theme.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    reason = "GPUI coordinates are f32 pixels while canvas geometry is f64, and the embed's bounds are non-negative and bounded"
)]

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Corners, Edges, Element, ElementId, GlobalElementId,
    Hsla, InspectorElementId, IntoElement, LayoutId, PathBuilder, Pixels, Style, Window, fill,
    point, px, relative, size,
};
use painit_core::canvas::minimap::{
    CARD_RADIUS, CARD_STROKE, COLORED_FILL_OPACITY, Card, FILL_OPACITY, Minimap, picture_height,
};
use painit_core::canvas::{Color, Point as CanvasPoint};

use super::parse_canvas;
use crate::theme::Theme;

/// Margin between the embed box and the canvas picture, in pixels.
pub(crate) const EMBED_PADDING: f64 = 4.0;
/// Tallest the embed is allowed to grow, in pixels.
pub(crate) const EMBED_MAX_HEIGHT: f64 = 400.0;
/// Width used when the parent offers no definite width.
const FALLBACK_WIDTH: f32 = 600.0;

/// The shapes of a `.canvas` source, or `None` when it has no cards or cannot
/// be parsed.
pub(crate) fn minimap_of(source: &str) -> Option<Minimap> {
    Minimap::of(&parse_canvas(source).ok()?)
}

/// The picture of those shapes.
pub(crate) fn minimap_element(minimap: &Minimap, theme: Theme) -> AnyElement {
    EmbedElement {
        minimap: minimap.clone(),
        theme,
    }
    .into_any_element()
}

#[derive(Debug)]
struct EmbedElement {
    minimap: Minimap,
    theme: Theme,
}

impl Element for EmbedElement {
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
        let mut style = Style {
            flex_shrink: 0.0,
            ..Style::default()
        };
        style.size.width = relative(1.0).into();
        let view = self.minimap.view;
        let id = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known
                .width
                .map(f32::from)
                .or_else(|| match available.width {
                    AvailableSpace::Definite(width) => Some(f32::from(width)),
                    AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
                })
                .unwrap_or(FALLBACK_WIDTH)
                .max(1.0);
            let height =
                picture_height(&view, f64::from(width), EMBED_PADDING, EMBED_MAX_HEIGHT) as f32;
            size(px(width), px(height))
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let theme = self.theme;
        let minimap = &self.minimap;
        let padding = 2.0 * EMBED_PADDING;
        let inner_width = (f64::from(bounds.size.width) - padding).max(0.0);
        let inner_height = (f64::from(bounds.size.height) - padding).max(0.0);
        let (scale, offset) = minimap.fit(inner_width, inner_height);
        let origin = bounds.origin;
        let view = minimap.view;
        let x_base = EMBED_PADDING + offset.x;
        let y_base = EMBED_PADDING + offset.y;
        let map = |at: CanvasPoint| {
            point(
                origin.x + px((at.x - view.x).mul_add(scale, x_base) as f32),
                origin.y + px((at.y - view.y).mul_add(scale, y_base) as f32),
            )
        };

        for card in minimap.groups.iter().chain(minimap.cards.iter()) {
            let top_left = map(CanvasPoint::new(card.rect.x, card.rect.y));
            let rect = Bounds::new(
                top_left,
                size(
                    px((card.rect.width * scale) as f32),
                    px((card.rect.height * scale) as f32),
                ),
            );
            let (base, opacity) = card_color(card, theme);
            let mut tint = base;
            tint.a *= opacity;
            let mut quad = fill(rect, tint);
            quad.corner_radii = Corners::all(px((CARD_RADIUS * scale) as f32));
            quad.border_widths = Edges::all(px((CARD_STROKE * scale) as f32));
            quad.border_color = base;
            window.paint_quad(quad);
        }
        let edge_width = px((minimap.edge_width * scale) as f32);
        for curve in &minimap.edges {
            let color = parsed_color(curve.color.as_deref(), theme, theme.border);
            let mut builder = PathBuilder::stroke(edge_width);
            builder.move_to(map(curve.from));
            builder.cubic_bezier_to(map(curve.to), map(curve.c1), map(curve.c2));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
    }
}

fn card_color(card: &Card, theme: Theme) -> (Hsla, f32) {
    if card.color.is_none() {
        (parsed_color(None, theme, theme.muted), FILL_OPACITY)
    } else {
        (
            parsed_color(card.color.as_deref(), theme, theme.muted),
            COLORED_FILL_OPACITY,
        )
    }
}

fn parsed_color(value: Option<&str>, theme: Theme, fallback: Hsla) -> Hsla {
    match Color::parse(value) {
        Color::Default => fallback,
        Color::Preset(preset) => match preset {
            1 => theme.danger,
            2 | 3 => theme.warning,
            4 => theme.success,
            5 => theme.info,
            _ => theme.accent,
        },
        Color::Hex(value) => gpui::rgb(value).into(),
    }
}
