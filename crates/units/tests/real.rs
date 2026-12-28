//! The real systemd: that of a person in a small virtual machine, see `crates/small-vm/src/main.rs`. It never runs anywhere else, because
//! it writes units and starts them.
//!
//! ```sh
//! cargo test -p doma-units --test real --no-run
//! cargo run -p doma-small-vm -- groups target/debug/deps/real-…
//! ```

use doma_units::act::{Act, Refusal, act};
use doma_units::systemd::{Service, Starts, State, follow};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

fn systemctl(what: &[&str]) {
    let done = Command::new("systemctl")
        .arg("--user")
        .args(what)
        .status()
        .unwrap();
    assert!(done.success(), "{what:?}");
}

#[tokio::test]
#[ignore = "only in the small virtual machine"]
async fn units_that_start_stop_break_and_never_start() {
    let units = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap()).join("systemd/user");
    fs::create_dir_all(units.join("default.target.wants")).unwrap();
    let write = |name: &str, about: &str, run: &str| {
        let text = format!("[Unit]\nDescription={about}\n[Service]\nExecStart={run}\n");
        fs::write(units.join(format!("{name}.service")), text).unwrap();
    };
    write("own-one", "The first one", "/usr/bin/sleep infinity");
    write(
        "own-waits",
        "Waits for its socket",
        "/usr/bin/sleep infinity",
    );
    write("own-breaks", "Ends at once", "/usr/bin/false");
    let socket = "[Socket]\nListenStream=%t/own-waits.sock\n";
    fs::write(units.join("own-waits.socket"), socket).unwrap();
    for (link, to) in [
        ("own-off.service", "/dev/null"),
        ("default.target.wants/own-one.service", "../own-one.service"),
    ] {
        std::os::unix::fs::symlink(to, units.join(link)).unwrap();
    }
    systemctl(&["daemon-reload"]);
    systemctl(&["start", "own-waits.socket"]);

    let bus = zbus::Connection::session().await.unwrap();
    let (tell, mut news) = unbounded_channel::<Vec<Service>>();
    let own = bus.clone();
    tokio::spawn(async move {
        follow(&own, |all| all.is_none_or(|all| tell.send(all).is_ok()))
            .await
            .unwrap()
    });
    let mut until = async |what: &str, is_so: &dyn Fn(&Service) -> bool| -> Service {
        let wait = async {
            loop {
                let all = news.recv().await.expect("it goes on");
                if let Some(one) = all.into_iter().find(is_so) {
                    return one;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(60), wait)
            .await
            .unwrap_or_else(|_| panic!("never: {what}"))
    };
    let is = |unit: &'static str, state: State| {
        move |one: &Service| one.unit == unit && one.state == state
    };

    let one = until("it is there", &is("own-one", State::Off)).await;
    assert_eq!(
        (one.about.as_str(), one.starts, one.has_trigger),
        ("The first one", Starts::ByItself, false)
    );
    act(&bus, "own-one", Act::Start).await.unwrap();
    let one = until("it runs", &is("own-one", State::Running)).await;
    assert!(
        one.since.is_some()
            && one
                .group
                .is_some_and(|group| group.ends_with("/own-one.service"))
    );
    act(&bus, "own-one", Act::Stop).await.unwrap();
    until("it ends", &is("own-one", State::Off)).await;

    act(&bus, "own-waits", Act::Start).await.unwrap();
    let waits = until("the other one runs", &is("own-waits", State::Running)).await;
    assert_eq!(
        (waits.starts, waits.has_trigger),
        (Starts::WhenNeeded, true)
    );

    // `simple` counts as started once its program runs, so only the state says that it has ended.
    let _ = act(&bus, "own-breaks", Act::Start).await;
    until("it breaks", &is("own-breaks", State::Failed)).await;

    let off = act(&bus, "own-off", Act::Start).await.unwrap_err();
    assert!(matches!(off, Refusal::Refused(_)), "{off:?}");
    for name in [
        "nobody",
        "../own-one",
        "own-waits.socket",
        "own-one own-waits",
    ] {
        assert!(
            matches!(act(&bus, name, Act::Stop).await, Err(Refusal::NotFound(_))),
            "{name}"
        );
    }
    // A unit that is new, while somebody looks.
    write("own-new", "It came later", "/usr/bin/sleep infinity");
    systemctl(&["daemon-reload"]);
    let new = until("a new one", &|one: &Service| one.unit == "own-new").await;
    assert_eq!(
        (new.about.as_str(), new.starts),
        ("It came later", Starts::WhenNeeded)
    );
}
