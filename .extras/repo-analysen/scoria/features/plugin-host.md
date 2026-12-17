# Scoria – Plugin-Host (experimentell)

[← Scoria](../README.md) · Vergleich: [../../vergleich/plugins.md](../../vergleich/plugins.md)

**Dateien**: crates/scoria-plugin/src/lib.rs, crates/scoria-plugin/wit/plugin.wit, tests/guest; examples/community-plugin (Startvorlage); tools/plugin-spike (Messvergleich wasmtime vs. extism).

## Details

- "Experimental capability-limited component host. No WASI, direct guest filesystem access, network, subprocesses or native artifact loading." (lib.rs)
- Speicherlimit 32 MiB (`StoreLimitsBuilder::new().memory_size(32 * 1024 * 1024)`, lib.rs Z. 267–268). Plugin-Dateien werden mit einem Größenlimit gelesen (`bounded_file`).
- Capabilities: `readVault`, `writeVault`, `pluginData`.
- WIT-Welt `plugin`: importiert `vault` (read, modify, files), `metadata` (file, resolve), `data` (load/save von data.json, wie Obsidians loadData/saveData), `workspace` (notice). Exportiert `commands`, `check`, `run`, `code-blocks`, `process` (Codeblock → Markdown).
- Community-JS-Plugins von Obsidian werden ausdrücklich nicht unterstützt (README.md "Compatibility tiers", Tier 4).

## Übernahme

Siehe die Gegenüberstellung in [../../vergleich/plugins.md](../../vergleich/plugins.md).
