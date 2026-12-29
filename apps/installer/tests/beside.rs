//! The requests run beside the window: late, refused, stopped or without an answer.

use doma_installer_app::engine::*;
use doma_installer_app::fake::{self, FakeComputer, Script};
use doma_installer_app::model::*;
use doma_installer_app::run::Runner;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

fn beside(job: doma_installer_app::run::Work) {
    std::thread::spawn(job);
}

struct Window {
    model: Model,
    runner: Runner,
    news: Receiver<News>,
    computer: Arc<FakeComputer>,
}

impl Window {
    fn open(script: Script) -> Window {
        let computer = Arc::new(FakeComputer::new(script));
        let (send, news) = channel();
        let mut runner = Runner::new(computer.clone(), move |what| drop(send.send(what)));
        let (model, work) = Model::start(None);
        runner.take(work, &mut beside);
        Window {
            model,
            runner,
            news,
            computer,
        }
    }
    fn act(&mut self, act: Act) -> &mut Window {
        let work = self.model.act(act);
        self.runner.take(work, &mut beside);
        self
    }
    /// Waits for news until this holds, with a deadline.
    fn until(&mut self, what: &str, holds: impl Fn(&Model) -> bool) -> &mut Window {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !holds(&self.model) {
            let left = deadline.saturating_duration_since(Instant::now());
            let news = self
                .news
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("never: {what}"));
            self.runner.heard(&news);
            let work = self.model.hear(news);
            self.runner.take(work, &mut beside);
        }
        self
    }
    fn start_check(&mut self) -> &mut Window {
        self.act(Act::Next).act(Act::Next).act(Act::Next);
        assert_eq!(self.model.page(), Page::TimeZone);
        self.act(Act::TimeZone("UTC".into())).act(Act::Next)
    }
    fn ask_the_question(&mut self) -> &mut Window {
        self.until("the drive", |m| m.drive.ready().is_some())
            .start_check();
        let password = || Secret::new("ship ahoy");
        self.act(Act::FullName("Ana".into()))
            .act(Act::Password(password()))
            .act(Act::PasswordAgain(password()));
        self.act(Act::Next)
            .until("the hardware", |m| m.hardware.ready().is_some())
            .act(Act::Next);
        self.until("the check", |m| m.verified.ready().is_some())
            .act(Act::Next);
        self.until("the disks", |m| m.disks.ready().is_some())
            .act(Act::PickDisk(fake::disks()[0].id.clone()));
        self.until("the plan", |m| m.plan.ready().is_some())
            .act(Act::Next)
            .act(Act::Encrypt(false));
        self.until("the plan", |m| m.plan.ready().is_some())
            .act(Act::Install)
    }
}

#[test]
fn from_the_first_page_to_an_installed_system() {
    let mut window = Window::open(Script::default());
    window.ask_the_question();
    assert!(window.computer.written.lock().unwrap().is_empty());
    let going_on = window.runner.going_on();
    assert_eq!(*going_on.borrow(), 0);
    // The computer doesn't fall asleep in the middle of it.
    window.act(Act::Yes);
    assert_eq!(*going_on.borrow(), 1);
    window.until("the end", |m| m.installed.is_some());
    assert_eq!(*going_on.borrow(), 0);
    assert_eq!(
        *window.computer.written.lock().unwrap(),
        [fake::disks()[0].id.clone()]
    );
    assert!(window.runner.is_idle());
}

#[test]
fn a_thread_that_dies_becomes_a_message() {
    let mut window = Window::open(Script {
        vanish: vec!["read_drive"],
        ..Script::default()
    });
    window.until("a trouble", |m| m.drive.trouble().is_some());
    assert!(window.model.obstacle().is_some());
}

#[test]
fn a_refusal_can_be_tried_again() {
    let trouble = Trouble::new(
        TroubleKind::Other,
        "Blender on the drive is damaged.",
        "Use another drive.",
    );
    let mut script = Script::default();
    script.refuse.insert("verify", VecDeque::from([trouble]));
    let mut window = Window::open(script);
    // The check starts again when the hardware becomes known, and the refusal comes only once.
    window
        .until("the hardware", |m| m.hardware.ready().is_some())
        .until("the drive", |m| m.drive.ready().is_some())
        .start_check();
    window.until("a trouble", |m| m.verified.trouble().is_some());
    window
        .act(Act::Verify)
        .until("the check", |m| m.verified.ready().is_some());
}

#[test]
fn canceling_stops_a_check_that_takes_long() {
    let mut window = Window::open(Script::default());
    window.until("the drive", |m| m.drive.ready().is_some());
    window.computer.script.lock().unwrap().pace = Duration::from_millis(20);
    window.start_check().act(Act::Cancel);
    assert!(window.runner.is_idle());
    // The thread itself ends too: its answer is the last thing that comes.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let news = window
            .news
            .recv_timeout(deadline - Instant::now())
            .expect("the end of the check");
        if let News::Answer(_, answer) = news
            && let Answer::Verified(answer) = *answer
        {
            assert_eq!(answer.unwrap_err().kind, TroubleKind::Cancelled);
            break;
        }
    }
    assert!(window.computer.written.lock().unwrap().is_empty());
}
