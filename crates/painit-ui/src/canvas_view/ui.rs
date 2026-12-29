use super::{
    AnyElement, CONTROL_BUTTON, CONTROL_GAP, CONTROL_MARGIN, CanvasView, Color, Context, EditMode,
    FONT_UI_SMALL, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement,
    PromptKind, RADIUS_L, RADIUS_M, RADIUS_S, Rect, SnapTarget, StatefulInteractiveElement, Styled,
    Theme, WheelBehavior, Window, div, px,
};

/// Size and spacing of the colour palette's swatches.
const PALETTE_SWATCH: f32 = 18.0;
const PALETTE_GAP: f32 = 6.0;
const PALETTE_PAD: f32 = 6.0;
const PALETTE_COUNT: usize = 7;

/// Whether a choice button is the current value of its setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChoiceState {
    Active,
    Idle,
}

/// A compact button in the canvas controls.
fn control_button(
    label: &'static str,
    id: &'static str,
    theme: Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(CONTROL_BUTTON))
        .px(px(6.0))
        .h(px(CONTROL_BUTTON))
        .rounded(px(RADIUS_S))
        .cursor_pointer()
        .text_color(theme.foreground)
        .text_size(px(FONT_UI_SMALL))
        .hover(|style| style.bg(theme.hover))
        .child(label)
}

/// A small rounded choice button; [`ChoiceState::Active`] gives it the accent container.
fn choice_button(
    label: &'static str,
    id: &'static str,
    state: ChoiceState,
    theme: Theme,
) -> gpui::Stateful<gpui::Div> {
    let active = state == ChoiceState::Active;
    let mut button = div()
        .id(id)
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(RADIUS_S))
        .cursor_pointer()
        .text_size(px(FONT_UI_SMALL))
        .text_color(if active {
            theme.on_primary_container
        } else {
            theme.foreground
        })
        .child(label);
    if active {
        button = button.bg(theme.primary_container);
    } else {
        button = button.hover(|style| style.bg(theme.hover));
    }
    button
}

/// One settings row: a label at the left and a control at the right.
fn settings_row(label: &'static str, control: AnyElement, theme: Theme) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.foreground)
                .child(label),
        )
        .child(control)
}

impl CanvasView {
    /// The base of a panel floating over the board. A press on it stays off
    /// the board, finishes any card edit, and leaves the keyboard with the
    /// canvas.
    fn chrome(cx: &mut Context<Self>) -> gpui::Div {
        let press =
            |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                this.close_editor(cx);
                window.focus(&this.focus, cx);
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            };
        div()
            .on_mouse_down(MouseButton::Left, cx.listener(press))
            .on_mouse_down(MouseButton::Middle, cx.listener(press))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .cursor_default()
    }

    pub(super) fn render_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut column = Self::chrome(cx)
            .absolute()
            .top(px(CONTROL_MARGIN))
            .right(px(CONTROL_MARGIN))
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(px(CONTROL_GAP))
            .child(
                control_button("+", "canvas-zoom-in", theme)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_in(cx))),
            )
            .child(
                control_button("−", "canvas-zoom-out", theme)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_out(cx))),
            )
            .child(
                control_button("Fit", "canvas-fit", theme)
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_to_fit(cx))),
            );
        if self.editable() {
            column = column
                .child(
                    control_button("Undo", "canvas-undo", theme)
                        .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                )
                .child(
                    control_button("Redo", "canvas-redo", theme)
                        .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                );
            if !self.scene.selection.is_empty() {
                column = column.child(
                    control_button("Color", "canvas-color", theme)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_palette(cx))),
                );
            }
        }
        column
            .child(
                control_button("Settings", "canvas-settings", theme)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
            )
            .into_any_element()
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let button = |label: &'static str, id: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .text_color(theme.foreground)
                .text_size(px(FONT_UI_SMALL))
                .hover(|style| style.bg(theme.hover))
                .child(label)
        };
        let mut bar = Self::chrome(cx)
            .absolute()
            .top(px(CONTROL_MARGIN))
            .left(px(CONTROL_MARGIN))
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(CONTROL_GAP));
        if self.editable() {
            bar = bar
                .child(button("Text", "canvas-add-text").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.add_text_at_center(cx);
                        if this.editing.is_some() {
                            this.focus_editor(window, cx);
                        }
                    },
                )))
                .child(button("Note", "canvas-add-note").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.open_prompt(PromptKind::File, window, cx);
                    },
                )))
                .child(button("Link", "canvas-add-link").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.open_prompt(PromptKind::Link, window, cx);
                    },
                )));
        } else {
            bar = bar.child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.panel_alt)
                    .text_color(theme.muted)
                    .text_size(px(FONT_UI_SMALL))
                    .child("Read-only"),
            );
        }
        bar.children(self.status.as_ref().map(|status| {
            div()
                .ml(px(4.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .bg(theme.panel_alt)
                .text_color(theme.muted)
                .text_size(px(FONT_UI_SMALL))
                .child(status.clone())
        }))
        .into_any_element()
    }

    /// The quick settings popover: wheel behavior, zoom threshold, snapping,
    /// and the per-view read-only toggle.
    pub(super) fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings_open {
            return None;
        }
        let theme = self.theme;
        let options = self.options();
        let wheel = settings_row(
            "Wheel behavior",
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    choice_button(
                        "Pan",
                        "canvas-wheel-pan",
                        if options.wheel == WheelBehavior::Pan {
                            ChoiceState::Active
                        } else {
                            ChoiceState::Idle
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_wheel_behavior(WheelBehavior::Pan, cx);
                    })),
                )
                .child(
                    choice_button(
                        "Zoom",
                        "canvas-wheel-zoom",
                        if options.wheel == WheelBehavior::Zoom {
                            ChoiceState::Active
                        } else {
                            ChoiceState::Idle
                        },
                        theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_wheel_behavior(WheelBehavior::Zoom, cx);
                    })),
                )
                .into_any_element(),
            theme,
        );
        let threshold = settings_row(
            "Zoom threshold",
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    choice_button("−", "canvas-zoom-breakpoint-down", ChoiceState::Idle, theme)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_zoom_breakpoint(-1.0, cx);
                        })),
                )
                .child(
                    div()
                        .min_w(px(34.0))
                        .text_center()
                        .text_size(px(FONT_UI_SMALL))
                        .text_color(theme.foreground)
                        .child(format!("{:.1}", options.zoom_breakpoint)),
                )
                .child(
                    choice_button("+", "canvas-zoom-breakpoint-up", ChoiceState::Idle, theme)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.step_zoom_breakpoint(1.0, cx);
                        })),
                )
                .into_any_element(),
            theme,
        );
        let snap_grid = settings_row(
            "Snap to grid",
            choice_button(
                if options.snap_to_grid { "✓" } else { " " },
                "canvas-snap-grid",
                if options.snap_to_grid {
                    ChoiceState::Active
                } else {
                    ChoiceState::Idle
                },
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_snap(SnapTarget::Grid, cx);
            }))
            .into_any_element(),
            theme,
        );
        let snap_objects = settings_row(
            "Snap to objects",
            choice_button(
                if options.snap_to_objects { "✓" } else { " " },
                "canvas-snap-objects",
                if options.snap_to_objects {
                    ChoiceState::Active
                } else {
                    ChoiceState::Idle
                },
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_snap(SnapTarget::Objects, cx);
            }))
            .into_any_element(),
            theme,
        );
        let read_only_toggle = settings_row(
            "Read-only",
            choice_button(
                if self.read_only { "✓" } else { " " },
                "canvas-read-only",
                if self.read_only {
                    ChoiceState::Active
                } else {
                    ChoiceState::Idle
                },
                theme,
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_read_only(cx)))
            .into_any_element(),
            theme,
        );
        Some(
            Self::chrome(cx)
                .id("canvas-settings-panel")
                .absolute()
                .top(px(CONTROL_MARGIN))
                .right(px(CONTROL_MARGIN + CONTROL_BUTTON + 16.0))
                .w(px(260.0))
                .p(px(12.0))
                .rounded(px(RADIUS_M))
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.border)
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(theme.foreground)
                                .child("Canvas settings"),
                        )
                        .child(
                            choice_button("×", "canvas-settings-close", ChoiceState::Idle, theme)
                                .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                        ),
                )
                .child(wheel)
                .child(threshold)
                .child(snap_grid)
                .child(snap_objects)
                .child(read_only_toggle)
                .into_any_element(),
        )
    }

    /// The row of colour swatches above the current selection.
    pub(super) fn render_color_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.palette_open || !self.editable() || self.scene.selection.is_empty() {
            return None;
        }
        let theme = self.theme;
        let colors: Vec<Color> = self
            .scene
            .selection
            .nodes
            .iter()
            .filter_map(|id| self.scene.node(id))
            .map(|node| Color::parse(node.color.as_deref()))
            .chain(
                self.scene
                    .selection
                    .edges
                    .iter()
                    .filter_map(|id| self.scene.edge(id))
                    .map(|edge| Color::parse(edge.color.as_deref())),
            )
            .collect();
        let active = colors
            .first()
            .copied()
            .filter(|first| colors.iter().all(|color| color == first));
        let swatches = (PALETTE_COUNT as f32)
            .mul_add(PALETTE_SWATCH, ((PALETTE_COUNT - 1) as f32) * PALETTE_GAP);
        let width = PALETTE_PAD.mul_add(2.0, swatches);
        let height = PALETTE_PAD.mul_add(2.0, PALETTE_SWATCH);
        let (view_width, _) = self.size();
        let (left, top) = self.scene.selection_bounds().map_or_else(
            || ((view_width / 2.0 - f64::from(width) / 2.0).max(8.0), 56.0),
            |rect| {
                let screen = self.screen_rect(&rect);
                (
                    (screen.x + screen.width / 2.0 - f64::from(width) / 2.0)
                        .clamp(8.0, (view_width - f64::from(width) - 8.0).max(8.0)),
                    (screen.y - f64::from(height) - 10.0).max(8.0),
                )
            },
        );
        let swatch = |index: usize, color: Color, cx: &mut Context<Self>| {
            let fill = Self::color_value(color, theme).unwrap_or(theme.border);
            div()
                .id(gpui::SharedString::from(format!("canvas-swatch-{index}")))
                .debug_selector(move || format!("canvas-swatch-{index}"))
                .w(px(PALETTE_SWATCH))
                .h(px(PALETTE_SWATCH))
                .rounded_full()
                .cursor_pointer()
                .bg(fill)
                .border_2()
                .border_color(if active == Some(color) {
                    theme.foreground
                } else {
                    theme.background
                })
                .hover(move |style| style.border_color(fill))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_selection_color(color, cx);
                }))
        };
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(PALETTE_GAP))
            .p(px(PALETTE_PAD));
        row = row.child(swatch(0, Color::Default, cx));
        for preset in 1..=6u8 {
            row = row.child(swatch(usize::from(preset), Color::Preset(preset), cx));
        }
        Some(
            Self::chrome(cx)
                .id("canvas-color-palette")
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .child(row)
                .into_any_element(),
        )
    }

    pub(super) fn render_editor(&self) -> Option<AnyElement> {
        let mode = self.editing.as_ref()?;
        let node = self.scene.node(mode.id())?;
        let frame = self.viewport.rect_to_screen(Rect::of(node), self.size());
        let (left, top, width, height) = match mode {
            EditMode::Text(_) => (
                frame.x + 6.0,
                frame.y + 6.0,
                (frame.width - 12.0).max(20.0),
                (frame.height - 12.0).max(20.0),
            ),
            EditMode::GroupLabel(_) => (frame.x, frame.y - 38.0, frame.width.max(140.0), 32.0),
        };
        Some(
            div()
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .w(px(width as f32))
                .h(px(height as f32))
                .px(px(6.0))
                .py(px(4.0))
                .overflow_hidden()
                // The editor handles its own presses and wheel.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .rounded(px(RADIUS_S))
                .bg(self.theme.surface_lowest)
                .border_1()
                .border_color(self.theme.border)
                .cursor_text()
                .child(self.editor.clone())
                .into_any_element(),
        )
    }

    pub(super) fn render_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_prompt(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .flex()
                .items_center()
                .justify_center()
                .bg(self.theme.surface_lowest.opacity(0.63))
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(400.0))
                        .p(px(16.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .rounded(px(RADIUS_L))
                        .bg(self.theme.surface_high)
                        .border_1()
                        .border_color(self.theme.border)
                        .shadow_lg()
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(self.theme.muted)
                                .child(match prompt.kind {
                                    PromptKind::File => "File to embed",
                                    PromptKind::Link => "URL to link",
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(RADIUS_S))
                                .bg(self.theme.surface_lowest)
                                .border_1()
                                .border_color(self.theme.border)
                                .child(prompt.input.clone()),
                        ),
                )
                .into_any_element(),
        )
    }
}
