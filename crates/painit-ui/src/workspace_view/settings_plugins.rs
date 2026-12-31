//! The Core plugins and Community plugins pages.

use super::settings_widgets::{ControlTone, RowEdge, edge_for};
use super::*;
use crate::backend::{ObsidianPluginManifest, PluginSummary};
use painit_core::Capability;

/// The location, author, and minimum app version of a manifest.
fn obsidian_manifest_details(manifest: &ObsidianPluginManifest) -> String {
    let mut parts = vec![format!(".obsidian/plugins/{}", manifest.folder)];
    if let Some(author) = &manifest.author {
        parts.push(author.clone());
    }
    if let Some(minimum) = &manifest.min_app_version {
        parts.push(format!("Obsidian {minimum}+"));
    }
    parts.join(" · ")
}

/// What the user agrees to by starting a plugin that runs code.
fn plugin_consent(plugin: &PluginSummary) -> String {
    let mut text = if plugin.needs_permission {
        "This vault wants to run this plugin. It is new or changed, and it stays off until you allow it."
    } else {
        "This plugin runs code."
    }
    .to_owned();
    let rights: Vec<&str> = plugin
        .capabilities
        .iter()
        .map(|capability| match capability {
            Capability::VaultRead => "read notes",
            Capability::VaultWrite => "change notes",
            Capability::IndexQuery => "search notes",
            Capability::CommandsRegister => "add commands",
            Capability::UiPanel => "show a panel",
            Capability::MarkdownTransform => "change how Markdown is shown",
            Capability::KeymapOverride => "change shortcuts",
            Capability::SecretsRead => "read stored secrets",
        })
        .collect();
    if !rights.is_empty() {
        text.push_str(" It may ");
        text.push_str(&rights.join(", "));
        text.push('.');
    }
    text
}

impl WorkspaceView {
    /// The Backlinks plugin's own options tab, matching `backlink.json`.
    pub(super) fn render_backlink_plugin_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let enabled = self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.backlink().backlinks_in_document());
        let row = div()
            .id("backlink-plugin-in-document")
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(11.0))
            .px(px(14.0))
            .hover(|style| style.bg(theme.hover))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("Show backlinks at the bottom of notes"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Make backlinks visible in new tabs by default."),
                    ),
            )
            .child(self.render_toggle_switch(
                "backlink-plugin-in-document-toggle",
                "Show backlinks in document",
                OnOff::from(enabled),
                cx.listener(move |this, _event, _window, cx| {
                    this.set_backlinks_in_document(OnOff::from(!enabled), cx);
                }),
            ))
            .into_any_element();
        self.settings_card(
            Some((
                "Backlinks",
                Some("Options for the Backlinks core plugin"),
                None,
            )),
            vec![row],
        )
    }

    /// The Command palette plugin's own options tab, matching `command-palette.json`.
    pub(super) fn render_command_palette_plugin_settings(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let pinned = self
            .session
            .vault_settings()
            .and_then(|settings| settings.command_palette.as_ref())
            .map_or_else(Vec::new, |config| config.pinned.clone());
        let mut commands: Vec<(String, String, String)> = self
            .session
            .commands()
            .named()
            .map(|command| (command.id.clone(), command.name.clone(), command.id.clone()))
            .collect();
        for plugin in self
            .session
            .plugins()
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
        {
            for command in &plugin.commands {
                let id = command.id.as_str().to_owned();
                if commands.iter().any(|(existing, _, _)| existing == &id) {
                    continue;
                }
                commands.push((
                    id.clone(),
                    command.title.clone(),
                    format!("{} · {id}", plugin.name),
                ));
            }
        }
        for id in &pinned {
            if !commands.iter().any(|(existing, _, _)| existing == id) {
                commands.push((id.clone(), id.clone(), "Pinned command".to_owned()));
            }
        }
        let total = commands.len();
        let rows: Vec<AnyElement> = commands
            .into_iter()
            .enumerate()
            .map(|(index, (id, name, detail))| {
                let is_pinned = pinned.iter().any(|pinned_id| pinned_id == &id);
                let toggle_id = SharedString::from(format!("command-palette-pin-{id}"));
                let toggle_command = id.clone();
                div()
                    .id(SharedString::from(format!("command-palette-row-{id}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(11.0))
                    .px(px(14.0))
                    .hover(|style| style.bg(theme.hover))
                    .when(edge_for(index, total).has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(detail),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        toggle_id,
                        name,
                        OnOff::from(is_pinned),
                        cx.listener(move |this, _event, _window, cx| {
                            this.toggle_pinned_command(&toggle_command, cx);
                        }),
                    ))
                    .into_any_element()
            })
            .collect();
        self.settings_card(
            Some((
                "Pinned commands",
                Some("Pin commands to show them first in the Command palette"),
                None,
            )),
            rows,
        )
    }

    /// The Quick switcher plugin's own options tab, matching `switcher.json`.
    pub(super) fn render_quick_switcher_plugin_settings(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let config = self.session.vault_settings().map_or_else(
            painit_core::settings::SwitcherConfig::defaults,
            crate::backend::VaultSettings::switcher,
        );
        let total = SwitcherToggle::ALL.len();
        let rows: Vec<AnyElement> = SwitcherToggle::ALL
            .iter()
            .enumerate()
            .map(|(index, &toggle)| {
                let state = toggle.value(&config);
                div()
                    .id(SharedString::from(format!(
                        "quick-switcher-{}",
                        toggle.key()
                    )))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(11.0))
                    .px(px(14.0))
                    .hover(|style| style.bg(theme.hover))
                    .when(edge_for(index, total).has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(toggle.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(toggle.description()),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        SharedString::from(format!("quick-switcher-{}-toggle", toggle.key())),
                        toggle.label(),
                        OnOff::from(state),
                        cx.listener(move |this, _event, _window, cx| {
                            this.set_switcher_toggle(toggle, OnOff::from(!state), cx);
                        }),
                    ))
                    .into_any_element()
            })
            .collect();
        self.settings_card(
            Some((
                "Quick switcher",
                Some("Options for the Quick switcher core plugin"),
                None,
            )),
            rows,
        )
    }

    /// The Canvas plugin's own options tab, matching `canvas.json`.
    pub(super) fn render_canvas_plugin_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(root) = self.session.vault_root().map(std::path::Path::to_path_buf) else {
            return self
                .settings_empty_state(IconName::Folder, "Open a vault to change Canvas settings");
        };
        let theme = self.theme;
        let files = self.vault_files(&root);
        let config = crate::canvas_view::vault_config(&files);
        let total = CanvasToggle::ALL
            .len()
            .saturating_add(CanvasChoice::ALL.len());
        let mut rows = Vec::with_capacity(total);
        for (index, &toggle) in CanvasToggle::ALL.iter().enumerate() {
            let state = toggle.value(&config);
            rows.push(
                div()
                    .id(SharedString::from(format!("canvas-{}", toggle.key())))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(11.0))
                    .px(px(14.0))
                    .hover(|style| style.bg(theme.hover))
                    .when(edge_for(index, total).has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(toggle.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(toggle.description()),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        SharedString::from(format!("canvas-{}-toggle", toggle.key())),
                        toggle.label(),
                        OnOff::from(state),
                        cx.listener(move |this, _event, _window, cx| {
                            this.set_canvas_toggle(toggle, OnOff::from(!state), cx);
                        }),
                    ))
                    .into_any_element(),
            );
        }
        for (index, &choice) in CanvasChoice::ALL.iter().enumerate() {
            rows.push(self.settings_stepper_row(
                choice.label(),
                choice.description(),
                choice.value_label(&config).to_owned(),
                choice.prev_id(),
                "-",
                cx.listener(move |this, _event, _window, cx| {
                    this.step_canvas_choice(choice, -1, cx);
                }),
                choice.next_id(),
                "+",
                cx.listener(move |this, _event, _window, cx| {
                    this.step_canvas_choice(choice, 1, cx);
                }),
                edge_for(index.saturating_add(CanvasToggle::ALL.len()), total),
            ));
        }
        self.settings_card(
            Some(("Canvas", Some("Options for the Canvas core plugin"), None)),
            rows,
        )
    }

    pub(super) fn render_core_plugin_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let settings = self
            .session
            .vault_settings()
            .and_then(|settings| settings.core_plugins.as_ref());
        let backlink_in_document = self
            .session
            .vault_settings()
            .is_some_and(|settings| settings.backlink().backlinks_in_document());
        let plugins = painit_core::settings::CORE_PLUGINS;
        let mut rows = Vec::with_capacity(plugins.len().saturating_add(1));
        for (index, plugin) in plugins.iter().enumerate() {
            let enabled =
                painit_core::settings::CorePlugins::is_enabled_or_default(settings, plugin);
            let id = plugin.id;
            let show_backlink_sub = id == "backlink" && enabled;
            let row_edge = if show_backlink_sub {
                RowEdge::Middle
            } else {
                edge_for(index, plugins.len())
            };
            rows.push(
                div()
                    .id(SharedString::from(format!("core-plugin-{id}")))
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(11.0))
                    .px(px(14.0))
                    .hover(|style| style.bg(theme.hover))
                    .when(row_edge.has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(plugin.name),
                            )
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(plugin.description),
                            ),
                    )
                    .child(self.render_toggle_switch(
                        SharedString::from(format!("core-plugin-toggle-{id}")),
                        plugin.name,
                        OnOff::from(enabled),
                        cx.listener(move |this, _event, _window, cx| {
                            this.set_core_plugin(id, OnOff::from(!enabled), cx);
                        }),
                    ))
                    .into_any_element(),
            );
            if show_backlink_sub {
                let sub_edge = edge_for(index, plugins.len());
                rows.push(
                    div()
                        .id("core-plugin-backlink-in-document")
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .py(px(11.0))
                        .pl(px(28.0))
                        .pr(px(14.0))
                        .bg(theme.panel)
                        .hover(|style| style.bg(theme.hover))
                        .when(sub_edge.has_divider(), |row| {
                            row.border_b_1().border_color(theme.divider)
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .flex_1()
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .w(px(2.0))
                                        .h(px(26.0))
                                        .flex_shrink_0()
                                        .rounded(px(1.0))
                                        .bg(theme.border),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(FONT_UI_SMALLER))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme.foreground)
                                                .child("Backlinks in document"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(FONT_UI_SMALLER))
                                                .text_color(theme.muted)
                                                .child("Show backlinks at the bottom of notes."),
                                        ),
                                ),
                        )
                        .child(self.render_toggle_switch(
                            "core-plugin-backlink-in-document-toggle",
                            "Show backlinks in document",
                            OnOff::from(backlink_in_document),
                            cx.listener(move |this, _event, _window, cx| {
                                this.set_backlinks_in_document(
                                    OnOff::from(!backlink_in_document),
                                    cx,
                                );
                            }),
                        ))
                        .into_any_element(),
                );
            }
        }
        self.settings_card(
            Some((
                "Built-in plugins",
                Some("Enable or disable core workspace features"),
                None,
            )),
            rows,
        )
    }

    pub(super) fn render_community_plugins(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let install_card = self.settings_card(
            Some((
                "Install plugin",
                Some("Install or update from a local folder, ZIP archive, or URL"),
                None,
            )),
            vec![
                div()
                    .id("plugin-install-row")
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .py(px(11.0))
                    .px(px(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child("Install or update a plugin"),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(
                                        "A folder with plugin.toml is copied into .painit/plugins/",
                                    ),
                            ),
                    )
                    .child(self.settings_control_button(
                        "plugin-install-folder",
                        "Install…",
                        ControlTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.open_dialog(DialogMode::InstallPlugin(None), cx);
                        }),
                    ))
                    .into_any_element(),
            ],
        );
        let mut list = div()
            .id("plugin-list")
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        if self.session.plugins().plugins.is_empty() {
            list = list.child(self.settings_empty_state(
                IconName::Puzzle,
                "No plugins discovered in the vault or user plugin directory.",
            ));
        }
        for (index, plugin) in self.session.plugins().plugins.iter().enumerate() {
            let id = plugin.id.clone();
            let enabled = plugin.enabled;
            let selected = index == self.plugin_selection;
            let toggle = if enabled {
                PluginToggle::Disable
            } else {
                PluginToggle::Enable
            };
            let mut row = div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(RADIUS_M))
                .bg(if selected {
                    theme.secondary_container
                } else {
                    theme.panel_alt
                })
                .border_1()
                .border_color(if selected {
                    theme.outline
                } else {
                    theme.border
                })
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(26.0))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_lowest)
                                .border_1()
                                .border_color(theme.border)
                                .child(icon(
                                    IconName::Puzzle,
                                    13.0,
                                    if enabled {
                                        theme.primary
                                    } else {
                                        theme.outline
                                    },
                                )),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(plugin.name.clone()),
                        )
                        .child(self.settings_chip(format!("v{}", plugin.version), theme.muted))
                        .child(self.settings_chip(plugin.tier.label().to_owned(), theme.foreground))
                        .child(div().flex_1())
                        .when(plugin.needs_permission, |header| {
                            let id = id.clone();
                            header.child(div().flex_shrink_0().child(self.styled_button(
                                SharedString::from(format!("plugin-off-{}", id.as_str())),
                                "Turn off",
                                ButtonTone::Secondary,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.toggle_plugin(id.clone(), PluginToggle::Disable, cx);
                                }),
                            )))
                        })
                        .child({
                            let update_id = id.clone();
                            div().flex_shrink_0().child(self.settings_control_button(
                                SharedString::from(format!("plugin-update-{}", id.as_str())),
                                "Update",
                                ControlTone::Secondary,
                                cx.listener(move |this, _event, _window, cx| {
                                    this.open_dialog(
                                        DialogMode::InstallPlugin(Some(update_id.clone())),
                                        cx,
                                    );
                                }),
                            ))
                        })
                        .child(div().flex_shrink_0().child(self.styled_button(
                            SharedString::from(format!("plugin-toggle-{}", id.as_str())),
                            match (enabled, plugin.needs_permission) {
                                (true, _) => "Disable",
                                (false, true) => "Allow",
                                (false, false) => "Enable",
                            },
                            if enabled {
                                ButtonTone::Active
                            } else {
                                ButtonTone::Secondary
                            },
                            cx.listener(move |this, _event, _window, cx| {
                                this.toggle_plugin(id.clone(), toggle, cx);
                            }),
                        ))),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(theme.faint)
                        .child(plugin.id.as_str().to_owned()),
                );
            if let Some(description) = &plugin.description {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(description.clone()),
                );
            }
            if plugin.tier == PluginTier::Wasm && !enabled {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.foreground)
                        .child(plugin_consent(plugin)),
                );
            }
            if !plugin.capabilities.is_empty() {
                let mut cap_row = div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .pt(px(2.0));
                for capability in plugin.capabilities.iter() {
                    cap_row = cap_row
                        .child(self.settings_chip(capability.as_str().to_owned(), theme.muted));
                }
                row = row.child(cap_row);
            }
            for detail in &plugin.details {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(detail.clone()),
                );
            }
            for diagnostic in &plugin.diagnostics {
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .pt(px(2.0))
                        .child(div().pt(px(2.0)).flex_shrink_0().child(icon(
                            IconName::AlertCircle,
                            12.0,
                            theme.danger,
                        )))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.danger)
                                .child(diagnostic.clone()),
                        ),
                );
            }
            list = list.child(row);
        }

        let mut diagnostics = Vec::new();
        diagnostics.extend(self.session.plugins().diagnostics.iter().cloned());
        diagnostics.extend(self.plugin_diagnostics.iter().cloned());
        diagnostics.extend(self.watcher_diagnostics.iter().map(ToString::to_string));

        let mut pane = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(install_card)
            .child(list);
        if !diagnostics.is_empty() {
            pane = pane.child(self.settings_diagnostics_card("Plugin diagnostics", diagnostics));
        }
        if !self.session.obsidian_plugins().is_empty() {
            pane = pane.child(self.render_obsidian_plugin_manifests());
        }
        pane.into_any_element()
    }

    /// Lists community plugin manifests found in the vault's plugin folder.
    /// The rows are informational: painit does not load external plugins.
    fn render_obsidian_plugin_manifests(&self) -> AnyElement {
        let theme = self.theme;
        let manifests = self.session.obsidian_plugins();
        let mut list = div()
            .id("obsidian-plugin-list")
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0));
        for manifest in manifests {
            let mut row = div()
                .id(SharedString::from(format!(
                    "obsidian-plugin-{}",
                    manifest.folder
                )))
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(RADIUS_M))
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .size(px(26.0))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .justify_center()
                                .rounded(px(RADIUS_S))
                                .bg(theme.surface_lowest)
                                .border_1()
                                .border_color(theme.border)
                                .child(icon(IconName::Puzzle, 13.0, theme.outline)),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(FONT_UI_SMALL))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(manifest.name.clone()),
                        )
                        .when(!manifest.version.is_empty(), |header| {
                            header.child(
                                self.settings_chip(format!("v{}", manifest.version), theme.muted),
                            )
                        })
                        .when(manifest.is_desktop_only, |header| {
                            header.child(self.settings_chip("desktop only".to_owned(), theme.muted))
                        }),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.faint)
                        .child(obsidian_manifest_details(manifest)),
                );
            if let Some(description) = &manifest.description {
                row = row.child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(description.clone()),
                );
            }
            list = list.child(row);
        }
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Obsidian plugin manifests"),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(
                        "Read only. Found in .obsidian/plugins; painit lists them for \
                         reference and does not run Obsidian plugins.",
                    ),
            )
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::obsidian_manifest_details;
    use crate::backend::ObsidianPluginManifest;

    #[test]
    fn obsidian_manifest_details_show_folder_author_and_minimum_version() {
        let manifest = ObsidianPluginManifest {
            folder: "dataview".to_owned(),
            id: "dataview".to_owned(),
            name: "Dataview".to_owned(),
            version: "0.5.67".to_owned(),
            min_app_version: Some("0.13.11".to_owned()),
            description: None,
            author: Some("Michael Brenan".to_owned()),
            author_url: None,
            is_desktop_only: true,
        };
        assert_eq!(
            obsidian_manifest_details(&manifest),
            ".obsidian/plugins/dataview · Michael Brenan · Obsidian 0.13.11+"
        );
        let bare = ObsidianPluginManifest {
            folder: "bare".to_owned(),
            id: "bare".to_owned(),
            name: "Bare".to_owned(),
            version: String::new(),
            min_app_version: None,
            description: None,
            author: None,
            author_url: None,
            is_desktop_only: false,
        };
        assert_eq!(obsidian_manifest_details(&bare), ".obsidian/plugins/bare");
    }
}
