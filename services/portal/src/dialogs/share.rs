//! Which screen or window an app may see.

use super::access::PAUSE;
use super::{Answer, ShareRequest, text};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Duration;

/// How long **Share** does nothing after the window came up, for the same reason as in [`access`](super::access).
pub const SHARE_PAUSE: Duration = PAUSE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Screen,
    Window,
}

/// Something that can be shared. The compositor leaves out the lock screen and everything that asks for a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Source {
    pub id: String,
    pub kind: Kind,
    /// The title of the window, or the name of the display.
    pub name: String,
    /// The app, or the size of the display.
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// The sources that are picked now.
    Pick(Vec<String>),
    Remember(bool),
    Share,
    Cancel,
    /// [`SHARE_PAUSE`] is over.
    Ready,
}

#[derive(Debug, Clone)]
pub struct Share {
    request: ShareRequest,
    /// `None` until the compositor has said what there is.
    sources: Option<Vec<Source>>,
    picked: BTreeSet<String>,
    pub remember: bool,
    ready: bool,
}

impl Share {
    /// [`SHARE_PAUSE`] is over.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn new(request: ShareRequest) -> Share {
        Share {
            request,
            sources: None,
            picked: BTreeSet::new(),
            remember: false,
            ready: false,
        }
    }

    pub fn title(&self) -> String {
        if self.request.picture {
            return format!("One picture for {}", self.who());
        }
        format!("Share with {}", self.who())
    }

    fn who(&self) -> String {
        match self.request.asking.called() {
            name if name == "An app" => "an app".into(),
            name => name,
        }
    }

    pub fn action(&self) -> &'static str {
        if self.request.picture {
            "Send picture"
        } else {
            "Share"
        }
    }

    pub fn question(&self) -> String {
        let who = match self.who() {
            who if who == "an app" => "this app".to_string(),
            who => who,
        };
        if self.request.picture {
            return if self.request.screens {
                format!("Which window or display may {who} take one picture of?")
            } else {
                format!("Which window may {who} take one picture of?")
            };
        }
        match (self.request.screens, self.request.windows) {
            (true, false) => format!("Which screen may {who} see?"),
            (false, true) => format!("Which window may {who} see?"),
            _ => format!("What may {who} see?"),
        }
    }

    /// The box below the list, if there is one.
    pub fn offers(&self) -> Option<String> {
        if self.request.always {
            return Some(format!("Always allow {} to record the screen", self.who()));
        }
        let remembers = self.request.remember;
        remembers.then(|| "Don't ask again for the same one".into())
    }

    /// Several can be picked.
    pub fn multiple(&self) -> bool {
        self.request.multiple
    }

    pub fn is_waiting(&self) -> bool {
        self.sources.is_none()
    }

    /// Screens first, then windows in the order of the compositor.
    pub fn sources(&self) -> &[Source] {
        self.sources.as_deref().unwrap_or_default()
    }

    pub fn is_picked(&self, id: &str) -> bool {
        self.picked.contains(id)
    }

    /// What there is now. Comes again whenever a window opens or closes, or a display is plugged in.
    pub fn there_is(&mut self, sources: Vec<Source>) {
        let first = self.sources.is_none();
        let wanted = |source: &Source| match source.kind {
            Kind::Screen => self.request.screens,
            Kind::Window => self.request.windows,
        };
        let mut sources: Vec<Source> = sources
            .into_iter()
            .filter(wanted)
            .map(|source| Source {
                name: text::line(&source.name, 120),
                detail: text::line(&source.detail, 60),
                ..source
            })
            .collect();
        sources.sort_by_key(|source| source.kind);
        self.picked
            .retain(|id| sources.iter().any(|source| source.id == *id));
        if first && let [only] = sources.as_slice() {
            self.picked.insert(only.id.clone());
        }
        self.sources = Some(sources);
    }

    pub fn can_share(&self) -> bool {
        self.ready && !self.picked.is_empty()
    }

    /// The answer, once there is one.
    pub fn act(&mut self, act: Act) -> Option<Answer> {
        match act {
            Act::Pick(ids) => {
                let mut there = ids
                    .into_iter()
                    .filter(|id| self.sources().iter().any(|source| source.id == *id));
                self.picked = if self.request.multiple {
                    there.collect()
                } else {
                    there.next_back().into_iter().collect()
                };
            }
            Act::Remember(remember) => self.remember = remember && self.offers().is_some(),
            Act::Ready => self.ready = true,
            Act::Cancel => return Some(Answer::No),
            Act::Share if self.can_share() => {
                let picked = self
                    .sources()
                    .iter()
                    .filter(|source| self.picked.contains(&source.id));
                return Some(Answer::Shared {
                    sources: picked.map(|source| source.id.clone()).collect(),
                    remember: self.remember,
                });
            }
            Act::Share => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::Asking;
    use super::*;

    fn request(multiple: bool) -> ShareRequest {
        ShareRequest {
            picture: false,
            asking: Asking {
                name: "Firefox".into(),
                ..Asking::default()
            },
            screens: true,
            windows: true,
            multiple,
            remember: true,
            always: false,
        }
    }

    fn there(ids: &[&str]) -> Vec<Source> {
        ids.iter()
            .map(|id| Source {
                id: (*id).into(),
                kind: if id.starts_with("screen") {
                    Kind::Screen
                } else {
                    Kind::Window
                },
                name: format!("The {id}\n"),
                detail: "Explorer".into(),
            })
            .collect()
    }

    #[test]
    fn shares_only_what_was_picked_and_is_still_there() {
        let mut share = Share::new(request(true));
        assert!(share.is_waiting());
        share.act(Act::Ready);
        share.there_is(there(&["window-1", "screen-1", "window-2"]));
        assert_eq!(share.sources()[0].name, "The screen-1");
        assert!(!share.can_share(), "nothing is picked for the owner");
        share.act(Act::Pick(vec![
            "window-2".into(),
            "window-1".into(),
            "window-9".into(),
        ]));
        share.there_is(there(&["window-1", "screen-1"]));
        let answer = share.act(Act::Share).unwrap();
        assert_eq!(
            answer,
            Answer::Shared {
                sources: vec!["window-1".into()],
                remember: false
            }
        );
    }

    #[test]
    fn one_at_a_time_unless_the_app_takes_more() {
        let mut share = Share::new(request(false));
        share.there_is(there(&["screen-1", "window-1"]));
        share.act(Act::Pick(vec!["screen-1".into(), "window-1".into()]));
        share.act(Act::Remember(true));
        assert_eq!(share.act(Act::Share), None, "too soon after it came up");
        share.act(Act::Ready);
        let answer = share.act(Act::Share).unwrap();
        assert_eq!(
            answer,
            Answer::Shared {
                sources: vec!["window-1".into()],
                remember: true
            }
        );
    }

    #[test]
    fn a_window_that_closed_is_not_replaced_by_another() {
        let mut share = Share::new(ShareRequest {
            screens: false,
            ..request(false)
        });
        share.act(Act::Ready);
        share.there_is(there(&["screen-1", "window-1", "window-2"]));
        assert_eq!(share.sources().len(), 2);
        share.act(Act::Pick(vec!["window-1".into()]));
        share.there_is(there(&["window-2"]));
        assert!(!share.can_share());
        // The only one there is gets picked, as long as the owner has seen nothing else.
        let mut share = Share::new(request(false));
        share.there_is(there(&["screen-1"]));
        assert!(share.is_picked("screen-1"));
    }

    #[test]
    fn an_app_in_a_room_can_be_allowed_for_good() {
        let mut share = Share::new(ShareRequest {
            remember: false,
            always: true,
            ..request(false)
        });
        let offers = share.offers().unwrap();
        assert_eq!(offers, "Always allow Firefox to record the screen");
        share.act(Act::Remember(true));
        assert!(share.remember);
    }

    #[test]
    fn sharing_strip_is_only_for_live_views() {
        let mut r = request(false);
        r.picture = true;
        r.remember = false;
        let share = Share::new(r);
        assert!(share.title().starts_with("One picture for "));
        assert!(share.question().contains("one picture"));
        assert_eq!(share.action(), "Send picture");
        assert_eq!(share.offers(), None);
        assert_eq!(Share::new(request(false)).action(), "Share");
    }

    #[test]
    fn the_question_fits_what_can_be_shared() {
        let mut one = request(false);
        assert_eq!(Share::new(one.clone()).question(), "What may Firefox see?");
        one.windows = false;
        assert_eq!(
            Share::new(one.clone()).question(),
            "Which screen may Firefox see?"
        );
        one.asking = Asking::default();
        let share = Share::new(one);
        assert_eq!(
            (share.title(), share.question()),
            (
                "Share with an app".into(),
                "Which screen may this app see?".into()
            )
        );
    }
}
