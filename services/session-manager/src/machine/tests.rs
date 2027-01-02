//! The machine in a made-up world, in which processes do what a test tells them to and time passes when it says so.

use super::*;
use crate::plan::Socket;
use std::collections::{BTreeMap, HashSet};

fn part(name: &str, role: Role, after: &[&str]) -> Part {
    Part {
        name: name.into(),
        role,
        program: PathBuf::from("/bin").join(name),
        file: PathBuf::from("/bin").join(name),
        arguments: Vec::new(),
        virtual_arguments: Vec::new(),
        after: after.iter().map(|s| s.to_string()).collect(),
        ready: match role {
            Role::Compositor | Role::Proxy => ReadyWhen::Line,
            _ => ReadyWhen::Started,
        },
        socket: Socket::App,
        opens: false,
        required: role == Role::Compositor,
        ready_within: Duration::from_secs(10),
        stop_within: Duration::from_secs(10),
    }
}

/// A whole desktop, as it will be in M7.
fn desktop(build: &str) -> Plan {
    let mut service = part("profile-service", Role::Part, &[]);
    service.ready = ReadyWhen::Bus("os.doma.Profile".into());
    Plan {
        build: PathBuf::from("/nix/store").join(build),
        folder_base: None,
        parts: [
            service,
            part("app-proxy", Role::Proxy, &[]),
            part("compositor", Role::Compositor, &[]),
            part("lock", Role::Lock, &["compositor"]),
            part("taskbar", Role::Part, &["compositor", "profile-service"]),
            part("explorer", Role::App, &["compositor"]),
            part("settings", Role::App, &["compositor"]),
        ]
        .into_iter()
        .map(Arc::new)
        .collect(),
    }
}

fn without(mut plan: Plan, name: &str) -> Plan {
    plan.parts.retain(|part| part.name != name);
    plan
}

/// What a program in a build does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    /// Never gets ready.
    Hangs,
    /// Ends right after it was started.
    Crashes,
    /// Gets ready, but ignores being asked to stop.
    Stubborn,
    /// A compositor that shows windows although it was started locked.
    Uncovers,
    /// A compositor that doesn't answer when it should cover.
    Deaf,
}

struct Process {
    name: String,
    build: String,
    role: Role,
    does: Option<Does>,
    locked: bool,
}

struct World {
    machine: Machine,
    now: Instant,
    alive: BTreeMap<Instance, Process>,
    /// Behaviour by build and part.
    does: BTreeMap<(String, String), Does>,
    log: Vec<Effect>,
    started: Vec<String>,
    answers: BTreeMap<Ticket, Result<Answer, Refusal>>,
    ticket: Ticket,
    /// Every start that would have shown windows of a locked session.
    leaks: Vec<String>,
}

impl World {
    fn new(plan: Plan) -> Self {
        Self::with(plan, &[])
    }

    fn with(plan: Plan, does: &[(&str, &str, Does)]) -> Self {
        let mut world = World {
            machine: Machine::new(Arc::new(plan), true),
            now: Instant::now(),
            alive: BTreeMap::new(),
            does: BTreeMap::new(),
            log: Vec::new(),
            started: Vec::new(),
            answers: BTreeMap::new(),
            ticket: 0,
            leaks: Vec::new(),
        };
        for (build, part, does) in does {
            world
                .does
                .insert((build.to_string(), part.to_string()), *does);
        }
        world.send(Event::Tick);
        world
    }

    fn send(&mut self, event: Event) {
        let mut queue = std::collections::VecDeque::from([event]);
        while let Some(event) = queue.pop_front() {
            for effect in self.machine.handle(event, self.now) {
                self.perform(&effect, &mut queue);
                self.log.push(effect);
            }
            self.check();
        }
    }

    fn perform(&mut self, effect: &Effect, queue: &mut std::collections::VecDeque<Event>) {
        match effect {
            Effect::Start(start) => {
                let instance = start.instance;
                let build = start.plan.build_name();
                let name = start.part.name.clone();
                let does = self.does.get(&(build.clone(), name.clone())).copied();
                self.started.push(format!("{build}/{name}"));
                let role = start.part.role;
                if role == Role::Compositor && self.machine.locked() && !start.locked {
                    self.leaks.push(format!("{build} started open"));
                }
                self.alive.insert(
                    instance,
                    Process {
                        name,
                        build,
                        role,
                        does,
                        locked: start.locked,
                    },
                );
                queue.push_back(Event::Spawned {
                    instance,
                    pid: 1000 + instance as u32,
                });
                match does {
                    Some(Does::Crashes) => {
                        self.alive.remove(&instance);
                        queue.push_back(Event::Exited {
                            instance,
                            exit: Exit::Code(1),
                        });
                        return;
                    }
                    Some(Does::Hangs) => return,
                    _ => {}
                }
                if role == Role::Compositor {
                    let state = if start.locked && does != Some(Does::Uncovers) {
                        LockState::Abandoned
                    } else {
                        LockState::Open
                    };
                    queue.push_back(Event::LockState { instance, state });
                }
                if start.part.ready != ReadyWhen::Started {
                    queue.push_back(Event::Ready {
                        instance,
                        x11: None,
                    });
                }
            }
            Effect::Signal { instance, signal } => {
                let process = self
                    .alive
                    .get_mut(instance)
                    .expect("signal to a dead process");
                let gone = match signal {
                    Signal::Kill => true,
                    // It still has apps.
                    Signal::Retire => {
                        process.name = "retired".into();
                        false
                    }
                    Signal::Terminate => {
                        !matches!(process.does, Some(Does::Stubborn | Does::Hangs))
                    }
                };
                if gone {
                    self.alive.remove(instance);
                    queue.push_back(Event::Exited {
                        instance: *instance,
                        exit: if *signal == Signal::Kill {
                            Exit::Signal(9)
                        } else {
                            Exit::Code(0)
                        },
                    });
                }
            }
            Effect::Cover { instance } => {
                let process = self
                    .alive
                    .get_mut(instance)
                    .expect("a line to a dead compositor");
                if !matches!(process.does, Some(Does::Deaf | Does::Hangs)) {
                    process.locked = true;
                    queue.push_back(Event::LockState {
                        instance: *instance,
                        state: LockState::Abandoned,
                    });
                }
            }
            Effect::KeepState { .. } => {
                // This is when the session manager of the next build is asked, once.
                let parts = self.machine.parts();
                assert!(
                    self.machine.between().is_some(),
                    "nobody could take over: {parts:?}"
                );
                queue.push_back(Event::StateKept);
            }
            Effect::Answer { ticket, answer } => {
                let first = self.answers.insert(*ticket, answer.clone());
                assert!(first.is_none(), "{ticket} was answered twice");
            }
            _ => {}
        }
    }

    /// What must hold at every moment, whatever happened.
    fn check(&self) {
        let compositors = self
            .alive
            .values()
            .filter(|p| p.role == Role::Compositor)
            .count();
        assert!(compositors <= 1, "two compositors at once");
        let mut names = HashSet::new();
        for process in self.alive.values() {
            assert!(names.insert(&process.name), "{} runs twice", process.name);
        }
        assert!(self.leaks.is_empty(), "{:?}", self.leaks);
        if let Some(next) = self.machine.next_deadline() {
            assert!(next > self.now, "it would wake up again and again");
        }
    }

    /// Lets time pass, and wakes the machine only when it asked for it. Returns how often.
    fn pass(&mut self, time: Duration) -> u32 {
        let end = self.now + time;
        let mut woken = 0;
        while let Some(next) = self.machine.next_deadline().filter(|next| *next <= end) {
            self.now = next;
            self.send(Event::Tick);
            woken += 1;
        }
        self.now = end;
        woken
    }

    fn ask(&mut self, request: Request) -> Ticket {
        self.ticket += 1;
        let ticket = self.ticket;
        self.send(Event::Ask { ticket, request });
        ticket
    }

    fn done(&self, ticket: Ticket) -> bool {
        matches!(self.answers.get(&ticket), Some(Ok(_)))
    }

    fn refusal(&self, ticket: Ticket) -> &Refusal {
        match self.answers.get(&ticket) {
            Some(Err(refusal)) => refusal,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn open(&mut self, app: &str) -> Ticket {
        self.ask(Request::Open {
            app: app.into(),
            files: Vec::new(),
            token: String::new(),
        })
    }

    fn replace(&mut self, plan: Plan) -> Ticket {
        self.ask(Request::Replace {
            plan: Arc::new(plan),
        })
    }

    fn instance(&self, name: &str) -> Instance {
        *self
            .alive
            .iter()
            .find(|(_, p)| p.name == name)
            .unwrap_or_else(|| panic!("{name} isn't running"))
            .0
    }

    fn runs(&self, name: &str) -> bool {
        self.alive.values().any(|p| p.name == name)
    }

    fn build_of(&self, name: &str) -> &str {
        &self.alive[&self.instance(name)].build
    }

    fn ends(&mut self, name: &str, exit: Exit) {
        let instance = self.instance(name);
        self.alive.remove(&instance);
        self.send(Event::Exited { instance, exit });
    }

    fn says(&mut self, state: LockState) {
        let instance = self.instance("compositor");
        self.send(Event::LockState { instance, state });
    }

    fn state(&self, name: &str) -> String {
        self.machine
            .parts()
            .into_iter()
            .find(|p| p.name == name)
            .map(|p| p.state)
            .unwrap_or_default()
    }

    fn signals(&self, signal: Signal) -> usize {
        self.log
            .iter()
            .filter(|e| matches!(e, Effect::Signal { signal: s, .. } if *s == signal))
            .count()
    }

    fn finished(&self) -> Option<(How, Option<String>)> {
        self.log.iter().find_map(|e| match e {
            Effect::Finished { how, error } => Some((*how, error.clone())),
            _ => None,
        })
    }

    fn notices(&self) -> Vec<String> {
        self.log
            .iter()
            .filter_map(|e| match e {
                Effect::Notice { title, text } => Some(format!("{title}: {text}")),
                _ => None,
            })
            .collect()
    }

    fn count(&self, what: &Effect) -> usize {
        self.log.iter().filter(|e| *e == what).count()
    }
}

const CRASH: Exit = Exit::Signal(11);
const SECOND: Duration = Duration::from_secs(1);

// ---- Starting ----

#[test]
fn parts_start_in_order_and_only_what_is_needed() {
    let world = World::new(desktop("a"));
    assert_eq!(
        world.started,
        [
            "a/profile-service",
            "a/app-proxy",
            "a/compositor",
            "a/taskbar"
        ]
    );
    assert_eq!(world.count(&Effect::Startup), 1);
    assert_eq!(world.state("lock"), "stopped");
    assert_eq!(
        world.state("explorer"),
        "",
        "an app that isn't open isn't listed"
    );
}

#[test]
fn nothing_starts_before_the_compositor_is_ready() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Hangs)]);
    assert_eq!(world.machine.running_compositor(), None);
    assert!(!world.runs("taskbar"));
    assert_eq!(world.count(&Effect::Startup), 0);
    world.open("explorer");
    assert!(!world.runs("explorer"));
    let instance = world.instance("compositor");
    world.send(Event::Ready {
        instance,
        x11: Some(":1".into()),
    });
    assert!(world.runs("taskbar") && world.runs("explorer"));
    assert_eq!(world.machine.running_compositor(), Some(instance));
    assert!(world.log.contains(&Effect::CompositorUp {
        x11: Some(":1".into())
    }));
}

#[test]
fn at_rest_nothing_wakes_it_up() {
    let mut world = World::new(desktop("a"));
    assert_eq!(world.machine.next_deadline(), None);
    assert_eq!(world.pass(Duration::from_secs(86_400)), 0);
}

#[test]
fn a_part_that_gives_up_doesnt_hold_up_the_others() {
    let mut world = World::with(desktop("a"), &[("a", "profile-service", Does::Crashes)]);
    world.pass(Duration::from_secs(5));
    assert_eq!(world.state("profile-service"), "failed");
    assert!(world.runs("taskbar"));
    assert_eq!(world.count(&Effect::Startup), 1);
    assert!(world.notices()[0].contains("profile-service"));
}

// ---- Starting again ----

#[test]
fn a_part_that_stops_is_started_again_at_once() {
    let mut world = World::new(desktop("a"));
    for exit in [CRASH, Exit::Code(1), Exit::Code(0)] {
        world.pass(STEADY);
        world.ends("taskbar", exit);
        assert!(world.runs("taskbar"), "after {exit:?}");
    }
    assert_eq!(
        world
            .machine
            .parts()
            .iter()
            .find(|p| p.name == "taskbar")
            .unwrap()
            .restarts,
        3
    );
}

#[test]
fn the_third_failure_in_a_row_is_the_last() {
    let mut world = World::new(desktop("a"));
    world.ends("taskbar", CRASH);
    assert!(world.runs("taskbar"));
    world.ends("taskbar", CRASH);
    assert!(!world.runs("taskbar"), "the second time, it waits a moment");
    assert_eq!(world.state("taskbar"), "starting");
    world.pass(SECOND);
    assert!(world.runs("taskbar"));
    world.ends("taskbar", CRASH);
    world.pass(Duration::from_secs(3600));
    assert_eq!(world.state("taskbar"), "failed");
    assert_eq!(world.notices().len(), 1);
    assert_eq!(world.machine.next_deadline(), None, "nobody keeps trying");

    // The owner can still start it.
    let ticket = world.ask(Request::Restart {
        part: "taskbar".into(),
    });
    assert!(world.done(ticket) && world.runs("taskbar"));
}

#[test]
fn a_part_that_hangs_at_the_start_counts_too() {
    let mut world = World::with(desktop("a"), &[("a", "profile-service", Does::Hangs)]);
    world.pass(Duration::from_secs(120));
    assert_eq!(world.state("profile-service"), "failed");
    assert!(world.notices()[0].contains("wasn't ready after 10 seconds"));
}

#[test]
fn a_crash_every_minute_never_adds_up() {
    let mut world = World::new(desktop("a"));
    for _ in 0..50 {
        world.pass(Duration::from_secs(60));
        world.ends("taskbar", CRASH);
        assert!(world.runs("taskbar"));
    }
}

#[test]
fn a_closed_app_stays_closed_and_a_crashed_one_comes_back() {
    let mut world = World::new(desktop("a"));
    let ticket = world.open("explorer");
    assert!(matches!(world.answers[&ticket], Ok(Answer::Pid(_))));
    world.pass(SECOND);
    world.ends("explorer", CRASH);
    assert!(world.runs("explorer"));
    world.ends("explorer", Exit::Code(0));
    assert!(!world.runs("explorer"));
    world.ends("compositor", CRASH);
    assert!(
        world.runs("explorer"),
        "it ended together with its compositor"
    );
    world.pass(STEADY);
    world.ends("explorer", Exit::Signal(15));
    world.pass(STEADY);
    world.ends("compositor", CRASH);
    assert!(!world.runs("explorer"), "it was closed long before");
}

#[test]
fn an_app_that_somebody_ends_stays_closed() {
    let mut world = World::new(desktop("a"));
    let ticket = world.open("explorer");
    let Ok(Answer::Pid(pid)) = world.answers[&ticket] else {
        panic!("it isn't open");
    };
    let ticket = world.ask(Request::End { pid });
    assert!(world.done(ticket));
    assert!(world.signals(Signal::Kill) > 0);
    world.pass(STEADY);
    assert!(!world.runs("explorer"));
    // It can be opened again.
    world.open("explorer");
    assert!(world.runs("explorer"));
}

#[test]
fn restarting_waits_for_the_new_process() {
    let mut world = World::new(desktop("a"));
    let before = world.instance("taskbar");
    let ticket = world.ask(Request::Restart {
        part: "taskbar".into(),
    });
    assert!(world.done(ticket));
    assert_ne!(world.instance("taskbar"), before);
    for (part, code) in [
        ("nothing", Code::NotFound),
        ("explorer", Code::NotFound),
        ("lock", Code::Refused),
        ("app-proxy", Code::Refused),
    ] {
        let ticket = world.ask(Request::Restart { part: part.into() });
        assert_eq!(world.refusal(ticket).code, code, "{part}");
    }
}

#[test]
fn a_stubborn_part_is_ended_by_force() {
    let mut world = World::with(desktop("a"), &[("a", "taskbar", Does::Stubborn)]);
    let ticket = world.ask(Request::Restart {
        part: "taskbar".into(),
    });
    assert!(!world.done(ticket));
    assert_eq!(world.signals(Signal::Kill), 0);
    world.pass(Duration::from_secs(10));
    assert_eq!(world.signals(Signal::Kill), 1);
    assert!(world.done(ticket));
}

// ---- The compositor ----

#[test]
fn a_crashed_compositor_comes_back_with_everything() {
    let mut world = World::new(desktop("a"));
    world.open("explorer");
    let proxy = world.instance("app-proxy");
    world.pass(STEADY);
    // Its clients notice the end first, and leave as they are meant to.
    let compositor = world.instance("compositor");
    world.alive.remove(&compositor);
    world.ends("explorer", Exit::Code(0));
    world.ends("taskbar", Exit::Code(0));
    world.send(Event::Exited {
        instance: compositor,
        exit: CRASH,
    });
    for name in ["compositor", "taskbar", "explorer"] {
        assert!(world.runs(name), "{name}");
    }
    assert_eq!(world.instance("app-proxy"), proxy);
    assert_eq!(world.finished(), None);
}

#[test]
fn a_compositor_that_cant_run_ends_the_session() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Crashes)]);
    world.pass(SECOND * 2);
    let without_state: Vec<_> = world
        .log
        .iter()
        .filter_map(|e| match e {
            Effect::Start(s) if s.part.role == Role::Compositor => Some(s.without_state),
            _ => None,
        })
        .collect();
    assert_eq!(
        without_state,
        [false, false, true],
        "the last try is without the saved state"
    );
    let (how, error) = world.finished().unwrap();
    assert_eq!(how, How::SignOut);
    assert!(error.unwrap().contains("3 times in a row"));
    assert!(world.alive.is_empty());
}

#[test]
fn its_last_words_reach_the_owner() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Hangs)]);
    for _ in 0..3 {
        let instance = world.instance("compositor");
        world.send(Event::GivesUp {
            instance,
            text: "No display is connected.".into(),
        });
        world.ends("compositor", Exit::Code(1));
        world.pass(SECOND);
    }
    let error = world.finished().unwrap().1.unwrap();
    assert!(error.ends_with("No display is connected."), "{error}");
}

// ---- Replacing ----

#[test]
fn a_new_desktop_takes_over_and_the_proxy_stays() {
    let mut world = World::new(desktop("a"));
    world.open("explorer");
    let proxy = world.instance("app-proxy");
    world.started.clear();
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket));
    assert_eq!(
        world.started,
        [
            "b/profile-service",
            "b/compositor",
            "b/taskbar",
            "b/explorer"
        ]
    );
    assert_eq!(world.instance("app-proxy"), proxy);
    assert!(
        world
            .log
            .contains(&Effect::BuildChanged("/nix/store/b".into()))
    );
    assert_eq!(world.count(&Effect::Startup), 1, "startup entries run once");

    // If the proxy stops from now on, it is the new one that starts.
    world.ends("app-proxy", CRASH);
    world.pass(SECOND);
    assert_eq!(world.build_of("app-proxy"), "b");
}

/// The desktop of a version in which Explorer was called Files.
fn earlier(build: &str) -> Plan {
    let mut plan = desktop(build);
    for part in &mut plan.parts {
        if part.name == "explorer" {
            Arc::make_mut(part).name = "files".into();
        }
    }
    plan
}

#[test]
fn an_open_app_stays_open_when_it_gets_another_name() {
    let mut world = World::new(earlier("a"));
    world.open("files");
    world.replace(desktop("b"));
    assert!(world.runs("explorer"));
    world.replace(earlier("c"));
    assert!(world.runs("files"));
    // Programs that were started before the update still say the earlier name.
    world.replace(desktop("d"));
    world.open("files");
    assert!(world.log.iter().any(|effect| matches!(
        effect,
        Effect::Show { app, .. } if app == "explorer"
    )));
}

#[test]
fn a_proxy_that_can_makes_room_for_the_next_one_and_keeps_its_apps() {
    let mut world = World::new(desktop("a"));
    let old = world.instance("app-proxy");
    world.send(Event::CanRetire { instance: old });
    let another = |build: &str| {
        let mut plan = desktop(build);
        for part in &mut plan.parts {
            let part = Arc::make_mut(part);
            part.file = plan.build.join(&part.name);
        }
        plan
    };
    let ticket = world.replace(another("b"));
    assert!(world.done(ticket));
    let new = world.instance("app-proxy");
    assert!(new != old && world.alive.contains_key(&old));
    // The same program again stays the only one for new apps.
    let mut same = another("b");
    same.build = "/nix/store/c".into();
    world.send(Event::CanRetire { instance: new });
    world.replace(same);
    assert_eq!(world.instance("app-proxy"), new);

    // Its last app has gone. Nobody starts it again.
    let before = world.started.len();
    world.alive.remove(&old);
    world.send(Event::Exited {
        instance: old,
        exit: Exit::Code(0),
    });
    assert_eq!(world.started.len(), before);
    assert_eq!(
        world
            .machine
            .runs()
            .filter(|(run, _)| run.instance == old)
            .count(),
        0
    );
}

#[test]
fn services_stop_last_and_the_compositor_after_its_clients() {
    let mut world = World::new(desktop("a"));
    world.open("explorer");
    let of: BTreeMap<Instance, String> = world
        .alive
        .iter()
        .map(|(i, p)| (*i, p.name.clone()))
        .collect();
    world.log.clear();
    world.replace(desktop("b"));
    let order: Vec<_> = world
        .log
        .iter()
        .filter_map(|e| match e {
            Effect::Signal { instance, .. } => of.get(instance).cloned(),
            _ => None,
        })
        .collect();
    let at = |name: &str| order.iter().position(|n| n == name).unwrap();
    assert!(at("explorer") < at("compositor") && at("taskbar") < at("compositor"));
    assert!(at("compositor") < at("profile-service"));
    let kept = world
        .log
        .iter()
        .position(|e| matches!(e, Effect::KeepState { going_back: false }))
        .unwrap();
    let new = world
        .log
        .iter()
        .position(|e| matches!(e, Effect::Start(_)))
        .unwrap();
    assert!(
        kept < new,
        "state is copied before another build touches it"
    );
}

#[test]
fn folder_app_edits_wait_for_the_next_open_and_can_go_back() {
    let build = |name: &str| {
        let mut plan = desktop(name);
        plan.folder_base = Some("/nix/store/shared".into());
        let mut app = part("calculator", Role::App, &["compositor"]);
        app.file = plan.build.join("bin/doma-calculator");
        plan.parts.push(Arc::new(app));
        plan
    };
    let mut world = World::new(build("a"));
    world.open("calculator");
    let compositor = world.instance("compositor");
    let app = world.instance("calculator");
    let ticket = world.replace(build("b"));
    assert!(world.done(ticket));
    assert_eq!(world.instance("calculator"), app);
    world.ends("calculator", Exit::Code(0));
    world.open("calculator");
    assert_eq!(world.build_of("calculator"), "b");
    world.ends("calculator", Exit::Code(0));
    world.replace(build("a"));
    world.open("calculator");
    assert_eq!(world.build_of("calculator"), "a");
    for name in ["b", "a", "b", "a"] {
        let ticket = world.replace(build(name));
        assert!(world.done(ticket));
        assert_eq!(world.build_of("profile-service"), name);
    }
    assert!(world.notices().is_empty());
    assert_eq!(world.instance("compositor"), compositor);

    let mut other = build("c");
    other.folder_base = Some("/nix/store/new-libraries".into());
    assert!(!build("a").only_apps_changed(&other));
    let mut changed = build("d");
    Arc::make_mut(&mut changed.parts[2]).file = "/new/compositor".into();
    assert!(!build("a").only_apps_changed(&changed));
}

#[test]
fn the_same_build_again_does_nothing() {
    let mut world = World::new(desktop("a"));
    world.log.clear();
    let ticket = world.replace(desktop("a"));
    assert!(world.done(ticket));
    assert_eq!(world.log.len(), 1);
}

#[test]
fn a_new_compositor_that_doesnt_start_brings_the_previous_one_back() {
    for does in [Does::Crashes, Does::Hangs] {
        let mut world = World::with(desktop("a"), &[("b", "compositor", does)]);
        world.open("explorer");
        let ticket = world.replace(desktop("b"));
        world.pass(Duration::from_secs(30));
        for name in ["compositor", "taskbar", "explorer"] {
            assert_eq!(world.build_of(name), "a", "{does:?}");
        }
        assert!(world.refusal(ticket).text.contains("doesn't start"));
        assert_eq!(world.notices().len(), 1);
        assert!(world.log.contains(&Effect::KeepState { going_back: true }));
        assert_eq!(world.finished(), None);
        assert_eq!(world.pass(Duration::from_secs(3600)), 0);
        // One try is enough to know.
        let tries = world.started.iter().filter(|s| *s == "b/compositor");
        assert_eq!(tries.count(), 1);
    }
}

#[test]
fn a_build_that_fails_while_its_proxy_starts_leaves_nothing_behind() {
    let new = || {
        let mut plan = desktop("b");
        let proxy = plan.parts.iter_mut().find(|p| p.role == Role::Proxy);
        Arc::make_mut(proxy.unwrap()).file = "/bin/another-proxy".into();
        plan
    };
    let does = |proxy| {
        [
            ("b", "compositor", Does::Crashes),
            ("b", "app-proxy", proxy),
        ]
    };
    let (hangs, crashes) = (does(Does::Hangs), does(Does::Crashes));

    // It takes a moment longer than the compositor takes to fail. By then it may have apps, so nobody ends it.
    let mut world = World::with(desktop("a"), &hangs);
    let retires = |world: &mut World| {
        let instance = world.instance("app-proxy");
        world.send(Event::CanRetire { instance });
        instance
    };
    retires(&mut world);
    let ticket = world.replace(new());
    assert!(!world.runs("compositor") && !world.answers.contains_key(&ticket));
    // The proxy of the first build has closed its last app.
    world.ends("retired", Exit::Code(0));
    let instance = retires(&mut world);
    world.send(Event::Ready {
        instance,
        x11: None,
    });
    assert!(world.refusal(ticket).text.contains("doesn't start"));
    assert_eq!(world.build_of("compositor"), "a");
    assert_eq!(world.build_of("app-proxy"), "a");
    assert_eq!(world.instance("retired"), instance);

    // It never gets ready, or it can't run either.
    for does in [hangs, crashes] {
        let mut world = World::with(desktop("a"), &does);
        retires(&mut world);
        let ticket = world.replace(new());
        world.pass(Duration::from_secs(20));
        assert!(world.refusal(ticket).text.contains("doesn't start"));
        assert_eq!(world.build_of("compositor"), "a");
        assert_eq!(world.build_of("app-proxy"), "a");
        let tries = world.started.iter().filter(|s| *s == "b/app-proxy");
        assert_eq!(tries.count(), 1, "{:?}", world.started);
    }
}

#[test]
fn a_new_compositor_that_stops_soon_after_brings_the_previous_one_back() {
    let mut world = World::new(desktop("a"));
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket));
    world.pass(Duration::from_secs(9));
    world.ends("compositor", CRASH);
    assert_eq!(world.build_of("compositor"), "a");

    // Once it has stayed, a single crash is no reason to go back.
    let ticket = world.replace(desktop("c"));
    assert!(world.done(ticket));
    world.pass(TRIAL);
    world.ends("compositor", CRASH);
    assert_eq!(world.build_of("compositor"), "c");
    // But three in a row are.
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    assert_eq!(world.build_of("compositor"), "a");
}

#[test]
fn if_neither_build_runs_the_session_ends() {
    let mut world = World::with(desktop("a"), &[("b", "compositor", Does::Crashes)]);
    world.does.insert(
        ("a".into(), "compositor".into()),
        Does::Crashes, // from now on
    );
    let ticket = world.replace(desktop("b"));
    world.pass(Duration::from_secs(60));
    assert!(world.finished().unwrap().1.is_some());
    assert!(!world.done(ticket));
    let tries = |b: &str| {
        world
            .started
            .iter()
            .filter(|s| **s == format!("{b}/compositor"))
            .count()
    };
    assert_eq!((tries("a"), tries("b")), (1 + 3, 1));
}

#[test]
fn two_bad_builds_after_a_good_one_lead_back_to_the_good_one() {
    let mut world = World::with(desktop("a"), &[("c", "compositor", Does::Crashes)]);
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket));
    // Still on trial when the next one is asked for. From now on, it doesn't start either.
    world
        .does
        .insert(("b".into(), "compositor".into()), Does::Crashes);
    let ticket = world.replace(desktop("c"));
    world.pass(Duration::from_secs(30));
    assert!(!world.done(ticket));
    assert_eq!(world.build_of("compositor"), "a");
    assert_eq!(world.finished(), None);
}

#[test]
fn a_required_part_that_fails_brings_the_previous_desktop_back() {
    let mut new = desktop("b");
    let taskbar = new.parts.iter_mut().find(|p| p.name == "taskbar").unwrap();
    let taskbar = Arc::make_mut(taskbar);
    taskbar.required = true;
    taskbar.ready = ReadyWhen::Line;
    let mut world = World::with(desktop("a"), &[("b", "taskbar", Does::Crashes)]);
    let ticket = world.replace(new);
    world.pass(Duration::from_secs(5));
    assert_eq!(world.build_of("taskbar"), "a");
    assert!(world.refusal(ticket).text.contains("taskbar"));
}

#[test]
fn without_a_proxy_a_new_desktop_waits_for_the_next_sign_in() {
    let old = without(desktop("a"), "app-proxy");
    for (from, to) in [
        (old.clone(), desktop("b")),
        (desktop("a"), without(desktop("b"), "app-proxy")),
    ] {
        let mut world = World::new(from);
        let compositor = world.instance("compositor");
        let ticket = world.replace(to);
        let refusal = world.refusal(ticket);
        assert_eq!(refusal.code, Code::Refused);
        assert!(refusal.text.contains("next sign-in"));
        assert_eq!(world.instance("compositor"), compositor);
    }
    let mut world = World::new(old.clone());
    let ticket = world.ask(Request::Restart {
        part: "compositor".into(),
    });
    assert_eq!(world.refusal(ticket).code, Code::Refused);

    // On a virtual screen nobody has unsaved work.
    let mut world = World::new(old);
    world.machine.careful = false;
    let ticket = world.replace(without(desktop("b"), "app-proxy"));
    assert!(world.done(ticket));
    let ticket = world.ask(Request::Restart {
        part: "compositor".into(),
    });
    assert!(world.done(ticket));
}

#[test]
fn an_app_that_the_other_version_doesnt_have_is_left_out() {
    let mut world = World::new(desktop("a"));
    world.open("settings");
    world.open("explorer");
    let ticket = world.replace(without(desktop("b"), "settings"));
    assert!(world.done(ticket));
    assert!(world.runs("explorer") && !world.runs("settings"));

    // Back again, it has the same windows as before.
    world.pass(TRIAL);
    let ticket = world.replace(desktop("a"));
    assert!(world.done(ticket));
    assert!(world.runs("explorer") && world.runs("settings"));

    let mut world = World::with(desktop("a"), &[("b", "compositor", Does::Crashes)]);
    world.open("settings");
    world.replace(without(desktop("b"), "settings"));
    world.pass(SECOND);
    assert_eq!(world.build_of("settings"), "a");
}

#[test]
fn requests_in_the_middle_of_a_replacement() {
    let mut world = World::with(desktop("a"), &[("b", "compositor", Does::Hangs)]);
    let first = world.replace(desktop("b"));
    let second = world.replace(desktop("c"));
    assert_eq!(world.refusal(second).code, Code::Busy);
    let restart = world.ask(Request::Restart {
        part: "taskbar".into(),
    });
    assert_eq!(world.refusal(restart).code, Code::Busy);
    let open = world.open("explorer");
    assert!(
        !world.answers.contains_key(&open),
        "it opens a little later"
    );
    let instance = world.instance("compositor");
    world.send(Event::Ready {
        instance,
        x11: None,
    });
    assert!(world.done(first) && world.done(open) && world.runs("explorer"));

    let mut world = World::with(desktop("a"), &[("b", "compositor", Does::Hangs)]);
    let replace = world.replace(desktop("b"));
    let leave = world.ask(Request::Leave {
        how: How::SignOut,
        anyway: false,
    });
    world.pass(Duration::from_secs(30));
    assert!(world.done(leave));
    assert_eq!(world.refusal(replace).code, Code::Busy);
    assert_eq!(world.finished(), Some((How::SignOut, None)));
}

// ---- Locked ----

#[test]
fn locking_covers_first_and_starts_the_lock_screen() {
    let mut world = World::new(desktop("a"));
    let ticket = world.ask(Request::Lock);
    assert!(world.done(ticket) && world.machine.locked() && world.runs("lock"));
    assert_eq!(world.count(&Effect::LockedChanged(true)), 1);
    assert!(
        world
            .log
            .iter()
            .any(|e| matches!(e, Effect::LockScreen { .. }))
    );
    world.says(LockState::Locked);
    world.says(LockState::Open);
    assert!(!world.machine.locked() && !world.runs("lock"));
    assert_eq!(world.count(&Effect::LockedChanged(false)), 1);
}

#[test]
fn a_picture_runs_the_lock_screen_and_locks_nothing() {
    let mut world = World::new(desktop("a"));
    world.says(LockState::Picture);
    assert!(world.runs("lock") && !world.machine.locked());
    assert_eq!(world.count(&Effect::IdleChanged(true)), 1);
    // Somebody comes back in time.
    world.says(LockState::Open);
    assert!(!world.runs("lock") && !world.machine.locked());
    assert_eq!(world.count(&Effect::LockedChanged(true)), 0);
    assert_eq!(world.count(&Effect::IdleChanged(false)), 1);
    // And the next time too late.
    world.says(LockState::Picture);
    world.says(LockState::Locked);
    assert!(world.runs("lock") && world.machine.locked());
    assert_eq!(world.count(&Effect::LockedChanged(true)), 1);
    assert_eq!(world.started.iter().filter(|s| *s == "a/lock").count(), 2);
}

#[test]
fn behind_a_picture_the_session_can_be_locked_and_can_sleep() {
    let mut world = World::new(desktop("a"));
    world.says(LockState::Picture);
    world.send(Event::SleepComing);
    assert!(world.machine.locked());
    assert_eq!(world.count(&Effect::SleepMayGo), 1);
    // The picture was on its way when it was asked to lock.
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Deaf)]);
    let lock = world.ask(Request::Lock);
    world.says(LockState::Picture);
    assert!(world.machine.locked() && !world.done(lock));
    world.says(LockState::Covered);
    assert!(world.done(lock));
}

/// Nobody knows how long nobody was there, so whatever goes wrong behind a picture ends locked.
#[test]
fn a_crash_behind_a_picture_never_opens_the_session() {
    let mut world = World::new(desktop("a"));
    world.says(LockState::Picture);
    world.ends("lock", CRASH);
    world.pass(SECOND);
    assert!(world.runs("lock") && !world.machine.locked());
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    assert!(world.runs("lock") && world.machine.locked());
    assert!(world.alive[&world.instance("compositor")].locked);

    let mut world = World::new(desktop("a"));
    world.says(LockState::Picture);
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket) && world.machine.locked());
    assert!(world.alive[&world.instance("compositor")].locked);
}

/// Whoever has turned the password off gets back in with a key, whatever happened behind the picture.
#[test]
fn without_a_password_a_crash_behind_a_picture_locks_nothing() {
    let mut world = World::new(desktop("a"));
    world.machine.lock_with_sleep(false);
    world.says(LockState::Picture);
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    assert!(world.runs("compositor") && !world.machine.locked());
    // A session that somebody has locked stays so.
    world.ask(Request::Lock);
    world.says(LockState::Locked);
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    assert!(world.runs("lock") && world.machine.locked());
}

/// The compositor has noticed. Nobody could get in, and it wouldn't hear anything else.
#[test]
fn a_lock_screen_that_hangs_is_replaced() {
    let mut world = World::with(desktop("a"), &[("a", "lock", Does::Stubborn)]);
    world.says(LockState::Covered);
    let first = world.instance("lock");
    let pid = |instance: Instance| 1000 + instance as u32;
    world.send(Event::LockScreenStuck { pid: 1 });
    world.send(Event::LockScreenStuck {
        pid: pid(world.instance("taskbar")),
    });
    assert_eq!(world.instance("lock"), first, "that was somebody else");
    world.send(Event::LockScreenStuck { pid: pid(first) });
    assert_eq!(world.signals(Signal::Kill), 1);
    world.pass(SECOND);
    assert!(world.runs("lock") && world.instance("lock") != first);
    assert!(world.machine.locked());
    // The news about the one before came late.
    world.send(Event::LockScreenStuck { pid: pid(first) });
    assert!(world.runs("lock"));
}

#[test]
fn a_lock_screen_that_ends_just_before_the_news_isnt_started_again() {
    let mut world = World::new(desktop("a"));
    world.ask(Request::Lock);
    world.says(LockState::Locked);
    world.ends("lock", Exit::Code(0));
    world.pass(Duration::from_millis(200));
    world.says(LockState::Open);
    world.pass(Duration::from_secs(60));
    assert!(!world.machine.locked() && !world.runs("lock"));
    assert_eq!(world.started.iter().filter(|s| *s == "a/lock").count(), 1);
}

#[test]
fn a_locked_session_stays_locked_through_every_change() {
    let mut world = World::with(
        desktop("a"),
        &[
            ("bad", "compositor", Does::Crashes),
            ("open", "compositor", Does::Uncovers),
        ],
    );
    world.ask(Request::Lock);
    world.says(LockState::Locked);
    let check = |world: &World, step: &str| {
        assert!(world.machine.locked(), "{step}");
        assert!(world.alive[&world.instance("compositor")].locked, "{step}");
        assert!(world.runs("lock"), "{step}");
    };
    world.ends("lock", CRASH);
    world.says(LockState::Abandoned);
    world.pass(SECOND);
    check(&world, "the lock screen crashed");
    world.ends("compositor", CRASH);
    world.pass(SECOND);
    check(&world, "the compositor crashed");
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket));
    check(&world, "a new desktop");
    let ticket = world.replace(desktop("bad"));
    world.pass(SECOND);
    assert!(!world.done(ticket));
    check(&world, "a new desktop that doesn't start");
    let ticket = world.replace(desktop("open"));
    world.pass(SECOND);
    assert!(
        world
            .refusal(ticket)
            .text
            .contains("although the screen was locked")
    );
    check(&world, "a new desktop that shows windows");
    assert_eq!(world.count(&Effect::LockedChanged(false)), 0);
}

#[test]
fn locked_in_the_middle_of_a_replacement() {
    let mut world = World::with(desktop("a"), &[("b", "compositor", Does::Hangs)]);
    let replace = world.replace(desktop("b"));
    let lock = world.ask(Request::Lock);
    assert!(!world.done(lock), "it hasn't covered yet");
    // The state it began with was on its way already.
    world.says(LockState::Open);
    assert!(world.machine.locked());
    world.says(LockState::Covered);
    assert!(world.done(lock));
    let instance = world.instance("compositor");
    world.send(Event::Ready {
        instance,
        x11: None,
    });
    assert!(world.done(replace) && world.runs("lock"));
}

#[test]
fn a_ready_line_alone_doesnt_prove_that_it_is_covered() {
    let mut world = World::new(desktop("a"));
    world.ask(Request::Lock);
    world
        .does
        .insert(("a".into(), "compositor".into()), Does::Hangs);
    world.pass(STEADY);
    world.ends("compositor", CRASH);
    let instance = world.instance("compositor");
    world.send(Event::Ready {
        instance,
        x11: Some(":2".into()),
    });
    assert_eq!(world.state("compositor"), "starting");
    world.says(LockState::Abandoned);
    assert_eq!(world.state("compositor"), "running");
    assert!(world.log.contains(&Effect::CompositorUp {
        x11: Some(":2".into())
    }));
}

#[test]
fn a_compositor_that_doesnt_cover_in_time_is_replaced_by_one_that_does() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Deaf)]);
    let first = world.instance("compositor");
    let ticket = world.ask(Request::Lock);
    world.pass(Duration::from_secs(4));
    assert!(!world.answers.contains_key(&ticket));
    world.pass(SECOND);
    assert!(world.done(ticket));
    let second = world.instance("compositor");
    assert_ne!(first, second);
    assert!(world.alive[&second].locked);
}

#[test]
fn the_lock_screen_is_started_as_often_as_it_takes_but_not_in_a_frenzy() {
    let mut world = World::with(desktop("a"), &[("a", "lock", Does::Crashes)]);
    world.ask(Request::Lock);
    let tries = |w: &World| w.started.iter().filter(|s| *s == "a/lock").count();
    world.pass(Duration::from_secs(60));
    let after_a_minute = tries(&world);
    assert!((5..=10).contains(&after_a_minute), "{after_a_minute}");
    world.pass(Duration::from_secs(3600));
    assert!(tries(&world) > after_a_minute + 100);
    assert!(world.machine.locked());
}

#[test]
fn nothing_is_locked_that_couldnt_be_unlocked() {
    let mut world = World::new(without(desktop("a"), "lock"));
    let ticket = world.ask(Request::Lock);
    assert_eq!(world.refusal(ticket).code, Code::Unavailable);
    world.send(Event::LockNow);
    assert!(!world.machine.locked());

    let mut world = World::new(desktop("a"));
    world.ask(Request::Lock);
    let ticket = world.replace(without(desktop("b"), "lock"));
    assert!(world.refusal(ticket).text.contains("no lock screen"));

    // Locked while the new one is on trial, and the previous one couldn't unlock: the greeter can.
    let mut world = World::new(without(desktop("a"), "lock"));
    let ticket = world.replace(desktop("b"));
    assert!(world.done(ticket));
    let lock = world.ask(Request::Lock);
    assert!(world.done(lock));
    world.ends("compositor", CRASH);
    assert!(world.finished().is_some());
    assert!(!world.started[5..].contains(&"a/compositor".to_string()));
}

#[test]
fn the_compositor_can_cover_by_itself() {
    let mut world = World::new(desktop("a"));
    world.says(LockState::Covered);
    assert!(world.machine.locked() && world.runs("lock"));
    // A state that only a newer compositor knows isn't open.
    world.says(LockState::Other);
    assert!(world.machine.locked());
}

// ---- Leaving ----

#[test]
fn sleep_waits_until_the_session_is_covered() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Deaf)]);
    let ticket = world.ask(Request::Leave {
        how: How::Sleep,
        anyway: false,
    });
    let sleep = Effect::Sleep { ticket };
    assert!(!world.machine.locked(), "logind is asked first");
    world.send(Event::MayLeave {
        ticket,
        how: How::Sleep,
        answer: Ok(()),
    });
    world.send(Event::SleepComing);
    assert_eq!(world.count(&sleep) + world.count(&Effect::SleepMayGo), 0);
    world.says(LockState::Covered);
    assert_eq!(world.count(&sleep), 1);
    assert_eq!(world.count(&Effect::SleepMayGo), 1);
    // The next time it is covered already.
    world.send(Event::SleepComing);
    assert_eq!(world.count(&Effect::SleepMayGo), 2);

    // Without a lock screen, the computer still sleeps.
    let mut world = World::new(without(desktop("a"), "lock"));
    world.send(Event::SleepComing);
    assert_eq!(world.count(&Effect::SleepMayGo), 1);
}

/// The owner has turned the password off. Whoever asks for the lock still gets it, and it outlives sleeping.
#[test]
fn without_a_password_sleeping_locks_nothing() {
    let mut world = World::with(desktop("a"), &[("a", "compositor", Does::Deaf)]);
    world.machine.lock_with_sleep(false);
    let how = How::Sleep;
    let ticket = world.ask(Request::Leave { how, anyway: false });
    let answer = Ok(());
    world.send(Event::MayLeave {
        ticket,
        how,
        answer,
    });
    assert_eq!(world.count(&Effect::Sleep { ticket }), 1);
    world.send(Event::SleepComing);
    assert_eq!(world.count(&Effect::SleepMayGo), 1);
    assert!(!world.machine.locked());

    // As fast as somebody closes the lid after `Super+L`.
    world.ask(Request::Lock);
    world.send(Event::SleepComing);
    assert_eq!(world.count(&Effect::SleepMayGo), 1);
    world.says(LockState::Covered);
    assert_eq!(world.count(&Effect::SleepMayGo), 2);
    assert!(world.machine.locked());
}

#[test]
fn leaving_stops_everything_once_and_ends() {
    let mut world = World::with(desktop("a"), &[("a", "explorer", Does::Stubborn)]);
    world.open("explorer");
    let ticket = world.ask(Request::Leave {
        how: How::SignOut,
        anyway: false,
    });
    assert!(world.done(ticket));
    assert!(
        world.runs("compositor"),
        "it stays until Explorer has saved"
    );
    let late = world.open("settings");
    assert_eq!(world.refusal(late).code, Code::Busy);
    world.pass(Duration::from_secs(20));
    assert_eq!(world.finished(), Some((How::SignOut, None)));
    assert!(world.alive.is_empty());
    assert_eq!(world.count(&Effect::Ending { asked: true }), 1);
    assert_eq!(world.machine.next_deadline(), None);
    let late = world.ask(Request::Lock);
    assert_eq!(world.refusal(late).code, Code::Busy);
}

#[test]
fn a_shutdown_that_logind_refuses_changes_nothing() {
    let mut world = World::new(desktop("a"));
    let ticket = world.ask(Request::Leave {
        how: How::ShutDown,
        anyway: false,
    });
    assert!(world.runs("taskbar"));
    let no = Refusal::new(Code::Refused, "Backup is still running.");
    world.send(Event::MayLeave {
        ticket,
        how: How::ShutDown,
        answer: Err(no.clone()),
    });
    assert_eq!(world.refusal(ticket), &no);
    assert!(world.runs("taskbar") && world.finished().is_none());

    let ticket = world.ask(Request::Leave {
        how: How::ShutDown,
        anyway: true,
    });
    world.send(Event::MayLeave {
        ticket,
        how: How::ShutDown,
        answer: Ok(()),
    });
    assert!(world.done(ticket));
    assert_eq!(world.finished(), Some((How::ShutDown, None)));
}

#[test]
fn signing_out_can_still_become_a_shutdown() {
    let mut world = World::with(desktop("a"), &[("a", "taskbar", Does::Stubborn)]);
    world.send(Event::EndNow);
    world.ask(Request::Leave {
        how: How::ShutDown,
        anyway: false,
    });
    world.send(Event::EndNow);
    world.pass(Duration::from_secs(20));
    assert_eq!(world.finished(), Some((How::ShutDown, None)));
}

#[test]
fn the_greeter_ends_its_session_by_ending() {
    let plan = Plan {
        build: "/nix/store/a".into(),
        folder_base: None,
        parts: [
            part("compositor", Role::Compositor, &[]),
            part("greeter", Role::Greeter, &["compositor"]),
        ]
        .into_iter()
        .map(Arc::new)
        .collect(),
    };
    let mut world = World::new(plan.clone());
    world.ends("greeter", CRASH);
    assert!(world.runs("greeter"));
    world.ends("greeter", Exit::Code(0));
    assert_eq!(world.finished(), Some((How::SignOut, None)));

    let mut world = World::with(plan, &[("a", "greeter", Does::Crashes)]);
    world.pass(Duration::from_secs(5));
    assert!(world.finished().unwrap().1.unwrap().contains("sign-in"));
}

// ---- Apps ----

#[test]
fn an_app_that_runs_is_shown_and_others_are_launched() {
    let mut world = World::new(desktop("a"));
    world.open("explorer");
    let ticket = world.ask(Request::Open {
        app: "explorer".into(),
        files: vec!["~/Projects".into()],
        token: "t".into(),
    });
    let pid = world.instance("explorer") as u32 + 1000;
    assert!(world.log.contains(&Effect::Show {
        app: "explorer".into(),
        pid,
        files: vec!["~/Projects".into()],
        token: "t".into(),
        ticket,
    }));
    // It has just been closed: then it starts with these files.
    world.ends("explorer", Exit::Code(0));
    let ticket = world.ask(Request::Open {
        app: "explorer".into(),
        files: vec!["~/Projects".into()],
        token: "t".into(),
    });
    assert!(world.done(ticket));

    let ticket = world.open("firefox");
    assert!(world.log.contains(&Effect::Launch {
        app: "firefox".into(),
        files: Vec::new(),
        token: String::new(),
        ticket,
    }));
    // A part of the desktop isn't an app.
    world.open("compositor");
    assert!(matches!(world.log.last(), Some(Effect::Launch { app, .. }) if app == "compositor"));
}

#[test]
fn late_events_of_a_dead_process_change_nothing() {
    let mut world = World::new(desktop("a"));
    let old = world.instance("compositor");
    world.pass(STEADY);
    world.ends("compositor", CRASH);
    world.ask(Request::Lock);
    world.log.clear();
    for event in [
        Event::LockState {
            instance: old,
            state: LockState::Open,
        },
        Event::Ready {
            instance: old,
            x11: None,
        },
        Event::Exited {
            instance: old,
            exit: CRASH,
        },
        Event::Spawned {
            instance: old,
            pid: 1,
        },
        Event::StateKept,
    ] {
        world.send(event);
    }
    assert!(world.log.is_empty(), "{:?}", world.log);
    assert!(world.machine.locked());
}

/// Anything, in any order. [`World::check`] looks after every event, and in the end the session can always be left.
#[test]
fn whatever_happens_it_stays_in_order() {
    for seed in 1..=3000u64 {
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut pick = move |n: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % n
        };
        let mut world = World::new(desktop("a"));
        let kinds = [
            Does::Hangs,
            Does::Crashes,
            Does::Stubborn,
            Does::Uncovers,
            Does::Deaf,
        ];
        for build in ["a", "b", "c"] {
            for part in ["compositor", "taskbar", "lock", "explorer", "app-proxy"] {
                if pick(4) == 0 {
                    let does = kinds[pick(5) as usize];
                    world.does.insert((build.into(), part.into()), does);
                }
            }
        }
        for _ in 0..60 {
            let names = ["compositor", "taskbar", "lock", "explorer", "app-proxy"];
            let name = names[pick(5) as usize];
            match pick(12) {
                0 | 1 if world.runs(name) => {
                    let exit = [CRASH, Exit::Code(0), Exit::Code(1)][pick(3) as usize];
                    world.ends(name, exit);
                }
                2 => {
                    world.ask(Request::Lock);
                }
                3 if world.runs("compositor") => {
                    let locked = world.machine.locked();
                    let states = [LockState::Open, LockState::Covered, LockState::Locked];
                    let state = states[pick(3) as usize];
                    let instance = world.instance("compositor");
                    let was = world.machine.lock.unproven || world.machine.lock.asked.is_some();
                    world.send(Event::LockState { instance, state });
                    if locked && was {
                        assert!(world.machine.locked(), "seed {seed}: opened without proof");
                    }
                }
                4 => {
                    let mut plan = desktop(["a", "b", "c"][pick(3) as usize]);
                    if pick(4) == 0 {
                        plan = without(plan, "lock");
                    }
                    world.replace(plan);
                }
                5 => {
                    world.open("explorer");
                }
                6 => {
                    world.ask(Request::Restart { part: name.into() });
                }
                7 => {
                    world.send(Event::SleepComing);
                }
                8 if world.runs("compositor") => {
                    let instance = world.instance("compositor");
                    world.send(Event::Ready {
                        instance,
                        x11: None,
                    });
                }
                9 | 10 => {
                    world.pass(Duration::from_millis(pick(4000)));
                }
                _ => {
                    world.pass(Duration::from_secs(pick(30)));
                }
            }
        }
        world.ask(Request::Leave {
            how: How::SignOut,
            anyway: false,
        });
        world.pass(Duration::from_secs(120));
        assert!(world.finished().is_some(), "seed {seed}: it never ended");
        assert!(world.alive.is_empty(), "seed {seed}");
        for ticket in 1..=world.ticket {
            let later = world.log.iter().any(|e| match e {
                Effect::Show { ticket: t, .. } | Effect::Launch { ticket: t, .. } => *t == ticket,
                _ => false,
            });
            assert!(
                later || world.answers.contains_key(&ticket),
                "seed {seed}: nobody answered {ticket}"
            );
        }
    }
}
