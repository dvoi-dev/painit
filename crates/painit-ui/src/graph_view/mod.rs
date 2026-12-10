// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Graph view: a canvas of notes and links with pan, zoom, drag, and hover.
//!
//! The view is a pure GPUI shell over [`painit_core::graph`]: node and edge
//! building, filters, local-graph walks, and the force simulation are core
//! logic. This module owns the camera, pointer handling, painting, and the
//! settings panel that writes `.painit/graph.json`.

mod panel;
mod store;

pub use store::GraphStore;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Corners, DispatchPhase, Entity, EventEmitter, FocusHandle, Focusable,
    HitboxBehavior, Hsla, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, ScrollEvent, SharedString, Task, TextAlign, Window,
    canvas, div, fill, point, prelude::*, px, rgb, size,
};
use painit_core::graph::{
    Forces, GraphColor, GraphConfig, GraphSource, Layout, LocalOptions, Node, NodeKind,
    build_source,
};

use crate::text_area::{InputMode, TextArea, TextAreaColors, TextAreaEvent};
use crate::theme::{RADIUS_M, RADIUS_S, Theme};

/// How long after the last panel change the graph waits before writing
/// `graph.json`.
const SAVE_DELAY: Duration = Duration::from_millis(300);
const MIN_SCALE: f32 = 0.05;
const MAX_SCALE: f32 = 8.0;
/// Height reserved for the header so pointer events there do not pan the
/// canvas underneath.
const HEADER_HEIGHT: f32 = 48.0;
/// Panel width plus its right margin, kept in step with `panel.rs`.
const PANEL_WIDTH: f32 = 236.0;
const PANEL_MARGIN: f32 = 8.0;

/// Something the graph view asks the workspace to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphEvent {
    /// A note node was clicked.
    OpenNote(String),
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

    const fn toggled(self) -> Self {
        match self {
            Self::Open => Self::Closed,
            Self::Closed => Self::Open,
        }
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
        root: Option<&Path>,
        current: Option<String>,
        theme: Theme,
    ) -> Self {
        let store = root.map(GraphStore::for_vault);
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
            area.load_content(config.search.clone().unwrap_or_default(), cx);
            area
        });
        let subscriptions = vec![cx.subscribe(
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
        )];
        let graph = build_source(&source, &config, None, LocalOptions::default());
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
            _subscriptions: subscriptions,
            panel: PanelState::Open,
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
        };
        view.reindex();
        view.rebuild_layout(cx);
        view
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
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let graph = build_source(
            &self.source,
            &self.config,
            self.local.as_deref(),
            self.local_options,
        );
        self.nodes = Arc::new(graph.nodes);
        self.edges = Arc::new(graph.edges);
        self.neighbors = Arc::new(graph.neighbors);
        self.hovered = None;
        self.drag = None;
        self.reindex();
        self.rebuild_layout(cx);
    }

    fn rebuild_layout(&mut self, cx: &mut Context<Self>) {
        let forces = Forces::from_config(&self.config);
        self.layout = Arc::new(Mutex::new(Layout::new(
            self.nodes.len(),
            self.edges.as_ref().clone(),
            forces,
        )));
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
        cx.spawn(async move |this, cx| {
            loop {
                let shared = Arc::clone(&layout);
                let settled = cx
                    .background_executor()
                    .spawn(async move {
                        let mut layout = lock_layout(&shared);
                        for _ in 0..2 {
                            layout.step();
                        }
                        layout.is_settled()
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
        count_as_f32(node.degree).sqrt().mul_add(1.2, 2.5) * multiplier
    }

    fn label_threshold(&self) -> f32 {
        let count = count_as_f32(self.nodes.len().max(1));
        let fade = self.config.text_fade_multiplier.unwrap_or(0.0);
        let base = (count / 300.0).ln().max(0.0).mul_add(0.5, 0.4);
        fade.mul_add(0.5, base)
    }

    fn hit_test(&self, position: Point<Pixels>) -> Option<usize> {
        let (world_x, world_y) = self.to_world(position);
        let layout = lock_layout(&self.layout);
        let mut best: Option<(usize, f32)> = None;
        for (index, body) in layout.bodies.iter().enumerate() {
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
        self.panel.is_open() && f32::from(position.x) > right - PANEL_WIDTH - PANEL_MARGIN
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
                if self.hovered.take().is_some() {
                    cx.notify();
                }
                return;
            }
            let hit = self.hit_test(event.position);
            if hit != self.hovered {
                self.hovered = hit;
                cx.notify();
            }
        }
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
            "escape" => cx.emit(GraphEvent::Close),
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

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let local = self.local.is_some();
        let status: SharedString =
            format!("{} nodes · {} links", self.nodes.len(), self.edges.len()).into();
        div()
            .absolute()
            .top_2()
            .left_2()
            .right_2()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(RADIUS_M))
            .bg(theme.surface_high)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Graph"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.muted)
                    .child(status),
            )
            .child(div().flex_1())
            .when(self.current.is_some(), |header| {
                header.child(
                    div()
                        .id("graph-local-toggle")
                        .px_2()
                        .py(px(2.0))
                        .rounded(px(RADIUS_S))
                        .text_size(px(11.0))
                        .cursor_pointer()
                        .bg(if local {
                            theme.secondary_container
                        } else {
                            theme.panel_alt
                        })
                        .text_color(if local {
                            theme.on_primary_container
                        } else {
                            theme.muted
                        })
                        .border_1()
                        .border_color(theme.border)
                        .when(!local, |el| {
                            el.hover(|style| {
                                style.bg(theme.surface_highest).text_color(theme.foreground)
                            })
                        })
                        .on_click(cx.listener(|this, _event, _window, cx| this.toggle_local(cx)))
                        .child(if local { "Local" } else { "Global" }),
                )
            })
            .child(
                div()
                    .id("graph-panel-toggle")
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .bg(if self.panel.is_open() {
                        theme.secondary_container
                    } else {
                        theme.panel_alt
                    })
                    .text_color(if self.panel.is_open() {
                        theme.on_primary_container
                    } else {
                        theme.muted
                    })
                    .border_1()
                    .border_color(theme.border)
                    .when(!self.panel.is_open(), |el| {
                        el.hover(|style| {
                            style.bg(theme.surface_highest).text_color(theme.foreground)
                        })
                    })
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.panel = this.panel.toggled();
                        cx.notify();
                    }))
                    .child("Filters"),
            )
            .child(
                div()
                    .id("graph-close")
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(RADIUS_S))
                    .text_size(px(11.0))
                    .cursor_pointer()
                    .bg(theme.panel_alt)
                    .text_color(theme.muted)
                    .border_1()
                    .border_color(theme.border)
                    .hover(|style| style.bg(theme.surface_highest).text_color(theme.foreground))
                    .on_click(cx.listener(|_this, _event, _window, cx| {
                        cx.emit(GraphEvent::Close);
                    }))
                    .child("Close"),
            )
    }
}

impl gpui::Render for GraphView {
    #[allow(
        clippy::cognitive_complexity,
        reason = "one canvas pass draws edges, arrowheads, and labels with culling; splitting it \
                  would thread a large paint context through several helpers"
    )]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let entity = cx.entity();
        let paint_entity = entity.clone();
        div()
            .key_context("GraphView")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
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
                                view.theme,
                            )
                        };
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            let mut plain = PathBuilder::stroke(px(line_multiplier));
                            let mut bright = PathBuilder::stroke(px(1.5 * line_multiplier));
                            let mut plain_heads = PathBuilder::fill();
                            let mut bright_heads = PathBuilder::fill();
                            let mut any_plain = false;
                            let mut any_bright = false;
                            let node_scale = scale.clamp(0.35, 1.6);
                            for &(from, to) in edges.iter() {
                                let (Some(from_position), Some(to_position)) =
                                    (positions.get(from), positions.get(to))
                                else {
                                    continue;
                                };
                                if !bounds.contains(from_position) && !bounds.contains(to_position)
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
                                        2.0f32.mul_add(line_multiplier, 4.0),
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
                                color.a *= if hovered.is_some() { 0.4 } else { 1.0 };
                                window.paint_path(path, color);
                                if arrows {
                                    if let Ok(heads) = plain_heads.build() {
                                        let mut color = theme.foreground;
                                        color.a *= 0.5;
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
                            let mut labels = 0_usize;
                            for (index, node) in nodes.iter().enumerate() {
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
                                        NodeKind::Note => node.color.map_or(
                                            theme.link,
                                            |GraphColor { a, rgb: packed }| {
                                                let mut color: Hsla = rgb(packed).into();
                                                color.a = a.clamp(0.0, 1.0);
                                                color
                                            },
                                        ),
                                        NodeKind::Attachment => theme.warning,
                                        NodeKind::Unresolved => {
                                            let mut color = theme.danger;
                                            color.a *= 0.5;
                                            color
                                        }
                                        NodeKind::Tag => theme.success,
                                    }
                                };
                                let color = if Some(index) == hovered {
                                    theme.accent
                                } else {
                                    base
                                };
                                let color = if dim {
                                    let mut faded = color;
                                    faded.a *= 0.3;
                                    faded
                                } else {
                                    color
                                };
                                let diameter = radius * 2.0;
                                let mut quad = fill(
                                    Bounds::new(
                                        point(position.x - radius, position.y - radius),
                                        size(diameter, diameter),
                                    ),
                                    color,
                                );
                                quad.corner_radii = Corners::all(radius);
                                if node.kind == NodeKind::Unresolved {
                                    quad.background = gpui::transparent_black().into();
                                    quad.border_widths = gpui::Edges::all(px(1.0));
                                    quad.border_color = color;
                                }
                                window.paint_quad(quad);
                                let show_label = Some(index) == hovered
                                    || Some(index) == current
                                    || (scale >= label_from && labels < 400 && !dim);
                                if show_label {
                                    labels = labels.saturating_add(1);
                                    let mut run = style.to_run(node.label.len());
                                    run.color = if dim { theme.faint } else { theme.foreground };
                                    let line = window.text_system().shape_line(
                                        node.label.clone().into(),
                                        px(11.0),
                                        &[run],
                                        None,
                                    );
                                    let origin = point(
                                        position.x - line.width / 2.0,
                                        position.y + radius + px(3.0),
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
                                    } else if view.hovered.take().is_some() {
                                        cx.notify();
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
            .child(self.render_header(cx))
            .when(self.panel.is_open(), |root| {
                root.child(panel::render_panel(self, &theme, cx))
            })
            .child(
                div()
                    .absolute()
                    .bottom_2()
                    .left_2()
                    .text_size(px(10.0))
                    .text_color(theme.faint)
                    .child("Drag a node to pin it · scroll to zoom · Esc closes"),
            )
    }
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
    use super::arrowhead;
    use gpui::{point, px};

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
}
