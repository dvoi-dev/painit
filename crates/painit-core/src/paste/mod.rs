// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! What a paste or a drop writes into a note, apart from the editor that
//! receives it.
//!
//! Copied rich text (`text/html`) becomes Markdown ([`html`]), pasted and
//! dropped files get their saved names ([`attachment`]), and clipboard bytes a
//! GUI toolkit does not read are decoded ([`clipboard`]).
//!
//! No GUI: the app reads the clipboard and the drop, saves the files, and edits
//! the buffer; everything decided here is a pure function with its tests
//! beside it.

pub mod attachment;
pub mod clipboard;
pub mod html;

pub use attachment::{
    Civil, Incoming, folder_for, joined_embeds, saved_name, split_name, unique_name,
};
pub use clipboard::{ByteOrder, decode_text, uri_list_paths};
pub use html::to_markdown;
