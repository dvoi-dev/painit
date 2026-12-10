//! GPUI renderer for host-defined declarative plugin UI trees.
//!
//! Plugins emit `painit_core::DeclarativeUiNode` values and never see GPUI
//! types. This module translates those primitives into themed GPUI views and
//! routes button presses, list selections, and text input changes back to the
//! plugin host through [`DeclarativeCallbacks`].

use std::rc::Rc;

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
    px,
};
use painit_core::{
    ButtonState, CommandId, DeclarativeUiNode, ListStyle, StackDirection, TextRole, UiEvent,
};

use crate::theme::{
    FONT_TEXT, FONT_UI_MEDIUM, FONT_UI_SMALL, FONT_UI_SMALLER, RADIUS_M, RADIUS_S, Theme,
};

/// Host callbacks used while rendering a plugin panel.
#[derive(Clone)]
pub struct DeclarativeCallbacks {
    /// Dispatches a UI event to the plugin host.
    pub on_event: Rc<dyn Fn(UiEvent, &mut App)>,
    /// Renders a text input identified by `(id, value, placeholder)`.
    pub render_input: Rc<dyn Fn(&str, &str, Option<&str>) -> AnyElement>,
}

impl std::fmt::Debug for DeclarativeCallbacks {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeclarativeCallbacks")
            .finish_non_exhaustive()
    }
}

/// Whether [`render_node_with_depth`] is rendering the top-level plugin card or a child node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeDepth {
    Root,
    Child,
}

/// Renders a declarative UI tree.
#[must_use]
pub fn render_node(
    node: &DeclarativeUiNode,
    theme: &Theme,
    callbacks: &DeclarativeCallbacks,
) -> AnyElement {
    render_node_with_depth(node, theme, callbacks, NodeDepth::Root)
}

fn render_node_with_depth(
    node: &DeclarativeUiNode,
    theme: &Theme,
    callbacks: &DeclarativeCallbacks,
    depth: NodeDepth,
) -> AnyElement {
    let inner =
        match node {
            DeclarativeUiNode::Text { text, role } => {
                let (size, weight, color) = match role {
                    TextRole::Body => (FONT_UI_MEDIUM, FontWeight::NORMAL, theme.foreground),
                    TextRole::Heading => (FONT_TEXT * 1.188, FontWeight::BOLD, theme.heading),
                    TextRole::Caption => (FONT_UI_SMALLER, FontWeight::NORMAL, theme.muted),
                    TextRole::Code => (FONT_UI_SMALL, FontWeight::NORMAL, theme.code),
                };
                let mut element = div()
                    .text_size(px(size))
                    .font_weight(weight)
                    .text_color(color)
                    .child(SharedString::from(text.clone()));
                if *role == TextRole::Code {
                    element = element
                        .font_family(crate::fonts::mono())
                        .bg(theme.surface_lowest)
                        .px(px(4.0))
                        .rounded(px(RADIUS_S));
                }
                element.into_any_element()
            }
            DeclarativeUiNode::Stack {
                direction,
                children,
            } => {
                let mut container = div().gap(px(6.0));
                container = match direction {
                    StackDirection::Horizontal => container.flex().flex_row().items_center(),
                    StackDirection::Vertical => container.flex().flex_col(),
                };
                container
                    .children(children.iter().map(|child| {
                        render_node_with_depth(child, theme, callbacks, NodeDepth::Child)
                    }))
                    .into_any_element()
            }
            DeclarativeUiNode::List { items, style } => {
                let numbered = *style == ListStyle::Ordered;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .children(items.iter().enumerate().map(|(index, item)| {
                        let bullet = if numbered {
                            format!("{}.", index.saturating_add(1))
                        } else {
                            "•".to_owned()
                        };
                        let event_callbacks = callbacks.clone();
                        div()
                            .id(SharedString::from(format!("declarative-list-{index}")))
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .items_start()
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(RADIUS_S))
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.hover))
                            .on_click(move |_event, _window, cx| {
                                (event_callbacks.on_event)(UiEvent::ListItemSelected { index }, cx);
                            })
                            .child(
                                div()
                                    .w(px(18.0))
                                    .flex_none()
                                    .text_color(theme.primary)
                                    .child(bullet),
                            )
                            .child(render_node_with_depth(
                                item,
                                theme,
                                callbacks,
                                NodeDepth::Child,
                            ))
                            .into_any_element()
                    }))
                    .into_any_element()
            }
            DeclarativeUiNode::Button {
                label,
                action,
                state,
            } => render_button(label, action, *state, theme, callbacks),
            DeclarativeUiNode::TextInput {
                id,
                label,
                value,
                placeholder,
            } => {
                let mut container = div().flex().flex_col().gap(px(3.0));
                if let Some(label) = label {
                    container = container.child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(SharedString::from(label.clone())),
                    );
                }
                container
                    .child((callbacks.render_input)(id, value, placeholder.as_deref()))
                    .into_any_element()
            }
            DeclarativeUiNode::Table { columns, rows } => {
                let mut table = div()
                    .flex()
                    .flex_col()
                    .rounded(px(RADIUS_M))
                    .overflow_hidden()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel);
                let header = columns.iter().fold(
                    div()
                        .flex()
                        .flex_row()
                        .bg(theme.surface_high)
                        .border_b_1()
                        .border_color(theme.divider),
                    |row, column| {
                        row.child(
                            div()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(5.0))
                                .text_size(px(FONT_UI_SMALLER))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted)
                                .child(SharedString::from(column.clone())),
                        )
                    },
                );
                table = table.child(header);
                for (row_index, row_values) in rows.iter().enumerate() {
                    let mut row = div()
                        .id(SharedString::from(format!(
                            "declarative-table-row-{row_index}"
                        )))
                        .flex()
                        .flex_row()
                        .hover(|style| style.bg(theme.hover));
                    if row_index > 0 {
                        row = row.border_t_1().border_color(theme.border);
                    }
                    for cell in row_values {
                        row = row.child(
                            div()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(5.0))
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(theme.foreground)
                                .child(SharedString::from(cell.clone())),
                        );
                    }
                    table = table.child(row);
                }
                table.into_any_element()
            }
        };
    if depth == NodeDepth::Root {
        div()
            .p(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.panel_alt)
            .border_1()
            .border_color(theme.border)
            .child(inner)
            .into_any_element()
    } else {
        inner
    }
}

/// Renders a button and wires its command to the plugin host.
fn render_button(
    label: &str,
    action: &CommandId,
    state: ButtonState,
    theme: &Theme,
    callbacks: &DeclarativeCallbacks,
) -> AnyElement {
    match state {
        ButtonState::Disabled => div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .text_color(theme.faint)
            .text_size(px(FONT_UI_SMALL))
            .child(SharedString::from(label.to_owned()))
            .into_any_element(),
        ButtonState::Enabled => {
            let event_callbacks = callbacks.clone();
            let command = action.clone();
            div()
                .id(SharedString::from(format!(
                    "declarative-button-{}",
                    command.as_str()
                )))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .bg(theme.surface_high)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.primary)
                .text_size(px(FONT_UI_SMALL))
                .cursor_pointer()
                .hover(|style| {
                    style
                        .bg(theme.hover)
                        .border_color(theme.outline)
                        .text_color(theme.accent)
                })
                .on_click(move |_event, _window, cx| {
                    (event_callbacks.on_event)(
                        UiEvent::ButtonPressed {
                            action: command.clone(),
                        },
                        cx,
                    );
                })
                .child(SharedString::from(label.to_owned()))
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::IntoElement;
    use painit_core::{CommandId, DeclarativeUiNode, StackDirection, TextRole};

    use super::{DeclarativeCallbacks, render_node};
    use crate::theme::Theme;

    #[test]
    fn valid_tree_renders_without_panicking() {
        let node = DeclarativeUiNode::Stack {
            direction: StackDirection::Vertical,
            children: vec![
                DeclarativeUiNode::Text {
                    text: "Backlinks".to_owned(),
                    role: TextRole::Heading,
                },
                DeclarativeUiNode::Button {
                    label: "Open".to_owned(),
                    action: CommandId::new("demo:open").expect("valid command"),
                    state: painit_core::ButtonState::Enabled,
                },
            ],
        };
        let callbacks = DeclarativeCallbacks {
            on_event: Rc::new(|_event, _app| {}),
            render_input: Rc::new(|_id, _value, _placeholder| gpui::div().into_any_element()),
        };
        let _element = render_node(&node, &Theme::default(), &callbacks);
    }
}
