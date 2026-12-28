//! Embeds the build identity used by `--version`, MCP, and crash reports.
//!
//! Release builds (`PAINIT_RELEASE_BUILD=1`, set by the Release workflow)
//! expose `vX.Y.Z (<short-sha>)`. Development builds derive
//! `vX.Y.Z-dev+<commits-since-tag>.<short-sha>` and append `, dirty` when the
//! working tree has uncommitted changes. `PAINIT_SEMVER` is always the clean
//! workspace version.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest_dir =
        std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(PathBuf::new, PathBuf::from);
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    // Watch only files that change the embedded identity. Watching the whole
    // repository would rerun this script on every edit and defeat incremental
    // builds; Cargo already rebuilds the crate when its own sources change.
    emit_rerun_path(&workspace_root.join("Cargo.toml"));
    emit_rerun_path(&workspace_root.join("Cargo.lock"));
    emit_rerun_path(Path::new("build.rs"));
    emit_rerun("cargo:rerun-if-env-changed=PAINIT_RELEASE_BUILD");

    if let Some(git_dir) = git_output(&workspace_root, &["rev-parse", "--absolute-git-dir"]) {
        let git_dir = PathBuf::from(git_dir);
        // The index is deliberately not watched: `git add` rewrites it without
        // changing whether the tree is dirty, and watching it reran this
        // script on every staging step. HEAD and the branch ref cover commits.
        emit_rerun_path(&git_dir.join("HEAD"));
        emit_rerun_path(&git_dir.join("packed-refs"));
        if let Some(branch) = git_output(&workspace_root, &["symbolic-ref", "--short", "HEAD"]) {
            emit_rerun_path(&git_dir.join("refs").join("heads").join(branch));
        }
    }

    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let short_sha = git_output(&workspace_root, &["rev-parse", "--short=7", "HEAD"])
        .or_else(|| {
            std::env::var("GITHUB_SHA")
                .ok()
                .map(|sha| sha.chars().take(7).collect())
        })
        .unwrap_or_else(|| "unknown".to_owned());
    let commits_since_tag = commits_since_tag(&workspace_root);
    let dirty = git_output(&workspace_root, &["status", "--porcelain"])
        .is_some_and(|status| !status.is_empty());
    let release_build = std::env::var("PAINIT_RELEASE_BUILD").as_deref() == Ok("1");

    let display = if release_build {
        format!("v{version} ({short_sha})")
    } else {
        let mut value = format!("v{version}-dev+{commits_since_tag}.{short_sha}");
        if dirty {
            value.push_str(", dirty");
        }
        value
    };

    emit_env("PAINIT_VERSION", &display);
    emit_env("PAINIT_SEMVER", &version);
    emit_env("PAINIT_GIT_HASH", &short_sha);
    emit_env("PAINIT_GIT_DIRTY", if dirty { "1" } else { "0" });
}

fn commits_since_tag(workspace_root: &Path) -> String {
    if let Some(described) = git_output(
        workspace_root,
        &[
            "describe",
            "--tags",
            "--match",
            "v[0-9]*.[0-9]*.[0-9]*",
            "--long",
            "--abbrev=7",
            "HEAD",
        ],
    ) {
        let mut parts = described.rsplitn(3, '-');
        let _sha = parts.next();
        if let Some(distance) = parts.next()
            && !distance.is_empty()
            && distance.chars().all(|c| c.is_ascii_digit())
        {
            return distance.to_owned();
        }
    }
    git_output(workspace_root, &["rev-list", "--count", "HEAD"]).unwrap_or_else(|| "0".to_owned())
}

fn git_output(workspace_root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(workspace_root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    Some(text.trim().to_owned())
}

fn emit_rerun_path(path: &Path) {
    if path.exists() {
        emit_rerun(&format!("cargo:rerun-if-changed={}", path.display()));
    }
}

fn emit_rerun(directive: &str) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{directive}");
}

fn emit_env(name: &str, value: &str) {
    emit_rerun(&format!("cargo:rustc-env={name}={value}"));
}
