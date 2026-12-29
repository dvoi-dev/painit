//! Tests for the command catalog entries added on the desktop shell:
//! last-tab switching, the tab switcher overlay, and the debug info dialog.

use gpui::{Entity, TestAppContext, VisualTestContext};
use painit_core::NoteId;

use super::save_tests::setup;
use super::{Overlay, TabSwitcherConfirm, TabSwitcherDown, TabSwitcherUp, WorkspaceView};

#[gpui::test]
fn last_tab_command_toggles_between_two_tabs(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n"), ("b.md", "B\n")]);
    let a = NoteId::new("a.md").expect("note id");
    let b = NoteId::new("b.md").expect("note id");
    view.update(cx, |view, cx| {
        view.open_note_in_new_tab(b.clone(), cx);
        assert_eq!(view.session.active_note(), Some(&b));
        view.goto_last_tab(cx);
        assert_eq!(view.session.active_note(), Some(&a));
        view.goto_last_tab(cx);
        assert_eq!(view.session.active_note(), Some(&b));
    });
}

#[gpui::test]
fn last_tab_command_reports_when_there_is_no_previous_tab(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n")]);
    view.update(cx, |view, cx| {
        view.goto_last_tab(cx);
        assert_eq!(view.status, "No previous tab");
    });
}

#[gpui::test]
fn tab_switcher_lists_tabs_and_switches_to_the_selected_one(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n"), ("b.md", "B\n"), ("c.md", "C\n")]);
    let shown = view.clone();
    let (_, visual) = cx.add_window_view(|_, _| Shown(shown));
    view.update(visual, |view, cx| {
        for name in ["b.md", "c.md"] {
            view.open_note_in_new_tab(NoteId::new(name).expect("note id"), cx);
        }
        view.open_tab_switcher(cx);
        assert_eq!(view.overlay, Overlay::TabSwitcher);
        let rows = view.tab_switcher_rows();
        assert_eq!(
            rows.iter().map(|row| row.path.as_str()).collect::<Vec<_>>(),
            ["a.md", "b.md", "c.md"]
        );
        assert!(rows.last().is_some_and(|row| row.current));
        assert_eq!(view.tab_switcher_selection, 2);
    });
    view.update_in(visual, |view, window, cx| {
        view.tab_switcher_up(&TabSwitcherUp, window, cx);
        assert_eq!(view.tab_switcher_selection, 1);
        view.tab_switcher_down(&TabSwitcherDown, window, cx);
        assert_eq!(view.tab_switcher_selection, 2);
        view.tab_switcher_up(&TabSwitcherUp, window, cx);
        view.tab_switcher_confirm(&TabSwitcherConfirm, window, cx);
        assert_eq!(view.overlay, Overlay::None);
        assert_eq!(view.session.active_note().map(NoteId::as_str), Some("b.md"));
    });
    visual.run_until_parked();
}

#[gpui::test]
fn tab_switcher_needs_an_open_tab(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n")]);
    view.update(cx, |view, cx| {
        let tab = view.session.workspace().focused_tab().expect("a tab").id();
        view.session
            .workspace_mut()
            .close_tab(tab)
            .expect("close tab");
        view.open_tab_switcher(cx);
        assert_eq!(view.overlay, Overlay::None);
        assert_eq!(view.status, "No tab is open");
    });
}

#[gpui::test]
fn the_tab_switcher_scrolls_to_the_selected_row(cx: &mut TestAppContext) {
    const NAMES: [&str; 16] = [
        "n00.md", "n01.md", "n02.md", "n03.md", "n04.md", "n05.md", "n06.md", "n07.md", "n08.md",
        "n09.md", "n10.md", "n11.md", "n12.md", "n13.md", "n14.md", "n15.md",
    ];
    let notes: Vec<(&str, &str)> = NAMES.iter().map(|name| (*name, "body\n")).collect();
    let (view, _) = setup(cx, &notes);
    for name in NAMES.iter().skip(1) {
        view.update(cx, |view, cx| {
            view.open_note_in_new_tab(NoteId::new(*name).expect("note id"), cx);
        });
    }
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut window, |view, cx| {
        view.goto_tab(1, cx);
        view.open_tab_switcher(cx);
    });
    window.run_until_parked();
    let offset = |window: &VisualTestContext| {
        view.read_with(window, |view, _| {
            f32::from(view.tab_switcher_scroll.offset().y)
        })
    };
    assert!(offset(&window).abs() < 1.0);
    view.update(&mut window, |view, cx| {
        view.select_tab_switcher_row(15);
        cx.notify();
    });
    window.run_until_parked();
    assert!(offset(&window) < -100.0);
}

#[gpui::test]
fn debug_info_dialog_reports_the_app_and_vault(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n")]);
    view.update(cx, |view, cx| {
        view.open_debug_info(cx);
        assert_eq!(view.overlay, Overlay::DebugInfo);
        let text = view.debug_info_text();
        assert!(text.starts_with("SYSTEM INFO:\n"), "{text}");
        assert!(text.contains("\tpainit version: "), "{text}");
        assert!(text.contains("\tLanguage: en\n"), "{text}");
        assert!(text.contains("\tLive preview: on\n"), "{text}");
        assert!(text.contains("\tVault: /mock-vault\n"), "{text}");
        assert!(text.contains("RECOMMENDATIONS:\n\tnone\n"), "{text}");
        assert!(text.ends_with('\n'));
    });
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

#[gpui::test]
fn tab_switcher_and_debug_info_render(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "A\n"), ("b.md", "B\n")]);
    let shown = view.clone();
    let window = cx.add_window(|_, _| Shown(shown));
    let mut window = VisualTestContext::from_window(window.into(), cx);
    view.update(&mut window, |view, cx| {
        view.open_note_in_new_tab(NoteId::new("b.md").expect("note id"), cx);
        view.open_tab_switcher(cx);
    });
    window.run_until_parked();
    view.update(&mut window, |view, cx| {
        view.overlay = Overlay::None;
        view.open_debug_info(cx);
    });
    window.run_until_parked();
}
