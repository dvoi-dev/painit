//! Slides: the active note cut at its top-level thematic breaks and shown one
//! slide at a time over the whole window.
//!
//! The note keeps using the one Markdown parser: each slide is parsed with
//! [`crate::preview::parse_markdown`] and drawn by the reading view's renderer on
//! a 960 × 700 stage scaled to fit the window. Nothing is written.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    Context, EventEmitter, FocusHandle, Focusable, Hsla, IntoElement, KeyDownEvent, MouseButton,
    Window, div, prelude::*, px, relative,
};
use painit_core::split_document;

use crate::preview::{
    EmbedResolver, LinkHandler, ParsedMarkdown, parse_markdown, render_parsed_markdown_scaled,
    render_parsed_markdown_with,
};
use crate::theme::{RADIUS_S, Theme};

/// The stage every slide is laid out on before it is scaled.
pub const STAGE_WIDTH: f32 = 960.0;
/// The stage every slide is laid out on before it is scaled.
pub const STAGE_HEIGHT: f32 = 700.0;
/// The body size on the stage.
pub const MAIN_FONT_SIZE: f32 = 42.0;
/// The most slides a single presentation will hold.
const MAX_SLIDES: usize = 2_000;

/// What the presentation asks the workspace to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlidesEvent {
    /// Escape, the close button, or the last key asked to leave.
    Close,
}

/// The presentation's position.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deck {
    /// The slide sources in order.
    slides: Vec<String>,
    /// The slide on screen.
    index: usize,
    /// Whether the screen is blacked out.
    paused: bool,
}

impl Deck {
    /// Builds a deck from slide sources.
    #[must_use]
    pub fn new(slides: Vec<String>) -> Self {
        Self {
            slides,
            index: 0,
            paused: false,
        }
    }

    /// The slide sources.
    #[must_use]
    pub fn slides(&self) -> &[String] {
        &self.slides
    }

    /// The slide on screen.
    #[must_use]
    pub const fn index(&self) -> usize {
        self.index
    }

    /// Whether the screen is blacked out.
    #[must_use]
    pub const fn paused(&self) -> bool {
        self.paused
    }

    /// Number of slides.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slides.len()
    }

    /// Whether the deck has no slides.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slides.is_empty()
    }

    /// Advances one slide, stopping at the last.
    pub fn next(&mut self) {
        if self.has_next() {
            self.index += 1;
        }
    }

    /// Goes back one slide, stopping at the first.
    pub fn previous(&mut self) {
        self.index = self.index.saturating_sub(1);
    }

    /// Goes to the first slide.
    pub fn first(&mut self) {
        self.index = 0;
    }

    /// Goes to the last slide.
    pub fn last(&mut self) {
        self.index = self.slides.len().saturating_sub(1);
    }

    /// Whether the previous arrow is shown.
    #[must_use]
    pub fn has_previous(&self) -> bool {
        self.index > 0
    }

    /// Whether the next arrow is shown.
    #[must_use]
    pub fn has_next(&self) -> bool {
        self.index + 1 < self.slides.len()
    }

    /// The progress bar's share of the width.
    #[must_use]
    pub fn progress(&self) -> f32 {
        match self.slides.len() {
            0 | 1 => 0.0,
            count => ratio(self.index, count - 1),
        }
    }

    /// Toggles the black screen.
    pub fn pause(&mut self) {
        self.paused = !self.paused;
    }

    /// The source of the slide on screen.
    #[must_use]
    pub fn current(&self) -> Option<&str> {
        self.slides.get(self.index).map(String::as_str)
    }
}

/// Cuts a note at its top-level thematic breaks.
///
/// A break inside a fence or a quote does not cut, a setext underline is a
/// heading rather than a break, and trailing breaks leave no empty slide. A
/// note with only frontmatter keeps one blank slide.
#[must_use]
pub fn cut(source: &str) -> Vec<String> {
    let split = split_document(source);
    let parsed = parse_markdown(source);
    let body_start = source.len().saturating_sub(split.body.len());
    let mut slides = Vec::new();
    let mut start = body_start;
    for &offset in parsed
        .thematic_break_offsets()
        .iter()
        .take(MAX_SLIDES.saturating_sub(1))
    {
        if offset < start || offset > source.len() {
            continue;
        }
        if let Some(segment) = source.get(start..offset)
            && !segment.trim().is_empty()
        {
            slides.push(segment.to_owned());
        }
        start = after_break_line(source, offset);
    }
    if let Some(segment) = source.get(start..)
        && !segment.trim().is_empty()
    {
        slides.push(segment.to_owned());
    }
    if slides.is_empty() && split.frontmatter.is_some() {
        slides.push(String::new());
    }
    slides
}

/// The stage scale: 96% of the tighter window side.
#[must_use]
pub fn stage_scale(width: f32, height: f32) -> f32 {
    (width * 0.96 / STAGE_WIDTH).min(height * 0.96 / STAGE_HEIGHT)
}

/// The byte offset just past the line that starts at `offset`.
fn after_break_line(source: &str, offset: usize) -> usize {
    source
        .get(offset..)
        .and_then(|rest| rest.find('\n'))
        .map_or(source.len(), |relative| {
            offset.saturating_add(relative).saturating_add(1)
        })
}

/// The presentation, drawn over the whole window while it is up.
pub struct SlidesView {
    /// Finds the images and notes a slide embeds.
    embeds: Option<Rc<dyn EmbedResolver>>,
    focus_handle: FocusHandle,
    deck: Deck,
    /// Slides parsed so far, by index; each keeps its own folds.
    parsed: HashMap<usize, Rc<ParsedMarkdown>>,
    theme: Theme,
}

impl std::fmt::Debug for SlidesView {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SlidesView")
            .field("slides", &self.deck.len())
            .field("index", &self.deck.index)
            .finish_non_exhaustive()
    }
}

impl EventEmitter<SlidesEvent> for SlidesView {}

impl Focusable for SlidesView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SlidesView {
    /// Creates a presentation over `source`; `path` names the note in the
    /// title and diagnostics.
    pub fn new(
        source: &str,
        embeds: Option<Rc<dyn EmbedResolver>>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            embeds,
            focus_handle: cx.focus_handle(),
            deck: Deck::new(cut(source)),
            parsed: HashMap::new(),
            theme,
        }
    }

    /// The slide on screen, parsed once.
    fn current_parsed(&mut self) -> Option<Rc<ParsedMarkdown>> {
        let source = self.deck.current()?;
        Some(Rc::clone(
            self.parsed
                .entry(self.deck.index)
                .or_insert_with(|| Rc::new(parse_markdown(source))),
        ))
    }

    /// Applies a theme after the vault's appearance changed.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Whether slides can show embedded images and notes.
    #[cfg(test)]
    pub(crate) const fn has_embeds(&self) -> bool {
        self.embeds.is_some()
    }

    /// The deck, for tests and a future control surface.
    #[must_use]
    pub fn deck(&self) -> &Deck {
        &self.deck
    }

    fn go(&mut self, step: fn(&mut Deck), cx: &mut Context<Self>) {
        if self.deck.paused() {
            self.deck.pause();
        } else {
            step(&mut self.deck);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "right" | "space" | "pagedown" | "down" | "n" | "l" => self.go(Deck::next, cx),
            "left" | "pageup" | "up" | "p" | "h" => self.go(Deck::previous, cx),
            "home" => self.go(Deck::first, cx),
            "end" => self.go(Deck::last, cx),
            "b" | "." => {
                self.deck.pause();
                cx.notify();
            }
            "f" => window.toggle_fullscreen(),
            "escape" => cx.emit(SlidesEvent::Close),
            _ => {}
        }
    }
}

/// The body text and the ground resolved from the active shell [`Theme`].
const fn slide_colors(theme: &Theme) -> (Hsla, Hsla) {
    (theme.foreground, theme.background)
}

#[allow(
    clippy::cast_precision_loss,
    reason = "slide counts stay far below f32's 24-bit exact integer range"
)]
fn ratio(index: usize, count: usize) -> f32 {
    index as f32 / count as f32
}

impl gpui::Render for SlidesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let scale = stage_scale(f32::from(viewport.width), f32::from(viewport.height));
        let (text, ground) = slide_colors(&self.theme);
        let mut slide_theme = self.theme;
        slide_theme.background = ground;
        slide_theme.foreground = text;
        slide_theme.heading = self.theme.heading;
        slide_theme.link = self.theme.primary;
        slide_theme.code = self.theme.code;
        let on_link: LinkHandler = Rc::new(|_, _| {});
        let body_size = MAIN_FONT_SIZE * scale;
        let slide = self.current_parsed().map(|parsed| {
            let content = match self.embeds.as_deref() {
                Some(embeds) => {
                    render_parsed_markdown_with(&parsed, &slide_theme, body_size, &on_link, embeds)
                }
                None => render_parsed_markdown_scaled(&parsed, &slide_theme, body_size, &on_link),
            };
            div()
                .w(px(STAGE_WIDTH * scale))
                .h(px(STAGE_HEIGHT * scale))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .text_size(px(body_size))
                .line_height(relative(1.3))
                .text_color(text)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .justify_center()
                        .child(div().max_w_full().child(content)),
                )
                .into_any_element()
        });
        let progress = self.deck.progress();
        div()
            .id("slides-container")
            .key_context("Slides")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .occlude()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(ground)
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .child(
                div()
                    .id("slides-body")
                    .size_full()
                    .font_family(crate::fonts::UI_FONT)
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(slide),
            )
            .child(
                div()
                    .id("slides-close")
                    .absolute()
                    .top_2()
                    .right_2()
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(RADIUS_S))
                    .cursor_pointer()
                    .text_size(px(16.0))
                    .text_color(self.theme.muted)
                    .hover(|style| {
                        style
                            .bg(self.theme.surface_high)
                            .text_color(self.theme.foreground)
                    })
                    .on_click(cx.listener(|_this, _event, _window, cx| {
                        cx.emit(SlidesEvent::Close);
                    }))
                    .child("×"),
            )
            .child(
                div()
                    .absolute()
                    .right_3()
                    .bottom_3()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .child(
                        arrow(
                            "‹",
                            if self.deck.has_previous() {
                                ArrowState::Shown
                            } else {
                                ArrowState::Hidden
                            },
                            &self.theme,
                        )
                        .id("slides-previous")
                        .on_click(cx.listener(
                            |this, _event, _window, cx| {
                                this.go(Deck::previous, cx);
                            },
                        )),
                    )
                    .child(
                        arrow(
                            "›",
                            if self.deck.has_next() {
                                ArrowState::Shown
                            } else {
                                ArrowState::Hidden
                            },
                            &self.theme,
                        )
                        .id("slides-next")
                        .on_click(cx.listener(
                            |this, _event, _window, cx| {
                                this.go(Deck::next, cx);
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(3.0))
                    .bg(self.theme.panel)
                    .child(div().h_full().w(relative(progress)).bg(self.theme.accent)),
            )
            .when(self.deck.paused(), |root| {
                root.child(div().absolute().inset_0().bg(self.theme.surface_lowest))
            })
    }
}

#[derive(Debug, Clone, Copy)]
enum ArrowState {
    Shown,
    Hidden,
}

fn arrow(glyph: &'static str, state: ArrowState, theme: &Theme) -> gpui::Div {
    let hover_bg = theme.surface_high;
    let hover_fg = theme.accent;
    div()
        .w(px(30.0))
        .h(px(30.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(RADIUS_S))
        .cursor_pointer()
        .text_size(px(26.0))
        .text_color(theme.primary)
        .hover(move |style| style.bg(hover_bg).text_color(hover_fg))
        .when(matches!(state, ArrowState::Hidden), |element| {
            element.invisible()
        })
        .child(glyph)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};

    use super::{Deck, SlidesView, Theme, cut, stage_scale};

    #[gpui::test]
    fn a_slide_keeps_its_parse_and_with_it_its_folds(cx: &mut TestAppContext) {
        let view = cx.update(|cx| {
            cx.new(|cx| SlidesView::new("> [!tip]- A\n\n---\n\nB", None, Theme::default(), cx))
        });
        view.update(cx, |view, _cx| {
            let first = view.current_parsed().expect("slide");
            assert!(Rc::ptr_eq(&first, &view.current_parsed().expect("slide")));
            view.deck.next();
            assert!(!Rc::ptr_eq(&first, &view.current_parsed().expect("slide")));
            view.deck.previous();
            assert!(Rc::ptr_eq(&first, &view.current_parsed().expect("slide")));
        });
    }

    fn heads(source: &str) -> Vec<usize> {
        cut(source)
            .iter()
            .map(|slide| slide.lines().filter(|line| !line.trim().is_empty()).count())
            .collect()
    }

    #[test]
    fn every_spelling_of_a_top_level_break_cuts() {
        for rule in ["---", "***", "___", "- - -", "-----", "  ---"] {
            let source = format!("One\n\n{rule}\n\nTwo\n");
            assert_eq!(heads(&source), [1, 1], "{rule:?}");
        }
    }

    #[test]
    fn a_break_in_a_fence_or_a_quote_does_not_cut() {
        assert_eq!(heads("One\n\n```\n---\n```\n\nTwo\n"), [5]);
        assert_eq!(heads("One\n\n> a\n> ---\n> b\n\nTwo\n"), [5]);
    }

    #[test]
    fn an_atx_heading_followed_by_a_rule_cuts() {
        assert_eq!(heads("# One\n---\n# Two\n"), [1, 1]);
        assert_eq!(
            cut("# One\n---\n# Two\n"),
            vec!["# One\n".to_owned(), "# Two\n".to_owned()]
        );
    }

    #[test]
    fn indented_fences_do_not_cut() {
        assert_eq!(heads("One\n\n\t```\n\n---\n\n\t```\n\nTwo\n"), [5]);
        assert_eq!(heads("One\n\n  ```\n  ---\n  ```\n\nTwo\n"), [5]);
    }

    #[test]
    fn closing_fences_need_only_spaces_and_opening_length() {
        assert_eq!(
            heads("One\n\n```\n``` not a close\n\n---\n```\n\nTwo\n"),
            [6]
        );
        assert_eq!(heads("One\n\n````\n---\n```\n---\n````\n\nTwo\n"), [7]);
    }

    #[test]
    fn a_setext_underline_is_a_heading_not_a_cut() {
        assert_eq!(cut("# Fourth\n\nText right under.\n---\n").len(), 1);
    }

    #[test]
    fn trailing_and_repeated_breaks_leave_no_empty_slide() {
        assert_eq!(heads("One\n\n---\n\nTwo\n\n---\n"), [1, 1]);
        assert_eq!(heads("One\n\n---\n\n---\n\nTwo\n"), [1, 1]);
        assert_eq!(cut(""), Vec::<String>::new());
    }

    #[test]
    fn frontmatter_alone_is_one_blank_slide() {
        assert_eq!(cut("---\nkey: value\n---\n").len(), 1);
        assert!(
            cut("---\nkey: value\n---\n")
                .first()
                .is_some_and(String::is_empty)
        );
    }

    #[test]
    fn the_stage_scales_to_the_tighter_side() {
        assert!((stage_scale(1596.0, 973.0) - 1.3344).abs() < 1e-4);
        assert!((stage_scale(960.0, 2000.0) - 0.96).abs() < 1e-6);
        assert!((stage_scale(4000.0, 700.0) - 0.96).abs() < 1e-6);
    }

    #[test]
    fn the_deck_stops_at_either_end_and_jumps_home_and_end() {
        let mut deck = Deck::new(vec!["a".into(), "b".into(), "c".into()]);
        assert!(!deck.has_previous() && deck.has_next());
        deck.previous();
        assert_eq!(deck.index(), 0);
        deck.next();
        deck.next();
        deck.next();
        assert_eq!(deck.index(), 2);
        assert!(deck.has_previous() && !deck.has_next());
        assert_eq!(deck.progress(), 1.0);
        deck.first();
        assert_eq!((deck.index(), deck.progress()), (0, 0.0));
        deck.last();
        assert_eq!(deck.index(), 2);
        deck.pause();
        assert!(deck.paused());
        deck.pause();
        assert!(!deck.paused());
    }
}
