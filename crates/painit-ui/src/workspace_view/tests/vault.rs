use super::*;

#[gpui::test]
fn spellcheck_loads_dictionaries_toggles_and_adds_custom_words(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let aff = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nSFX S Y 1\nSFX S 0 s .\n";
    let dic = "3\nhello\nworld\nand\n";
    let (memory, mut session) = crate::session::test_support::session_with(
        &[("alpha.md", "hello wrold world")],
        crate::backend::VaultSettings::default(),
    );
    memory.disable_watcher();
    memory.set_spellcheck_dictionary("en_US", "English (United States)", aff, dic);
    memory.set_spellcheck_dictionary("de_DE", "German (Germany)", aff, "1\nhallo\n");
    let first = NoteId::new("alpha.md").expect("note id");
    let _tab = session.open_note(first).expect("open note");
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(super::EditorSyncMode::ForceReloadActive, cx);
        view
    });
    view.update(cx, |view, cx| view.refresh_spellcheck(cx));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert!(view.spellcheck_active(), "{:?}", view.spellcheck.error);
        assert_eq!(view.spellcheck.selected, ["en_US"]);
        assert!(view.editor.read(cx).spellchecker().is_some());
        assert!(
            view.spellcheck_suggestions("wrold")
                .contains(&"world".to_owned())
        );

        view.on_editor_event(
            &crate::text_area::TextAreaEvent::ContextMenuRequested {
                position: gpui::Point::default(),
                link_target: None,
                misspelling: Some(painit_core::spellcheck::Misspelling {
                    word: "wrold".to_owned(),
                    range: 6..11,
                }),
            },
            cx,
        );
        match &view.overlay {
            Overlay::EditorMenu {
                misspelling,
                suggestions,
                ..
            } => {
                assert!(misspelling.is_some());
                assert!(suggestions.contains(&"world".to_owned()), "{suggestions:?}");
            }
            other => unreachable!("unexpected overlay: {other:?}"),
        }

        view.add_spellcheck_word("wrold".to_owned(), cx);
        assert_eq!(
            view.session
                .vault_settings()
                .expect("settings")
                .app
                .spellcheck_words(),
            ["wrold"]
        );
        let checker = view.editor.read(cx).spellchecker().expect("checker");
        assert!(checker.check("wrold"));
    });

    // Adding a language keeps the default one that was in use.
    view.update(cx, |view, cx| {
        view.set_spellcheck_language("de_DE", true, cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(view.spellcheck.selected, ["en_US", "de_DE"]);
        view.set_spellcheck_language("en-US", false, cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(view.spellcheck.selected, ["de_DE"]);
        let checker = view.editor.read(cx).spellchecker().expect("checker");
        assert!(checker.check("hallo"));
        assert!(!checker.check("hello"));
    });

    view.update(cx, |view, cx| {
        view.execute_core(CoreCommand::ToggleSpellcheck, cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(
            view.session
                .vault_settings()
                .expect("settings")
                .app
                .spellcheck,
            Some(false)
        );
        assert!(!view.spellcheck_active());
        assert!(view.editor.read(cx).spellchecker().is_none());
    });
}

#[test]
fn toggle_spellcheck_command_is_registered() {
    assert_eq!(
        core_command_for("editor:toggle-spellcheck"),
        Some(CoreCommand::ToggleSpellcheck)
    );
}

#[gpui::test]
fn opening_an_obsidian_vault_restores_its_workspace_tabs(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings, VaultWindowState};
    use crate::session::load_vault;
    use crate::session::test_support::session_with;
    use painit_core::settings::WorkspaceConfig;

    let mut workspace = WorkspaceConfig::default();
    workspace.extra.insert(
        "main".to_owned(),
        serde_json::json!({
            "id": "main",
            "type": "split",
            "direction": "vertical",
            "children": [{
                "id": "tabs",
                "type": "tabs",
                "children": [
                    {
                        "id": "alpha",
                        "type": "leaf",
                        "state": {
                            "type": "markdown",
                            "state": {"file": "Notes/Alpha.md", "mode": "source"},
                            "title": "Alpha",
                            "active": true
                        }
                    },
                    {
                        "id": "beta",
                        "type": "leaf",
                        "state": {
                            "type": "markdown",
                            "state": {"file": "Notes/Beta.md", "mode": "preview"},
                            "title": "Beta"
                        }
                    }
                ]
            }]
        }),
    );
    workspace
        .extra
        .insert("active".to_owned(), serde_json::json!("alpha"));
    let settings = VaultSettings {
        workspace: Some(workspace),
        ..VaultSettings::default()
    };
    let (memory, session) = session_with(
        &[
            ("Notes/Alpha.md", "# Alpha\n"),
            ("Notes/Beta.md", "# Beta\n"),
        ],
        settings,
    );
    memory.disable_watcher();
    let snapshot = load_vault(memory.as_ref(), "/mock-vault".into()).expect("snapshot");
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.finish_open_vault(Ok(snapshot), VaultWindowState::default(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let notes: Vec<&str> = view
            .session
            .workspace()
            .tabs()
            .map(|tab| tab.note().as_str())
            .collect();
        assert_eq!(notes, ["Notes/Alpha.md", "Notes/Beta.md"]);
        let active = view.session.workspace().focused_tab().expect("active tab");
        assert_eq!(active.note().as_str(), "Notes/Alpha.md");
        assert_eq!(active.view(), ViewMode::Source);
        let beta = view
            .session
            .workspace()
            .tabs()
            .find(|tab| tab.note().as_str() == "Notes/Beta.md")
            .expect("beta tab");
        assert_eq!(beta.view(), ViewMode::Preview);
    });
}

#[gpui::test]
fn saving_window_state_writes_the_obsidian_workspace_layout(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, _cx| {
        view.workspace_layout_ready = true;
        view.save_window_state_now();
    });
    let layouts = memory.workspace_layouts();
    assert_eq!(layouts.len(), 1);
    let (layout, active) = &layouts[0];
    assert_eq!(layout["tabs"][0]["note"], "alpha.md");
    assert_eq!(active.as_deref(), Some("alpha.md"));
}

#[gpui::test]
fn switching_vaults_replaces_properties_outline_and_word_counts(cx: &mut gpui::TestAppContext) {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings, VaultWindowState};
    use crate::session::load_vault;
    use crate::session::test_support::session_at;

    use super::{EditorSyncMode, NotePane, Overlay, WorkspaceView};

    let note = NoteId::new("README.md").expect("note id");
    let (memory_a, session_a) = session_at(
        PathBuf::from("/mock-vault-a"),
        &[("README.md", "---\nstatus: alpha\n---\n# Alpha\none two\n")],
        VaultSettings::default(),
    );
    memory_a.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory_a;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session_a;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.session.open_note(note.clone()).expect("open note");
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view.right_visible = true;
        view.note_pane = NotePane::Properties;
        view.refresh_sidebar_cache();
        view.refresh_status_statistics();
        view
    });
    view.read_with(cx, |view, _| {
        let document = view.pane_document.as_ref().expect("properties document");
        assert_eq!(document.rows.len(), 1);
        assert_eq!(document.rows[0].key, "status");
        assert_eq!(document.rows[0].value, "alpha");
        assert!(document.outline.iter().any(|entry| entry.text == "Alpha"));
        let stats = view.status_stats.as_ref().expect("statistics");
        assert_eq!(stats.stats.words, 3);
    });

    let (memory_b, _session_b) = session_at(
        PathBuf::from("/mock-vault-b"),
        &[(
            "README.md",
            "---\nstatus: beta\n---\n# Beta\nthree four five\n",
        )],
        VaultSettings::default(),
    );
    memory_b.disable_watcher();
    let backend_b: Arc<dyn UiBackend> = memory_b;
    let snapshot =
        load_vault(backend_b.as_ref(), PathBuf::from("/mock-vault-b")).expect("snapshot");
    view.update(cx, |view, cx| {
        view.finish_open_vault(Ok(snapshot), VaultWindowState::default(), cx);
        view.session
            .open_note(note.clone())
            .expect("open README in the second vault");
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view.right_visible = true;
        view.note_pane = NotePane::Properties;
        view.refresh_sidebar_cache();
        view.refresh_status_statistics();
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let document = view.pane_document.as_ref().expect("properties document");
        assert_eq!(document.rows.len(), 1);
        assert_eq!(document.rows[0].key, "status");
        assert_eq!(document.rows[0].value, "beta");
        assert!(document.outline.iter().any(|entry| entry.text == "Beta"));
        assert!(!document.outline.iter().any(|entry| entry.text == "Alpha"));
        let stats = view.status_stats.as_ref().expect("statistics");
        assert_eq!(stats.stats.words, 4);
    });
}

#[gpui::test]
fn loading_an_obsidian_saved_workspace_restores_its_tabs(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use painit_core::settings::Workspaces;

    let mut workspaces = Workspaces::default();
    workspaces.insert(
        "obsidian",
        serde_json::json!({
            "main": {
                "id": "main",
                "type": "split",
                "direction": "vertical",
                "children": [{
                    "id": "tabs",
                    "type": "tabs",
                    "children": [{
                        "id": "beta",
                        "type": "leaf",
                        "state": {
                            "type": "markdown",
                            "state": {"file": "Notes/Beta.md", "mode": "source"},
                            "title": "Beta"
                        }
                    }]
                }]
            }
        }),
    );
    workspaces.active = Some("obsidian".to_owned());
    let settings = VaultSettings {
        workspaces: Some(workspaces),
        ..VaultSettings::default()
    };
    let (memory, session) = session_with(
        &[
            ("Notes/Alpha.md", "# Alpha\n"),
            ("Notes/Beta.md", "# Beta\n"),
        ],
        settings,
    );
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.load_workspace_named("obsidian", cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let notes: Vec<&str> = view
            .session
            .workspace()
            .tabs()
            .map(|tab| tab.note().as_str())
            .collect();
        assert_eq!(notes, ["Notes/Beta.md"]);
    });
}

#[gpui::test]
fn open_in_new_window_reports_views_that_stay_in_the_main_window(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, cx| {
        let canvas = NoteId::new("Board.canvas").expect("canvas id");
        view.session
            .workspace_mut()
            .open_note(canvas, "Board")
            .expect("open canvas tab");
        view.open_popout(cx);
        assert_eq!(
            view.status,
            "Only Markdown notes can open in a separate window"
        );
        assert!(view.workspace_windows.is_empty());
    });
}

#[gpui::test]
fn undo_history_survives_the_watcher_echo_of_a_save(cx: &mut gpui::TestAppContext) {
    use painit_core::{VaultChange, VaultChangeBatch};

    let (_memory, view) = workspace_with(cx, &[("alpha.md", "one")]);
    view.update(cx, |view, cx| {
        view.editor.update(cx, |editor, cx| {
            editor.apply_edit_plan(vec![(3..3, " two".to_owned())], 7..7, cx);
        });
    });
    cx.run_until_parked();
    view.update(cx, super::WorkspaceView::save_active);
    view.update(cx, |view, cx| {
        assert!(!view.session.has_dirty_notes(), "{}", view.status);
        let batch = VaultChangeBatch {
            changes: vec![VaultChange::Modified {
                path: NotePath::parse("alpha.md").expect("path"),
            }],
            ..VaultChangeBatch::default()
        };
        view.handle_change_batch(batch, cx);
        let history = view.editor.update(cx, |editor, _| editor.take_history());
        assert!(!history.is_empty(), "undo must still be possible");
    });
}

#[gpui::test]
fn canvas_previews_drop_when_a_referenced_note_saves_or_changes_on_disk(
    cx: &mut gpui::TestAppContext,
) {
    use crate::backend::VaultSettings;
    use crate::session::test_support::session_at;
    use gpui::AppContext as _;

    let dir = tempfile::tempdir().expect("temp dir");
    std::fs::write(dir.path().join("Note.md"), "one\n").expect("note");
    std::fs::write(
        dir.path().join("Board.canvas"),
        r#"{"nodes":[{"id":"a","type":"file","file":"Note.md","x":0,"y":0,"width":200,"height":100}],"edges":[]}"#,
    )
    .expect("canvas");
    let (memory, session) = session_at(
        dir.path().to_path_buf(),
        &[("Note.md", "one\n")],
        VaultSettings::default(),
    );
    memory.disable_watcher();
    let backend: std::sync::Arc<dyn crate::backend::UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = super::WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| view.open_external("Board.canvas".into(), cx));
    let canvas_note = NoteId::new("Board.canvas").expect("canvas note");
    let canvas = view.read_with(cx, |view, _| {
        view.canvas_views
            .get(&canvas_note)
            .cloned()
            .expect("canvas view")
    });
    canvas.update(cx, |canvas, cx| canvas.load_visible_previews_for_test(cx));
    cx.run_until_parked();
    assert_eq!(canvas.read_with(cx, |canvas, _| canvas.preview_count()), 1);

    let note = NoteId::new("Note.md").expect("note id");
    view.update(cx, |view, cx| {
        view.session.ensure_draft(&note);
        view.session.set_note_content(&note, "two\n".to_owned());
        assert!(view.save_note_draft(&note, super::autosave::SaveTrigger::Requested, cx));
    });
    assert_eq!(
        canvas.read_with(cx, |canvas, _| canvas.preview_count()),
        0,
        "saving a referenced note drops the canvas preview"
    );
    canvas.update(cx, |canvas, cx| canvas.load_visible_previews_for_test(cx));
    cx.run_until_parked();
    assert_eq!(canvas.read_with(cx, |canvas, _| canvas.preview_count()), 1);

    let batch = painit_core::VaultChangeBatch {
        changes: vec![painit_core::VaultChange::Modified {
            path: NotePath::parse("Note.md").expect("path"),
        }],
        ..painit_core::VaultChangeBatch::default()
    };
    view.update(cx, |view, cx| view.handle_change_batch(batch, cx));
    assert_eq!(
        canvas.read_with(cx, |canvas, _| canvas.preview_count()),
        0,
        "a watcher change to a referenced note drops the canvas preview"
    );
}

/// What changes before the watcher runs is only found by reading the vault, so
/// the vault has to be read afterwards.
#[gpui::test]
fn a_vault_is_watched_before_it_is_read(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("a.md", "")]);
    *memory.note_on_watch.lock().expect("lock") = Some("b.md".to_owned());
    view.update(cx, |view, cx| {
        view.start_open_vault("/mock-vault".into(), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.session.index().expect("index").len(), 2);
    });
}

#[gpui::test]
fn a_resync_of_the_previous_vault_is_dropped(cx: &mut gpui::TestAppContext) {
    use crate::backend::{VaultSettings, VaultWindowState};
    use crate::session::load_vault;
    use crate::session::test_support::session_with;

    let (_memory, view) = workspace_with(cx, &[("from-a.md", "# A\n")]);
    let (other, _session) = session_with(&[("from-b.md", "# B\n")], VaultSettings::default());
    let snapshot = load_vault(other.as_ref(), "/vault-b".into()).expect("snapshot");
    view.update(cx, |view, cx| {
        view.request_resync(cx);
        view.finish_open_vault(Ok(snapshot), VaultWindowState::default(), cx);
        assert_eq!(view.resync_state, super::ResyncState::Idle);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let notes: Vec<&str> = view
            .session
            .index()
            .expect("index")
            .notes()
            .map(|note| note.path().as_str())
            .collect();
        assert_eq!(notes, ["from-b.md"]);
    });
}

#[gpui::test]
fn a_stale_vault_open_result_is_dropped(cx: &mut gpui::TestAppContext) {
    use std::path::PathBuf;

    use crate::backend::{VaultSettings, VaultWindowState};
    use crate::session::load_vault;
    use crate::session::test_support::session_with;

    let (_memory, view) = workspace_with(cx, &[("from-a.md", "# A\n")]);
    let (stale_backend, _stale_session) =
        session_with(&[("from-b.md", "# B\n")], VaultSettings::default());
    let stale = load_vault(stale_backend.as_ref(), "/vault-b".into()).expect("stale snapshot");
    let (fresh_backend, _fresh_session) =
        session_with(&[("from-c.md", "# C\n")], VaultSettings::default());
    let fresh = load_vault(fresh_backend.as_ref(), "/vault-c".into()).expect("fresh snapshot");

    view.update(cx, |view, cx| {
        view.vault_open_generation = 2;
        view.apply_open_vault_result(1, Ok(stale), VaultWindowState::default(), cx);
        assert_eq!(
            view.session.vault_root().map(std::path::Path::to_path_buf),
            Some(PathBuf::from("/mock-vault")),
            "an older vault open must not replace the active vault"
        );
        view.apply_open_vault_result(2, Ok(fresh), VaultWindowState::default(), cx);
        assert_eq!(
            view.session.vault_root().map(std::path::Path::to_path_buf),
            Some(PathBuf::from("/vault-c"))
        );
    });
}

#[gpui::test]
fn stale_security_results_are_dropped_after_a_vault_switch(cx: &mut gpui::TestAppContext) {
    use crate::backend::{VaultSettings, VaultWindowState};
    use crate::session::load_vault;
    use crate::session::test_support::session_with;

    let (_memory, view) = workspace_with(cx, &[("alpha.md", "[[Missing]]\n")]);
    let snapshot_for = |path: &str| {
        let (backend, _session) = session_with(&[("beta.md", "# B\n")], VaultSettings::default());
        load_vault(backend.as_ref(), path.into()).expect("snapshot")
    };

    let mut status = String::new();
    view.update(cx, |view, cx| {
        view.decrypt_encrypted_file("secret.md.age".to_owned(), cx);
        view.finish_open_vault(
            Ok(snapshot_for("/vault-b")),
            VaultWindowState::default(),
            cx,
        );
        status = view.status.clone();
        view.pending_note = Some("keep.md".to_owned());
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.pending_note.as_deref(), Some("keep.md"));
        assert_eq!(view.status, status);
        assert!(view.encrypted_files.is_empty());
        assert!(!view.encrypted_loading);
    });

    view.update(cx, |view, cx| {
        view.refresh_encrypted_files(cx);
        view.finish_open_vault(
            Ok(snapshot_for("/vault-c")),
            VaultWindowState::default(),
            cx,
        );
        status = view.status.clone();
        view.encrypted_files = vec!["keep.md".to_owned()];
        view.encrypted_loading = true;
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.encrypted_files, vec!["keep.md".to_owned()]);
        assert!(view.encrypted_loading);
        assert_eq!(view.status, status);
    });

    view.update(cx, |view, cx| {
        view.overlay = Overlay::None;
        view.open_diagnostics(cx);
        view.finish_open_vault(
            Ok(snapshot_for("/vault-d")),
            VaultWindowState::default(),
            cx,
        );
        status = view.status.clone();
        view.diagnostics = None;
        view.diagnostics_loading = true;
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.diagnostics.is_none());
        assert!(view.diagnostics_loading);
        assert_eq!(view.status, status);
    });
}

#[gpui::test]
fn extracting_creates_the_typed_note_instead_of_a_fuzzy_match(cx: &mut gpui::TestAppContext) {
    use super::Placement;

    let (memory, view) = workspace_with(
        cx,
        &[
            ("Source.md", "# Plan\n\nSteps.\n"),
            ("Project Planning.md", "# Project Planning\n"),
        ],
    );
    view.update(cx, |view, cx| {
        view.open_composer_extract_heading(cx);
        let name = view.dialog_input.read(cx).content().to_owned();
        assert_eq!(name, "Plan");
        view.submit_composer_pick(name, Placement::Append, cx);
    });
    let created = memory.note("Plan.md").expect("a new note");
    assert!(created.contains("Steps."), "{created}");
    assert_eq!(
        memory.note("Project Planning.md").as_deref(),
        Some("# Project Planning\n")
    );
}

#[gpui::test]
fn quick_switch_ui_lists_unresolved_targets_as_not_created(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\n[[New Note]]\n")]);
    view.read_with(cx, |view, _| {
        let entries = view.build_palette_entries(PaletteMode::Notes, "new");
        assert_eq!(entries.len(), 1);
        let entry = entries.first().expect("unresolved entry");
        assert_eq!(entry.title, "New Note");
        assert_eq!(entry.detail, "not created");
        assert_eq!(
            entry.action,
            PaletteAction::CreateNote("New Note".to_owned())
        );
        assert!(!entry.ranges.is_empty(), "fuzzy highlight ranges kept");
    });
}

#[gpui::test]
fn quick_switch_enter_creates_unresolved_target(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\n[[New Note]]\n")]);
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Notes, cx);
        view.palette_input
            .update(cx, |input, cx| input.set_content("new", cx));
        view.on_palette_event(
            &crate::text_area::TextAreaEvent::Submitted {
                content: "new".to_owned(),
            },
            cx,
        );
        assert!(matches!(view.overlay, Overlay::None));
        assert_eq!(view.status, "Created New Note.md");
    });
    assert_eq!(memory.note("New Note.md").as_deref(), Some("# New Note\n"));
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("New Note.md")
        );
    });
}

#[gpui::test]
fn quick_switch_shift_enter_creates_the_typed_name(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(
        cx,
        &[
            ("Existing.md", "# Existing\n"),
            ("Source.md", "[[Missing]]\n"),
        ],
    );
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Notes, cx);
        view.palette_input
            .update(cx, |input, cx| input.set_content("Ex", cx));
        let entries = view.ensure_palette_entries(cx).to_vec();
        assert_eq!(
            entries.first().map(|entry| entry.action.clone()),
            Some(PaletteAction::OpenNote(
                NoteId::new("Existing.md").expect("note id")
            ))
        );
        view.create_palette_note_from_query(cx);
        assert!(matches!(view.overlay, Overlay::None));
        assert_eq!(view.status, "Created Ex.md");
    });
    assert!(memory.note("Ex.md").is_some());
    assert_eq!(memory.note("Existing.md").as_deref(), Some("# Existing\n"));
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("Ex.md")
        );
    });
}

#[gpui::test]
fn quick_switch_shift_enter_opens_existing_or_keeps_md_extension(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("Existing.md", "# Existing\n")]);
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Notes, cx);
        view.palette_input
            .update(cx, |input, cx| input.set_content("  Existing  ", cx));
        view.create_palette_note_from_query(cx);
        assert!(matches!(view.overlay, Overlay::None));
        assert_eq!(view.status, "Note opened");

        view.open_palette(PaletteMode::Notes, cx);
        view.palette_input
            .update(cx, |input, cx| input.set_content("Draft.md", cx));
        view.create_palette_note_from_query(cx);
        assert_eq!(view.status, "Created Draft.md");
    });
    assert_eq!(memory.note("Existing.md").as_deref(), Some("# Existing\n"));
    assert_eq!(memory.note("Draft.md").as_deref(), Some("# Draft\n"));
    assert_eq!(
        view.read_with(cx, |view, _| view.session.index().expect("index").len()),
        2,
        "Shift+Enter on an existing name opens it instead of duplicating it"
    );
}

#[gpui::test]
fn quick_switch_shift_enter_rejects_empty_and_invalid_names(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Notes, cx);
        for (query, expected) in [
            ("   ", "Enter a name"),
            ("../escape", "invalid note path"),
            ("/absolute", "invalid note path"),
            ("bad:name", "invalid note path"),
        ] {
            view.palette_input
                .update(cx, |input, cx| input.set_content(query, cx));
            view.create_palette_note_from_query(cx);
            assert!(
                matches!(view.overlay, Overlay::Palette(PaletteMode::Notes)),
                "overlay stays open for {query:?}"
            );
            assert!(
                view.status.contains(expected),
                "status for {query:?}: {}",
                view.status
            );
        }
    });
    assert_eq!(memory.note("../escape.md"), None);
    assert_eq!(memory.note("/absolute.md"), None);
    assert_eq!(memory.note("bad:name.md"), None);
    assert_eq!(
        view.read_with(cx, |view, _| view.session.index().expect("index").len()),
        1
    );
}

#[gpui::test]
fn quick_switch_secondary_window_switcher_omits_unresolved_targets(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("Source.md", "[[Missing]]\n")]);
    view.update(cx, super::WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        let window = view.workspace_windows.first().expect("secondary window");
        assert_eq!(
            view.window_switcher_rows(window.key, "missing"),
            [] as [crate::workspace_window::WindowSwitcherRow; 0]
        );
        assert_eq!(view.window_switcher_rows(window.key, "source").len(), 1);
    });
}

#[gpui::test]
fn secondary_window_close_and_move_collapse_emptied_panes(cx: &mut gpui::TestAppContext) {
    use crate::workspace_window::WindowMoveTarget;

    let (_memory, view) = workspace_with(cx, &[("Source.md", "# Source\n")]);
    view.update(cx, super::WorkspaceView::move_active_tab_to_new_window);
    cx.run_until_parked();
    let (key, first_tab) = view.read_with(cx, |view, _| {
        let window = view.workspace_windows.first().expect("secondary window");
        let tab = window.workspace.focused_tab().expect("tab");
        (window.key, tab.id())
    });
    let duplicate_tab = |view: &super::WorkspaceView, key: u64, first: painit_core::TabId| {
        let window = view
            .workspace_windows
            .iter()
            .find(|window| window.key == key)
            .expect("secondary window");
        let tab = window
            .workspace
            .tabs()
            .find(|tab| tab.id() != first)
            .expect("duplicated tab");
        (tab.id(), tab.note().clone())
    };

    view.update(cx, |view, cx| {
        view.window_split(key, SplitAxis::Vertical, cx)
            .expect("split");
        let (tab, note) = duplicate_tab(view, key, first_tab);
        assert_eq!(view.workspace_windows[0].workspace.panes().len(), 2);
        let _outcome = view
            .window_close_tab(key, tab, &note, cx)
            .expect("close duplicated tab");
        assert_eq!(view.workspace_windows[0].workspace.panes().len(), 1);
        assert_eq!(view.workspace_windows.len(), 1);
    });

    view.update(cx, |view, cx| {
        view.window_split(key, SplitAxis::Vertical, cx)
            .expect("split");
        let (tab, _note) = duplicate_tab(view, key, first_tab);
        assert_eq!(view.workspace_windows[0].workspace.panes().len(), 2);
        let _outcome = view
            .window_move_tab(key, tab, WindowMoveTarget::Main, cx)
            .expect("move duplicated tab");
        assert_eq!(view.workspace_windows[0].workspace.panes().len(), 1);
        assert_eq!(view.session.workspace().tabs().count(), 1);
    });
}

#[gpui::test]
fn renaming_a_note_refreshes_links_in_the_open_editor(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(
        cx,
        &[
            ("Old.md", "# Setup\n\n[[Old#Setup]]\n"),
            ("Other.md", "[[Old]]\n"),
        ],
    );
    let rename = |cx: &mut gpui::TestAppContext, from: &str, to: &str| {
        view.update(cx, |view, cx| {
            view.rename_note(
                &NoteId::new(from).expect("id"),
                NotePath::parse(to).expect("path"),
                cx,
            );
            view.editor.read(cx).content().to_owned()
        })
    };
    let shown = rename(cx, "Old.md", "New.md");
    assert!(shown.contains("[[New#Setup]]"), "{shown}");
    assert_eq!(memory.note("New.md"), Some(shown));

    view.update(cx, |view, cx| {
        let other = NoteId::new("Other.md").expect("id");
        view.session.open_note(other).expect("open");
        view.sync_editor(super::EditorSyncMode::PreserveIfUnchanged, cx);
    });
    let shown = rename(cx, "New.md", "Newer.md");
    assert_eq!(memory.note("Other.md").as_deref(), Some("[[Newer]]\n"));
    assert_eq!(shown, "[[Newer]]\n");
}

#[gpui::test]
fn renaming_an_unopened_note_opens_it_and_rewrites_links(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("a.md", "[[b]]\n"), ("b.md", "body\n")]);
    view.update(cx, |view, cx| {
        view.rename_note(
            &NoteId::new("b.md").expect("id"),
            NotePath::parse("c.md").expect("path"),
            cx,
        );
        assert_eq!(view.status, "Renamed note to c.md");
    });
    assert_eq!(memory.note("c.md").as_deref(), Some("body\n"));
    assert_eq!(memory.note("a.md").as_deref(), Some("[[c]]\n"));
    assert_eq!(memory.note("b.md"), None);
    view.read_with(cx, |view, cx| {
        let renamed = NoteId::new("c.md").expect("renamed id");
        let old = NoteId::new("b.md").expect("old id");
        assert_eq!(view.session.active_note(), Some(&renamed));
        assert_eq!(view.session.note_content(&renamed), Some("body\n"));
        assert_eq!(view.editor.read(cx).content(), "body\n");
        assert_eq!(view.file_selection, Some(renamed));
        assert!(view.session.index().expect("index").note(&old).is_none());
    });
}
