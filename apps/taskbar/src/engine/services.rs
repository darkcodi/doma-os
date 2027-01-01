//! Doma's own services on the session bus: the profile service, the session manager and the notifications.

use super::{Tell, refusal};
use crate::model::layouts::Keys;
use crate::model::tray::{Key, Night};
use crate::model::{News, Refusal};
use doma_bus::types::{Job, Missed, Shared, Sources, Status};
use doma_bus::{NotificationsProxy, ProfileProxy, SessionProxy, SharingProxy};
use doma_profile::{Change, Setup};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::pin::Pin;
use std::time::Duration;
use tokio::time::Instant;
use zbus::proxy::CacheProperties;
use zbus::{Connection, Variant};

/// How long a service may take to say how things are.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// The session manager starts a service again within moments. Until then, nothing flickers.
const COMES_BACK: Duration = Duration::from_secs(3);

/// Follows the profile: what there is to say about changes, what is being built, and night light.
pub async fn follow_profile(bus: Connection, tell: Tell, patience: Duration) {
    let work = async {
        let profile = ProfileProxy::new(&bus).await?;
        // Listening comes first, or a change in between would be missed.
        let mut status = profile.receive_status_changed().await?;
        let mut changed = profile.receive_changed().await?;
        let mut jobs = profile.receive_job_changed().await?;
        let mut owner = profile.inner().receive_owner_changed().await?;
        let (mut read_status, mut read_setup) = (true, true);
        let mut status_answer: Option<Answer<'_>> = None;
        let mut setup_answer: Option<Answer<'_>> = None;
        // When the owner should see that nothing is known. The answer still counts when it comes later.
        let mut late: Option<Instant> = None;
        let mut gone = false;
        // `ProfileGone` was the last that was told, and it takes night light along.
        let mut nothing_known = false;
        loop {
            // One question at a time, unless the last one may never be answered.
            if read_status && (status_answer.is_none() || late.is_none()) {
                read_status = false;
                status_answer = Some(Box::pin(profile.status()));
                late = Some(Instant::now() + patience);
            }
            if read_setup {
                read_setup = false;
                setup_answer = Some(Box::pin(profile.setup()));
            }
            tokio::select! {
                answer = answered(&mut status_answer) => {
                    late = None;
                    match answer.map(|text| parse::<Status>(&text)) {
                        Ok(Some(status)) => {
                            tell(News::Status(Box::new(status)));
                            read_setup |= std::mem::take(&mut nothing_known);
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!("nothing is known about changes: {}", why(e).text);
                            nothing_known = true;
                            tell(News::ProfileGone);
                        }
                    }
                }
                answer = answered(&mut setup_answer) => {
                    match answer.map(|text| parse::<Setup>(&text)) {
                        Ok(Some(setup)) => {
                            tell(News::Night(Night::of(&setup.night_light)));
                            let keys = Keys::of(&setup.keyboard, &setup.shortcuts);
                            tell(News::LayoutKeys(keys));
                            tell(News::Places(setup.start_menu));
                            tell(News::TrayIcons(setup.tray_icons));
                            tell(News::Pins(setup.taskbar.map(|bar| bar.pins)));
                        }
                        Ok(None) => {}
                        // Before there is a profile, there is no night light either.
                        Err(e) => tracing::info!("nothing is known about night light: {}", why(e).text),
                    }
                }
                () = tokio::time::sleep_until(late.unwrap_or_else(Instant::now)), if late.is_some() => {
                    tracing::warn!("the profile service takes its time");
                    late = None;
                    nothing_known = true;
                    tell(News::ProfileGone);
                }
                Some(_) = status.next() => read_status = true,
                Some(change) = changed.next() => {
                    read_setup |= change
                        .args()
                        .map_or(true, |args| args.keys.iter().any(|key| concerns_us(key)));
                }
                Some(job) = jobs.next() => {
                    if let Ok(args) = job.args()
                        && let Some(job) = parse::<Job>(&args.job)
                    {
                        tell(News::Job(Box::new(job)));
                    }
                }
                Some(new) = owner.next() => {
                    gone = new.is_none();
                    (read_status, read_setup) = (!gone, !gone);
                    // Whoever was asked before is no more.
                    (status_answer, setup_answer, late) = (None, None, None);
                }
                () = tokio::time::sleep(COMES_BACK), if gone => {
                    gone = false;
                    nothing_known = true;
                    tell(News::ProfileGone);
                }
                else => return zbus::Result::Ok(()),
            }
        }
    };
    if let Err(e) = work.await {
        tracing::warn!("the profile service can't be followed: {e}");
        tell(News::ProfileGone);
    }
}

/// What a service will say.
type Answer<'a> = Pin<Box<dyn Future<Output = zbus::Result<String>> + Send + 'a>>;

/// Waits for an answer that somebody asked for, and forever for none.
async fn answered(waiting: &mut Option<Answer<'_>>) -> zbus::Result<String> {
    let Some(answer) = waiting else {
        return std::future::pending().await;
    };
    let answer = answer.await;
    *waiting = None;
    answer
}

/// A key names a setting, a whole section, or with `profile` everything, when there is one now or none any more.
fn concerns_us(key: &str) -> bool {
    let section = key.split('.').next().unwrap_or_default();
    [
        "",
        "profile",
        "night-light",
        "keyboard",
        "shortcut",
        "start-menu",
        "taskbar",
        "tray-icons",
    ]
    .contains(&section)
}

/// Says once which release this is. The next one brings a taskbar of its own.
pub async fn say_version(bus: Connection, tell: Tell) {
    let answer = match profile(&bus).await {
        Ok(profile) => within(profile.sources()).await,
        Err(why) => Err(why),
    };
    match answer {
        Ok(text) => {
            if let Some(sources) = parse::<Sources>(&text).filter(|s| s.official_build) {
                tell(News::Version(sources.build));
            }
        }
        Err(why) => tracing::info!("nothing is known about this release: {}", why.text),
    }
}

/// Follows the list of missed notifications.
pub async fn follow_missed(bus: Connection, tell: Tell) {
    let work = async {
        let notifications = NotificationsProxy::new(&bus).await?;
        let mut changed = notifications.receive_missed_changed().await?;
        loop {
            match within(notifications.missed()).await {
                Ok(list) => tell(News::Missed(
                    parse::<Vec<Missed>>(&list).unwrap_or_default(),
                )),
                Err(why) => tracing::info!("nothing is known about notifications: {}", why.text),
            }
            // The program behind it ends when it has nothing to do. The list stays as it was.
            if changed.next().await.is_none() {
                return zbus::Result::Ok(());
            }
        }
    };
    if let Err(e) = work.await {
        tracing::warn!("missed notifications can't be followed: {e}");
    }
}

/// Follows who sees displays and windows. The name is there only while somebody does, and asking never starts anything.
pub async fn follow_sharing(bus: Connection, tell: Tell) {
    let work = async {
        let sharing = SharingProxy::new(&bus).await?;
        let mut changed = sharing.receive_sharing_changed().await?;
        let mut owner = sharing.inner().receive_owner_changed().await?;
        // Somebody may have been watching before the taskbar was there.
        let mut there = zbus::fdo::DBusProxy::new(&bus)
            .await?
            .name_has_owner(doma_bus::SHARING.bus.try_into()?)
            .await?;
        loop {
            let list = match there {
                true => within(sharing.list()).await,
                false => Ok("[]".into()),
            };
            match list {
                Ok(list) => tell(News::Sharing(
                    parse::<Vec<Shared>>(&list).unwrap_or_default(),
                )),
                Err(why) => tracing::warn!("nothing is known about sharing: {}", why.text),
            }
            tokio::select! {
                Some(_) = changed.next() => {}
                Some(new) = owner.next() => there = new.is_some(),
                else => return zbus::Result::Ok(()),
            }
        }
    };
    if let Err(e) = work.await {
        tracing::warn!("sharing can't be followed: {e}");
    }
}

pub async fn stop_sharing(bus: &Connection, id: &str) -> Result<(), Refusal> {
    let sharing = SharingProxy::new(bus).await.map_err(why)?;
    sharing.stop(id).await.map_err(why)
}

/// The taskbar as others see it, through the
/// [standard interface](https://specifications.freedesktop.org/desktop-entry-spec/latest/dbus.html).
struct Application(Tell);

type About = HashMap<String, zbus::OwnedVariant>;

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _about: About) {
        (self.0)(News::Called);
    }

    fn open(&self, _files: Vec<String>, _about: About) {
        (self.0)(News::Called);
    }

    /// The session manager passes on the keys for the volume and the brightness.
    fn activate_action(&self, name: String, _values: Vec<zbus::OwnedVariant>, _about: About) {
        if let Some(key) = Key::named(&name) {
            (self.0)(News::Key(key));
        }
    }
}

/// Lets a shortcut lead to the taskbar, for those who have no pointer at hand.
pub async fn be_called(bus: Connection, tell: Tell) {
    use zbus::fdo::RequestNameFlags;
    let work = async {
        let application = Application(tell);
        bus.object_server()
            .at("/os/doma/App/taskbar", application)
            .await?;
        // While the desktop is replaced, the last one may still have it.
        let flags = RequestNameFlags::ALLOW_REPLACEMENT | RequestNameFlags::REPLACE_EXISTING;
        bus.request_name_with_flags("os.doma.App.taskbar", flags)
            .await
    };
    if let Err(e) = work.await {
        tracing::warn!("no shortcut can lead to the taskbar: {e}");
    }
}

fn parse<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text)
        .inspect_err(|e| tracing::warn!("an answer can't be read: {e}"))
        .ok()
}

async fn within<T>(work: impl Future<Output = zbus::Result<T>>) -> Result<T, Refusal> {
    match tokio::time::timeout(PATIENCE, work).await {
        Ok(result) => result.map_err(why),
        Err(_) => Err(refusal("There was no answer.")),
    }
}

/// What a service said, as a sentence for the owner.
fn why(error: zbus::Error) -> Refusal {
    match error {
        zbus::Error::MethodError(name, text, _) => Refusal {
            busy: name.as_str() == "os.doma.Error.Busy",
            text: text
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| "It didn't say why.".into()),
        },
        zbus::Error::FDO(error) => refusal(match *error {
            zbus::fdo::Error::ServiceUnknown(_)
            | zbus::fdo::Error::NameHasNoOwner(_)
            | zbus::fdo::Error::NoReply(_)
            | zbus::fdo::Error::Disconnected(_) => {
                "The part of Doma that does this isn't running.".to_owned()
            }
            other => other.to_string(),
        }),
        other => refusal(other.to_string()),
    }
}

async fn session(bus: &Connection) -> Result<SessionProxy<'static>, Refusal> {
    // Nothing here looks at its properties.
    SessionProxy::builder(bus)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(why)
}

async fn profile(bus: &Connection) -> Result<ProfileProxy<'static>, Refusal> {
    ProfileProxy::new(bus).await.map_err(why)
}

async fn notifications(bus: &Connection) -> Result<NotificationsProxy<'static>, Refusal> {
    NotificationsProxy::new(bus).await.map_err(why)
}

pub async fn open(bus: &Connection, app: &str, files: &[String]) -> Result<(), Refusal> {
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let opened = session(bus).await?.open(app, &files, "").await;
    opened.map(drop).map_err(why)
}

pub async fn lock(bus: &Connection) -> Result<(), Refusal> {
    session(bus).await?.lock().await.map_err(why)
}

pub async fn end(bus: &Connection, pid: u32) -> Result<(), Refusal> {
    session(bus).await?.end(pid).await.map_err(why)
}

pub async fn leave(bus: &Connection, how: &str) -> Result<(), Refusal> {
    session(bus).await?.leave(how).await.map_err(why)
}

pub async fn at_risk(bus: &Connection) -> Result<Vec<String>, Refusal> {
    profile(bus).await?.at_risk().await.map_err(why)
}

pub async fn let_go(bus: &Connection, paths: &[String]) -> Result<(), Refusal> {
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    profile(bus).await?.let_go(&paths).await.map_err(why)
}

pub async fn apply(bus: &Connection, changes: &[Change]) -> Result<(), Refusal> {
    let changes = serde_json::to_string(changes).map_err(|e| refusal(e.to_string()))?;
    let applied = profile(bus).await?.apply(&changes).await;
    applied.map(drop).map_err(why)
}

pub async fn keep_version(bus: &Connection) -> Result<(), Refusal> {
    let kept = profile(bus).await?.keep_version().await;
    kept.map(drop).map_err(why)
}

pub async fn answer_missed(bus: &Connection, id: u32, key: &str) -> Result<(), Refusal> {
    notifications(bus).await?.answer(id, key).await.map_err(why)
}

pub async fn forget_missed(bus: &Connection, ids: &[u32]) -> Result<(), Refusal> {
    notifications(bus).await?.forget(ids).await.map_err(why)
}

pub async fn mark_read(bus: &Connection, ids: &[u32]) -> Result<(), Refusal> {
    notifications(bus).await?.mark_read(ids).await.map_err(why)
}

/// Tells the owner something that needs no answer.
pub async fn notify(bus: &Connection, title: &str, text: &str) -> Result<(), Refusal> {
    let nothing: &[&str] = &[];
    // The text comes from other programs, and `<` in it isn't a tag.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let hints: HashMap<&str, Variant<'_>> = HashMap::new();
    let body = ("Doma", 0u32, "warn", title, text, nothing, hints, -1i32);
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &body,
    )
    .await
    .map(drop)
    .map_err(why)
}

/// How long the balloon about the battery or a printer stays. Then it is in the list, until that is over.
const WARNS: i32 = 20_000;

/// Says that the battery is low. A click leads to Power Options. Returns the number of the notification.
pub async fn warn(bus: &Connection, ups: bool, title: &str, text: &str) -> Result<u32, Refusal> {
    let address = "doma:settings/power";
    let (app, sign) = if ups {
        ("UPS", "plug")
    } else {
        ("Battery", "battery-empty")
    };
    balloon(bus, app, sign, title, text, address).await
}

/// Says that something needs the owner. A click leads to this address. Returns the number of the notification.
pub async fn balloon(
    bus: &Connection,
    app: &str,
    sign: &str,
    title: &str,
    text: &str,
    address: &str,
) -> Result<u32, Refusal> {
    let nothing: &[&str] = &[];
    // Titles of documents and names of printers come from strangers, and `<` in one isn't a tag.
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let hints: HashMap<&str, Variant<'_>> =
        HashMap::from([("x-doma-address", Variant::from(address))]);
    let body = (app, 0u32, sign, title, text, nothing, hints, WARNS);
    let answer = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &body,
        )
        .await
        .map_err(why)?;
    answer.body().deserialize().map_err(why)
}

/// It isn't so any more.
pub async fn take_back(bus: &Connection, id: u32) -> Result<(), Refusal> {
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "CloseNotification",
        &(id,),
    )
    .await
    .map(drop)
    .map_err(why)
}
