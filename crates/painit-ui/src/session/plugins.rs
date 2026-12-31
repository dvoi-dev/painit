use super::{
    Path, PluginCatalog, PluginId, PluginInstall, PluginToggle, Session, SessionError, UiEvent,
    UiPanel,
};

impl Session {
    /// Enables or disables a plugin and refreshes command registrations.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin cannot be toggled.
    pub fn set_plugin_enabled(
        &mut self,
        id: &PluginId,
        toggle: PluginToggle,
    ) -> Result<(), SessionError> {
        let roots = self.plugin_roots();
        let vault_root = self.vault_root().map(Path::to_path_buf);
        let catalog = self
            .backend
            .toggle_plugin_and_discover(vault_root.as_deref(), id, toggle, &roots)
            .map_err(SessionError::Backend)?;
        self.finish_plugin_toggle(id, toggle, catalog);
        Ok(())
    }

    /// Applies the refreshed catalog from an installed plugin and updates status.
    pub fn finish_plugin_install(&mut self, installed: &PluginInstall, catalog: PluginCatalog) {
        self.apply_plugin_catalog(catalog);
        self.rebuild_commands();
        self.status = if installed.updated {
            format!("Updated plugin {}", installed.id)
        } else {
            format!("Installed plugin {}", installed.id)
        };
    }

    /// Applies a catalog rediscovered after plugin files changed on disk.
    pub fn finish_plugin_reload(&mut self, catalog: PluginCatalog) {
        self.apply_plugin_catalog(catalog);
        self.rebuild_commands();
    }

    /// Runs a plugin command.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin traps or is missing.
    pub fn run_plugin_command(
        &mut self,
        id: &PluginId,
        command: &painit_core::CommandId,
    ) -> Result<(), SessionError> {
        self.backend
            .run_plugin_command(id, command)
            .map_err(SessionError::Backend)
    }

    /// Renders a plugin's declarative panel.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin cannot render.
    pub fn render_plugin_panel(&self, id: &PluginId) -> Result<UiPanel, SessionError> {
        self.backend
            .render_plugin_panel(id)
            .map_err(SessionError::Backend)
    }

    /// Routes a declarative UI event back to a plugin.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the plugin traps.
    pub fn dispatch_plugin_event(
        &mut self,
        id: &PluginId,
        event: &UiEvent,
    ) -> Result<(), SessionError> {
        self.backend
            .dispatch_plugin_event(id, event)
            .map_err(SessionError::Backend)
    }
}
