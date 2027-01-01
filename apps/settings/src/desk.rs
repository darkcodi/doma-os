//! The profile as Control Panel shows it: what the profile service says, with every click on top that it hasn't confirmed
//! yet. So a click shows at once, and a click that is refused takes itself back.

use crate::page::{Cx, Latest, Sender, Watch};
use crate::service::{Fault, FaultKind, News, Service};
use crate::words::Clock;
use doma_bus::types::{Applied, Status};
use doma_profile::{Activation, Change, Computers, Setup};
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug)]
pub enum Msg {
    Setup(u64, Result<Box<Setup>, Fault>),
    Status(u64, Result<Box<Status>, Fault>),
    Applied(u64, Result<Applied, Fault>),
    /// The visited version is the current one now, so the change that waited for it can go on.
    Kept(Result<(), Fault>),
    Built(Result<(), Fault>),
    News(News),
}

pub type Tell = Option<Sender<Result<(), Fault>>>;

/// A change that was clicked and isn't in [`Desk::confirmed`] yet.
struct Click {
    page: &'static str,
    id: u64,
    changes: Vec<Change>,
    /// Wants to know how it went, and shows a refusal itself.
    tell: Tell,
    step: Step,
}

/// How far a click has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// One that was clicked earlier has to be written first.
    Waiting,
    /// The profile service is at it.
    Sent,
    /// It is written. The reading with this number is the first one that has it in it.
    Written(u64),
}

/// Someone looks at an earlier version and wants to change something.
pub struct KeepFirst {
    page: &'static str,
    /// The message of the version.
    pub version: String,
    changes: Vec<Change>,
    tell: Tell,
    /// The answer was yes, and the profile service is at it.
    pub busy: bool,
}

pub struct Desk {
    service: Arc<dyn Service>,
    clock: Clock,
    confirmed: Option<Setup>,
    /// `confirmed` with every click on top.
    shown: Option<Setup>,
    status: Status,
    /// The status has arrived, so that what it says is true.
    status_known: bool,
    clicks: Vec<Click>,
    /// Numbers for clicks.
    clicked: u64,
    setups: Latest,
    setups_asked: u64,
    statuses: Latest,
    /// Why there is no profile to show, or why what shows may be out of date. The next good reading ends it.
    unreachable: Option<Fault>,
    /// Why the last change didn't work. It stays until the next one, whatever is read in between.
    refused: Option<Fault>,
    /// Counts the changes that didn't work, for whoever waits until all are written.
    refusals: u64,
    keep_first: Option<KeepFirst>,
    watch: Option<Watch>,
}

impl Desk {
    pub fn new(service: Arc<dyn Service>, clock: Clock) -> Desk {
        Desk {
            service,
            clock,
            confirmed: None,
            shown: None,
            status: Status::default(),
            status_known: false,
            clicks: Vec::new(),
            clicked: 0,
            setups: Latest::default(),
            setups_asked: 0,
            statuses: Latest::default(),
            unreachable: None,
            refused: None,
            refusals: 0,
            keep_first: None,
            watch: None,
        }
    }

    /// Asks for everything, and listens for changes from then on.
    pub fn start(&mut self, cx: &mut Cx<Msg>) {
        let service = self.service.clone();
        self.watch =
            Some(cx.watch(|sender| {
                service.watch(Sender::new(move |news| sender.send(Msg::News(news))))
            }));
        self.read(cx);
    }

    fn read(&mut self, cx: &mut Cx<Msg>) {
        self.read_setup(cx);
        self.read_status(cx);
    }

    fn read_setup(&mut self, cx: &mut Cx<Msg>) {
        let asked = self.setups.next();
        self.setups_asked = asked;
        let setup = self.service.setup();
        cx.ask(async move { Msg::Setup(asked, setup.await.map(Box::new)) });
    }

    fn read_status(&mut self, cx: &mut Cx<Msg>) {
        let (asked, answer) = (self.statuses.next(), self.service.status());
        cx.ask(async move { Msg::Status(asked, answer.await.map(Box::new)) });
    }

    /// The setup of this computer, with what was clicked. `None` until it has arrived.
    pub fn setup(&self) -> Option<&Setup> {
        self.shown.as_ref()
    }

    pub fn now(&self) -> jiff::ZonedDateTime {
        self.clock.now()
    }

    /// On a virtual screen, the time doesn't go on.
    pub fn time_stands_still(&self) -> bool {
        self.clock.stands_still()
    }

    /// The name of this computer.
    pub fn here(&self) -> Option<&str> {
        self.status.computer.as_deref()
    }

    pub fn computers(&self) -> &[String] {
        &self.status.computers
    }

    /// The scope for a change: one setup is for one computer. The profile service knows which file has the setting, also in a
    /// profile that several computers still share.
    pub fn this_computer(&self) -> Computers {
        Computers::All
    }

    /// What Your changes shows. Never older than the last news.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// How many changes of the profile are in no commit yet. `None` until that is known.
    pub fn uncommitted(&self) -> Option<usize> {
        self.status_known.then_some(self.status.uncommitted.len())
    }

    /// Why nothing can be shown, or why the last change didn't work.
    pub fn trouble(&self) -> Option<&Fault> {
        self.unreachable.as_ref().or(self.refused.as_ref())
    }

    /// What was said about the last change has been read.
    pub fn dismiss_trouble(&mut self) {
        self.refused = None;
    }

    /// Something that was asked for elsewhere didn't work. Shown like a change that didn't.
    pub fn report(&mut self, fault: Fault) {
        self.refused = Some(fault);
    }

    /// How many changes didn't work since Control Panel started.
    pub fn refusals(&self) -> u64 {
        self.refusals
    }

    /// Stops listening.
    pub fn stop(&mut self) {
        self.watch = None;
    }

    /// The question that has to be answered before anything changes.
    pub fn keep_first(&self) -> Option<&KeepFirst> {
        self.keep_first.as_ref()
    }

    /// Whether something that was clicked isn't written yet.
    pub fn is_busy(&self) -> bool {
        self.clicks
            .iter()
            .any(|click| !matches!(click.step, Step::Written(_)))
    }

    /// Asks again, after a failure.
    pub fn retry(&mut self, cx: &mut Cx<Msg>) {
        self.unreachable = None;
        self.refused = None;
        self.read(cx);
    }

    /// Changes the profile. Pages do this through [`Cx::apply`].
    pub fn apply(&mut self, changes: Vec<Change>, tell: Tell, cx: &mut Cx<Msg>) {
        self.apply_in("", changes, tell, cx);
    }

    pub fn apply_in(
        &mut self,
        page: &'static str,
        changes: Vec<Change>,
        tell: Tell,
        cx: &mut Cx<Msg>,
    ) {
        self.refused = None;
        if let Some(visiting) = &self.status.visiting {
            self.keep_first = Some(KeepFirst {
                page,
                version: visiting.message.clone(),
                changes,
                tell,
                busy: false,
            });
            return;
        }
        self.clicked += 1;
        self.clicks.push(Click {
            page,
            id: self.clicked,
            changes,
            tell,
            step: Step::Waiting,
        });
        self.show();
        self.send_next(cx);
    }

    /// Sends the click whose turn it is, once the one before it is answered. The profile service may write two that arrive
    /// at the same time in any order, and then the first of two clicks on a switch would win.
    fn send_next(&mut self, cx: &mut Cx<Msg>) {
        if self.clicks.iter().any(|click| click.step == Step::Sent) {
            return;
        }
        let next = |click: &&mut Click| click.step == Step::Waiting;
        if let Some(click) = self.clicks.iter_mut().find(next) {
            click.step = Step::Sent;
            let (id, answer) = (
                click.id,
                self.service.apply_in(click.page, click.changes.clone()),
            );
            cx.ask(async move { Msg::Applied(id, answer.await) });
        }
    }

    /// Yes: the visited version becomes the current one, and then the change is made.
    pub fn keep_version(&mut self, cx: &mut Cx<Msg>) {
        if let Some(first) = self.keep_first.as_mut().filter(|first| !first.busy) {
            first.busy = true;
            let answer = self.service.keep_version();
            cx.ask(async move { Msg::Kept(answer.await) });
        }
    }

    /// No: everything stays as it is.
    pub fn stay_on_visit(&mut self) {
        if let Some(first) = self.keep_first.take_if(|first| !first.busy)
            && let Some(tell) = first.tell
        {
            tell.send(Err(Fault {
                kind: FaultKind::Declined,
                text: "Nothing was changed.".into(),
            }));
        }
    }

    /// Returns whether a page has something new to show.
    pub fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> bool {
        match message {
            Msg::Setup(asked, answer) => {
                if !self.setups.is(asked) {
                    return false;
                }
                match answer {
                    Ok(setup) => {
                        self.confirmed = Some(*setup);
                        self.clicks.retain(
                            |click| !matches!(click.step, Step::Written(first) if first <= asked),
                        );
                        self.unreachable = None;
                    }
                    // What was read before is still the best there is.
                    Err(fault) => self.unreachable = Some(fault),
                }
                self.show();
            }
            Msg::Status(asked, answer) => {
                let Ok(status) = answer else { return false };
                if !self.statuses.is(asked) || self.status_known && self.status == *status {
                    return false;
                }
                self.status_known = true;
                self.status = *status;
            }
            Msg::Applied(id, answer) => match answer {
                Ok(applied) => {
                    // The reading below is the first one that has it.
                    let first = self.setups_asked + 1;
                    if let Some(click) = self.clicks.iter_mut().find(|click| click.id == id) {
                        click.step = Step::Written(first);
                        if let Some(tell) = click.tell.take() {
                            tell.send(Ok(()));
                        }
                    }
                    if applied.changed && applied.activation >= Activation::Rebuild {
                        let answer = self.service.build();
                        cx.ask(async move { Msg::Built(answer.await) });
                    }
                    self.send_next(cx);
                    self.read(cx);
                }
                Err(fault) => {
                    let at = self.clicks.iter().position(|click| click.id == id);
                    let tell = at.and_then(|at| self.clicks.remove(at).tell);
                    self.refuse(tell, fault);
                    self.show();
                    self.send_next(cx);
                    // It may have been refused because something is different now.
                    self.read(cx);
                }
            },
            Msg::Kept(answer) => {
                let Some(first) = self.keep_first.take() else {
                    return false;
                };
                match answer {
                    Ok(()) => {
                        self.status.visiting = None;
                        self.apply_in(first.page, first.changes, first.tell, cx);
                        self.read_status(cx);
                    }
                    Err(fault) => self.refuse(first.tell, fault),
                }
            }
            // A build that can't start is for Your changes to show. It has Retry and Undo.
            Msg::Built(_) => return false,
            Msg::News(News::Changed) => {
                self.read(cx);
                return false;
            }
            Msg::News(News::Status) => {
                self.read_status(cx);
                return false;
            }
            Msg::News(News::Job(_)) => return false,
            Msg::News(News::Gone) => {
                self.unreachable = Some(Fault::gone());
            }
            // Whoever started it. If it was a question of ours, the answer to that is on its way already.
            Msg::News(News::Back) => {
                if self.unreachable.is_some() {
                    self.read(cx);
                }
                return false;
            }
        }
        true
    }

    fn refuse(&mut self, tell: Tell, fault: Fault) {
        self.refusals += 1;
        match tell {
            Some(tell) => tell.send(Err(fault)),
            // By the time that anybody reads this, the profile can be there again. The change is lost all the same.
            None if fault.kind == FaultKind::Gone => {
                self.refused = Some(Fault::new(
                    "Your last change wasn't saved, because your profile couldn't be reached. Make it again.",
                ))
            }
            None => self.refused = Some(fault),
        }
    }

    fn show(&mut self) {
        self.shown = self.confirmed.clone();
        for change in self.clicks.iter().flat_map(|click| &click.changes) {
            if let Some(setup) = &mut self.shown {
                put(setup, change);
            }
        }
    }

    /// For a page that talks to the profile service itself.
    pub fn service(&self) -> &Arc<dyn Service> {
        &self.service
    }
}

/// Makes a change in a setup that is only shown. What it can't show right away arrives with the next reading.
fn put(setup: &mut Setup, change: &Change) {
    match change {
        // A tray key like app.org.telegram.desktop names one icon, even with dots.
        Change::Set { key, value, .. } => {
            if let Some(icon) = key.strip_prefix("tray-icons.") {
                if let Ok(place) = serde_json::from_value(value.clone()) {
                    setup.tray_icons.insert(icon.into(), place);
                }
            } else if let Some(changed) = set(setup, key, value) {
                *setup = changed;
            }
        }
        Change::Unset { key, .. } => {
            if let Some(icon) = key.strip_prefix("tray-icons.") {
                setup.tray_icons.remove(icon);
            }
        }
        Change::SetShortcut { shortcut, .. } => {
            match setup.shortcuts.iter_mut().find(|s| s.keys == shortcut.keys) {
                Some(there) => *there = shortcut.clone(),
                None => setup.shortcuts.push(shortcut.clone()),
            }
        }
        Change::RemoveShortcut { keys, .. } => setup.shortcuts.retain(|s| s.keys != *keys),
        Change::AddApp { app, .. } if !setup.software.apps.contains(app) => {
            setup.software.apps.push(app.clone())
        }
        Change::RemoveApp { app, .. } => setup.software.apps.retain(|a| a != app),
        // What the other computers have isn't known here. The rest isn't in a setup.
        _ => {}
    }
}

fn set(setup: &Setup, key: &str, value: &Value) -> Option<Setup> {
    let mut json = serde_json::to_value(setup).ok()?;
    let mut at = &mut json;
    for part in key.split('.') {
        at = at
            .as_object_mut()?
            .entry(part)
            .or_insert_with(|| Value::Object(Default::default()));
    }
    *at = value.clone();
    serde_json::from_value(json).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::Page;
    use crate::testing::{Bench, Fake, PROFILE};

    /// A page that only looks.
    struct Blank {
        seen: usize,
    }

    impl Page for Blank {
        type Msg = ();
        fn key(&self) -> &'static str {
            "blank"
        }
        fn show(&mut self, _: &Desk, _: &mut Cx<()>) {}
        fn desk_changed(&mut self, _: &Desk, _: &mut Cx<()>) {
            self.seen += 1;
        }
        fn message(&mut self, _: (), _: &Desk, _: &mut Cx<()>) {}
    }

    fn bench(fake: Fake) -> Bench {
        Bench::new(fake, vec![Box::new(Blank { seen: 0 })])
    }

    fn ready() -> Bench {
        Bench::of(Blank { seen: 0 })
    }

    fn printing(on: bool) -> Vec<Change> {
        vec![Change::Set {
            key: "services.printing".into(),
            value: on.into(),
            computers: Computers::All,
        }]
    }

    fn shown(bench: &Bench) -> bool {
        bench.frame.desk().setup().unwrap().services["printing"]
    }

    fn apply(bench: &mut Bench, changes: Vec<Change>) {
        bench.on::<Blank>(|_, _, cx| cx.apply(changes));
    }

    #[test]
    fn nothing_waits_for_the_profile() {
        let fake = Fake::new();
        fake.hold("setup");
        let mut bench = bench(fake);
        bench.settle();
        assert!(bench.frame.desk().setup().is_none());
        assert!(bench.frame.desk().trouble().is_none());
        bench.fake.release("setup");
        bench.settle();
        assert!(shown(&bench));
    }

    #[test]
    fn a_click_shows_before_it_is_written() {
        let mut bench = ready();
        bench.fake.hold("apply");
        apply(&mut bench, printing(false));
        assert!(!shown(&bench));
        assert!(bench.frame.desk().is_busy());
        bench.settle();
        assert!(!shown(&bench));
        assert!(bench.fake.file("doma.toml").contains("printing = true"));
        bench.fake.release("apply");
        bench.settle();
        assert!(!shown(&bench));
        assert!(!bench.frame.desk().is_busy());
        assert!(bench.fake.file("doma.toml").contains("printing = false"));
    }

    #[test]
    fn a_refused_click_takes_itself_back_and_says_why() {
        let mut bench = ready();
        bench
            .fake
            .refuse("apply", "Another program keeps changing the profile.");
        apply(&mut bench, printing(false));
        assert!(!shown(&bench));
        bench.settle();
        assert!(shown(&bench));
        let trouble = bench.frame.desk().trouble().unwrap();
        assert_eq!(trouble.text, "Another program keeps changing the profile.");
        // The next click that works clears it.
        apply(&mut bench, printing(false));
        bench.settle();
        assert!(!shown(&bench));
        assert!(bench.frame.desk().trouble().is_none());
    }

    #[test]
    fn a_slow_reading_never_brings_back_the_old_value() {
        let mut bench = ready();
        // A reading starts before the click, and its answer comes after it.
        bench.fake.hold("setup");
        bench.fake.tell(News::Changed);
        bench.settle();
        bench.fake.hold("apply");
        apply(&mut bench, printing(false));
        bench.settle();
        bench.fake.release("setup");
        bench.settle();
        assert!(!shown(&bench));
        bench.fake.release("apply");
        bench.settle();
        assert!(!shown(&bench));
    }

    #[test]
    fn two_clicks_in_a_row_end_with_the_second() {
        let mut bench = ready();
        bench.fake.hold("apply");
        apply(&mut bench, printing(false));
        apply(&mut bench, printing(true));
        assert!(shown(&bench));
        bench.settle();
        // The second one isn't on its way before the first is written, because the profile service may swap them.
        assert_eq!(bench.fake.sent("apply").len(), 1);
        assert!(bench.frame.desk().is_busy());
        bench.fake.release("apply");
        bench.settle();
        assert!(shown(&bench));
        assert_eq!(bench.fake.sent("apply").len(), 2);
        assert!(!bench.frame.desk().is_busy());
        assert!(bench.fake.file("doma.toml").contains("printing = true"));
    }

    #[test]
    fn the_first_of_two_clicks_is_refused_and_the_second_stays() {
        let mut bench = ready();
        bench.fake.refuse("apply", "No.");
        apply(&mut bench, printing(false));
        let days = Change::Set {
            key: "storage.versions-days".into(),
            value: 30.into(),
            computers: Computers::All,
        };
        apply(&mut bench, vec![days]);
        bench.settle();
        assert!(shown(&bench));
        assert_eq!(
            bench.frame.desk().setup().unwrap().storage.versions_days,
            30
        );
    }

    #[test]
    fn what_needs_a_build_gets_one_and_the_rest_does_not() {
        let mut bench = ready();
        apply(&mut bench, printing(false));
        bench.settle();
        assert_eq!(bench.fake.sent("build").len(), 1);
        // The same again changes nothing.
        apply(&mut bench, printing(false));
        bench.settle();
        assert_eq!(bench.fake.sent("build").len(), 1);
        apply(
            &mut bench,
            vec![Change::RemoveShortcut {
                keys: "Super+E".into(),
                computers: Computers::All,
            }],
        );
        bench.settle();
        assert_eq!(bench.fake.sent("build").len(), 1);
    }

    #[test]
    fn an_edit_by_hand_shows_up() {
        let mut bench = ready();
        let root = bench.fake.world().profile.root().to_owned();
        std::fs::write(
            root.join("doma.toml"),
            PROFILE.replace("printing = true", "printing = false"),
        )
        .unwrap();
        bench.fake.world().profile = doma_profile::Profile::load(&root, None).unwrap();
        bench.fake.tell(News::Changed);
        bench.settle();
        assert!(!shown(&bench));
    }

    #[test]
    fn a_service_that_vanishes_leaves_the_last_values_and_comes_back() {
        let mut bench = ready();
        bench.fake.hold("apply");
        apply(&mut bench, printing(false));
        bench.settle();
        bench.fake.vanish();
        bench.settle();
        assert!(shown(&bench));
        assert_eq!(bench.frame.desk().trouble(), Some(&Fault::gone()));
        bench.fake.release("apply");
        bench.fake.come_back();
        bench.settle();
        assert!(shown(&bench));
        // It is there again, but the click is lost, and that is said until the next one.
        let trouble = bench.frame.desk().trouble().unwrap();
        assert!(trouble.text.contains("wasn't saved"), "{trouble}");
        bench.fake.tell(News::Changed);
        bench.settle();
        assert!(bench.frame.desk().trouble().is_some());
        apply(&mut bench, printing(false));
        bench.settle();
        assert!(!shown(&bench));
        assert!(bench.frame.desk().trouble().is_none());
    }

    #[test]
    fn a_click_is_lost_with_a_word_even_if_the_service_is_back_at_once() {
        let mut bench = ready();
        bench.fake.fail("apply", Fault::gone());
        apply(&mut bench, printing(false));
        bench.settle();
        assert!(shown(&bench));
        let trouble = bench.frame.desk().trouble().unwrap();
        assert!(trouble.text.contains("wasn't saved"), "{trouble}");
    }

    #[test]
    fn a_service_that_somebody_else_starts_is_noticed() {
        let fake = Fake::new();
        fake.world_is_gone();
        let mut bench = bench(fake);
        bench.settle();
        assert!(bench.frame.desk().trouble().is_some());
        bench.fake.come_back();
        bench.settle();
        assert!(shown(&bench));
        assert!(bench.frame.desk().trouble().is_none());
        // One that our own question has started is no news.
        let asked = bench.fake.sent("setup").len();
        bench.fake.tell(News::Back);
        bench.settle();
        assert_eq!(bench.fake.sent("setup").len(), asked);
    }

    #[test]
    fn a_service_that_isnt_there_at_first_can_be_tried_again() {
        let fake = Fake::new();
        fake.vanish();
        let mut bench = bench(fake);
        bench.settle();
        assert!(bench.frame.desk().setup().is_none());
        assert!(bench.frame.desk().trouble().is_some());
        bench.fake.world_is_back();
        bench.act(|frame, cx| frame.with_desk(cx, |desk, cx| desk.retry(cx)));
        bench.settle();
        assert!(shown(&bench));
        assert!(bench.frame.desk().trouble().is_none());
    }

    #[test]
    fn a_change_during_a_visit_asks_first() {
        let mut bench = ready();
        bench.fake.visit("Firefox and printing");
        bench.settle();
        apply(&mut bench, printing(false));
        bench.settle();
        assert!(shown(&bench));
        assert!(bench.fake.sent("apply").is_empty());
        let question = bench.frame.desk().keep_first().unwrap();
        assert_eq!(question.version, "Firefox and printing");
        // No.
        bench.act(|frame, cx| frame.with_desk(cx, |desk, _| desk.stay_on_visit()));
        assert!(bench.frame.desk().keep_first().is_none());
        // Yes, and a double click counts once.
        apply(&mut bench, printing(false));
        bench.act(|frame, cx| frame.with_desk(cx, |desk, cx| desk.keep_version(cx)));
        bench.act(|frame, cx| frame.with_desk(cx, |desk, cx| desk.keep_version(cx)));
        bench.settle();
        assert_eq!(bench.fake.sent("keep_version").len(), 1);
        assert!(bench.frame.desk().keep_first().is_none());
        assert!(!shown(&bench));
        assert!(bench.fake.file("doma.toml").contains("printing = false"));
    }

    #[test]
    fn a_version_that_cant_be_kept_leaves_the_change_undone() {
        let mut bench = ready();
        bench.fake.visit("Firefox and printing");
        bench.settle();
        bench.fake.refuse("keep_version", "The visit has ended.");
        apply(&mut bench, printing(false));
        bench.act(|frame, cx| frame.with_desk(cx, |desk, cx| desk.keep_version(cx)));
        bench.settle();
        assert!(shown(&bench));
        assert!(bench.fake.sent("apply").is_empty());
        assert_eq!(
            bench.frame.desk().trouble().unwrap().text,
            "The visit has ended."
        );
    }

    #[test]
    fn the_page_in_view_hears_about_it() {
        let mut bench = ready();
        let before = bench.page::<Blank>().seen;
        bench.fake.tell(News::Status);
        bench.settle();
        assert_eq!(bench.page::<Blank>().seen, before, "nothing is different");
        bench.fake.world().status.computers.push("tablet".into());
        bench.fake.tell(News::Status);
        bench.settle();
        assert_eq!(bench.page::<Blank>().seen, before + 1);
    }

    #[test]
    fn closing_stops_listening() {
        let mut bench = ready();
        assert_eq!(bench.running(), 1);
        bench.act(|frame, _| frame.end());
        bench.settle();
        assert_eq!(bench.running(), 0);
    }
}
