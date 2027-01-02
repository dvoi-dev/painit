//! The canvas tab: paints a `.canvas` file and edits it.
//!
//! The viewport math, geometry, hit testing, snapping, selection, and edit
//! history live in `painit_core::canvas`; this module is the GPUI glue. It
//! draws the dot grid, groups, edges, cards, selection, and minimap, turns
//! mouse and keyboard input into operations on the [`Scene`], and writes the
//! file back with the canvas JSON formatting through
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

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Corners, CursorStyle, Edges, Entity,
    EventEmitter, FocusHandle, Focusable, Hitbox, HitboxBehavior, Hsla, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels,
    Render, ScrollEvent, SharedString, Subscription, TextAlign, Window, canvas, div, fill, point,
    prelude::*, px, size,
};

use painit_core::ContentDigest;
use painit_core::canvas::minimap::Minimap;
use painit_core::canvas::options::{
    self as canvas_options, CanvasConfig, Hover, Options, SnapLines, SnapTarget, WheelBehavior,
};
use painit_core::canvas::{
    ARROW, CARD_RADIUS, Color, EDGE_TOLERANCE, EDGE_WIDTH, GRID, HANDLE, Handle, MIN_NODE, NUDGE,
    NUDGE_LARGE, Point, Rect, Scene, Selection, Viewport, WHEEL_ZOOM, anchor, arrow_head,
    edge_path, edge_stub, facing_side, hit_edge, hit_handle, hit_node, nodes_in, side_normal,
    visible_nodes,
};
use painit_core::frontmatter::split_document;
use painit_core::settings::{Canvas, Node, NodeType, Side};

use crate::session::ConflictKind;
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{FONT_UI_SMALL, LINE_HEIGHT_NORMAL, RADIUS_L, RADIUS_M, RADIUS_S, Theme};

pub mod embed;
mod export;
pub(crate) use export::export_png;
mod interaction;
mod paint;
mod render;
mod state;
mod store;
mod ui;

#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod tests;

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
const EDGE_LABEL_SIZE: f64 = 20.0;
const EDGE_LABEL_LINE: f64 = 26.0;
const EDGE_LABEL_PADDING: f64 = 6.0;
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
/// The `zoomBreakpoint` slider's range and step, as the Canvas settings tab.
const ZOOM_BREAKPOINT_MIN: f64 = -0.7;
const ZOOM_BREAKPOINT_MAX: f64 = 2.39;
const ZOOM_BREAKPOINT_STEP: f64 = 0.1;

use crate::vault_files::VaultFiles;
pub(crate) use embed::{EMBED_MAX_HEIGHT, EMBED_PADDING, minimap_element, minimap_of};
use store::CanvasStore;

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

/// Why a canvas was not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasSaveError {
    /// Another program changed or deleted the file since it was read.
    Conflict {
        /// What happened to the file.
        kind: ConflictKind,
        /// Digest of the text last read or written here.
        expected: ContentDigest,
        /// Digest of the text now on disk.
        observed: ContentDigest,
    },
    /// The file could not be read or written.
    Failed(String),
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

/// What a move or resize gathers once, so that each pointer event does not
/// search the whole board again.
struct DragCache {
    /// Indices of the nodes the drag changes.
    carried: Vec<usize>,
    /// Index of the node that snaps to the grid.
    primary: usize,
    /// The lines of the nodes that stay put.
    lines: SnapLines,
}

impl DragCache {
    fn new(scene: &Scene, primary: &str, carried: Vec<usize>) -> Option<Self> {
        let primary = scene.node_index(primary)?;
        let lines = SnapLines::new(&canvas_options::snap_targets(&scene.canvas, &carried));
        Some(Self {
            carried,
            primary,
            lines,
        })
    }

    fn rects(&self, scene: &Scene) -> Vec<Rect> {
        self.carried
            .iter()
            .filter_map(|&index| scene.canvas.nodes.get(index))
            .map(Rect::of)
            .collect()
    }
}

/// How often an open canvas looks for changes on disk.
const DISK_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Enough of a file's metadata to tell that it changed.
type FileStamp = (Option<SystemTime>, u64);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok(), metadata.len()))
}

fn vault_file_stamp(root: &Path, file: &str) -> Option<FileStamp> {
    file_stamp(&crate::vault_files::resolve(root, Path::new(file))?)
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
    files: VaultFiles,
    saved_text: String,
    /// The canvas file as last looked at by the disk check.
    disk_stamp: Option<FileStamp>,
    error: Option<String>,
    status: Option<String>,
    viewport: Viewport,
    framed: bool,
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
    theme: Theme,
    hovered: Option<String>,
    drag: Option<Drag>,
    /// What the current drag collected when it first moved.
    drag_cache: Option<DragCache>,
    /// Where the pointer last was, in window pixels.
    pointer: gpui::Point<Pixels>,
    /// The cursor the pointer position and interaction ask for.
    cursor: CursorStyle,
    space_held: bool,
    editing: Option<EditMode>,
    editor: Entity<TextArea>,
    _editor_subscription: Subscription,
    prompt: Option<Prompt>,
    guides: Vec<canvas_options::Guide>,
    label_hits: Vec<(String, Bounds<Pixels>)>,
    previews: HashMap<String, Preview>,
    /// Preview keys whose background load has not completed yet, with the
    /// request that must still be current for its result to be kept.
    preview_in_flight: HashMap<String, u64>,
    preview_request: u64,
    /// The vault's `.painit/canvas.json` settings.
    config: CanvasConfig,
    store: CanvasStore,
    /// Read-only is per view and never written to disk.
    read_only: bool,
    settings_open: bool,
    palette_open: bool,
}

/// The text a file card shows under its name.
#[derive(Debug, Clone)]
struct Preview {
    lines: Vec<String>,
    /// The picture of an embedded `.canvas` file card, when it has one.
    minimap: Option<Minimap>,
    /// The file when it was read, `None` when it was not there.
    stamp: Option<FileStamp>,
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

/// Loads the vault's `.painit/canvas.json` options for Settings.
#[must_use]
pub(crate) fn vault_config(files: &VaultFiles) -> CanvasConfig {
    CanvasStore::for_vault(files).load()
}

/// Saves the vault's `.painit/canvas.json` options from Settings.
///
/// # Errors
///
/// Returns a diagnostic when the file exists and is not valid JSON or cannot
/// be written.
pub(crate) fn save_vault_config(files: &VaultFiles, config: &CanvasConfig) -> Result<(), String> {
    CanvasStore::for_vault(files).save(config)
}

fn preview_key(node: &Node) -> String {
    format!(
        "{}\u{1}{}",
        node.file.as_deref().unwrap_or_default(),
        node.subpath.as_deref().unwrap_or_default()
    )
}

/// The vault file a preview key reads, without its subpath.
fn preview_file(key: &str) -> &str {
    key.split_once('\u{1}').map_or(key, |(file, _)| file)
}

/// Normalizes a vault path for preview invalidation matching.
fn normalized_preview_path(root: &Path, value: &str) -> String {
    let normalized = value.replace('\\', "/");
    let path = Path::new(&normalized);
    let relative = path.strip_prefix(root).unwrap_or(path);
    let mut relative = relative.to_string_lossy().replace('\\', "/");
    while let Some(rest) = relative.strip_prefix("./") {
        relative = rest.to_owned();
    }
    relative
}

/// Whether a changed vault path refers to the file a preview key reads.
fn preview_matches_change(root: &Path, file: &str, changed: &str) -> bool {
    let file = normalized_preview_path(root, file);
    let (changed, directory) = if let Some(prefix) = changed.strip_suffix(['/', '\\']) {
        (normalized_preview_path(root, prefix), true)
    } else {
        (normalized_preview_path(root, changed), false)
    };
    if directory {
        file == changed
            || file
                .strip_prefix(&changed)
                .is_some_and(|rest| rest.starts_with('/'))
    } else {
        file == changed
    }
}

/// The largest file a card shows a preview of. The preview is a few lines.
const MAX_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;

fn load_preview(root: &Path, file: &str, subpath: Option<&str>) -> Preview {
    // Taken before the read, so that a write during it is noticed.
    let stamp = vault_file_stamp(root, file);
    let source = crate::vault_files::read_text(root, Path::new(file), MAX_PREVIEW_BYTES);
    if Path::new(file)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("canvas"))
    {
        let minimap = source
            .and_then(|text| parse_canvas(&text).ok())
            .and_then(|canvas| Minimap::of(&canvas));
        return Preview {
            lines: Vec::new(),
            minimap,
            stamp,
        };
    }
    let Some(source) = source else {
        return Preview {
            lines: Vec::new(),
            minimap: None,
            stamp,
        };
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
    Preview {
        lines,
        minimap: None,
        stamp,
    }
}

impl CanvasView {
    /// Drops cached previews and in-flight loads for every file card.
    fn clear_previews(&mut self) {
        self.previews.clear();
        self.preview_in_flight.clear();
    }

    /// Drops previews of any file card that reads one of `changed` vault paths.
    pub(crate) fn invalidate_referenced_previews(
        &mut self,
        changed: &[String],
        cx: &mut Context<Self>,
    ) {
        if changed.is_empty() || (self.previews.is_empty() && self.preview_in_flight.is_empty()) {
            return;
        }
        let root = self.files.root();
        let matches = |key: &str| {
            let file = preview_file(key);
            changed
                .iter()
                .any(|path| preview_matches_change(root, file, path))
        };
        let before = self.previews.len() + self.preview_in_flight.len();
        self.previews.retain(|key, _| !matches(key));
        self.preview_in_flight.retain(|key, _| !matches(key));
        if self.previews.len() + self.preview_in_flight.len() != before {
            cx.notify();
        }
    }

    /// Drops every preview after a change whose affected paths are unknown.
    pub(crate) fn invalidate_all_previews(&mut self, cx: &mut Context<Self>) {
        if self.previews.is_empty() && self.preview_in_flight.is_empty() {
            return;
        }
        self.clear_previews();
        cx.notify();
    }

    /// Sizes the view to show every card and starts its preview loads.
    #[cfg(test)]
    pub(crate) fn load_visible_previews_for_test(&mut self, cx: &mut Context<Self>) {
        self.bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        self.fit_all();
        self.refresh_previews(cx);
    }

    #[cfg(test)]
    pub(crate) fn preview_count(&self) -> usize {
        self.previews.len()
    }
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
