//! Regression tests for views that showed too little or something stale.

use std::rc::Rc;

use gpui::{Entity, TestAppContext, VisualTestContext};
use painit_core::NoteId;

use super::save_tests::{setup, wait_for_autosave};
use super::{PaletteMode, WorkspaceView};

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
