//! Buttons, inputs and cards used all over the workspace view.

use super::{
    AnyElement, App, ButtonTone, ClickEvent, ElementId, FONT_UI_SMALL, FluentBuilder, IconName,
    InteractiveElement, IntoElement, OnOff, ParentElement, RADIUS_L, RADIUS_S, Role, SharedString,
    StatefulInteractiveElement, Styled, TabState, Window, WorkspaceView, div, icon, px,
};

impl WorkspaceView {
    // ------------------------------------------------------------------
    // Session and vault flow
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Rendering helpers
    // ------------------------------------------------------------------

    pub(super) fn action_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        self.styled_button(id, label, ButtonTone::Ghost, handler)
    }

    pub(super) fn styled_button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        tone: ButtonTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let label = label.into();
        self.styled_button_labeled(id, label.clone(), label, tone, handler)
    }

    /// Like [`Self::styled_button`], with a separate accessible name for a
    /// button whose visible text is a symbol.
    pub(super) fn styled_button_labeled(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        a11y_label: impl Into<SharedString>,
        tone: ButtonTone,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let label: SharedString = label.into();
        let button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(a11y_label)
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
            .flex_shrink_0()
            .whitespace_nowrap()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .on_click(handler)
            .child(label);
        match tone {
            ButtonTone::Ghost => button
                .text_color(theme.muted)
                .hover(|style| style.bg(theme.hover).text_color(theme.foreground)),
            ButtonTone::Secondary => button
                .bg(theme.panel_alt)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.foreground)
                .hover(|style| {
                    style
                        .bg(theme.surface_highest)
                        .border_color(theme.border_focus)
                        .text_color(theme.foreground)
                }),
            ButtonTone::Primary => button
                .bg(theme.accent)
                .text_color(theme.on_primary)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .hover(|style| style.bg(theme.accent_hover).text_color(theme.on_primary)),
            ButtonTone::Danger => button
                .bg(theme.danger)
                .text_color(theme.on_danger)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .hover(|style| style.bg(theme.danger.opacity(0.86))),
            ButtonTone::Active => button
                .bg(theme.secondary_container)
                .border_1()
                .border_color(theme.border_focus)
                .text_color(theme.primary)
                .font_weight(gpui::FontWeight::MEDIUM)
                .hover(|style| {
                    style
                        .bg(theme.surface_highest)
                        .border_color(theme.border_focus)
                        .text_color(theme.primary)
                }),
        }
        .into_any_element()
    }

    pub(super) fn recessed_input_well(&self, input: impl IntoElement) -> AnyElement {
        let theme = self.theme;
        div()
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(RADIUS_S))
            .bg(theme.surface_lowest)
            .border_1()
            .border_color(theme.border)
            .hover(|style| style.border_color(theme.border_focus))
            .child(input)
            .into_any_element()
    }

    pub(super) fn style_modal_card<E: Styled>(&self, card: E, width: f32) -> E {
        let theme = self.theme;
        card.flex()
            .flex_col()
            .w(px(width))
            .rounded(px(RADIUS_L))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
    }

    /// A modal card exposed as an accessible dialog with a stable name.
    pub(super) fn dialog_card(
        &self,
        id: &'static str,
        label: &'static str,
        width: f32,
    ) -> gpui::Stateful<gpui::Div> {
        self.style_modal_card(div().id(id).role(Role::Dialog).aria_label(label), width)
    }

    pub(super) fn render_toggle_switch(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        state: OnOff,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let enabled = state.is_on();
        let mut pill = div()
            .id(id)
            .role(Role::Switch)
            .aria_label(label)
            .aria_toggled(if enabled {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .focusable()
            .tab_stop(true)
            .focus_visible(crate::a11y::focus_ring(theme))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .w(px(38.0))
            .h(px(20.0))
            .px(px(2.0))
            .rounded_full()
            .border_1()
            .cursor_pointer()
            .on_click(handler);
        let thumb = div().size(px(14.0)).rounded_full().bg(if enabled {
            theme.on_primary
        } else {
            theme.muted
        });
        if enabled {
            pill = pill
                .justify_end()
                .bg(theme.accent)
                .border_color(theme.accent)
                .hover(|style| {
                    style
                        .bg(theme.accent_hover)
                        .border_color(theme.accent_hover)
                })
                .child(thumb);
        } else {
            pill = pill
                .justify_start()
                .bg(theme.surface_lowest)
                .border_color(theme.border)
                .hover(|style| style.bg(theme.panel_alt).border_color(theme.border_focus))
                .child(thumb);
        }
        pill.into_any_element()
    }

    pub(super) fn rail_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        let color = if active { theme.primary } else { theme.outline };
        let label = crate::a11y::rail_label(id);
        let mut button = div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(active)
            .when(self.background_controls_focusable(), |button| {
                button
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
            })
            .relative()
            .w_full()
            .h(px(34.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(handler);
        if active {
            button = button
                .bg(theme.hover)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(7.0))
                        .bottom(px(7.0))
                        .w(px(2.0))
                        .rounded(px(1.0))
                        .bg(theme.accent),
                )
                .child(icon(icon_name, 16.0, color));
        } else {
            button = button
                .hover(|style| style.bg(theme.hover))
                .child(icon(icon_name, 16.0, color));
        }
        button.into_any_element()
    }

    pub(super) fn sidebar_tab_button(
        &self,
        id: &'static str,
        icon_name: IconName,
        state: TabState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state == TabState::Active;
        let color = if active { theme.primary } else { theme.muted };
        let label = crate::a11y::sidebar_tab_label(id);
        let mut button = div()
            .id(id)
            .role(Role::Tab)
            .aria_label(label)
            .aria_selected(active)
            .when(self.background_controls_focusable(), |button| {
                button
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(crate::a11y::focus_ring(theme))
            })
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.0))
            .rounded(px(RADIUS_S))
            .border_1()
            .cursor_pointer()
            .on_click(handler)
            .child(icon(icon_name, 16.0, color));
        if active {
            button = button
                .bg(theme.secondary_container)
                .border_color(theme.border);
        } else {
            button = button
                .border_color(gpui::transparent_black())
                .hover(|style| style.bg(theme.hover));
        }
        button.into_any_element()
    }
}
