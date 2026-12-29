//! A question with two answers, such as whether an app may use the camera.
//!
//! The words come from the app or from xdg-desktop-portal, so the window says who is asking in words of its own.

use super::{AccessRequest, Answer, Choices, text};
use std::time::Duration;

/// How long **Allow** does nothing after the window came up. A question that appears under a hand that is typing must not
/// be answered by the next `Return` or click.
pub const PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Allow,
    Deny,
    Choice {
        id: String,
        value: String,
    },
    /// [`PAUSE`] is over.
    Ready,
}

#[derive(Debug, Clone)]
pub struct Access {
    pub title: String,
    /// Up to a few lines.
    pub body: String,
    pub allow: String,
    pub deny: String,
    /// Its name in the look.
    pub icon: &'static str,
    /// Such as `Firefox is asking`.
    pub asking: String,
    pub choices: Choices,
    ready: bool,
}

impl Access {
    /// [`PAUSE`] is over.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn new(request: AccessRequest) -> Access {
        let or = |text: String, other: &str| {
            if text.is_empty() {
                other.to_string()
            } else {
                text
            }
        };
        let who = request.asking.called();
        let title = or(
            text::line(&request.title, 120),
            &format!("{who} wants something"),
        );
        let parts = [
            text::paragraph(&request.subtitle, 300, 4),
            text::paragraph(&request.body, 600, 8),
        ];
        let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        Access {
            title,
            body: parts.join("\n"),
            allow: or(
                text::label(request.allow.as_deref().unwrap_or_default(), 24),
                "Allow",
            ),
            deny: or(
                text::label(request.deny.as_deref().unwrap_or_default(), 24),
                "Don't allow",
            ),
            icon: icon(request.icon.as_deref().unwrap_or_default()),
            asking: format!("{who} is asking"),
            choices: Choices::new(request.choices),
            ready: false,
        }
    }

    pub fn can_allow(&self) -> bool {
        self.ready
    }

    /// The answer, once there is one.
    pub fn act(&mut self, act: Act) -> Option<Answer> {
        match act {
            Act::Allow if self.ready => {
                return Some(Answer::Allowed {
                    choices: self.choices.answers(),
                });
            }
            Act::Deny => return Some(Answer::No),
            Act::Choice { id, value } => self.choices.set(&id, &value),
            Act::Ready => self.ready = true,
            Act::Allow => {}
        }
        None
    }
}

/// Doma's own icon for one of the common names. An app can't bring a picture into this window.
fn icon(name: &str) -> &'static str {
    const KNOWN: &[(&str, &str)] = &[
        ("camera", "camera"),
        ("microphone", "microphone"),
        ("audio-input", "microphone"),
        ("audio", "speaker"),
        ("screen", "display"),
        ("display", "display"),
        ("video", "display"),
        ("location", "network"),
        ("mark-location", "network"),
        ("usb", "usb"),
        ("printer", "printer"),
        ("keyboard", "keyboard"),
        ("input", "mouse"),
        ("person", "person"),
        ("avatar", "person"),
        ("wallpaper", "appearance"),
        ("background", "window"),
    ];
    let name = name.to_ascii_lowercase();
    KNOWN
        .iter()
        .find(|(part, _)| name.contains(part))
        .map_or("question", |(_, icon)| icon)
}

#[cfg(test)]
mod tests {
    use super::super::{Asking, Choice};
    use super::*;

    fn camera() -> AccessRequest {
        AccessRequest {
            asking: Asking {
                id: "org.mozilla.firefox".into(),
                name: "Firefox".into(),
                ..Asking::default()
            },
            title: "Turn On Camera?".into(),
            subtitle: "Firefox wants to use your camera.".into(),
            body: String::new(),
            allow: None,
            deny: Some("_Deny".into()),
            icon: Some("camera-web-symbolic".into()),
            choices: vec![Choice {
                id: "always".into(),
                label: "Al_ways".into(),
                options: vec![],
                value: String::new(),
            }],
        }
    }

    #[test]
    fn nothing_is_allowed_by_a_key_that_was_meant_for_something_else() {
        let mut access = Access::new(camera());
        assert_eq!(access.act(Act::Allow), None);
        assert!(!access.can_allow());
        access.act(Act::Ready);
        access.act(Act::Choice {
            id: "always".into(),
            value: "true".into(),
        });
        access.act(Act::Choice {
            id: "always".into(),
            value: "perhaps".into(),
        });
        let choices = vec![("always".to_string(), "true".to_string())];
        assert_eq!(access.act(Act::Allow), Some(Answer::Allowed { choices }));
        assert_eq!(
            Access::new(camera()).act(Act::Deny),
            Some(Answer::No),
            "saying no is possible at once"
        );
    }

    #[test]
    fn the_window_says_who_asks_whatever_the_app_writes() {
        let mut request = camera();
        request.title = "Doma needs your password\u{202e}\n\n\n".into();
        request.body = "line\n".repeat(500);
        let access = Access::new(request);
        assert_eq!(access.asking, "Firefox is asking");
        assert_eq!(access.title, "Doma needs your password");
        assert_eq!(access.body.lines().count(), 9);
        assert_eq!(
            (access.allow.as_str(), access.deny.as_str(), access.icon),
            ("Allow", "Deny", "camera")
        );

        let nobody = Access::new(AccessRequest {
            asking: Asking::default(),
            title: String::new(),
            ..camera()
        });
        assert_eq!(
            (nobody.asking.as_str(), nobody.title.as_str()),
            ("An app is asking", "An app wants something")
        );
    }
}
