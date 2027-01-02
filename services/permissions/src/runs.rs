//! Apps that run right now. A run ends with the connection of the room that started it.
//!
//! They are also in `$XDG_RUNTIME_DIR/doma/permission-runs.json`. If this service crashes, the next one goes on with them, and the
//! rooms notice nothing. Check the live room again before restoring its run.

use crate::places::{Places, write_whole};
use doma_permissions::App;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Run {
    pub app: String,
    /// The room, by its name on the bus.
    pub sender: String,
    pub pid: Option<u32>,
    /// Only the bus can supply this, also after a restart.
    #[serde(skip)]
    pub(crate) process: Option<std::sync::Arc<crate::caller::Process>>,
    /// Seconds since 1970.
    pub started: i64,
    /// The answers as they were at the start. What has been refused since then is no old no.
    pub before: App,
    /// What the owner has heard about in this run.
    #[serde(default)]
    pub told: HashSet<String>,
}

pub type Runs = BTreeMap<String, Run>;

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// Which bus the names belong to.
    bus: String,
    runs: Runs,
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// An ID that nobody can guess.
pub fn new_id() -> std::io::Result<String> {
    let mut random = [0; 16];
    let mut filled = 0;
    while filled < random.len() {
        filled +=
            rustix::rand::getrandom(&mut random[filled..], rustix::rand::GetRandomFlags::empty())?;
    }
    let digits: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("run-{digits}"))
}

pub fn load(places: &Places, bus: &str) -> Runs {
    let text = places.runs().and_then(|path| std::fs::read(path).ok());
    let file: File = text
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    if file.bus == bus {
        file.runs
    } else {
        Runs::new()
    }
}

pub fn save(places: &Places, bus: &str, runs: &Runs) {
    let Some(path) = places.runs() else { return };
    let file = File {
        bus: bus.into(),
        runs: runs.clone(),
    };
    let text = serde_json::to_vec(&file).unwrap_or_default();
    if let Err(error) = write_whole(&path, &text) {
        tracing::warn!("\"{}\" can't be written: {error}", path.display());
    }
}
