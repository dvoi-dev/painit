//! Settings opened in a dedicated GPUI window.

use gpui::{
    App, Bounds, Context, IntoElement, ParentElement, Render, Subscription, WeakEntity, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, size,
};

use crate::workspace_view::WorkspaceView;

const SETTINGS_WINDOW_SIZE: (f32, f32) = (900.0, 688.0);

/// Root view for the Settings popout window.
pub struct SettingsWindowView {
    workspace: WeakEntity<WorkspaceView>,
    window_id: gpui::WindowId,
    _subscription: Option<Subscription>,
}

impl SettingsWindowView {
    fn new(
        cx: &mut Context<Self>,
        workspace: WeakEntity<WorkspaceView>,
        window_id: gpui::WindowId,
    ) -> Self {
        let subscription = workspace.upgrade().map(|entity| {
            cx.observe(&entity, |_this, _entity, cx| {
                cx.notify();
            })
        });
        Self {
            workspace,
            window_id,
            _subscription: subscription,
        }
    }

    fn notify_closed(&mut self, cx: &mut Context<Self>) {
        let window_id = self.window_id;
        let Some(workspace) = self.workspace.upgrade() else {
            return;
        };
        workspace.update(cx, |workspace, cx| {
            workspace.settings_window_closed(window_id, cx);
        });
    }
}

impl std::fmt::Debug for SettingsWindowView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SettingsWindowView")
            .finish_non_exhaustive()
    }
}

impl Render for SettingsWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self
            .workspace
            .read_with(cx, |workspace, _| workspace.theme());
        let theme = theme.unwrap_or_default();
        let content = self
            .workspace
            .update(cx, |workspace, cx| workspace.render_settings_window(cx))
            .unwrap_or_else(|_| div().into_any_element());
        div()
            .size_full()
            .bg(theme.surface_lowest)
            .flex()
            .justify_center()
            .items_start()
            .pt(px(24.0))
            .child(content)
    }
}

/// Opens a dedicated Settings window, or leaves it to fail silently when the
/// workspace has gone away.
pub fn open_settings_window(cx: &mut App, workspace: WeakEntity<WorkspaceView>) {
    let bounds = Bounds::centered(
        None,
        size(px(SETTINGS_WINDOW_SIZE.0), px(SETTINGS_WINDOW_SIZE.1)),
        cx,
    );
    let view_workspace = workspace.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Settings".into()),
                ..gpui::TitlebarOptions::default()
            }),
            app_id: Some("dev.dvoi.painit.settings".to_owned()),
            window_min_size: Some(size(px(SETTINGS_WINDOW_SIZE.0), px(SETTINGS_WINDOW_SIZE.1))),
            ..WindowOptions::default()
        },
        move |window, cx| {
            window.set_window_title("Settings");
            let window_id = window.window_handle().window_id();
            let view_workspace = view_workspace.clone();
            let view = cx.new(move |cx| SettingsWindowView::new(cx, view_workspace, window_id));
            let close_view = view.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                let _ = close_view.update(cx, SettingsWindowView::notify_closed);
                true
            });
            view
        },
    );
    cx.spawn(async move |cx| match task.await {
        Ok(handle) => {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.register_settings_window(handle, cx);
            });
        }
        Err(error) => {
            tracing::warn!(%error, "could not open the settings window");
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.settings_window_open_failed(cx);
            });
        }
    })
    .detach();
}
