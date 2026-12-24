//! The Canvas plugin's settings as the view acts on them, and the snapping
//! they switch: to the grid and to other cards.
//!
//! The config struct mirrors the `canvas.json` keys so a vault's
//! `.painit/canvas.json` can be read directly. Every option takes effect at
//! once in an open canvas, no reopening.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::settings::{Canvas, NodeType};

use super::{Handle, Point, Rect, ZOOM_THRESHOLD, snap};

/// How close, in screen pixels, a card's edge or centre line has to come to
/// another card's before it snaps there.
pub const SNAP_DISTANCE: f64 = 15.0;

/// "Default mouse wheel behavior".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WheelBehavior {
    /// A plain wheel pans and Ctrl (or Cmd) zooms.
    #[default]
    Pan,
    /// A plain wheel zooms and Ctrl (or Cmd) pans.
    Zoom,
}

impl WheelBehavior {
    /// The string `defaultWheelBehavior` carries in `canvas.json`.
    #[must_use]
    pub const fn file_value(self) -> &'static str {
        match self {
            Self::Pan => "pan",
            Self::Zoom => "zoom",
        }
    }
}

/// "Default Ctrl + Drag behavior": what a Ctrl+drag on the background does
/// with the rectangle it drew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModDrag {
    /// Opens the creation menu for the rectangle.
    #[default]
    Menu,
    /// A text card filling the rectangle, open for editing.
    Card,
    /// The note picker; the pick fills the rectangle.
    Note,
    /// The media picker; the pick fills the rectangle.
    Media,
    /// The "Enter URL" prompt.
    Webpage,
    /// A group named `Untitled group` filling the rectangle, selected.
    Group,
}

/// "Show card names": the name above a file or link card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardLabels {
    /// Always shown.
    #[default]
    Always,
    /// Shown only while the pointer is over the card.
    Hover,
    /// Not drawn at all.
    Never,
}

/// Whether the platform modifier is held for a wheel event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    /// No Ctrl or Cmd.
    Plain,
    /// Ctrl on Linux and Windows, Cmd on macOS.
    Ctrl,
}

impl Modifier {
    /// Returns whether this modifier swaps what the plain wheel does.
    #[must_use]
    pub const fn is_ctrl(self) -> bool {
        matches!(self, Self::Ctrl)
    }
}

/// Whether the pointer is over the card a label belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hover {
    /// The pointer is over the card.
    Over,
    /// The pointer is elsewhere.
    Away,
}

/// Whether a drag moved along an axis, for snapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// The drag moved along the axis.
    Moved,
    /// The drag did not move along the axis.
    Still,
}

impl Axis {
    /// Returns whether the axis moved.
    #[must_use]
    pub const fn is_moved(self) -> bool {
        matches!(self, Self::Moved)
    }
}

/// The keys of a vault's `.painit/canvas.json` that the view reads.
///
/// Unknown keys are ignored and absent keys take the defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CanvasConfig {
    /// `snapToObjects`.
    #[serde(rename = "snapToObjects", skip_serializing_if = "Option::is_none")]
    pub snap_to_objects: Option<bool>,
    /// `snapToGrid`.
    #[serde(rename = "snapToGrid", skip_serializing_if = "Option::is_none")]
    pub snap_to_grid: Option<bool>,
    /// `defaultWheelBehavior`.
    #[serde(
        rename = "defaultWheelBehavior",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_wheel_behavior: Option<String>,
    /// `defaultModDragBehavior`.
    #[serde(
        rename = "defaultModDragBehavior",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_mod_drag_behavior: Option<String>,
    /// `cardLabelVisibility`.
    #[serde(
        rename = "cardLabelVisibility",
        skip_serializing_if = "Option::is_none"
    )]
    pub card_label_visibility: Option<String>,
    /// `zoomBreakpoint`.
    #[serde(rename = "zoomBreakpoint", skip_serializing_if = "Option::is_none")]
    pub zoom_breakpoint: Option<Value>,
    /// Keys this crate does not model, kept when the file is written again.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CanvasConfig {
    /// The file as it is written: both snap keys are present, `true`
    /// unless they were turned off.
    #[must_use]
    pub fn with_snap_keys(mut self) -> Self {
        self.snap_to_objects.get_or_insert(true);
        self.snap_to_grid.get_or_insert(true);
        self
    }

    /// Returns the config with one snap setting flipped, keeping every other
    /// key.
    #[must_use]
    pub fn toggled(&self, target: SnapTarget) -> Self {
        let options = Options::from_config(self);
        let mut next = self.clone();
        match target {
            SnapTarget::Grid => next.snap_to_grid = Some(!options.snap_to_grid),
            SnapTarget::Objects => next.snap_to_objects = Some(!options.snap_to_objects),
        }
        next
    }

    /// Returns the config with `defaultWheelBehavior` set.
    #[must_use]
    pub fn with_wheel_behavior(mut self, wheel: WheelBehavior) -> Self {
        self.default_wheel_behavior = Some(wheel.file_value().to_owned());
        self
    }

    /// Returns the config with `zoomBreakpoint` set as the number the file
    /// writes (`0`, not `0.0`, when the value is whole).
    #[must_use]
    pub fn with_zoom_breakpoint(mut self, breakpoint: f64) -> Self {
        self.zoom_breakpoint = js_number(breakpoint);
        self
    }
}

/// Which snap setting a quick toggle flips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapTarget {
    /// `snapToGrid`.
    Grid,
    /// `snapToObjects`.
    Objects,
}

/// A finite number as the JSON file stores it, with whole numbers written
/// without a decimal point.
fn js_number(value: f64) -> Option<Value> {
    if !value.is_finite() {
        return None;
    }
    value
        .to_string()
        .parse::<serde_json::Number>()
        .ok()
        .map(Value::Number)
}

/// The options the view reads, with the defaults for absent keys and
/// for strings it does not know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    /// Whether drags and resizes snap to the grid.
    pub snap_to_grid: bool,
    /// Whether drags and resizes snap to other cards.
    pub snap_to_objects: bool,
    /// What a plain wheel does.
    pub wheel: WheelBehavior,
    /// What a Ctrl+drag on the background does.
    pub mod_drag: ModDrag,
    /// When a file or link card's name is drawn.
    pub card_labels: CardLabels,
    /// `zoomBreakpoint`, 0 by default.
    pub zoom_breakpoint: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self::from_config(&CanvasConfig::default())
    }
}

impl Options {
    /// Reads options from a `canvas.json` config, falling back to the
    /// defaults for absent keys and unknown strings.
    #[must_use]
    pub fn from_config(config: &CanvasConfig) -> Self {
        Self {
            snap_to_grid: config.snap_to_grid.unwrap_or(true),
            snap_to_objects: config.snap_to_objects.unwrap_or(true),
            wheel: match config.default_wheel_behavior.as_deref() {
                Some("zoom") => WheelBehavior::Zoom,
                _ => WheelBehavior::Pan,
            },
            mod_drag: match config.default_mod_drag_behavior.as_deref() {
                Some("card") => ModDrag::Card,
                Some("note") => ModDrag::Note,
                Some("media") => ModDrag::Media,
                Some("webpage") => ModDrag::Webpage,
                Some("group") => ModDrag::Group,
                _ => ModDrag::Menu,
            },
            card_labels: match config.card_label_visibility.as_deref() {
                Some("hover") => CardLabels::Hover,
                Some("never") => CardLabels::Never,
                _ => CardLabels::Always,
            },
            zoom_breakpoint: config
                .zoom_breakpoint
                .as_ref()
                .and_then(Value::as_f64)
                .filter(|value| value.is_finite())
                .unwrap_or(0.0),
        }
    }

    /// Returns whether a wheel event zooms rather than pans.
    #[must_use]
    pub const fn wheel_zooms(&self, modifier: Modifier) -> bool {
        matches!(self.wheel, WheelBehavior::Zoom) != modifier.is_ctrl()
    }

    /// Returns the zoom at and below which a card's content gives way to its
    /// placeholder.
    #[must_use]
    pub fn content_threshold(&self) -> f64 {
        ZOOM_THRESHOLD - self.zoom_breakpoint
    }

    /// Returns whether cards show placeholders at `zoom`.
    #[must_use]
    pub fn content_hidden(&self, zoom: f64) -> bool {
        zoom <= self.content_threshold()
    }

    /// Returns the same options with both kinds of snapping off, as holding Alt
    /// does to a drag or a resize.
    #[must_use]
    pub const fn without_snapping(self) -> Self {
        Self {
            snap_to_grid: false,
            snap_to_objects: false,
            ..self
        }
    }

    /// Returns whether a file or link card's name is drawn.
    #[must_use]
    pub const fn shows_card_label(&self, hover: Hover) -> bool {
        match self.card_labels {
            CardLabels::Always => true,
            CardLabels::Hover => matches!(hover, Hover::Over),
            CardLabels::Never => false,
        }
    }
}

// ---- snapping to objects -------------------------------------------------------
//
// A card offers three vertical lines (left, centre, right) and three horizontal
// ones (top, middle, bottom). While cards move, each moving card's lines are
// matched against every other card's, and the closest pair within
// `SNAP_DISTANCE / scale` sets the axis; the axes are independent, and an axis
// the drag has not moved along does not snap. Groups are neither moved against
// nor snapped to. Snapping to objects wins over the grid when both are on.

/// Returns the x lines and y lines of a rectangle: left, centre, right; top,
/// middle, bottom.
fn lines(rect: &Rect) -> ([f64; 3], [f64; 3]) {
    (
        [rect.x, rect.x + rect.width / 2.0, rect.right()],
        [rect.y, rect.y + rect.height / 2.0, rect.bottom()],
    )
}

/// Returns what the moving nodes snap against: every other node but groups.
#[must_use]
pub fn snap_targets(canvas: &Canvas, moving: &[usize]) -> Vec<Rect> {
    let mut is_moving = vec![false; canvas.nodes.len()];
    for &index in moving {
        if let Some(slot) = is_moving.get_mut(index) {
            *slot = true;
        }
    }
    canvas
        .nodes
        .iter()
        .enumerate()
        .filter(|(index, node)| {
            node.kind != NodeType::Group && !is_moving.get(*index).copied().unwrap_or(false)
        })
        .map(|(_, node)| Rect::of(node))
        .collect()
}

/// Two positions closer than this are on the same line.
const SAME_LINE: f64 = 1e-6;

/// One line of a still card.
#[derive(Debug, Clone, Copy)]
struct FixedLine {
    at: f64,
    /// Position among the lines as the cards listed them; breaks snap ties.
    order: usize,
    /// The points on the line: two corners, or the centre twice.
    points: [Point; 2],
}

/// The lines of the cards a drag snaps against, sorted once so that matching a
/// moving line is a binary search.
#[derive(Debug, Clone, Default)]
pub struct SnapLines {
    /// Vertical lines, by x.
    x: Vec<FixedLine>,
    /// Horizontal lines, by y.
    y: Vec<FixedLine>,
}

impl SnapLines {
    /// Indexes the lines of `others`.
    #[must_use]
    pub fn new(others: &[Rect]) -> Self {
        let mut index = Self::default();
        for rect in others {
            for (vertical, at, points) in line_points(rect) {
                let fixed = if vertical { &mut index.x } else { &mut index.y };
                fixed.push(FixedLine {
                    at,
                    order: fixed.len(),
                    points,
                });
            }
        }
        for fixed in [&mut index.x, &mut index.y] {
            fixed.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.order.cmp(&b.order)));
        }
        index
    }

    /// Returns the correction, per axis, that snaps the moving rectangles to
    /// the indexed lines. `None` on an axis with nothing within `tolerance` or
    /// one the drag did not move along.
    #[must_use]
    pub fn object_snap(
        &self,
        moving: &[Rect],
        tolerance: f64,
        moved: (Axis, Axis),
    ) -> (Option<f64>, Option<f64>) {
        let x = moved.0.is_moved().then(|| {
            let values = moving.iter().flat_map(|rect| lines(rect).0);
            closest(values, &self.x, tolerance)
        });
        let y = moved.1.is_moved().then(|| {
            let values = moving.iter().flat_map(|rect| lines(rect).1);
            closest(values, &self.y, tolerance)
        });
        (x.flatten(), y.flatten())
    }

    /// [`drag_correction`] against the indexed lines.
    #[must_use]
    pub fn drag_correction(
        &self,
        options: &Options,
        anchor: Point,
        moving: &[Rect],
        scale: f64,
        moved: (Axis, Axis),
    ) -> Point {
        let (object_x, object_y) = if options.snap_to_objects {
            self.object_snap(moving, SNAP_DISTANCE / scale, moved)
        } else {
            (None, None)
        };
        let axis = |object: Option<f64>, value: f64, moved: Axis| match object {
            Some(delta) => delta,
            None if options.snap_to_grid && moved.is_moved() => snap(value) - value,
            None => value.round() - value,
        };
        Point::new(
            axis(object_x, anchor.x, moved.0),
            axis(object_y, anchor.y, moved.1),
        )
    }

    /// [`snap_resize`] against the indexed lines.
    #[must_use]
    pub fn snap_resize(
        &self,
        options: &Options,
        handle: Handle,
        origin: &Rect,
        target: &Rect,
        tolerance: f64,
        min: (f64, f64),
    ) -> Rect {
        let side = |value: f64, fixed: &[FixedLine]| {
            let found = options
                .snap_to_objects
                .then(|| closest([value], fixed, tolerance))
                .flatten();
            match found {
                Some(delta) => value + delta,
                None if options.snap_to_grid => snap(value),
                None => value.round(),
            }
        };
        let (mut x, mut right) = (target.x, target.right());
        let (mut y, mut bottom) = (target.y, target.bottom());
        if handle.moves_left() {
            x = side(x, &self.x).min(origin.right() - min.0);
        }
        if handle.moves_right() {
            right = side(right, &self.x).max(origin.x + min.0);
        }
        if handle.moves_top() {
            y = side(y, &self.y).min(origin.bottom() - min.1);
        }
        if handle.moves_bottom() {
            bottom = side(bottom, &self.y).max(origin.y + min.1);
        }
        Rect::new(x, y, right - x, bottom - y)
    }

    /// [`guides`] against the indexed lines.
    #[must_use]
    pub fn guides(&self, moving: &[Rect]) -> Vec<Guide> {
        let mut shared: Vec<(bool, f64, [Point; 2])> = moving
            .iter()
            .flat_map(line_points)
            .filter(|&(vertical, at, _)| {
                let fixed = if vertical { &self.x } else { &self.y };
                on_line(fixed, at).next().is_some()
            })
            .collect();
        shared.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        shared
            .chunk_by(|a, b| a.0 == b.0 && (a.1 - b.1).abs() < SAME_LINE)
            .filter_map(|group| {
                let &(vertical, at, _) = group.first()?;
                let fixed = if vertical { &self.x } else { &self.y };
                let mut points: Vec<Point> = group
                    .iter()
                    .flat_map(|(_, _, points)| *points)
                    .chain(on_line(fixed, at).flat_map(|line| line.points))
                    .collect();
                points.sort_by(|a, b| {
                    let (left, right) = if vertical { (a.y, b.y) } else { (a.x, b.x) };
                    left.total_cmp(&right)
                });
                points.dedup_by(|a, b| {
                    (a.x - b.x).abs() < SAME_LINE && (a.y - b.y).abs() < SAME_LINE
                });
                let first = points.first().copied()?;
                let last = points.last().copied()?;
                let (from, to) = if vertical {
                    (Point::new(at, first.y), Point::new(at, last.y))
                } else {
                    (Point::new(first.x, at), Point::new(last.x, at))
                };
                Some(Guide { from, to, points })
            })
            .collect()
    }
}

/// The indexed lines at `at`.
fn on_line(fixed: &[FixedLine], at: f64) -> impl Iterator<Item = &FixedLine> {
    let start = fixed.partition_point(|line| line.at <= at - SAME_LINE);
    fixed
        .iter()
        .skip(start)
        .take_while(move |line| line.at < at + SAME_LINE)
}

/// Returns the smallest correction that puts one of `moving` on one of
/// `fixed`, if it is within `tolerance`. Ties keep the first moving line, then
/// the first listed fixed line.
fn closest(
    moving: impl IntoIterator<Item = f64>,
    fixed: &[FixedLine],
    tolerance: f64,
) -> Option<f64> {
    let mut best: Option<f64> = None;
    for value in moving {
        let split = fixed.partition_point(|line| line.at < value);
        let above = fixed.get(split);
        // The first of the equal lines just below `value`.
        let below = split
            .checked_sub(1)
            .and_then(|last| fixed.get(last))
            .and_then(|line| fixed.get(fixed.partition_point(|other| other.at < line.at)));
        let nearest = below.into_iter().chain(above).min_by(|a, b| {
            (a.at - value)
                .abs()
                .total_cmp(&(b.at - value).abs())
                .then(a.order.cmp(&b.order))
        });
        if let Some(delta) = nearest.map(|line| line.at - value)
            && delta.abs() <= tolerance
            && best.is_none_or(|found| delta.abs() < found.abs())
        {
            best = Some(delta);
        }
    }
    best
}

/// Returns the correction, per axis, that snaps the moving rectangles to the
/// others' lines. `None` on an axis with nothing within `tolerance` or one the
/// drag did not move along.
#[must_use]
pub fn object_snap(
    moving: &[Rect],
    others: &[Rect],
    tolerance: f64,
    moved: (Axis, Axis),
) -> (Option<f64>, Option<f64>) {
    SnapLines::new(others).object_snap(moving, tolerance, moved)
}

/// Returns the correction a drag applies on top of the pointer's delta, per
/// axis: objects first, then the grid, then rounding to whole units.
#[must_use]
pub fn drag_correction(
    options: &Options,
    anchor: Point,
    moving: &[Rect],
    others: &[Rect],
    scale: f64,
    moved: (Axis, Axis),
) -> Point {
    SnapLines::new(others).drag_correction(options, anchor, moving, scale, moved)
}

/// Snaps the sides a resize handle moves: to another card's line within
/// `tolerance` when snapping to objects, else to the grid when that is on,
/// else to whole units.
#[must_use]
pub fn snap_resize(
    options: &Options,
    handle: Handle,
    origin: &Rect,
    target: &Rect,
    others: &[Rect],
    tolerance: f64,
    min: (f64, f64),
) -> Rect {
    SnapLines::new(others).snap_resize(options, handle, origin, target, tolerance, min)
}

/// One alignment line drawn while cards snap: an accent line through every
/// point on it, from the first to the last, with a dot on each.
#[derive(Debug, Clone, PartialEq)]
pub struct Guide {
    /// First point on the line.
    pub from: Point,
    /// Last point on the line.
    pub to: Point,
    /// Every point on the line, in order.
    pub points: Vec<Point>,
}

/// Returns the points of a rectangle that lie on each of its lines: the two
/// corners of a side, or the centre for a centre line.
fn line_points(rect: &Rect) -> [(bool, f64, [Point; 2]); 6] {
    let centre = rect.center();
    let top_left = Point::new(rect.x, rect.y);
    let top_right = Point::new(rect.right(), rect.y);
    let bottom_left = Point::new(rect.x, rect.bottom());
    let bottom_right = Point::new(rect.right(), rect.bottom());
    [
        (true, rect.x, [top_left, bottom_left]),
        (true, centre.x, [centre, centre]),
        (true, rect.right(), [top_right, bottom_right]),
        (false, rect.y, [top_left, top_right]),
        (false, centre.y, [centre, centre]),
        (false, rect.bottom(), [bottom_left, bottom_right]),
    ]
}

/// Returns the guides for moving rectangles at rest against the others: one per
/// line a moving card shares with a still one, through every point of either on
/// that line.
#[must_use]
pub fn guides(moving: &[Rect], others: &[Rect]) -> Vec<Guide> {
    SnapLines::new(others).guides(moving)
}
