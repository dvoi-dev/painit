//! Graph view: a canvas of notes and links with pan, zoom, drag, and hover.
//!
//! The view is a pure GPUI shell over [`painit_core::graph`]: node and edge
//! building, filters, local-graph walks, and the force simulation are core
//! logic. This module owns the camera, pointer handling, painting, and the
//! settings panel that writes `.painit/graph.json`.

mod panel;
mod store;

use crate::vault_files::VaultFiles;
pub use store::GraphStore;

actions!(graph_value, [CancelValueEdit]);

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Corners, CursorStyle, DispatchPhase, Entity,
    EventEmitter, FocusHandle, Focusable, HitboxBehavior, Hsla, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point,
    ScrollEvent, SharedString, Task, TextAlign, Window, actions, canvas, div, fill, point,
    prelude::*, px, rgb, size,
};
use painit_core::graph::{
    Body, Forces, GraphColor, GraphConfig, GraphSource, Layout, LocalOptions, Node, NodeKind, STEP,
    build_source, schedule, shown_at,
};

use crate::icons::{IconName, icon};
use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{RADIUS_M, RADIUS_S, Theme};

/// How long after the last panel change the graph waits before writing
/// `graph.json`.
const SAVE_DELAY: Duration = Duration::from_millis(300);
const MIN_SCALE: f32 = 0.05;
const MAX_SCALE: f32 = 8.0;
/// Height reserved for the header so pointer events there do not pan the
/// canvas underneath.
const HEADER_HEIGHT: f32 = 52.0;
/// Panel width plus its right margin, kept in step with `panel.rs`.
const PANEL_WIDTH: f32 = 264.0;
const PANEL_MARGIN: f32 = 12.0;

/// Looks up one file's creation time in Unix milliseconds. It may block.
pub type CreatedLookup = Arc<dyn Fn(&str) -> Option<u64> + Send + Sync>;

/// Something the graph view asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphEvent {
    /// A note node was clicked.
    OpenNote(String),
    /// The pointer entered or left a note node.
    HoverNote(Option<String>),
    /// The close button or Escape was pressed.
    Close,
}

/// Whether the settings panel is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelState {
    Open,
    Closed,
}

impl PanelState {
    const fn is_open(self) -> bool {
        matches!(self, Self::Open)
    }

    /// Reads the persisted panel state. A fresh graph starts with the popover
    /// closed so the canvas is unobstructed.
    fn from_config(config: &GraphConfig) -> Self {
        if config.close.unwrap_or(true) {
            Self::Closed
        } else {
            Self::Open
        }
    }
}

/// Visual state of a graph toolbar button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolbarState {
    Active,
    Inactive,
}

impl ToolbarState {
    const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Whether the force simulation has a task running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SimulationState {
    Idle,
    Running,
}

impl SimulationState {
    const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }
}

/// Whether the camera follows the layout or the user has taken it over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Camera {
    Auto,
    User,
}

impl Camera {
    const fn is_auto(self) -> bool {
        matches!(self, Self::Auto)
    }
}

/// A drag in progress: a node, or the background for panning.
struct Drag {
    node: Option<usize>,
    start: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
}

/// A timelapse in progress: when each node comes back and how many steps are
/// on screen now.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Timelapse {
    steps: Vec<usize>,
    total: usize,
    shown: usize,
}

/// The graph view entity.
pub struct GraphView {
    focus_handle: FocusHandle,
    theme: Theme,
    source: GraphSource,
    store: Option<GraphStore>,
    config: GraphConfig,
    local_options: LocalOptions,
    /// The note a local graph centres on, when one is open.
    current: Option<String>,
    /// The local graph's centre, or `None` for the global graph.
    local: Option<String>,
    search_input: Entity<TextArea>,
    value_input: Entity<TextArea>,
    /// The slider whose value the numeric field is editing, if any.
    editing_slider: Option<panel::Slider>,
    /// The slider being dragged, if any.
    slider_drag: Option<panel::Slider>,
    /// Focus the graph's own handle on the next frame, after an inline field
    /// closes with Enter, Escape, or a click elsewhere.
    pending_focus: bool,
    _subscriptions: Vec<gpui::Subscription>,
    panel: PanelState,
    #[allow(
        dead_code,
        reason = "the handle keeps the debounced save task alive; it is never read"
    )]
    save_task: Option<Task<()>>,
    nodes: Arc<Vec<Node>>,
    edges: Arc<Vec<(usize, usize)>>,
    neighbors: Arc<Vec<Vec<usize>>>,
    index: HashMap<String, usize>,
    layout: Arc<Mutex<Layout>>,
    simulation: SimulationState,
    scale: f32,
    offset: Point<f32>,
    bounds: Bounds<Pixels>,
    hovered: Option<usize>,
    drag: Option<Drag>,
    camera: Camera,
    timelapse: Option<Timelapse>,
    #[allow(
        dead_code,
        reason = "the handle keeps the timelapse task alive; it is never read"
    )]
    timelapse_task: Option<Task<()>>,
    /// Creation times already looked up, by vault path.
    created: HashMap<String, Option<u64>>,
    /// Whether a background lookup of creation times is running.
    times_pending: bool,
    /// Start the timelapse once the pending creation times arrive.
    timelapse_requested: bool,
}

impl std::fmt::Debug for GraphView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GraphView")
            .field("nodes", &self.nodes.len())
            .field("edges", &self.edges.len())
            .field("local", &self.local)
            .field("scale", &self.scale)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<GraphEvent> for GraphView {}

impl Focusable for GraphView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl GraphView {
    /// Creates a graph view over `source`, loading `.painit/graph.json` from
    /// `root` when a vault is open.
    pub fn new(
        cx: &mut Context<Self>,
        source: GraphSource,
        files: Option<&VaultFiles>,
        current: Option<String>,
        theme: Theme,
    ) -> Self {
        let store = files.map(GraphStore::for_vault);
        let config = store
            .as_ref()
            .map_or_else(GraphConfig::default, GraphStore::load);
        let search_input = cx.new(|cx| {
            let mut area = TextArea::new(
                cx,
                InputMode::SingleLine,
                "Search files…",
                TextAreaColors::from_theme(&theme),
            );
            area.set_key_context("GraphSearch");
            area.set_a11y_label("Search graph");
            area.load_content(config.search.clone().unwrap_or_default(), cx);
            area
        });
        let value_input = cx.new(|cx| {
            let mut area = TextArea::new(
                cx,
                InputMode::SingleLine,
                "",
                TextAreaColors::from_theme(&theme),
            );
            area.set_key_context("GraphValue");
            area.set_a11y_label("Graph property value");
            area
        });
        let subscriptions = vec![
            cx.subscribe(
                &search_input,
                |this: &mut Self, input, event: &TextAreaEvent, cx| {
                    if let TextAreaEvent::Changed { .. } = event {
                        let text = input.read(cx).content().to_owned();
                        if this.config.search.as_deref().unwrap_or("") != text {
                            this.config.search = Some(text);
                            this.rebuild(cx);
                            this.schedule_save(cx);
                        }
                    }
                },
            ),
            cx.subscribe(
                &value_input,
                |this: &mut Self, _, event: &TextAreaEvent, cx| {
                    if matches!(event, TextAreaEvent::Submitted { .. }) {
                        this.commit_value_edit(cx);
                    }
                },
            ),
        ];
        let graph = build_source(&source, &config, None, LocalOptions::default());
        let panel = PanelState::from_config(&config);
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            theme,
            source,
            store,
            config,
            local_options: LocalOptions::default(),
            current,
            local: None,
            search_input,
            value_input,
            editing_slider: None,
            slider_drag: None,
            pending_focus: false,
            _subscriptions: subscriptions,
            panel,
            save_task: None,
            nodes: Arc::new(graph.nodes),
            edges: Arc::new(graph.edges),
            neighbors: Arc::new(graph.neighbors),
            index: HashMap::new(),
            layout: Arc::new(Mutex::new(Layout::new(0, Vec::new(), Forces::default()))),
            simulation: SimulationState::Idle,
            scale: 1.0,
            offset: point(0.0, 0.0),
            bounds: Bounds::default(),
            hovered: None,
            drag: None,
            camera: Camera::Auto,
            timelapse: None,
            timelapse_task: None,
            created: HashMap::new(),
            times_pending: false,
            timelapse_requested: false,
        };
        view.reindex();
        view.rebuild_layout(cx);
        view
    }

    /// Applies a new theme to the canvas and search field.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        let colors = TextAreaColors::from_theme(&theme);
        self.search_input
            .update(cx, |input, cx| input.set_colors(colors, cx));
        self.value_input
            .update(cx, |input, cx| input.set_colors(colors, cx));
        cx.notify();
    }

    /// Replaces the vault snapshot the graph is built from and rebuilds it.
    pub fn set_source(&mut self, mut source: GraphSource, cx: &mut Context<Self>) {
        source.set_created_times(|path| self.created.get(path).copied().flatten());
        if self.source == source {
            return;
        }
        self.source = source;
        self.rebuild(cx);
    }

    /// Looks up the creation times not known yet on a background thread.
    pub fn load_created_times(&mut self, lookup: CreatedLookup, cx: &mut Context<Self>) {
        if self.times_pending {
            return;
        }
        let missing: Vec<String> = self
            .source
            .notes
            .iter()
            .map(|note| &note.path)
            .chain(&self.source.attachments)
            .filter(|path| !self.created.contains_key(path.as_str()))
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        self.times_pending = true;
        let task = cx.background_spawn({
            let lookup = Arc::clone(&lookup);
            async move {
                missing
                    .into_iter()
                    .map(|path| {
                        let time = lookup(&path);
                        (path, time)
                    })
                    .collect::<Vec<_>>()
            }
        });
        cx.spawn(async move |this, cx| {
            let times = task.await;
            let _ = this.update(cx, |view, cx| {
                view.times_pending = false;
                view.created.extend(times);
                view.source
                    .set_created_times(|path| view.created.get(path).copied().flatten());
                // The source may have gained files while this ran.
                view.load_created_times(lookup, cx);
                if !view.times_pending && std::mem::take(&mut view.timelapse_requested) {
                    view.start_timelapse(cx);
                }
            });
        })
        .detach();
    }

    /// Moves the local graph centre to the note the user last opened.
    pub fn set_current(&mut self, current: Option<String>, cx: &mut Context<Self>) {
        if self.current == current {
            return;
        }
        let local = self.local.is_some();
        self.current = current;
        if local {
            self.local = self.current.clone();
            self.camera = Camera::Auto;
            self.rebuild(cx);
        }
        cx.notify();
    }

    /// The note the local graph centres on, or `None` for the global graph.
    #[must_use]
    pub fn current_path(&self) -> Option<&str> {
        self.current.as_deref()
    }

    /// Whether the graph shows the local neighbourhood of [`Self::current_path`].
    #[must_use]
    pub fn local_mode(&self) -> bool {
        self.local.is_some()
    }

    fn set_panel(&mut self, state: PanelState, cx: &mut Context<Self>) {
        if state == PanelState::Closed {
            self.cancel_value_edit(cx);
        }
        self.panel = state;
        self.config.close = Some(!state.is_open());
        self.schedule_save(cx);
        cx.notify();
    }

    fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel.is_open() {
            PanelState::Closed
        } else {
            PanelState::Open
        };
        self.set_panel(next, cx);
    }

    fn cancel_value_edit_action(
        &mut self,
        _: &CancelValueEdit,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_value_edit(cx);
    }

    fn reindex(&mut self) {
        self.index = self
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id.clone(), index))
            .collect();
    }

    /// Rebuilds nodes and edges for the current filters and local scope.
    ///
    /// Nodes that stay keep their place, and the simulation is only reheated
    /// when the nodes or links differ.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let graph = build_source(
            &self.source,
            &self.config,
            self.local.as_deref(),
            self.local_options,
        );
        let unmoved = graph.nodes.len() == self.nodes.len()
            && graph
                .nodes
                .iter()
                .zip(self.nodes.iter())
                .all(|(next, old)| next.id == old.id)
            && graph.edges == *self.edges;
        if unmoved {
            self.nodes = Arc::new(graph.nodes);
            self.neighbors = Arc::new(graph.neighbors);
            self.apply_forces(cx);
            cx.notify();
            return;
        }
        let same_topology = edge_ids(&self.nodes, &self.edges)
            == edge_ids(&graph.nodes, &graph.edges)
            && graph.nodes.len() == self.nodes.len()
            && graph
                .nodes
                .iter()
                .all(|node| self.index.contains_key(&node.id));
        let (placed, alpha) = {
            let layout = lock_layout(&self.layout);
            let placed: HashMap<String, Body> = self
                .nodes
                .iter()
                .zip(&layout.bodies)
                .map(|(node, body)| (node.id.clone(), body.clone()))
                .collect();
            (placed, layout.alpha)
        };
        self.timelapse = None;
        self.timelapse_task = None;
        self.nodes = Arc::new(graph.nodes);
        self.edges = Arc::new(graph.edges);
        self.neighbors = Arc::new(graph.neighbors);
        self.set_hovered(None, cx);
        self.drag = None;
        self.reindex();

        let mut layout = self.new_layout();
        for (index, (node, body)) in self.nodes.iter().zip(&mut layout.bodies).enumerate() {
            if let Some(old) = placed.get(&node.id) {
                body.x = old.x;
                body.y = old.y;
                body.vx = old.vx;
                body.vy = old.vy;
                body.pinned = false;
            } else if let Some(near) = self.neighbors.get(index).and_then(|neighbors| {
                neighbors
                    .iter()
                    .find_map(|&other| placed.get(&self.nodes.get(other)?.id))
            }) {
                // Beside a neighbor, offset by the spiral so two newcomers
                // never start on the same point.
                body.x = near.x + body.x.clamp(-20.0, 20.0) + 1.0;
                body.y = near.y + body.y.clamp(-20.0, 20.0) + 1.0;
            }
        }
        if !placed.is_empty() {
            layout.alpha = alpha;
            if !same_topology {
                layout.reheat();
            }
        }
        self.run_layout(layout, cx);
    }

    /// Takes over changed force settings without moving any node.
    fn apply_forces(&mut self, cx: &mut Context<Self>) {
        let forces = Forces::from_config(&self.config);
        {
            let mut layout = lock_layout(&self.layout);
            if layout.forces == forces {
                return;
            }
            layout.forces = forces;
            layout.reheat();
        }
        self.start_simulation(cx);
    }

    fn new_layout(&self) -> Layout {
        Layout::new(
            self.nodes.len(),
            self.edges.as_ref().clone(),
            Forces::from_config(&self.config),
        )
    }

    fn rebuild_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.new_layout();
        self.run_layout(layout, cx);
    }

    fn run_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.layout = Arc::new(Mutex::new(layout));
        self.simulation = SimulationState::Idle;
        self.start_simulation(cx);
        if self.camera.is_auto() {
            self.fit();
        }
        cx.notify();
    }

    fn start_simulation(&mut self, cx: &mut Context<Self>) {
        if self.simulation.is_running() || self.nodes.is_empty() {
            return;
        }
        self.simulation = SimulationState::Running;
        let layout = Arc::clone(&self.layout);
        // The task steps its own copy; the shared layout is only touched to
        // read pins/forces and to publish the new positions.
        let working = Arc::new(Mutex::new(lock_layout(&layout).clone()));
        cx.spawn(async move |this, cx| {
            loop {
                let shared = Arc::clone(&layout);
                let working = Arc::clone(&working);
                let settled = cx
                    .background_executor()
                    .spawn(async move {
                        let mut working = lock_layout(&working);
                        {
                            let current = lock_layout(&shared);
                            working.forces = current.forces;
                            working.alpha = current.alpha;
                            for (working_body, current_body) in
                                working.bodies.iter_mut().zip(&current.bodies)
                            {
                                working_body.pinned = current_body.pinned;
                                if current_body.pinned {
                                    working_body.x = current_body.x;
                                    working_body.y = current_body.y;
                                }
                            }
                        }
                        for _ in 0..2 {
                            working.step();
                        }
                        let settled = working.is_settled();
                        {
                            let mut current = lock_layout(&shared);
                            for (current_body, working_body) in
                                current.bodies.iter_mut().zip(&working.bodies)
                            {
                                current_body.x = working_body.x;
                                current_body.y = working_body.y;
                                current_body.vx = working_body.vx;
                                current_body.vy = working_body.vy;
                            }
                            current.alpha = working.alpha;
                            current.iterations = working.iterations;
                        }
                        settled
                    })
                    .await;
                let alive = this
                    .update(cx, |view, cx| {
                        if view.camera.is_auto() && view.drag.is_none() {
                            view.fit();
                        }
                        cx.notify();
                        Arc::ptr_eq(&view.layout, &layout)
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                if settled {
                    this.update(cx, |view, _| view.simulation = SimulationState::Idle)
                        .ok();
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            }
        })
        .detach();
    }

    fn reheat(&mut self, cx: &mut Context<Self>) {
        lock_layout(&self.layout).reheat();
        self.start_simulation(cx);
    }

    /// Frames the whole layout in the canvas.
    fn fit(&mut self) {
        let width = f32::from(self.bounds.size.width);
        let height = f32::from(self.bounds.size.height);
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = lock_layout(&self.layout).bounds();
        let world_width = (x1 - x0).max(1.0) + 120.0;
        let world_height = (y1 - y0).max(1.0) + 120.0;
        self.scale = (width / world_width)
            .min(height / world_height)
            .clamp(0.05, 1.5);
        self.offset = point(
            -f32::midpoint(x0, x1) * self.scale,
            -f32::midpoint(y0, y1) * self.scale,
        );
    }

    fn center(&self) -> Point<f32> {
        point(
            f32::from(self.bounds.origin.x + self.bounds.size.width / 2.0) + self.offset.x,
            f32::from(self.bounds.origin.y + self.bounds.size.height / 2.0) + self.offset.y,
        )
    }

    fn to_screen(&self, x: f32, y: f32) -> Point<Pixels> {
        let center = self.center();
        point(
            px(x.mul_add(self.scale, center.x)),
            px(y.mul_add(self.scale, center.y)),
        )
    }

    fn to_world(&self, position: Point<Pixels>) -> (f32, f32) {
        let center = self.center();
        (
            (f32::from(position.x) - center.x) / self.scale.max(MIN_SCALE),
            (f32::from(position.y) - center.y) / self.scale.max(MIN_SCALE),
        )
    }

    fn node_radius(&self, node: &Node) -> f32 {
        let multiplier = self.config.node_size_multiplier.unwrap_or(1.0);
        count_as_f32(node.degree).sqrt().mul_add(1.55, 3.5) * multiplier
    }

    fn label_threshold(&self) -> f32 {
        let count = count_as_f32(self.nodes.len().max(1));
        let fade = self.config.text_fade_multiplier.unwrap_or(0.0);
        let base = (count / 120.0).ln().max(0.0).mul_add(0.3, 0.25);
        fade.mul_add(0.35, base)
    }

    fn hit_test(&self, position: Point<Pixels>) -> Option<usize> {
        let (world_x, world_y) = self.to_world(position);
        let layout = lock_layout(&self.layout);
        let mut best: Option<(usize, f32)> = None;
        for (index, body) in layout.bodies.iter().enumerate() {
            if !self.node_visible(index) {
                continue;
            }
            let Some(node) = self.nodes.get(index) else {
                break;
            };
            let radius = (self.node_radius(node) + 4.0) / self.scale.max(MIN_SCALE);
            let distance = (body.x - world_x).mul_add(body.x - world_x, (body.y - world_y).powi(2));
            if distance <= radius * radius && best.is_none_or(|(_, best)| distance < best) {
                best = Some((index, distance));
            }
        }
        drop(layout);
        best.map(|(index, _)| index)
    }

    /// Whether `position` lands on the header or the open settings panel.
    fn over_chrome(&self, position: Point<Pixels>) -> bool {
        let origin_y = f32::from(self.bounds.origin.y);
        if f32::from(position.y) < origin_y + HEADER_HEIGHT {
            return true;
        }
        let right = f32::from(self.bounds.origin.x + self.bounds.size.width);
        let panel_reach = PANEL_MARGIN.mul_add(2.0, PANEL_WIDTH);
        self.panel.is_open() && f32::from(position.x) > right - panel_reach
    }

    fn zoom_at(&mut self, factor: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.camera = Camera::User;
        let (world_x, world_y) = self.to_world(at);
        self.scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let target = self.to_screen(world_x, world_y);
        self.offset.x += f32::from(at.x) - f32::from(target.x);
        self.offset.y += f32::from(at.y) - f32::from(target.y);
        cx.notify();
    }

    fn reset_view(&mut self, cx: &mut Context<Self>) {
        self.camera = Camera::Auto;
        self.fit();
        cx.notify();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.over_chrome(event.position) {
            return;
        }
        window.focus(&self.focus_handle, cx);
        // A click on the canvas dismisses the floating settings popover
        // instead of starting a drag.
        if self.panel.is_open() {
            self.set_panel(PanelState::Closed, cx);
            return;
        }
        let node = self.hit_test(event.position);
        if let Some(index) = node {
            if let Some(body) = lock_layout(&self.layout).bodies.get_mut(index) {
                body.pinned = true;
            }
        }
        self.drag = Some(Drag {
            node,
            start: event.position,
            last: event.position,
            moved: false,
        });
        // Repaint so the cursor turns into a closed hand while dragging.
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(drag) = &mut self.drag {
            let dx = event.position.x - drag.last.x;
            let dy = event.position.y - drag.last.y;
            drag.last = event.position;
            if (event.position.x - drag.start.x).abs() > px(3.0)
                || (event.position.y - drag.start.y).abs() > px(3.0)
            {
                drag.moved = true;
            }
            match drag.node {
                Some(index) => {
                    let (world_x, world_y) = self.to_world(event.position);
                    if let Some(body) = lock_layout(&self.layout).bodies.get_mut(index) {
                        body.x = world_x;
                        body.y = world_y;
                    }
                    self.reheat(cx);
                }
                None => {
                    self.camera = Camera::User;
                    self.offset.x += f32::from(dx);
                    self.offset.y += f32::from(dy);
                }
            }
            cx.notify();
        } else {
            if self.over_chrome(event.position) {
                self.set_hovered(None, cx);
                return;
            }
            let hit = self.hit_test(event.position);
            self.set_hovered(hit, cx);
        }
    }

    /// Updates the hovered node and reports note-node hover changes.
    fn set_hovered(&mut self, hit: Option<usize>, cx: &mut Context<Self>) {
        if hit == self.hovered {
            return;
        }
        self.hovered = hit;
        let note = hit
            .and_then(|index| self.nodes.get(index))
            .filter(|node| node.kind == NodeKind::Note)
            .map(|node| node.id.clone());
        cx.emit(GraphEvent::HoverNote(note));
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let Some(index) = drag.node {
            if let Some(body) = lock_layout(&self.layout).bodies.get_mut(index) {
                body.pinned = false;
            }
            if !drag.moved
                && event.button == MouseButton::Left
                && let Some(node) = self.nodes.get(index)
                && node.kind == NodeKind::Note
            {
                cx.emit(GraphEvent::OpenNote(node.id.clone()));
            }
        }
        // The node under the release point decides the cursor now; the drag
        // itself never updated the hovered node.
        let hit = if self.over_chrome(event.position) {
            None
        } else {
            self.hit_test(event.position)
        };
        self.set_hovered(hit, cx);
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, line_height: Pixels, cx: &mut Context<Self>) {
        if self.over_chrome(event.position) {
            return;
        }
        let delta = event.delta.pixel_delta(line_height);
        let factor = (f32::from(delta.y) * 0.004).exp();
        self.zoom_at(factor, event.position, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.editing_slider.is_some() {
                    self.cancel_value_edit(cx);
                } else if self.panel.is_open() {
                    self.set_panel(PanelState::Closed, cx);
                } else {
                    cx.emit(GraphEvent::Close);
                }
            }
            "=" | "+" => self.zoom_at(1.25, self.bounds.center(), cx),
            "-" => self.zoom_at(0.8, self.bounds.center(), cx),
            "0" => self.reset_view(cx),
            _ => {}
        }
    }

    fn toggle_local(&mut self, cx: &mut Context<Self>) {
        if self.local.is_some() {
            self.local = None;
        } else {
            let Some(current) = self.current.clone() else {
                return;
            };
            self.local = Some(current);
        }
        self.camera = Camera::Auto;
        self.rebuild(cx);
    }

    /// Shows the local graph when `local` is true, or the global graph.
    pub fn set_local_mode(&mut self, local: bool, cx: &mut Context<Self>) {
        let next = if local { self.current.clone() } else { None };
        if local && next.is_none() {
            return;
        }
        if self.local == next {
            return;
        }
        self.local = next;
        self.camera = Camera::Auto;
        self.rebuild(cx);
    }

    /// Starts the graph timelapse animation over the current nodes and edges.
    pub fn start_timelapse(&mut self, cx: &mut Context<Self>) {
        // The order of appearance follows the creation times.
        if self.times_pending {
            self.timelapse_requested = true;
            return;
        }
        let note_times: HashMap<&str, Option<u64>> = self
            .source
            .notes
            .iter()
            .map(|note| (note.path.as_str(), note.created_ms))
            .collect();
        let attachment_times: HashMap<&str, Option<u64>> = self
            .source
            .attachments
            .iter()
            .zip(self.source.attachment_times.iter())
            .map(|(path, time)| (path.as_str(), *time))
            .collect();
        let ctimes: Vec<Option<u64>> = self
            .nodes
            .iter()
            .map(|node| match node.kind {
                NodeKind::Note => note_times.get(node.id.as_str()).copied().flatten(),
                NodeKind::Attachment => attachment_times.get(node.id.as_str()).copied().flatten(),
                NodeKind::Unresolved | NodeKind::Tag | NodeKind::Folder => None,
            })
            .collect();
        let ids: Vec<&str> = self.nodes.iter().map(|node| node.id.as_str()).collect();
        let edges: Vec<(usize, usize)> = self.edges.as_ref().clone();
        let (steps, total) = schedule(&ctimes, &ids, &edges);
        if total == 0 {
            self.timelapse = None;
            return;
        }
        self.set_hovered(None, cx);
        self.drag = None;
        self.timelapse = Some(Timelapse {
            steps,
            total,
            shown: 1,
        });
        self.timelapse_task = Some(cx.spawn(async move |this, cx| {
            let start = Instant::now();
            loop {
                cx.background_executor().timer(STEP).await;
                let shown = shown_at(start.elapsed());
                let keep = this
                    .update(cx, |view, cx| {
                        let Some(timelapse) = view.timelapse.as_mut() else {
                            return false;
                        };
                        timelapse.shown = shown.min(timelapse.total);
                        let running = timelapse.shown < timelapse.total;
                        if !running {
                            view.timelapse = None;
                        }
                        cx.notify();
                        running
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn node_visible(&self, index: usize) -> bool {
        self.timelapse.as_ref().is_none_or(|timelapse| {
            timelapse
                .steps
                .get(index)
                .is_none_or(|step| *step < timelapse.shown)
        })
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |view, _| {
                if let Some(store) = &view.store {
                    let _ = store.save(&view.config);
                }
            })
            .ok();
        }));
    }

    fn toolbar_icon_button(
        &self,
        id: &'static str,
        glyph: IconName,
        state: ToolbarState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state.is_active();
        let color = if active { theme.primary } else { theme.muted };
        div()
            .id(id)
            .size(px(28.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .when(active, |button| button.bg(theme.secondary_container))
            .when(!active, |button| {
                button.hover(|style| style.bg(theme.hover))
            })
            .on_click(handler)
            .child(icon(glyph, 15.0, color))
            .into_any_element()
    }

    fn toolbar_text_button(
        &self,
        id: &'static str,
        label: &'static str,
        state: ToolbarState,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        let active = state.is_active();
        div()
            .id(id)
            .h(px(28.0))
            .px(px(8.0))
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(px(RADIUS_S))
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(if active {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .text_color(if active { theme.primary } else { theme.muted })
            .when(active, |button| button.bg(theme.secondary_container))
            .when(!active, |button| {
                button.hover(|style| style.bg(theme.hover).text_color(theme.foreground))
            })
            .on_click(handler)
            .child(label)
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let local = self.local.is_some();
        let title = if local { "Local graph" } else { "Graph view" };
        let status: SharedString =
            format!("{} nodes · {} links", self.nodes.len(), self.edges.len()).into();
        let zoom = SharedString::from(format!("{:.0}%", self.scale * 100.0));

        let zoom_out = cx.listener(|this, _event, _window, cx| {
            let center = this.bounds.center();
            this.zoom_at(0.8, center, cx);
        });
        let zoom_in = cx.listener(|this, _event, _window, cx| {
            let center = this.bounds.center();
            this.zoom_at(1.25, center, cx);
        });
        let zoom_fit = cx.listener(|this, _event, _window, cx| this.reset_view(cx));
        let local_toggle = cx.listener(|this, _event, _window, cx| this.toggle_local(cx));
        let panel_toggle = cx.listener(|this, _event, _window, cx| this.toggle_panel(cx));

        let left = div()
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(icon(IconName::Graph, 15.0, theme.primary))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(div().h(px(16.0)).w(px(1.0)).bg(theme.divider))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.muted)
                    .child(status),
            );

        let mut right = div()
            .h(px(36.0))
            .p(px(4.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(self.toolbar_icon_button(
                "graph-zoom-out",
                IconName::Minus,
                ToolbarState::Inactive,
                zoom_out,
            ))
            .child(
                div()
                    .min_w(px(38.0))
                    .text_size(px(10.0))
                    .text_color(theme.outline)
                    .flex()
                    .justify_center()
                    .child(zoom),
            )
            .child(self.toolbar_icon_button(
                "graph-zoom-in",
                IconName::Plus,
                ToolbarState::Inactive,
                zoom_in,
            ))
            .child(self.toolbar_text_button(
                "graph-zoom-fit",
                "Fit",
                ToolbarState::Inactive,
                zoom_fit,
            ));
        if self.current.is_some() {
            right = right
                .child(div().mx(px(2.0)).h(px(18.0)).w(px(1.0)).bg(theme.divider))
                .child(self.toolbar_text_button(
                    "graph-local-toggle",
                    if local { "Local" } else { "Global" },
                    if local {
                        ToolbarState::Active
                    } else {
                        ToolbarState::Inactive
                    },
                    local_toggle,
                ));
        }
        right = right
            .child(div().mx(px(2.0)).h(px(18.0)).w(px(1.0)).bg(theme.divider))
            .child(self.toolbar_icon_button(
                "graph-panel-toggle",
                IconName::Settings,
                if self.panel.is_open() {
                    ToolbarState::Active
                } else {
                    ToolbarState::Inactive
                },
                panel_toggle,
            ));

        div()
            .absolute()
            .top(px(8.0))
            .left(px(8.0))
            .right(px(8.0))
            .h(px(36.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .cursor_default()
            .child(left)
            .child(right)
    }

    fn render_empty_state(&self) -> AnyElement {
        let theme = self.theme;
        let message = if self.local.is_some() {
            "No linked notes to show in the local graph"
        } else {
            "No notes match the current graph filters"
        };
        div()
            .absolute()
            .top(px(HEADER_HEIGHT + 8.0))
            .left_0()
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .cursor_default()
            .child(icon(IconName::Graph, 28.0, theme.outline))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme.muted)
                    .child(message),
            )
            .into_any_element()
    }
}

impl gpui::Render for GraphView {
    #[allow(
        clippy::cognitive_complexity,
        reason = "one canvas pass draws edges, arrowheads, and labels with culling; splitting it \
                  would thread a large paint context through several helpers"
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus && self.editing_slider.is_none() {
            self.pending_focus = false;
            cx.on_next_frame(window, |view, window, cx| {
                window.focus(&view.focus_handle, cx);
            });
        }
        let theme = self.theme;
        let entity = cx.entity();
        let paint_entity = entity.clone();
        div()
            .key_context("GraphView")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .on_action(cx.listener(Self::cancel_value_edit_action))
            .relative()
            .size_full()
            .bg(theme.background)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |view, _| {
                            let sized = view.bounds.size.width > px(0.0)
                                && view.bounds.size.height > px(0.0);
                            view.bounds = bounds;
                            if !sized && view.camera.is_auto() {
                                view.fit();
                            }
                        });
                        window.insert_hitbox(bounds, HitboxBehavior::Normal)
                    },
                    move |bounds, hitbox, window, cx| {
                        let line_height = window.line_height();
                        // Read the camera and layout once for the whole frame.
                        let (
                            nodes,
                            edges,
                            positions,
                            radii,
                            hovered,
                            current,
                            highlight,
                            scale,
                            line_multiplier,
                            label_from,
                            arrows,
                            visible,
                            theme,
                        ) = {
                            let view = paint_entity.read(cx);
                            let layout = lock_layout(&view.layout);
                            let positions: Vec<Point<Pixels>> = layout
                                .bodies
                                .iter()
                                .map(|body| view.to_screen(body.x, body.y))
                                .collect();
                            let radii: Vec<f32> = view
                                .nodes
                                .iter()
                                .map(|node| view.node_radius(node))
                                .collect();
                            drop(layout);
                            let hovered = view.hovered;
                            let current = view
                                .local
                                .as_ref()
                                .and_then(|path| view.index.get(path))
                                .copied();
                            let highlight: HashSet<usize> = match hovered {
                                Some(index) => view
                                    .neighbors
                                    .get(index)
                                    .map(|neighbors| {
                                        let mut set: HashSet<usize> =
                                            neighbors.iter().copied().collect();
                                        set.insert(index);
                                        set
                                    })
                                    .unwrap_or_default(),
                                None => HashSet::new(),
                            };
                            let visible: Vec<bool> = (0..view.nodes.len())
                                .map(|index| view.node_visible(index))
                                .collect();
                            (
                                Arc::clone(&view.nodes),
                                Arc::clone(&view.edges),
                                positions,
                                radii,
                                hovered,
                                current,
                                highlight,
                                view.scale,
                                view.config.line_size_multiplier.unwrap_or(1.0),
                                view.label_threshold(),
                                view.config.show_arrow.unwrap_or(false),
                                visible,
                                view.theme,
                            )
                        };
                        // A node can be clicked and the canvas pans by dragging:
                        // show what the pointer can do with a hand.
                        let dragging = paint_entity.read(cx).drag.is_some();
                        window.set_cursor_style(
                            if dragging {
                                CursorStyle::ClosedHand
                            } else if hovered.is_some() {
                                CursorStyle::PointingHand
                            } else {
                                CursorStyle::OpenHand
                            },
                            &hitbox,
                        );
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            let node_scale = scale.clamp(0.5, 2.0);
                            let line_width = line_multiplier * node_scale;
                            let mut plain = PathBuilder::stroke(px(line_width));
                            let mut bright = PathBuilder::stroke(px(1.5 * line_width));
                            let mut plain_heads = PathBuilder::fill();
                            let mut bright_heads = PathBuilder::fill();
                            let mut any_plain = false;
                            let mut any_bright = false;
                            for &(from, to) in edges.iter() {
                                let (Some(from_position), Some(to_position)) =
                                    (positions.get(from), positions.get(to))
                                else {
                                    continue;
                                };
                                if !visible.get(from).copied().unwrap_or(false)
                                    || !visible.get(to).copied().unwrap_or(false)
                                {
                                    continue;
                                }
                                let min_x = from_position.x.min(to_position.x);
                                let max_x = from_position.x.max(to_position.x);
                                let min_y = from_position.y.min(to_position.y);
                                let max_y = from_position.y.max(to_position.y);
                                if max_x < bounds.left()
                                    || min_x > bounds.right()
                                    || max_y < bounds.top()
                                    || min_y > bounds.bottom()
                                {
                                    continue;
                                }
                                let on = hovered.is_some()
                                    && highlight.contains(&from)
                                    && highlight.contains(&to);
                                let (path, heads) = if on {
                                    any_bright = true;
                                    (&mut bright, &mut bright_heads)
                                } else {
                                    any_plain = true;
                                    (&mut plain, &mut plain_heads)
                                };
                                path.move_to(*from_position);
                                path.line_to(*to_position);
                                if arrows
                                    && let Some(radius) = radii.get(to)
                                    && let Some([tip, left, right]) = arrowhead(
                                        *from_position,
                                        *to_position,
                                        radius * node_scale,
                                        2.0f32.mul_add(line_width, 4.0 * node_scale),
                                    )
                                {
                                    heads.move_to(tip);
                                    heads.line_to(left);
                                    heads.line_to(right);
                                    heads.close();
                                }
                            }
                            if any_plain && let Ok(path) = plain.build() {
                                let mut color = theme.faint;
                                color.a *= if hovered.is_some() { 0.22 } else { 0.5 };
                                window.paint_path(path, color);
                                if arrows {
                                    if let Ok(heads) = plain_heads.build() {
                                        let mut color = theme.faint;
                                        color.a *= 0.6;
                                        window.paint_path(heads, color);
                                    }
                                }
                            }
                            if any_bright && let Ok(path) = bright.build() {
                                window.paint_path(path, theme.accent);
                                if arrows {
                                    if let Ok(heads) = bright_heads.build() {
                                        window.paint_path(heads, theme.accent);
                                    }
                                }
                            }
                            let style = window.text_style();
                            // Soft halos behind the hovered node and its
                            // neighborhood make clusters readable at a glance.
                            if let Some(hover) = hovered {
                                for &index in &highlight {
                                    if !visible.get(index).copied().unwrap_or(false) {
                                        continue;
                                    }
                                    let (Some(position), Some(radius)) =
                                        (positions.get(index), radii.get(index))
                                    else {
                                        continue;
                                    };
                                    let halo = px(*radius * node_scale * 1.9);
                                    if !bounds.contains(position) {
                                        continue;
                                    }
                                    let mut color = theme.accent;
                                    color.a *= if index == hover { 0.22 } else { 0.12 };
                                    let mut quad = fill(
                                        Bounds::new(
                                            point(position.x - halo, position.y - halo),
                                            size(halo * 2.0, halo * 2.0),
                                        ),
                                        color,
                                    );
                                    quad.corner_radii = Corners::all(halo);
                                    window.paint_quad(quad);
                                }
                            } else if let Some(index) = current
                                && visible.get(index).copied().unwrap_or(false)
                                && let (Some(position), Some(radius)) =
                                    (positions.get(index), radii.get(index))
                                && bounds.contains(position)
                            {
                                let halo = px(*radius * node_scale * 1.8);
                                let mut color = theme.accent;
                                color.a *= 0.14;
                                let mut quad = fill(
                                    Bounds::new(
                                        point(position.x - halo, position.y - halo),
                                        size(halo * 2.0, halo * 2.0),
                                    ),
                                    color,
                                );
                                quad.corner_radii = Corners::all(halo);
                                window.paint_quad(quad);
                            }
                            for (index, node) in nodes.iter().enumerate() {
                                if !visible.get(index).copied().unwrap_or(false) {
                                    continue;
                                }
                                let (Some(position), Some(radius)) =
                                    (positions.get(index), radii.get(index))
                                else {
                                    continue;
                                };
                                let radius = px(*radius * node_scale);
                                if position.x + radius < bounds.left()
                                    || position.x - radius > bounds.right()
                                    || position.y + radius < bounds.top()
                                    || position.y - radius > bounds.bottom()
                                {
                                    continue;
                                }
                                let dim = hovered.is_some() && !highlight.contains(&index);
                                let base = if Some(index) == current {
                                    theme.accent_hover
                                } else {
                                    match node.kind {
                                        NodeKind::Note => node.color.map_or_else(
                                            || note_node_color(&theme),
                                            |GraphColor { a, rgb: packed }| {
                                                let mut color: Hsla = rgb(packed).into();
                                                color.a = a.clamp(0.0, 1.0);
                                                color
                                            },
                                        ),
                                        NodeKind::Attachment => theme.warning,
                                        NodeKind::Unresolved => theme.faint,
                                        NodeKind::Tag => theme.success,
                                        NodeKind::Folder => theme.info,
                                    }
                                };
                                let color = if Some(index) == hovered {
                                    theme.accent
                                } else {
                                    base
                                };
                                let color = if dim {
                                    let mut faded = color;
                                    faded.a *= 0.22;
                                    faded
                                } else {
                                    color
                                };
                                let diameter = radius * 2.0;
                                let fill_color = if node.kind == NodeKind::Unresolved {
                                    theme.background
                                } else {
                                    color
                                };
                                let mut quad = fill(
                                    Bounds::new(
                                        point(position.x - radius, position.y - radius),
                                        size(diameter, diameter),
                                    ),
                                    fill_color,
                                );
                                quad.corner_radii = Corners::all(radius);
                                if node.kind == NodeKind::Unresolved {
                                    quad.border_widths = gpui::Edges::all(px(1.5));
                                    quad.border_color = color;
                                } else if Some(index) == hovered {
                                    quad.border_widths = gpui::Edges::all(px(1.5));
                                    quad.border_color = theme.on_primary;
                                }
                                window.paint_quad(quad);
                            }
                            let mut labels = 0_usize;
                            for (index, node) in nodes.iter().enumerate() {
                                if !visible.get(index).copied().unwrap_or(false) {
                                    continue;
                                }
                                let (Some(position), Some(radius)) =
                                    (positions.get(index), radii.get(index))
                                else {
                                    continue;
                                };
                                let radius = px(*radius * node_scale);
                                let label_margin_x = px(160.0);
                                let label_margin_y = px(32.0);
                                if position.x + label_margin_x < bounds.left()
                                    || position.x - label_margin_x > bounds.right()
                                    || position.y + label_margin_y < bounds.top()
                                    || position.y - label_margin_y > bounds.bottom()
                                {
                                    continue;
                                }
                                let dim = hovered.is_some() && !highlight.contains(&index);
                                let show_label = Some(index) == hovered
                                    || Some(index) == current
                                    || (scale >= label_from && labels < 400 && !dim);
                                if !show_label {
                                    continue;
                                }
                                labels = labels.saturating_add(1);
                                let mut run = style.to_run(node.label.len());
                                run.color = if dim {
                                    let mut color = theme.faint;
                                    color.a *= 0.5;
                                    color
                                } else {
                                    theme.foreground
                                };
                                let font_size = if Some(index) == hovered { 12.0 } else { 11.0 };
                                let line = window.text_system().shape_line(
                                    node.label.clone().into(),
                                    px(font_size),
                                    &[run],
                                    None,
                                );
                                let origin = point(
                                    position.x - line.width / 2.0,
                                    position.y + radius + px(4.0),
                                );
                                if let Err(error) = line.paint(
                                    origin,
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                ) {
                                    tracing::warn!(%error, "failed to paint graph label");
                                }
                            }
                        });

                        let handler = paint_entity.clone();
                        let target = hitbox.clone();
                        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble
                                && event.button == MouseButton::Left
                                && target.is_hovered(window)
                            {
                                handler.update(cx, |view, cx| view.mouse_down(event, window, cx));
                            }
                        });
                        let handler = paint_entity.clone();
                        let target = hitbox.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                let over = target.is_hovered(window);
                                handler.update(cx, |view, cx| {
                                    if over || view.drag.is_some() {
                                        view.mouse_move(event, cx);
                                    } else {
                                        view.set_hovered(None, cx);
                                    }
                                });
                            }
                        });
                        let handler = paint_entity.clone();
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                            if phase == DispatchPhase::Bubble {
                                handler.update(cx, |view, cx| view.mouse_up(event, cx));
                            }
                        });
                        let handler = paint_entity;
                        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window)
                            {
                                handler.update(cx, |view, cx| view.scroll(event, line_height, cx));
                            }
                        });
                    },
                )
                .size_full(),
            )
            .child(self.render_toolbar(cx))
            .when(self.nodes.is_empty(), |root| {
                root.child(self.render_empty_state())
            })
            .when(self.panel.is_open(), |root| {
                root.child(panel::render_panel(self, &theme, cx))
            })
            .child(
                div()
                    .absolute()
                    .bottom(px(10.0))
                    .left(px(12.0))
                    .text_size(px(10.0))
                    .text_color(theme.faint.opacity(0.7))
                    .child("Drag to pan · Scroll to zoom · Drag a node to pin · Esc closes"),
            )
    }
}

/// Default fill for note nodes: the theme's muted tone with most of its
/// saturation removed, so clusters read as neutral grey against the warm
/// background.
fn note_node_color(theme: &Theme) -> Hsla {
    let mut color = theme.muted;
    color.s *= 0.45;
    color.l *= 0.88;
    color
}

/// The three corners of an arrowhead on the edge from `from` to `to`, its
/// tip `radius` short of `to` so it sits on the node's rim.
fn arrowhead(
    from: Point<Pixels>,
    to: Point<Pixels>,
    radius: f32,
    length: f32,
) -> Option<[Point<Pixels>; 3]> {
    let dx = f32::from(to.x) - f32::from(from.x);
    let dy = f32::from(to.y) - f32::from(from.y);
    let distance = dx.hypot(dy);
    if distance <= radius + length {
        return None;
    }
    let (unit_x, unit_y) = (dx / distance, dy / distance);
    let tip = (
        unit_x.mul_add(-radius, f32::from(to.x)),
        unit_y.mul_add(-radius, f32::from(to.y)),
    );
    let base = (
        unit_x.mul_add(-length, tip.0),
        unit_y.mul_add(-length, tip.1),
    );
    let half = length * 0.5;
    let left = (unit_y.mul_add(-half, base.0), unit_x.mul_add(half, base.1));
    let right = (unit_y.mul_add(half, base.0), unit_x.mul_add(-half, base.1));
    Some([
        point(px(tip.0), px(tip.1)),
        point(px(left.0), px(left.1)),
        point(px(right.0), px(right.1)),
    ])
}

/// Locks a layout, recovering the guard if a panicking painter poisoned it.
/// The links as sorted pairs of node ids.
fn edge_ids<'a>(nodes: &'a [Node], edges: &[(usize, usize)]) -> Vec<(&'a str, &'a str)> {
    let mut pairs: Vec<_> = edges
        .iter()
        .filter_map(|&(from, to)| Some((nodes.get(from)?.id.as_str(), nodes.get(to)?.id.as_str())))
        .collect();
    pairs.sort_unstable();
    pairs
}

fn lock_layout(layout: &Arc<Mutex<Layout>>) -> std::sync::MutexGuard<'_, Layout> {
    match layout.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Converts a count that is far below `f32`'s exact integer range.
#[allow(
    clippy::cast_precision_loss,
    reason = "node degree and count stay far below f32's 24-bit exact integer range"
)]
fn count_as_f32(value: usize) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{CreatedLookup, GraphView, HEADER_HEIGHT, PanelState, arrowhead, lock_layout};
    use crate::theme::Theme;
    use gpui::{AppContext as _, Modifiers, MouseButton, VisualTestContext, point, px};
    use painit_core::graph::{GraphConfig, GraphSource};

    #[test]
    fn an_arrowhead_sits_on_the_target_rim_and_faces_the_edge() {
        let from = point(px(0.0), px(0.0));
        let to = point(px(100.0), px(0.0));
        let [tip, left, right] = arrowhead(from, to, 10.0, 6.0).expect("a long edge has a head");
        assert!((f32::from(tip.x) - 90.0).abs() < 0.001);
        assert!((f32::from(tip.y)).abs() < 0.001);
        assert!((f32::from(left.y) - 3.0).abs() < 0.001);
        assert!((f32::from(right.y) + 3.0).abs() < 0.001);
    }

    #[test]
    fn a_short_edge_has_no_room_for_an_arrowhead() {
        let from = point(px(0.0), px(0.0));
        let to = point(px(12.0), px(0.0));
        assert!(arrowhead(from, to, 10.0, 6.0).is_none());
    }

    #[test]
    fn graph_settings_popover_starts_closed_until_configured_open() {
        assert_eq!(
            PanelState::from_config(&GraphConfig::default()),
            PanelState::Closed
        );
        let open = GraphConfig {
            close: Some(false),
            ..GraphConfig::default()
        };
        assert_eq!(PanelState::from_config(&open), PanelState::Open);
        let closed = GraphConfig {
            close: Some(true),
            ..GraphConfig::default()
        };
        assert_eq!(PanelState::from_config(&closed), PanelState::Closed);
    }

    fn source(notes: &[(&str, &str)]) -> GraphSource {
        let mut index = painit_core::VaultIndex::new();
        for (path, body) in notes {
            let path = painit_core::NotePath::parse(path).expect("path");
            let document = painit_core::Document::parse(body, path.title());
            let note = painit_core::Note::new(path, painit_core::NoteContent::new(*body));
            index.upsert_note(&note, &document).expect("indexed");
        }
        GraphSource::capture(&index)
    }

    fn positions(view: &GraphView) -> Vec<(String, f32, f32)> {
        let layout = lock_layout(&view.layout);
        view.nodes
            .iter()
            .zip(&layout.bodies)
            .map(|(node, body)| (node.id.clone(), body.x, body.y))
            .collect()
    }

    #[gpui::test]
    fn an_edit_keeps_the_layout_and_a_new_link_keeps_positions(cx: &mut gpui::TestAppContext) {
        let first = source(&[("a.md", "[[b]]"), ("b.md", "x"), ("c.md", "y")]);
        let edited = source(&[("a.md", "[[b]] more"), ("b.md", "x"), ("c.md", "y")]);
        let linked = source(&[("a.md", "[[b]] [[c]]"), ("b.md", "x"), ("c.md", "y")]);
        let view = cx.new(|cx| GraphView::new(cx, first, None, None, Theme::default()));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            let before = positions(view);
            let layout = Arc::clone(&view.layout);
            view.start_timelapse(cx);
            view.set_source(edited, cx);
            assert!(Arc::ptr_eq(&layout, &view.layout));
            assert!(view.timelapse.is_some());
            assert_eq!(positions(view), before);

            lock_layout(&view.layout).alpha = 0.0;
            view.set_source(linked, cx);
            assert_eq!(view.edges.len(), 2);
            assert_eq!(positions(view), before);
            assert!(lock_layout(&view.layout).alpha > 0.0, "reheated");
        });
    }

    fn cursor_style(visual: &VisualTestContext) -> Option<String> {
        visual.read(|cx| {
            cx.debug_state()
                .get("windows")
                .and_then(|windows| windows.get(0))
                .and_then(|window| window.get("cursor_style"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
    }

    fn draw(visual: &mut VisualTestContext) {
        visual.update(|window, _| window.refresh());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn the_graph_shows_what_the_pointer_can_do(cx: &mut gpui::TestAppContext) {
        let first = source(&[("a.md", "[[b]]"), ("b.md", "x")]);
        let (view, visual) = cx.add_window_view(|window, cx| {
            let view = GraphView::new(cx, first, None, None, Theme::default());
            window.focus(&view.focus_handle, cx);
            view
        });
        draw(visual);
        let (bounds, node) = view.read_with(visual, |view, _| {
            let position = {
                let layout = lock_layout(&view.layout);
                let body = layout.bodies.first().expect("a node body");
                let position = (body.x, body.y);
                drop(layout);
                position
            };
            (view.bounds, view.to_screen(position.0, position.1))
        });
        let empty = point(
            bounds.origin.x + px(24.0),
            bounds.origin.y + px(HEADER_HEIGHT + 60.0),
        );
        view.read_with(visual, |view, _| {
            assert!(
                view.hit_test(empty).is_none(),
                "the empty corner must not hold a node"
            );
        });
        assert!(bounds.contains(&node), "the node is on screen");

        // The canvas pans by dragging and a node can be clicked.
        visual.simulate_mouse_move(empty, None, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("OpenHand"));

        visual.simulate_mouse_move(node, None, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("PointingHand"));

        // Dragging a node closes the hand until the button is released.
        visual.simulate_mouse_down(node, MouseButton::Left, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("ClosedHand"));
        let moved = point(node.x + px(10.0), node.y);
        visual.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("ClosedHand"));
        visual.simulate_mouse_up(moved, MouseButton::Left, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("PointingHand"));

        // Releasing over empty canvas drops the node hover: the cursor is the
        // canvas hand again, without waiting for another mouse move.
        visual.simulate_mouse_down(node, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_up(empty, MouseButton::Left, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("OpenHand"));

        // The toolbar strip keeps the arrow.
        let viewport = visual.update(|window, _| window.viewport_size());
        let strip = point(viewport.width / 2.0, px(20.0));
        visual.simulate_mouse_move(strip, None, Modifiers::default());
        draw(visual);
        assert_eq!(cursor_style(visual).as_deref(), Some("Arrow"));
    }

    #[gpui::test]
    fn creation_times_are_looked_up_once_off_the_caller(cx: &mut gpui::TestAppContext) {
        let first = source(&[("a.md", "x")]);
        let view = cx.new(|cx| GraphView::new(cx, first.clone(), None, None, Theme::default()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let lookup: CreatedLookup = Arc::new({
            let asked = Arc::clone(&asked);
            move |path: &str| {
                asked.lock().expect("lock").push(path.to_owned());
                Some(7)
            }
        });
        view.update(cx, |view, cx| {
            view.load_created_times(Arc::clone(&lookup), cx);
            assert!(asked.lock().expect("lock").is_empty());
        });
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.set_source(first, cx);
            view.load_created_times(lookup, cx);
            assert_eq!(
                view.source.notes.first().and_then(|n| n.created_ms),
                Some(7)
            );
        });
        cx.run_until_parked();
        assert_eq!(*asked.lock().expect("lock"), ["a.md"]);
    }
}
