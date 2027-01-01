//! The canvas view's model, without a GUI: viewport math, the geometry of
//! cards and edges, hit testing, snapping, selection, and edit operations with
//! their undo history.
//!
//! The data is [`crate::settings::Canvas`], which already reads and writes a
//! `.canvas` file in the format's bytes; this module is everything a view needs
//! to draw it and change it. Canvas space is the space of the file's `x`, `y`,
//! `width`, and `height`; screen space is logical pixels of the view.
//!
//! Numbers marked `OBSERVE` were measured from the running app rather than
//! guessed; change the constant, not the call sites.

#![allow(
    clippy::suboptimal_flops,
    reason = "Bezier and affine formulas stay in their textbook product-sum form for readability"
)]

pub mod minimap;
pub mod options;

use std::collections::{HashSet, VecDeque};

use rustc_hash::FxHashMap;

use crate::settings::{Canvas, Edge, EndStyle, Node, NodeType, Side};

// ---- constants ---------------------------------------------------------------
// Measured behavior unless marked otherwise.

/// Snap grid in canvas units: the dot pattern's spacing at scale 1.
pub const GRID: f64 = 20.0;
/// How far one arrow key moves the selection.
pub const NUDGE: f64 = GRID;
/// How far one arrow key moves the selection with Shift held.
pub const NUDGE_LARGE: f64 = 5.0 * GRID;

/// Most undo states a canvas scene keeps, matching the workspace history cap.
const MAX_HISTORY_STEPS: usize = 100;
/// Size of a text card made with a double click (centred on the pointer).
pub const DEFAULT_CARD: (f64, f64) = (250.0, 60.0);
/// Size of a file, link, or group card made from the menus.
pub const DEFAULT_FILE_CARD: (f64, f64) = (400.0, 400.0);
/// Smallest a card can be resized to.
pub const MIN_NODE: (f64, f64) = (50.0, 50.0);
/// Lowest zoom as log2 of the scale, a scale of 1/16.
pub const ZOOM_MIN: f64 = -4.0;
/// Highest zoom as log2 of the scale, a scale of 2.
pub const ZOOM_MAX: f64 = 1.0;
/// At and below this zoom a file card's name is hidden and a card's content
/// gives way to its placeholder unless the "Zoom threshold" setting moves it.
pub const ZOOM_THRESHOLD: f64 = -1.7;
/// Zoom change per wheel pixel with Ctrl held, in log2.
pub const WHEEL_ZOOM: f64 = 1.0 / 300.0;
/// Arrow head length in canvas units; the tip sits on the card's edge.
pub const ARROW: f64 = 10.4;
/// Arrow head base width in canvas units.
pub const ARROW_WIDTH: f64 = 13.0;
/// How far outside a card's edge the curve of an edge starts.
pub const EDGE_INSET: f64 = 7.0;
/// How far the Bézier control points sit from the curve's ends: half the
/// distance between those ends, kept within these bounds.
pub const EDGE_REACH: (f64, f64) = (70.0, 150.0);
/// Edge stroke width in canvas units at scale 1.
pub const EDGE_WIDTH: f32 = 2.0;
/// Half the width of an edge's hit area in canvas units at scale 1.
pub const EDGE_HIT: f64 = 12.0;
/// Card border width in canvas units.
pub const BORDER_WIDTH: f32 = 2.0;
/// Card corner radius in canvas units.
pub const CARD_RADIUS: f64 = 8.0;
/// Resize handle hit size in screen pixels.
pub const HANDLE: f64 = 20.0;
/// How far from an edge's curve a click still hits it, in screen pixels.
pub const EDGE_TOLERANCE: f64 = 12.0;

// ---- geometry -----------------------------------------------------------------

/// A point in canvas or screen space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate.
    pub y: f64,
}

impl Point {
    /// Creates a point.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    /// Returns the Euclidean distance to `other`.
    #[must_use]
    pub fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// An axis-aligned rectangle in canvas units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// Creates a rectangle from its left, top, width, and height.
    #[must_use]
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the rectangle a canvas node occupies.
    #[must_use]
    pub const fn of(node: &Node) -> Self {
        Self::new(node.x, node.y, node.width, node.height)
    }

    /// Returns the rectangle of `width` by `height` centred on `centre`.
    #[must_use]
    pub fn from_center(centre: Point, width: f64, height: f64) -> Self {
        Self::new(
            centre.x - width / 2.0,
            centre.y - height / 2.0,
            width,
            height,
        )
    }

    /// Returns the rectangle spanned by two opposite corners.
    #[must_use]
    pub fn between(a: Point, b: Point) -> Self {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Self::new(x, y, (a.x - b.x).abs(), (a.y - b.y).abs())
    }

    /// Returns the right edge.
    #[must_use]
    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    /// Returns the bottom edge.
    #[must_use]
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    /// Returns the centre point.
    #[must_use]
    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    /// Returns whether `point` lies inside or on the rectangle.
    #[must_use]
    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.x <= self.right()
            && point.y >= self.y
            && point.y <= self.bottom()
    }

    /// Returns whether `other` lies entirely inside `self`.
    #[must_use]
    pub fn encloses(&self, other: &Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// Returns whether the two rectangles overlap with positive area.
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Returns the smallest rectangle containing both.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    /// Returns the overlap of two rectangles, `None` when they only touch.
    #[must_use]
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        if !self.intersects(other) {
            return None;
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Some(Self::new(
            x,
            y,
            self.right().min(other.right()) - x,
            self.bottom().min(other.bottom()) - y,
        ))
    }

    /// Returns the rectangle moved by `dx` and `dy`.
    #[must_use]
    pub fn translate(&self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    /// Returns the rectangle grown by `by` on every side.
    #[must_use]
    pub fn inflate(&self, by: f64) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.width + 2.0 * by,
            self.height + 2.0 * by,
        )
    }
}

/// Returns the bounding box of some nodes, `None` for none.
#[must_use]
pub fn bounds<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Option<Rect> {
    nodes.into_iter().map(Rect::of).reduce(|a, b| a.union(&b))
}

/// Returns the indices of the nodes that intersect `visible`, in z-order.
#[must_use]
pub fn visible_nodes(canvas: &Canvas, visible: &Rect) -> Vec<usize> {
    canvas
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| visible.intersects(&Rect::of(node)))
        .map(|(index, _)| index)
        .collect()
}

// ---- viewport -----------------------------------------------------------------

/// Where the view looks: the canvas point at the centre of the view and the
/// zoom as log2 of the scale, which is what the file records as `viewState`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Canvas x coordinate shown at the centre of the view.
    pub x: f64,
    /// Canvas y coordinate shown at the centre of the view.
    pub y: f64,
    /// Zoom as log2 of the scale.
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 0.0,
        }
    }
}

impl Viewport {
    /// Returns screen pixels per canvas unit.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.zoom.exp2()
    }

    /// Converts a canvas point to a screen point in a view of `size`.
    #[must_use]
    pub fn to_screen(&self, point: Point, size: (f64, f64)) -> Point {
        let scale = self.scale();
        Point::new(
            (point.x - self.x) * scale + size.0 / 2.0,
            (point.y - self.y) * scale + size.1 / 2.0,
        )
    }

    /// Converts a screen point back to canvas space.
    #[must_use]
    pub fn to_canvas(&self, point: Point, size: (f64, f64)) -> Point {
        let scale = self.scale();
        Point::new(
            (point.x - size.0 / 2.0) / scale + self.x,
            (point.y - size.1 / 2.0) / scale + self.y,
        )
    }

    /// Converts a canvas rectangle to screen space.
    #[must_use]
    pub fn rect_to_screen(&self, rect: Rect, size: (f64, f64)) -> Rect {
        let scale = self.scale();
        let origin = self.to_screen(Point::new(rect.x, rect.y), size);
        Rect::new(origin.x, origin.y, rect.width * scale, rect.height * scale)
    }

    /// Returns the canvas rectangle the view shows.
    #[must_use]
    pub fn visible(&self, size: (f64, f64)) -> Rect {
        let a = self.to_canvas(Point::new(0.0, 0.0), size);
        let b = self.to_canvas(Point::new(size.0, size.1), size);
        Rect::between(a, b)
    }

    /// Moves the view by a screen-space delta, so the content follows the
    /// pointer.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        let scale = self.scale();
        self.x -= dx / scale;
        self.y -= dy / scale;
    }

    /// Changes the zoom by `delta` in log2, keeping the canvas point under
    /// the screen point `at` fixed.
    pub fn zoom_at(&mut self, delta: f64, at: Point, size: (f64, f64)) {
        let before = self.to_canvas(at, size);
        self.zoom = (self.zoom + delta).clamp(ZOOM_MIN, ZOOM_MAX);
        let after = self.to_canvas(at, size);
        self.x += before.x - after.x;
        self.y += before.y - after.y;
    }

    /// Frames `rect` in a view of `size` with `padding` screen pixels around it.
    #[must_use]
    pub fn fit(rect: Rect, size: (f64, f64), padding: f64) -> Self {
        let available = (
            (size.0 - 2.0 * padding).max(1.0),
            (size.1 - 2.0 * padding).max(1.0),
        );
        let scale = (available.0 / rect.width.max(1.0)).min(available.1 / rect.height.max(1.0));
        let centre = rect.center();
        Self {
            x: centre.x,
            y: centre.y,
            zoom: scale.log2().clamp(ZOOM_MIN, ZOOM_MAX),
        }
    }

    /// Frames some nodes the way [`Self::fit`] frames a rectangle; `None` when
    /// there is nothing to frame.
    #[must_use]
    pub fn fit_nodes<'a>(
        nodes: impl IntoIterator<Item = &'a Node>,
        size: (f64, f64),
        padding: f64,
    ) -> Option<Self> {
        bounds(nodes).map(|rect| Self::fit(rect, size, padding))
    }

    /// Returns to the origin at scale 1.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Changes the zoom around the centre of the view, for the zoom commands
    /// that have no pointer to zoom around.
    pub fn zoom_step(&mut self, delta: f64, size: (f64, f64)) {
        let centre = Point::new(size.0 / 2.0, size.1 / 2.0);
        self.zoom_at(delta, centre, size);
    }
}

// ---- colours -----------------------------------------------------------------

/// What a node's or edge's `color` means: one of the six presets, a hex
/// colour, or the theme's default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    /// The theme's default colour.
    Default,
    /// `"1"` to `"6"`: red, orange, yellow, green, cyan, purple.
    Preset(u8),
    /// `"#rrggbb"` as `0xrrggbb`.
    Hex(u32),
}

impl Color {
    /// Parses a file colour, falling back to [`Color::Default`] for anything
    /// the format would not write.
    #[must_use]
    pub fn parse(color: Option<&str>) -> Self {
        match color {
            None | Some("") => Self::Default,
            Some(value) => match value.strip_prefix('#') {
                Some(hex) if hex.len() == 6 => {
                    u32::from_str_radix(hex, 16).map_or(Self::Default, Self::Hex)
                }
                Some(_) => Self::Default,
                None => match value.parse::<u8>() {
                    Ok(preset @ 1..=6) => Self::Preset(preset),
                    _ => Self::Default,
                },
            },
        }
    }

    /// Returns the string the file carries for this colour, `None` for the
    /// default.
    #[must_use]
    pub fn to_file(self) -> Option<String> {
        match self {
            Self::Default => None,
            Self::Preset(preset) => Some(preset.to_string()),
            Self::Hex(value) => Some(format!("#{value:06x}")),
        }
    }
}

// ---- edges ---------------------------------------------------------------------

/// A cubic Bézier from one card side to another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePath {
    /// Curve start.
    pub from: Point,
    /// First control point.
    pub c1: Point,
    /// Second control point.
    pub c2: Point,
    /// Curve end.
    pub to: Point,
}

impl EdgePath {
    /// Returns the point at parameter `t`, which is not clamped to `0..=1`.
    #[must_use]
    pub fn point_at(&self, t: f64) -> Point {
        let remaining = 1.0 - t;
        let (from_weight, c1_weight, c2_weight, to_weight) = (
            remaining * remaining * remaining,
            3.0 * remaining * remaining * t,
            3.0 * remaining * t * t,
            t * t * t,
        );
        Point::new(
            from_weight * self.from.x
                + c1_weight * self.c1.x
                + c2_weight * self.c2.x
                + to_weight * self.to.x,
            from_weight * self.from.y
                + c1_weight * self.c1.y
                + c2_weight * self.c2.y
                + to_weight * self.to.y,
        )
    }

    /// Returns `segments + 1` points along the curve, at least its two ends.
    #[must_use]
    pub fn flatten(&self, segments: usize) -> Vec<Point> {
        let segments = segments.max(1);
        #[allow(
            clippy::cast_precision_loss,
            reason = "segments is a small sample count chosen by this module"
        )]
        let count = segments as f64;
        (0..=segments)
            .map(|index| {
                #[allow(
                    clippy::cast_precision_loss,
                    reason = "index is bounded by the small sample count"
                )]
                let step = index as f64;
                self.point_at(step / count)
            })
            .collect()
    }

    /// Returns the shortest distance from `point` to the sampled curve.
    #[must_use]
    pub fn distance_to(&self, point: Point) -> f64 {
        self.flatten(32)
            .windows(2)
            .filter_map(|window| match window {
                [a, b] => Some(segment_distance(*a, *b, point)),
                _ => None,
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Returns the unit direction of travel at `t`. A degenerate curve falls
    /// back to its chord, and a curve with no extent at all to pointing right,
    /// so an arrow head is always drawable.
    #[must_use]
    pub fn tangent_at(&self, t: f64) -> Point {
        let remaining = 1.0 - t;
        let (from_weight, c1_weight, c2_weight) = (
            3.0 * remaining * remaining,
            6.0 * remaining * t,
            3.0 * t * t,
        );
        let delta = Point::new(
            from_weight * (self.c1.x - self.from.x)
                + c1_weight * (self.c2.x - self.c1.x)
                + c2_weight * (self.to.x - self.c2.x),
            from_weight * (self.c1.y - self.from.y)
                + c1_weight * (self.c2.y - self.c1.y)
                + c2_weight * (self.to.y - self.c2.y),
        );
        unit(delta)
            .or_else(|| unit(Point::new(self.to.x - self.from.x, self.to.y - self.from.y)))
            .unwrap_or(Point::new(1.0, 0.0))
    }

    /// Returns a box that contains the whole curve: the control polygon's.
    #[must_use]
    pub fn bounds(&self) -> Rect {
        [self.c1, self.c2, self.to].iter().fold(
            Rect::new(self.from.x, self.from.y, 0.0, 0.0),
            |rect, point| rect.union(&Rect::new(point.x, point.y, 0.0, 0.0)),
        )
    }

    /// Returns the curve's parametric middle, where its label sits.
    #[must_use]
    pub fn midpoint(&self) -> Point {
        self.point_at(0.5)
    }

    /// Returns the sampled curve length.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.flatten(32)
            .windows(2)
            .filter_map(|window| match window {
                [a, b] => Some(a.distance(*b)),
                _ => None,
            })
            .sum()
    }
}

/// Returns `vector` scaled to length 1, `None` for the zero vector.
fn unit(vector: Point) -> Option<Point> {
    let length = vector.x.hypot(vector.y);
    (length > f64::EPSILON).then(|| Point::new(vector.x / length, vector.y / length))
}

fn segment_distance(a: Point, b: Point, point: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length_squared = dx.mul_add(dx, dy * dy);
    let t = if length_squared > f64::EPSILON {
        (((point.x - a.x).mul_add(dx, (point.y - a.y) * dy)) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    point.distance(Point::new(a.x + t * dx, a.y + t * dy))
}

/// Returns the unit vector pointing out of a side.
#[must_use]
pub const fn side_normal(side: Side) -> Point {
    match side {
        Side::Top => Point::new(0.0, -1.0),
        Side::Right => Point::new(1.0, 0.0),
        Side::Bottom => Point::new(0.0, 1.0),
        Side::Left => Point::new(-1.0, 0.0),
    }
}

/// Returns the middle of a side of a rectangle.
#[must_use]
pub fn anchor(rect: &Rect, side: Side) -> Point {
    match side {
        Side::Top => Point::new(rect.x + rect.width / 2.0, rect.y),
        Side::Right => Point::new(rect.right(), rect.y + rect.height / 2.0),
        Side::Bottom => Point::new(rect.x + rect.width / 2.0, rect.bottom()),
        Side::Left => Point::new(rect.x, rect.y + rect.height / 2.0),
    }
}

/// Returns the side of `rect` facing `toward`, used when an edge records no
/// side and when a dragged edge end snaps.
#[must_use]
pub fn facing_side(rect: &Rect, toward: Point) -> Side {
    let centre = rect.center();
    let (dx, dy) = (toward.x - centre.x, toward.y - centre.y);
    if dx.abs() * rect.height >= dy.abs() * rect.width {
        if dx >= 0.0 { Side::Right } else { Side::Left }
    } else if dy >= 0.0 {
        Side::Bottom
    } else {
        Side::Top
    }
}

/// Returns the curve between two cards, leaving and arriving along the sides'
/// normals.
#[must_use]
pub fn edge_path(from: &Rect, from_side: Side, to: &Rect, to_side: Side) -> EdgePath {
    edge_path_points(
        anchor(from, from_side),
        from_side,
        anchor(to, to_side),
        to_side,
    )
}

/// Returns the curve between two anchors on card edges or free points.
#[must_use]
pub fn edge_path_points(a: Point, from_side: Side, b: Point, to_side: Side) -> EdgePath {
    let normal_a = side_normal(from_side);
    let normal_b = side_normal(to_side);
    let from = Point::new(a.x + normal_a.x * EDGE_INSET, a.y + normal_a.y * EDGE_INSET);
    let to = Point::new(b.x + normal_b.x * EDGE_INSET, b.y + normal_b.y * EDGE_INSET);
    let reach = (from.distance(to) * 0.5).clamp(EDGE_REACH.0, EDGE_REACH.1);
    EdgePath {
        from,
        c1: Point::new(from.x + normal_a.x * reach, from.y + normal_a.y * reach),
        c2: Point::new(to.x + normal_b.x * reach, to.y + normal_b.y * reach),
        to,
    }
}

/// Returns the straight stub between a card's edge and the start of the curve,
/// drawn when that end carries no arrow.
#[must_use]
pub fn edge_stub(anchor: Point, side: Side) -> (Point, Point) {
    let normal = side_normal(side);
    (
        anchor,
        Point::new(
            anchor.x + normal.x * EDGE_INSET,
            anchor.y + normal.y * EDGE_INSET,
        ),
    )
}

/// Returns the three corners of an arrow head with its tip at `tip`, pointing
/// along `direction`, and `length` long.
#[must_use]
pub fn arrow_head(tip: Point, direction: Point, length: f64) -> [Point; 3] {
    let half = length * ARROW_WIDTH / ARROW / 2.0;
    let base = Point::new(
        direction.x.mul_add(-length, tip.x),
        direction.y.mul_add(-length, tip.y),
    );
    let perpendicular = Point::new(-direction.y, direction.x);
    [
        tip,
        Point::new(
            perpendicular.x.mul_add(half, base.x),
            perpendicular.y.mul_add(half, base.y),
        ),
        Point::new(
            perpendicular.x.mul_add(-half, base.x),
            perpendicular.y.mul_add(-half, base.y),
        ),
    ]
}

/// Returns which ends of an edge carry an arrow, with the defaults
/// applied.
#[must_use]
pub fn edge_ends(edge: &Edge) -> (EndStyle, EndStyle) {
    (
        edge.from_end.unwrap_or(EndStyle::None),
        edge.to_end.unwrap_or(EndStyle::Arrow),
    )
}

// ---- hit testing --------------------------------------------------------------

/// Returns the topmost node under `point`; a card wins over a group.
#[must_use]
pub fn hit_node(canvas: &Canvas, point: Point) -> Option<usize> {
    let card = canvas
        .nodes
        .iter()
        .enumerate()
        .rev()
        .find(|(_, node)| node.kind != NodeType::Group && Rect::of(node).contains(point))
        .map(|(index, _)| index);
    card.or_else(|| {
        canvas
            .nodes
            .iter()
            .enumerate()
            .rev()
            .find(|(_, node)| node.kind == NodeType::Group && Rect::of(node).contains(point))
            .map(|(index, _)| index)
    })
}

/// Returns the edge whose curve passes within `tolerance` canvas units of
/// `point`; the nearest when several do.
#[must_use]
pub fn hit_edge(canvas: &Canvas, point: Point, tolerance: f64) -> Option<usize> {
    let mut node_by_id: FxHashMap<&str, &Node> = FxHashMap::default();
    for node in &canvas.nodes {
        node_by_id.entry(node.id.as_str()).or_insert(node);
    }
    let mut best: Option<(usize, f64)> = None;
    for (index, edge) in canvas.edges.iter().enumerate() {
        let (Some(from), Some(to)) = (
            node_by_id.get(edge.from_node.as_str()).copied(),
            node_by_id.get(edge.to_node.as_str()).copied(),
        ) else {
            continue;
        };
        let path = edge_path_for(from, to, edge);
        let distance = path.distance_to(point);
        if distance <= tolerance && best.is_none_or(|(_, nearest)| distance < nearest) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Returns the curve of an edge whose ends both resolve to nodes.
#[must_use]
pub fn resolved_edge_path(canvas: &Canvas, edge: &Edge) -> Option<EdgePath> {
    let from = canvas.nodes.iter().find(|node| node.id == edge.from_node)?;
    let to = canvas.nodes.iter().find(|node| node.id == edge.to_node)?;
    Some(edge_path_for(from, to, edge))
}

/// Returns the curve of an edge between two nodes it already resolved to.
fn edge_path_for(from: &Node, to: &Node, edge: &Edge) -> EdgePath {
    let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
    let from_side = edge
        .from_side
        .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
    let to_side = edge
        .to_side
        .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
    edge_path(&from_rect, from_side, &to_rect, to_side)
}

/// Returns the indices of the nodes a marquee selects: those it intersects.
#[must_use]
pub fn nodes_in(canvas: &Canvas, marquee: &Rect) -> Vec<usize> {
    canvas
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| marquee.intersects(&Rect::of(node)))
        .map(|(index, _)| index)
        .collect()
}

/// Returns the indices of the nodes wholly inside a group, which move with it.
#[must_use]
pub fn group_members(canvas: &Canvas, group: usize) -> Vec<usize> {
    let Some(node) = canvas.nodes.get(group) else {
        return Vec::new();
    };
    let group_rect = Rect::of(node);
    canvas
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, other)| *index != group && group_rect.encloses(&Rect::of(other)))
        .map(|(index, _)| index)
        .collect()
}

// ---- resize handles -------------------------------------------------------------

/// One of the eight resize handles around a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Handle {
    /// Top edge.
    Top,
    /// Right edge.
    Right,
    /// Bottom edge.
    Bottom,
    /// Left edge.
    Left,
    /// Top-left corner.
    TopLeft,
    /// Top-right corner.
    TopRight,
    /// Bottom-left corner.
    BottomLeft,
    /// Bottom-right corner.
    BottomRight,
}

impl Handle {
    /// All handles, in a stable order.
    pub const ALL: [Self; 8] = [
        Self::Top,
        Self::Right,
        Self::Bottom,
        Self::Left,
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    /// Returns the handle's point on a rectangle.
    #[must_use]
    pub fn position(self, rect: &Rect) -> Point {
        let (centre_x, centre_y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        match self {
            Self::Top => Point::new(centre_x, rect.y),
            Self::Right => Point::new(rect.right(), centre_y),
            Self::Bottom => Point::new(centre_x, rect.bottom()),
            Self::Left => Point::new(rect.x, centre_y),
            Self::TopLeft => Point::new(rect.x, rect.y),
            Self::TopRight => Point::new(rect.right(), rect.y),
            Self::BottomLeft => Point::new(rect.x, rect.bottom()),
            Self::BottomRight => Point::new(rect.right(), rect.bottom()),
        }
    }

    /// Moves the handle's side or sides by a canvas-space delta, keeping the
    /// opposite side still and the rectangle at least `min`.
    #[must_use]
    pub fn resize(self, rect: &Rect, dx: f64, dy: f64, min: (f64, f64)) -> Rect {
        let mut out = *rect;
        if self.moves_left() {
            let x = (rect.x + dx).min(rect.right() - min.0);
            out.width = rect.right() - x;
            out.x = x;
        }
        if self.moves_right() {
            out.width = (rect.width + dx).max(min.0);
        }
        if self.moves_top() {
            let y = (rect.y + dy).min(rect.bottom() - min.1);
            out.height = rect.bottom() - y;
            out.y = y;
        }
        if self.moves_bottom() {
            out.height = (rect.height + dy).max(min.1);
        }
        out
    }

    /// Returns whether the handle moves the left side.
    #[must_use]
    pub const fn moves_left(self) -> bool {
        matches!(self, Self::Left | Self::TopLeft | Self::BottomLeft)
    }

    /// Returns whether the handle moves the right side.
    #[must_use]
    pub const fn moves_right(self) -> bool {
        matches!(self, Self::Right | Self::TopRight | Self::BottomRight)
    }

    /// Returns whether the handle moves the top side.
    #[must_use]
    pub const fn moves_top(self) -> bool {
        matches!(self, Self::Top | Self::TopLeft | Self::TopRight)
    }

    /// Returns whether the handle moves the bottom side.
    #[must_use]
    pub const fn moves_bottom(self) -> bool {
        matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight)
    }
}

/// Returns the handle under a screen point for a rectangle in screen space.
#[must_use]
pub fn hit_handle(screen_rect: &Rect, point: Point, size: f64) -> Option<Handle> {
    Handle::ALL.into_iter().find(|handle| {
        let centre = handle.position(screen_rect);
        (point.x - centre.x).abs() <= size / 2.0 && (point.y - centre.y).abs() <= size / 2.0
    })
}

// ---- snapping and ids -----------------------------------------------------------

/// Rounds a coordinate to the grid.
#[must_use]
pub fn snap(value: f64) -> f64 {
    (value / GRID).round() * GRID
}

/// Rounds a point to the grid.
#[must_use]
pub fn snap_point(point: Point) -> Point {
    Point::new(snap(point.x), snap(point.y))
}

/// Returns a fresh 16-hex-digit id.
#[must_use]
pub fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos()),
    );
    format!("{:016x}", hasher.finish())
}

// ---- selection ----------------------------------------------------------------

/// What is selected, by id so it survives reordering and reloads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    /// Selected node ids.
    pub nodes: Vec<String>,
    /// Selected edge ids.
    pub edges: Vec<String>,
}

impl Selection {
    /// Returns whether nothing is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    /// Clears the selection.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.edges.clear();
    }

    /// Returns a selection holding only one node.
    #[must_use]
    pub fn only_node(id: &str) -> Self {
        Self {
            nodes: vec![id.to_owned()],
            edges: Vec::new(),
        }
    }

    /// Returns a selection holding only one edge.
    #[must_use]
    pub fn only_edge(id: &str) -> Self {
        Self {
            nodes: Vec::new(),
            edges: vec![id.to_owned()],
        }
    }

    /// Returns whether a node is selected.
    #[must_use]
    pub fn has_node(&self, id: &str) -> bool {
        self.nodes.iter().any(|node| node == id)
    }

    /// Returns whether an edge is selected.
    #[must_use]
    pub fn has_edge(&self, id: &str) -> bool {
        self.edges.iter().any(|edge| edge == id)
    }

    /// Adds or removes a node, as a shift-click does.
    pub fn toggle_node(&mut self, id: &str) {
        if let Some(index) = self.nodes.iter().position(|node| node == id) {
            self.nodes.remove(index);
        } else {
            self.nodes.push(id.to_owned());
        }
    }

    /// Adds or removes an edge, as a shift-click does.
    pub fn toggle_edge(&mut self, id: &str) {
        if let Some(index) = self.edges.iter().position(|edge| edge == id) {
            self.edges.remove(index);
        } else {
            self.edges.push(id.to_owned());
        }
    }

    /// Drops ids the canvas no longer has.
    pub fn retain_present(&mut self, canvas: &Canvas) {
        self.nodes
            .retain(|id| canvas.nodes.iter().any(|node| &node.id == id));
        self.edges
            .retain(|id| canvas.edges.iter().any(|edge| &edge.id == id));
    }
}

// ---- edit operations with history ------------------------------------------------

/// The canvas being edited: the data, what is selected, and an undo history of
/// whole snapshots.
///
/// Drags call the mutators every frame and [`Scene::commit`] once at the end,
/// so one drag is one undo step.
#[derive(Debug, Clone)]
pub struct Scene {
    /// The canvas data.
    pub canvas: Canvas,
    /// What is selected.
    pub selection: Selection,
    undo: VecDeque<Canvas>,
    redo: VecDeque<Canvas>,
    /// The state the last `commit` started from, set by `begin`.
    pending: Option<Canvas>,
    /// Whether the canvas differs from what was last saved.
    dirty: bool,
}

impl Scene {
    /// Creates a scene around `canvas` with an empty history.
    #[must_use]
    pub fn new(canvas: Canvas) -> Self {
        Self {
            canvas,
            selection: Selection::default(),
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            pending: None,
            dirty: false,
        }
    }

    /// Takes new data after the file changed on disk, keeping the parts of the
    /// selection that still apply and forgetting the history.
    pub fn reload(&mut self, canvas: Canvas) {
        self.canvas = canvas;
        self.selection.retain_present(&self.canvas);
        self.undo.clear();
        self.redo.clear();
        self.pending = None;
        self.dirty = false;
    }

    /// Returns whether the canvas differs from what was last saved.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Marks the canvas as saved.
    pub const fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// Marks the canvas as needing a save without closing an undo step, for a
    /// text card being typed into.
    pub const fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Marks the start of an operation. Calling this twice without a
    /// [`Self::commit`] keeps the first snapshot.
    pub fn begin(&mut self) {
        if self.pending.is_none() {
            self.pending = Some(self.canvas.clone());
        }
    }

    /// Records the operation since [`Self::begin`] as one undo step, if it
    /// changed anything.
    pub fn commit(&mut self) {
        if let Some(before) = self.pending.take()
            && before != self.canvas
        {
            push_history(&mut self.undo, before);
            self.redo.clear();
            self.dirty = true;
        }
    }

    /// Runs `edit` between [`Self::begin`] and [`Self::commit`].
    pub fn edit(&mut self, edit: impl FnOnce(&mut Canvas)) {
        self.begin();
        edit(&mut self.canvas);
        self.commit();
    }

    /// Returns whether an undo step is available.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Returns whether a redo step is available.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Returns how many undo steps remain.
    #[must_use]
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Returns how many redo steps remain.
    #[must_use]
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Undoes one step, returning whether one was taken.
    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop_back() else {
            return false;
        };
        self.pending = None;
        push_history(&mut self.redo, std::mem::replace(&mut self.canvas, before));
        self.selection.retain_present(&self.canvas);
        self.dirty = true;
        true
    }

    /// Redoes one step, returning whether one was taken.
    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop_back() else {
            return false;
        };
        self.pending = None;
        push_history(&mut self.undo, std::mem::replace(&mut self.canvas, after));
        self.selection.retain_present(&self.canvas);
        self.dirty = true;
        true
    }

    // ---- lookups ----

    /// Returns a node's index by id.
    #[must_use]
    pub fn node_index(&self, id: &str) -> Option<usize> {
        self.canvas.nodes.iter().position(|node| node.id == id)
    }

    /// Returns a node by id.
    #[must_use]
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.canvas.nodes.iter().find(|node| node.id == id)
    }

    /// Returns a mutable node by id.
    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        self.canvas.nodes.iter_mut().find(|node| node.id == id)
    }

    /// Returns an edge by id.
    #[must_use]
    pub fn edge(&self, id: &str) -> Option<&Edge> {
        self.canvas.edges.iter().find(|edge| edge.id == id)
    }

    /// Returns a mutable edge by id.
    pub fn edge_mut(&mut self, id: &str) -> Option<&mut Edge> {
        self.canvas.edges.iter_mut().find(|edge| edge.id == id)
    }

    /// Returns the bounding box of the selected nodes.
    #[must_use]
    pub fn selection_bounds(&self) -> Option<Rect> {
        bounds(self.selection.nodes.iter().filter_map(|id| self.node(id)))
    }

    // ---- mutators (call between `begin` and `commit`) ----

    /// Adds a node on top and selects it; returns its id.
    pub fn add_node(&mut self, node: Node) -> String {
        let id = node.id.clone();
        self.canvas.nodes.push(node);
        self.selection = Selection::only_node(&id);
        id
    }

    /// Adds a default-sized text card with its top-left at `at`.
    pub fn add_text_card(&mut self, at: Point, text: &str) -> String {
        let mut node = Node::new(
            new_id(),
            NodeType::Text,
            at.x,
            at.y,
            DEFAULT_CARD.0,
            DEFAULT_CARD.1,
        );
        node.text = Some(text.to_owned());
        self.add_node(node)
    }

    /// Adds a card embedding a vault file.
    pub fn add_file_card(&mut self, at: Point, file: &str, subpath: Option<&str>) -> String {
        let mut node = Node::new(
            new_id(),
            NodeType::File,
            at.x,
            at.y,
            DEFAULT_FILE_CARD.0,
            DEFAULT_FILE_CARD.1,
        );
        node.file = Some(file.to_owned());
        node.subpath = subpath.map(str::to_owned);
        self.add_node(node)
    }

    /// Adds a card showing a web page.
    pub fn add_link_card(&mut self, at: Point, url: &str) -> String {
        let mut node = Node::new(
            new_id(),
            NodeType::Link,
            at.x,
            at.y,
            DEFAULT_FILE_CARD.0,
            DEFAULT_FILE_CARD.1,
        );
        node.url = Some(url.to_owned());
        self.add_node(node)
    }

    /// Adds a group around `rect`, beneath every card, since groups are
    /// ordered first.
    pub fn add_group(&mut self, rect: Rect, label: Option<&str>) -> String {
        let mut node = Node::new(
            new_id(),
            NodeType::Group,
            rect.x,
            rect.y,
            rect.width,
            rect.height,
        );
        node.label = Some(label.unwrap_or("Untitled group").to_owned());
        let id = node.id.clone();
        let first_card = self
            .canvas
            .nodes
            .iter()
            .position(|node| node.kind != NodeType::Group)
            .unwrap_or(self.canvas.nodes.len());
        self.canvas.nodes.insert(first_card, node);
        self.selection = Selection::only_node(&id);
        id
    }

    /// Adds an edge and selects it; returns its id.
    pub fn add_edge(&mut self, from: &str, from_side: Side, to: &str, to_side: Side) -> String {
        let mut edge = Edge::new(new_id(), from, to);
        edge.from_side = Some(from_side);
        edge.to_side = Some(to_side);
        let id = edge.id.clone();
        self.canvas.edges.push(edge);
        self.selection = Selection::only_edge(&id);
        id
    }

    /// Returns the nodes an operation on the selection carries: the selected
    /// nodes and the members of every selected group, each once, in z-order.
    #[must_use]
    pub fn carried_nodes(&self) -> Vec<usize> {
        let mut wanted: HashSet<&str> = self.selection.nodes.iter().map(String::as_str).collect();
        let mut carried = vec![false; self.canvas.nodes.len()];
        for (index, node) in self.canvas.nodes.iter().enumerate() {
            // `remove` so that only the first node with an id counts.
            if !wanted.remove(node.id.as_str()) {
                continue;
            }
            if let Some(slot) = carried.get_mut(index) {
                *slot = true;
            }
            if node.kind == NodeType::Group {
                for member in group_members(&self.canvas, index) {
                    if let Some(slot) = carried.get_mut(member) {
                        *slot = true;
                    }
                }
            }
        }
        carried
            .iter()
            .enumerate()
            .filter(|(_, is_carried)| **is_carried)
            .map(|(index, _)| index)
            .collect()
    }

    /// Moves the selected nodes, and the members of selected groups, by a
    /// canvas-space delta.
    pub fn move_selection(&mut self, dx: f64, dy: f64) {
        let carried = self.carried_nodes();
        self.move_nodes(&carried, dx, dy);
    }

    /// Moves the nodes at `indices` by a canvas-space delta. A drag passes the
    /// [`Self::carried_nodes`] it collected at its start.
    pub fn move_nodes(&mut self, indices: &[usize], dx: f64, dy: f64) {
        for &index in indices {
            if let Some(node) = self.canvas.nodes.get_mut(index) {
                node.x += dx;
                node.y += dy;
            }
        }
    }

    /// Moves the selection by a delta and lands every carried node on the grid.
    pub fn nudge_selection(&mut self, dx: f64, dy: f64) {
        for index in self.carried_nodes() {
            if let Some(node) = self.canvas.nodes.get_mut(index) {
                node.x = snap(node.x + dx);
                node.y = snap(node.y + dy);
            }
        }
    }

    /// Puts one node exactly at `rect`.
    pub fn set_node_rect(&mut self, id: &str, rect: Rect) {
        if let Some(node) = self.node_mut(id) {
            node.x = rect.x;
            node.y = rect.y;
            node.width = rect.width;
            node.height = rect.height;
        }
    }

    /// Resizes one node by a handle.
    pub fn resize_node(&mut self, id: &str, handle: Handle, dx: f64, dy: f64) {
        if let Some(node) = self.node_mut(id) {
            let rect = handle.resize(&Rect::of(node), dx, dy, MIN_NODE);
            node.x = rect.x;
            node.y = rect.y;
            node.width = rect.width;
            node.height = rect.height;
        }
    }

    /// Snaps the selected nodes' positions to the grid.
    pub fn snap_selection(&mut self) {
        for id in self.selection.nodes.clone() {
            if let Some(node) = self.node_mut(&id) {
                node.x = snap(node.x);
                node.y = snap(node.y);
            }
        }
    }

    /// Removes the selected nodes and edges, and the edges that touched a
    /// removed node.
    pub fn delete_selection(&mut self) {
        let nodes = std::mem::take(&mut self.selection.nodes);
        let edges = std::mem::take(&mut self.selection.edges);
        self.canvas.nodes.retain(|node| !nodes.contains(&node.id));
        self.canvas.edges.retain(|edge| {
            !edges.contains(&edge.id)
                && !nodes.contains(&edge.from_node)
                && !nodes.contains(&edge.to_node)
        });
    }

    /// Sets the colour of everything selected.
    pub fn set_selection_color(&mut self, color: Color) {
        let value = color.to_file();
        for id in self.selection.nodes.clone() {
            if let Some(node) = self.node_mut(&id) {
                node.color.clone_from(&value);
            }
        }
        for id in self.selection.edges.clone() {
            if let Some(edge) = self.edge_mut(&id) {
                edge.color.clone_from(&value);
            }
        }
    }

    /// Replaces a text card's text.
    pub fn set_text(&mut self, id: &str, text: &str) {
        if let Some(node) = self.node_mut(id) {
            node.text = Some(text.to_owned());
        }
    }

    /// Sets an edge's label; an empty label removes it.
    pub fn set_edge_label(&mut self, id: &str, label: &str) {
        if let Some(edge) = self.edge_mut(id) {
            edge.label = (!label.is_empty()).then(|| label.to_owned());
        }
    }

    /// Sets a group's label; an empty label removes it.
    pub fn set_group_label(&mut self, id: &str, label: &str) {
        if let Some(node) = self.node_mut(id) {
            node.label = (!label.is_empty()).then(|| label.to_owned());
        }
    }

    /// Sets which ends of an edge carry an arrow.
    pub fn set_edge_ends(&mut self, id: &str, from: EndStyle, to: EndStyle) {
        if let Some(edge) = self.edge_mut(id) {
            edge.from_end = (from == EndStyle::Arrow).then_some(EndStyle::Arrow);
            edge.to_end = (to == EndStyle::None).then_some(EndStyle::None);
        }
    }

    /// Reverses an edge's direction.
    pub fn flip_edge(&mut self, id: &str) {
        if let Some(edge) = self.edge_mut(id) {
            std::mem::swap(&mut edge.from_node, &mut edge.to_node);
            std::mem::swap(&mut edge.from_side, &mut edge.to_side);
        }
    }

    /// Selects every node and edge.
    pub fn select_all(&mut self) {
        self.selection.nodes = self
            .canvas
            .nodes
            .iter()
            .map(|node| node.id.clone())
            .collect();
        self.selection.edges = self
            .canvas
            .edges
            .iter()
            .map(|edge| edge.id.clone())
            .collect();
    }

    /// Brings the selected cards to the top of the z-order, keeping their
    /// relative order. Groups stay where they are.
    pub fn raise_selection(&mut self) {
        let ids: HashSet<&str> = self.selection.nodes.iter().map(String::as_str).collect();
        let (mut top, rest): (Vec<Node>, Vec<Node>) = self
            .canvas
            .nodes
            .drain(..)
            .partition(|node| ids.contains(node.id.as_str()) && node.kind != NodeType::Group);
        self.canvas.nodes = rest;
        self.canvas.nodes.append(&mut top);
    }

    /// Grows or shrinks a group to its members' bounding box plus `padding` on
    /// every side.
    pub fn align_group_to_members(&mut self, group_id: &str, padding: f64) {
        let Some(index) = self.node_index(group_id) else {
            return;
        };
        if self
            .canvas
            .nodes
            .get(index)
            .is_none_or(|node| node.kind != NodeType::Group)
        {
            return;
        }
        let members = group_members(&self.canvas, index);
        let Some(rect) = bounds(
            members
                .iter()
                .filter_map(|&member| self.canvas.nodes.get(member)),
        ) else {
            return;
        };
        self.set_node_rect(group_id, rect.inflate(padding));
    }

    /// Makes a new group `padding` around the selected nodes, which becomes the
    /// selection. `None` when no node is selected.
    pub fn group_selection(&mut self, padding: f64) -> Option<String> {
        let rect = self.selection_bounds()?;
        Some(self.add_group(rect.inflate(padding), None))
    }

    /// Returns the selected nodes, with the members of selected groups, and the
    /// edges that join two of them, as a canvas of their own with the ids kept.
    #[must_use]
    #[allow(
        clippy::field_reassign_with_default,
        reason = "Canvas keeps its file key order private, so a literal is unavailable"
    )]
    pub fn copy_selection(&self) -> Canvas {
        let nodes: Vec<Node> = self
            .carried_nodes()
            .into_iter()
            .filter_map(|index| self.canvas.nodes.get(index).cloned())
            .collect();
        let edges = self
            .canvas
            .edges
            .iter()
            .filter(|edge| {
                nodes.iter().any(|node| node.id == edge.from_node)
                    && nodes.iter().any(|node| node.id == edge.to_node)
            })
            .cloned()
            .collect();
        let mut canvas = Canvas::default();
        canvas.nodes = nodes;
        canvas.edges = edges;
        canvas
    }

    /// Adds a copy of `clip` with fresh ids, the edges remapped onto them, and
    /// the clip's top-left at `at`, or one grid step down and right when `at`
    /// is `None`. The pasted nodes become the selection.
    pub fn paste(&mut self, clip: &Canvas, at: Option<Point>) -> Vec<String> {
        let Some(rect) = bounds(&clip.nodes) else {
            return Vec::new();
        };
        let (dx, dy) = at.map_or((GRID, GRID), |point| (point.x - rect.x, point.y - rect.y));
        self.paste_offset(clip, dx, dy)
    }

    /// Copies the selected nodes and selects the copies, moved by `offset`.
    pub fn duplicate_selection(&mut self, offset: Point) -> Vec<String> {
        let clip = self.copy_selection();
        self.paste_offset(&clip, offset.x, offset.y)
    }

    fn paste_offset(&mut self, clip: &Canvas, dx: f64, dy: f64) -> Vec<String> {
        let ids: Vec<(String, String)> = clip
            .nodes
            .iter()
            .map(|node| (node.id.clone(), new_id()))
            .collect();
        let renamed = |old: &str| {
            ids.iter()
                .find(|(original, _)| original == old)
                .map(|(_, new)| new.clone())
        };
        for (node, (_, id)) in clip.nodes.iter().zip(&ids) {
            let mut copy = node.clone();
            copy.id.clone_from(id);
            copy.x += dx;
            copy.y += dy;
            self.canvas.nodes.push(copy);
        }
        for edge in &clip.edges {
            let (Some(from), Some(to)) = (renamed(&edge.from_node), renamed(&edge.to_node)) else {
                continue;
            };
            let mut copy = edge.clone();
            copy.id = new_id();
            copy.from_node = from;
            copy.to_node = to;
            self.canvas.edges.push(copy);
        }
        let new_ids: Vec<String> = ids.into_iter().map(|(_, new)| new).collect();
        self.selection = Selection {
            nodes: new_ids.clone(),
            edges: Vec::new(),
        };
        new_ids
    }

    // ---- lookups over the structure ----

    /// Returns the edges touching a node at either end, in file order.
    #[must_use]
    pub fn edges_of(&self, node_id: &str) -> Vec<&Edge> {
        self.canvas
            .edges
            .iter()
            .filter(|edge| edge.from_node == node_id || edge.to_node == node_id)
            .collect()
    }

    /// Returns the labelled groups a user can jump to by name, in z-order.
    #[must_use]
    pub fn jump_targets(&self) -> Vec<&Node> {
        self.canvas
            .nodes
            .iter()
            .filter(|node| {
                node.kind == NodeType::Group
                    && node.label.as_deref().is_some_and(|label| !label.is_empty())
            })
            .collect()
    }

    /// Returns the file's bytes, as the format writes them.
    #[must_use]
    pub fn to_json(&self) -> String {
        self.canvas.to_json()
    }
}

/// Pushes one snapshot, dropping the oldest when the history is full.
fn push_history(history: &mut VecDeque<Canvas>, snapshot: Canvas) {
    if history.len() >= MAX_HISTORY_STEPS {
        history.pop_front();
    }
    history.push_back(snapshot);
}

#[cfg(test)]
mod tests;
