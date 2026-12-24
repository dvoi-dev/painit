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

#[gpui::test]
fn property_names_are_never_overwritten_or_duplicated(cx: &mut gpui::TestAppContext) {
    let source = "---\ntags: [work, urgent]\ntopics: [b]\n---\n";
    let (_memory, view) = workspace(cx, &[("a.md", source)], VaultSettings::default());
    for (target, typed) in [
        (PropertyEditTarget::New, "tags"),
        (PropertyEditTarget::New, "tags: other"),
        (
            PropertyEditTarget::Key {
                key: "topics".to_owned(),
            },
            "tags",
        ),
    ] {
        view.update(cx, |view, cx| {
            view.property_edit = Some(PropertyEdit {
                note: NoteId::new("a.md").expect("id"),
                target,
                initial: String::new(),
            });
            view.commit_property_edit(typed, cx);
            assert_eq!(view.status, "Property already exists: tags");
            assert_eq!(view.editor.read(cx).content(), source);
        });
    }
}

#[gpui::test]
fn clearing_all_history_asks_for_confirmation_first(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("a.md", "one\n")], VaultSettings::default());
    memory
        .save_recovery_snapshot(std::path::Path::new("/mock-vault"), "b.md", "old", 7)
        .expect("snapshot");
    let visual = cx.add_empty_window();
    view.update(visual, |view, cx| {
        view.open_recovery(cx);
        view.overlay = Overlay::ConfirmClearHistory;
        assert_eq!(memory.recovery_texts("b.md"), ["old"]);
        view.clear_recovery_history(cx);
        assert_eq!(view.overlay, Overlay::Recovery);
        assert_eq!(memory.recovery_texts("b.md"), Vec::<String>::new());
    });
}

#[gpui::test]
fn pdf_export_never_replaces_an_existing_file(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace(cx, &[("paper.md", "# Notes\n")], VaultSettings::default());
    view.update(cx, |view, _| {
        view.session
            .create_vault_file("paper.pdf", b"downloaded")
            .expect("seed pdf");
    });
    view.update(cx, WorkspaceView::export_active_pdf);
    cx.run_until_parked();
    assert_eq!(memory.attachment("paper.pdf").expect("kept"), b"downloaded");
    let export = memory.attachment("paper 1.pdf").expect("export");
    assert!(export.starts_with(b"%PDF"));
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Exported paper 1.pdf");
    });
}
