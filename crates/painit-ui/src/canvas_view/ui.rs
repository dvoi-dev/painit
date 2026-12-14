use super::{
    AnyElement, CONTROL_BUTTON, CONTROL_GAP, CONTROL_MARGIN, CanvasView, Context, EditMode,
    FONT_UI_SMALL, InteractiveElement, IntoElement, ParentElement, PromptKind, RADIUS_L, RADIUS_M,
    RADIUS_S, Rect, StatefulInteractiveElement, Styled, div, px,
};

impl CanvasView {
    pub(super) fn render_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let button = |label: &'static str, id: &'static str| {
            div()
                .id(id)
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
        };
        div()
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
            .children([
                button("+", "canvas-zoom-in")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_in(cx))),
                button("−", "canvas-zoom-out")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_out(cx))),
                button("Fit", "canvas-fit")
                    .on_click(cx.listener(|this, _, _, cx| this.zoom_to_fit(cx))),
                button("Undo", "canvas-undo").on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                button("Redo", "canvas-redo").on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
            ])
            .into_any_element()
    }

    pub(super) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let button = |label: &'static str, id: &'static str| {
            div()
                .id(id)
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(RADIUS_S))
                .cursor_pointer()
                .text_color(theme.foreground)
                .text_size(px(FONT_UI_SMALL))
                .hover(|style| style.bg(theme.hover))
                .child(label)
        };
        div()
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
            .gap(px(CONTROL_GAP))
            .child(
                button("Text", "canvas-add-text")
                    .on_click(cx.listener(|this, _, _, cx| this.add_text_at_center(cx))),
            )
            .child(
                button("Note", "canvas-add-note")
                    .on_click(cx.listener(|this, _, _, cx| this.open_prompt(PromptKind::File, cx))),
            )
            .child(
                button("Link", "canvas-add-link")
                    .on_click(cx.listener(|this, _, _, cx| this.open_prompt(PromptKind::Link, cx))),
            )
            .children(self.status.as_ref().map(|status| {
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
                .rounded(px(RADIUS_S))
                .bg(self.theme.surface_lowest)
                .border_1()
                .border_color(self.theme.border)
                .child(self.editor.clone())
                .into_any_element(),
        )
    }

    pub(super) fn render_prompt(&self) -> Option<AnyElement> {
        let prompt = self.prompt.as_ref()?;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x180B_08A0))
                .child(
                    div()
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
