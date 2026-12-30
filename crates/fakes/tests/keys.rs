//! `doma-fake keys`: a window on a virtual screen finds entries, and the log and the permissions that belong to them.

mod common;

use common::{DEADLINE, PROGRAM, Screen, in_a_screen};
use doma_guard::{Answer, Guard, Kind};
use doma_keys::{Client, State, entry_of};
use futures_util::StreamExt;
use std::process::Child;

struct Ends(Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_entries_and_the_log_belong_together() {
    let screen = Screen::new().await;
    let known = zbus::fdo::DBusProxy::new(&screen.connection).await.unwrap();
    let mut names = known.receive_name_owner_changed().await.unwrap();
    let mut keys = in_a_screen(&screen.path(""), PROGRAM);
    keys.arg("keys").env("XDG_RUNTIME_DIR", screen.path("run"));
    let _keys = Ends(keys.spawn().unwrap());
    let there = async {
        while let Some(change) = names.next().await {
            if change
                .args()
                .is_ok_and(|args| args.name() == doma_bus::GUARD.bus)
            {
                return;
            }
        }
    };
    tokio::time::timeout(DEADLINE, there).await.unwrap();

    let mut client = Client::at(&screen.path("run/doma-keys/owner")).unwrap();
    let status = client.status().unwrap();
    assert_eq!(status.state, State::Open);
    // This test is no window, so it hears only what every program may know.
    let named = client.names().unwrap();
    assert_eq!(named.len(), 9);

    let guard = Guard::on(&screen.connection).await.unwrap();
    let log = guard.log(Some(Kind::Key)).await.unwrap();
    assert_eq!((log.len(), log[0].used.as_str()), (214, "PC"));
    assert_eq!(log[0].program, "Push to github.com");
    assert_eq!(log[0].answer, Answer::Once);
    assert!(log.iter().all(|line| entry_of(&line.item).is_some()));
    assert_eq!(guard.allowed().await.unwrap().len(), 2);

    let wish = |words: &str| {
        let mut wish = in_a_screen(&screen.path(""), PROGRAM);
        wish.args(["keys-wish", words]);
        wish.env("XDG_RUNTIME_DIR", screen.path("run"));
        wish.stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    assert!(wish("lock") && !wish("dance"));
    assert_eq!(client.status().unwrap().state, State::Locked);
}
