//! A glyph run handed to a device twice.
//!
//! Text drawn in the "fill and stroke" render mode (`2 Tr`, the synthetic
//! bold of many generators) reaches the device as the same run twice: once to
//! fill, once to stroke (hayro's `interpret/text.rs`). A device that reads
//! text must take such a run once, or the page reads every one of its glyphs
//! twice. Both extractors (`items` and `text`) share this check.

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{DrawMode, DrawProps};
use hayro::kurbo::Point;

/// The last run handed to a device: how many glyphs it had and where its
/// first glyph sat.
#[derive(Default)]
pub(crate) struct DrawnRuns {
    last: Option<(usize, u64, u64)>,
}

impl DrawnRuns {
    /// Whether this call is the stroke of the run just filled, which the
    /// caller must skip: it has already been read.
    pub(crate) fn already_read(
        &mut self,
        run: &GlyphRun<'_, '_>,
        props: &DrawProps<'_>,
        mode: &DrawMode,
    ) -> bool {
        let key = run.glyphs().first().map(|first| {
            let at = (props.transform * first.transform()) * Point::ZERO;
            (run.glyphs().len(), at.x.to_bits(), at.y.to_bits())
        });
        let again = matches!(mode, DrawMode::Stroke(_)) && key.is_some() && key == self.last;
        self.last = key;
        again
    }
}
