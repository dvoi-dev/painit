//! GPUI renderer for host-defined declarative plugin UI trees.
//!
//! Plugins emit `dvoix_core::DeclarativeUiNode` values and never see GPUI
//! types. This module translates those primitives into themed GPUI views and
//! routes button presses, list selections, and text input changes back to the
//! plugin host through [`DeclarativeCallbacks`].

use std::rc::Rc;

use dvoix_core::{
    ButtonState, CommandId, DeclarativeUiNode, ListStyle, StackDirection, TextRole, UiEvent,
};
use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
    px,
};

use crate::theme::Theme;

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

/// Renders a declarative UI tree.
#[must_use]
pub fn render_node(
    node: &DeclarativeUiNode,
    theme: &Theme,
    callbacks: &DeclarativeCallbacks,
) -> AnyElement {
    match node {
        DeclarativeUiNode::Text { text, role } => {
            let (size, weight, color) = match role {
                TextRole::Body => (15.0, FontWeight::NORMAL, theme.foreground),
                TextRole::Heading => (18.0, FontWeight::BOLD, theme.heading),
                TextRole::Caption => (12.0, FontWeight::NORMAL, theme.muted),
                TextRole::Code => (13.0, FontWeight::NORMAL, theme.code),
            };
            let mut element = div()
                .text_size(px(size))
                .font_weight(weight)
                .text_color(color)
                .child(SharedString::from(text.clone()));
            if *role == TextRole::Code {
                element = element.font_family("monospace").bg(theme.panel).px(px(4.0));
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
                .children(
                    children
                        .iter()
                        .map(|child| render_node(child, theme, callbacks)),
                )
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
                        .cursor_pointer()
                        .on_click(move |_event, _window, cx| {
                            (event_callbacks.on_event)(UiEvent::ListItemSelected { index }, cx);
                        })
                        .child(
                            div()
                                .w(px(18.0))
                                .flex_none()
                                .text_color(theme.accent)
                                .child(bullet),
                        )
                        .child(render_node(item, theme, callbacks))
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
                        .text_size(px(12.0))
                        .text_color(theme.muted)
                        .child(SharedString::from(label.clone())),
                );
            }
            container
                .child((callbacks.render_input)(id, value, placeholder.as_deref()))
                .into_any_element()
        }
        DeclarativeUiNode::Table { columns, rows } => {
            let mut table = div().flex().flex_col().gap(px(2.0));
            let header =
                columns
                    .iter()
                    .fold(div().flex().flex_row().gap(px(8.0)), |row, column| {
                        row.child(
                            div()
                                .flex_1()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted)
                                .child(SharedString::from(column.clone())),
                        )
                    });
            table = table.child(header);
            for row_values in rows {
                let row =
                    row_values
                        .iter()
                        .fold(div().flex().flex_row().gap(px(8.0)), |row, cell| {
                            row.child(
                                div()
                                    .flex_1()
                                    .text_color(theme.foreground)
                                    .child(SharedString::from(cell.clone())),
                            )
                        });
                table = table.child(row);
            }
            table.into_any_element()
        }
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
            .rounded_md()
            .bg(theme.panel)
            .text_color(theme.muted)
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
                .rounded_md()
                .bg(theme.panel)
                .border_1()
                .border_color(theme.border)
                .text_color(theme.accent)
                .cursor_pointer()
                .hover(|style| style.bg(theme.selection))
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

    use dvoix_core::{CommandId, DeclarativeUiNode, StackDirection, TextRole};
    use gpui::IntoElement;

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
                    state: dvoix_core::ButtonState::Enabled,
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
