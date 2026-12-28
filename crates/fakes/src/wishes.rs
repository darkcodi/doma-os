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
//!
//! [app.krita]             # one app, by its name in the profile, however many others there are
//! fail = "build"          # or "download", as without a network, or "unknown": nixpkgs has no such app
//! takes-ms = 5000         # how long it takes until it is there. The same as above, unless named
//! waits = true            # its download goes on until this line is gone
//! ```

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify::{self, WatchFlags};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::mem::MaybeUninit;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Wishes {
    pub fail: Option<Fail>,
    pub takes_ms: Option<u64>,
    pub needs_restart: bool,
    pub confirm: Option<Confirm>,
    pub app: BTreeMap<String, App>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct App {
    pub fail: Option<FailApp>,
    pub takes_ms: Option<u64>,
    pub waits: bool,
}

/// Why an app can't be had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailApp {
    Build,
    Download,
    Unknown,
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

    pub fn fail_app(&self, app: &str) -> Option<FailApp> {
        self.app.get(app).and_then(|app| app.fail)
    }

    /// Goes on once none of these apps has to wait any more, without looking twice for nothing.
    pub fn wait_for(state: &Path, apps: &[&String]) -> Result<(), String> {
        let odd = |e: rustix::io::Errno| format!("{} can't be watched: {e}.", state.display());
        let flags = inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK;
        let watch = inotify::init(flags).map_err(odd)?;
        let changes = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::DELETE;
        inotify::add_watch(&watch, state, changes).map_err(odd)?;
        let mut room = [MaybeUninit::uninit(); 4096];
        let mut changed = inotify::Reader::new(&watch, &mut room);
        loop {
            let wishes = Wishes::read(state)?;
            let waits = |app: &&String| wishes.app.get(*app).is_some_and(|app| app.waits);
            if !apps.iter().any(waits) {
                return Ok(());
            }
            // Whoever has asked reads what this says. If that ends, nobody waits for the app any more.
            let said = std::io::stderr();
            let mut both = [
                PollFd::new(&watch, PollFlags::IN),
                PollFd::new(&said, PollFlags::empty()),
            ];
            poll(&mut both, None).map_err(odd)?;
            if both[1].revents().contains(PollFlags::ERR) {
                return Err("nobody waits for this any more.".into());
            }
            match changed.next() {
                Ok(_) | Err(rustix::io::Errno::AGAIN) => {}
                Err(e) => return Err(odd(e)),
            }
        }
    }

    /// The same for an app that isn't on the disk.
    pub fn app_takes(&self, app: &str) -> Duration {
        let own = self.app.get(app).and_then(|app| app.takes_ms);
        own.map_or_else(|| self.takes(), Duration::from_millis)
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
