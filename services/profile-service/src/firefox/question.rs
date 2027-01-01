//! Asks the owner before something in the profile opens something in Firefox. One window for all of it, and never a yes that nobody has clicked:
//! [`caller::ask`](crate::caller::ask) shows it in any case.
//!
//! **What was shown is what counts.** While the window is there, every program can write into the file. Whatever is new then is the next question.
//! Nobody is asked twice about the same between two sign-ins.

use super::look::Why;
use super::state::{folder, look, run};
use super::store;
use crate::caller;
use crate::error::Result;
use crate::service::Service;
use doma_bus::SessionProxy;
use doma_bus::types::{Ask, Part, Said};
use doma_firefox::look::{Answer, Chosen, Memory, Question};
use doma_firefox::{BOOKMARKS, SETTINGS};
use doma_history::FIREFOX_KEY;
use doma_profile::{Activation, Difference};
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::sync::Arc;

/// In Doma's own folder: the Firefox profile that the owner doesn't want to take part. Whoever writes it can only keep Doma from asking.
const DECLINED: &str = "firefox-stays";

/// For as long as the service runs.
pub(super) async fn follow(service: Arc<Service>) {
    // The last Firefox profile that nobody has answered about since this service began.
    let mut unanswered = None;
    loop {
        service.firefox.is_asked().await;
        desktop_is_there(&service).await;
        loop {
            let went_on = if let Some((question, memory)) = service.firefox.question() {
                about_the_profile(&service, question, memory).await
            } else if let Some(opens) = service.firefox.opens()
                && unanswered.as_ref() != Some(&opens)
                && !is_declined(&service, &opens)
            {
                let (went_on, said) = about_another(&service, &opens).await;
                unanswered = Some(opens).filter(|_| said == Said::Nobody);
                went_on
            } else {
                break;
            };
            if !went_on {
                break;
            }
        }
    }
}

/// Waits until a window can show. This service starts before all others.
async fn desktop_is_there(service: &Service) {
    let Ok(bus) = service.session_bus() else {
        return;
    };
    let wait = async {
        let session = SessionProxy::new(bus).await?;
        let mut changes = session.receive_part_changed().await?;
        loop {
            let parts: Vec<Part> = serde_json::from_str(&session.parts().await?)
                .map_err(|error| zbus::Error::Failure(error.to_string()))?;
            let waits = |part: &Part| part.name == "compositor" && part.state != "running";
            if !parts.iter().any(waits) || changes.next().await.is_none() {
                return zbus::Result::Ok(());
            }
        }
    };
    if let Err(error) = wait.await {
        tracing::debug!("Nobody says when the desktop is there: {error}");
    }
}

/// Shows it. Without a window, nobody has answered.
async fn show(service: &Service, ask: &Ask) -> Said {
    let said = match service.session_bus() {
        Ok(bus) => caller::ask(bus, ask).await,
        Err(failure) => Err(failure),
    };
    said.unwrap_or_else(|failure| {
        tracing::warn!("Nobody can be asked about Firefox: {failure}");
        Said::Nobody
    })
}

fn line(text: String) -> Difference {
    Difference {
        key: FIREFOX_KEY.into(),
        text,
        activation: Activation::Immediate,
        sensitive: true,
        computers: Vec::new(),
    }
}

/// Returns whether somebody can look for the next question.
async fn about_the_profile(service: &Arc<Service>, question: Question, memory: Memory) -> bool {
    let of = question.extensions.clone();
    let names = service.apart(move |service| Ok(store::names(service, &of)));
    let names: BTreeMap<String, String> = names.await.into_iter().flatten().collect();
    // That can take a while, and the file can say something else by now.
    if service.firefox.question().map(|(now, _)| now) != Some(question.clone()) {
        return true;
    }
    let lines = question.lines(&memory, &|id| names.get(id).cloned());
    let Some(folder) = folder(service).filter(|_| !lines.is_empty()) else {
        return false;
    };
    let in_settings = !question.settings.is_empty() || question.turns_on != Default::default();
    let files = [
        (SETTINGS, in_settings),
        (BOOKMARKS, question.bookmarks.is_some()),
    ];
    let files = files.into_iter().filter(|(_, is_in)| *is_in);
    let files = files.map(|(file, _)| folder.join(file).display().to_string());
    let lines = lines.into_iter().map(line);
    let ask = Ask::about_files(files.collect(), "change Firefox", lines.collect());
    let answer = match show(service, &ask).await {
        Said::Yes => Answer::Yes,
        Said::No => Answer::No,
        Said::Nobody => Answer::Nobody,
    };
    let answered = service.apart(move |service| {
        let writer = service.write()?;
        Ok(run(&writer, Why::Asked, |firefox, about| {
            firefox.answer(about, &question, answer)
        }))
    });
    answered.await.unwrap_or(false)
}

fn is_declined(service: &Service, opens: &Chosen) -> bool {
    let places = &service.places;
    let declined = places.read_own(&places.state.join(DECLINED));
    declined.is_ok_and(|name| name == opens.folder.as_bytes())
}

/// Firefox opens another one of its own profiles by now. Every program can write into the list of them, so only the owner can say whether that is so.
async fn about_another(service: &Arc<Service>, opens: &Chosen) -> (bool, Said) {
    let firefox = service.firefox.firefox.clone();
    let Some((firefox, list)) =
        firefox.and_then(|firefox| Some((firefox.clone(), firefox.list()?)))
    else {
        return (false, Said::Nobody);
    };
    let ask = Ask {
        who: "Firefox".into(),
        more: "If you haven't chosen another profile in Firefox, don't allow it. Doma then stays with the one from before.".into(),
        ..Ask::about_files(
            vec![list.display().to_string()],
            "share another one of its profiles with Doma",
            vec![
                line(format!("Firefox opens its profile {} now", opens.folder)),
                line("Settings, extensions and bookmarks of both are put together".into()),
            ],
        )
    };
    let said = show(service, &ask).await;
    let opens = opens.clone();
    let done = service.apart(move |service| {
        match said {
            Said::Yes => firefox.takes_over(opens)?,
            Said::No => {
                let places = &service.places;
                places.write_own(&places.state.join(DECLINED), opens.folder.as_bytes())?;
            }
            Said::Nobody => return Ok(()),
        }
        look(&service.write()?);
        Result::Ok(())
    });
    if let Err(failure) = &done.await {
        tracing::warn!("{failure}");
        return (false, Said::Nobody);
    }
    (true, said)
}
