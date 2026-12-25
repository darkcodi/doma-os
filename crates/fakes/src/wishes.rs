//! How a test wants the stand-ins to behave.
//!
//! The service files say how they are started, and those are the same for every screen. So whatever a single test wants is in
//! `fake.toml` in Doma's folder for state, where a fixture can put it and a test can change it halfway:
//!
//! ```toml
//! fail = "prepare"        # or "switch": the next version can't be built, or doesn't start
//! takes-ms = 2000         # how long something takes that is slow on a real computer
//! needs-restart = true    # the next version can only start with a restart
//! confirm = "no"          # or "yes", or "ask" for the real prompt
//! ```

use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Wishes {
    pub fail: Option<Fail>,
    pub takes_ms: Option<u64>,
    pub needs_restart: bool,
    pub confirm: Option<Confirm>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Fail {
    Prepare,
    Switch,
}

/// What the owner says when Doma asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confirm {
    Yes,
    No,
    Ask,
}

impl Wishes {
    /// Read again for every call. A mistake in the file is an answer of its own, or a test would pass for the wrong reason.
    pub fn read(state: &Path) -> Result<Wishes, String> {
        let path = state.join("fake.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| format!("{}: {}", path.display(), e.message()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Wishes::default()),
            Err(e) => Err(format!("{} can't be read: {e}.", path.display())),
        }
    }

    /// Long enough to be seen, and short enough for a test.
    pub fn takes(&self) -> Duration {
        Duration::from_millis(self.takes_ms.unwrap_or(200))
    }

    /// The file first, then what the fixture says through `DOMA_CONFIRM`.
    pub fn confirm(&self) -> Result<Confirm, String> {
        if let Some(confirm) = self.confirm {
            return Ok(confirm);
        }
        match std::env::var("DOMA_CONFIRM").as_deref() {
            Err(_) | Ok("" | "yes") => Ok(Confirm::Yes),
            Ok("no") => Ok(Confirm::No),
            Ok("ask") => Ok(Confirm::Ask),
            Ok(other) => Err(format!(
                "DOMA_CONFIRM is \"{other}\". It can be yes, no or ask."
            )),
        }
    }
}
