use super::*;

#[test]
fn only_iso_dates_look_like_dates() {
    assert!(looks_like_date("2026-11-30"));
    assert!(looks_like_date("2026-11-30T10:00"));
    assert!(!looks_like_date("2026/11/30"));
    assert!(!looks_like_date("30-11-2026"));
    assert!(!looks_like_date(""));
}

#[test]
fn sidebar_width_clamping_and_resize_direction() {
    assert!((clamp_sidebar_width(120.0) - MIN_SIDEBAR_WIDTH).abs() < f32::EPSILON);
    assert!((clamp_sidebar_width(300.0) - 300.0).abs() < f32::EPSILON);
    assert!((clamp_sidebar_width(800.0) - MAX_SIDEBAR_WIDTH).abs() < f32::EPSILON);

    // Left sidebar grows when dragged right and shrinks when dragged left.
    assert!((resized_sidebar_width(SidebarEdge::Left, 300.0, 50.0) - 350.0).abs() < f32::EPSILON);
    assert!((resized_sidebar_width(SidebarEdge::Left, 300.0, -50.0) - 250.0).abs() < f32::EPSILON);
    assert!(
        (resized_sidebar_width(SidebarEdge::Left, 300.0, -500.0) - MIN_SIDEBAR_WIDTH).abs()
            < f32::EPSILON
    );
    assert!(
        (resized_sidebar_width(SidebarEdge::Left, 300.0, 500.0) - MAX_SIDEBAR_WIDTH).abs()
            < f32::EPSILON
    );

    // Right sidebar grows when dragged left (negative delta_x) and shrinks when dragged right.
    assert!((resized_sidebar_width(SidebarEdge::Right, 300.0, -50.0) - 350.0).abs() < f32::EPSILON);
    assert!((resized_sidebar_width(SidebarEdge::Right, 300.0, 50.0) - 250.0).abs() < f32::EPSILON);
    assert!(
        (resized_sidebar_width(SidebarEdge::Right, 300.0, 500.0) - MIN_SIDEBAR_WIDTH).abs()
            < f32::EPSILON
    );
    assert!(
        (resized_sidebar_width(SidebarEdge::Right, 300.0, -500.0) - MAX_SIDEBAR_WIDTH).abs()
            < f32::EPSILON
    );
}

#[gpui::test]
fn plugin_command_status_shows_plugin_notices(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::CommandId;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{PaletteAction, WorkspaceView};

    let (memory, session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
    memory.disable_watcher();
    memory.set_plugin_notices(vec!["Saved sync token".to_owned()]);
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    let plugin = PluginId::new("com.example.sample").expect("valid plugin id");
    let command = CommandId::scoped(&plugin, "greet").expect("valid command id");
    view.update(cx, |view, cx| {
        view.execute_action(PaletteAction::Plugin { plugin, command }, cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Saved sync token");
    });
}

#[gpui::test]
fn plugin_command_palette_hides_commands_when_check_returns_false(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::{CapabilitySet, CommandId};

    use crate::backend::{
        PluginCatalog, PluginCommand, PluginSummary, PluginTier, UiBackend, VaultSettings,
    };
    use crate::session::test_support::session_with;
    use crate::workspace_view::{PaletteMode, WorkspaceView};

    let (memory, mut session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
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
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    view.read_with(cx, |view, _| {
        let entries = view.build_palette_entries(PaletteMode::Commands, "");
        let titles: Vec<&str> = entries.iter().map(|entry| entry.title.as_str()).collect();
        assert!(titles.contains(&"Greet"), "{titles:?}");
        assert!(!titles.contains(&"Off"), "{titles:?}");
    });
}

#[test]
fn context_menu_position_preserves_normal_and_clamps_bottom_right() {
    let viewport = gpui::size(gpui::px(1280.0), gpui::px(800.0));
    let normal = gpui::point(gpui::px(140.0), gpui::px(220.0));
    let (x, y) = clamp_context_menu_position(normal, viewport, 210.0, 200.0);
    assert!((x - 140.0).abs() < f32::EPSILON);
    assert!((y - 220.0).abs() < f32::EPSILON);

    let bottom_right = gpui::point(gpui::px(1250.0), gpui::px(770.0));
    let (clamped_x, clamped_y) = clamp_context_menu_position(bottom_right, viewport, 210.0, 200.0);
    assert!((clamped_x - 1062.0).abs() < f32::EPSILON);
    assert!((clamped_y - 592.0).abs() < f32::EPSILON);

    let top_left = gpui::point(gpui::px(0.0), gpui::px(2.0));
    let (min_x, min_y) = clamp_context_menu_position(top_left, viewport, 210.0, 200.0);
    assert!((min_x - 8.0).abs() < f32::EPSILON);
    assert!((min_y - 8.0).abs() < f32::EPSILON);

    let tiny_viewport = gpui::size(gpui::px(100.0), gpui::px(100.0));
    let (tiny_x, tiny_y) = clamp_context_menu_position(bottom_right, tiny_viewport, 210.0, 200.0);
    assert!((tiny_x - 8.0).abs() < f32::EPSILON);
    assert!((tiny_y - 8.0).abs() < f32::EPSILON);
}

#[test]
fn submenu_position_opens_right_flips_left_and_clamps_vertically() {
    let viewport = gpui::size(gpui::px(1280.0), gpui::px(800.0));
    let (right_x, right_y) =
        clamp_submenu_position(100.0, 120.0, 224.0, 44.0, 216.0, 237.0, viewport);
    assert!((right_x - 322.0).abs() < f32::EPSILON);
    assert!((right_y - 164.0).abs() < f32::EPSILON);

    let (left_x, _) = clamp_submenu_position(1000.0, 120.0, 224.0, 44.0, 216.0, 237.0, viewport);
    assert!((left_x - 786.0).abs() < f32::EPSILON);

    let (_, clamped_y) = clamp_submenu_position(100.0, 700.0, 224.0, 30.0, 216.0, 237.0, viewport);
    assert!((clamped_y - 555.0).abs() < f32::EPSILON);

    let (_, top_y) = clamp_submenu_position(100.0, 0.0, 224.0, 0.0, 216.0, 237.0, viewport);
    assert!((top_y - 8.0).abs() < f32::EPSILON);
}

#[test]
fn editor_menu_geometry_tracks_link_and_table_context() {
    let plain = EditorMenuContext {
        link: LinkActionContext::None,
        table: TableContext::Outside,
        table_selection: false,
        spellcheck_rows: 0,
    };
    assert!((estimate_editor_menu_height(plain) - 303.0).abs() < f32::EPSILON);

    let full = EditorMenuContext {
        link: LinkActionContext::Internal,
        table: TableContext::Inside,
        table_selection: false,
        spellcheck_rows: 0,
    };
    assert!((estimate_editor_menu_height(full) - 420.0).abs() < f32::EPSILON);

    let spelling = EditorMenuContext {
        link: LinkActionContext::None,
        table: TableContext::Outside,
        table_selection: false,
        spellcheck_rows: super::editor_menu::spellcheck_menu_rows(true, 3),
    };
    let selected = EditorMenuContext {
        link: LinkActionContext::None,
        table: TableContext::Inside,
        table_selection: true,
        spellcheck_rows: 0,
    };
    assert!(estimate_editor_menu_height(selected) > estimate_editor_menu_height(plain));
    assert_eq!(super::editor_menu::spellcheck_menu_rows(true, 3), 4);
    assert_eq!(super::editor_menu::spellcheck_menu_rows(true, 0), 2);
    assert_eq!(super::editor_menu::spellcheck_menu_rows(false, 3), 0);
    assert!(estimate_editor_menu_height(spelling) > estimate_editor_menu_height(plain));

    assert_eq!(link_action_context(None), LinkActionContext::None);
    assert_eq!(
        link_action_context(Some("Note#Heading")),
        LinkActionContext::Internal
    );
    assert_eq!(
        link_action_context(Some("https://example.com")),
        LinkActionContext::External
    );
    assert_eq!(
        link_action_context(Some("mailto:user@example.com")),
        LinkActionContext::External
    );
}

#[test]
fn inline_folder_rename_target_resolution() {
    assert_eq!(
        resolve_inline_folder_target("projects/alpha", "beta"),
        Some("projects/beta".to_owned())
    );
    assert_eq!(
        resolve_inline_folder_target("alpha", "beta"),
        Some("beta".to_owned())
    );
    assert_eq!(
        resolve_inline_folder_target("projects/alpha", "/archive/beta/"),
        Some("archive/beta".to_owned())
    );
    assert_eq!(
        resolve_inline_folder_target("projects/alpha", "beta "),
        Some("projects/beta ".to_owned())
    );
    assert_eq!(
        resolve_inline_folder_target("projects/alpha", "alpha"),
        None
    );
    assert_eq!(
        resolve_inline_folder_target("projects/alpha", "projects/alpha"),
        None
    );
    assert_eq!(resolve_inline_folder_target("projects/alpha", "   "), None);
    assert_eq!(resolve_inline_folder_target("projects/alpha", " / "), None);
}

#[test]
fn list_selection_wraps_and_starts_at_the_edges() {
    assert_eq!(step_list_selection(None, 0, FileTreeStep::Next), None);
    assert_eq!(step_list_selection(None, 3, FileTreeStep::Next), Some(0));
    assert_eq!(
        step_list_selection(None, 3, FileTreeStep::Previous),
        Some(2)
    );
    assert_eq!(step_list_selection(Some(2), 3, FileTreeStep::Next), Some(0));
    assert_eq!(
        step_list_selection(Some(0), 3, FileTreeStep::Previous),
        Some(2)
    );
    assert_eq!(step_list_selection(Some(7), 3, FileTreeStep::Next), Some(0));
}

#[test]
fn a_saved_workspace_keeps_the_graph_tab() {
    use painit_core::graph::{GRAPH_VIEW_NOTE_ID, GRAPH_VIEW_TITLE};

    let mut source = Workspace::new();
    let pane = source.focused_pane_id();
    let graph = NoteId::new(GRAPH_VIEW_NOTE_ID).unwrap();
    source
        .open_note_in_pane(pane, graph.clone(), GRAPH_VIEW_TITLE)
        .unwrap();
    let saved = workspace_node_value(source.root());

    let mut restored = Workspace::new();
    let root = restored.focused_pane_id();
    restore_workspace_node(&mut restored, root, &saved).unwrap();
    let tabs: Vec<_> = restored.tabs().collect();
    assert_eq!(tabs.len(), 1);
    let tab = tabs.first().expect("restored graph tab");
    assert_eq!(tab.note(), &graph);
    assert_eq!(tab.title(), GRAPH_VIEW_TITLE);
}

#[test]
fn graph_current_follows_note_and_folder_renames_and_clears_on_delete() {
    use super::graph_actions::{
        cleared_graph_folder_path, cleared_graph_path, remapped_graph_folder_path,
        renamed_graph_path,
    };

    assert_eq!(
        renamed_graph_path("Notes/alpha.md", "Notes/alpha.md", "Archive/alpha.md"),
        "Archive/alpha.md"
    );
    assert_eq!(
        renamed_graph_path("Notes/beta.md", "Notes/alpha.md", "Archive/alpha.md"),
        "Notes/beta.md"
    );
    assert_eq!(cleared_graph_path("Notes/alpha.md", "Notes/alpha.md"), None);
    assert_eq!(
        cleared_graph_path("Notes/beta.md", "Notes/alpha.md"),
        Some("Notes/beta.md".to_owned())
    );
    assert_eq!(
        cleared_graph_folder_path("Notes/sub/alpha.md", "Notes/"),
        None
    );
    assert_eq!(
        cleared_graph_folder_path("Other/alpha.md", "Notes/"),
        Some("Other/alpha.md".to_owned())
    );
    assert_eq!(
        remapped_graph_folder_path("Notes/sub/alpha.md", "Notes/", "Archive/"),
        "Archive/sub/alpha.md"
    );
    assert_eq!(
        remapped_graph_folder_path("Other/alpha.md", "Notes/", "Archive/"),
        "Other/alpha.md"
    );
}

#[test]
fn copy_search_results_covers_all_24_formats() {
    use super::search_actions::{
        CopyEntry, SearchLinkStyle, SearchListPrefix, SearchPathMode, copy_search_text,
    };

    let entries = vec![
        CopyEntry {
            path: "apple.md".into(),
            name: "apple".into(),
        },
        CopyEntry {
            path: "Apple Pie.md".into(),
            name: "Apple Pie".into(),
        },
        CopyEntry {
            path: "notes/banana.md".into(),
            name: "banana".into(),
        },
        CopyEntry {
            path: "mango.md".into(),
            name: "mango".into(),
        },
    ];
    let banana = vec![CopyEntry {
        path: "notes/banana.md".into(),
        name: "banana".into(),
    }];
    let line = |path_mode, link, prefix| copy_search_text(&banana, path_mode, link, prefix);
    assert_eq!(
        line(
            SearchPathMode::NameOnly,
            SearchLinkStyle::None,
            SearchListPrefix::None
        ),
        "banana"
    );
    assert_eq!(
        line(
            SearchPathMode::NameOnly,
            SearchLinkStyle::Wikilink,
            SearchListPrefix::None
        ),
        "[[banana]]"
    );
    assert_eq!(
        line(
            SearchPathMode::NameOnly,
            SearchLinkStyle::Markdown,
            SearchListPrefix::None
        ),
        "[banana](banana)"
    );
    assert_eq!(
        line(
            SearchPathMode::FullPath,
            SearchLinkStyle::None,
            SearchListPrefix::None
        ),
        "notes/banana.md"
    );
    assert_eq!(
        line(
            SearchPathMode::FullPath,
            SearchLinkStyle::Wikilink,
            SearchListPrefix::None
        ),
        "[[notes/banana.md]]"
    );
    assert_eq!(
        line(
            SearchPathMode::FullPath,
            SearchLinkStyle::Markdown,
            SearchListPrefix::None
        ),
        "[banana](notes/banana.md)"
    );
    assert_eq!(
        copy_search_text(
            &entries,
            SearchPathMode::FullPath,
            SearchLinkStyle::Markdown,
            SearchListPrefix::Numbered
        ),
        "1. [apple](apple.md)\n2. [Apple Pie](Apple Pie.md)\n3. [banana](notes/banana.md)\n4. [mango](mango.md)"
    );
    assert_eq!(
        line(
            SearchPathMode::NameOnly,
            SearchLinkStyle::None,
            SearchListPrefix::Dash
        ),
        "- banana"
    );
    assert_eq!(
        line(
            SearchPathMode::NameOnly,
            SearchLinkStyle::None,
            SearchListPrefix::Asterisk
        ),
        "* banana"
    );
    let mut formats = BTreeSet::new();
    for path_mode in [SearchPathMode::NameOnly, SearchPathMode::FullPath] {
        for link in SearchLinkStyle::ALL {
            for prefix in SearchListPrefix::ALL {
                formats.insert(copy_search_text(&banana, path_mode, link, prefix));
            }
        }
    }
    assert_eq!(formats.len(), 24);
}

#[test]
fn search_results_sort_like_obsidian() {
    use std::collections::HashMap;

    use super::search_actions::{SearchSortOrder, search_natural_cmp, sort_search_results};
    use painit_core::{SearchField, SearchResult};

    let result = |title: &str, path: &str| SearchResult {
        id: NoteId::new(path).expect("id"),
        path: path.to_owned(),
        title: title.to_owned(),
        score: 0,
        matched_field: SearchField::Content,
        name_ranges: Vec::new(),
        content_ranges: Vec::new(),
        lines: Vec::new(),
    };
    let mut names = vec![
        "zebra",
        "apple2",
        "Apple Pie",
        "kiwi",
        "9 needle",
        "apple",
        "mango",
        "_needle",
        "banana",
        "apple10",
    ];
    names.sort_by(|left, right| search_natural_cmp(left, right));
    assert_eq!(
        names,
        vec![
            "_needle",
            "9 needle",
            "apple",
            "Apple Pie",
            "apple2",
            "apple10",
            "banana",
            "kiwi",
            "mango",
            "zebra",
        ]
    );
    let mut results = vec![
        result("apple", "apple.md"),
        result("apple", "notes/apple.md"),
        result("Apple Pie", "Apple Pie.md"),
        result("apple2", "apple2.md"),
        result("apple10", "apple10.md"),
        result("_needle", "_needle.md"),
        result("9 needle", "9 needle.md"),
    ];
    sort_search_results(&mut results, SearchSortOrder::FileNameAsc, &HashMap::new());
    let titles: Vec<&str> = results.iter().map(|hit| hit.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "_needle",
            "9 needle",
            "apple",
            "apple",
            "Apple Pie",
            "apple2",
            "apple10"
        ]
    );
    assert_eq!(
        results.get(2).map(|hit| hit.path.as_str()),
        Some("notes/apple.md")
    );
    sort_search_results(&mut results, SearchSortOrder::FileNameDesc, &HashMap::new());
    let titles: Vec<&str> = results.iter().map(|hit| hit.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "apple10",
            "apple2",
            "Apple Pie",
            "apple",
            "apple",
            "9 needle",
            "_needle"
        ]
    );
    assert_eq!(
        results.get(3).map(|hit| hit.path.as_str()),
        Some("notes/apple.md")
    );
    let times = HashMap::from([
        ("apple.md".to_owned(), (30, 1)),
        ("notes/apple.md".to_owned(), (10, 3)),
        ("Apple Pie.md".to_owned(), (20, 2)),
        ("apple2.md".to_owned(), (40, 4)),
        ("apple10.md".to_owned(), (50, 5)),
        ("_needle.md".to_owned(), (60, 6)),
        ("9 needle.md".to_owned(), (70, 7)),
    ]);
    sort_search_results(&mut results, SearchSortOrder::ModifiedNewest, &times);
    assert_eq!(
        results.first().map(|hit| hit.path.as_str()),
        Some("9 needle.md")
    );
    assert_eq!(
        results.get(6).map(|hit| hit.path.as_str()),
        Some("notes/apple.md")
    );
    sort_search_results(&mut results, SearchSortOrder::CreatedOldest, &times);
    assert_eq!(
        results.first().map(|hit| hit.path.as_str()),
        Some("apple.md")
    );
    assert_eq!(
        results.get(6).map(|hit| hit.path.as_str()),
        Some("9 needle.md")
    );
}

#[gpui::test]
fn new_folder_creates_untitled_and_starts_inline_rename(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{InlineRename, InlineRenameLocation, Overlay, WorkspaceView};

    let (memory, session) =
        session_with(&[("notes/alpha.md", "# Alpha\n")], VaultSettings::default());
    memory.seed_existing_folder("notes/Untitled");
    memory.seed_attachment("notes/Untitled 1/pic.png", b"png");
    let backend: std::sync::Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.create_folder_and_rename(Some("notes".to_owned()), cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.created_folders(),
        vec!["notes/Untitled 2".to_owned()]
    );
    view.read_with(cx, |view, _| {
        assert!(view.created_folders.contains("notes/Untitled 2"));
        assert!(view.expanded_folders.contains("notes"));
        assert_eq!(
            view.inline_rename,
            Some(InlineRename::Folder {
                path: "notes/Untitled 2".to_owned(),
            })
        );
    });
    view.update(cx, |view, cx| {
        view.commit_inline_rename("Renamed?", cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.renamed_folders().len(), 0);
    view.read_with(cx, |view, _| {
        assert!(view.status.contains("invalid name"), "{}", view.status);
        assert_eq!(view.inline_rename, None);
    });
    view.update(cx, |view, cx| {
        view.start_inline_rename_folder("notes/Untitled 2".to_owned(), cx);
    });
    view.update(cx, |view, cx| {
        view.commit_inline_rename("Renamed ", cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.renamed_folders().len(), 0);
    view.read_with(cx, |view, _| {
        assert!(view.status.contains("dot or space"), "{}", view.status);
    });
    view.update(cx, |view, cx| {
        let note = painit_core::NoteId::new("notes/alpha.md").expect("note id");
        view.start_inline_rename_note(note, InlineRenameLocation::FileTree, cx);
    });
    view.update(cx, |view, cx| {
        view.commit_inline_rename("alpha ", cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.note("notes/alpha.md").as_deref(), Some("# Alpha\n"));
    view.read_with(cx, |view, _| {
        assert!(view.status.contains("dot or space"), "{}", view.status);
    });
}

#[gpui::test]
fn new_canvas_and_base_are_created_in_the_selected_folder(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::Canvas;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{ExternalKind, Overlay, WorkspaceView};

    let (memory, session) =
        session_with(&[("notes/alpha.md", "# Alpha\n")], VaultSettings::default());
    let backend: std::sync::Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.create_external_in_folder(ExternalKind::Canvas, Some("notes".to_owned()), cx);
    });
    cx.run_until_parked();
    let canvas = memory
        .attachment("notes/Untitled.canvas")
        .expect("canvas file written");
    assert_eq!(
        String::from_utf8(canvas).expect("canvas text"),
        Canvas::default().to_json()
    );
    view.update(cx, |view, cx| {
        view.create_external_in_folder(ExternalKind::Bases, Some("notes".to_owned()), cx);
    });
    cx.run_until_parked();
    assert!(
        memory
            .attachment_paths()
            .contains(&"notes/Untitled.base".to_owned())
    );
    assert!(
        memory
            .attachment("notes/Untitled.base")
            .is_some_and(|bytes| bytes.is_empty())
    );
    view.read_with(cx, |view, _| {
        assert!(view.expanded_folders.contains("notes"));
        assert!(
            view.session
                .active_note()
                .is_some_and(|note| note.as_str() == "notes/Untitled.base")
        );
    });
}

#[gpui::test]
fn auto_reveal_expands_ancestors_and_toggle_disables_it(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::NoteId;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, WorkspaceView};

    let (memory, mut session) = session_with(
        &[
            ("projects/alpha.md", "# Alpha\n"),
            ("other.md", "# Other\n"),
        ],
        VaultSettings::default(),
    );
    let note = NoteId::new("projects/alpha.md").expect("note id");
    let tab = session.open_note(note).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.refresh_sidebar_cache();
        cx.notify();
    });
    view.read_with(cx, |view, _| {
        assert!(view.expanded_folders.contains("projects"));
        assert!(view.pending_file_tree_scroll.is_none());
        assert_eq!(
            view.file_selection.as_ref().map(NoteId::as_str),
            Some("projects/alpha.md")
        );
    });

    view.update(cx, |view, cx| {
        view.session.close_tab(tab).expect("close active tab");
        view.refresh_sidebar_cache();
        cx.notify();
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.revealed_active_note, None);
    });
    view.update(cx, |view, cx| {
        view.expanded_folders.clear();
        view.folder_state_version = view.folder_state_version.wrapping_add(1);
        let note = NoteId::new("projects/alpha.md").expect("note id");
        view.session.open_note(note).expect("reopen note");
        view.refresh_sidebar_cache();
        cx.notify();
    });
    view.read_with(cx, |view, _| {
        assert!(view.expanded_folders.contains("projects"));
    });

    view.update(cx, |view, cx| {
        view.auto_reveal_active_file = false;
        view.expanded_folders.clear();
        view.folder_state_version = view.folder_state_version.wrapping_add(1);
        view.revealed_active_note = None;
        view.file_selection = None;
        view.refresh_sidebar_cache();
        cx.notify();
    });
    view.read_with(cx, |view, _| {
        assert!(!view.expanded_folders.contains("projects"));
    });

    view.update(cx, |view, cx| {
        view.expand_all_folders(cx);
    });
    view.read_with(cx, |view, _| {
        assert!(view.expanded_folders.contains("projects"));
    });
    view.update(cx, |view, cx| {
        view.collapse_all_folders(cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.expanded_folders.len(), 0);
    });
}

#[gpui::test]
fn search_in_folder_scopes_sidebar_hits(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, WorkspaceView};

    let (memory, session) = session_with(
        &[
            ("notes/alpha.md", "needle"),
            ("notes/sub/beta.md", "needle"),
            ("other/gamma.md", "needle"),
        ],
        VaultSettings::default(),
    );
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.search_query = "needle".to_owned();
        view.search_in_folder("notes", cx);
        view.refresh_sidebar_cache();
        cx.notify();
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.search_folder.as_deref(), Some("notes"));
        let mut paths: Vec<String> = view
            .sidebar_cache
            .search
            .hits
            .iter()
            .map(|hit| hit.path.clone())
            .collect();
        paths.sort();
        assert_eq!(paths, vec!["notes/alpha.md", "notes/sub/beta.md"]);
    });
}

#[gpui::test]
fn open_default_and_show_explorer_delegate_to_backend(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, WorkspaceView};

    let (memory, session) =
        session_with(&[("notes/alpha.md", "# Alpha\n")], VaultSettings::default());
    let backend: std::sync::Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.open_path_in_default_app("notes/alpha.md", cx);
        view.show_path_in_system_explorer("notes", cx);
    });
    cx.run_until_parked();
    assert_eq!(memory.opened_default(), vec!["notes/alpha.md".to_owned()]);
    assert_eq!(memory.shown_explorer(), vec!["notes".to_owned()]);
}

#[test]
fn download_attachments_command_is_registered() {
    assert_eq!(
        core_command_for("editor:download-attachments"),
        Some(super::CoreCommand::DownloadAttachments)
    );
}

#[gpui::test]
fn download_attachments_saves_remote_files_and_rewrites_links(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::NoteId;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{EditorSyncMode, Overlay, WorkspaceView};

    let source =
        "![Photo](https://example.com/photo.png)\n[Report](https://example.com/files/report.pdf)\n";
    let (memory, mut session) =
        session_with(&[("notes/alpha.md", source)], VaultSettings::default());
    memory.seed_download(
        "https://example.com/photo.png",
        b"photo-bytes",
        Some("image/png"),
    );
    memory.seed_download(
        "https://example.com/files/report.pdf",
        b"pdf-bytes",
        Some("application/pdf"),
    );
    let note = NoteId::new("notes/alpha.md").expect("note id");
    let _tab = session.open_note(note.clone()).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
    });
    view.update(cx, WorkspaceView::download_attachments);
    cx.run_until_parked();
    assert_eq!(
        memory.attachment("photo.png").as_deref(),
        Some(b"photo-bytes".as_slice())
    );
    assert_eq!(
        memory.attachment("report.pdf").as_deref(),
        Some(b"pdf-bytes".as_slice())
    );
    view.read_with(cx, |view, cx| {
        let content = view.editor.read(cx).content().to_owned();
        assert!(!content.contains("https://"), "{content}");
        assert!(content.contains("photo.png"), "{content}");
        assert!(content.contains("report.pdf"), "{content}");
        assert!(view.status.contains("2 attachments"), "{}", view.status);
    });
}

#[gpui::test]
fn download_attachments_keeps_links_when_a_download_fails(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::NoteId;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{EditorSyncMode, Overlay, WorkspaceView};

    let source = "![Photo](https://example.com/missing.png)\n";
    let (memory, mut session) =
        session_with(&[("notes/alpha.md", source)], VaultSettings::default());
    memory.seed_download_error("https://example.com/missing.png", "server answered 404");
    let note = NoteId::new("notes/alpha.md").expect("note id");
    let _tab = session.open_note(note.clone()).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
    });
    view.update(cx, WorkspaceView::download_attachments);
    cx.run_until_parked();
    assert_eq!(memory.attachment_paths().len(), 0);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.editor.read(cx).content(), source);
        assert!(view.status.contains("404"), "{}", view.status);
    });
}

#[gpui::test]
fn download_attachments_rewrites_links_in_the_note_after_it_becomes_inactive(
    cx: &mut gpui::TestAppContext,
) {
    use painit_core::NoteId;

    use crate::workspace_view::WorkspaceView;

    let source = "![Photo](https://example.com/photo.png)\n";
    let (memory, view) = workspace_with(
        cx,
        &[("notes/alpha.md", source), ("notes/beta.md", "# Beta\n")],
    );
    memory.seed_download(
        "https://example.com/photo.png",
        b"photo-bytes",
        Some("image/png"),
    );
    view.update(cx, WorkspaceView::download_attachments);
    view.update(cx, |view, cx| {
        let beta = NoteId::new("notes/beta.md").expect("beta id");
        view.open_note_in_new_tab(beta, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.attachment("photo.png").as_deref(),
        Some(b"photo-bytes".as_slice())
    );
    let saved = memory.note("notes/alpha.md").expect("saved note");
    assert!(!saved.contains("https://"), "{saved}");
    assert!(saved.contains("photo.png"), "{saved}");
    view.read_with(cx, |view, _| {
        assert!(
            view.status.contains("Downloaded 1 attachment"),
            "{}",
            view.status
        );
    });
}

#[gpui::test]
fn download_attachments_reports_a_conflict_when_the_inactive_note_changed(
    cx: &mut gpui::TestAppContext,
) {
    use painit_core::{NoteContent, NoteId, NotePath};

    use crate::backend::UiBackend;
    use crate::workspace_view::WorkspaceView;

    let source = "![Photo](https://example.com/photo.png)\n";
    let (memory, view) = workspace_with(
        cx,
        &[("notes/alpha.md", source), ("notes/beta.md", "# Beta\n")],
    );
    memory.seed_download(
        "https://example.com/photo.png",
        b"photo-bytes",
        Some("image/png"),
    );
    view.update(cx, WorkspaceView::download_attachments);
    memory
        .write_note(
            std::path::Path::new("/mock-vault"),
            &NotePath::parse("notes/alpha.md").expect("note path"),
            &NoteContent::new("# Changed on disk\n"),
        )
        .expect("external write");
    view.update(cx, |view, cx| {
        let beta = NoteId::new("notes/beta.md").expect("beta id");
        view.open_note_in_new_tab(beta, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        memory.note("notes/alpha.md").as_deref(),
        Some("# Changed on disk\n")
    );
    view.read_with(cx, |view, _| {
        assert!(view.status.contains("changed on disk"), "{}", view.status);
    });
}

#[gpui::test]
fn download_attachments_aborts_when_the_vault_changes(cx: &mut gpui::TestAppContext) {
    use std::collections::BTreeMap;

    use painit_core::{
        CacheLoadStats, Document, Note, NoteContent, NotePath, Vault, VaultId, VaultIndex,
    };

    use crate::backend::{PluginCatalog, VaultSettings};
    use crate::session::VaultSnapshot;
    use crate::workspace_view::WorkspaceView;

    let source = "![Photo](https://example.com/photo.png)\n";
    let (memory, view) = workspace_with(cx, &[("notes/alpha.md", source)]);
    memory.seed_download(
        "https://example.com/photo.png",
        b"photo-bytes",
        Some("image/png"),
    );
    view.update(cx, WorkspaceView::download_attachments);
    view.update(cx, |view, _| {
        let mut index = VaultIndex::new();
        let path = NotePath::parse("notes/alpha.md").expect("note path");
        let content = NoteContent::new(source);
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path, content);
        index.upsert_note(&note, &document).expect("index note");
        let vault = Vault::new(
            VaultId::new("vault:other").expect("vault id"),
            std::path::PathBuf::from("/mock-vault-other"),
        )
        .expect("vault");
        view.session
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
            .expect("apply snapshot");
    });
    cx.run_until_parked();
    assert!(memory.attachment_paths().is_empty());
    view.read_with(cx, |view, _| {
        assert!(view.status.contains("vault changed"), "{}", view.status);
    });
}

#[gpui::test]
fn backlink_pane_state_and_document_toggle_persist(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{NotePane, WorkspaceView};

    let (memory, mut session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
    let note = NoteId::new("note.md").expect("note id");
    let _tab = session.open_note(note.clone()).expect("open note");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    view.update(cx, |view, cx| {
        view.show_note_pane(NotePane::Backlinks, cx);
        view.toggle_backlink_context(cx);
        view.cycle_backlink_sort(cx);
        view.backlink_state.show_search = true;
    });
    view.update(cx, WorkspaceView::save_workspace_state);
    view.read_with(cx, |view, _cx| {
        let workspace = view
            .session
            .vault_settings()
            .and_then(|settings| settings.workspace.as_ref())
            .expect("workspace state");
        let pane = workspace.pane("backlinks").expect("backlinks pane");
        assert_eq!(pane.extra_context, Some(true));
        assert_eq!(pane.sort_order.as_deref(), Some("alphabeticalReverse"));
        assert_eq!(pane.show_search, Some(true));
    });

    view.update(cx, WorkspaceView::toggle_backlinks_in_document);
    view.update(cx, WorkspaceView::save_workspace_state);
    view.read_with(cx, |view, cx| {
        assert!(view.doc_backlinks_shown(&note));
        let workspace = view
            .session
            .vault_settings()
            .and_then(|settings| settings.workspace.as_ref())
            .expect("workspace state");
        let state = workspace
            .pane("document:note.md")
            .expect("document pane state");
        assert_eq!(state.shown, Some(true));
        let _ = cx;
    });
}

#[gpui::test]
fn properties_pane_edit_commits_through_the_editor_in_reading_view(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;
    use painit_core::ViewMode;

    let source = "---\nstatus: draft\ncount: 1\n---\nbody\n";
    let (memory, mut session) = session_with(&[("note.md", source)], VaultSettings::default());
    let note = NoteId::new("note.md").expect("note id");
    let tab = session.open_note(note.clone()).expect("open note");
    if let Some(tab) = session.workspace_mut().tab_mut(tab) {
        tab.set_view(ViewMode::Preview);
    }
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.loaded_note = Some(note.clone());
        view.editor.update(cx, |editor, cx| {
            editor.set_content(source.to_owned(), cx);
        });
        view
    });
    view.update(cx, |view, cx| {
        view.property_edit = Some(value_edit("note.md", "status", "text", "draft"));
        view.commit_property_edit("done", cx);
    });
    view.read_with(cx, |view, cx| {
        let content = view.editor.read(cx).content().to_owned();
        assert!(content.contains("status: done"), "{content}");
        assert!(content.contains("count: 1"), "{content}");
        let saved = view.session.note_content(&note).unwrap_or_default();
        assert!(saved.contains("status: done"), "{saved}");
        assert_eq!(view.status, "Unsaved changes");
    });
}

#[gpui::test]
fn mention_link_rewrites_the_unlinked_mention_in_the_active_note(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let source = "# Alpha\n\nSee Beta here.\n";
    let (memory, mut session) = session_with(
        &[("alpha.md", source), ("Beta.md", "# Beta\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").expect("alpha");
    let beta = NoteId::new("Beta.md").expect("beta");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.loaded_note = Some(alpha.clone());
        view.editor.update(cx, |editor, cx| {
            editor.set_content(source.to_owned(), cx);
        });
        view
    });
    let start = source.find("Beta").expect("beta mention");
    view.update(cx, |view, cx| {
        view.link_mention(
            alpha.clone(),
            beta.clone(),
            start..start + "Beta".len(),
            "Beta".to_owned(),
            cx,
        );
    });
    view.read_with(cx, |view, cx| {
        let content = view.editor.read(cx).content().to_owned();
        assert_eq!(content, "# Alpha\n\nSee [[Beta]] here.\n");
    });
}

#[gpui::test]
fn mention_link_escapes_its_pipe_inside_a_table_cell(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let source = "| Task | Owner |\n| --- | --- |\n| plan | me |\n";
    let (memory, mut session) = session_with(
        &[("alpha.md", source), ("Plan.md", "# Plan\n")],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").expect("alpha");
    let plan = NoteId::new("Plan.md").expect("plan");
    let _tab = session.open_note(alpha.clone()).expect("open alpha");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.loaded_note = Some(alpha.clone());
        view.editor.update(cx, |editor, cx| {
            editor.set_content(source.to_owned(), cx);
        });
        view
    });
    let start = source.find("plan").expect("plan mention");
    view.update(cx, |view, cx| {
        view.link_mention(
            alpha.clone(),
            plan.clone(),
            start..start + "plan".len(),
            "plan".to_owned(),
            cx,
        );
    });
    view.read_with(cx, |view, cx| {
        let content = view.editor.read(cx).content().to_owned();
        assert_eq!(
            content,
            "| Task | Owner |\n| --- | --- |\n| [[Plan\\|plan]] | me |\n"
        );
        let at = painit_core::text::table::table_at(&content, content.find("[[").unwrap_or(0))
            .expect("the row is still a table");
        assert_eq!(at.table.columns(), 2);
    });
}

#[gpui::test]
fn mention_link_escapes_the_pipe_it_writes_to_another_note(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let source = "| Task | Owner |\n| --- | --- |\n| plan | me |\n";
    let (memory, mut session) = session_with(
        &[
            ("alpha.md", source),
            ("Beta.md", "# Beta\n"),
            ("Plan.md", "# Plan\n"),
        ],
        VaultSettings::default(),
    );
    let alpha = NoteId::new("alpha.md").expect("alpha");
    let beta = NoteId::new("Beta.md").expect("beta");
    let plan = NoteId::new("Plan.md").expect("plan");
    let _tab = session.open_note(beta.clone()).expect("open beta");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.loaded_note = Some(beta.clone());
        view
    });
    let start = source.find("plan").expect("plan mention");
    view.update(cx, |view, cx| {
        view.link_mention(
            alpha.clone(),
            plan.clone(),
            start..start + "plan".len(),
            "plan".to_owned(),
            cx,
        );
    });
    let written = view.read_with(cx, |view, _| {
        view.session
            .note_content(&alpha)
            .map(str::to_owned)
            .unwrap_or_default()
    });
    assert_eq!(
        written,
        "| Task | Owner |\n| --- | --- |\n| [[Plan\\|plan]] | me |\n"
    );
}
