//! What is outside of the window. `doma_lookout::holes` does the work, as it does for the daily look and for `doma holes`.

use crate::app::Msg;
use doma_bus::{ProfileProxy, SessionProxy, handler};
use doma_lookout::holes::{Found, Places, again, agent, everywhere};
use doma_profile::{Change, Computers, Setup};
use doma_toolkit::{Cx, Sender};
use futures_util::StreamExt;
use jiff::civil::Date;
use std::time::Duration;
use zbus::Connection;

const SOON: Duration = Duration::from_secs(20);
/// The setting for the daily look.
const KEY: &str = "security.known-holes";

/// What a look came to.
#[derive(Debug, Default)]
pub struct Report {
    pub found: Found,
    /// The day when the public list was last known to be the newest one. `None`: there is none yet.
    pub as_of: Option<Date>,
    /// Why there is no newer list, if somebody has asked for one.
    pub trouble: Option<String>,
}

pub trait Outside: 'static {
    /// Reads the lock files of the last look again. Ends in [`Msg::Report`].
    fn read(&mut self, cx: &mut Cx<Msg>);
    /// Gets the list and goes through all projects. Ends in [`Msg::Report`], too.
    fn look(&mut self, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Ignored`].
    fn ignore(&mut self, ids: Vec<String>, on: bool, cx: &mut Cx<Msg>);
    /// Says whether the daily look is on, now and whenever that changes: [`Msg::Daily`].
    fn follow(&mut self, cx: &mut Cx<Msg>);
    /// Ends in [`Msg::Done`].
    fn set_daily(&mut self, on: bool, cx: &mut Cx<Msg>);
    /// Shows a page in the browser. Ends in [`Msg::Done`].
    fn page(&mut self, address: String, cx: &mut Cx<Msg>);
}

/// This computer.
pub struct Here(pub Places);

/// Compares again, or from the beginning with the newest list.
pub fn report(places: &Places, all: bool) -> Result<Report, String> {
    let copy = places.copy();
    let updated = all.then(|| copy.update(&agent(), &places.list));
    let mut report = Report {
        trouble: updated.and_then(Result::err),
        as_of: copy.as_of(),
        ..Report::default()
    };
    let list = match copy.read() {
        Ok(list) => list,
        Err(_) if report.as_of.is_none() => return Ok(report),
        Err(why) => return Err(why),
    };
    report.found = match all {
        true => everywhere(places, &list)?,
        false => again(places, &list)?,
    };
    Ok(report)
}

impl Outside for Here {
    fn read(&mut self, cx: &mut Cx<Msg>) {
        let places = self.0.clone();
        cx.work(move || Msg::Report(Box::new(report(&places, false))));
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        let places = self.0.clone();
        cx.work(move || Msg::Report(Box::new(report(&places, true))));
    }

    fn ignore(&mut self, ids: Vec<String>, on: bool, cx: &mut Cx<Msg>) {
        let places = self.0.clone();
        cx.work(move || Msg::Ignored(places.ignore(ids, on)));
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        cx.listen(|sender| async move {
            if let Err(error) = follow(&sender).await {
                tracing::warn!("nothing is known about the profile: {error}");
            }
        });
    }

    fn set_daily(&mut self, on: bool, cx: &mut Cx<Msg>) {
        let change = Change::Set {
            key: KEY.into(),
            value: on.into(),
            computers: Computers::All,
        };
        cx.spawn(async move {
            let work = async {
                let changes = serde_json::to_string(&[change]).unwrap_or_default();
                let bus = Connection::session().await?;
                ProfileProxy::new(&bus).await?.apply(&changes).await
            };
            let done = match tokio::time::timeout(SOON, work).await {
                Ok(done) => done.map(drop).map_err(why),
                Err(_) => Err("Doma's profile service doesn't answer.".into()),
            };
            Msg::Done("Your profile wasn't changed.", done)
        });
    }

    fn page(&mut self, address: String, cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let find = tokio::task::spawn_blocking(|| handler::find(handler::WEB));
            let opened = match find.await.ok().flatten() {
                None => Err(format!(
                    "No browser is installed here. The page is {address}."
                )),
                Some(browser) => {
                    let open = async {
                        let bus = Connection::session().await?;
                        let session = SessionProxy::new(&bus).await?;
                        session.open(&browser, &[&*address], "").await
                    };
                    match tokio::time::timeout(SOON, open).await {
                        Ok(opened) => opened.map(drop).map_err(why),
                        Err(_) => Err("The part of Doma that starts apps doesn't answer.".into()),
                    }
                }
            };
            Msg::Done("The page can't be opened.", opened)
        });
    }
}

fn why(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) => why,
        error => {
            tracing::warn!("{error}");
            "A part of Doma isn't running. It starts again by itself.".into()
        }
    }
}

async fn follow(sender: &Sender<Msg>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let profile = ProfileProxy::new(&bus).await?;
    // Listening comes first, or a change in between would be missed.
    let mut changed = profile.receive_changed().await?;
    loop {
        let setup = profile.setup().await.unwrap_or_default();
        if let Ok(setup) = serde_json::from_str::<Setup>(&setup) {
            sender.send(Msg::Daily(setup.security.known_holes));
        }
        if changed.next().await.is_none() {
            return Ok(());
        }
    }
}
