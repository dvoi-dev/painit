use super::*;

#[test]
fn delete_folder_removes_notes_attachments_and_tabs_and_blocks_dirty_notes() {
    let backend = Arc::new(MockBackend::default());
    let mut session = Session::new(backend.clone());

    let mut index = VaultIndex::new();
    let alpha = insert_note(&mut index, "projects/alpha.md", "# Alpha\n");
    let beta = insert_note(&mut index, "projects/sub/beta.md", "# Beta\n");
    let other = insert_note(&mut index, "other.md", "# Other\n");
    assert!(index.insert_attachment("projects/diagram.png"));
    assert!(index.insert_attachment("assets/logo.png"));

    let vault = Vault::new(
        VaultId::new("vault:test").unwrap(),
        PathBuf::from("/mock-vault"),
    )
    .unwrap();
    session
        .apply_snapshot(VaultSnapshot {
            vault,
            index,
            plugins: PluginCatalog::default(),
            obsidian_plugins: Vec::new(),
            settings: VaultSettings::default(),
            keychain: painit_core::Keychain::default(),
            keychain_error: None,
            diagnostics: Vec::new(),
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
        })
        .unwrap();

    session.open_note(alpha.clone()).unwrap();
    session.open_note(beta.clone()).unwrap();
    session.open_note(other.clone()).unwrap();

    assert!(session.set_note_content(&alpha, "unsaved edit".to_owned()));
    let dirty_result = session.delete_folder("projects");
    assert!(matches!(dirty_result, Err(SessionError::DirtyDelete(ref id)) if id == &alpha));
    assert_eq!(backend.deleted_folders.lock().unwrap().len(), 0);
    assert!(session.index().unwrap().contains(&alpha));

    session.discard_draft(&alpha);
    assert!(matches!(
        session.delete_folder("/"),
        Err(SessionError::Backend(_))
    ));

    let removed = session.delete_folder("/projects/").unwrap();
    assert_eq!(removed, 2);
    assert_eq!(
        *backend.deleted_folders.lock().unwrap(),
        vec!["projects".to_owned()]
    );
    let current_index = session.index().unwrap();
    assert!(!current_index.contains(&alpha));
    assert!(!current_index.contains(&beta));
    assert!(current_index.contains(&other));
    assert!(!current_index.contains_attachment("projects/diagram.png"));
    assert!(current_index.contains_attachment("assets/logo.png"));
    assert_eq!(session.workspace().find_tabs_by_note(&alpha), []);
    assert_eq!(session.workspace().find_tabs_by_note(&beta), []);
    assert_eq!(session.workspace().find_tabs_by_note(&other).len(), 1);
    assert_eq!(session.status(), "Deleted folder projects");
}

#[test]
fn conflict_copy_skips_an_unindexed_file_on_disk() {
    let (backend, mut session, alpha, _beta, _other) = setup_folder_session();
    assert!(session.set_note_content(&alpha, "local draft".to_owned()));

    // The first candidate exists on disk but not in the index. The next
    // candidate must be used instead of overwriting it.
    backend.report_existing_metadata(1);
    let copy = session.save_conflict_copy(&alpha).expect("conflict copy");
    let path = session
        .index()
        .and_then(|index| index.note(&copy))
        .map(|note| note.path().as_str().to_owned())
        .expect("copy should be indexed");
    assert!(path.contains(".conflict-"), "{path}");
    assert!(path.ends_with("-1.md"), "{path}");
}

#[test]
fn a_snapshot_carries_obsidian_plugin_manifests_into_the_session() {
    let backend = Arc::new(MockBackend::default());
    let mut session = Session::new(backend);
    let manifest = ObsidianPluginManifest {
        folder: "dataview".to_owned(),
        id: "dataview".to_owned(),
        name: "Dataview".to_owned(),
        version: "0.5.67".to_owned(),
        min_app_version: Some("0.13.11".to_owned()),
        description: Some("Complex data views".to_owned()),
        author: Some("Michael Brenan".to_owned()),
        author_url: None,
        is_desktop_only: true,
    };
    let vault = Vault::new(
        VaultId::new("vault:test").unwrap(),
        PathBuf::from("/mock-vault"),
    )
    .unwrap();
    session
        .apply_snapshot(VaultSnapshot {
            vault,
            index: VaultIndex::new(),
            plugins: PluginCatalog::default(),
            obsidian_plugins: vec![manifest.clone()],
            settings: VaultSettings::default(),
            keychain: painit_core::Keychain::default(),
            keychain_error: None,
            diagnostics: Vec::new(),
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
        })
        .unwrap();
    assert_eq!(session.obsidian_plugins(), std::slice::from_ref(&manifest));
}

#[test]
fn rename_folder_rejects_dirty_and_invalid_targets() {
    let (backend, mut session, alpha, _beta, _other) = setup_folder_session();

    assert!(session.set_note_content(&alpha, "unsaved edit".to_owned()));
    assert!(matches!(
        session.rename_folder("projects", "archive"),
        Err(SessionError::DirtyRename(ref id)) if id == &alpha
    ));
    assert_eq!(backend.renamed_folders.lock().unwrap().len(), 0);

    session.discard_draft(&alpha);
    assert!(matches!(
        session.rename_folder("projects", "projects/sub"),
        Err(SessionError::Backend(_))
    ));
    assert!(matches!(
        session.rename_folder("projects", "projects"),
        Err(SessionError::Backend(_))
    ));
    for bad in ["archive?", "bad:name", "trailing ", "back\\slash"] {
        assert!(
            matches!(
                session.rename_folder("projects", bad),
                Err(SessionError::Vault(_))
            ),
            "{bad:?} must be rejected"
        );
    }
    assert_eq!(backend.renamed_folders.lock().unwrap().len(), 0);
}

#[test]
fn create_folder_rejects_obsidian_forbidden_names() {
    let (backend, mut session, _alpha, _beta, _other) = setup_folder_session();
    for bad in ["bad?", "bad:name", "bad\\name", "trailing.", "CON"] {
        assert!(
            matches!(session.create_folder(bad), Err(SessionError::Vault(_))),
            "{bad:?} must be rejected"
        );
    }
    assert_eq!(backend.created_folders.lock().unwrap().len(), 0);
    session.create_folder("Untitled 1").expect("valid folder");
    assert_eq!(
        *backend.created_folders.lock().unwrap(),
        vec!["Untitled 1".to_owned()]
    );
}

#[test]
fn rename_folder_updates_notes_tabs_and_attachments() {
    let (backend, mut session, alpha, beta, other) = setup_folder_session();

    let moved = session.rename_folder("/projects/", "/archive/").unwrap();
    assert_eq!(moved, 2);
    assert_eq!(
        *backend.renamed_folders.lock().unwrap(),
        vec![("projects".to_owned(), "archive".to_owned())]
    );

    let moved_alpha = NoteId::from_path(&NotePath::parse("archive/alpha.md").unwrap());
    let moved_beta = NoteId::from_path(&NotePath::parse("archive/sub/beta.md").unwrap());
    let current_index = session.index().unwrap();
    assert!(!current_index.contains(&alpha));
    assert!(!current_index.contains(&beta));
    assert!(current_index.contains(&moved_alpha));
    assert!(current_index.contains(&moved_beta));
    assert!(current_index.contains(&other));
    assert!(!current_index.contains_attachment("projects/diagram.png"));
    assert!(current_index.contains_attachment("archive/diagram.png"));
    assert!(current_index.contains_attachment("assets/logo.png"));
    assert_eq!(session.workspace().find_tabs_by_note(&alpha), []);
    assert_eq!(session.workspace().find_tabs_by_note(&beta), []);
    assert_eq!(session.workspace().find_tabs_by_note(&moved_alpha).len(), 1);
    assert_eq!(session.workspace().find_tabs_by_note(&moved_beta).len(), 1);
    assert_eq!(session.workspace().find_tabs_by_note(&other).len(), 1);
    assert_eq!(session.status(), "Renamed folder projects to archive");
}
