//! What isn't the service of Doma Keys: the log and **Allowed now**, which the guard keeps, the browser, and other apps.

use crate::app::Own;
use crate::part::{Msg, OtherApp};
use doma_bus::{SessionProxy, handler};
use doma_guard::{Entry, Grant, Guard, Kind};
use doma_toolkit::Cx;
use futures_util::StreamExt;
use std::time::Duration;
use zbus::{Connection, DBusError};

const SOON: Duration = Duration::from_secs(20);

/// What the guard says about keys.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Guarded {
    /// The newest first.
    pub log: Vec<Entry>,
    pub allowed: Vec<Grant>,
}

pub trait Outside: 'static {
    /// Says whenever the log or **Allowed now** is different: [`Own::GuardChanged`].
    fn follow_guard(&mut self, cx: &mut Cx<Msg>);
    /// Ends in [`Own::Guard`].
    fn read_guard(&mut self, cx: &mut Cx<Msg>);
    /// Ends in [`Own::TakenBack`].
    fn take_back(&mut self, grants: Vec<u64>, cx: &mut Cx<Msg>);
    /// Shows a page in the browser. Ends in [`Own::Opened`].
    fn site(&mut self, address: String, cx: &mut Cx<Msg>);
    /// Starts another app of Doma. Ends in [`Own::Opened`].
    fn app(&mut self, app: &'static str, cx: &mut Cx<Msg>);
    /// The same for what the smaller windows need.
    fn start(&mut self, app: OtherApp, cx: &mut Cx<Msg>);
    /// Asks the profile for the mark of its recovery key. Ends in [`Own::Profile`].
    fn read_profile(&mut self, cx: &mut Cx<Msg>);
}

/// This computer.
pub struct Here;

/// Its own sentence. What the bus says is for the log, because it has names in it that nobody knows.
fn why(error: doma_bus::Error) -> String {
    tracing::warn!("the guard: {error}");
    let said = match &error {
        doma_bus::Error::Bus(_) => None,
        error => error.description().filter(|said| !said.is_empty()),
    };
    said.unwrap_or("The part of Doma that keeps the log doesn't answer.")
        .into()
}

async fn soon<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    match tokio::time::timeout(SOON, work).await {
        Ok(done) => done,
        Err(_) => Err("A part of Doma doesn't answer.".into()),
    }
}

async fn guarded() -> Result<Guarded, String> {
    let guard = Guard::system().await.map_err(why)?;
    let mut allowed = guard.allowed().await.map_err(why)?;
    allowed.retain(|grant| grant.kind == Kind::Key);
    Ok(Guarded {
        log: guard.log(Some(Kind::Key)).await.map_err(why)?,
        allowed,
    })
}

fn failed(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) => why,
        error => {
            tracing::warn!("{error}");
            "The part of Doma that starts apps doesn't answer.".into()
        }
    }
}

async fn open(app: &str, words: &[&str]) -> Result<(), String> {
    open_one_of(&[app], words).await
}

/// The first of these that is installed.
async fn open_one_of(apps: &[&str], words: &[&str]) -> Result<(), String> {
    let bus = Connection::session().await.map_err(failed)?;
    let session = SessionProxy::new(&bus).await.map_err(failed)?;
    let mut last = Ok(());
    for app in apps {
        last = match session.open(app, words, "").await {
            Ok(_) => return Ok(()),
            Err(zbus::Error::MethodError(name, why, _)) if name.ends_with(".NotFound") => {
                Err(why.unwrap_or_default())
            }
            Err(error) => return Err(failed(error)),
        };
    }
    last
}

impl Outside for Here {
    fn follow_guard(&mut self, cx: &mut Cx<Msg>) {
        cx.listen(|sender| async move {
            let follow = async {
                let guard = Guard::system().await?;
                let mut changes = guard.proxy().receive_guard_changed().await?;
                while changes.next().await.is_some() {
                    sender.send(Msg::Own(Own::GuardChanged));
                }
                Ok::<(), doma_bus::Error>(())
            };
            if let Err(error) = follow.await {
                tracing::warn!("Nothing is heard from the guard: {error}");
            }
        });
    }

    fn read_guard(&mut self, cx: &mut Cx<Msg>) {
        cx.spawn(async { Msg::Own(Own::Guard(soon(guarded()).await)) });
    }

    fn take_back(&mut self, grants: Vec<u64>, cx: &mut Cx<Msg>) {
        let work = async move {
            let guard = Guard::system().await.map_err(why)?;
            for grant in grants {
                guard.take_back(grant).await.map_err(why)?;
            }
            Ok(())
        };
        cx.spawn(async { Msg::Own(Own::TakenBack(soon(work).await)) });
    }

    fn site(&mut self, address: String, cx: &mut Cx<Msg>) {
        let work = async move {
            let find = tokio::task::spawn_blocking(|| handler::find(handler::WEB));
            match find.await.ok().flatten() {
                Some(browser) => open(&browser, &[&address]).await,
                None => Err(format!(
                    "No browser is installed here. The page is {address}."
                )),
            }
        };
        let what = "The website can't be opened.";
        cx.spawn(async move { Msg::Own(Own::Opened(what, soon(work).await)) });
    }

    fn app(&mut self, app: &'static str, cx: &mut Cx<Msg>) {
        let what = "The other window can't be opened.";
        cx.spawn(async move { Msg::Own(Own::Opened(what, soon(open(app, &[])).await)) });
    }

    fn start(&mut self, app: OtherApp, cx: &mut Cx<Msg>) {
        // The name of its desktop file, and the one that it had before.
        const ONE_PASSWORD: [&str; 2] = ["com.onepassword.OnePassword", "1password"];
        let what = match app {
            OtherApp::OnePassword => "1Password can't be opened.",
            OtherApp::GetOnePassword => "Software can't be opened.",
            OtherApp::Git => "Control Panel can't be opened.",
        };
        cx.spawn(async move {
            let opened = async {
                match app {
                    OtherApp::OnePassword => open_one_of(&ONE_PASSWORD, &[]).await,
                    OtherApp::GetOnePassword => open("software", &["_1password-gui"]).await,
                    OtherApp::Git => open("settings", &["doma:settings/git"]).await,
                }
            };
            Msg::Own(Own::Opened(what, soon(opened).await))
        });
    }

    fn read_profile(&mut self, cx: &mut Cx<Msg>) {
        let profile = crate::profile::profile();
        cx.work(move || Msg::Own(Own::Profile(profile.read())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_reads_the_names_of_the_bus() {
        let own = doma_bus::Error::NotFound("That permission is over.".into());
        assert_eq!(why(own), "That permission is over.");
        let bus = zbus::Error::Failure("org.freedesktop.DBus.Error.ServiceUnknown".into());
        assert_eq!(
            why(doma_bus::Error::Bus(bus)),
            "The part of Doma that keeps the log doesn't answer."
        );
    }
}
