// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The graph settings panel: filters, local-graph options, display, and forces.
//!
//! Every change rebuilds the graph, restarts the simulation, and schedules a
//! debounced write to `.painit/graph.json`.

use gpui::{AnyElement, Context, IntoElement, div, prelude::*, px, relative};

use painit_core::graph::{GraphConfig, LocalOptions};

use super::GraphView;
use crate::icons::{IconName, icon};
use crate::theme::{RADIUS_M, RADIUS_S, Theme};

/// A checkbox-like filter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flag {
    Tags,
    Folders,
    Attachments,
    Unresolved,
    Orphans,
    Arrows,
    LocalBacklinks,
    LocalForelinks,
    LocalInterlinks,
}

impl Flag {
    const fn label(self) -> &'static str {
        match self {
            Self::Tags => "Tags",
            Self::Folders => "Folders",
            Self::Attachments => "Attachments",
            Self::Unresolved => "Unresolved links",
            Self::Orphans => "Orphans",
            Self::Arrows => "Arrows",
            Self::LocalBacklinks => "Incoming links",
            Self::LocalForelinks => "Outgoing links",
            Self::LocalInterlinks => "Neighbor links",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Tags => "graph-flag-tags",
            Self::Folders => "graph-flag-folders",
            Self::Attachments => "graph-flag-attachments",
            Self::Unresolved => "graph-flag-unresolved",
            Self::Orphans => "graph-flag-orphans",
            Self::Arrows => "graph-flag-arrows",
            Self::LocalBacklinks => "graph-flag-backlinks",
            Self::LocalForelinks => "graph-flag-forelinks",
            Self::LocalInterlinks => "graph-flag-interlinks",
        }
    }

    fn is_on(self, config: &GraphConfig, local: LocalOptions) -> bool {
        match self {
            Self::Tags => config.show_tags(),
            Self::Folders => config.show_folders(),
            Self::Attachments => config.show_attachments(),
            Self::Unresolved => !config.hide_unresolved(),
            Self::Orphans => config.show_orphans(),
            Self::Arrows => config.show_arrow.unwrap_or(false),
            Self::LocalBacklinks => local.backlinks,
            Self::LocalForelinks => local.forelinks,
            Self::LocalInterlinks => local.interlinks,
        }
    }
}

/// A numeric setting row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slider {
    Depth,
    TextFade,
    NodeSize,
    LineSize,
    Center,
    Repel,
    Link,
    LinkDistance,
}

impl Slider {
    const fn label(self) -> &'static str {
        match self {
            Self::Depth => "Depth",
            Self::TextFade => "Text fade",
            Self::NodeSize => "Node size",
            Self::LineSize => "Link thickness",
            Self::Center => "Center force",
            Self::Repel => "Repel force",
            Self::Link => "Link force",
            Self::LinkDistance => "Link distance",
        }
    }

    /// Minimum, maximum, and step.
    const fn range(self) -> (f32, f32, f32) {
        match self {
            Self::Depth => (1.0, 5.0, 1.0),
            Self::TextFade => (-3.0, 3.0, 0.1),
            Self::NodeSize | Self::LineSize => (0.1, 5.0, 0.1),
            Self::Center | Self::Link => (0.0, 1.0, 0.01),
            Self::Repel => (0.0, 20.0, 0.1),
            Self::LinkDistance => (30.0, 500.0, 1.0),
        }
    }

    fn value(self, config: &GraphConfig, local: LocalOptions) -> f32 {
        match self {
            Self::Depth => f32::from(u16::try_from(local.jumps).unwrap_or(u16::MAX)),
            Self::TextFade => config.text_fade_multiplier.unwrap_or(0.0),
            Self::NodeSize => config.node_size_multiplier.unwrap_or(1.0),
            Self::LineSize => config.line_size_multiplier.unwrap_or(1.0),
            Self::Center => config.center_strength.unwrap_or(0.5),
            Self::Repel => config.repel_strength.unwrap_or(10.0),
            Self::Link => config.link_strength.unwrap_or(1.0),
            Self::LinkDistance => config.link_distance.unwrap_or(250.0),
        }
    }

    fn set(self, config: &mut GraphConfig, local: &mut LocalOptions, value: f32) {
        let slot = match self {
            Self::Depth => {
                local.jumps = match value.round() {
                    value if value <= 1.0 => 1,
                    value if value <= 2.0 => 2,
                    value if value <= 3.0 => 3,
                    value if value <= 4.0 => 4,
                    _ => 5,
                };
                return;
            }
            Self::TextFade => &mut config.text_fade_multiplier,
            Self::NodeSize => &mut config.node_size_multiplier,
            Self::LineSize => &mut config.line_size_multiplier,
            Self::Center => &mut config.center_strength,
            Self::Repel => &mut config.repel_strength,
            Self::Link => &mut config.link_strength,
            Self::LinkDistance => &mut config.link_distance,
        };
        *slot = Some(value);
    }
}

/// Renders the settings panel on the graph's right edge.
pub(super) fn render_panel(
    view: &mut GraphView,
    theme: &Theme,
    cx: &mut Context<GraphView>,
) -> AnyElement {
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(42.0))
        .flex_shrink_0()
        .px(px(14.0))
        .border_b_1()
        .border_color(theme.divider)
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child("Graph settings"),
        )
        .child(
            div()
                .id("graph-settings-close")
                .size(px(24.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(|this, _event, _window, cx| {
                    this.set_panel(super::PanelState::Closed, cx);
                }))
                .child(icon(IconName::X, 14.0, theme.muted)),
        );
    let mut body = div()
        .id("graph-settings-body")
        .flex()
        .flex_col()
        .gap(px(8.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .px(px(14.0))
        .py(px(12.0))
        .text_color(theme.foreground);
    body = body
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.muted)
                .child("Search"),
        )
        .child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_lowest)
                .border_1()
                .border_color(theme.border)
                .child(view.search_input.clone()),
        )
        .child(section_label("Filters", theme));
    for flag in [
        Flag::Tags,
        Flag::Folders,
        Flag::Attachments,
        Flag::Unresolved,
        Flag::Orphans,
    ] {
        body = body.child(view.flag_row(flag, theme, cx));
    }
    body = body
        .child(section_label("Display", theme))
        .child(view.slider_row(Slider::TextFade, theme, cx))
        .child(view.slider_row(Slider::NodeSize, theme, cx))
        .child(view.slider_row(Slider::LineSize, theme, cx))
        .child(view.flag_row(Flag::Arrows, theme, cx))
        .child(section_label("Forces", theme));
    for slider in [
        Slider::Center,
        Slider::Repel,
        Slider::Link,
        Slider::LinkDistance,
    ] {
        body = body.child(view.slider_row(slider, theme, cx));
    }
    body = body
        .child(section_label("Local graph", theme))
        .child(view.slider_row(Slider::Depth, theme, cx));
    for flag in [
        Flag::LocalBacklinks,
        Flag::LocalForelinks,
        Flag::LocalInterlinks,
    ] {
        body = body.child(view.flag_row(flag, theme, cx));
    }
    body = body.child(
        div()
            .id("graph-restore-defaults")
            .mt(px(4.0))
            .w_full()
            .h(px(30.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .text_size(px(11.0))
            .bg(theme.panel_alt)
            .text_color(theme.muted)
            .border_1()
            .border_color(theme.border)
            .hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            .on_click(cx.listener(|this, _event, _window, cx| this.reset_settings(cx)))
            .child("Restore default settings"),
    );
    div()
        .id("graph-settings")
        .absolute()
        .top(px(super::HEADER_HEIGHT))
        .right(px(super::PANEL_MARGIN))
        .bottom(px(super::PANEL_MARGIN))
        .w(px(super::PANEL_WIDTH))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(RADIUS_M))
        .border_1()
        .border_color(theme.border)
        .bg(theme.surface_high)
        .shadow_md()
        .text_color(theme.foreground)
        .child(header)
        .child(body)
        .into_any_element()
}

fn section_label(label: &'static str, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .pt(px(4.0))
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme.outline)
                .child(label),
        )
        .child(div().flex_1().h(px(1.0)).bg(theme.divider))
}

impl GraphView {
    fn flag_row(&self, flag: Flag, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let on = flag.is_on(&self.config, self.local_options);
        div()
            .id(flag.id())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(26.0))
            .px(px(2.0))
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .text_size(px(12.0))
            .text_color(if on { theme.foreground } else { theme.muted })
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.toggle_flag(flag, cx);
            }))
            .child(flag.label())
            .child({
                let track = div()
                    .w(px(30.0))
                    .h(px(16.0))
                    .flex()
                    .flex_shrink_0()
                    .flex_row()
                    .items_center()
                    .rounded_full()
                    .bg(if on {
                        theme.accent
                    } else {
                        theme.surface_lowest
                    })
                    .border_1()
                    .border_color(if on { theme.accent } else { theme.border })
                    .px(px(2.0))
                    .child(div().size(px(10.0)).rounded_full().bg(if on {
                        theme.on_primary
                    } else {
                        theme.muted
                    }));
                if on {
                    track.justify_end()
                } else {
                    track.justify_start()
                }
            })
            .into_any_element()
    }

    fn slider_row(&self, slider: Slider, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let value = slider.value(&self.config, self.local_options);
        let shown = if (value - value.round()).abs() < f32::EPSILON {
            format!("{value:.0}")
        } else {
            format!("{value:.2}")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .py(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .text_size(px(12.0))
                    .text_color(theme.muted)
                    .child(slider.label())
                    .child(div().text_color(theme.foreground).child(shown)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(nudge_button(
                        "−",
                        format!("graph-nudge-{}-minus", slider.label()).into(),
                        theme,
                        cx.listener(move |this, _event, _window, cx| {
                            this.nudge_slider(slider, -1.0, cx);
                        }),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .h(px(5.0))
                            .overflow_hidden()
                            .rounded_full()
                            .bg(theme.surface_lowest)
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(theme.accent)
                                    .w(relative(fraction(slider, value))),
                            ),
                    )
                    .child(nudge_button(
                        "+",
                        format!("graph-nudge-{}-plus", slider.label()).into(),
                        theme,
                        cx.listener(move |this, _event, _window, cx| {
                            this.nudge_slider(slider, 1.0, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn toggle_flag(&mut self, flag: Flag, cx: &mut Context<Self>) {
        match flag {
            Flag::Tags => {
                let on = self.config.show_tags();
                self.config.show_tags = Some(!on);
            }
            Flag::Folders => {
                let on = self.config.show_folders();
                self.config.show_folders = Some(!on);
            }
            Flag::Attachments => {
                let on = self.config.show_attachments();
                self.config.show_attachments = Some(!on);
            }
            Flag::Unresolved => {
                let on = self.config.hide_unresolved();
                self.config.hide_unresolved = Some(!on);
            }
            Flag::Orphans => {
                let on = self.config.show_orphans();
                self.config.show_orphans = Some(!on);
            }
            Flag::Arrows => {
                let on = self.config.show_arrow.unwrap_or(false);
                self.config.show_arrow = Some(!on);
            }
            Flag::LocalBacklinks => self.local_options.backlinks = !self.local_options.backlinks,
            Flag::LocalForelinks => self.local_options.forelinks = !self.local_options.forelinks,
            Flag::LocalInterlinks => {
                self.local_options.interlinks = !self.local_options.interlinks;
            }
        }
        self.rebuild(cx);
        self.schedule_save(cx);
    }

    fn nudge_slider(&mut self, slider: Slider, direction: f32, cx: &mut Context<Self>) {
        let (min, max, step) = slider.range();
        let current = slider.value(&self.config, self.local_options);
        let value = direction.mul_add(step, current).clamp(min, max);
        slider.set(&mut self.config, &mut self.local_options, value);
        self.rebuild(cx);
        self.schedule_save(cx);
    }

    fn reset_settings(&mut self, cx: &mut Context<Self>) {
        self.config = GraphConfig::default();
        self.config.close = Some(!self.panel.is_open());
        self.local_options = LocalOptions::default();
        self.search_input.update(cx, |input, cx| {
            input.load_content("", cx);
        });
        self.rebuild(cx);
        self.schedule_save(cx);
    }
}

fn nudge_button(
    label: &'static str,
    id: gpui::SharedString,
    theme: &Theme,
    handler: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(22.0))
        .h(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_S))
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(theme.foreground)
        .bg(theme.surface_lowest)
        .border_1()
        .border_color(theme.border)
        .hover(|style| style.bg(theme.hover))
        .on_click(handler)
        .child(label)
}

/// Returns where `value` sits on its track, 0 to 1.
fn fraction(slider: Slider, value: f32) -> f32 {
    let (min, max, _) = slider.range();
    ((value - min) / (max - min)).clamp(0.0, 1.0)
}
