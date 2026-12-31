//! Runtime-agnostic plugin host contracts.
//!
//! The types here define what a plugin may declare and what the host may hand to
//! a plugin, without pulling in `wasmtime` or any GUI toolkit. `painit-plugin-host`
//! parses manifests into these types and enforces the capability policy;
//! `painit-ui` renders [`DeclarativeUiNode`] trees.

use std::collections::BTreeSet;
use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::PluginContractError;
use crate::note::{ContentDigest, NoteId, NotePath, VaultId};

/// Plugin API version implemented by this host.
pub const PLUGIN_API_VERSION: u32 = 1;

/// Maximum supported nesting depth for declarative UI trees.
pub const MAX_UI_DEPTH: u32 = 32;

/// Maximum supported number of children in a list or stack.
pub const MAX_UI_CHILDREN: usize = 256;

/// Maximum supported number of table columns.
pub const MAX_UI_COLUMNS: usize = 64;

/// Identifier of an installed plugin.
///
/// Allowed characters are ASCII letters, digits, `-`, `_`, and `.`. The first
/// character must be alphanumeric. The identifier is serialized as a plain
/// string in manifests.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct PluginId(String);

impl PluginId {
    /// Creates a validated plugin identifier.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::EmptyField`] for empty identifiers and
    /// [`PluginContractError::InvalidPluginId`] for unsupported characters.
    pub fn new(value: impl Into<String>) -> Result<Self, PluginContractError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(PluginContractError::EmptyField { field: "plugin id" });
        }
        if !is_valid_plugin_id(&value) {
            return Err(PluginContractError::InvalidPluginId(value));
        }
        Ok(Self(value))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PluginId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

/// Identifier of a command exposed in the Command Palette.
///
/// Commands use `plugin-id:command-name` for plugin-provided actions. The host
/// may also register core commands with a single segment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct CommandId(String);

impl CommandId {
    /// Creates a validated command identifier.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::EmptyField`] for empty identifiers and
    /// [`PluginContractError::InvalidCommandId`] for unsupported characters.
    pub fn new(value: impl Into<String>) -> Result<Self, PluginContractError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(PluginContractError::EmptyField {
                field: "command id",
            });
        }
        if !is_valid_command_id(&value) {
            return Err(PluginContractError::InvalidCommandId(value));
        }
        Ok(Self(value))
    }

    /// Builds a command identifier scoped to a plugin.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::InvalidCommandId`] when `name` is empty or
    /// contains unsupported characters.
    pub fn scoped(plugin: &PluginId, name: &str) -> Result<Self, PluginContractError> {
        if name.trim().is_empty() {
            return Err(PluginContractError::InvalidCommandId(name.to_owned()));
        }
        Self::new(format!("{}:{name}", plugin.as_str()))
    }

    /// Returns the identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the namespace before the first `:`.
    ///
    /// Core commands without a separator return their whole identifier.
    #[must_use]
    pub fn namespace(&self) -> &str {
        self.0.split(':').next().unwrap_or(self.0.as_str())
    }

    /// Returns whether this command lives in the plugin's namespace.
    #[must_use]
    pub fn belongs_to(&self, plugin: &PluginId) -> bool {
        self.namespace() == plugin.as_str()
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CommandId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(D::Error::custom)
    }
}

/// Returns whether `value` is a valid plugin identifier.
fn is_valid_plugin_id(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

/// Returns whether `value` is a valid command identifier.
fn is_valid_command_id(value: &str) -> bool {
    !value.is_empty() && value.split(':').all(is_valid_command_segment)
}

/// Returns whether one namespace or command segment is valid.
fn is_valid_command_segment(value: &str) -> bool {
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

/// A capability a plugin must declare before using a host facility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Capability {
    /// Read notes and vault metadata.
    #[serde(rename = "vault:read")]
    VaultRead,
    /// Write, create, rename, or delete notes.
    #[serde(rename = "vault:write")]
    VaultWrite,
    /// Query the search and backlink index.
    #[serde(rename = "index:query")]
    IndexQuery,
    /// Register commands in the Command Palette.
    #[serde(rename = "commands:register")]
    CommandsRegister,
    /// Contribute declarative sidebar or pane views.
    #[serde(rename = "ui:panel")]
    UiPanel,
    /// Transform Markdown before editing or rendering.
    #[serde(rename = "markdown:transform")]
    MarkdownTransform,
    /// Contribute keybindings that override core shortcuts.
    #[serde(rename = "keymap:override")]
    KeymapOverride,
    /// Read named secrets from the vault keychain.
    #[serde(rename = "secrets:read")]
    SecretsRead,
}

impl Capability {
    /// Every capability known to this host.
    pub const ALL: [Self; 8] = [
        Self::VaultRead,
        Self::VaultWrite,
        Self::IndexQuery,
        Self::CommandsRegister,
        Self::UiPanel,
        Self::MarkdownTransform,
        Self::KeymapOverride,
        Self::SecretsRead,
    ];

    /// Returns the manifest slug (`vault:read`, and so on).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VaultRead => "vault:read",
            Self::VaultWrite => "vault:write",
            Self::IndexQuery => "index:query",
            Self::CommandsRegister => "commands:register",
            Self::UiPanel => "ui:panel",
            Self::MarkdownTransform => "markdown:transform",
            Self::KeymapOverride => "keymap:override",
            Self::SecretsRead => "secrets:read",
        }
    }

    /// Parses a manifest capability slug.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|capability| capability.as_str() == slug)
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A set of declared or granted capabilities.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CapabilitySet(BTreeSet<Capability>);

impl CapabilitySet {
    /// Creates a capability set from an iterator.
    #[must_use]
    pub fn new(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        Self(capabilities.into_iter().collect())
    }

    /// Returns whether the set contains `capability`.
    #[must_use]
    pub fn contains(&self, capability: Capability) -> bool {
        self.0.contains(&capability)
    }

    /// Adds a capability, returning whether it was newly inserted.
    pub fn grant(&mut self, capability: Capability) -> bool {
        self.0.insert(capability)
    }

    /// Removes a capability, returning whether it was present.
    pub fn revoke(&mut self, capability: Capability) -> bool {
        self.0.remove(&capability)
    }

    /// Returns the number of capabilities in the set.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Iterates over the capabilities in the set.
    pub fn iter(&self) -> impl Iterator<Item = Capability> + '_ {
        self.0.iter().copied()
    }

    /// Requires a capability for a plugin.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] when the capability is
    /// absent.
    pub fn require(
        &self,
        plugin: &PluginId,
        capability: Capability,
    ) -> Result<(), PluginContractError> {
        if self.contains(capability) {
            Ok(())
        } else {
            Err(PluginContractError::CapabilityDenied {
                plugin: plugin.clone(),
                capability,
            })
        }
    }

    /// Requires every capability in `capabilities`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] for the first missing
    /// capability.
    pub fn require_all(
        &self,
        plugin: &PluginId,
        capabilities: &[Capability],
    ) -> Result<(), PluginContractError> {
        for capability in capabilities {
            self.require(plugin, *capability)?;
        }
        Ok(())
    }
}

/// A plugin manifest as declared by `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    /// Plugin identifier.
    pub id: PluginId,
    /// Human-readable plugin name.
    pub name: String,
    /// Plugin version, `MAJOR[.MINOR[.PATCH]]` with optional pre-release suffix.
    pub version: String,
    /// Host API version the plugin targets.
    pub api_version: u32,
    /// Optional short description shown in the plugin manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Capabilities the plugin requests.
    #[serde(default)]
    pub capabilities: CapabilitySet,
    /// Optional relative path to the compiled `.wasm` component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_point: Option<String>,
}

impl PluginManifest {
    /// Creates a manifest targeting the current host API version.
    #[must_use]
    pub fn new(id: PluginId, name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            version: version.into(),
            api_version: PLUGIN_API_VERSION,
            description: None,
            capabilities: CapabilitySet::default(),
            entry_point: None,
        }
    }

    /// Sets the manifest description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds a requested capability.
    #[must_use]
    pub fn with_capability(mut self, capability: Capability) -> Self {
        self.capabilities.grant(capability);
        self
    }

    /// Sets the component entry point.
    #[must_use]
    pub fn with_entry_point(mut self, entry_point: impl Into<String>) -> Self {
        self.entry_point = Some(entry_point.into());
        self
    }

    /// Returns whether the manifest requests `capability`.
    #[must_use]
    pub fn requests(&self, capability: Capability) -> bool {
        self.capabilities.contains(capability)
    }

    /// Validates manifest fields and API compatibility.
    ///
    /// # Errors
    ///
    /// Returns a [`PluginContractError`] variant when a required field is empty,
    /// the version is malformed, the API version is unsupported, or an entry
    /// point is the empty string.
    pub fn validate(&self) -> Result<(), PluginContractError> {
        if self.name.trim().is_empty() {
            return Err(PluginContractError::EmptyField { field: "name" });
        }
        if self.version.trim().is_empty() {
            return Err(PluginContractError::EmptyField { field: "version" });
        }
        if !is_version_like(&self.version) {
            return Err(PluginContractError::InvalidVersion(self.version.clone()));
        }
        if self.api_version != PLUGIN_API_VERSION {
            return Err(PluginContractError::UnsupportedApiVersion {
                found: self.api_version,
                supported: PLUGIN_API_VERSION,
            });
        }
        if self
            .entry_point
            .as_deref()
            .is_some_and(|entry| entry.trim().is_empty())
        {
            return Err(PluginContractError::EmptyField {
                field: "entry_point",
            });
        }
        Ok(())
    }

    /// Requires that the manifest declares a capability.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] when the capability is
    /// not declared.
    pub fn ensure_requested(&self, capability: Capability) -> Result<(), PluginContractError> {
        self.capabilities.require(&self.id, capability)
    }
}

/// Returns whether `version` looks like a semantic version with 1-3 numeric
/// components and an optional pre-release or build suffix.
fn is_version_like(version: &str) -> bool {
    let version = version.trim();
    if version.is_empty() {
        return false;
    }
    let boundary = version.find(['-', '+']).unwrap_or(version.len());
    let (core, mut suffix) = version.split_at(boundary);
    let components: Vec<_> = core.split('.').collect();
    if components.is_empty()
        || components.len() > 3
        || !components
            .iter()
            .all(|component| valid_numeric_component(component))
    {
        return false;
    }

    if let Some(pre_release) = suffix.strip_prefix('-') {
        let (pre_release, build) = match pre_release.split_once('+') {
            Some((pre_release, build)) => (pre_release, Some(build)),
            None => (pre_release, None),
        };
        if !valid_dotted_identifiers(pre_release) {
            return false;
        }
        if build.is_some_and(|build| !valid_dotted_identifiers(build)) {
            return false;
        }
        suffix = "";
    }
    if let Some(build) = suffix.strip_prefix('+') {
        return valid_dotted_identifiers(build);
    }
    suffix.is_empty()
}

/// Returns whether a version component is a nonempty, bounded decimal number.
fn valid_numeric_component(component: &str) -> bool {
    !component.is_empty()
        && component.len() <= 20
        && component.bytes().all(|byte| byte.is_ascii_digit())
        && component.parse::<u64>().is_ok()
}

/// Returns whether `value` is a dot-separated list of nonempty identifiers.
fn valid_dotted_identifiers(value: &str) -> bool {
    !value.is_empty()
        && value.split('.').all(|identifier| {
            !identifier.is_empty()
                && identifier
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

/// Capabilities explicitly granted to one plugin after user approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityGrant {
    /// Plugin the grant belongs to.
    pub plugin: PluginId,
    /// Granted capabilities.
    pub granted: CapabilitySet,
}

impl CapabilityGrant {
    /// Creates a grant.
    #[must_use]
    pub const fn new(plugin: PluginId, granted: CapabilitySet) -> Self {
        Self { plugin, granted }
    }

    /// Requires a capability.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] when the capability was
    /// not granted.
    pub fn require(&self, capability: Capability) -> Result<(), PluginContractError> {
        self.granted.require(&self.plugin, capability)
    }

    /// Requires every capability in `capabilities`.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] for the first missing
    /// capability.
    pub fn require_all(&self, capabilities: &[Capability]) -> Result<(), PluginContractError> {
        self.granted.require_all(&self.plugin, capabilities)
    }
}

/// A command registered by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRegistration {
    /// Command identifier.
    pub id: CommandId,
    /// Plugin that owns the command.
    pub plugin: PluginId,
    /// Command Palette title.
    pub title: String,
    /// Optional description.
    pub description: Option<String>,
}

impl CommandRegistration {
    /// Creates a registration value.
    #[must_use]
    pub fn new(id: CommandId, plugin: PluginId, title: impl Into<String>) -> Self {
        Self {
            id,
            plugin,
            title: title.into(),
            description: None,
        }
    }

    /// Sets the command description.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// Command Palette registry enforcing per-plugin capabilities.
#[derive(Debug, Clone, Default)]
pub struct CommandRegistry {
    commands: std::collections::BTreeMap<CommandId, CommandRegistration>,
}

impl CommandRegistry {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a command.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::CapabilityDenied`] when `permissions` lacks
    /// `commands:register`, [`PluginContractError::EmptyField`] for an empty
    /// title, or [`PluginContractError::DuplicateCommand`] when the identifier is
    /// already registered.
    pub fn register(
        &mut self,
        permissions: &CapabilitySet,
        registration: CommandRegistration,
    ) -> Result<(), PluginContractError> {
        permissions.require(&registration.plugin, Capability::CommandsRegister)?;
        if !registration.id.belongs_to(&registration.plugin) {
            return Err(PluginContractError::CommandNamespaceMismatch {
                plugin: registration.plugin.clone(),
                command: registration.id.as_str().to_owned(),
            });
        }
        if registration.title.trim().is_empty() {
            return Err(PluginContractError::EmptyField {
                field: "command title",
            });
        }
        if self.commands.contains_key(&registration.id) {
            return Err(PluginContractError::DuplicateCommand(
                registration.id.as_str().to_owned(),
            ));
        }
        let _previous = self.commands.insert(registration.id.clone(), registration);
        Ok(())
    }

    /// Removes every command owned by a plugin and returns the count removed.
    pub fn unregister_plugin(&mut self, plugin: &PluginId) -> usize {
        let before = self.commands.len();
        self.commands.retain(|_, command| &command.plugin != plugin);
        before.saturating_sub(self.commands.len())
    }

    /// Returns a command by identifier.
    #[must_use]
    pub fn get(&self, id: &CommandId) -> Option<&CommandRegistration> {
        self.commands.get(id)
    }

    /// Iterates over registered commands.
    pub fn commands(&self) -> impl Iterator<Item = &CommandRegistration> {
        self.commands.values()
    }

    /// Returns the number of registered commands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns whether no commands are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Lifecycle events delivered to interested plugins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum LifecycleEvent {
    /// A vault was opened.
    VaultOpened {
        /// Opened vault.
        vault: VaultId,
    },
    /// A vault was closed.
    VaultClosed {
        /// Closed vault.
        vault: VaultId,
    },
    /// A note was opened in a tab.
    NoteOpened {
        /// Note identifier.
        note: NoteId,
        /// Note path.
        path: NotePath,
    },
    /// A note was saved.
    NoteSaved {
        /// Note identifier.
        note: NoteId,
        /// Note path.
        path: NotePath,
        /// Digest of the saved content.
        digest: ContentDigest,
    },
    /// A note tab was closed.
    NoteClosed {
        /// Note identifier.
        note: NoteId,
    },
    /// A note was renamed or moved.
    NoteRenamed {
        /// Stable identifier after the rename.
        note: NoteId,
        /// Previous path.
        from: NotePath,
        /// New path.
        to: NotePath,
    },
    /// The index finished applying a batch of changes.
    IndexUpdated {
        /// Number of notes in the index after the update.
        note_count: usize,
    },
}

/// Lifecycle event addressed to one plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LifecyclePayload {
    /// Plugin receiving the event.
    pub plugin: PluginId,
    /// Event payload.
    pub event: LifecycleEvent,
}

/// Text styling hint for declarative UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextRole {
    /// Regular body text.
    #[default]
    Body,
    /// Heading text.
    Heading,
    /// Secondary caption text.
    Caption,
    /// Monospace code text.
    Code,
}

/// List presentation style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListStyle {
    /// Bulleted list.
    #[default]
    Unordered,
    /// Numbered list.
    Ordered,
}

/// Button availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonState {
    /// The button can be pressed.
    #[default]
    Enabled,
    /// The button is rendered but cannot be pressed.
    Disabled,
}

/// Layout direction for a stack container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StackDirection {
    /// Children are stacked left to right.
    Horizontal,
    /// Children are stacked top to bottom.
    #[default]
    Vertical,
}

/// Serialized, host-rendered UI primitive tree emitted by a plugin.
///
/// Plugins never construct GPUI widgets. They describe intent with these nodes,
/// and `painit-ui` decides how to render them with the active theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeclarativeUiNode {
    /// A text paragraph.
    Text {
        /// Text content.
        text: String,
        /// Styling role.
        #[serde(default)]
        role: TextRole,
    },
    /// A list of child nodes.
    List {
        /// List entries.
        items: Vec<Self>,
        /// List presentation style.
        #[serde(default)]
        style: ListStyle,
    },
    /// A button that emits a command.
    Button {
        /// Button label.
        label: String,
        /// Command emitted when pressed.
        action: CommandId,
        /// Availability state.
        #[serde(default)]
        state: ButtonState,
    },
    /// A single-line text input.
    TextInput {
        /// Stable input identifier used in [`UiEvent::TextInputChanged`].
        id: String,
        /// Optional visible label.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// Current value.
        value: String,
        /// Placeholder shown when the value is empty.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    /// A stack container.
    Stack {
        /// Layout direction.
        direction: StackDirection,
        /// Child nodes.
        children: Vec<Self>,
    },
    /// A table with string cells.
    Table {
        /// Column headers.
        columns: Vec<String>,
        /// Rows; each row must contain one cell per column.
        rows: Vec<Vec<String>>,
    },
}

impl DeclarativeUiNode {
    /// Validates structural limits and required non-empty fields.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::UiTreeTooDeep`] when nesting exceeds
    /// [`MAX_UI_DEPTH`] and [`PluginContractError::InvalidUiNode`] for empty
    /// labels, identifiers, columns, oversized child lists, or malformed table
    /// rows.
    pub fn validate(&self) -> Result<(), PluginContractError> {
        self.validate_at_depth(1)
    }

    /// Returns the nesting depth of this node, where a leaf has depth 1.
    ///
    /// The walk is iterative so an adversarial tree can never overflow the
    /// stack while the host inspects it.
    #[must_use]
    pub fn depth(&self) -> u32 {
        let mut maximum = 1_u32;
        let mut stack = vec![(self, 1_u32)];
        while let Some((node, depth)) = stack.pop() {
            maximum = maximum.max(depth);
            let next = depth.saturating_add(1);
            match node {
                Self::List { items, .. } => stack.extend(items.iter().map(|item| (item, next))),
                Self::Stack { children, .. } => {
                    stack.extend(children.iter().map(|child| (child, next)));
                }
                Self::Text { .. }
                | Self::Button { .. }
                | Self::TextInput { .. }
                | Self::Table { .. } => {}
            }
        }
        maximum
    }

    /// Validates this node and its descendants.
    fn validate_at_depth(&self, depth: u32) -> Result<(), PluginContractError> {
        if depth > MAX_UI_DEPTH {
            return Err(PluginContractError::UiTreeTooDeep { max: MAX_UI_DEPTH });
        }
        match self {
            Self::Text { text, .. } => {
                if text.trim().is_empty() {
                    return Err(PluginContractError::InvalidUiNode(
                        "text content must not be empty".to_owned(),
                    ));
                }
            }
            Self::List { items, .. } => {
                validate_child_count(items.len())?;
                for item in items {
                    item.validate_at_depth(depth.saturating_add(1))?;
                }
            }
            Self::Button { label, .. } => {
                if label.trim().is_empty() {
                    return Err(PluginContractError::InvalidUiNode(
                        "button label must not be empty".to_owned(),
                    ));
                }
            }
            Self::TextInput { id, .. } => {
                if id.trim().is_empty() {
                    return Err(PluginContractError::InvalidUiNode(
                        "text input id must not be empty".to_owned(),
                    ));
                }
            }
            Self::Stack { children, .. } => {
                validate_child_count(children.len())?;
                for child in children {
                    child.validate_at_depth(depth.saturating_add(1))?;
                }
            }
            Self::Table { columns, rows } => {
                if columns.is_empty() {
                    return Err(PluginContractError::InvalidUiNode(
                        "table must declare at least one column".to_owned(),
                    ));
                }
                if columns.len() > MAX_UI_COLUMNS {
                    return Err(PluginContractError::InvalidUiNode(format!(
                        "table has {} columns; maximum is {MAX_UI_COLUMNS}",
                        columns.len()
                    )));
                }
                validate_child_count(rows.len())?;
                for row in rows {
                    if row.len() != columns.len() {
                        return Err(PluginContractError::InvalidUiNode(
                            "table row cell count must match column count".to_owned(),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

impl Drop for DeclarativeUiNode {
    fn drop(&mut self) {
        // Move children into a flat worklist so dropping a deep tree never
        // recurses through the call stack.
        let mut pending: Vec<Self> = Vec::new();
        match self {
            Self::List { items, .. } => pending.append(items),
            Self::Stack { children, .. } => pending.append(children),
            Self::Text { .. }
            | Self::Button { .. }
            | Self::TextInput { .. }
            | Self::Table { .. } => return,
        }
        while let Some(mut node) = pending.pop() {
            match &mut node {
                Self::List { items, .. } => pending.append(items),
                Self::Stack { children, .. } => pending.append(children),
                Self::Text { .. }
                | Self::Button { .. }
                | Self::TextInput { .. }
                | Self::Table { .. } => {}
            }
        }
    }
}

/// Validates the number of children in a container.
fn validate_child_count(count: usize) -> Result<(), PluginContractError> {
    if count > MAX_UI_CHILDREN {
        return Err(PluginContractError::InvalidUiNode(format!(
            "container has {count} children; maximum is {MAX_UI_CHILDREN}"
        )));
    }
    Ok(())
}

/// A plugin-contributed sidebar or pane view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPanel {
    /// Stable panel identifier.
    pub id: String,
    /// Panel title shown in the sidebar switcher.
    pub title: String,
    /// Root node of the declarative view tree.
    pub root: DeclarativeUiNode,
}

impl UiPanel {
    /// Validates panel identifiers and the contained UI tree.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError::InvalidUiNode`] for empty identifiers or
    /// titles, and propagates [`DeclarativeUiNode::validate`] failures.
    pub fn validate(&self) -> Result<(), PluginContractError> {
        if self.id.trim().is_empty() {
            return Err(PluginContractError::InvalidUiNode(
                "panel id must not be empty".to_owned(),
            ));
        }
        if self.title.trim().is_empty() {
            return Err(PluginContractError::InvalidUiNode(
                "panel title must not be empty".to_owned(),
            ));
        }
        self.root.validate()
    }
}

/// Typed interaction emitted by a rendered declarative UI tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiEvent {
    /// A button was pressed.
    ButtonPressed {
        /// Command the host should dispatch.
        action: CommandId,
    },
    /// A text input value changed.
    TextInputChanged {
        /// Input identifier from [`DeclarativeUiNode::TextInput`].
        id: String,
        /// New value.
        value: String,
    },
    /// A list item was selected.
    ListItemSelected {
        /// Zero-based item index.
        index: usize,
    },
}

/// Runtime-agnostic hook for Markdown transform plugins.
pub trait MarkdownTransformHook: std::fmt::Debug + Send + Sync {
    /// Transforms Markdown source before it is displayed or saved.
    ///
    /// # Errors
    ///
    /// Returns [`PluginContractError`] when the transform fails; the host treats
    /// the failure as non-fatal and keeps the original source.
    fn transform(&self, source: &str) -> Result<String, PluginContractError>;
}

#[cfg(test)]
mod tests {
    use super::{
        ButtonState, Capability, CapabilityGrant, CapabilitySet, CommandId, CommandRegistration,
        CommandRegistry, DeclarativeUiNode, LifecycleEvent, LifecyclePayload, ListStyle,
        PLUGIN_API_VERSION, PluginId, PluginManifest, StackDirection, TextRole, UiEvent, UiPanel,
    };
    use crate::error::PluginContractError;
    use crate::note::{ContentDigest, NoteId, NotePath, VaultId};

    fn plugin_id(value: &str) -> PluginId {
        PluginId::new(value).expect("valid plugin id")
    }

    #[test]
    fn plugin_and_command_ids_are_validated() {
        assert!(PluginId::new("com.example.notes").is_ok());
        assert!(PluginId::new("1-plugin").is_ok());
        assert!(matches!(
            PluginId::new(""),
            Err(PluginContractError::EmptyField { .. })
        ));
        assert!(matches!(
            PluginId::new("bad id"),
            Err(PluginContractError::InvalidPluginId(_))
        ));

        assert!(CommandId::new("core:save").is_ok());
        assert!(matches!(
            CommandId::new("has space"),
            Err(PluginContractError::InvalidCommandId(_))
        ));
        let scoped = CommandId::scoped(&plugin_id("demo"), "run").expect("scoped id");
        assert_eq!(scoped.as_str(), "demo:run");
    }

    #[test]
    fn capabilities_serialize_as_manifest_slugs() {
        let set = CapabilitySet::new([Capability::VaultRead, Capability::UiPanel]);
        let json = serde_json::to_string(&set).expect("serialize capabilities");
        assert_eq!(json, r#"["vault:read","ui:panel"]"#);

        let round_trip: CapabilitySet = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round_trip, set);
        assert_eq!(
            Capability::from_slug("vault:write"),
            Some(Capability::VaultWrite)
        );
        assert_eq!(Capability::from_slug("unknown"), None);
        assert_eq!(Capability::VaultWrite.to_string(), "vault:write");
    }

    #[test]
    fn version_like_rejects_empty_and_malformed_suffixes() {
        for accepted in [
            "1",
            "1.2",
            "1.2.3",
            "1.2.3-alpha",
            "1.2.3-alpha.1",
            "1.2.3-alpha.1+build.5",
            "1.2.3+build",
            "0.1.0-rc.1",
        ] {
            assert!(super::is_version_like(accepted), "should accept {accepted}");
        }
        for rejected in [
            "",
            "1-",
            "1+",
            "1-!!!",
            "1..2",
            "1.2.3.4",
            "v1",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-a..b",
            "1.2.3-a+b+c",
            "999999999999999999999999",
        ] {
            assert!(
                !super::is_version_like(rejected),
                "should reject {rejected}"
            );
        }
    }

    #[test]
    fn manifest_validation_and_serde() {
        let manifest = PluginManifest::new(plugin_id("demo"), "Demo", "1.2.3")
            .with_capability(Capability::VaultRead)
            .with_description("Example plugin")
            .with_entry_point("plugin.wasm");
        assert!(manifest.validate().is_ok());
        assert!(manifest.requests(Capability::VaultRead));
        assert!(matches!(
            manifest.ensure_requested(Capability::VaultWrite),
            Err(PluginContractError::CapabilityDenied { .. })
        ));

        let json = serde_json::to_string(&manifest).expect("serialize manifest");
        let round_trip: PluginManifest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round_trip, manifest);

        let mut unsupported = manifest.clone();
        unsupported.api_version = PLUGIN_API_VERSION + 1;
        assert!(matches!(
            unsupported.validate(),
            Err(PluginContractError::UnsupportedApiVersion { .. })
        ));

        let mut bad_version = manifest;
        bad_version.version = "beta".to_owned();
        assert!(matches!(
            bad_version.validate(),
            Err(PluginContractError::InvalidVersion(_))
        ));
    }

    #[test]
    fn capability_grants_deny_missing_permissions() {
        let grant = CapabilityGrant::new(
            plugin_id("demo"),
            CapabilitySet::new([Capability::VaultRead]),
        );
        assert!(grant.require(Capability::VaultRead).is_ok());
        assert!(matches!(
            grant.require(Capability::VaultWrite),
            Err(PluginContractError::CapabilityDenied { .. })
        ));
        assert!(matches!(
            grant.require_all(&[Capability::VaultRead, Capability::VaultWrite]),
            Err(PluginContractError::CapabilityDenied { .. })
        ));
    }

    #[test]
    fn command_registry_enforces_capability_and_uniqueness() {
        let plugin = plugin_id("demo");
        let permissions = CapabilitySet::new([Capability::CommandsRegister]);
        let id = CommandId::scoped(&plugin, "run").expect("command id");
        let registration = CommandRegistration::new(id.clone(), plugin.clone(), "Run demo")
            .with_description("Run the demo action");

        let mut registry = CommandRegistry::new();
        registry
            .register(&permissions, registration.clone())
            .expect("register command");
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.get(&id), Some(&registration));
        assert!(matches!(
            registry.register(&permissions, registration),
            Err(PluginContractError::DuplicateCommand(_))
        ));

        let other = CommandRegistration::new(
            CommandId::scoped(&plugin, "other").expect("command id"),
            plugin.clone(),
            "",
        );
        assert!(matches!(
            registry.register(&permissions, other),
            Err(PluginContractError::EmptyField { .. })
        ));

        assert_eq!(registry.unregister_plugin(&plugin), 1);
        assert!(registry.is_empty());
    }

    #[test]
    fn command_registry_requires_commands_register_capability() {
        let plugin = plugin_id("demo");
        let registration = CommandRegistration::new(
            CommandId::scoped(&plugin, "run").expect("command id"),
            plugin,
            "Run",
        );
        let mut registry = CommandRegistry::new();
        assert!(matches!(
            registry.register(&CapabilitySet::default(), registration),
            Err(PluginContractError::CapabilityDenied { .. })
        ));
    }

    #[test]
    fn commands_must_stay_inside_the_plugin_namespace() {
        assert!(CommandId::new("demo:run").is_ok());
        assert!(CommandId::new("demo::run").is_err());
        assert!(CommandId::new("demo:").is_err());

        let plugin = plugin_id("demo");
        let foreign = CommandRegistration::new(
            CommandId::new("other:run").expect("command id"),
            plugin.clone(),
            "Run",
        );
        let mut registry = CommandRegistry::new();
        let permissions = CapabilitySet::new([Capability::CommandsRegister]);
        assert!(matches!(
            registry.register(&permissions, foreign),
            Err(PluginContractError::CommandNamespaceMismatch { .. })
        ));
        assert!(
            CommandId::scoped(&plugin, "run")
                .expect("scoped id")
                .belongs_to(&plugin)
        );
    }

    #[test]
    fn keymap_override_capability_is_known() {
        assert_eq!(Capability::ALL.len(), 8);
        assert_eq!(
            Capability::from_slug("keymap:override"),
            Some(Capability::KeymapOverride)
        );
    }

    #[test]
    fn secrets_read_capability_is_known() {
        assert_eq!(
            Capability::from_slug("secrets:read"),
            Some(Capability::SecretsRead)
        );
        assert_eq!(Capability::SecretsRead.as_str(), "secrets:read");
    }

    #[test]
    fn lifecycle_payloads_round_trip_through_json() {
        let payload = LifecyclePayload {
            plugin: plugin_id("demo"),
            event: LifecycleEvent::NoteSaved {
                note: NoteId::new("notes/alpha.md").expect("note id"),
                path: NotePath::parse("notes/alpha.md").expect("path"),
                digest: ContentDigest::of(b"content"),
            },
        };
        let json = serde_json::to_string(&payload).expect("serialize lifecycle");
        let round_trip: LifecyclePayload = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round_trip, payload);

        let vault_event = LifecycleEvent::VaultOpened {
            vault: VaultId::new("primary").expect("vault id"),
        };
        assert!(
            serde_json::to_string(&vault_event)
                .expect("serialize vault event")
                .contains("\"vault_opened\"")
        );
    }

    #[test]
    fn declarative_ui_trees_validate_and_serialize() {
        let node = DeclarativeUiNode::Stack {
            direction: StackDirection::Vertical,
            children: vec![
                DeclarativeUiNode::Text {
                    text: "Backlinks".to_owned(),
                    role: TextRole::Heading,
                },
                DeclarativeUiNode::List {
                    items: vec![DeclarativeUiNode::Text {
                        text: "Alpha".to_owned(),
                        role: TextRole::Body,
                    }],
                    style: ListStyle::Unordered,
                },
                DeclarativeUiNode::Button {
                    label: "Open".to_owned(),
                    action: CommandId::new("core:open").expect("command id"),
                    state: ButtonState::Enabled,
                },
                DeclarativeUiNode::TextInput {
                    id: "query".to_owned(),
                    label: Some("Filter".to_owned()),
                    value: String::new(),
                    placeholder: Some("Type to filter".to_owned()),
                },
                DeclarativeUiNode::Table {
                    columns: vec!["Name".to_owned(), "Links".to_owned()],
                    rows: vec![vec!["Alpha".to_owned(), "2".to_owned()]],
                },
            ],
        };

        assert!(node.validate().is_ok());
        assert_eq!(node.depth(), 3);
        let json = serde_json::to_string(&node).expect("serialize ui");
        let round_trip: DeclarativeUiNode = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round_trip, node);

        let panel = UiPanel {
            id: "backlinks".to_owned(),
            title: "Backlinks".to_owned(),
            root: node,
        };
        assert!(panel.validate().is_ok());
    }

    #[test]
    fn invalid_ui_trees_are_rejected() {
        let empty_button = DeclarativeUiNode::Button {
            label: "  ".to_owned(),
            action: CommandId::new("core:open").expect("command id"),
            state: ButtonState::Enabled,
        };
        assert!(matches!(
            empty_button.validate(),
            Err(PluginContractError::InvalidUiNode(_))
        ));

        let bad_table = DeclarativeUiNode::Table {
            columns: vec!["A".to_owned()],
            rows: vec![vec!["x".to_owned(), "y".to_owned()]],
        };
        assert!(matches!(
            bad_table.validate(),
            Err(PluginContractError::InvalidUiNode(_))
        ));

        let wide_table = DeclarativeUiNode::Table {
            columns: (0..=super::MAX_UI_COLUMNS)
                .map(|index| format!("column-{index}"))
                .collect(),
            rows: Vec::new(),
        };
        assert!(matches!(
            wide_table.validate(),
            Err(PluginContractError::InvalidUiNode(_))
        ));

        let empty_text = DeclarativeUiNode::Text {
            text: String::new(),
            role: TextRole::Body,
        };
        assert!(matches!(
            empty_text.validate(),
            Err(PluginContractError::InvalidUiNode(_))
        ));

        let mut deep = DeclarativeUiNode::Text {
            text: "leaf".to_owned(),
            role: TextRole::Body,
        };
        for _ in 0..super::MAX_UI_DEPTH {
            deep = DeclarativeUiNode::List {
                items: vec![deep],
                style: ListStyle::Unordered,
            };
        }
        assert!(matches!(
            deep.validate(),
            Err(PluginContractError::UiTreeTooDeep { .. })
        ));
    }

    #[test]
    fn deeply_nested_trees_drop_without_recursing() {
        let mut deep = DeclarativeUiNode::Text {
            text: "leaf".to_owned(),
            role: TextRole::Body,
        };
        for _ in 0..2000 {
            deep = DeclarativeUiNode::List {
                items: vec![deep],
                style: ListStyle::Unordered,
            };
        }
        assert_eq!(deep.depth(), 2001);
        drop(deep);
    }

    #[test]
    fn ui_events_round_trip() {
        let event = UiEvent::ButtonPressed {
            action: CommandId::new("demo:run").expect("command id"),
        };
        let json = serde_json::to_string(&event).expect("serialize event");
        let round_trip: UiEvent = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(round_trip, event);
    }
}
