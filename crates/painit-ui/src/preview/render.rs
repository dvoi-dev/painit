use super::parse::parse_markdown;
use super::*;

/// Height of a `.base` embed box; the bases view scrolls inside it.
const BASE_EMBED_HEIGHT: f32 = 360.0;

#[must_use]
pub fn render_parsed_markdown(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    on_link: &LinkHandler,
) -> AnyElement {
    render_parsed_markdown_scaled(parsed, theme, FONT_TEXT, on_link)
}

/// Renders a pre-parsed [`ParsedMarkdown`] AST at a custom body text size.
///
/// `body_size` scales the body text, headings, and code blocks from the
/// configured `appearance.json` base font size, so a vault's font setting
/// applies to preview panes as well as the source editor.
#[must_use]
pub fn render_parsed_markdown_scaled(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
) -> AnyElement {
    render_parsed_markdown_scaled_with(parsed, theme, body_size, on_link, None)
}

/// Renders a parsed note with a hover callback for its links and embeds.
#[must_use]
pub fn render_parsed_markdown_hover(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    on_hover: &LinkHoverHandler,
) -> AnyElement {
    render_parsed_markdown_scaled_with(parsed, theme, body_size, on_link, Some(on_hover))
}

fn render_parsed_markdown_scaled_with(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    on_hover: Option<&LinkHoverHandler>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver: None,
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::Document,
        active_table: None,
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: true,
        table_scroll_handle: None,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note with a resolver for inline note and image embeds.
#[must_use]
pub fn render_parsed_markdown_with(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: &dyn EmbedResolver,
) -> AnyElement {
    render_parsed_markdown_with_hover(parsed, theme, body_size, on_link, resolver, None)
}

/// Renders a parsed note with an embed resolver and a hover callback.
#[must_use]
pub fn render_parsed_markdown_with_hover(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: &dyn EmbedResolver,
    on_hover: Option<&LinkHoverHandler>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver: Some(resolver),
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::Document,
        active_table: None,
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: true,
        table_scroll_handle: None,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note without outer document margins or `CONTENT_MAX_WIDTH`
/// centering, for inline live-preview widgets inside the editor.
#[must_use]
pub(crate) fn render_parsed_markdown_embedded(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    on_hover: Option<&LinkHoverHandler>,
    table_scroll: Option<&gpui::ScrollHandle>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver: None,
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::Nested,
        active_table: None,
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: table_scroll.is_some(),
        table_scroll_handle: table_scroll,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Renders a parsed note with an embed resolver and without outer document
/// margins or `CONTENT_MAX_WIDTH` centering, for inline live-preview widgets.
#[must_use]
pub(crate) fn render_parsed_markdown_embedded_with(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: &dyn EmbedResolver,
    on_hover: Option<&LinkHoverHandler>,
    table_scroll: Option<&gpui::ScrollHandle>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver: Some(resolver),
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::Nested,
        active_table: None,
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: table_scroll.is_some(),
        table_scroll_handle: table_scroll,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// How an editable table marks the cell the caret is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableEditingRender {
    /// Row index, the header being 0.
    pub row: usize,
    /// Column index.
    pub col: usize,
    /// Raw cell source, hidden in the static table and painted by the cell editor.
    pub cell_text: String,
    /// The rectangular block of cells selected like a spreadsheet, if any.
    pub selection: Option<painit_core::text::table::CellRange>,
}

/// Renders a parsed table widget while the caret is inside one of its cells.
///
/// The active cell keeps its space and row height but hides its rendered
/// text; the text area paints the editable cell and caret at the same
/// rectangle.
#[must_use]
#[allow(
    clippy::too_many_arguments,
    reason = "the table editing renderer threads the theme, resolver, editing state and scroll handle from the editor"
)]
pub(crate) fn render_parsed_markdown_embedded_table_editing(
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    resolver: Option<&dyn EmbedResolver>,
    editing: &TableEditingRender,
    on_hover: Option<&LinkHoverHandler>,
    table_scroll: Option<&gpui::ScrollHandle>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver,
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::Nested,
        active_table: Some(editing),
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: table_scroll.is_some(),
        table_scroll_handle: table_scroll,
    };
    render_blocks(&parsed.blocks, &ctx)
}

/// Parses and renders a Markdown source string into a block-level GPUI element.
#[must_use]
pub fn render_markdown(source: &str, theme: &Theme, on_link: &LinkHandler) -> AnyElement {
    let parsed = parse_markdown(source);
    render_parsed_markdown(&parsed, theme, on_link)
}

/// Renders a hover preview card for a note, with its title above the body.
/// The caller keeps `parsed` between frames, which keeps its folds.
#[must_use]
pub fn render_hover_preview(
    title: &str,
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
) -> AnyElement {
    render_hover_preview_with(
        title,
        parsed,
        theme,
        body_size,
        on_link,
        None,
        None,
        Vec::new(),
    )
}

/// Renders a hover preview card with link hover handling, an embed resolver,
/// and optional header actions.
#[allow(
    clippy::too_many_arguments,
    reason = "A hover card combines the preview surface, its handlers, and its header controls"
)]
#[must_use]
pub fn render_hover_preview_with(
    title: &str,
    parsed: &ParsedMarkdown,
    theme: &Theme,
    body_size: f32,
    on_link: &LinkHandler,
    on_hover: Option<&LinkHoverHandler>,
    resolver: Option<&dyn EmbedResolver>,
    header_actions: Vec<AnyElement>,
) -> AnyElement {
    let ids = RenderIds::default();
    let embeds = EmbedTrail::default();
    let ctx = RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        folds: &parsed.folded_callouts,
        resolver,
        ids: &ids,
        embeds: &embeds,
        depth: 0,
        surface: SurfaceKind::HoverCard,
        active_table: None,
        embedded: None,
        options: parsed.options,
        callouts: parsed.callouts(),
        table_scroll: false,
        table_scroll_handle: None,
    };
    hover_preview_card(
        title,
        theme,
        header_actions,
        div()
            .id(SharedString::from(format!("hover-preview-{title}")))
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(render_blocks(&parsed.blocks, &ctx))
            .into_any_element(),
    )
}

/// Renders a hover preview card whose body is an editable text area.
#[must_use]
pub fn render_hover_preview_editing(
    title: &str,
    editor: AnyElement,
    theme: &Theme,
    header_actions: Vec<AnyElement>,
) -> AnyElement {
    hover_preview_card(
        title,
        theme,
        header_actions,
        div()
            .id(SharedString::from(format!("hover-preview-editor-{title}")))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .p(px(12.0))
            .child(editor)
            .into_any_element(),
    )
}

fn hover_preview_card(
    title: &str,
    theme: &Theme,
    header_actions: Vec<AnyElement>,
    body: AnyElement,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .w(px(420.0))
        .max_h(px(360.0))
        .overflow_hidden()
        .bg(theme.surface_high)
        .border_1()
        .border_color(theme.border)
        .rounded(px(RADIUS_M))
        .shadow_lg()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(theme.divider)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(FONT_UI_SMALL))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(SharedString::from(title)),
                )
                .children(header_actions),
        )
        .child(body)
        .into_any_element()
}

/// Hands out unique element ids across one preview render tree.
///
/// GPUI attaches click state to an element id, so nested callouts and embeds
/// must not restart a local counter and collide with their parent's links.
#[derive(Debug, Default)]
struct RenderIds {
    next: Cell<usize>,
}

impl RenderIds {
    fn id(&self, prefix: &str) -> SharedString {
        let value = self.next.get();
        self.next.set(value.saturating_add(1));
        SharedString::from(format!("{prefix}-{value}"))
    }
}

/// Notes one render may inline. Nested embeds multiply.
const MAX_INLINED_NOTES: usize = 200;

/// The embeds one render has inlined so far.
#[derive(Debug, Default)]
struct EmbedTrail {
    /// Targets being rendered right now, outermost first.
    open: RefCell<Vec<String>>,
    inlined: Cell<usize>,
}

impl EmbedTrail {
    /// Starts inlining `target`, unless it is already inside itself or the
    /// render has inlined as many notes as it may.
    fn enter(&self, target: &str) -> bool {
        let mut open = self.open.borrow_mut();
        let inlined = self.inlined.get();
        if inlined >= MAX_INLINED_NOTES || open.iter().any(|note| note == target) {
            return false;
        }
        self.inlined.set(inlined.saturating_add(1));
        open.push(target.to_owned());
        true
    }

    fn leave(&self) {
        self.open.borrow_mut().pop();
    }
}

/// Where [`render_blocks`] is mounted, controlling outer margins and width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceKind {
    /// Top-level reading pane: `CONTENT_MAX_WIDTH` column on `theme.background`.
    Document,
    /// Compact hover-preview card: tighter padding without max-width centering.
    HoverCard,
    /// Nested container (callout, embed, footnote): zero outer padding.
    Nested,
}

/// Shared state every block and inline renderer reads.
#[derive(Clone, Copy)]
struct RenderCtx<'a> {
    theme: &'a Theme,
    body_size: f32,
    on_link: &'a LinkHandler,
    on_hover: Option<&'a LinkHoverHandler>,
    folds: &'a Arc<Mutex<HashSet<usize>>>,
    resolver: Option<&'a dyn EmbedResolver>,
    ids: &'a RenderIds,
    embeds: &'a EmbedTrail,
    depth: usize,
    surface: SurfaceKind,
    /// The editable cell of a Live Preview table widget, when one is active.
    active_table: Option<&'a TableEditingRender>,
    /// Vault path of the embedded note being rendered.
    embedded: Option<&'a str>,
    options: ReadingOptions,
    /// Callout Studio definitions for block, heading, and inline callouts.
    callouts: &'a CalloutRegistry,
    /// Whether wide tables scroll horizontally instead of squeezing their
    /// columns. Live Preview tables pass a scroll handle so the editor can
    /// follow the offset; hover previews and nested embeds keep the squeezed
    /// layout.
    table_scroll: bool,
    /// The scroll handle of a Live Preview table's horizontal scroll
    /// container, so the editor can follow its offset when placing the active
    /// cell and mapping clicks.
    table_scroll_handle: Option<&'a gpui::ScrollHandle>,
}

impl RenderCtx<'_> {
    const fn deeper(self) -> Self {
        Self {
            depth: self.depth.saturating_add(1),
            surface: SurfaceKind::Nested,
            ..self
        }
    }

    const fn nested(self) -> Self {
        Self {
            surface: SurfaceKind::Nested,
            ..self
        }
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "One block dispatch keeps every Markdown block kind and its nesting in view"
)]
fn render_blocks(blocks: &[MarkdownBlock], ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let body_size = ctx.body_size;
    let mut elements: Vec<AnyElement> = Vec::with_capacity(blocks.len());
    let scale = body_size / FONT_TEXT;

    for block in blocks {
        let element = match block {
            MarkdownBlock::Blank => div().h(px(8.0)).into_any_element(),
            MarkdownBlock::HorizontalRule => div()
                .h(px(1.0))
                .w_full()
                .bg(theme.divider)
                .my(px(8.0))
                .into_any_element(),
            MarkdownBlock::Math { tex } => render_math_block(tex, theme, body_size),
            MarkdownBlock::Heading { level, inlines } => {
                render_heading(*level, inlines, scale, ctx)
            }
            MarkdownBlock::CodeBlock { language, lines } => {
                render_code_block(lines, language.as_deref(), ctx)
            }
            MarkdownBlock::Blockquote { inlines } => div()
                .w_full()
                .my(px(4.0))
                .border_l(px(3.0))
                .border_color(theme.accent)
                .bg(theme.panel)
                .rounded_r(px(RADIUS_S))
                .px(px(12.0))
                .py(px(8.0))
                .child(render_paragraph(inlines, Some(theme.muted), ctx))
                .into_any_element(),
            MarkdownBlock::Callout {
                type_name,
                metadata,
                callout_type,
                title,
                fold,
                blocks,
                index,
            } => render_callout(
                type_name,
                metadata,
                *callout_type,
                title,
                *fold,
                blocks,
                *index,
                ctx,
            ),
            MarkdownBlock::CalloutHeading {
                level,
                type_name,
                metadata,
                title,
            } => render_callout_heading(*level, type_name, metadata, title, ctx),
            MarkdownBlock::Table {
                header,
                alignments,
                rows,
            } => render_table(header, alignments, rows, ctx),
            MarkdownBlock::Embed(embed) => render_embed(embed, ctx),
            MarkdownBlock::Footnotes { notes } => render_footnotes(notes, ctx),
            MarkdownBlock::List { items } => div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(items.iter().map(|item| render_list_item(item, ctx)))
                .into_any_element(),
            MarkdownBlock::Paragraph { inlines } => render_paragraph(inlines, None, ctx),
            MarkdownBlock::Details {
                open,
                summary,
                blocks,
            } => {
                let key = details_fold_key(summary, blocks);
                let folded = ctx
                    .folds
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .contains(&key);
                let collapsed = folded ^ !*open;
                let marker = if collapsed { "▸" } else { "▾" };
                let body = (!collapsed).then_some(blocks.as_slice());
                render_html_details(marker, summary, body, key, ctx)
            }
            MarkdownBlock::Preformatted { text } => render_preformatted(text, ctx),
            MarkdownBlock::HtmlTable { caption, rows } => {
                render_html_table(caption.as_deref(), rows, ctx)
            }
            MarkdownBlock::HtmlBlock { blocks } => div()
                .w_full()
                .flex()
                .flex_col()
                .child(render_blocks(blocks, &ctx.nested()))
                .into_any_element(),
        };
        elements.push(element);
    }

    let body = div()
        .flex()
        .flex_col()
        .text_size(px(body_size))
        .line_height(px(body_size * LINE_HEIGHT_NORMAL))
        .text_color(theme.foreground);
    match ctx.surface {
        SurfaceKind::Document => div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .bg(theme.background)
            .child(
                ctx.options
                    .width
                    .limit(body.w_full())
                    .px(px(24.0))
                    .py(px(16.0))
                    .gap(px(6.0))
                    .children(elements),
            )
            .into_any_element(),
        SurfaceKind::HoverCard => body
            .w_full()
            .p(px(12.0))
            .gap(px(4.0))
            .children(elements)
            .into_any_element(),
        SurfaceKind::Nested => body
            .w_full()
            .gap(px(4.0))
            .children(elements)
            .into_any_element(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "rendering a callout threads its header, metadata, fold state, nested blocks and render context"
)]
fn render_callout(
    type_name: &str,
    metadata: &[String],
    callout_type: CalloutType,
    title: &str,
    fold: Option<CalloutFold>,
    blocks: &[MarkdownBlock],
    index: usize,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let &RenderCtx {
        theme,
        folds,
        ids,
        callouts,
        ..
    } = ctx;
    let resolved = callouts.resolve_for(type_name, metadata, crate::theme::is_dark_theme(theme));
    let (color, background, body_color) = callout_palette(&resolved, callout_type, theme);
    let folded = {
        let set = folds
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set.contains(&index)
    };
    let default_collapsed = matches!(fold, Some(CalloutFold::Collapsed));
    let collapsed = folded ^ default_collapsed;
    let fold_arc = Arc::clone(folds);
    let chevron = if collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let title = if title.is_empty() {
        resolved.display_name.clone()
    } else {
        title.to_owned()
    };
    let mut callout = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(4.0))
        .rounded(px(RADIUS_M))
        .bg(background)
        .border_1()
        .border_color(color.opacity(0.45));
    let mut header = div()
        .id(ids.id("callout"))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(8.0))
        .cursor_pointer()
        .text_color(color)
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|style| style.bg(theme.hover))
        .on_click(move |_event, window, _cx| {
            let mut set = fold_arc
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !set.remove(&index) {
                set.insert(index);
            }
            drop(set);
            window.refresh();
        })
        .child(icon(chevron, 13.0, color))
        .child(callout_icon_element(&resolved.icon, 14.0, color))
        .child(SharedString::from(title));
    header = if collapsed {
        header.rounded(px(RADIUS_M))
    } else {
        header.rounded_t(px(RADIUS_M))
    };
    callout = callout.child(header);
    if !collapsed {
        callout = callout.child(
            div()
                .px(px(12.0))
                .pb(px(10.0))
                .pt(px(2.0))
                .text_color(body_color)
                .child(render_blocks(blocks, &ctx.nested())),
        );
    }
    callout.into_any_element()
}

/// Renders a `## [!type] Title` heading callout: a real heading with the
/// callout's accent, icon, and tinted background.
fn render_callout_heading(
    level: u8,
    type_name: &str,
    metadata: &[String],
    title: &[InlineSpan],
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let resolved =
        ctx.callouts
            .resolve_for(type_name, metadata, crate::theme::is_dark_theme(theme));
    let callout_type = canonical_callout_type(type_name);
    let (accent, background, _) = callout_palette(&resolved, callout_type, theme);
    let (size, weight, line_height) = heading_style_scaled(level, ctx.body_size / FONT_TEXT);
    let inline_ctx = RenderCtx {
        body_size: size,
        ..*ctx
    };
    let content = if title.is_empty() {
        vec![
            div()
                .child(SharedString::from(resolved.display_name.clone()))
                .into_any_element(),
        ]
    } else {
        render_inlines(title, Some(accent), &inline_ctx)
    };
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .my(px(4.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(RADIUS_S))
        .bg(background)
        .border_l(px(3.0))
        .border_color(accent)
        .child(callout_icon_element(&resolved.icon, size * 0.8, accent))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .text_size(px(size))
                .line_height(px(size * line_height))
                .font_weight(weight)
                .text_color(accent)
                .children(content),
        )
        .into_any_element()
}

/// Resolves accent, background, and body colours for one callout, falling
/// back to the theme when a configured colour cannot be parsed.
fn callout_palette(
    resolved: &painit_core::callouts::ResolvedCallout,
    callout_type: CalloutType,
    theme: &Theme,
) -> (Hsla, Hsla, Hsla) {
    let fallback = callout_color(callout_type, theme);
    let accent = crate::theme::parse_color(&resolved.colors.accent).unwrap_or(fallback);
    let background = crate::theme::parse_color(&resolved.colors.background)
        .unwrap_or_else(|| accent.opacity(0.14));
    let text = resolved
        .colors
        .text
        .as_deref()
        .and_then(crate::theme::parse_color)
        .unwrap_or(theme.foreground);
    (accent, background, text)
}

/// Paints a callout icon by name, accepting embedded icon names and emoji.
fn callout_icon_element(name: &str, size: f32, color: Hsla) -> AnyElement {
    if let Some(icon_name) = IconName::from_callout_icon(name) {
        return icon(icon_name, size, color).into_any_element();
    }
    let trimmed = name.trim();
    if !trimmed.is_empty() && !trimmed.is_ascii() {
        return div()
            .text_size(px(size))
            .line_height(px(size))
            .text_color(color)
            .child(SharedString::from(trimmed.to_owned()))
            .into_any_element();
    }
    icon(IconName::Pencil, size, color).into_any_element()
}

const fn callout_color(callout_type: CalloutType, theme: &Theme) -> Hsla {
    match callout_type {
        CalloutType::Note | CalloutType::Abstract | CalloutType::Info | CalloutType::Example => {
            theme.info
        }
        CalloutType::Todo => theme.accent,
        CalloutType::Tip | CalloutType::Success => theme.success,
        CalloutType::Question | CalloutType::Warning => theme.warning,
        CalloutType::Failure | CalloutType::Danger | CalloutType::Bug => theme.danger,
        CalloutType::Quote => theme.muted,
    }
}

/// Whether a table cell sits before the last column or on the trailing edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnEdge {
    Inner,
    Last,
}

fn render_table(
    header: &[Vec<InlineSpan>],
    alignments: &[TableAlignment],
    rows: &[Vec<Vec<InlineSpan>>],
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let columns = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let active_text = |row: usize, col: usize| {
        ctx.active_table
            .filter(|editing| editing.row == row && editing.col == col)
            .map(|editing| editing.cell_text.as_str())
    };
    let selected = |row: usize, col: usize| {
        ctx.active_table
            .and_then(|editing| editing.selection)
            .is_some_and(|range| range.contains(row, col))
    };
    let mut widths = vec![0_usize; columns];
    for (index, cell) in header.iter().enumerate() {
        if let Some(width) = widths.get_mut(index) {
            let chars = active_text(0, index)
                .map_or_else(|| super::inlines_chars(cell), |text| text.chars().count());
            *width = (*width).max(chars);
        }
    }
    for (row_index, row) in rows.iter().enumerate() {
        for (index, cell) in row.iter().enumerate() {
            if let Some(width) = widths.get_mut(index) {
                let chars = active_text(row_index.saturating_add(1), index)
                    .map_or_else(|| super::inlines_chars(cell), |text| text.chars().count());
                *width = (*width).max(chars);
            }
        }
    }
    let bases: Vec<gpui::Pixels> = widths
        .iter()
        .map(|&chars| px(table_basis_width(chars, ctx.body_size)))
        .collect();
    // The table's natural width: every column at its content basis plus the
    // table's own left and right borders. When the reading pane is narrower,
    // the table keeps this width and scrolls horizontally instead of squeezing
    // its columns into tall wrapped rows.
    let natural_width: f32 = bases.iter().map(|width| f32::from(*width)).sum::<f32>() + 2.0;
    let basis_at = |index: usize| {
        bases
            .get(index)
            .copied()
            .unwrap_or(px(TABLE_MIN_CELL_WIDTH))
    };
    let mut table = div()
        .debug_selector(|| "preview-table".into())
        .w_full()
        .flex()
        .flex_col()
        .my(px(6.0))
        .rounded(px(RADIUS_M))
        .overflow_hidden()
        .border_1()
        .border_color(theme.border);
    if ctx.table_scroll {
        table = table.min_w(px(natural_width));
    }
    let header_last = header.len().saturating_sub(1);
    table = table.child(
        div()
            .flex()
            .flex_row()
            .bg(theme.panel_alt)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .children(header.iter().enumerate().map(|(ix, cell)| {
                let edge = if ix == header_last {
                    ColumnEdge::Last
                } else {
                    ColumnEdge::Inner
                };
                let alignment = alignments.get(ix).copied().unwrap_or(TableAlignment::None);
                let is_selected = selected(0, ix);
                let spot = TableCellPosition {
                    row: 0,
                    col: ix,
                    selected: is_selected,
                };
                if let Some(text) = active_text(0, ix) {
                    return table_cell_raw(text, alignment, edge, basis_at(ix), ctx, spot);
                }
                table_cell(cell, alignment, edge, basis_at(ix), ctx, spot)
            })),
    );
    for (row_ix, row) in rows.iter().enumerate() {
        let row_last = row.len().saturating_sub(1);
        let mut row_div = div()
            .id(ctx.ids.id("table-row"))
            .flex()
            .flex_row()
            .border_t_1()
            .border_color(theme.border)
            .hover(|style| style.bg(theme.hover));
        if row_ix % 2 == 1 {
            row_div = row_div.bg(theme.panel.opacity(0.45));
        }
        table = table.child(row_div.children(row.iter().enumerate().map(|(ix, cell)| {
            let edge = if ix == row_last {
                ColumnEdge::Last
            } else {
                ColumnEdge::Inner
            };
            let alignment = alignments.get(ix).copied().unwrap_or(TableAlignment::None);
            let row = row_ix.saturating_add(1);
            let is_selected = selected(row, ix);
            let spot = TableCellPosition {
                row,
                col: ix,
                selected: is_selected,
            };
            if let Some(text) = active_text(row, ix) {
                return table_cell_raw(text, alignment, edge, basis_at(ix), ctx, spot);
            }
            table_cell(cell, alignment, edge, basis_at(ix), ctx, spot)
        })));
    }
    if ctx.table_scroll {
        // The scroll container measures its own width so a wheel over a table
        // that fits still scrolls the page, while a wheel over a table that
        // overflows scrolls only the table horizontally.
        let scroll_width = Rc::new(Cell::new(0.0_f32));
        let measured = Rc::clone(&scroll_width);
        let checked = Rc::clone(&scroll_width);
        let mut scroll = div()
            .id(ctx.ids.id("table-scroll"))
            .debug_selector(|| "table-scroll".into())
            .w_full()
            .overflow_x_scroll()
            .on_scroll(move |_, _, cx| {
                if natural_width > checked.get() {
                    cx.stop_propagation();
                }
            })
            .child(
                gpui::canvas(
                    move |bounds, _window, _cx| {
                        measured.set(f32::from(bounds.size.width));
                    },
                    |_, (), _, _| {},
                )
                .w_full()
                .h(px(0.0)),
            )
            .child(table.flex_none());
        if let Some(handle) = ctx.table_scroll_handle {
            scroll = scroll.track_scroll(handle);
        }
        scroll.into_any_element()
    } else {
        table.into_any_element()
    }
}

/// Narrowest a rendered table cell may be.
const TABLE_MIN_CELL_WIDTH: f32 = 60.0;

/// The content width a table column asks for, so long cells grow their
/// column instead of wrapping at an even split.
pub(crate) fn table_basis_width(chars: usize, font_size: f32) -> f32 {
    const CHAR_WIDTH: f32 = 0.6;
    const CELL_PAD_X: f32 = 20.0;
    const MAX_CELL_WIDTH: f32 = 420.0;
    let chars = f32::from(u16::try_from(chars).unwrap_or(u16::MAX));
    (chars * font_size)
        .mul_add(CHAR_WIDTH, CELL_PAD_X)
        .clamp(TABLE_MIN_CELL_WIDTH, MAX_CELL_WIDTH)
}

/// Where a rendered table cell sits and whether it is in the selected block.
#[derive(Debug, Clone, Copy)]
struct TableCellPosition {
    row: usize,
    col: usize,
    selected: bool,
}

fn table_cell(
    inlines: &[InlineSpan],
    alignment: TableAlignment,
    edge: ColumnEdge,
    basis: gpui::Pixels,
    ctx: &RenderCtx<'_>,
    spot: TableCellPosition,
) -> AnyElement {
    let content = div()
        .w_full()
        .flex()
        .flex_wrap()
        .children(render_inlines(inlines, None, ctx))
        .into_any_element();
    table_cell_content(content, alignment, edge, basis, ctx, spot)
}

/// A cell whose text keeps its layout but is invisible, while Live Preview
/// edits that cell over it.
fn table_cell_raw(
    text: &str,
    alignment: TableAlignment,
    edge: ColumnEdge,
    basis: gpui::Pixels,
    ctx: &RenderCtx<'_>,
    spot: TableCellPosition,
) -> AnyElement {
    let mut words = div().w_full().flex().flex_wrap();
    for word in text.split_inclusive(' ') {
        words = words.child(div().opacity(0.0).child(SharedString::from(word)));
    }
    table_cell_content(words.into_any_element(), alignment, edge, basis, ctx, spot)
}

fn table_cell_content(
    content: AnyElement,
    alignment: TableAlignment,
    edge: ColumnEdge,
    basis: gpui::Pixels,
    ctx: &RenderCtx<'_>,
    spot: TableCellPosition,
) -> AnyElement {
    let TableCellPosition { row, col, selected } = spot;
    let theme = ctx.theme;
    let mut cell = div()
        .debug_selector(move || format!("preview-cell-{row}-{col}"))
        .flex_grow(1.0)
        .flex_shrink(1.0)
        .flex_basis(basis)
        .min_w(px(TABLE_MIN_CELL_WIDTH))
        .overflow_hidden()
        .px(px(10.0))
        .py(px(6.0))
        .text_align(match alignment {
            TableAlignment::None | TableAlignment::Left => TextAlign::Left,
            TableAlignment::Center => TextAlign::Center,
            TableAlignment::Right => TextAlign::Right,
        })
        .child(content);
    if selected {
        cell = cell.bg(theme.selection);
    }
    if edge == ColumnEdge::Inner {
        cell = cell.border_r_1().border_color(theme.border);
    }
    cell.into_any_element()
}

fn render_html_details(
    marker: &str,
    summary: &[InlineSpan],
    body: Option<&[MarkdownBlock]>,
    key: usize,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let fold_arc = Arc::clone(ctx.folds);
    let mut details = div()
        .w_full()
        .my(px(4.0))
        .rounded(px(RADIUS_M))
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel)
        .child(
            div()
                .id(ctx.ids.id("details"))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(12.0))
                .py(px(6.0))
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .hover(|style| style.bg(theme.hover))
                .on_click(move |_event, window, _cx| {
                    let mut set = fold_arc
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !set.remove(&key) {
                        set.insert(key);
                    }
                    drop(set);
                    window.refresh();
                })
                .child(SharedString::from(marker))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .children(render_inlines(summary, None, ctx)),
                ),
        );
    if let Some(blocks) = body {
        details = details.child(
            div()
                .px(px(12.0))
                .pb(px(8.0))
                .child(render_blocks(blocks, &ctx.nested())),
        );
    }
    details.into_any_element()
}

/// A fold key for an HTML details block that cannot collide with a callout
/// index, stable while the block's summary and body stay the same.
fn details_fold_key(summary: &[InlineSpan], blocks: &[MarkdownBlock]) -> usize {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{summary:?}").hash(&mut hasher);
    format!("{blocks:?}").hash(&mut hasher);
    let high_bit = 1_usize << usize::BITS.saturating_sub(1);
    usize::try_from(hasher.finish()).unwrap_or(0) | high_bit
}

fn render_preformatted(text: &str, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let scale = ctx.body_size / FONT_TEXT;
    let mut block = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(4.0))
        .bg(theme.surface_lowest)
        .border_1()
        .border_color(theme.border)
        .rounded(px(RADIUS_M))
        .px(px(14.0))
        .py(px(12.0))
        .gap(px(2.0))
        .font_family(crate::fonts::mono())
        .text_size(px(FONT_UI_SMALL * scale))
        .text_color(theme.code);
    for line in text.split('\n') {
        block = block.child(div().child(SharedString::from(line)).into_any_element());
    }
    block.into_any_element()
}

fn render_html_table(
    caption: Option<&[InlineSpan]>,
    rows: &[crate::preview::HtmlTableRow],
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let columns = rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .fold(0_usize, |sum, cell| sum.saturating_add(cell.colspan))
        })
        .max()
        .unwrap_or_default()
        .clamp(1, super::parse::MAX_TABLE_SPAN);
    let occupied = vec![vec![false; columns]; rows.len()];
    let mut placed: Vec<(usize, usize, usize, usize, &crate::preview::HtmlTableCell)> = Vec::new();
    let mut taken = occupied;
    for (row_index, row) in rows.iter().enumerate() {
        let mut col = 0_usize;
        for cell in &row.cells {
            while col < columns
                && taken
                    .get(row_index)
                    .and_then(|r| r.get(col))
                    .copied()
                    .unwrap_or(false)
            {
                col += 1;
            }
            if col >= columns {
                break;
            }
            let colspan = cell.colspan.min(columns.saturating_sub(col)).max(1);
            let rowspan = cell
                .rowspan
                .min(rows.len().saturating_sub(row_index))
                .max(1);
            for r in row_index..row_index.saturating_add(rowspan) {
                if let Some(row_taken) = taken.get_mut(r) {
                    if row_taken.len() < columns {
                        row_taken.resize(columns, false);
                    }
                    for c in col..col.saturating_add(colspan).min(columns) {
                        if let Some(slot) = row_taken.get_mut(c) {
                            *slot = true;
                        }
                    }
                }
            }
            placed.push((row_index, col, colspan, rowspan, cell));
            col = col.saturating_add(colspan);
        }
    }
    let cols = u16::try_from(columns).unwrap_or(u16::MAX);
    let mut grid = div().w_full().grid().grid_cols(cols);
    for (row, col, colspan, rowspan, cell) in placed {
        let col_start = i16::try_from(col.saturating_add(1)).unwrap_or(i16::MAX);
        let col_end =
            i16::try_from(col.saturating_add(colspan).saturating_add(1)).unwrap_or(i16::MAX);
        let row_start = i16::try_from(row.saturating_add(1)).unwrap_or(i16::MAX);
        let row_end =
            i16::try_from(row.saturating_add(rowspan).saturating_add(1)).unwrap_or(i16::MAX);
        let mut element = div()
            .col_start(col_start)
            .col_end(col_end)
            .row_start(row_start)
            .row_end(row_end)
            .min_w(px(0.0))
            .overflow_hidden()
            .px(px(10.0))
            .py(px(6.0))
            .border_r_1()
            .border_b_1()
            .border_color(theme.border)
            .text_align(match cell.alignment {
                TableAlignment::None | TableAlignment::Left => TextAlign::Left,
                TableAlignment::Center => TextAlign::Center,
                TableAlignment::Right => TextAlign::Right,
            })
            .when(cell.header, |cell| {
                cell.bg(theme.panel_alt).font_weight(FontWeight::SEMIBOLD)
            })
            .child(div().w_full().flex().flex_wrap().children(render_inlines(
                &cell.inlines,
                None,
                ctx,
            )));
        if cell.rowspan > 1 {
            element = element.bg(theme.panel.opacity(0.35));
        }
        grid = grid.child(element);
    }
    let table = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(6.0))
        .rounded(px(RADIUS_M))
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .child(grid);
    let mut wrapper = div().w_full().flex().flex_col().child(table);
    if let Some(caption) = caption {
        wrapper = wrapper.child(
            div()
                .w_full()
                .flex()
                .justify_center()
                .pb(px(4.0))
                .text_size(px(ctx.body_size * 0.9))
                .text_color(theme.muted)
                .children(render_inlines_wrapped(caption, None, ctx)),
        );
    }
    wrapper.into_any_element()
}

fn css_color(value: &str) -> Option<Hsla> {
    let value = value.trim().to_ascii_lowercase();
    let named = match value.as_str() {
        "black" => Some(0x0000_0000),
        "white" => Some(0x00ff_ffff),
        "red" => Some(0x00ff_0000),
        "green" => Some(0x0000_8000),
        "blue" => Some(0x0000_00ff),
        "yellow" => Some(0x00ff_ff00),
        "orange" => Some(0x00ff_a500),
        "purple" => Some(0x0080_0080),
        "gray" | "grey" => Some(0x0080_8080),
        "silver" => Some(0x00c0_c0c0),
        "maroon" => Some(0x0080_0000),
        "navy" => Some(0x0000_0080),
        "teal" => Some(0x0000_8080),
        "olive" => Some(0x0080_8000),
        "lime" => Some(0x0000_ff00),
        "aqua" | "cyan" => Some(0x0000_ffff),
        "fuchsia" | "magenta" => Some(0x00ff_00ff),
        _ => None,
    };
    if let Some(rgb) = named {
        return Some(gpui::rgb(rgb).into());
    }
    if let Some(hex) = value.strip_prefix('#') {
        let expanded = match hex.len() {
            3 => hex.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 => hex.to_owned(),
            _ => return None,
        };
        let rgb = u32::from_str_radix(&expanded, 16).ok()?;
        return Some(gpui::rgb(rgb).into());
    }
    if let Some(inner) = value
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() >= 3 {
            let red = parts.first()?.parse::<u8>().ok()?;
            let green = parts.get(1)?.parse::<u8>().ok()?;
            let blue = parts.get(2)?.parse::<u8>().ok()?;
            let rgb = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
            return Some(gpui::rgb(rgb).into());
        }
    }
    None
}

fn render_footnotes(notes: &[Footnote], ctx: &RenderCtx<'_>) -> AnyElement {
    let &RenderCtx {
        theme, body_size, ..
    } = ctx;
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .mt(px(body_size * 2.0))
        .pt(px(body_size))
        .border_t_1()
        .border_color(theme.border)
        .text_size(px(body_size * 0.875))
        .children(notes.iter().map(|note| {
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(28.0))
                        .flex_none()
                        .text_color(theme.muted)
                        .child(SharedString::from(format!("{}.", note.number))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(render_blocks(&note.blocks, &ctx.nested())),
                )
        }))
        .into_any_element()
}

fn render_embed(embed: &Embed, ctx: &RenderCtx<'_>) -> AnyElement {
    let &RenderCtx {
        theme,
        body_size,
        resolver,
        depth,
        ..
    } = ctx;
    let target = embed.target.split('#').next().unwrap_or(&embed.target);
    if has_extension(target, "base")
        && let Some(resolver) = resolver
        && let Some(element) = resolver.render_base_embed(target, theme)
    {
        return div()
            .w_full()
            .my(px(6.0))
            .h(px(BASE_EMBED_HEIGHT))
            .rounded(px(RADIUS_M))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(element)
            .into_any_element();
    }
    if has_extension(target, "canvas")
        && let Some(resolver) = resolver
        && let Some(path) = resolver.resolve(target)
    {
        match resolver.canvas(&path) {
            CanvasEmbed::Loading => return loading_embed(embed, ctx),
            CanvasEmbed::Empty => {}
            CanvasEmbed::Ready(minimap) => {
                let handler = Rc::clone(ctx.on_link);
                let open = embed.target.clone();
                return div()
                    .id(ctx.ids.id("canvas-embed"))
                    .w_full()
                    .my(px(6.0))
                    .rounded(px(RADIUS_M))
                    .cursor_pointer()
                    .on_click(move |_event, _window, cx| handler(open.clone(), cx))
                    .child(crate::canvas_view::minimap_element(&minimap, *theme))
                    .into_any_element();
            }
        }
    }
    if media::kind_for(&embed.target) == MediaKind::Pdf
        && let Some(resolver) = resolver
        && let Some(element) = resolver.render_pdf_embed(&embed.target, theme)
    {
        return element;
    }
    if embed.image {
        if media::is_remote(target) {
            return media_card("Image on the web", embed, ctx);
        }
        if let Some(resolver) = resolver {
            if let Some(path) = resolver
                .resolve(target)
                .and_then(|path| resolver.absolute(&path))
            {
                return image_element(path, embed, body_size * 26.0);
            }
        } else {
            return image_element(PathBuf::from(target), embed, body_size * 26.0);
        }
    } else {
        match media::kind_for(target) {
            MediaKind::Audio => {
                if let Some(resolver) = ctx.resolver {
                    if let Some(player) = resolver.render_audio_embed(target, ctx.theme) {
                        return player;
                    }
                }
                return media_card("Audio", embed, ctx);
            }
            MediaKind::Video => return media_card("Video", embed, ctx),
            MediaKind::Pdf => return media_card("PDF", embed, ctx),
            MediaKind::Image | MediaKind::Other => {}
        }
    }
    if !embed.image
        && !has_extension(target, "canvas")
        && !has_extension(target, "base")
        && let Some(resolver) = resolver
        && depth < MAX_EMBED_DEPTH
        && let Some(path) = resolver.resolve(target)
        && ctx.embeds.enter(&format!(
            "{path}#{}",
            embed
                .target
                .split_once('#')
                .map_or("", |(_, subpath)| subpath)
        ))
    {
        let Some(parsed) = resolver.note(
            &path,
            ReadingOptions {
                properties: PropertyDisplay::Hidden,
                ..ctx.options
            },
        ) else {
            ctx.embeds.leave();
            return loading_embed(embed, ctx);
        };
        let section = match embed.target.split_once('#') {
            Some((_, subpath)) => embed_section(&parsed.blocks, subpath.trim())
                .map(Some)
                .ok_or(()),
            None => Ok(None),
        };
        let content = match section {
            Ok(section) => render_blocks(
                section.as_deref().unwrap_or(&parsed.blocks),
                &RenderCtx {
                    folds: &parsed.folded_callouts,
                    embedded: Some(&path),
                    ..ctx.deeper()
                },
            ),
            Err(()) => div()
                .text_color(theme.muted)
                .child(SharedString::from(format!(
                    "Section not found: {}",
                    embed.target
                )))
                .into_any_element(),
        };
        ctx.embeds.leave();
        let element = div()
            .id(ctx.ids.id("embed"))
            .w_full()
            .my(px(6.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded_r(px(RADIUS_M))
            .border_l(px(3.0))
            .border_color(theme.accent)
            .bg(theme.panel)
            .child(content);
        return attach_link_hover(element, &embed.target, ctx.on_hover).into_any_element();
    }

    let text = if embed.image {
        format!("![[{}]]", embed.target)
    } else {
        embed
            .label
            .clone()
            .unwrap_or_else(|| format!("![[{}]]", embed.target))
    };
    let element = div()
        .id(ctx.ids.id("embed"))
        .my(px(4.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border)
        .text_color(theme.muted)
        .text_size(px(body_size * 0.9))
        .child(SharedString::from(text));
    attach_link_hover(element, &embed.target, ctx.on_hover).into_any_element()
}

/// Stands in for an embed that is still being read.
fn loading_embed(embed: &Embed, ctx: &RenderCtx<'_>) -> AnyElement {
    div()
        .my(px(4.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(RADIUS_M))
        .bg(ctx.theme.panel_alt)
        .text_color(ctx.theme.muted)
        .text_size(px(ctx.body_size * 0.9))
        .child(SharedString::from(format!("Loading {}…", embed.target)))
        .into_any_element()
}

fn has_extension(target: &str, extension: &str) -> bool {
    target
        .rsplit_once('.')
        .is_some_and(|(_, actual)| actual.eq_ignore_ascii_case(extension))
}

fn image_element(
    source: impl Into<gpui::ImageSource>,
    embed: &Embed,
    fallback_max_height: f32,
) -> AnyElement {
    let mut image = img(source).max_w_full();
    if let Some(width) = embed.width {
        image = image.w(px(width));
    }
    image = if let Some(height) = embed.height {
        image.h(px(height))
    } else {
        image.max_h(px(fallback_max_height))
    };
    div()
        .my(px(EMBED_IMAGE_MARGIN_Y))
        .rounded(px(RADIUS_S))
        .overflow_hidden()
        .child(image)
        .into_any_element()
}

/// Stands in for an image on the web. Nothing is loaded from the network just
/// because a note is shown; a click opens the address in the browser.
fn remote_image(url: &str, label: &str, ctx: &RenderCtx<'_>) -> AnyElement {
    let handler = Rc::clone(ctx.on_link);
    let target = url.to_owned();
    let text = if label.is_empty() { url } else { label };
    div()
        .id(ctx.ids.id("remote-image"))
        .px(px(CHIP_PAD_X))
        .rounded(px(RADIUS_S))
        .bg(ctx.theme.panel_alt)
        .text_color(ctx.theme.primary)
        .cursor_pointer()
        .on_click(move |_event, _window, cx| handler(target.clone(), cx))
        .child(SharedString::from(text))
        .into_any_element()
}

fn media_card(kind: &str, embed: &Embed, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let name = media::file_name(&embed.target).to_owned();
    let handler = Rc::clone(ctx.on_link);
    let target = embed.target.clone();
    let mut card = div()
        .id(ctx.ids.id("media"))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .my(px(6.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(RADIUS_M))
        .bg(theme.panel_alt)
        .border_1()
        .border_color(theme.border)
        .cursor_pointer()
        .hover(|style| style.bg(theme.hover))
        .on_click(move |_event, _window, cx| handler(target.clone(), cx))
        .child(
            div()
                .text_color(theme.primary)
                .font_weight(FontWeight::SEMIBOLD)
                .child("\u{25b6}"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w(px(0.0))
                .child(SharedString::from(name))
                .child(
                    div()
                        .text_size(px(ctx.body_size * 0.8))
                        .text_color(theme.muted)
                        .child(kind.to_owned()),
                ),
        );
    if let Some(width) = embed.width {
        card = card.w(px(width));
    }
    card.into_any_element()
}

/// The part of a note that `#subpath` names, or `None` when it has none.
pub(super) fn embed_section(blocks: &[MarkdownBlock], subpath: &str) -> Option<Vec<MarkdownBlock>> {
    let section = if let Some(id) = subpath.strip_prefix('^') {
        block_section(blocks, id.trim())
    } else {
        let whole = heading_section(blocks, subpath);
        match subpath.rsplit_once('#') {
            // `Parent#Child` names the inner heading.
            Some((_, last)) if whole.is_empty() => heading_section(blocks, last.trim()),
            _ => whole,
        }
    };
    (!section.is_empty()).then_some(section)
}

fn heading_section(blocks: &[MarkdownBlock], heading: &str) -> Vec<MarkdownBlock> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut level = 7_u8;
    for block in blocks {
        if let MarkdownBlock::Heading { level: l, inlines } = block {
            let text = plain_text(inlines);
            if !inside && text.trim().eq_ignore_ascii_case(heading) {
                inside = true;
                level = *l;
                out.push(block.clone());
                continue;
            }
            if inside && *l <= level {
                break;
            }
        }
        if inside {
            out.push(block.clone());
        }
    }
    out
}

/// The block that carries `^id`: a paragraph, heading or quote, a list item
/// with its children, or the block above an `^id` line of its own.
pub(super) fn block_section(blocks: &[MarkdownBlock], id: &str) -> Vec<MarkdownBlock> {
    let names = |inlines: &[InlineSpan]| {
        inlines
            .iter()
            .any(|inline| matches!(inline, InlineSpan::BlockRef(found) if found == id))
    };
    for (position, block) in blocks.iter().enumerate() {
        match block {
            MarkdownBlock::Paragraph { inlines } if names(inlines) && inlines.len() == 1 => {
                return blocks
                    .iter()
                    .take(position)
                    .rev()
                    .find(|above| !matches!(above, MarkdownBlock::Blank))
                    .cloned()
                    .into_iter()
                    .collect();
            }
            MarkdownBlock::Paragraph { inlines }
            | MarkdownBlock::Heading { inlines, .. }
            | MarkdownBlock::Blockquote { inlines }
                if names(inlines) =>
            {
                return vec![block.clone()];
            }
            MarkdownBlock::List { items } => {
                if let Some(first) = items.iter().position(|item| names(&item.inlines)) {
                    let mut rest = items.iter().skip(first);
                    let Some(item) = rest.next() else {
                        continue;
                    };
                    let children = rest.take_while(|next| next.indent_level > item.indent_level);
                    return vec![MarkdownBlock::List {
                        items: std::iter::once(item).chain(children).cloned().collect(),
                    }];
                }
            }
            MarkdownBlock::Callout { blocks, .. }
            | MarkdownBlock::Details { blocks, .. }
            | MarkdownBlock::HtmlBlock { blocks } => {
                let found = block_section(blocks, id);
                if !found.is_empty() {
                    return found;
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

fn plain_text(inlines: &[InlineSpan]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            InlineSpan::Text(text)
            | InlineSpan::Code(text)
            | InlineSpan::Bold(text)
            | InlineSpan::Italic(text)
            | InlineSpan::Strike(text)
            | InlineSpan::Highlight { text, .. } => out.push_str(text),
            InlineSpan::Tag(tag) => out.push_str(tag),
            InlineSpan::WikiLink { label, .. } | InlineSpan::Link { text: label, .. } => {
                out.push_str(label);
            }
            InlineSpan::Image { alt, src, .. } => {
                if alt.is_empty() {
                    out.push_str(src);
                } else {
                    out.push_str(alt);
                }
            }
            InlineSpan::Html { children, .. } => {
                out.push_str(&plain_text(children));
            }
            InlineSpan::LineBreak => out.push(' '),
            _ => {}
        }
    }
    out
}

fn render_heading(
    level: u8,
    inlines: &[InlineSpan],
    scale: f32,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    let (size, weight, line_height) = heading_style_scaled(level, scale);
    let color = theme.heading;
    let inline_ctx = RenderCtx {
        body_size: size,
        ..*ctx
    };
    let mut heading = div()
        .flex()
        .flex_wrap()
        .items_center()
        .text_size(px(size))
        .line_height(px(size * line_height))
        .font_weight(weight)
        .text_color(color)
        .children(render_inlines(inlines, Some(color), &inline_ctx));
    heading = if level <= 2 {
        heading
            .w_full()
            .pt(px(12.0))
            .pb(px(6.0))
            .mb(px(2.0))
            .border_b_1()
            .border_color(theme.border)
    } else {
        heading.pt(px(8.0)).pb(px(2.0))
    };
    heading.into_any_element()
}

fn render_code_block(lines: &[String], language: Option<&str>, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let scale = ctx.body_size / FONT_TEXT;
    if crate::rich::mermaid::is_mermaid(language) {
        return crate::rich::mermaid::block(&lines.join("\n"), theme, scale);
    }
    let code: std::rc::Rc<str> = lines.join("\n").into();
    let mut block = div()
        .w_full()
        .flex()
        .flex_col()
        .my(px(4.0))
        .bg(theme.surface_lowest)
        .border_1()
        .border_color(theme.border)
        .rounded(px(RADIUS_M))
        .px(px(14.0))
        .py(px(12.0))
        .gap(px(2.0))
        .font_family(crate::fonts::mono())
        .text_size(px(FONT_UI_SMALL * scale))
        .text_color(theme.code);
    let mut header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .pb(px(4.0));
    if let Some(language) = language {
        header = header.child(
            div()
                .text_size(px(11.0 * scale))
                .text_color(theme.muted)
                .child(language.to_owned()),
        );
    } else {
        header = header.child(div());
    }
    let copy_code = std::rc::Rc::clone(&code);
    let copy = div()
        .id(ctx.ids.id("code-copy"))
        .flex()
        .items_center()
        .rounded(px(RADIUS_S))
        .p(px(3.0))
        .cursor_pointer()
        .text_color(theme.muted)
        .hover(|style| style.bg(theme.hover))
        .on_click(move |_event, _window, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_code.to_string()));
        })
        .child(icon(IconName::Copy, 13.0, theme.muted));
    block = block.child(header.child(copy));
    let (syntax, _) = crate::code_highlight::lines(&code, language);
    for (line, spans) in lines.iter().zip(syntax.iter()) {
        let highlights = line_highlights(line, spans, theme);
        let line_element = if line.is_empty() {
            div().h(px(FONT_UI_SMALL * scale * 1.4)).into_any_element()
        } else {
            div()
                .child(
                    StyledText::new(SharedString::from(line.as_str())).with_highlights(highlights),
                )
                .into_any_element()
        };
        block = block.child(line_element);
    }
    block.into_any_element()
}

/// Styled highlight ranges for one line, from its own spans.
fn line_highlights(
    line: &str,
    spans: &[crate::editor_preview::SyntaxSpan],
    theme: &Theme,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    spans
        .iter()
        .filter(|span| {
            !span.range.is_empty()
                && line.is_char_boundary(span.range.start)
                && line.is_char_boundary(span.range.end)
        })
        .map(|span| {
            (
                span.range.clone(),
                HighlightStyle {
                    color: Some(syntax_color(span.kind, theme)),
                    font_weight: None,
                    font_style: None,
                    ..Default::default()
                },
            )
        })
        .collect()
}

fn render_math_block(tex: &str, theme: &Theme, body_size: f32) -> AnyElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .my(px(6.0))
        .child(math_element(
            crate::rich::math::typeset_block(tex),
            tex,
            body_size,
            theme.foreground,
        ))
        .into_any_element()
}

fn math_element(
    result: Result<std::sync::Arc<painit_rich::math::Formula>, painit_rich::math::MathError>,
    tex: &str,
    size: f32,
    color: Hsla,
) -> AnyElement {
    result.map_or_else(
        |_| {
            div()
                .font_family(crate::fonts::mono())
                .text_size(px(size * 0.8))
                .text_color(crate::rich::math::error_color())
                .child(SharedString::from(tex))
                .into_any_element()
        },
        |formula| {
            crate::rich::math::FormulaElement::new(formula, px(size), color).into_any_element()
        },
    )
}

pub(crate) fn syntax_color(kind: &str, theme: &Theme) -> Hsla {
    match kind {
        "comment" | "prolog" | "doctype" | "cdata" | "operator" | "punctuation" | "namespace" => {
            theme.muted
        }
        "keyword" | "boolean" | "important" | "atrule" => theme.accent,
        "string" | "char" | "attr-value" | "inserted" => theme.success,
        "number" | "constant" | "symbol" | "tag" | "selector" | "deleted" => theme.warning,
        "function" | "class-name" | "builtin" | "regex" | "url" => theme.info,
        "property" | "attr-name" | "key" | "variable" => theme.link,
        _ => theme.code,
    }
}

fn render_list_item(item: &ListItem, ctx: &RenderCtx<'_>) -> AnyElement {
    let theme = ctx.theme;
    let bullet = match item.marker {
        ListMarker::Unordered => "\u{2022}".to_owned(),
        ListMarker::Ordered(number) => format!("{number}."),
    };
    let clamped_indent = u16::try_from(item.indent_level)
        .unwrap_or(MAX_VISUAL_INDENT_LEVEL)
        .min(MAX_VISUAL_INDENT_LEVEL);
    let indent_px = f32::from(clamped_indent) * INDENT_STEP_PX;

    let marker = match item.task {
        Some(state) => {
            let handler = Rc::clone(ctx.on_link);
            let target = ctx.embedded.map_or_else(
                || format!("{TASK_TOGGLE_PREFIX}{}", item.line),
                |path| format!("{TASK_TOGGLE_PREFIX}{}:{path}", item.line),
            );
            let checkbox = div()
                .id(ctx.ids.id("task"))
                .w(px(16.0))
                .h(px(16.0))
                .mt(px(3.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(RADIUS_S))
                .border_1()
                .cursor_pointer()
                .on_click(move |_event, _window, cx| handler(target.clone(), cx));
            match state {
                TaskState::Checked => checkbox
                    .bg(theme.accent)
                    .border_color(theme.accent)
                    .text_color(theme.background)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .hover(|style| {
                        style
                            .bg(theme.accent_hover)
                            .border_color(theme.accent_hover)
                    })
                    .child("\u{2713}")
                    .into_any_element(),
                TaskState::Unchecked => checkbox
                    .bg(theme.panel_alt)
                    .border_color(theme.primary)
                    .hover(|style| style.bg(theme.hover).border_color(theme.accent))
                    .into_any_element(),
                TaskState::Custom(mark) => checkbox
                    .bg(theme.panel_alt)
                    .border_color(theme.primary)
                    .text_color(theme.primary)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|style| style.bg(theme.hover).border_color(theme.accent))
                    .child(SharedString::from(mark.to_string()))
                    .into_any_element(),
            }
        }
        None => div()
            .id(ctx.ids.id("task"))
            .w(px(18.0))
            .flex_none()
            .text_color(theme.primary)
            .child(bullet)
            .into_any_element(),
    };

    div()
        .flex()
        .flex_row()
        .gap(px(8.0))
        .pl(px(8.0 + indent_px))
        .py(px(1.0))
        .text_color(theme.foreground)
        .child(marker)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_wrap()
                .items_center()
                .children(render_inlines(&item.inlines, None, ctx)),
        )
        .into_any_element()
}

fn render_paragraph(
    inlines: &[InlineSpan],
    color: Option<Hsla>,
    ctx: &RenderCtx<'_>,
) -> AnyElement {
    let theme = ctx.theme;
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .text_color(color.unwrap_or(theme.foreground))
        .children(render_inlines(inlines, color, ctx))
        .into_any_element()
}

/// Metrics of the inline widgets `render_inlines_wrapped` draws. Live
/// Preview's table geometry reads them too, so a cell is measured the way it
/// is drawn.
pub(crate) const CODE_PAD_X: f32 = 5.0;
pub(crate) const CODE_PAD_Y: f32 = 1.0;
pub(crate) const TAG_PAD_X: f32 = 6.0;
pub(crate) const TAG_PAD_Y: f32 = 1.0;
/// The tag chip's `border_1()` on every side.
pub(crate) const TAG_BORDER: f32 = 1.0;
pub(crate) const TAG_TEXT_SCALE: f32 = 0.85;
pub(crate) const HIGHLIGHT_PAD_X: f32 = 2.0;
/// Horizontal padding around a placeholder chip: an unresolved embed, a
/// remote image, an image fallback or a block reference.
pub(crate) const CHIP_PAD_X: f32 = 4.0;
pub(crate) const FOOTNOTE_TEXT_SCALE: f32 = 0.75;
pub(crate) const BLOCK_REF_TEXT_SCALE: f32 = 0.8;
/// Largest height an inline or table-cell image may take, in font sizes.
pub(crate) const INLINE_IMAGE_MAX_HEIGHT: f32 = 8.0;
/// Vertical margin around an image embed and around an inline image.
pub(crate) const EMBED_IMAGE_MARGIN_Y: f32 = 6.0;
pub(crate) const INLINE_IMAGE_MARGIN_Y: f32 = 2.0;

/// Whether every span is plain styled text that one `StyledText` can draw.
pub(crate) fn text_only_spans(inlines: &[InlineSpan]) -> bool {
    !inlines.is_empty()
        && inlines.iter().all(|span| {
            matches!(
                span,
                InlineSpan::Text(_)
                    | InlineSpan::Bold(_)
                    | InlineSpan::Italic(_)
                    | InlineSpan::Strike(_)
            )
        })
}

/// Draws a run of text-only spans as one shaped text element.
///
/// Word-sized flex items are needed when a paragraph mixes text with inline
/// widgets (links, code, tags), but a paragraph of plain or emphasised text
/// wraps natively inside one `StyledText` and costs a fraction of the
/// elements.
fn render_text_only(inlines: &[InlineSpan], color: Hsla) -> AnyElement {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in inlines {
        let start = text.len();
        let (content, style) = match span {
            InlineSpan::Text(content) => (content.as_str(), None),
            InlineSpan::Bold(content) => (
                content.as_str(),
                Some(HighlightStyle {
                    font_weight: Some(FontWeight::BOLD),
                    ..HighlightStyle::default()
                }),
            ),
            InlineSpan::Italic(content) => (
                content.as_str(),
                Some(HighlightStyle {
                    font_style: Some(gpui::FontStyle::Italic),
                    font_weight: Some(FontWeight::NORMAL),
                    ..HighlightStyle::default()
                }),
            ),
            InlineSpan::Strike(content) => (
                content.as_str(),
                Some(HighlightStyle {
                    strikethrough: Some(gpui::StrikethroughStyle {
                        thickness: px(1.0),
                        ..Default::default()
                    }),
                    ..HighlightStyle::default()
                }),
            ),
            _ => continue,
        };
        text.push_str(content);
        if let Some(style) = style {
            highlights.push((start..text.len(), style));
        }
    }
    let styled = StyledText::new(SharedString::from(text)).with_highlights(highlights);
    div()
        .w_full()
        .text_color(color)
        .child(styled)
        .into_any_element()
}

/// Renders inline spans, using one shaped text element when nothing in them
/// needs a widget of its own.
fn render_inlines(
    inlines: &[InlineSpan],
    base_color: Option<Hsla>,
    ctx: &RenderCtx<'_>,
) -> Vec<AnyElement> {
    let color = base_color.unwrap_or(ctx.theme.foreground);
    if text_only_spans(inlines) {
        return vec![render_text_only(inlines, color)];
    }
    render_inlines_wrapped(inlines, base_color, ctx)
}

#[allow(
    clippy::too_many_lines,
    reason = "Inline rendering is one exhaustive match over InlineSpan so no variant silently drops"
)]
fn render_inlines_wrapped(
    inlines: &[InlineSpan],
    base_color: Option<Hsla>,
    ctx: &RenderCtx<'_>,
) -> Vec<AnyElement> {
    let &RenderCtx {
        theme,
        body_size,
        on_link,
        on_hover,
        resolver,
        ids,
        ..
    } = ctx;
    let mut tokens = Vec::new();
    let color = base_color.unwrap_or(theme.foreground);

    for span in inlines {
        match span {
            InlineSpan::Text(text) => push_plain(&mut tokens, text, color),
            InlineSpan::Code(code) => tokens.push(InlineToken::atomic(
                div()
                    .font_family(crate::fonts::mono())
                    .text_color(theme.code)
                    .bg(theme.panel_alt)
                    .px(px(CODE_PAD_X))
                    .py(px(CODE_PAD_Y))
                    .rounded(px(RADIUS_S))
                    .child(code.clone())
                    .into_any_element(),
            )),
            InlineSpan::Math { tex, display } => {
                let result = if *display {
                    crate::rich::math::typeset_block(tex)
                } else {
                    crate::rich::math::typeset_inline(tex)
                };
                tokens.push(InlineToken::atomic(math_element(
                    result, tex, body_size, color,
                )));
            }
            InlineSpan::Bold(bold) => {
                push_emphasis(&mut tokens, bold, color, Emphasis::Bold);
            }
            InlineSpan::Italic(italic) => {
                push_emphasis(&mut tokens, italic, color, Emphasis::Italic);
            }
            InlineSpan::Strike(strike) => {
                push_words(&mut tokens, strike, |word| {
                    div()
                        .text_color(color)
                        .line_through()
                        .child(SharedString::from(word))
                        .into_any_element()
                });
            }
            InlineSpan::Highlight {
                text,
                color: highlight,
            } => {
                let bg = highlight.map_or(theme.warning.opacity(0.35), |color| match color {
                    HighlightColor::Red => theme.danger.opacity(0.35),
                    HighlightColor::Orange => theme.warning.opacity(0.35),
                    HighlightColor::Yellow => theme.warning.opacity(0.25),
                    HighlightColor::Green => theme.success.opacity(0.30),
                    HighlightColor::Blue => theme.info.opacity(0.30),
                    HighlightColor::Purple => theme.accent.opacity(0.30),
                });
                push_words(&mut tokens, text, |word| {
                    div()
                        .bg(bg)
                        .rounded(px(RADIUS_S))
                        .px(px(HIGHLIGHT_PAD_X))
                        .text_color(color)
                        .child(SharedString::from(word))
                        .into_any_element()
                });
            }
            InlineSpan::Tag(tag) => tokens.push(InlineToken::atomic(
                div()
                    .px(px(TAG_PAD_X))
                    .py(px(TAG_PAD_Y))
                    .rounded(px(RADIUS_M))
                    .bg(theme.secondary_container)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(body_size * TAG_TEXT_SCALE))
                    .text_color(theme.primary)
                    .child(SharedString::from(tag.as_str()))
                    .into_any_element(),
            )),
            InlineSpan::WikiLink { target, label } => {
                let handler = Rc::clone(on_link);
                let click_target = target.clone();
                let hover_target = target.clone();
                let resolved = resolver.is_none_or(|res| res.resolve(target).is_some());
                let (base_color, hover_color) = if resolved {
                    (theme.primary, theme.accent)
                } else {
                    (theme.outline, theme.primary)
                };
                push_words(&mut tokens, label, |word| {
                    let handler = Rc::clone(&handler);
                    let click_target = click_target.clone();
                    let element = div()
                        .id(ids.id("wikilink"))
                        .text_color(base_color)
                        .underline()
                        .cursor_pointer()
                        .hover(move |style| style.text_color(hover_color))
                        .child(SharedString::from(word))
                        .on_click(move |_event, _window, cx| handler(click_target.clone(), cx));
                    attach_link_hover(element, &hover_target, on_hover).into_any_element()
                });
            }
            InlineSpan::Link { text, url } => {
                let handler = Rc::clone(on_link);
                let click_target = url.clone();
                let hover_target = url.clone();
                let hover_color = theme.accent;
                push_words(&mut tokens, text, |word| {
                    let handler = Rc::clone(&handler);
                    let click_target = click_target.clone();
                    let element = div()
                        .id(ids.id("link"))
                        .text_color(theme.primary)
                        .underline()
                        .cursor_pointer()
                        .hover(move |style| style.text_color(hover_color))
                        .child(SharedString::from(word))
                        .on_click(move |_event, _window, cx| handler(click_target.clone(), cx));
                    attach_link_hover(element, &hover_target, on_hover).into_any_element()
                });
            }
            InlineSpan::Embed(embed) => {
                if embed.image {
                    let target = embed.target.split('#').next().unwrap_or(&embed.target);
                    if media::is_remote(target) {
                        let label = embed.label.as_deref().unwrap_or_default();
                        tokens.push(InlineToken::atomic(remote_image(target, label, ctx)));
                        continue;
                    }
                    if let Some(resolver) = resolver
                        && let Some(path) = resolver
                            .resolve(target)
                            .and_then(|path| resolver.absolute(&path))
                    {
                        tokens.push(InlineToken::atomic(image_element(
                            path,
                            embed,
                            body_size * INLINE_IMAGE_MAX_HEIGHT,
                        )));
                        continue;
                    }
                }
                let text = embed
                    .label
                    .clone()
                    .unwrap_or_else(|| format!("![[{}]]", embed.target));
                let element = div()
                    .id(ids.id("embed"))
                    .px(px(CHIP_PAD_X))
                    .rounded(px(RADIUS_S))
                    .bg(theme.panel_alt)
                    .text_color(theme.muted)
                    .child(SharedString::from(text));
                tokens.push(InlineToken::atomic(
                    attach_link_hover(element, &embed.target, on_hover).into_any_element(),
                ));
            }
            InlineSpan::Html { style, children } => {
                let child_size = if style.sup || style.sub || style.small {
                    body_size * 0.75
                } else {
                    body_size
                };
                let child_ctx = RenderCtx {
                    body_size: child_size,
                    ..*ctx
                };
                let child_color = style.color.as_deref().and_then(css_color).unwrap_or(color);
                let rendered = render_inlines_wrapped(children, Some(child_color), &child_ctx);
                let mut element = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .children(rendered);
                if style.bold {
                    element = element.font_weight(FontWeight::BOLD);
                }
                if style.italic {
                    element = element.italic();
                }
                if style.underline {
                    element = element.underline();
                }
                if style.strike {
                    element = element.line_through();
                }
                if let Some(background) = style.background.as_deref().and_then(css_color) {
                    element = element.bg(background).rounded(px(RADIUS_S)).px(px(2.0));
                }
                if style.sup || style.sub {
                    let offset = if style.sup {
                        -(body_size * 0.35)
                    } else {
                        body_size * 0.25
                    };
                    element = element.relative().top(px(offset));
                }
                tokens.push(InlineToken::atomic(element.into_any_element()));
            }
            InlineSpan::Image { src, alt, title } => {
                let _ = title;
                let target = src.split('#').next().unwrap_or(src);
                if media::is_remote(target) {
                    tokens.push(InlineToken::atomic(remote_image(target, alt, ctx)));
                    continue;
                }
                let resolved: Option<gpui::ImageSource> = if let Some(resolver) = resolver {
                    resolver
                        .resolve(target)
                        .and_then(|path| resolver.absolute(&path))
                        .map(gpui::ImageSource::from)
                } else {
                    Some(gpui::ImageSource::from(PathBuf::from(target)))
                };
                if let Some(source) = resolved {
                    tokens.push(InlineToken::atomic(
                        div()
                            .my(px(INLINE_IMAGE_MARGIN_Y))
                            .rounded(px(RADIUS_S))
                            .overflow_hidden()
                            .child(img(source).max_h(px(body_size * INLINE_IMAGE_MAX_HEIGHT)))
                            .into_any_element(),
                    ));
                } else {
                    tokens.push(InlineToken::atomic(
                        div()
                            .px(px(CHIP_PAD_X))
                            .rounded(px(RADIUS_S))
                            .bg(theme.panel_alt)
                            .text_color(theme.muted)
                            .child(SharedString::from(if alt.is_empty() {
                                src.clone()
                            } else {
                                alt.clone()
                            }))
                            .into_any_element(),
                    ));
                }
            }
            InlineSpan::LineBreak => tokens.push(InlineToken::separate(
                div().w_full().h(px(0.0)).into_any_element(),
            )),
            InlineSpan::Callout {
                type_name,
                metadata,
                text,
            } => {
                let resolved = ctx.callouts.resolve_for(
                    type_name,
                    metadata,
                    crate::theme::is_dark_theme(theme),
                );
                let callout_type = canonical_callout_type(type_name);
                let (accent, background, _) = callout_palette(&resolved, callout_type, theme);
                let label = if text.is_empty() {
                    resolved.display_name.clone()
                } else {
                    text.clone()
                };
                tokens.push(InlineToken::atomic(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(3.0))
                        .px(px(TAG_PAD_X))
                        .py(px(TAG_PAD_Y))
                        .rounded(px(RADIUS_M))
                        .bg(background)
                        .border_1()
                        .border_color(accent.opacity(0.45))
                        .text_size(px(body_size * TAG_TEXT_SCALE))
                        .text_color(accent)
                        .child(callout_icon_element(
                            &resolved.icon,
                            body_size * 0.8,
                            accent,
                        ))
                        .child(SharedString::from(label))
                        .into_any_element(),
                ));
            }
            InlineSpan::FootnoteRef { number, .. } => tokens.push(InlineToken::atomic(
                div()
                    .id(ids.id("footnote"))
                    .text_size(px(body_size * FOOTNOTE_TEXT_SCALE))
                    .text_color(theme.primary)
                    .child(SharedString::from(format!("[{number}]")))
                    .into_any_element(),
            )),
            InlineSpan::BlockRef(id) => tokens.push(InlineToken::atomic(
                div()
                    .px(px(CHIP_PAD_X))
                    .rounded(px(RADIUS_S))
                    .bg(theme.panel_alt)
                    .text_color(theme.muted)
                    .text_size(px(body_size * BLOCK_REF_TEXT_SCALE))
                    .child(SharedString::from(format!("^{id}")))
                    .into_any_element(),
            )),
        }
    }

    group_inline_clusters(tokens)
        .into_iter()
        .filter_map(|mut cluster| match cluster.len() {
            0 => None,
            1 => cluster.pop(),
            _ => Some(
                div()
                    .flex()
                    .flex_nowrap()
                    .items_center()
                    .children(cluster)
                    .into_any_element(),
            ),
        })
        .collect()
}

/// Attaches a link hover callback to a stateful element, when one is set.
fn attach_link_hover(
    element: gpui::Stateful<gpui::Div>,
    target: &str,
    on_hover: Option<&LinkHoverHandler>,
) -> gpui::Stateful<gpui::Div> {
    let Some(handler) = on_hover else {
        return element;
    };
    let handler = Rc::clone(handler);
    let target = target.to_owned();
    element.on_hover(move |hovered, window, cx| {
        handler(target.clone(), *hovered, window, cx);
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SpaceEdge {
    None,
    Space,
}

impl SpaceEdge {
    fn from_leading(text: &str) -> Self {
        if text.starts_with(char::is_whitespace) {
            Self::Space
        } else {
            Self::None
        }
    }

    fn from_trailing(text: &str) -> Self {
        if text.ends_with(char::is_whitespace) {
            Self::Space
        } else {
            Self::None
        }
    }
}

pub(super) struct InlineToken<T> {
    pub(super) item: T,
    pub(super) start: SpaceEdge,
    pub(super) end: SpaceEdge,
}

impl<T> InlineToken<T> {
    const fn atomic(item: T) -> Self {
        Self {
            item,
            start: SpaceEdge::None,
            end: SpaceEdge::None,
        }
    }

    /// Never shares a cluster, so a line break can span the whole line.
    pub(super) const fn separate(item: T) -> Self {
        Self {
            item,
            start: SpaceEdge::Space,
            end: SpaceEdge::Space,
        }
    }

    fn around(item: T, text: &str) -> Self {
        Self {
            item,
            start: SpaceEdge::from_leading(text),
            end: SpaceEdge::from_trailing(text),
        }
    }
}

pub(super) fn group_inline_clusters<T>(tokens: Vec<InlineToken<T>>) -> Vec<Vec<T>> {
    let mut clusters: Vec<Vec<T>> = Vec::new();
    let mut prev_end = SpaceEdge::Space;
    for token in tokens {
        if prev_end == SpaceEdge::None
            && token.start == SpaceEdge::None
            && let Some(last) = clusters.last_mut()
        {
            last.push(token.item);
        } else {
            clusters.push(vec![token.item]);
        }
        prev_end = token.end;
    }
    clusters
}

/// Pushes `text` as word-sized inline tokens, so a flex-wrap container can
/// break a styled span between words instead of overflowing its column.
pub(super) fn push_words<T>(
    tokens: &mut Vec<InlineToken<T>>,
    text: &str,
    mut make: impl FnMut(&str) -> T,
) {
    for word in text.split_inclusive(char::is_whitespace) {
        if !word.is_empty() {
            tokens.push(InlineToken::around(make(word), word));
        }
    }
}

fn push_plain(tokens: &mut Vec<InlineToken<AnyElement>>, text: &str, color: Hsla) {
    push_words(tokens, text, |word| {
        div()
            .text_color(color)
            .child(SharedString::from(word))
            .into_any_element()
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emphasis {
    Bold,
    Italic,
}

fn push_emphasis(
    tokens: &mut Vec<InlineToken<AnyElement>>,
    text: &str,
    color: Hsla,
    emphasis: Emphasis,
) {
    push_words(tokens, text, |word| {
        let mut element = div().text_color(color).child(SharedString::from(word));
        element = match emphasis {
            Emphasis::Bold => element.font_weight(FontWeight::BOLD),
            Emphasis::Italic => element.italic().font_weight(FontWeight::NORMAL),
        };
        element.into_any_element()
    });
}

#[cfg(test)]
mod tests {
    use super::{line_highlights, syntax_color};
    use crate::theme::Theme;

    #[test]
    fn code_block_highlights_use_line_local_ranges() {
        let theme = Theme::default();
        let code = "let x = 1;\nlet y = 2;";
        let lines: Vec<&str> = code.split('\n').collect();
        let (syntax, _) = crate::code_highlight::lines(code, Some("rust"));
        for (line, spans) in lines.iter().zip(syntax.iter()) {
            let highlights = line_highlights(line, spans, &theme);
            assert!(
                highlights.iter().any(|(range, style)| {
                    range == &(0..3) && style.color == Some(syntax_color("keyword", &theme))
                }),
                "the `let` keyword is highlighted on {line:?}"
            );
        }
    }

    #[test]
    fn code_block_highlights_skip_split_character_boundaries() {
        let theme = Theme::default();
        let spans = [crate::editor_preview::SyntaxSpan {
            range: 1..2,
            kind: "keyword",
        }];
        let line = "é";
        assert_eq!(line_highlights(line, &spans, &theme), Vec::new());
    }
}
