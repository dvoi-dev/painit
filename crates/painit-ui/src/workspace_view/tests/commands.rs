use super::*;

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
fn export_html_keeps_an_existing_entry_with_that_name(cx: &mut gpui::TestAppContext) {
    let (memory, view) = workspace_with(cx, &[("alpha.md", "# Alpha\n\nBody\n")]);
    // The mock backend's `vault_entry_exists` reports seeded folders as taken,
    // which is what `vault_path_is_taken` asks it.
    memory.seed_existing_folder("alpha.html");
    view.update(cx, super::WorkspaceView::export_active_html);
    cx.run_until_parked();
    assert_eq!(
        memory.attachment_paths(),
        vec!["alpha 1.html".to_owned()],
        "the export must take a free name instead of replacing alpha.html"
    );
    view.update(cx, |view, _cx| {
        assert_eq!(view.status, "Exported alpha 1.html");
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

#[gpui::test]
fn an_accepted_link_suggestion_in_a_table_cell_keeps_the_row_whole(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::WorkspaceView;

    let source = "| Task | Owner |\n| --- | --- |\n| [[Al | me |\n";
    let (memory, mut session) = session_with(
        &[
            ("Scratch.md", source),
            (
                "Alpha.md",
                "---\naliases:\n  - Alpha Alias\n---\n\n# Alpha\n",
            ),
        ],
        VaultSettings::default(),
    );
    let scratch = NoteId::new("Scratch.md").expect("scratch");
    let _tab = session.open_note(scratch.clone()).expect("open scratch");
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.loaded_note = Some(scratch.clone());
        view.editor.update(cx, |editor, cx| {
            editor.set_content(source.to_owned(), cx);
            let caret = source.find("[[Al").expect("trigger") + "[[Al".len();
            editor.set_selection(caret, caret, cx);
        });
        view
    });
    view.update(cx, |view, cx| {
        view.refresh_suggestions(cx);
    });
    let alias_row = view.read_with(cx, |view, _| {
        (0..)
            .take_while(|index| view.suggest_popover.row(*index).is_some())
            .find(|index| {
                view.suggest_popover
                    .row(*index)
                    .is_some_and(|row| matches!(row.item, painit_core::suggest::Item::Alias { .. }))
            })
            .expect("an alias row")
    });
    view.update(cx, |view, cx| {
        view.accept_suggestion_at(alias_row, SuggestAcceptKind::Whole, cx);
    });
    view.read_with(cx, |view, cx| {
        let content = view.editor.read(cx).content().to_owned();
        assert!(
            content.contains("[[Alpha\\|Alpha Alias]]"),
            "the pipe must be escaped: {content:?}"
        );
        let at = painit_core::text::table::table_at(&content, content.find("[[").unwrap_or(0))
            .expect("the row is still a table");
        assert_eq!(at.table.columns(), 2, "{content:?}");
    });
}
