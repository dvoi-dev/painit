//! Regression tests for settings that used to change nothing.

use gpui::{Entity, TestAppContext};
use painit_core::NoteId;
use painit_core::settings::AppConfig;

use super::save_tests::setup;
use super::{ExternalKind, FileTreeRow, Overlay, WorkspaceView};
use crate::preview::{LineBreaks, PageWidth, PropertyDisplay, ReadingOptions};
use crate::session::test_support::add_attachment;

fn note(path: &str) -> NoteId {
    NoteId::new(path).unwrap()
}

fn configure(
    view: &Entity<WorkspaceView>,
    cx: &mut TestAppContext,
    change: impl FnOnce(&mut AppConfig),
) {
    view.update(cx, |view, cx| {
        let mut app = view.session.vault_settings().unwrap().app.clone();
        change(&mut app);
        view.session.update_app(app.clone()).unwrap();
        view.apply_app_settings(&app, cx);
    });
}

fn exists(view: &Entity<WorkspaceView>, cx: &TestAppContext, path: &str) -> bool {
    view.read_with(cx, |view, _| {
        view.session.index().unwrap().note(&note(path)).is_some()
    })
}

#[gpui::test]
fn deleting_asks_first_unless_turned_off(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n"), ("b.md", "b\n"), ("Old/c.md", "c\n")]);
    view.update(cx, |view, cx| view.request_delete_note(&note("b.md"), cx));
    assert!(exists(&view, cx, "b.md"));
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::ConfirmDelete(_)));
    });

    configure(&view, cx, |app| app.prompt_delete = Some(false));
    view.update(cx, |view, cx| {
        view.request_delete_note(&note("b.md"), cx);
        view.request_delete_folder("Old", cx);
        assert!(matches!(view.overlay, Overlay::None));
    });
    assert!(!exists(&view, cx, "b.md"));
    assert!(!exists(&view, cx, "Old/c.md"));
}

#[gpui::test]
fn a_new_tab_can_open_in_the_background(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n"), ("b.md", "b\n"), ("c.md", "c\n")]);
    let active = |cx: &TestAppContext| {
        view.read_with(cx, |view, _| view.session.active_note().cloned().unwrap())
    };
    view.update(cx, |view, cx| view.open_note_in_new_tab(note("b.md"), cx));
    assert_eq!(active(cx), note("b.md"));

    configure(&view, cx, |app| app.focus_new_tab = Some(false));
    view.update(cx, |view, cx| view.open_note_in_new_tab(note("c.md"), cx));
    assert_eq!(active(cx), note("b.md"));
    view.read_with(cx, |view, cx| {
        assert_eq!(view.session.workspace().tabs().count(), 3);
        assert_eq!(view.editor.read(cx).content(), "b\n");
    });
}

#[gpui::test]
fn excluded_files_stay_out_of_search_and_mentions(cx: &mut TestAppContext) {
    let (view, _) = setup(
        cx,
        &[
            ("Topic.md", "word\n"),
            ("Archive/b.md", "word about topic\n"),
            ("Archives.md", "word\n"),
        ],
    );
    configure(&view, cx, |app| {
        app.set_ignore_filters(vec!["Archive/".to_owned()]);
    });
    view.read_with(cx, |view, _| {
        let hits = view
            .session
            .search_full_text(&painit_core::FullTextQuery::new("word"));
        let mut paths: Vec<_> = hits.iter().map(|hit| hit.path.clone()).collect();
        paths.sort();
        assert_eq!(paths, ["Archives.md", "Topic.md"]);

        let rows = view.session.quick_switch_items("b", 10);
        assert!(rows.iter().any(|row| row.path == "Archive/b.md"));
        let rows = view.session.quick_switch_items("a", 10);
        assert_eq!(rows.last().unwrap().path, "Archive/b.md");

        let index = view.session.index().unwrap();
        let mentions = crate::panes::unlinked_incoming(index, &note("Topic.md"));
        assert_eq!(mentions.count, 1);
        let mentions = mentions.without(|note| view.session.is_excluded(note.as_str()));
        assert_eq!((mentions.count, mentions.groups.len()), (0, 0));
        assert!(index.note(&note("Archive/b.md")).is_some());
    });
}

#[gpui::test]
fn the_file_tree_lists_other_files_on_request(cx: &mut TestAppContext) {
    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    let external = |cx: &mut TestAppContext| {
        view.update(cx, |view, _| {
            view.left_visible = true;
            view.sidebar_tab = super::SidebarTab::Files;
            view.refresh_sidebar_cache();
            view.sidebar_cache
                .file_tree
                .rows
                .iter()
                .filter_map(|row| match row {
                    FileTreeRow::External { title, kind, .. } => Some((title.clone(), *kind)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
    };
    view.update(cx, |view, _| {
        add_attachment(&mut view.session, "data.zip");
        add_attachment(&mut view.session, "board.canvas");
    });
    assert_eq!(external(cx), [("board".to_owned(), ExternalKind::Canvas)]);
    configure(&view, cx, |app| app.show_unsupported_files = Some(true));
    assert_eq!(
        external(cx),
        [
            ("board".to_owned(), ExternalKind::Canvas),
            ("data.zip".to_owned(), ExternalKind::Unsupported),
        ]
    );
}

#[test]
fn reading_view_follows_the_settings_and_keeps_its_look_without_them() {
    assert_eq!(
        ReadingOptions::from_app(&AppConfig::default()),
        ReadingOptions::default()
    );
    let app = AppConfig {
        strict_line_breaks: Some(false),
        readable_line_length: Some(false),
        properties_in_document: Some("source".to_owned()),
        ..AppConfig::default()
    };
    assert_eq!(
        ReadingOptions::from_app(&app),
        ReadingOptions {
            line_breaks: LineBreaks::Keep,
            properties: PropertyDisplay::Source,
            width: PageWidth::Full,
        }
    );
}

#[test]
fn periodic_note_settings_read_and_write_each_period() {
    use crate::backend::VaultSettings;
    use crate::workspace_view::SettingText;

    let mut settings = VaultSettings::default();
    SettingText::WeeklyFormat.apply(&mut settings, "YYYY-[W]ww".to_owned());
    SettingText::WeeklyFolder.apply(&mut settings, "Weeks".to_owned());
    SettingText::WeeklyTemplate.apply(&mut settings, "Templates/Week.md".to_owned());
    SettingText::MonthlyFolder.apply(&mut settings, "Months".to_owned());

    assert_eq!(SettingText::WeeklyFormat.value(&settings), "YYYY-[W]ww");
    assert_eq!(SettingText::WeeklyFolder.value(&settings), "Weeks");
    assert_eq!(
        SettingText::WeeklyTemplate.value(&settings),
        "Templates/Week.md"
    );
    assert_eq!(SettingText::MonthlyFormat.value(&settings), "YYYY-MM");
    assert_eq!(SettingText::MonthlyFolder.value(&settings), "Months");
    assert_eq!(SettingText::MonthlyTemplate.value(&settings), "");

    let config = settings.daily_notes();
    assert_eq!(
        config
            .weekly
            .as_ref()
            .and_then(|weekly| weekly.format.as_deref()),
        Some("YYYY-[W]ww")
    );
    assert_eq!(
        config
            .monthly
            .as_ref()
            .and_then(|monthly| monthly.folder.as_deref()),
        Some("Months")
    );
}

#[gpui::test]
fn types_json_kinds_reach_the_property_panes(cx: &mut TestAppContext) {
    use gpui::AppContext as _;
    use painit_core::settings::TypesConfig;

    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;
    use crate::workspace_view::{Overlay, WorkspaceView};

    let mut types = TypesConfig::default();
    types
        .types
        .insert("rating".to_owned(), "checkbox".to_owned());
    types
        .types
        .insert("status".to_owned(), "multitext".to_owned());
    let settings = VaultSettings {
        types: Some(types),
        ..VaultSettings::default()
    };
    let (memory, mut session) = session_with(
        &[("note.md", "---\nrating: 5\nstatus: done\n---\nbody\n")],
        settings,
    );
    memory.disable_watcher();
    let note = NoteId::new("note.md").unwrap();
    let _tab = session.open_note(note).unwrap();
    let backend: std::sync::Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.right_visible = true;
        view.note_pane = super::NotePane::Properties;
        view.refresh_sidebar_cache();
        view
    });
    view.read_with(cx, |view, _| {
        let rows = &view.pane_document.as_ref().expect("pane document").rows;
        let kinds: std::collections::BTreeMap<&str, &str> = rows
            .iter()
            .map(|row| (row.key.as_str(), row.kind))
            .collect();
        assert_eq!(kinds.get("rating"), Some(&"bool"));
        assert_eq!(kinds.get("status"), Some(&"list"));
    });
    view.update(cx, |view, _| {
        let entries = view.session.all_properties();
        let kinds: std::collections::BTreeMap<&str, &str> = entries
            .iter()
            .map(|entry| (entry.key.as_str(), entry.kind))
            .collect();
        assert_eq!(kinds.get("rating"), Some(&"bool"));
        assert_eq!(kinds.get("status"), Some(&"list"));
    });
}

#[gpui::test]
fn templates_tab_fields_save_templates_config(cx: &mut TestAppContext) {
    use super::{DialogMode, SettingText, SettingsTab};

    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.settings_tab = SettingsTab::Templates;
        for (field, value) in [
            (SettingText::TemplatesFolder, "Templates"),
            (SettingText::TemplatesDateFormat, "YYYY-MM-DD dddd"),
            (SettingText::TemplatesTimeFormat, "HH:mm"),
        ] {
            view.open_dialog(DialogMode::SettingText(field), cx);
            view.submit_dialog(value.to_owned(), cx);
        }
    });
    let templates = view.read_with(cx, |view, _| {
        view.session
            .vault_settings()
            .and_then(|settings| settings.templates.clone())
            .expect("templates config is stored")
    });
    assert_eq!(templates.folder(), "Templates");
    assert_eq!(templates.date_format(), "YYYY-MM-DD dddd");
    assert_eq!(templates.time_format(), "HH:mm");
}

#[gpui::test]
fn plugin_option_tabs_render_their_cards(cx: &mut TestAppContext) {
    use super::SettingsTab;

    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        for tab in [
            SettingsTab::Backlinks,
            SettingsTab::CommandPalette,
            SettingsTab::QuickSwitcher,
            SettingsTab::Canvas,
            SettingsTab::Templates,
        ] {
            view.open_settings(cx);
            view.settings_tab = tab;
            let _ = view.render_settings(cx);
        }
    });
}

#[gpui::test]
fn callouts_tab_creates_edits_duplicates_imports_and_removes(cx: &mut TestAppContext) {
    use painit_core::callouts::CalloutFormat;

    use super::{CalloutField, SettingsTab};

    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_settings(cx);
        view.settings_tab = SettingsTab::Callouts;
        let _ = view.render_settings(cx);
        view.create_callout("comic", cx);
        view.apply_callout_field("comic", CalloutField::Name, "Comic relief".to_owned(), cx);
        view.apply_callout_field("comic", CalloutField::Palette, "#ea580c".to_owned(), cx);
        view.toggle_callout_format("comic", CalloutFormat::Inline, cx);
        view.set_callout_fallback("comic", cx);
        let _ = view.render_settings(cx);
    });
    let config = view.read_with(cx, |view, _| view.session.callout_config());
    assert_eq!(config.fallback.as_deref(), Some("comic"));
    let comic = config
        .callouts
        .iter()
        .find(|definition| definition.id == "comic")
        .expect("custom callout stored");
    assert_eq!(comic.name, "Comic relief");
    assert_eq!(comic.palette, "#ea580c");
    assert!(!comic.formats.inline);

    view.update(cx, |view, cx| {
        view.duplicate_callout("comic", cx);
        view.import_callout_json(
            r##"{"callouts":{"panel":{"name":"Panel","icon":"sparkles","color":"#ea580c"}}}"##,
            cx,
        );
        let _ = view.render_settings(cx);
    });
    let config = view.read_with(cx, |view, _| view.session.callout_config());
    assert!(
        config
            .callouts
            .iter()
            .any(|definition| definition.id == "comic-copy")
    );
    assert!(
        config
            .callouts
            .iter()
            .any(|definition| definition.id == "panel")
    );

    view.update(cx, |view, cx| {
        view.remove_callout("comic", cx);
        view.reset_callout("comic", cx);
        let _ = view.render_settings(cx);
    });
    let config = view.read_with(cx, |view, _| view.session.callout_config());
    assert!(
        !config
            .callouts
            .iter()
            .any(|definition| definition.id == "comic")
    );
}

#[gpui::test]
fn command_palette_tab_pins_and_unpins_commands(cx: &mut TestAppContext) {
    use super::SettingsTab;

    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_settings(cx);
        view.settings_tab = SettingsTab::CommandPalette;
        view.toggle_pinned_command("editor:save-file", cx);
        view.toggle_pinned_command("workspace:close", cx);
        let _ = view.render_settings(cx);
    });
    let pinned = view.read_with(cx, |view, _| {
        view.session
            .vault_settings()
            .and_then(|settings| settings.command_palette.clone())
            .expect("command palette config is stored")
            .pinned
    });
    assert_eq!(pinned, ["editor:save-file", "workspace:close"]);

    view.update(cx, |view, cx| {
        view.toggle_pinned_command("editor:save-file", cx);
        let _ = view.render_settings(cx);
    });
    let pinned = view.read_with(cx, |view, _| {
        view.session
            .vault_settings()
            .and_then(|settings| settings.command_palette.clone())
            .expect("command palette config is stored")
            .pinned
    });
    assert_eq!(pinned, ["workspace:close"]);
}

#[gpui::test]
fn quick_switcher_tab_toggles_save_switcher_config(cx: &mut TestAppContext) {
    use super::{OnOff, SettingsTab, SwitcherToggle};

    let (view, _) = setup(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_settings(cx);
        view.settings_tab = SettingsTab::QuickSwitcher;
        view.set_switcher_toggle(SwitcherToggle::ExistingOnly, OnOff::On, cx);
        view.set_switcher_toggle(SwitcherToggle::Attachments, OnOff::Off, cx);
        view.set_switcher_toggle(SwitcherToggle::AllFileTypes, OnOff::On, cx);
        let _ = view.render_settings(cx);
    });
    let switcher = view.read_with(cx, |view, _| {
        view.session
            .vault_settings()
            .and_then(|settings| settings.switcher.clone())
            .expect("switcher config is stored")
    });
    assert!(switcher.show_existing_only());
    assert!(!switcher.show_attachments());
    assert!(switcher.show_all_file_types());
}

#[gpui::test]
fn canvas_tab_writes_canvas_config_and_updates_open_canvas(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::canvas::options::{CanvasConfig, CardLabels, ModDrag, Options, WheelBehavior};

    use super::{CanvasChoice, CanvasToggle, OnOff, Overlay, SettingsTab, WorkspaceView};
    use crate::backend::{UiBackend, VaultSettings};
    use crate::canvas_view::CanvasView;
    use crate::session::test_support::session_at;

    let directory = tempfile::tempdir().expect("temp vault");
    let root = directory.path().to_path_buf();
    let canvas_file = root.join("Board.canvas");
    std::fs::write(&canvas_file, r#"{"nodes":[],"edges":[]}"#).expect("canvas file");
    let (memory, session) = session_at(root.clone(), &[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view_backend = Arc::clone(&backend);
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, view_backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    let files = crate::vault_files::VaultFiles::new(root.clone(), Arc::clone(&backend));
    let canvas = cx.new(|cx| CanvasView::new(cx, canvas_file, files));
    let board = note("Board.canvas");
    view.update(cx, |view, cx| {
        view.canvas_views.insert(board, canvas.clone());
        view.open_settings(cx);
        view.settings_tab = SettingsTab::Canvas;
        view.set_canvas_toggle(CanvasToggle::Grid, OnOff::Off, cx);
        view.step_canvas_choice(CanvasChoice::Wheel, 1, cx);
        view.step_canvas_choice(CanvasChoice::CardLabels, 1, cx);
        view.step_canvas_choice(CanvasChoice::ModDrag, 1, cx);
        let _ = view.render_settings(cx);
    });

    let raw = std::fs::read_to_string(root.join(".painit/canvas.json")).expect("canvas.json");
    let config: CanvasConfig = painit_core::settings::parse_config(&raw).expect("parsed canvas");
    let options = Options::from_config(&config);
    assert!(!options.snap_to_grid);
    assert!(options.snap_to_objects);
    assert_eq!(options.wheel, WheelBehavior::Zoom);
    assert_eq!(options.card_labels, CardLabels::Hover);
    assert_eq!(options.mod_drag, ModDrag::Card);

    let synced = canvas.read_with(cx, |canvas, _| canvas.config().clone());
    let synced = Options::from_config(&synced);
    assert!(!synced.snap_to_grid);
    assert_eq!(synced.wheel, WheelBehavior::Zoom);
    assert_eq!(synced.card_labels, CardLabels::Hover);
    assert_eq!(synced.mod_drag, ModDrag::Card);
}

#[gpui::test]
fn plugin_manager_install_dialog_installs_and_updates(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::PluginId;

    use super::{DialogMode, Overlay, SettingsTab, WorkspaceView};
    use crate::backend::{PluginInstall, UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    let (memory, session) = session_with(&[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    let id = PluginId::new("com.example.nord").expect("plugin id");
    memory.set_plugin_install(PluginInstall {
        id: id.clone(),
        name: "Nord Theme".to_owned(),
        updated: false,
    });
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.open_settings(cx);
        view.settings_tab = SettingsTab::CommunityPlugins;
        view.open_dialog(DialogMode::InstallPlugin(None), cx);
        view.submit_dialog(String::new(), cx);
        assert_eq!(view.status, "Enter a plugin folder, ZIP archive, or URL");
        view.submit_dialog("/tmp/nord".to_owned(), cx);
        assert_eq!(view.status, "Installing plugin...");
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Installed plugin com.example.nord");
        assert!(matches!(view.overlay, Overlay::Settings));
    });

    memory.set_plugin_install(PluginInstall {
        id: id.clone(),
        name: "Nord Theme".to_owned(),
        updated: true,
    });
    view.update(cx, |view, cx| {
        view.open_dialog(DialogMode::InstallPlugin(Some(id)), cx);
        view.submit_dialog("/tmp/nord".to_owned(), cx);
        assert_eq!(view.status, "Updating plugin com.example.nord...");
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        let _ = view.render_settings(cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Updated plugin com.example.nord");
    });
}

#[gpui::test]
fn plugin_install_failure_runs_off_the_ui_thread_and_reports_error(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;

    use super::WorkspaceView;
    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    // No plugin_install configured on MemoryBackend: install_plugin returns Err.
    let (memory, session) = session_with(&[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });

    view.update(cx, |view, cx| {
        view.install_plugin_source("/tmp/missing".to_owned(), None, cx);
        assert_eq!(view.status, "Installing plugin...");
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_ne!(view.status, "Installing plugin...");
        assert!(
            view.status.contains("plugin installation"),
            "{}",
            view.status
        );
    });
}

#[gpui::test]
fn newer_catalog_action_supersedes_an_in_flight_plugin_install(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::PluginId;

    use super::{PluginToggle, WorkspaceView};
    use crate::backend::{PluginInstall, UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    let (memory, session) = session_with(&[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    let installed_id = PluginId::new("com.example.nord").expect("plugin id");
    memory.set_plugin_install(PluginInstall {
        id: installed_id,
        name: "Nord Theme".to_owned(),
        updated: false,
    });
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view
    });

    let other = PluginId::new("com.example.other").expect("other plugin id");
    view.update(cx, |view, cx| {
        view.install_plugin_source("/tmp/nord".to_owned(), None, cx);
        // A newer plugin action advances plugin_catalog_epoch before the first
        // background install finishes, so the install result must be dropped.
        view.toggle_plugin(other, PluginToggle::Enable, cx);
    });
    cx.run_until_parked();

    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Enabled plugin com.example.other");
    });
}

#[gpui::test]
fn rediscovered_plugin_catalog_replaces_the_loaded_plugins(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;
    use painit_core::{CapabilitySet, PluginId};

    use super::WorkspaceView;
    use crate::backend::{PluginCatalog, PluginSummary, PluginTier, UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    let (memory, session) = session_with(&[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    let id = PluginId::new("com.example.nord").expect("plugin id");
    memory.set_plugin_catalog(PluginCatalog {
        plugins: vec![PluginSummary {
            id: id.clone(),
            name: "Nord Theme".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Declarative,
            kind: Some("theme".to_owned()),
            description: None,
            capabilities: CapabilitySet::default(),
            enabled: true,
            needs_permission: false,
            commands: Vec::new(),
            details: vec!["background = #111111".to_owned()],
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
    view.update(cx, WorkspaceView::reload_plugins_from_disk);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.session.plugins().plugins.len(), 1);
        assert!(view.session.plugins().plugin(&id).is_some());
    });
}

#[gpui::test]
fn theme_browser_lists_and_selects_themes(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;

    use super::{Overlay, SettingsTab, WorkspaceView};
    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    let (memory, session) = session_with(&[("a.md", "a\n")], VaultSettings::default());
    memory.disable_watcher();
    memory.seed_vault_theme("nord", "Nord", ".theme-dark { --color-base-00: #2e3440; }");
    let backend: Arc<dyn UiBackend> = memory.clone();
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, |view, cx| {
        view.session.refresh_vault_themes();
        view.open_settings(cx);
        view.settings_tab = SettingsTab::Appearance;
        let _ = view.render_settings(cx);
        view.open_theme_browser(cx);
        let _ = view.render_theme_browser(cx);
    });
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::ThemeBrowser));
        assert_eq!(view.session.vault_themes().len(), 1);
    });
    view.update(cx, |view, cx| {
        view.select_theme(Some("nord"), cx);
        let _ = view.render_theme_browser(cx);
    });
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::ThemeBrowser));
        assert_eq!(
            view.session
                .vault_settings()
                .and_then(|settings| settings.appearance.css_theme.as_deref()),
            Some("nord")
        );
        assert_eq!(view.session.theme().name, "nord");
    });
}

#[gpui::test]
fn settings_popout_window_opens_and_closes_from_app_setting(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use gpui::AppContext as _;

    use super::{Overlay, WorkspaceView};
    use crate::backend::{UiBackend, VaultSettings};
    use crate::session::test_support::session_with;

    let mut settings = VaultSettings::default();
    settings.app.settings_popout_window = Some(true);
    let (memory, session) = session_with(&[("a.md", "a\n")], settings);
    memory.disable_watcher();
    let backend: Arc<dyn UiBackend> = memory;
    let view = cx.new(|cx| {
        let mut view = WorkspaceView::new(cx, backend);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view
    });
    view.update(cx, super::WorkspaceView::open_settings);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(matches!(view.overlay, Overlay::None));
        assert!(view.settings_window.is_some());
    });
    view.update(cx, super::WorkspaceView::close_settings_window);
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(view.settings_window.is_none());
    });
    view.update(cx, super::WorkspaceView::open_settings);
    cx.run_until_parked();
    let window_id = view.read_with(cx, |view, _| {
        view.settings_window
            .as_ref()
            .expect("settings window")
            .window_id()
    });
    view.update(cx, |view, cx| {
        view.hotkey_recording = Some(super::hotkeys::HotkeyRecording {
            command_id: "app:open-settings".to_owned(),
            mode: super::hotkeys::HotkeyRecordMode::Replace,
        });
        view.settings_window_closed(window_id, cx);
    });
    view.read_with(cx, |view, _| {
        assert!(
            view.settings_window.is_none(),
            "closing the settings window should clear its handle"
        );
        assert!(
            view.hotkey_recording.is_none(),
            "closing the settings window should stop recording a hotkey"
        );
    });
}

#[gpui::test]
fn keychain_tab_adds_edits_renames_and_removes_secrets(cx: &mut TestAppContext) {
    use super::SettingsTab;

    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_settings(cx);
        view.settings_tab = SettingsTab::Keychain;
        let _ = view.render_settings(cx);
    });

    view.update(cx, |view, cx| {
        view.open_secret_dialog(None, cx);
        assert!(matches!(
            view.overlay,
            Overlay::Dialog(super::DialogMode::Secret(None))
        ));
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("API key", cx));
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("sk-test", cx));
        view.submit_dialog("API key".to_owned(), cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Saved secret API key");
        assert!(matches!(view.overlay, Overlay::Settings));
        assert_eq!(view.session.keychain().get("API key"), Some("sk-test"));
    });
    assert_eq!(memory.keychain().get("API key"), Some("sk-test"));
    view.update(cx, |view, cx| {
        let _ = view.render_settings(cx);
    });

    view.update(cx, |view, cx| {
        view.open_secret_dialog(Some("API key".to_owned()), cx);
        assert_eq!(view.dialog_input.read(cx).content(), "API key");
        assert_eq!(
            view.dialog_second_input.read(cx).content(),
            "",
            "the stored value must not be loaded into the dialog"
        );
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("sk-new", cx));
        view.submit_dialog("API key".to_owned(), cx);
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.session.keychain().get("API key"), Some("sk-new"));
    });

    view.update(cx, |view, cx| {
        view.open_secret_dialog(Some("API key".to_owned()), cx);
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("Token", cx));
        view.submit_dialog("Token".to_owned(), cx);
    });
    view.read_with(cx, |view, _| {
        let keychain = view.session.keychain();
        assert_eq!(keychain.get("API key"), None);
        assert_eq!(keychain.get("Token"), Some("sk-new"));
        assert_eq!(keychain.secrets.len(), 1);
    });
    assert_eq!(memory.keychain().secrets.len(), 1);

    view.update(cx, |view, cx| view.remove_secret("Token", cx));
    view.read_with(cx, |view, _| {
        assert!(view.session.keychain().is_empty());
    });
    assert!(memory.keychain().is_empty());
}

#[gpui::test]
fn the_edit_secret_dialog_shows_no_stored_value_and_keeps_it_when_empty(cx: &mut TestAppContext) {
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_secret_dialog(None, cx);
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("API key", cx));
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("sk-test", cx));
        view.submit_dialog("API key".to_owned(), cx);
    });
    view.update(cx, |view, cx| {
        view.open_secret_dialog(Some("API key".to_owned()), cx);
        assert_eq!(view.dialog_input.read(cx).content(), "API key");
        assert_eq!(
            view.dialog_second_input.read(cx).content(),
            "",
            "the stored secret must not appear in the dialog"
        );
        view.submit_dialog("API key".to_owned(), cx);
        assert_eq!(
            view.dialog_second_input.read(cx).content(),
            "",
            "the dialog inputs are cleared once it closes"
        );
    });
    view.read_with(cx, |view, _| {
        assert_eq!(view.status, "Saved secret API key");
        assert_eq!(view.session.keychain().get("API key"), Some("sk-test"));
    });
    assert_eq!(memory.keychain().get("API key"), Some("sk-test"));
}

#[gpui::test]
fn keychain_dialog_rejects_an_empty_name(cx: &mut TestAppContext) {
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        view.open_secret_dialog(None, cx);
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("value", cx));
        view.submit_dialog(String::new(), cx);
        assert_eq!(view.status, "Enter a name");
    });
    assert!(memory.keychain().is_empty());
    view.read_with(cx, |view, _| {
        assert!(matches!(
            view.overlay,
            Overlay::Dialog(super::DialogMode::Secret(None))
        ));
    });
}

#[gpui::test]
fn keychain_rename_onto_an_existing_name_is_rejected(cx: &mut TestAppContext) {
    let (view, memory) = super::save_tests::setup_memory(cx, &[("a.md", "a\n")]);
    view.update(cx, |view, cx| {
        for (name, value) in [("First", "one"), ("Second", "two")] {
            view.open_secret_dialog(None, cx);
            view.dialog_input
                .clone()
                .update(cx, |input, cx| input.load_content(name, cx));
            view.dialog_second_input
                .clone()
                .update(cx, |input, cx| input.load_content(value, cx));
            view.submit_dialog(name.to_owned(), cx);
        }
    });
    view.update(cx, |view, cx| {
        view.open_secret_dialog(Some("First".to_owned()), cx);
        view.dialog_input
            .clone()
            .update(cx, |input, cx| input.load_content("second", cx));
        view.dialog_second_input
            .clone()
            .update(cx, |input, cx| input.load_content("changed", cx));
        view.submit_dialog("second".to_owned(), cx);
        assert_eq!(view.status, "A secret named second already exists");
    });
    view.read_with(cx, |view, _| {
        let keychain = view.session.keychain();
        assert_eq!(keychain.secrets.len(), 2);
        assert_eq!(keychain.get("First"), Some("one"));
        assert_eq!(keychain.get("Second"), Some("two"));
        assert!(matches!(
            view.overlay,
            Overlay::Dialog(super::DialogMode::Secret(Some(_)))
        ));
    });
    let names: Vec<String> = memory.keychain().names().map(str::to_owned).collect();
    assert_eq!(names, vec!["First", "Second"]);
}
