//! Inline PDF embeds: the bounded page cache and the `![[x.pdf#page=N]]` card.
//!
//! The cache is process-wide so a page painted in several places is parsed and
//! rasterized once. Its state transitions are plain functions over a map, so
//! they can be tested without a window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, App, ImageSource, IntoElement, ParentElement, RenderImage, SharedString, Styled,
    Window, canvas, div, img, prelude::*, px,
};
use painit_rich::pdf::{Document, PageSize, Theming, parse_subpath};

use crate::theme::{FONT_UI_SMALLER, RADIUS_S, Theme};

use super::super::pdf_render::RENDER_DEADLINE;
use super::{bitmap_to_image, theming_for};

/// Logical pixels per point of an inline embed page that fits its limits. The
/// bitmap is this, or less for a large page, times the window's scale factor.
pub(super) const EMBED_SCALE: f32 = 1.5;
/// Pixels per logical pixel [`PdfEmbedView`] rasterizes at: it renders before
/// it knows its window.
pub(super) const EMBED_VIEW_DEVICE_SCALE: f32 = 2.0;
/// Widest an inline embed is rasterized for, in logical pixels.
pub(super) const EMBED_MAX_WIDTH: f32 = 1200.0;

/// Tallest an inline embed may draw, matching the reading view's image cap.
pub(super) const EMBED_MAX_HEIGHT: f32 = 420.0;
/// Rendered embed pages kept for reuse. A long note with many embeds must not
/// grow the cache without limit; a page still painting is never evicted.
pub(super) const MAX_EMBED_CACHE: usize = 24;
/// Bytes of embed pages kept at once, on screen or not.
pub(super) const MAX_EMBED_BYTES: usize = 256 << 20;
/// How often a painted embed compares its file with the one it was drawn from.
pub(super) const EMBED_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// The embed card for a page that does not fit [`MAX_EMBED_BYTES`].
pub(super) const EMBED_OVER_BUDGET: &str = "too many PDF pages on screen";

/// How long ago a page may have been drawn and still count as on screen.
pub(super) const EMBED_IN_USE: Duration = Duration::from_secs(10);

/// The embed card's lowercase rendering failure.
pub(super) const EMBED_RENDER_FAILED: &str = "this page could not be rendered";
/// The embed card's lowercase deadline message.
pub(super) const EMBED_RENDER_TIMEOUT: &str = "this page took too long to render";

/// Cache key for one embedded page: the resolved file plus the original
/// target, so `#page=2` and `#page=3` of one file do not collide.
#[must_use]
pub fn embed_key(path: &Path, target: &str) -> String {
    format!("{}\u{1}{target}", path.display())
}

/// The file an embed was drawn from: its path, modification time and length,
/// or `None` when the name did not resolve to a readable file.
pub(super) type Stamp = Option<(PathBuf, Option<SystemTime>, u64)>;

fn stamp_path(path: PathBuf) -> Stamp {
    let metadata = std::fs::metadata(&path).ok()?;
    Some((path, metadata.modified().ok(), metadata.len()))
}

/// One embedded page cached across repaints, so every frame does not reparse
/// the file and a second embed of the same page is free.
pub(super) struct CachedEmbed {
    /// When a view last asked for the page.
    pub(super) used: Instant,
    pub(super) page: usize,
    pub(super) size: Option<PageSize>,
    pub(super) image: Option<Arc<RenderImage>>,
    pub(super) error: Option<String>,
    pub(super) loading: bool,
    /// Identifies the current load, so an older completion or deadline cannot
    /// touch a newer load of the same page.
    pub(super) attempt: u64,
    /// The file `image` or `error` came from.
    pub(super) stamp: Stamp,
    /// When the file was last compared with `stamp`.
    pub(super) checked: Instant,
    pub(super) checking: bool,
    /// The file changed since `image` was drawn.
    pub(super) stale: bool,
    /// The window scale factor `image` was drawn for, as `f32` bits.
    pub(super) device_scale: u32,
    /// The bytes of a page that did not fit, retried once they do.
    pub(super) refused: Option<usize>,
}

impl CachedEmbed {
    pub(super) fn new(page: usize, now: Instant) -> Self {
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
pub(super) enum EmbedSource {
    File(PathBuf),
    Vault { root: PathBuf, name: String },
}

impl EmbedSource {
    pub(super) fn base_key(&self, target: &str, theming: Option<Theming>) -> String {
        let location = match self {
            Self::File(path) => path.display().to_string(),
            Self::Vault { root, .. } => root.display().to_string(),
        };
        let ground = theming.map(|theming| theming.background);
        format!("{location}\u{1}{target}\u{1}{ground:?}")
    }

    /// The file as it is now. The path found last time is looked at first, so
    /// a bare name does not walk the vault on every check.
    pub(super) fn stamp(&self, last: &Stamp) -> Stamp {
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
pub(super) fn release_image(image: &mut Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(image) = image.take() {
        #[cfg(test)]
        super::tests::RELEASED.with_borrow_mut(|released| released.push(image.id));
        cx.drop_image(image, None);
    }
}

pub(super) fn image_bytes(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

/// The bytes of every cached page but `except`.
pub(super) fn cached_bytes(cache: &HashMap<String, CachedEmbed>, except: &str) -> usize {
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
pub(super) fn evict_embed(
    cache: &mut HashMap<String, CachedEmbed>,
    now: Instant,
    dropped: &mut Vec<Arc<RenderImage>>,
) {
    if cache.len() >= MAX_EMBED_CACHE {
        evict_idle(cache, now, dropped, |_, _| true);
    }
}

pub(super) fn embed_cache() -> &'static Mutex<HashMap<String, CachedEmbed>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedEmbed>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Marks `key` loading and returns its attempt number, or `None` when the
/// cached page is current, a load is already running, or the file as it is
/// now has failed or does not fit.
pub(super) fn begin_embed(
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
pub(super) fn finish_embed(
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
pub(super) fn begin_check(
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
pub(super) fn finish_check(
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
pub(super) fn timeout_embed(
    cache: &mut HashMap<String, CachedEmbed>,
    key: &str,
    attempt: u64,
) -> bool {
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

pub(super) struct LoadedEmbed {
    pub(super) page: usize,
    pub(super) size: Option<PageSize>,
    pub(super) image: Option<Arc<RenderImage>>,
}

pub(super) fn load_embed(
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

pub(super) fn render_embed(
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
pub(super) const MAX_VAULT_SCAN: usize = 20_000;

/// Resolves `name` against `root`: an exact vault-relative path first, then a
/// bounded walk for a bare file name in a subfolder.
pub(super) fn resolve_in_vault(root: &Path, name: &str) -> Option<PathBuf> {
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
