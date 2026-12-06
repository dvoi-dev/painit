# `xattr` compatibility shim

The published `xattr 0.2.3` crate references `libc::ENOATTR` unconditionally on
Linux, but `libc 0.2.190` removed that constant. GPUI 0.2.2 reaches
`xattr ^0.2` through `gpui_http_client` -> `zed-async-tar`, which makes a clean
workspace build impossible without a fix.

This crate is versioned `0.2.4` and re-exports the maintained `xattr` 1.x API so
the transitive requirement resolves without pinning `libc` (and therefore
`tokio`/`mio`) backwards. `zed-async-tar` only calls `xattr::set`, whose
signature is unchanged between 0.2 and 1.x.

Remove the `[patch.crates-io]` entry in the root `Cargo.toml` once GPUI depends
on `xattr >= 1`.
