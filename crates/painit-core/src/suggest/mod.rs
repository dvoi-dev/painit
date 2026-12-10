// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! Editor autocompletion: what the text before the cursor asks for, what the
//! vault offers for it, and the text accepting one writes.
//!
//! Obsidian's suggesters are four `EditorSuggest` instances over the whole line
//! before the cursor; what each triggers on, offers and writes was observed
//! from the running app. This module is that behavior without a window: the UI
//! renders [`Suggestion`]s and sends the key that accepted one back here, so the
//! bytes a completion writes into the vault are decided where a test can drive
//! them.
//!
//! One line of text, one query, three answers:
//!
//! ```
//! # use painit_core::suggest::{trigger, Kind};
//! let triggered = trigger("see [[Alpha#first", 17).expect("a link query");
//! assert_eq!(triggered.kind, Kind::Link);
//! assert_eq!(triggered.query, "Alpha#first");
//! ```

pub mod candidates;
pub mod insert;
pub mod links;
pub mod trigger;

pub use candidates::{Item, LIMIT, Suggestion, Vault, suggestions};
pub use insert::{Accept, Insertion, Options, file_link, insert};
pub use links::LinkFormat;
pub use trigger::{Kind, Triggered, trigger};
