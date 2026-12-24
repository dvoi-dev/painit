use super::{
    CanvasView, Context, FONT_UI_SMALL, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RADIUS_L, Render, ScrollEvent, Styled, Window, canvas, div, px,
};

impl Render for CanvasView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let prepaint_entity = entity.clone();
        let paint_entity = entity.clone();
        let theme = self.theme;
        let editor = self.render_editor();
        let prompt = self.render_prompt(cx);
        let controls = self.render_controls(cx);
        let toolbar = self.render_toolbar(cx);
        let settings = self.render_settings(cx);
        let palette = self.render_color_palette(cx);
        let error = self.error.clone();
        div()
            .key_context("CanvasView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let line_height = window.line_height();
                this.scroll(event, line_height, cx);
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        prepaint_entity.update(cx, |view, _| view.prepaint(bounds, window))
                    },
                    move |bounds, hitbox, window, cx| {
                        paint_entity.update(cx, |view, cx| {
                            view.paint(bounds, window, cx);
                        });
                        let _ = hitbox;
                    },
                )
                .size_full(),
            )
            .children(editor)
            .child(toolbar)
            .child(controls)
            .children(settings)
            .children(palette)
            .children(error.map(|message| {
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme.surface_lowest.opacity(0.63))
                    .child(
                        div()
                            .p(px(16.0))
                            .rounded(px(RADIUS_L))
                            .bg(theme.surface_high)
                            .border_1()
                            .border_color(theme.border)
                            .shadow_lg()
                            .text_size(px(FONT_UI_SMALL))
                            .text_color(theme.danger)
                            .child(format!("This canvas could not be read: {message}")),
                    )
            }))
            .children(prompt)
    }
}
