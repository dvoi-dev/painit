//! The graph settings panel: filters, local-graph options, display, and forces.
//!
//! Every change rebuilds the graph, restarts the simulation, and schedules a
//! debounced write to `.painit/graph.json`.

use gpui::{
    AnyElement, Bounds, Context, Corners, DispatchPhase, Focusable, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window,
    canvas, div, fill, point, prelude::*, px, size,
};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

    /// Snaps `value` to the row's range and step.
    fn snap(self, value: f32) -> f32 {
        let (min, max, step) = self.range();
        let value = value.clamp(min, max);
        let steps = ((value - min) / step).round();
        steps.mul_add(step, min).clamp(min, max)
    }
}

/// Formats a slider value for the resting label.
fn display_value(value: f32) -> String {
    if (value - value.round()).abs() < f32::EPSILON {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

/// Formats a slider value for typing: no trailing zeros, so `0.50` opens as
/// `0.5`.
fn edit_value(value: f32) -> String {
    let mut text = format!("{value:.2}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Parses a typed number, accepting a decimal comma as well as a point.
fn parse_number(text: &str) -> Option<f32> {
    let normalized = text.trim().replace(',', ".");
    normalized
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
}

/// Returns where `position.x` sits on the track, clamped to 0..1.
fn track_fraction(bounds: Bounds<Pixels>, position: Point<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0.0 {
        return 0.0;
    }
    ((f32::from(position.x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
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
        .cursor_default()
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
        let value_field = if self.editing_slider == Some(slider) {
            div()
                .w(px(60.0))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_lowest)
                .border_1()
                .border_color(theme.border_focus)
                .on_mouse_down_out(cx.listener(|this, _event, _window, cx| {
                    this.commit_value_edit(cx);
                }))
                .child(self.value_input.clone())
                .into_any_element()
        } else {
            div()
                .id(SharedString::from(format!(
                    "graph-value-{}",
                    slider.label()
                )))
                .px(px(4.0))
                .py(px(1.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .text_color(theme.foreground)
                .hover(|style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _event, window, cx| {
                    this.begin_value_edit(slider, window, cx);
                }))
                .child(display_value(value))
                .into_any_element()
        };
        let track = Self::slider_track(slider, theme, cx);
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
                    .child(value_field),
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
                    .child(track)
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

    /// Builds a slider's draggable track: a canvas that paints the filled
    /// fraction and listens for presses, drags, and releases anywhere in the
    /// window while a drag is active.
    fn slider_track(slider: Slider, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let theme = *theme;
        let entity = cx.entity();
        let paint_entity = entity.clone();
        let down_entity = entity.clone();
        let move_entity = entity.clone();
        let finish_entity = entity;
        canvas(
            |bounds, window, _cx| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, cx| {
                // A canvas draws no hitbox cursor of its own: a style set on
                // the element is never read, so record it for this hitbox.
                window.set_cursor_style(gpui::CursorStyle::PointingHand, &hitbox);
                let fraction = {
                    let view = paint_entity.read(cx);
                    let value = slider.value(&view.config, view.local_options);
                    fraction(slider, value)
                };
                let track_height = px(5.0);
                let top = bounds.origin.y + (bounds.size.height - track_height) / 2.0;
                let track = Bounds::new(
                    point(bounds.origin.x, top),
                    size(bounds.size.width, track_height),
                );
                let radius = px(2.5);
                let mut background = fill(track, theme.surface_lowest);
                background.corner_radii = Corners::all(radius);
                window.paint_quad(background);
                if fraction > 0.0 {
                    let filled = Bounds::new(
                        track.origin,
                        size(track.size.width * fraction, track.size.height),
                    );
                    let mut quad = fill(filled, theme.accent);
                    quad.corner_radii = Corners::all(radius);
                    window.paint_quad(quad);
                }
                let target = hitbox.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && target.is_hovered(window)
                    {
                        let fraction = track_fraction(bounds, event.position);
                        down_entity.update(cx, |view, cx| {
                            view.begin_slider_drag(slider, fraction, cx);
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    move_entity.update(cx, |view, cx| {
                        if view.slider_drag == Some(slider) {
                            let fraction = track_fraction(bounds, event.position);
                            view.set_slider_fraction(slider, fraction, cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        finish_entity.update(cx, Self::end_slider_drag);
                    }
                });
            },
        )
        .flex_1()
        .h(px(16.0))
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
        let (_, _, step) = slider.range();
        let current = slider.value(&self.config, self.local_options);
        self.apply_slider_value(slider, direction.mul_add(step, current), cx);
        self.schedule_save(cx);
    }

    /// Sets a slider to `value`, snapped to its step and rebuilt into the
    /// graph. Saving is left to the caller.
    fn apply_slider_value(&mut self, slider: Slider, value: f32, cx: &mut Context<Self>) {
        let snapped = slider.snap(value);
        let current = slider.value(&self.config, self.local_options);
        if (current - snapped).abs() > f32::EPSILON {
            slider.set(&mut self.config, &mut self.local_options, snapped);
            self.rebuild(cx);
        }
    }

    /// Opens the numeric field for `slider`, its current value selected.
    fn begin_value_edit(&mut self, slider: Slider, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_slider.is_some() {
            self.commit_value_edit(cx);
        }
        self.pending_focus = false;
        let text = edit_value(slider.value(&self.config, self.local_options));
        self.editing_slider = Some(slider);
        self.value_input.update(cx, |input, cx| {
            input.load_content(text, cx);
            input.select_all_text(cx);
        });
        let handle = self.value_input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Commits the open numeric field, if any, and refocuses the graph.
    pub(super) fn commit_value_edit(&mut self, cx: &mut Context<Self>) {
        let Some(slider) = self.editing_slider.take() else {
            return;
        };
        let text = self.value_input.read(cx).content().to_owned();
        if let Some(value) = parse_number(&text) {
            self.apply_slider_value(slider, value, cx);
            self.schedule_save(cx);
        }
        self.pending_focus = true;
        cx.notify();
    }

    /// Closes the open numeric field without taking its text.
    pub(super) fn cancel_value_edit(&mut self, cx: &mut Context<Self>) {
        let was_editing = self.editing_slider.take().is_some();
        let was_dragging = self.slider_drag.take().is_some();
        if was_editing {
            self.pending_focus = true;
            cx.notify();
        }
        if was_dragging {
            self.schedule_save(cx);
        }
    }

    /// Starts dragging `slider` at `fraction` of its track.
    fn begin_slider_drag(&mut self, slider: Slider, fraction: f32, cx: &mut Context<Self>) {
        if self.editing_slider.is_some() {
            self.commit_value_edit(cx);
        }
        self.slider_drag = Some(slider);
        self.set_slider_fraction(slider, fraction, cx);
    }

    /// Moves a dragged slider to `fraction` of its track.
    fn set_slider_fraction(&mut self, slider: Slider, fraction: f32, cx: &mut Context<Self>) {
        let (min, max, _) = slider.range();
        let value = fraction.mul_add(max - min, min);
        self.apply_slider_value(slider, value, cx);
    }

    /// Ends a drag and schedules the write to `graph.json`.
    fn end_slider_drag(&mut self, cx: &mut Context<Self>) {
        if self.slider_drag.take().is_some() {
            self.schedule_save(cx);
        }
    }

    fn reset_settings(&mut self, cx: &mut Context<Self>) {
        self.editing_slider = None;
        self.slider_drag = None;
        self.pending_focus = true;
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

#[cfg(test)]
mod tests {
    use super::{Slider, display_value, edit_value, fraction, parse_number, track_fraction};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn typed_numbers_accept_a_point_or_a_comma_and_reject_junk() {
        assert!(parse_number("0.5").is_some_and(|value| (value - 0.5).abs() < 1e-6));
        assert!(parse_number(" 0,5 ").is_some_and(|value| (value - 0.5).abs() < 1e-6));
        assert!(parse_number("12").is_some_and(|value| (value - 12.0).abs() < 1e-6));
        assert_eq!(parse_number("abc"), None);
        assert_eq!(parse_number(""), None);
        assert_eq!(parse_number("inf"), None);
    }

    #[test]
    fn values_format_for_editing_and_for_the_label() {
        assert_eq!(edit_value(0.5), "0.5");
        assert_eq!(edit_value(10.0), "10");
        assert_eq!(edit_value(-3.0), "-3");
        assert_eq!(edit_value(0.25), "0.25");
        assert_eq!(display_value(0.5), "0.50");
        assert_eq!(display_value(10.0), "10");
    }

    #[test]
    fn slider_values_snap_to_their_range_and_step() {
        assert!((Slider::Center.snap(0.5123) - 0.51).abs() < 1e-6);
        assert!((Slider::Depth.snap(3.4) - 3.0).abs() < 1e-6);
        assert!((Slider::Depth.snap(3.6) - 4.0).abs() < 1e-6);
        assert!((Slider::LinkDistance.snap(9999.0) - 500.0).abs() < 1e-6);
        assert!((Slider::Repel.snap(-5.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn a_track_fraction_maps_pixels_between_the_ends_and_clamps() {
        let bounds = Bounds::new(point(px(100.0), px(0.0)), size(px(200.0), px(16.0)));
        assert!((track_fraction(bounds, point(px(200.0), px(8.0))) - 0.5).abs() < 1e-6);
        assert!(track_fraction(bounds, point(px(50.0), px(8.0))) < 1e-6);
        assert!((track_fraction(bounds, point(px(500.0), px(8.0))) - 1.0).abs() < 1e-6);
        assert!((fraction(Slider::Center, 0.25) - 0.25).abs() < 1e-6);
    }
}
