//! *Something wanted to start by itself*: the one balloon whose button does something as root (`services/starts`).
//!
//! That service takes a click in this program for one of the owner. So the words beside **Allow** come from the service itself and from
//! nobody else: whoever sends the hint only says that there is something new. Only a click in the balloon counts, or one in the
//! taskbar's list, and never a message that says so.

use crate::model::Asked;
use doma_bus::types::StartsNews;
use doma_bus::{Error, STARTS, StartsProxy};
use doma_guard::proof::Bus;
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::tray::Picture;
use std::time::Duration;
use zbus::Connection;

/// The hint of `doma-starts tell`.
pub const HINT: &str = "x-doma-starts";
/// The key of the button. In a notification of any other program, it is a button like all others.
pub const ALLOW: &str = "doma-starts-allow";
/// The list in Control Panel.
const LIST: &str = "doma:settings/starts";
/// Whoever is about to click elsewhere when it comes hasn't read it.
pub const TOO_SOON: Duration = Duration::from_millis(700);
/// It stays longer than others, because nobody looks at the corner right after signing in. After that it is on the list.
const SHOWN: i32 = 30_000;

/// The balloon, and what it is about. `None` if there is nothing new.
pub async fn balloon() -> Result<Option<(Asked, Vec<String>)>, Error> {
    let proxy = StartsProxy::new(&Connection::system().await?).await?;
    let news: Option<StartsNews> = serde_json::from_str(&proxy.news().await?)
        .map_err(|error| Error::Failed(format!("{}: {error}", STARTS.bus)))?;
    Ok(news.map(|news| (asked(&news), news.ids)))
}

fn asked(news: &StartsNews) -> Asked {
    let mut actions = vec![(LIST.to_owned(), news.show.clone())];
    if !news.allow.is_empty() {
        actions.push((ALLOW.into(), "Allow".into()));
    }
    Asked {
        app: "Doma".into(),
        address: Some(LIST.into()),
        title: news.title.clone(),
        // Names of files are in it, and the text of a notification can have marks.
        text: news.text.replace('&', "&amp;").replace('<', "&lt;"),
        actions,
        picture: Some(Picture::Icon(Icon::look("shield-warning"))),
        timeout: SHOWN,
        allows: news.allow.clone(),
        ..Asked::default()
    }
}

/// A connection of which that service knows that it belongs to this program. systemd has started it, and everybody can have that start a
/// program under this name.
async fn own() -> Result<Connection, Error> {
    let bus = Connection::system().await?;
    doma_guard::prove(&bus, Bus::System).await;
    Ok(bus)
}

/// The owner has seen it.
pub async fn told(ids: Vec<String>) -> Result<(), Error> {
    let proxy = StartsProxy::new(&own().await?).await?;
    Ok(proxy.told(ids).await?)
}

/// After the click.
pub async fn allow(ids: Vec<String>) -> Result<(), Error> {
    let proxy = StartsProxy::new(&own().await?).await?;
    Ok(proxy.allow(ids).await?)
}

/// The owner has clicked, and it didn't work.
pub fn failure(error: &Error) -> Asked {
    let text = match error {
        Error::Bus(_) | Error::Unavailable(_) => {
            "The service that puts it back doesn't answer.".into()
        }
        error => error.to_string(),
    };
    Asked {
        app: "Doma".into(),
        address: Some(LIST.into()),
        picture: Some(Picture::Icon(Icon::look("shield-warning"))),
        title: "It couldn't come back".into(),
        text: text.replace('&', "&amp;").replace('<', "&lt;"),
        ..Asked::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_click_allows_what_the_balloon_names() {
        let mut news = StartsNews {
            title: "Something wanted to start by itself".into(),
            text: "a<b>.service in your home folder isn't declared. It was put away.".into(),
            show: "Show it".into(),
            ids: vec!["1".into(), "2".into()],
            allow: vec!["1".into(), "2".into()],
        };
        let one = asked(&news);
        let words: Vec<&str> = one.actions.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(words, ["Show it", "Allow"]);
        assert!(one.text.starts_with("a&lt;b>.service"));
        assert_eq!(one.allows, ["1", "2"]);
        news.allow.clear();
        assert_eq!(asked(&news).actions.len(), 1);
    }
}
