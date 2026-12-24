//! The window zoom: Chromium's page zoom done the way Chromium does it,
//! as a device pixel ratio.
//!
//! Obsidian's `window:zoom-in`, `window:zoom-out` and `window:reset-zoom`
//! move the vault window's zoom level by 0.5 between −2.5 and +3, the
//! factor being 1.2^level, and the window then reports
//! `devicePixelRatio` = display scale × factor (see
//! [[Specification#Window zoom]]). Scoria paints in logical pixels, some
//! two thousand literals of them, and gpui keeps a window's scale factor
//! to itself, so the zoom is applied one layer down: [`ZoomPlatform`]
//! wraps the platform gpui is started on, and every window it opens is a
//! [`ZoomWindow`] that reports the display's scale times the factor and a
//! content size divided by it, and divides each pointer position by it on
//! the way in. gpui then lays out a smaller logical window and rasterizes
//! everything, text included, at the larger scale: the whole window zooms,
//! crisp, with no element knowing. A zoom change is
//! [`Window::bounds_changed`], which re-reads both.
//!
//! The zoom level belongs to the vault: the three commands move the main
//! window and every open workspace window together, a workspace window opens at
//! the vault's current level, and the View menu's accelerators (Ctrl+= / Ctrl+-
//! / Ctrl+0) step it from whichever window has the keyboard.
//!
//! What the wrapper cannot reach is the IME's caret rectangle, which the
//! platform asks the input handler for in logical pixels behind gpui's
//! private `PlatformInputHandler`: at a zoom other than 0 a composition
//! window opens that factor off the caret.
//!
//! The same wrapper is where a window's always-on-top lives
//! ([`set_always_on_top`]): gpui fixes a window's level when it opens it,
//! and the native handle the wrapper holds is what each desktop's own call
//! takes.

#![allow(
    clippy::redundant_pub_crate,
    clippy::semicolon_if_nothing_returned,
    reason = "the wrapper mirrors gpui's Platform and PlatformWindow traits method for method"
)]

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, BackgroundExecutor, Bounds, Capslock, ClipboardItem, CursorStyle,
    Decorations, DispatchEventResult, FileDropEvent, ForegroundExecutor, GpuSpecs, Keymap, Menu,
    MenuItem, Modifiers, OwnedMenu, PathPromptOptions, Pixels, Platform, PlatformAtlas,
    PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTextSystem, PlatformWindow, Point, PromptButton, PromptLevel,
    RequestFrameOptions, ResizeEdge, Scene, ScreenCaptureSource, ScrollDelta, Size,
    SystemWindowTab, Task, ThermalState, Window, WindowAppearance, WindowBackgroundAppearance,
    WindowBounds, WindowButtonLayout, WindowControlArea, WindowControls, WindowDecorations,
    WindowId, WindowParams,
};
use raw_window_handle::{HandleError, HasDisplayHandle, HasWindowHandle};
use smallvec::SmallVec;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// One press of Zoom in or Zoom out.
pub(crate) const STEP: f32 = 0.5;
/// The highest level Zoom in reaches (factor 1.728).
pub(crate) const MAX_LEVEL: f32 = 3.0;
/// The lowest level Zoom out reaches (factor 0.6339).
pub(crate) const MIN_LEVEL: f32 = -2.5;

/// The factor a zoom level stands for: Chromium's 1.2^level.
pub(crate) fn factor(level: f32) -> f32 {
    1.2f32.powf(level)
}

/// The level one press of Zoom in (`+1`) or Zoom out (`-1`) leaves, from
/// `level`: a half step, held inside the limits, the way Obsidian's
/// twentieth press past a limit changed nothing.
pub(crate) fn stepped(level: f32, direction: i32) -> f32 {
    let step = match direction.signum() {
        1 => STEP,
        -1 => -STEP,
        _ => 0.0,
    };
    let next = level + step;
    // Levels are halves; snap, so a value read from a file as 0.49999
    // does not drift.
    ((next * 2.0).round() / 2.0).clamp(MIN_LEVEL, MAX_LEVEL)
}

/// Whether a window stays above the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnTop {
    /// Normal window stacking.
    Off,
    /// Keep the window above other windows.
    On,
}

impl OnTop {
    /// Returns whether the flag asks for always-on-top.
    #[must_use]
    pub(crate) const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

impl From<bool> for OnTop {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// A desktop's own call that keeps a window on top or stops; true when the
/// desktop took the request.
type OnTopHandler = Box<dyn Fn(OnTop) -> bool>;

/// The zoom and the on-top flag of one window, shared between the
/// [`ZoomWindow`] that applies them and [`REGISTRY`], which is how the
/// workspace reaches them through a gpui `Window`.
#[derive(Default)]
struct WindowState {
    /// The zoom level, 0 for none.
    level: Cell<f32>,
    /// Whether the window was asked to stay above the others.
    on_top: Cell<bool>,
    /// Asks the native window to stay above (true) or not; set by the
    /// wrapper when it opens the window, `None` where the desktop has no
    /// way to say it.
    apply_on_top: Option<OnTopHandler>,
}

thread_local! {
    static REGISTRY: RefCell<HashMap<WindowId, Rc<WindowState>>> = RefCell::new(HashMap::new());
}

/// gpui's id for `window` (named in full: raw-window-handle's trait of the
/// same method name is in scope here).
fn id_of(window: &Window) -> WindowId {
    Window::window_handle(window).window_id()
}

fn state_of(id: WindowId) -> Option<Rc<WindowState>> {
    REGISTRY.with(|r| r.borrow().get(&id).cloned())
}

/// The zoom level of `window`, 0 for none (and for a window not opened
/// through [`ZoomPlatform`], as in tests).
#[allow(
    dead_code,
    reason = "kept with the wrapper API for inspecting one window's level"
)]
pub(crate) fn level(window: &Window) -> f32 {
    state_of(id_of(window)).map_or(0.0, |s| s.level.get())
}

/// Sets `window`'s zoom level, held inside the limits, and relays the
/// window out at it. Returns the level set.
pub(crate) fn set_level(window: &mut Window, cx: &mut App, level: f32) -> f32 {
    let level = level.clamp(MIN_LEVEL, MAX_LEVEL);
    let Some(state) = state_of(id_of(window)) else {
        return 0.0;
    };
    if (state.level.get() - level).abs() > f32::EPSILON {
        state.level.set(level);
        window.bounds_changed(cx);
    }
    level
}

/// Whether `window` was asked to stay above the others.
pub(crate) fn always_on_top(window: &Window) -> bool {
    state_of(id_of(window)).is_some_and(|s| s.on_top.get())
}

/// Asks the desktop to keep `window` above the others, or to stop. The
/// flag is kept whether or not the desktop took it; the return value says
/// whether it did.
pub(crate) fn set_always_on_top(window: &Window, on: OnTop) -> bool {
    let Some(state) = state_of(id_of(window)) else {
        return false;
    };
    state.on_top.set(on.is_on());
    state.apply_on_top.as_ref().is_some_and(|f| f(on))
}

/// The platform gpui runs on, with every window it opens wrapped in a
/// [`ZoomWindow`]. Everything else is handed straight through.
pub(crate) struct ZoomPlatform(Rc<dyn Platform>);

impl ZoomPlatform {
    pub(crate) fn wrap(inner: Rc<dyn Platform>) -> Rc<dyn Platform> {
        Rc::new(ZoomPlatform(inner))
    }
}

impl Platform for ZoomPlatform {
    fn platform_info(&self) -> gpui::PlatformInfo {
        self.0.platform_info()
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.0.background_executor()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.0.foreground_executor()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.0.text_system()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.0.run(on_finish_launching)
    }
    fn quit(&self) {
        self.0.quit()
    }
    fn set_initial_windowing(&self, request: gpui::WindowingRequest) {
        self.0.set_initial_windowing(request)
    }
    fn request_windowing(&self, request: gpui::WindowingRequest) -> Task<anyhow::Result<()>> {
        self.0.request_windowing(request)
    }
    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<std::ffi::OsString>) {
        self.0.restart(binary_path, arguments)
    }
    fn activate(&self, ignoring_other_apps: bool) {
        self.0.activate(ignoring_other_apps)
    }
    fn set_activation_policy(&self, policy: gpui::ActivationPolicy) {
        self.0.set_activation_policy(policy)
    }
    fn hide(&self) {
        self.0.hide()
    }
    fn hide_other_apps(&self) {
        self.0.hide_other_apps()
    }
    fn unhide_other_apps(&self) {
        self.0.unhide_other_apps()
    }
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.0.displays()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.0.primary_display()
    }
    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.on_displays_changed(callback)
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.0.active_window()
    }
    fn window_stack(&self) -> Option<Vec<AnyWindowHandle>> {
        self.0.window_stack()
    }
    fn is_screen_capture_supported(&self) -> bool {
        self.0.is_screen_capture_supported()
    }
    fn screen_capture_sources(
        &self,
    ) -> oneshot::Receiver<anyhow::Result<Vec<Rc<dyn ScreenCaptureSource>>>> {
        self.0.screen_capture_sources()
    }
    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> anyhow::Result<Box<dyn PlatformWindow>> {
        let inner = self.0.open_window(handle, options)?;
        let state = Rc::new(WindowState {
            apply_on_top: native_on_top(inner.as_ref()),
            ..WindowState::default()
        });
        let id = handle.window_id();
        REGISTRY.with(|r| r.borrow_mut().insert(id, state.clone()));
        Ok(Box::new(ZoomWindow { inner, state, id }))
    }
    fn window_appearance(&self) -> WindowAppearance {
        self.0.window_appearance()
    }
    fn set_window_appearance(&self, appearance: Option<WindowAppearance>) {
        self.0.set_window_appearance(appearance)
    }
    fn button_layout(&self) -> Option<WindowButtonLayout> {
        self.0.button_layout()
    }
    fn text_scale_factor(&self) -> f32 {
        self.0.text_scale_factor()
    }
    fn on_text_scale_factor_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_text_scale_factor_change(callback)
    }
    fn open_url(&self, url: &str) {
        self.0.open_url(url)
    }
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.0.on_open_urls(callback)
    }
    fn register_url_scheme(&self, url: &str) -> Task<anyhow::Result<()>> {
        self.0.register_url_scheme(url)
    }
    fn prompt_for_paths(
        &self,
        options: PathPromptOptions,
    ) -> oneshot::Receiver<anyhow::Result<Option<Vec<PathBuf>>>> {
        self.0.prompt_for_paths(options)
    }
    fn prompt_for_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
    ) -> oneshot::Receiver<anyhow::Result<Option<PathBuf>>> {
        self.0.prompt_for_new_path(directory, suggested_name)
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        self.0.can_select_mixed_files_and_dirs()
    }
    fn reveal_path(&self, path: &Path) {
        self.0.reveal_path(path)
    }
    fn open_with_system(&self, path: &Path) {
        self.0.open_with_system(path)
    }
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.on_quit(callback)
    }
    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.0.on_reopen(callback)
    }
    fn on_system_sleep(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_sleep(callback)
    }
    fn on_system_wake(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_wake(callback)
    }
    fn on_app_lifecycle(&self, callback: Box<dyn FnMut(gpui::AppLifecyclePhase)>) {
        self.0.on_app_lifecycle(callback)
    }
    fn on_memory_warning(&self, callback: Box<dyn FnMut()>) {
        self.0.on_memory_warning(callback)
    }
    fn gestures(&self) -> Option<Rc<dyn gpui::PlatformGestures>> {
        // Handed through as they are: the trait carries only the
        // recognizers' tuning and kinds, no positions to divide, and in
        // gpui 0.3.0 only the web platform returns one.
        self.0.gestures()
    }
    fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) {
        self.0.set_menus(menus, keymap)
    }
    fn get_menus(&self) -> Option<Vec<OwnedMenu>> {
        self.0.get_menus()
    }
    fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) {
        self.0.set_dock_menu(menu, keymap)
    }
    fn perform_dock_menu_action(&self, action: usize) {
        self.0.perform_dock_menu_action(action)
    }
    fn add_recent_document(&self, path: &Path) {
        self.0.add_recent_document(path)
    }
    fn update_jump_list(
        &self,
        menus: Vec<MenuItem>,
        entries: Vec<SmallVec<[PathBuf; 2]>>,
    ) -> Task<Vec<SmallVec<[PathBuf; 2]>>> {
        self.0.update_jump_list(menus, entries)
    }
    fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn gpui::Action)>) {
        self.0.on_app_menu_action(callback)
    }
    fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) {
        self.0.on_will_open_app_menu(callback)
    }
    fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn gpui::Action) -> bool>) {
        self.0.on_validate_app_menu_command(callback)
    }
    fn debug_state(&self) -> serde_json::Value {
        self.0.debug_state()
    }
    fn thermal_state(&self) -> ThermalState {
        self.0.thermal_state()
    }
    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_thermal_state_change(callback)
    }
    fn prevent_idle_sleep(&self, reason: &str) -> Task<anyhow::Result<gpui::ActivityGuard>> {
        self.0.prevent_idle_sleep(reason)
    }
    fn power_mode(&self) -> gpui::PowerMode {
        self.0.power_mode()
    }
    fn on_power_mode_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_power_mode_change(callback)
    }
    fn set_app_identity(&self, identifier: &str, name: &str) {
        self.0.set_app_identity(identifier, name)
    }
    fn show_system_notification(&self, notification: gpui::SystemNotification) {
        self.0.show_system_notification(notification)
    }
    fn dismiss_system_notification(&self, tag: &str) -> Task<()> {
        self.0.dismiss_system_notification(tag)
    }
    fn on_system_notification_response(
        &self,
        callback: Box<dyn FnMut(gpui::SystemNotificationResponse)>,
    ) {
        self.0.on_system_notification_response(callback)
    }
    fn compositor_name(&self) -> &'static str {
        self.0.compositor_name()
    }
    fn graphical_environment(&self) -> Option<gpui::GraphicalEnvironment> {
        self.0.graphical_environment()
    }
    fn app_path(&self) -> anyhow::Result<PathBuf> {
        self.0.app_path()
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> anyhow::Result<PathBuf> {
        self.0.path_for_auxiliary_executable(name)
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.0.set_cursor_style(style)
    }
    fn hide_cursor_until_mouse_moves(&self) {
        self.0.hide_cursor_until_mouse_moves()
    }
    fn is_cursor_visible(&self) -> bool {
        self.0.is_cursor_visible()
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        self.0.should_auto_hide_scrollbars()
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_clipboard()
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        self.0.write_to_clipboard(item)
    }
    fn read_from_clipboard_async(
        &self,
    ) -> Task<Result<Option<ClipboardItem>, gpui::ClipboardReadError>> {
        self.0.read_from_clipboard_async()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        self.0.read_from_primary()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, item: ClipboardItem) {
        self.0.write_to_primary(item)
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_find_pasteboard()
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, item: ClipboardItem) {
        self.0.write_to_find_pasteboard(item)
    }
    fn write_credentials(
        &self,
        url: &str,
        username: &str,
        password: &[u8],
    ) -> Task<anyhow::Result<()>> {
        self.0.write_credentials(url, username, password)
    }
    #[cfg(target_os = "macos")]
    fn write_credentials_if_not_exists(
        &self,
        url: &str,
        username: &str,
        password: &[u8],
    ) -> Task<anyhow::Result<bool>> {
        self.0
            .write_credentials_if_not_exists(url, username, password)
    }
    fn read_credentials(&self, url: &str) -> Task<anyhow::Result<Option<(String, Vec<u8>)>>> {
        self.0.read_credentials(url)
    }
    fn delete_credentials(&self, url: &str) -> Task<anyhow::Result<()>> {
        self.0.delete_credentials(url)
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.0.keyboard_layout()
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.0.keyboard_mapper()
    }
    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_keyboard_layout_change(callback)
    }
}

/// A platform window seen through its zoom: a scale factor `factor` times
/// the display's, a content size and pointer positions `factor` times
/// smaller. At level 0 every call is the inner window's own.
struct ZoomWindow {
    inner: Box<dyn PlatformWindow>,
    state: Rc<WindowState>,
    id: WindowId,
}

impl ZoomWindow {
    fn factor(&self) -> f32 {
        factor(self.state.level.get())
    }
}

/// Logical pixels on the desktop's side (`physical / display scale`) to
/// the zoomed window's (`/ factor`), and back.
fn shrink(p: Pixels, f: f32) -> Pixels {
    p / f
}
fn grow(p: Pixels, f: f32) -> Pixels {
    p * f
}
fn shrink_point(p: Point<Pixels>, f: f32) -> Point<Pixels> {
    Point::new(shrink(p.x, f), shrink(p.y, f))
}
fn shrink_bounds(b: Bounds<Pixels>, f: f32) -> Bounds<Pixels> {
    Bounds::new(
        shrink_point(b.origin, f),
        Size::new(shrink(b.size.width, f), shrink(b.size.height, f)),
    )
}
fn shrink_insets(mut i: gpui::WindowInsets, f: f32) -> gpui::WindowInsets {
    if (f - 1.0).abs() <= f32::EPSILON {
        return i;
    }
    for edges in [&mut i.safe_area, &mut i.ime] {
        edges.top = shrink(edges.top, f);
        edges.right = shrink(edges.right, f);
        edges.bottom = shrink(edges.bottom, f);
        edges.left = shrink(edges.left, f);
    }
    let r = &mut i.corner_radii;
    r.top_left = shrink(r.top_left, f);
    r.top_right = shrink(r.top_right, f);
    r.bottom_right = shrink(r.bottom_right, f);
    r.bottom_left = shrink(r.bottom_left, f);
    i
}
fn grow_bounds(b: Bounds<Pixels>, f: f32) -> Bounds<Pixels> {
    Bounds::new(
        Point::new(grow(b.origin.x, f), grow(b.origin.y, f)),
        Size::new(grow(b.size.width, f), grow(b.size.height, f)),
    )
}

/// An input event's positions (and a pixel scroll's delta) in the zoomed
/// window's pixels.
fn zoom_input(event: PlatformInput, f: f32) -> PlatformInput {
    if (f - 1.0).abs() <= f32::EPSILON {
        return event;
    }
    match event {
        PlatformInput::MouseDown(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::MouseDown(e)
        }
        PlatformInput::MouseUp(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::MouseUp(e)
        }
        PlatformInput::MousePressure(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::MousePressure(e)
        }
        PlatformInput::MouseMove(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::MouseMove(e)
        }
        PlatformInput::MouseExited(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::MouseExited(e)
        }
        PlatformInput::Scroll(mut e) => {
            e.position = shrink_point(e.position, f);
            if let ScrollDelta::Pixels(d) = e.delta {
                e.delta = ScrollDelta::Pixels(shrink_point(d, f));
            }
            PlatformInput::Scroll(e)
        }
        PlatformInput::LongPress(mut e) => {
            e.start_position = shrink_point(e.start_position, f);
            e.position = shrink_point(e.position, f);
            PlatformInput::LongPress(e)
        }
        PlatformInput::TouchDrag(mut e) => {
            e.start_position = shrink_point(e.start_position, f);
            e.position = shrink_point(e.position, f);
            PlatformInput::TouchDrag(e)
        }
        PlatformInput::BackGesture(mut e) => {
            e.start_position = shrink_point(e.start_position, f);
            PlatformInput::BackGesture(e)
        }
        PlatformInput::Touch(mut e) => {
            e.position = shrink_point(e.position, f);
            e.predicted_position = e.predicted_position.map(|p| shrink_point(p, f));
            PlatformInput::Touch(e)
        }
        PlatformInput::Pinch(mut e) => {
            e.position = shrink_point(e.position, f);
            PlatformInput::Pinch(e)
        }
        PlatformInput::FileDrop(drop) => PlatformInput::FileDrop(match drop {
            FileDropEvent::Entered { position, paths } => FileDropEvent::Entered {
                position: shrink_point(position, f),
                paths,
            },
            FileDropEvent::Pending { position } => FileDropEvent::Pending {
                position: shrink_point(position, f),
            },
            FileDropEvent::Submit { position } => FileDropEvent::Submit {
                position: shrink_point(position, f),
            },
            FileDropEvent::Exited => FileDropEvent::Exited,
            FileDropEvent::Ended => FileDropEvent::Ended,
        }),
        other => other,
    }
}

impl HasWindowHandle for ZoomWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        self.inner.window_handle()
    }
}

impl HasDisplayHandle for ZoomWindow {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
        self.inner.display_handle()
    }
}

impl PlatformWindow for ZoomWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.inner.bounds()
    }
    fn is_maximized(&self) -> bool {
        self.inner.is_maximized()
    }
    fn window_bounds(&self) -> WindowBounds {
        self.inner.window_bounds()
    }
    fn content_size(&self) -> Size<Pixels> {
        let f = self.factor();
        let s = self.inner.content_size();
        Size::new(shrink(s.width, f), shrink(s.height, f))
    }
    fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        shrink_bounds(self.inner.visual_viewport_bounds(), self.factor())
    }
    fn on_visual_viewport_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_visual_viewport_changed(callback)
    }
    fn prepare_frame(&self) -> bool {
        self.inner.prepare_frame()
    }
    fn resize(&mut self, size: Size<Pixels>) {
        let f = self.factor();
        self.inner
            .resize(Size::new(grow(size.width, f), grow(size.height, f)))
    }
    fn scale_factor(&self) -> f32 {
        self.inner.scale_factor() * self.factor()
    }
    fn appearance(&self) -> WindowAppearance {
        self.inner.appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.inner.display()
    }
    fn mouse_position(&self) -> Point<Pixels> {
        shrink_point(self.inner.mouse_position(), self.factor())
    }
    fn modifiers(&self) -> Modifiers {
        self.inner.modifiers()
    }
    fn capslock(&self) -> Capslock {
        self.inner.capslock()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.inner.set_input_handler(input_handler)
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.inner.take_input_handler()
    }
    fn set_text_input_configuration(&mut self, configuration: gpui::TextInputConfiguration) {
        self.inner.set_text_input_configuration(configuration)
    }
    fn prompt(
        &self,
        level: PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        self.inner.prompt(level, msg, detail, answers)
    }
    fn activate(&self) {
        self.inner.activate()
    }
    fn request_attention(&self) {
        self.inner.request_attention()
    }
    fn is_active(&self) -> bool {
        self.inner.is_active()
    }
    fn visibility(&self) -> gpui::WindowVisibility {
        self.inner.visibility()
    }
    fn is_hovered(&self) -> bool {
        self.inner.is_hovered()
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.inner.background_appearance()
    }
    fn set_title(&mut self, title: &str) {
        self.inner.set_title(title)
    }
    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.inner.set_background_appearance(background_appearance)
    }
    fn minimize(&self) {
        self.inner.minimize()
    }
    fn zoom(&self) {
        self.inner.zoom()
    }
    fn toggle_fullscreen(&self) {
        self.inner.toggle_fullscreen()
    }
    fn is_fullscreen(&self) -> bool {
        self.inner.is_fullscreen()
    }
    fn debug_state(&self) -> serde_json::Value {
        self.inner.debug_state()
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        self.inner.frame_waker()
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.inner.on_request_frame(callback)
    }
    fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        let state = self.state.clone();
        self.inner.on_input(Box::new(move |event| {
            callback(zoom_input(event, factor(state.level.get())))
        }))
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.inner.on_active_status_change(callback)
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(gpui::WindowVisibility)>) {
        self.inner.on_visibility_change(callback)
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.inner.on_hover_status_change(callback)
    }
    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        let state = self.state.clone();
        self.inner.on_resize(Box::new(move |size, scale| {
            let f = factor(state.level.get());
            callback(
                Size::new(shrink(size.width, f), shrink(size.height, f)),
                scale * f,
            )
        }))
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_moved(callback)
    }
    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_display_changed(callback)
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.inner.on_should_close(callback)
    }
    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.inner.on_hit_test_window_control(callback)
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        let id = self.id;
        self.inner.on_close(Box::new(move || {
            REGISTRY.with(|r| r.borrow_mut().remove(&id));
            callback()
        }))
    }
    unsafe fn attach_native_view(
        &self,
        id: gpui::NativeViewId,
        view: std::ptr::NonNull<std::ffi::c_void>,
    ) -> Option<Box<dyn std::any::Any>> {
        // SAFETY: the caller's promise about `view` is the inner window's
        // own; nothing is done with the pointer here.
        unsafe { self.inner.attach_native_view(id, view) }
    }
    fn set_focused_native_view(&self, id: Option<gpui::NativeViewId>) {
        self.inner.set_focused_native_view(id)
    }
    fn on_hit_test_native_view(
        &self,
        mut callback: Box<dyn FnMut(Point<Pixels>) -> Option<gpui::NativeViewId>>,
    ) {
        // Taken to be a pointer position in the desktop's logical pixels,
        // like an input event's, so divided the same way. Scoria embeds no
        // native view, so nothing calls this yet.
        let state = self.state.clone();
        self.inner
            .on_hit_test_native_view(Box::new(move |position| {
                callback(shrink_point(position, factor(state.level.get())))
            }))
    }
    fn on_native_view_focused(&self, callback: Box<dyn FnMut(gpui::NativeViewId)>) {
        self.inner.on_native_view_focused(callback)
    }
    fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(gpui::KeyDownEvent) -> bool>) {
        self.inner.on_key_down_before_native_view(callback)
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_appearance_changed(callback)
    }
    fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_button_layout_changed(callback)
    }
    fn draw(&self, scene: &Scene) {
        self.inner.draw(scene)
    }
    fn schedule_frame(&self) {
        self.inner.schedule_frame()
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.inner.sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        self.inner.is_subpixel_rendering_supported()
    }
    fn get_title(&self) -> String {
        self.inner.get_title()
    }
    fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>> {
        self.inner.tabbed_windows()
    }
    fn tab_bar_visible(&self) -> bool {
        self.inner.tab_bar_visible()
    }
    fn set_edited(&mut self, edited: bool) {
        self.inner.set_edited(edited)
    }
    fn set_document_path(&self, path: Option<&std::path::Path>) {
        self.inner.set_document_path(path)
    }
    fn can_preview_files(&self) -> bool {
        self.inner.can_preview_files()
    }
    fn preview_file(&self, path: &Path, dismiss_keystrokes: Vec<gpui::KeybindingKeystroke>) {
        self.inner.preview_file(path, dismiss_keystrokes)
    }
    fn toggle_simple_fullscreen(&self) {
        self.inner.toggle_simple_fullscreen()
    }
    fn is_simple_fullscreen(&self) -> bool {
        self.inner.is_simple_fullscreen()
    }
    #[cfg(target_os = "macos")]
    fn set_traffic_light_position(&self, position: Point<Pixels>) {
        let f = self.factor();
        self.inner
            .set_traffic_light_position(Point::new(grow(position.x, f), grow(position.y, f)))
    }
    #[cfg(target_os = "macos")]
    fn set_native_titlebar_visibility(&self, visible: bool) {
        self.inner.set_native_titlebar_visibility(visible)
    }
    fn show_character_palette(&self) {
        self.inner.show_character_palette()
    }
    fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool) {
        self.inner
            .titlebar_double_click(is_resizable, is_minimizable)
    }
    fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_move_tab_to_new_window(callback)
    }
    fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_merge_all_windows(callback)
    }
    fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_select_previous_tab(callback)
    }
    fn on_select_next_tab(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_select_next_tab(callback)
    }
    fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_toggle_tab_bar(callback)
    }
    fn merge_all_windows(&self) {
        self.inner.merge_all_windows()
    }
    fn move_tab_to_new_window(&self) {
        self.inner.move_tab_to_new_window()
    }
    fn toggle_window_tab_overview(&self) {
        self.inner.toggle_window_tab_overview()
    }
    fn set_tabbing_identifier(&self, identifier: Option<String>) {
        self.inner.set_tabbing_identifier(identifier)
    }
    fn native_window_state(&self) -> Option<Vec<u8>> {
        self.inner.native_window_state()
    }
    fn restore_native_window_state(&self, state: &[u8]) {
        self.inner.restore_native_window_state(state)
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        self.inner.get_raw_handle()
    }
    fn inner_window_bounds(&self) -> WindowBounds {
        self.inner.inner_window_bounds()
    }
    fn request_decorations(&self, decorations: WindowDecorations) {
        self.inner.request_decorations(decorations)
    }
    fn show_window_menu(&self, position: Point<Pixels>) {
        let f = self.factor();
        self.inner
            .show_window_menu(Point::new(grow(position.x, f), grow(position.y, f)))
    }
    fn start_window_move(&self) {
        self.inner.start_window_move()
    }
    fn can_start_external_drag(&self) -> bool {
        self.inner.can_start_external_drag()
    }
    fn start_external_drag(&self, payload: &gpui::ExternalDragPayload) -> bool {
        self.inner.start_external_drag(payload)
    }
    fn start_window_resize(&self, edge: ResizeEdge) {
        self.inner.start_window_resize(edge)
    }
    fn set_exclusive_zone(&self, zone: Pixels) {
        self.inner.set_exclusive_zone(grow(zone, self.factor()))
    }
    // `set_exclusive_edge` (Linux, and only under gpui's own `wayland`
    // feature, which this crate cannot test for) is left at the trait's
    // default, which does nothing: a layer-shell window opened through the
    // wrapper would not get its edge. Scoria opens none.
    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        let f = self.factor();
        let grown: Option<Vec<Bounds<Pixels>>> =
            region.map(|r| r.iter().map(|b| grow_bounds(*b, f)).collect());
        self.inner.set_input_region(grown.as_deref())
    }
    fn window_decorations(&self) -> Decorations {
        self.inner.window_decorations()
    }
    fn set_app_id(&mut self, app_id: &str) {
        self.inner.set_app_id(app_id)
    }
    fn map_window(&mut self) -> anyhow::Result<()> {
        self.inner.map_window()
    }
    fn window_controls(&self) -> WindowControls {
        self.inner.window_controls()
    }
    fn set_client_inset(&self, inset: Pixels) {
        self.inner.set_client_inset(grow(inset, self.factor()))
    }
    fn set_client_corner_radii(&self, radii: gpui::Corners<Pixels>) {
        let f = self.factor();
        self.inner.set_client_corner_radii(gpui::Corners {
            top_left: grow(radii.top_left, f),
            top_right: grow(radii.top_right, f),
            bottom_right: grow(radii.bottom_right, f),
            bottom_left: grow(radii.bottom_left, f),
        })
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.inner.gpu_specs()
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.inner
            .update_ime_position(grow_bounds(bounds, self.factor()))
    }
    fn insets(&self) -> gpui::WindowInsets {
        shrink_insets(self.inner.insets(), self.factor())
    }
    fn on_insets_changed(&self, mut callback: Box<dyn FnMut(gpui::WindowInsets)>) {
        let state = self.state.clone();
        self.inner.on_insets_changed(Box::new(move |insets| {
            callback(shrink_insets(insets, factor(state.level.get())))
        }))
    }
    fn set_back_handler(&self, callback: Box<dyn FnMut()>) {
        self.inner.set_back_handler(callback)
    }
    fn set_back_enabled(&self, enabled: bool) {
        self.inner.set_back_enabled(enabled)
    }
    fn show_soft_keyboard(&self) {
        self.inner.show_soft_keyboard()
    }
    fn hide_soft_keyboard(&self) {
        self.inner.hide_soft_keyboard()
    }
    fn text_input_state_changed(&self, change: gpui::TextInputStateChange) {
        self.inner.text_input_state_changed(change)
    }
    fn play_system_bell(&self) {
        self.inner.play_system_bell()
    }
    fn a11y_init(&self, callbacks: gpui::A11yCallbacks) {
        self.inner.a11y_init(callbacks)
    }
    // gpui writes a node's bounds in device pixels from `scale_factor`,
    // which is the zoomed one here, so the tree needs no conversion.
    fn a11y_tree_update(&self, tree_update: gpui::accesskit::TreeUpdate) {
        self.inner.a11y_tree_update(tree_update)
    }
    fn a11y_update_window_bounds(&self) {
        self.inner.a11y_update_window_bounds()
    }
}

/// The desktop's own "keep this window above the others" for `window`, or
/// `None` where there is none to call. Each takes the native handle gpui's
/// window holds; the call itself happens when the command runs.
fn native_on_top(window: &dyn PlatformWindow) -> Option<OnTopHandler> {
    use raw_window_handle::RawWindowHandle;
    let raw = window.window_handle().ok()?.as_raw();
    match raw {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        RawWindowHandle::Xlib(h) => {
            let id = u32::try_from(h.window).ok()?;
            Some(Box::new(move |on| x11_on_top(id, on).is_ok()))
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        RawWindowHandle::Xcb(h) => {
            let id = h.window.get();
            Some(Box::new(move |on| x11_on_top(id, on).is_ok()))
        }
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(h) => {
            let view = h.ns_view.as_ptr() as usize;
            Some(Box::new(move |on| macos_on_top(view, on)))
        }
        #[cfg(target_os = "windows")]
        RawWindowHandle::Win32(h) => {
            let hwnd = h.hwnd.get();
            Some(Box::new(move |on| windows_on_top(hwnd, on)))
        }
        // Wayland: xdg-shell has no request for it, by design; the
        // compositor alone decides what stays on top.
        _ => None,
    }
}

/// EWMH's way: a `_NET_WM_STATE` client message to the root window asking
/// the window manager to add or remove `_NET_WM_STATE_ABOVE`, on a
/// connection of its own (gpui's is private to it).
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn x11_on_top(window: u32, on: OnTop) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask};
    let (conn, screen) = x11rb::rust_connection::RustConnection::connect(None)?;
    let root = conn
        .setup()
        .roots
        .get(screen)
        .ok_or_else(|| std::io::Error::other("X11 screen not found"))?
        .root;
    let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above = conn
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
        .reply()?
        .atom;
    // 1 adds, 0 removes; the last word is the source, 1 for an application.
    let action = u32::from(on.is_on());
    let event = ClientMessageEvent::new(32, window, state, [action, above, 0, 1, 0]);
    // Checked, which is a round trip: a connection closed straight after
    // its flush lost about one message in three under openbox.
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )?
    .check()?;
    Ok(())
}

/// AppKit's way: the window's level, `NSFloatingWindowLevel` (3) above the
/// normal windows and `NSNormalWindowLevel` (0) back, which is what
/// Electron's `setAlwaysOnTop(true)` sets by default.
#[cfg(target_os = "macos")]
fn macos_on_top(view: usize, on: OnTop) -> bool {
    use objc2::runtime::AnyObject;
    let view = view as *mut AnyObject;
    if view.is_null() {
        return false;
    }
    // SAFETY: the pointer is the live NSView gpui made for this window and
    // the call is on the main thread, where gpui runs.
    unsafe {
        let window: *mut AnyObject = objc2::msg_send![view, window];
        if window.is_null() {
            return false;
        }
        let level: isize = if on.is_on() { 3 } else { 0 };
        let _: () = objc2::msg_send![window, setLevel: level];
    }
    true
}

/// Win32's way: `SetWindowPos` with `HWND_TOPMOST`, or `HWND_NOTOPMOST`
/// back, leaving the size and place alone.
#[cfg(target_os = "windows")]
fn windows_on_top(hwnd: isize, on: OnTop) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    let after = if on.is_on() {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: the handle is the live window gpui made for this window.
    unsafe {
        SetWindowPos(
            HWND(hwnd as *mut _),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_factors_are_chromiums() {
        // The table of [[Specification#Window zoom]], to its four places.
        for (level, want) in [
            (3.0, 1.728),
            (2.5, 1.5774),
            (2.0, 1.44),
            (1.5, 1.3145),
            (1.0, 1.2),
            (0.5, 1.0954),
            (0.0, 1.0),
            (-0.5, 0.9129),
            (-1.0, 0.8333),
            (-1.5, 0.7607),
            (-2.0, 0.6944),
            (-2.5, 0.6339),
        ] {
            assert!(
                (factor(level) - want).abs() < 0.0001,
                "{level}: {}",
                factor(level)
            );
        }
    }

    #[test]
    fn steps_are_halves_held_inside_the_limits() {
        // Twenty Zoom ins from 0 stop at 3 on the sixth; forty Zoom outs
        // from 3 stop at -2.5 on the eleventh.
        let mut level = 0.0;
        let mut ins = vec![];
        for _ in 0..20 {
            level = stepped(level, 1);
            ins.push(level);
        }
        assert!(ins.starts_with(&[0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.0]));
        assert!(ins.iter().all(|l| *l <= MAX_LEVEL));
        let mut outs = vec![];
        for _ in 0..40 {
            level = stepped(level, -1);
            outs.push(level);
        }
        assert_eq!(outs.get(9), Some(&-2.0));
        assert_eq!(outs.get(10), Some(&-2.5));
        assert!(outs.iter().skip(10).all(|l| *l == MIN_LEVEL));
        // A level read from a file off the half grid snaps back to it.
        assert_eq!(stepped(0.4999, 1), 1.0);
    }

    #[test]
    fn input_positions_shrink_by_the_factor() {
        let f = factor(1.0);
        let e = PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position: Point::new(gpui::px(120.), gpui::px(60.)),
            pressed_button: None,
            modifiers: Modifiers::default(),
        });
        let PlatformInput::MouseMove(m) = zoom_input(e, f) else {
            unreachable!("not a move");
        };
        assert!((m.position.x.as_f32() - 100.).abs() < 0.001);
        assert!((m.position.y.as_f32() - 50.).abs() < 0.001);
    }
}
