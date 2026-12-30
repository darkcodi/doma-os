//! The queues of the selected computer. No credentials, driver files, jobs or discovery results.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrinterQueue {
    pub address: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    /// A model in Doma's catalog. Without one CUPS asks the printer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterQueues {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub queues: BTreeMap<String, PrinterQueue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

pub fn printer_id(id: &str) -> bool {
    !matches!(id, "" | "." | "..")
        && id.len() <= 127
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Only ordinary printer addresses. Never put a login, password, arbitrary
/// options or the address of another CUPS backend in a profile.
fn address(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if value.len() > 512 || !matches!(scheme, "ipp" | "ipps" | "dnssd" | "usb" | "socket" | "lpd") {
        return false;
    }
    let base = match rest.split_once('?') {
        None => rest,
        Some((base, pairs)) => {
            for pair in pairs.split('&') {
                let Some((key, value)) = pair.split_once('=') else {
                    return false;
                };
                if !matches!(
                    (scheme, key),
                    ("usb", "serial" | "interface") | ("dnssd", "uuid")
                ) || value.is_empty()
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                {
                    return false;
                }
            }
            base
        }
    };
    let host = base.split('/').next().unwrap_or_default();
    if host.is_empty() || matches!(host, "." | "..") {
        return false;
    }
    let mut bytes = base.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            // Spaces and punctuation in USB and DNS-SD names are often escaped.
            let hex = |b: u8| (b as char).to_digit(16);
            let (Some(a), Some(b)) = (bytes.next().and_then(hex), bytes.next().and_then(hex))
            else {
                return false;
            };
            if !matches!(a * 16 + b, 32 | 40 | 41 | 45 | 46 | 95 | 128..=255) {
                return false;
            }
        } else if !byte.is_ascii_alphanumeric() && !b"-_.~:/[]()".contains(&byte) {
            return false;
        }
    }
    true
}

impl PrinterQueue {
    pub fn valid(&self, id: &str) -> bool {
        let line = |s: &str| s.len() <= 1024 && !s.chars().any(char::is_control);
        printer_id(id)
            && address(&self.address)
            && !self.name.trim().is_empty()
            && line(&self.name)
            && line(&self.place)
            && self
                .model
                .as_deref()
                .is_none_or(|s| !s.is_empty() && line(s))
    }
}

pub(crate) fn invalid(value: &serde_json::Value) -> Option<&'static str> {
    let mut ids = BTreeSet::new();
    let choices: PrinterQueues = serde_json::from_value(value.clone()).ok()?;
    if choices.queues.len() > 500
        || choices
            .queues
            .iter()
            .any(|(id, queue)| !queue.valid(id) || !ids.insert(id.to_ascii_lowercase()))
        || choices.default.as_deref().is_some_and(|id| !printer_id(id))
        || value["status-bars"]
            .as_object()
            .is_some_and(|bars| bars.keys().any(|id| !printer_id(id)))
    {
        return Some("Use a printer name and an address without a user name or password.");
    }
    None
}
