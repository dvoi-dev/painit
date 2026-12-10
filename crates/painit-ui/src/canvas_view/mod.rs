// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The canvas tab: paints a `.canvas` file and edits it.
//!
//! The viewport math, geometry, hit testing, snapping, selection, and edit
//! history live in `painit_core::canvas`; this module is the GPUI glue. It
//! draws the dot grid, groups, edges, cards, selection, and minimap, turns
//! mouse and keyboard input into operations on the [`Scene`], and writes the
//! file back with Obsidian's own JSON formatting through
//! [`painit_core::settings::Canvas::to_json`].

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::large_types_passed_by_value,
    reason = "GPUI coordinates are f32 pixels while canvas geometry is f64, and the theme is a small Copy palette; every cast is bounded by the visible viewport"
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Corners, Edges, Entity, EventEmitter,
    FocusHandle, Focusable, Hitbox, HitboxBehavior, Hsla, IntoElement, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Render,
    ScrollEvent, SharedString, Subscription, TextAlign, Window, canvas, div, fill, point,
    prelude::*, px, size,
};

use painit_core::canvas::minimap::Minimap;
use painit_core::canvas::options::{self as canvas_options, Options};
use painit_core::canvas::{
    ARROW, CARD_RADIUS, Color, EDGE_TOLERANCE, EDGE_WIDTH, GRID, HANDLE, Handle, MIN_NODE, NUDGE,
    NUDGE_LARGE, Point, Rect, Scene, Selection, Viewport, WHEEL_ZOOM, ZOOM_THRESHOLD, anchor,
    arrow_head, edge_path, edge_stub, facing_side, hit_edge, hit_handle, hit_node, nodes_in,
    side_normal, visible_nodes,
};
use painit_core::frontmatter::split_document;
use painit_core::settings::{Canvas, Edge, Node, NodeType, Side};

use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{FONT_UI_SMALL, LINE_HEIGHT_NORMAL, RADIUS_L, RADIUS_M, RADIUS_S, Theme};

/// Padding around the content when the view frames it (Shift+1).
const FIT_PADDING: f64 = 40.0;
/// Zoom change per control button press, in log2.
const ZOOM_STEP: f64 = 0.5;
/// A press that travels less than this is a click, not a drag.
const DRAG_THRESHOLD: f64 = 3.0;
/// A dot's radius, screen pixels.
const DOT_RADIUS: f32 = 0.7;
/// The dot pattern doubles while it would fall below this on screen.
const MIN_DOT_SPACING: f64 = 14.142_135_623_730_951;
/// The connector dot drawn at a hovered card's side midpoints.
const CONNECTOR_RADIUS: f32 = 4.0;
const CONNECTOR_HIT: f64 = 10.0;
/// The name above a file or link card.
const CARD_LABEL_SIZE: f64 = 15.0;
/// A group's and an edge's label pills.
const GROUP_LABEL_SIZE: f64 = 22.5;
const LABEL_LINE_HEIGHT: f64 = 1.3;
const LABEL_GAP: f64 = 4.0;
const SELECTION_RING: f64 = 2.0;
/// Card content text and padding.
const CARD_TEXT_SIZE: f64 = 16.0;
const CARD_PAD: f64 = 12.0;
/// The minimap box, bottom right.
const MINIMAP_SIZE: (f32, f32) = (168.0, 120.0);
const MINIMAP_MARGIN: f32 = 12.0;
/// Control buttons, top right.
const CONTROL_BUTTON: f32 = 30.0;
const CONTROL_MARGIN: f32 = 10.0;
const CONTROL_GAP: f32 = 2.0;

/// What the view tells the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasEvent {
    /// The canvas changed (`true`) or was saved (`false`).
    Dirty(bool),
    /// Ctrl+S asked for a save.
    RequestSave,
    /// The tab should close.
    Close,
}

/// A mouse interaction in progress.
#[derive(Debug, Clone)]
enum Drag {
    Pan {
        last: Point,
    },
    Marquee {
        start: Point,
        end: Point,
        additive: bool,
    },
    Move {
        press: Point,
        applied: Point,
        primary: String,
        moved: bool,
    },
    Resize {
        id: String,
        handle: Handle,
        origin: Rect,
        press: Point,
    },
    Connect {
        from: String,
        side: Side,
        to: Point,
    },
    Create {
        start: Point,
        end: Point,
    },
}

/// What the one shared editor is editing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EditMode {
    /// A text card's body.
    Text(String),
    /// A group's label.
    GroupLabel(String),
}

impl EditMode {
    fn id(&self) -> &str {
        match self {
            Self::Text(id) | Self::GroupLabel(id) => id,
        }
    }
}

/// What a prompt will add when submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptKind {
    File,
    Link,
}

/// A file or link card prompt.
struct Prompt {
    kind: PromptKind,
    input: Entity<TextArea>,
    _subscription: Subscription,
}

/// The GPUI canvas tab.
pub struct CanvasView {
    scene: Scene,
    path: PathBuf,
    vault_root: PathBuf,
    saved_text: String,
    error: Option<String>,
    status: Option<String>,
    viewport: Viewport,
    framed: bool,
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
    theme: Theme,
    hovered: Option<String>,
    drag: Option<Drag>,
    space_held: bool,
    editing: Option<EditMode>,
    editor: Entity<TextArea>,
    _editor_subscription: Subscription,
    prompt: Option<Prompt>,
    guides: Vec<canvas_options::Guide>,
    label_hits: Vec<(String, Bounds<Pixels>)>,
    previews: HashMap<String, Preview>,
}

/// The text a file card shows under its name.
#[derive(Debug, Clone)]
struct Preview {
    lines: Vec<String>,
}

impl EventEmitter<CanvasEvent> for CanvasView {}

impl Focusable for CanvasView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl std::fmt::Debug for CanvasView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CanvasView")
            .field("path", &self.path)
            .field("dirty", &self.scene.is_dirty())
            .finish_non_exhaustive()
    }
}

/// Returns whether `path` names a canvas file this view can open.
#[must_use]
pub fn handles(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("canvas"))
}

impl CanvasView {
    /// Opens the canvas at `path`, resolving a relative path against `vault_root`.
    pub fn new(cx: &mut Context<Self>, path: PathBuf, vault_root: PathBuf) -> Self {
        let theme = Theme::default();
        let full = resolve_path(&path, &vault_root);
        let (canvas, error, saved_text) = match std::fs::read_to_string(&full) {
            Ok(text) => match parse_canvas(&text) {
                Ok(canvas) => (canvas, None, text),
                Err(message) => (Canvas::default(), Some(message), text),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (Canvas::default(), None, String::new())
            }
            Err(error) => (
                Canvas::default(),
                Some(format!("could not read {}: {error}", full.display())),
                String::new(),
            ),
        };
        let mut scene = Scene::new(canvas);
        scene.mark_saved();
        let editor = cx.new(|cx| {
            let mut colors = TextAreaColors::from_theme(&theme);
            colors.background = theme.surface_lowest;
            TextArea::new(cx, InputMode::MultiLine, "Card text", colors)
        });
        let editor_subscription = cx.subscribe(
            &editor,
            |this: &mut Self, entity, event: &TextAreaEvent, cx| {
                if matches!(event, TextAreaEvent::Changed { .. }) {
                    let Some(mode) = this.editing.clone() else {
                        return;
                    };
                    let text = entity.read(cx).content().to_owned();
                    match mode {
                        EditMode::Text(id) => this.scene.set_text(&id, &text),
                        EditMode::GroupLabel(id) => this.scene.set_group_label(&id, &text),
                    }
                    this.scene.mark_dirty();
                    cx.emit(CanvasEvent::Dirty(true));
                    cx.notify();
                }
            },
        );
        Self {
            scene,
            path: full,
            vault_root,
            saved_text,
            error,
            status: None,
            viewport: Viewport::default(),
            framed: false,
            bounds: Bounds::default(),
            focus: cx.focus_handle(),
            theme,
            hovered: None,
            drag: None,
            space_held: false,
            editing: None,
            editor,
            _editor_subscription: editor_subscription,
            prompt: None,
            guides: Vec::new(),
            label_hits: Vec::new(),
            previews: HashMap::new(),
        }
    }

    /// Replaces the shell theme.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        self.editor.update(cx, |editor, cx| {
            let mut colors = TextAreaColors::from_theme(&theme);
            colors.background = theme.surface_lowest;
            editor.set_colors(colors, cx);
        });
        cx.notify();
    }

    /// The absolute file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns whether the canvas differs from the bytes last read or written.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.scene.is_dirty()
    }

    /// Writes the canvas through Obsidian's formatter.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the file cannot be written.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(error) = &self.error {
            return Err(format!(
                "refusing to overwrite {} while it is unreadable: {error}",
                self.path.display()
            ));
        }
        let text = self.scene.to_json();
        if text == self.saved_text {
            self.scene.mark_saved();
            self.status = Some("Saved".to_owned());
            cx.emit(CanvasEvent::Dirty(false));
            cx.notify();
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        let temp = self.path.with_extension("canvas.painit-tmp");
        std::fs::write(&temp, &text)
            .map_err(|error| format!("could not write {}: {error}", temp.display()))?;
        if let Err(error) = std::fs::rename(&temp, &self.path) {
            let _ = std::fs::remove_file(&temp);
            return Err(format!(
                "could not replace {}: {error}",
                self.path.display()
            ));
        }
        self.saved_text = text;
        self.scene.mark_saved();
        self.status = Some("Saved".to_owned());
        cx.emit(CanvasEvent::Dirty(false));
        cx.notify();
        Ok(())
    }

    // ---- geometry ---------------------------------------------------------

    fn size(&self) -> (f64, f64) {
        (
            f64::from(f32::from(self.bounds.size.width)),
            f64::from(f32::from(self.bounds.size.height)),
        )
    }

    fn scale(&self) -> f64 {
        self.viewport.scale()
    }

    fn local(&self, position: gpui::Point<Pixels>) -> Point {
        Point::new(
            f64::from(f32::from(position.x - self.bounds.origin.x)),
            f64::from(f32::from(position.y - self.bounds.origin.y)),
        )
    }

    fn to_canvas(&self, position: gpui::Point<Pixels>) -> Point {
        self.viewport.to_canvas(self.local(position), self.size())
    }

    fn screen_rect(&self, rect: &Rect) -> Rect {
        self.viewport.rect_to_screen(*rect, self.size())
    }

    fn frame_bounds(&self, node: &Node) -> Bounds<Pixels> {
        let rect = self.screen_rect(&Rect::of(node));
        Bounds::new(
            point(
                self.bounds.origin.x + px(rect.x as f32),
                self.bounds.origin.y + px(rect.y as f32),
            ),
            size(px(rect.width as f32), px(rect.height as f32)),
        )
    }

    fn window_point(&self, at: Point) -> gpui::Point<Pixels> {
        let screen = self.viewport.to_screen(at, self.size());
        point(
            self.bounds.origin.x + px(screen.x as f32),
            self.bounds.origin.y + px(screen.y as f32),
        )
    }

    fn options() -> Options {
        Options::default()
    }

    // ---- operations -------------------------------------------------------

    fn edited(cx: &mut Context<Self>) {
        cx.emit(CanvasEvent::Dirty(true));
        cx.notify();
    }

    fn fit_all(&mut self) {
        self.viewport =
            Viewport::fit_nodes(self.scene.canvas.nodes.iter(), self.size(), FIT_PADDING)
                .unwrap_or_default();
        self.framed = true;
    }

    fn fit_selection(&mut self) {
        let nodes = self
            .scene
            .selection
            .nodes
            .iter()
            .filter_map(|id| self.scene.node(id));
        if let Some(viewport) = Viewport::fit_nodes(nodes, self.size(), FIT_PADDING) {
            self.viewport = viewport;
        }
    }

    fn add_text_at(&mut self, at: Point, text: &str, cx: &mut Context<Self>) -> String {
        self.scene.begin();
        let id = self.scene.add_text_card(at, text);
        self.scene.commit();
        Self::edited(cx);
        id
    }

    fn add_text_at_center(&mut self, cx: &mut Context<Self>) {
        let centre = self.viewport_center();
        let (width, height) = painit_core::canvas::DEFAULT_CARD;
        let id = self.add_text_at(
            Point::new(
                (centre.x - width / 2.0).round(),
                (centre.y - height / 2.0).round(),
            ),
            "",
            cx,
        );
        self.begin_edit(&id, cx);
    }

    fn viewport_center(&self) -> Point {
        Point::new(self.viewport.x, self.viewport.y)
    }

    fn begin_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_editor(cx);
        let Some(text) = self.scene.node(id).and_then(|node| node.text.clone()) else {
            return;
        };
        self.scene.begin();
        self.editing = Some(EditMode::Text(id.to_owned()));
        self.scene.selection = Selection::only_node(id);
        self.editor.update(cx, |editor, cx| {
            editor.set_content(text, cx);
        });
        cx.notify();
    }

    fn begin_group_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        self.close_editor(cx);
        let Some(label) = self
            .scene
            .node(id)
            .filter(|node| node.kind == NodeType::Group)
            .map(|node| node.label.clone().unwrap_or_default())
        else {
            return;
        };
        self.scene.begin();
        self.editing = Some(EditMode::GroupLabel(id.to_owned()));
        self.scene.selection = Selection::only_node(id);
        self.editor.update(cx, |editor, cx| {
            editor.set_content(label, cx);
        });
        cx.notify();
    }

    fn close_editor(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.scene.commit();
            cx.emit(CanvasEvent::Dirty(self.scene.is_dirty()));
        }
    }

    fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if self.scene.selection.is_empty() {
            return;
        }
        self.scene.begin();
        self.scene.delete_selection();
        self.scene.commit();
        Self::edited(cx);
    }

    fn nudge(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        self.scene.begin();
        self.scene.nudge_selection(dx, dy);
        self.scene.commit();
        Self::edited(cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        if self.scene.undo() {
            Self::edited(cx);
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if self.scene.redo() {
            Self::edited(cx);
        }
    }

    fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.viewport.zoom_step(ZOOM_STEP, self.size());
        cx.notify();
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.viewport.zoom_step(-ZOOM_STEP, self.size());
        cx.notify();
    }

    fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.viewport.reset();
        cx.notify();
    }

    fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        self.fit_all();
        cx.notify();
    }

    fn zoom_to_selection(&mut self, cx: &mut Context<Self>) {
        self.fit_selection();
        cx.notify();
    }

    fn duplicate(&mut self, cx: &mut Context<Self>) {
        if self.scene.selection.is_empty() {
            return;
        }
        self.scene.begin();
        let _ = self.scene.duplicate_selection(Point::new(GRID, GRID));
        self.scene.commit();
        Self::edited(cx);
    }

    fn group_selection(&mut self, cx: &mut Context<Self>) {
        if self.scene.selection.nodes.is_empty() {
            return;
        }
        self.scene.begin();
        let _ = self.scene.group_selection(40.0);
        self.scene.commit();
        Self::edited(cx);
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let clip = self.scene.copy_selection();
        if clip.nodes.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(clip.to_json()));
        self.status = Some("Copied".to_owned());
        cx.notify();
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let Ok(clip) = Canvas::from_json(&text) else {
            return;
        };
        self.scene.begin();
        let _ = self.scene.paste(&clip, None);
        self.scene.commit();
        Self::edited(cx);
    }

    fn add_file_card(&mut self, value: &str, cx: &mut Context<Self>) {
        let centre = self.viewport_center();
        let (width, height) = painit_core::canvas::DEFAULT_FILE_CARD;
        let (file, subpath) = value
            .split_once('#')
            .map_or((value, None), |(file, heading)| (file, Some(heading)));
        self.scene.begin();
        let id = self.scene.add_file_card(
            Point::new(
                (centre.x - width / 2.0).round(),
                (centre.y - height / 2.0).round(),
            ),
            file,
            subpath,
        );
        self.scene.commit();
        Self::edited(cx);
        self.scene.selection = Selection::only_node(&id);
    }

    fn add_link_card(&mut self, value: &str, cx: &mut Context<Self>) {
        let centre = self.viewport_center();
        let (width, height) = painit_core::canvas::DEFAULT_FILE_CARD;
        self.scene.begin();
        let id = self.scene.add_link_card(
            Point::new(
                (centre.x - width / 2.0).round(),
                (centre.y - height / 2.0).round(),
            ),
            value,
        );
        self.scene.commit();
        Self::edited(cx);
        self.scene.selection = Selection::only_node(&id);
    }

    fn open_prompt(&mut self, kind: PromptKind, cx: &mut Context<Self>) {
        let theme = self.theme;
        let input = cx.new(|cx| {
            TextArea::new(
                cx,
                InputMode::SingleLine,
                match kind {
                    PromptKind::File => "Vault note or attachment path (file#heading)",
                    PromptKind::Link => "https://example.com",
                },
                TextAreaColors::from_theme(&theme),
            )
        });
        let subscription = cx.subscribe(&input, move |this: &mut Self, entity, event, cx| {
            if let TextAreaEvent::Submitted { content } = event {
                let kind = this.prompt.as_ref().map(|prompt| prompt.kind);
                this.prompt = None;
                match kind {
                    Some(PromptKind::File) => this.add_file_card(content, cx),
                    Some(PromptKind::Link) => this.add_link_card(content, cx),
                    None => {}
                }
                let _ = entity;
            }
        });
        self.prompt = Some(Prompt {
            kind,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    // ---- input ------------------------------------------------------------

    fn handle_at(&self, local: Point) -> Option<(String, Handle, Rect)> {
        for id in &self.scene.selection.nodes {
            let node = self.scene.node(id)?;
            let screen = self.screen_rect(&Rect::of(node));
            if let Some(handle) = hit_handle(&screen, local, HANDLE) {
                return Some((id.clone(), handle, Rect::of(node)));
            }
        }
        None
    }

    fn connector_at(&self, local: Point) -> Option<(String, Side)> {
        let id = self.hovered.as_ref()?;
        let node = self.scene.node(id)?;
        let screen = self.screen_rect(&Rect::of(node));
        for side in [Side::Top, Side::Right, Side::Bottom, Side::Left] {
            let at = anchor(&screen, side);
            if at.distance(local) <= CONNECTOR_HIT {
                return Some((id.clone(), side));
            }
        }
        None
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let local = self.local(event.position);
        let at = self.to_canvas(event.position);
        if event.button == MouseButton::Middle
            || (event.button == MouseButton::Left && self.space_held)
        {
            self.drag = Some(Drag::Pan { last: local });
            return;
        }
        if event.button == MouseButton::Right {
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        let shift = event.modifiers.shift;
        if let Some((from, side)) = self.connector_at(local) {
            self.drag = Some(Drag::Connect { from, side, to: at });
            return;
        }
        if let Some((id, handle, origin)) = self.handle_at(local) {
            self.scene.begin();
            self.drag = Some(Drag::Resize {
                id,
                handle,
                origin,
                press: at,
            });
            return;
        }
        if let Some((id, _)) = self
            .label_hits
            .iter()
            .find(|(_, pill)| {
                local.x >= f64::from(f32::from(pill.origin.x - self.bounds.origin.x))
                    && local.x
                        <= f64::from(f32::from(
                            pill.origin.x + pill.size.width - self.bounds.origin.x,
                        ))
                    && local.y >= f64::from(f32::from(pill.origin.y - self.bounds.origin.y))
                    && local.y
                        <= f64::from(f32::from(
                            pill.origin.y + pill.size.height - self.bounds.origin.y,
                        ))
            })
            .cloned()
        {
            self.scene.selection = Selection::only_node(&id);
            cx.notify();
            return;
        }
        if let Some(index) = hit_node(&self.scene.canvas, at) {
            let id = self.scene.canvas.nodes[index].id.clone();
            if event.click_count == 2 {
                match self.scene.canvas.nodes[index].kind {
                    NodeType::Text => {
                        self.begin_edit(&id, cx);
                        let editor = self.editor.read(cx).focus_handle(cx);
                        window.focus(&editor, cx);
                        return;
                    }
                    NodeType::Group => {
                        self.begin_group_edit(&id, cx);
                        let editor = self.editor.read(cx).focus_handle(cx);
                        window.focus(&editor, cx);
                        return;
                    }
                    NodeType::File | NodeType::Link => {}
                }
            }
            if self.editing.as_ref().is_some_and(|mode| mode.id() != id) {
                self.close_editor(cx);
            }
            if shift {
                self.scene.selection.toggle_node(&id);
            } else if !self.scene.selection.has_node(&id) {
                self.scene.selection = Selection::only_node(&id);
            }
            self.scene.begin();
            self.drag = Some(Drag::Move {
                press: at,
                applied: Point::default(),
                primary: id,
                moved: false,
            });
            return;
        }
        if let Some(index) = hit_edge(&self.scene.canvas, at, EDGE_TOLERANCE / self.scale()) {
            let id = self.scene.canvas.edges[index].id.clone();
            if shift {
                self.scene.selection.toggle_edge(&id);
            } else {
                self.scene.selection = Selection::only_edge(&id);
            }
            return;
        }
        if event.modifiers.secondary(cx) {
            self.drag = Some(Drag::Create { start: at, end: at });
            return;
        }
        if event.click_count == 2 {
            let (width, height) = painit_core::canvas::DEFAULT_CARD;
            let id = self.add_text_at(
                Point::new((at.x - width / 2.0).round(), (at.y - height / 2.0).round()),
                "",
                cx,
            );
            self.begin_edit(&id, cx);
            let editor = self.editor.read(cx).focus_handle(cx);
            window.focus(&editor, cx);
            return;
        }
        if !shift {
            self.scene.selection.clear();
            self.close_editor(cx);
        }
        self.drag = Some(Drag::Marquee {
            start: at,
            end: at,
            additive: shift,
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let local = self.local(event.position);
        let at = self.to_canvas(event.position);
        let Some(drag) = self.drag.clone() else {
            let over = hit_node(&self.scene.canvas, at)
                .map(|index| self.scene.canvas.nodes[index].id.clone());
            if over != self.hovered {
                self.hovered = over;
                cx.notify();
            }
            return;
        };
        match drag {
            Drag::Pan { last } => {
                self.viewport.pan(local.x - last.x, local.y - last.y);
                self.drag = Some(Drag::Pan { last: local });
            }
            Drag::Marquee {
                start, additive, ..
            } => {
                self.drag = Some(Drag::Marquee {
                    start,
                    end: at,
                    additive,
                });
            }
            Drag::Move {
                press,
                applied,
                primary,
                moved,
            } => {
                let total = Point::new(at.x - press.x, at.y - press.y);
                if !moved && total.distance(Point::default()) * self.scale() < DRAG_THRESHOLD {
                    return;
                }
                if !moved {
                    self.scene.raise_selection();
                }
                self.scene
                    .move_selection(total.x - applied.x, total.y - applied.y);
                let mut applied = total;
                let mut options = Self::options();
                if event.modifiers.alt {
                    options = options.without_snapping();
                }
                if let Some(node) = self.scene.node(&primary) {
                    let anchor = Point::new(node.x, node.y);
                    let carried = self.scene.carried_nodes();
                    let rects: Vec<Rect> = carried
                        .iter()
                        .filter_map(|&index| self.scene.canvas.nodes.get(index))
                        .map(Rect::of)
                        .collect();
                    let others = canvas_options::snap_targets(&self.scene.canvas, &carried);
                    let correction = canvas_options::drag_correction(
                        &options,
                        anchor,
                        &rects,
                        &others,
                        self.scale(),
                        (
                            if total.x == 0.0 {
                                canvas_options::Axis::Still
                            } else {
                                canvas_options::Axis::Moved
                            },
                            if total.y == 0.0 {
                                canvas_options::Axis::Still
                            } else {
                                canvas_options::Axis::Moved
                            },
                        ),
                    );
                    self.scene.move_selection(correction.x, correction.y);
                    applied = Point::new(applied.x + correction.x, applied.y + correction.y);
                    self.guides = if options.snap_to_objects {
                        canvas_options::guides(&rects, &others)
                    } else {
                        Vec::new()
                    };
                }
                self.drag = Some(Drag::Move {
                    press,
                    applied,
                    primary,
                    moved: true,
                });
            }
            Drag::Resize {
                id,
                handle,
                origin,
                press,
            } => {
                let total = Point::new(at.x - press.x, at.y - press.y);
                let target = handle.resize(&origin, total.x, total.y, MIN_NODE);
                if let Some(node) = self.scene.node(&id) {
                    let now = Rect::of(node);
                    self.scene.set_node_rect(&id, target);
                    let _ = now;
                }
            }
            Drag::Connect { from, side, .. } => {
                self.drag = Some(Drag::Connect { from, side, to: at });
            }
            Drag::Create { start, .. } => {
                self.drag = Some(Drag::Create { start, end: at });
            }
        }
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.guides.clear();
        let at = self.to_canvas(event.position);
        match drag {
            Drag::Pan { .. } => {}
            Drag::Create { start, .. } => {
                let rect = Rect::between(start, at);
                let rect = Rect::new(
                    rect.x.round(),
                    rect.y.round(),
                    rect.width.max(MIN_NODE.0),
                    rect.height.max(MIN_NODE.1),
                );
                if rect.width.max(rect.height) * self.scale() >= DRAG_THRESHOLD {
                    let id = self.add_text_at(Point::new(rect.x, rect.y), "", cx);
                    self.scene.begin();
                    self.scene.set_node_rect(&id, rect);
                    self.scene.commit();
                    self.begin_edit(&id, cx);
                }
            }
            Drag::Marquee {
                start,
                end,
                additive,
            } => {
                let rect = Rect::between(start, end);
                let hits: Vec<String> = nodes_in(&self.scene.canvas, &rect)
                    .into_iter()
                    .filter_map(|index| self.scene.canvas.nodes.get(index))
                    .map(|node| node.id.clone())
                    .collect();
                if !additive {
                    self.scene.selection.clear();
                }
                for id in hits {
                    if !self.scene.selection.has_node(&id) {
                        self.scene.selection.nodes.push(id);
                    }
                }
            }
            Drag::Move { moved, .. } => {
                self.scene.commit();
                if moved {
                    Self::edited(cx);
                }
            }
            Drag::Resize { .. } => {
                self.scene.commit();
                Self::edited(cx);
            }
            Drag::Connect { from, side, .. } => {
                let target = hit_node(&self.scene.canvas, at)
                    .and_then(|index| self.scene.canvas.nodes.get(index))
                    .filter(|node| node.id != from && node.kind != NodeType::Group)
                    .map(|node| (node.id.clone(), facing_side(&Rect::of(node), at)));
                let Some((to, to_side)) = target else {
                    return;
                };
                self.scene.begin();
                self.scene.add_edge(&from, side, &to, to_side);
                self.scene.commit();
                Self::edited(cx);
                return;
            }
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, line_height: Pixels, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(line_height);
        let (mut dx, mut dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        let modifier = if event.modifiers.control || event.modifiers.platform {
            canvas_options::Modifier::Ctrl
        } else {
            canvas_options::Modifier::Plain
        };
        if Self::options().wheel_zooms(modifier) {
            self.viewport
                .zoom_at(dy * WHEEL_ZOOM, self.local(event.position), self.size());
        } else {
            if event.modifiers.shift && dx == 0.0 {
                std::mem::swap(&mut dx, &mut dy);
            }
            self.viewport.pan(dx, dy);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            if event.keystroke.key == "escape" {
                self.close_editor(cx);
                cx.notify();
            }
            return;
        }
        if self.prompt.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let ctrl = modifiers.control || modifiers.platform;
        let shift = modifiers.shift;
        match (key, ctrl, shift) {
            ("z", true, false) => self.undo(cx),
            ("z", true, true) | ("y", true, _) => self.redo(cx),
            ("a", true, _) => {
                self.scene.select_all();
                cx.notify();
            }
            ("d", true, _) => self.duplicate(cx),
            ("g", true, _) => self.group_selection(cx),
            ("c", true, _) => self.copy_selection(cx),
            ("v", true, _) => self.paste_clipboard(cx),
            ("=", true, _) => self.zoom_in(cx),
            ("-", true, _) => self.zoom_out(cx),
            ("0", true, _) => self.reset_zoom(cx),
            ("1", false, true) => self.zoom_to_fit(cx),
            ("2", false, true) => self.zoom_to_selection(cx),
            ("escape", false, _) => {
                self.scene.selection.clear();
                cx.notify();
            }
            ("delete" | "backspace", false, _) => self.delete_selection(cx),
            ("enter", false, _) => {
                if let Some(id) = self.scene.selection.nodes.first().cloned() {
                    match self.scene.node(&id).map(|node| node.kind) {
                        Some(NodeType::Text) => self.begin_edit(&id, cx),
                        Some(NodeType::Group) => self.begin_group_edit(&id, cx),
                        _ => {}
                    }
                }
            }
            ("left", false, _) => self.nudge(if shift { -NUDGE_LARGE } else { -NUDGE }, 0.0, cx),
            ("right", false, _) => self.nudge(if shift { NUDGE_LARGE } else { NUDGE }, 0.0, cx),
            ("up", false, _) => self.nudge(0.0, if shift { -NUDGE_LARGE } else { -NUDGE }, cx),
            ("down", false, _) => self.nudge(0.0, if shift { NUDGE_LARGE } else { NUDGE }, cx),
            ("space", false, _) => {
                self.space_held = true;
                cx.notify();
            }
            _ => {}
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.space_held = false;
            cx.notify();
        }
    }

    // ---- painting ---------------------------------------------------------

    fn prepaint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Hitbox {
        let had_size = self.bounds.size.width > px(0.0) && self.bounds.size.height > px(0.0);
        self.bounds = bounds;
        if !self.framed && (had_size || bounds.size.width > px(0.0)) {
            self.fit_all();
        }
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let theme = self.theme;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            self.paint_grid(window, theme);
            self.refresh_previews();
            if self.error.is_none() {
                self.paint_groups(window, theme, cx);
                self.paint_edges(window, theme);
                self.paint_cards(window, theme, cx);
                self.paint_selection(window, theme);
                self.paint_overlays(window, theme);
                self.paint_minimap(window, theme, cx);
            }
        });
    }

    fn refresh_previews(&mut self) {
        let visible = self.viewport.visible(self.size());
        let requests: Vec<(String, String, Option<String>)> =
            visible_nodes(&self.scene.canvas, &visible)
                .into_iter()
                .filter_map(|index| self.scene.canvas.nodes.get(index))
                .filter(|node| node.kind == NodeType::File)
                .filter_map(|node| {
                    let file = node.file.clone()?;
                    Some((preview_key(node), file, node.subpath.clone()))
                })
                .collect();
        for (key, file, subpath) in requests {
            if self.previews.contains_key(&key) {
                continue;
            }
            self.previews.insert(
                key,
                load_preview(&self.vault_root, &file, subpath.as_deref()),
            );
        }
    }

    fn paint_grid(&self, window: &mut Window, theme: Theme) {
        let scale = self.scale().max(f64::EPSILON);
        let doublings = (MIN_DOT_SPACING / (GRID * scale)).log2().ceil().max(0.0) as i32;
        let spacing = GRID * 2f64.powi(doublings);
        let visible = self.viewport.visible(self.size());
        let first_x = (visible.x / spacing).floor() * spacing;
        let first_y = (visible.y / spacing).floor() * spacing;
        let diameter = px(DOT_RADIUS * 2.0);
        let columns = ((visible.right() - first_x) / spacing).floor().max(0.0) as usize;
        let rows = ((visible.bottom() - first_y) / spacing).floor().max(0.0) as usize;
        for row in 0..=rows {
            let y = (row as f64).mul_add(spacing, first_y);
            for column in 0..=columns {
                let x = (column as f64).mul_add(spacing, first_x);
                let centre = self.window_point(Point::new(x, y));
                let mut quad = fill(
                    Bounds::new(
                        point(centre.x - px(DOT_RADIUS), centre.y - px(DOT_RADIUS)),
                        size(diameter, diameter),
                    ),
                    theme.border,
                );
                quad.corner_radii = Corners::all(px(DOT_RADIUS));
                window.paint_quad(quad);
            }
        }
    }

    fn card_color(node: &Node, theme: Theme) -> Option<Hsla> {
        match Color::parse(node.color.as_deref()) {
            Color::Default => None,
            Color::Preset(preset) => Some(match preset {
                1 => theme.danger,
                2 | 3 => theme.warning,
                4 => theme.success,
                5 => theme.info,
                _ => theme.accent,
            }),
            Color::Hex(value) => Some(gpui::rgb(value).into()),
        }
    }

    fn paint_groups(&mut self, window: &mut Window, theme: Theme, cx: &mut App) {
        self.label_hits.clear();
        let scale = self.scale();
        let visible = self.viewport.visible(self.size());
        for index in visible_nodes(&self.scene.canvas, &visible) {
            let node = &self.scene.canvas.nodes[index];
            if node.kind != NodeType::Group {
                continue;
            }
            let frame = self.frame_bounds(node);
            let color = Self::card_color(node, theme);
            let mut body = fill(
                frame,
                color.map_or(theme.panel, |mut color| {
                    color.a = 0.25;
                    color
                }),
            );
            body.corner_radii = Corners::all(px((CARD_RADIUS * scale) as f32));
            body.border_widths = Edges::all(px(1.5));
            body.border_color = color.unwrap_or(theme.border);
            window.paint_quad(body);
            if self
                .editing
                .as_ref()
                .is_some_and(|mode| mode.id() == node.id)
            {
                continue;
            }
            if let Some(label) = node.label.as_deref().filter(|label| !label.is_empty()) {
                let font = px((GROUP_LABEL_SIZE * (1.0 / scale.sqrt())) as f32);
                let line = shape_label(label, font, theme.muted, Some(frame.size.width), window);
                let height = font;
                let width = line.width + px(16.0);
                let origin = point(
                    frame.origin.x,
                    frame.origin.y - height - px((LABEL_GAP * (1.0 / scale.sqrt())) as f32),
                );
                let pill = Bounds::new(origin, size(width, height + px(8.0)));
                let mut quad = fill(pill, theme.surface_high);
                quad.corner_radii = Corners::all(px(RADIUS_S));
                quad.border_widths = Edges::all(px(1.0));
                quad.border_color = theme.border;
                window.paint_quad(quad);
                let _ = line.paint(
                    point(origin.x + px(8.0), origin.y + px(4.0)),
                    height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                self.label_hits.push((node.id.clone(), pill));
            }
        }
    }

    fn paint_edges(&self, window: &mut Window, theme: Theme) {
        let scale = self.scale();
        let width = EDGE_WIDTH * (1.0 / scale.sqrt()) as f32;
        let visible = self.viewport.visible(self.size());
        for edge in &self.scene.canvas.edges {
            let Some(path) = self.edge_path(edge) else {
                continue;
            };
            if !path.bounds().inflate(ARROW).intersects(&visible) {
                continue;
            }
            let selected = self.scene.selection.has_edge(&edge.id);
            let color = edge
                .color
                .as_deref()
                .and_then(|value| match Color::parse(Some(value)) {
                    Color::Default => None,
                    Color::Preset(preset) => Some(match preset {
                        1 => theme.danger,
                        2 | 3 => theme.warning,
                        4 => theme.success,
                        5 => theme.info,
                        _ => theme.accent,
                    }),
                    Color::Hex(value) => Some(gpui::rgb(value).into()),
                })
                .unwrap_or(theme.border);
            if selected {
                let mut halo = color;
                halo.a = 0.25;
                self.stroke_edge(&path, width * 4.0, halo, window);
            }
            self.stroke_edge(&path, width, color, window);
            let (from_end, to_end) = painit_core::canvas::edge_ends(edge);
            if let Some(node) = self.scene.node(&edge.from_node) {
                let side = edge
                    .from_side
                    .unwrap_or_else(|| facing_side(&Rect::of(node), path.to));
                self.paint_end(
                    anchor(&Rect::of(node), side),
                    side,
                    from_end,
                    width,
                    color,
                    window,
                );
            }
            if let Some(node) = self.scene.node(&edge.to_node) {
                let side = edge
                    .to_side
                    .unwrap_or_else(|| facing_side(&Rect::of(node), path.from));
                self.paint_end(
                    anchor(&Rect::of(node), side),
                    side,
                    to_end,
                    width,
                    color,
                    window,
                );
            }
        }
        if let Some(Drag::Connect { from, side, to }) = &self.drag {
            if let Some(node) = self.scene.node(from) {
                let start = anchor(&Rect::of(node), *side);
                let opposite = opposite_side(*side);
                let path = painit_core::canvas::edge_path_points(start, *side, *to, opposite);
                self.stroke_edge(&path, width, theme.accent, window);
            }
        }
    }

    fn edge_path(&self, edge: &Edge) -> Option<painit_core::canvas::EdgePath> {
        let from = self.scene.node(&edge.from_node)?;
        let to = self.scene.node(&edge.to_node)?;
        let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
        let from_side = edge
            .from_side
            .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
        let to_side = edge
            .to_side
            .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
        Some(edge_path(&from_rect, from_side, &to_rect, to_side))
    }

    fn paint_end(
        &self,
        at: Point,
        side: Side,
        arrow: painit_core::settings::EndStyle,
        width: f32,
        color: Hsla,
        window: &mut Window,
    ) {
        if arrow == painit_core::settings::EndStyle::Arrow {
            let normal = side_normal(side);
            let [tip, left, right] = arrow_head(at, Point::new(-normal.x, -normal.y), ARROW);
            let mut builder = PathBuilder::fill();
            builder.move_to(self.window_point(tip));
            builder.line_to(self.window_point(left));
            builder.line_to(self.window_point(right));
            builder.close();
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        } else {
            let (a, b) = edge_stub(at, side);
            let mut builder = PathBuilder::stroke(px(width));
            builder.move_to(self.window_point(a));
            builder.line_to(self.window_point(b));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
    }

    fn stroke_edge(
        &self,
        path: &painit_core::canvas::EdgePath,
        width: f32,
        color: Hsla,
        window: &mut Window,
    ) {
        let mut builder = PathBuilder::stroke(px(width));
        builder.move_to(self.window_point(path.from));
        builder.cubic_bezier_to(
            self.window_point(path.to),
            self.window_point(path.c1),
            self.window_point(path.c2),
        );
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }

    fn paint_cards(&self, window: &mut Window, theme: Theme, cx: &mut App) {
        let scale = self.scale();
        let visible = self.viewport.visible(self.size());
        for index in visible_nodes(&self.scene.canvas, &visible) {
            let node = &self.scene.canvas.nodes[index];
            if node.kind == NodeType::Group {
                continue;
            }
            let frame = self.frame_bounds(node);
            let color = Self::card_color(node, theme);
            let mut body = fill(frame, theme.panel_alt);
            body.corner_radii = Corners::all(px((CARD_RADIUS * scale) as f32));
            body.border_widths = Edges::all(px(1.5));
            body.border_color = color.unwrap_or(theme.border);
            window.paint_quad(body);
            if let Some(mut tint) = color {
                tint.a = 0.12;
                let mut quad = fill(frame, tint);
                quad.corner_radii = Corners::all(px((CARD_RADIUS * scale) as f32));
                window.paint_quad(quad);
            }
            if self.viewport.zoom <= ZOOM_THRESHOLD {
                continue;
            }
            let inner = Bounds::new(
                point(frame.origin.x + px(2.0), frame.origin.y + px(2.0)),
                size(
                    (frame.size.width - px(4.0)).max(px(0.0)),
                    (frame.size.height - px(4.0)).max(px(0.0)),
                ),
            );
            window.with_content_mask(Some(gpui::ContentMask { bounds: inner }), |window| {
                self.paint_card_content(node, frame, scale, theme, window, cx);
            });
        }
    }

    fn paint_card_content(
        &self,
        node: &Node,
        frame: Bounds<Pixels>,
        scale: f64,
        theme: Theme,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self
            .editing
            .as_ref()
            .is_some_and(|mode| mode.id() == node.id)
        {
            return;
        }
        let font = px((CARD_TEXT_SIZE * scale.min(1.5)) as f32);
        let pad = px((CARD_PAD * scale.min(1.5)) as f32);
        let origin = point(frame.origin.x + pad, frame.origin.y + pad);
        let max_width = (frame.size.width - pad * 2.0).max(px(10.0));
        let lines: Vec<String> = match node.kind {
            NodeType::Text => wrap_text(
                node.text.as_deref().unwrap_or_default(),
                ((f64::from(f32::from(max_width)) / f64::from(f32::from(font)) * 1.7) as usize)
                    .max(8),
            ),
            NodeType::File => self.previews.get(&preview_key(node)).map_or_else(
                || {
                    vec![node.file.as_deref().map_or_else(
                        || "Empty file card".to_owned(),
                        |file| file.rsplit('/').next().unwrap_or(file).to_owned(),
                    )]
                },
                |preview| preview.lines.clone(),
            ),
            NodeType::Link => vec![
                node.url
                    .as_deref()
                    .map_or_else(|| "Empty link card".to_owned(), str::to_owned),
            ],
            NodeType::Group => Vec::new(),
        };
        let line_height = font * LABEL_LINE_HEIGHT as f32;
        for (index, text) in lines.iter().take(20).enumerate() {
            if text.is_empty() && index == 0 && node.kind == NodeType::Text {
                let placeholder =
                    shape_label("Empty card", font, theme.faint, Some(max_width), window);
                let _ = placeholder.paint(origin, line_height, TextAlign::Left, None, window, cx);
                continue;
            }
            let line = shape_label(text, font, theme.foreground, Some(max_width), window);
            let _ = line.paint(
                point(origin.x, origin.y + line_height * index as f32),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        if node.kind == NodeType::File {
            if let Some(subpath) = node
                .subpath
                .as_deref()
                .filter(|subpath| !subpath.is_empty())
            {
                let line = shape_label(subpath, font, theme.link, Some(max_width), window);
                let _ = line.paint(
                    point(origin.x, origin.y + line_height * 1.2),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
        if node.kind != NodeType::Text {
            let label = match node.kind {
                NodeType::File => node
                    .file
                    .as_deref()
                    .map(|file| file.rsplit('/').next().unwrap_or(file)),
                NodeType::Link => node.url.as_deref(),
                _ => None,
            };
            if let Some(label) = label {
                let font = px((CARD_LABEL_SIZE) as f32);
                let line = shape_label(label, font, theme.muted, Some(frame.size.width), window);
                let _ = line.paint(
                    point(frame.origin.x, frame.origin.y - font - px(4.0)),
                    font,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    fn paint_selection(&self, window: &mut Window, theme: Theme) {
        let scale = self.scale();
        let ring = px((SELECTION_RING * scale).max(1.5) as f32);
        for id in &self.scene.selection.nodes {
            let Some(node) = self.scene.node(id) else {
                continue;
            };
            let frame = self.frame_bounds(node);
            let outline = Bounds::new(
                point(frame.origin.x - ring, frame.origin.y - ring),
                size(
                    frame.size.width + ring * 2.0,
                    frame.size.height + ring * 2.0,
                ),
            );
            let color = Self::card_color(node, theme).unwrap_or(theme.accent);
            let mut quad = fill(outline, gpui::transparent_black());
            quad.corner_radii = Corners::all(px((CARD_RADIUS * scale) as f32) + ring);
            quad.border_widths = Edges::all(ring);
            quad.border_color = color;
            window.paint_quad(quad);
            if self.scene.selection.nodes.len() == 1 {
                for handle in Handle::ALL {
                    let at = handle.position(&Rect::of(node));
                    let centre = self.window_point(at);
                    let dot_size = px(6.0);
                    let mut dot = fill(
                        Bounds::new(
                            point(centre.x - dot_size / 2.0, centre.y - dot_size / 2.0),
                            size(dot_size, dot_size),
                        ),
                        color,
                    );
                    dot.corner_radii = Corners::all(px(1.0));
                    window.paint_quad(dot);
                }
            }
        }
    }

    fn paint_overlays(&self, window: &mut Window, theme: Theme) {
        if self.drag.is_none() || matches!(self.drag, Some(Drag::Connect { .. })) {
            if let Some(node) = self.hovered.as_ref().and_then(|id| self.scene.node(id)) {
                let rect = self.screen_rect(&Rect::of(node));
                for side in [Side::Top, Side::Right, Side::Bottom, Side::Left] {
                    let at = anchor(&rect, side);
                    let centre = point(
                        self.bounds.origin.x + px(at.x as f32),
                        self.bounds.origin.y + px(at.y as f32),
                    );
                    let radius = px(CONNECTOR_RADIUS);
                    let mut quad = fill(
                        Bounds::new(
                            point(centre.x - radius, centre.y - radius),
                            size(radius * 2.0, radius * 2.0),
                        ),
                        theme.accent,
                    );
                    quad.corner_radii = Corners::all(radius);
                    quad.border_widths = Edges::all(px(1.5));
                    quad.border_color = theme.background;
                    window.paint_quad(quad);
                }
            }
        }
        for guide in &self.guides {
            let from = self.window_point(guide.from);
            let to = self.window_point(guide.to);
            let line = Bounds::from_corners(
                point(from.x.min(to.x) - px(0.5), from.y.min(to.y) - px(0.5)),
                point(from.x.max(to.x) + px(0.5), from.y.max(to.y) + px(0.5)),
            );
            window.paint_quad(fill(line, theme.accent));
            for at in &guide.points {
                let centre = self.window_point(*at);
                let radius = px(3.0);
                let mut dot = fill(
                    Bounds::new(
                        point(centre.x - radius, centre.y - radius),
                        size(radius * 2.0, radius * 2.0),
                    ),
                    theme.accent,
                );
                dot.corner_radii = Corners::all(radius);
                window.paint_quad(dot);
            }
        }
        let marquee = match &self.drag {
            Some(Drag::Marquee { start, end, .. } | Drag::Create { start, end }) => {
                Some(Rect::between(*start, *end))
            }
            _ => None,
        };
        if let Some(rect) = marquee {
            let screen = self.screen_rect(&rect);
            let mut wash = theme.accent;
            wash.a = 0.12;
            let mut quad = fill(
                Bounds::new(
                    point(
                        self.bounds.origin.x + px(screen.x as f32),
                        self.bounds.origin.y + px(screen.y as f32),
                    ),
                    size(px(screen.width as f32), px(screen.height as f32)),
                ),
                wash,
            );
            quad.border_widths = Edges::all(px(1.5));
            quad.border_color = theme.accent;
            window.paint_quad(quad);
        }
    }

    fn paint_minimap(&self, window: &mut Window, theme: Theme, cx: &mut App) {
        let Some(minimap) = Minimap::of(&self.scene.canvas) else {
            return;
        };
        let box_width = MINIMAP_SIZE.0;
        let box_height = MINIMAP_SIZE.1;
        let origin = point(
            self.bounds.origin.x + self.bounds.size.width - px(box_width) - px(MINIMAP_MARGIN),
            self.bounds.origin.y + self.bounds.size.height - px(box_height) - px(MINIMAP_MARGIN),
        );
        let background = Bounds::new(origin, size(px(box_width), px(box_height)));
        let mut quad = fill(background, theme.surface_high);
        quad.corner_radii = Corners::all(px(RADIUS_M));
        quad.border_widths = Edges::all(px(1.0));
        quad.border_color = theme.border;
        window.paint_quad(quad);
        let (scale, offset) = minimap.fit(f64::from(box_width - 8.0), f64::from(box_height - 8.0));
        let inner_origin = point(origin.x + px(4.0), origin.y + px(4.0));
        let map = |at: Point| {
            point(
                inner_origin.x
                    + px(offset.x as f32)
                    + px((at.x - minimap.view.x) as f32 * scale as f32),
                inner_origin.y
                    + px(offset.y as f32)
                    + px((at.y - minimap.view.y) as f32 * scale as f32),
            )
        };
        for card in minimap.groups.iter().chain(minimap.cards.iter()) {
            let top_left = map(Point::new(card.rect.x, card.rect.y));
            let rect = Bounds::new(
                top_left,
                size(
                    px((card.rect.width * scale) as f32),
                    px((card.rect.height * scale) as f32),
                ),
            );
            let color = card
                .color
                .as_deref()
                .and_then(|value| match Color::parse(Some(value)) {
                    Color::Default => None,
                    Color::Preset(preset) => Some(match preset {
                        1 => theme.danger,
                        2 | 3 => theme.warning,
                        4 => theme.success,
                        5 => theme.info,
                        _ => theme.accent,
                    }),
                    Color::Hex(value) => Some(gpui::rgb(value).into()),
                })
                .unwrap_or(theme.border);
            let mut tint = color;
            if card.group {
                tint.a = 0.18;
            }
            let quad = fill(rect, tint);
            window.paint_quad(quad);
        }
        for curve in &minimap.edges {
            let mut builder = PathBuilder::stroke(px(1.0));
            builder.move_to(map(curve.from));
            builder.line_to(map(curve.to));
            if let Ok(path) = builder.build() {
                window.paint_path(path, theme.faint);
            }
        }
        let _ = cx;
    }

    // ---- rendering --------------------------------------------------------

    fn render_controls(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_editor(&self) -> Option<AnyElement> {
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

    fn render_prompt(&self) -> Option<AnyElement> {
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

impl Render for CanvasView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let prepaint_entity = entity.clone();
        let paint_entity = entity.clone();
        let theme = self.theme;
        let editor = self.render_editor();
        let prompt = self.render_prompt();
        let controls = self.render_controls(cx);
        let toolbar = self.render_toolbar(cx);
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
            .children(error.map(|message| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x180B_08A0))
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

// ---- helpers ---------------------------------------------------------------

fn preview_key(node: &Node) -> String {
    format!(
        "{}\u{1}{}",
        node.file.as_deref().unwrap_or_default(),
        node.subpath.as_deref().unwrap_or_default()
    )
}

fn load_preview(root: &Path, file: &str, subpath: Option<&str>) -> Preview {
    let path = if Path::new(file).is_absolute() {
        PathBuf::from(file)
    } else {
        root.join(file)
    };
    let Ok(source) = std::fs::read_to_string(&path) else {
        return Preview { lines: Vec::new() };
    };
    let split = split_document(&source);
    let raw: Vec<&str> = split.body.lines().collect();
    let selected: Vec<&str> = if let Some(subpath) = subpath.filter(|subpath| !subpath.is_empty()) {
        match raw
            .iter()
            .position(|line| line.trim_start_matches('#').trim() == subpath.trim_start_matches('#'))
        {
            Some(start) => {
                let heading_level = raw[start].chars().take_while(|ch| *ch == '#').count();
                let end = raw
                    .iter()
                    .enumerate()
                    .skip(start + 1)
                    .find(|(_, line)| {
                        let level = line.chars().take_while(|ch| *ch == '#').count();
                        level > 0 && level <= heading_level
                    })
                    .map_or(raw.len(), |(index, _)| index);
                raw[start..end].to_vec()
            }
            None => Vec::new(),
        }
    } else {
        raw
    };
    let mut lines: Vec<String> = selected
        .iter()
        .map(|line| clean_preview_line(line))
        .collect();
    while lines.first().is_some_and(String::is_empty) {
        lines.remove(0);
    }
    lines.truncate(40);
    Preview { lines }
}

fn clean_preview_line(line: &str) -> String {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('>').map_or(trimmed, str::trim_start);
    let trimmed = trimmed.trim_start_matches('#').trim_start();
    let trimmed = trimmed.trim_start_matches(['-', '*', '+']).trim_start();
    if trimmed.len() > 160 {
        let mut cut: String = trimmed.chars().take(159).collect();
        cut.push('…');
        cut
    } else {
        trimmed.to_owned()
    }
}

fn resolve_path(path: &Path, vault_root: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        vault_root.join(path)
    }
}

fn parse_canvas(text: &str) -> Result<Canvas, String> {
    if text.trim().is_empty() {
        return Ok(Canvas::default());
    }
    Canvas::from_json(text).map_err(|error| error.to_string())
}

fn opposite_side(side: Side) -> Side {
    match side {
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
        Side::Left => Side::Right,
        Side::Right => Side::Left,
    }
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for source in text.lines() {
        if source.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in source.split(' ') {
            if !current.is_empty() {
                if current.chars().count() + 1 + word.chars().count() <= width {
                    current.push(' ');
                } else {
                    lines.push(std::mem::take(&mut current));
                }
            }
            current.push_str(word);
        }
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn shape_label(
    text: &str,
    font_size: Pixels,
    color: Hsla,
    max_width: Option<Pixels>,
    window: &mut Window,
) -> gpui::ShapedLine {
    let style = window.text_style();
    let shape = |text: SharedString, window: &mut Window| {
        let mut run = style.to_run(text.len());
        run.color = color;
        window
            .text_system()
            .shape_line(text, font_size, &[run], None)
    };
    let text = text.lines().next().unwrap_or("").to_owned();
    let line = shape(text.clone().into(), window);
    let Some(max) = max_width else {
        return line;
    };
    if line.width <= max || text.is_empty() {
        return line;
    }
    let share = f32::from(max) / f32::from(line.width).max(1.0);
    let keep = ((text.chars().count() as f64) * f64::from(share)).max(1.0) as usize;
    let cut: String = text.chars().take(keep.saturating_sub(1)).collect();
    shape(format!("{cut}…").into(), window)
}

/// The line height used by card content in tests.
pub const CARD_LINE_HEIGHT: f32 = CARD_TEXT_SIZE as f32 * LINE_HEIGHT_NORMAL;

#[cfg(test)]
mod tests {
    use super::{clean_preview_line, load_preview, parse_canvas, resolve_path, wrap_text};
    use std::path::Path;

    #[test]
    fn an_empty_file_is_an_empty_canvas() {
        assert_eq!(parse_canvas("").expect("empty").nodes.len(), 0);
        assert_eq!(parse_canvas("  \n").expect("blank").edges.len(), 0);
    }

    #[test]
    fn a_relative_path_resolves_against_the_vault() {
        assert_eq!(
            resolve_path(Path::new("Board.canvas"), Path::new("/vault")),
            Path::new("/vault/Board.canvas")
        );
        assert_eq!(
            resolve_path(Path::new("/tmp/Board.canvas"), Path::new("/vault")),
            Path::new("/tmp/Board.canvas")
        );
    }

    #[test]
    fn previews_strip_markdown_markers() {
        assert_eq!(clean_preview_line("## Heading"), "Heading");
        assert_eq!(clean_preview_line("> quote"), "quote");
        assert_eq!(clean_preview_line("- item"), "item");
    }

    #[test]
    fn previews_can_select_a_heading_section() {
        let dir = std::env::temp_dir().join(format!("painit-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("note.md");
        std::fs::write(
            &path,
            "---\ntitle: x\n---\n# A\nalpha\n# B\nbeta\ngamma\n# C\n",
        )
        .expect("note");
        let preview = load_preview(&dir, "note.md", Some("B"));
        assert_eq!(preview.lines, ["B", "beta", "gamma"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_wraps_on_words_and_keeps_blank_lines() {
        assert_eq!(wrap_text("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap_text("a\n\nb", 4), ["a", "", "b"]);
    }
}
