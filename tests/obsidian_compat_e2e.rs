//! End-to-end compatibility tests over the fixture vault.
//!
//! The fixture vault is copied into a
//! temporary directory before anything writes, so the tracked fixtures stay
//! byte-stable. Each test exercises a cross-crate flow rather than a pure
//! function already covered by crate-local unit tests:
//!
//! * `.painit` configuration load/save keeps known and unknown keys while
//!   changing values (`app.json`, `hotkeys.json`, `bookmarks.json`,
//!   `graph.json`).
//! * an existing `.obsidian/` vault loads its settings, workspace, saved
//!   workspaces, graph, theme, and snippets, and writes changes back there
//!   without creating `.painit/`.
//! * links resolve to notes and backlinks, then survive a rename with the
//!   rewritten wikilinks.
//! * full-text search and switcher ranking see the same notes.
//! * templates expand against a fixed instant.
//! * `.canvas` and `.base` files round-trip byte for byte through the core
//!   parsers and writers.
//! * pasted HTML becomes Markdown.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "integration tests fail loudly when fixtures or assertions are invalid"
)]

use std::fs;
use std::path::{Path, PathBuf};

use painit_core::bases::Base;
use painit_core::graph::{GRAPH_FILE, parse_graph_config};
use painit_core::index::VaultIndex;
use painit_core::paste::to_markdown;
use painit_core::search::{
    FullTextQuery, SearchDocument, SearchIndex, SwitcherCandidate, rank_switcher,
};
use painit_core::settings::{
    APP_CONFIG_FILE, AppConfig, BOOKMARKS_FILE, Bookmark, Bookmarks, Hotkey, Hotkeys, parse_config,
    replace_config, write_config,
};
use painit_core::templates::{Context, DEFAULT_DATE_FORMAT, DEFAULT_TIME_FORMAT, Stamp, expand};
use painit_core::{
    Canvas, Document, Note, NoteId, NotePath, conflict::plan_rename,
    settings::APPEARANCE_CONFIG_FILE,
};
use tempfile::TempDir;

const NOTES: [(&str, &str); 3] = [
    ("Notes/Alpha.md", "Alpha"),
    ("Notes/Beta.md", "Beta"),
    ("Notes/Gamma.md", "Gamma"),
];

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn temp_vault() -> TempDir {
    temp_vault_from("vault-obsidian-compat")
}

fn temp_vault_from(name: &str) -> TempDir {
    let directory = TempDir::new().expect("temporary vault");
    copy_tree(&fixture_dir(name), directory.path());
    directory
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create fixture directory");
    for entry in fs::read_dir(from).expect("read fixture directory") {
        let entry = entry.expect("fixture directory entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

fn read(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative)).expect("fixture file")
}

fn load_index(root: &Path) -> VaultIndex {
    let mut index = VaultIndex::new();
    for (relative, title) in NOTES {
        let source = read(root, relative);
        let path = NotePath::parse(relative).expect("fixture note path");
        let document = Document::parse(&source, title);
        let note = Note::from_source(path, source);
        index
            .upsert_note(&note, &document)
            .expect("index fixture note");
    }
    index
}

fn note_id(relative: &str) -> NoteId {
    NoteId::from_path(&NotePath::parse(relative).expect("fixture note path"))
}

#[test]
fn painit_settings_load_and_save_known_and_unknown_keys() {
    let vault = temp_vault();
    let root = vault.path();
    let metadata = root.join(".painit");

    // app.json: known editor toggles change, unknown keys survive.
    let app_path = metadata.join(APP_CONFIG_FILE);
    let app_text = read(root, ".painit/app.json");
    let mut app: AppConfig = parse_config(&app_text).expect("parse app.json");
    assert_eq!(app.live_preview, Some(true));
    assert_eq!(app.show_line_number, Some(true));
    assert_eq!(app.show_indent_guide, Some(true));
    assert!(app.extra.contains_key("unknownFutureKey"));
    app.live_preview = Some(false);
    app.show_line_number = Some(false);
    app.vim_mode = Some(true);
    let app_rendered = write_config(Some(&app_text), &app).expect("write app.json");
    fs::write(&app_path, &app_rendered).expect("save app.json");
    let app_reloaded: AppConfig = parse_config(&app_rendered).expect("reparse app.json");
    assert_eq!(app_reloaded.live_preview, Some(false));
    assert_eq!(app_reloaded.show_line_number, Some(false));
    assert_eq!(app_reloaded.vim_mode, Some(true));
    assert!(app_reloaded.extra.contains_key("unknownFutureKey"));

    // appearance.json round-trips through the same merge writer.
    let appearance_text = read(root, ".painit/appearance.json");
    let appearance_rendered = write_config(
        Some(&appearance_text),
        &parse_config::<painit_core::settings::AppearanceConfig>(&appearance_text)
            .expect("parse appearance.json"),
    )
    .expect("write appearance.json");
    fs::write(metadata.join(APPEARANCE_CONFIG_FILE), &appearance_rendered)
        .expect("save appearance.json");
    assert!(
        appearance_rendered.contains("unknownAppearanceKey"),
        "appearance.json lost an unknown key"
    );

    // hotkeys.json: a new override appends after the existing order.
    let hotkeys_path = metadata.join("hotkeys.json");
    let hotkeys_text = read(root, ".painit/hotkeys.json");
    let mut hotkeys: Hotkeys = parse_config(&hotkeys_text).expect("parse hotkeys.json");
    assert_eq!(
        hotkeys
            .get("editor:toggle-bold")
            .and_then(|bindings| bindings.first())
            .map(|binding| binding.key.as_str()),
        Some("B")
    );
    hotkeys.insert(
        "editor:insert-link".to_owned(),
        vec![Hotkey {
            modifiers: vec!["Mod".to_owned()],
            key: "K".to_owned(),
        }],
    );
    let hotkeys_rendered = replace_config(Some(&hotkeys_text), &hotkeys).expect("write hotkeys");
    fs::write(&hotkeys_path, &hotkeys_rendered).expect("save hotkeys.json");
    let hotkeys_reloaded: Hotkeys = parse_config(&hotkeys_rendered).expect("reparse hotkeys");
    let keys: Vec<&str> = hotkeys_reloaded.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "editor:toggle-bold",
            "workspace:split-vertical",
            "app:reload",
            "editor:insert-link"
        ]
    );

    // bookmarks.json: a pushed item and the unknown key both survive.
    let bookmarks_path = metadata.join(BOOKMARKS_FILE);
    let bookmarks_text = read(root, ".painit/bookmarks.json");
    let mut bookmarks: Bookmarks = parse_config(&bookmarks_text).expect("parse bookmarks.json");
    assert_eq!(bookmarks.items.len(), 2);
    assert!(bookmarks.to_value().get("unknownBookmarkKey").is_some());
    bookmarks.push(Bookmark::file(
        "Notes/Beta.md",
        None,
        None,
        1_700_000_002_000,
    ));
    let bookmarks_rendered =
        write_config(Some(&bookmarks_text), &bookmarks).expect("write bookmarks");
    fs::write(&bookmarks_path, &bookmarks_rendered).expect("save bookmarks.json");
    let bookmarks_reloaded: Bookmarks =
        parse_config(&bookmarks_rendered).expect("reparse bookmarks");
    assert!(bookmarks_reloaded.has_file("Notes/Beta.md"));
    assert!(
        bookmarks_reloaded
            .to_value()
            .get("unknownBookmarkKey")
            .is_some()
    );

    // graph.json: display toggles change, the unknown key stays.
    let graph_path = metadata.join(GRAPH_FILE);
    let graph_text = read(root, ".painit/graph.json");
    let mut graph = parse_graph_config(&graph_text).expect("parse graph.json");
    assert_eq!(graph.show_attachments, Some(true));
    assert!(graph.extra.contains_key("unknownGraphKey"));
    graph.show_tags = Some(true);
    graph.search = Some("needle".to_owned());
    let graph_rendered = graph.render().expect("write graph.json");
    fs::write(&graph_path, &graph_rendered).expect("save graph.json");
    let graph_reloaded = parse_graph_config(&graph_rendered).expect("reparse graph.json");
    assert_eq!(graph_reloaded.show_tags, Some(true));
    assert_eq!(graph_reloaded.search.as_deref(), Some("needle"));
    assert!(graph_reloaded.extra.contains_key("unknownGraphKey"));
}

#[test]
fn obsidian_vault_settings_workspace_and_graph_round_trip() {
    let vault = temp_vault_from("vault-obsidian-config");
    let root = vault.path();

    let config = painit_platform::load_vault_config(root).expect("load obsidian config");
    assert_loaded_settings(&config);
    let layout = assert_loaded_layouts(&config);
    assert_themes_come_from_dot_obsidian(root);
    assert_writes_go_to_dot_obsidian(root, config.app, &layout);
    assert_graph_round_trip(root);
}

fn assert_loaded_settings(config: &painit_platform::VaultConfig) {
    assert_eq!(config.app.live_preview, Some(true));
    assert!(config.app.extra.contains_key("unknownFutureKey"));
    assert_eq!(config.appearance.base_font_size, Some(16));
    assert_eq!(config.appearance.css_theme.as_deref(), Some("minimal"));
    assert!(config.appearance.extra.contains_key("unknownAppearanceKey"));
    assert_eq!(
        config
            .hotkeys
            .get("editor:toggle-bold")
            .and_then(|bindings| bindings.first())
            .map(|binding| binding.key.as_str()),
        Some("B")
    );
    assert!(config.bookmarks.has_file("Notes/Alpha.md"));
    assert!(
        config
            .bookmarks
            .to_value()
            .get("unknownBookmarkKey")
            .is_some()
    );
}

fn assert_loaded_layouts(config: &painit_platform::VaultConfig) -> serde_json::Value {
    // The current workspace layout and the saved layout both convert from
    // Obsidian's `main` tree.
    let workspace = config.workspace.clone().expect("workspace.json");
    assert!(workspace.extra.contains_key("main"));
    let layout = painit_core::settings::obsidian_workspace_layout(&serde_json::Value::Object(
        workspace.extra,
    ))
    .expect("workspace layout");
    assert_eq!(layout["tabs"][0]["note"], "Notes/Alpha.md");
    assert_eq!(layout["tabs"][1]["note"], "Notes/Beta.md");
    assert_eq!(layout["tabs"][1]["view"], "preview");
    let workspaces = config.workspaces.clone().expect("workspaces.json");
    assert_eq!(workspaces.active.as_deref(), Some("research"));
    let saved = workspaces.get("research").expect("saved workspace");
    assert!(
        painit_core::settings::obsidian_workspace_layout(saved).is_some(),
        "saved Obsidian workspace converts"
    );
    layout
}

fn assert_themes_come_from_dot_obsidian(root: &std::path::Path) {
    // Themes and snippets come from `.obsidian/`.
    let themes = painit_platform::list_vault_themes(root).expect("list themes");
    assert_eq!(
        themes
            .iter()
            .map(|theme| theme.id.as_str())
            .collect::<Vec<_>>(),
        ["minimal"]
    );
    assert_eq!(
        painit_platform::list_css_snippets(root).expect("list snippets"),
        ["wide-tables"]
    );
}

fn assert_writes_go_to_dot_obsidian(
    root: &std::path::Path,
    mut app: painit_core::settings::AppConfig,
    layout: &serde_json::Value,
) {
    // A settings change writes back to `.obsidian/` and keeps unknown keys.
    app.live_preview = Some(false);
    painit_platform::write_app_config(root, &app).expect("write app.json");
    let written = read(root, ".obsidian/app.json");
    assert!(written.contains("\"livePreview\": false"));
    assert!(written.contains("unknownFutureKey"));
    assert!(!root.join(".painit").exists());

    // Writing painit's layout updates `main` and keeps Obsidian's other keys.
    let updated =
        painit_platform::write_obsidian_workspace_layout(root, layout, Some("Notes/Alpha.md"))
            .expect("write workspace layout")
            .expect("obsidian vault");
    assert!(updated.get("left").is_some());
    let written_workspace = read(root, ".obsidian/workspace.json");
    assert!(written_workspace.contains("\"main\""));
    assert!(written_workspace.contains("\"left\""));
    assert!(written_workspace.contains("Notes/Alpha.md"));
    assert!(!root.join(".painit").exists());
}

fn assert_graph_round_trip(root: &std::path::Path) {
    // Graph settings round-trip in `.obsidian/graph.json`.
    let graph_text = read(root, ".obsidian/graph.json");
    let mut graph = parse_graph_config(&graph_text).expect("parse graph.json");
    assert!(graph.show_tags());
    assert!(graph.extra.contains_key("unknownGraphKey"));
    graph.show_tags = Some(false);
    fs::write(
        root.join(".obsidian/graph.json"),
        graph.render().expect("render graph.json"),
    )
    .expect("save graph.json");
    let reloaded =
        parse_graph_config(&read(root, ".obsidian/graph.json")).expect("reparse graph.json");
    assert_eq!(reloaded.show_tags, Some(false));
    assert!(reloaded.extra.contains_key("unknownGraphKey"));
}

#[test]
fn links_resolve_backlinks_and_survive_a_rename() {
    let vault = temp_vault();
    let mut index = load_index(vault.path());
    let alpha = note_id("Notes/Alpha.md");
    let beta = note_id("Notes/Beta.md");

    assert_eq!(index.resolve_link("Beta"), Some(beta.clone()));
    assert_eq!(
        index.resolve_link("Notes/Gamma"),
        Some(note_id("Notes/Gamma.md"))
    );
    let initial = index.backlinks(&beta).expect("beta backlinks");
    assert!(
        initial
            .iter()
            .any(|backlink| backlink.source_path.as_str() == "Notes/Alpha.md"),
        "Alpha should link to Beta before the rename"
    );

    let target = NotePath::parse("Archive/Beta.md").expect("rename target path");
    let plan = plan_rename(&index, &beta, &target).expect("plan rename");
    assert_eq!(plan.affected_notes(), 1);
    let update = plan.update_for(&alpha).expect("Alpha rewrite");
    assert!(
        update.rewritten.as_str().contains("[[Archive/Beta]]"),
        "the plain link should be rewritten: {}",
        update.rewritten.as_str()
    );
    assert!(
        update
            .rewritten
            .as_str()
            .contains("[[Archive/Beta#Details]]"),
        "the heading link should keep its fragment: {}",
        update.rewritten.as_str()
    );
    assert!(
        update
            .rewritten
            .as_str()
            .contains("[[Notes/Gamma|Gamma note]]"),
        "unrelated links must stay untouched"
    );

    // Apply the rename exactly as the desktop rename flow does: move the index
    // entry, then write the rewritten note content back through the index.
    index
        .rename_note(&beta, &target)
        .expect("rename indexed note");
    let alpha_document = Document::parse(update.rewritten.as_str(), "Alpha");
    index
        .upsert_note(
            &Note::from_source(
                NotePath::parse("Notes/Alpha.md").expect("alpha path"),
                update.rewritten.clone(),
            ),
            &alpha_document,
        )
        .expect("reindex rewritten Alpha");

    let renamed = NoteId::from_path(&target);
    assert!(index.contains(&renamed));
    assert!(!index.contains_path(&NotePath::parse("Notes/Beta.md").expect("old path")));
    assert_eq!(index.resolve_link("Archive/Beta"), Some(renamed.clone()));
    let after = index.backlinks(&renamed).expect("renamed backlinks");
    assert!(
        after
            .iter()
            .any(|backlink| backlink.source_path.as_str() == "Notes/Alpha.md"),
        "Alpha's link should resolve to the renamed note"
    );
}

#[test]
fn search_and_switcher_see_the_fixture_vault() {
    let vault = temp_vault();
    let root = vault.path();
    let mut search = SearchIndex::new();
    for (relative, title) in NOTES {
        let source = read(root, relative);
        let path = NotePath::parse(relative).expect("fixture note path");
        let id = NoteId::from_path(&path);
        let document = SearchDocument::new(id, title, relative, source);
        let document = match relative {
            "Notes/Alpha.md" => document
                .with_aliases(vec!["First".to_owned()])
                .with_tags(vec!["project/alpha".to_owned()]),
            "Notes/Beta.md" => document.with_tags(vec!["project/beta".to_owned()]),
            _ => document,
        };
        search.upsert(document);
    }

    let hits = search.search(&FullTextQuery::new("needle"));
    let titles: Vec<&str> = hits.iter().map(|hit| hit.title.as_str()).collect();
    assert!(titles.contains(&"Alpha"));
    assert!(titles.contains(&"Beta"));
    assert!(!titles.contains(&"Gamma"));

    let tagged = search.search(&FullTextQuery::new("").with_tag("project/beta"));
    assert_eq!(tagged.len(), 1);
    assert_eq!(tagged[0].title, "Beta");

    let candidates = vec![
        SwitcherCandidate::file("Notes/Alpha.md"),
        SwitcherCandidate::file("Notes/Beta.md"),
        SwitcherCandidate::file("Notes/Gamma.md"),
        SwitcherCandidate::alias("Notes/Beta.md", "Second"),
    ];
    let ranked = rank_switcher(&candidates, &[], "alp", 10);
    assert_eq!(
        ranked.first().map(|item| item.path.as_str()),
        Some("Notes/Alpha.md")
    );

    let ranked = rank_switcher(&candidates, &["Notes/Gamma.md".to_owned()], "", 10);
    assert_eq!(
        ranked.first().map(|item| item.path.as_str()),
        Some("Notes/Gamma.md"),
        "an empty switcher query lists recent notes first"
    );
}

#[test]
fn templates_expand_against_a_fixed_instant() {
    let vault = temp_vault();
    let template = read(vault.path(), "Templates/Daily.md");
    let at = Stamp::from_unix(0, 0);
    let context = Context {
        at,
        date_format: DEFAULT_DATE_FORMAT,
        time_format: DEFAULT_TIME_FORMAT,
        title: "Daily",
    };
    let expanded = expand(&template, &context);
    assert_eq!(
        expanded, "# Daily - 1970-01-01\n\nCreated 00:00.\n",
        "the fixture template should expand dates, times, and the title"
    );
}

#[test]
fn canvas_and_base_files_round_trip_byte_for_byte() {
    let vault = temp_vault();
    let root = vault.path();

    let canvas_path = root.join("Boards/ideas.canvas");
    let canvas_original = fs::read_to_string(&canvas_path).expect("fixture canvas");
    let canvas = Canvas::from_json(&canvas_original).expect("parse canvas");
    assert_eq!(canvas.to_json(), canvas_original, "canvas bytes changed");
    fs::write(&canvas_path, canvas.to_json()).expect("save canvas");
    let canvas_saved = fs::read_to_string(&canvas_path).expect("saved canvas");
    let canvas_reloaded = Canvas::from_json(&canvas_saved).expect("reparse canvas");
    assert_eq!(canvas_reloaded.to_json(), canvas_original);

    let base_path = root.join("Views/reading.base");
    let base_original = fs::read_to_string(&base_path).expect("fixture base");
    let base = Base::from_yaml(&base_original).expect("parse base");
    assert_eq!(base.to_yaml(), base_original, "base bytes changed");
    fs::write(&base_path, base.to_yaml()).expect("save base");
    let base_saved = fs::read_to_string(&base_path).expect("saved base");
    let base_reloaded = Base::from_yaml(&base_saved).expect("reparse base");
    assert_eq!(base_reloaded.to_yaml(), base_original);
}

#[test]
fn pasted_html_becomes_markdown() {
    let markdown = to_markdown(
        "<h2>Heading</h2><p>A <strong>bold</strong> <a href=\"https://example.com\">link</a>.</p><ul><li>One</li><li>Two</li></ul>",
    );
    assert_eq!(
        markdown,
        "## Heading\n\nA **bold** [link](https://example.com).\n\n- One\n- Two"
    );
}
