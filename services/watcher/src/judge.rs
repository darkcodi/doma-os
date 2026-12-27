//! What counts as stuck.

use std::path::Path;
use std::time::{Duration, Instant};

use doma_bus::types::Sign;

/// Between two closer looks.
pub const EVERY: Duration = Duration::from_secs(15);
/// The same if there is no hurry.
const RARELY: Duration = Duration::from_secs(60);
/// So long one that doesn't answer has to be busy without a pause.
const SILENT_FOR: Duration = Duration::from_secs(90);
/// So long one without a window. Nobody can ask it whether it is stuck, so this is about something that never ends.
const BUSY_FOR: Duration = Duration::from_secs(600);

/// What compiles, links or packs is busy because somebody wants that.
const BUILDS: [&str; 26] = [
    "ar", "as", "bazel", "cargo", "cc", "cc1", "cc1plus", "clang", "clang++", "cmake", "collect2",
    "g++", "gcc", "go", "java", "javac", "ld", "ld.lld", "lld", "make", "mold", "ninja", "nix",
    "rustc", "tsc", "zig",
];

pub fn is_build(program: &str) -> bool {
    BUILDS.contains(&program)
}

/// How a process is at one moment.
#[derive(Debug, Clone)]
pub struct Look {
    pub at: Instant,
    pub threads: Vec<Thread>,
    /// Bytes that it has read and written so far. `None` if it doesn't let anybody know.
    pub moved: Option<u64>,
    pub memory: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Thread {
    pub id: i32,
    /// The time that it had of the processors, in nanoseconds.
    pub used: u64,
    /// How often it has stopped by itself to wait for something.
    pub waits: u64,
    pub runs: bool,
}

impl Look {
    /// `None` if the process has gone.
    pub fn at(proc: &Path, pid: i32, memory: u64) -> Option<Look> {
        let threads = doma_processes::threads(proc, pid);
        let threads: Vec<Thread> = threads
            .iter()
            .map(|thread| Thread {
                id: thread.id,
                used: thread.used,
                waits: thread.waits,
                runs: thread.state == 'R',
            })
            .collect();
        let text = std::fs::read_to_string(proc.join(format!("{pid}/io"))).unwrap_or_default();
        // The first two lines are all that it has read and written, also from pipes and memory.
        let numbers = text.lines().take(2);
        let moved: Vec<u64> = numbers
            .filter_map(|line| line.split_once(": ")?.1.parse().ok())
            .collect();
        (!threads.is_empty()).then(|| Look {
            at: Instant::now(),
            threads,
            moved: (moved.len() == 2).then(|| moved.iter().sum()),
            memory,
        })
    }

    fn thread(&self, id: i32) -> Option<&Thread> {
        self.threads.iter().find(|thread| thread.id == id)
    }
}

/// What a process did between two looks.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Did {
    /// How much of one processor the busiest thread had, from 0 to 1, and all others together.
    busiest: f64,
    others: f64,
    /// Pauses of the busiest one, for each second.
    waits: f64,
    /// Bytes for each second.
    moved: Option<f64>,
    /// The busiest one was running or waiting for a processor at both looks.
    runs: bool,
}

impl Did {
    fn between(before: &Look, now: &Look) -> Did {
        let time = now.at.saturating_duration_since(before.at).as_secs_f64();
        let of = |thread: &Thread| {
            let before = before.thread(thread.id);
            let runs = thread.runs && before.is_some_and(|before| before.runs);
            let (used, waits) = before.map_or((0, 0), |thread| (thread.used, thread.waits));
            let used = thread.used.saturating_sub(used) as f64 / 1e9 / time;
            (used, thread.waits.saturating_sub(waits) as f64 / time, runs)
        };
        let mut all: Vec<_> = now.threads.iter().map(of).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (busiest, waits, runs) = all.first().copied().unwrap_or_default();
        Did {
            busiest,
            others: all.iter().skip(1).map(|thread| thread.0).sum(),
            waits,
            moved: match (before.moved, now.moved) {
                (Some(before), Some(now)) => Some(now.saturating_sub(before) as f64 / time),
                _ => None,
            },
            runs,
        }
    }

    /// One thread runs in circles: it never waits for anything but a processor, and reads and writes nothing. Whoever calculates
    /// something large does so on more than one processor, or gets its data from somewhere.
    ///
    /// How much of a processor it gets says little. On a computer that has much to do, it has to share.
    fn runs_in_circles(&self) -> bool {
        let never_waits = self.waits == 0.0 && self.runs && self.busiest >= 0.05;
        let hardly_waits = self.waits <= 2.0 && self.busiest >= 0.9;
        (never_waits || hardly_waits)
            && self.others <= 0.25 * self.busiest
            && self.moved.is_some_and(|moved| moved <= 4096.0)
    }
}

/// What the compositor says about the windows of a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// It has none.
    None,
    /// Nobody has asked it yet.
    Unknown,
    Answers,
    Silent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Look again after this time.
    Wait(Duration),
    Fine,
    Stuck,
}

/// A process that may be stuck.
#[derive(Debug, Clone)]
pub struct Case {
    /// Since when it is busy.
    since: Instant,
    first: Look,
    last: Look,
    window: Window,
}

impl Case {
    pub fn new(since: Instant, look: Look) -> Case {
        Case {
            since,
            first: look.clone(),
            last: look,
            window: Window::None,
        }
    }

    /// `in_front`: somebody is using the app that this belongs to, and it answers.
    pub fn look(&mut self, look: Look, window: Window, in_front: bool) -> Verdict {
        let did = Did::between(&self.last, &look);
        if !did.runs_in_circles() {
            tracing::debug!("it is fine: {did:?}");
            return Verdict::Fine;
        }
        let busy = look.at.saturating_duration_since(self.since);
        self.last = look;
        self.window = window;
        match window {
            Window::Answers => Verdict::Fine,
            Window::Silent if busy >= SILENT_FOR => Verdict::Stuck,
            Window::None if in_front => Verdict::Wait(RARELY),
            Window::None if busy >= BUSY_FOR => Verdict::Stuck,
            Window::None => Verdict::Wait(RARELY),
            Window::Unknown | Window::Silent => Verdict::Wait(EVERY),
        }
    }

    /// Whether its window was the reason.
    pub fn is_silent(&self) -> bool {
        self.window == Window::Silent
    }

    /// While its priority is low: whether it does something else than running in circles. It may have little of a processor now
    /// because others need all of them.
    pub fn has_calmed_down(&mut self, look: Look) -> bool {
        let did = Did::between(&self.last, &look);
        self.last = look;
        did.waits > 2.0 || !did.runs || did.moved.is_none_or(|moved| moved > 4096.0)
    }

    /// Why it is stuck, for Problems.
    pub fn signs(&self) -> Vec<Sign> {
        let whole = Did::between(&self.first, &self.last);
        let busy = self.last.at.saturating_duration_since(self.since);
        let mut signs = vec![
            Sign::Busy {
                seconds: busy.as_secs() as u32,
            },
            Sign::Pauses {
                a_minute: (whole.waits * 60.0).round() as u32,
            },
            Sign::NothingRead,
            Sign::Memory {
                from: self.first.memory,
                to: self.last.memory,
            },
        ];
        if self.window == Window::Silent {
            signs.insert(0, Sign::Silent);
        }
        signs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process with these threads: for each, how much of a processor it has, and its pauses in a second.
    struct Made {
        threads: Vec<(f64, f64)>,
        moved: f64,
        start: Instant,
    }

    impl Made {
        fn new(threads: &[(f64, f64)], moved: f64) -> Made {
            Made {
                threads: threads.into(),
                moved,
                start: Instant::now(),
            }
        }

        fn at(&self, seconds: u64) -> Look {
            let time = seconds as f64;
            let thread = |(id, (used, waits)): (usize, &(f64, f64))| Thread {
                id: id as i32,
                used: (used * time * 1e9) as u64,
                waits: (waits * time) as u64,
                runs: *waits < 10.0,
            };
            Look {
                at: self.start + Duration::from_secs(seconds),
                threads: self.threads.iter().enumerate().map(thread).collect(),
                moved: Some((self.moved * time) as u64),
                memory: 400 << 20,
            }
        }

        /// What comes out, and after how many seconds. It was busy for a minute before.
        fn ends(&self, window: Window, in_front: bool) -> (Verdict, u64) {
            let mut case = Case::new(self.start, self.at(60));
            let mut now = 60 + EVERY.as_secs();
            while now < 7200 {
                // Somebody asks its window after the first look.
                let window = match window {
                    Window::Silent | Window::Answers if now <= 75 => Window::Unknown,
                    window => window,
                };
                match case.look(self.at(now), window, in_front) {
                    Verdict::Wait(time) => now += time.as_secs(),
                    verdict => return (verdict, now),
                }
            }
            (Verdict::Wait(EVERY), now)
        }
    }

    #[test]
    fn a_window_that_doesnt_answer_and_runs_in_circles_is_stuck() {
        let stuck = Made::new(&[(1.0, 0.0), (0.01, 4.0)], 0.0);
        assert_eq!(stuck.ends(Window::Silent, false), (Verdict::Stuck, 90));
        assert_eq!(stuck.ends(Window::Silent, true), (Verdict::Stuck, 90));
    }

    /// There it does the most harm.
    #[test]
    fn it_is_stuck_too_where_others_want_the_processor() {
        for share in [0.89, 0.5, 0.1] {
            let stuck = Made::new(&[(share, 0.0), (0.0, 0.1)], 0.0);
            assert_eq!(stuck.ends(Window::Silent, false).0, Verdict::Stuck);
            assert_eq!(stuck.ends(Window::Answers, false).0, Verdict::Fine);
        }
    }

    #[test]
    fn whoever_answers_is_never_stuck() {
        let busy = Made::new(&[(1.0, 0.0)], 0.0);
        assert_eq!(busy.ends(Window::Answers, false).0, Verdict::Fine);
        assert_eq!(busy.ends(Window::Answers, true).0, Verdict::Fine);
    }

    #[test]
    fn a_helper_without_a_window_gets_ten_minutes() {
        let stuck = Made::new(&[(1.0, 0.0)], 0.0);
        let (verdict, after) = stuck.ends(Window::None, false);
        assert_eq!(verdict, Verdict::Stuck);
        assert!((600..=660).contains(&after), "{after}");
        // The one of the app in front has to wait until somebody goes elsewhere.
        assert!(matches!(stuck.ends(Window::None, true).0, Verdict::Wait(_)));
    }

    #[test]
    fn whoever_works_is_left_alone() {
        for (what, made) in [
            (
                "a render on all processors",
                Made::new(&[(1.0, 0.0); 8], 0.0),
            ),
            ("a game", Made::new(&[(0.95, 60.0), (0.4, 200.0)], 0.0)),
            ("something that packs files", Made::new(&[(1.0, 0.5)], 40e6)),
            ("a compiler", Made::new(&[(0.98, 1.0)], 300e3)),
            ("a player", Made::new(&[(0.06, 90.0)], 90e3)),
            (
                "one that sleeps half of the time",
                Made::new(&[(0.5, 1.0)], 0.0),
            ),
            (
                "a render on a computer that has much to do",
                Made::new(&[(0.1, 0.0); 8], 0.0),
            ),
        ] {
            for window in [Window::None, Window::Silent] {
                assert_eq!(made.ends(window, false), (Verdict::Fine, 75), "{what}");
            }
        }
        let mut quiet = Made::new(&[(1.0, 0.0)], 0.0).at(75);
        quiet.moved = None;
        let mut case = Case::new(Instant::now(), Made::new(&[(1.0, 0.0)], 0.0).at(60));
        assert_eq!(
            case.look(quiet, Window::Silent, false),
            Verdict::Fine,
            "nobody knows what it reads"
        );
    }

    #[test]
    fn it_has_calmed_down_once_it_waits_for_something() {
        let made = Made::new(&[(1.0, 0.0)], 0.0);
        let mut case = Case::new(made.start, made.at(60));
        // Everything else goes first, so it gets little.
        let little = |seconds: u64| {
            let mut look = made.at(seconds);
            look.threads[0].used = 60_000_000_000 + seconds * 1_000_000;
            look
        };
        assert!(!case.has_calmed_down(little(120)));
        let mut look = little(180);
        look.threads[0].waits += 600;
        assert!(case.has_calmed_down(look));
        let mut look = little(240);
        look.threads[0].waits += 600;
        look.threads[0].runs = false;
        assert!(case.has_calmed_down(look));
    }

    #[test]
    fn the_signs_say_what_was_seen() {
        let made = Made::new(&[(1.0, 0.0)], 0.0);
        let mut case = Case::new(made.start, made.at(60));
        case.look(made.at(75), Window::Unknown, false);
        assert_eq!(
            case.look(made.at(90), Window::Silent, false),
            Verdict::Stuck
        );
        assert_eq!(
            case.signs(),
            [
                Sign::Silent,
                Sign::Busy { seconds: 90 },
                Sign::Pauses { a_minute: 0 },
                Sign::NothingRead,
                Sign::Memory {
                    from: 400 << 20,
                    to: 400 << 20
                },
            ]
        );
    }
}
