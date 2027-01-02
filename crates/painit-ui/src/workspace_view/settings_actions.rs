//! Changes made on the settings pages.

use super::*;

impl WorkspaceView {
    /// Registers a newly opened Settings window and focuses it.
    pub(crate) fn register_settings_window(
        &mut self,
        handle: gpui::WindowHandle<crate::settings_window::SettingsWindowView>,
        cx: &mut Context<Self>,
    ) {
        if self
            .settings_window
            .as_ref()
            .is_some_and(|existing| existing.update(cx, |_view, _window, _cx| ()).is_ok())
        {
            let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
            return;
        }
        self.settings_window = Some(handle);
        let focus = self.settings_focus.clone();
        if let Some(window) = self.settings_window.as_ref() {
            let _ = window.update(cx, |_view, window, cx| {
                window.focus(&focus, cx);
            });
        }
        self.status = "Opened settings in a separate window".to_owned();
        cx.notify();
    }

    pub(crate) fn settings_window_open_failed(&mut self, cx: &mut Context<Self>) {
        self.status = "Could not open settings in a separate window".to_owned();
        cx.notify();
    }

    /// Closes the Settings popout window when one is open.
    pub(crate) fn close_settings_window(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        if let Some(handle) = self.settings_window.take() {
            let _ = handle.update(cx, |_view, window, _cx| window.remove_window());
        }
    }

    /// Clears the tracked Settings window when the window closes itself.
    pub(crate) fn settings_window_closed(
        &mut self,
        window_id: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        let matches = self
            .settings_window
            .as_ref()
            .is_some_and(|handle| handle.window_id() == window_id);
        if matches {
            self.settings_window = None;
            self.cancel_hotkey_recording(cx);
            cx.notify();
        }
    }

    pub(super) fn settings_popout_enabled(&self) -> bool {
        self.session
            .vault_settings()
            .and_then(|settings| settings.app.settings_popout_window)
            .unwrap_or(false)
    }

    pub(super) fn open_settings_popout(&mut self, cx: &mut Context<Self>) {
        if self.settings_window.as_ref().is_some_and(|handle| {
            handle
                .update(cx, |_view, window, _cx| window.activate_window())
                .is_ok()
        }) {
            return;
        }
        let workspace = cx.weak_entity();
        cx.defer(move |cx| crate::settings_window::open_settings_window(cx, workspace));
        self.status = "Opening settings in a separate window…".to_owned();
        cx.notify();
    }

    pub(super) fn set_appearance_toggle(
        &mut self,
        toggle: super::settings_appearance::AppearanceToggle,
        state: OnOff,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change appearance settings".to_owned();
            cx.notify();
            return;
        };
        let appearance = match toggle {
            super::settings_appearance::AppearanceToggle::ShowViewHeader => {
                painit_core::AppearanceConfig {
                    show_view_header: Some(state.is_on()),
                    ..settings.appearance.clone()
                }
            }
            super::settings_appearance::AppearanceToggle::ShowRibbon => {
                painit_core::AppearanceConfig {
                    show_ribbon: Some(state.is_on()),
                    ..settings.appearance.clone()
                }
            }
            super::settings_appearance::AppearanceToggle::HighContrast => {
                painit_core::AppearanceConfig {
                    high_contrast: Some(state.is_on()),
                    ..settings.appearance.clone()
                }
            }
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                if matches!(
                    toggle,
                    super::settings_appearance::AppearanceToggle::HighContrast
                ) {
                    self.theme = Theme::from_definition(self.session.theme());
                    self.apply_theme_to_inputs(cx);
                }
                self.status = if state.is_on() {
                    format!("Enabled {}", toggle.label())
                } else {
                    format!("Disabled {}", toggle.label())
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    pub(super) fn set_backlinks_in_document(&mut self, state: OnOff, cx: &mut Context<Self>) {
        let mut config = self
            .session
            .vault_settings()
            .map(crate::backend::VaultSettings::backlink)
            .unwrap_or_default();
        config.backlink_in_document = Some(state.is_on());
        match self.session.update_backlink_config(config) {
            Ok(()) => {
                self.status = if state.is_on() {
                    "Backlinks in document enabled".to_owned()
                } else {
                    "Backlinks in document disabled".to_owned()
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Pins or unpins a command in the Command palette plugin options.
    pub(super) fn toggle_pinned_command(&mut self, command: &str, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change the command palette".to_owned();
            cx.notify();
            return;
        };
        let mut config = settings.command_palette.unwrap_or_default();
        let was_pinned = config.is_pinned(command);
        if was_pinned {
            config.pinned.retain(|pinned| pinned != command);
        } else {
            config.pinned.push(command.to_owned());
        }
        match self.session.update_command_palette_config(config) {
            Ok(()) => {
                self.status = if was_pinned {
                    format!("Unpinned {command}")
                } else {
                    format!("Pinned {command}")
                };
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Updates one Quick switcher plugin option.
    pub(super) fn set_switcher_toggle(
        &mut self,
        toggle: SwitcherToggle,
        state: OnOff,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change the quick switcher".to_owned();
            cx.notify();
            return;
        };
        let mut config = settings.switcher();
        toggle.set(&mut config, state);
        match self.session.update_switcher_config(config) {
            Ok(()) => {
                self.status = format!(
                    "Quick switcher {} {}",
                    toggle.label().to_lowercase(),
                    if state.is_on() { "on" } else { "off" }
                );
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Updates one boolean Canvas plugin option.
    pub(super) fn set_canvas_toggle(
        &mut self,
        toggle: CanvasToggle,
        state: OnOff,
        cx: &mut Context<Self>,
    ) {
        self.change_canvas_config(cx, |config| toggle.set(config, state));
    }

    /// Cycles one choice in the Canvas plugin options.
    pub(super) fn step_canvas_choice(
        &mut self,
        choice: CanvasChoice,
        direction: i32,
        cx: &mut Context<Self>,
    ) {
        self.change_canvas_config(cx, |config| choice.step(config, direction));
    }

    /// Loads, changes, saves, and applies `.painit/canvas.json`.
    fn change_canvas_config(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut painit_core::canvas::options::CanvasConfig),
    ) {
        let Some(root) = self.session.vault_root().map(PathBuf::from) else {
            self.status = "Open a vault to change Canvas settings".to_owned();
            cx.notify();
            return;
        };
        let files = self.vault_files(&root);
        let mut config = crate::canvas_view::vault_config(&files);
        change(&mut config);
        config = config.with_snap_keys();
        match crate::canvas_view::save_vault_config(&files, &config) {
            Ok(()) => {
                for view in self.canvas_views.values() {
                    view.update(cx, |canvas, cx| {
                        canvas.sync_settings_config(config.clone(), cx);
                    });
                }
                self.status = "Canvas settings saved".to_owned();
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    pub(super) fn set_app_toggle(&mut self, toggle: AppToggle, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        let enabled = !toggle.value(&app);
        toggle.set(&mut app, OnOff::from(enabled));
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Settings saved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn set_app_choice(
        &mut self,
        choice: AppChoice,
        value: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut app = settings.app.clone();
        choice.set(&mut app, value);
        match self.session.update_app(app.clone()) {
            Ok(()) => {
                self.apply_app_settings(&app, cx);
                self.status = "Settings saved".to_owned();
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn adjust_recovery(
        &mut self,
        interval_delta: f64,
        days_delta: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut config = settings.file_recovery();
        if interval_delta.abs() > f64::EPSILON {
            let next = (config.interval_minutes() + interval_delta).clamp(1.0, 120.0);
            config.interval_minutes = serde_json::Number::from_f64(next);
        }
        if days_delta != 0 {
            let next = if days_delta < 0 {
                config.keep_days().saturating_sub(days_delta.unsigned_abs())
            } else {
                config.keep_days().saturating_add(days_delta.unsigned_abs())
            }
            .clamp(1, 365);
            config.keep_days = Some(serde_json::Number::from(next));
        }
        settings.file_recovery = Some(config);
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = "Settings saved".to_owned(),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn adjust_tab_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let current = settings.app.tab_size.map_or(4, |size| size.clamp(1, 8));
        let step = u8::try_from(delta.unsigned_abs().min(u32::from(u8::MAX))).unwrap_or(u8::MAX);
        let next = if delta < 0 {
            current.saturating_sub(step)
        } else {
            current.saturating_add(step)
        }
        .clamp(1, 8);
        if next == current {
            return;
        }
        let mut app = settings.app.clone();
        app.tab_size = Some(next);
        match self.session.update_app(app.clone()) {
            Ok(()) => self.apply_app_settings(&app, cx),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    pub(super) fn apply_app_settings(
        &mut self,
        app: &painit_core::settings::AppConfig,
        cx: &mut Context<Self>,
    ) {
        let options = super::EditorOptions::from_app(Some(app));
        self.editor.update(cx, |area, cx| options.apply(area, cx));
        self.apply_editor_config_to_workspace_windows(cx);
        self.refresh_spellcheck(cx);
    }

    pub(super) fn set_core_plugin(&mut self, id: &str, state: OnOff, cx: &mut Context<Self>) {
        let Some(mut settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change settings".to_owned();
            cx.notify();
            return;
        };
        let mut map = match settings.core_plugins.take() {
            Some(painit_core::settings::CorePlugins::Map(map)) => map,
            Some(painit_core::settings::CorePlugins::List(list)) => {
                painit_core::settings::CORE_PLUGINS
                    .iter()
                    .map(|plugin| {
                        (
                            plugin.id.to_owned(),
                            list.iter().any(|enabled| enabled == plugin.id),
                        )
                    })
                    .collect()
            }
            None => painit_core::settings::CORE_PLUGINS
                .iter()
                .map(|plugin| (plugin.id.to_owned(), plugin.default_on))
                .collect(),
        };
        map.insert(id.to_owned(), state.is_on());
        settings.core_plugins = Some(painit_core::settings::CorePlugins::Map(map));
        match self.session.update_vault_settings(settings) {
            Ok(()) => self.status = format!("Core plugin {id} updated"),
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }

    /// Sets a custom accent colour override (`None` restores the theme default).
    pub(super) fn set_accent_color(&mut self, value: Option<&str>, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change accent color".to_owned();
            cx.notify();
            return;
        };
        let normalized = match value.map(str::trim).filter(|raw| !raw.is_empty()) {
            None => String::new(),
            Some(raw) => match crate::theme::normalize_hex_color(raw) {
                Some(hex) => hex,
                None => {
                    self.status = "Accent color must be a hex color like #3B82F6".to_owned();
                    cx.notify();
                    return;
                }
            },
        };
        let current = settings
            .appearance
            .accent_color
            .as_deref()
            .and_then(crate::theme::normalize_hex_color)
            .unwrap_or_default();
        if current == normalized {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            accent_color: Some(normalized.clone()),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if normalized.is_empty() {
                    "Using the theme's default accent color".to_owned()
                } else {
                    format!("Accent color set to {normalized}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    /// Selects a vault CSS theme, or the painit default for `None`.
    pub(super) fn select_theme(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change themes".to_owned();
            cx.notify();
            return;
        };
        let selected = id.unwrap_or("").trim().to_owned();
        let current = settings
            .appearance
            .css_theme
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        if current == selected {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            css_theme: Some(selected.clone()),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if selected.is_empty() {
                    "Using the default painit theme".to_owned()
                } else {
                    format!("Theme set to {selected}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    /// Enables or disables one CSS snippet from `.painit/snippets/`.
    pub(super) fn set_css_snippet(&mut self, name: &str, state: OnOff, cx: &mut Context<Self>) {
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change CSS snippets".to_owned();
            cx.notify();
            return;
        };
        let mut enabled = settings
            .appearance
            .enabled_css_snippets
            .clone()
            .unwrap_or_default();
        if state.is_on() {
            if !enabled.iter().any(|entry| entry == name) {
                enabled.push(name.to_owned());
            }
        } else {
            enabled.retain(|entry| entry != name);
        }
        enabled.sort_by_key(|entry| entry.to_lowercase());
        let appearance = painit_core::AppearanceConfig {
            enabled_css_snippets: Some(enabled),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                self.theme = Theme::from_definition(self.session.theme());
                self.apply_theme_to_inputs(cx);
                self.status = if state.is_on() {
                    format!("Enabled CSS snippet {name}")
                } else {
                    format!("Disabled CSS snippet {name}")
                };
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }

    /// Rescans `.painit/themes/` and `.painit/snippets/` and applies changes.
    pub(super) fn rescan_themes(&mut self, cx: &mut Context<Self>) {
        self.session.refresh_vault_themes();
        self.theme = Theme::from_definition(self.session.theme());
        self.apply_theme_to_inputs(cx);
        let themes = self.session.vault_themes().len();
        let snippets = self.session.css_snippets().len();
        self.status = format!("Found {themes} themes and {snippets} CSS snippets");
        cx.notify();
    }

    /// Opens the theme browser modal.
    pub(super) fn open_theme_browser(&mut self, cx: &mut Context<Self>) {
        self.overlay = Overlay::ThemeBrowser;
        self.pending_focus = Some(FocusTarget::Workspace);
        cx.notify();
    }

    /// Changes the vault base font size and writes `appearance.json`.
    pub(super) fn adjust_base_font_size(&mut self, delta: i32, cx: &mut Context<Self>) {
        const DEFAULT_BASE_FONT_SIZE: u32 = 16;
        let Some(settings) = self.session.vault_settings().cloned() else {
            self.status = "Open a vault to change appearance settings".to_owned();
            cx.notify();
            return;
        };
        let current = settings
            .appearance
            .base_font_size
            .unwrap_or(DEFAULT_BASE_FONT_SIZE);
        let magnitude = delta.unsigned_abs();
        let next = if delta < 0 {
            current.saturating_sub(magnitude)
        } else {
            current.saturating_add(magnitude)
        }
        .clamp(10, 32);
        if next == current {
            return;
        }
        let appearance = painit_core::AppearanceConfig {
            base_font_size: Some(next),
            ..settings.appearance.clone()
        };
        match self.session.update_appearance(appearance) {
            Ok(()) => {
                let base = f32::from(u16::try_from(next).unwrap_or(16));
                self.text_scale = base / FONT_TEXT;
                let editor = self.editor.clone();
                editor.update(cx, |area, cx| {
                    area.set_font_metrics(px(base), px(base * LINE_HEIGHT_NORMAL), cx);
                });
                self.apply_editor_config_to_workspace_windows(cx);
                self.status = format!("Base font size set to {next}px");
            }
            Err(error) => self.status = format!("Could not save appearance: {error}"),
        }
        cx.notify();
    }
}
