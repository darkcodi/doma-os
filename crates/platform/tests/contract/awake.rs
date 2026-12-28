//! An app that keeps the computer awake while it has something to finish.

use super::bus::Bus;
use super::{soon, until};
use doma_platform::awake::while_going_on_at;
use std::time::Duration;
use tokio::sync::watch;

/// Stands in for the session manager. Who asks at the moment.
struct Session(watch::Sender<Vec<(u32, String)>>);

#[zbus::interface(name = "org.freedesktop.PowerManagement.Inhibit")]
impl Session {
    fn inhibit(&self, application: &str, reason: &str) -> u32 {
        let asked = format!("{application}: {reason}");
        self.0.send_modify(|all| all.push((7, asked)));
        7
    }

    fn un_inhibit(&self, cookie: u32) {
        self.0
            .send_modify(|all| all.retain(|(asked, _)| *asked != cookie));
    }
}

#[tokio::test]
async fn only_what_takes_a_while_keeps_the_computer_awake() {
    let bus = Bus::start();
    let session = bus.connect().await;
    let (asked, mut all) = watch::channel(Vec::new());
    let path = "/org/freedesktop/PowerManagement/Inhibit";
    let server = session.object_server();
    server.at(path, Session(asked)).await.unwrap();
    let name = "org.freedesktop.PowerManagement";
    session.request_name(name).await.unwrap();

    let going_on = watch::Sender::new(0);
    let copies = going_on.subscribe();
    let address = bus.address().to_owned();
    // It ends right after it has begun, or takes longer than this.
    let work = |after: Duration| {
        let (copies, address) = (copies.clone(), address.clone());
        tokio::spawn(async move {
            let (app, why, bus) = ("Explorer", "Files are copied.", Some(address.as_str()));
            while_going_on_at(copies, app, why, after, bus).await;
        })
    };
    let quick = work(Duration::from_secs(3600));
    going_on.send_replace(1);
    tokio::task::yield_now().await;
    going_on.send_replace(0);
    let slow = work(Duration::ZERO);
    going_on.send_replace(2);
    let one = |all: &Vec<(u32, String)>| all.len() == 1;
    let now = until(&mut all, one).await;
    assert_eq!(now[0].1, "Explorer: Files are copied.");
    // One of the two is done. The other one still needs it.
    going_on.send_replace(1);
    tokio::task::yield_now().await;
    assert_eq!(all.borrow().len(), 1);
    going_on.send_replace(0);
    until(&mut all, Vec::is_empty).await;
    // The app ends in the middle of it.
    going_on.send_replace(1);
    until(&mut all, one).await;
    drop(going_on);
    until(&mut all, Vec::is_empty).await;
    soon(async {
        slow.await.unwrap();
        quick.await.unwrap();
    })
    .await;
}
