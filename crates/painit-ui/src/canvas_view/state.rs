use super::*;

/// Reads the canvas at `path` as its scene, a problem to show, and the text
/// on disk. A missing file is an empty canvas.
fn load_canvas(path: &Path) -> (Canvas, Option<String>, String) {
    match std::fs::read_to_string(path) {
        Ok(text) => match parse_canvas(&text) {
            Ok(canvas) => (canvas, None, text),
            Err(message) => (Canvas::default(), Some(message), text),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (Canvas::default(), None, String::new())
        }
        Err(error) => (
            Canvas::default(),
            Some(format!("could not read {}: {error}", path.display())),
            String::new(),
        ),
    }
}

/// Loads `text` into the shared card editor with no history of its own, caret
/// at the end.
///
/// The editor is one instance shared by every card and group label, so a kept
/// undo history would let Ctrl+Z in one card bring back the text of the card
/// edited before it, which `Changed` then writes into the open card.
fn load_editor_text(editor: &mut TextArea, text: &str, cx: &mut Context<TextArea>) {
    editor.load_content(text, cx);
    let end = end_position(editor.content());
    editor.set_cursor_position(end, cx);
}

/// The caret position just past the last character of `text`.
fn end_position(text: &str) -> painit_core::CursorPosition {
    let mut position = painit_core::CursorPosition { line: 1, column: 1 };
    for character in text.chars() {
        if character == '\n' {
            position.line = position.line.saturating_add(1);
            position.column = 1;
        } else {
            position.column = position.column.saturating_add(1);
        }
    }
    position
}

impl CanvasView {
    /// Opens the canvas at `path`, resolving a relative path against the vault.
    pub fn new(cx: &mut Context<Self>, path: PathBuf, files: VaultFiles) -> Self {
        let theme = Theme::default();
        let full = resolve_path(&path, files.root());
        let (canvas, error, saved_text) = load_canvas(&full);
        let mut scene = Scene::new(canvas);
        scene.mark_saved();
        let store = CanvasStore::for_vault(&files);
        let config = store.load();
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
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(DISK_CHECK_INTERVAL).await;
                if this.update(cx, Self::check_disk_changes).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            scene,
            disk_stamp: None,
            drag_cache: None,
            path: full,
            files,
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
            pointer: point(px(0.0), px(0.0)),
            cursor: CursorStyle::Arrow,
            space_held: false,
            editing: None,
            editor,
            _editor_subscription: editor_subscription,
            prompt: None,
            guides: Vec::new(),
            label_hits: Vec::new(),
            previews: HashMap::new(),
            preview_in_flight: HashMap::new(),
            preview_request: 0,
            config,
            store,
            read_only: false,
            settings_open: false,
            palette_open: false,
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

    /// Points the view at the file's new path after a vault rename.
    pub(crate) fn set_path(&mut self, path: impl AsRef<Path>, cx: &mut Context<Self>) {
        self.path = resolve_path(path.as_ref(), self.files.root());
        self.previews.clear();
        cx.notify();
    }

    /// Returns whether the canvas differs from the bytes last read or written.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.scene.is_dirty()
    }

    /// Writes the canvas through the shared JSON formatter.
    ///
    /// # Errors
    ///
    /// Returns [`CanvasSaveError::Conflict`] when another program changed the
    /// file since it was read, and [`CanvasSaveError::Failed`] when the file
    /// cannot be read or written.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), CanvasSaveError> {
        if let Some(error) = &self.error {
            return Err(CanvasSaveError::Failed(format!(
                "refusing to overwrite {} while it is unreadable: {error}",
                self.path.display()
            )));
        }
        let text = self.scene.to_json();
        if text == self.saved_text {
            self.finish_save(text, cx);
            return Ok(());
        }
        self.check_disk(&text)?;
        self.write(text, cx).map_err(CanvasSaveError::Failed)
    }

    /// Writes the canvas even when another program changed the file.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when the file cannot be written.
    pub fn save_over_disk(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.write(self.scene.to_json(), cx)
    }

    /// Drops the local edits and shows the file as it is on disk.
    pub fn reload_from_disk(&mut self, cx: &mut Context<Self>) {
        let (canvas, error, saved_text) = load_canvas(&self.path);
        self.show_disk_version(canvas, error, saved_text, cx);
    }

    /// Looks, off the UI thread, for files that changed on disk: the canvas
    /// itself is reloaded if it holds nothing unsaved, and a file card preview
    /// whose file changed is loaded again. The vault watcher reports notes
    /// only, so this is how changes to canvases are seen.
    pub(crate) fn check_disk_changes(&mut self, cx: &mut Context<Self>) {
        let path = self.path.clone();
        let root = self.files.root().to_path_buf();
        let known = self.disk_stamp;
        let previews: Vec<(String, Option<FileStamp>)> = self
            .previews
            .iter()
            .map(|(key, preview)| (preview_file(key).to_owned(), preview.stamp))
            .collect();
        let task = cx.background_spawn(async move {
            let changed: Vec<String> = previews
                .into_iter()
                .filter(|(file, stamp)| vault_file_stamp(&root, file) != *stamp)
                .map(|(file, _)| file)
                .collect();
            // A deleted canvas keeps what is shown; saving reports the deletion.
            let canvas = file_stamp(&path)
                .filter(|stamp| Some(*stamp) != known)
                .and_then(|stamp| {
                    let text = std::fs::read_to_string(&path).ok()?;
                    let parsed = parse_canvas(&text);
                    Some((stamp, text, parsed))
                });
            (path, changed, canvas)
        });
        cx.spawn(async move |this, cx| {
            let (path, changed, canvas) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.invalidate_referenced_previews(&changed, cx);
                if let Some((stamp, text, parsed)) = canvas
                    && this.path == path
                {
                    this.apply_disk_change(stamp, text, parsed, cx);
                }
            });
        })
        .detach();
    }

    fn apply_disk_change(
        &mut self,
        stamp: FileStamp,
        text: String,
        parsed: Result<Canvas, String>,
        cx: &mut Context<Self>,
    ) {
        if text == self.saved_text {
            self.disk_stamp = Some(stamp);
            return;
        }
        // Unsaved work stays; saving it reports the conflict. The stamp is not
        // recorded, so the file is looked at again once the view is idle.
        if self.is_dirty() || self.editing.is_some() || self.drag.is_some() || self.prompt.is_some()
        {
            return;
        }
        self.disk_stamp = Some(stamp);
        let (canvas, error) = match parsed {
            Ok(canvas) => (canvas, None),
            Err(message) => (Canvas::default(), Some(message)),
        };
        let mut selection = std::mem::take(&mut self.scene.selection);
        selection.retain_present(&canvas);
        self.show_disk_version(canvas, error, text, cx);
        self.scene.selection = selection;
    }

    fn show_disk_version(
        &mut self,
        canvas: Canvas,
        error: Option<String>,
        saved_text: String,
        cx: &mut Context<Self>,
    ) {
        self.editing = None;
        self.drag = None;
        self.hovered = None;
        self.prompt = None;
        self.guides.clear();
        self.clear_previews();
        self.scene = Scene::new(canvas);
        self.scene.mark_saved();
        self.error = error;
        self.saved_text = saved_text;
        self.status = None;
        cx.emit(CanvasEvent::Dirty(false));
        cx.notify();
    }

    /// The canvas as the text a save writes.
    #[must_use]
    pub fn text(&self) -> String {
        self.scene.to_json()
    }

    /// The text last read from or written to disk.
    #[must_use]
    pub fn saved_text(&self) -> &str {
        &self.saved_text
    }

    /// Replaces the canvas with a parsed snapshot as an unsaved change.
    ///
    /// # Errors
    ///
    /// Returns a diagnostic when `text` is not a valid canvas.
    pub fn restore_text(&mut self, text: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let canvas = parse_canvas(text)?;
        self.scene = Scene::new(canvas);
        self.scene.mark_dirty();
        self.editing = None;
        self.drag = None;
        self.hovered = None;
        self.prompt = None;
        self.guides.clear();
        self.clear_previews();
        self.error = None;
        self.status = Some("Restored local history".to_owned());
        cx.emit(CanvasEvent::Dirty(true));
        cx.notify();
        Ok(())
    }

    /// Compares the file with the text last read or written here. A file that
    /// already holds `next` is no conflict.
    fn check_disk(&self, next: &str) -> Result<(), CanvasSaveError> {
        let (kind, disk) = match std::fs::read_to_string(&self.path) {
            Ok(disk) if disk == self.saved_text || disk == next => return Ok(()),
            Ok(disk) => (ConflictKind::Modified, disk),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if self.saved_text.is_empty() {
                    return Ok(());
                }
                (ConflictKind::Deleted, String::new())
            }
            Err(error) => {
                return Err(CanvasSaveError::Failed(format!(
                    "could not read {}: {error}",
                    self.path.display()
                )));
            }
        };
        Err(CanvasSaveError::Conflict {
            kind,
            expected: ContentDigest::of(self.saved_text.as_bytes()),
            observed: ContentDigest::of(disk.as_bytes()),
        })
    }

    fn write(&mut self, text: String, cx: &mut Context<Self>) -> Result<(), String> {
        self.files.replace(&self.path, text.as_bytes())?;
        self.finish_save(text, cx);
        Ok(())
    }

    fn finish_save(&mut self, text: String, cx: &mut Context<Self>) {
        self.saved_text = text;
        self.scene.mark_saved();
        self.clear_previews();
        self.status = Some("Saved".to_owned());
        cx.emit(CanvasEvent::Dirty(false));
        cx.notify();
    }

    // ---- geometry ---------------------------------------------------------

    pub(super) fn size(&self) -> (f64, f64) {
        (
            f64::from(f32::from(self.bounds.size.width)),
            f64::from(f32::from(self.bounds.size.height)),
        )
    }

    pub(super) fn scale(&self) -> f64 {
        self.viewport.scale()
    }

    pub(super) fn local(&self, position: gpui::Point<Pixels>) -> Point {
        Point::new(
            f64::from(f32::from(position.x - self.bounds.origin.x)),
            f64::from(f32::from(position.y - self.bounds.origin.y)),
        )
    }

    pub(super) fn to_canvas(&self, position: gpui::Point<Pixels>) -> Point {
        self.viewport.to_canvas(self.local(position), self.size())
    }

    pub(super) fn screen_rect(&self, rect: &Rect) -> Rect {
        self.viewport.rect_to_screen(*rect, self.size())
    }

    pub(super) fn frame_bounds(&self, node: &Node) -> Bounds<Pixels> {
        let rect = self.screen_rect(&Rect::of(node));
        Bounds::new(
            point(
                self.bounds.origin.x + px(rect.x as f32),
                self.bounds.origin.y + px(rect.y as f32),
            ),
            size(px(rect.width as f32), px(rect.height as f32)),
        )
    }

    pub(super) fn window_point(&self, at: Point) -> gpui::Point<Pixels> {
        let screen = self.viewport.to_screen(at, self.size());
        point(
            self.bounds.origin.x + px(screen.x as f32),
            self.bounds.origin.y + px(screen.y as f32),
        )
    }

    pub(super) fn options(&self) -> Options {
        Options::from_config(&self.config)
    }

    /// The loaded `canvas.json` options.
    #[cfg(test)]
    pub(crate) fn config(&self) -> &CanvasConfig {
        &self.config
    }

    /// Whether the view may edit the canvas.
    pub(super) fn editable(&self) -> bool {
        !self.read_only
    }

    pub(super) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            self.palette_open = false;
        }
        cx.notify();
    }

    pub(super) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.settings_open = false;
        }
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        cx.notify();
    }

    pub(super) fn set_wheel_behavior(&mut self, wheel: WheelBehavior, cx: &mut Context<Self>) {
        let next = self
            .config
            .clone()
            .with_wheel_behavior(wheel)
            .with_snap_keys();
        self.apply_config(next, cx);
    }

    pub(super) fn toggle_snap(&mut self, target: SnapTarget, cx: &mut Context<Self>) {
        let next = self.config.toggled(target).with_snap_keys();
        self.apply_config(next, cx);
    }

    pub(super) fn step_zoom_breakpoint(&mut self, direction: f64, cx: &mut Context<Self>) {
        let current = self.options().zoom_breakpoint;
        let stepped = direction
            .mul_add(ZOOM_BREAKPOINT_STEP, current)
            .clamp(ZOOM_BREAKPOINT_MIN, ZOOM_BREAKPOINT_MAX);
        let stepped = (stepped * 100.0).round() / 100.0;
        let next = self
            .config
            .clone()
            .with_zoom_breakpoint(stepped)
            .with_snap_keys();
        self.apply_config(next, cx);
    }

    pub(super) fn toggle_read_only(&mut self, cx: &mut Context<Self>) {
        self.read_only = !self.read_only;
        if self.read_only {
            self.close_editor(cx);
            self.editing = None;
            self.drag = None;
            self.prompt = None;
            self.palette_open = false;
            self.guides.clear();
        }
        cx.notify();
    }

    fn apply_config(&mut self, next: CanvasConfig, cx: &mut Context<Self>) {
        if next == self.config {
            return;
        }
        self.status = Some(match self.store.save(&next) {
            Ok(()) => "Canvas settings saved".to_owned(),
            Err(error) => error,
        });
        self.config = next;
        cx.notify();
    }

    /// Applies a config Settings already wrote to `.painit/canvas.json`.
    pub(crate) fn sync_settings_config(&mut self, next: CanvasConfig, cx: &mut Context<Self>) {
        if next == self.config {
            return;
        }
        self.config = next;
        cx.notify();
    }

    pub(super) fn set_selection_color(&mut self, color: Color, cx: &mut Context<Self>) {
        if !self.editable() || self.scene.selection.is_empty() {
            return;
        }
        self.scene.begin();
        self.scene.set_selection_color(color);
        self.scene.commit();
        self.palette_open = false;
        Self::edited(cx);
    }

    // ---- operations -------------------------------------------------------

    pub(super) fn edited(cx: &mut Context<Self>) {
        cx.emit(CanvasEvent::Dirty(true));
        cx.notify();
    }

    pub(super) fn fit_all(&mut self) {
        self.viewport =
            Viewport::fit_nodes(self.scene.canvas.nodes.iter(), self.size(), FIT_PADDING)
                .unwrap_or_default();
        self.framed = true;
    }

    pub(super) fn fit_selection(&mut self) {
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

    pub(crate) fn add_text_at(&mut self, at: Point, text: &str, cx: &mut Context<Self>) -> String {
        if !self.editable() {
            return String::new();
        }
        self.scene.begin();
        let id = self.scene.add_text_card(at, text);
        self.scene.commit();
        Self::edited(cx);
        id
    }

    pub(super) fn add_text_at_center(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn viewport_center(&self) -> Point {
        Point::new(self.viewport.x, self.viewport.y)
    }

    pub(super) fn begin_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.close_editor(cx);
        let Some(text) = self.scene.node(id).and_then(|node| node.text.clone()) else {
            return;
        };
        self.scene.begin();
        self.editing = Some(EditMode::Text(id.to_owned()));
        self.scene.selection = Selection::only_node(id);
        self.editor.update(cx, |editor, cx| {
            load_editor_text(editor, &text, cx);
        });
        cx.notify();
    }

    pub(super) fn begin_group_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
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
            load_editor_text(editor, &label, cx);
        });
        cx.notify();
    }

    pub(super) fn close_editor(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.scene.commit();
            cx.emit(CanvasEvent::Dirty(self.scene.is_dirty()));
        }
    }

    pub(super) fn delete_selection(&mut self, cx: &mut Context<Self>) {
        if !self.editable() || self.scene.selection.is_empty() {
            return;
        }
        self.scene.begin();
        self.scene.delete_selection();
        self.scene.commit();
        Self::edited(cx);
    }

    pub(super) fn nudge(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        self.scene.begin();
        self.scene.nudge_selection(dx, dy);
        self.scene.commit();
        Self::edited(cx);
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if self.editable() && self.scene.undo() {
            Self::edited(cx);
        }
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editable() && self.scene.redo() {
            Self::edited(cx);
        }
    }

    pub(super) fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.viewport.zoom_step(ZOOM_STEP, self.size());
        cx.notify();
    }

    pub(super) fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.viewport.zoom_step(-ZOOM_STEP, self.size());
        cx.notify();
    }

    pub(super) fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.viewport.reset();
        cx.notify();
    }

    pub(super) fn zoom_to_fit(&mut self, cx: &mut Context<Self>) {
        self.fit_all();
        cx.notify();
    }

    pub(super) fn zoom_to_selection(&mut self, cx: &mut Context<Self>) {
        self.fit_selection();
        cx.notify();
    }

    pub(super) fn duplicate(&mut self, cx: &mut Context<Self>) {
        if !self.editable() || self.scene.selection.is_empty() {
            return;
        }
        self.scene.begin();
        let _ = self.scene.duplicate_selection(Point::new(GRID, GRID));
        self.scene.commit();
        Self::edited(cx);
    }

    pub(super) fn group_selection(&mut self, cx: &mut Context<Self>) {
        if !self.editable() || self.scene.selection.nodes.is_empty() {
            return;
        }
        self.scene.begin();
        let _ = self.scene.group_selection(40.0);
        self.scene.commit();
        Self::edited(cx);
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let clip = self.scene.copy_selection();
        if clip.nodes.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(clip.to_json()));
        self.status = Some("Copied".to_owned());
        cx.notify();
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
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

    pub(super) fn add_file_card(&mut self, value: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let centre = self.viewport_center();
        let (width, height) = painit_core::canvas::DEFAULT_FILE_CARD;
        let (file, subpath) = value
            .split_once('#')
            .map_or((value, None), |(file, heading)| {
                (file, Some(format!("#{heading}")))
            });
        self.scene.begin();
        let id = self.scene.add_file_card(
            Point::new(
                (centre.x - width / 2.0).round(),
                (centre.y - height / 2.0).round(),
            ),
            file,
            subpath.as_deref(),
        );
        self.scene.commit();
        Self::edited(cx);
        self.scene.selection = Selection::only_node(&id);
    }

    pub(super) fn add_link_card(&mut self, value: &str, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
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

    pub(super) fn open_prompt(
        &mut self,
        kind: PromptKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() {
            return;
        }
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
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &TextAreaEvent, window, cx| {
                if let TextAreaEvent::Submitted { content } = event {
                    let kind = this.prompt.as_ref().map(|prompt| prompt.kind);
                    this.close_prompt(window, cx);
                    match kind {
                        Some(PromptKind::File) => this.add_file_card(content, cx),
                        Some(PromptKind::Link) => this.add_link_card(content, cx),
                        None => {}
                    }
                }
            },
        );
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.prompt = Some(Prompt {
            kind,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the file or link prompt and hands the keyboard back to the board.
    pub(super) fn close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }
}
