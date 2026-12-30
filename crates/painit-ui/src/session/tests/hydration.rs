use super::*;

#[test]
fn warm_cache_load_stays_unloaded_and_hydrates_lazily_on_open_and_query() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n\nAlpha body.\n", 10);
    backend.insert("beta.md", "# Beta\n\nLinks to [[alpha]] with #rust.\n", 20);
    backend.insert("gamma.md", "# Gamma\n\nUnique haystack needle.\n", 30);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let cold_snap = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    assert_eq!(cold_snap.cache_stats.parsed, 3);
    assert_eq!(backend.take_read_calls().len(), 3);
    let mut cold_session = Session::new(Arc::clone(&backend_dyn));
    cold_session.apply_snapshot(cold_snap).unwrap();
    let cold_hits = cold_session.search(&painit_core::SearchQuery::new("haystack"));
    let cold_ft = cold_session.search_full_text(&painit_core::FullTextQuery::new("haystack"));

    let warm_snap = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    assert_eq!(warm_snap.cache_stats.stat_hits, 3);
    assert_eq!(backend.take_read_calls(), Vec::new());

    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm_snap).unwrap();
    assert_eq!(session.unloaded_note_paths().len(), 3);

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta_path = NotePath::parse("beta.md").unwrap();
    let gamma = NoteId::new("gamma.md").unwrap();

    // Querying backlinks only reads the linking note (`beta.md`).
    let backlinks = session.backlinks(&alpha);
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backend.take_read_calls(), vec![beta_path]);

    // Opening alpha lazily reads only alpha.
    session.open_note(alpha.clone()).unwrap();
    assert_eq!(
        backend.take_read_calls(),
        vec![NotePath::parse("alpha.md").unwrap()]
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_some()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&gamma)
            .unwrap()
            .content()
            .is_none()
    );

    // Search and full-text search on a warm vault match cold load identically.
    assert_eq!(
        session.search(&painit_core::SearchQuery::new("haystack")),
        cold_hits
    );
    assert_eq!(
        session.search_full_text(&painit_core::FullTextQuery::new("haystack")),
        cold_ft
    );

    session.ensure_all_bodies_loaded();
    assert_eq!(session.unloaded_note_paths(), Vec::new());
}

#[test]
fn vault_replace_writes_drafts_reads_indexed_notes_and_skips_clean_ones() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n\nneedle and NEEDLE\n", 10);
    backend.insert("beta.md", "# Beta\n\nno match\n", 20);
    backend.insert("gamma.md", "# Gamma\n\nneedle on disk\n", 30);
    backend.insert("delta.md", "# Delta\n\nuntouched\n", 40);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");
    let snapshot = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    session.set_note_content(&alpha, "# Alpha\n\nneedle in draft\n".to_owned());

    let report = session
        .replace_in_vault("needle", "pin", painit_core::CaseSensitivity::Insensitive)
        .unwrap();
    assert_eq!(report.files_changed, 2);
    assert_eq!(report.changes, 2);
    assert_eq!(report.failures, Vec::<String>::new());
    assert!(report.changed.contains(&alpha));
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\npin in draft\n")
    );
    let notes = backend.notes.lock().unwrap();
    let alpha_body = notes
        .get(&NotePath::parse("alpha.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(alpha_body, Some("# Alpha\n\npin in draft\n"));
    let gamma_body = notes
        .get(&NotePath::parse("gamma.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(gamma_body, Some("# Gamma\n\npin on disk\n"));
    let delta_body = notes
        .get(&NotePath::parse("delta.md").unwrap())
        .map(|(body, _)| body.as_str());
    assert_eq!(delta_body, Some("# Delta\n\nuntouched\n"));
    drop(notes);

    let empty = session
        .replace_in_vault("", "x", painit_core::CaseSensitivity::Sensitive)
        .unwrap();
    assert_eq!(empty, super::VaultEditReport::default());
}

#[test]
fn hydrate_loaded_bodies_skips_hydrated_and_mismatched_digests() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n", 20);
    backend.insert("gamma.md", "# Gamma\n", 30);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    let gamma = NoteId::new("gamma.md").unwrap();
    session.open_note(alpha).unwrap();

    let hydrated = session.hydrate_loaded_bodies(vec![
        (
            NotePath::parse("alpha.md").unwrap(),
            NoteContent::new("# Alpha\n"),
        ),
        (
            NotePath::parse("beta.md").unwrap(),
            NoteContent::new("# Stale Beta\n"),
        ),
        (
            NotePath::parse("gamma.md").unwrap(),
            NoteContent::new("# Gamma\n"),
        ),
    ]);
    assert_eq!(hydrated, 1);
    assert!(
        session
            .index()
            .unwrap()
            .note(&beta)
            .unwrap()
            .content()
            .is_none()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&gamma)
            .unwrap()
            .content()
            .is_some()
    );
}

#[test]
fn rename_note_and_rename_folder_hydrate_unloaded_notes_and_detect_conflicts() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("projects/alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n\nSee [[alpha]].\n", 20);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("projects/alpha.md").unwrap();
    let beta_path = NotePath::parse("beta.md").unwrap();
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_none()
    );

    // External edit on unloaded beta blocks rename with a conflict.
    backend.insert("beta.md", "# Beta\n\nEdited externally [[alpha]].\n", 25);
    let conflict = session.rename_note(&alpha, NotePath::parse("projects/gamma.md").unwrap());
    assert!(matches!(conflict, Err(SessionError::Conflict(_))));

    // Reset beta to cached content and rename alpha -> projects/gamma.md.
    backend.insert("beta.md", "# Beta\n\nSee [[alpha]].\n", 20);
    let renamed = session
        .rename_note(&alpha, NotePath::parse("projects/gamma.md").unwrap())
        .unwrap();
    assert_eq!(renamed.as_str(), "projects/gamma.md");
    let rewritten_beta = backend.read_note(&root, &beta_path).unwrap();
    assert!(rewritten_beta.as_str().contains("[[projects/gamma]]"));

    // Rename folder with another unloaded note inside.
    let warm_again = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    let mut folder_session = Session::new(Arc::clone(&backend_dyn));
    folder_session.apply_snapshot(warm_again).unwrap();
    let moved = folder_session.rename_folder("projects", "archive").unwrap();
    assert_eq!(moved, 1);
    assert!(
        folder_session
            .index()
            .unwrap()
            .contains(&NoteId::new("archive/gamma.md").unwrap())
    );
}

#[test]
fn apply_resync_snapshot_preserves_hydrated_content_on_stat_hit() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert("alpha.md", "# Alpha\n", 10);
    backend.insert("beta.md", "# Beta\n", 20);
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let root = PathBuf::from("/memory-vault");

    let _cold = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let warm = super::load_vault(backend_dyn.as_ref(), root.clone()).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(warm).unwrap();

    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    let _ = backend.take_read_calls();

    let resync_snap = super::load_vault(backend_dyn.as_ref(), root).unwrap();
    assert_eq!(resync_snap.cache_stats.stat_hits, 2);
    assert!(resync_snap.index.note(&alpha).unwrap().content().is_none());

    let _update = session.apply_resync_snapshot(resync_snap).unwrap();
    assert_eq!(backend.take_read_calls(), Vec::new());
    assert!(
        session
            .index()
            .unwrap()
            .note(&alpha)
            .unwrap()
            .content()
            .is_some()
    );
    assert!(
        session
            .index()
            .unwrap()
            .note(&beta)
            .unwrap()
            .content()
            .is_none()
    );
}

#[test]
fn compute_vault_diagnostics_reports_health_issues_from_the_backend() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "alpha.md",
        "---\ntitle: [broken\n---\n\nSee [[missing]].\n",
        1,
    );
    backend.insert("beta.md", "# Beta\n", 2);
    let root = PathBuf::from("/memory-vault");

    let health =
        super::compute_vault_diagnostics(backend.as_ref(), &root).expect("diagnostics scan");
    assert_eq!(health.count(painit_core::DiagnosticKind::BrokenLink), 1);
    assert_eq!(health.count(painit_core::DiagnosticKind::OrphanNote), 2);
    assert_eq!(
        health.count(painit_core::DiagnosticKind::InvalidFrontmatter),
        1
    );
}

#[test]
fn compute_vault_diagnostics_uses_canvas_and_base_attachment_references() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "index.md",
        "[Board](Board.canvas) and [Table](Table.base)\n",
        1,
    );
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"type":"file","file":"assets/pic.png"}]}"#,
    );
    backend.insert_attachment(
        "Table.base",
        "filters:\n  and:\n    - 'file.path == \"assets/report.pdf\"'\n",
    );
    backend.insert_attachment("assets/pic.png", "binary");
    backend.insert_attachment("assets/report.pdf", "binary");
    backend.insert_attachment("assets/unused.png", "binary");
    let root = PathBuf::from("/memory-vault");

    let health =
        super::compute_vault_diagnostics(backend.as_ref(), &root).expect("diagnostics scan");
    assert_eq!(
        health.count(painit_core::DiagnosticKind::UnusedAttachment),
        1
    );
    assert_eq!(
        health
            .issues()
            .iter()
            .find(|issue| issue.kind == painit_core::DiagnosticKind::UnusedAttachment)
            .map(|issue| issue.path.as_str()),
        Some("assets/unused.png")
    );
}

#[test]
fn closing_a_tab_can_keep_the_shared_draft_for_another_window() {
    use super::DraftRetention;
    use super::test_support::session_with;

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let tab = session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    session.close_tab_with(tab, DraftRetention::Keep).unwrap();
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\nEdited\n"),
        "a window still showing the note keeps its draft"
    );
    assert!(session.is_dirty(&alpha));

    let reopened = session.open_note(alpha.clone()).unwrap();
    session
        .close_tab_with(reopened, DraftRetention::DropIfUnused)
        .unwrap();
    assert!(session.note_content(&alpha).is_none());
}

#[test]
fn opening_in_the_active_tab_replaces_the_note_and_keeps_its_draft() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(
        &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    let tab = session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    let beta_tab = session.open_note_in_active_tab(beta.clone()).unwrap();
    assert_eq!(beta_tab, tab);
    assert_eq!(session.workspace().tab_count(), 1);
    assert_eq!(session.active_note(), Some(&beta));
    assert!(!session.workspace().tab(tab).unwrap().is_dirty());
    assert!(
        session.is_dirty(&alpha),
        "the replaced note keeps its unsaved draft"
    );

    let reopened = session.open_note_in_active_tab(alpha.clone()).unwrap();
    assert_eq!(reopened, tab);
    assert_eq!(session.active_note(), Some(&alpha));
    assert_eq!(session.note_content(&alpha), Some("# Alpha\n\nEdited\n"));
    assert!(
        session.workspace().tab(tab).unwrap().is_dirty(),
        "reopening the replaced note restores its dirty tab marker"
    );
}

#[test]
fn forgetting_a_draft_removes_the_draft_and_conflict_tracking() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    assert!(session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned()));

    session.forget_draft(&alpha);
    assert!(session.note_content(&alpha).is_none());
    assert!(!session.is_dirty(&alpha));
    assert!(matches!(
        session.save_note(&alpha, super::SaveMode::CheckConflict),
        Err(SessionError::NoteNotOpen(_))
    ));
}

#[test]
fn quick_switch_orders_requested_open_notes_first_for_an_empty_query() {
    use super::test_support::session_with;

    let (_, mut session) = session_with(
        &[
            ("alpha.md", "# Alpha\n"),
            ("beta.md", "# Beta\n"),
            ("gamma.md", "# Gamma\n"),
        ],
        VaultSettings::default(),
    );
    let gamma = NoteId::new("gamma.md").unwrap();
    session.open_note(NoteId::new("alpha.md").unwrap()).unwrap();

    let rows = session.quick_switch_items_with_open(&[gamma], "", 5);
    assert_eq!(rows.first().map(|row| row.path.as_str()), Some("gamma.md"));
}

#[test]
fn quick_switch_lists_unresolved_link_targets_deduped_for_non_empty_queries() {
    use super::test_support::session_with;
    use painit_core::SwitcherKind;

    let (_, session) = session_with(
        &[
            (
                "alpha.md",
                "# Alpha\n\n[[Missing Target]] [[missing target]] [[Alpha]]\n",
            ),
            (
                "other.md",
                "[[missing target]] [[missing target.md]] [[Another Missing]]\n",
            ),
            ("gamma.md", "[[Missing.md]]\n"),
        ],
        VaultSettings::default(),
    );

    let rows = session.quick_switch_items("missing", 10);
    let unresolved: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == SwitcherKind::Unresolved)
        .collect();
    let mut paths: Vec<&str> = unresolved.iter().map(|row| row.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["Another Missing", "Missing Target", "Missing.md"]);
    assert!(unresolved.iter().all(|row| !row.downranked));
    assert!(
        !rows.iter().any(|row| row.path == "missing target"),
        "case variants are deduped"
    );
    let missing = rows
        .iter()
        .find(|row| row.path == "Missing Target")
        .expect("unresolved row");
    assert_eq!(missing.label, "Missing Target");
    assert!(!missing.ranges.is_empty(), "fuzzy highlight ranges kept");

    let empty = session.quick_switch_items("", 10);
    assert!(
        empty.iter().all(|row| row.kind != SwitcherKind::Unresolved),
        "an empty query must not flood with unresolved targets"
    );
    assert_eq!(empty.first().map(|row| row.path.as_str()), Some("alpha.md"));

    let resolved = session.quick_switch_items("alpha", 10);
    assert!(
        resolved
            .iter()
            .all(|row| row.kind != SwitcherKind::Unresolved),
        "resolved targets are not unresolved rows"
    );
    assert!(
        resolved
            .iter()
            .any(|row| row.kind == SwitcherKind::File && row.path == "alpha.md")
    );
    assert_eq!(
        session.quick_switch("missing", 10),
        [] as [painit_core::NoteId; 0]
    );
}

#[test]
fn quick_switch_keeps_excluded_files_last_with_unresolved_targets() {
    use super::test_support::session_with;
    use painit_core::SwitcherKind;

    let mut settings = VaultSettings::default();
    settings.app.set_ignore_filters(vec!["Archive/".to_owned()]);
    let (_, session) = session_with(
        &[
            ("Topic.md", "[[Hidden Topic]]\n"),
            ("Beta.md", "# Beta\n"),
            ("Archive/b.md", "# Archive\n"),
        ],
        settings,
    );

    let rows = session.quick_switch_items("b", 10);
    assert_eq!(rows.first().map(|row| row.path.as_str()), Some("Beta.md"));
    let excluded = rows.last().expect("excluded row");
    assert_eq!(excluded.path, "Archive/b.md");

    let rows = session.quick_switch_items("hidden", 10);
    assert!(rows.iter().any(|row| {
        row.kind == SwitcherKind::Unresolved && row.path == "Hidden Topic" && !row.downranked
    }));
}

#[test]
fn quick_switch_respects_switcher_options() {
    use super::test_support::{add_attachment, session_with};
    use painit_core::SwitcherKind;
    use painit_core::settings::SwitcherConfig;

    let settings = VaultSettings {
        switcher: Some(SwitcherConfig {
            show_existing_only: Some(true),
            show_attachments: Some(false),
            show_all_file_types: Some(false),
            ..SwitcherConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (_, mut session) = session_with(&[("alpha.md", "[[Missing Target]]\n")], settings);
    add_attachment(&mut session, "Board.canvas");
    add_attachment(&mut session, "data.zip");

    let rows = session.quick_switch_items("missing", 10);
    assert!(rows.iter().all(|row| row.kind != SwitcherKind::Unresolved));
    let rows = session.quick_switch_items("board", 10);
    assert!(!rows.iter().any(|row| row.path == "Board.canvas"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_attachments = Some(true);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("board", 10);
    assert!(
        rows.iter()
            .any(|row| { row.kind == SwitcherKind::File && row.path == "Board.canvas" })
    );
    let rows = session.quick_switch_items("data", 10);
    assert!(!rows.iter().any(|row| row.path == "data.zip"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_all_file_types = Some(true);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("data", 10);
    assert!(rows.iter().any(|row| row.path == "data.zip"));

    let mut config = session
        .vault_settings()
        .and_then(|settings| settings.switcher.clone())
        .expect("switcher config");
    config.show_existing_only = Some(false);
    session.update_switcher_config(config).unwrap();
    let rows = session.quick_switch_items("missing", 10);
    assert!(rows.iter().any(|row| row.kind == SwitcherKind::Unresolved));
}

#[test]
fn quick_switch_shows_common_attachments_without_switcher_file() {
    use super::test_support::{add_attachment, session_with};

    let (_, mut session) = session_with(&[("alpha.md", "alpha\n")], VaultSettings::default());
    add_attachment(&mut session, "Board.canvas");
    add_attachment(&mut session, "data.zip");
    let rows = session.quick_switch_items("board", 10);
    assert!(rows.iter().any(|row| row.path == "Board.canvas"));
    let rows = session.quick_switch_items("data", 10);
    assert!(!rows.iter().any(|row| row.path == "data.zip"));
}

#[test]
fn graph_tab_is_not_an_active_note_and_closes_cleanly() {
    use super::test_support::session_with;
    use painit_core::Tab;
    use painit_core::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE};

    let (_, mut session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    assert_eq!(session.active_note(), Some(&alpha));

    let graph = NoteId::new(GRAPH_VIEW_NOTE_ID).unwrap();
    let graph_tab = session
        .workspace_mut()
        .open_note(graph.clone(), GRAPH_VIEW_TITLE)
        .unwrap();
    assert_eq!(
        session.workspace().focused_tab().map(Tab::note),
        Some(&graph)
    );
    assert_eq!(session.active_note(), None);

    let reopened = session.open_note(alpha.clone()).unwrap();
    assert_eq!(
        reopened,
        session.workspace().find_tab_by_note(&alpha).unwrap()
    );
    assert_eq!(session.active_note(), Some(&alpha));

    session.close_tab(graph_tab).unwrap();
    assert_eq!(session.workspace().find_tabs_by_note(&graph), Vec::new());
}

#[test]
fn git_session_methods_validate_inputs_and_use_the_backend() {
    use super::test_support::session_with;

    let (backend, session) = session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let git = session.git().unwrap();
    assert_eq!(git.status().unwrap(), None);
    let path = session.git_note_path(&alpha).unwrap();
    assert_eq!(git.history(&path).unwrap().len(), 0);
    assert!(matches!(
        git.commit("   "),
        Err(SessionError::InvalidRequest(_))
    ));
    assert!(matches!(git.init(), Err(SessionError::Backend(_))));
    assert!(matches!(
        session.git_note_path(&NoteId::new("missing.md").unwrap()),
        Err(SessionError::NoteNotFound(_))
    ));

    let empty = Session::new(backend);
    assert!(matches!(empty.git(), Err(SessionError::NoVault)));
}

#[test]
fn full_text_search_indexes_canvas_text_cards_and_frontmatter_properties() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert(
        "Status.md",
        "---\nstatus: Done\npriority: 5\n---\nbody needle\n",
        10,
    );
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"needle first"},{"id":"b","type":"text","x":0,"y":100,"width":120,"height":40,"text":"needle two"}]}"#,
    );
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let snapshot = super::load_vault(backend_dyn.as_ref(), PathBuf::from("/memory-vault")).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let ids = |query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids("[status:done]"), vec!["Status.md".to_owned()]);
    assert_eq!(ids("[priority:>3]"), vec!["Status.md".to_owned()]);
    assert_eq!(ids("[priority:>9]"), Vec::<String>::new());
    let needle = ids("needle");
    assert!(needle.contains(&"Status.md".to_owned()));
    assert!(needle.contains(&"Board.canvas".to_owned()));
    assert_eq!(ids("\"needle two\""), vec!["Board.canvas".to_owned()]);
    assert_eq!(ids("first needle two"), Vec::<String>::new());
    assert_eq!(ids("file:board two"), vec!["Board.canvas".to_owned()]);
    let hits = session.search_full_text(&painit_core::FullTextQuery::new("tag:#project"));
    assert_eq!(hits, Vec::new());
}

#[test]
fn full_text_search_refreshes_when_canvas_text_changes_on_disk() {
    let backend = Arc::new(MemoryVaultBackend::default());
    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"arterial route"}]}"#,
    );
    let backend_dyn: Arc<dyn UiBackend> = backend.clone();
    let snapshot = super::load_vault(backend_dyn.as_ref(), PathBuf::from("/memory-vault")).unwrap();
    let mut session = Session::new(Arc::clone(&backend_dyn));
    session.apply_snapshot(snapshot).unwrap();

    let ids = |query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids("arterial"), vec!["Board.canvas".to_owned()]);

    backend.insert_attachment(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"venous route"}]}"#,
    );

    assert_eq!(ids("venous"), vec!["Board.canvas".to_owned()]);
    assert!(ids("arterial").is_empty());
}

#[test]
fn invalidating_a_canvas_refreshes_its_search_cards() {
    use super::test_support::{add_attachment, session_with};

    let (backend, mut session) = session_with(&[], VaultSettings::default());
    backend.seed_attachment(
        "Board.canvas",
        br#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"arterial route"}]}"#,
    );
    add_attachment(&mut session, "Board.canvas");
    let ids = |session: &Session, query: &str| -> Vec<String> {
        session
            .search_full_text(&painit_core::FullTextQuery::new(query))
            .into_iter()
            .map(|hit| hit.id.as_str().to_owned())
            .collect()
    };
    assert_eq!(ids(&session, "arterial"), vec!["Board.canvas".to_owned()]);

    backend.set_attachment_text(
        "Board.canvas",
        r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":120,"height":40,"text":"venous route"}]}"#,
    );

    // This backend reports no file times, so only the explicit hook can tell
    // the search cache the canvas moved.
    session.invalidate_canvas_search(&NoteId::new("Board.canvas").expect("canvas id"));

    assert_eq!(ids(&session, "venous"), vec!["Board.canvas".to_owned()]);
    assert!(ids(&session, "arterial").is_empty());
}

#[test]
fn replace_note_span_rewrites_only_the_expected_bytes() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("Alpha.md", "The Plan is here.\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("Alpha.md").expect("note id");
    let range = 4..8;
    assert!(matches!(
        session.replace_note_span(&alpha, range.clone(), "plan", "[[Plan]]"),
        Err(SessionError::InvalidRequest(_))
    ));
    session
        .replace_note_span(&alpha, range, "Plan", "[[Plan]]")
        .expect("replace mention");
    assert_eq!(
        backend.note("Alpha.md").as_deref(),
        Some("The [[Plan]] is here.\n")
    );
}

#[test]
fn all_properties_loads_unhydrated_bodies_before_aggregating() {
    use super::test_support::session_with;

    let (_backend, mut session) = session_with(
        &[("Alpha.md", "---\nstatus: done\n---\nbody\n")],
        VaultSettings::default(),
    );
    let entries = session.all_properties();
    assert_eq!(entries.len(), 1);
    let entry = entries.first().expect("one property entry");
    assert_eq!(entry.key, "status");
    assert_eq!(entry.count, 1);
    assert_eq!(entry.kind, "text");
}

#[test]
fn opening_a_vault_tells_the_watcher_which_notes_exist() {
    use super::test_support::session_with;

    let (backend, _session) = session_with(
        &[("Projects/plan.md", "# Plan\n"), ("inbox.md", "# Inbox\n")],
        VaultSettings::default(),
    );
    let seeded: Vec<String> = backend
        .reseeded
        .lock()
        .unwrap()
        .iter()
        .map(|path| path.as_str().to_owned())
        .collect();
    assert_eq!(seeded, ["Projects/plan.md", "inbox.md"]);
}

#[test]
fn an_own_save_is_not_reported_as_an_external_reload() {
    use super::SaveMode;
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    let alpha = NoteId::new("alpha.md").unwrap();
    let path = NotePath::parse("alpha.md").unwrap();
    session.open_note(alpha.clone()).unwrap();
    session.set_note_content(&alpha, "# Alpha\n\nEdited\n".to_owned());
    session.save_note(&alpha, SaveMode::CheckConflict).unwrap();
    let echo = vec![VaultChange::Modified { path: path.clone() }];

    assert!(session.apply_external_changes(echo.clone()).is_empty());

    session.set_note_content(&alpha, "# Alpha\n\nEdited more\n".to_owned());
    assert!(session.apply_external_changes(echo.clone()).is_empty());
    assert_eq!(
        session.note_content(&alpha),
        Some("# Alpha\n\nEdited more\n")
    );

    session.save_note(&alpha, SaveMode::CheckConflict).unwrap();
    backend.set_note("alpha.md", "# External\n");
    let update = session.apply_external_changes(echo);
    assert_eq!(update.reloaded, std::slice::from_ref(&alpha));
    assert_eq!(session.note_content(&alpha), Some("# External\n"));
}

#[test]
fn a_resync_does_not_reload_unchanged_drafts() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("alpha.md", "# Alpha\n"), ("beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    session.open_note(alpha).unwrap();
    session.open_note(beta.clone()).unwrap();
    backend.set_note("beta.md", "# Changed\n");

    let snapshot = super::load_vault(backend.as_ref(), PathBuf::from("/mock-vault")).unwrap();
    let update = session.apply_resync_snapshot(snapshot).unwrap();
    assert_eq!(update.reloaded, std::slice::from_ref(&beta));
    assert_eq!(session.note_content(&beta), Some("# Changed\n"));
}

#[test]
fn renamed_notes_move_without_opening_tabs() {
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) = session_with(
        &[
            ("Projects/one.md", "# One\n"),
            ("Projects/two.md", "# Two\n"),
        ],
        VaultSettings::default(),
    );
    let one = NoteId::new("Projects/one.md").unwrap();
    session.open_note(one).unwrap();
    let mut changes = Vec::new();
    for name in ["one.md", "two.md"] {
        let from = NotePath::parse(&format!("Projects/{name}")).unwrap();
        let to = NotePath::parse(&format!("Archive/{name}")).unwrap();
        backend
            .rename_note(Path::new("/mock-vault"), &from, &to)
            .unwrap();
        changes.push(VaultChange::Renamed { from, to });
    }

    let _update = session.apply_external_changes(changes.clone());
    let indexed: Vec<&str> = session
        .index()
        .unwrap()
        .notes()
        .map(|note| note.path().as_str())
        .collect();
    assert_eq!(indexed, ["Archive/one.md", "Archive/two.md"]);
    assert_eq!(session.workspace().tab_count(), 1);
    assert_eq!(
        session.active_note(),
        Some(&NoteId::new("Archive/one.md").unwrap())
    );

    // The same events again are what the watcher reports for a rename this
    // session made itself.
    let echoed = session.apply_external_changes(vec![changes.remove(0)]);
    assert!(echoed.is_empty());
    assert_eq!(session.workspace().tab_count(), 1);
}

#[test]
fn renaming_a_dirty_note_with_identical_content_moves_the_draft_without_a_conflict() {
    use super::test_support::session_with;
    use painit_core::VaultChange;

    let (backend, mut session) = session_with(&[("a.md", "# A\n")], VaultSettings::default());
    let old = NoteId::new("a.md").unwrap();
    let new = NoteId::new("sub/a.md").unwrap();
    session.open_note(old.clone()).unwrap();
    session.set_note_content(&old, "# A\n\nUnsaved\n".to_owned());
    let from = NotePath::parse("a.md").unwrap();
    let to = NotePath::parse("sub/a.md").unwrap();
    backend
        .rename_note(Path::new("/mock-vault"), &from, &to)
        .unwrap();

    let update = session.apply_external_changes(vec![VaultChange::Renamed { from, to }]);

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&new), Some("# A\n\nUnsaved\n"));
    assert!(session.is_dirty(&new));
    assert_eq!(session.active_note(), Some(&new));
}

#[test]
fn renaming_a_note_updates_the_draft_that_links_to_itself() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("Old.md", "# Setup\n\nSee [[Old#Setup]].\n")],
        VaultSettings::default(),
    );
    let old = NoteId::new("Old.md").unwrap();
    session.open_note(old.clone()).unwrap();
    let new = session
        .rename_note(&old, NotePath::parse("New.md").unwrap())
        .unwrap();
    let on_disk = backend.note("New.md").unwrap();
    assert!(on_disk.contains("[[New#Setup]]"), "{on_disk}");
    assert_eq!(session.note_content(&new), Some(on_disk.as_str()));
    assert!(!session.is_dirty(&new));
}
