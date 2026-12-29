use super::*;

impl CanvasView {
    pub(super) fn prepaint(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Hitbox {
        let had_size = self.bounds.size.width > px(0.0) && self.bounds.size.height > px(0.0);
        self.bounds = bounds;
        if !self.framed && (had_size || bounds.size.width > px(0.0)) {
            self.fit_all();
        }
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    pub(super) fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        hitbox: &Hitbox,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        // Recomputed here, not only on pointer input: the board under a
        // stationary pointer can change (zoom, pan, selection, edits).
        let local = self.local(self.pointer);
        let at = self.to_canvas(self.pointer);
        self.cursor = self.cursor_at(local, at);
        window.set_cursor_style(self.cursor, hitbox);
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            self.paint_grid(window, theme);
            self.refresh_previews(cx);
            if self.error.is_none() {
                self.paint_groups(window, theme, cx);
                self.paint_edges(window, theme, cx);
                self.paint_cards(window, theme, cx);
                self.paint_selection(window, theme);
                self.paint_overlays(window, theme);
                self.paint_minimap(window, theme, cx);
            }
        });
    }

    /// Starts background loads for the visible file cards whose preview is
    /// missing. A key already in flight is not requested again.
    pub(super) fn refresh_previews(&mut self, cx: &mut Context<Self>) {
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
        if requests.is_empty() {
            return;
        }
        let root = self.files.root().to_path_buf();
        for (key, file, subpath) in requests {
            if self.previews.contains_key(&key) || self.preview_in_flight.contains_key(&key) {
                continue;
            }
            self.preview_request = self.preview_request.wrapping_add(1);
            let request = self.preview_request;
            let _pending = self.preview_in_flight.insert(key.clone(), request);
            let load_root = root.clone();
            let task =
                cx.background_spawn(
                    async move { load_preview(&load_root, &file, subpath.as_deref()) },
                );
            let load_key = key.clone();
            cx.spawn(async move |this, cx| {
                let preview = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.preview_in_flight.get(&load_key) != Some(&request) {
                        return;
                    }
                    let _removed = this.preview_in_flight.remove(&load_key);
                    let _inserted = this.previews.insert(load_key, preview);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The lines a file card draws: its loaded preview, or the file name
    /// placeholder while the background load finishes.
    pub(super) fn preview_lines(&self, node: &Node) -> Vec<String> {
        self.previews.get(&preview_key(node)).map_or_else(
            || {
                vec![node.file.as_deref().map_or_else(
                    || "Empty file card".to_owned(),
                    |file| file.rsplit('/').next().unwrap_or(file).to_owned(),
                )]
            },
            |preview| preview.lines.clone(),
        )
    }

    pub(super) fn paint_grid(&self, window: &mut Window, theme: Theme) {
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

    pub(super) fn card_color(node: &Node, theme: Theme) -> Option<Hsla> {
        Self::color_value(Color::parse(node.color.as_deref()), theme)
    }

    /// The theme colour a canvas `color` paints as, `None` for the default.
    pub(super) fn color_value(color: Color, theme: Theme) -> Option<Hsla> {
        match color {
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

    pub(super) fn paint_groups(&mut self, window: &mut Window, theme: Theme, cx: &mut App) {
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

    pub(super) fn paint_edges(&self, window: &mut Window, theme: Theme, cx: &mut App) {
        let scale = self.scale();
        let width = EDGE_WIDTH * (1.0 / scale.sqrt()) as f32;
        let visible = self.viewport.visible(self.size());
        // Resolve every node id once per paint instead of scanning the node
        // list for each end of every edge.
        let mut node_by_id: HashMap<&str, &Node> =
            HashMap::with_capacity(self.scene.canvas.nodes.len());
        for node in &self.scene.canvas.nodes {
            node_by_id.entry(node.id.as_str()).or_insert(node);
        }
        let selected_edges: HashSet<&str> = self
            .scene
            .selection
            .edges
            .iter()
            .map(String::as_str)
            .collect();
        let mut labels: Vec<(Point, &str)> = Vec::new();
        for edge in &self.scene.canvas.edges {
            let (Some(from), Some(to)) = (
                node_by_id.get(edge.from_node.as_str()).copied(),
                node_by_id.get(edge.to_node.as_str()).copied(),
            ) else {
                continue;
            };
            let (from_rect, to_rect) = (Rect::of(from), Rect::of(to));
            let from_side = edge
                .from_side
                .unwrap_or_else(|| facing_side(&from_rect, to_rect.center()));
            let to_side = edge
                .to_side
                .unwrap_or_else(|| facing_side(&to_rect, from_rect.center()));
            let path = edge_path(&from_rect, from_side, &to_rect, to_side);
            if !path.bounds().inflate(ARROW).intersects(&visible) {
                continue;
            }
            let selected = selected_edges.contains(edge.id.as_str());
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
            let from_arrow = edge
                .from_side
                .unwrap_or_else(|| facing_side(&from_rect, path.to));
            self.paint_end(
                anchor(&from_rect, from_arrow),
                from_arrow,
                from_end,
                width,
                color,
                window,
            );
            let to_arrow = edge
                .to_side
                .unwrap_or_else(|| facing_side(&to_rect, path.from));
            self.paint_end(
                anchor(&to_rect, to_arrow),
                to_arrow,
                to_end,
                width,
                color,
                window,
            );
            if let Some(label) = edge.label.as_deref().filter(|label| !label.is_empty()) {
                labels.push((path.midpoint(), label));
            }
        }
        let ratio = scale.min(1.5);
        for (at, label) in labels {
            self.paint_edge_label(at, label, theme, ratio, window, cx);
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

    pub(super) fn paint_edge_label(
        &self,
        at: Point,
        label: &str,
        theme: Theme,
        ratio: f64,
        window: &mut Window,
        cx: &mut App,
    ) {
        let font = px((EDGE_LABEL_SIZE * ratio) as f32);
        let line = shape_label(label, font, theme.foreground, None, window);
        let pad_x = px((EDGE_LABEL_PADDING * ratio) as f32);
        let pad_y = px((EDGE_LABEL_PADDING / 2.0 * ratio) as f32);
        let height = px((EDGE_LABEL_LINE * ratio) as f32);
        let width = line.width + pad_x * 2.0;
        let centre = self.window_point(at);
        let pill = Bounds::new(
            point(centre.x - width / 2.0, centre.y - height / 2.0),
            size(width, height),
        );
        let mut quad = fill(pill, theme.panel_alt);
        quad.corner_radii = Corners::all(px(RADIUS_S));
        quad.border_widths = Edges::all(px(1.0));
        quad.border_color = theme.border;
        window.paint_quad(quad);
        let _ = line.paint(
            point(pill.origin.x + pad_x, pill.origin.y + pad_y),
            font,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    pub(super) fn paint_end(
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

    pub(super) fn stroke_edge(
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

    pub(super) fn paint_cards(&self, window: &mut Window, theme: Theme, cx: &mut App) {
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
            if self.options().content_hidden(self.viewport.zoom) {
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

    pub(super) fn paint_card_content(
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
        let minimap = if node.kind == NodeType::File {
            self.previews
                .get(&preview_key(node))
                .and_then(|preview| preview.minimap.as_ref())
        } else {
            None
        };
        if let Some(minimap) = minimap {
            Self::paint_card_minimap(minimap, frame, scale, theme, window);
        } else {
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
                NodeType::File => self.preview_lines(node),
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
                    let _ =
                        placeholder.paint(origin, line_height, TextAlign::Left, None, window, cx);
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
        }
        if node.kind != NodeType::Text {
            let hover = if self.hovered.as_deref() == Some(node.id.as_str()) {
                Hover::Over
            } else {
                Hover::Away
            };
            if !self.options().shows_card_label(hover) {
                return;
            }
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

    /// Paints a `.canvas` file card's minimap inside `frame`.
    fn paint_card_minimap(
        minimap: &Minimap,
        frame: Bounds<Pixels>,
        scale: f64,
        theme: Theme,
        window: &mut Window,
    ) {
        const PADDING: f32 = 4.0;
        let padding = PADDING * scale as f32;
        let width = f64::from(
            2.0f32
                .mul_add(-padding, f32::from(frame.size.width))
                .max(0.0),
        );
        let height = f64::from(
            2.0f32
                .mul_add(-padding, f32::from(frame.size.height))
                .max(0.0),
        );
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let (fit, offset) = minimap.fit(width, height);
        let origin = point(frame.origin.x + px(padding), frame.origin.y + px(padding));
        let view = minimap.view;
        let map = |at: Point| {
            point(
                origin.x + px((at.x - view.x).mul_add(fit, offset.x) as f32),
                origin.y + px((at.y - view.y).mul_add(fit, offset.y) as f32),
            )
        };
        let color_of =
            |value: Option<&str>| -> Option<Hsla> { Self::color_value(Color::parse(value), theme) };
        for card in minimap.groups.iter().chain(minimap.cards.iter()) {
            let top_left = map(Point::new(card.rect.x, card.rect.y));
            let rect = Bounds::new(
                top_left,
                size(
                    px((card.rect.width * fit) as f32),
                    px((card.rect.height * fit) as f32),
                ),
            );
            let base = color_of(card.color.as_deref()).unwrap_or(theme.border);
            let mut tint = base;
            tint.a *= if card.color.is_some() {
                painit_core::canvas::minimap::COLORED_FILL_OPACITY
            } else {
                painit_core::canvas::minimap::FILL_OPACITY
            };
            let mut quad = fill(rect, tint);
            quad.corner_radii =
                Corners::all(px((painit_core::canvas::minimap::CARD_RADIUS * fit) as f32));
            quad.border_widths = Edges::all(px(
                (painit_core::canvas::minimap::CARD_STROKE * fit).max(1.0) as f32
            ));
            quad.border_color = base;
            window.paint_quad(quad);
        }
        let edge_width = px((minimap.edge_width * fit).max(0.5) as f32);
        for curve in &minimap.edges {
            let color: Hsla = color_of(curve.color.as_deref()).unwrap_or(theme.muted);
            let mut builder = PathBuilder::stroke(edge_width);
            builder.move_to(map(curve.from));
            builder.cubic_bezier_to(map(curve.to), map(curve.c1), map(curve.c2));
            if let Ok(path) = builder.build() {
                window.paint_path(path, color);
            }
        }
    }

    pub(super) fn paint_selection(&self, window: &mut Window, theme: Theme) {
        if self.scene.selection.nodes.is_empty() {
            return;
        }
        let scale = self.scale();
        let ring = px((SELECTION_RING * scale).max(1.5) as f32);
        // Resolve the selected ids once instead of scanning the node list for
        // each selected node.
        let mut node_by_id: HashMap<&str, &Node> =
            HashMap::with_capacity(self.scene.canvas.nodes.len());
        for node in &self.scene.canvas.nodes {
            node_by_id.entry(node.id.as_str()).or_insert(node);
        }
        for id in &self.scene.selection.nodes {
            let Some(node) = node_by_id.get(id.as_str()).copied() else {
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
            if self.scene.selection.nodes.len() == 1 && self.editable() {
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

    pub(super) fn paint_overlays(&self, window: &mut Window, theme: Theme) {
        if self.editable()
            && (self.drag.is_none() || matches!(self.drag, Some(Drag::Connect { .. })))
        {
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

    pub(super) fn paint_minimap(&self, window: &mut Window, theme: Theme, cx: &mut App) {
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
}
