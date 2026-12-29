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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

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

/// Smallest logical zoom for the viewer, as a share of one pixel per point.
const MIN_ZOOM: f32 = 0.25;
/// Largest logical zoom for the viewer.
const MAX_ZOOM: f32 = 5.0;
/// One click of the zoom buttons.
const ZOOM_STEP: f32 = 1.25;
/// Logical pixels per point of an inline embed page that fits its limits. The
/// bitmap is this, or less for a large page, times the window's scale factor.
const EMBED_SCALE: f32 = 1.5;
/// Pixels per logical pixel [`PdfEmbedView`] rasterizes at: it renders before
/// it knows its window.
const EMBED_VIEW_DEVICE_SCALE: f32 = 2.0;
/// Widest an inline embed is rasterized for, in logical pixels.
const EMBED_MAX_WIDTH: f32 = 1200.0;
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
/// Tallest an inline embed may draw, matching the reading view's image cap.
const EMBED_MAX_HEIGHT: f32 = 420.0;
/// Rendered embed pages kept for reuse. A long note with many embeds must not
/// grow the cache without limit; a page still painting is never evicted.
const MAX_EMBED_CACHE: usize = 24;
/// Bytes of embed pages kept at once, on screen or not.
const MAX_EMBED_BYTES: usize = 256 << 20;
/// How often a painted embed compares its file with the one it was drawn from.
const EMBED_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// The embed card for a page that does not fit [`MAX_EMBED_BYTES`].
const EMBED_OVER_BUDGET: &str = "too many PDF pages on screen";

/// How long ago a page may have been drawn and still count as on screen.
const EMBED_IN_USE: Duration = Duration::from_secs(10);
/// Above this lightness the page keeps its white ground and is not recoloured.
const DARK_THEME_THRESHOLD: f32 = 0.5;
/// Shown when a render outlives [`RENDER_DEADLINE`]; the slot stays busy
/// until the rasterizer really returns.
const RENDER_TIMEOUT: &str = "This page took too long to render";
/// Shown when the rasterizer gives up on a page.
const RENDER_FAILED: &str = "This page could not be rendered";
/// The embed card's lowercase rendering failure.
const EMBED_RENDER_FAILED: &str = "this page could not be rendered";
/// The embed card's lowercase deadline message.
const EMBED_RENDER_TIMEOUT: &str = "this page took too long to render";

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

/// Cache key for one embedded page: the resolved file plus the original
/// target, so `#page=2` and `#page=3` of one file do not collide.
#[must_use]
pub fn embed_key(path: &Path, target: &str) -> String {
    format!("{}\u{1}{target}", path.display())
}

/// The file an embed was drawn from: its path, modification time and length,
/// or `None` when the name did not resolve to a readable file.
type Stamp = Option<(PathBuf, Option<SystemTime>, u64)>;

fn stamp_path(path: PathBuf) -> Stamp {
    let metadata = std::fs::metadata(&path).ok()?;
    Some((path, metadata.modified().ok(), metadata.len()))
}

/// One embedded page cached across repaints, so every frame does not reparse
/// the file and a second embed of the same page is free.
struct CachedEmbed {
    /// When a view last asked for the page.
    used: Instant,
    page: usize,
    size: Option<PageSize>,
    image: Option<Arc<RenderImage>>,
    error: Option<String>,
    loading: bool,
    /// Identifies the current load, so an older completion or deadline cannot
    /// touch a newer load of the same page.
    attempt: u64,
    /// The file `image` or `error` came from.
    stamp: Stamp,
    /// When the file was last compared with `stamp`.
    checked: Instant,
    checking: bool,
    /// The file changed since `image` was drawn.
    stale: bool,
    /// The window scale factor `image` was drawn for, as `f32` bits.
    device_scale: u32,
    /// The bytes of a page that did not fit, retried once they do.
    refused: Option<usize>,
}

impl CachedEmbed {
    fn new(page: usize, now: Instant) -> Self {
        Self {
            used: now,
            page,
            size: None,
            image: None,
            error: None,
            loading: false,
            attempt: 0,
            stamp: None,
            checked: now,
            checking: false,
            stale: false,
            device_scale: 0,
            refused: None,
        }
    }
}

/// Where an embedded page comes from: an already-resolved file or a vault and
/// the link body as written, which may be a bare file name in a subfolder.
#[derive(Clone)]
enum EmbedSource {
    File(PathBuf),
    Vault { root: PathBuf, name: String },
}

impl EmbedSource {
    fn base_key(&self, target: &str, theming: Option<Theming>) -> String {
        let location = match self {
            Self::File(path) => path.display().to_string(),
            Self::Vault { root, .. } => root.display().to_string(),
        };
        let ground = theming.map(|theming| theming.background);
        format!("{location}\u{1}{target}\u{1}{ground:?}")
    }

    /// The file as it is now. The path found last time is looked at first, so
    /// a bare name does not walk the vault on every check.
    fn stamp(&self, last: &Stamp) -> Stamp {
        last.as_ref()
            .and_then(|(path, ..)| stamp_path(path.clone()))
            .or_else(|| self.resolve().ok().and_then(stamp_path))
    }

    fn resolve(&self) -> Result<PathBuf, String> {
        match self {
            Self::File(path) => Ok(path.clone()),
            Self::Vault { root, name } => resolve_in_vault(root, name)
                .ok_or_else(|| format!("could not find {name} in the vault")),
        }
    }
}

/// Takes `image` out and frees its texture in every window. Dropping the last
/// reference alone would leave the texture on the GPU.
fn release_image(image: &mut Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(image) = image.take() {
        #[cfg(test)]
        tests::RELEASED.with_borrow_mut(|released| released.push(image.id));
        cx.drop_image(image, None);
    }
}

fn image_bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

/// The bytes of every cached page but `except`.
fn cached_bytes(cache: &HashMap<String, CachedEmbed>, except: &str) -> usize {
    cache
        .iter()
        .filter(|(key, _)| key.as_str() != except)
        .filter_map(|(_, entry)| entry.image.as_deref())
        .map(image_bytes)
        .sum()
}

/// Drops the entry unused for longest among those not on screen and matching
/// `wanted`. Its bitmap goes to `dropped`, to be released from the GPU too.
fn evict_idle(
    cache: &mut HashMap<String, CachedEmbed>,
    now: Instant,
    dropped: &mut Vec<Arc<RenderImage>>,
    wanted: impl Fn(&str, &CachedEmbed) -> bool,
) -> bool {
    let oldest = cache
        .iter()
        .filter(|(key, entry)| {
            !entry.loading
                && now.saturating_duration_since(entry.used) > EMBED_IN_USE
                && wanted(key, entry)
        })
        .min_by_key(|(_, entry)| entry.used)
        .map(|(key, _)| key.clone());
    let Some(entry) = oldest.and_then(|key| cache.remove(&key)) else {
        return false;
    };
    dropped.extend(entry.image);
    true
}

/// Makes room for one more page by dropping the one unused for longest. Pages
/// on screen stay even past the limit: dropping one would render it again on
/// the next frame, forever.
fn evict_embed(
    cache: &mut HashMap<String, CachedEmbed>,
    now: Instant,
    dropped: &mut Vec<Arc<RenderImage>>,
) {
    if cache.len() >= MAX_EMBED_CACHE {
        evict_idle(cache, now, dropped, |_, _| true);
    }
}

fn embed_cache() -> &'static Mutex<HashMap<String, CachedEmbed>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedEmbed>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Marks `key` loading and returns its attempt number, or `None` when the
/// cached page is current, a load is already running, or the file as it is
/// now has failed or does not fit.
fn begin_embed(
    cache: &mut HashMap<String, CachedEmbed>,
    key: &str,
    page: usize,
    device_scale: u32,
    now: Instant,
    dropped: &mut Vec<Arc<RenderImage>>,
) -> Option<u64> {
    if !cache.contains_key(key) {
        evict_embed(cache, now, dropped);
    }
    let others = cached_bytes(cache, key);
    let entry = cache
        .entry(key.to_owned())
        .or_insert_with(|| CachedEmbed::new(page, now));
    entry.used = now;
    // A sharper bitmap than asked for serves too, so two windows of different
    // scale factors do not render over each other.
    let current = entry.image.is_some()
        && !entry.stale
        && f32::from_bits(entry.device_scale) >= f32::from_bits(device_scale);
    let over_budget = entry
        .refused
        .is_some_and(|bytes| others.saturating_add(bytes) > MAX_EMBED_BYTES);
    if entry.loading || entry.error.is_some() || current || over_budget {
        return None;
    }
    entry.attempt = entry.attempt.wrapping_add(1);
    entry.loading = true;
    entry.stale = false;
    entry.refused = None;
    entry.device_scale = device_scale;
    Some(entry.attempt)
}

/// Records the real end of `attempt`; stale attempts are ignored. Returns
/// whether the cache changed.
fn finish_embed(
    cache: &mut HashMap<String, CachedEmbed>,
    key: &str,
    attempt: u64,
    stamp: Stamp,
    loaded: Result<LoadedEmbed, String>,
    now: Instant,
    dropped: &mut Vec<Arc<RenderImage>>,
) -> bool {
    if !cache
        .get(key)
        .is_some_and(|entry| entry.loading && entry.attempt == attempt)
    {
        return false;
    }
    let bytes = loaded
        .as_ref()
        .ok()
        .and_then(|loaded| loaded.image.as_deref())
        .map_or(0, image_bytes);
    while cached_bytes(cache, key).saturating_add(bytes) > MAX_EMBED_BYTES
        && evict_idle(cache, now, dropped, |other, entry| {
            other != key && entry.image.is_some()
        })
    {}
    let fits = cached_bytes(cache, key).saturating_add(bytes) <= MAX_EMBED_BYTES;
    let Some(entry) = cache.get_mut(key) else {
        return false;
    };
    dropped.extend(entry.image.take());
    entry.error = None;
    match loaded {
        Ok(loaded) => {
            entry.page = loaded.page;
            entry.size = loaded.size;
            if loaded.image.is_none() {
                entry.error = Some(EMBED_RENDER_FAILED.to_owned());
            } else if fits {
                entry.image = loaded.image;
            } else {
                entry.refused = Some(bytes);
            }
        }
        Err(message) => entry.error = Some(message),
    }
    entry.stamp = stamp;
    entry.checked = now;
    entry.loading = false;
    true
}

/// Claims the next look at the file behind `key`: how long to wait before it
/// and what the file was, or `None` while one is pending or nothing is shown.
fn begin_check(
    cache: &mut HashMap<String, CachedEmbed>,
    key: &str,
    now: Instant,
) -> Option<(Duration, Stamp)> {
    let entry = cache.get_mut(key)?;
    let settled = entry.image.is_some() || entry.error.is_some() || entry.refused.is_some();
    if entry.checking || entry.loading || !settled {
        return None;
    }
    entry.checking = true;
    let wait = (entry.checked + EMBED_CHECK_INTERVAL).saturating_duration_since(now);
    Some((wait, entry.stamp.clone()))
}

/// Records a look at the file. A changed file clears the error and marks the
/// page for another render; returns whether it did.
fn finish_check(
    cache: &mut HashMap<String, CachedEmbed>,
    key: &str,
    stamp: &Stamp,
    now: Instant,
) -> bool {
    let Some(entry) = cache.get_mut(key) else {
        return false;
    };
    entry.checking = false;
    entry.checked = now;
    if entry.loading || entry.stamp == *stamp {
        return false;
    }
    entry.stale = true;
    entry.error = None;
    entry.refused = None;
    true
}

/// Shows the deadline error for a load that is still running. The slot stays
/// busy: hayro cannot be stopped, and only [`finish_embed`] frees `loading`.
fn timeout_embed(cache: &mut HashMap<String, CachedEmbed>, key: &str, attempt: u64) -> bool {
    let Some(entry) = cache.get_mut(key) else {
        return false;
    };
    if !entry.loading || entry.attempt != attempt || entry.error.is_some() {
        return false;
    }
    entry.error = Some(EMBED_RENDER_TIMEOUT.to_owned());
    true
}

/// Renders `![[path#page=N]]` for a resolver that cannot create entities.
///
/// The first paint shows a placeholder and starts the raster on GPUI's
/// background executor; the cache then asks GPUI to repaint once the page is
/// ready. This keeps [`crate::preview::EmbedResolver::render_pdf_embed`] free
/// of `App` access while still doing no file access on the UI thread.
#[must_use]
pub fn embed_element(path: PathBuf, target: &str, theme: Theme) -> AnyElement {
    embed_view(EmbedSource::File(path), target, theme)
}

/// Renders `![[document.pdf#page=N]]` from a vault, resolving a bare file name
/// against the vault tree on the background thread.
#[must_use]
pub fn embed_in_vault(root: PathBuf, target: &str, theme: Theme) -> AnyElement {
    let name = target.split('#').next().unwrap_or(target).trim().to_owned();
    embed_view(EmbedSource::Vault { root, name }, target, theme)
}

/// A request for one embedded page, as the frame that paints it sees it.
#[derive(Clone)]
struct EmbedRequest {
    key: String,
    source: EmbedSource,
    page: usize,
    /// The tallest it may draw, in logical pixels.
    height: f32,
    theming: Option<Theming>,
}

fn embed_view(source: EmbedSource, target: &str, theme: Theme) -> AnyElement {
    let theming = theming_for(&theme);
    let subpath = target.split_once('#').map_or("", |(_, subpath)| subpath);
    let parsed = parse_subpath(subpath);
    let request = EmbedRequest {
        key: source.base_key(target, theming),
        source,
        page: parsed.page.unwrap_or(0),
        height: parsed
            .height
            .unwrap_or(EMBED_MAX_HEIGHT)
            .min(EMBED_MAX_HEIGHT),
        theming,
    };
    let (page, height) = (request.page, request.height);
    let snapshot = embed_cache().lock().ok().and_then(|mut cache| {
        cache.get_mut(&request.key).map(|entry| {
            entry.used = Instant::now();
            let refused = entry.refused.map(|_| EMBED_OVER_BUDGET.to_owned());
            (
                entry.page,
                entry.size,
                entry.image.clone(),
                entry.error.clone().or(refused),
            )
        })
    });
    let card = match snapshot {
        Some((page, size, Some(image), _)) => embed_card(theme, &image, page, size, height),
        Some((page, _, _, Some(error))) => div()
            .my(px(6.0))
            .child(embed_message(
                theme,
                format!("PDF page {}: {error}", page + 1),
                height,
            ))
            .into_any_element(),
        _ => div()
            .my(px(6.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .items_start()
            .min_h(px(120.0))
            .child(embed_message(
                theme,
                "Rendering PDF page…".to_owned(),
                height,
            ))
            .child(
                div()
                    .text_size(px(FONT_UI_SMALLER))
                    .text_color(theme.muted)
                    .child(SharedString::from(format!("PDF page {}", page + 1))),
            )
            .into_any_element(),
    };
    // Loading and file checks need the window, which only painting has.
    let driver = canvas(
        move |_, window, cx| drive_embed(&request, window, cx),
        |_, (), _, _| {},
    )
    .absolute()
    .size_0();
    div()
        .relative()
        .child(card)
        .child(driver)
        .into_any_element()
}

/// Starts whatever the painted embed is missing: its render, or a look at
/// whether its file changed.
fn drive_embed(request: &EmbedRequest, window: &mut Window, cx: &mut App) {
    let device_scale = window.scale_factor().clamp(1.0, 4.0);
    let now = Instant::now();
    let mut dropped = Vec::new();
    let (attempt, check) = embed_cache()
        .lock()
        .ok()
        .map(|mut cache| {
            let attempt = begin_embed(
                &mut cache,
                &request.key,
                request.page,
                device_scale.to_bits(),
                now,
                &mut dropped,
            );
            (attempt, begin_check(&mut cache, &request.key, now))
        })
        .unwrap_or_default();
    for image in dropped {
        cx.drop_image(image, Some(&mut *window));
    }
    let view = window.current_view();

    if let Some((wait, last)) = check {
        let key = request.key.clone();
        let source = request.source.clone();
        window
            .spawn(cx, async move |cx| {
                cx.background_executor().timer(wait).await;
                let stamp = cx
                    .background_spawn(async move { source.stamp(&last) })
                    .await;
                let changed = embed_cache()
                    .lock()
                    .is_ok_and(|mut cache| finish_check(&mut cache, &key, &stamp, Instant::now()));
                if changed {
                    cx.update(|_, cx| cx.notify(view)).ok();
                }
            })
            .detach();
    }

    let Some(attempt) = attempt else {
        return;
    };
    let key = request.key.clone();
    let EmbedRequest {
        source,
        page,
        height,
        theming,
        ..
    } = request.clone();
    window
        .spawn(cx, async move |cx| {
            let (stamp, loaded) = cx
                .background_spawn(
                    async move { load_embed(source, page, height, device_scale, theming) },
                )
                .await;
            let mut dropped = Vec::new();
            let _ = embed_cache().lock().is_ok_and(|mut cache| {
                finish_embed(
                    &mut cache,
                    &key,
                    attempt,
                    stamp,
                    loaded,
                    Instant::now(),
                    &mut dropped,
                )
            });
            cx.update(|window, cx| {
                for image in dropped {
                    cx.drop_image(image, Some(&mut *window));
                }
                cx.notify(view);
            })
            .ok();
        })
        .detach();

    let key = request.key.clone();
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(RENDER_DEADLINE).await;
            let timed_out = embed_cache()
                .lock()
                .is_ok_and(|mut cache| timeout_embed(&mut cache, &key, attempt));
            if timed_out {
                cx.update(|_, cx| cx.notify(view)).ok();
            }
        })
        .detach();
}

/// Logical pixels per point that keep a page within the embed's height and
/// width, without enlarging past [`EMBED_SCALE`].
fn embed_scale(size: PageSize, height: f32) -> f32 {
    EMBED_SCALE
        .min(height / size.height.max(1.0))
        .min(EMBED_MAX_WIDTH / size.width.max(1.0))
}

fn embed_card(
    theme: Theme,
    image: &Arc<RenderImage>,
    page: usize,
    size: Option<PageSize>,
    height: f32,
) -> AnyElement {
    let shown = size.map_or(height, |size| size.height * embed_scale(size, height));
    let caption = size.map_or_else(
        || format!("PDF page {}", page + 1),
        |size| {
            format!(
                "PDF page {} · {} × {} pt",
                page + 1,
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
                    .max_h(px(shown)),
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

fn embed_message(theme: Theme, message: String, height: f32) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .min_h(px(120.0))
        .max_h(px(height))
        .rounded(px(RADIUS_S))
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel_alt.opacity(0.5))
        .text_size(px(FONT_UI_SMALLER))
        .text_color(theme.muted)
        .child(SharedString::from(message))
        .into_any_element()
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
        self.annotation_error = None;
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
    fn write_annotations(&mut self) {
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

struct LoadedEmbed {
    page: usize,
    size: Option<PageSize>,
    image: Option<Arc<RenderImage>>,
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

fn load_embed(
    source: EmbedSource,
    page: usize,
    height: f32,
    device_scale: f32,
    theming: Option<Theming>,
) -> (Stamp, Result<LoadedEmbed, String>) {
    let path = match source.resolve() {
        Ok(path) => path,
        Err(message) => return (None, Err(message)),
    };
    // Taken before reading, so a write during the render is seen next check.
    let stamp = stamp_path(path.clone());
    let loaded = render_embed(&path, page, height, device_scale, theming);
    (stamp, loaded)
}

fn render_embed(
    path: &Path,
    page: usize,
    height: f32,
    device_scale: f32,
    theming: Option<Theming>,
) -> Result<LoadedEmbed, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let document = Document::open(bytes).map_err(|error| format!("{}: {error}", path.display()))?;
    let page = page.min(document.page_count().saturating_sub(1));
    let size = document.page_size(page);
    let image = size.and_then(|size| {
        let scale = embed_scale(size, height) * device_scale;
        let bitmap = document.render_with(page, scale, theming)?;
        bitmap_to_image(bitmap).ok()
    });
    Ok(LoadedEmbed { page, size, image })
}

/// The most entries a vault-wide bare-name lookup will inspect before giving
/// up. An embed resolves to the exact path when one is written, so the walk is
/// only for `![[name.pdf]]`-style links.
const MAX_VAULT_SCAN: usize = 20_000;

/// Resolves `name` against `root`: an exact vault-relative path first, then a
/// bounded walk for a bare file name in a subfolder.
fn resolve_in_vault(root: &Path, name: &str) -> Option<PathBuf> {
    let name = name.trim_start_matches('/');
    if name.is_empty() {
        return None;
    }
    if let Some(direct) = crate::vault_files::resolve(root, Path::new(name))
        && direct.is_file()
    {
        return Some(direct);
    }
    if name.contains('/') {
        return None;
    }
    let wanted = Path::new(name).file_name()?.to_string_lossy().into_owned();
    let mut stack = vec![root.to_path_buf()];
    let mut budget = MAX_VAULT_SCAN;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            budget = budget.checked_sub(1)?;
            let path = entry.path();
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            if file_name.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let Some(is_dir) = crate::vault_files::scan_entry_is_dir(root, &path, file_type) else {
                continue;
            };
            if is_dir {
                stack.push(path);
            } else if file_name.eq_ignore_ascii_case(&wanted) {
                return Some(path);
            }
        }
    }
    None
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

#[cfg(test)]
mod tests {
    #![allow(
        clippy::assert_is_empty,
        clippy::indexing_slicing,
        clippy::redundant_closure_for_method_calls,
        reason = "tests index fixed fixtures and assert on small collections"
    )]

    use super::{
        Document, LoadFailure, PdfView, collect_pdf_targets, embed_key, find_in_document, handles,
        is_pdf, load_document, resolve_in_vault, selection_rects, theming_for,
    };
    use crate::preview::parse_markdown;
    use crate::theme::Theme;
    use std::cell::RefCell;
    use std::path::Path;

    thread_local! {
        /// The images [`super::release_image`] freed.
        pub(super) static RELEASED: RefCell<Vec<gpui::ImageId>> = const { RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_page_on_screen_is_never_dropped_for_another() {
        use std::collections::HashMap;
        use std::time::{Duration, Instant};

        let entry = |used: Instant| super::CachedEmbed::new(0, used);
        let start = Instant::now();
        let later = start + Duration::from_mins(1);
        let mut cache: HashMap<String, super::CachedEmbed> = (0..super::MAX_EMBED_CACHE)
            .map(|index| (index.to_string(), entry(later)))
            .collect();
        super::evict_embed(&mut cache, later, &mut Vec::new());
        assert_eq!(cache.len(), super::MAX_EMBED_CACHE);

        cache.insert("old".to_owned(), entry(start));
        cache.insert("older".to_owned(), entry(start));
        super::evict_embed(&mut cache, later, &mut Vec::new());
        assert_eq!(cache.len(), super::MAX_EMBED_CACHE + 1);
        assert_eq!(cache.keys().filter(|key| key.starts_with("old")).count(), 1);
    }

    fn blank_image(side: u32) -> std::sync::Arc<gpui::RenderImage> {
        std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(side, side),
        )]))
    }

    #[test]
    fn the_embed_cache_is_bounded_by_bytes() {
        use std::collections::HashMap;
        use std::time::{Duration, Instant};

        let start = Instant::now();
        let later = start + Duration::from_mins(1);
        // Sixteen MiB each: sixteen fill the budget.
        let image = blank_image(2048);
        let full = super::MAX_EMBED_BYTES / super::image_bytes(&image);
        let mut cache = HashMap::new();
        let mut dropped = Vec::new();
        let load = |cache: &mut HashMap<String, super::CachedEmbed>,
                    key: &str,
                    now: Instant,
                    dropped: &mut Vec<std::sync::Arc<gpui::RenderImage>>| {
            let attempt = super::begin_embed(cache, key, 0, 1, now, dropped)?;
            let loaded = super::LoadedEmbed {
                page: 0,
                size: None,
                image: Some(image.clone()),
            };
            assert!(super::finish_embed(
                cache,
                key,
                attempt,
                None,
                Ok(loaded),
                now,
                dropped
            ));
            Some(())
        };
        for index in 0..=full {
            load(&mut cache, &index.to_string(), start, &mut dropped);
        }
        let last = full.to_string();
        assert!(super::cached_bytes(&cache, "") <= super::MAX_EMBED_BYTES);
        assert!(cache[&last].refused.is_some(), "all others are on screen");
        assert_eq!(
            load(&mut cache, &last, start, &mut dropped),
            None,
            "a refused page is not rendered again while it cannot fit"
        );
        assert!(dropped.is_empty());

        // Once the others are off screen, one makes way.
        assert!(load(&mut cache, "new", later, &mut dropped).is_some());
        assert!(cache["new"].image.is_some());
        assert_eq!(dropped.len(), 1, "its texture is released");
        assert!(super::cached_bytes(&cache, "") <= super::MAX_EMBED_BYTES);
    }

    #[test]
    fn a_changed_file_replaces_the_cached_page_or_error() {
        use std::collections::HashMap;
        use std::time::Instant;

        let path = std::env::temp_dir().join(format!(
            "painit-pdf-stamp-{}-{}.pdf",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_file(&path);
        let source = super::EmbedSource::File(path.clone());
        let now = Instant::now();
        let mut cache = HashMap::new();
        let mut dropped = Vec::new();
        let attempt = super::begin_embed(&mut cache, "k", 0, 1, now, &mut dropped).unwrap();
        let (stamp, loaded) = super::load_embed(source.clone(), 0, 420.0, 1.0, None);
        assert!(loaded.is_err(), "the file is not there yet");
        super::finish_embed(&mut cache, "k", attempt, stamp, loaded, now, &mut dropped);

        let (_, last) = super::begin_check(&mut cache, "k", now).unwrap();
        assert!(super::begin_check(&mut cache, "k", now).is_none());
        assert!(!super::finish_check(
            &mut cache,
            "k",
            &source.stamp(&last),
            now
        ));
        assert!(cache["k"].error.is_some(), "nothing changed");

        std::fs::copy(pages_fixture(), &path).unwrap();
        let (_, last) = super::begin_check(&mut cache, "k", now).unwrap();
        assert!(super::finish_check(
            &mut cache,
            "k",
            &source.stamp(&last),
            now
        ));
        assert!(cache["k"].error.is_none());
        let attempt = super::begin_embed(&mut cache, "k", 0, 1, now, &mut dropped).unwrap();
        let (stamp, loaded) = super::load_embed(source.clone(), 0, 420.0, 1.0, None);
        super::finish_embed(&mut cache, "k", attempt, stamp, loaded, now, &mut dropped);
        assert!(cache["k"].image.is_some());

        std::fs::write(&path, b"replaced").unwrap();
        let (_, last) = super::begin_check(&mut cache, "k", now).unwrap();
        assert!(super::finish_check(
            &mut cache,
            "k",
            &source.stamp(&last),
            now
        ));
        assert!(super::begin_embed(&mut cache, "k", 0, 1, now, &mut dropped).is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn only_a_sharper_screen_renders_an_embed_again() {
        use std::collections::HashMap;
        use std::time::Instant;

        let now = Instant::now();
        let mut cache = HashMap::new();
        let mut dropped = Vec::new();
        let scale = |scale: f32| scale.to_bits();
        let attempt =
            super::begin_embed(&mut cache, "k", 0, scale(1.5), now, &mut dropped).unwrap();
        let loaded = super::LoadedEmbed {
            page: 0,
            size: None,
            image: Some(blank_image(1)),
        };
        super::finish_embed(
            &mut cache,
            "k",
            attempt,
            None,
            Ok(loaded),
            now,
            &mut dropped,
        );
        for lower in [1.0, 1.5] {
            let again = super::begin_embed(&mut cache, "k", 0, scale(lower), now, &mut dropped);
            assert_eq!(again, None, "{lower}");
        }
        assert!(super::begin_embed(&mut cache, "k", 0, scale(2.0), now, &mut dropped).is_some());
    }

    #[test]
    fn an_embed_is_rasterized_for_its_displayed_size() {
        let source = super::EmbedSource::File(pages_fixture());
        let pixel_height = |height, device_scale| {
            let (_, loaded) = super::load_embed(source.clone(), 0, height, device_scale, None);
            let image = loaded.unwrap().image.unwrap();
            image.size(0).height.0
        };
        // A4 is 842 pt tall: at most one row of rounding over the box.
        assert!((420..=421).contains(&pixel_height(420.0, 1.0)));
        assert!((840..=841).contains(&pixel_height(420.0, 2.0)));
        assert!((200..=201).contains(&pixel_height(200.0, 1.0)));
    }

    #[test]
    fn embed_keys_keep_the_ground_colour_distinct() {
        let source = super::EmbedSource::File(pages_fixture());
        let ground = |background| Some(painit_rich::pdf::Theming { background });
        assert_ne!(
            source.base_key("a.pdf", ground([0; 3])),
            source.base_key("a.pdf", ground([40; 3]))
        );
        assert_ne!(
            source.base_key("a.pdf", ground([0; 3])),
            source.base_key("a.pdf", None)
        );
    }

    #[gpui::test]
    fn a_painted_embed_notices_its_file_appearing(cx: &mut gpui::TestAppContext) {
        struct Note(std::path::PathBuf);
        impl gpui::Render for Note {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                super::embed_in_vault(self.0.clone(), "late.pdf", Theme::default())
            }
        }

        let root =
            std::env::temp_dir().join(format!("painit-pdf-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let key = super::EmbedSource::Vault {
            root: root.clone(),
            name: "late.pdf".to_owned(),
        }
        .base_key("late.pdf", theming_for(&Theme::default()));
        let shown = |key: &str| {
            let cache = super::embed_cache().lock().unwrap();
            cache
                .get(key)
                .map(|entry| (entry.image.is_some(), entry.error.is_some()))
        };

        let (view, cx) = cx.add_window_view(|_, _| Note(root.clone()));
        cx.run_until_parked();
        assert_eq!(shown(&key), Some((false, true)));

        std::fs::copy(pages_fixture(), root.join("late.pdf")).unwrap();
        view.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        cx.executor().advance_clock(super::EMBED_CHECK_INTERVAL * 2);
        cx.run_until_parked();
        assert_eq!(shown(&key), Some((true, false)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn a_theme_change_discards_the_render_in_flight(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(!view.outline.is_empty(), "the outline follows the page");
        });
        let mut theme = Theme::default();
        theme.background.l = 0.3;
        view.update(cx, |view, cx| {
            view.ensure_render(1.0, cx);
            view.set_theme(theme, cx);
            view.ensure_render(1.0, cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.rendered_key.map(|key| key.theming),
                Some(theming_for(&theme))
            );
        });
    }

    #[test]
    fn pdf_extensions_are_case_insensitive() {
        assert!(handles(Path::new("papers/report.pdf")));
        assert!(handles(Path::new("papers/report.PDF")));
        assert!(!handles(Path::new("papers/report.md")));
        assert!(!handles(Path::new("papers/report")));
    }

    #[test]
    fn subpaths_do_not_change_the_extension_check() {
        assert!(is_pdf("report.pdf#page=3"));
        assert!(is_pdf("report.PDF#page=3&height=400"));
        assert!(!is_pdf("report.md#page=3"));
        assert!(!is_pdf("#page=3"));
    }

    #[test]
    fn embed_keys_keep_the_page_distinct() {
        assert_ne!(
            embed_key(Path::new("/vault/a.pdf"), "a.pdf#page=1"),
            embed_key(Path::new("/vault/a.pdf"), "a.pdf#page=2")
        );
    }

    #[test]
    fn every_pdf_embed_is_collected_in_render_order() {
        let parsed = parse_markdown(
            "![[papers/a.pdf#page=2]]\n\nInline ![[b.PDF#height=300]] here.\n\n![[note]]\n",
        );
        assert_eq!(
            collect_pdf_targets(&parsed),
            vec![
                "papers/a.pdf#page=2".to_owned(),
                "b.PDF#height=300".to_owned(),
            ]
        );
    }

    #[test]
    fn only_a_dark_ground_recolours_a_page() {
        let light = Theme {
            background: gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.9,
                a: 1.0,
            },
            ..Theme::default()
        };
        assert!(theming_for(&light).is_none());
        let dark = Theme {
            background: gpui::Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.1,
                a: 1.0,
            },
            ..Theme::default()
        };
        assert!(theming_for(&dark).is_some());
    }

    #[test]
    fn a_bare_embed_name_resolves_in_a_subfolder() {
        let root =
            std::env::temp_dir().join(format!("painit-pdf-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("papers")).unwrap();
        std::fs::write(root.join("papers/report.pdf"), b"%PDF-1.4\n").unwrap();
        assert_eq!(
            resolve_in_vault(&root, "report.pdf"),
            Some(root.join("papers/report.pdf"))
        );
        assert_eq!(
            resolve_in_vault(&root, "papers/report.pdf"),
            Some(root.join("papers/report.pdf"))
        );
        assert_eq!(resolve_in_vault(&root, "missing.pdf"), None);

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                root.join("papers/report.pdf"),
                root.join("linked-report.pdf"),
            )
            .unwrap();
            std::os::unix::fs::symlink(root.join("papers"), root.join("linked-papers")).unwrap();
            assert_eq!(
                resolve_in_vault(&root, "linked-report.pdf"),
                Some(root.join("linked-report.pdf")),
                "in-vault symlinked PDF files still resolve"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    fn locked_fixture() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../painit-rich/tests/fixtures/probe-locked-aes.pdf")
    }

    fn pages_fixture() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../painit-rich/tests/fixtures/pages.pdf")
    }

    #[test]
    fn a_locked_pdf_reports_encryption_until_the_password_opens_it() {
        let fixture = locked_fixture();
        assert!(matches!(
            load_document(fixture.clone(), 0, String::new()),
            Err(LoadFailure::Encrypted)
        ));
        assert!(matches!(
            load_document(fixture.clone(), 0, "wrong".to_owned()),
            Err(LoadFailure::Encrypted)
        ));
        assert!(load_document(fixture, 0, "secret".to_owned()).is_ok());
    }

    #[test]
    fn embed_deadline_keeps_the_slot_and_a_late_result_replaces_the_error() {
        use std::collections::HashMap;
        use std::sync::Arc;
        use std::time::Instant;

        let mut cache = HashMap::new();
        let start = Instant::now();
        let mut dropped = Vec::new();
        let attempt = super::begin_embed(&mut cache, "k", 0, 1, start, &mut dropped)
            .expect("first load starts");
        assert_eq!(
            super::begin_embed(&mut cache, "k", 0, 1, start, &mut dropped),
            None,
            "a second request does not start another render"
        );
        assert!(super::timeout_embed(&mut cache, "k", attempt));
        {
            let entry = cache.get("k").expect("entry");
            assert!(entry.loading, "the slot stays busy after the deadline");
            assert_eq!(entry.error.as_deref(), Some(super::EMBED_RENDER_TIMEOUT));
        }
        assert!(
            !super::timeout_embed(&mut cache, "k", attempt),
            "the deadline only shows one error"
        );
        assert!(!super::finish_embed(
            &mut cache,
            "k",
            attempt + 1,
            None,
            Err("stale".to_owned()),
            start,
            &mut dropped
        ));
        let image = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(1, 1),
        )]));
        assert!(super::finish_embed(
            &mut cache,
            "k",
            attempt,
            None,
            Ok(super::LoadedEmbed {
                page: 0,
                size: None,
                image: Some(image),
            }),
            start,
            &mut dropped
        ));
        let entry = cache.get("k").expect("entry");
        assert!(!entry.loading);
        assert!(
            entry.error.is_none(),
            "a late success clears the deadline card"
        );
        assert!(entry.image.is_some());
    }

    #[gpui::test]
    fn a_pdf_view_asks_for_a_password_and_opens_with_the_right_one(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = locked_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.locked, Some(false), "initial ask");
            assert!(view.error.is_none(), "{:?}", view.error);
        });

        view.update(cx, |view, cx| {
            view.password = "wrong".to_owned();
            view.reload(cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.locked, Some(true), "refused password");
            assert!(view.password.is_empty(), "the field clears for a retry");
        });

        view.update(cx, |view, cx| {
            view.password = "secret".to_owned();
            view.reload(cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.locked, None);
            assert!(view.password.is_empty());
            assert!(view.error.is_none(), "{:?}", view.error);
            assert!(view.document.is_some(), "the decrypted document is loaded");
            assert!(view.page_count > 0);
        });
    }

    #[test]
    fn find_counts_and_orders_matches_by_page() {
        let document =
            Document::open(std::fs::read(pages_fixture()).expect("fixture")).expect("open pages");
        assert_eq!(find_in_document(&document, "this is page"), [0, 1, 2, 3, 4]);
        assert_eq!(find_in_document(&document, "page one"), [0]);
        assert!(find_in_document(&document, "missing").is_empty());
        assert!(find_in_document(&document, "").is_empty());
    }

    #[gpui::test]
    fn a_pdf_view_finds_text_and_jumps_between_pages(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert!(view.document.is_some()));

        view.update(cx, |view, cx| {
            view.toggle_find(cx);
            view.find_query = "This is page".to_owned();
            view.spawn_find(cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.find_matches, [0, 1, 2, 3, 4]);
            assert_eq!(view.find_index, 0);
            assert_eq!(view.page, 0);
        });

        view.update(cx, |view, cx| view.next_find_match(cx));
        view.read_with(cx, |view, _| {
            assert_eq!(view.find_index, 1);
            assert_eq!(view.page, 1);
        });
        view.update(cx, |view, cx| view.previous_find_match(cx));
        view.read_with(cx, |view, _| {
            assert_eq!(view.find_index, 0);
            assert_eq!(view.page, 0);
        });
        view.update(cx, |view, cx| view.previous_find_match(cx));
        view.read_with(cx, |view, _| {
            assert_eq!(view.find_index, 4);
            assert_eq!(view.page, 4);
        });

        view.update(cx, |view, cx| {
            view.find_query = "missing".to_owned();
            view.spawn_find(cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(view.find_matches.is_empty());
            assert_eq!(view.find_index, 0);
        });

        view.update(cx, |view, cx| view.close_find(cx));
        view.read_with(cx, |view, _| {
            assert!(!view.find_open);
            assert!(view.find_query.is_empty());
            assert!(view.find_matches.is_empty());
        });
    }

    #[gpui::test]
    fn page_sidebar_renders_thumbnails_and_navigates(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.page_count, 5);
            assert!(!view.pages_open);
            assert!(view.thumbnails.is_empty());
        });

        view.update(cx, |view, cx| view.toggle_pages(cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(view.pages_open);
            assert_eq!(view.thumbnails.len(), 5);
            assert!(view.thumbnails.contains_key(&4));
        });

        view.update(cx, |view, cx| view.goto_page(2, cx));
        view.read_with(cx, |view, _| assert_eq!(view.page, 2));
        view.update(cx, |view, cx| view.toggle_pages(cx));
        view.read_with(cx, |view, _| assert!(!view.pages_open));
    }

    /// A PDF of `count` empty pages.
    fn write_pages(path: &Path, count: usize) {
        use std::fmt::Write as _;

        let mut kids = String::new();
        for page in 0..count {
            let _infallible = write!(kids, "{} 0 R ", page + 3);
        }
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Count {count} /Kids [ {kids}] >>"),
        ];
        objects.extend(vec![
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] >>".to_owned();
            count
        ]);
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for (index, object) in objects.iter().enumerate() {
            let _infallible = writeln!(table, "{:010} 00000 n ", pdf.len());
            let _infallible = write!(pdf, "{} 0 obj\n{object}\nendobj\n", index + 1);
        }
        let start = pdf.len();
        let _infallible = write!(
            pdf,
            "{table}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n",
            objects.len() + 1
        );
        std::fs::write(path, pdf).expect("write pdf");
    }

    #[gpui::test]
    fn a_long_document_keeps_only_the_thumbnails_near_the_visible_ones(
        cx: &mut gpui::TestAppContext,
    ) {
        const PAGES: usize = 400;
        let folder = tempfile::tempdir().expect("folder");
        let path = folder.path().join("long.pdf");
        write_pages(&path, PAGES);
        let root = folder.path().to_path_buf();
        let (view, visual) = cx.add_window_view(|_, cx| PdfView::new(cx, path, root));
        visual.run_until_parked();
        view.update(visual, |view, cx| {
            assert_eq!(view.page_count, PAGES, "{:?}", view.error);
            view.toggle_pages(cx);
        });
        let settle = |visual: &mut gpui::VisualTestContext| {
            for _ in 0..4 {
                view.update(visual, |_, cx| cx.notify());
                visual.run_until_parked();
            }
        };
        settle(visual);
        RELEASED.with_borrow_mut(Vec::clear);
        for page in [150, PAGES - 1, 0] {
            view.update(visual, |view, _| view.pages_scroll.scroll_to_item(page));
            settle(visual);
            view.update(visual, |view, _| {
                assert!(
                    matches!(view.thumbnails.get(&page), Some(Some(_))),
                    "page {page} is shown"
                );
                let kept = view.thumbnails.len();
                assert!(kept < 120, "{kept} thumbnails kept at page {page}");
            });
        }
        let released = RELEASED.with_borrow(Vec::len);
        assert!(released > 50, "{released} textures released");
    }

    #[gpui::test]
    fn replaced_and_closed_pages_release_their_textures(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.set_spread(super::SpreadMode::Odd, cx);
            view.ensure_render(1.0, cx);
            view.toggle_pages(cx);
        });
        cx.run_until_parked();
        let shown = |view: &PdfView| {
            let pages = view.image.iter().chain(&view.second_image);
            let mut ids: Vec<_> = pages
                .chain(view.thumbnails.values().flatten())
                .map(|image| image.id)
                .collect();
            ids.sort_unstable_by_key(|id| id.0);
            ids
        };
        let released = || {
            let mut ids = RELEASED.with_borrow_mut(std::mem::take);
            ids.sort_unstable_by_key(|id| id.0);
            ids
        };
        let first = view.read_with(cx, |view, _| {
            let image = view.image.as_ref().expect("page");
            let second = view.second_image.as_ref().expect("partner");
            [image.id, second.id]
        });
        let _earlier = released();

        // A sharper render replaces both pages.
        view.update(cx, |view, cx| view.ensure_render(2.0, cx));
        cx.run_until_parked();
        assert_eq!(released(), first);

        let last = view.read_with(cx, |view, _| shown(view));
        assert_eq!(last.len(), 7);
        drop(view);
        cx.update(|_| {});
        assert_eq!(released(), last);
    }

    #[test]
    fn spread_rows_pair_pages_by_parity() {
        assert_eq!(
            super::SpreadMode::Single.rows(5),
            [vec![0], vec![1], vec![2], vec![3], vec![4]]
        );
        assert_eq!(
            super::SpreadMode::Odd.rows(5),
            [vec![0, 1], vec![2, 3], vec![4]]
        );
        assert_eq!(
            super::SpreadMode::Even.rows(5),
            [vec![0], vec![1, 2], vec![3, 4]]
        );
        assert!(super::SpreadMode::Single.rows(0).is_empty());
    }

    #[gpui::test]
    fn two_page_spreads_render_partners_and_step_by_row(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();

        view.update(cx, |view, cx| view.set_spread(super::SpreadMode::Odd, cx));
        view.update(cx, |view, cx| view.ensure_render(1.0, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.spread, super::SpreadMode::Odd);
            assert_eq!(view.spread_partner(0), Some(1));
            assert!(view.image.is_some());
            assert!(view.second_image.is_some());
        });

        view.update(cx, |view, cx| view.next_page(cx));
        view.update(cx, |view, cx| view.ensure_render(1.0, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.page, 2);
            assert_eq!(view.spread_partner(2), Some(3));
            assert!(view.image.is_some());
            assert!(view.second_image.is_some());
        });

        view.update(cx, |view, cx| view.set_spread(super::SpreadMode::Even, cx));
        view.update(cx, |view, cx| view.goto_page(0, cx));
        view.update(cx, |view, cx| view.ensure_render(1.0, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.spread_partner(0), None);
            assert!(view.second_image.is_none());
        });

        view.update(cx, |view, cx| view.goto_page(1, cx));
        view.update(cx, |view, cx| view.ensure_render(1.0, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.spread_partner(1), Some(2));
            assert!(view.second_image.is_some());
        });

        view.update(cx, |view, cx| view.cycle_spread(cx));
        view.read_with(cx, |view, _| {
            assert_eq!(view.spread, super::SpreadMode::Single);
        });
    }

    #[test]
    fn selection_rects_cover_selected_text_items() {
        use painit_rich::pdf::Selection;

        let document =
            Document::open(std::fs::read(pages_fixture()).expect("fixture")).expect("open pages");
        let items = document.text_items(0).expect("text items");
        let (index, item) = items
            .iter()
            .enumerate()
            .find(|(_, item)| item.text.contains("This is page one."))
            .expect("page one item");
        let chars: Vec<char> = item.text.chars().collect();
        let start = chars
            .windows(4)
            .position(|window| window == ['p', 'a', 'g', 'e'])
            .expect("word page");
        let selection = Selection {
            start_item: index,
            start_offset: item.utf16_offset(start),
            end_item: index,
            end_offset: item.utf16_offset(start + 4),
        };
        let rects = selection_rects(&document, 0, selection);
        assert_eq!(rects.len(), 1);
        let bounds = item.bounds();
        assert!(rects[0][0] >= bounds[0] && rects[0][2] <= bounds[2]);
        assert!(rects[0][2] > rects[0][0]);
        assert!((rects[0][1] - bounds[1]).abs() < 0.01);
        assert!((rects[0][3] - bounds[3]).abs() < 0.01);

        assert!(
            selection_rects(
                &document,
                0,
                Selection {
                    start_item: 999,
                    start_offset: 0,
                    end_item: 999,
                    end_offset: 4,
                }
            )
            .is_empty()
        );
        assert!(
            selection_rects(
                &document,
                0,
                Selection {
                    start_item: index,
                    start_offset: item.utf16_offset(start + 4),
                    end_item: index,
                    end_offset: item.utf16_offset(start),
                }
            )
            .is_empty()
        );
    }

    #[gpui::test]
    fn a_selection_subpath_marks_text_on_its_page(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        use painit_rich::pdf::Selection;

        let fixture = pages_fixture();
        let document =
            Document::open(std::fs::read(&fixture).expect("fixture")).expect("open pages");
        let items = document.text_items(0).expect("text items");
        let (index, item) = items
            .iter()
            .enumerate()
            .find(|(_, item)| item.text.contains("This is page one."))
            .expect("page one item");
        let chars: Vec<char> = item.text.chars().collect();
        let start = chars
            .windows(4)
            .position(|window| window == ['p', 'a', 'g', 'e'])
            .expect("word page");
        let selection = Selection {
            start_item: index,
            start_offset: item.utf16_offset(start),
            end_item: index,
            end_offset: item.utf16_offset(start + 4),
        };
        let target = format!(
            "{}#page=1&selection={}",
            fixture.display(),
            selection.to_value()
        );
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, std::path::PathBuf::from(target), root));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.page, 0);
            assert_eq!(view.selection, Some((0, selection)));
            assert!(!view.highlight_rects.is_empty());
        });

        view.update(cx, |view, cx| view.apply_subpath("page=2", cx));
        view.read_with(cx, |view, _| assert_eq!(view.page, 1));
    }

    #[gpui::test]
    fn pdf_selection_copies_text_quote_and_link(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        use painit_rich::pdf::{Selection, TextPos, link_selection};
        use std::sync::Arc;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.items_page, Some(0));
            let items = Arc::clone(&view.items);
            let (index, item) = items
                .iter()
                .enumerate()
                .find(|(_, item)| item.text.contains("This is page one."))
                .expect("page one item");
            let chars: Vec<char> = item.text.chars().collect();
            let start = chars
                .windows(4)
                .position(|window| window == ['p', 'a', 'g', 'e'])
                .expect("word page");
            let from = TextPos {
                page: 0,
                item: index,
                offset: start,
            };
            let to = TextPos {
                page: 0,
                item: index,
                offset: start + 4,
            };
            let selection = link_selection(&items, from, to).expect("selection");
            view.selection = Some((0, selection));
            view.highlight_rects = super::selection_rects_from_items(&items, selection);
            assert_eq!(view.selected_text().as_deref(), Some("page"));
            assert_eq!(view.selection_copy_text().as_deref(), Some("page"));
            let link = format!(
                "[[pages.pdf#page=1&selection={}|pages, page 1]]",
                selection.to_value()
            );
            assert_eq!(view.selected_link(), Some(link.clone()));
            assert_eq!(
                view.selection_quote_text(),
                Some(format!("> page\n\n{link}"))
            );

            view.selection = Some((
                0,
                Selection {
                    start_item: 999,
                    start_offset: 0,
                    end_item: 999,
                    end_offset: 4,
                },
            ));
            assert_eq!(view.selected_text(), None);
            assert_eq!(view.selected_link(), None);
        });
    }

    #[gpui::test]
    fn a_timed_out_render_shows_an_error_and_frees_the_slot_only_when_it_ends(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.set_zoom(2.0, cx);
            view.ensure_render(1.0, cx);
        });
        let (epoch, request) = view.read_with(cx, |view, _| {
            let request = *view.render_queue.in_flight().expect("a render started");
            (view.render_epoch, request)
        });
        view.update(cx, |view, cx| view.render_deadline(epoch, request, cx));
        view.read_with(cx, |view, _| {
            assert!(view.image.is_none());
            assert_eq!(view.status.as_deref(), Some(super::RENDER_TIMEOUT));
            assert!(
                view.render_queue.is_in_flight(&request),
                "the deadline keeps the slot busy"
            );
        });

        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(
                view.image.is_some(),
                "the late render clears the deadline card"
            );
            assert!(view.status.is_none());
            assert!(view.render_queue.in_flight().is_none());
            assert_eq!(
                view.rendered_key.map(|key| key.scale),
                Some(2.0f32.to_bits())
            );
        });
    }

    #[gpui::test]
    fn rapid_zoom_keeps_one_render_and_only_the_latest_request(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let view = cx.new(|cx| PdfView::new(cx, fixture, root));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            view.set_zoom(2.0, cx);
            view.ensure_render(1.0, cx);
            view.set_zoom(3.0, cx);
            view.ensure_render(1.0, cx);
            view.set_zoom(4.0, cx);
            view.ensure_render(1.0, cx);
        });
        view.read_with(cx, |view, _| {
            let in_flight = view.render_queue.in_flight().expect("a render started");
            assert_eq!(in_flight.key.page, 0);
            assert_eq!(in_flight.key.scale, 2.0f32.to_bits());
            assert_eq!(
                view.render_queue.queued().map(|queued| queued.key.scale),
                Some(4.0f32.to_bits()),
                "the newest zoom replaces the middle request"
            );
            assert_eq!(view.render_epoch, 1);
        });

        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(view.image.is_some());
            assert_eq!(
                view.rendered_key.map(|key| key.scale),
                Some(4.0f32.to_bits())
            );
            assert!(view.render_queue.in_flight().is_none());
            assert!(view.render_queue.queued().is_none());
        });
    }

    /// A temp vault with a copy of `pages.pdf` and vault files that write
    /// through the memory backend to the temp root.
    fn vault_pdf() -> (
        tempfile::TempDir,
        std::path::PathBuf,
        crate::vault_files::VaultFiles,
    ) {
        let directory = tempfile::tempdir().expect("temp dir");
        let root = directory.path().to_path_buf();
        let path = root.join("pages.pdf");
        std::fs::copy(pages_fixture(), &path).expect("copy fixture");
        let files = crate::vault_files::VaultFiles::new(
            root,
            std::sync::Arc::new(crate::session::test_support::MemoryBackend::default()),
        );
        (directory, path, files)
    }

    /// The selection of the word "page" in the fixture's first page.
    fn page_word_selection(items: &[painit_rich::pdf::TextItem]) -> painit_rich::pdf::Selection {
        use painit_rich::pdf::{TextPos, link_selection};
        let (index, item) = items
            .iter()
            .enumerate()
            .find(|(_, item)| item.text.contains("This is page one."))
            .expect("page one item");
        let chars: Vec<char> = item.text.chars().collect();
        let start = chars
            .windows(4)
            .position(|window| window == ['p', 'a', 'g', 'e'])
            .expect("word page");
        link_selection(
            items,
            TextPos {
                page: 0,
                item: index,
                offset: start,
            },
            TextPos {
                page: 0,
                item: index,
                offset: start + 4,
            },
        )
        .expect("selection")
    }

    #[gpui::test]
    fn a_highlight_is_saved_beside_the_pdf_and_loaded_again(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let (_directory, path, files) = vault_pdf();
        let root = path.parent().expect("vault root").to_path_buf();
        let sidecar = painit_core::pdf_annotations::annotations_path(&path);
        let view =
            cx.new(|cx| PdfView::new(cx, path.clone(), root.clone()).with_files(files.clone()));
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            assert_eq!(view.items_page, Some(0));
            let items = std::sync::Arc::clone(&view.items);
            let selection = page_word_selection(&items);
            view.selection = Some((0, selection));
            view.highlight_rects = super::selection_rects_from_items(&items, selection);
            assert_eq!(view.add_selection_annotation(cx), Some(1));
            assert_eq!(view.annotations.annotations.len(), 1);
            assert_eq!(view.annotations.annotations[0].text, "page");
            assert!(view.selection.is_none());
        });
        cx.run_until_parked();
        let saved = std::fs::read_to_string(&sidecar).expect("sidecar written");
        let parsed = painit_core::PdfAnnotations::parse(&saved).expect("sidecar parses");
        assert_eq!(parsed.annotations.len(), 1);
        assert_eq!(parsed.annotations[0].page, 0);
        assert_eq!(parsed.annotations[0].text, "page");
        view.read_with(cx, |view, _| {
            assert_eq!(view.annotation_rects.len(), 1);
            assert!(!view.annotation_rects_for(0).is_empty());
        });

        // A second viewer reads the sidecar again.
        let again = cx.new(|cx| PdfView::new(cx, path, root).with_files(files));
        cx.run_until_parked();
        again.read_with(cx, |view, _| {
            assert_eq!(view.annotations.annotations.len(), 1);
            assert_eq!(view.annotations.annotations[0].text, "page");
            assert!(!view.annotation_rects_for(0).is_empty());
        });
    }

    #[gpui::test]
    fn a_damaged_sidecar_is_reported_and_starts_empty(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;

        let (_directory, path, files) = vault_pdf();
        let root = path.parent().expect("vault root").to_path_buf();
        let sidecar = painit_core::pdf_annotations::annotations_path(&path);
        std::fs::write(&sidecar, "{ not json").expect("write damaged sidecar");
        let view = cx.new(|cx| PdfView::new(cx, path, root).with_files(files));
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert!(view.annotations.annotations.is_empty());
            assert!(view.annotation_error.is_some());
            assert!(view.annotations_open, "the error is shown in the sidebar");
        });
    }

    #[gpui::test]
    fn an_annotation_note_is_edited_inserted_and_deleted(cx: &mut gpui::TestAppContext) {
        let (_directory, path, files) = vault_pdf();
        let root = path.parent().expect("vault root").to_path_buf();
        let sidecar = painit_core::pdf_annotations::annotations_path(&path);
        let inserted: std::rc::Rc<RefCell<Vec<String>>> =
            std::rc::Rc::new(RefCell::new(Vec::new()));
        let sink = std::rc::Rc::clone(&inserted);
        let inserter: std::rc::Rc<dyn Fn(String, &mut gpui::App)> =
            std::rc::Rc::new(move |text, _| sink.borrow_mut().push(text));
        let (view, visual) = cx.add_window_view(|_, cx| {
            PdfView::new(cx, path.clone(), root.clone())
                .with_files(files.clone())
                .with_note_inserter(inserter)
        });
        visual.run_until_parked();
        let id = visual.update(|_, cx| {
            view.update(cx, |view, cx| {
                let items = std::sync::Arc::clone(&view.items);
                let selection = page_word_selection(&items);
                view.selection = Some((0, selection));
                view.add_selection_annotation(cx).expect("annotation")
            })
        });
        visual.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.start_note_edit(id, window, cx);
                assert!(view.editing_note.is_some());
            });
        });
        let input = view.read_with(visual, |view, _| {
            view.editing_note
                .as_ref()
                .expect("note editor")
                .input
                .clone()
        });
        input.update(visual, |input, cx| input.set_content("what it means", cx));
        visual.update(|window, cx| {
            view.update(cx, |view, cx| view.commit_note_edit(window, cx));
        });
        let saved = std::fs::read_to_string(&sidecar).expect("sidecar written");
        let parsed = painit_core::PdfAnnotations::parse(&saved).expect("sidecar parses");
        assert_eq!(parsed.annotations[0].note, "what it means");

        // Cancelling keeps the saved note.
        visual.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.start_note_edit(id, window, cx);
            });
        });
        let input = view.read_with(visual, |view, _| {
            view.editing_note
                .as_ref()
                .expect("note editor")
                .input
                .clone()
        });
        input.update(visual, |input, cx| input.set_content("discarded", cx));
        visual.update(|window, cx| {
            view.update(cx, |view, cx| view.cancel_note_edit(window, cx));
        });
        let saved = std::fs::read_to_string(&sidecar).expect("sidecar written");
        let parsed = painit_core::PdfAnnotations::parse(&saved).expect("sidecar parses");
        assert_eq!(parsed.annotations[0].note, "what it means");

        visual.update(|_, cx| {
            view.update(cx, |view, cx| view.insert_annotation_quote(id, cx));
        });
        let annotation = view.read_with(visual, |view, _| view.annotations.annotations[0].clone());
        let selection = annotation.selection;
        let link = format!(
            "[[pages.pdf#page=1&selection={},{},{},{}|pages, page 1]]",
            selection.start_item, selection.start_offset, selection.end_item, selection.end_offset
        );
        assert_eq!(
            inserted.borrow().as_slice(),
            [format!("> page\n\nwhat it means\n\n{link}")]
        );

        // Deleting removes the annotation from the sidecar.
        visual.update(|window, cx| {
            view.update(cx, |view, cx| view.delete_annotation(id, window, cx));
        });
        let saved = std::fs::read_to_string(&sidecar).expect("sidecar written");
        let parsed = painit_core::PdfAnnotations::parse(&saved).expect("sidecar parses");
        assert!(parsed.annotations.is_empty());
    }

    #[gpui::test]
    fn the_pdf_page_shows_a_text_cursor(cx: &mut gpui::TestAppContext) {
        let fixture = pages_fixture();
        let root = fixture.parent().expect("fixtures folder").to_path_buf();
        let (view, visual) = cx.add_window_view(|_, cx| PdfView::new(cx, fixture, root));
        for _ in 0..4 {
            view.update(visual, |_, cx| cx.notify());
            visual.run_until_parked();
        }
        let page = view.read_with(visual, |view, _| *view.page_bounds.borrow());
        let page = page.expect("the page is laid out");
        visual.simulate_mouse_move(page.center(), None, gpui::Modifiers::default());
        view.update(visual, |_, cx| cx.notify());
        visual.run_until_parked();
        let style = visual.read(|cx| {
            cx.debug_state()
                .get("windows")
                .and_then(|windows| windows.get(0))
                .and_then(|window| window.get("cursor_style"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        });
        assert_eq!(style.as_deref(), Some("IBeam"));
    }
}
