//! PDF cream: the full viewer tab and the inline `![[x.pdf#page=N]]` embed.
//!
//! Both views wrap [`painit_rich::pdf::Document`]. Parsing and rasterizing run
//! on GPUI's background executor, so a large or damaged file never blocks the
//! UI thread; a page is rendered once per page/zoom pair and then scaled by
//! GPUI. Failures become an inline error card, never a crash.
//!
//! The viewer follows the default PDF appearance: pages are drawn on white in
//! the light theme and recoloured for the dark theme with
//! [`painit_rich::pdf::Theming`], which keeps hue and saturation and turns
//! lightness over. The outline lists the document's bookmarks.

#![allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    clippy::large_types_passed_by_value,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    reason = "GPUI coordinates are f32 pixels while PDF pages are points and the bitmap is u8 \
              RGBA; every cast is bounded by MAX_BITMAP_SIDE and the validated zoom range. The \
              theme is a small Copy palette passed by value like every other painit view"
)]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable,
    HitboxBehavior, ImageSource, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, RenderImage, ScrollHandle,
    SharedString, Styled, Window, canvas, div, img, point, prelude::*, px,
};
use painit_core::pdf_annotations::{
    MAX_ANNOTATIONS_BYTES, PdfAnnotations, PdfSelection, annotations_path,
};
use painit_rich::pdf::{
    Bitmap, Document, OutlineItem, PageSize, Selection, TextItem, TextPos, Theming, copy_text,
    hit as pdf_hit, link_selection, page_ranges, parse_subpath, quote, resolve_selection,
    selected_text, word_at,
};

use crate::preview::{InlineSpan, MarkdownBlock, ParsedMarkdown};
use crate::text_area::{InputMode, TextArea, TextAreaColors};
use crate::theme::{FONT_UI_SMALL, FONT_UI_SMALLER, RADIUS_M, RADIUS_S, Theme};
use crate::vault_files::VaultFiles;

use super::pdf_render::{RENDER_DEADLINE, RenderQueue, render_thumbnail_pages};

mod embed;

#[cfg(test)]
mod tests;

#[cfg(test)]
use embed::{
    CachedEmbed, EMBED_CHECK_INTERVAL, EMBED_RENDER_TIMEOUT, EmbedSource, LoadedEmbed,
    MAX_EMBED_BYTES, MAX_EMBED_CACHE, begin_check, begin_embed, cached_bytes, embed_cache,
    evict_embed, finish_check, finish_embed, image_bytes, load_embed, resolve_in_vault,
    timeout_embed,
};
use embed::{EMBED_MAX_HEIGHT, EMBED_VIEW_DEVICE_SCALE, release_image, render_embed};
pub use embed::{embed_element, embed_in_vault, embed_key};

/// Smallest logical zoom for the viewer, as a share of one pixel per point.
const MIN_ZOOM: f32 = 0.25;
/// Largest logical zoom for the viewer.
const MAX_ZOOM: f32 = 5.0;
/// One click of the zoom buttons.
const ZOOM_STEP: f32 = 1.25;
/// Width of the outline sidebar in the viewer.
const OUTLINE_WIDTH: f32 = 210.0;
/// Width of the page-thumbnail sidebar in the viewer.
const PAGES_WIDTH: f32 = 140.0;
/// Width of the annotation sidebar in the viewer.
const ANNOTATIONS_WIDTH: f32 = 240.0;
/// Height of the annotation note editor in the sidebar.
const NOTE_EDITOR_HEIGHT: f32 = 64.0;
/// Width a page thumbnail is scaled to in the sidebar.
const THUMBNAIL_WIDTH: f32 = 98.0;
/// Thumbnails rendered ahead on each side of the visible ones.
const THUMBNAILS_AROUND: usize = 12;
/// The most thumbnails one sidebar can be expected to show.
const THUMBNAILS_SHOWN: usize = 60;
/// Width of the selection menu in logical pixels.
const SELECTION_MENU_WIDTH: f32 = 176.0;
/// Height of one row of the selection menu.
const SELECTION_MENU_ROW_HEIGHT: f32 = 32.0;
/// Height of the selection menu's six rows.
const SELECTION_MENU_HEIGHT: f32 = SELECTION_MENU_ROW_HEIGHT * 6.0;
/// Above this lightness the page keeps its white ground and is not recoloured.
const DARK_THEME_THRESHOLD: f32 = 0.5;
/// Shown when a render outlives [`RENDER_DEADLINE`]; the slot stays busy
/// until the rasterizer really returns.
const RENDER_TIMEOUT: &str = "This page took too long to render";
/// Shown when the rasterizer gives up on a page.
const RENDER_FAILED: &str = "This page could not be rendered";

/// How many pages a viewer row shows, matching pdf.js's spread modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SpreadMode {
    /// One page per row.
    #[default]
    Single,
    /// Two pages per row with odd pages on the left.
    Odd,
    /// Page 1 alone, then two pages per row with even pages on the left.
    Even,
}

impl SpreadMode {
    /// The pages of each row, in order.
    fn rows(self, count: usize) -> Vec<Vec<usize>> {
        let even_offset = self == Self::Even && count > 0;
        let mut rows = if even_offset {
            vec![vec![0]]
        } else {
            Vec::new()
        };
        let mut index = usize::from(even_offset);
        let per_row = if self == Self::Single { 1 } else { 2 };
        while index < count {
            rows.push((index..(index + per_row).min(count)).collect());
            index += per_row;
        }
        rows
    }

    fn short_label(self) -> &'static str {
        match self {
            Self::Single => "1 page",
            Self::Odd => "2 pages (odd)",
            Self::Even => "2 pages (even)",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Single => Self::Odd,
            Self::Odd => Self::Even,
            Self::Even => Self::Single,
        }
    }
}

/// Whether `path` is a PDF, case-insensitively.
#[must_use]
pub fn handles(path: &Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
}

/// Whether a wikilink or embed target names a PDF, ignoring any `#subpath`.
#[must_use]
pub fn is_pdf(target: &str) -> bool {
    let path = target.split('#').next().unwrap_or(target).trim();
    !path.is_empty() && handles(Path::new(path))
}

/// What one page render draws, and the state that makes its result current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RenderKey {
    page: usize,
    scale: u32,
    theming: Option<Theming>,
    generation: u64,
}

impl RenderKey {
    fn new(page: usize, scale: f32, theming: Option<Theming>, generation: u64) -> Self {
        Self {
            page,
            scale: scale.to_bits(),
            theming,
            generation,
        }
    }
}

/// Which page of a spread row a render request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RenderTarget {
    Primary,
    Partner,
}

/// One render request given to the viewer's single render slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RenderRequest {
    target: RenderTarget,
    key: RenderKey,
}

/// One background thumbnail pass and the flag that stops it between pages.
#[derive(Debug)]
struct ThumbnailPass {
    generation: u64,
    pages: HashSet<usize>,
    cancel: Arc<AtomicBool>,
}

impl ThumbnailPass {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// An annotation note open in the sidebar editor.
struct AnnotationNoteEditor {
    id: u64,
    input: Entity<TextArea>,
}

/// The full PDF viewer tab.
pub struct PdfView {
    path: PathBuf,
    theme: Theme,
    focus: FocusHandle,
    document: Option<Arc<Document>>,
    sizes: Vec<PageSize>,
    outline: Vec<OutlineItem>,
    title: Option<String>,
    page: usize,
    page_count: usize,
    zoom: f32,
    image: Option<Arc<RenderImage>>,
    rendered_key: Option<RenderKey>,
    render_queue: RenderQueue<RenderRequest>,
    render_epoch: u64,
    device_scale: f32,
    generation: u64,
    loading: bool,
    error: Option<String>,
    status: Option<String>,
    /// `Some(false)` while asking for a password, `Some(true)` after one was
    /// refused; `None` when the file is not locked.
    locked: Option<bool>,
    password: String,
    /// Focus the password prompt on the next frame.
    focus_password: bool,
    /// The find bar is on screen.
    find_open: bool,
    /// The current find query.
    find_query: String,
    /// One entry per match, by zero-based page.
    find_matches: Vec<usize>,
    /// Which match Enter and the next/previous buttons move from.
    find_index: usize,
    /// Counts find passes, so an older result is dropped.
    find_generation: u64,
    /// Whether the current query is still searching.
    find_loading: bool,
    /// The page-thumbnail sidebar is on screen.
    pages_open: bool,
    /// Rendered thumbnails by zero-based page.
    /// Only pages near the visible part of the sidebar are kept; `None` marks
    /// one that could not be rendered.
    thumbnails: HashMap<usize, Option<Arc<RenderImage>>>,
    pages_scroll: ScrollHandle,
    /// The thumbnail pass occupying the slot, if any.
    thumbnail_pass: Option<ThumbnailPass>,
    /// Counts thumbnail passes, so an older result is dropped.
    thumbnail_generation: u64,
    /// How pages are paired into rows.
    spread: SpreadMode,
    /// The second page of the current spread row.
    second_image: Option<Arc<RenderImage>>,
    second_rendered_key: Option<RenderKey>,
    second_status: Option<String>,
    /// The page and range a `selection=` link marks.
    selection: Option<(usize, Selection)>,
    /// Selection highlight boxes in page points.
    highlight_rects: Vec<[f32; 4]>,
    /// Counts highlight passes, so an older result is dropped.
    highlight_generation: u64,
    /// Text items for the page currently showing.
    items: Arc<Vec<TextItem>>,
    /// The page `items` belongs to.
    items_page: Option<usize>,
    /// Counts text item loads, so an older result is dropped.
    items_generation: u64,
    /// The page image's window bounds, updated on paint for pointer mapping.
    page_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    /// The start of a pointer drag selection.
    selection_anchor: Option<TextPos>,
    /// Where the selection menu is drawn, relative to the page.
    selection_menu: Option<Point<Pixels>>,
    /// The annotations loaded from the PDF's sidecar.
    annotations: PdfAnnotations,
    /// Highlight boxes per annotation id, in page points.
    annotation_rects: HashMap<u64, Vec<[f32; 4]>>,
    /// Counts annotation rectangle passes, so an older result is dropped.
    annotation_rects_generation: u64,
    /// The annotation sidebar is on screen.
    annotations_open: bool,
    /// The annotation note being edited, if any.
    editing_note: Option<AnnotationNoteEditor>,
    /// Why the sidecar could not be read or written, shown in the sidebar.
    annotation_error: Option<String>,
    /// The sidecar exists but could not be read, so it is left untouched:
    /// writing would replace annotations this session never saw.
    sidecar_unreadable: bool,
    /// The vault files used to save the sidecar; `None` without a vault.
    files: Option<VaultFiles>,
    /// Inserts a quote into a note; the workspace supplies this.
    note_inserter: Option<Rc<dyn Fn(String, &mut App)>>,
}

impl std::fmt::Debug for PdfView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfView")
            .field("path", &self.path)
            .field("page", &self.page)
            .field("page_count", &self.page_count)
            .field("zoom", &self.zoom)
            .field("loading", &self.loading)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl PdfView {
    /// Opens the PDF named by `target`, resolving a relative path against
    /// `vault_root`. A `#page=N` subpath opens page `N` (one-based).
    pub fn new(cx: &mut Context<Self>, target: PathBuf, vault_root: PathBuf) -> Self {
        let raw = target.to_string_lossy().into_owned();
        let (file, subpath) = raw
            .split_once('#')
            .map_or((raw.as_str(), ""), |(file, rest)| (file, rest));
        let parsed_subpath = parse_subpath(subpath);
        let page = parsed_subpath.page.unwrap_or(0);
        let selection = parsed_subpath.selection.map(|selection| (page, selection));
        let path = resolve_path(Path::new(file.trim()), &vault_root);
        let mut view = Self {
            path,
            theme: Theme::default(),
            focus: cx.focus_handle(),
            document: None,
            sizes: Vec::new(),
            outline: Vec::new(),
            title: None,
            page,
            page_count: 0,
            zoom: 1.0,
            image: None,
            rendered_key: None,
            render_queue: RenderQueue::new(),
            render_epoch: 0,
            device_scale: 1.0,
            generation: 0,
            loading: true,
            error: None,
            status: None,
            locked: None,
            password: String::new(),
            focus_password: false,
            find_open: false,
            find_query: String::new(),
            find_matches: Vec::new(),
            find_index: 0,
            find_generation: 0,
            find_loading: false,
            pages_open: false,
            thumbnails: HashMap::new(),
            pages_scroll: ScrollHandle::new(),
            thumbnail_pass: None,
            thumbnail_generation: 0,
            spread: SpreadMode::Single,
            second_image: None,
            second_rendered_key: None,
            second_status: None,
            selection,
            highlight_rects: Vec::new(),
            highlight_generation: 0,
            items: Arc::new(Vec::new()),
            items_page: None,
            items_generation: 0,
            page_bounds: Rc::new(RefCell::new(None)),
            selection_anchor: None,
            selection_menu: None,
            annotations: PdfAnnotations::default(),
            annotation_rects: HashMap::new(),
            annotation_rects_generation: 0,
            annotations_open: false,
            editing_note: None,
            annotation_error: None,
            sidecar_unreadable: false,
            files: None,
            note_inserter: None,
        };
        cx.on_release(|view, cx| {
            release_image(&mut view.image, cx);
            view.clear_second(cx);
            view.reset_thumbnails(cx);
            if view.finish_note_edit(cx) {
                view.write_annotations();
            }
        })
        .detach();
        view.reload(cx);
        view
    }

    /// Saves annotations through `files`; the workspace passes its vault.
    #[must_use]
    pub fn with_files(mut self, files: VaultFiles) -> Self {
        self.files = Some(files);
        self
    }

    /// Sets the callback that inserts a quote into a note.
    #[must_use]
    pub fn with_note_inserter(mut self, inserter: Rc<dyn Fn(String, &mut App)>) -> Self {
        self.note_inserter = Some(inserter);
        self
    }

    /// Applies the workspace theme; a dark ground recolours the page.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(editor) = &self.editing_note {
            let colors = TextAreaColors::from_theme(&theme);
            editor
                .input
                .update(cx, |input, cx| input.set_colors(colors, cx));
        }
        self.rendered_key = None;
        self.render_queue.clear_queued();
        release_image(&mut self.second_image, cx);
        self.second_rendered_key = None;
        self.second_status = None;
        self.reset_thumbnails(cx);
        if self.pages_open {
            self.load_thumbnails(cx);
        }
        cx.notify();
    }

    /// The file the viewer shows.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Points the view at the file's new path after a vault rename.
    pub(crate) fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.path = path;
        self.reload(cx);
    }

    /// Moves to page `page`, zero-based, clamped to the document.
    pub fn goto_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let page = page.min(self.page_count.saturating_sub(1));
        if page == self.page {
            return;
        }
        self.page = page;
        release_image(&mut self.image, cx);
        self.rendered_key = None;
        self.render_queue.clear_queued();
        release_image(&mut self.second_image, cx);
        self.second_rendered_key = None;
        self.second_status = None;
        self.items_page = None;
        self.items = Arc::new(Vec::new());
        self.selection_anchor = None;
        self.selection_menu = None;
        self.ensure_items(cx);
        self.status = None;
        cx.notify();
    }

    /// Applies a PDF link subpath: its page and any `selection=` highlight.
    pub fn apply_subpath(&mut self, subpath: &str, cx: &mut Context<Self>) {
        let parsed = parse_subpath(subpath);
        self.selection_anchor = None;
        self.selection_menu = None;
        if let Some(page) = parsed.page {
            self.goto_page(page, cx);
        }
        if let Some(selection) = parsed.selection {
            let page = parsed.page.unwrap_or(self.page);
            self.selection = Some((page, selection));
            self.highlight_rects.clear();
            self.spawn_highlight(cx);
        }
        cx.notify();
    }

    /// Computes the highlight boxes for the selection subpath on a background task.
    fn spawn_highlight(&mut self, cx: &mut Context<Self>) {
        self.highlight_generation = self.highlight_generation.wrapping_add(1);
        let generation = self.highlight_generation;
        let Some((page, selection)) = self.selection else {
            self.highlight_rects.clear();
            cx.notify();
            return;
        };
        let Some(document) = self.document.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let rects = cx
                .background_spawn(async move { selection_rects(&document, page, selection) })
                .await;
            this.update(cx, |view, cx| {
                if view.highlight_generation != generation {
                    return;
                }
                view.highlight_rects = rects;
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Loads the current page's text items for hit testing and selection.
    fn ensure_items(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.items_page == Some(self.page) {
            return;
        }
        let Some(document) = self.document.clone() else {
            return;
        };
        let page = self.page;
        self.items_page = Some(page);
        self.items = Arc::new(Vec::new());
        self.items_generation = self.items_generation.wrapping_add(1);
        let generation = self.items_generation;
        cx.spawn(async move |this, cx| {
            let items = cx
                .background_spawn(async move { document.text_items(page).unwrap_or_default() })
                .await;
            this.update(cx, |view, cx| {
                if view.items_generation == generation && view.page == page {
                    view.items = Arc::new(items);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// A window position as points on the primary page image.
    fn page_point(&self, position: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = (*self.page_bounds.borrow())?;
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) || self.zoom <= 0.0 {
            return None;
        }
        let x = f32::from(position.x - bounds.origin.x) / self.zoom;
        let y = f32::from(position.y - bounds.origin.y) / self.zoom;
        Some((x, y))
    }

    /// Whether a window position lies on the open selection menu.
    fn over_selection_menu(&self, position: Point<Pixels>) -> bool {
        let Some(menu) = self.selection_menu else {
            return false;
        };
        let Some(bounds) = *self.page_bounds.borrow() else {
            return false;
        };
        let local_x = f32::from(position.x - bounds.origin.x);
        let local_y = f32::from(position.y - bounds.origin.y);
        let menu_x = f32::from(menu.x);
        let menu_y = f32::from(menu.y);
        local_x >= menu_x
            && local_x <= menu_x + SELECTION_MENU_WIDTH
            && local_y >= menu_y
            && local_y <= menu_y + SELECTION_MENU_HEIGHT
    }

    fn selection_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Right {
            if self.selection.is_some()
                && self.page_point(event.position).is_some()
                && let Some(bounds) = *self.page_bounds.borrow()
            {
                let page_width = self
                    .sizes
                    .get(self.page)
                    .map_or(0.0, |size| size.width * self.zoom);
                let page_height = self
                    .sizes
                    .get(self.page)
                    .map_or(0.0, |size| size.height * self.zoom);
                let raw_x = f32::from(event.position.x - bounds.origin.x);
                let raw_y = f32::from(event.position.y - bounds.origin.y);
                let menu_x = raw_x.clamp(0.0, (page_width - SELECTION_MENU_WIDTH).max(0.0));
                let menu_y = raw_y.clamp(0.0, (page_height - SELECTION_MENU_HEIGHT).max(0.0));
                self.selection_menu = Some(point(px(menu_x), px(menu_y)));
            } else {
                self.selection_menu = None;
            }
            cx.notify();
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }
        if self.over_selection_menu(event.position) {
            return;
        }
        if self.selection_menu.take().is_some() {
            cx.notify();
            return;
        }
        if self.items_page != Some(self.page) {
            return;
        }
        window.focus(&self.focus, cx);
        let Some((x, y)) = self.page_point(event.position) else {
            return;
        };
        let Some((item_index, offset)) = pdf_hit(&self.items, x, y) else {
            return;
        };
        if event.click_count >= 2
            && let Some(item) = self.items.get(item_index)
        {
            let (from, to) = word_at(item, offset);
            let start = TextPos {
                page: self.page,
                item: item_index,
                offset: from,
            };
            let end = TextPos {
                page: self.page,
                item: item_index,
                offset: to,
            };
            if let Some(selection) = link_selection(&self.items, start, end) {
                self.selection = Some((self.page, selection));
                self.highlight_rects = selection_rects_from_items(&self.items, selection);
            }
            self.selection_anchor = None;
            cx.notify();
            return;
        }
        self.selection_anchor = Some(TextPos {
            page: self.page,
            item: item_index,
            offset,
        });
        self.selection = None;
        self.highlight_rects.clear();
        cx.notify();
    }

    fn selection_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(anchor) = self.selection_anchor else {
            return;
        };
        if self.items_page != Some(anchor.page) {
            return;
        }
        let Some((x, y)) = self.page_point(event.position) else {
            return;
        };
        let Some((item_index, offset)) = pdf_hit(&self.items, x, y) else {
            return;
        };
        let focus = TextPos {
            page: anchor.page,
            item: item_index,
            offset,
        };
        let (start, end) = if anchor <= focus {
            (anchor, focus)
        } else {
            (focus, anchor)
        };
        if start == end {
            if self.selection.take().is_some() {
                self.highlight_rects.clear();
                cx.notify();
            }
            return;
        }
        if let Some(selection) = link_selection(&self.items, start, end) {
            if self.selection != Some((self.page, selection)) {
                self.selection = Some((self.page, selection));
                self.highlight_rects = selection_rects_from_items(&self.items, selection);
                cx.notify();
            }
        }
    }

    fn selection_mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.selection_anchor.take().is_some() {
            cx.notify();
        }
    }

    /// The selected text with its original line breaks, for copying.
    fn selected_text(&self) -> Option<String> {
        let (page, selection) = self.selection?;
        if self.items_page != Some(page) {
            return None;
        }
        let (start, end) = resolve_selection(&self.items, page, selection)?;
        let items = Arc::clone(&self.items);
        Some(selected_text(start, end, &|candidate| {
            (candidate == page).then(|| Arc::clone(&items))
        }))
    }

    /// The wikilink a selection names, or `None` when it cannot have one.
    fn selected_link(&self) -> Option<String> {
        let (page, selection) = self.selection?;
        if self.items_page != Some(page) {
            return None;
        }
        let (start, end) = resolve_selection(&self.items, page, selection)?;
        let link = link_selection(&self.items, start, end)?;
        self.link_for(page, link)
    }

    /// The wikilink `selection` on `page` names, as a selection link writes it.
    fn link_for(&self, page: usize, selection: Selection) -> Option<String> {
        let file_name = self.path.file_name()?.to_string_lossy();
        let stem = file_name
            .strip_suffix(".pdf")
            .or_else(|| file_name.strip_suffix(".PDF"))
            .unwrap_or(&file_name);
        let number = page.saturating_add(1);
        Some(format!(
            "[[{file_name}#page={number}&selection={}|{stem}, page {number}]]",
            selection.to_value()
        ))
    }

    /// What Copy writes: the selected text with line breaks as spaces.
    fn selection_copy_text(&self) -> Option<String> {
        Some(copy_text(&self.selected_text()?))
    }

    /// What Copy as quote writes: the copied text, a blank line, and the link.
    fn selection_quote_text(&self) -> Option<String> {
        let text = self.selected_text()?;
        let link = self.selected_link()?;
        Some(quote(&text, &link))
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_copy_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        self.selection_menu = None;
        cx.notify();
    }

    fn copy_as_quote(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_quote_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        self.selection_menu = None;
        cx.notify();
    }

    fn copy_selection_link(&mut self, cx: &mut Context<Self>) {
        if let Some(link) = self.selected_link() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
        }
        self.selection_menu = None;
        cx.notify();
    }

    /// Adds the current selection as an annotation and returns its id.
    fn add_selection_annotation(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let (page, selection) = self.selection?;
        let text = self.selected_text()?;
        let id = self
            .annotations
            .add(page, stored_selection(selection), text, unix_millis());
        self.selection = None;
        self.highlight_rects.clear();
        self.selection_menu = None;
        self.write_annotations();
        self.spawn_annotation_rects(cx);
        cx.notify();
        Some(id)
    }

    fn highlight_selection(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.add_selection_annotation(cx);
    }

    fn annotate_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.add_selection_annotation(cx) {
            self.annotations_open = true;
            self.pages_open = false;
            self.start_note_edit(id, window, cx);
        }
    }

    /// Inserts the selection as a quote with its link into a note.
    fn insert_selection_quote(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selection_quote_text() {
            self.insert_into_note(text, cx);
        }
        self.selection_menu = None;
        cx.notify();
    }

    /// Hands `text` to the workspace's note inserter.
    fn insert_into_note(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(inserter) = self.note_inserter.clone() {
            inserter(text, cx);
        } else {
            self.status = Some("No note is open to insert the quote".to_owned());
        }
    }

    /// Inserts an annotation's quote, its note when it has one, and its link
    /// into a note.
    fn insert_annotation_quote(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(annotation) = self.annotations.get(id).cloned() else {
            return;
        };
        let Some(link) = self.link_for(annotation.page, rich_selection(annotation.selection))
        else {
            return;
        };
        let text = annotation.quote(&link);
        self.insert_into_note(text, cx);
        cx.notify();
    }

    /// Jumps to an annotation's page and marks its text.
    fn goto_annotation(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(annotation) = self.annotations.get(id).cloned() else {
            return;
        };
        self.goto_page(annotation.page, cx);
        self.selection = Some((annotation.page, rich_selection(annotation.selection)));
        self.highlight_rects.clear();
        self.spawn_highlight(cx);
        cx.notify();
    }

    /// Deletes an annotation and saves the sidecar.
    fn delete_annotation(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editing_note
            .as_ref()
            .is_some_and(|editor| editor.id == id)
        {
            self.editing_note = None;
            window.focus(&self.focus, cx);
        }
        if self.annotations.remove(id) {
            self.annotation_rects.remove(&id);
            self.write_annotations();
            cx.notify();
        }
    }

    /// Opens the note editor for an annotation.
    fn start_note_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .editing_note
            .as_ref()
            .is_some_and(|editor| editor.id == id)
        {
            return;
        }
        if self.editing_note.is_some() && self.finish_note_edit(cx) {
            self.write_annotations();
        }
        let Some(annotation) = self.annotations.get(id) else {
            return;
        };
        let note = annotation.note.clone();
        let colors = TextAreaColors::from_theme(&self.theme);
        let input = cx.new(|cx| TextArea::new(cx, InputMode::MultiLine, "Add a note", colors));
        input.update(cx, |editor, cx| editor.set_content(note, cx));
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.editing_note = Some(AnnotationNoteEditor { id, input });
        self.annotations_open = true;
        self.pages_open = false;
        cx.notify();
    }

    /// Reads the open note editor into its annotation; returns whether the
    /// note changed.
    fn finish_note_edit(&mut self, cx: &mut App) -> bool {
        let Some(editor) = self.editing_note.take() else {
            return false;
        };
        let note = editor.input.read(cx).content().to_owned();
        self.annotations.set_note(editor.id, note, unix_millis())
    }

    fn commit_note_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finish_note_edit(cx) {
            self.write_annotations();
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn cancel_note_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_note = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Writes the annotation sidecar through the vault backend; a failure is
    /// reported in the annotation sidebar.
    ///
    /// A sidecar this session could not read is never replaced: the file may
    /// still hold the user's earlier highlights, so the load error stays up
    /// and the annotations added here wait in memory only.
    fn write_annotations(&mut self) {
        if self.sidecar_unreadable {
            self.annotations_open = true;
            return;
        }
        let Some(files) = &self.files else {
            return;
        };
        let path = annotations_path(&self.path);
        match files.replace(&path, self.annotations.render().as_bytes()) {
            Ok(()) => self.annotation_error = None,
            Err(message) => {
                self.annotation_error = Some(format!("Could not save annotations: {message}"));
                self.annotations_open = true;
            }
        }
    }

    /// Computes highlight boxes for every annotation on a background task.
    fn spawn_annotation_rects(&mut self, cx: &mut Context<Self>) {
        self.annotation_rects_generation = self.annotation_rects_generation.wrapping_add(1);
        let generation = self.annotation_rects_generation;
        let Some(document) = self.document.clone() else {
            self.annotation_rects.clear();
            return;
        };
        let targets: Vec<(u64, usize, Selection)> = self
            .annotations
            .annotations
            .iter()
            .map(|annotation| {
                (
                    annotation.id,
                    annotation.page,
                    rich_selection(annotation.selection),
                )
            })
            .collect();
        if targets.is_empty() {
            self.annotation_rects.clear();
            return;
        }
        cx.spawn(async move |this, cx| {
            let rects = cx
                .background_spawn(async move {
                    let mut pages: HashMap<usize, Vec<TextItem>> = HashMap::new();
                    let mut rects: HashMap<u64, Vec<[f32; 4]>> = HashMap::new();
                    for (id, page, selection) in targets {
                        let items = pages
                            .entry(page)
                            .or_insert_with(|| document.text_items(page).unwrap_or_default());
                        rects.insert(id, selection_rects_from_items(items, selection));
                    }
                    rects
                })
                .await;
            this.update(cx, |view, cx| {
                if view.annotation_rects_generation == generation {
                    view.annotation_rects = rects;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The annotation highlight boxes on `page`, in page points.
    fn annotation_rects_for(&self, page: usize) -> Vec<[f32; 4]> {
        let mut rects = Vec::new();
        for annotation in self.annotations.on_page(page) {
            if let Some(found) = self.annotation_rects.get(&annotation.id) {
                rects.extend_from_slice(found);
            }
        }
        rects
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let attempted = !self.password.is_empty();
        self.loading = true;
        self.error = None;
        self.status = None;
        self.locked = None;
        self.reset_thumbnails(cx);
        self.clear_second(cx);
        self.render_queue.clear_queued();
        self.items_page = None;
        self.items = Arc::new(Vec::new());
        self.selection_anchor = None;
        self.selection_menu = None;
        self.editing_note = None;
        let path = self.path.clone();
        let page = self.page;
        let password = self.password.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move { load_document(path, page, password) })
                .await;
            this.update(cx, |view, cx| {
                if view.generation == generation {
                    view.finish_load(loaded, attempted, cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Reads the bookmarks after the page is on its way: a long or hostile
    /// outline must not delay it.
    fn load_outline(&mut self, document: &Arc<Document>, cx: &mut Context<Self>) {
        let document = Arc::clone(document);
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let outline = cx.background_spawn(async move { document.outline() }).await;
            this.update(cx, |view, cx| {
                if view.generation == generation {
                    view.outline = outline;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn finish_load(
        &mut self,
        loaded: Result<Loaded, LoadFailure>,
        attempted: bool,
        cx: &mut Context<Self>,
    ) {
        self.loading = false;
        match loaded {
            Ok(loaded) => {
                self.locked = None;
                self.password.clear();
                self.focus_password = false;
                self.page_count = loaded.sizes.len();
                self.page = loaded.page;
                self.sizes = loaded.sizes;
                self.outline.clear();
                self.load_outline(&loaded.document, cx);
                self.title = loaded.title;
                self.document = Some(loaded.document);
                release_image(&mut self.image, cx);
                self.rendered_key = None;
                self.render_queue.clear_queued();
                self.clear_second(cx);
                self.items_page = None;
                self.items = Arc::new(Vec::new());
                self.selection_anchor = None;
                self.selection_menu = None;
                self.annotations = loaded.annotations;
                self.annotation_error = loaded.annotation_error;
                self.sidecar_unreadable = self.annotation_error.is_some();
                self.annotation_rects.clear();
                self.editing_note = None;
                if self.annotation_error.is_some() {
                    self.annotations_open = true;
                    self.pages_open = false;
                }
                self.status = None;
                if self.find_open && !self.find_query.trim().is_empty() {
                    self.spawn_find(cx);
                }
                self.reset_thumbnails(cx);
                if self.pages_open {
                    self.load_thumbnails(cx);
                }
                if self.selection.is_some() {
                    self.spawn_highlight(cx);
                }
                self.spawn_annotation_rects(cx);
                self.ensure_items(cx);
            }
            Err(LoadFailure::Encrypted) => {
                self.locked = Some(attempted);
                self.password.clear();
                self.document = None;
                release_image(&mut self.image, cx);
                self.rendered_key = None;
                self.render_queue.clear_queued();
                self.sizes.clear();
                self.outline.clear();
                self.title = None;
                self.page_count = 0;
                self.error = None;
                self.status = None;
                self.focus_password = true;
                self.reset_thumbnails(cx);
                self.clear_second(cx);
                self.items_page = None;
                self.items = Arc::new(Vec::new());
                self.selection_anchor = None;
                self.selection_menu = None;
                self.annotations = PdfAnnotations::default();
                self.annotation_rects.clear();
                self.editing_note = None;
            }
            Err(LoadFailure::Message(message)) => {
                self.error = Some(message);
                self.document = None;
                release_image(&mut self.image, cx);
                self.rendered_key = None;
                self.render_queue.clear_queued();
                self.find_matches.clear();
                self.find_loading = false;
                self.reset_thumbnails(cx);
                self.clear_second(cx);
                self.items_page = None;
                self.items = Arc::new(Vec::new());
                self.selection_anchor = None;
                self.selection_menu = None;
                self.annotations = PdfAnnotations::default();
                self.annotation_rects.clear();
                self.editing_note = None;
            }
        }
        cx.notify();
    }

    fn ensure_render(&mut self, device_scale: f32, cx: &mut Context<Self>) {
        self.device_scale = device_scale;
        let Some(document) = self.document.clone() else {
            return;
        };
        if self.loading {
            return;
        }
        let key = self.key_for(self.page, device_scale);
        let primary = RenderRequest {
            target: RenderTarget::Primary,
            key,
        };
        if self.rendered_key != Some(key) {
            self.request_render(primary, &document, cx);
        }
        let primary_covered =
            self.rendered_key == Some(key) || self.render_queue.is_in_flight(&primary);
        if primary_covered {
            self.ensure_partner_render(&document, device_scale, cx);
        } else if self.spread_partner(self.page).is_none() {
            self.clear_second(cx);
        }
    }

    /// Renders the second page of the current spread row, if any.
    fn ensure_partner_render(
        &mut self,
        document: &Arc<Document>,
        device_scale: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(partner) = self.spread_partner(self.page) else {
            self.clear_second(cx);
            return;
        };
        let key = self.key_for(partner, device_scale);
        if self.second_rendered_key == Some(key) {
            self.second_status = None;
            return;
        }
        let request = RenderRequest {
            target: RenderTarget::Partner,
            key,
        };
        self.request_render(request, document, cx);
    }

    /// The scale used for rendering at `device_scale`.
    fn render_scale(&self, device_scale: f32) -> f32 {
        (self.zoom * device_scale).clamp(MIN_ZOOM, MAX_ZOOM * 2.0)
    }

    /// The key a current render of `page` would have.
    fn key_for(&self, page: usize, device_scale: f32) -> RenderKey {
        RenderKey::new(
            page,
            self.render_scale(device_scale),
            theming_for(&self.theme),
            self.generation,
        )
    }

    /// Whether `request` still describes what the view wants on screen.
    fn request_is_current(&self, request: RenderRequest) -> bool {
        if self.loading {
            return false;
        }
        let key = self.key_for(self.page, self.device_scale);
        match request.target {
            RenderTarget::Primary => request.key == key,
            RenderTarget::Partner => self.spread_partner(self.page).is_some_and(|partner| {
                request.key
                    == RenderKey {
                        page: partner,
                        ..key
                    }
            }),
        }
    }

    fn clear_second(&mut self, cx: &mut App) {
        release_image(&mut self.second_image, cx);
        self.second_rendered_key = None;
        self.second_status = None;
    }

    /// Starts `request` at once or keeps it as the latest waiting request.
    fn request_render(
        &mut self,
        request: RenderRequest,
        document: &Arc<Document>,
        cx: &mut Context<Self>,
    ) {
        if let Some(started) = self.render_queue.request(request) {
            self.start_render(started, Arc::clone(document), cx);
        }
    }

    /// Spawns the render and its deadline. The deadline never stops hayro;
    /// only [`PdfView::finish_render`] frees the render slot.
    fn start_render(
        &mut self,
        request: RenderRequest,
        document: Arc<Document>,
        cx: &mut Context<Self>,
    ) {
        self.render_epoch = self.render_epoch.wrapping_add(1);
        let epoch = self.render_epoch;
        let page = request.key.page;
        let scale = f32::from_bits(request.key.scale);
        let theming = request.key.theming;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RENDER_DEADLINE).await;
            this.update(cx, |view, cx| view.render_deadline(epoch, request, cx))
                .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_spawn(async move {
                    document
                        .render_with(page, scale, theming)
                        .and_then(|bitmap| bitmap_to_image(bitmap).ok())
                })
                .await;
            this.update(cx, |view, cx| {
                view.finish_render(epoch, request, image, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Shows the deadline error card; the slot stays busy until the render
    /// really ends and returns a result.
    fn render_deadline(&mut self, epoch: u64, request: RenderRequest, cx: &mut Context<Self>) {
        if self.render_epoch != epoch || !self.render_queue.is_in_flight(&request) {
            return;
        }
        if !self.request_is_current(request) {
            return;
        }
        match request.target {
            RenderTarget::Primary => {
                release_image(&mut self.image, cx);
                self.status = Some(RENDER_TIMEOUT.to_owned());
            }
            RenderTarget::Partner => {
                release_image(&mut self.second_image, cx);
                self.second_status = Some(RENDER_TIMEOUT.to_owned());
            }
        }
        cx.notify();
    }

    /// Applies the real end of a render, which is the only place the slot is
    /// freed, then starts the latest waiting request if there is one.
    fn finish_render(
        &mut self,
        epoch: u64,
        request: RenderRequest,
        image: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        if self.render_epoch != epoch || !self.render_queue.is_in_flight(&request) {
            return;
        }
        let next = self.render_queue.finish(&request);
        if self.request_is_current(request) {
            match request.target {
                RenderTarget::Primary => {
                    self.rendered_key = Some(request.key);
                    release_image(&mut self.image, cx);
                    self.image = image;
                    self.status = if self.image.is_none() && self.error.is_none() {
                        Some(RENDER_FAILED.to_owned())
                    } else {
                        None
                    };
                }
                RenderTarget::Partner => {
                    self.second_rendered_key = Some(request.key);
                    release_image(&mut self.second_image, cx);
                    self.second_image = image;
                    self.second_status = self
                        .second_image
                        .is_none()
                        .then(|| RENDER_FAILED.to_owned());
                }
            }
        }
        let mut started = false;
        if let Some(next) = next {
            if self.request_is_current(next)
                && let Some(document) = self.document.clone()
            {
                self.start_render(next, document, cx);
                started = true;
            } else {
                let _ = self.render_queue.finish(&next);
            }
        }
        if !started {
            self.ensure_render(self.device_scale, cx);
        }
        cx.notify();
    }

    /// The pages of the row that holds `page`.
    fn spread_row(&self, page: usize) -> Vec<usize> {
        self.spread
            .rows(self.page_count)
            .into_iter()
            .find(|row| row.contains(&page))
            .unwrap_or_else(|| vec![page])
    }

    /// The other page of `page`'s spread row, when the row has two pages.
    fn spread_partner(&self, page: usize) -> Option<usize> {
        let row = self.spread_row(page);
        if row.len() < 2 {
            return None;
        }
        row.into_iter().find(|candidate| *candidate != page)
    }

    /// Cycles one page, two pages (odd), and two pages (even).
    fn cycle_spread(&mut self, cx: &mut Context<Self>) {
        self.set_spread(self.spread.next(), cx);
    }

    fn set_spread(&mut self, spread: SpreadMode, cx: &mut Context<Self>) {
        if self.spread == spread {
            return;
        }
        self.spread = spread;
        self.clear_second(cx);
        self.render_queue.clear_queued();
        cx.notify();
    }

    fn step_page(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.page_count == 0 {
            return;
        }
        let rows = self.spread.rows(self.page_count);
        let Some(current) = rows.iter().position(|row| row.contains(&self.page)) else {
            return;
        };
        let target = if forward {
            current.checked_add(1).and_then(|index| rows.get(index))
        } else {
            current.checked_sub(1).and_then(|index| rows.get(index))
        };
        if let Some(page) = target.and_then(|row| row.first()).copied() {
            self.goto_page(page, cx);
        }
    }

    fn previous_page(&mut self, cx: &mut Context<Self>) {
        self.step_page(false, cx);
    }

    fn next_page(&mut self, cx: &mut Context<Self>) {
        self.step_page(true, cx);
    }

    fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom * ZOOM_STEP, cx);
    }

    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.set_zoom(self.zoom / ZOOM_STEP, cx);
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        if zoom == self.zoom {
            return;
        }
        self.zoom = zoom;
        self.rendered_key = None;
        self.clear_second(cx);
        self.render_queue.clear_queued();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.locked.is_some() {
            self.password_key(event, cx);
            return;
        }
        let keystroke = &event.keystroke;
        let command = (keystroke.modifiers.control || keystroke.modifiers.platform)
            && !keystroke.modifiers.alt;
        if command && keystroke.key == "f" {
            self.find_open = true;
            self.spawn_find(cx);
            cx.stop_propagation();
            return;
        }
        if command && keystroke.key == "c" && self.selection.is_some() {
            self.copy_selection(cx);
            cx.stop_propagation();
            return;
        }
        if keystroke.key == "escape" && self.selection_menu.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if self.find_open {
            self.find_key(event, cx);
            return;
        }
        match event.keystroke.key.as_str() {
            "pageup" | "left" => self.previous_page(cx),
            "pagedown" | "right" | "space" => self.next_page(cx),
            "=" | "plus" => self.zoom_in(cx),
            "-" => self.zoom_out(cx),
            _ => {}
        }
    }

    /// Edits the find query while the find bar is open.
    fn find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        let command = (mods.control || mods.platform) && !mods.alt;
        match keystroke.key.as_str() {
            "escape" => {
                self.close_find(cx);
                cx.stop_propagation();
            }
            "enter" => {
                self.step_find(!mods.shift, cx);
                cx.stop_propagation();
            }
            "backspace" => {
                self.find_query.pop();
                self.spawn_find(cx);
                cx.stop_propagation();
            }
            "f" if command => {
                self.spawn_find(cx);
                cx.stop_propagation();
            }
            _ if command || mods.alt => {}
            _ => {
                let Some(ch) = &keystroke.key_char else {
                    return;
                };
                if ch.chars().any(char::is_control) {
                    return;
                }
                self.find_query.push_str(ch);
                self.spawn_find(cx);
                cx.stop_propagation();
            }
        }
    }

    /// Opens or closes the find bar.
    fn toggle_find(&mut self, cx: &mut Context<Self>) {
        if self.find_open {
            self.close_find(cx);
        } else {
            self.find_open = true;
            self.spawn_find(cx);
        }
    }

    /// Opens or closes the page-thumbnail sidebar.
    fn toggle_pages(&mut self, cx: &mut Context<Self>) {
        if !self.pages_open && self.finish_note_edit(cx) {
            self.write_annotations();
        }
        self.pages_open = !self.pages_open;
        if self.pages_open {
            self.annotations_open = false;
            self.load_thumbnails(cx);
        } else if let Some(pass) = &self.thumbnail_pass {
            pass.cancel();
        }
        cx.notify();
    }

    /// Opens or closes the annotation sidebar.
    fn toggle_annotations(&mut self, cx: &mut Context<Self>) {
        if self.annotations_open && self.finish_note_edit(cx) {
            self.write_annotations();
        }
        self.annotations_open = !self.annotations_open;
        if self.annotations_open {
            self.pages_open = false;
        }
        cx.notify();
    }

    /// Forgets rendered thumbnails and asks any running pass to stop at its
    /// next page. The pass stays on the slot until it really returns.
    fn reset_thumbnails(&mut self, cx: &mut App) {
        for (_, mut image) in self.thumbnails.drain() {
            release_image(&mut image, cx);
        }
        self.thumbnail_generation = self.thumbnail_generation.wrapping_add(1);
        if let Some(pass) = &self.thumbnail_pass {
            pass.cancel();
        }
    }

    /// The pages whose thumbnails are on screen or about to be.
    fn wanted_thumbnails(&self) -> Range<usize> {
        let top = self.pages_scroll.top_item();
        // Before the first frame nothing is known about the visible part.
        let bottom = self
            .pages_scroll
            .bottom_item()
            .clamp(top, top.saturating_add(THUMBNAILS_SHOWN));
        let bottom = bottom.max(top.saturating_add(THUMBNAILS_AROUND));
        let start = top.saturating_sub(THUMBNAILS_AROUND);
        let end = bottom.saturating_add(THUMBNAILS_AROUND + 1);
        start.min(self.page_count)..end.min(self.page_count)
    }

    /// Renders the missing thumbnails around the visible part of the sidebar
    /// on a background task, and drops the ones far from it.
    fn load_thumbnails(&mut self, cx: &mut Context<Self>) {
        if !self.pages_open || self.page_count == 0 {
            return;
        }
        let wanted = self.wanted_thumbnails();
        let kept = wanted.start.saturating_sub(THUMBNAILS_AROUND)
            ..wanted.end.saturating_add(THUMBNAILS_AROUND);
        self.thumbnails.retain(|page, image| {
            let keep = kept.contains(page);
            if !keep {
                release_image(image, cx);
            }
            keep
        });
        let missing: Vec<(usize, PageSize)> = wanted
            .filter(|page| !self.thumbnails.contains_key(page))
            .filter_map(|page| Some((page, *self.sizes.get(page)?)))
            .collect();
        if missing.is_empty() {
            return;
        }
        if let Some(pass) = &self.thumbnail_pass {
            // Its end starts the next pass if one is still needed.
            if pass.generation != self.thumbnail_generation
                || missing.iter().any(|(page, _)| !pass.pages.contains(page))
            {
                pass.cancel();
            }
            return;
        }
        let Some(document) = self.document.clone() else {
            return;
        };
        let theming = theming_for(&self.theme);
        let generation = self.thumbnail_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.thumbnail_pass = Some(ThumbnailPass {
            generation,
            pages: missing.iter().map(|(page, _)| *page).collect(),
            cancel: Arc::clone(&cancel),
        });
        cx.spawn(async move |this, cx| {
            let thumbnails = cx
                .background_spawn(async move {
                    render_thumbnail_pages(&missing, THUMBNAIL_WIDTH, &cancel, |page, scale| {
                        let bitmap = document.render_with(page, scale, theming)?;
                        bitmap_to_image(bitmap).ok()
                    })
                })
                .await;
            this.update(cx, |view, cx| {
                view.thumbnail_pass = None;
                if view.thumbnail_generation == generation && view.pages_open {
                    view.thumbnails.extend(thumbnails);
                }
                view.load_thumbnails(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Hides the find bar and forgets its query and matches.
    fn close_find(&mut self, cx: &mut Context<Self>) {
        self.find_open = false;
        self.find_query.clear();
        self.find_matches.clear();
        self.find_index = 0;
        self.find_loading = false;
        self.find_generation = self.find_generation.wrapping_add(1);
        cx.notify();
    }

    /// Searches the document for the current query in the background.
    fn spawn_find(&mut self, cx: &mut Context<Self>) {
        self.find_generation = self.find_generation.wrapping_add(1);
        let generation = self.find_generation;
        let needle = self.find_query.trim().to_lowercase();
        self.find_matches.clear();
        self.find_index = 0;
        if needle.is_empty() {
            self.find_loading = false;
            cx.notify();
            return;
        }
        let Some(document) = self.document.clone() else {
            self.find_loading = false;
            cx.notify();
            return;
        };
        self.find_loading = true;
        cx.spawn(async move |this, cx| {
            let matches = cx
                .background_spawn(async move { find_in_document(&document, &needle) })
                .await;
            this.update(cx, |view, cx| {
                if view.find_generation != generation {
                    return;
                }
                view.find_loading = false;
                view.find_matches = matches;
                view.find_index = 0;
                if let Some(page) = view.find_matches.first().copied() {
                    view.goto_page(page, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Steps to the next or previous match, wrapping around.
    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let len = self.find_matches.len();
        if len == 0 {
            return;
        }
        self.find_index = if forward {
            self.find_index.saturating_add(1) % len
        } else {
            self.find_index.saturating_add(len).saturating_sub(1) % len
        };
        let Some(page) = self.find_matches.get(self.find_index).copied() else {
            return;
        };
        self.goto_page(page, cx);
        cx.notify();
    }

    fn previous_find_match(&mut self, cx: &mut Context<Self>) {
        self.step_find(false, cx);
    }

    fn next_find_match(&mut self, cx: &mut Context<Self>) {
        self.step_find(true, cx);
    }

    /// Edits the password while the PDF is locked; Enter tries it.
    fn password_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        match keystroke.key.as_str() {
            "enter" => {
                self.reload(cx);
                cx.stop_propagation();
            }
            "backspace" => {
                self.password.pop();
                cx.stop_propagation();
                cx.notify();
            }
            _ if mods.control || mods.platform || mods.alt => {}
            _ => {
                let Some(ch) = &keystroke.key_char else {
                    return;
                };
                if ch.chars().any(char::is_control) {
                    return;
                }
                self.password.push_str(ch);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn button(
        theme: Theme,
        label: &'static str,
        id: &'static str,
        cx: &mut Context<Self>,
        action: fn(&mut Self, &mut Context<Self>),
    ) -> AnyElement {
        div()
            .id(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(RADIUS_S))
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .text_color(theme.foreground)
            .text_size(px(FONT_UI_SMALL))
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
            .into_any_element()
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.border)
            .child(Self::button(
                theme,
                "‹",
                "pdf-previous-page",
                cx,
                Self::previous_page,
            ))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(SharedString::from(format!(
                        "{} / {}",
                        self.page + 1,
                        self.page_count.max(1)
                    ))),
            )
            .child(Self::button(
                theme,
                "›",
                "pdf-next-page",
                cx,
                Self::next_page,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.foreground)
                    .child(SharedString::from(self.display_title())),
            )
            .child(div().flex_1())
            .child(Self::button(theme, "−", "pdf-zoom-out", cx, Self::zoom_out))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(theme.muted)
                    .child(SharedString::from(format!(
                        "{}%",
                        (self.zoom * 100.0).round() as u32
                    ))),
            )
            .child(Self::button(theme, "+", "pdf-zoom-in", cx, Self::zoom_in))
            .child(Self::button(
                theme,
                "Pages",
                "pdf-pages-toggle",
                cx,
                Self::toggle_pages,
            ))
            .child(Self::button(
                theme,
                "Annotations",
                "pdf-annotations-toggle",
                cx,
                Self::toggle_annotations,
            ))
            .child(Self::button(
                theme,
                self.spread.short_label(),
                "pdf-spread",
                cx,
                Self::cycle_spread,
            ))
            .child(Self::button(
                theme,
                "Find",
                "pdf-find-open",
                cx,
                Self::toggle_find,
            ))
            .into_any_element()
    }

    /// The find bar under the toolbar: query, match count, and controls.
    fn render_find_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let has_query = !self.find_query.trim().is_empty();
        let count = if !has_query {
            String::new()
        } else if self.find_loading {
            "Searching…".to_owned()
        } else if self.find_matches.is_empty() {
            "No matches".to_owned()
        } else {
            format!("{} / {}", self.find_index + 1, self.find_matches.len())
        };
        div()
            .id("pdf-find-bar")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(4.0))
            .bg(theme.panel)
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .max_w(px(320.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(RADIUS_S))
                    .bg(theme.surface_lowest)
                    .border_1()
                    .border_color(theme.border)
                    .text_size(px(FONT_UI_SMALL))
                    .text_color(if has_query {
                        theme.foreground
                    } else {
                        theme.outline
                    })
                    .child(SharedString::from(if has_query {
                        self.find_query.clone()
                    } else {
                        "Find in PDF".to_owned()
                    })),
            )
            .when(!count.is_empty(), |bar| {
                bar.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.muted)
                        .child(SharedString::from(count)),
                )
            })
            .child(Self::button(
                theme,
                "‹",
                "pdf-find-prev",
                cx,
                Self::previous_find_match,
            ))
            .child(Self::button(
                theme,
                "›",
                "pdf-find-next",
                cx,
                Self::next_find_match,
            ))
            .child(Self::button(
                theme,
                "×",
                "pdf-find-close",
                cx,
                Self::close_find,
            ))
            .into_any_element()
    }

    fn display_title(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    fn render_outline(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        div()
            .id("pdf-outline")
            .w(px(OUTLINE_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.panel_alt.opacity(0.4))
            .child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Outline"),
            )
            .children(self.outline.iter().enumerate().filter_map(|(index, item)| {
                let page = item.page?;
                let indent = item.depth.min(8) as f32 * 12.0;
                Some(
                    div()
                        .id(SharedString::from(format!("pdf-outline-{index}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .pl(px(6.0 + indent))
                        .pr(px(6.0))
                        .py(px(3.0))
                        .rounded(px(RADIUS_S))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(if page == self.page {
                            theme.accent
                        } else {
                            theme.foreground
                        })
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.hover))
                        .on_click(cx.listener(move |this, _, _, cx| this.goto_page(page, cx)))
                        .child(SharedString::from(item.title.clone())),
                )
            }))
            .into_any_element()
    }

    /// The page-thumbnail sidebar: one row per page, click to jump.
    fn render_pages(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("pdf-page-list")
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .gap(px(4.0))
            .overflow_y_scroll()
            .track_scroll(&self.pages_scroll)
            .p(px(6.0));
        for page in 0..self.page_count {
            let selected = page == self.page;
            let (width, height) =
                self.sizes
                    .get(page)
                    .map_or((THUMBNAIL_WIDTH, THUMBNAIL_WIDTH), |size| {
                        (
                            THUMBNAIL_WIDTH,
                            THUMBNAIL_WIDTH * size.height / size.width.max(1.0),
                        )
                    });
            let thumbnail = self
                .thumbnails
                .get(&page)
                .and_then(Option::as_ref)
                .map_or_else(
                    || {
                        div()
                            .w(px(width))
                            .h(px(height))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.surface_lowest)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.outline)
                            .child(SharedString::from((page + 1).to_string()))
                            .into_any_element()
                    },
                    |image| {
                        img(ImageSource::Render(image.clone()))
                            .w(px(width))
                            .h(px(height))
                            .rounded(px(RADIUS_S))
                            .bg(gpui::white())
                            .into_any_element()
                    },
                );
            list = list.child(
                div()
                    .id(SharedString::from(format!("pdf-page-{page}")))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(3.0))
                    .p(px(4.0))
                    .rounded(px(RADIUS_S))
                    .border_1()
                    .border_color(theme.border)
                    .cursor_pointer()
                    .when(selected, |el| el.bg(theme.hover).border_color(theme.accent))
                    .hover(|style| style.bg(theme.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.goto_page(page, cx)))
                    .child(thumbnail)
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if selected { theme.accent } else { theme.muted })
                            .child(SharedString::from((page + 1).to_string())),
                    ),
            );
        }
        div()
            .id("pdf-pages")
            .w(px(PAGES_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.panel_alt.opacity(0.4))
            .child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Pages"),
            )
            .child(list)
            .into_any_element()
    }

    fn render_selection_layer(&self, cx: &mut Context<Self>) -> AnyElement {
        let bounds_cell = Rc::clone(&self.page_bounds);
        let entity = cx.entity();
        canvas(
            move |bounds, window, _cx| {
                *bounds_cell.borrow_mut() = Some(bounds);
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_bounds, hitbox, window, _cx| {
                // The page is text: a click places a selection and a drag
                // extends it.
                window.set_cursor_style(CursorStyle::IBeam, &hitbox);
                let down = entity.clone();
                let target = hitbox.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && target.is_hovered(window) {
                        down.update(cx, |view, cx| {
                            view.selection_mouse_down(event, window, cx);
                        });
                    }
                });
                let moved = entity.clone();
                let target = hitbox.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        moved.update(cx, |view, cx| {
                            if target.is_hovered(window) || view.selection_anchor.is_some() {
                                view.selection_mouse_move(event, cx);
                            }
                        });
                    }
                });
                let up = entity.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        up.update(cx, PdfView::selection_mouse_up);
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }

    fn selection_menu_row(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .id(id)
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(RADIUS_S))
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
            .child(label)
            .into_any_element()
    }

    fn render_selection_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(position) = self.selection_menu else {
            return div().into_any_element();
        };
        div()
            .id("pdf-selection-menu")
            .absolute()
            .left(position.x)
            .top(position.y)
            .w(px(SELECTION_MENU_WIDTH))
            .flex()
            .flex_col()
            .p(px(4.0))
            .cursor_default()
            .rounded(px(RADIUS_S))
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .child(
                self.selection_menu_row("pdf-selection-copy", "Copy", cx, |this, _, cx| {
                    this.copy_selection(cx);
                }),
            )
            .child(self.selection_menu_row(
                "pdf-selection-quote",
                "Copy as quote",
                cx,
                |this, _, cx| {
                    this.copy_as_quote(cx);
                },
            ))
            .child(self.selection_menu_row(
                "pdf-selection-link",
                "Copy link to selection",
                cx,
                |this, _, cx| {
                    this.copy_selection_link(cx);
                },
            ))
            .child(self.selection_menu_row(
                "pdf-selection-highlight",
                "Highlight",
                cx,
                Self::highlight_selection,
            ))
            .child(self.selection_menu_row(
                "pdf-selection-annotate",
                "Add note",
                cx,
                Self::annotate_selection,
            ))
            .child(self.selection_menu_row(
                "pdf-selection-insert",
                "Insert into note",
                cx,
                |this, _, cx| {
                    this.insert_selection_quote(cx);
                },
            ))
            .into_any_element()
    }

    /// A small button inside an annotation row.
    fn annotation_button(
        theme: Theme,
        label: &'static str,
        id: SharedString,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        div()
            .id(id)
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(RADIUS_S))
            .bg(theme.panel)
            .border_1()
            .border_color(theme.border)
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.foreground)
            .cursor_pointer()
            .hover(|style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
            .child(label)
            .into_any_element()
    }

    /// The annotation sidebar: every highlight with its note and actions.
    fn render_annotations(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let mut list = div()
            .id("pdf-annotation-list")
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .gap(px(4.0))
            .overflow_y_scroll()
            .p(px(6.0));
        let sorted = self.annotations.sorted();
        if sorted.is_empty() {
            list = list.child(
                div()
                    .px(px(6.0))
                    .py(px(6.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child("Select text on a page and choose Highlight or Add note."),
            );
        }
        for annotation in sorted {
            let id = annotation.id;
            let page = annotation.page;
            let editing = self
                .editing_note
                .as_ref()
                .is_some_and(|editor| editor.id == id);
            let mut row = div()
                .id(SharedString::from(format!("pdf-annotation-{id}")))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(6.0))
                .rounded(px(RADIUS_S))
                .border_1()
                .border_color(if editing { theme.accent } else { theme.border })
                .bg(theme.panel)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(SharedString::from(format!("Page {}", page + 1))),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("pdf-annotation-delete-{id}")))
                                .px(px(4.0))
                                .rounded(px(RADIUS_S))
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .cursor_pointer()
                                .hover(|style| style.bg(theme.hover).text_color(theme.danger))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.delete_annotation(id, window, cx);
                                }))
                                .child("×"),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("pdf-annotation-quote-{id}")))
                        .text_size(px(FONT_UI_SMALLER))
                        .text_color(theme.foreground)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.goto_annotation(id, cx)))
                        .child(SharedString::from(annotation.text.replace('\n', " "))),
                );
            if editing {
                if let Some(editor) = &self.editing_note {
                    row = row.child(
                        div()
                            .h(px(NOTE_EDITOR_HEIGHT))
                            .px(px(4.0))
                            .py(px(2.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(theme.border)
                            .child(editor.input.clone()),
                    );
                }
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .child(Self::annotation_button(
                            theme,
                            "Save",
                            SharedString::from(format!("pdf-annotation-save-{id}")),
                            cx,
                            Self::commit_note_edit,
                        ))
                        .child(Self::annotation_button(
                            theme,
                            "Cancel",
                            SharedString::from(format!("pdf-annotation-cancel-{id}")),
                            cx,
                            Self::cancel_note_edit,
                        )),
                );
            } else {
                if !annotation.note.trim().is_empty() {
                    row = row.child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(SharedString::from(annotation.note.clone())),
                    );
                }
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .child(Self::annotation_button(
                            theme,
                            "Insert",
                            SharedString::from(format!("pdf-annotation-insert-{id}")),
                            cx,
                            move |this, _, cx| this.insert_annotation_quote(id, cx),
                        ))
                        .child(Self::annotation_button(
                            theme,
                            "Note",
                            SharedString::from(format!("pdf-annotation-edit-{id}")),
                            cx,
                            move |this, window, cx| this.start_note_edit(id, window, cx),
                        )),
                );
            }
            list = list.child(row);
        }
        let mut panel = div()
            .id("pdf-annotations")
            .w(px(ANNOTATIONS_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.panel_alt.opacity(0.4))
            .child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(SharedString::from(format!(
                        "Annotations ({})",
                        self.annotations.annotations.len()
                    ))),
            );
        if let Some(error) = &self.annotation_error {
            panel = panel.child(
                div()
                    .px(px(10.0))
                    .pb(px(6.0))
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.danger)
                    .child(SharedString::from(error.clone())),
            );
        }
        panel.child(list).into_any_element()
    }

    fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if let Some(image) = &self.image {
            let (width, height) = self
                .sizes
                .get(self.page)
                .map_or((0.0, 0.0), |size| (size.width, size.height));
            let annotation_rects = self.annotation_rects_for(self.page);
            let mut primary = div()
                .relative()
                .w(px(width * self.zoom))
                .h(px(height * self.zoom))
                .child({
                    let selection_rects: &[[f32; 4]] = if self
                        .selection
                        .as_ref()
                        .is_some_and(|(page, _)| *page == self.page)
                    {
                        self.highlight_rects.as_slice()
                    } else {
                        &[]
                    };
                    page_image_element(
                        image,
                        width,
                        height,
                        self.zoom,
                        &[
                            HighlightLayer {
                                rects: &annotation_rects,
                                color: theme.warning.opacity(0.32),
                            },
                            HighlightLayer {
                                rects: selection_rects,
                                color: theme.accent.opacity(0.4),
                            },
                        ],
                    )
                })
                .child(self.render_selection_layer(cx));
            if self.selection_menu.is_some() {
                primary = primary.child(self.render_selection_menu(cx));
            }
            let mut row = div()
                .flex()
                .flex_row()
                .items_start()
                .justify_center()
                .gap(px(8.0))
                .child(primary);
            if let Some(partner) = self.spread_partner(self.page) {
                let (partner_width, partner_height) = self
                    .sizes
                    .get(partner)
                    .map_or((0.0, 0.0), |size| (size.width, size.height));
                let partner_annotations = self.annotation_rects_for(partner);
                let second = self.second_image.as_ref().map_or_else(
                    || {
                        let message = self
                            .second_status
                            .clone()
                            .unwrap_or_else(|| "Rendering page…".to_owned());
                        div()
                            .w(px(partner_width * self.zoom))
                            .h(px(partner_height * self.zoom))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(RADIUS_S))
                            .bg(theme.panel_alt)
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(theme.muted)
                            .child(SharedString::from(message))
                            .into_any_element()
                    },
                    |image| {
                        page_image_element(
                            image,
                            partner_width,
                            partner_height,
                            self.zoom,
                            &[HighlightLayer {
                                rects: &partner_annotations,
                                color: theme.warning.opacity(0.32),
                            }],
                        )
                    },
                );
                row = row.child(second);
            }
            return div()
                .id("pdf-page-scroll")
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .p(px(16.0))
                .child(row)
                .into_any_element();
        }
        if let Some(status) = &self.status {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_size(px(FONT_UI_SMALL))
                .text_color(theme.muted)
                .child(SharedString::from(status.clone()))
                .into_any_element();
        }
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_size(px(FONT_UI_SMALL))
            .text_color(theme.muted)
            .child("Rendering page…")
            .into_any_element()
    }

    fn render_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        if let Some(wrong) = self.locked {
            return self.render_password(wrong, window, cx);
        }
        if let Some(error) = &self.error {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .child(
                    div()
                        .max_w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .rounded(px(RADIUS_M))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.panel)
                        .p(px(16.0))
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALL))
                                .text_color(theme.danger)
                                .child("This PDF could not be opened"),
                        )
                        .child(
                            div()
                                .text_size(px(FONT_UI_SMALLER))
                                .text_color(theme.muted)
                                .child(SharedString::from(error.clone())),
                        ),
                )
                .into_any_element();
        }
        let mut body = div().flex().flex_row().flex_1().min_h(px(0.0));
        if self.annotations_open {
            body = body.child(self.render_annotations(cx));
        } else if self.pages_open {
            body = body.child(self.render_pages(cx));
        } else if !self.outline.iter().all(|item| item.page.is_none()) {
            body = body.child(self.render_outline(cx));
        }
        body.child(self.render_page(cx)).into_any_element()
    }

    /// The prompt a PDF encrypted with a user password shows in place of pages.
    fn render_password(&self, wrong: bool, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let focused = self.focus.is_focused(window);
        let dots = "\u{2022}".repeat(self.password.chars().count());
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(24.0))
            .child(
                div()
                    .max_w(px(340.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(RADIUS_M))
                    .border_1()
                    .border_color(if focused { theme.accent } else { theme.border })
                    .bg(theme.panel)
                    .p(px(20.0))
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALL))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child("This PDF is password protected"),
                    )
                    .child(
                        div()
                            .text_size(px(FONT_UI_SMALLER))
                            .text_color(if wrong { theme.danger } else { theme.muted })
                            .child(if wrong {
                                "Invalid password"
                            } else {
                                "Enter the password below"
                            }),
                    )
                    .child(
                        div()
                            .id("pdf-password-input")
                            .w_full()
                            .min_h(px(30.0))
                            .flex()
                            .items_center()
                            .px(px(10.0))
                            .rounded(px(RADIUS_S))
                            .bg(theme.surface_lowest)
                            .border_1()
                            .border_color(if focused { theme.accent } else { theme.border })
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                cx.notify();
                            }))
                            .child(if self.password.is_empty() {
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .text_color(theme.outline)
                                    .child("Password")
                                    .into_any_element()
                            } else {
                                div()
                                    .text_size(px(FONT_UI_SMALL))
                                    .text_color(theme.foreground)
                                    .child(SharedString::from(dots))
                                    .into_any_element()
                            }),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        self.ensure_render(window.scale_factor(), cx);
        self.load_thumbnails(cx);
        if self.locked.is_some() && std::mem::take(&mut self.focus_password) {
            window.focus(&self.focus, cx);
        }
        div()
            .key_context("PdfView")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.background)
            .child(self.render_toolbar(cx))
            .when(self.find_open, |view| view.child(self.render_find_bar(cx)))
            .child(self.render_body(window, cx))
    }
}

/// One rasterized page inside a note: `![[file.pdf#page=N]]`.
pub struct PdfEmbedView {
    path: PathBuf,
    target: String,
    page: usize,
    height: Option<f32>,
    theme: Theme,
    image: Option<Arc<RenderImage>>,
    size: Option<PageSize>,
    error: Option<String>,
    generation: u64,
    render_queue: RenderQueue<u64>,
    render_epoch: u64,
}

impl std::fmt::Debug for PdfEmbedView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PdfEmbedView")
            .field("path", &self.path)
            .field("target", &self.target)
            .field("page", &self.page)
            .finish_non_exhaustive()
    }
}

impl PdfEmbedView {
    /// Parses a page from an embed it can render; `None` for a non-PDF target.
    ///
    /// `path` is the resolved file, `target` the link body as written (so its
    /// `#page=` and `#height=` reach this view), and `theme` the reading
    /// view's palette.
    pub fn new(cx: &mut Context<Self>, path: PathBuf, target: &str, theme: Theme) -> Self {
        let subpath = target.split_once('#').map_or("", |(_, subpath)| subpath);
        let parsed = parse_subpath(subpath);
        let page = parsed.page.unwrap_or(0);
        let mut view = Self {
            path,
            target: target.to_owned(),
            page,
            height: parsed.height,
            theme,
            image: None,
            size: None,
            error: None,
            generation: 0,
            render_queue: RenderQueue::new(),
            render_epoch: 0,
        };
        cx.on_release(|view, cx| release_image(&mut view.image, cx))
            .detach();
        view.reload(cx);
        view
    }

    /// The tallest the page may draw, in logical pixels.
    fn shown_height(&self) -> f32 {
        self.height
            .unwrap_or(EMBED_MAX_HEIGHT)
            .min(EMBED_MAX_HEIGHT)
    }

    /// Applies the reading view's theme; a dark ground recolours the page.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        release_image(&mut self.image, cx);
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.error = None;
        let request = self.generation;
        if let Some(started) = self.render_queue.request(request) {
            self.start_render(started, cx);
        }
        cx.notify();
    }

    /// Spawns the embed render and its deadline. Only the real end returns
    /// the slot, because the deadline cannot stop hayro.
    fn start_render(&mut self, request: u64, cx: &mut Context<Self>) {
        self.render_epoch = self.render_epoch.wrapping_add(1);
        let epoch = self.render_epoch;
        let path = self.path.clone();
        let page = self.page;
        let theming = theming_for(&self.theme);
        let height = self.shown_height();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RENDER_DEADLINE).await;
            this.update(cx, |view, cx| {
                if view.render_epoch == epoch
                    && view.render_queue.is_in_flight(&request)
                    && view.generation == request
                {
                    release_image(&mut view.image, cx);
                    view.error = Some("This PDF page took too long to render".to_owned());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    render_embed(&path, page, height, EMBED_VIEW_DEVICE_SCALE, theming)
                })
                .await;
            this.update(cx, |view, cx| {
                if view.render_epoch != epoch || !view.render_queue.is_in_flight(&request) {
                    return;
                }
                let next = view.render_queue.finish(&request);
                if view.generation == request {
                    match loaded {
                        Ok(loaded) => {
                            let rendered = loaded.image.is_some();
                            view.page = loaded.page;
                            view.size = loaded.size;
                            release_image(&mut view.image, cx);
                            view.image = loaded.image;
                            view.error = (!rendered)
                                .then_some("This PDF page could not be rendered".to_owned());
                        }
                        Err(message) => view.error = Some(message),
                    }
                }
                if let Some(next) = next {
                    if view.generation == next {
                        view.start_render(next, cx);
                    } else {
                        let _ = view.render_queue.finish(&next);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_placeholder(&self, theme: Theme) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_center()
            .min_h(px(120.0))
            .max_h(px(self.height.unwrap_or(EMBED_MAX_HEIGHT)))
            .w_full()
            .rounded(px(RADIUS_S))
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_alt.opacity(0.5))
            .text_size(px(FONT_UI_SMALLER))
            .text_color(theme.muted)
            .child(SharedString::from(match &self.error {
                Some(error) => format!("PDF: {error}"),
                None => format!("PDF page {} (rendering...)", self.page + 1),
            }))
            .into_any_element()
    }
}

impl Render for PdfEmbedView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        let Some(image) = &self.image else {
            return div()
                .my(px(6.0))
                .child(self.render_placeholder(theme))
                .into_any_element();
        };
        let size = self.size;
        let caption = size.map_or_else(
            || format!("PDF page {}", self.page + 1),
            |size| {
                format!(
                    "PDF page {} · {} × {} pt",
                    self.page + 1,
                    size.width.round() as u32,
                    size.height.round() as u32
                )
            },
        );
        div()
            .my(px(6.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .items_start()
            .child(
                div().rounded(px(RADIUS_S)).overflow_hidden().child(
                    img(ImageSource::Render(image.clone()))
                        .max_w_full()
                        .max_h(px(self.shown_height())),
                ),
            )
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(SharedString::from(caption)),
            )
            .into_any_element()
    }
}

struct Loaded {
    document: Arc<Document>,
    sizes: Vec<PageSize>,
    title: Option<String>,
    page: usize,
    annotations: PdfAnnotations,
    annotation_error: Option<String>,
}

/// Why a viewer could not load a PDF.
enum LoadFailure {
    /// The file needs a user password.
    Encrypted,
    /// Any other read or parse error.
    Message(String),
}

fn load_document(path: PathBuf, page: usize, password: String) -> Result<Loaded, LoadFailure> {
    let bytes = std::fs::read(&path).map_err(|error| {
        LoadFailure::Message(format!("could not read {}: {error}", path.display()))
    })?;
    let document = Document::open_with_password(bytes, &password).map_err(|error| match error {
        painit_rich::pdf::Error::Encrypted => LoadFailure::Encrypted,
        other => LoadFailure::Message(format!("{}: {other}", path.display())),
    })?;
    let sizes = document.sizes();
    let page = page.min(sizes.len().saturating_sub(1));
    let (annotations, annotation_error) = load_annotations(&path);
    Ok(Loaded {
        sizes,
        title: document.title(),
        document: Arc::new(document),
        page,
        annotations,
        annotation_error,
    })
}

/// Reads the annotation sidecar beside `path`. A missing file is an empty
/// store; a damaged or oversized one is reported for the annotation sidebar.
fn load_annotations(path: &Path) -> (PdfAnnotations, Option<String>) {
    let sidecar = annotations_path(path);
    let metadata = match std::fs::metadata(&sidecar) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (PdfAnnotations::default(), None);
        }
        Err(error) => {
            return (
                PdfAnnotations::default(),
                Some(format!("Could not read annotations: {error}")),
            );
        }
    };
    if !metadata.is_file() {
        return (PdfAnnotations::default(), None);
    }
    if metadata.len() > MAX_ANNOTATIONS_BYTES {
        return (
            PdfAnnotations::default(),
            Some("The annotations file is too large to read".to_owned()),
        );
    }
    match std::fs::read_to_string(&sidecar) {
        Ok(text) => match PdfAnnotations::parse(&text) {
            Ok(annotations) => (annotations, None),
            Err(error) => (PdfAnnotations::default(), Some(error)),
        },
        Err(error) => (
            PdfAnnotations::default(),
            Some(format!("Could not read annotations: {error}")),
        ),
    }
}

/// The page of every occurrence of `needle` (already lowercased) in the
/// document, in page order.
fn find_in_document(document: &Document, needle: &str) -> Vec<usize> {
    let mut pages = Vec::new();
    if needle.is_empty() {
        return pages;
    }
    for page in 0..document.page_count() {
        let Some(text) = document.page_text(page) else {
            continue;
        };
        let lower = text.to_lowercase();
        let count = lower.matches(needle).count();
        pages.extend(std::iter::repeat_n(page, count));
    }
    pages
}

/// The theme's page ground, or `None` when the light theme should keep white.
fn theming_for(theme: &Theme) -> Option<Theming> {
    if theme.background.l >= DARK_THEME_THRESHOLD {
        return None;
    }
    let rgb = theme.background.to_rgb();
    Some(Theming {
        background: [
            (rgb.r * 255.0).round() as u8,
            (rgb.g * 255.0).round() as u8,
            (rgb.b * 255.0).round() as u8,
        ],
    })
}

/// One set of highlight boxes drawn over a page, with their colour.
struct HighlightLayer<'a> {
    rects: &'a [[f32; 4]],
    color: gpui::Hsla,
}

/// One rendered page scaled to the viewer's zoom.
fn page_image_element(
    image: &Arc<RenderImage>,
    width: f32,
    height: f32,
    zoom: f32,
    layers: &[HighlightLayer<'_>],
) -> AnyElement {
    let mut page = div()
        .relative()
        .w(px(width * zoom))
        .h(px(height * zoom))
        .rounded(px(RADIUS_S))
        .overflow_hidden()
        .bg(gpui::white())
        .child(img(ImageSource::Render(image.clone())).size_full());
    for layer in layers {
        for [left, top, right, bottom] in layer.rects {
            page = page.child(
                div()
                    .absolute()
                    .left(px(left * zoom))
                    .top(px(top * zoom))
                    .w(px(((right - left) * zoom).max(1.0)))
                    .h(px(((bottom - top) * zoom).max(1.0)))
                    .bg(layer.color),
            );
        }
    }
    page.into_any_element()
}

/// The highlight boxes for `selection` on `page`, in page points.
fn selection_rects(document: &Document, page: usize, selection: Selection) -> Vec<[f32; 4]> {
    let Some(items) = document.text_items(page) else {
        return Vec::new();
    };
    selection_rects_from_items(&items, selection)
}

/// The highlight boxes for `selection` among `items`, in page points.
fn selection_rects_from_items(items: &[TextItem], selection: Selection) -> Vec<[f32; 4]> {
    let Some((start, end)) = resolve_selection(items, 0, selection) else {
        return Vec::new();
    };
    let mut rects = Vec::new();
    for (index, from, to) in page_ranges(items, 0, start, end) {
        let Some(item) = items.get(index) else {
            continue;
        };
        let Some((left, right)) = item.span(from, to) else {
            continue;
        };
        let bounds = item.bounds();
        rects.push([left, bounds[1], right, bounds[3]]);
    }
    rects
}

/// Wraps a rasterized page as a GPUI texture, swapping RGBA to the BGRA the
/// renderer expects.
fn bitmap_to_image(bitmap: Bitmap) -> Result<Arc<RenderImage>, String> {
    let mut bgra = bitmap.rgba;
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bgra)
        .ok_or_else(|| "the rasterized page has inconsistent dimensions".to_owned())?;
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn resolve_path(path: &Path, vault_root: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        vault_root.join(path)
    }
}

/// The current time in Unix milliseconds.
fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// The viewer selection a stored annotation selection names.
fn rich_selection(selection: PdfSelection) -> Selection {
    Selection {
        start_item: selection.start_item,
        start_offset: selection.start_offset,
        end_item: selection.end_item,
        end_offset: selection.end_offset,
    }
}

/// The stored form of a viewer selection.
fn stored_selection(selection: Selection) -> PdfSelection {
    PdfSelection {
        start_item: selection.start_item,
        start_offset: selection.start_offset,
        end_item: selection.end_item,
        end_offset: selection.end_offset,
    }
}

/// Every PDF embed target in a parsed note, in render order.
///
/// A caller with an [`App`] uses this to create the [`PdfEmbedView`] entities
/// before rendering, because [`crate::preview::EmbedResolver`] cannot create
/// entities itself.
#[must_use]
pub fn collect_pdf_targets(parsed: &ParsedMarkdown) -> Vec<String> {
    fn inlines(inlines: &[InlineSpan], out: &mut Vec<String>) {
        for inline in inlines {
            if let InlineSpan::Embed(embed) = inline
                && is_pdf(&embed.target)
            {
                out.push(embed.target.clone());
            }
        }
    }

    fn walk(nodes: &[MarkdownBlock], out: &mut Vec<String>) {
        for block in nodes {
            match block {
                MarkdownBlock::Embed(embed) => {
                    if is_pdf(&embed.target) {
                        out.push(embed.target.clone());
                    }
                }
                MarkdownBlock::Heading { inlines: spans, .. }
                | MarkdownBlock::Blockquote { inlines: spans, .. }
                | MarkdownBlock::Paragraph { inlines: spans } => inlines(spans, out),
                MarkdownBlock::CalloutHeading { title, .. } => inlines(title, out),
                MarkdownBlock::Callout { blocks: nested, .. } => walk(nested, out),
                MarkdownBlock::List { items } => {
                    for item in items {
                        inlines(&item.inlines, out);
                    }
                }
                MarkdownBlock::Table { header, rows, .. } => {
                    for cell in header {
                        inlines(cell, out);
                    }
                    for row in rows {
                        for cell in row {
                            inlines(cell, out);
                        }
                    }
                }
                MarkdownBlock::Footnotes { notes } => {
                    for note in notes {
                        walk(&note.blocks, out);
                    }
                }
                MarkdownBlock::Details {
                    summary, blocks, ..
                } => {
                    inlines(summary, out);
                    walk(blocks, out);
                }
                MarkdownBlock::HtmlBlock { blocks } => walk(blocks, out),
                MarkdownBlock::HtmlTable { caption, rows } => {
                    if let Some(caption) = caption {
                        inlines(caption, out);
                    }
                    for row in rows {
                        for cell in &row.cells {
                            inlines(&cell.inlines, out);
                        }
                    }
                }
                MarkdownBlock::Blank
                | MarkdownBlock::HorizontalRule
                | MarkdownBlock::Math { .. }
                | MarkdownBlock::Preformatted { .. }
                | MarkdownBlock::CodeBlock { .. } => {}
            }
        }
    }

    let mut out = Vec::new();
    walk(parsed.blocks(), &mut out);
    out
}
