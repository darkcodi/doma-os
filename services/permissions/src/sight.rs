//! Which apps somebody can see. A question from one that is hidden would come out of nowhere, so it waits.
//!
//! The compositor says it on `desktop.sock`, and only as long as a question waits: whoever watches is woken up by every window that
//! moves over another one.

use crate::runs::Run;
use doma_desktop::{
    Client, ClientEvent, Refusal, Seen, Sight, ToCompositor, ToProgram, Topic, code,
};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::time::Duration;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::time::Instant;

/// So long the compositor may take for its first answer.
const FIRST: Duration = Duration::from_secs(2);

pub enum Eyes {
    /// Nobody has a question.
    Closed,
    Open {
        client: Box<Client>,
        readable: AsyncFd<OwnedFd>,
        /// `None` until the compositor has said it once.
        seen: Option<Vec<Seen>>,
        since: Instant,
    },
    /// There is no compositor that could say it, so everybody counts as seen.
    Blind,
}

impl Eyes {
    /// Brings itself up to date, without waiting.
    pub fn look(&mut self) {
        if let Eyes::Closed = self {
            *self = open()
                .unwrap_or_else(|error| {
                    tracing::debug!("Nobody says which apps are seen: {error}");
                    None
                })
                .unwrap_or(Eyes::Blind);
        }
        let Eyes::Open {
            client,
            seen,
            since,
            ..
        } = self
        else {
            return;
        };
        for event in client.dispatch() {
            match event {
                ClientEvent::Line(ToProgram::Seen { list }) => *seen = Some(list),
                ClientEvent::Line(line) => {
                    if let Some(request) = line.request() {
                        let refusal =
                            Refusal::new(code::UNSUPPORTED, "This program has no window.");
                        client.answer(request, Err::<(), _>(refusal));
                    }
                }
                ClientEvent::Gone => {
                    *self = Eyes::Blind;
                    return;
                }
            }
        }
        if seen.is_none() && since.elapsed() > FIRST {
            *self = Eyes::Blind;
        }
    }

    pub fn close(&mut self) {
        *self = Eyes::Closed;
    }

    /// Returns when [`Eyes::look`] could find something new.
    pub async fn news(&self) {
        let Eyes::Open {
            readable,
            seen,
            since,
            ..
        } = self
        else {
            return std::future::pending().await;
        };
        let first = async {
            match seen {
                None => tokio::time::sleep_until(*since + FIRST).await,
                Some(_) => std::future::pending().await,
            }
        };
        tokio::select! {
            ready = readable.readable() => if let Ok(mut ready) = ready { ready.clear_ready() },
            () = first => {}
        }
    }

    /// Whether somebody can see this app, which has asked at `asked`. `young`: so many seconds after its start it needs no window.
    pub fn see(&self, app: &str, runs: &[&Run], asked: i64, young: i64) -> bool {
        let list = match self {
            Eyes::Blind => return true,
            Eyes::Open {
                seen: Some(list), ..
            } => list,
            _ => return false,
        };
        let mut windows = list
            .iter()
            .filter(|window| belongs(window, app, runs))
            .peekable();
        if windows.peek().is_some() {
            return windows.any(|window| window.sight != Sight::Hidden);
        }
        // Without a run, the portal has asked, and it has its own reasons.
        runs.is_empty() || runs.iter().any(|run| asked - run.started < young)
    }
}

fn open() -> io::Result<Option<Eyes>> {
    let made = Client::connect("permission-service", env!("CARGO_PKG_VERSION"));
    let Some(mut client) = made.map_err(io::Error::other)? else {
        return Ok(None);
    };
    client.send(&ToCompositor::Watch {
        what: vec![Topic::Seen],
    });
    let readable = client.as_fd().try_clone_to_owned()?;
    // SAFETY: the descriptor belongs to this alone, and moves into the `AsyncFd`, which lets go of it before it drops it.
    let readable = unsafe { AsyncFd::register_with_interest(readable, Interest::READABLE) };
    Ok(Some(Eyes::Open {
        client: Box::new(client),
        readable: readable.map_err(io::Error::from)?,
        seen: None,
        since: Instant::now(),
    }))
}

/// Whether a window is one of this app: its program was started by the room, is in the same group of systemd, or says the name.
fn belongs(window: &Seen, app: &str, runs: &[&Run]) -> bool {
    let is_from = |room: u32| {
        window.pid.is_some_and(|pid| {
            comes_from(pid, room) || group(pid).is_some_and(|own| group(room) == Some(own))
        })
    };
    let bare = match app.split_once('.') {
        Some(("flathub", id)) => id,
        Some(("download", rest)) => rest.rsplit_once('.').map_or(rest, |(name, _)| name),
        _ => app,
    };
    runs.iter().filter_map(|run| run.pid).any(is_from)
        || window.app == app
        || window.app.eq_ignore_ascii_case(bare)
}

/// `app-doma-krita-4711.scope`
fn group(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = text.lines().find_map(|line| line.strip_prefix("0::"))?;
    let is_app = |part: &&str| part.starts_with("app-") && part.ends_with(".scope");
    path.split('/').find(is_app).map(str::to_owned)
}

fn comes_from(pid: u32, room: u32) -> bool {
    let mut at = pid;
    // Nothing is this deep, and a number that is given anew could lead in a circle.
    for _ in 0..64 {
        if at == room {
            return true;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{at}/stat")) else {
            return false;
        };
        // The name of the program is in brackets, and can have any letters in it.
        let rest = stat.rsplit_once(") ").map_or("", |(_, rest)| rest);
        match rest
            .split(' ')
            .nth(1)
            .and_then(|parent| parent.parse().ok())
        {
            Some(parent) if parent > 1 => at = parent,
            _ => return false,
        }
    }
    false
}
