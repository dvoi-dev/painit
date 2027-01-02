use painit_core::settings::{
    BacklinkConfig, CalloutConfig, CommandPaletteConfig, ExcludeRules, SwitcherConfig,
    WorkspaceConfig,
};

use super::{
    AppearanceConfig, CORE_PLUGINS, CommandRegistry, CorePlugins, Session, SessionError,
    VaultSettings,
};

impl Session {
    /// Returns the loaded per-vault configuration.
    #[must_use]
    pub fn vault_settings(&self) -> Option<&VaultSettings> {
        self.vault.as_ref().map(|context| &context.settings)
    }

    /// The Excluded files rules of the open vault.
    #[must_use]
    pub fn excluded_files(&self) -> &[String] {
        self.vault_settings()
            .map_or(&[], |settings| settings.app.ignore_filters())
    }

    /// Whether search, the graph, and unlinked mentions leave `path` out.
    #[must_use]
    pub fn is_excluded(&self, path: &str) -> bool {
        self.vault.is_some() && self.exclude_rules.matches(path)
    }

    /// Recompiles the Excluded files rules from the loaded settings.
    pub(super) fn refresh_exclude_rules(&mut self) {
        let filters = self
            .vault_settings()
            .map_or(&[][..], |settings| settings.app.ignore_filters());
        self.exclude_rules = ExcludeRules::new(filters);
    }

    /// Returns the command registry built from the active vault's
    /// `.painit/hotkeys.json` and `core-plugins.json`.
    #[must_use]
    pub const fn commands(&self) -> &CommandRegistry {
        &self.commands
    }

    /// Whether the core plugin `id` is enabled, using the fresh-vault default
    /// when `core-plugins.json` does not mention it.
    #[must_use]
    pub fn core_plugin_enabled(&self, id: &str) -> bool {
        let plugins = self
            .vault
            .as_ref()
            .and_then(|context| context.settings.core_plugins.as_ref());
        CORE_PLUGINS
            .iter()
            .find(|plugin| plugin.id == id)
            .is_some_and(|plugin| CorePlugins::is_enabled_or_default(plugins, plugin))
    }

    /// Rebuilds the command registry after the settings change.
    pub(super) fn rebuild_commands(&mut self) {
        let hotkeys = self
            .vault
            .as_ref()
            .map(|context| context.settings.hotkeys.clone())
            .unwrap_or_default();
        let mut commands = CommandRegistry::with_known_ids();
        self.apply_plugin_keymaps(&mut commands);
        commands.apply_overrides(&hotkeys);
        if let Some(plugins) = self
            .vault
            .as_ref()
            .and_then(|context| context.settings.core_plugins.as_ref())
        {
            commands.retain_enabled(|plugin_id| {
                CORE_PLUGINS
                    .iter()
                    .find(|plugin| plugin.id == plugin_id)
                    .is_some_and(|plugin| CorePlugins::is_enabled_or_default(Some(plugins), plugin))
            });
        }
        self.commands = commands;
    }

    /// Folds every enabled declarative keymap plugin's bindings into `commands`.
    fn apply_plugin_keymaps(&self, commands: &mut CommandRegistry) {
        let keymaps: Vec<Vec<crate::backend::PluginKeyBinding>> = self
            .plugins
            .plugins
            .iter()
            .filter(|plugin| {
                plugin.enabled
                    && plugin.tier == crate::backend::PluginTier::Declarative
                    && plugin.kind.as_deref() == Some("keymap")
            })
            .filter_map(|plugin| self.backend.keymap_for(&plugin.id).ok())
            .collect();
        for bindings in keymaps {
            commands.apply_plugin_bindings(super::keymap::plugin_bindings(&bindings));
        }
    }

    /// Replaces the in-memory per-vault configuration and writes it back.
    ///
    /// Only the documents whose value differs from the loaded configuration are
    /// written, and each of them merges into the file as it is on disk now, so
    /// unknown keys, unchanged values, and edits another tool made while the
    /// vault was open keep their bytes.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_vault_settings(&mut self, settings: VaultSettings) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let root = context.vault.root().to_path_buf();
        let previous = context.settings.clone();
        let saved = self
            .backend
            .save_vault_settings(&root, &previous, &settings)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.settings = saved;
        }
        self.refresh_exclude_rules();
        self.rebuild_commands();
        self.status = "Saved vault settings".to_owned();
        Ok(())
    }

    /// Updates the appearance document and writes it back.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_appearance(&mut self, appearance: AppearanceConfig) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.appearance = appearance;
        self.update_vault_settings(settings)?;
        self.refresh_theme();
        Ok(())
    }

    /// Updates the `app.json` document and writes it back.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_app(
        &mut self,
        app: painit_core::settings::AppConfig,
    ) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.app = app;
        self.update_vault_settings(settings)
    }

    /// Updates the persisted per-pane UI state without changing the status.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_workspace_state(
        &mut self,
        workspace: WorkspaceConfig,
    ) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.workspace = Some(workspace);
        self.save_settings_silently(settings)
    }

    /// Updates the Backlinks plugin options without changing the status.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_backlink_config(&mut self, backlink: BacklinkConfig) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.backlink = Some(backlink);
        self.save_settings_silently(settings)
    }

    /// Updates the Command palette plugin options without changing the status.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_command_palette_config(
        &mut self,
        command_palette: CommandPaletteConfig,
    ) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.command_palette = Some(command_palette);
        self.save_settings_silently(settings)
    }

    /// Updates the Quick switcher plugin options without changing the status.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_switcher_config(&mut self, switcher: SwitcherConfig) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.switcher = Some(switcher);
        self.save_settings_silently(settings)
    }

    /// Returns the Callout Studio configuration of the open vault, or defaults
    /// when none has been saved yet.
    #[must_use]
    pub fn callout_config(&self) -> CalloutConfig {
        self.vault_settings()
            .map(crate::backend::VaultSettings::callouts)
            .unwrap_or_default()
    }

    /// Returns the built Callout Studio registry for the open vault.
    #[must_use]
    pub fn callout_registry(&self) -> std::sync::Arc<painit_core::callouts::CalloutRegistry> {
        std::sync::Arc::new(self.callout_config().registry())
    }

    /// Updates the Callout Studio configuration and writes `callouts.json`.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_callout_config(&mut self, callouts: CalloutConfig) -> Result<(), SessionError> {
        let mut settings = self
            .vault_settings()
            .cloned()
            .ok_or(SessionError::NoVault)?;
        settings.callouts = Some(callouts);
        self.save_settings_silently(settings)
    }

    /// Returns the keychain of the open vault, or an empty keychain when no
    /// vault is open.
    #[must_use]
    pub fn keychain(&self) -> painit_core::Keychain {
        self.vault
            .as_ref()
            .map_or_else(painit_core::Keychain::default, |context| {
                context.keychain.clone()
            })
    }

    /// Why the keychain could not be loaded while the vault was opened.
    #[must_use]
    pub fn keychain_error(&self) -> Option<String> {
        self.vault
            .as_ref()
            .and_then(|context| context.keychain_error.clone())
    }

    /// Replaces the in-memory keychain and writes it to the application
    /// configuration directory.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::NoVault`] without an open vault and
    /// [`SessionError::Backend`] when the write fails.
    pub fn update_keychain(&mut self, keychain: painit_core::Keychain) -> Result<(), SessionError> {
        let root = self
            .vault
            .as_ref()
            .ok_or(SessionError::NoVault)?
            .vault
            .root()
            .to_path_buf();
        self.backend
            .save_keychain(&root, &keychain)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.keychain = keychain;
            context.keychain_error = None;
        }
        self.status = "Saved keychain".to_owned();
        Ok(())
    }

    /// Saves settings through the backend without replacing the status line.
    fn save_settings_silently(&mut self, settings: VaultSettings) -> Result<(), SessionError> {
        let context = self.vault.as_ref().ok_or(SessionError::NoVault)?;
        let root = context.vault.root().to_path_buf();
        let previous = context.settings.clone();
        let saved = self
            .backend
            .save_vault_settings(&root, &previous, &settings)
            .map_err(SessionError::Backend)?;
        if let Some(context) = self.vault.as_mut() {
            context.settings = saved;
        }
        self.refresh_exclude_rules();
        Ok(())
    }
}
