# Roadmap

Features and work still to come, grouped by area. Remove an entry in the PR that finishes it.

## Git, Integrations & Automation

- Built-in Git manager as a default core plugin, including per-note version history and diffs

## Plugins & Themes

- Connect Wasm plugins to the real vault (they only see an in-memory copy today)
- Apply keymap plugins and Wasm Markdown transforms at runtime
- Theme browser and CSS-style snippets loaded from plugin manifests
- Plugin manager in the settings: install, enable, disable, and update plugins
- Plugin SDK with an authoring guide and an example plugin

## Quality, Performance & Linux Release

- Obsidian-style autosave: save the active note automatically about two seconds after typing starts and every two seconds while typing continues, keep `Mod+S` immediate, and flush pending edits on close, vault switch, and focus loss
- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11

## Design

- Design update (Not allowed to work on)

## Later

- Page preview (hover popover for `[[wikilinks]]`)
- Web clipper replacement: turn a URL or clipboard HTML into a Markdown note
- Export a note to PDF and HTML (including the export catalog commands)
- Spell checking, per vault and per language
- Audio and voice notes
- Accessibility: screen reader support, keyboard focus, and a high-contrast theme
- Localized interface, starting with German (English-only until then)
- Windows and macOS packages (Linux remains the primary focus first)

## Suggested Order & Dependencies

1. **Linux Release & Stability:** Wayland/X11 manual check.
2. **Git Access:** Built-in Git manager with per-note history and diffs.
3. **Plugin Ecosystem (strict order):** Real vault access for Wasm plugins → runtime keymaps/transforms, CSS snippets, and theme browser → settings plugin manager → Plugin SDK, authoring guide, and example plugin once the API is stable.
4. **Later:** Work through the deferred items in the **Later** section above.
