use super::*;

#[test]
fn a_rename_onto_a_dirty_note_keeps_its_draft_and_raises_a_conflict() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("b.md")).unwrap();
    session.set_note_content(&id("b.md"), "typed in b\n".to_owned());

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("b.md")), Some("typed in b\n"));
    assert_eq!(update.conflicts.len(), 1);
    assert_eq!(update.conflicts[0].note, id("b.md"));
    assert!(matches!(
        session.save_note(&id("b.md"), super::SaveMode::CheckConflict),
        Ok(super::SaveOutcome::Conflict { .. })
    ));
    assert_eq!(backend.note("b.md").as_deref(), Some("from a\n"));
    assert_eq!(backend.recovery_texts("b.md"), ["from a\n"]);
}

#[test]
fn a_rename_of_an_open_clean_note_onto_a_dirty_one_keeps_the_draft() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("a.md")).unwrap();
    session.open_note(id("b.md")).unwrap();
    session.set_note_content(&id("b.md"), "typed in b\n".to_owned());

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("b.md")), Some("typed in b\n"));
    assert_eq!(update.conflicts.len(), 1);
    assert!(
        session
            .workspace()
            .find_tabs_by_note(&id("a.md"))
            .is_empty()
    );
    assert!(session.is_dirty(&id("b.md")));
}

#[test]
fn a_rename_of_a_dirty_note_onto_a_dirty_one_keeps_both_drafts() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    for note in ["a.md", "b.md"] {
        session.open_note(id(note)).unwrap();
        session.set_note_content(&id(note), format!("typed in {note}\n"));
    }

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert_eq!(session.note_content(&id("a.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("b.md")), Some("typed in b.md\n"));
    let kinds: Vec<_> = update
        .conflicts
        .iter()
        .map(|conflict| (conflict.note.clone(), conflict.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (id("a.md"), super::ConflictKind::Deleted),
            (id("b.md"), super::ConflictKind::Modified),
        ]
    );
}

#[test]
fn a_rename_onto_a_clean_open_note_reloads_it_and_keeps_its_old_text() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    session.open_note(id("b.md")).unwrap();

    let update = rename_outside(&backend, &mut session, &[("a.md", "b.md")]);

    assert!(update.conflicts.is_empty());
    assert_eq!(session.note_content(&id("b.md")), Some("from a\n"));
    assert_eq!(backend.recovery_texts("b.md"), ["from b\n"]);
}

#[test]
fn chained_renames_move_an_unsaved_draft_to_the_last_name() {
    let (backend, mut session) =
        super::test_support::session_with(&[("z.md", "body\n")], VaultSettings::default());
    session.open_note(id("z.md")).unwrap();
    session.set_note_content(&id("z.md"), "typed\n".to_owned());

    let update = rename_outside(
        &backend,
        &mut session,
        &[("z.md", "y.md"), ("y.md", "x.md")],
    );

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("x.md")), Some("typed\n"));
    assert_eq!(session.active_note(), Some(&id("x.md")));
    let indexed: Vec<_> = session.index().unwrap().notes().map(|n| n.id()).collect();
    assert_eq!(indexed, [&id("x.md")]);
    assert_eq!(
        update.renamed,
        [(id("z.md"), id("y.md")), (id("y.md"), id("x.md"))]
    );
}

#[test]
fn renames_in_event_order_and_rotations_keep_each_draft_with_its_file() {
    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "from a\n"), ("b.md", "from b\n")],
        VaultSettings::default(),
    );
    for note in ["a.md", "b.md"] {
        session.open_note(id(note)).unwrap();
        session.set_note_content(&id(note), format!("typed in {note}\n"));
    }

    let update = rename_outside(
        &backend,
        &mut session,
        &[("a.md", "t.md"), ("b.md", "a.md"), ("t.md", "b.md")],
    );

    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("b.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("a.md")), Some("typed in b.md\n"));

    let update = rename_outside(
        &backend,
        &mut session,
        &[("b.md", "c.md"), ("a.md", "b.md")],
    );
    assert!(update.conflicts.is_empty(), "{:?}", update.conflicts);
    assert_eq!(session.note_content(&id("c.md")), Some("typed in a.md\n"));
    assert_eq!(session.note_content(&id("b.md")), Some("typed in b.md\n"));
}

#[test]
fn a_rename_whose_target_is_gone_still_moves_the_draft_and_tab() {
    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "body\n")], VaultSettings::default());
    session.open_note(id("a.md")).unwrap();
    session.set_note_content(&id("a.md"), "typed\n".to_owned());
    backend
        .remove_note(Path::new("/mock-vault"), &NotePath::parse("a.md").unwrap())
        .unwrap();

    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: NotePath::parse("a.md").unwrap(),
        to: NotePath::parse("b.md").unwrap(),
    }]);

    assert!(!update.diagnostics.is_empty());
    assert_eq!(session.note_content(&id("b.md")), Some("typed\n"));
    assert_eq!(session.active_note(), Some(&id("b.md")));
    assert!(session.index().unwrap().contains(&id("b.md")));
}

#[test]
fn a_replacement_holds_saves_and_keeps_text_typed_while_it_ran() {
    use std::sync::atomic::AtomicUsize;

    let (backend, mut session) = super::test_support::session_with(
        &[("a.md", "word\n"), ("b.md", "word\n"), ("c.md", "word\n")],
        VaultSettings::default(),
    );
    session.open_note(id("a.md")).unwrap();
    backend
        .failing_writes
        .lock()
        .unwrap()
        .insert("c.md".to_owned());
    let job = session
        .replace_job("word", "term", painit_core::CaseSensitivity::Sensitive)
        .unwrap();
    session.begin_edit(&job);

    session.set_note_content(&id("a.md"), "word typed\n".to_owned());
    assert!(
        session
            .save_note(&id("a.md"), super::SaveMode::Force)
            .is_err()
    );
    let outcomes = job.run(&AtomicUsize::new(0));
    let echo = session.apply_external_changes(vec![painit_core::VaultChange::Modified {
        path: NotePath::parse("a.md").unwrap(),
    }]);
    assert!(echo.conflicts.is_empty());
    let report = session.finish_edit(outcomes);

    assert_eq!(report.files_changed, 2);
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(session.note_content(&id("a.md")), Some("word typed\n"));
    assert_eq!(backend.note("a.md").as_deref(), Some("term\n"));
    assert_eq!(backend.note("c.md").as_deref(), Some("word\n"));
    assert!(matches!(
        session.save_note(&id("a.md"), super::SaveMode::CheckConflict),
        Ok(super::SaveOutcome::Conflict { .. })
    ));
}

#[test]
fn hidden_external_changes_do_not_enter_the_index() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    backend.set_note(".hidden.md", "hidden\n");
    backend.set_note(".obsidian/plugins/foo/README.md", "readme\n");
    let hidden = NotePath::parse(".hidden.md").unwrap();
    let vendor = NotePath::parse(".obsidian/plugins/foo/README.md").unwrap();

    let update = session.apply_external_changes(vec![
        painit_core::VaultChange::Created {
            path: hidden.clone(),
        },
        painit_core::VaultChange::Modified {
            path: vendor.clone(),
        },
    ]);
    assert!(update.is_empty(), "{update:?}");
    let index = session.index().expect("index");
    assert!(!index.contains(&NoteId::from_path(&hidden)));
    assert!(!index.contains(&NoteId::from_path(&vendor)));

    let visible = NotePath::parse("visible.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: visible.clone(),
        to: hidden.clone(),
    }]);
    assert!(update.reloaded.is_empty(), "{update:?}");
    assert_eq!(update.removed, vec![NoteId::from_path(&visible)]);
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&visible))
    );

    let restored = NotePath::parse("restored.md").unwrap();
    backend.set_note("restored.md", "restored\n");
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: hidden.clone(),
        to: restored.clone(),
    }]);
    assert!(
        update.reloaded.contains(&NoteId::from_path(&restored)),
        "{update:?}"
    );
    assert!(
        session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&restored))
    );
    assert_eq!(
        session
            .index()
            .expect("index")
            .content(&NoteId::from_path(&restored)),
        Some("restored\n")
    );
}

#[test]
fn hidden_local_writes_and_folder_moves_are_refused() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    let hidden_file = NotePath::parse(".hidden/note.md").unwrap();
    let hidden_name = NotePath::parse(".draft.md").unwrap();

    for target in [hidden_file.clone(), hidden_name.clone()] {
        assert!(matches!(
            session.create_note(target.clone()),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
        assert!(matches!(
            session.duplicate_note(
                &NoteId::from_path(&NotePath::parse("visible.md").unwrap()),
                target.clone()
            ),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
        assert!(matches!(
            session.rename_note(
                &NoteId::from_path(&NotePath::parse("visible.md").unwrap()),
                target.clone()
            ),
            Err(SessionError::Vault(
                painit_core::VaultError::InvalidNotePath { .. }
            ))
        ));
    }
    assert!(matches!(
        session.create_folder(".archive"),
        Err(SessionError::Vault(
            painit_core::VaultError::InvalidFileName { .. }
        ))
    ));
    assert!(matches!(
        session.rename_folder("visible-dir", ".archive"),
        Err(SessionError::Vault(
            painit_core::VaultError::InvalidFileName { .. }
        ))
    ));

    assert!(backend.note(".hidden/note.md").is_none());
    assert!(backend.note(".draft.md").is_none());
    assert_eq!(backend.note("visible.md").as_deref(), Some("visible\n"));
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&hidden_file))
    );
    assert!(
        !session
            .index()
            .expect("index")
            .contains(&NoteId::from_path(&hidden_name))
    );
}

#[test]
fn hidden_removed_events_are_skipped_without_touching_session() {
    let (_backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    let hidden = NotePath::parse(".hidden.md").unwrap();
    let before = session.status().to_owned();
    let update =
        session.apply_external_changes(vec![painit_core::VaultChange::Removed { path: hidden }]);
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);
}

#[test]
fn removing_an_untracked_note_does_not_report_it_removed() {
    let (_backend, mut session) =
        super::test_support::session_with(&[("tracked.md", "tracked\n")], VaultSettings::default());
    let untracked = NotePath::parse("never-indexed.md").unwrap();
    let before = session.status().to_owned();

    let update = session.apply_external_changes(vec![painit_core::VaultChange::Removed {
        path: untracked.clone(),
    }]);
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);

    let hidden_target = NotePath::parse(".hidden/moved.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Renamed {
        from: untracked,
        to: hidden_target,
    }]);
    assert!(update.removed.is_empty(), "{update:?}");
    assert!(update.is_empty(), "{update:?}");
    assert_eq!(session.status(), before);

    let tracked = NotePath::parse("tracked.md").unwrap();
    let update = session.apply_external_changes(vec![painit_core::VaultChange::Removed {
        path: tracked.clone(),
    }]);
    assert_eq!(update.removed, vec![NoteId::from_path(&tracked)]);
}

#[test]
fn hidden_to_visible_chain_reads_final_target_once_without_diagnostics() {
    let (backend, mut session) =
        super::test_support::session_with(&[("visible.md", "visible\n")], VaultSettings::default());
    backend.set_note("c.md", "final\n");
    let hidden_a = NotePath::parse(".hidden/a.md").unwrap();
    let b = NotePath::parse("b.md").unwrap();
    let c = NotePath::parse("c.md").unwrap();

    let update = session.apply_external_changes(vec![
        painit_core::VaultChange::Renamed {
            from: hidden_a,
            to: b.clone(),
        },
        painit_core::VaultChange::Renamed {
            from: b,
            to: c.clone(),
        },
    ]);

    assert!(update.diagnostics.is_empty(), "{update:?}");
    let index = session.index().expect("index");
    assert!(index.contains(&NoteId::from_path(&c)));
    assert_eq!(index.content(&NoteId::from_path(&c)), Some("final\n"));
}

#[test]
fn renaming_a_note_rewrites_canvas_file_and_text_cards() {
    let (backend, mut session) =
        super::test_support::session_with(&[("Plan.md", "# Plan\n")], VaultSettings::default());
    let canvas = r#"{"nodes":[{"id":"f","type":"file","file":"Plan.md","x":0,"y":0,"width":100,"height":100},{"id":"t","type":"text","text":"See [[Plan]]","x":0,"y":0,"width":100,"height":100}],"edges":[]}"#;
    backend.set_attachment_text("Board.canvas", canvas);
    super::test_support::add_attachment(&mut session, "Board.canvas");

    session
        .rename_note(&id("Plan.md"), NotePath::parse("Renamed.md").unwrap())
        .unwrap();

    let text = String::from_utf8(backend.attachment("Board.canvas").unwrap()).unwrap();
    let canvas = painit_core::Canvas::from_json(&text).unwrap();
    assert_eq!(
        canvas.nodes[0].file.as_deref(),
        Some("Renamed.md"),
        "{text}"
    );
    assert!(
        canvas.nodes[1]
            .text
            .as_deref()
            .is_some_and(|text| text.contains("[[Renamed]]")),
        "{text}"
    );
}
