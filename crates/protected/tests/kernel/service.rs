//! What happens while the service that uses this hangs, dies or starts again, under the real systemd.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::common::{AMBER, Home, drives, opens, program};

fn systemctl(arguments: &[&str]) -> String {
    let output = Command::new("systemctl").args(arguments).output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn shows(what: &str) -> String {
    systemctl(&["show", "protects.service", "--value", "-p", what])
}

/// Waits for something that systemd does, with an end.
fn until(what: impl Fn() -> bool) {
    for _ in 0..1000 {
        if what() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "it never happened: {}",
        systemctl(&["status", "protects.service"])
    );
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_service_that_stops_hangs_and_starts_again() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "service");
    let file = home.ssh.join("id");
    let text = format!(
        "[Unit]\nDefaultDependencies=no\nStartLimitIntervalSec=30\nStartLimitBurst=4\n\
         [Service]\nType=notify\nExecStart={} {} /run/dies\n\
         FileDescriptorStoreMax=256\nRestart=always\nRestartSec=50ms\nStandardError=append:/out/words\n",
        program("protects").display(),
        home.ssh.display()
    );
    fs::create_dir_all("/run/systemd/system").unwrap();
    fs::write("/run/systemd/system/protects.service", text).unwrap();
    systemctl(&["daemon-reload"]);
    let reads = || opens(AMBER, "plain", &file, &[]).is_ok();
    assert!(reads());
    systemctl(&["start", "protects.service"]);
    assert_eq!(shows("ActiveState"), "active");
    let kept = shows("NFileDescriptorStore");
    println!("\n  systemd keeps {kept} descriptors");
    assert!(!reads());

    // Somebody tries all the time while it stands still, dies and starts again.
    let (stop, through) = (AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let said = opens(AMBER, "often", &file, &[Path::new("20000")]).unwrap();
                    if !said.contains(", 0 of") {
                        through.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        systemctl(&["kill", "-s", "STOP", "protects.service"]);
        std::thread::sleep(Duration::from_millis(200));
        systemctl(&["kill", "-s", "KILL", "protects.service"]);
        until(|| shows("NRestarts") == "1" && shows("ActiveState") == "active");
        for _ in 0..2 {
            systemctl(&["restart", "protects.service"]);
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert!(
        !through.load(Ordering::Relaxed),
        "somebody got through meanwhile"
    );
    // The old ones have gone, so they don't become more and more.
    until(|| shows("NFileDescriptorStore") == kept);

    // Turned off, and turned on again.
    systemctl(&["stop", "protects.service"]);
    // systemd closes what it kept, but not at once.
    until(reads);
    systemctl(&["reset-failed", "protects.service"]);
    systemctl(&["start", "protects.service"]);
    assert!(!reads());
    // It never starts again. Nobody is locked out then.
    fs::write("/run/dies", "").unwrap();
    systemctl(&["kill", "-s", "KILL", "protects.service"]);
    until(|| shows("ActiveState") == "failed");
    until(reads);
}
