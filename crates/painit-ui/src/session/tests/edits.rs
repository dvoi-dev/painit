use super::*;

#[test]
fn vault_theme_and_snippets_resolve_into_the_active_theme() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};
    use painit_core::AppearanceConfig;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.seed_vault_theme(
        "nord",
        "Nord",
        ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }",
    );
    backend.seed_css_snippet("wide-tables", ".theme-dark { --color-base-100: #eceff4; }");
    session.refresh_vault_themes();
    assert_eq!(session.vault_themes().len(), 1);
    let nord = session
        .vault_themes()
        .first()
        .expect("installed vault theme");
    assert_eq!(nord.id, "nord");
    assert_eq!(nord.name, "Nord");
    assert_eq!(session.css_snippets(), ["wide-tables".to_owned()]);

    let mut appearance = AppearanceConfig {
        css_theme: Some("nord".to_owned()),
        enabled_css_snippets: Some(vec!["wide-tables".to_owned()]),
        ..AppearanceConfig::default()
    };
    session.update_appearance(appearance.clone()).unwrap();
    assert_eq!(session.theme().name, "nord");
    assert_eq!(session.theme().sheets.len(), 2);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#2E3440").unwrap());
    assert_eq!(theme.accent, parse_color("#88C0D0").unwrap());
    assert_eq!(theme.foreground, parse_color("#ECEFF4").unwrap());

    appearance.css_theme = Some(String::new());
    appearance.enabled_css_snippets = None;
    session.update_appearance(appearance).unwrap();
    assert_eq!(session.theme().sheets.len(), 0);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#141414").unwrap());
}

#[test]
fn plugin_css_sheets_apply_without_a_selected_theme() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.set_plugin_css(vec![".theme-dark { --color-base-00: #2e3440; }".to_owned()]);
    session.refresh_theme();
    assert_eq!(session.theme().name, "Plugin styles");
    assert_eq!(session.theme().sheets.len(), 1);
    let theme = Theme::from_definition(session.theme());
    assert_eq!(theme.background, parse_color("#2E3440").unwrap());
}

#[test]
fn accent_color_overrides_active_theme_and_resets_cleanly() {
    use super::test_support::session_with;
    use crate::theme::{Theme, parse_color};
    use painit_core::AppearanceConfig;

    let (backend, mut session) =
        session_with(&[("alpha.md", "# Alpha\n")], VaultSettings::default());
    backend.seed_vault_theme(
        "nord",
        "Nord",
        ".theme-dark { --color-base-00: #2e3440; --interactive-accent: #88c0d0; }",
    );
    session.refresh_vault_themes();

    let mut appearance = AppearanceConfig {
        accent_color: Some("#3b82f6".to_owned()),
        ..AppearanceConfig::default()
    };
    session.update_appearance(appearance.clone()).unwrap();
    let default_with_accent = Theme::from_definition(session.theme());
    assert_eq!(
        default_with_accent.background,
        parse_color("#141414").unwrap()
    );
    assert_eq!(default_with_accent.accent, parse_color("#3B82F6").unwrap());
    assert_eq!(
        default_with_accent.on_primary,
        parse_color("#111111").unwrap()
    );

    appearance.css_theme = Some("nord".to_owned());
    session.update_appearance(appearance.clone()).unwrap();
    let nord_with_accent = Theme::from_definition(session.theme());
    assert_eq!(nord_with_accent.background, parse_color("#2E3440").unwrap());
    assert_eq!(nord_with_accent.accent, parse_color("#3B82F6").unwrap());

    appearance.accent_color = Some(String::new());
    session.update_appearance(appearance).unwrap();
    let nord_default = Theme::from_definition(session.theme());
    assert_eq!(nord_default.accent, parse_color("#88C0D0").unwrap());
}

#[test]
fn renames_update_markdown_links_and_links_through_a_folder() {
    let (memory, mut session) = super::test_support::session_with(
        &[
            ("Old/Note.md", "[[Old/Peer]]\n"),
            ("Old/Peer.md", "# Peer\n"),
            ("src.md", "[n](Old/Note.md) [[Old/Peer|p]] [[Peer]]\n"),
        ],
        VaultSettings::default(),
    );
    session.rename_folder("Old", "New").expect("folder rename");
    assert_eq!(
        memory.note("src.md").as_deref(),
        Some("[n](New/Note.md) [[New/Peer|p]] [[Peer]]\n")
    );
    assert_eq!(
        memory.note("New/Note.md").as_deref(),
        Some("[[New/Peer]]\n")
    );

    let note = NoteId::new("New/Note.md").unwrap();
    session
        .rename_note(&note, NotePath::parse("New/Other.md").unwrap())
        .expect("note rename");
    assert_eq!(
        memory.note("src.md").as_deref(),
        Some("[n](New/Other.md) [[New/Peer|p]] [[Peer]]\n")
    );
    let source = NoteId::new("src.md").unwrap();
    assert_eq!(
        session.index().and_then(|index| index.content(&source)),
        memory.note("src.md").as_deref()
    );
}

/// The rename would overwrite text the user has not saved.
#[test]
fn a_folder_rename_stops_at_an_unsaved_note_that_links_into_it() {
    let (memory, mut session) = super::test_support::session_with(
        &[("Old/Note.md", ""), ("src.md", "[[Old/Note]]\n")],
        VaultSettings::default(),
    );
    let source = NoteId::new("src.md").unwrap();
    session.open_note(source.clone()).unwrap();
    assert!(session.set_note_content(&source, "[[Old/Note]] draft".to_owned()));
    assert!(matches!(
        session.rename_folder("Old", "New"),
        Err(SessionError::DirtyRename(ref note)) if *note == source
    ));
    assert_eq!(memory.renamed_folders(), []);
}

#[test]
fn saving_an_edit_keeps_line_endings_and_the_byte_order_mark() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[("a.md", "\u{feff}one\r\ntwo\r\n")],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    assert_eq!(session.note_content(&note), Some("one\ntwo\n"));
    assert!(!session.is_dirty(&note));

    session.set_note_content(&note, "one!\ntwo\n".to_owned());
    session
        .save_note(&note, super::SaveMode::CheckConflict)
        .unwrap();
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("\u{feff}one!\r\ntwo\r\n")
    );
    assert!(!session.is_dirty(&note));

    session.set_note_content(&note, "one\ntwo\n".to_owned());
    session
        .save_note(&note, super::SaveMode::CheckConflict)
        .unwrap();
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("\u{feff}one\r\ntwo\r\n")
    );
}

#[test]
fn extracting_from_a_windows_file_moves_the_selected_text() {
    use super::test_support::session_with;
    use painit_core::composer::{Placement, Replacement};

    let (backend, mut session) = session_with(
        &[("a.md", "one\r\ntwo\r\nthree\r\n")],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    let text = session.note_content(&note).unwrap();
    let start = text.find("three").unwrap();
    session
        .extract_from_note(
            &note,
            start..start + "three".len(),
            "three",
            &NotePath::parse("b.md").unwrap(),
            Placement::Append,
            Replacement::None,
        )
        .unwrap();
    assert_eq!(
        backend.note("b.md").as_deref().map(str::trim),
        Some("three")
    );
    let rest = backend.note("a.md").unwrap();
    assert!(rest.starts_with("one\r\ntwo\r\n"), "{rest:?}");
    assert!(!rest.contains("three"));
}

#[test]
fn history_keeps_the_text_a_save_overwrites() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    let note = NoteId::new("a.md").unwrap();
    session.open_note(note.clone()).unwrap();
    assert!(!session.save_recovery_snapshot(&note).unwrap());

    session.set_note_content(&note, "gone\n".to_owned());
    assert!(session.save_recovery_snapshot(&note).unwrap());
    assert_eq!(backend.recovery_texts("a.md"), vec!["original\n"]);
}

#[test]
fn canvas_history_uses_paths_and_clears_the_whole_vault() {
    use super::test_support::session_with;

    let (backend, session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    let snapshot = r#"{"nodes":[],"edges":[]}"#;
    assert!(
        session
            .save_file_recovery_snapshot("Board.canvas", snapshot)
            .unwrap()
    );
    assert!(
        !session
            .save_file_recovery_snapshot("Board.canvas", "")
            .unwrap()
    );
    let entries = session.recovery_snapshots_for_path("Board.canvas").unwrap();
    assert_eq!(entries.len(), 1);
    let id = entries.first().expect("one snapshot").id.clone();
    assert_eq!(
        session
            .read_recovery_snapshot_for_path("Board.canvas", &id)
            .unwrap(),
        snapshot
    );
    assert_eq!(
        session.recovery_snapshots_for_path("a.md").unwrap(),
        Vec::new()
    );
    session.clear_recovery_history().unwrap();
    assert_eq!(
        session.recovery_snapshots_for_path("Board.canvas").unwrap(),
        Vec::new()
    );
    assert_eq!(backend.recovery_texts("Board.canvas"), Vec::<String>::new());
}

#[test]
fn snapshots_wait_for_the_configured_interval() {
    use super::test_support::session_with;

    let (_backend, session) = session_with(&[("a.md", "original\n")], VaultSettings::default());
    assert!(
        session
            .save_file_recovery_snapshot("Board.canvas", r#"{"nodes":[]}"#)
            .unwrap()
    );
    assert!(
        !session
            .save_file_recovery_snapshot("Board.canvas", r#"{"nodes":[1]}"#)
            .unwrap(),
        "the newest snapshot timestamp blocks another within the interval"
    );
}

#[test]
fn replace_in_vault_keeps_history_and_respects_the_disk() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Insensitive;

    let (backend, mut session) = session_with(
        &[
            ("a.md", "needle a\r\n"),
            ("b.md", "needle b\n"),
            ("c.md", "needle c\n"),
        ],
        VaultSettings::default(),
    );
    let (a, b, c) = (
        NoteId::new("a.md").unwrap(),
        NoteId::new("b.md").unwrap(),
        NoteId::new("c.md").unwrap(),
    );
    session.open_note(b.clone()).unwrap();
    session.open_note(c.clone()).unwrap();
    // Another program changes both open notes; only `c` has unsaved edits.
    backend.set_note("b.md", "needle b, changed elsewhere\n");
    session.set_note_content(&c, "needle c, my edit\n".to_owned());
    backend.set_note("c.md", "needle c, changed elsewhere\n");

    let scope = session.count_in_vault("needle", Insensitive).unwrap();
    assert_eq!((scope.files, scope.changes), (2, 2));
    let report = session
        .replace_in_vault("needle", "pin", Insensitive)
        .unwrap();

    assert_eq!(report.changed, vec![a.clone(), b]);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(backend.note("a.md").as_deref(), Some("pin a\r\n"));
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("pin b, changed elsewhere\n")
    );
    assert_eq!(
        backend.note("c.md").as_deref(),
        Some("needle c, changed elsewhere\n")
    );
    assert_eq!(session.note_content(&c), Some("needle c, my edit\n"));
    assert_eq!(backend.recovery_texts("a.md"), vec!["needle a\r\n"]);
    assert_eq!(backend.recovery_texts("c.md"), Vec::<String>::new());
}

#[test]
fn replace_status_uses_singular_and_plural_nouns() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Sensitive;

    let (_, mut session) = session_with(&[("a.md", "one\n")], VaultSettings::default());
    session.replace_in_vault("one", "two", Sensitive).unwrap();
    assert_eq!(session.status(), "Replaced 1 occurrence in 1 note");

    let (_, mut session) = session_with(
        &[("a.md", "one\n"), ("b.md", "one\n")],
        VaultSettings::default(),
    );
    session.replace_in_vault("one", "two", Sensitive).unwrap();
    assert_eq!(session.status(), "Replaced 2 occurrences in 2 notes");
}

#[test]
fn tag_and_property_renames_share_the_vault_edit_pipeline() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[
            (
                "a.md",
                "---\ntopics: [one]\ntags: [old]\n---\n#old #old/sub\n",
            ),
            ("b.md", "---\ntopics: [two]\n---\n#old\n"),
        ],
        VaultSettings::default(),
    );
    let tag_report = session.rename_tag_in_vault("old", "new").unwrap();
    assert_eq!(tag_report.files_changed, 2);
    assert_eq!(tag_report.changes, 4);
    assert_eq!(
        backend.note("a.md").as_deref(),
        Some("---\ntopics: [one]\ntags:\n  - new\n---\n#new #new/sub\n")
    );
    assert_eq!(backend.recovery_texts("a.md").len(), 1);
    assert_eq!(session.status(), "Renamed 4 tags in 2 notes");

    let property_report = session.rename_property_in_vault("topics", "tags").unwrap();
    assert_eq!(property_report.files_changed, 2);
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("---\ntags: [two]\n---\n#new\n")
    );
    assert!(
        backend
            .note("a.md")
            .unwrap()
            .contains("tags:\n  - new\n  - one"),
        "{:?}",
        backend.note("a.md")
    );
    assert_eq!(session.status(), "Renamed 2 properties in 2 notes");
}

#[test]
fn regex_replace_in_vault_expands_captures_and_rejects_bad_patterns() {
    use super::test_support::session_with;
    use painit_core::CaseSensitivity::Sensitive;

    let (backend, mut session) = session_with(
        &[("a.md", "item-12\n"), ("b.md", "no match\n")],
        VaultSettings::default(),
    );
    let report = session
        .regex_replace_in_vault(r"(\w+)-(\d+)", "$2:$1", Sensitive)
        .unwrap();
    assert_eq!(report.files_changed, 1);
    assert_eq!(report.changes, 1);
    assert_eq!(backend.note("a.md").as_deref(), Some("12:item\n"));
    assert!(matches!(
        session.regex_replace_in_vault("(", "", Sensitive),
        Err(super::SessionError::InvalidRequest(_))
    ));
}

#[test]
fn a_preview_counts_and_diffs_without_writing() {
    use std::sync::atomic::AtomicUsize;

    use super::test_support::session_with;
    use painit_core::{CaseSensitivity::Sensitive, RefactorRule};

    let (backend, session) = session_with(
        &[("a.md", "old\n"), ("b.md", "old\n")],
        VaultSettings::default(),
    );
    let job = session
        .edit_job(RefactorRule::literal("old", "new", Sensitive))
        .unwrap();
    let preview = job.preview(&AtomicUsize::new(0));
    assert_eq!((preview.files, preview.changes), (2, 2));
    assert_eq!(preview.notes.len(), 2);
    assert_eq!(preview.notes[0].path, "a.md");
    assert!(!preview.notes[0].diff.hunks.is_empty());
    assert_eq!(backend.note("a.md").as_deref(), Some("old\n"));
}

#[test]
fn renaming_a_heading_updates_links_across_notes() {
    use super::test_support::session_with;

    let (backend, mut session) = session_with(
        &[
            ("a.md", "# Plan\n## Steps\n"),
            ("b.md", "See [[a#Steps]]\n"),
        ],
        VaultSettings::default(),
    );
    let note = NoteId::new("a.md").unwrap();
    let report = session
        .rename_heading_in_vault(&note, "Steps", "Next")
        .unwrap();
    assert_eq!(report.files_changed, 2);
    assert_eq!(report.changes, 2);
    assert_eq!(backend.note("a.md").as_deref(), Some("# Plan\n## Next\n"));
    assert_eq!(backend.note("b.md").as_deref(), Some("See [[a#Next]]\n"));
    assert_eq!(session.status(), "Updated 2 heading references in 2 notes");
}

#[test]
fn composing_and_creating_never_overwrite_unseen_changes() {
    use super::test_support::session_with;
    use painit_core::composer::{Placement, Replacement};

    let (backend, mut session) = session_with(
        &[("a.md", "pick me\n"), ("b.md", "target\n")],
        VaultSettings::default(),
    );
    let (a, b) = (
        NotePath::parse("a.md").unwrap(),
        NotePath::parse("b.md").unwrap(),
    );
    let note = NoteId::from_path(&a);
    session.open_note(note.clone()).unwrap();
    backend.set_note("b.md", "target, changed elsewhere\n");
    backend.set_note("new.md", "not indexed yet\n");
    let new = NotePath::parse("new.md").unwrap();

    assert!(matches!(
        session.merge_note(&note, &b, Placement::Append),
        Err(SessionError::Conflict(_))
    ));
    for target in [&b, &new] {
        assert!(
            session
                .extract_from_note(
                    &note,
                    0..4,
                    "pick",
                    target,
                    Placement::Append,
                    Replacement::None
                )
                .is_err()
        );
    }
    assert!(matches!(
        session.create_note_with_content(new.clone(), String::new()),
        Err(SessionError::NoteExists(_))
    ));
    assert!(matches!(
        session.duplicate_note(&note, new),
        Err(SessionError::NoteExists(_))
    ));
    assert_eq!(backend.note("a.md").as_deref(), Some("pick me\n"));
    assert_eq!(
        backend.note("b.md").as_deref(),
        Some("target, changed elsewhere\n")
    );
    assert_eq!(backend.note("new.md").as_deref(), Some("not indexed yet\n"));
}

#[test]
fn renames_leave_links_alone_when_the_vault_says_so() {
    let settings = VaultSettings {
        app: painit_core::settings::AppConfig {
            always_update_links: Some(false),
            ..Default::default()
        },
        ..VaultSettings::default()
    };
    let (memory, mut session) = super::test_support::session_with(
        &[
            ("Old/Note.md", "# Note\n"),
            ("src.md", "[n](Old/Note.md)\n"),
        ],
        settings,
    );
    session.rename_folder("Old", "New").expect("folder rename");
    let note = NoteId::new("New/Note.md").unwrap();
    session
        .rename_note(&note, NotePath::parse("New/Other.md").unwrap())
        .expect("note rename");
    assert!(memory.note("New/Other.md").is_some());
    assert_eq!(memory.note("src.md").as_deref(), Some("[n](Old/Note.md)\n"));
}

#[test]
fn search_follows_changed_removed_and_renamed_notes() {
    let (_, mut session) = super::test_support::session_with(
        &[
            ("a.md", "first\n"),
            ("b.md", "first\n"),
            ("c.md", "first\n"),
        ],
        VaultSettings::default(),
    );
    let found = |session: &Session, text: &str| {
        session
            .search_full_text(&painit_core::FullTextQuery::new(text))
            .into_iter()
            .map(|hit| hit.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(found(&session, "first"), ["a.md", "b.md", "c.md"]);
    let id = |path: &str| NoteId::new(path).unwrap();
    session.open_note(id("a.md")).unwrap();
    session.set_note_content(&id("a.md"), "second\n".to_owned());
    session
        .save_note(&id("a.md"), super::SaveMode::CheckConflict)
        .unwrap();
    session.delete_note(&id("b.md")).unwrap();
    session
        .rename_note(&id("c.md"), NotePath::parse("d.md").unwrap())
        .unwrap();
    assert_eq!(found(&session, "first"), ["d.md"]);
    assert_eq!(found(&session, "second"), ["a.md"]);
}

#[test]
fn opening_a_vault_names_plugins_that_wait_for_permission() {
    use crate::backend::{PluginCatalog, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let root = session.vault_root().unwrap().to_path_buf();
    let plugin = PluginSummary {
        id: PluginId::new("com.example.a").unwrap(),
        name: "A".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Wasm,
        kind: None,
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled: false,
        needs_permission: true,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    for (count, expected) in [
        (0, "Opened vault with 1 notes"),
        (
            1,
            "Opened vault with 1 notes. 1 plugin waits for your permission in Settings → Community plugins",
        ),
        (
            2,
            "Opened vault with 1 notes. 2 plugins wait for your permission in Settings → Community plugins",
        ),
    ] {
        let mut snapshot = super::load_vault(backend.as_ref(), root.clone()).unwrap();
        snapshot.plugins = PluginCatalog {
            plugins: vec![plugin.clone(); count],
            diagnostics: Vec::new(),
        };
        session.apply_snapshot(snapshot).unwrap();
        assert_eq!(session.status(), expected);
    }
}

#[test]
fn enabled_snippet_packs_are_collected_in_plugin_order() {
    use crate::backend::{PluginCatalog, PluginSnippet, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let first = PluginId::new("com.example.a").unwrap();
    let second = PluginId::new("com.example.b").unwrap();
    backend.set_plugin_snippets(
        first.as_str(),
        vec![
            PluginSnippet {
                trigger: ";todo".to_owned(),
                body: "- [ ] ".to_owned(),
                description: Some("Task".to_owned()),
            },
            PluginSnippet {
                trigger: ";a".to_owned(),
                body: "A".to_owned(),
                description: None,
            },
        ],
    );
    backend.set_plugin_snippets(
        second.as_str(),
        vec![
            PluginSnippet {
                trigger: ";todo".to_owned(),
                body: "- [x] ".to_owned(),
                description: None,
            },
            PluginSnippet {
                trigger: ";b".to_owned(),
                body: "B".to_owned(),
                description: None,
            },
        ],
    );
    let plugin = |id: PluginId, enabled: bool| PluginSummary {
        id,
        name: "Pack".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Declarative,
        kind: Some("snippets".to_owned()),
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled,
        needs_permission: false,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![plugin(second.clone(), true), plugin(first.clone(), false)],
        diagnostics: Vec::new(),
    });
    assert_eq!(session.snippets().len(), 2);
    assert_eq!(
        session.snippets()[0].body,
        "- [x] ",
        "only the enabled pack counts"
    );

    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![plugin(second, true), plugin(first, true)],
        diagnostics: Vec::new(),
    });
    let snippets = session.snippets();
    assert_eq!(snippets.len(), 3);
    assert_eq!(snippets[0].trigger, ";todo");
    assert_eq!(
        snippets[0].body, "- [ ] ",
        "the earlier plugin id keeps a repeated trigger"
    );
    assert_eq!(snippets[0].description.as_deref(), Some("Task"));
    assert_eq!(snippets[1].trigger, ";a");
    assert_eq!(snippets[2].trigger, ";b");
}

#[test]
fn enabled_keymap_plugins_bind_their_commands_in_the_registry() {
    use crate::backend::{PluginCatalog, PluginKeyBinding, PluginSummary, PluginTier};

    let (backend, mut session) =
        super::test_support::session_with(&[("a.md", "a\n")], VaultSettings::default());
    let id = PluginId::new("com.example.keymap").unwrap();
    backend.set_plugin_keymap(
        id.as_str(),
        vec![PluginKeyBinding {
            command: "editor:save".to_owned(),
            keys: vec!["<C-S-k>".to_owned()],
        }],
    );
    let plugin = PluginSummary {
        id,
        name: "Keymap".to_owned(),
        version: "1.0.0".to_owned(),
        tier: PluginTier::Declarative,
        kind: Some("keymap".to_owned()),
        description: None,
        capabilities: painit_core::CapabilitySet::default(),
        enabled: false,
        needs_permission: false,
        commands: Vec::new(),
        details: Vec::new(),
        diagnostics: Vec::new(),
    };
    let catalog = PluginCatalog {
        plugins: vec![plugin.clone()],
        diagnostics: Vec::new(),
    };
    session.apply_plugin_catalog(catalog);
    session.rebuild_commands();
    let save = session.commands().get("editor:save-file").expect("save");
    assert_ne!(
        save.hotkeys.first().map(|hotkey| hotkey.key.as_str()),
        Some("K"),
        "a disabled keymap plugin must not bind anything"
    );

    let mut enabled = plugin;
    enabled.enabled = true;
    session.apply_plugin_catalog(PluginCatalog {
        plugins: vec![enabled],
        diagnostics: Vec::new(),
    });
    session.rebuild_commands();
    let save = session.commands().get("editor:save-file").expect("save");
    assert_eq!(save.hotkeys.len(), 1);
    assert_eq!(save.hotkeys[0].modifiers, ["Mod", "Shift"]);
    assert_eq!(save.hotkeys[0].key, "K");
    assert!(
        session.commands().to_hotkeys().is_empty(),
        "plugin bindings are not written back as user overrides"
    );
}
