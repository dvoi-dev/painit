use super::*;

impl WorkspaceView {
    pub(super) fn refresh_plugin_panels(
        &mut self,
        scope: PanelRefreshScope,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<(PluginId, u64)> = match scope {
            PanelRefreshScope::All => {
                self.plugin_panels.clear();
                self.plugin_diagnostics.clear();
                self.plugin_inputs.clear();
                self.plugin_input_values.clear();
                self.plugin_subscriptions.clear();
                self.plugin_panel_epochs.clear();
                self.plugin_epoch = self.plugin_epoch.wrapping_add(1);
                let targets: Vec<(PluginId, u64)> = self
                    .session
                    .plugins()
                    .plugins
                    .iter()
                    .filter(|plugin| plugin.enabled && plugin.tier == PluginTier::Wasm)
                    .map(|plugin| (plugin.id.clone(), 1))
                    .collect();
                for (id, per_plugin_epoch) in &targets {
                    self.plugin_panel_epochs
                        .insert(id.clone(), *per_plugin_epoch);
                }
                targets
            }
            PanelRefreshScope::Plugin(id) => {
                let enabled_wasm = self
                    .session
                    .plugins()
                    .plugin(&id)
                    .is_some_and(|plugin| plugin.enabled && plugin.tier == PluginTier::Wasm);
                if enabled_wasm {
                    let next_per_plugin = self
                        .plugin_panel_epochs
                        .get(&id)
                        .copied()
                        .unwrap_or(0)
                        .wrapping_add(1);
                    self.plugin_panel_epochs.insert(id.clone(), next_per_plugin);
                    vec![(id, next_per_plugin)]
                } else {
                    self.remove_plugin_panel_state(&id);
                    Vec::new()
                }
            }
        };
        let epoch = self.plugin_epoch;
        for (id, per_plugin_epoch) in targets {
            self.spawn_plugin_panel(id, epoch, per_plugin_epoch, cx);
        }
        cx.notify();
    }

    pub(super) fn remove_plugin_panel_state(&mut self, plugin: &PluginId) {
        self.plugin_panels.retain(|panel| &panel.plugin != plugin);
        let prefix = format!("{}:", plugin.as_str());
        self.plugin_diagnostics
            .retain(|diagnostic| !diagnostic.starts_with(&prefix));
        self.plugin_panel_epochs.remove(plugin);
        prune_plugin_input_maps(
            &mut self.plugin_inputs,
            &mut self.plugin_subscriptions,
            &mut self.plugin_input_values,
            plugin,
            &BTreeSet::new(),
        );
    }

    pub(super) fn spawn_plugin_panel(
        &self,
        plugin: PluginId,
        epoch: u64,
        per_plugin_epoch: u64,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        let task_id = plugin.clone();
        let task = cx.background_spawn(async move { backend.render_plugin_panel(&task_id) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_plugin_panel(plugin, epoch, per_plugin_epoch, result, cx);
            });
        })
        .detach();
    }

    pub(super) fn apply_plugin_panel(
        &mut self,
        plugin: PluginId,
        epoch: u64,
        per_plugin_epoch: u64,
        result: Result<UiPanel, BackendError>,
        cx: &mut Context<Self>,
    ) {
        if !plugin_panel_epoch_matches(
            self.plugin_epoch,
            self.plugin_panel_epochs.get(&plugin).copied(),
            epoch,
            per_plugin_epoch,
        ) {
            return;
        }
        let still_enabled = self
            .session
            .plugins()
            .plugin(&plugin)
            .is_some_and(|summary| summary.enabled && summary.tier == PluginTier::Wasm);
        if !still_enabled {
            self.remove_plugin_panel_state(&plugin);
            cx.notify();
            return;
        }
        self.plugin_panels.retain(|panel| panel.plugin != plugin);
        let prefix = format!("{}:", plugin.as_str());
        self.plugin_diagnostics
            .retain(|diagnostic| !diagnostic.starts_with(&prefix));
        match result {
            Ok(panel) => {
                let theme = self.theme;
                self.ensure_plugin_inputs(&plugin, &panel.root, &theme, cx);
                self.plugin_panels.push(PanelState { plugin, panel });
            }
            Err(error) => {
                prune_plugin_input_maps(
                    &mut self.plugin_inputs,
                    &mut self.plugin_subscriptions,
                    &mut self.plugin_input_values,
                    &plugin,
                    &BTreeSet::new(),
                );
                self.plugin_diagnostics.push(format!("{prefix} {error}"));
            }
        }
        cx.notify();
    }

    pub(super) fn ensure_plugin_inputs(
        &mut self,
        plugin: &PluginId,
        node: &DeclarativeUiNode,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) {
        let mut inputs = Vec::new();
        collect_text_inputs(node, &mut inputs);
        let active_keys: BTreeSet<String> = inputs
            .iter()
            .map(|(input_id, _, _)| format!("{}:{input_id}", plugin.as_str()))
            .collect();
        prune_plugin_input_maps(
            &mut self.plugin_inputs,
            &mut self.plugin_subscriptions,
            &mut self.plugin_input_values,
            plugin,
            &active_keys,
        );
        for (input_id, value, placeholder) in inputs {
            let key = format!("{}:{input_id}", plugin.as_str());
            if let Some(entity) = self.plugin_inputs.get(&key) {
                let last_rendered = self.plugin_input_values.get(&key).map(String::as_str);
                if plugin_input_value_changed(last_rendered, &value) {
                    entity.update(cx, |area, cx| area.load_content(value.clone(), cx));
                    self.plugin_input_values.insert(key, value);
                }
                continue;
            }
            let colors = single_line_input_colors(theme);
            let initial_value = value.clone();
            let entity = cx.new(|cx| {
                let mut area = TextArea::new(
                    cx,
                    InputMode::SingleLine,
                    placeholder.unwrap_or_default(),
                    colors,
                );
                area.set_key_context("PluginInput");
                area.load_content(value, cx);
                area
            });
            let plugin_id = plugin.clone();
            let subscription = cx.subscribe(
                &entity,
                move |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                    if let TextAreaEvent::Changed { .. } = event {
                        let content = entity.read(cx).content().to_owned();
                        this.dispatch_plugin_input(
                            plugin_id.clone(),
                            input_id.clone(),
                            content,
                            cx,
                        );
                    }
                },
            );
            self.plugin_subscriptions.insert(key.clone(), subscription);
            self.plugin_input_values.insert(key.clone(), initial_value);
            self.plugin_inputs.insert(key, entity);
        }
    }

    pub(super) fn dispatch_plugin_input(
        &mut self,
        plugin: PluginId,
        input_id: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let event = UiEvent::TextInputChanged {
            id: input_id,
            value,
        };
        self.spawn_plugin_event(plugin, event, PluginEventFeedback::SilentOnOk, cx);
    }

    pub(super) fn handle_plugin_event(
        &mut self,
        plugin: PluginId,
        event: UiEvent,
        cx: &mut Context<Self>,
    ) {
        self.spawn_plugin_event(plugin, event, PluginEventFeedback::StatusOnOk, cx);
    }

    pub(super) fn spawn_plugin_event(
        &mut self,
        plugin: PluginId,
        event: UiEvent,
        feedback: PluginEventFeedback,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.plugin_epoch;
        let catalog_epoch = self.plugin_catalog_epoch;
        let event_seq = self
            .plugin_event_epochs
            .get(&plugin)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.plugin_event_epochs.insert(plugin.clone(), event_seq);
        let backend = Arc::clone(&self.backend);
        let task_plugin = plugin.clone();
        let task =
            cx.background_spawn(async move { backend.dispatch_plugin_event(&task_plugin, &event) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_epoch != epoch || this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                match result {
                    Ok(()) => {
                        if this.plugin_event_epochs.get(&plugin).copied() == Some(event_seq) {
                            if feedback == PluginEventFeedback::StatusOnOk {
                                this.status =
                                    format!("Plugin {} handled an interaction", plugin.as_str());
                            }
                            this.refresh_plugin_panels(PanelRefreshScope::Plugin(plugin), cx);
                        }
                    }
                    Err(error) => {
                        this.status = error.to_string();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn toggle_plugin(
        &mut self,
        plugin: PluginId,
        toggle: PluginToggle,
        cx: &mut Context<Self>,
    ) {
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let vault_root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let backend = Arc::clone(&self.backend);
        let task_plugin = plugin.clone();
        self.status = match toggle {
            PluginToggle::Enable => format!("Enabling plugin {plugin}…"),
            PluginToggle::Disable => format!("Disabling plugin {plugin}…"),
        };
        let task = cx.background_spawn(async move {
            backend.toggle_plugin_and_discover(vault_root.as_deref(), &task_plugin, toggle, &roots)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                match result {
                    Ok(catalog) => {
                        this.session.finish_plugin_toggle(&plugin, toggle, catalog);
                        crate::bind_vault_hotkeys(cx, Some(this.session.commands()));
                        this.status = this.session.status().to_owned();
                        let count = this.session.plugins().plugins.len();
                        this.plugin_selection = this.plugin_selection.min(count.saturating_sub(1));
                        this.theme = Theme::from_definition(this.session.theme());
                        this.apply_theme_to_inputs(cx);
                        this.refresh_plugin_panels(PanelRefreshScope::All, cx);
                    }
                    Err(error) => {
                        this.status = error.to_string();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Installs or updates one plugin from a local folder and refreshes its views.
    pub(super) fn install_plugin_from_folder(
        &mut self,
        source: std::path::PathBuf,
        expected: Option<PluginId>,
        cx: &mut Context<Self>,
    ) {
        match self.session.install_plugin(&source, expected.as_ref()) {
            Ok(_installed) => {
                crate::bind_vault_hotkeys(cx, Some(self.session.commands()));
                self.status = self.session.status().to_owned();
                let count = self.session.plugins().plugins.len();
                self.plugin_selection = self.plugin_selection.min(count.saturating_sub(1));
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.refresh_plugin_panels(PanelRefreshScope::All, cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }
}
