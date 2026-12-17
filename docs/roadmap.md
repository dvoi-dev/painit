# Roadmap

Features and work still to come, in no particular order. Remove an entry in the PR that finishes it.

- Paste and drop images and attachments into notes, with a configurable attachment folder and file-name rules
- Performance test with a 5,000-note vault
- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11
- Linux packages: Arch `PKGBUILD` and AppImage
- AppStream metadata
- Automated release builds with checksums
- Connect Wasm plugins to the real vault (they only see an in-memory copy today)
- Plugin SDK with an authoring guide and an example plugin
- Plugin manager in the settings: install, enable, disable, and update plugins
- Windows and macOS packages
- Export a note to PDF and HTML
- Find and replace across the whole vault
- Spell checking, per vault and per language
- Word and character count, reading time, and a status bar
- Wire the remaining catalog commands (formatting, export) into the desktop shell so the palette is complete
- Outline editing: drag headings to move sections, fold and unfold sections
- Theme browser and CSS-style snippets loaded from plugin manifests
- Localized interface, starting with German
- Web clipper replacement: turn a URL or clipboard HTML into a Markdown note
- Per-note version history with diffs, optionally backed by Git
- Audio and voice notes
- Flashcards with spaced repetition
- Accessibility: screen reader support, keyboard focus, and a high-contrast theme
- Measurable performance and memory budgets in CI
- Local crash reports
- A sample "getting started" vault
