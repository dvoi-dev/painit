//! Bounded render scheduling for the PDF viewer, its thumbnails and embeds.
//!
//! A render cannot be interrupted inside hayro, so the scheduler keeps one
//! job in flight and at most one newer request waiting for the slot. A
//! deadline only changes what the view shows; the slot stays busy until the
//! worker really returns. Thumbnails check a cancellation flag between pages.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use painit_rich::pdf::PageSize;

/// How long a page render may run before its view shows an error card. The
/// rasterizer keeps running, and only its real completion frees the slot.
pub(super) const RENDER_DEADLINE: Duration = Duration::from_secs(10);

/// One in-flight job plus at most one newer request waiting for the slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RenderQueue<J> {
    in_flight: Option<J>,
    queued: Option<J>,
}

impl<J> RenderQueue<J> {
    pub(super) const fn new() -> Self {
        Self {
            in_flight: None,
            queued: None,
        }
    }

    /// The job currently occupying the render slot.
    #[cfg(test)]
    pub(super) fn in_flight(&self) -> Option<&J> {
        self.in_flight.as_ref()
    }

    /// The latest request waiting for the slot, if any.
    #[cfg(test)]
    pub(super) fn queued(&self) -> Option<&J> {
        self.queued.as_ref()
    }

    /// Forgets a waiting request that is no longer wanted. The in-flight job
    /// stays until it really finishes.
    pub(super) fn clear_queued(&mut self) {
        self.queued = None;
    }
}

impl<J> Default for RenderQueue<J> {
    fn default() -> Self {
        Self::new()
    }
}

impl<J: Clone + PartialEq> RenderQueue<J> {
    /// Whether `job` occupies the render slot.
    pub(super) fn is_in_flight(&self, job: &J) -> bool {
        self.in_flight.as_ref() == Some(job)
    }

    /// Requests `job`: returns it when the slot is free and it should start
    /// now, otherwise remembers it as the latest waiting request.
    pub(super) fn request(&mut self, job: J) -> Option<J> {
        match &self.in_flight {
            None => {
                self.in_flight = Some(job.clone());
                Some(job)
            }
            Some(active) if *active == job => {
                self.queued = None;
                None
            }
            Some(_) => {
                if self.queued.as_ref() != Some(&job) {
                    self.queued = Some(job);
                }
                None
            }
        }
    }

    /// Marks `job` finished when it occupies the slot; returns the waiting
    /// request now promoted to the slot.
    pub(super) fn finish(&mut self, job: &J) -> Option<J> {
        if self.in_flight.as_ref() != Some(job) {
            return None;
        }
        let next = self.queued.take();
        self.in_flight = next.clone();
        next
    }
}

/// Renders the thumbnails of `pages` in order, with `None` for one that
/// failed, checking `cancel` before each page so a
/// stale pass stops at the next page boundary instead of rendering the rest.
pub(super) fn render_thumbnail_pages<T>(
    pages: &[(usize, PageSize)],
    width: f32,
    cancel: &AtomicBool,
    mut render: impl FnMut(usize, f32) -> Option<T>,
) -> Vec<(usize, Option<T>)> {
    let mut thumbnails = Vec::new();
    for &(page, size) in pages {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // Bounded by height too: a narrow page must not make a huge bitmap.
        let scale = (width / size.width.max(1.0))
            .min(width * 2.0 / size.height.max(1.0))
            .min(1.0);
        thumbnails.push((page, render(page, scale)));
    }
    thumbnails
}

#[cfg(test)]
mod tests {
    use super::{RenderQueue, render_thumbnail_pages};
    use painit_rich::pdf::PageSize;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn queue_keeps_one_job_and_the_latest_request() {
        let mut queue = RenderQueue::new();
        assert_eq!(queue.request("a"), Some("a"));
        assert!(queue.is_in_flight(&"a"));
        assert_eq!(queue.request("b"), None);
        assert_eq!(queue.request("c"), None);
        assert_eq!(queue.queued(), Some(&"c"), "the newest request replaces b");

        assert_eq!(queue.finish(&"a"), Some("c"));
        assert!(queue.is_in_flight(&"c"));
        assert_eq!(queue.queued(), None);

        assert_eq!(queue.finish(&"c"), None);
        assert_eq!(queue.in_flight(), None);
        assert_eq!(queue.queued(), None);
    }

    #[test]
    fn a_repeated_request_for_the_in_flight_job_drops_the_queued_one() {
        let mut queue = RenderQueue::new();
        assert_eq!(queue.request("a"), Some("a"));
        assert_eq!(queue.request("b"), None);
        assert_eq!(queue.request("a"), None);
        assert_eq!(queue.queued(), None);
        assert_eq!(queue.finish(&"a"), None);
        assert_eq!(queue.in_flight(), None);
    }

    #[test]
    fn finishing_another_job_does_not_free_the_slot() {
        let mut queue = RenderQueue::new();
        assert_eq!(queue.request("a"), Some("a"));
        assert_eq!(queue.request("b"), None);
        assert_eq!(queue.finish(&"b"), None);
        assert!(queue.is_in_flight(&"a"));
        assert_eq!(queue.queued(), Some(&"b"));
    }

    #[test]
    fn cancelling_thumbnails_stops_between_pages() {
        let size = PageSize {
            width: 100.0,
            height: 100.0,
        };
        let pages = [0, 1, 2, 3, 4].map(|page| (page, size));
        let cancel = AtomicBool::new(false);
        let mut rendered = Vec::new();
        let thumbnails = render_thumbnail_pages(&pages, 50.0, &cancel, |page, scale| {
            rendered.push((page, scale));
            if page == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
            (page == 0).then_some(page)
        });
        assert_eq!(
            rendered.iter().map(|(page, _)| *page).collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(thumbnails, [(0, Some(0)), (1, None)]);
        assert!(
            rendered
                .iter()
                .all(|(_, scale)| (*scale - 0.5).abs() < f32::EPSILON)
        );
        assert_eq!(rendered.len(), 2, "page 2 is not started after cancel");
        assert_eq!(
            render_thumbnail_pages(&pages, 50.0, &cancel, |page, _| Some(page)),
            Vec::<(usize, Option<usize>)>::new()
        );
    }
}
