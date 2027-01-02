//! The Callouts page: custom callout definitions, fallback, and import.
//!
//! Callout Studio stores its model in `callouts.json`; this page is the
//! in-app editor for that document. Each row edits one field at a time through
//! the shared dialog, so the settings page stays readable and the same
//! validation path runs for built-in overrides and custom callouts.

use super::settings_widgets::{ControlTone, RowEdge, edge_for};
use super::*;
use painit_core::callouts::{CalloutConfig, CalloutDefinition, CalloutFormat};

impl WorkspaceView {
    /// Renders the Callout Studio settings page.
    pub(super) fn render_callout_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let config = self.session.callout_config();
        let registry = config.registry();
        let fallback = registry.fallback().to_owned();
        let definitions: Vec<CalloutDefinition> = registry.definitions().to_vec();
        let palettes = registry.palettes().to_vec();

        let intro = self.settings_card(
            Some((
                "Callout Studio",
                Some("Design a callout once and use it as a block, heading, or inline pill."),
                Some(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(self.settings_control_button(
                            "callout-new",
                            "New callout",
                            ControlTone::Secondary,
                            cx.listener(|this, _event, _window, cx| {
                                this.open_dialog(DialogMode::NewCallout, cx);
                            }),
                        ))
                        .child(self.settings_control_button(
                            "callout-import",
                            "Import JSON",
                            ControlTone::Secondary,
                            cx.listener(|this, _event, _window, cx| {
                                this.open_dialog(DialogMode::CalloutImport, cx);
                            }),
                        ))
                        .into_any_element(),
                ),
            )),
            vec![
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(14.0))
                    .py(px(12.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.muted)
                            .child(format!(
                                "{} callouts and {} palettes in {}/callouts.json",
                                definitions.len(),
                                palettes.len(),
                                self.session.config_dir_name(),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(
                                "Formats: > [!type] Title, ## [!type] Title, and [!type]{Text}. Metadata after | recolours one callout: [!note|pink].",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .pt(px(4.0))
                            .child(self.settings_control_button(
                                "callout-export-json",
                                "Copy JSON backup",
                                ControlTone::Subtle,
                                cx.listener(|this, _event, _window, cx| {
                                    match this.session.callout_config().to_json() {
                                        Ok(json) => {
                                            cx.write_to_clipboard(
                                                gpui::ClipboardItem::new_string(json),
                                            );
                                            this.status =
                                                "Callout JSON backup copied to the clipboard".to_owned();
                                        }
                                        Err(error) => this.status = error.to_string(),
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(self.settings_control_button(
                                "callout-export-css",
                                "Copy CSS snippet",
                                ControlTone::Subtle,
                                cx.listener(|this, _event, _window, cx| {
                                    let css = this.session.callout_config().css_snippet();
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(css));
                                    this.status =
                                        "Block callout CSS snippet copied to the clipboard"
                                            .to_owned();
                                    cx.notify();
                                }),
                            )),
                    )
                    .into_any_element(),
                self.callout_fallback_row(&fallback, cx),
            ],
        );

        let count = definitions.len();
        let mut rows = Vec::with_capacity(count);
        for (index, definition) in definitions.iter().enumerate() {
            rows.push(self.callout_definition_row(definition, &config, edge_for(index, count), cx));
        }
        let definitions_card = self.settings_card(
            Some((
                "Callout types",
                Some("Edit a built-in or add your own."),
                None,
            )),
            rows,
        );

        let palette_rows: Vec<AnyElement> = palettes
            .iter()
            .enumerate()
            .map(|(index, palette)| {
                let colors = palette.colors(crate::theme::is_dark_theme(&theme));
                let accent = crate::theme::parse_color(&colors.accent).unwrap_or(theme.primary);
                let swatch = div()
                    .flex_shrink_0()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded(px(RADIUS_S))
                    .bg(accent)
                    .border_1()
                    .border_color(theme.border)
                    .into_any_element();
                let words = if palette.words.is_empty() {
                    palette.name.clone()
                } else {
                    palette.words.join(", ")
                };
                let edge = edge_for(index, palettes.len());
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(14.0))
                    .py(px(9.0))
                    .when(edge.has_divider(), |row| {
                        row.border_b_1().border_color(theme.divider)
                    })
                    .child(swatch)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(palette.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(words),
                            ),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(colors.accent),
                    )
                    .into_any_element()
            })
            .collect();
        let palettes_card = self.settings_card(
            Some((
                "Palettes",
                Some("Metadata words select a palette on one callout."),
                None,
            )),
            palette_rows,
        );

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(intro)
            .child(definitions_card)
            .child(palettes_card)
            .into_any_element()
    }

    /// The row that selects the unknown-callout fallback.
    fn callout_fallback_row(&self, fallback: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .px(px(14.0))
            .py(px(11.0))
            .border_t_1()
            .border_color(theme.divider)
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
                            .child("Fallback style"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child("Used for unknown callout types, such as [!custom]."),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.settings_chip(fallback.to_owned(), theme.primary))
                    .child(self.settings_control_button(
                        "callout-fallback-edit",
                        "Edit",
                        ControlTone::Secondary,
                        cx.listener(|this, _event, _window, cx| {
                            this.open_dialog(DialogMode::CalloutFallback, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    /// One row for a callout definition with edit, duplicate, format, and
    /// delete controls.
    fn callout_definition_row(
        &self,
        definition: &CalloutDefinition,
        config: &CalloutConfig,
        edge: RowEdge,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let id = definition.id.clone();
        let resolved = config
            .registry()
            .resolve_for(&id, &[], crate::theme::is_dark_theme(&theme));
        let accent = crate::theme::parse_color(&resolved.colors.accent).unwrap_or(theme.primary);
        let aliases = if definition.aliases.is_empty() {
            "no aliases".to_owned()
        } else {
            definition.aliases.join(", ")
        };
        let formats = format!(
            "{} · {} · {}",
            format_mark(definition.formats.block, "Block"),
            format_mark(definition.formats.heading, "Heading"),
            format_mark(definition.formats.inline, "Inline"),
        );
        let custom = config.custom_definition(&id).is_some()
            || !painit_core::callouts::is_builtin_callout(&id);
        let can_reset = config.custom_definition(&id).is_some()
            || config
                .disabled
                .iter()
                .any(|disabled| disabled.eq_ignore_ascii_case(&id));

        let mut fields = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        for field in [
            CalloutField::Name,
            CalloutField::Aliases,
            CalloutField::Palette,
            CalloutField::Icon,
        ] {
            let field_id = id.clone();
            fields = fields.child(self.settings_control_button(
                SharedString::from(format!("callout-field-{id}-{field:?}")),
                field.label(),
                ControlTone::Subtle,
                cx.listener(move |this, _event, _window, cx| {
                    this.open_dialog(
                        DialogMode::CalloutField {
                            id: field_id.clone(),
                            field,
                        },
                        cx,
                    );
                }),
            ));
        }
        for format in [
            CalloutFormat::Block,
            CalloutFormat::Heading,
            CalloutFormat::Inline,
        ] {
            let format_id = id.clone();
            let allow = definition.formats.allows(format);
            fields = fields.child(self.settings_control_button(
                SharedString::from(format!("callout-format-{id}-{}", format.label())),
                format!("{} {}", format.label(), if allow { "on" } else { "off" }),
                ControlTone::Subtle,
                cx.listener(move |this, _event, _window, cx| {
                    this.toggle_callout_format(&format_id, format, cx);
                }),
            ));
        }

        let duplicate_id = id.clone();
        let mut actions = div().flex().flex_row().items_center().gap(px(6.0)).child(
            self.settings_control_button(
                SharedString::from(format!("callout-duplicate-{id}")),
                "Duplicate",
                ControlTone::Subtle,
                cx.listener(move |this, _event, _window, cx| {
                    this.duplicate_callout(&duplicate_id, cx);
                }),
            ),
        );
        if can_reset {
            let reset_id = id.clone();
            actions = actions.child(self.settings_control_button(
                SharedString::from(format!("callout-reset-{id}")),
                "Reset",
                ControlTone::Subtle,
                cx.listener(move |this, _event, _window, cx| {
                    this.reset_callout(&reset_id, cx);
                }),
            ));
        }
        let delete_id = id.clone();
        actions = actions.child(self.settings_control_button(
            SharedString::from(format!("callout-delete-{id}")),
            "Delete",
            ControlTone::Subtle,
            cx.listener(move |this, _event, _window, cx| {
                this.remove_callout(&delete_id, cx);
            }),
        ));

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(14.0))
            .py(px(11.0))
            .when(edge.has_divider(), |row| {
                row.border_b_1().border_color(theme.divider)
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(12.0))
                            .flex_shrink_0()
                            .rounded(px(RADIUS_S))
                            .bg(accent)
                            .border_1()
                            .border_color(theme.border),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .gap(px(1.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(FONT_UI_SMALL))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(format!("[!{}]", definition.id)),
                                    )
                                    .child(self.settings_chip(
                                        if custom {
                                            "custom".to_owned()
                                        } else {
                                            "built-in".to_owned()
                                        },
                                        if custom { theme.primary } else { theme.muted },
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(FONT_UI_SMALLER))
                                    .text_color(theme.muted)
                                    .child(format!(
                                        "{} · {} · palette {} · icon {} · {}",
                                        definition.name,
                                        aliases,
                                        definition.palette,
                                        definition.icon,
                                        formats,
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(actions),
                    ),
            )
            .child(fields)
            .into_any_element()
    }

    /// Persists a callout configuration and refreshes the live previews.
    fn save_callout_config(
        &mut self,
        config: CalloutConfig,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        match self.session.update_callout_config(config) {
            Ok(()) => {
                let callouts = self.session.callout_registry();
                self.editor.update(cx, |area, cx| {
                    area.set_callouts(std::sync::Arc::clone(&callouts), cx);
                });
                self.page_preview_editor
                    .update(cx, |area, cx| area.set_callouts(callouts, cx));
                self.refresh_preview_cache(cx);
                self.status = message.to_owned();
            }
            Err(error) => self.status = format!("Could not save callouts: {error}"),
        }
        cx.notify();
    }

    /// Applies an edited field to a callout definition.
    pub(super) fn apply_callout_field(
        &mut self,
        id: &str,
        field: CalloutField,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let mut config = self.session.callout_config();
        let Some(mut definition) = config.registry().definition(id).cloned() else {
            self.status = format!("Callout `{id}` no longer exists");
            cx.notify();
            return;
        };
        field.apply(&mut definition, &value);
        if let Err(error) = config.upsert_definition(definition) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.save_callout_config(config, &format!("Updated callout `{id}`"), cx);
    }

    /// Creates a callout definition from the entered id.
    pub(super) fn create_callout(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.trim();
        if !painit_core::callouts::is_valid_callout_type(id) {
            self.status =
                "Callout id must use letters, digits, `-` or `_` (for example `comic`)".to_owned();
            cx.notify();
            return;
        }
        let mut config = self.session.callout_config();
        if config.registry().definition(id).is_some() {
            self.status = format!("Callout `{id}` already exists");
            cx.notify();
            return;
        }
        let definition = CalloutDefinition {
            id: id.to_owned(),
            name: painit_core::markdown::callout_default_title(id),
            aliases: Vec::new(),
            palette: "Blue".to_owned(),
            icon: "pencil".to_owned(),
            formats: painit_core::callouts::CalloutFormats::default(),
        };
        if let Err(error) = config.upsert_definition(definition) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.save_callout_config(config, &format!("Created callout `{id}`"), cx);
    }

    /// Duplicates an existing definition under a fresh id.
    pub(super) fn duplicate_callout(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut config = self.session.callout_config();
        let registry = config.registry();
        let Some(source) = registry.definition(id).cloned() else {
            self.status = format!("Callout `{id}` no longer exists");
            cx.notify();
            return;
        };
        let mut candidate = format!("{id}-copy");
        let mut suffix = 2u32;
        while registry.definition(&candidate).is_some() {
            candidate = format!("{id}-copy-{suffix}");
            suffix = suffix.saturating_add(1);
        }
        let mut copy = source;
        copy.id.clone_from(&candidate);
        copy.name = format!("{} copy", copy.name);
        if let Err(error) = config.upsert_definition(copy) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.save_callout_config(config, &format!("Duplicated `{id}` as `{candidate}`"), cx);
    }

    /// Removes a custom callout or disables a built-in one.
    pub(super) fn remove_callout(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut config = self.session.callout_config();
        config.remove_definition(id);
        self.save_callout_config(config, &format!("Removed callout `{id}`"), cx);
    }

    /// Restores one callout to its built-in definition.
    pub(super) fn reset_callout(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut config = self.session.callout_config();
        config.reset_definition(id);
        self.save_callout_config(config, &format!("Reset callout `{id}`"), cx);
    }

    /// Toggles whether a callout is offered in one of the three formats.
    pub(super) fn toggle_callout_format(
        &mut self,
        id: &str,
        format: CalloutFormat,
        cx: &mut Context<Self>,
    ) {
        let mut config = self.session.callout_config();
        let Some(mut definition) = config.registry().definition(id).cloned() else {
            return;
        };
        match format {
            CalloutFormat::Block => definition.formats.block = !definition.formats.block,
            CalloutFormat::Heading => definition.formats.heading = !definition.formats.heading,
            CalloutFormat::Inline => definition.formats.inline = !definition.formats.inline,
        }
        if let Err(error) = config.upsert_definition(definition) {
            self.status = error.to_string();
            cx.notify();
            return;
        }
        self.save_callout_config(
            config,
            &format!("Updated {} formats for `{id}`", format.label()),
            cx,
        );
    }

    /// Sets or clears the fallback callout for unknown types.
    pub(super) fn set_callout_fallback(&mut self, value: &str, cx: &mut Context<Self>) {
        let mut config = self.session.callout_config();
        let trimmed = value.trim();
        if trimmed.is_empty() {
            config.fallback = None;
        } else if !painit_core::callouts::is_valid_callout_type(trimmed) {
            self.status =
                "Fallback must be a callout id using letters, digits, `-` or `_`".to_owned();
            cx.notify();
            return;
        } else if config.registry().definition(trimmed).is_none() {
            self.status = format!("No callout named `{trimmed}` exists");
            cx.notify();
            return;
        } else {
            config.fallback = Some(trimmed.to_owned());
        }
        self.save_callout_config(config, "Fallback callout saved", cx);
    }

    /// Imports Callout Studio, Callout Manager, or Admonition JSON.
    pub(super) fn import_callout_json(&mut self, value: &str, cx: &mut Context<Self>) {
        let imported = match painit_core::callouts::import_callouts(value) {
            Ok(imported) => imported,
            Err(error) => {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        };
        let mut config = self.session.callout_config();
        for definition in imported.config.callouts {
            if let Err(error) = config.upsert_definition(definition) {
                self.status = error.to_string();
                cx.notify();
                return;
            }
        }
        for palette in imported.config.palettes {
            config
                .palettes
                .retain(|existing| !existing.name.eq_ignore_ascii_case(&palette.name));
            config.palettes.push(palette);
        }
        if let Some(fallback) = imported.config.fallback {
            config.fallback = Some(fallback);
        }
        self.save_callout_config(
            config,
            &format!(
                "Imported {} callouts and {} palettes",
                imported.definitions, imported.palettes
            ),
            cx,
        );
    }
}

/// `Block (on)` style label fragment used in row summaries.
fn format_mark(enabled: bool, label: &str) -> String {
    if enabled {
        label.to_owned()
    } else {
        format!("{label} off")
    }
}
