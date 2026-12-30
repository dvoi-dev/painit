//! Accessibility tree and keyboard focus tests.
//!
//! These render the real workspace through GPUI's test window with
//! accessibility activated, then inspect the AccessKit tree JSON the same way
//! a screen reader would see it.

#![allow(
    clippy::indexing_slicing,
    reason = "tests read fixed fields of small accessibility-tree JSON fixtures"
)]

use gpui::{Entity, FocusHandle, IntoElement, TestAppContext, VisualTestContext};
use serde_json::Value;

use super::save_tests::setup_memory;
use super::*;

/// A window that shows an existing workspace.
struct Shown(Entity<WorkspaceView>);

impl gpui::Render for Shown {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl IntoElement {
        self.0.clone()
    }
}

fn open_window(
    cx: &mut TestAppContext,
    view: &Entity<WorkspaceView>,
) -> (VisualTestContext, Value) {
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.simulate_accessibility_activation();
    visual.run_until_parked();
    let tree = a11y_tree(&mut visual);
    (visual, tree)
}

fn a11y_tree(visual: &mut VisualTestContext) -> Value {
    let json = visual
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("accessibility tree");
    serde_json::from_str(&json).expect("valid accessibility tree json")
}

fn nodes(tree: &Value) -> Vec<&Value> {
    tree["nodes"]
        .as_object()
        .expect("nodes object")
        .values()
        .collect()
}

fn find(tree: &Value, role: &str, label: &str) -> Option<Value> {
    nodes(tree)
        .into_iter()
        .find(|node| node["aria"]["role"] == role && node["aria"]["label"].as_str() == Some(label))
        .cloned()
}

fn has_role(tree: &Value, role: &str) -> bool {
    nodes(tree)
        .into_iter()
        .any(|node| node["aria"]["role"] == role)
}

fn focused_handle(visual: &mut VisualTestContext) -> Option<FocusHandle> {
    visual.update(|window, cx| window.focused(cx))
}

/// Press and release a key, so keyboard activation of a focused control sees
/// both halves of the gesture.
fn press(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(key, os).expect("keystroke");
    visual.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    visual.simulate_event(gpui::KeyUpEvent { keystroke });
}

#[gpui::test]
fn workspace_controls_have_roles_names_and_state(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n"), ("beta.md", "beta\n")]);
    view.update(cx, |view, cx| {
        view.left_visible = true;
        view.sidebar_tab = SidebarTab::Files;
        view.sync_file_selection();
        cx.notify();
    });
    let (_visual, tree) = open_window(cx, &view);

    assert!(find(&tree, "Application", "painit").is_some());

    // Sidebar tabs are announced as tabs with their selected state.
    let files = find(&tree, "Tab", "Files").expect("Files sidebar tab");
    assert_eq!(files["aria"]["selected"], true);
    assert!(find(&tree, "TabList", "Sidebar tabs").is_some());
    assert!(find(&tree, "Tab", "Search").is_some());

    // Icon-only chrome controls have readable names.
    assert!(find(&tree, "Button", "Collapse left sidebar").is_some());
    assert!(find(&tree, "Button", "New note").is_some());
    assert!(find(&tree, "Button", "New folder").is_some());
    assert!(find(&tree, "Button", "Quick switcher").is_some());
    assert!(find(&tree, "Button", "Toggle auto-reveal active file").is_some());

    // The file tree exposes its rows as tree items with selection and hierarchy.
    assert!(find(&tree, "Tree", "Files").is_some());
    let alpha = find(&tree, "TreeItem", "alpha").expect("alpha tree row");
    assert_eq!(alpha["aria"]["selected"], true);
    assert_eq!(alpha["aria"]["level"], 1);
    assert!(find(&tree, "TreeItem", "beta").is_some());

    // The note editor is a text input with its content as the value.
    let editor = find(&tree, "MultilineTextInput", "Note editor").expect("editor node");
    assert_eq!(editor["aria"]["value"], "alpha body\n");

    // Open tabs are tabs with a selected state and an accessible name.
    assert!(find(&tree, "TabList", "Open tabs").is_some());
    let active_tab = find(&tree, "Tab", "alpha").expect("alpha tab");
    assert_eq!(active_tab["aria"]["selected"], true);
    assert!(find(&tree, "Button", "Close alpha").is_some());

    // The status bar is exposed as a status region.
    let status = nodes(&tree)
        .into_iter()
        .find(|node| node["aria"]["role"] == "Status")
        .expect("status bar");
    assert!(
        status["aria"]["label"]
            .as_str()
            .is_some_and(|label| !label.is_empty())
    );
}

#[gpui::test]
fn typing_updates_the_accessible_editor_value(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    let (mut visual, tree) = open_window(cx, &view);
    let editor = find(&tree, "MultilineTextInput", "Note editor").expect("editor node");
    assert_eq!(editor["aria"]["value"], "alpha body\n");

    let editor = view.read_with(&*visual, |view, _| view.editor.clone());
    editor.update(&mut visual, |editor, cx| editor.insert_text("X", cx));
    visual.run_until_parked();
    let tree = a11y_tree(&mut visual);
    let editor = find(&tree, "MultilineTextInput", "Note editor").expect("editor node");
    assert_eq!(editor["aria"]["value"], "Xalpha body\n");
}

#[gpui::test]
fn tab_moves_focus_while_the_editor_keeps_tab_for_indentation(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    let (mut visual, _tree) = open_window(cx, &view);
    let file_tree = view.read_with(&*visual, |view, _| view.file_tree_focus.clone());
    let editor = view.read_with(&*visual, |view, cx| view.editor.read(cx).focus_handle(cx));

    // Tab moves from the file tree to the next control, and Shift-Tab returns.
    view.update_in(&mut visual, |_view, window, cx| {
        window.focus(&file_tree, cx);
    });
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(file_tree.clone()));

    visual.simulate_keystrokes("tab");
    visual.run_until_parked();
    let next = focused_handle(&mut visual).expect("focus moved");
    assert_ne!(next, file_tree);
    assert_ne!(next, editor);

    visual.simulate_keystrokes("shift-tab");
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(file_tree.clone()));

    // Inside the editor Tab still indents instead of leaving the field.
    view.update_in(&mut visual, |_view, window, cx| {
        window.focus(&editor, cx);
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("tab");
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(editor.clone()));
    let content = view.read_with(&*visual, |view, cx| {
        view.editor.read(cx).content().to_owned()
    });
    assert!(
        content.starts_with("    alpha body"),
        "content: {content:?}"
    );
}

#[gpui::test]
fn enter_activates_a_keyboard_focused_control(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    let (mut visual, _tree) = open_window(cx, &view);
    let file_tree = view.read_with(&*visual, |view, _| view.file_tree_focus.clone());

    view.update_in(&mut visual, |_view, window, cx| {
        window.focus(&file_tree, cx);
    });
    visual.run_until_parked();
    // Shift-Tab lands on the last explorer button, auto-reveal.
    visual.simulate_keystrokes("shift-tab");
    visual.run_until_parked();
    let before = view.read_with(&*visual, |view, _| view.auto_reveal_active_file);
    press(&mut visual, "enter");
    visual.run_until_parked();
    let after = view.read_with(&*visual, |view, _| view.auto_reveal_active_file);
    assert_ne!(before, after, "Enter should activate the focused button");
}

#[gpui::test]
fn f6_cycles_focus_between_the_sidebar_and_the_editor(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    view.update(cx, |view, cx| {
        view.left_visible = true;
        view.sidebar_tab = SidebarTab::Files;
        cx.notify();
    });
    let (mut visual, _tree) = open_window(cx, &view);
    let file_tree = view.read_with(&*visual, |view, _| view.file_tree_focus.clone());
    let editor = view.read_with(&*visual, |view, cx| view.editor.read(cx).focus_handle(cx));

    view.update_in(&mut visual, |_view, window, cx| {
        window.focus(&editor, cx);
    });
    visual.run_until_parked();
    visual.simulate_keystrokes("f6");
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(file_tree));
    visual.simulate_keystrokes("f6");
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(editor));
}

#[gpui::test]
fn tab_stays_inside_an_open_overlay(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    cx.update(|cx| crate::bind_vault_hotkeys(cx, None));
    view.update(cx, |view, cx| view.open_palette(PaletteMode::Commands, cx));
    let (mut visual, _tree) = open_window(cx, &view);
    let palette = view.read_with(&*visual, |view, cx| {
        view.palette_input.read(cx).focus_handle(cx)
    });
    view.update_in(&mut visual, |_view, window, cx| {
        window.focus(&palette, cx);
    });
    visual.run_until_parked();
    assert_eq!(focused_handle(&mut visual), Some(palette.clone()));
    visual.simulate_keystrokes("tab");
    visual.run_until_parked();
    assert_eq!(
        focused_handle(&mut visual),
        Some(palette),
        "Tab must not move focus to controls behind the palette"
    );
}

#[gpui::test]
fn the_palette_and_settings_expose_dialog_and_list_roles(cx: &mut TestAppContext) {
    let (view, _) = setup_memory(cx, &[("alpha.md", "alpha body\n")]);
    view.update(cx, |view, cx| view.open_palette(PaletteMode::Commands, cx));
    let (mut visual, tree) = open_window(cx, &view);
    assert!(find(&tree, "Dialog", "Command palette").is_some());
    assert!(find(&tree, "ListBox", "Command palette").is_some());
    assert!(find(&tree, "TextInput", "Command palette search").is_some());
    let options: Vec<_> = nodes(&tree)
        .into_iter()
        .filter(|node| node["aria"]["role"] == "ListBoxOption")
        .collect();
    assert!(!options.is_empty(), "palette entries are exposed");
    assert!(
        options
            .iter()
            .any(|option| option["aria"]["selected"] == true),
        "the selected palette entry is marked"
    );

    view.update(cx, |view, cx| {
        view.overlay = Overlay::Settings;
        view.pending_focus = Some(FocusTarget::Settings);
        cx.notify();
    });
    visual.run_until_parked();
    let tree = a11y_tree(&mut visual);
    assert!(find(&tree, "Dialog", "Settings").is_some());
    let general = find(&tree, "Tab", "General").expect("General settings tab");
    assert_eq!(general["aria"]["selected"], true);
    assert!(has_role(&tree, "Switch"));
}
