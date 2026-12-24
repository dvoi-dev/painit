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
    style_paths: Vec<PathBuf>,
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

    /// Returns the validated `.css` style files declared by the manifest.
    #[must_use]
    pub fn style_paths(&self) -> &[PathBuf] {
        &self.style_paths
    }

    /// Reads every declared style file as bounded UTF-8 CSS text.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when a style path was swapped to a symlink
    /// outside the plugin directory, is missing, or exceeds the style size
    /// limit.
    pub fn read_style_sheets(&self) -> Result<Vec<String>, PluginHostError> {
        let mut sheets = Vec::with_capacity(self.style_paths.len());
        for style in &self.style_paths {
            let canonical = fs::canonicalize(style).map_err(|source| {
                if source.kind() == std::io::ErrorKind::NotFound {
                    PluginHostError::EntryPointMissing {
                        plugin: self.id().to_string(),
                        entry: style.to_string_lossy().into_owned(),
                    }
                } else {
                    PluginHostError::Io {
                        path: style.clone(),
                        source,
                    }
                }
            })?;
            if !canonical.starts_with(&self.directory) {
                return Err(PluginHostError::EntryPointEscape {
                    plugin: self.id().to_string(),
                    entry: style.to_string_lossy().into_owned(),
                });
            }
            sheets.push(crate::io::read_bounded_string(
                &canonical,
                crate::io::STYLE_MAX_BYTES,
            )?);
        }
        Ok(sheets)
    }

    /// Returns the digest of the manifest file as it was read.
    #[must_use]
    pub const fn manifest_digest(&self) -> ContentDigest {
        self.manifest_digest
    }

    /// Reads the declared entry point and returns the digest of its bytes.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError`] when the descriptor has no entry point, the
    /// entry is missing, escaped the plugin directory, or exceeds the size
    /// limit for its tier.
    pub fn entry_digest(&self) -> Result<ContentDigest, PluginHostError> {
        let plugin = self.id();
        let entry = self
            .entry_point()
            .ok_or_else(|| PluginHostError::MissingManifestField {
                plugin: plugin.to_string(),
                field: "entry_point",
                tier: self.tier.as_str(),
            })?;
        let canonical = fs::canonicalize(entry).map_err(|source| {
            if source.kind() == std::io::ErrorKind::NotFound {
                PluginHostError::EntryPointMissing {
                    plugin: plugin.to_string(),
                    entry: entry.to_string_lossy().into_owned(),
                }
            } else {
                PluginHostError::Io {
                    path: entry.to_path_buf(),
                    source,
                }
            }
        })?;
        if !canonical.starts_with(&self.directory) {
            return Err(PluginHostError::EntryPointEscape {
                plugin: plugin.to_string(),
                entry: entry.to_string_lossy().into_owned(),
            });
        }
        let max_bytes = match self.tier {
            PluginTier::Declarative => crate::io::DECLARATIVE_MAX_BYTES,
            PluginTier::Wasm => crate::io::WASM_MAX_BYTES,
        };
        let bytes = crate::io::read_bounded_bytes(&canonical, max_bytes)?;
        Ok(ContentDigest::of(&bytes))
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
    #[serde(default)]
    styles: Vec<String>,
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

/// Maximum number of CSS style files one manifest may declare.
const MAX_STYLE_FILES: usize = 32;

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

    let style_paths = validate_styles(&raw.styles, &canonical_directory, &manifest.id, raw.tier)?;

    Ok(PluginDescriptor {
        manifest,
        tier: raw.tier,
        declarative_kind: raw.kind,
        directory: canonical_directory,
        entry_point: entry,
        style_paths,
        manifest_digest: ContentDigest::of(text.as_bytes()),
    })
}

/// Validates `styles` entries: declarative-only, bounded count, confined
/// `.css` files inside the plugin directory.
fn validate_styles(
    styles: &[String],
    directory: &Path,
    plugin: &PluginId,
    tier: PluginTier,
) -> Result<Vec<PathBuf>, PluginHostError> {
    if styles.is_empty() {
        return Ok(Vec::new());
    }
    if tier != PluginTier::Declarative {
        return Err(PluginHostError::InvalidManifest {
            plugin: plugin.to_string(),
            field: "styles",
            reason: "only declarative plugins may declare CSS styles".to_owned(),
        });
    }
    if styles.len() > MAX_STYLE_FILES {
        return Err(PluginHostError::InvalidManifest {
            plugin: plugin.to_string(),
            field: "styles",
            reason: format!("a plugin may declare at most {MAX_STYLE_FILES} CSS styles"),
        });
    }
    let mut paths = Vec::with_capacity(styles.len());
    for style in styles {
        let path = validate_entry(directory, plugin, style)?;
        if !has_extension(&path, "css") {
            return Err(PluginHostError::InvalidManifest {
                plugin: plugin.to_string(),
                field: "styles",
                reason: format!("style `{style}` must be a `.css` file"),
            });
        }
        paths.push(path);
    }
    Ok(paths)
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
