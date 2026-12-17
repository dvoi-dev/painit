# Scoria – Build, Konfiguration, Deployment, Tests

[← Scoria](README.md)

## Build (CLAUDE.md "Commands")

~~~sh
cargo test --workspace                       # alle Bibliothekstests
cargo run --release -p scoria -- <vault> [--note "Name#Heading"]
cargo run --release -p scoria -- --help
SCORIA_ROUNDTRIP_VAULT=<vault> cargo test -p scoria-text --test writer_roundtrip
~~~

Ein `justfile` kapselt alle Befehle. Unter NixOS liefert `shell.nix` die X11/Wayland/Vulkan-Bibliotheken für gpui. gpui ist exakt gepinnt und soll nur einzeln und nach einem Test auf echter GPU aktualisiert werden (CLAUDE.md).

## Konfiguration (Env-Namen)

SCORIA_CONFIG_DIR, SCORIA_FRAME (native/hidden Fensterrahmen), SCORIA_INSTANCE_DIR, SCORIA_SINGLE_INSTANCE, SCORIA_CARET_BLINK, SCORIA_DEBUG_STATUS, SCORIA_ROUNDTRIP_VAULT; für scoria-mcp: SCORIA_MCP_BIN, SCORIA_MCP_REPO, SCORIA_MCP_SOCKET, SCORIA_MCP_SCREENSHOT, SCORIA_MCP_TIMEOUT_MS; für scoria-llm-mcp: SCORIA_LLM_URL, SCORIA_LLM_MODEL, SCORIA_LLM_KEY, SCORIA_LLM_TIMEOUT_MS, SCORIA_LLM_MAX_BYTES. Dazu `.mcp.json` und `opencode.json` im Repo-Root für Agenten-Tools.

## CI und Release

- **Doppelt**: .github/workflows/ (ci.yml, release.yml) und .forgejo/workflows/ (ci.yml, release.yml).
- ci.yml: `cargo fmt --check`, `cargo test --workspace --exclude scoria`, `cargo clippy`. Danach ein separater App-Build mit Start-Check (`tools/ci/launch-check.sh`).
- release.yml: Prüft, ob der Tag zur Cargo.toml passt. Dann eine Matrix pro Ziel mit Build, App-Start auf virtuellem Display und Paketierung, anschließend Veröffentlichung mit stabilen Download-Namen. macOS-Bundle über tools/macos-app, Linux-Desktop-Eintrag über tools/linux-desktop.

## Beim Nachbauen beachten

- Die CI hält die schnellen Tests der Bibliotheken getrennt vom langsamen UI-Build.
- Ein Start-Check des gebauten Artefakts ist ein günstiger Smoke-Test.
