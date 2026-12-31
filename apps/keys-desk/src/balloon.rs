//! *Save this login?*: the balloon after a sign-in. *Not saved*, if that didn't work. And *Nobody answered*, after a question of Doma Keys
//! while nobody was there. Doma's notifications show them, as those of every app.
//!
//! **Every program of the owner can fake a click in it,** because it goes over the session bus. So the service only saves with it what was just
//! typed, see `doma_keys::firefox`.

use crate::Msg;
use doma_keys::firefox::{Offer, What};
use doma_toolkit::Cx;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use zbus::Variant;

const ICON: &str = "key";
/// The names of the buttons on the bus begin with this, before their number.
const BUTTON: &str = "row-";
/// A click on the balloon itself, by its name in the standard.
const WHOLE: &str = "default";
const NAME: &str = "org.freedesktop.Notifications";
/// Why one has closed: somebody has clicked its x, or one of its buttons.
const BY_SOMEBODY: u32 = 2;

/// One that shows. It closes when this is dropped.
pub struct Balloon {
    pub offer: u64,
    _closes: Closes,
}

/// Dropped, it closes the balloon.
pub type Closes = tokio::sync::oneshot::Sender<()>;

/// What one says, and its buttons.
struct Says {
    title: String,
    text: String,
    buttons: Vec<(usize, String)>,
    /// A click beside the buttons counts as one on the first.
    is_a_button: bool,
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: &str,
        replaces: u32,
        icon: &str,
        title: &str,
        text: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        time: i32,
    ) -> zbus::Result<u32>;
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
}

/// The title and the text. Names come from a website and from whoever has typed them.
pub fn words(offer: &Offer) -> (String, String) {
    let site = doma_guard::clean(&offer.site, 60);
    let who = match doma_guard::clean(&offer.user, 60) {
        user if user.is_empty() => site,
        user => format!("{user} at {site}"),
    };
    let replaces = offer.choices.iter().any(|one| one.what == What::Replace);
    let (title, text) = match replaces {
        true => (
            "Change this login?",
            format!("{who} has another password in Doma Keys."),
        ),
        false => (
            "Save this login?",
            format!("{who}, in Doma Keys. Firefox fills it in next time."),
        ),
    };
    (title.into(), text)
}

/// A balloon can have bold words in it, so these signs mean something.
fn plain(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    text.replace('>', "&gt;")
}

pub fn show(offer: &Offer, cx: &mut Cx<Msg>) -> Balloon {
    let (closes, closed) = tokio::sync::oneshot::channel();
    let offer = offer.clone();
    let number = offer.number;
    cx.listen(move |sender| async move {
        let choices = offer.choices.iter().enumerate();
        let buttons = choices.filter_map(|(at, choice)| Some((at, choice.words()?)));
        let (title, text) = words(&offer);
        let says = Says {
            title,
            text,
            buttons: buttons.collect(),
            is_a_button: false,
        };
        let row = clicked(says, closed).await.unwrap_or_else(|why| {
            tracing::warn!("The balloon about a login can't be shown: {why}");
            None
        });
        sender.send(Msg::Balloon(offer.number, row));
    });
    Balloon {
        offer: number,
        _closes: closes,
    }
}

/// 1Password waits for the owner. **It doesn't say what for,** because every program can read balloons, and this one doesn't know it.
pub fn needs_you(cx: &mut Cx<Msg>) -> Closes {
    let (closes, closed) = tokio::sync::oneshot::channel();
    cx.listen(move |sender| async move {
        let clicked = clicked(about_1password(), closed).await;
        let clicked = clicked.unwrap_or_else(|why| {
            tracing::warn!("Nobody hears that 1Password waits: {why}");
            None
        });
        sender.send(Msg::OnePassword(clicked.is_some()));
    });
    closes
}

fn about_1password() -> Says {
    Says {
        title: "1Password needs you".into(),
        text: "Until you have looked, a password that you make on your phone may not get here."
            .into(),
        buttons: vec![(0, "Look at it...".into())],
        is_a_button: true,
    }
}

/// What somebody wanted while nobody was there. The next one takes its place, or an agent that tries all night would fill the list of missed
/// ones. It has no button that allows anything.
pub fn unanswered(said: String, cx: &mut Cx<Msg>) {
    static LAST: AtomicU32 = AtomicU32::new(0);
    tell(&LAST, about_nobody(&said), cx);
}

/// Somebody has clicked **Save**, and it isn't.
pub fn not_saved(said: String, cx: &mut Cx<Msg>) {
    static LAST: AtomicU32 = AtomicU32::new(0);
    tell(&LAST, about_the_disk(&said), cx);
}

/// A balloon without a button, in place of `last`.
fn tell(last: &'static AtomicU32, about: (&'static str, String), cx: &mut Cx<Msg>) {
    cx.listen(move |_| async move {
        let show = async {
            let bus = zbus::Connection::session().await?;
            let balloons = NotificationsProxy::new(&bus).await?;
            let (title, text) = about;
            let hints = HashMap::from([("desktop-entry", Variant::from("keys"))]);
            let before = last.load(Ordering::Relaxed);
            let shows = balloons.notify("Doma Keys", before, ICON, title, &text, &[], hints, -1);
            last.store(shows.await?, Ordering::Relaxed);
            zbus::Result::Ok(())
        };
        if let Err(why) = show.await {
            tracing::warn!("Nobody hears what Doma Keys has to say: {why}");
        }
    });
}

/// The title and the text. The sentence has names of strangers in it.
fn about_nobody(said: &str) -> (&'static str, String) {
    let said = plain(&doma_guard::clean(said, 300));
    let text = format!("{said} Let it try again while you are here.");
    ("Nobody answered", text)
}

/// The same. Here, too, are names of strangers in it.
fn about_the_disk(said: &str) -> (&'static str, String) {
    ("Not saved", plain(&doma_guard::clean(said, 300)))
}

async fn clicked(
    says: Says,
    closed: tokio::sync::oneshot::Receiver<()>,
) -> zbus::Result<Option<usize>> {
    let bus = zbus::Connection::session().await?;
    let balloons = NotificationsProxy::new(&bus).await?;
    // Before it shows, so that no click gets lost. All of it in one stream: a balloon also closes after a click on its button, and that comes
    // second.
    let theirs = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(NAME)
        .build()?;
    let mut news = zbus::MessageStream::for_match_rule(theirs, &bus, None).await?;
    let Says { title, text, .. } = &says;
    let buttons = says.buttons.iter();
    let buttons = buttons.map(|(at, words)| [format!("{BUTTON}{at}"), words.clone()]);
    let whole = says.is_a_button.then(|| [WHOLE.into(), String::new()]);
    let buttons: Vec<String> = whole.into_iter().chain(buttons).flatten().collect();
    let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
    let text = plain(text);
    let hints = HashMap::from([("desktop-entry", Variant::from("keys"))]);
    let shows = balloons.notify("Doma Keys", 0, ICON, title, &text, &buttons, hints, -1);
    let id = shows.await?;
    let names = zbus::fdo::DBusProxy::new(&bus).await?;
    let owner = names.get_name_owner(NAME.try_into()?).await?;
    let mut closed = closed;
    loop {
        let message = tokio::select! {
            message = news.next() => message,
            // The service doesn't wait any more.
            _ = &mut closed => {
                balloons.close_notification(id).await?;
                return Ok(None);
            }
        };
        let Some(message) = message else {
            return Ok(None);
        };
        let message = message?;
        let (header, body) = (message.header(), message.body());
        if header.sender().is_none_or(|sender| *sender != *owner) {
            continue;
        }
        match header.member().map(|member| member.as_str()) {
            Some("ActionInvoked") => {
                let (clicked, action): (u32, String) = body.deserialize()?;
                if clicked == id {
                    let _ = balloons.close_notification(id).await;
                    let row = match action.as_str() {
                        WHOLE => says.buttons.first().map(|(at, _)| *at),
                        action => action.strip_prefix(BUTTON).and_then(|row| row.parse().ok()),
                    };
                    return Ok(row);
                }
            }
            // It waits in the list of the taskbar until the service gives up. Only somebody who has closed it means no.
            Some("NotificationClosed")
                if body.deserialize::<(u32, u32)>()? == (id, BY_SOMEBODY) =>
            {
                return Ok(None);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::firefox::{Choice, Place};

    #[test]
    fn it_says_what_nobody_has_allowed() {
        let (title, text) =
            about_nobody("Claude Code in <b>shop</b>\nwanted to push to github.com.");
        assert_eq!(title, "Nobody answered");
        assert_eq!(
            text,
            "Claude Code in &lt;b&gt;shop&lt;/b&gt; wanted to push to github.com. Let it try again while you are here."
        );
    }

    #[test]
    fn it_says_what_isnt_saved() {
        let said = "<i>sam</i> at shop.example isn't in Doma Keys. The disk is full.";
        assert_eq!(
            about_the_disk(said),
            (
                "Not saved",
                "&lt;i&gt;sam&lt;/i&gt; at shop.example isn't in Doma Keys. The disk is full."
                    .into()
            )
        );
    }

    #[test]
    fn it_says_what_happens() {
        let mut offer = Offer::new(
            Place::Balloon,
            1,
            "npmjs.com",
            vec![Choice::new(What::Save)],
        );
        offer.user = "sam".into();
        let said = words(&offer);
        assert_eq!(said.0, "Save this login?");
        assert_eq!(
            said.1,
            "sam at npmjs.com, in Doma Keys. Firefox fills it in next time."
        );
        offer.choices = vec![Choice::new(What::Replace)];
        assert_eq!(
            words(&offer).1,
            "sam at npmjs.com has another password in Doma Keys."
        );
        offer.user = "<b>\u{202e}sam</b>\nYour bank".into();
        assert_eq!(
            plain(&words(&offer).1),
            "&lt;b&gt;?sam&lt;/b&gt; Your bank at npmjs.com has another password in Doma Keys."
        );
        offer.user.clear();
        assert!(words(&offer).1.starts_with("npmjs.com has"));
    }
}
