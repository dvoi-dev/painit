use super::*;

use futures::channel::mpsc;

/// One plugin UI event waiting for its plugin's FIFO worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QueuedPluginEvent {
    pub(super) plugin: PluginId,
    pub(super) event: UiEvent,
    pub(super) feedback: PluginEventFeedback,
    pub(super) epoch: u64,
    pub(super) catalog_epoch: u64,
    pub(super) event_seq: u64,
}

/// Appends `event` to `queue`, coalescing consecutive text-input changes for
/// the same input into the newest value and event metadata.
pub(super) fn enqueue_plugin_event(
    queue: &mut VecDeque<QueuedPluginEvent>,
    event: QueuedPluginEvent,
) {
    if let Some(last) = queue.back_mut()
        && let (
            UiEvent::TextInputChanged {
                id: previous_id,
                value: previous_value,
            },
            UiEvent::TextInputChanged {
                id: next_id,
                value: next_value,
            },
        ) = (&mut last.event, &event.event)
        && previous_id.as_str() == next_id.as_str()
    {
        *previous_value = next_value.clone();
        last.feedback = event.feedback;
        last.epoch = event.epoch;
        last.catalog_epoch = event.catalog_epoch;
        last.event_seq = event.event_seq;
        return;
    }
    queue.push_back(event);
}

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
            let placeholder = placeholder.unwrap_or_default();
            let a11y_label = if placeholder.is_empty() {
                format!("Plugin input {input_id}")
            } else {
                placeholder.clone()
            };
            let entity = cx.new(|cx| {
                let mut area = TextArea::new(cx, InputMode::SingleLine, placeholder, colors);
                area.set_key_context("PluginInput");
                area.set_a11y_label(a11y_label);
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
        let event_seq = self
            .plugin_event_epochs
            .get(&plugin)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.plugin_event_epochs.insert(plugin.clone(), event_seq);
        let queued = QueuedPluginEvent {
            plugin: plugin.clone(),
            event,
            feedback,
            epoch: self.plugin_epoch,
            catalog_epoch: self.plugin_catalog_epoch,
            event_seq,
        };
        if let Some(sender) = self.plugin_event_senders.get(&plugin)
            && !sender.is_closed()
        {
            let _ = sender.unbounded_send(queued);
            return;
        }
        self.plugin_event_senders.remove(&plugin);
        let (sender, receiver) = mpsc::unbounded();
        let _ = sender.unbounded_send(queued);
        self.plugin_event_senders.insert(plugin, sender);
        self.spawn_plugin_event_worker(receiver, cx);
    }

    fn spawn_plugin_event_worker(
        &self,
        mut receiver: mpsc::UnboundedReceiver<QueuedPluginEvent>,
        cx: &mut Context<Self>,
    ) {
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |this, cx| {
            let mut queue = VecDeque::new();
            loop {
                while let Ok(next) = receiver.try_recv() {
                    enqueue_plugin_event(&mut queue, next);
                }
                let item = if let Some(item) = queue.pop_front() {
                    item
                } else {
                    let Ok(first) = receiver.recv().await else {
                        break;
                    };
                    enqueue_plugin_event(&mut queue, first);
                    while let Ok(next) = receiver.try_recv() {
                        enqueue_plugin_event(&mut queue, next);
                    }
                    let Some(item) = queue.pop_front() else {
                        continue;
                    };
                    item
                };
                let Ok(still_current) = this.update(cx, |this, _cx| {
                    this.plugin_epoch == item.epoch
                        && this.plugin_catalog_epoch == item.catalog_epoch
                }) else {
                    break;
                };
                if !still_current {
                    continue;
                }
                let task_backend = Arc::clone(&backend);
                let task_plugin = item.plugin.clone();
                let task_event = item.event.clone();
                let task = cx.background_spawn(async move {
                    task_backend.dispatch_plugin_event(&task_plugin, &task_event)
                });
                let result = task.await;
                let updated = this.update(cx, |this, cx| {
                    this.apply_plugin_event_result(&item, result, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_plugin_event_result(
        &mut self,
        item: &QueuedPluginEvent,
        result: Result<(), BackendError>,
        cx: &mut Context<Self>,
    ) {
        if self.plugin_epoch != item.epoch || self.plugin_catalog_epoch != item.catalog_epoch {
            return;
        }
        match result {
            Ok(()) => {
                if self.plugin_event_epochs.get(&item.plugin).copied() == Some(item.event_seq) {
                    if item.feedback == PluginEventFeedback::StatusOnOk {
                        self.status =
                            format!("Plugin {} handled an interaction", item.plugin.as_str());
                    }
                    self.refresh_plugin_panels(PanelRefreshScope::Plugin(item.plugin.clone()), cx);
                }
            }
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_plugin(
        &mut self,
        plugin: PluginId,
        toggle: PluginToggle,
        cx: &mut Context<Self>,
    ) {
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        self.plugin_event_senders.remove(&plugin);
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

    /// Watches plugin roots and reloads the catalog when their files change.
    pub(super) fn start_plugin_watcher(&mut self, cx: &mut Context<Self>) {
        self.plugin_watcher_generation = self.plugin_watcher_generation.wrapping_add(1);
        let generation = self.plugin_watcher_generation;
        let roots = self.session.plugin_roots();
        let Ok(feed) = self.backend.watch_plugins(&roots) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            loop {
                let feed = Arc::clone(&feed);
                let changed = cx
                    .background_spawn(async move {
                        feed.wait_changed(std::time::Duration::from_secs(30))
                    })
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.plugin_watcher_generation != generation {
                            return false;
                        }
                        if !changed.is_empty() {
                            this.reload_plugins_from_disk(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    /// Rediscovers plugins off the UI thread after their files changed.
    pub(super) fn reload_plugins_from_disk(&mut self, cx: &mut Context<Self>) {
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let vault_root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let backend = Arc::clone(&self.backend);
        let task =
            cx.background_spawn(
                async move { backend.discover_plugins(vault_root.as_deref(), &roots) },
            );
        cx.spawn(async move |this, cx| {
            let catalog = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                this.session.finish_plugin_reload(catalog);
                crate::bind_vault_hotkeys(cx, Some(this.session.commands()));
                let count = this.session.plugins().plugins.len();
                this.plugin_selection = this.plugin_selection.min(count.saturating_sub(1));
                this.theme = Theme::from_definition(this.session.theme());
                this.apply_theme_to_inputs(cx);
                this.refresh_plugin_panels(PanelRefreshScope::All, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Installs or updates one plugin from a folder, ZIP archive, or URL.
    pub(super) fn install_plugin_source(
        &mut self,
        source: String,
        expected: Option<PluginId>,
        cx: &mut Context<Self>,
    ) {
        self.plugin_catalog_epoch = self.plugin_catalog_epoch.wrapping_add(1);
        let catalog_epoch = self.plugin_catalog_epoch;
        let roots = self.session.plugin_roots();
        let vault_root = self.session.vault_root().map(std::path::Path::to_path_buf);
        let backend = Arc::clone(&self.backend);
        self.status = match expected.as_ref() {
            Some(id) => format!("Updating plugin {id}..."),
            None => "Installing plugin...".to_owned(),
        };
        let task = cx.background_spawn(async move {
            let installed =
                backend.install_plugin(vault_root.as_deref(), &source, expected.as_ref())?;
            let catalog = backend.discover_plugins(vault_root.as_deref(), &roots);
            Ok::<_, crate::backend::BackendError>((installed, catalog))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.plugin_catalog_epoch != catalog_epoch {
                    return;
                }
                match result {
                    Ok((installed, catalog)) => {
                        this.plugin_event_senders.remove(&installed.id);
                        this.session.finish_plugin_install(&installed, catalog);
                        crate::bind_vault_hotkeys(cx, Some(this.session.commands()));
                        let count = this.session.plugins().plugins.len();
                        this.plugin_selection = this.plugin_selection.min(count.saturating_sub(1));
                        this.theme = Theme::from_definition(this.session.theme());
                        this.apply_theme_to_inputs(cx);
                        this.refresh_plugin_panels(PanelRefreshScope::All, cx);
                        this.status = this.session.status().to_owned();
                        this.start_plugin_watcher(cx);
                    }
                    Err(error) => {
                        this.status = error.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
