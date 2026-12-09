//! Rich-content engines for `painit`, behind feature gates.
//!
//! Engines live here rather than in `painit-core`, which stays free of
//! rendering dependencies, or in `painit-ui`, which only paints display lists.
//! Each engine sits behind a feature: `math` for `$x$` and `$$x$$`, `mermaid`
//! for ```` ```mermaid ```` fences, and `pdf` for `![[document.pdf]]` embeds.
//! See [ADR-0005](../../docs/adr/0005-rich-content-rendering-dependencies.md).
//!
//! # Feature contract
//!
//! - `math` (default): [`math`] typesets TeX into a display list in em units.
//! - `mermaid`: `mermaid` lays a diagram out into a scene of shapes and runs.
//! - `pdf`: `pdf` rasterizes one page into coverage or pixels.
//!
//! A consumer that needs a minimal build disables default features and picks
//! only what it paints. Modules keep their own result and item types; they
//! share [`RichError`] so the UI can render every failure the same way.
//!
//! # Adapted from Scoria
//!
//! The engine ports follow Scoria (MIT, Copyright (c) 2026 ragtux). Each
//! module carries the attribution header and the differences from the source.

#![forbid(unsafe_code)]

#[cfg(feature = "math")]
pub mod math;

#[cfg(feature = "mermaid")]
pub mod mermaid;

#[cfg(feature = "pdf")]
pub mod pdf;

use thiserror::Error;

/// Why a rich block could not be rendered: the engine's message, phrased as
/// its own error type phrases it.
///
/// The engines share this shape so a view can show one error card (`Undefined
/// control sequence: \foo`, `Unsupported diagram type: …`) without matching on
/// each engine's type. A parse failure is data, never a panic: the caller
/// falls back to the source text or the error card.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct RichError {
    /// The engine's message, suitable for an inline error.
    pub message: String,
}

impl RichError {
    /// Wraps an engine message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RichError;

    #[test]
    fn an_error_displays_its_engine_message() {
        assert_eq!(RichError::new("boom").to_string(), "boom");
    }
}
