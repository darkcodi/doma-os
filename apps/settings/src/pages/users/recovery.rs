//! The recovery key: 24 words that open the passwords and encrypted files of a setup when this computer can't, as after a
//! new installation.

use crate::desk::Desk;
use crate::page::{Cx, Latest};
use crate::service::Fault;
use doma_bus::types::{Access, Secrets};
use doma_keys::window::{self, Place};
use doma_secrets::RecoveryKey;
use std::{sync::Arc, time::Duration};
use zeroize::Zeroizing;

/// The window of the steps.
pub const RECOVERY: &str = "users.recovery";
/// So long copied words stay in the clipboard, as those of Doma Keys do.
const MINUTE: Duration = Duration::from_secs(60);

/// The recovery key, step by step. The words are only ever in memory, and are wiped with it.
pub enum Step {
    Start,
    /// An older profile service may not know the public ID.
    Replace(Option<String>),
    /// Being made.
    Making,
    /// To write down.
    Words {
        words: Zeroizing<String>,
        /// The clipboard only borrows it, and has it for as long as it is here.
        copied: Option<Arc<Zeroizing<String>>>,
    },
    /// Typed back, so that a mistake shows now and not when the key is needed.
    Repeat {
        words: Zeroizing<String>,
        typed: Zeroizing<String>,
        problem: Option<String>,
        busy: bool,
    },
    Done,
    /// The key changed while the dialog was open, so this operation can't be retried.
    Stopped(String),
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
            Step::Start => "Start",
            Step::Replace(_) => "Replace",
            Step::Making => "Making",
            Step::Words { .. } => "Words",
            Step::Repeat { .. } => "Repeat",
            Step::Done => "Done",
            Step::Stopped(_) => "Stopped",
            Step::Use { .. } => "Use",
        })
    }
}

pub enum Msg {
    /// The last one says whether [the words are those of Doma Keys](crate::service::Service::keys_have_words).
    Status(u64, Result<(Access, Secrets, bool), Fault>),
    /// The words of a new recovery key.
    Made(u64, Zeroizing<String>),
    /// What was typed is a key, or why not.
    Read(u64, Result<Zeroizing<String>, String>),
    Saved(u64, Result<(), Fault>),
    /// The minute of a copy is over.
    Over(u64),
}

#[derive(Default, Debug, Clone, PartialEq)]
pub enum Status {
    #[default]
    Checking,
    Failed(String),
    Missing,
    Locked,
    Allowed(Option<String>),
}

#[derive(Default)]
pub struct Recovery {
    status: Status,
    /// New words are made in Doma Keys, so that one paper goes on opening everything.
    keys_have_words: bool,
    notices: Vec<String>,
    reads: Latest,
    step: Option<Step>,
    steps: Latest,
    copies: Latest,
    /// The key (or absence of one) that the owner saw when starting.
    expected: Option<Status>,
    saving: bool,
}

impl Recovery {
    pub fn read(&mut self, desk: &Desk, cx: &mut Cx<super::Msg>) {
        // A change notification can arrive before the reply. Read once the write ends.
        if self.saving {
            return;
        }
        let asked = self.reads.next();
        let (access, secrets) = (desk.service().access(), desk.service().secrets());
        let keys = desk.service().keys_have_words();
        self.status = Status::Checking;
        self.notices.clear();
        cx.ask(async move {
            let result = futures_util::future::try_join3(access, secrets, keys).await;
            super::Msg::Recovery(Msg::Status(asked, result))
        });
    }

    /// The page is out of sight, and the words are nobody's business any more.
    pub fn hide(&mut self) {
        self.forget();
        self.reads.forget();
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// What isn't right with the secrets. Nothing while all of them are locked, because the page says so.
    pub fn notices(&self) -> &[String] {
        &self.notices
    }

    /// **Recovery Key…** Not before it is clear what it would do.
    pub fn open(&mut self, cx: &mut Cx<super::Msg>) {
        if self.saving {
            return;
        }
        if self.keys_have_words && matches!(self.status, Status::Missing | Status::Allowed(_)) {
            return cx.open(window::APP, Place::page(window::Page::Words).arguments());
        }
        self.step = match &self.status {
            Status::Checking | Status::Failed(_) => None,
            Status::Missing => Some(Step::Start),
            Status::Allowed(id) => Some(Step::Replace(id.clone())),
            Status::Locked => Some(Step::Use {
                typed: Zeroizing::default(),
                problem: None,
                busy: false,
            }),
        };
        if self.step.is_some() {
            // Whoever has the words opens everything, and they are in here from now on.
            doma_toolkit::leaves_no_copy();
        }
        self.expected = self.step.as_ref().map(|_| self.status.clone());
    }

    pub fn step(&self) -> Option<&Step> {
        self.step.as_ref()
    }

    pub fn close(&mut self) {
        // A write sent to the service can't be cancelled. Keep its answer in this dialog.
        if !self.saving {
            self.forget();
        }
    }

    fn forget(&mut self) {
        self.step = None;
        self.expected = None;
        self.steps.forget();
    }

    /// The button that goes on: make the key, go on to typing it back, save it, or use it.
    pub fn next(&mut self, cx: &mut Cx<super::Msg>) {
        if self.saving || self.status == Status::Checking {
            return;
        }
        let number = self.steps.next();
        match self.step.take() {
            Some(Step::Start | Step::Replace(_)) => {
                self.step = Some(Step::Making);
                cx.block(move || {
                    super::Msg::Recovery(Msg::Made(number, RecoveryKey::generate().words()))
                });
            }
            Some(Step::Words { words, .. }) => {
                self.step = Some(Step::Repeat {
                    words,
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

    /// **Copy to clipboard.** They are there for a minute at most, and go with this step before that. A newer copy stays.
    pub fn copy(&mut self, cx: &mut Cx<super::Msg>) {
        if let Some(Step::Words { words, copied }) = &mut self.step {
            let text = copied.insert(Arc::new(words.clone()));
            cx.copy_private(text);
            let over = Msg::Over(self.copies.next());
            cx.after(MINUTE, super::Msg::Recovery(over));
        }
    }

    /// Back to the words, to look at them once more.
    pub fn back(&mut self) {
        self.step = match self.step.take() {
            Some(Step::Repeat {
                words, busy: false, ..
            }) => Some(Step::Words {
                words,
                copied: None,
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
        if self.status == Status::Checking {
            self.failed("Doma is checking your recovery key. Try again in a moment.".into());
            return;
        }
        let number = self.steps.next();
        let answer = match &self.step {
            Some(Step::Repeat { .. }) => desk.service().set_recovery_key(words),
            Some(Step::Use { .. }) => desk.service().recover(words),
            _ => return,
        };
        self.saving = true;
        self.status = Status::Checking;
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
            Msg::Status(asked, result) if self.reads.is(asked) => {
                self.status = match result {
                    Err(fault) => Status::Failed(fault.text),
                    Ok((Access::Asking { .. } | Access::NotAllowed, ..)) => Status::Locked,
                    Ok((access, secrets, keys_have_words)) => {
                        self.keys_have_words = keys_have_words;
                        self.notices = secrets.notices;
                        if access == Access::NotSetUp {
                            Status::Missing
                        } else {
                            let id = secrets.recovery_id.filter(|s| {
                                s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit())
                            });
                            Status::Allowed(
                                id.map(|s| format!("{} {} {}", &s[..4], &s[4..8], &s[8..])),
                            )
                        }
                    }
                };
                if self
                    .expected
                    .as_ref()
                    .is_some_and(|old| old != &self.status)
                {
                    let reason = match &self.step {
                        Some(Step::Repeat {
                            problem: Some(why), ..
                        }) => Some(why.clone()),
                        _ => None,
                    };
                    self.close();
                    self.step = reason.map(Step::Stopped);
                }
            }
            Msg::Made(number, words) => {
                if self.steps.is(number) && matches!(self.step, Some(Step::Making)) {
                    self.step = Some(Step::Words {
                        words,
                        copied: None,
                    });
                }
            }
            Msg::Read(number, result) if self.steps.is(number) => match result {
                Ok(words) => self.hand_over(words, desk, cx),
                Err(why) => self.failed(why),
            },
            Msg::Saved(number, result) => {
                // The list is written before files are encrypted again. Even on failure,
                // or if the window closed while saving, the key may already have changed.
                self.saving = false;
                self.read(desk, cx);
                if self.steps.is(number) {
                    match result {
                        Ok(()) => {
                            self.expected = None;
                            self.step = Some(Step::Done);
                        }
                        Err(fault) if matches!(self.step, Some(Step::Repeat { .. })) => {
                            let keep = if matches!(self.expected, Some(Status::Allowed(_))) {
                                "Keep both sets of 24 words."
                            } else {
                                "Keep the 24 words."
                            };
                            self.failed(format!(
                                "{} The new recovery key may already be in use. {keep}",
                                fault.text
                            ));
                        }
                        Err(fault) => self.failed(fault.text),
                    }
                }
            }
            Msg::Over(number) if self.copies.is(number) => {
                if let Some(Step::Words { copied, .. }) = &mut self.step {
                    *copied = None;
                }
            }
            Msg::Status(..) | Msg::Read(..) | Msg::Over(_) => {}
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
            Some(Step::Words { words, .. }) => words.to_string(),
            other => panic!("no words: {other:?}"),
        }
    }

    fn typed(text: &str) -> Zeroizing<String> {
        Zeroizing::new(text.into())
    }

    #[test]
    fn a_new_recovery_key_has_to_be_typed_back() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Replace(Some(id))) if id == "7C42 9B16 D830"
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

    /// Otherwise there would be two papers, and the one that opens Doma Keys could be in the bin.
    #[test]
    fn once_the_words_open_doma_keys_new_ones_are_made_there() {
        for access in [Access::Allowed, Access::NotSetUp] {
            let fake = Fake::new();
            fake.world().keys_have_words = true;
            fake.world().access = access;
            let mut bench = bench_with(fake);
            act(&mut bench, |page, _, cx| page.open(cx));
            assert!(page(&bench).step().is_none());
            assert!(bench.fake.sent("set_recovery_key").is_empty());
            let opened = bench.fake.sent("open");
            assert_eq!(opened.len(), 1);
            assert!(
                opened[0].contains("keys") && opened[0].contains("--page=words"),
                "{opened:?}"
            );
        }
        // A new computer still needs them typed here.
        let fake = Fake::new();
        fake.world().keys_have_words = true;
        fake.world().access = Access::NotAllowed;
        let mut bench = bench_with(fake);
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(matches!(page(&bench).step(), Some(Step::Use { .. })));
    }

    #[test]
    fn a_key_that_cant_be_saved_can_be_tried_again() {
        let fake = Fake::new();
        fake.world().access = Access::NotSetUp;
        let mut bench = bench_with(fake);
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(matches!(page(&bench).step(), Some(Step::Start)));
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
            Some(Step::Repeat { problem: Some(p), busy: false, .. }) if p.starts_with("There is no space left.") && p.contains("Keep the 24 words.")
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        assert!(matches!(page(&bench).step(), Some(Step::Done)));
    }

    #[test]
    fn recovery_id_is_read_again_when_saving_fails_after_the_list_changed() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.open(cx));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        act(&mut bench, |page, _, cx| page.next(cx));
        bench.fake.world().secrets.recovery_id = Some("AAAA2222BBBB".into());
        bench
            .fake
            .refuse("set_recovery_key", "Could not write a file.");
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right));
            page.next(cx);
        });
        assert_eq!(
            page(&bench).status(),
            &Status::Allowed(Some("AAAA 2222 BBBB".into()))
        );
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Stopped(why)) if why.contains("Could not write a file.")
                && why.contains("may already be in use") && why.contains("Keep both sets of 24 words.")
        ));
    }

    #[test]
    fn a_changed_recovery_key_invalidates_the_warning_and_the_words() {
        let mut bench = bench();
        for (new_id, make_words) in [("AAAAAAAAAAAA", false), ("BBBBBBBBBBBB", true)] {
            act(&mut bench, |page, _, cx| page.open(cx));
            assert!(matches!(page(&bench).step(), Some(Step::Replace(_))));
            act(&mut bench, Recovery::read);
            if make_words {
                act(&mut bench, |page, _, cx| page.next(cx));
                assert!(matches!(page(&bench).step(), Some(Step::Words { .. })));
            }
            bench.fake.world().secrets.recovery_id = Some(new_id.into());
            act(&mut bench, Recovery::read);
            assert!(page(&bench).step().is_none());
            assert!(bench.fake.sent("set_recovery_key").is_empty());
        }
    }

    #[test]
    fn a_recovery_key_being_saved_cannot_be_replaced_again_before_the_reply() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.open(cx));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        act(&mut bench, |page, _, cx| page.next(cx));
        bench.fake.hold("set_recovery_key");
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right));
            page.next(cx);
        });
        act(&mut bench, |page, desk, cx| {
            page.close();
            page.read(desk, cx);
            page.open(cx);
            page.next(cx);
        });
        assert!(matches!(
            page(&bench).step(),
            Some(Step::Repeat { busy: true, .. })
        ));
        bench.fake.release("set_recovery_key");
        bench.settle();
        assert!(matches!(page(&bench).step(), Some(Step::Done)));
        assert_eq!(
            page(&bench).status(),
            &Status::Allowed(Some("9A74 2711 9813".into()))
        );
        assert_eq!(bench.fake.sent("set_recovery_key").len(), 1);
    }

    #[test]
    fn recovery_status_never_reuses_a_stale_id_on_failure_or_an_older_reply() {
        let mut bench = bench();
        assert!(matches!(page(&bench).status(), Status::Allowed(Some(_))));
        bench.fake.refuse("secrets", "Could not read the key list.");
        act(&mut bench, Recovery::read);
        assert!(matches!(page(&bench).status(), Status::Failed(_)));
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(page(&bench).step().is_none());
        bench.fake.world().secrets.recovery_id = None;
        act(&mut bench, Recovery::read);
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(matches!(page(&bench).step(), Some(Step::Replace(None))));
    }

    #[test]
    fn closing_throws_the_words_away() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.open(cx));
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
        assert_eq!(page(&bench).status(), &Status::Locked);
        act(&mut bench, |page, _, cx| page.open(cx));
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
        assert!(matches!(page(&bench).status(), Status::Allowed(_)));
    }

    #[test]
    fn nothing_is_offered_before_it_is_clear_what_it_does() {
        let fake = Fake::new();
        fake.hold("access");
        let mut bench = bench_with(fake);
        assert_eq!(page(&bench).status(), &Status::Checking);
        act(&mut bench, |page, _, cx| page.open(cx));
        assert!(page(&bench).step().is_none());
    }
}
