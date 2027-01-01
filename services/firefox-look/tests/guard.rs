//! The real helper starts during an update, before the guard has been replaced.
#[path = "../../../crates/fakes/tests/common/ends.rs"]
mod ends;

use doma_bus::GUARD;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

struct Guard {
    old: bool,
    ready: Arc<AtomicBool>,
    asked: Arc<Notify>,
}

#[zbus::interface(name = "os.doma.GuardFiles1")]
impl Guard {
    fn program_ready(&self, thing: &str) -> zbus::fdo::Result<bool> {
        assert_eq!(thing, "firefox");
        let ready = self.ready.load(Ordering::Relaxed);
        self.asked.notify_one();
        if self.old {
            return Err(zbus::fdo::Error::UnknownMethod("ProgramReady".into()));
        }
        Ok(ready)
    }
}

async fn serve(bus: &ends::Bus, guard: Guard) -> zbus::Connection {
    zbus::connection::Builder::address(bus.address.as_str())
        .serve_at(GUARD.path, guard)
        .name(GUARD.bus)
        .build()
        .await
        .unwrap()
}

#[tokio::test]
async fn an_update_waits_for_the_new_guard_and_for_this_build() {
    tokio::time::timeout(Duration::from_secs(15), switch())
        .await
        .unwrap();
}

async fn switch() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path();
    let place = home.join(".local/share/doma/rooms/firefox/home/.config/mozilla/firefox");
    let profile = place.join("mine");
    let list = place.join("profiles.ini");
    fs::create_dir_all(&profile).unwrap();
    fs::write(&list, "[Profile0]\nPath=mine\n").unwrap();
    let opens = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
    inotify::add_watch(&opens, &list, WatchFlags::OPEN).unwrap();
    let config = home.join("bus.conf");
    fs::write(
        &config,
        format!(
            r#"<busconfig>
        <listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
        <policy context="default"><allow send_destination="*" eavesdrop="true"/>
        <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            home.display()
        ),
    )
    .unwrap();
    let bus = ends::Bus::start(&config, |_| {});
    let ready = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(Notify::new());
    let old = serve(
        &bus,
        Guard {
            old: true,
            ready: ready.clone(),
            asked: asked.clone(),
        },
    )
    .await;
    let mut program = tokio::process::Command::new(env!("CARGO_BIN_EXE_doma-firefox-look"))
        .args([
            "--wait-for-guard",
            "--sheets",
            "/etc/firefox/doma",
            "--first",
            "1",
            "--quiet",
            "1",
        ])
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.address)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    asked.notified().await;
    old.release_name(GUARD.bus).await.unwrap();
    let next = Arc::new(Notify::new());
    let new = serve(
        &bus,
        Guard {
            old: false,
            ready: ready.clone(),
            asked: next.clone(),
        },
    )
    .await;
    next.notified().await;
    let mut event = [0; 256];
    assert_eq!(
        rustix::io::read(&opens, &mut event),
        Err(rustix::io::Errno::AGAIN)
    );
    ready.store(true, Ordering::Relaxed);
    new.emit_signal(
        None::<&str>,
        GUARD.path,
        "os.doma.GuardFiles1",
        "FilesChanged",
        &(),
    )
    .await
    .unwrap();
    assert!(program.wait().await.unwrap().success());
    assert!(rustix::io::read(&opens, &mut event).is_ok());
    assert!(profile.join("chrome/userChrome.css").is_symlink());
}
