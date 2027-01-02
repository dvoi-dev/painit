use super::*;

#[test]
fn vault_refactoring_commands_map_to_workspace_commands() {
    assert_eq!(
        core_command_for("painit:rename-tag"),
        Some(CoreCommand::RenameTag)
    );
    assert_eq!(
        core_command_for("painit:rename-property"),
        Some(CoreCommand::RenameProperty)
    );
    assert_eq!(
        core_command_for("painit:regex-replace"),
        Some(CoreCommand::RegexReplace)
    );
    assert_eq!(
        core_command_for("editor:rename-heading"),
        Some(CoreCommand::RenameHeading)
    );
}

#[test]
fn status_statistics_labels_use_singular_and_plural_forms() {
    use painit_core::text::TextStatistics;

    assert_eq!(
        status_statistics_labels(TextStatistics {
            words: 1,
            characters: 1,
            reading_minutes: 1,
        }),
        (
            "1 word".to_owned(),
            "1 character".to_owned(),
            "1 min read".to_owned()
        )
    );
    assert_eq!(
        status_statistics_labels(TextStatistics {
            words: 250,
            characters: 1200,
            reading_minutes: 2,
        }),
        (
            "250 words".to_owned(),
            "1200 characters".to_owned(),
            "2 min read".to_owned()
        )
    );
}

#[test]
fn external_kind_detects_canvas_bases_and_pdf() {
    assert_eq!(
        external_kind(std::path::Path::new("boards/idea.canvas")),
        Some(ExternalKind::Canvas)
    );
    assert_eq!(
        external_kind(std::path::Path::new("tasks/Tasks.base")),
        Some(ExternalKind::Bases)
    );
    assert_eq!(
        external_kind(std::path::Path::new("papers/doc.pdf")),
        Some(ExternalKind::Pdf)
    );
    assert_eq!(external_kind(std::path::Path::new("notes/alpha.md")), None);
}

#[test]
fn file_selection_prefers_existing_notes_then_active_then_first() {
    let notes = vec![
        NoteId::new("alpha.md").unwrap(),
        NoteId::new("beta.md").unwrap(),
    ];
    let selected = NoteId::new("beta.md").unwrap();
    let active = NoteId::new("alpha.md").unwrap();
    assert_eq!(
        resolve_file_selection(Some(&selected), Some(&active), &notes),
        Some(selected)
    );

    let removed = NoteId::new("removed.md").unwrap();
    assert_eq!(
        resolve_file_selection(Some(&removed), Some(&active), &notes),
        Some(active)
    );
    assert_eq!(
        resolve_file_selection(Some(&removed), None, &notes),
        notes.first().cloned()
    );
    assert_eq!(resolve_file_selection(None, None, &[]), None);
}

#[gpui::test]
fn file_tree_arrows_walk_only_visible_rows_in_tree_order(cx: &mut gpui::TestAppContext) {
    use crate::session::test_support::add_attachment;

    let (_memory, view) = workspace_with(cx, &[("z/x.md", "x\n"), ("b.md", "b\n")]);
    view.update(cx, |view, _| {
        add_attachment(&mut view.session, "photo.canvas");
        view.left_visible = true;
        view.sidebar_tab = SidebarTab::Files;
        view.auto_reveal_active_file = false;
        view.expanded_folders.clear();
        view.folder_state_version = view.folder_state_version.wrapping_add(1);
        view.file_selection = None;
        view.refresh_sidebar_cache();
        let visible: Vec<&str> = view
            .sidebar_cache
            .file_tree
            .rows
            .iter()
            .map(|row| match row {
                FileTreeRow::Directory { path, .. } => path.as_str(),
                FileTreeRow::Note { note, .. } | FileTreeRow::External { note, .. } => {
                    note.as_str()
                }
            })
            .collect();
        assert_eq!(visible, ["z", "b.md", "photo.canvas"]);

        let selected = |view: &WorkspaceView| {
            view.file_selection
                .as_ref()
                .map(|note| note.as_str().to_owned())
        };
        view.move_file_selection(FileTreeStep::Next);
        assert_eq!(selected(view), Some("z".to_owned()));
        view.move_file_selection(FileTreeStep::Next);
        assert_eq!(
            selected(view),
            Some("b.md".to_owned()),
            "the collapsed folder's hidden note is skipped"
        );
        view.move_file_selection(FileTreeStep::Next);
        assert_eq!(
            selected(view),
            Some("photo.canvas".to_owned()),
            "attachment rows are reachable"
        );
        view.move_file_selection(FileTreeStep::Next);
        assert_eq!(selected(view), Some("z".to_owned()));
        view.move_file_selection(FileTreeStep::Previous);
        assert_eq!(selected(view), Some("photo.canvas".to_owned()));
        assert_ne!(selected(view).as_deref(), Some("z/x.md"));
    });
}

#[test]
fn focus_target_avoids_unrendered_editors() {
    assert_eq!(
        focus_target_for_view(Some(ViewMode::Source)),
        FocusTarget::Editor
    );
    assert_eq!(
        focus_target_for_view(Some(ViewMode::Preview)),
        FocusTarget::Workspace
    );
    assert_eq!(focus_target_for_view(None), FocusTarget::Workspace);
}

#[test]
fn overlays_restore_focus_to_a_rendered_surface() {
    assert_eq!(overlay_focus_target(&Overlay::None), None);
    assert_eq!(
        overlay_focus_target(&Overlay::Palette(PaletteMode::Commands)),
        Some(FocusTarget::Palette)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::Dialog(DialogMode::NewNote)),
        Some(FocusTarget::Dialog)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::CreateLink("note".to_owned())),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::Settings),
        Some(FocusTarget::Settings)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::Diagnostics),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::EncryptedFiles),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::SidebarMenu {
            folder: None,
            position: gpui::Point::default(),
            submenu: None,
        }),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::SidebarMenu {
            folder: Some("projects".to_owned()),
            position: gpui::Point::default(),
            submenu: None,
        }),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::EditorMenu {
            position: gpui::Point::default(),
            link_target: None,
            submenu: None,
            misspelling: None,
            suggestions: Vec::new(),
        }),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::PreviewMenu {
            position: gpui::Point::default(),
        }),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::ConfirmDeleteFolder("projects".to_owned())),
        Some(FocusTarget::Workspace)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::Dialog(DialogMode::NewNoteIn("notes".to_owned()))),
        Some(FocusTarget::Dialog)
    );
    assert_eq!(
        overlay_focus_target(&Overlay::Dialog(DialogMode::Move(NoteId::from_path(
            &NotePath::parse("projects/a.md").unwrap()
        )))),
        Some(FocusTarget::Dialog)
    );
}

#[test]
fn hierarchical_file_tree_builds_nested_folders_sorted_folders_first_and_respects_collapse() {
    let make_note = |raw: &str, title: &str| {
        let path = NotePath::parse(raw).unwrap();
        let note = NoteId::from_path(&path);
        (path, note, title.to_owned())
    };
    let notes = vec![
        make_note("zeta.md", "Zeta"),
        make_note("projects/alpha/roadmap.md", "Roadmap"),
        make_note("projects/Beta/spec.md", "Spec"),
        make_note("projects/overview.md", "Overview"),
        make_note("Archive/old.md", "Old"),
    ];
    let created = BTreeSet::from(["projects/Empty".to_owned()]);
    let summarize = |rows: &[FileTreeRow]| -> Vec<(String, usize, Option<bool>)> {
        rows.iter()
            .map(|row| match row {
                FileTreeRow::Directory {
                    name,
                    depth,
                    collapsed,
                    ..
                } => (format!("dir:{name}"), *depth, Some(*collapsed)),
                FileTreeRow::Note { title, depth, .. }
                | FileTreeRow::External { title, depth, .. } => {
                    (format!("file:{title}"), *depth, None)
                }
            })
            .collect()
    };

    // Empty expanded_folders defaults all folders to collapsed; only top-level items show.
    let mut expanded = HashSet::new();
    let default_collapsed = build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
    assert_eq!(
        summarize(&default_collapsed),
        vec![
            ("dir:Archive".to_owned(), 0, Some(true)),
            ("dir:projects".to_owned(), 0, Some(true)),
            ("file:Zeta".to_owned(), 0, None),
        ]
    );

    // Expanding `projects` reveals direct children while nested subfolders stay collapsed.
    expanded.insert("projects".to_owned());
    let projects_expanded = build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
    assert_eq!(
        summarize(&projects_expanded),
        vec![
            ("dir:Archive".to_owned(), 0, Some(true)),
            ("dir:projects".to_owned(), 0, Some(false)),
            ("dir:alpha".to_owned(), 1, Some(true)),
            ("dir:Beta".to_owned(), 1, Some(true)),
            ("dir:Empty".to_owned(), 1, Some(true)),
            ("file:Overview".to_owned(), 1, None),
            ("file:Zeta".to_owned(), 0, None),
        ]
    );

    // Expanding nested folders reveals all descendants.
    expanded.extend([
        "Archive".to_owned(),
        "projects/alpha".to_owned(),
        "projects/Beta".to_owned(),
        "projects/Empty".to_owned(),
    ]);
    let all_expanded = build_file_tree_rows(notes.clone(), Vec::new(), &created, &expanded);
    assert_eq!(
        summarize(&all_expanded),
        vec![
            ("dir:Archive".to_owned(), 0, Some(false)),
            ("file:Old".to_owned(), 1, None),
            ("dir:projects".to_owned(), 0, Some(false)),
            ("dir:alpha".to_owned(), 1, Some(false)),
            ("file:Roadmap".to_owned(), 2, None),
            ("dir:Beta".to_owned(), 1, Some(false)),
            ("file:Spec".to_owned(), 2, None),
            ("dir:Empty".to_owned(), 1, Some(false)),
            ("file:Overview".to_owned(), 1, None),
            ("file:Zeta".to_owned(), 0, None),
        ]
    );

    // Removing `projects` hides its descendants again.
    expanded.remove("projects");
    let projects_collapsed = build_file_tree_rows(notes, Vec::new(), &created, &expanded);
    assert_eq!(
        summarize(&projects_collapsed),
        vec![
            ("dir:Archive".to_owned(), 0, Some(false)),
            ("file:Old".to_owned(), 1, None),
            ("dir:projects".to_owned(), 0, Some(true)),
            ("file:Zeta".to_owned(), 0, None),
        ]
    );

    let key_a = FileTreeCacheKey {
        index: IndexCacheKey {
            vault_epoch: 1,
            index_generation: 1,
        },
        collapsed_version: 0,
        sort: super::file_tree::FileSortOrder::NameAsc,
        unsupported: super::OnOff::Off,
    };
    let key_b = FileTreeCacheKey {
        collapsed_version: 1,
        ..key_a
    };
    assert_ne!(key_a, key_b);
}

#[test]
fn copy_path_helpers_match_obsidian_encoding_and_paths() {
    assert_eq!(
        obsidian_open_url("Probe Vault", "Sub/My Note.md"),
        "obsidian://open?vault=Probe%20Vault&file=Sub%2FMy%20Note"
    );
    assert_eq!(
        obsidian_open_url("Probe Vault", "Sub/Caf\u{e9} & Bar #2.md"),
        "obsidian://open?vault=Probe%20Vault&file=Sub%2FCaf%C3%A9%20%26%20Bar%20%232"
    );
    assert_eq!(
        obsidian_open_url("Probe Vault", "img/pic.png"),
        "obsidian://open?vault=Probe%20Vault&file=img%2Fpic.png"
    );
    assert_eq!(
        obsidian_open_url("Probe Vault", "Sub/Note.MD"),
        "obsidian://open?vault=Probe%20Vault&file=Sub%2FNote"
    );
    assert_eq!(
        obsidian_open_url("Probe Vault", "Sub/Note.md.md"),
        "obsidian://open?vault=Probe%20Vault&file=Sub%2FNote.md"
    );
    assert_eq!(encode_uri_component("a b&c"), "a%20b%26c");
    assert_eq!(
        system_path(std::path::Path::new("/vault"), "Sub/My Note.md"),
        "/vault/Sub/My Note.md"
    );
}

#[test]
fn file_tree_sorts_by_name_modified_and_created_in_both_directions() {
    let make_note = |raw: &str, title: &str| {
        let path = NotePath::parse(raw).unwrap();
        let note = NoteId::from_path(&path);
        (path, note, title.to_owned())
    };
    let notes = vec![
        make_note("a.md", "Alpha"),
        make_note("b.md", "Beta"),
        make_note("c.md", "Gamma"),
    ];
    let times = std::collections::HashMap::from([
        ("a.md".to_owned(), (10_u64, 300_u64)),
        ("b.md".to_owned(), (30_u64, 100_u64)),
        ("c.md".to_owned(), (20_u64, 200_u64)),
    ]);
    let names = |order: FileSortOrder| -> Vec<String> {
        build_file_tree_rows_sorted(
            notes.clone(),
            Vec::new(),
            &BTreeSet::new(),
            &HashSet::new(),
            order,
            &times,
        )
        .into_iter()
        .filter_map(|row| match row {
            FileTreeRow::Note { title, .. } => Some(title),
            FileTreeRow::Directory { .. } | FileTreeRow::External { .. } => None,
        })
        .collect()
    };
    assert_eq!(names(FileSortOrder::NameAsc), ["Alpha", "Beta", "Gamma"]);
    assert_eq!(names(FileSortOrder::NameDesc), ["Gamma", "Beta", "Alpha"]);
    assert_eq!(
        names(FileSortOrder::ModifiedNewest),
        ["Beta", "Gamma", "Alpha"]
    );
    assert_eq!(
        names(FileSortOrder::ModifiedOldest),
        ["Alpha", "Gamma", "Beta"]
    );
    assert_eq!(
        names(FileSortOrder::CreatedNewest),
        ["Alpha", "Gamma", "Beta"]
    );
    assert_eq!(
        names(FileSortOrder::CreatedOldest),
        ["Beta", "Gamma", "Alpha"]
    );
}

#[test]
fn natural_cmp_orders_numbered_folders_and_leading_zeros_naturally() {
    let mut names = vec![
        "10 - Archiv",
        "Excalidraw",
        "2 - Notes",
        "9 - System",
        "1 - Inbox",
    ];
    names.sort_by(|left, right| natural_cmp(left, right));
    assert_eq!(
        names,
        vec![
            "1 - Inbox",
            "2 - Notes",
            "9 - System",
            "10 - Archiv",
            "Excalidraw",
        ]
    );

    assert_eq!(
        natural_cmp("note2.md", "note10.md"),
        std::cmp::Ordering::Less
    );
    assert_eq!(natural_cmp("note02", "note10"), std::cmp::Ordering::Less);
    assert_eq!(natural_cmp("note2", "note02"), std::cmp::Ordering::Less);
    assert_eq!(
        natural_cmp(
            "item 999999999999999999999999",
            "item 1000000000000000000000000"
        ),
        std::cmp::Ordering::Less
    );
}

#[test]
fn build_file_tree_rows_sorts_naturally_and_hides_dot_paths() {
    let make_note = |raw: &str, title: &str| {
        let path = NotePath::parse(raw).unwrap();
        let note = NoteId::from_path(&path);
        (path, note, title.to_owned())
    };
    let notes = vec![
        make_note("10 - Archiv/note10.md", "Note 10"),
        make_note("10 - Archiv/note2.md", "Note 2"),
        make_note("2 - Notes/beta.md", "Beta"),
        make_note("9 - System/sys.md", "System"),
        make_note("1 - Inbox/alpha.md", "Alpha"),
        make_note("Excalidraw/sketch.md", "Sketch"),
        make_note(".agents/secret.md", "Secret"),
        make_note(".trash/deleted.md", "Deleted"),
        make_note("1 - Inbox/.hidden.md", "Hidden"),
    ];
    let created = BTreeSet::from([".obsidian".to_owned(), "20 - Empty".to_owned()]);
    let expanded = HashSet::from(
        [
            "1 - Inbox",
            "2 - Notes",
            "9 - System",
            "10 - Archiv",
            "Excalidraw",
        ]
        .map(str::to_owned),
    );

    assert!(is_hidden_vault_path(".agents/secret.md"));
    assert!(is_hidden_vault_path("folder/.hidden.md"));
    assert!(!is_hidden_vault_path("1 - Inbox/alpha.md"));

    let default_rows = build_file_tree_rows(notes.clone(), Vec::new(), &created, &HashSet::new());
    let default_summary: Vec<String> = default_rows
        .iter()
        .map(|row| match row {
            FileTreeRow::Directory { name, .. } => format!("dir:{name}"),
            FileTreeRow::Note { title, .. } | FileTreeRow::External { title, .. } => {
                format!("file:{title}")
            }
        })
        .collect();
    assert_eq!(
        default_summary,
        vec![
            "dir:1 - Inbox",
            "dir:2 - Notes",
            "dir:9 - System",
            "dir:10 - Archiv",
            "dir:20 - Empty",
            "dir:Excalidraw",
        ]
    );

    let rows = build_file_tree_rows(notes, Vec::new(), &created, &expanded);
    let summary: Vec<String> = rows
        .iter()
        .map(|row| match row {
            FileTreeRow::Directory { name, .. } => format!("dir:{name}"),
            FileTreeRow::Note { title, .. } | FileTreeRow::External { title, .. } => {
                format!("file:{title}")
            }
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            "dir:1 - Inbox",
            "file:Alpha",
            "dir:2 - Notes",
            "file:Beta",
            "dir:9 - System",
            "file:System",
            "dir:10 - Archiv",
            "file:Note 2",
            "file:Note 10",
            "dir:20 - Empty",
            "dir:Excalidraw",
            "file:Sketch",
        ]
    );
}

#[test]
fn the_outline_follows_the_caret() {
    let entry = |line| super::OutlineEntry {
        level: 1,
        text: String::new(),
        line,
    };
    let outline = [entry(3), entry(8)];
    assert_eq!(super::heading_at_line(&outline, 2), None);
    assert_eq!(super::heading_at_line(&outline, 3), Some(3));
    assert_eq!(super::heading_at_line(&outline, 7), Some(3));
    assert_eq!(super::heading_at_line(&outline, 90), Some(8));
}

#[test]
fn outline_rows_follow_folds_and_the_active_line() {
    use super::helpers::OutlineFold;

    let entry = |level, line| super::OutlineEntry {
        level,
        text: String::new(),
        line,
    };
    let outline = [entry(1, 3), entry(2, 5), entry(2, 8), entry(1, 12)];
    let rows = super::helpers::visible_outline_rows(&outline, |_| OutlineFold::Expanded);
    assert_eq!(
        rows.iter().map(|row| row.entry.line).collect::<Vec<_>>(),
        [3, 5, 8, 12]
    );
    assert_eq!(
        rows.iter().map(|row| row.depth).collect::<Vec<_>>(),
        [0, 1, 1, 0]
    );
    assert_eq!(
        rows.iter().map(|row| row.foldable).collect::<Vec<_>>(),
        [true, false, false, false]
    );

    // Folding the first heading hides the level-2 rows up to the next level-1 row.
    let rows = super::helpers::visible_outline_rows(&outline, |line_index| {
        if line_index == 2 {
            OutlineFold::Folded
        } else {
            OutlineFold::Expanded
        }
    });
    assert_eq!(
        rows.iter().map(|row| row.entry.line).collect::<Vec<_>>(),
        [3, 12]
    );
    assert!(rows.first().is_some_and(|row| row.folded));

    // Without heading folds, existing folds do not hide outline rows.
    let rows = super::helpers::visible_outline_rows(&outline, |_| OutlineFold::Disabled);
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|row| !row.foldable && !row.folded));
}

#[test]
fn outline_filter_keeps_matching_rows() {
    use super::helpers::{OutlineFold, filter_outline_rows};

    let entry = |level, line, text: &str| super::OutlineEntry {
        level,
        text: text.to_owned(),
        line,
    };
    let outline = [
        entry(1, 1, "Intro"),
        entry(2, 2, "Deep Dive"),
        entry(1, 5, "Summary"),
    ];
    let rows = super::helpers::visible_outline_rows(&outline, |_| OutlineFold::Expanded);
    let filtered = filter_outline_rows(rows, "  DEEP ");
    assert_eq!(
        filtered
            .iter()
            .map(|row| row.entry.line)
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(filtered.first().map(|row| row.depth), Some(1));

    let rows = super::helpers::visible_outline_rows(&outline, |_| OutlineFold::Expanded);
    assert_eq!(filter_outline_rows(rows, "  ").len(), 3);

    let rows = super::helpers::visible_outline_rows(&outline, |_| OutlineFold::Expanded);
    assert!(filter_outline_rows(rows, "missing").is_empty());
}

#[gpui::test]
fn outline_auto_scroll_toggle_defaults_on_and_flips(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let (memory, session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    view.read_with(cx, |view, _| assert!(view.outline_auto_scroll));
    view.update(cx, WorkspaceView::toggle_outline_auto_scroll);
    view.read_with(cx, |view, _| assert!(!view.outline_auto_scroll));
    view.update(cx, WorkspaceView::toggle_outline_auto_scroll);
    view.read_with(cx, |view, _| assert!(view.outline_auto_scroll));
}

#[gpui::test]
fn outline_filter_state_persists(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{NotePane, WorkspaceView};

    let (memory, mut session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
    let note = NoteId::new("note.md").expect("note id");
    let _tab = session.open_note(note).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    view.update(cx, |view, cx| {
        view.show_note_pane(NotePane::Outline, cx);
        view.outline_show_search = true;
        view.outline_filter = "note".to_owned();
    });
    view.update(cx, WorkspaceView::save_workspace_state);
    view.read_with(cx, |view, _cx| {
        let workspace = view
            .session
            .vault_settings()
            .and_then(|settings| settings.workspace.as_ref())
            .expect("workspace state");
        let pane = workspace.pane("outline").expect("outline pane");
        assert_eq!(pane.show_search, Some(true));
        assert_eq!(pane.search_query.as_deref(), Some("note"));
    });
}

#[gpui::test]
fn command_palette_pins_and_recent_commands_come_first(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::CommandPaletteConfig;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, PaletteMode, WorkspaceView};

    let settings = VaultSettings {
        command_palette: Some(CommandPaletteConfig {
            pinned: vec!["editor:save-file".to_owned(), "workspace:close".to_owned()],
            ..CommandPaletteConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (memory, mut session) = session_with(&[("note.md", "# Note\n")], settings);
    memory.disable_watcher();
    let note = NoteId::new("note.md").expect("note id");
    let _tab = session.open_note(note).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.open_palette(PaletteMode::Commands, cx);
        let entries = view.ensure_palette_entries(cx).to_vec();
        assert_eq!(
            entries
                .iter()
                .take(2)
                .map(|entry| entry.command_id.as_deref())
                .collect::<Vec<_>>(),
            [Some("editor:save-file"), Some("workspace:close")]
        );
        assert!(entries[0].pinned && entries[1].pinned);
        let rest_titles: Vec<String> = entries
            .iter()
            .skip(2)
            .map(|entry| entry.title.clone())
            .collect();
        let mut sorted = rest_titles.clone();
        sorted.sort_by(|left, right| {
            left.to_lowercase()
                .cmp(&right.to_lowercase())
                .then_with(|| left.cmp(right))
        });
        assert_eq!(rest_titles, sorted);

        let index = entries
            .iter()
            .position(|entry| entry.command_id.as_deref() == Some("app:toggle-left-sidebar"))
            .expect("toggle left sidebar command");
        let left_before = view.left_visible;
        view.execute_palette_index(index, cx);
        assert_eq!(
            view.recent_commands.first().map(String::as_str),
            Some("app:toggle-left-sidebar")
        );
        assert_ne!(view.left_visible, left_before);

        view.open_palette(PaletteMode::Commands, cx);
        let entries = view.ensure_palette_entries(cx).to_vec();
        assert_eq!(
            entries.get(2).and_then(|entry| entry.command_id.as_deref()),
            Some("app:toggle-left-sidebar"),
            "recent commands follow pinned commands"
        );
    });
}

#[gpui::test]
fn startup_request_daily_opens_todays_daily_note(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::DailyNotesConfig;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::startup::StartupRequest;
    use crate::workspace_view::{Overlay, WorkspaceView};

    let settings = VaultSettings {
        daily_notes: Some(DailyNotesConfig {
            folder: Some("daily".to_owned()),
            ..DailyNotesConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (memory, session) = session_with(&[("note.md", "# Note\n")], settings);
    memory.disable_watcher();
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.apply_startup_request(StartupRequest::new(None, None, None).with_daily(), cx);
        let active = view.session.active_note().expect("daily note is open");
        assert!(active.as_str().starts_with("daily/"), "{}", active.as_str());
        assert!(active.as_str().ends_with(".md"), "{}", active.as_str());
    });
}

#[gpui::test]
fn weekly_and_monthly_notes_open_create_and_step(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::{DailyNotesConfig, Period, PeriodicNoteConfig};

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, PeriodStep, WorkspaceView};

    let settings = VaultSettings {
        daily_notes: Some(DailyNotesConfig {
            weekly: Some(PeriodicNoteConfig {
                folder: Some("weekly".to_owned()),
                template: Some("templates/week.md".to_owned()),
                ..PeriodicNoteConfig::default()
            }),
            monthly: Some(PeriodicNoteConfig {
                folder: Some("monthly".to_owned()),
                ..PeriodicNoteConfig::default()
            }),
            ..DailyNotesConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (memory, session) = session_with(
        &[
            ("note.md", "# Note\n"),
            ("templates/week.md", "Week of {{date}}\n"),
        ],
        settings,
    );
    memory.disable_watcher();
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    let day = jiff::civil::Date::new(2026, 12, 29).expect("valid test date");
    view.update(cx, |view, cx| {
        view.open_periodic_note(Period::Weekly, day, cx);
        let active = view.session.active_note().expect("weekly note is open");
        assert_eq!(active.as_str(), "weekly/2027-W01.md");
        assert_eq!(view.editor.read(cx).content(), "Week of 2026-12-29\n");

        view.open_periodic_note(Period::Monthly, day, cx);
        let active = view.session.active_note().expect("monthly note is open");
        assert_eq!(active.as_str(), "monthly/2026-12.md");

        let today = super::local_now().date();
        let next_week =
            painit_core::periodic::shift_date(today, Period::Weekly, 1).expect("next week");
        view.open_periodic_note(Period::Weekly, next_week, cx);
        view.open_periodic_note(Period::Weekly, today, cx);
        view.open_periodic_step(Period::Weekly, PeriodStep::Next, cx);
        let expected = view
            .periodic_note_path(Period::Weekly, next_week)
            .expect("next weekly path");
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some(expected.as_str())
        );

        let next_month =
            painit_core::periodic::shift_date(today, Period::Monthly, 1).expect("next month");
        view.open_periodic_note(Period::Monthly, next_month, cx);
        view.open_periodic_note(Period::Monthly, today, cx);
        view.open_periodic_step(Period::Monthly, PeriodStep::Next, cx);
        let expected = view
            .periodic_note_path(Period::Monthly, next_month)
            .expect("next monthly path");
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some(expected.as_str())
        );
    });
}

#[gpui::test]
fn calendar_pane_marks_daily_notes_and_opens_or_creates_on_click(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::DailyNotesConfig;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, SidebarTab, WorkspaceView};

    let settings = VaultSettings {
        daily_notes: Some(DailyNotesConfig {
            folder: Some("daily".to_owned()),
            ..DailyNotesConfig::default()
        }),
        ..VaultSettings::default()
    };
    let (memory, session) = session_with(
        &[("note.md", "# Note\n"), ("daily/2026-12-10.md", "# Ten\n")],
        settings,
    );
    memory.disable_watcher();
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    let date =
        |year, month, day| jiff::civil::Date::new(year, month, day).expect("valid test date");
    view.update(cx, |view, cx| {
        view.left_visible = true;
        view.sidebar_tab = SidebarTab::Calendar;
        view.calendar_month = painit_core::periodic::month_start(date(2026, 12, 1));
        view.refresh_sidebar_cache();
        let grid = view
            .sidebar_cache
            .calendar
            .grid
            .as_ref()
            .expect("month grid");
        assert_eq!((grid.year, grid.month), (2026, 12));
        assert_eq!(
            grid.weeks
                .iter()
                .flatten()
                .filter(|cell| cell.in_month)
                .count(),
            31
        );
        assert!(
            view.sidebar_cache
                .calendar
                .existing
                .contains(&(2026, 12, 10))
        );
        assert!(
            !view
                .sidebar_cache
                .calendar
                .existing
                .contains(&(2026, 12, 11))
        );

        view.open_calendar_day(date(2026, 12, 10), cx);
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("daily/2026-12-10.md")
        );
        assert_eq!(view.calendar_month, date(2026, 12, 1));

        view.open_calendar_day(date(2026, 12, 11), cx);
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("daily/2026-12-11.md")
        );
        let created = NoteId::new("daily/2026-12-11.md").expect("note id");
        assert!(
            view.session
                .index()
                .is_some_and(|index| index.contains(&created))
        );
        view.refresh_sidebar_cache();
        assert!(
            view.sidebar_cache
                .calendar
                .existing
                .contains(&(2026, 12, 11))
        );

        view.open_calendar_day(date(2027, 1, 1), cx);
        assert_eq!(
            view.session.active_note().map(NoteId::as_str),
            Some("daily/2027-01-01.md")
        );
        assert_eq!(view.calendar_month, date(2027, 1, 1));

        view.step_calendar_month(-1, cx);
        assert_eq!(view.calendar_month, date(2026, 12, 1));
        view.step_calendar_month(1, cx);
        assert_eq!(view.calendar_month, date(2027, 1, 1));
        view.show_calendar_today(cx);
        assert_eq!(
            view.calendar_month,
            painit_core::periodic::month_start(super::local_now().date())
        );
    });
}

#[gpui::test]
fn tags_pane_filters_sorts_toggles_nesting_and_persists(cx: &mut gpui::TestAppContext) {
    use crate::panes::TagSortOrder;
    use crate::workspace_view::SidebarTab;

    let (_memory, view) = workspace_with(
        cx,
        &[
            ("alpha.md", "#rust #rust/async\n"),
            ("beta.md", "#rust #rust/async #project/painit\n"),
        ],
    );
    view.update(cx, |view, cx| {
        view.left_visible = true;
        view.sidebar_tab = SidebarTab::Tags;
        view.refresh_sidebar_cache();

        let names = |view: &super::WorkspaceView| -> Vec<(usize, String)> {
            view.tag_rows()
                .into_iter()
                .map(|(depth, node)| (depth, node.full))
                .collect()
        };
        assert_eq!(
            names(view),
            [
                (0, "rust".to_owned()),
                (1, "rust/async".to_owned()),
                (0, "project".to_owned()),
                (1, "project/painit".to_owned()),
            ]
        );

        view.tag_sort = TagSortOrder::Alphabetical;
        assert_eq!(
            names(view),
            [
                (0, "project".to_owned()),
                (1, "project/painit".to_owned()),
                (0, "rust".to_owned()),
                (1, "rust/async".to_owned()),
            ]
        );

        view.tag_sort = TagSortOrder::Frequency;
        view.tag_search = "#async".to_owned();
        assert_eq!(
            names(view),
            [(0, "rust".to_owned()), (1, "rust/async".to_owned()),]
        );

        view.tag_search.clear();
        view.tag_show_nested = false;
        assert_eq!(
            names(view),
            [
                (0, "rust".to_owned()),
                (0, "rust/async".to_owned()),
                (0, "project".to_owned()),
                (0, "project/painit".to_owned()),
            ]
        );

        view.tag_search = "missing".to_owned();
        assert!(view.tag_rows().is_empty());

        view.tag_search = "async".to_owned();
        view.tag_sort = TagSortOrder::AlphabeticalReverse;
        view.save_workspace_state(cx);
        let workspace = view
            .session
            .vault_settings()
            .and_then(|settings| settings.workspace.clone())
            .expect("workspace state");
        let pane = workspace.pane("tags").expect("tags pane");
        assert_eq!(pane.search_query.as_deref(), Some("async"));
        assert_eq!(pane.sort_order.as_deref(), Some("alphabeticalReverse"));
        assert_eq!(pane.use_hierarchy, Some(false));
    });
}

#[gpui::test]
fn tab_menu_close_actions_scope_to_the_tab_pane(cx: &mut gpui::TestAppContext) {
    use painit_core::TabId;

    let (_memory, view) = workspace_with(
        cx,
        &[("a.md", "A"), ("b.md", "B"), ("c.md", "C"), ("d.md", "D")],
    );
    let pane_tabs = |view: &super::WorkspaceView| -> Vec<(TabId, String)> {
        view.session
            .workspace()
            .focused_pane()
            .expect("focused pane")
            .tabs()
            .iter()
            .map(|tab| (tab.id(), tab.note().as_str().to_owned()))
            .collect()
    };
    view.update(cx, |view, cx| {
        for name in ["b.md", "c.md", "d.md"] {
            let note = NoteId::new(name).expect("note id");
            view.session.open_note(note).expect("open tab");
        }
        let tabs = pane_tabs(view);
        assert_eq!(
            tabs.iter()
                .map(|(_, name)| name.as_str())
                .collect::<Vec<_>>(),
            ["a.md", "b.md", "c.md", "d.md"]
        );

        view.close_tabs_after(tabs[1].0, cx);
        assert_eq!(
            pane_tabs(view)
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>(),
            ["a.md", "b.md"]
        );

        for name in ["c.md", "d.md"] {
            let note = NoteId::new(name).expect("note id");
            view.session.open_note(note).expect("reopen tab");
        }
        let tabs = pane_tabs(view);
        view.pinned_tabs.insert(tabs[2].0);
        view.close_other_tabs_for(tabs[1].0, cx);
        assert_eq!(
            pane_tabs(view)
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>(),
            ["b.md", "c.md"],
            "close others keeps the clicked tab and pinned tabs"
        );

        let tabs = pane_tabs(view);
        view.close_all_tabs_in(tabs[0].0, cx);
        assert_eq!(
            pane_tabs(view)
                .iter()
                .map(|(_, name)| name.clone())
                .collect::<Vec<_>>(),
            ["c.md"],
            "close all leaves a pinned tab open"
        );
    });
}

#[gpui::test]
fn outline_collapse_and_expand_all_fold_headings(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let (memory, session) = session_with(
        &[("note.md", "# One\ntext\n- item\n  nested\n# Two\ntext\n")],
        VaultSettings::default(),
    );
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.editor.update(cx, |editor, cx| {
            editor.set_content(
                "# One\ntext\n- item\n  nested\n# Two\ntext\n".to_owned(),
                cx,
            );
        });
        view
    });
    view.update(cx, WorkspaceView::collapse_all_outline);
    view.read_with(cx, |view, cx| {
        let editor = view.editor.read(cx);
        assert!(editor.is_folded_at(0));
        assert!(!editor.is_folded_at(2));
        assert!(editor.is_folded_at(4));
    });
    view.update(cx, |view, cx| {
        view.editor
            .update(cx, |editor, cx| editor.toggle_fold_at(2, cx));
    });
    view.update(cx, WorkspaceView::expand_all_outline);
    view.read_with(cx, |view, cx| {
        let editor = view.editor.read(cx);
        assert!(!editor.is_folded_at(0));
        assert!(editor.is_folded_at(2));
        assert!(!editor.is_folded_at(4));
    });
}
