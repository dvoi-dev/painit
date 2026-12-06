//! Compatibility shim for `xattr 0.2.3`.
//!
//! The published `xattr 0.2.3` crate references the Linux `ENOATTR` constant
//! that `libc 0.2.190` removed. GPUI 0.2.2 reaches `xattr ^0.2` through
//! `gpui_http_client` -> `zed-async-tar`, so the root workspace patches that
//! requirement to this crate. Every item is re-exported from the maintained
//! `xattr` 1.x release, whose `set`/`get`/`list` signatures are compatible.

pub use xattr_next::*;
