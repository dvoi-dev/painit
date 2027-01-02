//! Shared in-memory backend and snapshot helpers for session unit tests.

#![allow(
    clippy::redundant_pub_crate,
    reason = "the agent query tests share this test-only helper across sibling modules"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use painit_core::git::{FileDiff, GitCommit, GitStatus};
use painit_core::spellcheck::{DictionaryFiles, DictionaryInfo};
use painit_core::{
    CacheLoadStats, CommandId, ContentDigest, Document, Note, NoteContent, NoteFileMetadata,
    NotePath, PluginId, ScannedNote, UiEvent, UiPanel, Vault, VaultChangeBatch, VaultId,
    VaultIndex,
};

use crate::backend::{
    AppUpdateInfo, AppUpdateInstalled, AudioPlaybackStatus, AudioRecording, BackendError,
    ChangeFeed, DownloadedFile, NativeClipboard, PluginCatalog, PluginInstall, PluginKeyBinding,
    PluginSnippet, PluginToggle, RecordingOwner, RecoverySnapshot, ThemeDefinition, UiBackend,
    UpdateNotes, VaultFingerprintScan, VaultScan, VaultSettings, VaultTheme, VaultWindowState,
};
use crate::session::{Session, VaultSnapshot};

#[derive(Debug, Default)]
pub(crate) struct MemoryBackend {
    pub(super) notes: Mutex<BTreeMap<String, String>>,
    /// Paths whose note writes fail.
    pub(crate) failing_writes: Mutex<std::collections::BTreeSet<String>>,
    pub(super) attachments: Mutex<BTreeMap<String, Vec<u8>>>,
    pub(super) created_folders: Mutex<Vec<String>>,
    pub(super) renamed_folders: Mutex<Vec<(String, String)>>,
    pub(super) opened_default: Mutex<Vec<String>>,
    pub(super) shown_explorer: Mutex<Vec<String>>,
    pub(super) existing_folders: Mutex<Vec<String>>,
    pub(super) update_check: Mutex<Option<Result<AppUpdateInfo, String>>>,
    pub(super) update_install: Mutex<Option<Result<AppUpdateInstalled, String>>>,
    pub(super) update_notes: Mutex<Option<UpdateNotes>>,
    pub(super) restart_error: Mutex<Option<String>>,
    pub(super) restarts: Mutex<usize>,
    pub(super) downloads: Mutex<BTreeMap<String, Result<DownloadedFile, String>>>,
    pub(super) window_state: Mutex<VaultWindowState>,
    pub(super) workspace_layouts: Mutex<Vec<(serde_json::Value, Option<String>)>>,
    pub(super) settings: Mutex<VaultSettings>,
    pub(super) keychain: Mutex<painit_core::Keychain>,
    pub(super) watcher_disabled: AtomicBool,
    pub(super) reseeded: Arc<Mutex<Vec<NotePath>>>,
    /// A note that is written the moment the vault is watched.
    pub(crate) note_on_watch: Mutex<Option<String>>,
    pub(super) vault_themes: Mutex<BTreeMap<String, (String, String)>>,
    pub(super) css_snippets: Mutex<BTreeMap<String, String>>,
    pub(super) plugin_css: Mutex<Vec<String>>,
    pub(super) recovery: Mutex<Vec<(String, String)>>,
    pub(super) recovery_latest: Mutex<BTreeMap<String, u64>>,
    pub(super) audio_playing: Mutex<Option<(String, Duration, Option<Duration>)>>,
    pub(super) audio_recording: AtomicBool,
    pub(super) audio_recording_data: Mutex<Vec<u8>>,
    pub(crate) lost_recordings: Mutex<Vec<(RecordingOwner, AudioRecording)>>,
    pub(crate) forgotten_recordings: Mutex<Vec<PathBuf>>,
    /// How many of the next attachment writes fail.
    pub(crate) failing_attachments: std::sync::atomic::AtomicUsize,
    pub(super) plugin_keymaps: Mutex<BTreeMap<String, Vec<PluginKeyBinding>>>,
    pub(super) plugin_snippets: Mutex<BTreeMap<String, Vec<PluginSnippet>>>,
    pub(super) plugin_install: Mutex<Option<PluginInstall>>,
    pub(super) plugin_catalog: Mutex<PluginCatalog>,
    pub(super) markdown_transform: Mutex<Option<String>>,
    pub(super) code_block_transform: Mutex<Option<String>>,
    pub(super) plugin_notices: Mutex<Vec<String>>,
    pub(super) plugin_command_checks: Mutex<BTreeMap<String, bool>>,
    pub(super) plugin_command_check_calls: Mutex<Vec<(PluginId, CommandId, Option<String>)>>,
    pub(super) plugin_events: Mutex<Vec<(PluginId, UiEvent)>>,
    pub(super) markdown_transform_calls: Mutex<usize>,
    pub(super) code_block_transform_calls: Mutex<usize>,
    pub(super) native_clipboard: Mutex<NativeClipboard>,
    pub(super) fetched_html: Mutex<Option<String>>,
    pub(super) git_status: Mutex<Option<Result<Option<GitStatus>, String>>>,
    pub(super) git_init: Mutex<Option<Result<(), String>>>,
    pub(super) git_commit: Mutex<Option<Result<GitCommit, String>>>,
    pub(super) git_history: Mutex<BTreeMap<String, Vec<GitCommit>>>,
    pub(super) git_diffs: Mutex<BTreeMap<(String, Option<String>), FileDiff>>,
    pub(super) git_versions: Mutex<BTreeMap<(String, String), Option<String>>>,
    pub(super) git_init_calls: Mutex<usize>,
    pub(super) git_commit_messages: Mutex<Vec<String>>,
    pub(super) git_version_requests: Mutex<Vec<(String, String)>>,
    pub(super) encrypted_notes: Mutex<Option<Result<Vec<String>, String>>>,
    pub(super) encrypt_note_result: Mutex<Option<Result<String, String>>>,
    pub(super) encrypt_folder_result: Mutex<Option<Result<Vec<String>, String>>>,
    pub(super) decrypt_note_result: Mutex<Option<Result<String, String>>>,
    pub(super) decrypt_folder_result: Mutex<Option<Result<Vec<String>, String>>>,
    pub(super) encrypted_list_calls: Mutex<usize>,
    pub(super) encrypt_note_calls: Mutex<Vec<String>>,
    pub(super) encrypt_folder_calls: Mutex<Vec<String>>,
    pub(super) decrypt_note_calls: Mutex<Vec<String>>,
    pub(super) decrypt_folder_calls: Mutex<Vec<String>>,
    pub(crate) spellcheck_dictionaries: Mutex<Vec<DictionaryInfo>>,
    pub(crate) spellcheck_files: Mutex<BTreeMap<String, DictionaryFiles>>,
    pub(crate) backup_result: Mutex<Option<Result<painit_core::BackupSummary, String>>>,
    pub(crate) restore_result: Mutex<Option<Result<painit_core::RestoreSummary, String>>>,
    pub(crate) export_result: Mutex<Option<Result<painit_core::VaultExportSummary, String>>>,
    pub(crate) backup_calls: Mutex<Vec<(String, String)>>,
    pub(crate) restore_calls: Mutex<Vec<(String, String)>>,
    pub(crate) export_calls: Mutex<Vec<(String, String)>>,
}

impl MemoryBackend {
    pub(super) fn set_note(&self, path: &str, body: &str) {
        self.notes
            .lock()
            .unwrap()
            .insert(path.to_owned(), body.to_owned());
    }

    /// Stores an attachment's text bytes for `read_attachment_text`.
    pub(crate) fn set_attachment_text(&self, path: &str, text: &str) {
        self.attachments
            .lock()
            .unwrap()
            .insert(path.to_owned(), text.as_bytes().to_vec());
    }

    pub(crate) fn window_state(&self) -> VaultWindowState {
        self.window_state.lock().unwrap().clone()
    }

    pub(crate) fn set_window_state(&self, state: VaultWindowState) {
        *self.window_state.lock().unwrap() = state;
    }

    pub(crate) fn workspace_layouts(&self) -> Vec<(serde_json::Value, Option<String>)> {
        self.workspace_layouts.lock().unwrap().clone()
    }

    pub(crate) fn set_settings(&self, settings: VaultSettings) {
        *self.settings.lock().unwrap() = settings;
    }

    pub(crate) fn keychain(&self) -> painit_core::Keychain {
        self.keychain.lock().unwrap().clone()
    }

    #[allow(dead_code, reason = "test helper kept for session fixtures")]
    pub(crate) fn set_keychain(&self, keychain: painit_core::Keychain) {
        *self.keychain.lock().unwrap() = keychain;
    }

    /// Configures what `install_plugin` returns in tests.
    pub(crate) fn set_plugin_install(&self, installed: PluginInstall) {
        *self.plugin_install.lock().unwrap() = Some(installed);
    }

    /// Configures the catalog that `discover_plugins` returns in tests.
    pub(crate) fn set_plugin_catalog(&self, catalog: PluginCatalog) {
        *self.plugin_catalog.lock().unwrap() = catalog;
    }

    /// Configures the CSS sheets that `plugin_css_sheets` returns in tests.
    pub(crate) fn set_plugin_css(&self, sheets: Vec<String>) {
        *self.plugin_css.lock().unwrap() = sheets;
    }

    /// Configures the notices that `take_plugin_notices` returns in tests.
    pub(crate) fn set_plugin_notices(&self, notices: Vec<String>) {
        *self.plugin_notices.lock().unwrap() = notices;
    }

    /// Seeds one Hunspell dictionary for spellcheck tests.
    pub(crate) fn set_spellcheck_dictionary(&self, id: &str, name: &str, aff: &str, dic: &str) {
        self.spellcheck_dictionaries
            .lock()
            .unwrap()
            .push(DictionaryInfo {
                id: id.to_owned(),
                name: name.to_owned(),
            });
        self.spellcheck_files.lock().unwrap().insert(
            id.to_owned(),
            DictionaryFiles {
                aff: aff.as_bytes().to_vec(),
                dic: dic.as_bytes().to_vec(),
            },
        );
    }

    /// Configures what `check_plugin_command` reports for a command id.
    pub(crate) fn set_plugin_command_check(&self, command_id: &str, available: bool) {
        self.plugin_command_checks
            .lock()
            .unwrap()
            .insert(command_id.to_owned(), available);
    }

    /// Returns the plugin command checks the backend has answered, with the
    /// active path each was asked about.
    pub(crate) fn plugin_command_check_calls(&self) -> Vec<(PluginId, CommandId, Option<String>)> {
        self.plugin_command_check_calls.lock().unwrap().clone()
    }

    /// Returns how many times the backend applied the Markdown transform.
    pub(crate) fn markdown_transform_calls(&self) -> usize {
        *self.markdown_transform_calls.lock().unwrap()
    }

    /// Returns how many times the backend rendered plugin code blocks.
    pub(crate) fn code_block_transform_calls(&self) -> usize {
        *self.code_block_transform_calls.lock().unwrap()
    }

    /// Returns the plugin UI events the view has dispatched, in arrival order.
    pub(crate) fn plugin_events(&self) -> Vec<(PluginId, UiEvent)> {
        self.plugin_events.lock().unwrap().clone()
    }

    /// Configures what `read_native_clipboard` returns in tests.
    pub(crate) fn set_native_clipboard(&self, clipboard: NativeClipboard) {
        *self.native_clipboard.lock().unwrap() = clipboard;
    }

    /// Configures what `fetch_url_html` returns in tests.
    pub(crate) fn set_fetched_html(&self, html: Option<&str>) {
        *self.fetched_html.lock().unwrap() = html.map(str::to_owned);
    }

    /// Stops the instant no-op watcher from spinning `run_until_parked` loops
    /// in tests that open a vault.
    /// Texts kept in file recovery for `path`, oldest first.
    pub(crate) fn recovery_texts(&self, path: &str) -> Vec<String> {
        self.recovery
            .lock()
            .unwrap()
            .iter()
            .filter(|(note, _)| note == path)
            .map(|(_, text)| text.clone())
            .collect()
    }

    pub(crate) fn disable_watcher(&self) {
        self.watcher_disabled.store(true, Ordering::Relaxed);
    }

    pub(crate) fn note(&self, path: &str) -> Option<String> {
        self.notes.lock().unwrap().get(path).cloned()
    }

    pub(super) fn has_note(&self, path: &str) -> bool {
        self.notes.lock().unwrap().contains_key(path)
    }

    pub(crate) fn attachment(&self, path: &str) -> Option<Vec<u8>> {
        self.attachments.lock().unwrap().get(path).cloned()
    }

    pub(crate) fn attachment_paths(&self) -> Vec<String> {
        self.attachments.lock().unwrap().keys().cloned().collect()
    }

    pub(crate) fn set_audio_recording_data(&self, data: &[u8]) {
        *self.audio_recording_data.lock().unwrap() = data.to_vec();
    }

    pub(crate) fn created_folders(&self) -> Vec<String> {
        self.created_folders.lock().unwrap().clone()
    }

    pub(crate) fn renamed_folders(&self) -> Vec<(String, String)> {
        self.renamed_folders.lock().unwrap().clone()
    }

    pub(crate) fn opened_default(&self) -> Vec<String> {
        self.opened_default.lock().unwrap().clone()
    }

    pub(crate) fn shown_explorer(&self) -> Vec<String> {
        self.shown_explorer.lock().unwrap().clone()
    }

    pub(crate) fn seed_existing_folder(&self, path: &str) {
        self.existing_folders.lock().unwrap().push(path.to_owned());
    }

    pub(crate) fn seed_attachment(&self, path: &str, bytes: &[u8]) {
        self.attachments
            .lock()
            .unwrap()
            .insert(path.to_owned(), bytes.to_vec());
    }

    pub(crate) fn seed_update_check(&self, result: Result<AppUpdateInfo, String>) {
        *self.update_check.lock().unwrap() = Some(result);
    }

    pub(crate) fn seed_update_install(&self, result: Result<AppUpdateInstalled, String>) {
        *self.update_install.lock().unwrap() = Some(result);
    }

    pub(crate) fn seed_update_notes(&self, version: &str, notes: &str) {
        *self.update_notes.lock().unwrap() = Some(UpdateNotes {
            version: version.to_owned(),
            notes: notes.to_owned(),
        });
    }

    pub(crate) fn seed_restart_error(&self, message: &str) {
        *self.restart_error.lock().unwrap() = Some(message.to_owned());
    }

    pub(crate) fn restart_count(&self) -> usize {
        *self.restarts.lock().unwrap()
    }

    pub(crate) fn seed_download(&self, url: &str, bytes: &[u8], content_type: Option<&str>) {
        self.downloads.lock().unwrap().insert(
            url.to_owned(),
            Ok(DownloadedFile {
                bytes: bytes.to_vec(),
                content_type: content_type.map(ToOwned::to_owned),
            }),
        );
    }

    pub(crate) fn seed_download_error(&self, url: &str, message: &str) {
        self.downloads
            .lock()
            .unwrap()
            .insert(url.to_owned(), Err(message.to_owned()));
    }

    pub(crate) fn seed_vault_theme(&self, id: &str, name: &str, css: &str) {
        self.vault_themes
            .lock()
            .unwrap()
            .insert(id.to_owned(), (name.to_owned(), css.to_owned()));
    }

    pub(crate) fn seed_css_snippet(&self, name: &str, css: &str) {
        self.css_snippets
            .lock()
            .unwrap()
            .insert(name.to_owned(), css.to_owned());
    }

    pub(crate) fn set_plugin_keymap(&self, id: &str, bindings: Vec<PluginKeyBinding>) {
        self.plugin_keymaps
            .lock()
            .unwrap()
            .insert(id.to_owned(), bindings);
    }

    pub(crate) fn set_plugin_snippets(&self, id: &str, snippets: Vec<PluginSnippet>) {
        self.plugin_snippets
            .lock()
            .unwrap()
            .insert(id.to_owned(), snippets);
    }

    pub(crate) fn set_markdown_transform(&self, output: Option<&str>) {
        *self.markdown_transform.lock().unwrap() = output.map(str::to_owned);
    }

    /// Configures what `render_code_blocks` returns in tests.
    pub(crate) fn set_code_block_transform(&self, output: Option<&str>) {
        *self.code_block_transform.lock().unwrap() = output.map(str::to_owned);
    }

    /// Configures the Git status reported for the vault in tests.
    pub(crate) fn seed_git_status(&self, status: Option<GitStatus>) {
        *self.git_status.lock().unwrap() = Some(Ok(status));
    }

    /// Configures what `git_init` returns in tests.
    pub(crate) fn seed_git_init(&self, result: Result<(), &str>) {
        *self.git_init.lock().unwrap() = Some(result.map_err(str::to_owned));
    }

    /// Configures what `git_commit` returns in tests.
    pub(crate) fn seed_git_commit(&self, commit: GitCommit) {
        *self.git_commit.lock().unwrap() = Some(Ok(commit));
    }

    /// Configures `git_commit` to fail in tests.
    pub(crate) fn seed_git_commit_error(&self, message: &str) {
        *self.git_commit.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Configures the history of `path` in tests.
    pub(crate) fn seed_git_history(&self, path: &str, commits: Vec<GitCommit>) {
        self.git_history
            .lock()
            .unwrap()
            .insert(path.to_owned(), commits);
    }

    /// Configures the diff of `path` against `revision` in tests.
    pub(crate) fn seed_git_diff(&self, path: &str, revision: Option<&str>, diff: FileDiff) {
        self.git_diffs
            .lock()
            .unwrap()
            .insert((path.to_owned(), revision.map(str::to_owned)), diff);
    }

    /// Configures `git_file_at_revision` for `path` and `revision` in tests.
    pub(crate) fn seed_git_version(&self, path: &str, revision: &str, content: Option<&str>) {
        self.git_versions.lock().unwrap().insert(
            (path.to_owned(), revision.to_owned()),
            content.map(str::to_owned),
        );
    }

    /// Returns the Git init calls made by the view.
    pub(crate) fn git_init_calls(&self) -> usize {
        *self.git_init_calls.lock().unwrap()
    }

    /// Returns the commit messages sent to `git_commit`.
    pub(crate) fn git_commit_messages(&self) -> Vec<String> {
        self.git_commit_messages.lock().unwrap().clone()
    }

    /// Returns the `(path, revision)` pairs requested from `git_file_at_revision`.
    pub(crate) fn git_version_requests(&self) -> Vec<(String, String)> {
        self.git_version_requests.lock().unwrap().clone()
    }

    /// Configures the files `list_encrypted_notes` returns in tests.
    pub(crate) fn seed_encrypted_notes(&self, files: &[&str]) {
        *self.encrypted_notes.lock().unwrap() =
            Some(Ok(files.iter().map(|file| (*file).to_owned()).collect()));
    }

    /// Configures `list_encrypted_notes` to fail in tests.
    pub(crate) fn seed_encrypted_notes_error(&self, message: &str) {
        *self.encrypted_notes.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Configures what `encrypt_note` returns in tests.
    pub(crate) fn seed_encrypt_note(&self, locked: &str) {
        *self.encrypt_note_result.lock().unwrap() = Some(Ok(locked.to_owned()));
    }

    /// Configures `encrypt_note` to fail in tests.
    pub(crate) fn seed_encrypt_note_error(&self, message: &str) {
        *self.encrypt_note_result.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Configures what `encrypt_folder` returns in tests.
    pub(crate) fn seed_encrypt_folder(&self, locked: &[&str]) {
        *self.encrypt_folder_result.lock().unwrap() =
            Some(Ok(locked.iter().map(|path| (*path).to_owned()).collect()));
    }

    /// Configures `encrypt_folder` to fail in tests.
    pub(crate) fn seed_encrypt_folder_error(&self, message: &str) {
        *self.encrypt_folder_result.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Configures what `decrypt_note` returns in tests.
    pub(crate) fn seed_decrypt_note(&self, restored: &str) {
        *self.decrypt_note_result.lock().unwrap() = Some(Ok(restored.to_owned()));
    }

    /// Configures `decrypt_note` to fail in tests.
    pub(crate) fn seed_decrypt_note_error(&self, message: &str) {
        *self.decrypt_note_result.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Configures what `decrypt_folder` returns in tests.
    pub(crate) fn seed_decrypt_folder(&self, restored: &[&str]) {
        *self.decrypt_folder_result.lock().unwrap() =
            Some(Ok(restored.iter().map(|path| (*path).to_owned()).collect()));
    }

    /// Configures `decrypt_folder` to fail in tests.
    pub(crate) fn seed_decrypt_folder_error(&self, message: &str) {
        *self.decrypt_folder_result.lock().unwrap() = Some(Err(message.to_owned()));
    }

    /// Returns the paths passed to `encrypt_note`.
    pub(crate) fn encrypt_note_calls(&self) -> Vec<String> {
        self.encrypt_note_calls.lock().unwrap().clone()
    }

    /// Returns the folders passed to `encrypt_folder`.
    pub(crate) fn encrypt_folder_calls(&self) -> Vec<String> {
        self.encrypt_folder_calls.lock().unwrap().clone()
    }

    /// Returns the paths passed to `decrypt_note`.
    pub(crate) fn decrypt_note_calls(&self) -> Vec<String> {
        self.decrypt_note_calls.lock().unwrap().clone()
    }

    /// Returns the folders passed to `decrypt_folder`.
    pub(crate) fn decrypt_folder_calls(&self) -> Vec<String> {
        self.decrypt_folder_calls.lock().unwrap().clone()
    }

    /// Returns how many times `list_encrypted_notes` was called.
    pub(crate) fn encrypted_list_calls(&self) -> usize {
        *self.encrypted_list_calls.lock().unwrap()
    }
}

#[derive(Debug)]
struct NoopFeed {
    reseeded: Arc<Mutex<Vec<NotePath>>>,
}

impl ChangeFeed for NoopFeed {
    fn drain(&self) -> Result<VaultChangeBatch, String> {
        Ok(VaultChangeBatch::default())
    }

    fn wait_changed(&self, _timeout: Duration) -> Result<VaultChangeBatch, String> {
        Ok(VaultChangeBatch::default())
    }

    fn reseed_known_notes(&self, notes: &[NotePath]) {
        *self.reseeded.lock().unwrap() = notes.to_vec();
    }
}

impl UiBackend for MemoryBackend {
    fn spellcheck_dictionaries(&self, _vault_root: Option<&Path>) -> Vec<DictionaryInfo> {
        self.spellcheck_dictionaries.lock().unwrap().clone()
    }

    fn read_spellcheck_dictionary(
        &self,
        _vault_root: Option<&Path>,
        id: &str,
    ) -> Result<Option<DictionaryFiles>, BackendError> {
        Ok(self.spellcheck_files.lock().unwrap().get(id).cloned())
    }

    fn read_native_clipboard(&self) -> NativeClipboard {
        self.native_clipboard.lock().unwrap().clone()
    }

    fn download(&self, url: &str) -> Result<DownloadedFile, BackendError> {
        let download = self.downloads.lock().unwrap().get(url).cloned();
        match download {
            Some(Ok(file)) => Ok(file),
            Some(Err(message)) => Err(BackendError::Download { message }),
            None => Err(BackendError::Download {
                message: format!("no seeded download for {url}"),
            }),
        }
    }

    fn check_app_update(&self) -> Result<AppUpdateInfo, BackendError> {
        let result = self.update_check.lock().unwrap().clone();
        match result {
            Some(Ok(info)) => Ok(info),
            Some(Err(message)) => Err(BackendError::Update { message }),
            None => Err(BackendError::Unsupported {
                feature: "application updates",
            }),
        }
    }

    fn install_app_update(&self) -> Result<AppUpdateInstalled, BackendError> {
        let result = self.update_install.lock().unwrap().clone();
        match result {
            Some(Ok(installed)) => Ok(installed),
            Some(Err(message)) => Err(BackendError::Update { message }),
            None => Err(BackendError::Unsupported {
                feature: "application updates",
            }),
        }
    }

    fn restart_app(&self) -> Result<(), BackendError> {
        let error = self.restart_error.lock().unwrap().clone();
        if let Some(message) = error {
            return Err(BackendError::Update { message });
        }
        *self.restarts.lock().unwrap() += 1;
        Ok(())
    }

    fn store_update_notes(&self, version: &str, notes: &str) -> Result<(), BackendError> {
        *self.update_notes.lock().unwrap() = Some(UpdateNotes {
            version: version.to_owned(),
            notes: notes.to_owned(),
        });
        Ok(())
    }

    fn pending_update_notes(&self) -> Option<UpdateNotes> {
        self.update_notes.lock().unwrap().clone()
    }

    fn clear_update_notes(&self) {
        *self.update_notes.lock().unwrap() = None;
    }

    fn load_window_state(&self, _root: &Path) -> VaultWindowState {
        self.window_state.lock().unwrap().clone()
    }

    fn save_window_state(
        &self,
        _root: &Path,
        state: &VaultWindowState,
    ) -> Result<(), BackendError> {
        *self.window_state.lock().unwrap() = state.clone();
        Ok(())
    }

    fn save_workspace_layout(
        &self,
        _root: &Path,
        layout: &serde_json::Value,
        active_note: Option<&str>,
    ) -> Result<Option<serde_json::Value>, BackendError> {
        self.workspace_layouts
            .lock()
            .unwrap()
            .push((layout.clone(), active_note.map(str::to_owned)));
        Ok(Some(painit_core::settings::update_obsidian_workspace(
            None,
            layout,
            active_note,
        )))
    }

    fn load_vault_settings(&self, _root: &Path) -> VaultSettings {
        self.settings.lock().unwrap().clone()
    }

    fn save_vault_settings(
        &self,
        _root: &Path,
        _previous: &VaultSettings,
        settings: &VaultSettings,
    ) -> Result<VaultSettings, BackendError> {
        *self.settings.lock().unwrap() = settings.clone();
        Ok(settings.clone())
    }

    fn load_keychain(&self, _root: &Path) -> Result<painit_core::Keychain, BackendError> {
        Ok(self.keychain.lock().unwrap().clone())
    }

    fn save_keychain(
        &self,
        _root: &Path,
        keychain: &painit_core::Keychain,
    ) -> Result<(), BackendError> {
        *self.keychain.lock().unwrap() = keychain.clone();
        Ok(())
    }

    fn vault_entry_exists(&self, _root: &Path, path: &str) -> bool {
        if self
            .existing_folders
            .lock()
            .unwrap()
            .iter()
            .any(|folder| folder == path)
            || self
                .created_folders
                .lock()
                .unwrap()
                .iter()
                .any(|folder| folder == path)
        {
            return true;
        }
        let prefix = format!("{path}/");
        self.notes
            .lock()
            .unwrap()
            .keys()
            .any(|note| note.starts_with(&prefix))
            || self
                .attachments
                .lock()
                .unwrap()
                .keys()
                .any(|attachment| attachment.starts_with(&prefix))
    }

    fn create_folder(&self, _root: &Path, path: &str) -> Result<(), BackendError> {
        self.created_folders.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    fn rename_folder(&self, _root: &Path, from: &str, to: &str) -> Result<(), BackendError> {
        let mut notes = self.notes.lock().unwrap();
        *notes = std::mem::take(&mut *notes)
            .into_iter()
            .map(
                |(path, body)| match path.strip_prefix(&format!("{from}/")) {
                    Some(rest) => (format!("{to}/{rest}"), body),
                    None => (path, body),
                },
            )
            .collect();
        drop(notes);
        self.renamed_folders
            .lock()
            .unwrap()
            .push((from.to_owned(), to.to_owned()));
        Ok(())
    }

    fn open_in_default_app(&self, _root: &Path, path: &str) -> Result<(), BackendError> {
        self.opened_default.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    fn show_in_system_explorer(&self, _root: &Path, path: &str) -> Result<(), BackendError> {
        self.shown_explorer.lock().unwrap().push(path.to_owned());
        Ok(())
    }

    fn create_vault(&self, _root: &Path) -> Result<(), BackendError> {
        Ok(())
    }

    fn scan_vault(&self, _root: &Path) -> Result<Vec<NotePath>, BackendError> {
        Ok(self
            .notes
            .lock()
            .unwrap()
            .keys()
            .filter_map(|path| NotePath::parse(path).ok())
            .collect())
    }

    fn scan_vault_entries(&self, _root: &Path) -> Result<VaultScan, BackendError> {
        Ok(VaultScan {
            notes: self.scan_vault(Path::new("/mock-vault"))?,
            attachments: self.attachments.lock().unwrap().keys().cloned().collect(),
        })
    }

    fn scan_vault_fingerprints(&self, _root: &Path) -> Result<VaultFingerprintScan, BackendError> {
        let notes = self
            .scan_vault(Path::new("/mock-vault"))?
            .into_iter()
            .map(|path| ScannedNote {
                path,
                fingerprint: None,
            })
            .collect();
        Ok(VaultFingerprintScan {
            notes,
            attachments: self.attachments.lock().unwrap().keys().cloned().collect(),
            unread: Vec::new(),
        })
    }

    fn read_note(&self, _root: &Path, path: &NotePath) -> Result<NoteContent, BackendError> {
        self.notes
            .lock()
            .unwrap()
            .get(path.as_str())
            .map(|body| NoteContent::new(body.clone()))
            .ok_or_else(|| BackendError::NotFound {
                path: path.to_path_buf(),
            })
    }

    fn read_attachment_text(
        &self,
        _root: &Path,
        path: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(self
            .attachments
            .lock()
            .unwrap()
            .get(path)
            .and_then(|bytes| String::from_utf8(bytes.clone()).ok()))
    }

    fn write_note(
        &self,
        _root: &Path,
        path: &NotePath,
        content: &NoteContent,
    ) -> Result<ContentDigest, BackendError> {
        if self.failing_writes.lock().unwrap().contains(path.as_str()) {
            return Err(BackendError::InvalidRequest {
                message: "the disk refused the write".to_owned(),
            });
        }
        self.notes
            .lock()
            .unwrap()
            .insert(path.as_str().to_owned(), content.as_str().to_owned());
        Ok(content.digest())
    }

    fn write_attachment(&self, _root: &Path, path: &str, bytes: &[u8]) -> Result<(), BackendError> {
        let failures = self.failing_attachments.load(Ordering::Relaxed);
        if let Some(left) = failures.checked_sub(1) {
            self.failing_attachments.store(left, Ordering::Relaxed);
            return Err(BackendError::InvalidRequest {
                message: "the disk refused the write".to_owned(),
            });
        }
        self.attachments
            .lock()
            .unwrap()
            .insert(path.to_owned(), bytes.to_vec());
        Ok(())
    }

    fn save_recovery_snapshot(
        &self,
        _root: &Path,
        path: &str,
        content: &str,
        _keep_days: u32,
    ) -> Result<(), BackendError> {
        self.recovery
            .lock()
            .unwrap()
            .push((path.to_owned(), content.to_owned()));
        self.recovery_latest
            .lock()
            .unwrap()
            .insert(path.to_owned(), super::unix_millis());
        Ok(())
    }

    fn list_recovery_snapshots(
        &self,
        _root: &Path,
        path: &str,
    ) -> Result<Vec<RecoverySnapshot>, BackendError> {
        let entries = self.recovery.lock().unwrap();
        Ok(entries
            .iter()
            .filter(|(entry_path, _)| entry_path == path)
            .rev()
            .enumerate()
            .map(|(index, (entry_path, content))| RecoverySnapshot {
                id: index.to_string(),
                path: entry_path.clone(),
                created_ms: u64::try_from(index).unwrap_or(0).saturating_add(1),
                size: content.len(),
            })
            .collect())
    }

    fn latest_recovery_snapshot_ms(
        &self,
        _root: &Path,
        path: &str,
    ) -> Result<Option<u64>, BackendError> {
        Ok(self.recovery_latest.lock().unwrap().get(path).copied())
    }

    fn read_recovery_snapshot(
        &self,
        _root: &Path,
        path: &str,
        id: &str,
    ) -> Result<String, BackendError> {
        let index = id.parse::<usize>().ok();
        let entries = self.recovery.lock().unwrap();
        entries
            .iter()
            .enumerate()
            .filter(|(_, (entry_path, _))| entry_path == path)
            .map(|(position, _)| position)
            .rev()
            .nth(index.unwrap_or(usize::MAX))
            .and_then(|position| entries.get(position))
            .map(|(_, content)| content.clone())
            .ok_or_else(|| BackendError::InvalidRequest {
                message: format!("no recovery snapshot {id} for {path}"),
            })
    }

    fn delete_recovery_snapshot(
        &self,
        _root: &Path,
        path: &str,
        id: &str,
    ) -> Result<(), BackendError> {
        let Ok(index) = id.parse::<usize>() else {
            return Ok(());
        };
        let mut entries = self.recovery.lock().unwrap();
        if let Some(position) = entries
            .iter()
            .enumerate()
            .filter(|(_, (entry_path, _))| entry_path == path)
            .map(|(position, _)| position)
            .rev()
            .nth(index)
        {
            entries.remove(position);
        }
        drop(entries);
        Ok(())
    }

    fn clear_recovery_history(&self, _root: &Path) -> Result<(), BackendError> {
        self.recovery.lock().unwrap().clear();
        self.recovery_latest.lock().unwrap().clear();
        Ok(())
    }

    fn play_audio(&self, path: &Path) -> Result<(), BackendError> {
        *self.audio_playing.lock().unwrap() =
            Some((path.to_string_lossy().into_owned(), Duration::ZERO, None));
        Ok(())
    }

    fn stop_audio(&self) -> Result<(), BackendError> {
        *self.audio_playing.lock().unwrap() = None;
        Ok(())
    }

    fn audio_playback(&self) -> Result<Option<AudioPlaybackStatus>, BackendError> {
        Ok(self
            .audio_playing
            .lock()
            .unwrap()
            .clone()
            .map(|(path, elapsed, duration)| AudioPlaybackStatus {
                path: PathBuf::from(path),
                elapsed,
                duration,
            }))
    }

    fn start_audio_recording(&self, _owner: &RecordingOwner) -> Result<(), BackendError> {
        self.audio_recording.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn stop_audio_recording(&self) -> Result<AudioRecording, BackendError> {
        if !self.audio_recording.swap(false, Ordering::Relaxed) {
            return Err(BackendError::InvalidRequest {
                message: "no recording is in progress".to_owned(),
            });
        }
        Ok(AudioRecording {
            path: PathBuf::from("/data/recording.wav"),
            bytes: self.audio_recording_data.lock().unwrap().clone(),
        })
    }

    fn lost_audio_recordings(&self) -> Vec<(RecordingOwner, AudioRecording)> {
        std::mem::take(&mut self.lost_recordings.lock().unwrap())
    }

    fn forget_audio_recording(&self, path: &Path) {
        self.forgotten_recordings
            .lock()
            .unwrap()
            .push(path.to_path_buf());
    }

    fn audio_recording(&self) -> bool {
        self.audio_recording.load(Ordering::Relaxed)
    }

    /// Views read their files from disk, so their tests use a real folder.
    /// Attachments seeded in memory are updated there instead.
    fn replace_file(&self, root: &Path, path: &str, bytes: &[u8]) -> Result<(), BackendError> {
        let mut attachments = self.attachments.lock().unwrap();
        if let Some(stored) = attachments.get_mut(path) {
            *stored = bytes.to_vec();
            return Ok(());
        }
        drop(attachments);
        let target = root.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).map_err(|error| BackendError::Io {
            context: "write file",
            message: error.to_string(),
        })
    }

    fn copy_attachment(&self, root: &Path, source: &Path, path: &str) -> Result<(), BackendError> {
        let bytes = std::fs::read(source).map_err(|error| BackendError::Io {
            context: "read attachment",
            message: error.to_string(),
        })?;
        self.write_attachment(root, path, &bytes)
    }

    fn rename_note(
        &self,
        _root: &Path,
        from: &NotePath,
        to: &NotePath,
    ) -> Result<(), BackendError> {
        let body = self
            .notes
            .lock()
            .unwrap()
            .remove(from.as_str())
            .ok_or_else(|| BackendError::NotFound {
                path: from.to_path_buf(),
            })?;
        self.notes
            .lock()
            .unwrap()
            .insert(to.as_str().to_owned(), body);
        Ok(())
    }

    fn remove_note(&self, _root: &Path, path: &NotePath) -> Result<(), BackendError> {
        self.notes
            .lock()
            .unwrap()
            .remove(path.as_str())
            .map(|_| ())
            .ok_or_else(|| BackendError::NotFound {
                path: path.to_path_buf(),
            })
    }

    fn note_metadata(
        &self,
        _root: &Path,
        path: &NotePath,
    ) -> Result<Option<NoteFileMetadata>, BackendError> {
        Ok(self.notes.lock().unwrap().get(path.as_str()).map(|body| {
            let content = NoteContent::new(body.clone());
            NoteFileMetadata {
                digest: content.digest(),
                len: u64::try_from(body.len()).unwrap_or(0),
                modified: None,
            }
        }))
    }

    fn watch_vault(&self, _root: &Path) -> Result<Arc<dyn ChangeFeed>, BackendError> {
        let written = self.note_on_watch.lock().unwrap().take();
        if let Some(path) = written {
            self.set_note(&path, "");
        }
        if self.watcher_disabled.load(Ordering::Relaxed) {
            return Err(BackendError::Unsupported {
                feature: "vault watcher",
            });
        }
        Ok(Arc::new(NoopFeed {
            reseeded: Arc::clone(&self.reseeded),
        }))
    }

    fn plugin_roots(&self, _vault_root: Option<&Path>) -> Vec<PathBuf> {
        Vec::new()
    }

    fn discover_plugins(&self, _vault_root: Option<&Path>, _roots: &[PathBuf]) -> PluginCatalog {
        self.plugin_catalog.lock().unwrap().clone()
    }

    fn set_plugin_enabled(
        &self,
        _vault_root: Option<&Path>,
        _id: &PluginId,
        _toggle: PluginToggle,
    ) -> Result<(), BackendError> {
        Ok(())
    }

    fn install_plugin(
        &self,
        _vault_root: Option<&Path>,
        _source: &str,
        _expected: Option<&PluginId>,
    ) -> Result<PluginInstall, BackendError> {
        self.plugin_install
            .lock()
            .unwrap()
            .clone()
            .ok_or(BackendError::Unsupported {
                feature: "plugin installation",
            })
    }

    fn run_plugin_command(&self, _id: &PluginId, _command: &CommandId) -> Result<(), BackendError> {
        Ok(())
    }

    fn take_plugin_notices(&self, _id: &PluginId) -> Vec<String> {
        std::mem::take(&mut self.plugin_notices.lock().unwrap())
    }

    fn check_plugin_command(
        &self,
        id: &PluginId,
        command: &CommandId,
        active_path: Option<&str>,
    ) -> Result<bool, BackendError> {
        self.plugin_command_check_calls.lock().unwrap().push((
            id.clone(),
            command.clone(),
            active_path.map(str::to_owned),
        ));
        Ok(self
            .plugin_command_checks
            .lock()
            .unwrap()
            .get(command.as_str())
            .copied()
            .unwrap_or(true))
    }

    fn render_plugin_panel(&self, _id: &PluginId) -> Result<UiPanel, BackendError> {
        Err(BackendError::Unsupported { feature: "plugins" })
    }

    fn dispatch_plugin_event(&self, id: &PluginId, event: &UiEvent) -> Result<(), BackendError> {
        self.plugin_events
            .lock()
            .unwrap()
            .push((id.clone(), event.clone()));
        Ok(())
    }

    fn theme_for(&self, _id: &PluginId) -> Result<ThemeDefinition, BackendError> {
        Err(BackendError::Unsupported { feature: "themes" })
    }

    fn plugin_css_sheets(&self) -> Vec<String> {
        self.plugin_css.lock().unwrap().clone()
    }

    fn keymap_for(&self, id: &PluginId) -> Result<Vec<PluginKeyBinding>, BackendError> {
        Ok(self
            .plugin_keymaps
            .lock()
            .unwrap()
            .get(id.as_str())
            .cloned()
            .unwrap_or_default())
    }

    fn snippets_for(&self, id: &PluginId) -> Result<Vec<PluginSnippet>, BackendError> {
        Ok(self
            .plugin_snippets
            .lock()
            .unwrap()
            .get(id.as_str())
            .cloned()
            .unwrap_or_default())
    }

    fn transform_markdown(&self, source: &str) -> Result<String, BackendError> {
        *self.markdown_transform_calls.lock().unwrap() += 1;
        Ok(self
            .markdown_transform
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| source.to_owned()))
    }

    fn render_code_blocks(
        &self,
        source: &str,
        _source_path: Option<&str>,
    ) -> Result<String, BackendError> {
        *self.code_block_transform_calls.lock().unwrap() += 1;
        Ok(self
            .code_block_transform
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| source.to_owned()))
    }

    fn fetch_url_html(&self, url: &str) -> Result<String, BackendError> {
        self.fetched_html
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| BackendError::Download {
                message: format!("no fixture page for {url}"),
            })
    }

    fn list_vault_themes(&self, _root: &Path) -> Result<Vec<VaultTheme>, BackendError> {
        Ok(self
            .vault_themes
            .lock()
            .unwrap()
            .iter()
            .map(|(id, (name, _))| VaultTheme {
                id: id.clone(),
                name: name.clone(),
                author: None,
                version: None,
            })
            .collect())
    }

    fn list_css_snippets(&self, _root: &Path) -> Result<Vec<String>, BackendError> {
        Ok(self.css_snippets.lock().unwrap().keys().cloned().collect())
    }

    fn read_vault_theme_css(&self, _root: &Path, id: &str) -> Result<Option<String>, BackendError> {
        Ok(self
            .vault_themes
            .lock()
            .unwrap()
            .get(id)
            .map(|(_, css)| css.clone()))
    }

    fn read_css_snippet(&self, _root: &Path, name: &str) -> Result<Option<String>, BackendError> {
        Ok(self.css_snippets.lock().unwrap().get(name).cloned())
    }

    fn git_status(&self, _root: &Path) -> Result<Option<GitStatus>, BackendError> {
        let result = self.git_status.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Git { message }),
            None => Ok(None),
        }
    }

    fn git_init(&self, _root: &Path) -> Result<(), BackendError> {
        *self.git_init_calls.lock().unwrap() += 1;
        let result = self.git_init.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Git { message }),
            None => Err(BackendError::Unsupported { feature: "Git" }),
        }
    }

    fn git_commit(&self, _root: &Path, message: &str) -> Result<GitCommit, BackendError> {
        self.git_commit_messages
            .lock()
            .unwrap()
            .push(message.to_owned());
        let result = self.git_commit.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Git { message }),
            None => Err(BackendError::Unsupported {
                feature: "Git commits",
            }),
        }
    }

    fn git_file_history(&self, _root: &Path, path: &str) -> Result<Vec<GitCommit>, BackendError> {
        Ok(self
            .git_history
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .unwrap_or_default())
    }

    fn git_file_diff(
        &self,
        _root: &Path,
        path: &str,
        revision: Option<&str>,
    ) -> Result<FileDiff, BackendError> {
        Ok(self
            .git_diffs
            .lock()
            .unwrap()
            .get(&(path.to_owned(), revision.map(str::to_owned)))
            .cloned()
            .unwrap_or_else(|| FileDiff {
                path: path.to_owned(),
                ..FileDiff::default()
            }))
    }

    fn git_file_at_revision(
        &self,
        _root: &Path,
        path: &str,
        revision: &str,
    ) -> Result<Option<String>, BackendError> {
        self.git_version_requests
            .lock()
            .unwrap()
            .push((path.to_owned(), revision.to_owned()));
        Ok(self
            .git_versions
            .lock()
            .unwrap()
            .get(&(path.to_owned(), revision.to_owned()))
            .cloned()
            .flatten())
    }

    fn list_encrypted_notes(&self, _root: &Path) -> Result<Vec<String>, BackendError> {
        *self.encrypted_list_calls.lock().unwrap() += 1;
        let result = self.encrypted_notes.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Encryption { message }),
            None => Ok(vec!["secret.md.age".to_owned()]),
        }
    }

    fn encrypt_note(&self, _root: &Path, path: &str) -> Result<String, BackendError> {
        self.encrypt_note_calls
            .lock()
            .unwrap()
            .push(path.to_owned());
        let result = self.encrypt_note_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Encryption { message }),
            None => Ok(format!("{path}.age")),
        }
    }

    fn decrypt_note(&self, _root: &Path, path: &str) -> Result<String, BackendError> {
        self.decrypt_note_calls
            .lock()
            .unwrap()
            .push(path.to_owned());
        let result = self.decrypt_note_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Encryption { message }),
            None => Ok(path.strip_suffix(".age").unwrap_or(path).to_owned()),
        }
    }

    fn encrypt_folder(&self, _root: &Path, folder: &str) -> Result<Vec<String>, BackendError> {
        self.encrypt_folder_calls
            .lock()
            .unwrap()
            .push(folder.to_owned());
        let result = self.encrypt_folder_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Encryption { message }),
            None => Ok(Vec::new()),
        }
    }

    fn decrypt_folder(&self, _root: &Path, folder: &str) -> Result<Vec<String>, BackendError> {
        self.decrypt_folder_calls
            .lock()
            .unwrap()
            .push(folder.to_owned());
        let result = self.decrypt_folder_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Encryption { message }),
            None => Ok(vec!["secret.md".to_owned()]),
        }
    }

    fn backup_vault(
        &self,
        root: &Path,
        archive: &Path,
    ) -> Result<painit_core::BackupSummary, BackendError> {
        self.backup_calls
            .lock()
            .unwrap()
            .push((root.display().to_string(), archive.display().to_string()));
        let result = self.backup_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Archive { message }),
            None => Ok(painit_core::BackupSummary {
                files: 2,
                bytes: 20,
                archive_bytes: 12,
                skipped: 0,
            }),
        }
    }

    fn restore_backup(
        &self,
        archive: &Path,
        target: &Path,
    ) -> Result<painit_core::RestoreSummary, BackendError> {
        self.restore_calls
            .lock()
            .unwrap()
            .push((archive.display().to_string(), target.display().to_string()));
        let result = self.restore_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Archive { message }),
            None => Ok(painit_core::RestoreSummary {
                files: 2,
                bytes: 20,
            }),
        }
    }

    fn export_vault_html(
        &self,
        root: &Path,
        target: &Path,
    ) -> Result<painit_core::VaultExportSummary, BackendError> {
        self.export_calls
            .lock()
            .unwrap()
            .push((root.display().to_string(), target.display().to_string()));
        let result = self.export_result.lock().unwrap().clone();
        match result {
            Some(result) => result.map_err(|message| BackendError::Archive { message }),
            None => Ok(painit_core::VaultExportSummary {
                pages: 3,
                attachments: 1,
                bytes: 100,
                skipped: 0,
            }),
        }
    }
}

/// The files of a vault folder on disk.
pub(crate) fn files_in(root: &Path) -> crate::vault_files::VaultFiles {
    crate::vault_files::VaultFiles::new(root.to_path_buf(), Arc::new(MemoryBackend::default()))
}

/// Lists `path` as an attachment of the open vault.
pub(crate) fn add_attachment(session: &mut Session, path: &str) {
    let context = session.vault.as_mut().unwrap();
    assert!(context.index.insert_attachment(path));
}

/// Builds a session over `notes` with `settings`, indexing every note body.
pub(crate) fn session_with(
    notes: &[(&str, &str)],
    settings: VaultSettings,
) -> (Arc<MemoryBackend>, Session) {
    session_at(PathBuf::from("/mock-vault"), notes, settings)
}

/// Builds a session rooted at `root` over `notes` with `settings`.
pub(crate) fn session_at(
    root: PathBuf,
    notes: &[(&str, &str)],
    settings: VaultSettings,
) -> (Arc<MemoryBackend>, Session) {
    let backend = Arc::new(MemoryBackend::default());
    backend.set_settings(settings.clone());
    let mut index = VaultIndex::new();
    for (raw_path, body) in notes {
        backend.set_note(raw_path, body);
        let path = NotePath::parse(raw_path).unwrap();
        let content = NoteContent::new(*body);
        let document = Document::parse(content.as_str(), path.title());
        let note = Note::new(path.clone(), content);
        index.upsert_note(&note, &document).unwrap();
    }
    let vault = Vault::new(VaultId::new("vault:test").unwrap(), root).unwrap();
    let mut session = Session::new(Arc::clone(&backend) as Arc<dyn UiBackend>);
    session
        .apply_snapshot(VaultSnapshot {
            vault,
            index,
            plugins: PluginCatalog::default(),
            obsidian_plugins: Vec::new(),
            settings,
            keychain: painit_core::Keychain::default(),
            keychain_error: None,
            diagnostics: Vec::new(),
            cache_meta: BTreeMap::new(),
            cache_stats: CacheLoadStats::default(),
        })
        .unwrap();
    (backend, session)
}
