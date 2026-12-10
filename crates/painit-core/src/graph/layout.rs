// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Force-directed layout for the graph view.
//!
//! Nodes repel each other (a Barnes-Hut approximation over a quadtree, so a
//! 20k-note vault stays interactive), linked nodes attract along their edges,
//! and everything is pulled gently toward the center. The forces and their
//! defaults follow `graph.json`: `centerStrength`, `repelStrength`,
//! `linkStrength`, and `linkDistance`.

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
            center: config.center_strength.unwrap_or(default.center),
            repel: config.repel_strength.unwrap_or(default.repel),
            link: config.link_strength.unwrap_or(default.link),
            link_distance: config.link_distance.unwrap_or(default.link_distance),
        }
    }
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
    /// Node radius weight: larger nodes repel more and move less.
    pub mass: f32,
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
}

const ALPHA_MIN: f32 = 0.003;
const ALPHA_DECAY: f32 = 0.025;
const VELOCITY_DECAY: f32 = 0.6;
const THETA: f32 = 0.9;
const MAX_SPEED: f32 = 40.0;

/// Converts a node count or remainder, which is far below `f32`'s exact
/// integer range.
#[allow(
    clippy::cast_precision_loss,
    reason = "node counts stay far below f32's 24-bit exact integer range"
)]
const fn count_as_f32(value: usize) -> f32 {
    value as f32
}

impl Layout {
    /// Places `n` nodes on a spiral so the first steps are not degenerate.
    #[must_use]
    pub fn new(n: usize, edges: Vec<(usize, usize)>, forces: Forces) -> Self {
        let mut bodies = Vec::with_capacity(n);
        for index in 0..n {
            let index = count_as_f32(index);
            let angle = index * 2.399_963; // golden angle
            let radius = 12.0 * index.sqrt();
            bodies.push(Body {
                x: radius * angle.cos(),
                y: radius * angle.sin(),
                mass: 1.0,
                ..Body::default()
            });
        }
        Self {
            bodies,
            edges,
            forces,
            alpha: 1.0,
            iterations: 0,
        }
    }

    /// Returns whether the simulation has cooled enough to stop.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        self.alpha < ALPHA_MIN
    }

    /// Reheats after the user drags a node or changes a setting.
    pub const fn reheat(&mut self) {
        self.alpha = self.alpha.max(0.3);
    }

    /// Runs one simulation step.
    pub fn step(&mut self) {
        if self.is_settled() || self.bodies.is_empty() {
            return;
        }
        let n = self.bodies.len();
        let alpha = self.alpha;
        let forces = self.forces;

        // Repulsion through a quadtree.
        let tree = QuadTree::build(&self.bodies);
        let mut fx = vec![0.0f32; n];
        let mut fy = vec![0.0f32; n];
        for (index, body) in self.bodies.iter().enumerate() {
            if let (Some(force_x), Some(force_y)) = (fx.get_mut(index), fy.get_mut(index)) {
                tree.apply(
                    body.x,
                    body.y,
                    index,
                    forces.repel * 1500.0,
                    force_x,
                    force_y,
                );
            }
        }
        // Attraction along edges.
        for &(a, b) in &self.edges {
            if a == b || a >= n || b >= n {
                continue;
            }
            let (Some(first), Some(second)) = (self.bodies.get(a), self.bodies.get(b)) else {
                continue;
            };
            let dx = second.x - first.x;
            let dy = second.y - first.y;
            let dist = dx.hypot(dy).max(1.0);
            let pull = (dist - forces.link_distance) / dist * forces.link * 0.05;
            if let Some(force) = fx.get_mut(a) {
                *force = dx.mul_add(pull, *force);
            }
            if let Some(force) = fy.get_mut(a) {
                *force = dy.mul_add(pull, *force);
            }
            if let Some(force) = fx.get_mut(b) {
                *force = dx.mul_add(-pull, *force);
            }
            if let Some(force) = fy.get_mut(b) {
                *force = dy.mul_add(-pull, *force);
            }
        }
        // Centering: weak, so a large graph spreads out and the view fits it.
        for (index, body) in self.bodies.iter().enumerate() {
            if let Some(force) = fx.get_mut(index) {
                *force = (body.x * forces.center).mul_add(-0.002, *force);
            }
            if let Some(force) = fy.get_mut(index) {
                *force = (body.y * forces.center).mul_add(-0.002, *force);
            }
        }
        for (index, body) in self.bodies.iter_mut().enumerate() {
            if body.pinned {
                body.vx = 0.0;
                body.vy = 0.0;
                continue;
            }
            let (Some(force_x), Some(force_y)) = (fx.get(index), fy.get(index)) else {
                continue;
            };
            let inverse_mass = 1.0 / body.mass.max(0.1);
            body.vx = f32::mul_add(force_x * inverse_mass, alpha, body.vx) * VELOCITY_DECAY;
            body.vy = f32::mul_add(force_y * inverse_mass, alpha, body.vy) * VELOCITY_DECAY;
            let speed = body.vx.hypot(body.vy);
            if speed > MAX_SPEED {
                body.vx *= MAX_SPEED / speed;
                body.vy *= MAX_SPEED / speed;
            }
            body.x += body.vx;
            body.y += body.vy;
        }
        self.alpha = self.alpha.mul_add(-ALPHA_DECAY, self.alpha);
        self.iterations = self.iterations.saturating_add(1);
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

/// One quadtree cell: a center of mass and either one body or four children.
struct Cell {
    /// Center of mass.
    cx: f32,
    cy: f32,
    mass: f32,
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
                mass: 0.0,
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
        let total = current.mass + body.mass;
        if total > 0.0 {
            current.cx = body.x.mul_add(body.mass, current.cx * current.mass) / total;
            current.cy = body.y.mul_add(body.mass, current.cy * current.mass) / total;
            current.mass = total;
        }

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
                    // mass.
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
                mass: 0.0,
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
            if cell.mass == 0.0 {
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
                    let distance_squared = distance_squared.max(25.0);
                    let force = strength * cell.mass / distance_squared;
                    let distance = distance_squared.sqrt();
                    *fx = (dx / distance).mul_add(force, *fx);
                    *fy = (dy / distance).mul_add(force, *fy);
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
}
