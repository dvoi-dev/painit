//! `app.json`: the Editor and Files and links settings.
//!
//! The file is sparse, so every field is optional and unknown keys survive in
//! [`AppConfig::extra`]. Serde field names are the exact keys the format uses.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The compiled form of `app.json`'s Excluded files rules.
///
/// Path rules exclude the file itself or anything below the folder they name.
/// A rule wrapped in slashes is a regular expression matched anywhere in the
/// vault-relative path. A rule that is not a valid regular expression matches
/// nothing.
#[derive(Debug, Clone, Default)]
pub struct ExcludeRules {
    path_rules: Vec<String>,
    regexes: Vec<fancy_regex::Regex>,
}

impl ExcludeRules {
    /// Compiles the Excluded files rules once, so callers can test many paths.
    #[must_use]
    pub fn new(filters: &[String]) -> Self {
        let mut path_rules = Vec::new();
        let mut regexes = Vec::new();
        for filter in filters {
            let trimmed = filter.trim();
            if let Some(pattern) = trimmed
                .strip_prefix('/')
                .and_then(|rule| rule.strip_suffix('/'))
                .filter(|pattern| !pattern.is_empty())
            {
                regexes.extend(fancy_regex::Regex::new(pattern));
                continue;
            }
            let rule = trimmed.trim_matches('/');
            if !rule.is_empty() {
                path_rules.push(rule.to_owned());
            }
        }
        Self {
            path_rules,
            regexes,
        }
    }

    /// Whether a rule excludes the vault-relative `path`.
    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        self.path_rules.iter().any(|rule| {
            path.strip_prefix(rule)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        }) || self
            .regexes
            .iter()
            .any(|regex| regex.is_match(path).unwrap_or(false))
    }
}

/// `app.json`: Editor plus Files and links settings.
///
/// Each field is `None` when the file does not mention its key, which is
/// how the file says "use the default".
#[allow(
    clippy::struct_excessive_bools,
    reason = "mirrors Obsidian's app.json, one toggle per named key"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    // Editor
    /// Whether spellcheck is on in the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spellcheck: Option<bool>,
    /// Hunspell dictionary ids spellcheck uses, such as `en_US`.
    ///
    /// An empty or missing list lets the editor pick a dictionary matching
    /// the system locale.
    #[serde(
        default,
        rename = "spellcheckLanguages",
        skip_serializing_if = "Option::is_none"
    )]
    pub spellcheck_languages: Option<Vec<String>>,
    /// Words the user added to the dictionary.
    #[serde(
        default,
        rename = "spellcheckDictionary",
        skip_serializing_if = "Option::is_none"
    )]
    pub spellcheck_dictionary: Option<Vec<String>>,
    /// Whether brackets and quotes are paired while typing.
    #[serde(
        default,
        rename = "autoPairBrackets",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_pair_brackets: Option<bool>,
    /// Whether Markdown syntax is paired while typing.
    #[serde(
        default,
        rename = "autoPairMarkdown",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_pair_markdown: Option<bool>,
    /// Whether list indentation is added automatically.
    #[serde(
        default,
        rename = "smartIndentList",
        skip_serializing_if = "Option::is_none"
    )]
    pub smart_indent_list: Option<bool>,
    /// Whether Tab inserts a tab character instead of spaces.
    #[serde(default, rename = "useTab", skip_serializing_if = "Option::is_none")]
    pub use_tab: Option<bool>,
    /// Number of spaces one indentation level uses.
    #[serde(default, rename = "tabSize", skip_serializing_if = "Option::is_none")]
    pub tab_size: Option<u8>,
    /// Whether pasted HTML is converted to Markdown.
    #[serde(
        default,
        rename = "autoConvertHtml",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_convert_html: Option<bool>,
    /// Whether Vim key bindings are active.
    #[serde(default, rename = "vimMode", skip_serializing_if = "Option::is_none")]
    pub vim_mode: Option<bool>,
    /// Whether the note title is shown above the editor.
    #[serde(
        default,
        rename = "showInlineTitle",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_inline_title: Option<bool>,
    /// Whether Settings opens in its own window.
    #[serde(
        default,
        rename = "settingsPopoutWindow",
        skip_serializing_if = "Option::is_none"
    )]
    pub settings_popout_window: Option<bool>,
    /// Whether the readable line length is capped.
    #[serde(
        default,
        rename = "readableLineLength",
        skip_serializing_if = "Option::is_none"
    )]
    pub readable_line_length: Option<bool>,
    /// Whether a single line break is rendered as a break.
    #[serde(
        default,
        rename = "strictLineBreaks",
        skip_serializing_if = "Option::is_none"
    )]
    pub strict_line_breaks: Option<bool>,
    /// How properties are shown: `visible`, `hidden`, or `source`.
    #[serde(
        default,
        rename = "propertiesInDocument",
        skip_serializing_if = "Option::is_none"
    )]
    pub properties_in_document: Option<String>,
    /// Whether headings are foldable.
    #[serde(
        default,
        rename = "foldHeading",
        skip_serializing_if = "Option::is_none"
    )]
    pub fold_heading: Option<bool>,
    /// Whether indented lines are foldable.
    #[serde(
        default,
        rename = "foldIndent",
        skip_serializing_if = "Option::is_none"
    )]
    pub fold_indent: Option<bool>,
    /// Whether line numbers are shown.
    #[serde(
        default,
        rename = "showLineNumber",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_line_number: Option<bool>,
    /// Whether indentation guides are shown.
    #[serde(
        default,
        rename = "showIndentGuide",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_indent_guide: Option<bool>,
    /// Whether the editor is laid out right to left.
    #[serde(
        default,
        rename = "rightToLeft",
        skip_serializing_if = "Option::is_none"
    )]
    pub right_to_left: Option<bool>,
    /// The view a note opens in: `source` or `preview`.
    #[serde(
        default,
        rename = "defaultViewMode",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_view_mode: Option<String>,
    /// Whether Live Preview is used in source mode.
    #[serde(
        default,
        rename = "livePreview",
        skip_serializing_if = "Option::is_none"
    )]
    pub live_preview: Option<bool>,
    /// Whether a newly opened tab receives focus.
    #[serde(
        default,
        rename = "focusNewTab",
        skip_serializing_if = "Option::is_none"
    )]
    pub focus_new_tab: Option<bool>,
    /// Whether saving a note formats it with the Markdown linter rules.
    #[serde(
        default,
        rename = "formatOnSave",
        skip_serializing_if = "Option::is_none"
    )]
    pub format_on_save: Option<bool>,
    // Local CLI and MCP
    /// Whether the running window answers local CLI and MCP queries.
    ///
    /// Absent means enabled, matching the default when the feature was added.
    #[serde(
        default,
        rename = "cliEnabled",
        skip_serializing_if = "Option::is_none"
    )]
    pub cli_enabled: Option<bool>,
    /// Whether local CLI and MCP tools may change notes in this vault.
    ///
    /// Absent means off: writes are opt-in per vault.
    #[serde(
        default,
        rename = "cliWriteEnabled",
        skip_serializing_if = "Option::is_none"
    )]
    pub cli_write_enabled: Option<bool>,
    // Files and links
    /// Whether deleting a file asks for confirmation.
    #[serde(
        default,
        rename = "promptDelete",
        skip_serializing_if = "Option::is_none"
    )]
    pub prompt_delete: Option<bool>,
    /// What deleting does: `system`, `local`, or `none`.
    #[serde(
        default,
        rename = "trashOption",
        skip_serializing_if = "Option::is_none"
    )]
    pub trash_option: Option<String>,
    /// Whether links are updated when a file is renamed.
    #[serde(
        default,
        rename = "alwaysUpdateLinks",
        skip_serializing_if = "Option::is_none"
    )]
    pub always_update_links: Option<bool>,
    /// Where new files go: `root`, `current`, or `folder`.
    #[serde(
        default,
        rename = "newFileLocation",
        skip_serializing_if = "Option::is_none"
    )]
    pub new_file_location: Option<String>,
    /// Folder new files go in, when `new_file_location` is `folder`.
    #[serde(
        default,
        rename = "newFileFolderPath",
        skip_serializing_if = "Option::is_none"
    )]
    pub new_file_folder_path: Option<String>,
    /// Whether internal links are written as Markdown links.
    #[serde(
        default,
        rename = "useMarkdownLinks",
        skip_serializing_if = "Option::is_none"
    )]
    pub use_markdown_links: Option<bool>,
    /// How new links are formed: `shortest`, `relative`, or `absolute`.
    #[serde(
        default,
        rename = "newLinkFormat",
        skip_serializing_if = "Option::is_none"
    )]
    pub new_link_format: Option<String>,
    /// Whether unsupported file types are shown in the explorer.
    #[serde(
        default,
        rename = "showUnsupportedFiles",
        skip_serializing_if = "Option::is_none"
    )]
    pub show_unsupported_files: Option<bool>,
    /// Vault root, a folder path, or `./subfolder` under the current folder.
    #[serde(
        default,
        rename = "attachmentFolderPath",
        skip_serializing_if = "Option::is_none"
    )]
    pub attachment_folder_path: Option<String>,
    /// The Excluded files rules.
    ///
    /// The outer `None` means the key is missing; `Some(None)` is the `null`
    /// the file writes when the last rule is deleted, kept apart from a missing
    /// key and from `[]` so each comes back as it was read.
    #[allow(
        clippy::option_option,
        reason = "distinguishes a missing key from the null Obsidian writes"
    )]
    #[serde(
        default,
        rename = "userIgnoreFilters",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub user_ignore_filters: Option<Option<Vec<String>>>,
    /// The last values used by Export to PDF.
    #[serde(
        default,
        rename = "pdfExportSettings",
        skip_serializing_if = "Option::is_none"
    )]
    pub pdf_export_settings: Option<PdfExportSettings>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl AppConfig {
    /// Sets the new note folder from a settings field.
    ///
    /// A cleared field is stored as an empty string, not `None`: the writer
    /// keeps keys it is not given, so the old folder would come back.
    pub fn set_new_file_folder_path(&mut self, value: &str) {
        self.new_file_folder_path = Some(folder_value(value));
    }

    /// The folder a new note goes in (empty for the vault root), or `None`
    /// when no location is configured. `current_file` is the path of the file
    /// being viewed, for the "same folder" location.
    #[must_use]
    pub fn new_note_folder<'a>(&'a self, current_file: Option<&'a str>) -> Option<&'a str> {
        let folder = match self.new_file_location.as_deref()? {
            "current" => current_file
                .and_then(|path| path.rsplit_once('/'))
                .map_or("", |(parent, _)| parent),
            "folder" => self.new_file_folder_path.as_deref().unwrap_or_default(),
            _ => "",
        };
        Some(folder)
    }

    /// Sets the attachment folder from a settings field, like
    /// [`Self::set_new_file_folder_path`].
    pub fn set_attachment_folder_path(&mut self, value: &str) {
        self.attachment_folder_path = Some(folder_value(value));
    }

    /// Whether local CLI and MCP access is enabled, defaulting to on.
    #[must_use]
    pub const fn cli_access_enabled(&self) -> bool {
        match self.cli_enabled {
            Some(false) => false,
            Some(true) | None => true,
        }
    }

    /// Whether local CLI and MCP writes are enabled, defaulting to off.
    #[must_use]
    pub const fn cli_write_access_enabled(&self) -> bool {
        matches!(self.cli_write_enabled, Some(true))
    }

    /// Whether spellcheck is on in the editor, defaulting to on.
    #[must_use]
    pub const fn spellcheck_enabled(&self) -> bool {
        match self.spellcheck {
            Some(false) => false,
            Some(true) | None => true,
        }
    }

    /// The configured spellcheck dictionary ids, empty when none are set.
    #[must_use]
    pub fn spellcheck_languages(&self) -> &[String] {
        self.spellcheck_languages.as_deref().unwrap_or(&[])
    }

    /// The custom spellcheck words, empty when none are set.
    #[must_use]
    pub fn spellcheck_words(&self) -> &[String] {
        self.spellcheck_dictionary.as_deref().unwrap_or(&[])
    }

    /// Adds a word to the custom spellcheck dictionary.
    ///
    /// Returns whether the word was new. Matching is case-insensitive, so
    /// adding `GitHub` when `github` is already present changes nothing.
    pub fn add_spellcheck_word(&mut self, word: &str) -> bool {
        let word = word.trim();
        if word.is_empty() {
            return false;
        }
        let lower = word.to_lowercase();
        let words = self.spellcheck_dictionary.get_or_insert_with(Vec::new);
        if words
            .iter()
            .any(|existing| existing.to_lowercase() == lower)
        {
            return false;
        }
        words.push(word.to_owned());
        true
    }

    /// Removes every custom spellcheck word.
    pub fn clear_spellcheck_words(&mut self) {
        // An empty list, not a missing key: merging keeps keys that are absent.
        self.spellcheck_dictionary = Some(Vec::new());
    }

    /// The indentation string derived from `useTab` and `tabSize`.
    ///
    /// `useTab` selects a literal tab; otherwise `tabSize` spaces are used,
    /// defaulting to four when the document omits both keys.
    #[must_use]
    pub fn editor_indent(&self) -> String {
        if self.use_tab == Some(true) {
            return "\t".to_owned();
        }
        let width = self.tab_size.map_or(4, |size| size.clamp(1, 8));
        " ".repeat(usize::from(width))
    }

    /// The Excluded files rules, none when the key is missing or `null`.
    #[must_use]
    pub fn ignore_filters(&self) -> &[String] {
        self.user_ignore_filters
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or(&[])
    }

    /// Replaces the Excluded files rules in the format's own way:
    /// deleting the last one leaves the key as `null`, not `[]`.
    pub fn set_ignore_filters(&mut self, filters: Vec<String>) {
        self.user_ignore_filters = Some((!filters.is_empty()).then_some(filters));
    }

    /// Whether an Excluded files rule covers `path`: the file itself, a folder
    /// above it, or a regular expression rule (`/.../`) matching the path.
    #[must_use]
    pub fn excludes(&self, path: &str) -> bool {
        ExcludeRules::new(self.ignore_filters()).matches(path)
    }

    /// Whether renaming or moving a note rewrites the links to it.
    #[must_use]
    pub fn updates_links(&self) -> bool {
        self.always_update_links.unwrap_or(true)
    }

    /// What deleting a note or folder does, defaulting to the OS trash when
    /// `trashOption` is missing or unknown.
    #[must_use]
    pub fn trash(&self) -> TrashOption {
        TrashOption::parse(self.trash_option.as_deref())
    }
}

/// What deleting a note or folder does, from `app.json`'s `trashOption`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrashOption {
    /// Move the deleted file or folder to the operating system's trash.
    #[default]
    System,
    /// Move the deleted file or folder to `<vault>/.trash`.
    Local,
    /// Remove the deleted file or folder permanently.
    None,
}

impl TrashOption {
    /// Parses the `trashOption` values, falling back to the OS trash.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            Some("local") => Self::Local,
            Some("none") => Self::None,
            _ => Self::System,
        }
    }
}

/// A key that is present, `null` included: `Some(None)` for `null`, so a double
/// option tells it from a missing key (which `default` makes `None`).
#[allow(
    clippy::option_option,
    reason = "a missing key and Obsidian's explicit null must stay distinguishable"
)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `app.json`'s `pdfExportSettings`, in the key order the format writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfExportSettings {
    /// Whether the note name is printed.
    #[serde(
        default,
        rename = "includeName",
        skip_serializing_if = "Option::is_none"
    )]
    pub include_name: Option<bool>,
    /// Paper size, such as `A4`.
    #[serde(default, rename = "pageSize", skip_serializing_if = "Option::is_none")]
    pub page_size: Option<String>,
    /// Whether the page is landscape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landscape: Option<bool>,
    /// Margin preset: a string such as `"0"`, `"1"`, or `"2"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<String>,
    /// Image downscale percentage.
    #[serde(
        default,
        rename = "downscalePercent",
        skip_serializing_if = "Option::is_none"
    )]
    pub downscale_percent: Option<u32>,
    /// Keys this crate does not model, kept for the round trip.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn folder_value(value: &str) -> String {
    if value.trim().is_empty() {
        String::new()
    } else {
        value.to_owned()
    }
}

#[cfg(test)]
mod new_note_tests {
    use super::AppConfig;

    #[test]
    fn new_notes_go_to_the_configured_folder() {
        let mut config = AppConfig::default();
        assert_eq!(config.new_note_folder(Some("a/b.md")), None);
        config.new_file_location = Some("current".to_owned());
        assert_eq!(config.new_note_folder(Some("a/c/b.md")), Some("a/c"));
        assert_eq!(config.new_note_folder(Some("b.md")), Some(""));
        assert_eq!(config.new_note_folder(None), Some(""));
        config.new_file_location = Some("folder".to_owned());
        config.set_new_file_folder_path("Inbox");
        assert_eq!(config.new_note_folder(Some("a/b.md")), Some("Inbox"));
        config.new_file_location = Some("root".to_owned());
        assert_eq!(config.new_note_folder(Some("a/b.md")), Some(""));
    }
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    clippy::assert_is_empty,
    reason = "tests index fixed fixtures and show an empty filter list explicitly"
)]
mod tests {
    use super::{AppConfig, PdfExportSettings, TrashOption};
    use crate::settings::{parse_config, write_config};

    #[test]
    fn trash_option_defaults_to_system_and_reads_values() {
        let config = AppConfig::default();
        assert_eq!(config.trash(), TrashOption::System);

        let local: AppConfig = parse_config(r#"{"trashOption":"local"}"#).unwrap();
        assert_eq!(local.trash(), TrashOption::Local);
        let none: AppConfig = parse_config(r#"{"trashOption":"none"}"#).unwrap();
        assert_eq!(none.trash(), TrashOption::None);
        let unknown: AppConfig = parse_config(r#"{"trashOption":"recycle"}"#).unwrap();
        assert_eq!(unknown.trash(), TrashOption::System);
    }

    #[test]
    fn a_cleared_folder_survives_write_and_reload() {
        let disk = r#"{"attachmentFolderPath":"Assets","newFileFolderPath":"Inbox","theirs":1}"#;
        let mut config: AppConfig = parse_config(disk).unwrap();
        config.set_attachment_folder_path("  ");
        config.set_new_file_folder_path("");
        let written = write_config(Some(disk), &config).unwrap();
        let reloaded: AppConfig = parse_config(&written).unwrap();
        assert_eq!(reloaded.attachment_folder_path.as_deref(), Some(""));
        assert_eq!(reloaded.new_file_folder_path.as_deref(), Some(""));
        assert!(written.contains("\"theirs\": 1"));
    }

    #[test]
    fn excluded_files_rules_cover_whole_folders_and_files() {
        let mut config = AppConfig::default();
        assert!(!config.excludes("a.md"));
        config.set_ignore_filters(vec![
            "Archive/".to_owned(),
            "Notes/draft.md".to_owned(),
            "/".to_owned(),
        ]);
        assert!(config.excludes("Archive/a.md"));
        assert!(config.excludes("Archive/Old/a.md"));
        assert!(config.excludes("Notes/draft.md"));
        assert!(!config.excludes("Archives/a.md"));
        assert!(!config.excludes("Notes/other.md"));
    }

    #[test]
    fn excluded_files_regex_rules_match_anywhere_in_the_path() {
        let mut config = AppConfig::default();
        config.set_ignore_filters(vec![
            "/^Archive.*\\.md$/".to_owned(),
            "/(^|/)Drafts(/|$)/".to_owned(),
            "/[unclosed/".to_owned(),
        ]);
        assert!(config.excludes("Archive/a.md"));
        assert!(config.excludes("Archive/Old/a.md"));
        assert!(!config.excludes("Archive/a.png"));
        assert!(config.excludes("Notes/Drafts/b.md"));
        assert!(!config.excludes("Drafts.md"));
        assert!(!config.excludes("Other/a.md"));
    }

    #[test]
    fn app_json_reads_obsidians_camel_case_keys() {
        let config: AppConfig = parse_config(
            r#"{"autoPairBrackets":true,"tabSize":4,"propertiesInDocument":"source","trashOption":"system","userIgnoreFilters":["Archive/"],"pdfExportSettings":{"includeName":true,"pageSize":"A4","margin":"1"}}"#,
        )
        .unwrap();
        assert_eq!(config.auto_pair_brackets, Some(true));
        assert_eq!(config.tab_size, Some(4));
        assert_eq!(config.properties_in_document.as_deref(), Some("source"));
        assert_eq!(config.trash_option.as_deref(), Some("system"));
        assert_eq!(config.ignore_filters(), ["Archive/"]);
        let pdf = config.pdf_export_settings.unwrap();
        assert_eq!(pdf.include_name, Some(true));
        assert_eq!(pdf.page_size.as_deref(), Some("A4"));
        assert_eq!(pdf.margin.as_deref(), Some("1"));
    }

    #[test]
    fn format_on_save_round_trips_through_app_json() {
        let config: AppConfig = parse_config(r#"{"formatOnSave":true}"#).unwrap();
        assert_eq!(config.format_on_save, Some(true));
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({"formatOnSave": true})
        );
    }

    #[test]
    fn spellcheck_settings_round_trip_and_custom_words_dedupe() {
        let mut config: AppConfig = parse_config(
            r#"{"spellcheck":true,"spellcheckLanguages":["en_US","de_DE"],"spellcheckDictionary":["GitHub"]}"#,
        )
        .unwrap();
        assert!(config.spellcheck_enabled());
        assert_eq!(config.spellcheck_languages(), ["en_US", "de_DE"]);
        assert_eq!(config.spellcheck_words(), ["GitHub"]);
        assert!(!config.add_spellcheck_word("github"));
        assert!(config.add_spellcheck_word("GitLab"));
        assert_eq!(config.spellcheck_words(), ["GitHub", "GitLab"]);
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({
                "spellcheck": true,
                "spellcheckLanguages": ["en_US", "de_DE"],
                "spellcheckDictionary": ["GitHub", "GitLab"]
            })
        );
        config.clear_spellcheck_words();
        assert!(config.spellcheck_words().is_empty());
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({
                "spellcheck": true,
                "spellcheckLanguages": ["en_US", "de_DE"],
                "spellcheckDictionary": []
            })
        );
        assert!(AppConfig::default().spellcheck_enabled());
        assert!(
            !AppConfig {
                spellcheck: Some(false),
                ..AppConfig::default()
            }
            .spellcheck_enabled()
        );
    }

    #[test]
    fn settings_popout_window_round_trips_through_app_json() {
        let config: AppConfig = parse_config(r#"{"settingsPopoutWindow":true}"#).unwrap();
        assert_eq!(config.settings_popout_window, Some(true));
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({"settingsPopoutWindow": true})
        );
    }

    #[test]
    fn cli_access_defaults_on_and_reads_cli_enabled() {
        assert!(AppConfig::default().cli_access_enabled());
        let off: AppConfig = parse_config(r#"{"cliEnabled":false}"#).unwrap();
        assert!(!off.cli_access_enabled());
        assert_eq!(
            serde_json::to_value(&off).unwrap(),
            serde_json::json!({"cliEnabled": false})
        );
        let on: AppConfig = parse_config(r#"{"cliEnabled":true}"#).unwrap();
        assert!(on.cli_access_enabled());
    }

    #[test]
    fn cli_writes_default_off_and_read_cli_write_enabled() {
        assert!(!AppConfig::default().cli_write_access_enabled());
        let on: AppConfig = parse_config(r#"{"cliWriteEnabled":true}"#).unwrap();
        assert!(on.cli_write_access_enabled());
        assert_eq!(
            serde_json::to_value(&on).unwrap(),
            serde_json::json!({"cliWriteEnabled": true})
        );
        let off: AppConfig = parse_config(r#"{"cliWriteEnabled":false}"#).unwrap();
        assert!(!off.cli_write_access_enabled());
    }

    #[test]
    fn unknown_keys_round_trip() {
        let config: AppConfig =
            parse_config(r#"{"vimMode":true,"someFutureKey":{"nested":[1,2]}}"#).unwrap();
        assert_eq!(
            config.extra["someFutureKey"],
            serde_json::json!({"nested": [1, 2]})
        );
        let back = serde_json::to_value(&config).unwrap();
        assert_eq!(
            back,
            serde_json::json!({"vimMode": true, "someFutureKey": {"nested": [1, 2]}})
        );
    }

    #[test]
    fn the_last_ignore_filter_leaves_null_rather_than_an_empty_list() {
        let mut config = AppConfig::default();
        config.set_ignore_filters(vec!["Drafts/".into()]);
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({"userIgnoreFilters": ["Drafts/"]})
        );
        config.set_ignore_filters(Vec::new());
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::json!({"userIgnoreFilters": null})
        );
        assert!(config.ignore_filters().is_empty());
        // A file that never had the key keeps it out of the output.
        let untouched = AppConfig::default();
        assert_eq!(
            serde_json::to_value(&untouched).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn pdf_settings_round_trip() {
        let settings: PdfExportSettings = parse_config(
            r#"{"pageSize":"Letter","landscape":true,"margin":"2","downscalePercent":80,"futureKey":1}"#,
        )
        .unwrap();
        assert_eq!(settings.page_size.as_deref(), Some("Letter"));
        assert_eq!(settings.landscape, Some(true));
        assert_eq!(settings.downscale_percent, Some(80));
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            serde_json::json!({"pageSize":"Letter","landscape":true,"margin":"2","downscalePercent":80,"futureKey":1})
        );
    }
}
