# Themes and CSS snippets

painit's default look is its own **monochrome** dark palette. Vault themes
and CSS snippets live in the vault's `.painit/` directory, never in
`.obsidian/`, and are managed from **Settings → Appearance**.

## Installing a theme

A theme is either a directory or a single file under `.painit/themes/`:

```text
.painit/themes/
  nord/
    theme.css
    manifest.json
  solarized.css
```

- A theme directory holds `theme.css` and an optional `manifest.json` with
  `name`, `author`, and `version`. The directory name is the theme id.
- A single `.css` file uses its file stem as both id and display name.
- A hidden entry, an entry without `theme.css`, or a path that resolves outside
  the vault is ignored.
- When a directory and a file share an id, the directory theme wins.

`manifest.json` is optional and tolerant; missing or malformed fields fall
back to the directory name.

## Writing theme CSS

Stylesheets use Obsidian's CSS custom properties. The scanner reads
custom-property declarations under `:root`, `html`, `body`, `.theme-dark`,
`.theme-light`, and their compounds, and ignores other selectors. A dark theme
therefore overrides tokens on the dark class:

```css
.theme-dark {
  --color-base-00: #2e3440;
  --color-base-10: #3b4252;
  --color-base-30: #4c566a;
  --color-base-70: #d8dee9;
  --color-base-100: #eceff4;
  --interactive-accent: #88c0d0;
  --interactive-accent-hover: #8fbcbb;
}
```

Values resolve through `var()` chains against painit's defaults, so overriding
`--color-base-00` also moves every token that derives from it. A token the
sheet does not mention, or one with a malformed value, keeps the monochrome
default.

## Managing themes in Settings

**Settings → Appearance** lists the default palette and every installed theme.
Selecting a row writes `cssTheme` to `.painit/appearance.json` and applies the
theme immediately; selecting **Default** writes an empty string. **Rescan**
re-reads `.painit/themes/` and `.painit/snippets/` after files change on disk.

**Browse** in the Themes header opens the **Theme browser** modal with the
default palette, every installed vault theme, and declarative theme plugins.
Each row shows its source and metadata; **Use** applies a vault theme or a
theme plugin (clearing `cssTheme`), and **Enable** turns on a disabled theme
plugin first.

The active theme applies to open popouts, workspace windows, canvases, bases,
PDF views, and the graph as well as the main workspace. An enabled declarative
theme plugin is still used when no `.painit/themes/` theme is selected.

**High contrast** in **Settings → Appearance → Interface** (or the Theme
browser) applies a black-background, white-text, yellow-accent palette on top
of the active theme and stores `highContrast` in `.painit/appearance.json`.

## Accent color

**Settings → Appearance** also includes an **Accent color** picker with a
**Default** reset swatch, eight preset colours, and a **Custom hex** editor
(`#RGB` or `#RRGGBB`). Choosing a colour saves `accentColor` to
`.painit/appearance.json` and overrides `accent`, `accent-hover`, `on-primary`
(picked automatically for contrast), `primary`, `secondary`, `link`, and
`selection` on top of the active theme across all open windows. Selecting
**Default** or **Reset** clears `accentColor` and restores the active theme's
accent.

## CSS snippets

Files in `.painit/snippets/<name>.css` appear as toggles in the same tab.
Enabling one writes its name to `enabledCssSnippets` in `appearance.json`; the
snippet is applied after the active theme, so its tokens win. Snippets use the
same custom-property scanner as themes; declare overrides on `.theme-dark` (or
`body.theme-dark`) so they outrank the built-in dark declarations:

```css
/* .painit/snippets/wide-tables.css */
.theme-dark {
  --text-normal: #eceff4;
}
```

Disabling a snippet removes its name from `enabledCssSnippets`; the CSS file
itself stays on disk.

## Files

| Path | Purpose |
| --- | --- |
| `.painit/themes/<id>/theme.css` | A directory theme's stylesheet |
| `.painit/themes/<id>/manifest.json` | Optional `name`, `author`, and `version` |
| `.painit/themes/<id>.css` | A single-file theme |
| `.painit/snippets/<name>.css` | A CSS snippet |
| `.painit/appearance.json` | `cssTheme` and `enabledCssSnippets` selection |
