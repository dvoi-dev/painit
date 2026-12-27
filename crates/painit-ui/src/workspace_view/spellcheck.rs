//! Per-vault spellcheck state: dictionary discovery, loading, and custom words.
//!
//! Dictionary files are read and parsed off the UI thread. The resulting
//! [`SpellChecker`] is shared with the editor and secondary windows, so a
//! custom word added from the context menu takes effect everywhere at once.

use std::path::Path;

use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo, SpellChecker};

use super::*;

/// The spellcheck settings the current checker was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SpellcheckConfig {
    /// The vault, whose own dictionaries shadow the installed ones.
    root: Option<std::path::PathBuf>,
    enabled: bool,
    languages: Option<Vec<String>>,
    custom: Vec<String>,
}

impl SpellcheckConfig {
    fn from_app(app: &painit_core::settings::AppConfig, root: Option<&Path>) -> Self {
        Self {
            root: root.map(Path::to_path_buf),
            enabled: app.spellcheck_enabled(),
            languages: app.spellcheck_languages.clone(),
            custom: app.spellcheck_words().to_vec(),
        }
    }
}

/// What one background spellcheck load produced.
struct SpellcheckLoad {
    available: Vec<DictionaryInfo>,
    selected: Vec<String>,
    checker: Option<Arc<SpellChecker>>,
    error: Option<String>,
}

/// Spellcheck dictionaries and the active checker for the open vault.
#[derive(Debug, Default)]
pub(super) struct SpellcheckState {
    /// Dictionaries discovered on this machine and in the vault.
    pub(super) available: Vec<DictionaryInfo>,
    /// Dictionary ids the active checker was built from.
    pub(super) selected: Vec<String>,
    /// The active checker, when spellcheck is on and a dictionary loaded.
    pub(super) checker: Option<Arc<SpellChecker>>,
    /// Counts load requests, so stale background results are dropped.
    pub(super) epoch: u64,
    /// Whether a background load is running.
    pub(super) loading: bool,
    /// Whether discovery has run at least once.
    pub(super) discovered: bool,
    /// Last load error, if any.
    pub(super) error: Option<String>,
    /// The settings the current state was built from.
    applied: Option<SpellcheckConfig>,
}

impl WorkspaceView {
    /// Rebuilds the spellchecker when the vault's spellcheck settings changed.
    pub(super) fn refresh_spellcheck(&mut self, cx: &mut Context<Self>) {
        self.refresh_spellcheck_inner(false, cx);
    }

    /// Re-scans the dictionary directories and reloads the active languages.
    pub(super) fn rescan_spellcheck(&mut self, cx: &mut Context<Self>) {
        self.refresh_spellcheck_inner(true, cx);
    }

    fn refresh_spellcheck_inner(&mut self, force: bool, cx: &mut Context<Self>) {
        let app = self
            .session
            .vault_settings()
            .map_or_else(painit_core::settings::AppConfig::default, |settings| {
                settings.app.clone()
            });
        let config = SpellcheckConfig::from_app(&app, self.session.vault_root());
        if !force
            && !self.spellcheck.loading
            && self.spellcheck.discovered
            && self.spellcheck.applied.as_ref() == Some(&config)
        {
            return;
        }
        let Some(root) = self.session.vault_root().map(Path::to_path_buf) else {
            self.spellcheck = SpellcheckState::default();
            self.editor
                .update(cx, |area, cx| area.set_spellcheck(None, cx));
            self.apply_editor_config_to_workspace_windows(cx);
            return;
        };
        self.spellcheck.applied = Some(config.clone());
        let epoch = self.spellcheck.epoch.wrapping_add(1);
        self.spellcheck.epoch = epoch;
        self.spellcheck.loading = true;
        self.spellcheck.error = None;
        let backend = Arc::clone(&self.backend);
        let task = cx.background_spawn(async move { load_spellcheck(backend, &root, &config) });
        cx.spawn(async move |this, cx| {
            let load = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.spellcheck.epoch != epoch {
                    return;
                }
                this.spellcheck.available = load.available;
                this.spellcheck.selected = load.selected;
                this.spellcheck.checker = load.checker.clone();
                this.spellcheck.loading = false;
                this.spellcheck.discovered = true;
                this.spellcheck.error = load.error;
                this.editor
                    .update(cx, |area, cx| area.set_spellcheck(load.checker, cx));
                this.apply_editor_config_to_workspace_windows(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Flips `spellcheck` in `app.json` and applies it.
    pub(super) fn toggle_spellcheck(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        let enabled = !app.spellcheck_enabled();
        app.spellcheck = Some(enabled);
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = if enabled {
                    "Spellcheck enabled".to_owned()
                } else {
                    "Spellcheck disabled".to_owned()
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Adds or removes one dictionary id from `spellcheckLanguages`.
    pub(super) fn set_spellcheck_language(
        &mut self,
        id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        // Without a configured list, the change applies to the default in use.
        let mut languages = app
            .spellcheck_languages
            .clone()
            .filter(|list| !list.is_empty())
            .unwrap_or_else(|| self.spellcheck.selected.clone());
        if enabled {
            if !languages
                .iter()
                .any(|language| same_dictionary(language, id))
            {
                languages.push(id.to_owned());
            }
        } else {
            languages.retain(|language| !same_dictionary(language, id));
        }
        app.spellcheck_languages = Some(languages);
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Settings saved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Adds a word to the vault's custom dictionary and the active checker.
    pub(super) fn add_spellcheck_word(&mut self, word: String, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        if !app.add_spellcheck_word(&word) {
            self.status = format!("`{word}` is already in the dictionary");
            cx.notify();
            return;
        }
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                if let Some(checker) = &self.spellcheck.checker {
                    checker.add_word(&word);
                }
                self.spellcheck.applied =
                    Some(SpellcheckConfig::from_app(&app, self.session.vault_root()));
                self.editor.update(cx, TextArea::invalidate_spellcheck);
                self.apply_editor_config_to_workspace_windows(cx);
                self.refresh_spellcheck(cx);
                self.status = format!("Added `{word}` to the dictionary");
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Removes every custom spellcheck word from the vault.
    pub(super) fn clear_spellcheck_words(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        app.clear_spellcheck_words();
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Cleared the custom dictionary".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Suggestions for a misspelled word from the active checker.
    pub(super) fn spellcheck_suggestions(&self, word: &str) -> Vec<String> {
        self.spellcheck
            .checker
            .as_ref()
            .map_or_else(Vec::new, |checker| checker.suggest(word, 5))
    }

    /// Whether a dictionary is loaded and spellcheck is active.
    #[cfg(test)]
    pub(super) fn spellcheck_active(&self) -> bool {
        self.spellcheck.checker.is_some()
    }
}

/// Discovers dictionaries and builds the checker for `config`.
fn load_spellcheck(
    backend: Arc<dyn UiBackend>,
    root: &Path,
    config: &SpellcheckConfig,
) -> SpellcheckLoad {
    let available = backend.spellcheck_dictionaries(Some(root));
    let selected = select_languages(backend.as_ref(), &available, config.languages.as_deref());
    let missing = selected.is_empty()
        && config
            .languages
            .as_ref()
            .is_some_and(|list| !list.is_empty());
    let mut error =
        missing.then(|| "The configured spellcheck dictionaries are not installed".to_owned());
    let checker = if config.enabled && !selected.is_empty() {
        load_checker(
            backend.as_ref(),
            root,
            &selected,
            &config.custom,
            &mut error,
        )
    } else {
        None
    };
    SpellcheckLoad {
        available,
        selected,
        checker,
        error,
    }
}

/// Resolves the configured languages, or picks the locale default.
fn select_languages(
    backend: &dyn UiBackend,
    available: &[DictionaryInfo],
    configured: Option<&[String]>,
) -> Vec<String> {
    match configured.filter(|list| !list.is_empty()) {
        Some(list) => list
            .iter()
            .filter_map(|id| {
                available
                    .iter()
                    .find(|dictionary| same_dictionary(&dictionary.id, id))
            })
            .map(|dictionary| dictionary.id.clone())
            .collect(),
        None => backend
            .default_spellcheck_language(available)
            .into_iter()
            .collect(),
    }
}

/// Whether two ids name one dictionary: Obsidian writes `en-US` where the
/// Hunspell files are `en_US`.
fn same_dictionary(left: &str, right: &str) -> bool {
    left.replace('-', "_")
        .eq_ignore_ascii_case(&right.replace('-', "_"))
}

/// Reads and parses the selected dictionaries.
fn load_checker(
    backend: &dyn UiBackend,
    root: &Path,
    selected: &[String],
    custom: &[String],
    error: &mut Option<String>,
) -> Option<Arc<SpellChecker>> {
    let mut files: Vec<DictionaryFiles> = Vec::new();
    for id in selected {
        match backend.read_spellcheck_dictionary(Some(root), id) {
            Ok(Some(file)) => files.push(file),
            Ok(None) => {
                *error = Some(format!("Spellcheck dictionary `{id}` is not installed"));
            }
            Err(read_error) => {
                *error = Some(format!(
                    "Could not read spellcheck dictionary `{id}`: {read_error}"
                ));
            }
        }
    }
    if files.is_empty() {
        return None;
    }
    match SpellChecker::from_files(&files, custom) {
        Ok(checker) => Some(Arc::new(checker)),
        Err(parse_error) => {
            *error = Some(parse_error.to_string());
            None
        }
    }
}
