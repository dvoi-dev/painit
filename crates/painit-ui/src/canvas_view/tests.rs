use super::{clean_preview_line, load_preview, parse_canvas, resolve_path, wrap_text};
use std::path::Path;

#[test]
fn a_canvas_embed_builds_only_when_the_canvas_has_cards() {
    let theme = crate::theme::Theme::default();
    assert!(super::embed_minimap("", theme).is_none());
    assert!(super::embed_minimap(r#"{"nodes":[],"edges":[]}"#, theme).is_none());
    let board = r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"}],"edges":[]}"#;
    assert!(super::embed_minimap(board, theme).is_some());
}

#[test]
fn an_empty_file_is_an_empty_canvas() {
    assert_eq!(parse_canvas("").expect("empty").nodes.len(), 0);
    assert_eq!(parse_canvas("  \n").expect("blank").edges.len(), 0);
}

#[test]
fn a_relative_path_resolves_against_the_vault() {
    assert_eq!(
        resolve_path(Path::new("Board.canvas"), Path::new("/vault")),
        Path::new("/vault/Board.canvas")
    );
    assert_eq!(
        resolve_path(Path::new("/tmp/Board.canvas"), Path::new("/vault")),
        Path::new("/tmp/Board.canvas")
    );
}

#[test]
fn previews_strip_markdown_markers() {
    assert_eq!(clean_preview_line("## Heading"), "Heading");
    assert_eq!(clean_preview_line("> quote"), "quote");
    assert_eq!(clean_preview_line("- item"), "item");
}

#[test]
fn previews_can_select_a_heading_section() {
    let dir = std::env::temp_dir().join(format!("painit-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("note.md");
    std::fs::write(
        &path,
        "---\ntitle: x\n---\n# A\nalpha\n# B\nbeta\ngamma\n# C\n",
    )
    .expect("note");
    let preview = load_preview(&dir, "note.md", Some("B"));
    assert_eq!(preview.lines, ["B", "beta", "gamma"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_wraps_on_words_and_keeps_blank_lines() {
    assert_eq!(wrap_text("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap_text("a\n\nb", 4), ["a", "", "b"]);
}

#[test]
fn a_canvas_file_card_loads_its_minimap_instead_of_lines() {
    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        dir.path().join("Child.canvas"),
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"}],"edges":[]}"#,
    )
    .expect("child canvas");
    let preview = load_preview(dir.path(), "Child.canvas", None);
    assert!(preview.minimap.is_some());
    assert_eq!(preview.lines, Vec::<String>::new());
}

#[gpui::test]
fn canvas_settings_persist_and_read_only_blocks_edits(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::canvas::options::{SnapTarget, WheelBehavior};

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(
        &path,
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"}],"edges":[]}"#,
    )
    .expect("canvas file");
    let view = cx.new(|cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, cx| {
        view.set_wheel_behavior(WheelBehavior::Zoom, cx);
        view.toggle_snap(SnapTarget::Grid, cx);
        view.step_zoom_breakpoint(1.0, cx);
    });
    let config = std::fs::read_to_string(dir.path().join(".painit/canvas.json"))
        .expect("canvas.json written");
    assert!(
        config.contains("\"defaultWheelBehavior\": \"zoom\""),
        "{config}"
    );
    assert!(config.contains("\"snapToGrid\": false"), "{config}");
    assert!(config.contains("\"snapToObjects\": true"), "{config}");
    assert!(config.contains("\"zoomBreakpoint\": 0.1"), "{config}");

    let reopened = cx.new(|cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    reopened.read_with(cx, |view, _| {
        let options = view.options();
        assert_eq!(options.wheel, WheelBehavior::Zoom);
        assert!(!options.snap_to_grid);
        assert_eq!(options.zoom_breakpoint, 0.1);
        assert!(!view.read_only);
    });

    view.update(cx, |view, cx| {
        view.scene.selection = painit_core::canvas::Selection::only_node("a");
        view.toggle_read_only(cx);
        view.delete_selection(cx);
        let _ = view.add_text_at(painit_core::canvas::Point::new(50.0, 50.0), "B", cx);
        view.set_selection_color(painit_core::canvas::Color::Preset(4), cx);
    });
    view.read_with(cx, |view, _| {
        assert!(view.read_only);
        assert_eq!(view.scene.canvas.nodes.len(), 1);
        assert_eq!(view.scene.canvas.nodes[0].color, None);
    });

    view.update(cx, |view, cx| {
        view.toggle_read_only(cx);
        view.scene.selection = painit_core::canvas::Selection::only_node("a");
        view.set_selection_color(painit_core::canvas::Color::Preset(4), cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.scene.canvas.nodes[0].color.as_deref(), Some("4"));
    });
}

#[gpui::test]
fn resize_handles_only_hit_the_single_selected_card(cx: &mut gpui::TestAppContext) {
    use gpui::{AppContext as _, Bounds, point, px, size};

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(
        &path,
        r#"{"nodes":[
            {"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"},
            {"id":"b","type":"text","x":300,"y":0,"width":200,"height":100,"text":"B"}
        ],"edges":[]}"#,
    )
    .expect("canvas file");
    let view = cx.new(|cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, _| {
        view.bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        let node = view.scene.node("a").expect("a exists");
        let screen = view.screen_rect(&painit_core::canvas::Rect::of(node));
        let near_corner = painit_core::canvas::Point::new(screen.x + 1.0, screen.y + 1.0);
        view.scene.selection = painit_core::canvas::Selection::only_node("a");
        assert!(
            view.handle_at(near_corner).is_some(),
            "a single selection shows resize handles"
        );
        view.scene.selection.toggle_node("b");
        assert!(
            view.handle_at(near_corner).is_none(),
            "multi-selection has no resize handles"
        );
    });
}

#[gpui::test]
fn exporting_a_canvas_writes_a_png_beside_it(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(
        &path,
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"Hello"}],"edges":[]}"#,
    )
    .expect("canvas file");
    let view = cx.new(|cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, cx| {
        view.export_image(cx).expect("exported image");
    });
    let png = dir.path().join("Board.png");
    let bytes = std::fs::read(&png).expect("PNG written");
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    let image = image::load_from_memory(&bytes).expect("PNG decodes");
    assert_eq!((image.width(), image.height()), (400, 300));
    let rgba = image.to_rgba8();
    let background = *rgba.get_pixel(0, 0);
    assert!(
        rgba.pixels().any(|pixel| *pixel != background),
        "the exported canvas draws its card and grid"
    );
}

#[gpui::test]
fn file_cards_keep_the_leading_hash_in_their_subpath(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(&path, r#"{"nodes":[],"edges":[]}"#).expect("canvas file");
    let view = cx.new(|cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, cx| {
        view.add_file_card("Notes/Plan.md#Goals", cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.scene
                .canvas
                .nodes
                .first()
                .and_then(|node| node.subpath.as_deref()),
            Some("#Goals")
        );
        let text = view.text();
        let saved = painit_core::settings::Canvas::from_json(&text).expect("valid canvas JSON");
        assert_eq!(
            saved.nodes.first().and_then(|node| node.subpath.as_deref()),
            Some("#Goals"),
            "{text}"
        );
    });
}

#[gpui::test]
fn labelled_edges_paint_their_label_on_screen(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(
        &path,
        r#"{"nodes":[
            {"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"A"},
            {"id":"b","type":"text","x":400,"y":0,"width":200,"height":100,"text":"B"}
        ],"edges":[
            {"id":"ab","fromNode":"a","fromSide":"right","toNode":"b","toSide":"left","label":"links"}
        ]}"#,
    )
    .expect("canvas file");
    let (view, visual) = cx.add_window_view(|_window, cx| {
        super::CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
    let scale = visual.update(|window, _| window.scale_factor());
    let expected = view.read_with(&*visual, |view, _| {
        let edge = view.scene.canvas.edges.first().expect("edge");
        let from = view.scene.node(&edge.from_node).expect("from node");
        let to = view.scene.node(&edge.to_node).expect("to node");
        let path = painit_core::canvas::edge_path(
            &painit_core::canvas::Rect::of(from),
            edge.from_side.expect("from side"),
            &painit_core::canvas::Rect::of(to),
            edge.to_side.expect("to side"),
        );
        let centre = view.window_point(path.midpoint());
        (f32::from(centre.x) * scale, f32::from(centre.y) * scale)
    });
    let quads = visual.update(|window, _| window.painted_quads());
    let painted = quads.iter().any(|quad| {
        let x = quad.bounds.origin.x.as_f32() + quad.bounds.size.width.as_f32() / 2.0;
        let y = quad.bounds.origin.y.as_f32() + quad.bounds.size.height.as_f32() / 2.0;
        (x - expected.0).abs() < 2.0
            && (y - expected.1).abs() < 2.0
            && (quad.border_widths.top.as_f32() - scale).abs() < 0.01
    });
    assert!(
        painted,
        "a pill is painted at the edge midpoint {expected:?}, got {} quads",
        quads.len()
    );
}

#[gpui::test]
fn saving_reports_a_canvas_another_program_changed(cx: &mut gpui::TestAppContext) {
    use super::{CanvasSaveError, CanvasView};
    use crate::session::ConflictKind;
    use gpui::AppContext as _;
    use painit_core::canvas::Point;

    let card = |text: &str| {
        format!(
            r#"{{"nodes":[{{"id":"a","type":"text","x":0,"y":0,"width":200,"height":100,"text":"{text}"}}],"edges":[]}}"#
        )
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("Board.canvas");
    std::fs::write(&path, card("mine")).expect("canvas file");
    let view = cx.new(|cx| {
        CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, cx| {
        let _id = view.add_text_at(Point::new(400.0, 0.0), "local", cx);
        assert_eq!(view.save(cx), Ok(()), "an untouched file saves");
        let _id = view.add_text_at(Point::new(800.0, 0.0), "second", cx);
    });

    std::fs::write(&path, card("theirs")).expect("external edit");
    view.update(cx, |view, cx| {
        assert!(matches!(
            view.save(cx),
            Err(CanvasSaveError::Conflict {
                kind: ConflictKind::Modified,
                ..
            })
        ));
        assert!(view.is_dirty());
    });
    assert_eq!(
        std::fs::read_to_string(&path).expect("canvas"),
        card("theirs")
    );

    std::fs::remove_file(&path).expect("external removal");
    view.update(cx, |view, cx| {
        assert!(matches!(
            view.save(cx),
            Err(CanvasSaveError::Conflict {
                kind: ConflictKind::Deleted,
                ..
            })
        ));
        view.save_over_disk(cx).expect("keep the local version");
        assert!(!view.is_dirty());
    });
    let kept = std::fs::read_to_string(&path).expect("canvas");
    assert!(kept.contains("second"), "{kept}");

    std::fs::write(&path, card("theirs")).expect("external edit");
    view.update(cx, |view, cx| {
        view.reload_from_disk(cx);
        assert!(!view.is_dirty());
        assert!(view.text().contains("theirs"));
    });
}

#[test]
fn preview_changes_match_vault_relative_absolute_and_folder_paths() {
    let root = Path::new("/vault");
    assert!(super::preview_matches_change(
        root,
        "Notes/A.md",
        "Notes/A.md"
    ));
    assert!(super::preview_matches_change(
        root,
        "Notes\\A.md",
        "Notes/A.md"
    ));
    assert!(super::preview_matches_change(
        root,
        "/vault/Notes/A.md",
        "Notes/A.md"
    ));
    assert!(super::preview_matches_change(root, "Notes/A.md", "Notes/"));
    assert!(super::preview_matches_change(
        root,
        "Notes/Sub/A.md",
        "Notes/"
    ));
    assert!(!super::preview_matches_change(
        root,
        "Notes/AB.md",
        "Notes/A.md"
    ));
    assert!(!super::preview_matches_change(
        root,
        "Other/A.md",
        "Notes/A.md"
    ));
}

fn file_card_canvas(dir: &Path, nodes: &str) -> std::path::PathBuf {
    let path = dir.join("Board.canvas");
    std::fs::write(&path, format!(r#"{{"nodes":[{nodes}],"edges":[]}}"#)).expect("canvas file");
    path
}

fn show_all_cards(cx: &mut gpui::TestAppContext, view: &gpui::Entity<super::CanvasView>) {
    use gpui::{Bounds, point, px, size};
    view.update(cx, |view, cx| {
        view.bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        view.fit_all();
        view.refresh_previews(cx);
    });
}

#[gpui::test]
fn file_card_previews_load_in_the_background_with_a_placeholder(cx: &mut gpui::TestAppContext) {
    use super::CanvasView;
    use gpui::{AppContext as _, Bounds, point, px, size};

    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("Note.md"), "# Note\nbody\n").expect("note");
    let path = file_card_canvas(
        dir.path(),
        r#"{"id":"a","type":"file","file":"Note.md","x":0,"y":0,"width":200,"height":100}"#,
    );
    let view = cx.new(|cx| {
        CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    view.update(cx, |view, cx| {
        view.bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        view.fit_all();
        let node = view.scene.node("a").expect("file card");
        assert_eq!(
            view.preview_lines(node),
            ["Note.md"],
            "the file name is the placeholder until the preview loads"
        );
        view.refresh_previews(cx);
        assert!(
            view.previews.is_empty(),
            "a paint must not read the note synchronously"
        );
        assert_eq!(view.preview_in_flight.len(), 1);
        let request = view.preview_request;
        view.refresh_previews(cx);
        assert_eq!(
            view.preview_request, request,
            "in-flight loads are deduplicated"
        );
        assert_eq!(view.preview_in_flight.len(), 1);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let node = view.scene.node("a").expect("file card");
        assert!(view.preview_in_flight.is_empty());
        assert_eq!(view.preview_lines(node), ["Note", "body"]);
    });
}

#[gpui::test]
fn referenced_changes_invalidate_and_reload_previews(cx: &mut gpui::TestAppContext) {
    use super::CanvasView;
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("Note.md"), "one\n").expect("note");
    std::fs::write(dir.path().join("Other.md"), "two\n").expect("other note");
    let path = file_card_canvas(
        dir.path(),
        r#"{"id":"a","type":"file","file":"Note.md","x":0,"y":0,"width":200,"height":100},
           {"id":"b","type":"file","file":"Other.md","x":300,"y":0,"width":200,"height":100}"#,
    );
    let view = cx.new(|cx| {
        CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    show_all_cards(cx, &view);
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(view.previews.len(), 2);
    });

    std::fs::write(dir.path().join("Note.md"), "changed\n").expect("updated note");
    view.update(cx, |view, cx| {
        view.invalidate_referenced_previews(&["Note.md".to_owned()], cx);
        assert_eq!(
            view.previews.len(),
            1,
            "only the changed file's preview is dropped"
        );
        assert!(view.preview_in_flight.is_empty());
        let changed = view.scene.node("a").expect("file card");
        assert_eq!(view.preview_lines(changed), ["Note.md"]);
        let other = view.scene.node("b").expect("other card");
        assert_eq!(view.preview_lines(other), ["two"]);
        view.refresh_previews(cx);
        assert_eq!(view.preview_in_flight.len(), 1);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let changed = view.scene.node("a").expect("file card");
        assert_eq!(view.preview_lines(changed), ["changed"]);
        let other = view.scene.node("b").expect("other card");
        assert_eq!(view.preview_lines(other), ["two"]);
    });
}

#[gpui::test]
fn saving_or_reloading_a_canvas_drops_its_previews(cx: &mut gpui::TestAppContext) {
    use super::CanvasView;
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("Note.md"), "one\n").expect("note");
    let path = file_card_canvas(
        dir.path(),
        r#"{"id":"a","type":"file","file":"Note.md","x":0,"y":0,"width":200,"height":100}"#,
    );
    let view = cx.new(|cx| {
        CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    show_all_cards(cx, &view);
    cx.run_until_parked();
    view.update(cx, |view, _| assert_eq!(view.previews.len(), 1));

    std::fs::write(dir.path().join("Note.md"), "two\n").expect("updated note");
    view.update(cx, |view, cx| {
        view.save_over_disk(cx).expect("saves");
        assert!(view.previews.is_empty(), "saving drops cached previews");
        assert!(view.preview_in_flight.is_empty());
        view.refresh_previews(cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let node = view.scene.node("a").expect("file card");
        assert_eq!(view.preview_lines(node), ["two"]);
    });

    std::fs::write(dir.path().join("Note.md"), "three\n").expect("updated note");
    view.update(cx, |view, cx| {
        view.reload_from_disk(cx);
        assert!(view.previews.is_empty(), "reloading drops cached previews");
        assert!(view.preview_in_flight.is_empty());
        view.refresh_previews(cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let node = view.scene.node("a").expect("file card");
        assert_eq!(view.preview_lines(node), ["three"]);
    });
}

#[gpui::test]
fn an_invalidated_preview_load_does_not_override_the_newer_load(cx: &mut gpui::TestAppContext) {
    use super::CanvasView;
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("Note.md"), "old\n").expect("note");
    let path = file_card_canvas(
        dir.path(),
        r#"{"id":"a","type":"file","file":"Note.md","x":0,"y":0,"width":200,"height":100}"#,
    );
    let view = cx.new(|cx| {
        CanvasView::new(
            cx,
            path.clone(),
            crate::session::test_support::files_in(dir.path()),
        )
    });
    show_all_cards(cx, &view);
    std::fs::write(dir.path().join("Note.md"), "new\n").expect("updated note");
    view.update(cx, |view, cx| {
        view.invalidate_referenced_previews(&["Note.md".to_owned()], cx);
        assert!(view.preview_in_flight.is_empty());
        view.refresh_previews(cx);
        assert_eq!(view.preview_in_flight.len(), 1);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let node = view.scene.node("a").expect("file card");
        assert_eq!(
            view.preview_lines(node),
            ["new"],
            "the stale request must not overwrite the newer one"
        );
    });
}
