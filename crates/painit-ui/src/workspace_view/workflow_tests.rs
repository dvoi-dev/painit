//! Regression tests for templates, note creation, properties, export,
//! recording, and history.

use std::sync::Arc;


use super::*;
use crate::backend::VaultSettings;
use crate::session::test_support::{MemoryBackend, session_with};

/// A workspace over `notes` with the first one open in the editor.
fn workspace(
    cx: &mut gpui::TestAppContext,
    notes: &[(&str, &str)],
    settings: VaultSettings,
) -> (Arc<MemoryBackend>, gpui::Entity<WorkspaceView>) {
    let (memory, mut session) = session_with(notes, settings);
    memory.disable_watcher();
    let (first, _) = notes.first().expect("a note");
    let first = NoteId::new(*first).expect("note id");
    let _tab = session.open_note(first).expect("open note");
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    (memory, view)
}

#[gpui::test]
fn template_date_and_time_use_the_configured_formats(cx: &mut gpui::TestAppContext) {
    let settings = VaultSettings {
        templates: Some(painit_core::settings::TemplatesConfig {
            date_format: Some("[day] YYYY".to_owned()),
            time_format: Some("[hour] YYYY".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let (_memory, view) = workspace(cx, &[("T.md", "{{date}} / {{time}}")], settings);
    view.update(cx, |view, _| {
        let text = view.expand_template("T", "title").expect("expands");
        assert!(text.starts_with("day 2"), "{text}");
        assert!(text.contains(" / hour 2"), "{text}");
    });
}
