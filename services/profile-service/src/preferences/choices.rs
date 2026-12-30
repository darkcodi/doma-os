//! Mail and the build windows predate the preferences table. Their settings
//! have separate scopes and sensitivity rules. Merge each edit under the
//! writer lock, then use the ordinary Apply checks.

use super::{Result, Setup, Value, edits, own, setting};
use doma_bus::preferences::Builds;
use doma_profile::{
    BuildMonitorSettings, BuildServerSettings, BuildToolsSettings, Change, MailSettings,
};
use serde::{Serialize, de::DeserializeOwned};
use std::collections::BTreeSet;

pub(super) fn read(setup: &Setup, app: &str) -> Result<Value> {
    Ok(match app {
        "mail" => serde_json::to_value(setup.mail.clone().unwrap_or_default())?,
        "builds" => serde_json::to_value(Builds {
            monitor: setup.build_monitor.clone().unwrap_or_default(),
            server: setup.build_server.clone().unwrap_or_default(),
            tools: setup.build_tools.clone(),
        })?,
        _ => {
            doma_profile::check_preferences(app, &serde_json::json!({}))?;
            setup.preferences(app)
        }
    })
}

pub(crate) struct Choices {
    key: &'static str,
    before: Value,
    after: Value,
}

pub(crate) fn request(app: &str, before: &str, after: &str) -> Result<own::Request> {
    fn typed<T: DeserializeOwned + Serialize>(
        key: &'static str,
        before: &str,
        after: &str,
    ) -> Result<own::Request> {
        let parse = |text| serde_json::from_str::<T>(text).and_then(serde_json::to_value);
        Ok(own::Request::Choices(Choices {
            key,
            before: parse(before)?,
            after: parse(after)?,
        }))
    }
    match app {
        "mail" => typed::<MailSettings>("mail", before, after),
        "build-monitor" => typed::<BuildMonitorSettings>("build-monitor", before, after),
        "build-server" => typed::<BuildServerSettings>("build-server", before, after),
        "build-tools" => typed::<BuildToolsSettings>("build-tools", before, after),
        _ => Ok(own::Request::Changes(edits(app, before, after)?)),
    }
}

impl Choices {
    pub(crate) fn change(&self, setup: &Setup) -> Result<Change> {
        let mut latest = match self.key {
            "mail" => read(setup, "mail")?,
            "build-monitor" => {
                serde_json::to_value(setup.build_monitor.clone().unwrap_or_default())?
            }
            "build-server" => serde_json::to_value(setup.build_server.clone().unwrap_or_default())?,
            "build-tools" => match &setup.build_tools {
                Some(tools) => serde_json::to_value(tools)?,
                None => serde_json::to_value(doma_build_server::ToolSettings::default())?,
            },
            _ => unreachable!(),
        };
        merge(&mut latest, &self.before, &self.after);
        setting(self.key, latest)
    }
}

/// A second window may have changed another package in the same project,
/// another column, or the allowed senders of the same receiving account.
fn merge(latest: &mut Value, before: &Value, after: &Value) {
    if before == after {
        return;
    }
    // A project with no permissions is normally omitted. Two first grants
    // for the same project must not revoke one another's separate switches.
    if (before.is_null() && after == false) || (after.is_null() && before == false) {
        return;
    }
    if latest == before {
        *latest = after.clone();
    } else if before.is_object() || after.is_object() {
        let keys: BTreeSet<_> = [before, after]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(|o| o.keys())
            .collect();
        for key in keys {
            let mut item = latest.get_mut(key).map(Value::take).unwrap_or_default();
            merge(&mut item, &before[key], &after[key]);
            if item.is_null() {
                if let Some(map) = latest.as_object_mut() {
                    map.remove(key);
                }
            } else {
                latest[key] = item;
            }
        }
    } else if before.is_array() || after.is_array() {
        // Mail's ordered accounts and lists of addresses are the only
        // arrays in these four tables. Preserve concurrent additions.
        let old = before.as_array().map_or(&[][..], Vec::as_slice);
        let new = after.as_array().map_or(&[][..], Vec::as_slice);
        let mut list = latest.as_array().cloned().unwrap_or_default();
        list.retain(|item| !old.contains(item) || new.contains(item));
        for item in new {
            if !old.contains(item) && !list.contains(item) {
                list.push(item.clone());
            }
        }
        *latest = Value::Array(list);
    } else {
        *latest = after.clone();
    }
}
