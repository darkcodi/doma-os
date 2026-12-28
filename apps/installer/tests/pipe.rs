//! The engine in another process: everything arrives, and an engine that goes away is noticed.

use doma_installer_app::engine::*;
use doma_installer_app::fake::{self, FakeComputer, Script};
use doma_installer_app::remote::{Link, Remote, serve};
use std::io::{ErrorKind, pipe};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// An engine at the other end of two pipes, as if it were another process.
fn far(script: Script) -> (Remote, Arc<FakeComputer>, std::thread::JoinHandle<()>) {
    let computer = Arc::new(FakeComputer::new(script));
    let (there_in, to) = pipe().unwrap();
    let (from, there_out) = pipe().unwrap();
    let engine = computer.clone();
    let thread = std::thread::spawn(move || serve(engine, there_in, there_out));
    (at(Link::over(from, to)), computer, thread)
}

/// An engine that is there already.
fn at(link: Link) -> Remote {
    let link = Mutex::new(Some(link));
    let once = move || {
        link.lock()
            .unwrap()
            .take()
            .ok_or(ErrorKind::NotFound.into())
    };
    Remote::new(once)
}

fn quiet() -> Job {
    Job::new(|_| {})
}

#[test]
fn everything_arrives_as_it_was() {
    let (remote, _, _) = far(Script::default());
    let job = quiet();
    assert_eq!(remote.check_hardware(&job), Ok(fake::hardware()));
    assert_eq!(
        remote.read_drive(&job),
        Ok(fake::drive(fake::someone_elses()))
    );
    assert_eq!(remote.disks(&job), Ok(fake::disks()));
    assert_eq!(remote.versions("x", &job), Ok(fake::versions()));
    assert_eq!(remote.read_version("x", "y", &job), Ok(fake::own()));
    let disk = &fake::disks()[0];
    assert_eq!(remote.plan(disk, true, &job), Ok(fake::plan(disk, true)));
    let wrong = remote
        .open_files(Some(&Secret::new("wrong")), &job)
        .unwrap_err();
    assert_eq!(
        (wrong.kind, wrong.message.as_str()),
        (TroubleKind::WrongSecret, "That isn't the passphrase.")
    );
    assert_eq!(
        remote
            .open_files(Some(&Secret::new(fake::FILES_PASSPHRASE)), &job)
            .unwrap()
            .count,
        2318
    );
}

#[test]
fn reports_come_through_and_a_job_can_be_stopped() {
    let (remote, _, _) = far(Script {
        pace: Duration::from_millis(5),
        ..Script::default()
    });
    let (send, reports) = mpsc::channel();
    let send = Mutex::new(send);
    let job = Job::new(move |report| drop(send.lock().unwrap().send(report)));
    let stop = job.clone();
    let wanted = Wanted {
        keyboard: None,
        desktop: Desktop::Drive,
        which: Which::Known {
            name: "desktop".into(),
        },
    };
    let remote = Arc::new(remote);
    let own = remote.clone();
    let checking = std::thread::spawn(move || own.verify(&wanted, &job));
    let first = reports.recv_timeout(Duration::from_secs(20)).unwrap();
    assert!(matches!(first, Report::Progress(progress) if progress.text.starts_with("Checking")));
    stop.stop();
    assert_eq!(
        checking.join().unwrap().unwrap_err().kind,
        TroubleKind::Cancelled
    );
}

#[test]
fn an_engine_that_is_gone_is_a_sentence_and_no_silence() {
    let (from, there_out) = pipe().unwrap();
    let (there_in, to) = pipe().unwrap();
    let remote = Arc::new(at(Link::over(from, to)));
    let own = remote.clone();
    let asking = std::thread::spawn(move || own.check_hardware(&quiet()));
    // It reads the question and dies.
    let mut line = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(there_in), &mut line).unwrap();
    assert!(line.contains("check-hardware"));
    drop(there_out);
    let trouble = asking.join().unwrap().unwrap_err();
    assert!(trouble.message.contains("isn't running"), "{trouble:?}");
    assert!(remote.disks(&quiet()).is_err());
}

#[test]
fn the_engine_ends_with_its_window() {
    let (remote, computer, thread) = far(Script {
        pace: Duration::from_millis(5),
        ..Script::default()
    });
    assert!(remote.check_hardware(&quiet()).is_ok());
    drop(remote);
    thread.join().unwrap();
    assert!(computer.written.lock().unwrap().is_empty());
}

#[test]
fn a_secret_never_shows_up_in_words() {
    let secret = Secret::new("ship ahoy");
    assert_eq!(format!("{secret:?}"), "Secret(…)");
}

#[test]
fn an_engine_that_cannot_start_says_why_and_is_tried_again() {
    let tries = Arc::new(Mutex::new(0));
    let count = tries.clone();
    let remote = Remote::new(move || {
        *count.lock().unwrap() += 1;
        Err(std::io::Error::new(ErrorKind::NotFound, "sudo: not found"))
    });
    assert_eq!(*tries.lock().unwrap(), 0, "the window comes first");
    for try_ in 1..=2 {
        let trouble = remote.read_drive(&quiet()).unwrap_err();
        assert!(trouble.message.contains("sudo: not found"), "{trouble:?}");
        assert_eq!(*tries.lock().unwrap(), try_);
    }
}
