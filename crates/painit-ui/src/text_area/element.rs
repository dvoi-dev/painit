use super::*;

impl Render for TextArea {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self
            .last_bounds
            .map_or(px(800.0), |bounds| content_width(bounds, self.chrome));
        self.open_fold_over_caret();
        self.rebuild_rows(width, window);
        self.rendered_width = Some(width);
        let single_line = self.buffer.mode == InputMode::SingleLine;
        let key_context = self.key_context;
        let a11y_label = self.a11y_label.clone().unwrap_or_else(|| {
            if self.placeholder.is_empty() {
                SharedString::from("Text input")
            } else {
                self.placeholder.clone()
            }
        });
        let mut root = div()
            .id(ElementId::NamedInteger("text-area".into(), self.element_id))
            .debug_selector(move || key_context.to_owned())
            .key_context(self.key_context)
            .track_focus(&self.focus_handle)
            .role(if single_line {
                Role::TextInput
            } else {
                Role::MultilineTextInput
            })
            .aria_label(a11y_label)
            .when(!self.placeholder.is_empty(), |root| {
                root.aria_placeholder(self.placeholder.clone())
            })
            .on_key_down(cx.listener(Self::key_down))
            .cursor(CursorStyle::IBeam)
            .when(!single_line, |root| root.bg(self.colors.background))
            .when(single_line, |root| {
                root.w_full()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .px(px(2.0))
                    .py(px(1.0))
            })
            .text_color(self.colors.foreground)
            .font(self.font.clone())
            .text_size(self.font_size)
            .line_height(self.line_height)
            .relative()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::delete_to_line_start))
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::move_word_left))
            .on_action(cx.listener(Self::move_word_right))
            .on_action(cx.listener(Self::move_paragraph_up))
            .on_action(cx.listener(Self::move_paragraph_down))
            .on_action(cx.listener(Self::move_document_start))
            .on_action(cx.listener(Self::move_document_end))
            .on_action(cx.listener(Self::move_page_up))
            .on_action(cx.listener(Self::move_page_down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_paragraph_up))
            .on_action(cx.listener(Self::select_paragraph_down))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::insert_newline))
            .on_action(cx.listener(Self::insert_tab))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::on_secondary_mouse_down),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_hover(cx.listener(Self::on_hover))
            .child(TextAreaElement { input: cx.entity() });
        if window.is_a11y_active() {
            root = root.aria_value(self.buffer.content().to_owned());
        }
        let gutter = self.gutter_width();
        // Only the rows on screen build a widget element: a long note's
        // off-screen tables, callouts and embeds cost nothing until they
        // scroll into view. The content mask is a frame old, so the editor's
        // painted bounds move with the scroll that happened since.
        let visible = self.last_bounds.map(|mut bounds| {
            bounds.origin.y += self.scroll_handle.offset().y - self.painted_scroll.y;
            visible_row_range(bounds, &self.rows, window)
        });
        for (row_index, row) in self.rows.rows.iter().copied().enumerate() {
            if visible
                .as_ref()
                .is_some_and(|visible| !visible.contains(&row_index))
            {
                continue;
            }
            let Some(widget_index) = row.widget else {
                continue;
            };
            let Some(widget) = self.widgets.get(widget_index) else {
                continue;
            };
            let scroll = self.layout.table_scroll(widget_index);
            let dimmed = self.focus_mode && !self.active_paragraph.contains(&widget.start);
            let element = widget.element_with_callouts(
                &self.theme,
                f32::from(self.font_size),
                self.embed_source.as_ref(),
                self.link_hover.as_ref(),
                scroll,
                self.callouts.as_ref(),
            );
            root = root.child(
                div()
                    .absolute()
                    .top(row.top)
                    .left(px(0.0))
                    .right(px(0.0))
                    .pl(gutter)
                    .pr(px(8.0))
                    .h(row.height)
                    .overflow_hidden()
                    .opacity(if dimmed {
                        crate::editor_line::DIM_OPACITY
                    } else {
                        1.0
                    })
                    .child(element),
            );
            if let Some(overlay) =
                active_table_cell_overlay(self, widget, row, width, gutter, scroll, window)
            {
                root = root.child(overlay);
            }
        }
        root
    }
}

/// The editable text of a table cell, painted over its hidden static twin.
fn active_table_cell_overlay(
    input: &TextArea,
    widget: &editor_widgets::Widget,
    row: editor_widgets::Row,
    width: Pixels,
    gutter: Pixels,
    scroll: Option<&gpui::ScrollHandle>,
    window: &Window,
) -> Option<gpui::AnyElement> {
    let caret = widget.editing.as_ref()?;
    let (cell_row, cell_col, cell_range) = widget.active_table_cell()?;
    let cell_text = widget.source.get(cell_range.clone())?;
    let geometry = widget.table_geometry(
        width,
        f32::from(input.font_size),
        input.embed_source.as_deref(),
        window,
    )?;
    let (x, y, cell_width, cell_height) = geometry.cell_text_rect(cell_row, cell_col)?;
    let scroll_x = scroll.map_or(px(0.0), |handle| handle.offset().x);
    let cursor = caret
        .cursor
        .saturating_sub(cell_range.start)
        .min(cell_text.len());
    let cursor = floor_char_boundary(cell_text, cursor);
    let selection = caret.selection.as_ref().and_then(|selection| {
        let start = floor_char_boundary(
            cell_text,
            selection
                .start
                .max(cell_range.start)
                .saturating_sub(cell_range.start)
                .min(cell_text.len()),
        );
        let end = floor_char_boundary(
            cell_text,
            selection
                .end
                .min(cell_range.end)
                .saturating_sub(cell_range.start)
                .min(cell_text.len()),
        );
        (start < end).then_some(start..end)
    });
    let at = painit_core::text::table::table_at(&widget.source, caret.cursor)?;
    let alignment = at
        .table
        .alignments
        .get(cell_col)
        .copied()
        .unwrap_or(painit_core::text::Alignment::None);
    let mut font = input.font.clone();
    if cell_row == 0 {
        font.weight = gpui::FontWeight::SEMIBOLD;
    }
    let element = ActiveTableCellElement {
        text: SharedString::from(cell_text.to_owned()),
        cursor,
        selection,
        focused: caret.focused,
        width: cell_width,
        height: cell_height,
        font,
        base: input.base_metrics(),
        colors: input.colors,
        theme: input.theme,
        alignment,
    };
    Some(
        div()
            .absolute()
            .top(row.top)
            .left(gutter)
            .right(px(8.0))
            .h(row.height)
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left(x + scroll_x)
                    .top(y)
                    .w(cell_width)
                    .h(cell_height)
                    .overflow_hidden()
                    .child(element),
            )
            .into_any_element(),
    )
}

fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Paints one table cell's editable source text, selection, and caret.
struct ActiveTableCellElement {
    text: SharedString,
    cursor: usize,
    selection: Option<Range<usize>>,
    focused: bool,
    width: Pixels,
    height: Pixels,
    font: Font,
    base: BaseMetrics,
    colors: TextAreaColors,
    theme: Theme,
    alignment: painit_core::text::Alignment,
}

struct ActiveTableCellPrepaint {
    line: EditorLine,
}

impl Element for ActiveTableCellElement {
    type RequestLayoutState = ();
    type PrepaintState = ActiveTableCellPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = self.width.into();
        style.size.height = self.height.into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let key = LineKey {
            request: PreviewRequest::Source,
            context: LineContext::default(),
            folded: FoldState::Open,
            position: LinePosition::Later,
            dimmed: false,
            spellcheck: 0,
        };
        let context = ShapeContext {
            text_font: &self.font,
            base: self.base,
            colors: &self.colors,
            theme: &self.theme,
            width: Some(bounds.size.width.max(px(1.0))),
            spellcheck: None,
        };
        let line = EditorLine::shape(&self.text, key, &context, window);
        ActiveTableCellPrepaint { line }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line = &prepaint.line;
        let offset_x = match self.alignment {
            painit_core::text::Alignment::Center => {
                ((bounds.size.width - line.width()) * 0.5).max(px(0.0))
            }
            painit_core::text::Alignment::Right => (bounds.size.width - line.width()).max(px(0.0)),
            painit_core::text::Alignment::Left | painit_core::text::Alignment::None => px(0.0),
        };
        let origin = point(bounds.origin.x + offset_x, bounds.origin.y);
        if let Some(selection) = &self.selection {
            for (left, top, right) in line.selection_strips(selection.clone()) {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + left, origin.y + top),
                        size((right - left).max(px(0.0)), line.metrics.line_height),
                    ),
                    self.colors.selection,
                ));
            }
        }
        line.paint_text(origin, window, cx);
        if self.focused {
            let caret = origin + line.point_of_source(self.cursor);
            window.paint_quad(fill(
                Bounds::new(caret, size(px(2.0), line.metrics.line_height)),
                self.colors.cursor,
            ));
        }
    }
}

/// The editor's custom-painted rows and the widget children above them.
struct TextAreaElement {
    input: Entity<TextArea>,
}

struct TextAreaPrepaint {
    rows: Vec<editor_widgets::Row>,
    lines: Vec<Option<Rc<EditorLine>>>,
    placeholder_line: Option<gpui::ShapedLine>,
    gutter_lines: Vec<gpui::ShapedLine>,
    /// Code blocks, quote bars, and rules, below everything else.
    block_quads: Vec<PaintQuad>,
    /// Selections, between the run backgrounds and the glyphs.
    selection_quads: Vec<PaintQuad>,
    /// Carets and indentation guides, above the glyphs.
    quads: Vec<PaintQuad>,
    checkboxes: Vec<(Bounds<Pixels>, CheckState)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckState {
    Open,
    Done,
}

impl Element for TextAreaElement {
    type RequestLayoutState = ();
    type PrepaintState = TextAreaPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        let height = if input.rows.rows.is_empty() {
            input.line_height * input.visible_rows()
        } else {
            input.rows.height
        };
        style.size.height = height.max(input.line_height).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let width = content_width(bounds, self.input.read(cx).chrome);
        // `render` already laid this frame out unless the width moved.
        if self
            .input
            .update(cx, |input, _cx| input.rendered_width.take())
            != Some(width)
        {
            let previous_height = self.input.read(cx).rows.height;
            self.input
                .update(cx, |input, _cx| input.rebuild_rows(width, window));
            if (self.input.read(cx).rows.height - previous_height).abs() > px(0.5) {
                // The element was laid out with the previous width's heights;
                // ask for one more frame at the settled height.
                window.request_animation_frame();
            }
        }
        if !self.input.read(cx).layout_settled {
            window.request_animation_frame();
        }
        let (visible, rows, lines) = self.input.update(cx, |input, _cx| {
            let visible = visible_row_range(bounds, &input.rows, window);
            let rows = input
                .rows
                .rows
                .get(visible.clone())
                .unwrap_or_default()
                .to_vec();
            let revealed = input.revealed_selection(window);
            let lines: Vec<Option<Rc<EditorLine>>> = rows
                .iter()
                .map(|row| {
                    row.widget.is_none().then(|| {
                        let key = input.line_key(row.line, revealed.as_ref());
                        input.shaped_line(row.line, key, width, window)
                    })
                })
                .collect();
            (visible, rows, lines)
        });
        let input = self.input.read(cx);
        let font = input.font.clone();

        let mut gutter_lines = Vec::new();
        if input.chrome.line_numbers {
            let number_size = input.font_size * 0.75;
            let run = TextRun {
                len: 0,
                font: font.clone(),
                color: input.theme.outline,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            for row in &rows {
                let number = format!("{}", row.line.saturating_add(1));
                let mut run = run.clone();
                run.len = number.len();
                gutter_lines.push(window.text_system().shape_line(
                    SharedString::from(number),
                    number_size,
                    &[run],
                    None,
                ));
            }
        }

        let placeholder_line = if input.buffer.content().is_empty()
            && !input.placeholder.is_empty()
            && visible.start == 0
        {
            let run = TextRun {
                len: input.placeholder.len(),
                font,
                color: input.colors.faint,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(window.text_system().shape_line(
                input.placeholder.clone(),
                input.font_size,
                &[run],
                None,
            ))
        } else {
            None
        };

        let view = LineView {
            rows: &rows,
            lines: &lines,
            bounds,
        };
        let (block_quads, checkboxes) = block_decorations(input, &view);
        let selection_quads = selection_quads(input, &view);
        let quads = overlay_quads(input, &view, window);

        if input.buffer.reveal == RevealRequest::EnsureCaretVisible {
            reveal_caret_in_viewport(input, bounds, window);
            self.input
                .update(cx, |input, _cx| input.buffer.reveal = RevealRequest::None);
        }

        TextAreaPrepaint {
            rows,
            lines,
            placeholder_line,
            gutter_lines,
            block_quads,
            selection_quads,
            quads,
            checkboxes,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        let chrome = self.input.read(cx).chrome;
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        paint_placeholder(
            prepaint.placeholder_line.as_ref(),
            &prepaint.rows,
            bounds,
            chrome,
            window,
            cx,
        );
        for quad in prepaint.block_quads.drain(..) {
            window.paint_quad(quad);
        }
        let view = LineView {
            rows: &prepaint.rows,
            lines: &prepaint.lines,
            bounds,
        };
        for (line, row) in view.lines() {
            line.paint_backgrounds(view.origin(line, row, chrome), window, cx);
        }
        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }
        for (line, row) in view.lines() {
            line.paint_text(view.origin(line, row, chrome), window, cx);
        }
        let theme = self.input.read(cx).theme;
        for (bounds, state) in prepaint.checkboxes.drain(..) {
            paint_checkbox(bounds, state, &theme, window, cx);
        }
        if chrome.line_numbers {
            paint_gutter_numbers(
                &prepaint.gutter_lines,
                &prepaint.rows,
                bounds,
                chrome,
                window,
                cx,
            );
        }
        for quad in prepaint.quads.drain(..) {
            window.paint_quad(quad);
        }
        self.input.update(cx, |input, _cx| {
            input.last_bounds = Some(bounds);
            input.painted_scroll = input.scroll_handle.offset();
        });
    }
}

fn paint_placeholder(
    placeholder: Option<&gpui::ShapedLine>,
    rows: &[editor_widgets::Row],
    bounds: Bounds<Pixels>,
    chrome: EditorChrome,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(placeholder) = placeholder else {
        return;
    };
    let Some(first_row) = rows.first() else {
        return;
    };
    let origin = point(text_left(bounds, chrome), bounds.top() + first_row.top);
    if let Err(error) = placeholder.paint(
        origin,
        first_row.height,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    ) {
        tracing::warn!(%error, "failed to paint placeholder");
    }
}

fn paint_gutter_numbers(
    gutter_lines: &[gpui::ShapedLine],
    rows: &[editor_widgets::Row],
    bounds: Bounds<Pixels>,
    chrome: EditorChrome,
    window: &mut Window,
    cx: &mut App,
) {
    for (offset, number) in gutter_lines.iter().enumerate() {
        let Some(row) = rows.get(offset) else {
            continue;
        };
        let gutter_left = if chrome.right_to_left {
            bounds.right() - px(editor_preview::GUTTER_WIDTH)
        } else {
            bounds.left()
        };
        let x = gutter_left + px(editor_preview::GUTTER_WIDTH) - px(6.0) - number.width;
        let origin = point(x, bounds.top() + row.top);
        if let Err(error) =
            number.paint(origin, row.height, gpui::TextAlign::Left, None, window, cx)
        {
            tracing::warn!(%error, "failed to paint line number");
        }
    }
}

/// The lines on screen with the rows they are painted in.
struct LineView<'a> {
    rows: &'a [editor_widgets::Row],
    lines: &'a [Option<Rc<EditorLine>>],
    bounds: Bounds<Pixels>,
}

impl<'a> LineView<'a> {
    /// Every row that shows a source line rather than a widget.
    fn lines(&self) -> impl Iterator<Item = (&'a EditorLine, &'a editor_widgets::Row)> + use<'a> {
        self.lines
            .iter()
            .zip(self.rows)
            .filter_map(|(line, row)| Some((line.as_deref()?, row)))
    }

    /// Where the line's own coordinates start in the window.
    fn origin(
        &self,
        line: &EditorLine,
        row: &editor_widgets::Row,
        chrome: EditorChrome,
    ) -> Point<Pixels> {
        point(
            line_origin_x(line, chrome, self.bounds),
            self.bounds.top() + row.top,
        )
    }
}

/// Code block panels, quote bars, rules, and the checkboxes of task items.
fn block_decorations(
    input: &TextArea,
    view: &LineView<'_>,
) -> (Vec<PaintQuad>, Vec<(Bounds<Pixels>, CheckState)>) {
    let mut quads = Vec::new();
    let mut checkboxes = Vec::new();
    let theme = &input.theme;
    let left = text_left(view.bounds, input.chrome);
    let width = content_width(view.bounds, input.chrome);
    for (line, row) in view.lines() {
        let origin = view.origin(line, row, input.chrome);
        let context = &line.key.context;
        if context.kind.is_code() && input.live_preview {
            let (first, last) = context.block.unwrap_or((row.line, row.line));
            let radius = |edge: usize| {
                if row.line == edge {
                    px(crate::theme::RADIUS_M)
                } else {
                    px(0.0)
                }
            };
            quads.push(
                fill(
                    Bounds::new(point(left, origin.y), size(width, row.height)),
                    theme.surface_lowest,
                )
                .corner_radii(Corners {
                    top_left: radius(first),
                    top_right: radius(first),
                    bottom_left: radius(last),
                    bottom_right: radius(last),
                }),
            );
        }
        for depth in 0..line.preview.quote_depth {
            let x = origin.x + line.metrics.font_size * depth + px(1.0);
            quads.push(fill(
                Bounds::new(point(x, origin.y), size(px(3.0), row.height)),
                theme.accent.opacity(0.7),
            ));
        }
        if line.preview.rule {
            quads.push(fill(
                Bounds::new(
                    point(left, origin.y + row.height * 0.5),
                    size(width, px(1.0)),
                ),
                theme.border,
            ));
        }
        if let (Some(task), Some((start, end, top))) = (line.preview.task, line.task_span()) {
            let side = line.metrics.font_size.min(end - start).max(px(8.0));
            let inset = (line.metrics.line_height - side) * 0.5;
            checkboxes.push((
                Bounds::new(
                    point(
                        origin.x + start + (end - start - side) * 0.5,
                        origin.y + top + inset,
                    ),
                    size(side, side),
                ),
                if task.checked {
                    CheckState::Done
                } else {
                    CheckState::Open
                },
            ));
        }
    }
    (quads, checkboxes)
}

fn paint_checkbox(
    bounds: Bounds<Pixels>,
    state: CheckState,
    theme: &Theme,
    window: &mut Window,
    cx: &App,
) {
    let (background, border) = match state {
        CheckState::Open => (gpui::transparent_black(), theme.outline),
        CheckState::Done => (theme.accent, theme.accent),
    };
    window.paint_quad(quad(
        bounds,
        px(crate::theme::RADIUS_S),
        background,
        px(1.5),
        border,
        BorderStyle::Solid,
    ));
    if state == CheckState::Done
        && let Err(error) = window.paint_svg(
            bounds,
            SharedString::new_static(IconName::Check.path()),
            None,
            TransformationMatrix::unit(),
            theme.background,
            cx,
        )
    {
        tracing::warn!(%error, "failed to paint a checkbox");
    }
}

/// One strip per visual row of every selection.
fn selection_quads(input: &TextArea, view: &LineView<'_>) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    for selection in input
        .buffer
        .core
        .cursors()
        .sels
        .iter()
        .map(painit_core::text::Sel::range)
    {
        if selection.is_empty() {
            continue;
        }
        let (start_line, start_column) = input.buffer.line_column(selection.start);
        let (end_line, end_column) = input.buffer.line_column(selection.end);
        for (line, row) in view.lines() {
            if !(start_line..=end_line).contains(&row.line) {
                continue;
            }
            let start = if row.line == start_line {
                start_column
            } else {
                0
            };
            let length = input.buffer.line_str(row.line).len();
            let end = if row.line == end_line {
                end_column
            } else {
                length
            };
            let origin = view.origin(line, row, input.chrome);
            let mut strips = line.selection_strips(start..end);
            if row.line < end_line {
                // The selected line break shows as a sliver after the text.
                let caret = line.point_of_source(length);
                strips.push((caret.x, caret.y, caret.x + px(6.0)));
            }
            for (left, top, right) in strips {
                quads.push(fill(
                    Bounds::new(
                        point(origin.x + left, origin.y + top),
                        size(right - left, line.metrics.line_height),
                    ),
                    input.colors.selection,
                ));
            }
        }
    }
    quads
}

/// Carets and indentation guides.
fn overlay_quads(input: &TextArea, view: &LineView<'_>, window: &Window) -> Vec<PaintQuad> {
    let mut quads = Vec::new();
    if input.focus_handle.is_focused(window) {
        for selection in &input.buffer.core.cursors().sels {
            let (caret_line, column) = input.buffer.line_column(selection.head);
            if let Some((line, row)) = view.lines().find(|(_, row)| row.line == caret_line) {
                let caret = view.origin(line, row, input.chrome) + line.point_of_source(column);
                quads.push(fill(
                    Bounds::new(caret, size(px(2.0), line.metrics.line_height)),
                    input.colors.cursor,
                ));
            }
        }
    }

    if input.chrome.indent_guides {
        let tab_size = input.indent.chars().count().max(1);
        let guide_color = input.theme.outline.opacity(0.35);
        for (line, row) in view.lines() {
            let raw = input.buffer.line_str(row.line);
            let indent = indent_columns(raw, tab_size);
            if line.key.context.kind != LineKind::Text || indent == 0 || raw.trim().is_empty() {
                continue;
            }
            let origin = view.origin(line, row, input.chrome);
            let offset = line.metrics.font_size * 0.25;
            for unit in (0..indent).step_by(tab_size) {
                let x = origin.x + line.point_of_source(unit.min(raw.len())).x + offset;
                quads.push(fill(
                    Bounds::new(point(x, origin.y), size(px(1.0), row.height)),
                    guide_color,
                ));
            }
        }
    }

    quads
}

fn text_left(bounds: Bounds<Pixels>, chrome: EditorChrome) -> Pixels {
    if chrome.line_numbers && !chrome.right_to_left {
        bounds.left() + px(editor_preview::GUTTER_WIDTH)
    } else {
        bounds.left()
    }
}

/// The width a row's text or widget may use inside `bounds`.
pub(super) fn content_width(bounds: Bounds<Pixels>, chrome: EditorChrome) -> Pixels {
    let gutter = if chrome.line_numbers {
        px(editor_preview::GUTTER_WIDTH)
    } else {
        px(0.0)
    };
    (bounds.size.width - gutter - px(8.0)).max(px(1.0))
}

/// A window position relative to the line painted in `row`.
pub(super) fn line_point(
    line: &EditorLine,
    row: &editor_widgets::Row,
    position: Point<Pixels>,
    chrome: EditorChrome,
    bounds: Bounds<Pixels>,
) -> Point<Pixels> {
    point(
        position.x - line_origin_x(line, chrome, bounds),
        position.y - bounds.top() - row.top,
    )
}

pub(super) fn line_origin_x(
    line: &EditorLine,
    chrome: EditorChrome,
    bounds: Bounds<Pixels>,
) -> Pixels {
    let left = text_left(bounds, chrome);
    if line.rtl {
        let right = if chrome.line_numbers && chrome.right_to_left {
            bounds.right() - px(editor_preview::GUTTER_WIDTH)
        } else {
            bounds.right()
        };
        let width = (right - left).max(px(0.0));
        left + (width - line.width()).max(px(0.0))
    } else {
        left
    }
}

/// Returns the row range that intersects the current paint clip.
fn visible_row_range(
    bounds: Bounds<Pixels>,
    rows: &editor_widgets::Rows,
    window: &Window,
) -> Range<usize> {
    let count = rows.rows.len();
    if count == 0 {
        return 0..0;
    }
    let mask = window.content_mask();
    let visible_top = (mask.bounds.top() - bounds.top()).max(px(0.0));
    let visible_bottom = (mask.bounds.bottom() - bounds.top()).min(bounds.size.height);
    if visible_bottom <= visible_top {
        return 0..0;
    }
    // One row of overscan on each side keeps scrolling smooth while bounding
    // shaping and painting to what is actually on screen.
    let first = rows
        .rows
        .iter()
        .position(|row| row.top + row.height >= visible_top)
        .unwrap_or(count)
        .saturating_sub(1);
    let last = rows
        .rows
        .iter()
        .rposition(|row| row.top <= visible_bottom)
        .map_or(count, |index| index.saturating_add(2))
        .min(count);
    let first = first.min(count);
    if last <= first { 0..0 } else { first..last }
}

fn reveal_caret_in_viewport(input: &TextArea, bounds: Bounds<Pixels>, window: &Window) {
    let (caret_line, column) = input.buffer.line_column(input.buffer.cursor());
    let caret_row = input.row_covering(caret_line).unwrap_or(0);
    let row_count = input.visible_rows();
    let scroll_bounds = input.scroll_handle.bounds();
    let viewport_height = scroll_bounds.size.height;
    let offset = input.scroll_handle.offset();
    let padding_top = (bounds.top() - offset.y - scroll_bounds.top()).max(px(0.0));
    let max_scroll = input.scroll_handle.max_offset().y;
    let content_height = if max_scroll > px(0.0) {
        viewport_height + max_scroll
    } else {
        input.rows.height + padding_top * 2.0
    };
    // Inside a wrapped paragraph only the caret's own row has to be visible.
    let (offset_in_row, row_height, first, last) = input
        .buffer
        .shaped_cache
        .get(caret_line)
        .filter(|_| {
            input
                .rows
                .rows
                .get(caret_row)
                .is_some_and(|row| row.widget.is_none())
        })
        .map_or_else(
            || (px(0.0), input.row_height(caret_row), true, true),
            |line| {
                let visual = line.row_of_source(column);
                (
                    line.point_of_source(column).y,
                    line.metrics.line_height,
                    visual == 0,
                    visual + 1 == line.row_count(),
                )
            },
        );
    let caret_y = if caret_row == 0 && first {
        px(0.0)
    } else {
        padding_top + input.row_top(caret_row) + offset_in_row
    };
    let reveal_height = if caret_row.saturating_add(1) == row_count && last {
        row_height + padding_top
    } else {
        row_height
    };
    let next_y = if input.typewriter {
        compute_typewriter_offset(caret_y, row_height, viewport_height, content_height)
    } else {
        compute_vertical_reveal_offset(
            caret_y,
            reveal_height,
            viewport_height,
            offset.y,
            content_height,
        )
    };
    if let Some(next_y) = next_y
        && next_y != offset.y
    {
        input.scroll_handle.set_offset(point(offset.x, next_y));
        // `#editor-scroll` computed its frame scroll offset before this child
        // prepaint ran, so schedule an immediate next-frame redraw.
        window.request_animation_frame();
    }
}
