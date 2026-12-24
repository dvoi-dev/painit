use super::{Path, PluginId, PluginInstall, PluginToggle, Session, SessionError, UiEvent, UiPanel};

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

    /// Installs or updates a plugin from a local folder and refreshes the catalog.
    ///
    /// # Errors
    ///
    /// Returns [`SessionError::Backend`] when the folder is not a valid plugin,
    /// names a different plugin than `expected`, or the copy fails.
    pub fn install_plugin(
        &mut self,
        source: &Path,
        expected: Option<&PluginId>,
    ) -> Result<PluginInstall, SessionError> {
        let vault_root = self.vault_root().map(Path::to_path_buf);
        let installed = self
            .backend
            .install_plugin(vault_root.as_deref(), source, expected)
            .map_err(SessionError::Backend)?;
        self.refresh_plugins();
        self.status = if installed.updated {
            format!("Updated plugin {}", installed.id)
        } else {
            format!("Installed plugin {}", installed.id)
        };
        Ok(installed)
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
