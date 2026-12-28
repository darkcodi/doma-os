//! The priority of the thread for input and pictures. Runs in a small virtual machine, where the system allows it as Doma's does, see
//! `crates/small-vm/src/main.rs`. And that nothing is different where it doesn't.

mod common;

use std::{
    process::Command,
    time::{Duration, Instant},
};

use common::Session;
use doma_compositor::on_time::LONGEST;

/// `SCHED_RR`, as `/proc` numbers it.
const ON_TIME: u32 = 2;

/// How the kernel ranks a thread, or a process by its first one: the kind of its turns, and its real-time priority.
fn rank(of: &str) -> (u32, u32) {
    let stat = std::fs::read_to_string(format!("/proc/{of}/stat")).unwrap();
    let (_, rest) = stat.rsplit_once(')').unwrap();
    let field = |number: usize| rest.split_whitespace().nth(number - 3).unwrap();
    (field(41).parse().unwrap(), field(40).parse().unwrap())
}

fn runs_in_circles(for_so_long: Duration) {
    let end = Instant::now() + for_so_long;
    while Instant::now() < end {
        std::hint::spin_loop();
    }
}

#[test]
fn without_the_right_everything_is_as_before() {
    if std::env::var_os("DOMA_TEST_VM").is_some() {
        return;
    }
    use rustix::process::{Resource, Rlimit, setrlimit};
    let none = Some(0);
    let none = Rlimit {
        current: none,
        maximum: none,
    };
    setrlimit(Resource::Rtprio, none).unwrap();
    let session = Session::with(&["800x600"], |options| options.on_time = true);
    // Whatever this test itself was started with.
    assert_eq!(session.call(|_| rank("thread-self")), rank("thread-self"));
    session.call(|_| runs_in_circles(3 * LONGEST));
    session.rest();
}

#[test]
#[ignore = "needs the small virtual machine"]
fn the_compositor_goes_before_every_program_until_it_runs_in_circles() {
    assert_eq!(std::env::var("DOMA_TEST_VM").as_deref(), Ok("yes"));
    let session = Session::with(&["800x600"], |options| options.on_time = true);
    let now = || session.call(|_| rank("thread-self"));
    session.rest();
    assert_eq!(now(), (ON_TIME, 1));
    // This one here is as ordinary as before, and so is everybody that the compositor starts.
    assert_eq!(rank("thread-self"), (0, 0));
    let started = session.call(|_| {
        let thread = std::thread::spawn(|| rank("thread-self")).join().unwrap();
        let mut program = Command::new("sleep").arg("1000").spawn().unwrap();
        let of_program = rank(&program.id().to_string());
        program.kill().unwrap();
        program.wait().unwrap();
        [thread, of_program]
    });
    assert_eq!(started, [(0, 0); 2]);

    // Much to do, with pauses, is fine for as long as it takes.
    for _ in 0..4 {
        session.call(|_| {
            for _ in 0..10 {
                runs_in_circles(LONGEST / 10);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        assert_eq!(now(), (ON_TIME, 1));
    }

    // Without one, it is ordinary in the middle of it. Once that is over, it gets another chance, but not for ever.
    for (time, after) in [ON_TIME, ON_TIME, 0, 0].into_iter().enumerate() {
        let (first, late) = session.call(|_| {
            runs_in_circles(LONGEST / 4);
            let first = rank("thread-self").0;
            runs_in_circles(2 * LONGEST);
            (first, rank("thread-self").0)
        });
        assert_eq!(first, if time < 3 { ON_TIME } else { 0 }, "{time}");
        assert_eq!(late, 0, "{time}");
        session.rest();
        assert_eq!(now().0, after, "{time}");
    }
}
