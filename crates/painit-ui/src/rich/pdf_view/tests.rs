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
    let attempt = super::begin_embed(&mut cache, "k", 0, scale(1.5), now, &mut dropped).unwrap();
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

    let root = std::env::temp_dir().join(format!("painit-pdf-{}-{}", std::process::id(), line!()));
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
    let root = std::env::temp_dir().join(format!("painit-pdf-{}-{}", std::process::id(), line!()));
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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../painit-rich/tests/fixtures/probe-locked-aes.pdf")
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
    let attempt =
        super::begin_embed(&mut cache, "k", 0, 1, start, &mut dropped).expect("first load starts");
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
fn a_long_document_keeps_only_the_thumbnails_near_the_visible_ones(cx: &mut gpui::TestAppContext) {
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
    let document = Document::open(std::fs::read(&fixture).expect("fixture")).expect("open pages");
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
    let view = cx.new(|cx| PdfView::new(cx, path.clone(), root.clone()).with_files(files.clone()));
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
    let inserted: std::rc::Rc<RefCell<Vec<String>>> = std::rc::Rc::new(RefCell::new(Vec::new()));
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

#[gpui::test]
fn probe_damaged_sidecar_is_not_overwritten(cx: &mut gpui::TestAppContext) {
    use gpui::AppContext as _;

    let (_directory, path, files) = vault_pdf();
    let root = path.parent().expect("vault root").to_path_buf();
    let sidecar = painit_core::pdf_annotations::annotations_path(&path);
    std::fs::write(&sidecar, "{ not json").expect("write damaged sidecar");
    let view = cx.new(|cx| PdfView::new(cx, path, root).with_files(files));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        let items = std::sync::Arc::clone(&view.items);
        view.selection = Some((0, page_word_selection(&items)));
        assert_eq!(view.add_selection_annotation(cx), Some(1));
        assert!(
            view.annotation_error.is_some(),
            "the load error stays shown, since the highlight was not saved"
        );
    });
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&sidecar).expect("damaged sidecar is still there"),
        "{ not json",
        "a sidecar that could not be read must not be replaced"
    );
}
