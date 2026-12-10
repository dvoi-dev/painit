# Roadmap

Features and work still to come, in no particular order. Remove an entry in the PR that finishes it.

- Persistent index cache for faster startup on large vaults (needs an ADR)
- Paste and drop images into notes
- Auto-close brackets and Markdown syntax while typing (the settings exist, the behavior does not)
- Keyboard navigation in the backlinks and tags panels
- Performance test with a 5,000-note vault
- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11
- Linux packages: Arch `PKGBUILD` and AppImage
- AppStream metadata
- Automated release builds with checksums
- Connect Wasm plugins to the real vault (they only see an in-memory copy today)
- Plugin SDK with an authoring guide
- Windows and macOS packages
- Replace `chrono` with `jiff`
