# Plan 12 — Phase 4: Assets, Packaging & `v0.1.0` Release

- **Branch:** `build/phase4-packaging-and-release` (first), followed by `chore/release-v0.1.0` per [docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md) §7
- **Depends On:** Plan `06` (`ci/cross-platform-and-security`) and Plan `08` (`feat/daily-driver-polish`)
- **Target Release:** `v0.1.0`
- **Governing Docs:**
  - [AGENTS.md](../AGENTS.md)
  - [docs/roadmap.md](../docs/roadmap.md) (Phase 4)
  - [docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md) (§7 Versioning & Release Policy)
  - [docs/rules/definition-of-done.md](../docs/rules/definition-of-done.md)
  - [assets/README.md](../assets/README.md)
  - [CHANGELOG.md](../CHANGELOG.md)

---

## Goal

Prepare **painit** for public desktop distribution and ship **`v0.1.0` (Daily-Driver Release)** with official application branding/desktop metadata, repeatable packaging for **Linux** (Arch `PKGBUILD` + AppImage), **Windows**, and **macOS**, automated tag-driven GitHub Releases with SHA-256 checksums, and strict compliance with the Versioning & Release Policy.

---

## Owned Files (Scope Boundary)

Create/modify **only**:
- `assets/icons/**` & `assets/linux/{painit.desktop,dev.dvoi.painit.metainfo.xml}`
- `packaging/{arch/PKGBUILD,linux/...,windows/...,macos/...}`
- `.github/workflows/release.yml`
- [`Cargo.toml`](../Cargo.toml) (`[workspace.package].version` in release PR) & `Cargo.lock`
- [`docs/roadmap.md`](../docs/roadmap.md) & [`CHANGELOG.md`](../CHANGELOG.md)

---

## Step-by-Step Tasks

1. **Desktop Branding & Linux Metadata (`assets/`):**
   - Add crisp SVG/PNG application icons in `assets/icons/`.
   - Add `painit.desktop` (with `StartupWMClass=painit`, MIME/markdown association optional) and AppStream `dev.dvoi.painit.metainfo.xml` under `assets/linux/`.
   - Embed icon/metadata cleanly in `painit-app` where appropriate for Linux/Windows/macOS.
2. **Packaging Definitions (`packaging/`):**
   - **Linux (Primary):** Arch Linux `PKGBUILD` + AppImage build script (`linuxdeploy` / `appimagetool`).
   - **Windows:** Release `.zip` / `.msi` (`cargo-wix` or structured archive).
   - **macOS:** `.app` bundle + `.dmg` packaging script.
3. **Automated Release Pipeline (`.github/workflows/release.yml`):**
   - Trigger on `push` tags matching `v[0-9]+.[0-9]+.[0-9]+*`.
   - Enforce pre-release gates (`./scripts/check-repo.sh`, `cargo fmt`, `cargo clippy -D warnings`, `cargo test`, `cargo deny check`, `cargo audit`).
   - Build stripped release binaries and packages across Linux, Windows, and macOS, generate `SHA256SUMS.txt`, and publish a GitHub Release with release notes extracted from [`CHANGELOG.md`](../CHANGELOG.md).
4. **Execute `v0.1.0` Release Checklist ([docs/rules/workflow-and-git.md](../docs/rules/workflow-and-git.md) §7):**
   - In a dedicated PR `chore/release-v0.1.0`: confirm `[workspace.package].version = "0.1.0"` and `Cargo.lock`, promote `[Unreleased]` in [`CHANGELOG.md`](../CHANGELOG.md) to `## [0.1.0] - YYYY-MM-DD`, and update [`docs/roadmap.md`](../docs/roadmap.md) Phase 4 status.
   - Only **after** the PR lands on `main`, create and push annotated tag `v0.1.0` (`git tag -a v0.1.0 -m "Release v0.1.0" && git push origin v0.1.0`).

---

## Verification Commands (Run After Final Edit)

```bash
./scripts/check-repo.sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets
cargo test --workspace --doc
cargo deny check
cargo build --release -p painit-app
```

Plus clean-machine smoke check launching the packaged Linux binary/AppImage under Wayland and X11!
