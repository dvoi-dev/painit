use super::*;

impl CanvasView {
    pub(super) fn handle_at(&self, local: Point) -> Option<(String, Handle, Rect)> {
        if self.scene.selection.nodes.len() != 1 {
            return None;
        }
        for id in &self.scene.selection.nodes {
            let node = self.scene.node(id)?;
            let screen = self.screen_rect(&Rect::of(node));
            if let Some(handle) = hit_handle(&screen, local, HANDLE) {
                return Some((id.clone(), handle, Rect::of(node)));
            }
        }
        None
    }

    pub(super) fn connector_at(&self, local: Point) -> Option<(String, Side)> {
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

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        if let Some((from, side)) = self.connector_at(local).filter(|_| self.editable()) {
            self.drag = Some(Drag::Connect { from, side, to: at });
            return;
        }
        if let Some((id, handle, origin)) = self.handle_at(local).filter(|_| self.editable()) {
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
            if event.click_count == 2 && self.editable() {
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
            if self.editable() {
                self.scene.begin();
                self.drag = Some(Drag::Move {
                    press: at,
                    applied: Point::default(),
                    primary: id,
                    moved: false,
                });
            } else {
                cx.notify();
            }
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
        if event.modifiers.secondary(cx) && self.editable() {
            self.drag = Some(Drag::Create { start: at, end: at });
            return;
        }
        if event.click_count == 2 && self.editable() {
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

    pub(super) fn mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                let mut options = self.options();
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
                let mut options = self.options();
                if event.modifiers.alt {
                    options = options.without_snapping();
                }
                let moving = self.scene.node_index(&id).map(|index| [index]);
                let others = moving.map_or_else(Vec::new, |moving| {
                    canvas_options::snap_targets(&self.scene.canvas, &moving)
                });
                let tolerance = canvas_options::SNAP_DISTANCE / self.scale();
                let target = canvas_options::snap_resize(
                    &options, handle, &origin, &target, &others, tolerance, MIN_NODE,
                );
                self.scene.set_node_rect(&id, target);
                self.guides = if options.snap_to_objects {
                    canvas_options::guides(&[target], &others)
                } else {
                    Vec::new()
                };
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

    pub(super) fn mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn scroll(
        &mut self,
        event: &ScrollEvent,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(line_height);
        let (mut dx, mut dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        let modifier = if event.modifiers.control || event.modifiers.platform {
            canvas_options::Modifier::Ctrl
        } else {
            canvas_options::Modifier::Plain
        };
        if self.options().wheel_zooms(modifier) {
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

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            ("d", true, _) if self.editable() => self.duplicate(cx),
            ("g", true, _) if self.editable() => self.group_selection(cx),
            ("c", true, _) => self.copy_selection(cx),
            ("v", true, _) if self.editable() => self.paste_clipboard(cx),
            ("=", true, _) => self.zoom_in(cx),
            ("-", true, _) => self.zoom_out(cx),
            ("0", true, _) => self.reset_zoom(cx),
            ("1", false, true) => self.zoom_to_fit(cx),
            ("2", false, true) => self.zoom_to_selection(cx),
            ("escape", false, _) => {
                self.scene.selection.clear();
                self.settings_open = false;
                self.palette_open = false;
                self.close_editor(cx);
                cx.notify();
            }
            ("delete" | "backspace", false, _) if self.editable() => self.delete_selection(cx),
            ("enter", false, _) if self.editable() => {
                if let Some(id) = self.scene.selection.nodes.first().cloned() {
                    match self.scene.node(&id).map(|node| node.kind) {
                        Some(NodeType::Text) => self.begin_edit(&id, cx),
                        Some(NodeType::Group) => self.begin_group_edit(&id, cx),
                        _ => {}
                    }
                }
            }
            ("left", false, _) if self.editable() => {
                self.nudge(if shift { -NUDGE_LARGE } else { -NUDGE }, 0.0, cx);
            }
            ("right", false, _) if self.editable() => {
                self.nudge(if shift { NUDGE_LARGE } else { NUDGE }, 0.0, cx);
            }
            ("up", false, _) if self.editable() => {
                self.nudge(0.0, if shift { -NUDGE_LARGE } else { -NUDGE }, cx);
            }
            ("down", false, _) if self.editable() => {
                self.nudge(0.0, if shift { NUDGE_LARGE } else { NUDGE }, cx);
            }
            ("space", false, _) => {
                self.space_held = true;
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn key_up(
        &mut self,
        event: &KeyUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "space" {
            self.space_held = false;
            cx.notify();
        }
    }
}
