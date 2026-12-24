//! GPUI painting for the engines in `painit-rich`.
//!
//! Each submodule turns one engine's display list into GPUI primitives:
//! [`math`] paints typeset formulas, [`mermaid`] paints diagram scenes, and
//! [`pdf_view`] paints rasterized pages. The engines themselves stay free of
//! `gpui`; this layer owns positioning, theme colour and device-pixel
//! placement only. See [ADR-0005](../../../docs/adr/0005-rich-content-rendering-dependencies.md).

/// Formulas: painting what `painit-rich::math` typesets.
pub mod math;

/// Mermaid fences: painting what `painit-rich::mermaid` lays out.
pub mod mermaid;

/// PDF embeds: painting rasterized pages from `painit-rich::pdf`.
pub mod pdf_view;

mod pdf_render;
