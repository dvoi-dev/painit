// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The Canvas plugin's settings as the view acts on them, and the snapping
//! they switch: to the grid and to other cards.
//!
//! The config struct mirrors Obsidian's `canvas.json` keys so a vault's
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
/// Unknown keys are ignored and absent keys take Obsidian's defaults.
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
    /// The file as Obsidian writes it: both snap keys are present, `true`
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

    /// Returns the config with `zoomBreakpoint` set as the number Obsidian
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

/// A finite number as the JSON Obsidian writes, with whole numbers written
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

/// The options the view reads, with Obsidian's defaults for absent keys and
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
    /// Reads options from a `canvas.json` config, falling back to Obsidian's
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

/// Returns the smallest correction that puts one of `moving` on one of
/// `fixed`, if it is within `tolerance`. Ties keep the first found.
fn closest(moving: &[f64], fixed: &[f64], tolerance: f64) -> Option<f64> {
    let mut best: Option<f64> = None;
    for value in moving {
        for target in fixed {
            let delta = target - value;
            if delta.abs() <= tolerance && best.is_none_or(|found| delta.abs() < found.abs()) {
                best = Some(delta);
            }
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
    let (mut moving_x, mut moving_y) = (Vec::new(), Vec::new());
    for rect in moving {
        let (x, y) = lines(rect);
        moving_x.extend(x);
        moving_y.extend(y);
    }
    let (mut fixed_x, mut fixed_y) = (Vec::new(), Vec::new());
    for rect in others {
        let (x, y) = lines(rect);
        fixed_x.extend(x);
        fixed_y.extend(y);
    }
    (
        moved
            .0
            .is_moved()
            .then(|| closest(&moving_x, &fixed_x, tolerance))
            .flatten(),
        moved
            .1
            .is_moved()
            .then(|| closest(&moving_y, &fixed_y, tolerance))
            .flatten(),
    )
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
    let (object_x, object_y) = if options.snap_to_objects {
        object_snap(moving, others, SNAP_DISTANCE / scale, moved)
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
    let (mut fixed_x, mut fixed_y) = (Vec::new(), Vec::new());
    if options.snap_to_objects {
        for rect in others {
            let (x, y) = lines(rect);
            fixed_x.extend(x);
            fixed_y.extend(y);
        }
    }
    let side = |value: f64, fixed: &[f64]| match closest(&[value], fixed, tolerance) {
        Some(delta) => value + delta,
        None if options.snap_to_grid => snap(value),
        None => value.round(),
    };
    let (mut x, mut right) = (target.x, target.right());
    let (mut y, mut bottom) = (target.y, target.bottom());
    if handle.moves_left() {
        x = side(x, &fixed_x).min(origin.right() - min.0);
    }
    if handle.moves_right() {
        right = side(right, &fixed_x).max(origin.x + min.0);
    }
    if handle.moves_top() {
        y = side(y, &fixed_y).min(origin.bottom() - min.1);
    }
    if handle.moves_bottom() {
        bottom = side(bottom, &fixed_y).max(origin.y + min.1);
    }
    Rect::new(x, y, right - x, bottom - y)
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
fn line_points(rect: &Rect) -> [(bool, f64, Vec<Point>); 6] {
    let centre = rect.center();
    [
        (
            true,
            rect.x,
            vec![
                Point::new(rect.x, rect.y),
                Point::new(rect.x, rect.bottom()),
            ],
        ),
        (true, centre.x, vec![centre]),
        (
            true,
            rect.right(),
            vec![
                Point::new(rect.right(), rect.y),
                Point::new(rect.right(), rect.bottom()),
            ],
        ),
        (
            false,
            rect.y,
            vec![Point::new(rect.x, rect.y), Point::new(rect.right(), rect.y)],
        ),
        (false, centre.y, vec![centre]),
        (
            false,
            rect.bottom(),
            vec![
                Point::new(rect.x, rect.bottom()),
                Point::new(rect.right(), rect.bottom()),
            ],
        ),
    ]
}

/// Returns the guides for moving rectangles at rest against the others: one per
/// line a moving card shares with a still one, through every point of either on
/// that line.
#[must_use]
pub fn guides(moving: &[Rect], others: &[Rect]) -> Vec<Guide> {
    const EPS: f64 = 1e-6;
    let mut out: Vec<(bool, f64, Vec<Point>)> = Vec::new();
    for rect in moving {
        for (vertical, at, points) in line_points(rect) {
            let matched: Vec<Point> = others
                .iter()
                .flat_map(|other| line_points(other).into_iter())
                .filter(|(axis, value, _)| *axis == vertical && (value - at).abs() < EPS)
                .flat_map(|(_, _, line_point)| line_point)
                .collect();
            if matched.is_empty() {
                continue;
            }
            if let Some((_, _, existing)) = out
                .iter_mut()
                .find(|(axis, value, _)| *axis == vertical && (value - at).abs() < EPS)
            {
                existing.extend(points);
                existing.extend(matched);
            } else {
                let mut all = points;
                all.extend(matched);
                out.push((vertical, at, all));
            }
        }
    }
    out.into_iter()
        .map(|(vertical, at, mut points)| {
            points.sort_by(|a, b| {
                let (left, right) = if vertical { (a.y, b.y) } else { (a.x, b.x) };
                left.total_cmp(&right)
            });
            points.dedup_by(|a, b| (a.x - b.x).abs() < EPS && (a.y - b.y).abs() < EPS);
            let first = points.first().copied().unwrap_or_default();
            let last = points.last().copied().unwrap_or_default();
            let (from, to) = if vertical {
                (Point::new(at, first.y), Point::new(at, last.y))
            } else {
                (Point::new(first.x, at), Point::new(last.x, at))
            };
            Guide { from, to, points }
        })
        .collect()
}
