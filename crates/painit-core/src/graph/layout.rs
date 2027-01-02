//! Force-directed layout for the graph view.
//!
//! The simulation follows Obsidian's graph worker: a velocity Verlet
//! integrator over five forces, with the same constants and the same
//! `graph.json` sliders.
//!
//! - `forceX`/`forceY` pull every node toward the origin with `centerStrength`.
//! - `forceLink` is a spring at `linkDistance` whose strength is
//!   `linkStrength / min(degree(source), degree(target))` and whose correction
//!   is biased toward the lower-degree endpoint, so leaves move to hubs while
//!   hubs stay put.
//! - `forceManyBody` is a Barnes-Hut repulsion with charge `repelStrength³` and
//!   a minimum distance of 30.
//! - `forceCollide` keeps nodes at a fixed radius of 60 with strength 0.5.
//!
//! The degree-weighted link force and the fixed collision radius are what keep
//! folder trees and clusters readable instead of collapsing into one dense
//! ball. The quadtree keeps the many-body force fast enough for a 20k-note
//! vault.

use std::collections::BTreeMap;

use crate::graph::settings::GraphConfig;

/// The four force strengths a [`Layout`] simulates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Forces {
    /// The pull toward the origin.
    pub center: f32,
    /// The push between unlinked nodes.
    pub repel: f32,
    /// The pull along an edge.
    pub link: f32,
    /// The distance an edge tries to keep.
    pub link_distance: f32,
}

impl Default for Forces {
    fn default() -> Self {
        Self {
            center: 0.5,
            repel: 10.0,
            link: 1.0,
            link_distance: 250.0,
        }
    }
}

impl Forces {
    /// Reads the force settings from `graph.json`, falling back to the
    /// defaults for every key the file does not set.
    #[must_use]
    pub fn from_config(config: &GraphConfig) -> Self {
        let default = Self::default();
        Self {
            center: clamp_force(config.center_strength, default.center, 0.0, 1.0),
            repel: clamp_force(config.repel_strength, default.repel, 0.0, 20.0),
            link: clamp_force(config.link_strength, default.link, 0.0, 1.0),
            link_distance: clamp_force(
                config.link_distance,
                default.link_distance,
                30.0,
                500.0,
            ),
        }
    }

    /// The many-body charge Obsidian derives from the Repel force slider: the
    /// slider value is cubed, and values below 1 are clamped to 1.
    #[must_use]
    pub fn charge(&self) -> f32 {
        let cubed = self.repel.abs().powi(3);
        if cubed < 1.0 { 1.0 } else { cubed }
    }
}

/// A force setting clamped to its slider range; a non-finite value falls back
/// to `default`.
fn clamp_force(value: Option<f32>, default: f32, min: f32, max: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .map_or(default, |value| value.clamp(min, max))
}

/// One simulated node.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    /// Horizontal position.
    pub x: f32,
    /// Vertical position.
    pub y: f32,
    /// Horizontal velocity.
    pub vx: f32,
    /// Vertical velocity.
    pub vy: f32,
    /// Whether the body stays where it is.
    pub pinned: bool,
}

/// A force simulation over `bodies`, with `edges` as pairs of body indexes.
#[derive(Debug, Clone)]
pub struct Layout {
    /// The simulated nodes.
    pub bodies: Vec<Body>,
    /// Pairs of body indexes.
    pub edges: Vec<(usize, usize)>,
    /// The force strengths.
    pub forces: Forces,
    /// Simulated annealing temperature; the layout stops when it cools.
    pub alpha: f32,
    /// How many steps have run.
    pub iterations: u32,
    /// How many edges touch each body, used to weight links.
    degrees: Vec<usize>,
}

/// Obsidian stops the simulation below this alpha.
const ALPHA_MIN: f32 = 0.001;
/// `1 - 0.001^(1/300)`, d3's default decay: 300 ticks from alpha 1 to the
/// minimum.
const ALPHA_DECAY: f32 = 0.022_762_9;
/// Velocity is multiplied by this each tick.
const VELOCITY_DECAY: f32 = 0.6;
/// Barnes-Hut opening angle.
const THETA: f32 = 0.9;
/// The many-body force's minimum distance.
const DISTANCE_MIN: f32 = 30.0;
const DISTANCE_MIN_SQUARED: f32 = DISTANCE_MIN * DISTANCE_MIN;
/// The fixed collision radius Obsidian uses for every node.
const COLLIDE_RADIUS: f32 = 60.0;
/// The collision force's strength.
const COLLIDE_STRENGTH: f32 = 0.5;
/// Alpha applied when the graph data or the forces change.
const SETTLE_ALPHA: f32 = 0.3;

/// Converts a node count or remainder, which is far below `f32`'s exact
/// integer range.
#[allow(
    clippy::cast_precision_loss,
    reason = "node counts stay far below f32's 24-bit exact integer range"
)]
const fn count_as_f32(value: usize) -> f32 {
    value as f32
}

/// Returns a deterministic fraction in `0..1` for `value`, used to seed nodes
/// on Obsidian's ring without a random source.
#[allow(
    clippy::cast_precision_loss,
    reason = "hash values are only used as a seed fraction"
)]
fn hash_unit(value: u32) -> f32 {
    let mut hash = 2_166_136_261u32;
    for byte in value.to_le_bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash as f32 / u32::MAX as f32
}

impl Layout {
    /// Places `n` nodes on Obsidian's seed ring so the first steps are not
    /// degenerate.
    #[must_use]
    pub fn new(n: usize, edges: Vec<(usize, usize)>, forces: Forces) -> Self {
        let mut degrees = vec![0usize; n];
        for &(a, b) in &edges {
            if let Some(degree) = degrees.get_mut(a) {
                *degree = degree.saturating_add(1);
            }
            if let Some(degree) = degrees.get_mut(b) {
                *degree = degree.saturating_add(1);
            }
        }
        let count = count_as_f32(n);
        let collide_squared = COLLIDE_RADIUS * COLLIDE_RADIUS;
        let spread = collide_squared
            .mul_add(count / std::f32::consts::PI, collide_squared)
            .sqrt()
            - COLLIDE_RADIUS;
        let mut bodies = Vec::with_capacity(n);
        for index in 0..n {
            let seed = u32::try_from(index).unwrap_or(u32::MAX);
            let angle = hash_unit(seed) * std::f32::consts::TAU;
            let radius = hash_unit(seed.wrapping_add(0x9e37_79b9))
                .sqrt()
                .mul_add(spread, COLLIDE_RADIUS);
            bodies.push(Body {
                x: radius * angle.cos(),
                y: radius * angle.sin(),
                ..Body::default()
            });
        }
        Self {
            bodies,
            edges,
            forces,
            alpha: SETTLE_ALPHA,
            iterations: 0,
            degrees,
        }
    }

    /// Returns whether the simulation has cooled enough to stop.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.alpha < ALPHA_MIN
    }

    /// Reheats after the user drags a node or changes a setting.
    pub const fn reheat(&mut self) {
        self.alpha = self.alpha.max(SETTLE_ALPHA);
    }

    /// Runs one simulation step.
    pub fn step(&mut self) {
        if self.is_settled() || self.bodies.is_empty() {
            return;
        }
        let n = self.bodies.len();
        let alpha = self.alpha;
        let forces = self.forces;

        // forceX / forceY: soft pull toward the origin.
        for body in &mut self.bodies {
            body.vx = (-body.x * forces.center).mul_add(alpha, body.vx);
            body.vy = (-body.y * forces.center).mul_add(alpha, body.vy);
        }

        // forceLink: a spring along each edge, weighted by the smaller endpoint
        // degree and biased toward the lower-degree end.
        for &(a, b) in &self.edges {
            if a == b || a >= n || b >= n {
                continue;
            }
            let (Some(source), Some(target)) = (self.bodies.get(a), self.bodies.get(b)) else {
                continue;
            };
            let mut dx = target.x + target.vx - source.x - source.vx;
            let mut dy = target.y + target.vy - source.y - source.vy;
            let mut distance = dx.hypot(dy);
            if distance == 0.0 {
                let angle = count_as_f32(a.wrapping_add(b)) * 2.399_963;
                dx = angle.cos();
                dy = angle.sin();
                distance = 1.0;
            }
            let degree_source = self.degrees.get(a).copied().unwrap_or(1).max(1);
            let degree_target = self.degrees.get(b).copied().unwrap_or(1).max(1);
            let strength = forces.link / count_as_f32(degree_source.min(degree_target));
            let pull = (distance - forces.link_distance) / distance * alpha * strength;
            let x = dx * pull;
            let y = dy * pull;
            let bias = count_as_f32(degree_source) / count_as_f32(degree_source + degree_target);
            if let Some(body) = self.bodies.get_mut(b) {
                body.vx = (-x).mul_add(bias, body.vx);
                body.vy = (-y).mul_add(bias, body.vy);
            }
            if let Some(body) = self.bodies.get_mut(a) {
                body.vx = x.mul_add(1.0 - bias, body.vx);
                body.vy = y.mul_add(1.0 - bias, body.vy);
            }
        }

        // forceManyBody: Barnes-Hut repulsion with Obsidian's distanceMin.
        let strength = -forces.charge() * alpha;
        let tree = QuadTree::build(&self.bodies);
        for (index, body) in self.bodies.iter_mut().enumerate() {
            let mut vx = 0.0;
            let mut vy = 0.0;
            tree.apply(body.x, body.y, index, strength, &mut vx, &mut vy);
            body.vx += vx;
            body.vy += vy;
        }

        // forceCollide: soft collision at a fixed radius.
        self.apply_collision();

        // Integrate: velocity decay, then move. Pinned bodies stay put.
        for body in &mut self.bodies {
            if body.pinned {
                body.vx = 0.0;
                body.vy = 0.0;
                continue;
            }
            body.vx *= VELOCITY_DECAY;
            body.vy *= VELOCITY_DECAY;
            body.x += body.vx;
            body.y += body.vy;
        }

        self.alpha *= 1.0 - ALPHA_DECAY;
        self.iterations = self.iterations.saturating_add(1);
    }

    /// Applies Obsidian's soft collision force at a fixed radius.
    ///
    /// A uniform grid keeps the pass linear in the number of bodies; the cell
    /// is the collision diameter, so every overlapping pair sits in the same or
    /// an adjacent cell.
    fn apply_collision(&mut self) {
        let n = self.bodies.len();
        if n < 2 {
            return;
        }
        let cell_size = COLLIDE_RADIUS * 2.0;
        let mut grid: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for (index, body) in self.bodies.iter().enumerate() {
            let x = body.x + body.vx;
            let y = body.y + body.vy;
            let key = (cell_coord(x, cell_size), cell_coord(y, cell_size));
            grid.entry(key).or_default().push(index);
        }
        let min_distance = COLLIDE_RADIUS * 2.0;
        let min_distance_squared = min_distance * min_distance;
        for (&(cx, cy), cell) in &grid {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let Some(other) = grid.get(&(cx + dx, cy + dy)) else {
                        continue;
                    };
                    for &a in cell {
                        for &b in other {
                            if a >= b {
                                continue;
                            }
                            let (Some(first), Some(second)) =
                                (self.bodies.get(a), self.bodies.get(b))
                            else {
                                continue;
                            };
                            let mut x = (first.x + first.vx) - (second.x + second.vx);
                            let mut y = (first.y + first.vy) - (second.y + second.vy);
                            let mut distance_squared = y.mul_add(y, x * x);
                            if distance_squared >= min_distance_squared {
                                continue;
                            }
                            if distance_squared == 0.0 {
                                let angle = count_as_f32(a.wrapping_add(b)) * 2.399_963;
                                x = angle.cos();
                                y = angle.sin();
                                distance_squared = 1.0;
                            }
                            let distance = distance_squared.sqrt();
                            let scale =
                                (min_distance - distance) / distance * COLLIDE_STRENGTH * 0.5;
                            let impulse_x = x * scale;
                            let impulse_y = y * scale;
                            if let Some(body) = self.bodies.get_mut(a) {
                                body.vx += impulse_x;
                                body.vy += impulse_y;
                            }
                            if let Some(body) = self.bodies.get_mut(b) {
                                body.vx -= impulse_x;
                                body.vy -= impulse_y;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Returns the bounding box of all bodies: `(min_x, min_y, max_x, max_y)`.
    #[must_use]
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        if self.bodies.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let mut out = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for body in &self.bodies {
            out.0 = out.0.min(body.x);
            out.1 = out.1.min(body.y);
            out.2 = out.2.max(body.x);
            out.3 = out.3.max(body.y);
        }
        out
    }
}

/// Returns the grid cell coordinate for `value`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "cell coordinates are small integers well inside i32's range"
)]
fn cell_coord(value: f32, cell_size: f32) -> i32 {
    (value / cell_size).floor() as i32
}

/// One quadtree cell: a center of mass and either one body or four children.
struct Cell {
    /// Center of mass.
    cx: f32,
    cy: f32,
    /// How many bodies the cell holds.
    count: f32,
    /// Square cell: top-left corner and side.
    x: f32,
    y: f32,
    side: f32,
    /// Body index when the cell holds exactly one body.
    body: Option<usize>,
    children: Option<[usize; 4]>,
}

/// A Barnes-Hut quadtree over the layout's bodies.
struct QuadTree {
    cells: Vec<Cell>,
}

impl QuadTree {
    fn build(bodies: &[Body]) -> Self {
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for body in bodies {
            min_x = min_x.min(body.x);
            min_y = min_y.min(body.y);
            max_x = max_x.max(body.x);
            max_y = max_y.max(body.y);
        }
        let side = (max_x - min_x).max(max_y - min_y).max(1.0) + 1.0;
        let mut tree = Self {
            cells: vec![Cell {
                cx: 0.0,
                cy: 0.0,
                count: 0.0,
                x: min_x - 0.5,
                y: min_y - 0.5,
                side,
                body: None,
                children: None,
            }],
        };
        for (index, body) in bodies.iter().enumerate() {
            tree.insert(0, index, body, bodies, 0);
        }
        tree
    }

    /// Inserts body `index` into the cell at `cell`, accumulating the center
    /// of mass on the way down.
    fn insert(&mut self, cell: usize, index: usize, body: &Body, bodies: &[Body], depth: usize) {
        let Some(current) = self.cells.get_mut(cell) else {
            return;
        };
        let total = current.count + 1.0;
        current.cx = current.cx.mul_add(current.count, body.x) / total;
        current.cy = current.cy.mul_add(current.count, body.y) / total;
        current.count = total;

        let children = self.cells.get(cell).and_then(|cell| cell.children);
        if children.is_none() {
            let existing = self.cells.get(cell).and_then(|cell| cell.body);
            match existing {
                None => {
                    if let Some(current) = self.cells.get_mut(cell) {
                        current.body = Some(index);
                    }
                    return;
                }
                Some(_other) if depth > 24 => {
                    // Coincident points: keep the cell as a leaf with merged
                    // count.
                    return;
                }
                Some(other) => {
                    self.subdivide(cell);
                    let Some(other_body) = bodies.get(other) else {
                        return;
                    };
                    let quadrant = self.quadrant(cell, other_body.x, other_body.y);
                    let Some(child) = self.child(cell, quadrant) else {
                        return;
                    };
                    if let Some(current) = self.cells.get_mut(cell) {
                        current.body = None;
                    }
                    self.insert(child, other, other_body, bodies, depth + 1);
                }
            }
        }
        let quadrant = self.quadrant(cell, body.x, body.y);
        let Some(child) = self.child(cell, quadrant) else {
            return;
        };
        self.insert(child, index, body, bodies, depth + 1);
    }

    fn subdivide(&mut self, cell: usize) {
        let Some(current) = self.cells.get(cell) else {
            return;
        };
        let (x, y, half) = (current.x, current.y, current.side / 2.0);
        let mut ids = [0usize; 4];
        for (quadrant, id) in ids.iter_mut().enumerate() {
            let (offset_x, offset_y) = match quadrant {
                0 => (0.0, 0.0),
                1 => (half, 0.0),
                2 => (0.0, half),
                _ => (half, half),
            };
            *id = self.cells.len();
            self.cells.push(Cell {
                cx: 0.0,
                cy: 0.0,
                count: 0.0,
                x: x + offset_x,
                y: y + offset_y,
                side: half,
                body: None,
                children: None,
            });
        }
        if let Some(current) = self.cells.get_mut(cell) {
            current.children = Some(ids);
        }
    }

    fn child(&self, cell: usize, quadrant: usize) -> Option<usize> {
        self.cells
            .get(cell)
            .and_then(|cell| cell.children)
            .and_then(|children| children.get(quadrant).copied())
    }

    fn quadrant(&self, cell: usize, px: f32, py: f32) -> usize {
        let Some(current) = self.cells.get(cell) else {
            return 0;
        };
        let half = current.side / 2.0;
        let right = px >= current.x + half;
        let down = py >= current.y + half;
        match (right, down) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        }
    }

    fn apply(&self, px: f32, py: f32, me: usize, strength: f32, fx: &mut f32, fy: &mut f32) {
        let mut stack = vec![0usize];
        while let Some(id) = stack.pop() {
            let Some(cell) = self.cells.get(id) else {
                continue;
            };
            if cell.count == 0.0 {
                continue;
            }
            let mut dx = px - cell.cx;
            let mut dy = py - cell.cy;
            if dx == 0.0 && dy == 0.0 {
                // Coincident points: nudge apart deterministically.
                dx = 0.01 * (count_as_f32(me % 7) + 1.0);
                dy = 0.01 * (count_as_f32(me % 5) + 1.0);
            }
            let distance_squared = dy.mul_add(dy, dx * dx);
            let far = cell.side * cell.side < THETA * THETA * distance_squared;
            match (cell.children, cell.body) {
                (None, Some(body)) if body == me => {}
                (Some(children), _) if !far => stack.extend(children),
                _ => {
                    let mut l = distance_squared;
                    if l < DISTANCE_MIN_SQUARED {
                        l = (DISTANCE_MIN_SQUARED * l).sqrt();
                    }
                    let weight = strength * cell.count / l;
                    *fx = dx.mul_add(weight, *fx);
                    *fy = dy.mul_add(weight, *fy);
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "tests index the fixed bodies they just built"
)]
mod tests {
    use super::{Body, Forces, Layout};
    use std::time::Instant;

    fn distance(a: &Body, b: &Body) -> f32 {
        (a.x - b.x).hypot(a.y - b.y)
    }

    #[test]
    fn linked_nodes_end_closer_than_unlinked_ones() {
        let forces = Forces {
            link_distance: 80.0,
            ..Forces::default()
        };
        let mut layout = Layout::new(4, vec![(0, 1), (2, 3)], forces);
        for _ in 0..400 {
            layout.step();
        }
        assert!(layout.is_settled());
        let linked = distance(&layout.bodies[0], &layout.bodies[1]);
        let unlinked = distance(&layout.bodies[0], &layout.bodies[2]);
        assert!(linked < unlinked, "linked {linked} unlinked {unlinked}");
        assert!(
            layout
                .bodies
                .iter()
                .all(|body| body.x.is_finite() && body.y.is_finite())
        );
    }

    #[test]
    fn coincident_and_pinned_bodies_are_stable() {
        let mut layout = Layout::new(3, vec![(0, 1)], Forces::default());
        layout.bodies[1].x = layout.bodies[0].x;
        layout.bodies[1].y = layout.bodies[0].y;
        layout.bodies[2].pinned = true;
        let (px, py) = (layout.bodies[2].x, layout.bodies[2].y);
        for _ in 0..100 {
            layout.step();
        }
        assert!(
            layout
                .bodies
                .iter()
                .all(|body| body.x.is_finite() && body.y.is_finite())
        );
        assert_eq!((layout.bodies[2].x, layout.bodies[2].y), (px, py));
        assert!(distance(&layout.bodies[0], &layout.bodies[1]) > 1.0);
    }

    #[test]
    fn collision_keeps_bodies_apart() {
        let mut layout = Layout::new(2, Vec::new(), Forces::default());
        layout.bodies[0].x = 0.0;
        layout.bodies[0].y = 0.0;
        layout.bodies[1].x = 0.0;
        layout.bodies[1].y = 0.0;
        for _ in 0..60 {
            layout.step();
        }
        let apart = distance(&layout.bodies[0], &layout.bodies[1]);
        assert!(apart >= 100.0, "bodies overlap at {apart}");
    }

    #[test]
    fn hubs_stay_apart_and_keep_their_leaves_close() {
        let forces = Forces {
            link_distance: 30.0,
            ..Forces::default()
        };
        // 0 and 1 are hubs; 2..=6 are leaves of 0 and 7..=11 leaves of 1.
        let mut edges = vec![(0, 1)];
        for leaf in 2..=6 {
            edges.push((0, leaf));
        }
        for leaf in 7..=11 {
            edges.push((1, leaf));
        }
        let mut layout = Layout::new(12, edges, forces);
        for _ in 0..600 {
            layout.step();
        }
        let hub_distance = distance(&layout.bodies[0], &layout.bodies[1]);
        let leaf_to_own = (2..=6)
            .map(|leaf| distance(&layout.bodies[leaf], &layout.bodies[0]))
            .sum::<f32>()
            / 5.0;
        let leaf_to_other = (2..=6)
            .map(|leaf| distance(&layout.bodies[leaf], &layout.bodies[1]))
            .sum::<f32>()
            / 5.0;
        assert!(
            leaf_to_own < leaf_to_other,
            "own {leaf_to_own} other {leaf_to_other}"
        );
        assert!(
            hub_distance > leaf_to_own,
            "hubs {hub_distance} leaves {leaf_to_own}"
        );
    }

    #[test]
    fn large_graphs_step_quickly() {
        let n = 5000;
        let edges: Vec<(usize, usize)> = (1..n).map(|index| (index, index / 2)).collect();
        let mut layout = Layout::new(n, edges, Forces::default());
        let started = Instant::now();
        for _ in 0..5 {
            layout.step();
        }
        assert!(started.elapsed().as_millis() < 2000);
        let (x0, y0, x1, y1) = layout.bounds();
        assert!(x1 > x0 && y1 > y0);
    }

    #[test]
    fn forces_come_from_the_config_or_their_defaults() {
        let config = crate::graph::settings::parse(
            r#"{"centerStrength":0.25,"repelStrength":4,"linkStrength":0.5,"linkDistance":90}"#,
        )
        .expect("valid graph.json");
        let forces = Forces::from_config(&config);
        assert_eq!(
            forces,
            Forces {
                center: 0.25,
                repel: 4.0,
                link: 0.5,
                link_distance: 90.0
            }
        );
        assert_eq!(
            Forces::from_config(&crate::graph::settings::GraphConfig::default()),
            Forces::default()
        );
    }

    #[test]
    fn extreme_force_config_values_are_clamped() {
        let config = crate::graph::settings::GraphConfig {
            center_strength: Some(f32::INFINITY),
            repel_strength: Some(1e20),
            link_strength: Some(f32::NAN),
            link_distance: Some(-40.0),
            ..crate::graph::settings::GraphConfig::default()
        };
        let forces = Forces::from_config(&config);
        assert_eq!(forces.center, Forces::default().center);
        assert_eq!(forces.repel, 20.0);
        assert_eq!(forces.link, Forces::default().link);
        assert_eq!(forces.link_distance, 30.0);
        let mut layout = Layout::new(2, vec![(0, 1)], forces);
        for _ in 0..300 {
            layout.step();
        }
        assert!(layout.bodies.iter().all(|body| body.x.is_finite() && body.y.is_finite()));
    }

    #[test]
    fn the_repel_slider_is_cubed_into_the_charge() {
        assert_eq!(Forces::default().charge(), 1000.0);
        assert_eq!(
            Forces {
                repel: 0.5,
                ..Forces::default()
            }
            .charge(),
            1.0
        );
        assert_eq!(
            Forces {
                repel: 6.75,
                ..Forces::default()
            }
            .charge(),
            307.546_88
        );
    }
}
