//! Makes the display a little darker while the computer runs from its battery, and as bright as before once it is plugged in.
//!
//! **Whoever sets the brightness by hand meanwhile has the last word.** Then nothing is put back. Nothing of this looks again and
//! again: the kernel says when a brightness is different.

use doma_platform::backlight::{Backlight, BacklightState, DARKEST};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::AbortHandle;

/// The displays that are darker because of this, by their names. `None` while the computer is plugged in. One that somebody has set
/// by hand isn't among them any more.
pub type Darkened = Option<BTreeMap<String, Screen>>;

/// In percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub before: u8,
    pub now: u8,
}

/// Runs beside the session, and ends with this value.
#[derive(Debug)]
pub struct Darker {
    wanted: watch::Sender<bool>,
    darkened: watch::Receiver<Darkened>,
    task: AbortHandle,
}

impl Drop for Darker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Darker {
    /// `before`: what another session manager has done.
    pub fn start(light: Arc<dyn Backlight>, before: Darkened) -> Darker {
        let (wanted, wants) = watch::channel(before.is_some());
        let (tell, darkened) = watch::channel(before);
        let task = tokio::spawn(follow(light, wants, tell)).abort_handle();
        Darker {
            wanted,
            darkened,
            task,
        }
    }

    pub fn set(&self, darker: bool) {
        self.wanted
            .send_if_modified(|wanted| std::mem::replace(wanted, darker) != darker);
    }

    pub fn darkened(&self) -> Darkened {
        self.darkened.borrow().clone()
    }

    /// Puts everything back, because the session ends. Whoever comes next doesn't know how bright it was, and the computer would
    /// remember the darker one.
    pub async fn end(mut self) {
        self.set(false);
        let back = self.darkened.wait_for(Option::is_none);
        let _ = tokio::time::timeout(Duration::from_secs(2), back).await;
    }
}

/// A little darker: anybody can still read everything. What is that dark already stays as it is.
fn darker(percent: u8) -> u8 {
    let less = u16::from(percent) * 7 / 10;
    (less as u8).max(2 * DARKEST).min(percent)
}

fn of(state: &BacklightState, id: &str) -> Option<u8> {
    let mut screens = state.screens.iter();
    Some(screens.find(|screen| screen.id == id)?.percent)
}

async fn follow(
    light: Arc<dyn Backlight>,
    mut wants: watch::Receiver<bool>,
    tell: watch::Sender<Darkened>,
) {
    let mut state = light.state();
    loop {
        let wanted = *wants.borrow_and_update();
        let now = state.borrow_and_update().clone();
        let mut darkened = tell.borrow().clone();
        match &mut darkened {
            None if wanted => {
                let mut all = BTreeMap::new();
                for screen in now.screens {
                    let (id, before) = (screen.id, screen.percent);
                    let less = darker(before);
                    if less == before {
                        continue;
                    }
                    match light.set(&id, less).await {
                        Ok(()) => {
                            // Some displays only have a few steps.
                            let now = of(&state.borrow(), &id).unwrap_or(less);
                            all.insert(id, Screen { before, now });
                        }
                        Err(e) => tracing::warn!("the display doesn't get darker: {e}"),
                    }
                }
                darkened = Some(all);
            }
            Some(all) if !wanted => {
                for (id, Screen { before, now: ours }) in all {
                    if of(&now, id) == Some(*ours)
                        && let Err(e) = light.set(id, *before).await
                    {
                        tracing::warn!("the display stays darker: {e}");
                    }
                }
                darkened = None;
            }
            Some(all) => all.retain(|id, screen| of(&now, id) == Some(screen.now)),
            None => {}
        }
        tell.send_replace(darkened);
        if wants.has_changed().unwrap_or(false) || state.has_changed().unwrap_or(false) {
            continue;
        }
        tokio::select! {
            more = wants.changed() => if more.is_err() { return },
            more = state.changed() => if more.is_err() { return },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::backlight::FakeBacklight;

    const ID: &str = "fake_backlight";

    async fn until(light: &FakeBacklight, percent: u8) {
        let mut state = light.state();
        let there = state.wait_for(|state| of(state, ID) == Some(percent));
        let there = tokio::time::timeout(Duration::from_secs(10), there).await;
        there
            .unwrap_or_else(|_| panic!("it isn't {percent}%"))
            .unwrap();
    }

    async fn settled(darker: &mut Darker, what: impl FnMut(&Darkened) -> bool) {
        let there = darker.darkened.wait_for(what);
        let there = tokio::time::timeout(Duration::from_secs(10), there).await;
        there.expect("nothing happens").unwrap();
    }

    #[test]
    fn a_little_darker_is_never_dark() {
        for (now, less) in [(100, 70), (60, 42), (14, 10), (10, 10), (5, 5), (1, 1)] {
            assert_eq!(darker(now), less);
        }
    }

    #[tokio::test]
    async fn it_comes_back_as_it_was() {
        let light = Arc::new(FakeBacklight::new());
        let mut darker = Darker::start(light.clone(), None);
        darker.set(true);
        until(&light, 42).await;
        darker.set(false);
        until(&light, 60).await;
        settled(&mut darker, Option::is_none).await;
        // At the end of a session, too.
        darker.set(true);
        until(&light, 42).await;
        darker.end().await;
        until(&light, 60).await;
        assert_eq!(light.script().calls().len(), 4);
    }

    #[tokio::test]
    async fn whoever_sets_it_by_hand_has_the_last_word() {
        let light = Arc::new(FakeBacklight::new());
        let mut darker = Darker::start(light.clone(), None);
        darker.set(true);
        settled(&mut darker, |all| {
            all.as_ref().is_some_and(|all| all.len() == 1)
        })
        .await;
        light.keys(50);
        settled(&mut darker, |all| {
            all.as_ref().is_some_and(|all| all.is_empty())
        })
        .await;
        // Also if it is the same as before after that.
        light.keys(42);
        darker.set(false);
        settled(&mut darker, Option::is_none).await;
        assert_eq!(of(&light.state().borrow(), ID), Some(42));
        // The next time, it begins with what is there.
        darker.set(true);
        until(&light, 29).await;
    }

    #[tokio::test]
    async fn another_session_manager_puts_back_what_this_one_did() {
        let light = Arc::new(FakeBacklight::new());
        let mut first = Darker::start(light.clone(), None);
        first.set(true);
        settled(&mut first, |all| {
            all.as_ref().is_some_and(|all| all.len() == 1)
        })
        .await;
        let known = first.darkened();
        drop(first);
        let second = Darker::start(light.clone(), known);
        second.set(true);
        second.set(false);
        until(&light, 60).await;
        assert_eq!(light.script().calls().len(), 2);
    }
}
