# noura – Build, Konfiguration, Deployment, Tests

[← noura](README.md)

## Build (README.md "Run Noura from source")

~~~sh
rustup toolchain install
rustup target add wasm32-wasip2
scripts/build-shipped-plugins.sh   # baut die Erstanbieter-Plugins nach apps/desktop/packaging/plugins
cargo run -p desktop
~~~

Voraussetzungen: rustup, auf x86 NASM ≥ 2.14 (AVIF-Decoder), unter Windows Git Bash. Für die Website: `bun install`, `bun run dev:website`.

## CI-Checks (README.md "Develop Noura")

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, `cargo test --workspace --locked`, `cargo deny check` (Lizenzen und Advisories, deny.toml). Workflows in .github/workflows/: ci, rust-tests, fuzz, scale, speech-nightly, toolchains, release, lost-runners. Secret-Scan per gitleaks (gitleaks.toml).

## Konfiguration Sync-Server (nur Namen, aus Code und .dokploy/docker-compose.sync-v2.yml)

- Basis: NOURA_PUBLIC_ORIGIN, NOURA_LISTEN, NOURA_DATA_DIR, NOURA_DATABASE_URL (leer = SQLite), NOURA_SERVER_SECRET / NOURA_SERVER_SECRET_FILE, NOURA_TRUSTED_PROXY_HEADER, NOURA_MAX_CONNECTIONS
- Konten/Mail: NOURA_ALLOWED_EMAILS, NOURA_BLOCKED_EMAIL_DOMAINS, NOURA_SIGN_UPS_PER_DAY, NOURA_MAIL_FROM, NOURA_SMTP_URL, NOURA_RESEND_API_KEY, NOURA_RESEND_ENDPOINT
- Limits: NOURA_RATE_SIGN_IN_PER_MINUTE, NOURA_RATE_PUSHES_PER_SECOND, NOURA_RATE_PUSH_BYTES_PER_MINUTE, NOURA_RATE_READ_BYTES_PER_MINUTE, NOURA_RATE_UPLOAD_BYTES_PER_MINUTE, NOURA_RATE_BOOTSTRAP_BYTES_PER_MINUTE, NOURA_RATE_OTHER_REQUESTS_PER_MINUTE, NOURA_WORKSPACE_QUOTA_BYTES, NOURA_RETAINED_BYTES
- Billing (Polar): NOURA_POLAR_ACCESS_TOKEN, NOURA_POLAR_API, NOURA_POLAR_PRODUCTS, NOURA_POLAR_WEBHOOK_SECRET, NOURA_MERCHANT_*, NOURA_TERMS_URL(_FR)

Die Desktop-App speichert Provider-Keys im Credential Store des Betriebssystems (Dienst `org.noura.ai`). In `ai/providers.json` (Laufzeitpfad im App-Datenordner der Desktop-App, keine Datei im Repo) steht nur eine Referenz darauf (docs/architecture/ai-runtime.md "Boundaries").

## Deployment

- **Desktop**: .github/workflows/release.yml prüft, ob der Tag auf main liegt, zur Version passt und die CI grün ist. Danach entstehen Pakete per cargo-packager 0.11.8 (unter anderem AppImage), Apple-Signierung und Notarisierung. Jedes Paket wird installiert und gestartet, bevor es hochgeladen wird.
- **Sync-Server**: Multi-Stage-Dockerfile (crates/sync-server/Dockerfile): rust:1.99.1-alpine → alpine:3.22, Non-root-User 10001, Befehle `serve`, `migrate` und `healthcheck`. Dokploy-Compose mit Traefik (.dokploy/). Self-Hosting-Anleitung in docs/self-hosting.md.

## Beim Nachbauen beachten

- Lizenzprüfung in der CI (cargo deny) und Secret-Scan (gitleaks) lassen sich in jeden Stack übertragen.
- "Release erst, wenn das Paket installiert und gestartet wurde" ist ein günstiger Smoke-Test.
