//! Clicks and key presses on a canvas in a window.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Entity, Focusable as _, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use painit_core::canvas::{Point, Selection};

use super::CanvasView;

const BOARD: &str = r#"{"nodes":[
    {"id":"g","type":"group","x":-40,"y":200,"width":600,"height":200,"label":""},
    {"id":"a","type":"text","x":0,"y":0,"width":260,"height":120,"text":""},
    {"id":"b","type":"text","x":400,"y":0,"width":260,"height":120,"text":"B"}
],"edges":[]}"#;

fn open<'a>(
    cx: &'a mut TestAppContext,
    directory: &Path,
    board: &str,
) -> (Entity<CanvasView>, &'a mut VisualTestContext) {
    let path = directory.join("Board.canvas");
    std::fs::write(&path, board).expect("canvas file");
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    let files = crate::session::test_support::files_in(directory);
    let (view, visual) = cx.add_window_view(|window, cx| {
        let view = CanvasView::new(cx, path, files);
        window.focus(&view.focus, cx);
        view
    });
    draw(visual);
    (view, visual)
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

/// The window position of a canvas point.
fn at(
    view: &Entity<CanvasView>,
    visual: &VisualTestContext,
    x: f64,
    y: f64,
) -> gpui::Point<gpui::Pixels> {
    view.read_with(visual, |view, _| view.window_point(Point::new(x, y)))
}

fn click(visual: &mut VisualTestContext, position: gpui::Point<gpui::Pixels>) {
    visual.simulate_click(position, Modifiers::default());
    draw(visual);
}

fn click_on(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual.debug_bounds(selector).expect(selector);
    click(visual, bounds.center());
}

fn double_click(visual: &mut VisualTestContext, position: gpui::Point<gpui::Pixels>) {
    for click_count in 1..=2 {
        visual.simulate_event(gpui::MouseDownEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        visual.simulate_event(gpui::MouseUpEvent {
            position,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count,
        });
    }
    draw(visual);
}

fn typed(visual: &mut VisualTestContext, text: &str) {
    visual.simulate_input(text);
    draw(visual);
}

fn keys(visual: &mut VisualTestContext, keys: &str) {
    visual.simulate_keystrokes(keys);
    draw(visual);
}

fn node_text(view: &Entity<CanvasView>, visual: &VisualTestContext, id: &str) -> String {
    view.read_with(visual, |view, _| {
        let node = view.scene.node(id).expect("node");
        node.text
            .clone()
            .or_else(|| node.label.clone())
            .unwrap_or_default()
    })
}

fn editor_has_focus(view: &Entity<CanvasView>, visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| {
        let editor = view.read(cx).editor.focus_handle(cx);
        editor.is_focused(window)
    })
}

fn board_has_focus(view: &Entity<CanvasView>, visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| view.read(cx).focus.is_focused(window))
}

#[gpui::test]
fn a_double_clicked_card_takes_typing_and_presses_inside_its_editor(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let inside = at(&view, visual, 130.0, 60.0);

    double_click(visual, inside);
    assert!(editor_has_focus(&view, visual));
    typed(visual, "one");
    assert_eq!(node_text(&view, visual, "a"), "one");

    // A press and a drag in the editor select text; the card stays.
    click(visual, inside);
    visual.simulate_mouse_down(inside, MouseButton::Left, Modifiers::default());
    let dragged = at(&view, visual, 200.0, 90.0);
    visual.simulate_mouse_move(dragged, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(dragged, MouseButton::Left, Modifiers::default());
    draw(visual);
    assert!(editor_has_focus(&view, visual));
    view.read_with(visual, |view, _| {
        let node = view.scene.node("a").expect("card");
        assert_eq!((node.x, node.y), (0.0, 0.0));
    });

    // So does a press on the card's frame, outside the editor.
    let frame = view.read_with(visual, |view, _| {
        let screen = view.screen_rect(&painit_core::canvas::Rect::new(0.0, 0.0, 260.0, 120.0));
        view.bounds.origin
            + gpui::point(
                gpui::px(screen.x as f32 + 3.0),
                gpui::px(screen.y as f32 + 30.0),
            )
    });
    click(visual, frame);
    assert!(editor_has_focus(&view, visual));
    typed(visual, "!");
    assert!(node_text(&view, visual, "a").contains('!'));

    keys(visual, "escape");
    assert!(board_has_focus(&view, visual));
    view.read_with(visual, |view, _| assert!(view.editing.is_none()));
    keys(visual, "delete");
    view.read_with(visual, |view, _| assert!(view.scene.node("a").is_none()));
}

#[gpui::test]
fn enter_edits_the_selected_card_without_adding_a_line(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let inside = at(&view, visual, 130.0, 60.0);
    click(visual, inside);
    keys(visual, "enter");
    assert!(editor_has_focus(&view, visual));
    typed(visual, "two");
    assert_eq!(node_text(&view, visual, "a"), "two");
}

#[gpui::test]
fn group_labels_new_cards_and_the_text_button_take_typing(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);

    let group = at(&view, visual, 100.0, 300.0);
    double_click(visual, group);
    typed(visual, "Label");
    assert_eq!(node_text(&view, visual, "g"), "Label");
    keys(visual, "escape");

    let empty = at(&view, visual, 130.0, 160.0);
    double_click(visual, empty);
    typed(visual, "new");
    let added = |view: &CanvasView| {
        view.scene
            .canvas
            .nodes
            .last()
            .and_then(|node| node.text.clone())
    };
    view.read_with(visual, |view, _| {
        assert_eq!(added(view).as_deref(), Some("new"));
    });
    keys(visual, "escape");

    click_on(visual, "canvas-add-text");
    assert!(editor_has_focus(&view, visual));
    typed(visual, "button");
    view.read_with(visual, |view, _| {
        assert_eq!(view.scene.canvas.nodes.len(), 5);
        assert_eq!(added(view).as_deref(), Some("button"));
    });
}

#[gpui::test]
fn colour_controls_keep_the_selection_and_apply_to_it(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let card = at(&view, visual, 530.0, 60.0);
    click(visual, card);
    click_on(visual, "canvas-color");
    click_on(visual, "canvas-swatch-4");
    view.read_with(visual, |view, _| {
        assert_eq!(view.scene.selection, Selection::only_node("b"));
        assert_eq!(
            view.scene.node("b").expect("card").color.as_deref(),
            Some("4")
        );
        assert!(view.drag.is_none());
    });
}

#[gpui::test]
fn the_file_prompt_takes_typing_and_closes(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let card = at(&view, visual, 530.0, 60.0);
    click(visual, card);
    let prompt_has_focus = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            view.read(cx)
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.input.focus_handle(cx).is_focused(window))
        })
    };

    click_on(visual, "canvas-add-note");
    assert!(prompt_has_focus(visual));
    keys(visual, "escape");
    assert!(board_has_focus(&view, visual));
    view.read_with(visual, |view, _| assert!(view.prompt.is_none()));

    click_on(visual, "canvas-add-link");
    // Outside the dialog, over the board.
    let outside = view.read_with(visual, |view, _| {
        view.bounds.origin + gpui::point(gpui::px(40.0), view.bounds.size.height - gpui::px(40.0))
    });
    click(visual, outside);
    view.read_with(visual, |view, _| {
        assert!(view.prompt.is_none());
        assert!(view.drag.is_none());
        assert_eq!(view.scene.selection, Selection::only_node("b"));
    });

    click_on(visual, "canvas-add-note");
    typed(visual, "Pl");
    let centre = view.read_with(visual, |view, _| view.bounds.center());
    click(visual, centre);
    assert!(prompt_has_focus(visual), "a press in the input keeps it");
    typed(visual, "an.md");
    keys(visual, "enter");
    assert!(board_has_focus(&view, visual));
    view.read_with(visual, |view, _| {
        assert!(view.prompt.is_none());
        let file = view.scene.canvas.nodes.last().and_then(|n| n.file.clone());
        let file = file.expect("a file card");
        assert!(file.contains("Pl") && file.contains("an.md"), "{file}");
    });
}

#[gpui::test]
fn releasing_the_middle_button_ends_the_pan(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let start = at(&view, visual, 130.0, 160.0);
    let moved = start + gpui::point(gpui::px(50.0), gpui::px(20.0));
    let before = view.read_with(visual, |view, _| (view.viewport.x, view.viewport.y));
    visual.simulate_mouse_down(start, MouseButton::Middle, Modifiers::default());
    visual.simulate_mouse_move(moved, MouseButton::Middle, Modifiers::default());
    visual.simulate_mouse_up(moved, MouseButton::Middle, Modifiers::default());
    let panned = view.read_with(visual, |view, _| (view.viewport.x, view.viewport.y));
    assert_ne!(panned, before);
    visual.simulate_mouse_move(start, None, Modifiers::default());
    view.read_with(visual, |view, _| {
        assert!(view.drag.is_none());
        assert_eq!((view.viewport.x, view.viewport.y), panned);
    });
}

#[gpui::test]
fn dragging_cards_moves_them_together_and_shows_guides(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let start = at(&view, visual, 530.0, 60.0);
    click(visual, start);
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    for y in [120.0, 165.0] {
        let to = at(&view, visual, 530.0, y);
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    }
    let near_top = at(&view, visual, 530.0, 63.0);
    visual.simulate_mouse_move(near_top, MouseButton::Left, Modifiers::default());
    view.read_with(visual, |view, _| {
        assert_eq!(view.scene.node("b").expect("card").y, 0.0, "snapped to a");
        assert_ne!(view.guides.len(), 0);
    });
    visual.simulate_mouse_up(near_top, MouseButton::Left, Modifiers::default());
    view.read_with(visual, |view, _| assert!(view.drag_cache.is_none()));
}

#[gpui::test]
fn exporting_keeps_an_existing_png(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let taken: PathBuf = directory.path().join("Board.png");
    std::fs::write(&taken, b"a screenshot").expect("existing file");
    let (view, visual) = open(cx, directory.path(), BOARD);
    for expected in ["Board 1.png", "Board 2.png"] {
        let target = view.update(visual, |view, cx| view.export_image(cx).expect("exports"));
        assert_eq!(target, directory.path().join(expected));
        assert!(target.is_file());
    }
    assert_eq!(std::fs::read(&taken).expect("kept"), b"a screenshot");
}

fn wait_for_disk_check(visual: &mut VisualTestContext) {
    visual.executor().advance_clock(Duration::from_secs(2));
    draw(visual);
}

#[gpui::test]
fn a_clean_canvas_follows_the_file_and_a_dirty_one_keeps_its_edits(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let path = directory.path().join("Board.canvas");
    view.update(visual, |view, _| {
        view.scene.selection = Selection::only_node("b");
    });
    wait_for_disk_check(visual);

    std::fs::write(&path, BOARD.replace("\"B\"", "\"changed outside\"")).expect("write");
    wait_for_disk_check(visual);
    assert_eq!(node_text(&view, visual, "b"), "changed outside");
    view.read_with(visual, |view, _| {
        assert!(!view.is_dirty());
        assert_eq!(view.scene.selection, Selection::only_node("b"));
    });

    view.update(visual, |view, cx| view.nudge(40.0, 0.0, cx));
    std::fs::write(&path, BOARD.replace("\"B\"", "\"again\"")).expect("write");
    wait_for_disk_check(visual);
    assert_eq!(node_text(&view, visual, "b"), "changed outside");
    view.update(visual, |view, cx| {
        assert!(view.is_dirty());
        assert!(matches!(
            view.save(cx),
            Err(super::CanvasSaveError::Conflict { .. })
        ));
    });
}

#[gpui::test]
fn a_preview_of_a_canvas_changed_outside_is_loaded_again(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let child = directory.path().join("Child.canvas");
    std::fs::write(&child, r#"{"nodes":[],"edges":[]}"#).expect("child");
    let board = r#"{"nodes":[{"id":"c","type":"file","file":"Child.canvas","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#;
    let (view, visual) = open(cx, directory.path(), board);
    let has_minimap = |view: &CanvasView| view.previews.values().any(|p| p.minimap.is_some());
    view.read_with(visual, |view, _| {
        assert_eq!(view.previews.len(), 1);
        assert!(!has_minimap(view));
    });
    std::fs::write(&child, BOARD).expect("child changes");
    wait_for_disk_check(visual);
    view.read_with(visual, |view, _| assert!(has_minimap(view)));
}

fn cursor_style(visual: &VisualTestContext) -> Option<String> {
    visual.read(|cx| {
        cx.debug_state()
            .get("windows")
            .and_then(|windows| windows.get(0))
            .and_then(|window| window.get("cursor_style"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    })
}

#[gpui::test]
fn the_canvas_shows_what_the_pointer_can_do(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let (view, visual) = open(cx, directory.path(), BOARD);
    let inside = at(&view, visual, 130.0, 60.0);

    // Over a card the pointer can grab it.
    visual.simulate_mouse_move(inside, None, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("OpenHand"));

    // While the card is dragged the hand closes, and opens again on release.
    visual.simulate_mouse_down(inside, MouseButton::Left, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("ClosedHand"));
    visual.simulate_mouse_up(inside, MouseButton::Left, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("OpenHand"));

    // A selected card shows the resize cursor of the handle under the pointer,
    // even when the selection changed under a stationary pointer.
    view.update(visual, |view, cx| {
        view.scene.selection.clear();
        cx.notify();
    });
    let corner = at(&view, visual, 260.0, 120.0);
    visual.simulate_mouse_move(corner, None, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("OpenHand"));
    view.update(visual, |view, cx| {
        view.scene.selection = Selection::only_node("a");
        cx.notify();
    });
    draw(visual);
    assert_eq!(
        cursor_style(visual).as_deref(),
        Some("ResizeUpLeftDownRight")
    );
    let edge = at(&view, visual, 260.0, 60.0);
    visual.simulate_mouse_move(edge, None, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("ResizeLeftRight"));

    // Chrome over the canvas keeps the arrow, and its buttons point.
    let settings = visual.debug_bounds("canvas-settings").expect("settings");
    visual.simulate_mouse_move(settings.center(), None, Modifiers::default());
    draw(visual);
    assert_eq!(cursor_style(visual).as_deref(), Some("PointingHand"));
}

#[gpui::test]
fn probe_undo_does_not_bring_back_other_card(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().expect("temp dir");
    let board = BOARD.replace(
        "\"height\":120,\"text\":\"\"",
        "\"height\":120,\"text\":\"AAA\"",
    );
    let (view, visual) = open(cx, directory.path(), &board);
    let a = at(&view, visual, 130.0, 60.0);
    double_click(visual, a);
    assert_eq!(node_text(&view, visual, "a"), "AAA");
    keys(visual, "escape");
    let b = at(&view, visual, 530.0, 60.0);
    double_click(visual, b);
    assert!(editor_has_focus(&view, visual));
    keys(visual, "ctrl-z");
    assert_eq!(node_text(&view, visual, "b"), "B");
}
