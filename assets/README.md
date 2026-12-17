# Desktop Assets (`assets/`)

This directory holds static application assets for **painit**, such as application icons, tray/toolbar vector or raster graphics, bundled fonts, and desktop metadata resources (e.g., `.desktop` manifests or packaging artwork).

## Rules for `assets/`

1. **Binary & line-ending hygiene:** Binary formats (`*.png`, `*.jpg`, `*.ico`, `*.icns`, `*.woff2`, `*.ttf`, `*.otf`) are governed by [`.gitattributes`](../.gitattributes) so Git treats them strictly as binary without line-ending mangling.
2. **Licensing:** Every third-party font, icon set, or graphic added here must have a verified, redistribution-compatible open license documented alongside the asset (e.g., an attribution or `LICENSE` file in the asset subdirectory).
3. **Size discipline:** Keep assets lean and appropriately sized for desktop packaging. Do not commit raw source design exports (e.g., multi-hundred-megabyte PSD/Figma dumps) or build artifacts.
4. **Pure-Rust desktop alignment:** Assets are bundled or loaded by `painit-ui` / `painit-app` according to [docs/architecture/overview.md](../docs/architecture/overview.md) and [AGENTS.md](../AGENTS.md).

## Branding

- `branding/painit-logo.svg` is the canonical **painit** mark and the source for every raster icon.
- `icons/painit-{16,32,48,64,128,256,512,1024}.png` are RGBA PNG exports generated from that SVG. `painit-256.png` is embedded by `painit-ui` and passed to GPUI as the X11 window icon; the remaining sizes are available for desktop packaging.

## Interface icons

- `icons/ui/*.svg` are the 24×24 interface icons `painit-ui` embeds. Most are taken or adapted from [Lucide](https://lucide.dev) under `icons/ui/LICENSE-Lucide.txt` (ISC, with portions from Feather under MIT); the rest are drawn for painit in the same style.

## Fonts

- `fonts/Inter-*.ttf` are the interface faces Mermaid diagrams are shaped in, under `fonts/LICENSE-Inter.txt` (SIL OFL 1.1).
- `fonts/OFL-KaTeX.txt` and `fonts/FONT_NOTICE-KaTeX.txt` carry the SIL OFL 1.1 notice for the KaTeX faces that `painit-rich` embeds from `ratex-katex-fonts` for `$x$` and `$$x$$`.

## Linux desktop entry

- `linux/painit.desktop` is the template for `$XDG_DATA_HOME/applications`: it
  claims folders, Markdown files, and the `painit://` scheme, and passes its
  argument to `painit %u`. `linux/README.md` lists the icon and `app_id` values
  an installer must keep in step.
- `linux/dev.dvoi.painit.metainfo.xml` is the AppStream metadata for software
  centers; `scripts/check-repo.sh` keeps its id and launchable in step with the
  desktop entry and the GPUI `app_id`.
