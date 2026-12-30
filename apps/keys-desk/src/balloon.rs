//! *Save this login?*: the balloon after a sign-in. Doma's notifications show it, as those of every app.
//!
//! **Every program of the owner can fake a click in it,** because it goes over the session bus. So the service only saves with it what was just
//! typed, see `doma_keys::firefox`.

use crate::Msg;
use doma_keys::firefox::{Offer, What};
use doma_toolkit::Cx;
use futures_util::StreamExt;
use std::collections::HashMap;
use zbus::Variant;

const ICON: &str = "key";
/// The names of the buttons on the bus begin with this, before their number.
const BUTTON: &str = "row-";

/// One that shows. It closes when this is dropped.
pub struct Balloon {
    pub offer: u64,
    _closes: tokio::sync::oneshot::Sender<()>,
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
    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action: String) -> zbus::Result<()>;
    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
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
        let row = clicked(&offer, closed).await.unwrap_or_else(|why| {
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

async fn clicked(
    offer: &Offer,
    closed: tokio::sync::oneshot::Receiver<()>,
) -> zbus::Result<Option<usize>> {
    let bus = zbus::Connection::session().await?;
    let balloons = NotificationsProxy::new(&bus).await?;
    // Before it shows, so that no click gets lost.
    let mut clicks = balloons.receive_action_invoked().await?;
    let mut ends = balloons.receive_notification_closed().await?;
    let shown = offer.choices.iter().enumerate();
    let buttons: Vec<String> = shown
        .filter_map(|(at, choice)| Some([format!("{BUTTON}{at}"), choice.words()?]))
        .flatten()
        .collect();
    let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
    let (title, text) = words(offer);
    let hints = HashMap::from([("desktop-entry", Variant::from("keys"))]);
    let shows = balloons.notify(
        "Doma Keys",
        0,
        ICON,
        &title,
        &plain(&text),
        &buttons,
        hints,
        -1,
    );
    let id = shows.await?;
    let mut closed = closed;
    loop {
        tokio::select! {
            click = clicks.next() => {
                let Some(click) = click else { return Ok(None) };
                let click = click.args()?;
                if click.id == id {
                    let _ = balloons.close_notification(id).await;
                    let row = click.action.strip_prefix(BUTTON);
                    return Ok(row.and_then(|row| row.parse().ok()));
                }
            }
            end = ends.next() => {
                let Some(end) = end else { return Ok(None) };
                // It waits in the list of the taskbar until the service gives up. Only somebody who has closed it means no.
                const BY_SOMEBODY: u32 = 2;
                let end = end.args()?;
                if end.id == id && end.reason == BY_SOMEBODY {
                    return Ok(None);
                }
            }
            // The service doesn't wait any more.
            _ = &mut closed => {
                balloons.close_notification(id).await?;
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::firefox::{Choice, Place};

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
            "&lt;b&gt;sam&lt;/b&gt; Your bank at npmjs.com has another password in Doma Keys."
        );
        offer.user.clear();
        assert!(words(&offer).1.starts_with("npmjs.com has"));
    }
}
