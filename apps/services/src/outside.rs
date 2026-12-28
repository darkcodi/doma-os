//! What is outside of the window: systemd, the profile, the journal, and other apps.
//!
//! systemd says when a service starts or ends, and the profile service when a setting is different. Between that, nothing happens.

use crate::app::Msg;
use crate::rows::Key;
use doma_bus::types::{JobState, Pending, Status};
use doma_bus::{ProfileProxy, SessionProxy};
use doma_events::journal::{Journal, Limit, Query, Unit};
use doma_profile::{Change, Setup};
use doma_toolkit::{Cx, Sender};
use doma_units::act::Act;
use doma_units::{memory, systemd};
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::Duration;
use zbus::Connection;

const SOON: Duration = Duration::from_secs(10);
/// So many lines of a service are in its properties.
pub const LINES: usize = 5;

/// What the profile says.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub setup: Setup,
    /// What isn't active yet.
    pub pending: Vec<Pending>,
}

/// A line of the journal: when it was written, in microseconds since 1970, and what.
pub type Line = (i64, String);

pub trait Outside: 'static {
    /// Follows systemd and the profile, with [`Msg::Services`] and [`Msg::Known`].
    fn follow(&mut self, cx: &mut Cx<Msg>);
    /// Reads how much memory these groups have, and ends in [`Msg::Memory`].
    fn memory(&mut self, groups: Vec<(Key, String)>, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Lines`].
    fn lines(&mut self, key: Key, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Did`].
    fn act(&mut self, key: Key, act: Act, cx: &mut Cx<Msg>);
    /// Writes into the profile. With `build`, the new version is made ready, and the owner activates it. Ends in [`Msg::Written`].
    fn write(&mut self, changes: Vec<Change>, build: bool, cx: &mut Cx<Msg>);
    /// Opens another app of Doma.
    fn open(&mut self, app: &str, what: Vec<String>, cx: &mut Cx<Msg>);
}

/// This computer.
pub struct Here;

impl Outside for Here {
    fn follow(&mut self, cx: &mut Cx<Msg>) {
        cx.listen(|sender| async move { follow_systemd(false, &sender).await });
        // On a virtual screen, there is one bus for both.
        if std::env::var_os("DOMA_SCREEN").is_none_or(|name| name.is_empty()) {
            cx.listen(|sender| async move { follow_systemd(true, &sender).await });
        }
        cx.listen(|sender| async move {
            if let Err(error) = follow_profile(&sender).await {
                tracing::warn!("nothing is known about the profile: {error}");
            }
        });
    }

    fn memory(&mut self, groups: Vec<(Key, String)>, cx: &mut Cx<Msg>) {
        cx.work(move || {
            let all = memory::groups();
            let of = |(key, group): (Key, String)| Some((key, memory::of(&all, &group)?));
            Msg::Memory(groups.into_iter().filter_map(of).collect())
        });
    }

    fn lines(&mut self, key: Key, cx: &mut Cx<Msg>) {
        cx.work(move || {
            let query = Query {
                unit: Some(Unit {
                    name: key.unit.clone(),
                    session: key.session,
                }),
                ..Query::default()
            };
            let mut lines: Vec<Line> = Vec::new();
            let limit = Limit {
                lines: LINES,
                time: Duration::from_secs(4),
            };
            let read = Journal::new().read(&query, None, limit, &Arc::default(), |line| {
                lines.push((line.at, line.text));
                Ok(())
            });
            if let Err(error) = read {
                tracing::warn!("the journal of {} can't be read: {error}", key.unit);
            }
            // The newest one came first.
            lines.reverse();
            Msg::Lines(key, lines)
        });
    }

    fn act(&mut self, key: Key, act: Act, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let did = async {
                let bus = Connection::session()
                    .await
                    .map_err(|error| error.to_string())?;
                if key.session {
                    // Whoever is signed in starts and stops their own, and that needs nobody's right.
                    let did = doma_units::act::act(&bus, &key.unit, act).await;
                    return did.map_err(|refusal| refusal.text().to_owned());
                }
                let profile = ProfileProxy::new(&bus).await.map_err(why)?;
                profile.service(&key.unit, act.word()).await.map_err(why)
            };
            let did = did.await;
            Msg::Did(key, act, did)
        });
    }

    fn write(&mut self, changes: Vec<Change>, build: bool, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let work = async {
                let changes = serde_json::to_string(&changes).unwrap_or_default();
                let bus = Connection::session().await?;
                let profile = ProfileProxy::new(&bus).await?;
                profile.apply(&changes).await?;
                if build && let Err(error) = profile.build().await {
                    tracing::info!("nothing is built yet: {error}");
                }
                Ok(())
            };
            Msg::Written(match tokio::time::timeout(SOON, work).await {
                Ok(done) => done.map_err(why),
                Err(_) => {
                    Err("Doma's profile service doesn't answer. Try it again in a moment.".into())
                }
            })
        });
    }

    fn open(&mut self, app: &str, what: Vec<String>, cx: &mut Cx<Msg>) {
        let app = app.to_owned();
        cx.spawn(async move {
            let opened = async {
                let bus = Connection::session().await?;
                let what: Vec<&str> = what.iter().map(String::as_str).collect();
                SessionProxy::new(&bus).await?.open(&app, &what, "").await
            };
            let opened = tokio::time::timeout(SOON, opened).await;
            if !matches!(opened, Ok(Ok(_))) {
                tracing::warn!("{app} can't be opened: {opened:?}");
            }
            Msg::Opened(matches!(opened, Ok(Ok(_))))
        });
    }
}

fn why(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) => why,
        error => {
            tracing::warn!("the profile service: {error}");
            "Doma's profile service isn't running. It starts again by itself.".into()
        }
    }
}

async fn follow_systemd(session: bool, sender: &Sender<Msg>) {
    let bus = match session {
        true => Connection::session().await,
        false => Connection::system().await,
    };
    let tell = |services| {
        sender.send(Msg::Services(session, services));
        true
    };
    let ended = match &bus {
        Ok(bus) => systemd::follow(bus, tell).await,
        Err(error) => Err(error.clone()),
    };
    tracing::warn!("systemd doesn't say any more what runs: {ended:?}");
    sender.send(Msg::Services(session, None));
}

async fn follow_profile(sender: &Sender<Msg>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let profile = ProfileProxy::new(&bus).await?;
    // Listening comes first, or a change in between would be missed.
    let mut status = profile.receive_status_changed().await?;
    let mut changed = profile.receive_changed().await?;
    let mut jobs = profile.receive_job_changed().await?;
    loop {
        let known = async {
            let setup: Setup = serde_json::from_str(&profile.setup().await.ok()?).ok()?;
            let status: Status = serde_json::from_str(&profile.status().await.ok()?).ok()?;
            Some(Known {
                setup,
                pending: status.pending,
            })
        };
        sender.send(Msg::Known(known.await.map(Box::new)));
        loop {
            tokio::select! {
                Some(_) = status.next() => break,
                Some(_) = changed.next() => break,
                Some(job) = jobs.next() => {
                    // How far one is doesn't matter here.
                    let job = job.args().ok().and_then(|args| {
                        serde_json::from_str::<doma_bus::types::Job>(&args.job).ok()
                    });
                    if job.is_some_and(|job| job.state != JobState::Running) {
                        break;
                    }
                }
                else => return Ok(()),
            }
        }
    }
}
