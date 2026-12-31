//! The field for the password, the 24 words and **Start anew** when no password opens Doma Keys any more, and the old password for what
//! apps had saved before there was a Doma Keys.
//!
//! The service counts wrong ones and answers later and later. **Start anew** has no warning here, because the guard asks about it in its own
//! window.

use crate::part::{Msg, Part, Stays, ask};
use crate::view::MAIN;
use doma_keys::{Event as News, Refusal, Reply, Request, Secret, State};
use doma_toolkit::*;

const KEY: &str = "unlock";
const OLD: &str = "old-password";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Password,
    Words,
    /// Of apps, from before Doma Keys.
    Old,
}

pub struct Unlock {
    step: Step,
    state: State,
    typed: Secret,
    problem: Option<String>,
    /// The service is trying it, or the guard is asking.
    waits: Option<&'static str>,
}

pub fn open() -> Option<Box<dyn Part>> {
    with(State::Locked)
}

pub fn with(state: State) -> Option<Box<dyn Part>> {
    Some(Box::new(Unlock {
        // Nobody has a password that would open it.
        step: if state == State::Damaged {
            Step::Words
        } else {
            Step::Password
        },
        state,
        typed: Secret::default(),
        problem: None,
        waits: None,
    }))
}

/// For the passwords of apps from before Doma Keys.
pub fn old() -> Option<Box<dyn Part>> {
    Some(Box::new(Unlock {
        step: Step::Old,
        state: State::Open,
        typed: Secret::default(),
        problem: None,
        waits: None,
    }))
}

impl Unlock {
    fn is_stuck(&self) -> bool {
        matches!(self.state, State::OtherPassword | State::Damaged)
    }

    fn turn(&mut self, step: Step, cx: &mut Cx<Msg>) {
        self.step = step;
        self.typed = Secret::default();
        self.problem = None;
        cx.focus(self.key(), "unlock.field");
    }

    fn send(&mut self, cx: &mut Cx<Msg>) {
        if self.typed.is_empty() || self.waits.is_some() {
            return;
        }
        // It isn't needed here any more, whatever comes of it.
        let typed = std::mem::take(&mut self.typed);
        self.problem = None;
        self.waits = Some("Trying it...");
        let request = match self.step {
            Step::Password => Request::Unlock { password: typed },
            Step::Words => Request::Words { words: typed },
            Step::Old => Request::OldPassword { password: typed },
        };
        ask(cx, self.key(), 0, request);
    }

    fn wrong(&self) -> &'static str {
        match (self.step, self.state) {
            (Step::Old, _) => "That isn't the password that you had then.",
            (_, State::OtherPassword) => "That isn't the password from before.",
            (_, State::Damaged) => "No password opens it any more. Use the 24 words.",
            (_, State::New) => "There is nothing to open yet. It begins with your next sign-in.",
            _ => "That isn't your password.",
        }
    }
}

impl Part for Unlock {
    fn key(&self) -> &'static str {
        match self.step {
            Step::Old => OLD,
            _ => KEY,
        }
    }

    fn window(&self) -> WindowSpec {
        let title = match self.step {
            Step::Old => "Passwords of apps",
            _ => "Unlock Doma Keys",
        };
        WindowSpec::dialog(self.key(), title, MAIN, Look::built_in().size.keys.unlock)
    }

    fn view(&self, cx: &ViewCx) -> View {
        let (what, more) = match (self.step, self.state) {
            (Step::Password, State::OtherPassword) => (
                "Type the password from before",
                "It was changed while Doma Keys was locked. After this, your new one opens it.",
            ),
            (Step::Password, _) => ("Type your password", "It is the one that you sign in with."),
            (Step::Words, State::Damaged) => (
                "Type your 24 words",
                "The file that opens Doma Keys is damaged, and your entries are still there. The words are on the paper with your recovery key.",
            ),
            (Step::Words, _) => (
                "Type your 24 words",
                "They are on the paper with your recovery key. After this, your password opens Doma Keys again.",
            ),
            (Step::Old, _) => (
                "Type the password that you had then",
                "Some apps saved passwords before there was a Doma Keys, and another password of yours opens those. After this, the apps find them again.",
            ),
        };
        let is_waiting = self.waits.is_some();
        let field = match self.step {
            Step::Words => text_area("unlock.field", self.typed.reveal())
                .hint("All 24 words, one after the other")
                .name("The 24 words")
                .bar_when_needed()
                .share(0.0)
                .height(cx.look().size.keys.words),
            _ => password_field("unlock.field", self.typed.reveal()).name("Password"),
        };
        let note = match (&self.problem, self.waits) {
            (_, Some(waits)) => text(waits).soft(),
            (Some(problem), _) => text(problem.as_str()).ink(Paint::Warn),
            _ if self.step != Step::Words && cx.caps_lock() => text("Caps Lock is on.").soft(),
            _ => text(""),
        };
        let note = note
            .id("unlock.note")
            .height(18.0)
            .paddings(4.0, 0.0, 0.0, 0.0)
            .rigid();
        let other = match self.step {
            Step::Password if self.is_stuck() => {
                Some(link("unlock.words", "I don't know it. Use the 24 words"))
            }
            Step::Words if self.state == State::OtherPassword => {
                Some(link("unlock.password", "Use the password from before"))
            }
            _ => None,
        };
        // It deletes nothing, and still it is the last thing to do.
        let anew = (self.is_stuck() && self.step == Step::Words).then(|| {
            column([
                paragraph("You have neither? Then begin with an empty one. What is there is put aside and not deleted.")
                    .soft(),
                link("unlock.anew", "Start anew"),
            ])
            .gap(2.0)
            .align(Align::Start)
            .margins(8.0, 0.0, 0.0, 0.0)
        });
        let links = other
            .into_iter()
            .map(|link| row([link.disabled(is_waiting)]).margins(4.0, 0.0, 0.0, 0.0));
        let anew = anew.into_iter().map(|anew| anew.disabled(is_waiting));
        let ok = if self.step == Step::Old {
            "Open"
        } else {
            "Unlock"
        };
        dialog(
            "key",
            [
                text(what).strong().id("unlock.what"),
                paragraph(more).margins(4.0, 0.0, 8.0, 0.0),
                field.disabled(is_waiting).first_focus(),
                note,
            ]
            .into_iter()
            .chain(links)
            .chain(anew),
            [
                button("unlock.ok", ok)
                    .on_return()
                    .disabled(is_waiting || self.typed.is_empty()),
                button("unlock.cancel", "Cancel").on_escape(),
            ],
        )
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        match (event.id.as_str(), event.what) {
            ("unlock.cancel", What::Activate) | ("", What::Close | What::Cancel) => {
                return Stays::Closes;
            }
            ("unlock.field", What::Change(Value::Text(text))) => {
                self.typed = Secret::new(text);
                self.problem = None;
            }
            ("unlock.ok", What::Activate) => self.send(cx),
            ("unlock.words", What::Activate) => self.turn(Step::Words, cx),
            ("unlock.password", What::Activate) => self.turn(Step::Password, cx),
            ("unlock.anew", What::Activate) if self.waits.is_none() => {
                self.problem = None;
                self.waits = Some("Doma asks you in a window of its own.");
                ask(cx, self.key(), 1, Request::StartAnew);
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(News::Status(status)) => {
                self.state = status.state;
                if self.step != Step::Old && status.is_open() {
                    return Stays::Closes;
                }
            }
            Msg::Answer { answer, .. } => {
                self.waits = None;
                self.problem = match answer {
                    Ok(Reply::Status(status)) if status.is_open() => return Stays::Closes,
                    Ok(Reply::Status(status)) => {
                        self.state = status.state;
                        Some(self.wrong().into())
                    }
                    Ok(_) => return Stays::Closes,
                    Err(Refusal::No | Refusal::Nobody) => None,
                    Err(Refusal::WrongWords) => {
                        Some("These aren't your 24 words. Look at each of them again.".into())
                    }
                    Err(Refusal::Locked) => Some(self.wrong().into()),
                    Err(why) => Some(why.to_string()),
                };
            }
            _ => {}
        }
        Stays::Open
    }

    fn locked(&mut self) -> Stays {
        self.typed = Secret::default();
        match self.step {
            Step::Old => Stays::Closes,
            _ => Stays::Open,
        }
    }
}
