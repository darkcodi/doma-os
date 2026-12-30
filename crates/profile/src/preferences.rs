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
    /// Receiving accounts that may look up sender logos in the Inbox.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub logos: Vec<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_columns: Option<ColumnSettings>,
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

impl crate::Setup {
    /// Only what the profile specifies. An empty object restores the app's
    /// defaults, including after switching to a profile made by an older Doma.
    pub fn preferences(&self, app: &str) -> serde_json::Value {
        self.preferences
            .get(app)
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}))
    }
}

/// The individual values have already passed their schema checks.
pub(crate) fn invalid_combination(key: &str, value: &serde_json::Value) -> Option<&'static str> {
    match key {
        "preferences.printers" => crate::printers::invalid(value),
        "preferences.paint" if value["brush"][1] == 3 => {
            Some("The second brush number has to be between 0 and 2.")
        }
        "preferences.minesweeper" => {
            let size = value.get("own")?;
            let wide = size["wide"].as_u64()?.saturating_sub(1);
            let high = size["high"].as_u64()?.saturating_sub(1);
            (size["mines"].as_u64()? > wide.saturating_mul(high))
                .then_some("The mines have to fit on the board with one row and one column free.")
        }
        _ => None,
    }
}

/// Describe only the choices that changed in this window. The service applies
/// the batch to its latest profile, so another window's edits survive even
/// under the same map key. Names such as "~/a.b" are one TOML key.
pub fn preference_changes(
    app: &str,
    before: &serde_json::Value,
    after: &serde_json::Value,
    computers: crate::Computers,
) -> Vec<crate::Change> {
    use crate::edit::text::{key_text, same};
    use crate::{Change, Computers, Kind};
    use serde_json::Value;
    use std::collections::BTreeSet;

    fn changed(
        key: String,
        kind: &Kind,
        before: &Value,
        after: &Value,
        computers: &Computers,
        changes: &mut Vec<Change>,
    ) {
        if same(before, after) {
            return;
        }
        // The dimensions and mine count of a custom board, for example,
        // make one value. Writing part of it could give an invalid board.
        let together =
            matches!(kind, Kind::Table { fields, .. } if fields.iter().any(|f| f.required));
        // Apps may omit an empty map when serializing. Remove only the
        // entries this window knew about, preserving concurrent additions.
        if !together && (after.is_object() || after.is_null() && matches!(kind, Kind::Map { .. })) {
            let old = before.as_object().into_iter().flat_map(|m| m.keys());
            let new = after.as_object().into_iter().flat_map(|m| m.keys());
            let names: BTreeSet<_> = old.chain(new).collect();
            for name in names {
                let item = match kind {
                    Kind::Table { fields, .. } => {
                        fields.iter().find(|f| &f.key == name).map(|f| &f.value)
                    }
                    Kind::Map { of, .. } => Some(of.as_ref()),
                    _ => None,
                };
                if let Some(item) = item {
                    changed(
                        format!("{key}.{}", key_text(name)),
                        item,
                        &before[name],
                        &after[name],
                        computers,
                        changes,
                    );
                }
            }
        } else {
            let computers = computers.clone();
            changes.push(if after.is_null() {
                Change::Unset { key, computers }
            } else {
                Change::Set {
                    key,
                    value: after.clone(),
                    computers,
                }
            });
        }
    }

    let key = format!("preferences.{app}");
    let mut changes = Vec::new();
    if let Some(entry) = crate::Schema::current()
        .profile
        .iter()
        .find(|entry| entry.key == key)
    {
        changed(key, &entry.value, before, after, &computers, &mut changes);
    }
    changes
}
