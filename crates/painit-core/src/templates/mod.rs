// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Obsidian's template placeholders and the moment.js date formats they take.
//!
//! The Templates core plugin fills `{{date}}`, `{{time}}` and `{{title}}` in a
//! note it inserts, and Daily notes names a file with the same date formats.
//! Both were observed from the running app rather than guessed: what expands,
//! what stays literal, and what every format token renders.
//!
//! The instant is passed in, never read, so every test is a fixed date and the
//! module needs no clock dependency.

pub mod expand;
pub mod moment;
pub mod stamp;

pub use expand::{Context, DEFAULT_DATE_FORMAT, DEFAULT_TIME_FORMAT, expand};
pub use moment::{format, unsupported_tokens};
pub use stamp::Stamp;
