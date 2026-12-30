//! `os.doma.Starts1` without root: the real one, in the home folder of the screen. `doma-fake starts --boot` stands in for the start
//! of the computer. The first time, whatever is there counts as allowed, and later it puts away what is new.
//!
//! On a computer, it takes a click only from the real programs of a real session. Here, their names are enough.

use crate::screen::{self, Screen};
use doma_guard::By;
use doma_starts::hand::Hand;
use doma_starts::keeper::Keeper;
use doma_starts::kept::Store;
use doma_starts::look::System;
use doma_starts::service::{self, Caller, Judge};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

fn keeper(screen: &Screen) -> Result<Keeper, String> {
    let own =
        std::env::current_exe().map_err(|e| format!("Nobody knows where doma-fake is: {e}."))?;
    let on_path = |name: &str| {
        let folders = std::env::var_os("PATH").unwrap_or_default();
        let mut all = std::env::split_paths(&folders).map(|folder| folder.join(name));
        all.find(|file| file.is_file())
    };
    let system: PathBuf = "/run/current-system/sw".into();
    let hand = Hand {
        home: screen.home.clone(),
        system: System {
            programs: vec![system.join("bin")],
            apps: vec![system.join("share/applications")],
            declared: Vec::new(),
            git: on_path("git").unwrap_or_default(),
        },
        owner: None,
        program: own.with_file_name("doma-starts"),
        patience: Duration::from_secs(20),
    };
    Ok(Keeper::new(
        Store::new(screen.persistent.join("starts")),
        hand,
    ))
}

pub fn boot(screen: &Screen) -> Result<(), String> {
    screen.check_home()?;
    let gone = keeper(screen)?.boot().map_err(|e| format!("{e}"))?;
    println!("{gone} put away");
    Ok(())
}

pub async fn serve(screen: &Screen) -> Result<(), String> {
    screen.check_home()?;
    let keeper = keeper(screen)?;
    let judge: Judge = Arc::new(|bus, sender| {
        Box::pin(async move {
            let known = zbus::fdo::DBusProxy::new(&bus).await.ok()?;
            let sender = known.get_connection_credentials(sender.into()).await.ok()?;
            let held = doma_who::hold(i32::try_from(sender.process_id()?).ok()?)?;
            let program = std::fs::read_link(format!("/proc/{}/exe", sender.process_id()?));
            let name = program.ok()?.file_name()?.to_str()?.to_owned();
            Some(Caller {
                user: sender.unix_user_id()?,
                typed: name == "doma-starts",
                by: By::default(),
                part: Some(name),
                held,
            })
        })
    });
    let address = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let user = rustix::process::getuid().as_raw();
    let mut end = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let stop = async move {
        end.recv().await;
    };
    let note = screen.beside("news");
    let bus = zbus::connection::Builder::address(address.as_str());
    service::serve(keeper, user, judge, note, bus, stop)
        .await
        .map_err(|e| format!("os.doma.Starts can't be served: {e}."))
}
