#![allow(
    clippy::field_reassign_with_default,
    clippy::float_cmp,
    clippy::indexing_slicing,
    reason = "tests use fixed fixtures, build Canvas via Default, and compare exact coordinates"
)]

use super::options::{
    Axis, CanvasConfig, CardLabels, Hover, ModDrag, Modifier, Options, SnapLines, SnapTarget,
    WheelBehavior, drag_correction, guides, snap_resize, snap_targets,
};
use super::{
    ARROW, ARROW_WIDTH, Color, EDGE_INSET, EdgePath, GRID, HANDLE, Handle, MIN_NODE, Point, Rect,
    Scene, Selection, Side, Viewport, ZOOM_MAX, ZOOM_MIN, anchor, arrow_head, bounds, edge_ends,
    edge_path, edge_path_points, edge_stub, facing_side, group_members, hit_edge, hit_handle,
    hit_node, new_id, nodes_in, resolved_edge_path, side_normal, snap, snap_point, visible_nodes,
};
use crate::settings::{Canvas, Edge, EndStyle, Node, NodeType};

fn card(id: &str, x: f64, y: f64, width: f64, height: f64) -> Node {
    let mut node = Node::new(id, NodeType::Text, x, y, width, height);
    node.text = Some(id.to_owned());
    node
}

fn group(id: &str, x: f64, y: f64, width: f64, height: f64) -> Node {
    Node::new(id, NodeType::Group, x, y, width, height)
}

fn canvas(nodes: Vec<Node>, edges: Vec<Edge>) -> Canvas {
    let mut canvas = Canvas::default();
    canvas.nodes = nodes;
    canvas.edges = edges;
    canvas
}

fn sided(id: &str, from: &str, from_side: Side, to: &str, to_side: Side) -> Edge {
    let mut edge = Edge::new(id, from, to);
    edge.from_side = Some(from_side);
    edge.to_side = Some(to_side);
    edge
}

fn ids(canvas: &Canvas) -> Vec<&str> {
    canvas.nodes.iter().map(|node| node.id.as_str()).collect()
}

fn rect_of(scene: &Scene, id: &str) -> Rect {
    Rect::of(scene.node(id).expect("the node exists"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn close_point(a: Point, b: Point) -> bool {
    close(a.x, b.x) && close(a.y, b.y)
}

fn two_cards() -> Scene {
    Scene::new(canvas(
        vec![
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 300.0, 0.0, 100.0, 100.0),
        ],
        vec![sided("ab", "a", Side::Right, "b", Side::Left)],
    ))
}

// ---- Rect ----------------------------------------------------------------------

#[test]
fn between_takes_the_corners_either_way_round() {
    let rect = Rect::between(Point::new(10.0, 50.0), Point::new(-20.0, 5.0));
    assert_eq!(rect, Rect::new(-20.0, 5.0, 30.0, 45.0));
    assert_eq!(
        Rect::between(Point::new(-20.0, 5.0), Point::new(10.0, 50.0)),
        rect
    );
}

#[test]
fn union_covers_both_and_intersection_is_the_overlap() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let b = Rect::new(50.0, -50.0, 100.0, 100.0);
    assert_eq!(a.union(&b), Rect::new(0.0, -50.0, 150.0, 150.0));
    assert_eq!(a.intersection(&b), Some(Rect::new(50.0, 0.0, 50.0, 50.0)));
    assert_eq!(a.intersection(&Rect::new(100.0, 0.0, 10.0, 10.0)), None);
}

#[test]
fn encloses_needs_the_whole_rectangle_inside_and_intersects_an_overlap() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    assert!(a.encloses(&Rect::new(10.0, 10.0, 20.0, 20.0)));
    assert!(a.encloses(&a));
    assert!(!a.encloses(&Rect::new(90.0, 10.0, 20.0, 20.0)));
    assert!(a.intersects(&Rect::new(90.0, 10.0, 20.0, 20.0)));
    assert!(!a.intersects(&Rect::new(100.0, 0.0, 20.0, 20.0)));
    assert!(a.contains(Point::new(100.0, 100.0)));
    assert!(!a.contains(Point::new(100.1, 50.0)));
    assert_eq!(a.inflate(10.0), Rect::new(-10.0, -10.0, 120.0, 120.0));
}

#[test]
fn bounds_spans_the_nodes_and_is_none_for_none() {
    let nodes = [
        card("a", 0.0, 0.0, 100.0, 50.0),
        card("b", 400.0, -100.0, 100.0, 50.0),
    ];
    assert_eq!(bounds(&nodes), Some(Rect::new(0.0, -100.0, 500.0, 150.0)));
    assert_eq!(bounds(&[]), None);
}

// ---- Viewport --------------------------------------------------------------------

#[test]
fn screen_and_canvas_coordinates_invert_each_other() {
    let size = (800.0, 600.0);
    for zoom in [-2.5, -1.0, 0.0, 0.5] {
        let viewport = Viewport {
            x: 100.0,
            y: -50.0,
            zoom,
        };
        let point = Point::new(123.0, 456.0);
        assert!(close_point(
            viewport.to_canvas(viewport.to_screen(point, size), size),
            point
        ));
    }
}

#[test]
fn the_viewport_position_is_the_canvas_point_at_the_centre_of_the_view() {
    let viewport = Viewport {
        x: 100.0,
        y: -50.0,
        zoom: 1.0,
    };
    let size = (800.0, 600.0);
    assert_eq!(viewport.scale(), 2.0);
    assert_eq!(
        viewport.to_screen(Point::new(100.0, -50.0), size),
        Point::new(400.0, 300.0)
    );
    assert_eq!(
        viewport.rect_to_screen(Rect::new(100.0, -50.0, 10.0, 20.0), size),
        Rect::new(400.0, 300.0, 20.0, 40.0)
    );
}

#[test]
fn panning_moves_the_content_with_the_pointer() {
    let size = (800.0, 600.0);
    let mut viewport = Viewport {
        x: 0.0,
        y: 0.0,
        zoom: -1.0,
    };
    let under = viewport.to_canvas(Point::new(100.0, 100.0), size);
    viewport.pan(10.0, -30.0);
    assert!(close_point(
        viewport.to_screen(under, size),
        Point::new(110.0, 70.0)
    ));
}

#[test]
fn zoom_at_keeps_the_point_under_the_pointer_and_clamps() {
    let size = (800.0, 600.0);
    let at = Point::new(100.0, 500.0);
    let mut viewport = Viewport::default();
    let before = viewport.to_canvas(at, size);
    viewport.zoom_at(0.5, at, size);
    assert!(close_point(viewport.to_canvas(at, size), before));
    viewport.zoom_at(1000.0, at, size);
    assert_eq!(viewport.zoom, ZOOM_MAX);
    viewport.zoom_at(-1000.0, at, size);
    assert_eq!(viewport.zoom, ZOOM_MIN);
    assert!(close_point(viewport.to_canvas(at, size), before));
}

#[test]
fn fit_frames_the_rectangle_with_padding_and_clamps() {
    let size = (800.0, 600.0);
    let rect = Rect::new(0.0, 0.0, 1400.0, 500.0);
    let viewport = Viewport::fit(rect, size, 50.0);
    let raw = 0.5f64.log2();
    assert!(close(viewport.zoom, raw.clamp(ZOOM_MIN, ZOOM_MAX)));
    assert_eq!(Point::new(viewport.x, viewport.y), rect.center());
    let on_screen = viewport.rect_to_screen(rect, size);
    assert!(close(on_screen.x, 50.0) && close(on_screen.width, 700.0));
    let tiny = Viewport::fit(Rect::new(0.0, 0.0, 1.0, 1.0), size, 0.0);
    assert_eq!(tiny.zoom, ZOOM_MAX);
    let huge = Viewport::fit(Rect::new(0.0, 0.0, 1e9, 1e9), size, 0.0);
    assert_eq!(huge.zoom, ZOOM_MIN);
}

#[test]
fn visible_is_the_canvas_rectangle_the_view_shows() {
    let size = (800.0, 600.0);
    assert_eq!(
        Viewport::default().visible(size),
        Rect::new(-400.0, -300.0, 800.0, 600.0)
    );
}

#[test]
fn zoom_step_zooms_around_the_centre_and_reset_goes_home() {
    let size = (800.0, 600.0);
    let mut viewport = Viewport {
        x: 100.0,
        y: 50.0,
        zoom: 0.0,
    };
    viewport.zoom_step(0.5, size);
    assert!(
        close(viewport.x, 100.0) && close(viewport.y, 50.0),
        "the centre stays put"
    );
    viewport.reset();
    assert_eq!(viewport, Viewport::default());
}

// ---- Color ---------------------------------------------------------------------

#[test]
fn colors_parse_presets_hex_and_reject_garbage() {
    for preset in 1..=6u8 {
        assert_eq!(
            Color::parse(Some(&preset.to_string())),
            Color::Preset(preset)
        );
    }
    assert_eq!(Color::parse(Some("#ff0000")), Color::Hex(0x00ff_0000));
    assert_eq!(Color::parse(Some("#FF00aB")), Color::Hex(0x00ff_00ab));
    for bad in ["0", "7", "9", "", " 1", "red", "#abc", "#gggggg"] {
        assert_eq!(Color::parse(Some(bad)), Color::Default, "{bad:?}");
    }
    assert_eq!(Color::parse(None), Color::Default);
    assert_eq!(Color::Hex(0xab).to_file().as_deref(), Some("#0000ab"));
}

// ---- anchors and edges -----------------------------------------------------------

#[test]
fn anchors_are_the_middles_of_the_sides() {
    let rect = Rect::new(10.0, 20.0, 100.0, 40.0);
    assert_eq!(anchor(&rect, Side::Top), Point::new(60.0, 20.0));
    assert_eq!(anchor(&rect, Side::Right), Point::new(110.0, 40.0));
    for side in [Side::Top, Side::Right, Side::Bottom, Side::Left] {
        let normal = side_normal(side);
        assert!(close(normal.x * normal.x + normal.y * normal.y, 1.0));
    }
}

#[test]
fn facing_side_is_the_side_the_target_lies_beyond() {
    let square = Rect::new(0.0, 0.0, 100.0, 100.0);
    assert_eq!(facing_side(&square, Point::new(300.0, 50.0)), Side::Right);
    assert_eq!(facing_side(&square, Point::new(-300.0, 50.0)), Side::Left);
    assert_eq!(facing_side(&square, Point::new(50.0, 300.0)), Side::Bottom);
    assert_eq!(facing_side(&square, Point::new(50.0, -300.0)), Side::Top);
    let wide = Rect::new(0.0, 0.0, 400.0, 100.0);
    assert_eq!(facing_side(&wide, Point::new(300.0, 300.0)), Side::Bottom);
}

#[test]
fn a_straight_edge_runs_between_the_anchors() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let b = Rect::new(300.0, 0.0, 100.0, 100.0);
    let path = edge_path(&a, Side::Right, &b, Side::Left);
    assert_eq!(path.from, Point::new(100.0 + EDGE_INSET, 50.0));
    assert_eq!(path.to, Point::new(300.0 - EDGE_INSET, 50.0));
    assert_eq!(
        edge_stub(anchor(&a, Side::Right), Side::Right),
        (Point::new(100.0, 50.0), path.from)
    );
    assert_eq!(path.point_at(0.0), path.from);
    assert_eq!(path.point_at(1.0), path.to);
    assert!(close_point(path.midpoint(), Point::new(200.0, 50.0)));
    assert_eq!(path.flatten(4).len(), 5);
    assert!(close(path.length(), 200.0 - 2.0 * EDGE_INSET));
    assert!(close(path.distance_to(Point::new(200.0, 150.0)), 100.0));
    assert_eq!(path.flatten(0).len(), 2);
}

#[test]
fn tangents_follow_the_side_normals_at_the_ends() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let below_right = Rect::new(300.0, 300.0, 100.0, 100.0);
    let path = edge_path(&a, Side::Right, &below_right, Side::Left);
    assert!(close_point(path.tangent_at(0.0), Point::new(1.0, 0.0)));
    assert!(close_point(path.tangent_at(1.0), Point::new(1.0, 0.0)));
    let down = edge_path(&a, Side::Bottom, &below_right, Side::Top);
    assert!(close_point(down.tangent_at(0.0), Point::new(0.0, 1.0)));
}

#[test]
fn a_degenerate_curve_still_has_a_tangent() {
    let dot = EdgePath {
        from: Point::new(3.0, 3.0),
        c1: Point::new(3.0, 3.0),
        c2: Point::new(3.0, 3.0),
        to: Point::new(3.0, 3.0),
    };
    assert_eq!(dot.tangent_at(0.5), Point::new(1.0, 0.0));
    assert_eq!(dot.length(), 0.0);
    assert_eq!(dot.bounds(), Rect::new(3.0, 3.0, 0.0, 0.0));
}

#[test]
fn edge_bounds_contain_every_point_of_the_curve() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let b = Rect::new(-300.0, 400.0, 100.0, 100.0);
    let path = edge_path(&a, Side::Bottom, &b, Side::Top);
    let bounds = path.bounds();
    for point in path.flatten(64) {
        assert!(bounds.inflate(1e-9).contains(point));
    }
    assert!(path.length() >= path.from.distance(path.to) - 1e-9);
}

#[test]
fn edge_path_points_is_the_curve_behind_edge_path() {
    let a = Rect::new(0.0, 0.0, 100.0, 100.0);
    let b = Rect::new(300.0, 0.0, 100.0, 100.0);
    assert_eq!(
        edge_path(&a, Side::Right, &b, Side::Left),
        edge_path_points(
            anchor(&a, Side::Right),
            Side::Right,
            anchor(&b, Side::Left),
            Side::Left
        )
    );
    let point = Point::new(5.0, 5.0);
    let tiny = edge_path_points(point, Side::Right, point, Side::Left);
    assert!(tiny.c1.x > point.x && tiny.c2.x < point.x);
}

#[test]
fn arrow_heads_point_along_the_direction() {
    let head = arrow_head(Point::new(100.0, 0.0), Point::new(1.0, 0.0), ARROW);
    assert_eq!(head[0], Point::new(100.0, 0.0));
    let base = 100.0 - ARROW;
    assert!(close_point(head[1], Point::new(base, ARROW_WIDTH / 2.0)));
    assert!(close_point(head[2], Point::new(base, -ARROW_WIDTH / 2.0)));
}

#[test]
fn edge_ends_apply_obsidians_defaults() {
    let mut edge = Edge::new("e", "a", "b");
    assert_eq!(
        edge_ends(&edge),
        (EndStyle::None, EndStyle::Arrow),
        "an arrow at the end only"
    );
    edge.from_end = Some(EndStyle::Arrow);
    edge.to_end = Some(EndStyle::None);
    assert_eq!(edge_ends(&edge), (EndStyle::Arrow, EndStyle::None));
}

// ---- hit testing -----------------------------------------------------------------

#[test]
fn hit_node_prefers_the_later_card_and_cards_over_groups() {
    let canvas = canvas(
        vec![
            group("g", 0.0, 0.0, 500.0, 500.0),
            card("a", 100.0, 100.0, 100.0, 100.0),
            card("b", 150.0, 150.0, 100.0, 100.0),
            group("over", 0.0, 0.0, 500.0, 500.0),
        ],
        vec![],
    );
    assert_eq!(hit_node(&canvas, Point::new(175.0, 175.0)), Some(2));
    assert_eq!(hit_node(&canvas, Point::new(110.0, 110.0)), Some(1));
    assert_eq!(hit_node(&canvas, Point::new(400.0, 400.0)), Some(3));
    assert_eq!(hit_node(&canvas, Point::new(600.0, 600.0)), None);
}

#[test]
fn hit_edge_takes_the_nearest_within_tolerance() {
    let canvas = canvas(
        vec![
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 300.0, 0.0, 100.0, 100.0),
            card("c", 0.0, 100.0, 100.0, 100.0),
            card("d", 300.0, 100.0, 100.0, 100.0),
        ],
        vec![
            sided("ab", "a", Side::Right, "b", Side::Left),
            sided("cd", "c", Side::Right, "d", Side::Left),
            Edge::new("dangling", "a", "gone"),
        ],
    );
    assert_eq!(hit_edge(&canvas, Point::new(200.0, 55.0), 8.0), Some(0));
    assert_eq!(hit_edge(&canvas, Point::new(200.0, 70.0), 8.0), None);
    assert_eq!(hit_edge(&canvas, Point::new(200.0, 70.0), 25.0), Some(0));
    assert_eq!(hit_edge(&canvas, Point::new(200.0, 110.0), 100.0), Some(1));
}

#[test]
fn resolved_edge_path_fills_in_facing_sides_and_skips_a_missing_node() {
    let canvas = canvas(
        vec![
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 300.0, 0.0, 100.0, 100.0),
        ],
        vec![],
    );
    let path = resolved_edge_path(&canvas, &Edge::new("e", "a", "b")).expect("both nodes exist");
    assert_eq!(path.from, Point::new(100.0 + EDGE_INSET, 50.0));
    let mut explicit = Edge::new("f", "a", "b");
    explicit.from_side = Some(Side::Top);
    explicit.to_side = Some(Side::Bottom);
    let path = resolved_edge_path(&canvas, &explicit).expect("both nodes exist");
    assert_eq!(path.from, Point::new(50.0, -EDGE_INSET));
    assert!(resolved_edge_path(&canvas, &Edge::new("g", "a", "zzz")).is_none());
}

#[test]
fn a_marquee_and_the_view_take_the_nodes_they_touch() {
    let canvas = canvas(
        vec![
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 200.0, 0.0, 100.0, 100.0),
            card("c", 1000.0, 1000.0, 100.0, 100.0),
        ],
        vec![],
    );
    let marquee = Rect::new(50.0, 50.0, 200.0, 20.0);
    assert_eq!(nodes_in(&canvas, &marquee), vec![0, 1]);
    assert_eq!(visible_nodes(&canvas, &marquee), vec![0, 1]);
    assert_eq!(
        nodes_in(&canvas, &Rect::new(100.0, 0.0, 100.0, 100.0)),
        Vec::<usize>::new()
    );
}

#[test]
fn group_members_are_the_nodes_wholly_inside() {
    let canvas = canvas(
        vec![
            group("g", 0.0, 0.0, 500.0, 500.0),
            card("inside", 10.0, 10.0, 100.0, 100.0),
            card("straddling", 450.0, 10.0, 100.0, 100.0),
            group("nested", 200.0, 200.0, 100.0, 100.0),
            card("outside", 900.0, 900.0, 10.0, 10.0),
            card("flush", 400.0, 400.0, 100.0, 100.0),
        ],
        vec![],
    );
    assert_eq!(group_members(&canvas, 0), vec![1, 3, 5]);
    assert_eq!(group_members(&canvas, 99), Vec::<usize>::new());
}

// ---- resize handles ----------------------------------------------------------------

#[test]
fn handle_positions_sit_on_the_rectangle() {
    let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
    assert_eq!(Handle::Top.position(&rect), Point::new(100.0, 0.0));
    assert_eq!(Handle::Right.position(&rect), Point::new(200.0, 50.0));
    assert_eq!(
        Handle::BottomRight.position(&rect),
        Point::new(200.0, 100.0)
    );
    assert_eq!(Handle::ALL.len(), 8);
}

#[test]
fn each_handle_moves_only_its_sides() {
    let rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    let cases = [
        (Handle::Top, Rect::new(100.0, 120.0, 400.0, 280.0)),
        (Handle::Right, Rect::new(100.0, 100.0, 410.0, 300.0)),
        (Handle::Left, Rect::new(110.0, 100.0, 390.0, 300.0)),
        (Handle::TopLeft, Rect::new(110.0, 120.0, 390.0, 280.0)),
        (Handle::BottomRight, Rect::new(100.0, 100.0, 410.0, 320.0)),
    ];
    for (handle, expected) in cases {
        assert_eq!(handle.resize(&rect, 10.0, 20.0, MIN_NODE), expected);
    }
}

#[test]
fn resizing_past_the_opposite_side_stops_at_the_minimum() {
    let rect = Rect::new(100.0, 100.0, 400.0, 300.0);
    let (min_width, min_height) = MIN_NODE;
    let left = Handle::Left.resize(&rect, 1000.0, 0.0, MIN_NODE);
    assert_eq!(
        left,
        Rect::new(rect.right() - min_width, 100.0, min_width, 300.0)
    );
    let corner = Handle::TopLeft.resize(&rect, 1000.0, 1000.0, MIN_NODE);
    assert_eq!(
        corner,
        Rect::new(
            rect.right() - min_width,
            rect.bottom() - min_height,
            min_width,
            min_height
        )
    );
}

#[test]
fn hit_handle_finds_the_handle_within_its_size_and_nothing_elsewhere() {
    let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
    let half = HANDLE / 2.0;
    assert_eq!(
        hit_handle(&rect, Point::new(200.0 + half, 50.0), HANDLE),
        Some(Handle::Right)
    );
    assert_eq!(hit_handle(&rect, Point::new(100.0, 50.0), HANDLE), None);
}

// ---- snapping and ids ----------------------------------------------------------------

#[test]
fn snap_rounds_to_the_grid() {
    assert_eq!(snap(0.0), 0.0);
    assert_eq!(snap(GRID * 1.4), GRID);
    assert_eq!(snap(GRID * 1.6), 2.0 * GRID);
    assert_eq!(
        snap_point(Point::new(GRID * 2.3, -GRID * 2.7)),
        Point::new(2.0 * GRID, -3.0 * GRID)
    );
}

#[test]
fn new_ids_are_sixteen_lowercase_hex_digits_and_differ() {
    let first = new_id();
    let second = new_id();
    for id in [&first, &second] {
        assert_eq!(id.len(), 16, "{id}");
        assert!(
            id.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
    }
    assert_ne!(first, second);
}

// ---- Selection -------------------------------------------------------------------------

#[test]
fn selection_toggles_and_queries() {
    let mut selection = Selection::default();
    assert!(selection.is_empty());
    selection.toggle_node("a");
    selection.toggle_edge("e");
    assert!(selection.has_node("a") && selection.has_edge("e"));
    selection.toggle_node("a");
    assert!(!selection.has_node("a"));
    selection.toggle_node("b");
    selection.toggle_node("c");
    assert_eq!(selection.nodes, ["b", "c"]);
    selection.clear();
    assert!(selection.is_empty());
}

#[test]
fn retain_present_drops_ids_the_canvas_lost() {
    let scene = two_cards();
    let mut selection = Selection {
        nodes: vec!["a".into(), "gone".into(), "b".into()],
        edges: vec!["ab".into(), "nope".into()],
    };
    selection.retain_present(&scene.canvas);
    assert_eq!(selection.nodes, ["a", "b"]);
    assert_eq!(selection.edges, ["ab"]);
}

// ---- Scene: history ---------------------------------------------------------------------

#[test]
fn a_drag_is_one_undo_step() {
    let mut scene = two_cards();
    scene.selection = Selection::only_node("a");
    scene.begin();
    for _ in 0..10 {
        scene.move_selection(1.0, 2.0);
    }
    scene.commit();
    assert_eq!(rect_of(&scene, "a"), Rect::new(10.0, 20.0, 100.0, 100.0));
    assert!(scene.can_undo() && !scene.can_redo() && scene.is_dirty());
    assert!(scene.undo());
    assert_eq!(rect_of(&scene, "a"), Rect::new(0.0, 0.0, 100.0, 100.0));
    assert!(!scene.undo());
    assert!(scene.redo());
    assert_eq!(rect_of(&scene, "a"), Rect::new(10.0, 20.0, 100.0, 100.0));
}

#[test]
fn a_commit_without_change_records_nothing_and_begin_twice_keeps_the_first_snapshot() {
    let mut scene = two_cards();
    scene.begin();
    scene.commit();
    assert!(!scene.can_undo() && !scene.is_dirty());
    scene.selection = Selection::only_node("a");
    scene.begin();
    scene.move_selection(5.0, 0.0);
    scene.begin();
    scene.move_selection(5.0, 0.0);
    scene.commit();
    assert!(scene.undo());
    assert_eq!(rect_of(&scene, "a").x, 0.0);
}

#[test]
fn edit_wraps_a_closure_and_a_new_edit_clears_the_redo_stack() {
    let mut scene = two_cards();
    scene.edit(|canvas| canvas.nodes[0].x = 50.0);
    assert!(scene.can_undo() && scene.is_dirty());
    scene.edit(|_| {});
    assert_eq!(scene.undo_depth(), 1);
    scene.undo();
    assert!(scene.can_redo());
    scene.edit(|canvas| canvas.nodes[1].y = 7.0);
    assert!(!scene.can_redo());
}

#[test]
fn canvas_history_keeps_only_the_newest_steps() {
    let mut scene = two_cards();
    for step in 0..150_u32 {
        scene.edit(|canvas| canvas.nodes[0].x = f64::from(step));
    }
    assert_eq!(scene.undo_depth(), 100);
    while scene.undo() {}
    assert_eq!(scene.redo_depth(), 100);
}

#[test]
fn reload_takes_the_new_file_and_forgets_the_history() {
    let mut scene = two_cards();
    scene.edit(|canvas| canvas.nodes[0].x = 50.0);
    scene.selection = Selection {
        nodes: vec!["a".into(), "b".into()],
        edges: vec!["ab".into()],
    };
    scene.reload(canvas(vec![card("b", 0.0, 0.0, 10.0, 10.0)], vec![]));
    assert_eq!(ids(&scene.canvas), ["b"]);
    assert_eq!(scene.selection, Selection::only_node("b"));
    assert!(!scene.can_undo() && !scene.can_redo() && !scene.is_dirty());
}

#[test]
fn mark_saved_clears_dirty_and_history_moves_dirty_it_again() {
    let mut scene = two_cards();
    scene.edit(|canvas| canvas.nodes[0].x = 50.0);
    scene.mark_saved();
    assert!(!scene.is_dirty());
    scene.undo();
    assert!(scene.is_dirty());
}

// ---- Scene: lookups and mutators ---------------------------------------------------------

#[test]
fn lookups_find_nodes_and_edges_by_id() {
    let mut scene = two_cards();
    assert_eq!(scene.node_index("b"), Some(1));
    assert_eq!(scene.node("a").map(|node| node.x), Some(0.0));
    assert_eq!(
        scene.edge("ab").map(|edge| edge.from_node.as_str()),
        Some("a")
    );
    scene.node_mut("a").expect("a exists").x = 9.0;
    scene.edge_mut("ab").expect("ab exists").label = Some("L".into());
    assert_eq!(scene.node("a").map(|node| node.x), Some(9.0));
    assert_eq!(
        scene.edge("ab").and_then(|edge| edge.label.as_deref()),
        Some("L")
    );
}

#[test]
fn selection_bounds_spans_the_selected_nodes() {
    let mut scene = two_cards();
    assert_eq!(scene.selection_bounds(), None);
    scene.selection = Selection::only_node("a");
    scene.selection.toggle_node("b");
    assert_eq!(
        scene.selection_bounds(),
        Some(Rect::new(0.0, 0.0, 400.0, 100.0))
    );
}

#[test]
fn adding_cards_uses_the_default_sizes_and_selects_them() {
    let mut scene = Scene::new(Canvas::default());
    let text = scene.add_text_card(Point::new(5.0, 5.0), "hello");
    assert_eq!(
        rect_of(&scene, &text),
        Rect::new(5.0, 5.0, super::DEFAULT_CARD.0, super::DEFAULT_CARD.1)
    );
    assert_eq!(scene.selection, Selection::only_node(&text));
    let file = scene.add_file_card(Point::new(0.0, 0.0), "Notes/Plan.md", Some("#Goals"));
    assert_eq!(
        scene.node(&file).and_then(|node| node.subpath.as_deref()),
        Some("#Goals")
    );
    let link = scene.add_link_card(Point::new(0.0, 0.0), "https://example.com");
    assert_eq!(
        scene.node(&link).and_then(|node| node.url.as_deref()),
        Some("https://example.com")
    );
}

#[test]
fn add_group_goes_beneath_every_card_and_gets_the_default_label() {
    let mut scene = two_cards();
    let id = scene.add_group(Rect::new(-10.0, -10.0, 500.0, 200.0), None);
    assert_eq!(ids(&scene.canvas), [id.as_str(), "a", "b"]);
    assert_eq!(
        scene.node(&id).and_then(|node| node.label.as_deref()),
        Some("Untitled group")
    );
    assert_eq!(scene.selection, Selection::only_node(&id));
}

#[test]
fn add_edge_records_both_sides_and_selects_the_edge() {
    let mut scene = two_cards();
    let id = scene.add_edge("a", Side::Bottom, "b", Side::Top);
    let edge = scene.edge(&id).expect("the edge exists");
    assert_eq!(
        (edge.from_side, edge.to_side),
        (Some(Side::Bottom), Some(Side::Top))
    );
    assert_eq!(scene.selection, Selection::only_edge(&id));
}

#[test]
fn moving_a_group_carries_its_members_exactly_once() {
    let mut scene = Scene::new(canvas(
        vec![
            group("g", -50.0, -50.0, 500.0, 200.0),
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 300.0, 0.0, 100.0, 100.0),
        ],
        vec![],
    ));
    scene.selection = Selection {
        nodes: vec!["g".into(), "a".into()],
        edges: vec![],
    };
    assert_eq!(scene.carried_nodes(), vec![0, 1, 2]);
    scene.move_selection(10.0, 20.0);
    assert_eq!(rect_of(&scene, "g"), Rect::new(-40.0, -30.0, 500.0, 200.0));
    assert_eq!(rect_of(&scene, "a"), Rect::new(10.0, 20.0, 100.0, 100.0));
}

#[test]
fn nudging_lands_every_carried_node_on_the_grid() {
    let mut scene = two_cards();
    scene.selection = Selection::only_node("a");
    scene.node_mut("a").expect("a exists").x = 7.0;
    scene.nudge_selection(super::NUDGE, 0.0);
    assert_eq!(rect_of(&scene, "a").x, GRID);
}

#[test]
fn deleting_the_selection_takes_the_edges_that_touched_it() {
    let mut scene = two_cards();
    scene.selection = Selection::only_node("a");
    scene.delete_selection();
    assert_eq!(ids(&scene.canvas), ["b"]);
    assert_eq!(scene.canvas.edges, Vec::new());
}

#[test]
fn set_edge_ends_writes_only_the_non_default_styles() {
    let mut scene = two_cards();
    scene.set_edge_ends("ab", EndStyle::Arrow, EndStyle::None);
    let edge = scene.edge("ab").expect("ab exists");
    assert_eq!(edge.from_end, Some(EndStyle::Arrow));
    assert_eq!(edge.to_end, Some(EndStyle::None));
    scene.set_edge_ends("ab", EndStyle::None, EndStyle::Arrow);
    let edge = scene.edge("ab").expect("ab exists");
    assert_eq!(edge.from_end, None);
    assert_eq!(edge.to_end, None);
}

#[test]
fn flip_edge_swaps_the_ends_with_their_sides() {
    let mut scene = two_cards();
    scene.flip_edge("ab");
    let edge = scene.edge("ab").expect("ab exists");
    assert_eq!((edge.from_node.as_str(), edge.to_node.as_str()), ("b", "a"));
    assert_eq!(
        (edge.from_side, edge.to_side),
        (Some(Side::Left), Some(Side::Right))
    );
}

// ---- copy and paste ---------------------------------------------------------------

fn chain() -> Scene {
    Scene::new(canvas(
        vec![
            group("g", -50.0, -50.0, 500.0, 200.0),
            card("a", 0.0, 0.0, 100.0, 100.0),
            card("b", 300.0, 0.0, 100.0, 100.0),
            card("c", 600.0, 0.0, 100.0, 100.0),
        ],
        vec![
            sided("ab", "a", Side::Right, "b", Side::Left),
            sided("bc", "b", Side::Right, "c", Side::Left),
        ],
    ))
}

#[test]
fn copy_selection_takes_the_nodes_and_the_edges_among_them_with_ids_kept() {
    let mut scene = chain();
    scene.selection = Selection {
        nodes: vec!["b".into(), "a".into()],
        edges: vec!["bc".into()],
    };
    let clip = scene.copy_selection();
    assert_eq!(ids(&clip), ["a", "b"]);
    assert_eq!(clip.edges.len(), 1);
    assert_eq!(clip.edges[0].id, "ab");

    scene.selection = Selection::only_node("g");
    let clip = scene.copy_selection();
    assert_eq!(ids(&clip), ["g", "a", "b"]);
}

#[test]
fn the_clipboard_text_is_a_canvas_file() {
    let mut scene = chain();
    scene.selection = Selection {
        nodes: vec!["a".into(), "b".into()],
        edges: vec![],
    };
    let text = scene.copy_selection().to_json();
    assert!(text.starts_with("{\n\t\"nodes\":[\n"));
    let back = Canvas::from_json(&text).expect("the clipboard parses as a canvas");
    assert_eq!(back, scene.copy_selection());
}

#[test]
fn paste_gives_fresh_ids_remaps_edges_and_lands_at_the_point() {
    let mut scene = chain();
    scene.selection = Selection {
        nodes: vec!["a".into(), "b".into()],
        edges: vec![],
    };
    let clip = scene.copy_selection();
    scene.begin();
    let pasted = scene.paste(&clip, Some(Point::new(1000.0, 2000.0)));
    scene.commit();
    assert_eq!(pasted.len(), 2);
    assert_eq!(
        rect_of(&scene, &pasted[0]),
        Rect::new(1000.0, 2000.0, 100.0, 100.0)
    );
    assert_eq!(
        rect_of(&scene, &pasted[1]),
        Rect::new(1300.0, 2000.0, 100.0, 100.0)
    );
    let edge = &scene.canvas.edges[2];
    assert_eq!(
        (edge.from_node.as_str(), edge.to_node.as_str()),
        (pasted[0].as_str(), pasted[1].as_str())
    );
    assert_eq!(scene.canvas.edges.len(), 3);
}

#[test]
fn paste_in_place_steps_one_grid_cell_and_drops_edges_to_nodes_outside_the_clip() {
    let mut scene = chain();
    let mut clip = canvas(
        vec![
            card("x", 100.0, 200.0, 50.0, 50.0),
            card("y", 400.0, 300.0, 50.0, 50.0),
        ],
        vec![Edge::new("xy", "x", "y"), Edge::new("xq", "x", "q")],
    );
    clip.nodes[0].color = Some("3".into());
    let pasted = scene.paste(&clip, None);
    assert_eq!(
        rect_of(&scene, &pasted[0]),
        Rect::new(100.0 + GRID, 200.0 + GRID, 50.0, 50.0)
    );
    assert_eq!(scene.canvas.edges.len(), 3);
    assert_eq!(scene.paste(&Canvas::default(), None), Vec::<String>::new());
}

// ---- options -----------------------------------------------------------------------

#[test]
fn absent_keys_and_unknown_strings_are_obsidians_defaults() {
    let options = Options::default();
    assert!(options.snap_to_grid && options.snap_to_objects);
    assert_eq!(options.wheel, WheelBehavior::Pan);
    assert_eq!(options.mod_drag, ModDrag::Menu);
    assert_eq!(options.card_labels, CardLabels::Always);
    assert_eq!(options.zoom_breakpoint, 0.0);
}

#[test]
fn ctrl_swaps_what_the_wheel_does() {
    let pan = Options::default();
    assert!(!pan.wheel_zooms(Modifier::Plain));
    assert!(pan.wheel_zooms(Modifier::Ctrl));
    let zoom = Options {
        wheel: WheelBehavior::Zoom,
        ..pan
    };
    assert!(zoom.wheel_zooms(Modifier::Plain));
    assert!(!zoom.wheel_zooms(Modifier::Ctrl));
}

#[test]
fn the_zoom_threshold_moves_where_card_content_hides() {
    for (breakpoint, boundary) in [(0.0, -1.7), (0.5, -2.2), (-0.7, -1.0)] {
        let options = Options {
            zoom_breakpoint: breakpoint,
            ..Options::default()
        };
        assert!((options.content_threshold() - boundary).abs() < 1e-9);
        assert!(options.content_hidden(boundary - 0.01));
        assert!(!options.content_hidden(boundary + 0.01));
    }
}

#[test]
fn card_names_follow_show_card_names() {
    let mut options = Options::default();
    assert!(options.shows_card_label(Hover::Away));
    options.card_labels = CardLabels::Hover;
    assert!(!options.shows_card_label(Hover::Away));
    assert!(options.shows_card_label(Hover::Over));
    options.card_labels = CardLabels::Never;
    assert!(!options.shows_card_label(Hover::Over));
}

#[test]
fn canvas_config_writes_obsidians_keys_and_keeps_unknown_ones() {
    let first = CanvasConfig::default()
        .toggled(SnapTarget::Grid)
        .with_snap_keys();
    assert_eq!(
        serde_json::to_string_pretty(&first).expect("serialized"),
        "{\n  \"snapToObjects\": true,\n  \"snapToGrid\": false\n}"
    );
    let objects = first
        .toggled(SnapTarget::Objects)
        .with_wheel_behavior(WheelBehavior::Zoom)
        .with_zoom_breakpoint(0.5);
    assert_eq!(
        serde_json::to_string(&objects).expect("serialized"),
        r#"{"snapToObjects":false,"snapToGrid":false,"defaultWheelBehavior":"zoom","zoomBreakpoint":0.5}"#
    );
    let held: CanvasConfig = serde_json::from_str(
        r#"{"zoomBreakpoint":0.5,"someFutureKey":{"a":[1]},"snapToObjects":true}"#,
    )
    .expect("config");
    let next = held.toggled(SnapTarget::Grid).with_snap_keys();
    let next_json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&next).expect("serialized"))
            .expect("valid JSON");
    assert_eq!(
        next_json,
        serde_json::json!({
            "zoomBreakpoint": 0.5,
            "someFutureKey": {"a": [1]},
            "snapToObjects": true,
            "snapToGrid": false
        })
    );
    assert_eq!(Options::from_config(&next).zoom_breakpoint, 0.5);
    assert_eq!(
        serde_json::to_string(&CanvasConfig::default().with_zoom_breakpoint(2.0))
            .expect("serialized"),
        r#"{"zoomBreakpoint":2}"#
    );
}

const B: Rect = Rect::new(400.0, 0.0, 200.0, 100.0);

fn a_at(x: f64, y: f64) -> Rect {
    Rect::new(x, y, 100.0, 100.0)
}

fn land_x(x: f64, scale: f64) -> f64 {
    let options = Options {
        snap_to_grid: false,
        ..Options::default()
    };
    let correction = drag_correction(
        &options,
        Point::new(x, 300.0),
        &[a_at(x, 300.0)],
        &[B],
        scale,
        (Axis::Moved, Axis::Still),
    );
    x + correction.x
}

#[test]
fn cards_snap_to_each_others_lines_within_fifteen_pixels() {
    for (x, want) in [
        (395.0, 400.0),
        (412.0, 400.0),
        (414.5, 400.0),
        (415.5, 416.0),
        (445.0, 450.0),
        (495.0, 500.0),
        (597.0, 600.0),
        (296.0, 300.0),
        (304.0, 300.0),
    ] {
        assert_eq!(land_x(x, 1.0), want, "x {x} at scale 1");
    }
    assert_eq!(land_x(407.5, 2.0), 400.0);
    assert_eq!(land_x(408.0, 2.0), 408.0);
    assert_eq!(land_x(424.0, 0.5), 400.0);
    assert_eq!(land_x(470.0, 0.25), 450.0);
}

#[test]
fn an_axis_the_drag_did_not_move_along_does_not_snap() {
    let options = Options::default();
    let correction = drag_correction(
        &options,
        Point::new(405.0, 260.0),
        &[a_at(405.0, 260.0)],
        &[B],
        1.0,
        (Axis::Still, Axis::Moved),
    );
    assert_eq!((405.0 + correction.x, 260.0 + correction.y), (405.0, 260.0));
    let grid = Options {
        snap_to_objects: false,
        ..options
    };
    let correction = drag_correction(
        &grid,
        Point::new(37.0, 307.0),
        &[],
        &[],
        1.0,
        (Axis::Moved, Axis::Still),
    );
    assert_eq!((37.0 + correction.x, 307.0 + correction.y), (40.0, 307.0));
}

#[test]
fn objects_win_over_the_grid_and_alt_leaves_whole_units() {
    let options = Options::default();
    let correction = drag_correction(
        &options,
        Point::new(413.0, 300.0),
        &[a_at(413.0, 300.0)],
        &[B],
        1.0,
        (Axis::Moved, Axis::Still),
    );
    assert_eq!(413.0 + correction.x, 400.0);
    let free = options.without_snapping();
    let correction = drag_correction(
        &free,
        Point::new(403.0, 300.0),
        &[a_at(403.0, 300.0)],
        &[B],
        1.0,
        (Axis::Moved, Axis::Still),
    );
    assert_eq!(403.0 + correction.x, 403.0);
}

#[test]
fn groups_are_not_snapped_to() {
    let canvas = canvas(
        vec![
            card("a", 405.0, 300.0, 100.0, 100.0),
            card("b", 400.0, 0.0, 200.0, 100.0),
            group("g", 900.0, 300.0, 300.0, 300.0),
        ],
        vec![],
    );
    assert_eq!(snap_targets(&canvas, &[0]), vec![B]);
}

#[test]
fn a_resized_side_snaps_to_objects_then_the_grid() {
    let options = Options::default();
    let origin = Rect::new(100.0, 200.0, 100.0, 100.0);
    let target = Handle::Right.resize(&origin, 196.0, 0.0, MIN_NODE);
    let rect = snap_resize(
        &options,
        Handle::Right,
        &origin,
        &target,
        &[B],
        15.0,
        MIN_NODE,
    );
    assert_eq!((rect.x, rect.width), (100.0, 300.0));
    let grid = Options {
        snap_to_objects: false,
        ..options
    };
    let origin = Rect::new(7.0, 307.0, 103.0, 107.0);
    let target = Handle::Right.resize(&origin, 25.0, 0.0, MIN_NODE);
    let rect = snap_resize(&grid, Handle::Right, &origin, &target, &[], 15.0, MIN_NODE);
    assert_eq!((rect.x, rect.width), (7.0, 133.0));
    let target = Handle::Right.resize(&origin, 25.4, 0.0, MIN_NODE);
    let rect = snap_resize(
        &options.without_snapping(),
        Handle::Right,
        &origin,
        &target,
        &[B],
        15.0,
        MIN_NODE,
    );
    assert_eq!(rect.width, 128.0);
}

#[test]
fn guides_run_through_every_point_on_a_shared_line() {
    let guide = guides(&[a_at(400.0, 150.0)], &[B]);
    let line = |x: f64| {
        guide
            .iter()
            .find(|guide| guide.from.x == x && guide.to.x == x)
    };
    let line = line(400.0).expect("the x 400 line");
    assert_eq!((line.from.y, line.to.y), (0.0, 250.0));
    assert_eq!(line.points.len(), 4);
    assert_eq!(guide.len(), 2);
    assert_eq!(guides(&[a_at(0.0, 300.0)], &[B]), Vec::new());
}

#[test]
fn indexed_snapping_keeps_the_first_listed_line_on_a_tie() {
    // Lines 8 to the left and 8 to the right of the moving card's left side.
    let below = Rect::new(-108.0, 300.0, 100.0, 100.0);
    let above = Rect::new(8.0, 300.0, 100.0, 100.0);
    let moving = [Rect::new(0.0, 0.0, 1000.0, 100.0)];
    let moved = (Axis::Moved, Axis::Still);
    let snapped = |others: &[Rect]| SnapLines::new(others).object_snap(&moving, 10.0, moved).0;
    assert_eq!(snapped(&[below, above]), Some(-8.0));
    assert_eq!(snapped(&[above, below]), Some(8.0));
    assert_eq!(snapped(&[]), None);
}

#[test]
fn guides_for_aligned_cards_merge_into_one_per_line() {
    let still = [a_at(0.0, 0.0), a_at(0.0, 600.0)];
    let moving = [a_at(0.0, 200.0), a_at(0.0, 400.0)];
    let found = SnapLines::new(&still).guides(&moving);
    assert_eq!(found.len(), 3, "left, centre and right: {found:?}");
    for guide in &found {
        assert!(guide.from.y <= 50.0 && guide.to.y >= 650.0, "{guide:?}");
    }
    assert_eq!(found, guides(&moving, &still));
}

#[test]
fn carried_nodes_move_by_the_indices_collected_once() {
    let board = canvas(
        vec![
            group("g", -10.0, -10.0, 300.0, 200.0),
            card("member", 0.0, 0.0, 100.0, 100.0),
            card("picked", 500.0, 0.0, 100.0, 100.0),
            card("still", 900.0, 0.0, 100.0, 100.0),
        ],
        Vec::new(),
    );
    let mut scene = Scene::new(board);
    scene.selection.nodes = ["picked", "g", "gone", "picked"]
        .map(str::to_owned)
        .to_vec();
    let carried = scene.carried_nodes();
    assert_eq!(carried, [0, 1, 2]);
    scene.move_nodes(&carried, 5.0, 7.0);
    let places: Vec<(f64, f64)> = scene.canvas.nodes.iter().map(|n| (n.x, n.y)).collect();
    assert_eq!(
        places,
        [(-5.0, -3.0), (5.0, 7.0), (505.0, 7.0), (900.0, 0.0)]
    );
}
