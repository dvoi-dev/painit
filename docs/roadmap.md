# Roadmap

Features and work still to come, grouped by area. Remove an entry in the PR that finishes it.

## Settings & Obsidian Compatibility

- Read and write the vault's `.obsidian/` folder so a vault opens with its existing Obsidian settings, workspace, and graph

## Quality, Performance & Linux Release

- Manual check of IME, HiDPI, and clean shutdown on Wayland and X11

## Design

- Design update (Not allowed to work on)

## Later

- Page preview: hover popover for wikilinks, Markdown links, embeds, headings, panes, and graph nodes, including editing inside the popover
- Spell checking, per vault and per language, with Hunspell dictionaries, suggestions, and Add to dictionary
- Accessibility: screen reader support and keyboard focus
- Localized interface, starting with German (English-only until then)
- Windows and macOS packages (Linux remains the primary focus first)

## Suggested Order & Dependencies

1. **Linux Release & Stability:** Wayland/X11 manual check (owner).
2. **Obsidian compatibility:** read and write `.obsidian/` so a vault opens with its existing settings, workspace, and graph.
3. **Page preview:** wire the existing hover preview renderer to wikilinks, Markdown links, embeds, headings, panes, and graph nodes, including editing inside the popover.
4. **Accessibility:** keyboard focus and screen reader support, before new UI surfaces land.
5. **Spell checking:** Hunspell dictionaries, suggestions, and Add to dictionary.
6. **Localized interface:** German first, once the strings of the features above exist.
7. **Windows and macOS packages:** last, once the feature set is stable.
8. **Design update:** when the owner allows it.
