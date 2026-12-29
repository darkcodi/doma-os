//! Only persistent choices belong here. These types deliberately have no fields
//! for sign-in tokens, pairing keys, message data or build results.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct MailSettings {
    pub accounts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Older profiles used this only for offline formatting. It never grants
    /// permission to contact a site.
    pub render: BTreeMap<String, Vec<String>>,
    /// Receiving account to exact sender addresses approved for downloads.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pictures: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct ColumnSettings {
    pub widths: BTreeMap<String, f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    pub backwards: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildMonitorSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<f32>,
    pub wrap: bool,
    pub columns: ColumnSettings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildMode {
    Normal,
    #[default]
    Local,
    Remote,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildPermissions {
    pub network: bool,
    pub kvm: bool,
    pub fuse: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildLimits {
    pub parallel: usize,
    pub cpu_percent: u8,
    pub memory_percent: u8,
    pub history: usize,
    pub cache_gib: u32,
}

impl Default for BuildLimits {
    fn default() -> Self {
        Self {
            parallel: 0,
            cpu_percent: 90,
            memory_percent: 55,
            history: 300,
            cache_gib: 16,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildServerSettings {
    pub enabled: bool,
    pub mode: BuildMode,
    pub incoming: bool,
    /// A destination is a preference. A pairing is a separate local credential.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<std::net::SocketAddr>,
    pub limits: BuildLimits,
    pub projects: BTreeMap<String, BuildPermissions>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildBackend {
    #[default]
    Llvm,
    Cranelift,
    CraneliftWorkspace,
    Project,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BuildLinker {
    #[default]
    Mold,
    Wild,
    Project,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildToolChoice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<BuildBackend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linker: Option<BuildLinker>,
    pub packages: BTreeMap<String, BuildBackend>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BuildToolsSettings {
    pub defaults: BuildToolChoice,
    pub projects: BTreeMap<String, BuildToolChoice>,
}
