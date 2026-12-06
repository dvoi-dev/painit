# Desktop Assets (`assets/`)

This directory holds static application assets for **dvoix**, such as application icons, tray/toolbar vector or raster graphics, bundled fonts, and desktop metadata resources (e.g., `.desktop` manifests or packaging artwork).

## Rules for `assets/`

1. **Binary & line-ending hygiene:** Binary formats (`*.png`, `*.jpg`, `*.ico`, `*.icns`, `*.woff2`, `*.ttf`, `*.otf`) are governed by [`.gitattributes`](../.gitattributes) so Git treats them strictly as binary without line-ending mangling.
2. **Licensing:** Every third-party font, icon set, or graphic added here must have a verified, redistribution-compatible open license documented alongside the asset (e.g., an attribution or `LICENSE` file in the asset subdirectory).
3. **Size discipline:** Keep assets lean and appropriately sized for desktop packaging. Do not commit raw source design exports (e.g., multi-hundred-megabyte PSD/Figma dumps) or build artifacts.
4. **Pure-Rust desktop alignment:** Assets are bundled or loaded by `dvoix-ui` / `dvoix-app` according to [docs/architecture/overview.md](../docs/architecture/overview.md) and [AGENTS.md](../AGENTS.md).
5. **No `.gitkeep` clutter:** This `README.md` keeps `assets/` tracked cleanly in Git during Phase 0.
