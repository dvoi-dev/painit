// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The picture a canvas embedded in a note is drawn as: `![[Board.canvas]]`
//! is not a live canvas in Obsidian but a scaled picture of the cards'
//! outlines and the edges between them.
//!
//! An embed's `viewBox` is the cards' bounding box grown by 5% of its longer
//! side on every side. Every card is a rectangle with a 20-unit corner radius
//! and a 5-unit stroke of its own fill colour: groups first, then the edges,
//! then the other cards in file order. An edge is a cubic from the middle of
//! one side to the middle of the other, its control points half the distance
//! out along the sides' normals and kept within 70..150 units, with no arrow
//! heads and no labels.

use rustc_hash::FxHashMap;

use crate::settings::{Canvas, Node, NodeType, Side};

use super::{EDGE_REACH, Point, Rect, anchor, bounds, facing_side, side_normal};

/// Corner radius of a card, in canvas units.
pub const CARD_RADIUS: f64 = 20.0;
/// Stroke of a card's outline, in canvas units.
pub const CARD_STROKE: f64 = 5.0;
/// The margin round the cards, as a share of the bounding box's longer side.
pub const MARGIN: f64 = 0.05;
/// Opacity of an uncoloured card's fill.
pub const FILL_OPACITY: f32 = 0.65;
/// Opacity of a coloured card's fill.
pub const COLORED_FILL_OPACITY: f32 = 0.5;

/// One card's outline in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The card's rectangle.
    pub rect: Rect,
    /// The card's `color` as the file writes it: `"1"`..`"6"` or `#rrggbb`.
    pub color: Option<String>,
    /// Whether this is a group.
    pub group: bool,
}

/// One edge's curve in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    /// Curve start.
    pub from: Point,
    /// First control point.
    pub c1: Point,
    /// Second control point.
    pub c2: Point,
    /// Curve end.
    pub to: Point,
    /// The edge's `color` as the file writes it.
    pub color: Option<String>,
}

/// What the embed draws, in canvas units: the box the picture fits and the
/// shapes inside it, in paint order.
#[derive(Debug, Clone, PartialEq)]
pub struct Minimap {
    /// The box the picture fits.
    pub view: Rect,
    /// The edges' stroke width, in canvas units.
    pub edge_width: f64,
    /// Groups, in file order: painted under everything.
    pub groups: Vec<Card>,
    /// Edges, painted over the groups.
    pub edges: Vec<Curve>,
    /// The other cards, in file order: painted over the edges.
    pub cards: Vec<Card>,
}

impl Minimap {
    /// Returns the minimap of `canvas`, or `None` for a canvas with no cards.
    ///
    /// An edge whose card is missing is left out. One with no recorded side
    /// leaves from the side facing the other card, the way the canvas view
    /// draws it.
    #[must_use]
    pub fn of(canvas: &Canvas) -> Option<Self> {
        let bounds = bounds(&canvas.nodes)?;
        let padding = MARGIN * bounds.width.max(bounds.height);
        let view = Rect::new(
            bounds.x - padding,
            bounds.y - padding,
            bounds.width + 2.0 * padding,
            bounds.height + 2.0 * padding,
        );
        let card = |node: &Node| Card {
            rect: Rect::of(node),
            color: node.color.clone().filter(|color| !color.is_empty()),
            group: node.kind == NodeType::Group,
        };
        let groups = canvas
            .nodes
            .iter()
            .filter(|node| node.kind == NodeType::Group)
            .map(card)
            .collect();
        let cards = canvas
            .nodes
            .iter()
            .filter(|node| node.kind != NodeType::Group)
            .map(card)
            .collect();
        // One pass over the nodes keeps large canvases linear instead of
        // scanning every node for every edge.
        let mut node_by_id: FxHashMap<&str, &Node> = FxHashMap::default();
        for node in &canvas.nodes {
            node_by_id.entry(node.id.as_str()).or_insert(node);
        }
        let edges = canvas
            .edges
            .iter()
            .filter_map(|edge| {
                let from = *node_by_id.get(edge.from_node.as_str())?;
                let to = *node_by_id.get(edge.to_node.as_str())?;
                let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
                let from_side = edge
                    .from_side
                    .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
                let to_side = edge
                    .to_side
                    .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
                Some(curve(
                    anchor(&from_rect, from_side),
                    from_side,
                    anchor(&to_rect, to_side),
                    to_side,
                    edge.color.clone().filter(|color| !color.is_empty()),
                ))
            })
            .collect();
        Some(Self {
            view,
            edge_width: (2.0 * padding).sqrt(),
            groups,
            edges,
            cards,
        })
    }

    /// Returns the scale and offset that fit the view into a `width` by
    /// `height` box (an SVG's `xMidYMid meet`).
    #[must_use]
    pub fn fit(&self, width: f64, height: f64) -> (f64, Point) {
        let scale = (width / self.view.width).min(height / self.view.height);
        if !scale.is_finite() {
            // A zero-area view has no aspect to meet; keep the transform finite
            // instead of dividing by zero.
            return (0.0, Point::new(width / 2.0, height / 2.0));
        }
        let offset = Point::new(
            (width - self.view.width * scale) / 2.0,
            (height - self.view.height * scale) / 2.0,
        );
        (scale, offset)
    }
}

/// Returns the picture's height in a box `width` wide: the view's aspect at
/// that width less the padding round it, the padding added back, and no more
/// than `max`.
#[must_use]
pub fn picture_height(view: &Rect, width: f64, padding: f64, max: f64) -> f64 {
    let inner = (width - 2.0 * padding).max(0.0);
    let height = if view.width > 0.0 {
        inner * view.height / view.width
    } else {
        0.0
    };
    (height + 2.0 * padding).min(max)
}

/// Returns the curve between two anchors, less the canvas view's 7-unit inset,
/// so the minimap's ends sit on the cards' edges.
fn curve(a: Point, from_side: Side, b: Point, to_side: Side, color: Option<String>) -> Curve {
    let normal_a = side_normal(from_side);
    let normal_b = side_normal(to_side);
    let reach = (a.distance(b) * 0.5).clamp(EDGE_REACH.0, EDGE_REACH.1);
    Curve {
        from: a,
        c1: Point::new(a.x + normal_a.x * reach, a.y + normal_a.y * reach),
        c2: Point::new(b.x + normal_b.x * reach, b.y + normal_b.y * reach),
        to: b,
        color,
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index their own fixed fixtures"
)]
mod tests {
    use super::{Minimap, Rect, picture_height};
    use crate::canvas::Point;
    use crate::settings::Canvas;

    fn canvas(json: &str) -> Canvas {
        Canvas::from_json(json).expect("a canvas fixture")
    }

    const BOARD: &str = r#"{"nodes":[
        {"id":"g1","type":"group","x":-60,"y":-60,"width":760,"height":420,"label":"Group"},
        {"id":"t1","type":"text","x":0,"y":0,"width":250,"height":60,"text":"Text card"},
        {"id":"t2","type":"text","x":400,"y":0,"width":250,"height":120,"text":"x","color":"4"},
        {"id":"f1","type":"file","x":0,"y":160,"width":300,"height":160,"file":"Other.md"},
        {"id":"l1","type":"link","x":400,"y":200,"width":250,"height":100,"url":"https://example.com"}],
      "edges":[{"id":"e1","fromNode":"t1","fromSide":"right","toNode":"t2","toSide":"left","label":"edge"}]}"#;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_view_is_the_bounds_grown_by_a_twentieth_of_the_longer_side() {
        let minimap = Minimap::of(&canvas(BOARD)).expect("a picture");
        assert_eq!(minimap.view, Rect::new(-98.0, -98.0, 836.0, 496.0));
        let small = canvas(
            r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":100,"height":40,"text":"A"},
            {"id":"b","type":"text","x":200,"y":0,"width":100,"height":40,"text":"B"}],
            "edges":[{"id":"e","fromNode":"a","fromSide":"right","toNode":"b","toSide":"left"}]}"#,
        );
        let small = Minimap::of(&small).expect("a picture");
        assert_eq!(small.view, Rect::new(-15.0, -15.0, 330.0, 70.0));
        assert!(close(minimap.edge_width, 8.7178), "{}", minimap.edge_width);
        assert!(close(small.edge_width, 5.47723), "{}", small.edge_width);
        let edge = &small.edges[0];
        assert_eq!(
            (edge.from, edge.c1, edge.c2, edge.to),
            (
                Point::new(100.0, 20.0),
                Point::new(170.0, 20.0),
                Point::new(130.0, 20.0),
                Point::new(200.0, 20.0)
            )
        );
    }

    #[test]
    fn the_board_edge_reaches_half_its_length() {
        let minimap = Minimap::of(&canvas(BOARD)).expect("a picture");
        let edge = &minimap.edges[0];
        assert_eq!(edge.from, Point::new(250.0, 30.0));
        assert!(close(edge.c1.x, 326.485_292_703_891_8) && close(edge.c1.y, 30.0));
        assert!(close(edge.c2.x, 323.514_707_296_108_2) && close(edge.c2.y, 60.0));
        assert_eq!(edge.to, Point::new(400.0, 60.0));
    }

    #[test]
    fn groups_paint_first_and_cards_keep_their_order_and_colours() {
        let minimap = Minimap::of(&canvas(BOARD)).expect("a picture");
        assert_eq!(minimap.groups.len(), 1);
        assert!(minimap.groups[0].group);
        assert_eq!(
            minimap.groups[0].rect,
            Rect::new(-60.0, -60.0, 760.0, 420.0)
        );
        let colors: Vec<_> = minimap
            .cards
            .iter()
            .map(|card| card.color.as_deref())
            .collect();
        assert_eq!(colors, vec![None, Some("4"), None, None]);
        assert_eq!(minimap.cards[2].rect, Rect::new(0.0, 160.0, 300.0, 160.0));
    }

    #[test]
    fn no_cards_no_picture_and_dangling_edges_are_dropped() {
        assert!(Minimap::of(&canvas(r#"{"nodes":[],"edges":[]}"#)).is_none());
        let canvas = canvas(
            r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":100,"height":100,"text":"A"}],
            "edges":[{"id":"e","fromNode":"a","toNode":"gone"}]}"#,
        );
        assert_eq!(Minimap::of(&canvas).expect("a picture").edges, Vec::new());
    }

    #[test]
    fn a_zero_area_board_fits_without_a_non_finite_scale() {
        let canvas = canvas(
            r#"{"nodes":[{"id":"a","type":"text","x":10,"y":20,"width":0,"height":0,"text":"A"}],
            "edges":[]}"#,
        );
        let minimap = Minimap::of(&canvas).expect("a picture");
        assert_eq!(minimap.view.width, 0.0);
        assert_eq!(minimap.view.height, 0.0);
        let (scale, offset) = minimap.fit(100.0, 50.0);
        assert!(scale.is_finite());
        assert_eq!(scale, 0.0);
        assert_eq!(offset, Point::new(50.0, 25.0));
    }

    #[test]
    fn the_picture_fits_the_width_up_to_the_maximum() {
        let board = Rect::new(-98.0, -98.0, 836.0, 496.0);
        assert_eq!(picture_height(&board, 700.0, 4.0, 400.0), 400.0);
        let wide = Rect::new(-150.0, -150.0, 3300.0, 400.0);
        assert!((picture_height(&wide, 700.0, 4.0, 400.0) - 91.88).abs() < 0.05);
        let minimap = Minimap::of(&canvas(BOARD)).expect("a picture");
        let (scale, offset) = minimap.fit(692.0, 392.0);
        assert!(close(scale, 392.0 / 496.0));
        assert!(close(offset.y, 0.0));
        assert!(close(offset.x, (692.0 - 836.0 * scale) / 2.0));
    }
}
