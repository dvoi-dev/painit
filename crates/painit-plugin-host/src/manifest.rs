//! Plugin discovery and `plugin.toml` manifest validation.
//!
//! Manifests are parsed into `painit-core` contract types plus the host-owned
//! tier metadata. Entry points are confined to their plugin directory and are
//! canonicalized before use so a symlink cannot escape the sandbox root.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use painit_core::{CapabilitySet, ContentDigest, PluginId, PluginManifest};
use serde::{Deserialize, Serialize};

use crate::error::PluginHostError;

/// Maximum accepted plugin identifier length in bytes.
const MAX_PLUGIN_ID_BYTES: usize = 128;

/// Execution tier declared by a plugin manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginTier {
    /// Zero-code theme, keymap, or snippet extension.
    Declarative,
    /// Sandboxed WebAssembly component.
    Wasm,
}

impl PluginTier {
    /// Returns the manifest spelling of the tier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Declarative => "declarative",
            Self::Wasm => "wasm",
        }
    }
}

/// Kind of a declarative extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeclarativeKind {
    /// Color palette and theme tokens.
    Theme,
    /// Keybinding overrides.
    Keymap,
    /// Markdown snippet expansions.
    Snippets,
}

impl DeclarativeKind {
    /// Returns the manifest spelling of the declarative kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Keymap => "keymap",
            Self::Snippets => "snippets",
        }
    }
}

/// A validated plugin manifest plus host-owned discovery metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDescriptor {
    manifest: PluginManifest,
    tier: PluginTier,
    declarative_kind: Option<DeclarativeKind>,
    directory: PathBuf,
    entry_point: Option<PathBuf>,
    manifest_digest: ContentDigest,
}

impl PluginDescriptor {
    /// Returns the validated contract manifest.
    #[must_use]
    pub const fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    /// Returns the plugin execution tier.
    #[must_use]
    pub const fn tier(&self) -> PluginTier {
        self.tier
    }

    /// Returns the declarative extension kind, when applicable.
    #[must_use]
    pub const fn declarative_kind(&self) -> Option<DeclarativeKind> {
        self.declarative_kind
    }

    /// Returns the canonical plugin directory.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Returns the canonical entry point path, when the manifest declares one.
    #[must_use]
    pub fn entry_point(&self) -> Option<&Path> {
        self.entry_point.as_deref()
    }

    /// Returns the digest of the manifest file as it was read.
    #[must_use]
    pub const fn manifest_digest(&self) -> ContentDigest {
        self.manifest_digest
    }

    /// Returns the plugin identifier.
    #[must_use]
    pub const fn id(&self) -> &PluginId {
        &self.manifest.id
    }
}

/// One discovery failure that did not prevent other plugins from loading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDiagnostic {
    /// Manifest or directory that failed.
    pub path: PathBuf,
    /// Human-readable diagnostic.
    pub message: String,
}

/// Result of scanning one or more plugin roots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryReport {
    plugins: Vec<PluginDescriptor>,
    diagnostics: Vec<PluginDiagnostic>,
}

impl DiscoveryReport {
    /// Returns the successfully validated plugins, sorted by identifier.
    #[must_use]
    pub fn plugins(&self) -> &[PluginDescriptor] {
        &self.plugins
    }

    /// Returns diagnostics for plugins that could not be validated.
    #[must_use]
    pub fn diagnostics(&self) -> &[PluginDiagnostic] {
        &self.diagnostics
    }

    /// Returns whether no valid plugin was discovered.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Consumes the report and returns its parts.
    #[must_use]
    pub fn into_parts(self) -> (Vec<PluginDescriptor>, Vec<PluginDiagnostic>) {
        (self.plugins, self.diagnostics)
    }
}

/// Raw `plugin.toml` shape, including host-owned tier metadata.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    id: PluginId,
    name: String,
    version: String,
    api_version: u32,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    capabilities: CapabilitySet,
    tier: PluginTier,
    #[serde(default)]
    kind: Option<DeclarativeKind>,
    #[serde(default)]
    entry_point: Option<String>,
}

/// Discovers plugins directly under each root.
///
/// A root that is itself a plugin directory is also accepted. Missing roots are
/// ignored so optional vault and user directories can be passed
/// unconditionally. Invalid plugins are reported as diagnostics while valid
/// plugins are still returned.
/// Maximum directory entries inspected per plugin root.
const MAX_ENTRIES_PER_ROOT: usize = 512;

/// Maximum plugins returned by one discovery pass.
const MAX_DISCOVERED_PLUGINS: usize = 256;

#[must_use]
pub fn discover(roots: &[PathBuf]) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();
    let mut seen = BTreeSet::new();

    for root in roots {
        if root.join("plugin.toml").is_file() {
            collect_manifest(root, &mut report, &mut seen);
            continue;
        }

        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                report.diagnostics.push(PluginDiagnostic {
                    path: root.clone(),
                    message: format!("failed to read plugin root: {error}"),
                });
                continue;
            }
        };

        // Directory iteration order is filesystem-dependent. Sorting before the
        // cap makes both the selected subset and duplicate-plugin winners
        // deterministic.
        let mut directory_entries = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    report.diagnostics.push(PluginDiagnostic {
                        path: root.clone(),
                        message: format!("failed to read plugin directory entry: {error}"),
                    });
                    continue;
                }
            };
            directory_entries.push(entry);
        }
        directory_entries.sort_by_key(std::fs::DirEntry::path);
        if directory_entries.len() > MAX_ENTRIES_PER_ROOT {
            report.diagnostics.push(PluginDiagnostic {
                path: root.clone(),
                message: format!(
                    "plugin discovery inspected only the first {MAX_ENTRIES_PER_ROOT} entries"
                ),
            });
        }

        for entry in directory_entries.into_iter().take(MAX_ENTRIES_PER_ROOT) {
            if seen.len() >= MAX_DISCOVERED_PLUGINS {
                report.diagnostics.push(PluginDiagnostic {
                    path: root.clone(),
                    message: format!(
                        "plugin discovery stopped after {MAX_DISCOVERED_PLUGINS} plugins"
                    ),
                });
                break;
            }
            let path = entry.path();
            // Never follow symlinked plugin directories out of the root.
            let is_real_directory = entry
                .file_type()
                .is_ok_and(|file_type| file_type.is_dir() && !file_type.is_symlink());
            if !is_real_directory || !path.join("plugin.toml").is_file() {
                continue;
            }
            collect_manifest(&path, &mut report, &mut seen);
        }
    }

    report
        .plugins
        .sort_by(|left, right| left.manifest.id.cmp(&right.manifest.id));
    report
}

/// Loads one plugin directory into the discovery report.
fn collect_manifest(directory: &Path, report: &mut DiscoveryReport, seen: &mut BTreeSet<PluginId>) {
    let manifest_path = directory.join("plugin.toml");
    match load_descriptor(&manifest_path) {
        Ok(descriptor) => {
            if seen.insert(descriptor.manifest.id.clone()) {
                report.plugins.push(descriptor);
            } else {
                report.diagnostics.push(PluginDiagnostic {
                    path: manifest_path,
                    message: format!(
                        "duplicate plugin identifier `{}`; keeping the first discovery",
                        descriptor.manifest.id
                    ),
                });
            }
        }
        Err(error) => report.diagnostics.push(PluginDiagnostic {
            path: manifest_path,
            message: error.to_string(),
        }),
    }
}

/// Parses, validates, and confines a `plugin.toml` manifest.
///
/// # Errors
///
/// Returns [`PluginHostError`] when the file cannot be read or parsed, the
/// `painit-core` manifest invariant fails, a tier-specific field is missing or
/// contradictory, or the entry point escapes or is missing from the plugin
/// directory.
pub fn load_descriptor(manifest_path: &Path) -> Result<PluginDescriptor, PluginHostError> {
    let text = crate::io::read_bounded_string(manifest_path, crate::io::MANIFEST_MAX_BYTES)?;
    let raw: ManifestFile = toml::from_str(&text).map_err(|source| PluginHostError::Toml {
        path: manifest_path.to_path_buf(),
        source: Box::new(source),
    })?;

    let manifest = PluginManifest {
        id: raw.id,
        name: raw.name,
        version: raw.version,
        api_version: raw.api_version,
        description: raw.description,
        capabilities: raw.capabilities,
        entry_point: raw.entry_point.clone(),
    };
    manifest.validate()?;
    if manifest.id.as_str().len() > MAX_PLUGIN_ID_BYTES {
        return Err(PluginHostError::InvalidManifest {
            plugin: manifest.id.as_str().chars().take(32).collect(),
            field: "id",
            reason: format!("plugin identifiers must not exceed {MAX_PLUGIN_ID_BYTES} bytes"),
        });
    }

    let plugin = manifest.id.to_string();
    let directory = manifest_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canonical_directory =
        fs::canonicalize(directory).map_err(|source| PluginHostError::Io {
            path: directory.to_path_buf(),
            source,
        })?;

    let entry = match raw.tier {
        PluginTier::Wasm => {
            if raw.kind.is_some() {
                return Err(PluginHostError::InvalidManifest {
                    plugin,
                    field: "kind",
                    reason: "the `wasm` tier must not declare a declarative kind".to_owned(),
                });
            }
            let entry = raw.entry_point.as_deref().ok_or_else(|| {
                PluginHostError::MissingManifestField {
                    plugin: manifest.id.to_string(),
                    field: "entry_point",
                    tier: PluginTier::Wasm.as_str(),
                }
            })?;
            let entry = validate_entry(&canonical_directory, &manifest.id, entry)?;
            if !has_extension(&entry, "wasm") {
                return Err(PluginHostError::InvalidManifest {
                    plugin: manifest.id.to_string(),
                    field: "entry_point",
                    reason: "the `wasm` tier requires a `.wasm` component".to_owned(),
                });
            }
            Some(entry)
        }
        PluginTier::Declarative => {
            if raw.kind.is_none() {
                return Err(PluginHostError::MissingManifestField {
                    plugin: manifest.id.to_string(),
                    field: "kind",
                    tier: PluginTier::Declarative.as_str(),
                });
            }
            let entry = raw.entry_point.as_deref().ok_or_else(|| {
                PluginHostError::MissingManifestField {
                    plugin: manifest.id.to_string(),
                    field: "entry_point",
                    tier: PluginTier::Declarative.as_str(),
                }
            })?;
            let entry = validate_entry(&canonical_directory, &manifest.id, entry)?;
            if !has_extension(&entry, "toml") && !has_extension(&entry, "json") {
                return Err(PluginHostError::InvalidManifest {
                    plugin: manifest.id.to_string(),
                    field: "entry_point",
                    reason: "declarative entry points must be `.toml` or `.json`".to_owned(),
                });
            }
            Some(entry)
        }
    };

    Ok(PluginDescriptor {
        manifest,
        tier: raw.tier,
        declarative_kind: raw.kind,
        directory: canonical_directory,
        entry_point: entry,
        manifest_digest: ContentDigest::of(text.as_bytes()),
    })
}

/// Rejects absolute or parent-escaping entry points and confines the result to
/// the canonical plugin directory.
fn validate_entry(
    canonical_directory: &Path,
    plugin: &PluginId,
    entry: &str,
) -> Result<PathBuf, PluginHostError> {
    if entry.trim().is_empty() {
        return Err(PluginHostError::MissingManifestField {
            plugin: plugin.to_string(),
            field: "entry_point",
            tier: "plugin",
        });
    }
    let relative = Path::new(entry);
    if relative.is_absolute()
        || !relative
            .components()
            .any(|component| matches!(component, Component::Normal(_)))
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return Err(PluginHostError::EntryPointEscape {
            plugin: plugin.to_string(),
            entry: entry.to_owned(),
        });
    }

    let candidate = canonical_directory.join(relative);
    let canonical_entry = fs::canonicalize(&candidate).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            PluginHostError::EntryPointMissing {
                plugin: plugin.to_string(),
                entry: entry.to_owned(),
            }
        } else {
            PluginHostError::Io {
                path: candidate,
                source,
            }
        }
    })?;

    if !canonical_entry.starts_with(canonical_directory) {
        return Err(PluginHostError::EntryPointEscape {
            plugin: plugin.to_string(),
            entry: entry.to_owned(),
        });
    }
    if !canonical_entry.is_file() {
        return Err(PluginHostError::EntryPointMissing {
            plugin: plugin.to_string(),
            entry: entry.to_owned(),
        });
    }
    Ok(canonical_entry)
}

/// Returns whether `path` has the given case-insensitive extension.
fn has_extension(path: &Path, expected: &str) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}
