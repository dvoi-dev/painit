# Desktop Assets (`assets/`)

This directory holds static application assets for **painit**, such as application icons, tray/toolbar vector or raster graphics, bundled fonts, and desktop metadata resources (e.g., `.desktop` manifests or packaging artwork).

## Rules for `assets/`

1. **Binary & line-ending hygiene:** Binary formats (`*.png`, `*.jpg`, `*.ico`, `*.icns`, `*.woff2`, `*.ttf`, `*.otf`) are governed by [`.gitattributes`](../.gitattributes) so Git treats them strictly as binary without line-ending mangling.
2. **Licensing:** Every third-party font, icon set, or graphic added here must have a verified, redistribution-compatible open license documented alongside the asset (e.g., an attribution or `LICENSE` file in the asset subdirectory).
3. **Size discipline:** Keep assets lean and appropriately sized for desktop packaging. Do not commit raw source design exports (e.g., multi-hundred-megabyte PSD/Figma dumps) or build artifacts.
4. **Pure-Rust desktop alignment:** Assets are bundled or loaded by `painit-ui` / `painit-app` according to [docs/architecture/overview.md](../docs/architecture/overview.md) and [AGENTS.md](../AGENTS.md).
5. **No `.gitkeep` clutter:** This `README.md` keeps `assets/` tracked cleanly in Git during Phase 0.

## Branding

- `branding/painit-logo.svg` is the canonical **painit** mark and the source for every raster icon.
- `icons/painit-{16,32,48,64,128,256,512,1024}.png` are RGBA PNG exports generated from that SVG. `painit-256.png` is embedded by `painit-ui` and passed to GPUI as the X11 window icon; the remaining sizes are available for desktop packaging.
