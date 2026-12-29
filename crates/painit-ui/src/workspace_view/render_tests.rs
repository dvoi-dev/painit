//! Regression tests for views that showed too little or something stale.

use std::rc::Rc;

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};
use painit_core::NoteId;

use crate::backend::AppUpdateInfo;

use super::save_tests::{setup, wait_for_autosave};
use super::{
    GitActivity, GitRepoView, NotePane, PaletteMode, SettingsTab, TogglePlugins,
    ToggleSelectedPlugin, UpdateNotesView, UpdatePrompt, WorkspaceView,
};

fn embed_source(view: &Entity<WorkspaceView>, cx: &mut TestAppContext) -> usize {
    view.update(cx, |view, cx| {
        view.refresh_live_embeds(cx);
        let source = view.editor.read(cx).embed_source().unwrap();
        Rc::as_ptr(&source).cast::<()>().addr()
    })
}

#[gpui::test]
fn embeds_are_read_again_after_the_embedded_note_changed(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "![[b]]\n"), ("b.md", "old\n")]);
    let before = embed_source(&view, cx);
    assert_eq!(embed_source(&view, cx), before);
    view.update(cx, |view, cx| {
        view.open_note_in_new_tab(NoteId::new("b.md").unwrap(), cx);
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("new ", cx));
    });
    wait_for_autosave(cx);
    assert_ne!(embed_source(&view, cx), before);
}

#[gpui::test]
fn slides_can_show_images_and_notes_of_the_vault(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "![[pic.png]]\n")]);
    view.update(cx, WorkspaceView::open_slides);
    view.read_with(cx, |view, cx| {
        assert!(view.slides_view.as_ref().unwrap().read(cx).has_embeds());
    });
}

#[gpui::test]
fn the_palette_scrolls_to_the_selected_row(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut window, |view, cx| {
        view.open_palette(PaletteMode::Commands, cx);
    });
    window.run_until_parked();
    let offset = |window: &VisualTestContext| {
        view.read_with(window, |view, _| f32::from(view.palette_scroll.offset().y))
    };
    assert!(offset(&window).abs() < 1.0);
    view.update(&mut window, |view, cx| {
        view.select_palette_row(30);
        cx.notify();
    });
    window.run_until_parked();
    assert!(offset(&window) < -100.0);
}

#[gpui::test]
fn mentions_are_searched_only_while_a_pane_shows_them(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("Topic.md", "x\n"), ("b.md", "about topic\n")]);
    view.update(cx, |view, cx| {
        view.right_visible = false;
        view.note_pane = NotePane::Backlinks;
        view.refresh_sidebar_cache();
        assert!(view.sidebar_cache.mentions.incoming_key.is_none());

        view.right_visible = true;
        view.refresh_sidebar_cache();
        assert_eq!(view.sidebar_cache.mentions.incoming.count, 1);
        assert!(view.sidebar_cache.mentions.outgoing_key.is_none());
        let key = view.sidebar_cache.mentions.incoming_key.clone();
        view.editor
            .clone()
            .update(cx, |editor, cx| editor.insert_text("typing", cx));
        view.refresh_sidebar_cache();
        assert_eq!(view.sidebar_cache.mentions.incoming_key, key);

        view.note_pane = NotePane::Outgoing;
        view.refresh_sidebar_cache();
        assert!(view.sidebar_cache.mentions.outgoing_key.is_some());
    });
}

#[gpui::test]
fn git_runs_in_the_background(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_git(cx);
        assert_eq!(view.git_activity, GitActivity::Reading);
        assert_eq!(view.git_repo, None);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.git_activity, GitActivity::Idle);
        assert_eq!(view.git_repo, Some(GitRepoView::NotRepository));
    });
}

#[gpui::test]
fn the_update_prompt_renders_in_its_available_and_installed_states(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut window, |view, cx| {
        view.update_prompt = UpdatePrompt::Available(AppUpdateInfo {
            current_version: "0.12.0".to_owned(),
            latest_version: "0.13.0".to_owned(),
            notes: String::new(),
            available: true,
        });
        cx.notify();
    });
    window.run_until_parked();
    view.update(&mut window, |view, cx| {
        view.update_prompt = UpdatePrompt::Installed {
            version: "0.13.0".to_owned(),
        };
        cx.notify();
    });
    window.run_until_parked();
}

#[gpui::test]
fn the_release_notes_tab_renders(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut window, |view, cx| {
        view.update_notes = Some(UpdateNotesView {
            version: "0.13.0".to_owned(),
            parsed: crate::preview::parse_markdown(
                "# painit 0.13.0\n\n## Fixed\n\n- Faster startup.\n",
            ),
        });
        view.open_update_notes_tab(false, cx);
    });
    window.run_until_parked();
}

/// Starting a plugin runs its code, so the user has to see which one it is.
#[gpui::test]
fn enter_toggles_a_plugin_only_on_the_plugin_page(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let shown = view.clone();
    let (_, cx) = cx.add_window_view(|_, _| Shown(shown));
    let press_enter = |cx: &mut VisualTestContext| {
        view.update_in(cx, |view, window, cx| {
            view.status.clear();
            view.toggle_selected_plugin(&ToggleSelectedPlugin, window, cx);
            view.status.clone()
        })
    };
    view.update(cx, WorkspaceView::open_settings);
    assert_eq!(press_enter(cx), "");
    view.update_in(cx, |view, window, cx| {
        view.overlay = super::Overlay::None;
        view.toggle_plugins(&TogglePlugins, window, cx);
        assert_eq!(view.settings_tab, SettingsTab::CommunityPlugins);
    });
    assert_eq!(press_enter(cx), "No plugin is selected");
}

/// A window that shows an existing workspace.
struct Shown(Entity<WorkspaceView>);

impl gpui::Render for Shown {
    fn render(
        &mut self,
        _window: &mut gpui::Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        self.0.clone()
    }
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

fn draw_window(visual: &mut VisualTestContext) {
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

#[gpui::test]
fn the_workspace_shows_what_the_pointer_can_do(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut visual, |_view, cx| cx.notify());
    draw_window(&mut visual);

    // The editor takes text input, so the pointer is an I-beam over it.
    let editor = visual
        .debug_bounds("Editor")
        .expect("editor bounds")
        .center();
    visual.simulate_mouse_move(editor, None, Modifiers::default());
    draw_window(&mut visual);
    assert_eq!(cursor_style(&visual).as_deref(), Some("IBeam"));

    // The sidebar edge resizes, and keeps that cursor while the pointer moves
    // off the thin handle into the sidebar.
    let handle = visual
        .debug_bounds("left-sidebar-resize")
        .expect("left sidebar handle")
        .center();
    visual.simulate_mouse_move(handle, None, Modifiers::default());
    draw_window(&mut visual);
    assert_eq!(cursor_style(&visual).as_deref(), Some("ResizeLeftRight"));
    visual.simulate_mouse_down(handle, MouseButton::Left, Modifiers::default());
    let inside = point(handle.x - px(60.0), handle.y);
    visual.simulate_mouse_move(inside, Some(MouseButton::Left), Modifiers::default());
    draw_window(&mut visual);
    assert_eq!(cursor_style(&visual).as_deref(), Some("ResizeLeftRight"));
    visual.simulate_mouse_up(inside, MouseButton::Left, Modifiers::default());
    draw_window(&mut visual);

    // Back over the editor the I-beam returns.
    visual.simulate_mouse_move(editor, None, Modifiers::default());
    draw_window(&mut visual);
    assert_eq!(cursor_style(&visual).as_deref(), Some("IBeam"));
}
