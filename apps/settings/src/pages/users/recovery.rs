//! The recovery key: 24 words that open the passwords and encrypted files of a setup when this computer can't, as after a
//! new installation.

use crate::desk::Desk;
use crate::page::{Cx, Latest};
use crate::service::Fault;
use doma_bus::types::{Access, Secrets};
use doma_secrets::RecoveryKey;
use std::sync::Arc;
use zeroize::Zeroizing;

/// The window of the steps.
pub const RECOVERY: &str = "users.recovery";

/// The recovery key, step by step. The words are only ever in memory, and are wiped with it.
pub enum Step {
    /// What it is for. `replaces` if there is one already.
    Start {
        replaces: bool,
    },
    /// Being made.
    Making,
    /// To write down.
    Words {
        words: Arc<Zeroizing<String>>,
    },
    /// Typed back, so that a mistake shows now and not when the key is needed.
    Repeat {
        words: Zeroizing<String>,
        typed: Zeroizing<String>,
        problem: Option<String>,
        busy: bool,
    },
    Done,
    /// This computer can't read the secrets yet, and the key lets it in.
    Use {
        typed: Zeroizing<String>,
        problem: Option<String>,
        busy: bool,
    },
}

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the words.
        f.write_str(match self {
            Step::Start { .. } => "Start",
            Step::Making => "Making",
            Step::Words { .. } => "Words",
            Step::Repeat { .. } => "Repeat",
            Step::Done => "Done",
            Step::Use { .. } => "Use",
        })
    }
}

pub enum Msg {
    Access(u64, Result<Access, Fault>),
    Secrets(u64, Result<Secrets, Fault>),
    /// The words of a new recovery key.
    Made(u64, Zeroizing<String>),
    /// What was typed is a key, or why not.
    Read(u64, Result<Zeroizing<String>, String>),
    Saved(u64, Result<(), Fault>),
}

#[derive(Default)]
pub struct Recovery {
    /// Whether this computer can read the secrets. `None` until the profile service has answered.
    access: Option<Access>,
    secrets: Secrets,
    reads: Latest,
    step: Option<Step>,
    steps: Latest,
}

impl Recovery {
    pub fn read(&mut self, desk: &Desk, cx: &mut Cx<super::Msg>) {
        let asked = self.reads.next();
        let (access, secrets) = (desk.service().access(), desk.service().secrets());
        cx.ask(async move { super::Msg::Recovery(Msg::Access(asked, access.await)) });
        cx.ask(async move { super::Msg::Recovery(Msg::Secrets(asked, secrets.await)) });
    }

    /// The page is out of sight, and the words are nobody's business any more.
    pub fn hide(&mut self) {
        self.close();
        self.reads.forget();
    }

    /// There are secrets, and this computer can't open them before somebody types in the key.
    pub fn is_locked(&self) -> bool {
        matches!(
            self.access,
            Some(Access::Asking { .. } | Access::NotAllowed)
        )
    }

    /// Whether there is a key already. `None` until that is known.
    pub fn is_there(&self) -> Option<bool> {
        Some(!matches!(self.access.as_ref()?, Access::NotSetUp))
    }

    /// What isn't right with the secrets. Nothing while all of them are locked, because the page says so.
    pub fn notices(&self) -> &[String] {
        match self.is_locked() {
            true => &[],
            false => &self.secrets.notices,
        }
    }

    /// **Recovery Key…** Not before it is clear what it would do.
    pub fn open(&mut self) {
        self.step = match &self.access {
            None => None,
            Some(Access::NotSetUp) => Some(Step::Start { replaces: false }),
            Some(Access::Allowed) => Some(Step::Start { replaces: true }),
            Some(Access::Asking { .. } | Access::NotAllowed) => Some(Step::Use {
                typed: Zeroizing::default(),
                problem: None,
                busy: false,
            }),
        };
    }

    pub fn step(&self) -> Option<&Step> {
        self.step.as_ref()
    }

    pub fn close(&mut self) {
        self.step = None;
        self.steps.forget();
    }

    /// The button that goes on: make the key, go on to typing it back, save it, or use it.
    pub fn next(&mut self, cx: &mut Cx<super::Msg>) {
        let number = self.steps.next();
        match self.step.take() {
            Some(Step::Start { .. }) => {
                self.step = Some(Step::Making);
                cx.block(move || {
                    super::Msg::Recovery(Msg::Made(number, RecoveryKey::generate().words()))
                });
            }
            Some(Step::Words { words }) => {
                self.step = Some(Step::Repeat {
                    words: Arc::unwrap_or_clone(words),
                    typed: Zeroizing::default(),
                    problem: None,
                    busy: false,
                });
                cx.focus_in(RECOVERY, "settings.recovery.typed");
            }
            Some(Step::Repeat {
                words,
                typed,
                busy: false,
                ..
            }) => {
                let (right, given) = (words.clone(), typed.clone());
                self.step = Some(Step::Repeat {
                    words,
                    typed,
                    problem: None,
                    busy: true,
                });
                cx.block(move || {
                    let read = read(&given).and_then(|words| match *words == *right {
                        true => Ok(words),
                        false => Err("These are the words of another key.".into()),
                    });
                    super::Msg::Recovery(Msg::Read(number, read))
                });
            }
            Some(Step::Use {
                typed, busy: false, ..
            }) => {
                let given = typed.clone();
                self.step = Some(Step::Use {
                    typed,
                    problem: None,
                    busy: true,
                });
                cx.block(move || super::Msg::Recovery(Msg::Read(number, read(&given))));
            }
            Some(Step::Done) | None => {}
            waiting => self.step = waiting,
        }
    }

    /// Back to the words, to look at them once more.
    pub fn back(&mut self) {
        self.step = match self.step.take() {
            Some(Step::Repeat {
                words, busy: false, ..
            }) => Some(Step::Words {
                words: Arc::new(words),
            }),
            other => other,
        };
    }

    /// The words are being typed.
    pub fn type_words(&mut self, text: Zeroizing<String>) {
        if let Some(
            Step::Repeat {
                typed,
                problem,
                busy: false,
                ..
            }
            | Step::Use {
                typed,
                problem,
                busy: false,
            },
        ) = &mut self.step
        {
            *typed = text;
            *problem = None;
        }
    }

    /// What was typed is a key. The profile service gets it.
    fn hand_over(&mut self, words: Zeroizing<String>, desk: &Desk, cx: &mut Cx<super::Msg>) {
        let number = self.steps.next();
        let answer = match &self.step {
            Some(Step::Repeat { .. }) => desk.service().set_recovery_key(words),
            Some(Step::Use { .. }) => desk.service().recover(words),
            _ => return,
        };
        cx.ask(async move { super::Msg::Recovery(Msg::Saved(number, answer.await)) });
    }

    fn failed(&mut self, why: String) {
        if let Some(Step::Repeat { problem, busy, .. } | Step::Use { problem, busy, .. }) =
            &mut self.step
        {
            *problem = Some(why);
            *busy = false;
        }
    }

    pub fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<super::Msg>) {
        match message {
            Msg::Access(asked, Ok(access)) if self.reads.is(asked) => self.access = Some(access),
            Msg::Secrets(asked, Ok(secrets)) if self.reads.is(asked) => self.secrets = secrets,
            Msg::Made(number, words) => {
                if self.steps.is(number) && matches!(self.step, Some(Step::Making)) {
                    self.step = Some(Step::Words {
                        words: Arc::new(words),
                    });
                }
            }
            Msg::Read(number, result) if self.steps.is(number) => match result {
                Ok(words) => self.hand_over(words, desk, cx),
                Err(why) => self.failed(why),
            },
            Msg::Saved(number, result) if self.steps.is(number) => match result {
                Ok(()) => {
                    self.step = Some(Step::Done);
                    self.read(desk, cx);
                }
                Err(fault) => self.failed(fault.text),
            },
            Msg::Access(..) | Msg::Secrets(..) | Msg::Read(..) | Msg::Saved(..) => {}
        }
    }
}

/// Reads typed words as a key, and returns them in their usual form.
fn read(typed: &str) -> Result<Zeroizing<String>, String> {
    RecoveryKey::parse(typed)
        .map(|key| key.words())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::super::Users;
    use super::*;
    use crate::folders::Folders;
    use crate::testing::{Bench, Fake};
    use doma_lock::person::Person;
    use std::sync::Arc;

    fn bench_with(fake: Fake) -> Bench {
        let me = Person {
            account: "ana".into(),
            name: "Ana".into(),
            picture: None,
        };
        let page = Users::new(
            me,
            Arc::new(|| Err("Nobody changes it here.".into())),
            Folders {
                home: "/nowhere".into(),
                profile: "/nowhere".into(),
            },
        );
        let mut bench = Bench::new(fake, vec![Box::new(page)]);
        bench.settle();
        bench
    }

    fn bench() -> Bench {
        bench_with(Fake::new())
    }

    fn page(bench: &Bench) -> &Recovery {
        &bench.page::<Users>().recovery
    }

    fn act(bench: &mut Bench, run: impl FnOnce(&mut Recovery, &Desk, &mut Cx<super::super::Msg>)) {
        bench.on::<Users>(|page, desk, cx| run(&mut page.recovery, desk, cx));
        bench.settle();
    }

    fn words(bench: &Bench) -> String {
        match page(bench).step() {
            Some(Step::Words { words }) => words.to_string(),
            other => panic!("no words: {other:?}"),
        }
    }

    fn typed(text: &str) -> Zeroizing<String> {
        Zeroizing::new(text.into())
    }

    #[test]
    fn a_new_recovery_key_has_to_be_typed_back() {
        let mut bench = bench();
        act(&mut bench, |page, _, _| page.open());
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Start { replaces: true })
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        assert_eq!(right.split(' ').count(), 24);
        assert!(bench.fake.sent("set_recovery_key").is_empty());

        act(&mut bench, |page, _, cx| page.next(cx));
        assert_eq!(bench.focused.as_deref(), Some("settings.recovery.typed"));
        let problem = |bench: &Bench| match page(bench).step() {
            Some(Step::Repeat { problem, busy, .. }) => {
                assert!(!busy);
                problem.clone()
            }
            other => panic!("not typing: {other:?}"),
        };
        act(&mut bench, |page, _, cx| {
            page.type_words(typed("one two"));
            page.next(cx);
        });
        assert!(problem(&bench).is_some());
        let other = RecoveryKey::generate().words();
        act(&mut bench, |page, _, cx| {
            page.type_words(other);
            page.next(cx);
        });
        assert_eq!(
            problem(&bench).unwrap(),
            "These are the words of another key."
        );
        // One more look, and then the right ones, in capitals.
        act(&mut bench, |page, _, _| page.back());
        assert_eq!(words(&bench), right);
        act(&mut bench, |page, _, cx| page.next(cx));
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right.to_uppercase()));
            page.next(cx);
        });
        assert!(matches!(page(&bench).step(), Some(Step::Done)));
        assert_eq!(
            bench.fake.sent("set_recovery_key"),
            std::slice::from_ref(&right)
        );
        // It is nowhere in what gets saved or logged.
        assert!(!bench.frame.save().to_string().contains(&right));
    }

    #[test]
    fn a_key_that_cant_be_saved_can_be_tried_again() {
        let fake = Fake::new();
        fake.world().access = Access::NotSetUp;
        let mut bench = bench_with(fake);
        act(&mut bench, |page, _, _| page.open());
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Start { replaces: false })
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        act(&mut bench, |page, _, cx| page.next(cx));
        bench
            .fake
            .refuse("set_recovery_key", "There is no space left.");
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right));
            page.next(cx);
        });
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Repeat { problem: Some(p), busy: false, .. }) if p == "There is no space left."
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        assert!(matches!(page(&bench).step(), Some(Step::Done)));
    }

    #[test]
    fn closing_throws_the_words_away() {
        let mut bench = bench();
        act(&mut bench, |page, _, _| page.open());
        bench.on::<Users>(|page, _, cx| page.recovery.next(cx));
        bench.on::<Users>(|page, _, _| page.recovery.close());
        bench.settle();
        assert!(page(&bench).step().is_none());
    }

    #[test]
    fn a_new_installation_opens_the_secrets_with_the_recovery_key() {
        let fake = Fake::new();
        fake.world().access = Access::NotAllowed;
        let mut bench = bench_with(fake);
        assert!(page(&bench).is_locked());
        act(&mut bench, |page, _, _| page.open());
        let key = RecoveryKey::generate().words();
        act(&mut bench, |page, _, cx| {
            page.type_words(typed("nonsense"));
            page.next(cx);
        });
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Use {
                problem: Some(_),
                busy: false,
                ..
            })
        ));
        assert!(bench.fake.sent("recover").is_empty());
        act(&mut bench, |page, _, cx| {
            page.type_words(key.clone());
            page.next(cx);
        });
        assert!(matches!(page(&bench).step(), Some(Step::Done)));
        assert_eq!(bench.fake.sent("recover"), std::slice::from_ref(&*key));
        assert!(!page(&bench).is_locked());
    }

    #[test]
    fn nothing_is_offered_before_it_is_clear_what_it_does() {
        let fake = Fake::new();
        fake.hold("access");
        let mut bench = bench_with(fake);
        assert_eq!(page(&bench).is_there(), None);
        act(&mut bench, |page, _, _| page.open());
        assert!(page(&bench).step().is_none());
    }
}
