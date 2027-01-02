use super::*;

#[gpui::test]
fn a_property_edit_never_lands_in_another_note(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(
        cx,
        &[
            ("a.md", "---\nstatus: draft\n---\n"),
            ("b.md", "---\nstatus: final\n---\n"),
        ],
    );
    let b = NoteId::new("b.md").expect("note id");
    view.update(cx, |view, cx| {
        view.property_edit = Some(value_edit("a.md", "status", "text", "draft"));
        view.session.open_note(b.clone()).expect("open b");
        view.commit_property_edit("changed", cx);
        assert_eq!(view.property_edit, None);
        assert_eq!(
            view.session.note_content(&b),
            Some("---\nstatus: final\n---\n")
        );

        view.property_edit = Some(value_edit("a.md", "status", "text", "draft"));
        view.sync_editor(super::EditorSyncMode::PreserveIfUnchanged, cx);
        assert_eq!(view.property_edit, None, "switching notes cancels the edit");
    });
}

#[gpui::test]
fn structured_properties_survive_the_properties_pane(cx: &mut gpui::TestAppContext) {
    let source = "---\nauthor:\n  name: Ann\n  mail: a@b.c\nlinks:\n  - url: x\npeople:\n  - \"Doe, Jane\"\n  - Bob\n---\nbody\n";
    let (_memory, workspace) = workspace_with(cx, &[("note.md", source)]);
    let (view, cx) = cx.add_window_view(|_, _| gpui::Empty);
    let _ = view;
    let editor_text =
        |view: &super::WorkspaceView, cx: &gpui::App| view.editor.read(cx).content().to_owned();
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            for (key, kind, row) in [
                ("author", "object", "mail: a@b.c, name: Ann"),
                ("links", "list", "url: x"),
            ] {
                view.begin_property_value_edit(key.to_owned(), kind, row.to_owned(), window, cx);
                assert_eq!(view.property_edit, None, "{key} is not a one-line value");
                view.property_edit = Some(value_edit("note.md", key, kind, ""));
                view.commit_property_edit(row, cx);
                assert_eq!(editor_text(view, cx), source);
            }

            let row = "Doe, Jane, Bob".to_owned();
            view.begin_property_value_edit("people".to_owned(), "list", row, window, cx);
            let field = view.property_input.read(cx).content().to_owned();
            assert_eq!(field, "\"Doe, Jane\", Bob");
            view.commit_property_edit(&field, cx);
            assert_eq!(
                editor_text(view, cx),
                source,
                "an unchanged edit is a no-op"
            );

            view.property_edit = Some(value_edit("note.md", "people", "list", &field));
            view.commit_property_edit("\"Doe, Jane\", Bob, Eve", cx);
            let text = editor_text(view, cx);
            assert!(text.contains("  - Doe, Jane\n  - Bob\n  - Eve\n"), "{text}");
        });
    });
}

#[gpui::test]
fn new_properties_keep_text_that_would_not_round_trip_as_numbers(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("note.md", "---\nstatus: draft\n---\nbody\n")]);
    let note = NoteId::new("note.md").expect("note id");
    view.update(cx, |view, cx| {
        for (entry, expected) in [
            ("zip: 007", "zip: \"007\""),
            ("name: nan", "name: \"nan\""),
            ("ratio: inf", "ratio: \"inf\""),
            (
                "identifier: 12345678901234567891",
                "identifier: \"12345678901234567891\"",
            ),
            ("count: 42", "count: 42"),
            ("score: 1.5", "score: 1.5"),
        ] {
            view.property_edit = Some(super::PropertyEdit {
                note: note.clone(),
                target: super::PropertyEditTarget::New,
                initial: String::new(),
            });
            view.commit_property_edit(entry, cx);
            let content = view.editor.read(cx).content().to_owned();
            assert!(content.contains(expected), "{entry:?} wrote {content:?}");
        }
    });
}

#[gpui::test]
fn a_canvas_conflict_asks_before_overwriting(cx: &mut gpui::TestAppContext) {
    use crate::canvas_view::CanvasView;
    use crate::session::ConflictResolution;
    use gpui::AppContext as _;
    use painit_core::canvas::Point;

    let theirs = r#"{"nodes":[{"id":"t","type":"text","x":0,"y":0,"width":200,"height":100,"text":"theirs"}],"edges":[]}"#;
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("Board.canvas");
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    let board = NoteId::new("Board.canvas").expect("canvas id");
    for resolution in [
        ConflictResolution::SaveCopy,
        ConflictResolution::ReloadDisk,
        ConflictResolution::KeepLocal,
    ] {
        std::fs::write(&file, r#"{"nodes":[],"edges":[]}"#).expect("canvas file");
        let canvas = cx.new(|cx| {
            CanvasView::new(
                cx,
                file.clone(),
                crate::session::test_support::files_in(dir.path()),
            )
        });
        canvas.update(cx, |canvas, cx| {
            let _id = canvas.add_text_at(Point::new(0.0, 0.0), "local", cx);
        });
        std::fs::write(&file, theirs).expect("external edit");
        view.update(cx, |view, cx| {
            view.canvas_views.insert(board.clone(), canvas.clone());
            assert!(!view.save_external(&board, cx));
            assert_eq!(view.overlay, Overlay::Conflict);
            view.resolve_conflict(resolution, cx);
            assert_eq!(view.conflict, None);
            assert_eq!(view.overlay, Overlay::None);
        });
        assert!(!canvas.read_with(cx, |canvas, _| canvas.is_dirty()));
        let disk = std::fs::read_to_string(&file).expect("canvas");
        if resolution == ConflictResolution::KeepLocal {
            assert!(disk.contains("local"), "{disk}");
        } else {
            assert_eq!(disk, theirs);
        }
    }
    let copies = memory.attachment_paths();
    let [copy] = copies.as_slice() else {
        unreachable!("one conflict copy, got {copies:?}");
    };
    assert!(copy.starts_with("Board.conflict-"), "{copies:?}");
    let copy = memory.attachment(copy).expect("copy");
    assert!(String::from_utf8_lossy(&copy).contains("local"));
}

/// A `painit://` link can come from any web page, so it only proposes a change.
#[gpui::test]
fn a_link_changes_a_note_only_after_the_user_agrees(cx: &mut gpui::TestAppContext) {
    use crate::startup::{LinkEdit, LinkEditMode, StartupRequest};

    let old = "---\ntags: [a]\n---\nmy text\n";
    let (memory, view) = workspace_with(cx, &[("alpha.md", old), ("beta.md", "# Beta\n")]);
    let edit = LinkEdit {
        note: painit_core::NotePath::parse("alpha.md").expect("path"),
        content: "added\n".to_owned(),
        mode: LinkEditMode::Prepend,
    };
    let request = StartupRequest::new(None, None, None).with_edit(edit.clone());
    let alpha = NoteId::new("alpha.md").expect("note id");

    view.update(cx, |view, cx| view.apply_startup_request(request, cx));
    view.update(cx, |view, _| {
        assert_eq!(view.overlay, Overlay::ConfirmLinkEdit(edit.clone()));
    });
    assert_eq!(memory.note("alpha.md").as_deref(), Some(old));

    view.update(cx, |view, cx| {
        view.apply_link_edit(&edit, cx);
        assert_eq!(view.overlay, Overlay::None);
        assert_eq!(
            view.session.note_content(&alpha),
            Some("---\ntags: [a]\n---\nadded\nmy text\n")
        );
    });
    assert_eq!(
        memory.note("alpha.md").as_deref(),
        Some("---\ntags: [a]\n---\nadded\nmy text\n")
    );
    assert_eq!(
        memory
            .recovery_texts("alpha.md")
            .first()
            .map(String::as_str),
        Some(old)
    );
}

/// A canvas or link names any path it likes.
#[gpui::test]
fn files_outside_the_vault_are_not_opened(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    for path in ["/etc/Board.canvas", "../Board.canvas", "a/../../b.base"] {
        view.update(cx, |view, cx| {
            view.open_external(std::path::PathBuf::from(path), cx);
            assert!(view.canvas_views.is_empty() && view.bases_views.is_empty());
            assert!(view.status.contains("outside the vault"), "{}", view.status);
        });
    }
}

#[gpui::test]
fn canvas_cards_appear_as_backlinks_and_open_their_canvas(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::{add_attachment, session_with};
    use crate::workspace_view::{NotePane, Overlay, WorkspaceView};

    let canvas = r#"{
        "nodes": [
            {"id": "file", "type": "file", "file": "alpha.md", "x": 0, "y": 0, "width": 200, "height": 100},
            {"id": "text", "type": "text", "text": "See [[alpha]]\nAlso [link](alpha.md)", "x": 0, "y": 0, "width": 200, "height": 100}
        ],
        "edges": []
    }"#;
    let (memory, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    memory.disable_watcher();
    memory.set_attachment_text("Boards/Board.canvas", canvas);
    add_attachment(&mut session, "Boards/Board.canvas");
    let note = NoteId::new("alpha.md").expect("note id");
    let _tab = session.open_note(note.clone()).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.show_note_pane(NotePane::Backlinks, cx);
        view.refresh_sidebar_cache();
    });
    view.read_with(cx, |view, _| {
        let links = &view.sidebar_cache.backlinks.canvas_backlinks;
        assert_eq!(links.len(), 3);
        assert!(links.iter().any(|link| link.snippet.is_none()));
        assert!(
            links
                .iter()
                .any(|link| link.snippet.as_deref() == Some("See [[alpha]]"))
        );
        assert!(
            links
                .iter()
                .any(|link| link.snippet.as_deref() == Some("Also [link](alpha.md)"))
        );
        assert_eq!(view.session.canvas_backlinks(&note).len(), 3);
    });
    let canvas_note = NoteId::new("Boards/Board.canvas").expect("canvas id");
    view.update(cx, |view, cx| {
        view.open_backlink_note(canvas_note.clone(), None, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.canvas_views.contains_key(&canvas_note));
    });
}

#[gpui::test]
fn linked_tabs_follow_navigation_across_panes_and_unlink(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(
        cx,
        &[
            ("alpha.md", "# Alpha\n"),
            ("beta.md", "# Beta\n"),
            ("gamma.md", "# Gamma\n"),
        ],
    );
    view.update(cx, |view, cx| {
        let first = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        let alpha = NoteId::new("alpha.md").expect("alpha");
        let beta = NoteId::new("beta.md").expect("beta");
        let gamma = NoteId::new("gamma.md").expect("gamma");
        view.split_pane(SplitAxis::Horizontal, cx);
        view.open_note(beta, cx);
        let second = view
            .session
            .workspace()
            .focused_tab()
            .expect("beta tab")
            .id();
        view.begin_linking_tab(first, cx);
        view.finish_linking_tab(second, cx);
        let link = view
            .session
            .workspace()
            .tab(first)
            .and_then(|tab| tab.link().map(str::to_owned))
            .expect("linked");
        assert_eq!(
            view.session
                .workspace()
                .tab(second)
                .and_then(|tab| tab.link()),
            Some(link.as_str())
        );

        view.activate_tab(first, alpha, cx);
        view.open_note(gamma.clone(), cx);
        assert_eq!(
            view.session.workspace().tab(first).map(|tab| tab.note()),
            Some(&gamma)
        );
        assert_eq!(
            view.session.workspace().tab(second).map(|tab| tab.note()),
            Some(&gamma)
        );

        view.unlink_tab_action(first, cx);
        assert!(
            view.session
                .workspace()
                .tab(first)
                .and_then(|tab| tab.link())
                .is_none()
        );
        assert!(
            view.session
                .workspace()
                .tab(second)
                .and_then(|tab| tab.link())
                .is_none()
        );
    });
}

#[gpui::test]
fn a_linked_graph_tab_follows_its_note_tab(cx: &mut gpui::TestAppContext) {
    let (_memory, view) =
        workspace_with(cx, &[("alpha.md", "# Alpha\n"), ("beta.md", "[[alpha]]\n")]);
    view.update(cx, |view, cx| {
        let note_tab = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        let alpha = NoteId::new("alpha.md").expect("alpha");
        let beta = NoteId::new("beta.md").expect("beta");
        view.split_pane(SplitAxis::Horizontal, cx);
        view.open_graph(cx);
        let graph_tab = view
            .session
            .workspace()
            .focused_tab()
            .expect("graph tab")
            .id();
        view.begin_linking_tab(graph_tab, cx);
        view.finish_linking_tab(note_tab, cx);
        view.ensure_graph_views(cx);
        let entity = view
            .graph_views
            .values()
            .next()
            .expect("graph view")
            .entity
            .clone();
        let (path, local) = entity.read_with(cx, |view, _| {
            (view.current_path().map(str::to_owned), view.local_mode())
        });
        assert_eq!(path.as_deref(), Some("alpha.md"));
        assert!(local);

        view.activate_tab(note_tab, alpha, cx);
        view.open_note(beta, cx);
        view.ensure_graph_views(cx);
        let path = entity.read_with(cx, |view, _| view.current_path().map(str::to_owned));
        assert_eq!(path.as_deref(), Some("beta.md"));
    });
}

#[gpui::test]
fn graph_tab_clears_the_previous_notes_pane_document(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, cx| {
        view.refresh_sidebar_cache();
        let document = view.pane_document.as_ref().expect("pane document");
        assert_eq!(document.note.as_str(), "alpha.md");
        view.open_graph(cx);
        view.refresh_sidebar_cache();
        assert!(
            view.pane_document.is_none(),
            "a graph tab has no note content to outline or list"
        );
    });
}

#[gpui::test]
fn preview_parses_wasm_transformed_markdown_and_cache_tracks_plugins(
    cx: &mut gpui::TestAppContext,
) {
    use crate::backend::PluginCatalog;

    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\noriginal\n")]);
    let alpha = NoteId::new("alpha.md").expect("alpha");
    memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: transformed\n"));
    view.update(cx, |view, cx| {
        let tab = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        view.session
            .workspace_mut()
            .tab_mut(tab)
            .expect("alpha tab")
            .set_view(ViewMode::Preview);
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let parsed = &view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed;
        let summaries = parsed.footnote_summaries();
        assert!(
            summaries
                .iter()
                .any(|summary| summary.text.contains("transformed")),
            "transformed Markdown should reach the preview: {summaries:?}"
        );
    });

    memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: updated\n"));
    view.update(cx, |view, cx| {
        view.session.apply_plugin_catalog(PluginCatalog::default());
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let parsed = &view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed;
        let summaries = parsed.footnote_summaries();
        assert!(
            summaries
                .iter()
                .any(|summary| summary.text.contains("updated")),
            "a plugin catalog change should reparse the preview: {summaries:?}"
        );
    });
}

#[gpui::test]
fn preview_applies_wasm_code_block_renderers(cx: &mut gpui::TestAppContext) {
    use crate::backend::PluginCatalog;

    let (memory, view) = workspace_with(cx, &[("alpha.md", "```sample\nraw\n```\n")]);
    let alpha = NoteId::new("alpha.md").expect("alpha");
    view.update(cx, |view, cx| {
        let tab = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        view.session
            .workspace_mut()
            .tab_mut(tab)
            .expect("alpha tab")
            .set_view(ViewMode::Preview);
        memory
            .set_code_block_transform(Some("# Alpha\n\nsee[^cb]\n\n[^cb]: code block rendered\n"));
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let summaries = view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed
            .footnote_summaries();
        assert!(
            summaries
                .iter()
                .any(|summary| summary.text.contains("code block rendered")),
            "{summaries:?}"
        );
    });
    memory.set_code_block_transform(None);
    view.update(cx, |view, cx| {
        view.session.apply_plugin_catalog(PluginCatalog::default());
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let summaries = view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed
            .footnote_summaries();
        assert!(summaries.is_empty(), "{summaries:?}");
    });
}

#[gpui::test]
fn dragging_tabs_moves_them_and_splits_pane_edges(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")]);
    view.update(cx, |view, cx| {
        let alpha = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        let beta_note = NoteId::new("beta.md").expect("beta");
        view.open_note_in_new_tab(beta_note, cx);
        let pane = view.session.workspace().focused_pane_id();

        view.drop_tab_on_pane_edge(alpha, pane, SplitAxis::Horizontal, false, cx);
        assert_eq!(view.session.workspace().panes().len(), 2);
        assert_eq!(
            view.session.workspace().focused_tab().map(Tab::id),
            Some(alpha)
        );

        view.drop_tab_on_pane(alpha, pane, cx);
        assert_eq!(view.session.workspace().panes().len(), 1);
        assert!(view.session.workspace().tab(alpha).is_some());
        let _ = view.render_pane_tree(cx);
    });
}

#[gpui::test]
fn sidebar_local_graph_follows_the_active_note_and_persists_shown(cx: &mut gpui::TestAppContext) {
    let (_memory, view) =
        workspace_with(cx, &[("alpha.md", "# Alpha\n"), ("beta.md", "[[alpha]]\n")]);
    view.update(cx, |view, cx| {
        view.show_note_pane(super::NotePane::LocalGraph, cx);
        view.ensure_sidebar_local_graph(cx);
        let entity = view.local_graph_view.clone().expect("sidebar local graph");
        let (path, local) = entity.read_with(cx, |graph, _| {
            (graph.current_path().map(str::to_owned), graph.local_mode())
        });
        assert_eq!(path.as_deref(), Some("alpha.md"));
        assert!(local);
        let _ = view.render_right_sidebar(cx);

        let beta = NoteId::new("beta.md").expect("beta");
        view.open_note(beta, cx);
        view.ensure_sidebar_local_graph(cx);
        let path = entity.read_with(cx, |graph, _| graph.current_path().map(str::to_owned));
        assert_eq!(path.as_deref(), Some("beta.md"));

        view.save_workspace_state(cx);
        let workspace = view
            .session
            .vault_settings()
            .map(|settings| settings.workspace_state());
        let shown = workspace
            .as_ref()
            .and_then(|workspace| workspace.pane("localgraph"))
            .and_then(|state| state.shown);
        assert_eq!(shown, Some(true));
    });
}

#[gpui::test]
fn an_agent_write_refreshes_the_editor_and_status(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let settings = VaultSettings {
        app: painit_core::settings::AppConfig {
            cli_enabled: Some(true),
            cli_write_enabled: Some(true),
            ..painit_core::settings::AppConfig::default()
        },
        ..VaultSettings::default()
    };
    let (memory, mut session) = session_with(&[("note.md", "old\n")], settings);
    memory.disable_watcher();
    let note = NoteId::new("note.md").expect("note id");
    let _tab = session.open_note(note.clone()).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(super::EditorSyncMode::ForceReloadActive, cx);
        view
    });
    view.read_with(cx, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), "old\n");
    });

    let queue = crate::agent::queue();
    let worker_queue = std::sync::Arc::clone(&queue);
    let worker = std::thread::spawn(move || {
        crate::agent::submit(
            &worker_queue,
            crate::agent::AgentRequest::new(
                "append_note".to_owned(),
                serde_json::json!({"note": "note", "content": "new\n"}),
            ),
        )
    });
    let mut drained = 0;
    for _ in 0..200 {
        drained += view.update(cx, |view, cx| view.drain_agent_requests(&queue, cx));
        if drained > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let response = worker.join().expect("worker").expect("answered");
    assert!(response.ok, "{:?}", response.error);
    assert!(drained > 0);
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), "old\nnew\n");
        assert_eq!(
            view.session.note_content(&note).map(str::to_owned),
            Some("old\nnew\n".to_owned())
        );
        assert_eq!(view.status, "Wrote note.md");
        assert_eq!(view.session.status(), "Wrote note.md");
    });
}

#[gpui::test]
fn a_pdf_quote_goes_to_the_active_or_last_markdown_note(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "Intro\n")]);
    view.update(cx, |view, cx| {
        view.insert_pdf_quote("> page\n\n[[pages.pdf#page=1]]".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(
            view.editor.read(cx).content(),
            "> page\n\n[[pages.pdf#page=1]]Intro\n"
        );
        assert_eq!(view.status, "Inserted quote into alpha");
    });

    // With a PDF tab active, the quote opens the last Markdown note and
    // appends after a blank line instead of replacing the PDF tab.
    view.update(cx, |view, cx| {
        view.open_external_in_new_tab("notes/Paper.pdf".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("notes/Paper.pdf")
        );
    });
    view.update(cx, |view, cx| {
        view.insert_pdf_quote("> other\n\n[[notes/Paper.pdf#page=1]]".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, cx| {
        assert_eq!(
            view.editor.read(cx).content(),
            "> page\n\n[[pages.pdf#page=1]]Intro\n\n> other\n\n[[notes/Paper.pdf#page=1]]\n"
        );
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("alpha.md")
        );
        assert_eq!(view.status, "Inserted quote into alpha");
    });
}

#[gpui::test]
fn preview_transform_cache_is_keyed_by_revision_and_plugin_generation(
    cx: &mut gpui::TestAppContext,
) {
    use crate::backend::PluginCatalog;

    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\noriginal\n")]);
    let alpha = NoteId::new("alpha.md").expect("alpha");
    memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: cached\n"));
    view.update(cx, |view, cx| {
        let tab = view
            .session
            .workspace()
            .focused_tab()
            .expect("alpha tab")
            .id();
        view.session
            .workspace_mut()
            .tab_mut(tab)
            .expect("alpha tab")
            .set_view(ViewMode::Preview);
        view.refresh_preview_cache(cx);
        assert!(
            view.markdown_transforms.pending.contains_key(&alpha),
            "a changed note starts a background transform"
        );
    });
    assert_eq!(
        memory.markdown_transform_calls(),
        0,
        "the UI thread must not transform Markdown"
    );
    cx.run_until_parked();
    assert_eq!(memory.markdown_transform_calls(), 1);
    assert_eq!(memory.code_block_transform_calls(), 1);
    view.read_with(cx, |view, _| {
        let parsed = &view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed;
        assert!(
            parsed
                .footnote_summaries()
                .iter()
                .any(|summary| summary.text.contains("cached"))
        );
    });

    // An unchanged note revision and plugin catalog reuse the cached transform.
    view.update(cx, |view, cx| {
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.markdown_transform_calls(), 1);
    assert_eq!(memory.code_block_transform_calls(), 1);

    // A plugin catalog change asks the backend again.
    memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: regenerated\n"));
    view.update(cx, |view, cx| {
        view.session.apply_plugin_catalog(PluginCatalog::default());
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.markdown_transform_calls(), 2);
    assert_eq!(memory.code_block_transform_calls(), 2);
    view.read_with(cx, |view, _| {
        let parsed = &view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed;
        assert!(
            parsed
                .footnote_summaries()
                .iter()
                .any(|summary| summary.text.contains("regenerated"))
        );
    });

    // A new note revision asks again too.
    memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: revised\n"));
    view.update(cx, |view, cx| {
        view.session.ensure_draft(&alpha);
        view.session
            .set_note_content(&alpha, "# Alpha\n\nchanged\n".to_owned());
        view.refresh_preview_cache(cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.markdown_transform_calls(), 3);
    view.read_with(cx, |view, _| {
        let parsed = &view
            .preview_cache
            .get(&alpha)
            .expect("cached preview")
            .parsed;
        assert!(
            parsed
                .footnote_summaries()
                .iter()
                .any(|summary| summary.text.contains("revised"))
        );
    });
}

#[gpui::test]
fn command_palette_checks_plugin_commands_in_the_background(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::{CapabilitySet, CommandId};

    use crate::backend::{
        PluginCatalog, PluginCommand, PluginSummary, PluginTier, UiBackend, VaultSettings,
    };
    use crate::session::test_support::session_with;
    use crate::workspace_view::{PaletteMode, WorkspaceView};

    let (memory, mut session) = session_with(
        &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    memory.disable_watcher();
    let plugin_id = PluginId::new("com.example.sample").expect("valid plugin id");
    let greet = CommandId::scoped(&plugin_id, "greet").expect("valid command id");
    let off = CommandId::scoped(&plugin_id, "off").expect("valid command id");
    memory.set_plugin_command_check(off.as_str(), false);
    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![PluginSummary {
            id: plugin_id.clone(),
            name: "Sample".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Wasm,
            kind: Some("component.wasm".to_owned()),
            description: None,
            capabilities: CapabilitySet::new([painit_core::Capability::CommandsRegister]),
            enabled: true,
            needs_permission: false,
            commands: vec![
                PluginCommand {
                    id: greet,
                    title: "Greet".to_owned(),
                },
                PluginCommand {
                    id: off,
                    title: "Off".to_owned(),
                },
            ],
            details: Vec::new(),
            diagnostics: Vec::new(),
        }],
        diagnostics: Vec::new(),
    });
    let alpha = NoteId::new("alpha.md").expect("alpha");
    let _tab = session.open_note(alpha).expect("open alpha");
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view
    });
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Commands, cx);
        let entries = view.ensure_palette_entries(cx).to_vec();
        let titles: Vec<&str> = entries.iter().map(|entry| entry.title.as_str()).collect();
        assert!(titles.contains(&"Greet"), "{titles:?}");
        assert!(
            titles.contains(&"Off"),
            "commands stay visible while the background check runs: {titles:?}"
        );
        assert!(view.palette_cache.command_availability_pending.is_some());
    });
    assert!(
        memory.plugin_command_check_calls().is_empty(),
        "the UI thread must not check plugin commands"
    );
    cx.run_until_parked();
    let calls = memory.plugin_command_check_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls
            .iter()
            .all(|(_, _, path)| path.as_deref() == Some("alpha.md")),
        "{calls:?}"
    );
    view.read_with(cx, |view, _| {
        assert!(view.palette_cache.command_availability_pending.is_none());
        assert_eq!(
            view.palette_cache
                .command_availability
                .as_ref()
                .expect("availability")
                .key
                .active_path
                .as_deref(),
            Some("alpha.md")
        );
    });
    view.update(cx, |view, cx| {
        let entries = view.ensure_palette_entries(cx).to_vec();
        let titles: Vec<&str> = entries.iter().map(|entry| entry.title.as_str()).collect();
        assert!(titles.contains(&"Greet"), "{titles:?}");
        assert!(!titles.contains(&"Off"), "{titles:?}");
        view.palette_input
            .update(cx, |input, cx| input.set_content("greet", cx));
        let entries = view.ensure_palette_entries(cx).to_vec();
        assert!(entries.iter().any(|entry| entry.title == "Greet"));
    });
    cx.run_until_parked();
    assert_eq!(
        memory.plugin_command_check_calls().len(),
        2,
        "cached availability is reused across query changes"
    );

    // A new active note path asks about that path in the background.
    let beta = NoteId::new("beta.md").expect("beta");
    view.update(cx, |view, cx| {
        view.overlay = Overlay::None;
        view.open_note(beta, cx);
        view.open_palette(PaletteMode::Commands, cx);
        let _ = view.ensure_palette_entries(cx).to_vec();
        assert!(view.palette_cache.command_availability_pending.is_some());
    });
    assert_eq!(memory.plugin_command_check_calls().len(), 2);
    cx.run_until_parked();
    let calls = memory.plugin_command_check_calls();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert!(
        calls[2..]
            .iter()
            .all(|(_, _, path)| path.as_deref() == Some("beta.md")),
        "{calls:?}"
    );
}
