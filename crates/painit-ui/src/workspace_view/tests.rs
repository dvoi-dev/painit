#![allow(
    clippy::assert_is_empty,
    clippy::indexing_slicing,
    clippy::redundant_closure_for_method_calls,
    reason = "tests index fixed fixtures and assert on small collections"
)]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use painit_core::{PluginId, SplitAxis, Tab, ViewMode, Workspace};

use super::editor_menu::{
    EditorMenuContext, LinkActionContext, TableContext, clamp_submenu_position,
    estimate_editor_menu_height, link_action_context,
};
use super::file_tree::{FileSortOrder, build_file_tree_rows_sorted, natural_cmp};
use super::helpers::{
    ActiveTabPin, BookmarkTarget, encode_uri_component, fuzzy_score, looks_like_date,
    obsidian_open_url, resolve_bookmark_target, resolve_open_target, safe_web_url, subpath_line,
    system_path,
};
use super::keybinding_actions::{SuggestionStep, editor_fallback_action, editor_vertical_action};

use super::{
    CoreCommand, DialogMode, ExternalKind, FileTreeCacheKey, FileTreeRow, FileTreeStep,
    FocusTarget, IndexCacheKey, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, NoteId, NotePath, OpenTarget,
    Overlay, PaletteAction, PaletteCacheKey, PaletteEntry, PaletteMode, SearchCacheKey,
    SidebarEdge, SuggestAcceptKind, VaultCacheKey, build_file_tree_rows,
    clamp_context_menu_position, clamp_sidebar_width, collect_preview_notes, core_command_for,
    external_kind, focus_target_for_view, has_markdown_extension, is_hidden_vault_path,
    overlay_focus_target, plugin_input_value_changed, plugin_panel_epoch_matches,
    prune_plugin_input_maps, rank_command_entries, resized_sidebar_width, resolve_file_selection,
    resolve_inline_folder_target, restore_workspace_node, status_statistics_labels,
    step_list_selection, workspace_node_value,
};

#[test]
fn pinned_active_tabs_open_files_in_a_new_tab() {
    assert_eq!(
        resolve_open_target(OpenTarget::ActiveTab, ActiveTabPin::Pinned),
        OpenTarget::NewTab
    );
    assert_eq!(
        resolve_open_target(OpenTarget::ActiveTab, ActiveTabPin::Unpinned),
        OpenTarget::ActiveTab
    );
    assert_eq!(
        resolve_open_target(OpenTarget::NewTab, ActiveTabPin::Unpinned),
        OpenTarget::NewTab
    );
}

#[test]
fn inactive_suggestion_keys_dispatch_real_editor_actions() {
    use crate::text_area::{InsertNewline, InsertTab, MoveDown, MoveUp};

    assert!(editor_fallback_action(SuggestAcceptKind::Whole).partial_eq(&InsertNewline));
    assert!(editor_fallback_action(SuggestAcceptKind::Typed).partial_eq(&InsertNewline));
    assert!(editor_fallback_action(SuggestAcceptKind::Inside).partial_eq(&InsertTab));
    assert!(editor_vertical_action(SuggestionStep::Up).partial_eq(&MoveUp));
    assert!(editor_vertical_action(SuggestionStep::Down).partial_eq(&MoveDown));
}

#[test]
fn app_editor_options_include_chrome_live_preview_and_folds() {
    use super::EditorOptions;
    use painit_core::settings::AppConfig;

    let app = AppConfig {
        use_tab: Some(true),
        vim_mode: Some(true),
        auto_pair_brackets: Some(false),
        show_line_number: Some(true),
        show_indent_guide: Some(false),
        right_to_left: Some(true),
        live_preview: Some(false),
        fold_heading: Some(false),
        fold_indent: Some(false),
        ..AppConfig::default()
    };
    let options = EditorOptions::from_app(Some(&app));
    assert_eq!(options.indent, "\t");
    assert!(options.vim);
    assert!(!options.pairing.brackets);
    assert!(options.pairing.markdown);
    assert!(options.chrome.line_numbers);
    assert!(!options.chrome.indent_guides);
    assert!(options.chrome.right_to_left);
    assert!(!options.live_preview);
    assert!(!options.folds.headings);
    assert!(!options.folds.lists);

    let defaults = EditorOptions::from_app(None);
    assert_eq!(defaults.indent, "    ");
    assert!(!defaults.live_preview);
    assert!(defaults.pairing.brackets && defaults.pairing.markdown);
    assert!(defaults.folds.headings && defaults.folds.lists);
}

#[test]
fn bookmarks_resolve_every_kind_to_an_open_action() {
    use painit_core::Bookmark;

    assert_eq!(
        resolve_bookmark_target(&Bookmark::file("Notes/Plan.md", Some("#Goals"), None, 1)),
        BookmarkTarget::File {
            path: "Notes/Plan.md".into(),
            subpath: Some("#Goals".into()),
        }
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::file("Notes/Plan.md#Goals", None, None, 1)),
        BookmarkTarget::File {
            path: "Notes/Plan.md".into(),
            subpath: Some("#Goals".into()),
        }
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::file("Board.canvas", None, None, 1)),
        BookmarkTarget::File {
            path: "Board.canvas".into(),
            subpath: None,
        }
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::website("https://example.com", None, 1)),
        BookmarkTarget::Url {
            url: "https://example.com".into(),
        }
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::website("javascript:alert(1)", None, 1)),
        BookmarkTarget::Invalid("Bookmark URL is invalid")
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::folder("sub/dir", None, 1)),
        BookmarkTarget::Folder {
            path: "sub/dir".into(),
        }
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::graph("Graph", serde_json::json!({}), 1)),
        BookmarkTarget::Graph
    );
    assert_eq!(
        resolve_bookmark_target(&Bookmark::search("tag:p", None, 1)),
        BookmarkTarget::Search {
            query: "tag:p".into(),
        }
    );
    assert!(safe_web_url("file:///etc/passwd").is_none());
}

#[test]
fn subpaths_resolve_to_heading_and_block_lines() {
    let content = "# Title\n\nBody\n\n## Goals\n\ntext ^blk\n";
    assert_eq!(subpath_line(content, "#Goals"), Some(5));
    assert_eq!(subpath_line(content, "#Title#Goals"), Some(5));
    assert_eq!(subpath_line(content, "#^blk"), Some(7));
    assert_eq!(subpath_line(content, "#Missing"), None);
    assert_eq!(subpath_line(content, "#"), None);
}

#[test]
fn git_commands_open_the_git_manager_modal() {
    assert_eq!(core_command_for("git:open"), Some(CoreCommand::OpenGit));
    assert_eq!(
        core_command_for("git:show-file-history"),
        Some(CoreCommand::GitFileHistory)
    );
    assert_eq!(core_command_for("git:init"), Some(CoreCommand::GitInit));
    assert_eq!(core_command_for("git:commit"), Some(CoreCommand::GitCommit));
    assert_eq!(
        overlay_focus_target(&Overlay::Git),
        Some(FocusTarget::Workspace)
    );
}

#[gpui::test]
fn queued_conflicts_collapse_per_note_and_drop_stale_ones(cx: &mut gpui::TestAppContext) {
    use crate::session::{ConflictKind, ConflictNotice};
    use painit_core::ContentDigest;

    let notice = |note: &NoteId, kind: ConflictKind, observed: &[u8]| ConflictNotice {
        note: note.clone(),
        path: note.as_str().to_owned(),
        kind,
        expected: ContentDigest::of(b"old"),
        observed: ContentDigest::of(observed),
    };
    let (_memory, view) = workspace_with(cx, &[("a.md", "a\n"), ("b.md", "b\n")]);
    let a = NoteId::new("a.md").expect("a");
    let b = NoteId::new("b.md").expect("b");
    view.update(cx, |view, cx| {
        view.session.set_note_content(&a, "a edited\n".to_owned());
        view.session.set_note_content(&b, "b edited\n".to_owned());

        view.queue_conflict(notice(&a, ConflictKind::Modified, b"one"), cx);
        assert_eq!(
            view.conflict,
            Some(notice(&a, ConflictKind::Modified, b"one"))
        );
        // A later change to the shown note replaces the notice in place.
        view.queue_conflict(notice(&a, ConflictKind::Deleted, b"two"), cx);
        assert_eq!(
            view.conflict,
            Some(notice(&a, ConflictKind::Deleted, b"two"))
        );
        assert!(view.pending_conflicts.is_empty());

        // A second note waits once, with the newest kind and digests.
        view.queue_conflict(notice(&b, ConflictKind::Modified, b"first"), cx);
        view.queue_conflict(notice(&b, ConflictKind::Deleted, b"second"), cx);
        assert_eq!(view.pending_conflicts.len(), 1);
        assert_eq!(
            view.pending_conflicts.front(),
            Some(&notice(&b, ConflictKind::Deleted, b"second"))
        );

        // Resolving the first dialog and discarding the queued note drops its
        // notice: it has neither a dirty draft nor an index entry.
        view.session.discard_draft(&b);
        let removed =
            view.session
                .apply_external_changes(vec![painit_core::VaultChange::Removed {
                    path: NotePath::parse("b.md").expect("path"),
                }]);
        assert!(removed.removed.contains(&b));
        view.queue_conflict(notice(&a, ConflictKind::Modified, b"three"), cx);
        assert!(view.pending_conflicts.is_empty());
        assert_eq!(
            view.conflict,
            Some(notice(&a, ConflictKind::Modified, b"three"))
        );
        // An incoming notice for a note that is gone is not queued either.
        let gone = NoteId::new("gone.md").expect("gone");
        view.queue_conflict(notice(&gone, ConflictKind::Modified, b"gone"), cx);
        assert!(view.pending_conflicts.is_empty());
        assert_eq!(
            view.conflict,
            Some(notice(&a, ConflictKind::Modified, b"three"))
        );
    });
}

#[test]
fn audio_pdf_and_tab_close_commands_map_to_core_actions() {
    assert_eq!(
        core_command_for("audio-recorder:start"),
        Some(CoreCommand::AudioRecordStart)
    );
    assert_eq!(
        core_command_for("audio-recorder:stop"),
        Some(CoreCommand::AudioRecordStop)
    );
    assert_eq!(
        core_command_for("workspace:export-pdf"),
        Some(CoreCommand::ExportPdf)
    );
    assert_eq!(
        core_command_for("painit:export-html"),
        Some(CoreCommand::ExportHtml)
    );
    assert_eq!(
        core_command_for("painit:backup-vault"),
        Some(CoreCommand::BackupVault)
    );
    assert_eq!(
        core_command_for("painit:restore-backup"),
        Some(CoreCommand::RestoreBackup)
    );
    assert_eq!(
        core_command_for("painit:export-vault-html"),
        Some(CoreCommand::ExportVaultHtml)
    );
    assert_eq!(
        core_command_for("painit:web-clip"),
        Some(CoreCommand::WebClip)
    );
    assert_eq!(
        core_command_for("outgoing-links:open-for-current"),
        Some(CoreCommand::ShowOutgoing)
    );
    assert_eq!(
        core_command_for("painit:show-local-graph"),
        Some(CoreCommand::ShowLocalGraph)
    );
    assert_eq!(
        core_command_for("workspace:close-others"),
        Some(CoreCommand::CloseOtherTabs)
    );
    assert_eq!(
        core_command_for("workspace:close-tab-group"),
        Some(CoreCommand::CloseTabGroup)
    );
    assert_eq!(
        core_command_for("workspace:close-others-tab-group"),
        Some(CoreCommand::CloseOthersInGroup)
    );
    assert_eq!(
        core_command_for("graph:animate"),
        Some(CoreCommand::GraphAnimate)
    );
    assert_eq!(
        core_command_for("graph:open-local"),
        Some(CoreCommand::GraphOpenLocal)
    );
}

#[gpui::test]
fn audio_recorder_saves_wav_attachment_and_embeds_it(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    memory.set_audio_recording_data(b"RIFFfake-wav");
    view.update(cx, |view, cx| {
        view.start_audio_recording(cx);
        assert!(
            view.status.starts_with("Recording audio"),
            "{}",
            view.status
        );
        assert!(view.audio.target.is_some());
    });
    view.update(cx, super::WorkspaceView::stop_audio_recording);
    cx.run_until_parked();
    let paths = memory.attachment_paths();
    let [path] = paths.as_slice() else {
        unreachable!("one recording, got {paths:?}");
    };
    assert!(path.ends_with(".wav"), "{path}");
    assert!(path.contains("Recording "), "{path}");
    assert_eq!(
        memory.attachment(path).as_deref(),
        Some(b"RIFFfake-wav".as_slice())
    );
    view.update(cx, |view, cx| {
        let note = NoteId::new("alpha.md").expect("note id");
        let embed = view.session.attachment_embed(&note, path);
        assert!(view.editor.read(cx).content().contains(&embed));
    });
}

#[gpui::test]
fn closing_a_tab_or_switching_vault_stops_embedded_audio(cx: &mut gpui::TestAppContext) {
    use crate::audio_view::AudioPlayerView;
    use crate::backend::UiBackend as _;
    use crate::theme::Theme;
    use gpui::AppContext as _;
    use std::path::PathBuf;
    use std::sync::Arc;

    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    let note = NoteId::new("alpha.md").expect("note id");
    let audio_path = PathBuf::from("/mock-vault/sound.wav");
    let backend: Arc<dyn crate::backend::UiBackend> = memory.clone();
    let start_player = |view: &mut super::WorkspaceView,
                        cx: &mut gpui::Context<super::WorkspaceView>| {
        let entity = cx.new(|cx| {
            AudioPlayerView::new(
                cx,
                Arc::clone(&backend),
                audio_path.clone(),
                Theme::default(),
            )
        });
        entity.update(cx, |player, cx| player.toggle(cx));
        view.audio_players
            .borrow_mut()
            .insert((note.clone(), "sound.wav".to_owned()), entity);
    };

    view.update(cx, |view, cx| {
        start_player(view, cx);
        assert!(
            memory.audio_playback().expect("status").is_some(),
            "the card starts playing"
        );
        let tab = view.session.workspace().focused_tab().expect("tab").id();
        view.close_tab(tab, &note, cx);
        assert!(
            memory.audio_playback().expect("status").is_none(),
            "closing the tab stops playback"
        );
        assert!(view.audio_players.borrow().is_empty());
    });

    view.update(cx, |view, cx| {
        view.session.open_note(note.clone()).expect("reopen tab");
        start_player(view, cx);
        assert!(memory.audio_playback().expect("status").is_some());
        view.start_open_vault(PathBuf::from("/mock-vault-two"), cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.audio_players.borrow().is_empty());
    });
    assert!(
        memory.audio_playback().expect("status").is_none(),
        "switching vault stops playback"
    );
}

#[gpui::test]
fn export_pdf_writes_a_pdf_beside_the_active_note(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\nBody\n")]);
    view.update(cx, super::WorkspaceView::export_active_pdf);
    cx.run_until_parked();
    assert_eq!(memory.attachment_paths(), vec!["alpha.pdf".to_owned()]);
    let bytes = memory.attachment("alpha.pdf").expect("pdf bytes");
    assert!(String::from_utf8_lossy(&bytes).starts_with("%PDF-1.4"));
    view.update(cx, |view, _cx| {
        assert!(view.status.starts_with("Exported "), "{}", view.status);
    });
}

#[gpui::test]
fn export_html_writes_an_html_file_beside_the_active_note(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\nBody\n")]);
    view.update(cx, super::WorkspaceView::export_active_html);
    cx.run_until_parked();
    assert_eq!(memory.attachment_paths(), vec!["alpha.html".to_owned()]);
    let bytes = memory.attachment("alpha.html").expect("html bytes");
    let html = String::from_utf8(bytes).expect("html should be UTF-8");
    assert!(html.starts_with("<!DOCTYPE html>"), "{html}");
    assert!(html.contains("<h1>Alpha</h1>"), "{html}");
    assert!(html.contains("<p>Body</p>"), "{html}");
    view.update(cx, |view, _cx| {
        assert_eq!(view.status, "Exported alpha.html");
    });
}

#[gpui::test]
fn web_clip_creates_a_note_from_clipboard_html_and_url(cx: &mut gpui::TestAppContext) {
    use crate::backend::NativeClipboard;

    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    memory.set_native_clipboard(NativeClipboard {
        html: Some("<h1>Clipped Page</h1><p>Hello <strong>world</strong></p>".to_owned()),
        ..NativeClipboard::default()
    });
    view.update(cx, super::WorkspaceView::clip_web_note);
    let clipped = memory.note("Clipped Page.md").expect("html clip note");
    assert!(clipped.contains("Hello **world**"), "{clipped}");

    memory.set_native_clipboard(NativeClipboard {
        text: Some("https://example.com/page".to_owned()),
        ..NativeClipboard::default()
    });
    memory.set_fetched_html(Some("<h2>Fetched</h2><p>Body</p>"));
    view.update(cx, super::WorkspaceView::clip_web_note);
    cx.run_until_parked();
    let fetched = memory.note("Fetched.md").expect("url clip note");
    assert!(fetched.contains("Body"), "{fetched}");
    assert!(
        fetched.contains("Source: https://example.com/page"),
        "{fetched}"
    );
}

#[gpui::test]
fn linked_view_commands_open_sidebar_panes(cx: &mut gpui::TestAppContext) {
    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, cx| {
        view.right_visible = false;
        view.execute_core(CoreCommand::ShowOutgoing, cx);
        assert!(view.right_visible);
        assert_eq!(view.note_pane, super::NotePane::Outgoing);
        view.right_visible = false;
        view.execute_core(CoreCommand::ShowLocalGraph, cx);
        assert!(view.right_visible);
        assert_eq!(view.note_pane, super::NotePane::LocalGraph);
    });
}

#[gpui::test]
fn high_contrast_toggle_updates_appearance_and_theme(cx: &mut gpui::TestAppContext) {
    use super::settings_appearance::AppearanceToggle;
    use crate::theme::parse_color;

    let (_memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n")]);
    view.update(cx, |view, cx| {
        view.set_appearance_toggle(AppearanceToggle::HighContrast, super::OnOff::On, cx);
        assert_eq!(
            view.session
                .vault_settings()
                .and_then(|settings| settings.appearance.high_contrast),
            Some(true)
        );
        assert_eq!(view.session.theme().name, "High contrast");
        assert_eq!(view.theme.background, parse_color("#000000").unwrap());
        assert_eq!(view.theme.foreground, parse_color("#FFFFFF").unwrap());
        assert_eq!(view.theme.accent, parse_color("#FFFF00").unwrap());

        view.set_appearance_toggle(AppearanceToggle::HighContrast, super::OnOff::Off, cx);
        assert_eq!(
            view.session
                .vault_settings()
                .and_then(|settings| settings.appearance.high_contrast),
            Some(false)
        );
        assert_eq!(view.theme.background, parse_color("#141414").unwrap());
    });
}

#[test]
fn fuzzy_matching_prefers_prefix_and_consecutive_runs() {
    assert!(fuzzy_score("sv", "Save Note").is_some());
    let prefix = fuzzy_score("save", "Save Note").unwrap_or(0.0);
    let scattered = fuzzy_score("save", "saxvxe").unwrap_or(0.0);
    assert!(prefix > scattered);
    assert!(fuzzy_score("zzz", "Save Note").is_none());
    assert!(fuzzy_score("", "anything").is_some());
    assert!(fuzzy_score("ü", "Überblick").is_some());
}

#[test]
fn markdown_extension_detection_ignores_case() {
    assert!(has_markdown_extension("Note.md"));
    assert!(has_markdown_extension("Note.MD"));
    assert!(has_markdown_extension("folder/Note.Md"));
    assert!(!has_markdown_extension("Note.markdown"));
    assert!(!has_markdown_extension(".md"));
    assert!(!has_markdown_extension("Note"));
}

#[test]
fn command_ranking_scores_detail_matches_and_sorts_deterministically() {
    let entries = vec![
        PaletteEntry {
            title: "View: Toggle preview".to_owned(),
            detail: "Ctrl+E".to_owned(),
            action: PaletteAction::Core(CoreCommand::TogglePreview),
            ranges: Vec::new(),
            command_id: Some("markdown:toggle-preview".to_owned()),
            pinned: false,
        },
        PaletteEntry {
            title: "Note: Save".to_owned(),
            detail: "Ctrl+S".to_owned(),
            action: PaletteAction::Core(CoreCommand::SaveNote),
            ranges: Vec::new(),
            command_id: Some("editor:save-file".to_owned()),
            pinned: false,
        },
        PaletteEntry {
            title: "Pane: Split down".to_owned(),
            detail: "Ctrl+Shift+\\".to_owned(),
            action: PaletteAction::Core(CoreCommand::SplitDown),
            ranges: Vec::new(),
            command_id: Some("workspace:split-horizontal".to_owned()),
            pinned: false,
        },
    ];
    let ranked = rank_command_entries("ctrl+s", entries, &[], &[]);
    assert_eq!(ranked.len(), 2);
    assert_eq!(
        ranked.first().map(|entry| entry.title.as_str()),
        Some("Note: Save")
    );
    assert_eq!(
        ranked.get(1).map(|entry| entry.title.as_str()),
        Some("Pane: Split down")
    );
}

#[test]
fn command_ranking_orders_pinned_then_recent_then_name() {
    let entry = |id: &str, title: &str| PaletteEntry {
        title: title.to_owned(),
        detail: String::new(),
        action: PaletteAction::Core(CoreCommand::SaveNote),
        ranges: Vec::new(),
        command_id: Some(id.to_owned()),
        pinned: id == "c",
    };
    let entries = vec![
        entry("a", "Alpha"),
        entry("b", "Beta"),
        entry("c", "Pinned"),
        entry("d", "Delta"),
    ];
    let pinned = vec!["c".to_owned(), "missing".to_owned()];
    let recent = vec!["d".to_owned(), "c".to_owned(), "a".to_owned()];
    let ordered = rank_command_entries("", entries, &pinned, &recent);
    assert_eq!(
        ordered
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>(),
        ["Pinned", "Delta", "Alpha", "Beta"]
    );
    assert!(ordered[0].pinned);
    assert!(!ordered[1].pinned);
}

#[test]
fn cache_keys_invalidate_across_vault_index_plugin_and_filter_changes() {
    let base = VaultCacheKey {
        vault_epoch: 1,
        index_generation: 3,
        plugin_generation: 2,
    };
    let next_vault = VaultCacheKey {
        vault_epoch: 2,
        ..base
    };
    let next_index = VaultCacheKey {
        index_generation: 4,
        ..base
    };
    let next_plugin = VaultCacheKey {
        plugin_generation: 3,
        ..base
    };
    assert_ne!(
        IndexCacheKey::from_vault_key(base),
        IndexCacheKey::from_vault_key(next_vault)
    );
    assert_ne!(
        IndexCacheKey::from_vault_key(base),
        IndexCacheKey::from_vault_key(next_index)
    );
    assert_eq!(
        IndexCacheKey::from_vault_key(base),
        IndexCacheKey::from_vault_key(next_plugin)
    );
    assert_ne!(
        PaletteCacheKey {
            vault: base,
            mode: PaletteMode::Commands,
            query: "save".to_owned(),
        },
        PaletteCacheKey {
            vault: next_plugin,
            mode: PaletteMode::Commands,
            query: "save".to_owned(),
        }
    );
    assert_ne!(
        SearchCacheKey {
            index: IndexCacheKey::from_vault_key(base),
            query: "alpha".to_owned(),
            tag_filter: None,
            folder_filter: None,
            sort: super::search_actions::SearchSortOrder::FileNameAsc,
            excluded: Vec::new(),
        },
        SearchCacheKey {
            index: IndexCacheKey::from_vault_key(base),
            query: "alpha".to_owned(),
            tag_filter: Some("tag".to_owned()),
            folder_filter: None,
            sort: super::search_actions::SearchSortOrder::FileNameAsc,
            excluded: Vec::new(),
        }
    );
}

#[test]
fn plugin_epoch_and_input_pruning_reject_stale_renders_and_removed_inputs() {
    assert!(plugin_panel_epoch_matches(3, Some(5), 3, 5));
    assert!(!plugin_panel_epoch_matches(4, Some(5), 3, 5));
    assert!(!plugin_panel_epoch_matches(3, Some(6), 3, 5));
    assert!(!plugin_panel_epoch_matches(3, None, 3, 5));

    let alpha = PluginId::new("alpha").unwrap();
    let beta = PluginId::new("beta").unwrap();
    let mut inputs = BTreeMap::from([
        ("alpha:keep".to_owned(), 1_u8),
        ("alpha:stale".to_owned(), 2_u8),
        ("beta:keep".to_owned(), 3_u8),
    ]);
    let mut subs = BTreeMap::from([
        ("alpha:keep".to_owned(), 1_u8),
        ("alpha:stale".to_owned(), 2_u8),
        ("beta:keep".to_owned(), 3_u8),
    ]);
    let mut values = BTreeMap::from([
        ("alpha:keep".to_owned(), "typed".to_owned()),
        ("alpha:stale".to_owned(), "old".to_owned()),
        ("beta:keep".to_owned(), "other".to_owned()),
    ]);
    let active = BTreeSet::from(["alpha:keep".to_owned()]);
    prune_plugin_input_maps(&mut inputs, &mut subs, &mut values, &alpha, &active);

    assert!(inputs.contains_key("alpha:keep"));
    assert!(!inputs.contains_key("alpha:stale"));
    assert!(inputs.contains_key("beta:keep"));
    assert!(values.contains_key("alpha:keep"));
    assert!(!values.contains_key("alpha:stale"));
    assert_eq!(subs.len(), 2);

    prune_plugin_input_maps(&mut inputs, &mut subs, &mut values, &beta, &BTreeSet::new());
    assert!(!inputs.contains_key("beta:keep"));
    assert_eq!(inputs.len(), 1);
    assert_eq!(values.len(), 1);

    assert!(!plugin_input_value_changed(Some("keep"), "keep"));
    assert!(plugin_input_value_changed(Some("keep"), ""));
    assert!(plugin_input_value_changed(None, "initial"));
}

#[test]
fn plugin_event_queue_is_fifo_and_coalesces_consecutive_text_inputs() {
    use painit_core::{CommandId, UiEvent};

    use super::plugin_actions::{QueuedPluginEvent, enqueue_plugin_event};

    let plugin = PluginId::new("com.example.sample").expect("plugin id");
    let command = CommandId::scoped(&plugin, "greet").expect("command id");
    let queued = |event: UiEvent, event_seq: u64| QueuedPluginEvent {
        plugin: plugin.clone(),
        event,
        feedback: super::PluginEventFeedback::SilentOnOk,
        epoch: 7,
        catalog_epoch: 3,
        event_seq,
    };
    let mut queue = std::collections::VecDeque::new();
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::ButtonPressed {
                action: command.clone(),
            },
            1,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "query".to_owned(),
                value: "a".to_owned(),
            },
            2,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "query".to_owned(),
                value: "ab".to_owned(),
            },
            3,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "other".to_owned(),
                value: "x".to_owned(),
            },
            4,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "other".to_owned(),
                value: "xy".to_owned(),
            },
            5,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::ButtonPressed {
                action: command.clone(),
            },
            6,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "query".to_owned(),
                value: "z".to_owned(),
            },
            7,
        ),
    );
    enqueue_plugin_event(
        &mut queue,
        queued(
            UiEvent::TextInputChanged {
                id: "query".to_owned(),
                value: "zz".to_owned(),
            },
            8,
        ),
    );

    let items: Vec<_> = queue.into_iter().collect();
    assert_eq!(items.len(), 5);
    assert_eq!(
        items[0].event,
        UiEvent::ButtonPressed {
            action: command.clone()
        }
    );
    assert_eq!(items[0].event_seq, 1);
    assert_eq!(
        items[1].event,
        UiEvent::TextInputChanged {
            id: "query".to_owned(),
            value: "ab".to_owned()
        }
    );
    assert_eq!(items[1].event_seq, 3);
    assert_eq!(
        items[2].event,
        UiEvent::TextInputChanged {
            id: "other".to_owned(),
            value: "xy".to_owned()
        }
    );
    assert_eq!(items[2].event_seq, 5);
    assert_eq!(
        items[3].event,
        UiEvent::ButtonPressed {
            action: command.clone()
        }
    );
    assert_eq!(items[3].event_seq, 6);
    assert_eq!(
        items[4].event,
        UiEvent::TextInputChanged {
            id: "query".to_owned(),
            value: "zz".to_owned()
        }
    );
    assert_eq!(items[4].event_seq, 8);
    assert!(
        items
            .iter()
            .all(|item| item.epoch == 7 && item.catalog_epoch == 3)
    );
}

#[gpui::test]
fn plugin_ui_events_dispatch_fifo_and_coalesce_text_inputs(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::{CommandId, UiEvent};

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    use super::PluginEventFeedback;

    let (memory, session) = session_with(&[("note.md", "# Note\n")], VaultSettings::default());
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });
    let plugin = PluginId::new("com.example.sample").expect("plugin id");
    let command = CommandId::scoped(&plugin, "greet").expect("command id");
    let button = UiEvent::ButtonPressed {
        action: command.clone(),
    };
    view.update(cx, |view, cx| {
        view.spawn_plugin_event(
            plugin.clone(),
            button.clone(),
            PluginEventFeedback::StatusOnOk,
            cx,
        );
        for value in ["a", "ab", "abc"] {
            view.spawn_plugin_event(
                plugin.clone(),
                UiEvent::TextInputChanged {
                    id: "query".to_owned(),
                    value: value.to_owned(),
                },
                PluginEventFeedback::SilentOnOk,
                cx,
            );
        }
        for value in ["x", "xy"] {
            view.spawn_plugin_event(
                plugin.clone(),
                UiEvent::TextInputChanged {
                    id: "other".to_owned(),
                    value: value.to_owned(),
                },
                PluginEventFeedback::SilentOnOk,
                cx,
            );
        }
        view.spawn_plugin_event(
            plugin.clone(),
            button.clone(),
            PluginEventFeedback::StatusOnOk,
            cx,
        );
    });
    cx.run_until_parked();
    assert_eq!(
        memory.plugin_events(),
        vec![
            (plugin.clone(), button.clone()),
            (
                plugin.clone(),
                UiEvent::TextInputChanged {
                    id: "query".to_owned(),
                    value: "abc".to_owned(),
                },
            ),
            (
                plugin.clone(),
                UiEvent::TextInputChanged {
                    id: "other".to_owned(),
                    value: "xy".to_owned(),
                },
            ),
            (plugin, button),
        ]
    );
}

#[test]
fn collect_preview_notes_skips_focused_source_pane_and_includes_preview_and_unfocused_panes() {
    let mut workspace = Workspace::new();
    let alpha = NoteId::new("alpha.md").unwrap();
    let beta = NoteId::new("beta.md").unwrap();
    let _tab_a = workspace.open_note(alpha.clone(), "Alpha");
    let _pane_b = workspace
        .split(
            SplitAxis::Horizontal,
            Some((beta.clone(), "Beta".to_owned())),
        )
        .unwrap();

    // Focused pane is pane_b in Source mode; unfocused pane holds alpha.
    let mut notes = Vec::new();
    collect_preview_notes(&workspace, &mut notes);
    assert_eq!(notes, vec![alpha.clone()]);

    // Switching focused pane_b to Preview mode includes beta as well.
    let focused_tab = workspace.focused_tab().unwrap().id();
    workspace
        .tab_mut(focused_tab)
        .unwrap()
        .set_view(ViewMode::Preview);
    notes.clear();
    collect_preview_notes(&workspace, &mut notes);
    assert!(notes.contains(&alpha));
    assert!(notes.contains(&beta));
}

#[test]
fn registered_command_ids_map_to_workspace_commands() {
    for id in [
        "editor:save-file",
        "backlink:open",
        "outline:open",
        "tag-pane:open",
        "bookmarks:open",
        "daily-notes:open-calendar",
        "daily-notes:open-weekly",
        "daily-notes:next-monthly",
    ] {
        assert!(core_command_for(id).is_some(), "{id}");
    }
    let mapped = [
        (
            "bookmarks:bookmark-current-search",
            CoreCommand::BookmarkSearch,
        ),
        ("graph:open", CoreCommand::OpenGraph),
        ("footnotes:open", CoreCommand::ShowFootnotes),
        ("insert-current-date", CoreCommand::InsertCurrentDate),
        ("insert-current-time", CoreCommand::InsertCurrentTime),
        ("global-search:open", CoreCommand::SearchVault),
        ("global-search:open-replace", CoreCommand::VaultReplace),
        ("editor:format-note", CoreCommand::FormatNote),
        (
            "editor:toggle-format-on-save",
            CoreCommand::ToggleFormatOnSave,
        ),
        ("painit:vault-diagnostics", CoreCommand::VaultDiagnostics),
        ("painit:encrypt-note", CoreCommand::EncryptCurrentNote),
        ("painit:encrypt-folder", CoreCommand::EncryptFolder),
        ("painit:show-encrypted", CoreCommand::ShowEncryptedFiles),
        ("workspace:open-in-new-window", CoreCommand::PopoutActive),
        ("workspace:new-window", CoreCommand::NewWindow),
        ("workspace:move-to-new-window", CoreCommand::MoveToNewWindow),
        ("daily-notes:open-calendar", CoreCommand::ShowCalendar),
        ("daily-notes:open-weekly", CoreCommand::WeeklyNote),
        ("daily-notes:previous-weekly", CoreCommand::WeeklyPrevious),
        ("daily-notes:next-weekly", CoreCommand::WeeklyNext),
        ("daily-notes:open-monthly", CoreCommand::MonthlyNote),
        ("daily-notes:previous-monthly", CoreCommand::MonthlyPrevious),
        ("daily-notes:next-monthly", CoreCommand::MonthlyNext),
    ];
    for (id, command) in mapped {
        assert_eq!(core_command_for(id), Some(command), "{id}");
    }
    assert!(core_command_for("unimplemented:command").is_none());
}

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
        spellcheck_rows: 0,
    };
    assert!((estimate_editor_menu_height(plain) - 303.0).abs() < f32::EPSILON);

    let full = EditorMenuContext {
        link: LinkActionContext::Internal,
        table: TableContext::Inside,
        spellcheck_rows: 0,
    };
    assert!((estimate_editor_menu_height(full) - 420.0).abs() < f32::EPSILON);

    let spelling = EditorMenuContext {
        link: LinkActionContext::None,
        table: TableContext::Outside,
        spellcheck_rows: super::editor_menu::spellcheck_menu_rows(true, 3),
    };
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

/// Opens `notes` in a workspace with the first one active in the editor.
fn workspace_with(
    cx: &mut gpui::TestAppContext,
    notes: &[(&str, &str)],
) -> (
    std::sync::Arc<crate::session::test_support::MemoryBackend>,
    gpui::Entity<super::WorkspaceView>,
) {
    use gpui::AppContext as _;

    let (memory, mut session) =
        crate::session::test_support::session_with(notes, crate::backend::VaultSettings::default());
    memory.disable_watcher();
    let (first, _) = notes.first().expect("a note");
    let first = NoteId::new(*first).expect("note id");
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
    (memory, view)
}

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

fn value_edit(note: &str, key: &str, kind: &'static str, initial: &str) -> super::PropertyEdit {
    super::PropertyEdit {
        note: NoteId::new(note).expect("note id"),
        target: super::PropertyEditTarget::Value {
            key: key.to_owned(),
            kind,
        },
        initial: initial.to_owned(),
    }
}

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
    view.update(cx, |view, _cx| {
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
        view.refresh_preview_cache();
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

        memory.set_markdown_transform(Some("# Alpha\n\nsee[^p]\n\n[^p]: updated\n"));
        view.session.apply_plugin_catalog(PluginCatalog::default());
        view.refresh_preview_cache();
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
    view.update(cx, |view, _cx| {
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
        view.refresh_preview_cache();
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
        memory.set_code_block_transform(None);
        view.session.apply_plugin_catalog(PluginCatalog::default());
        view.refresh_preview_cache();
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
