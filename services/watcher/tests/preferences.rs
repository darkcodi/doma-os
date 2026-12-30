//! Real watcher on its own bus. No systemd here, so no groups of the desktop.

#[path = "../../../crates/fakes/tests/common/ends.rs"]
mod ends;
#[path = "common/profile.rs"]
mod profile;

use doma_bus::types::Watched;
use doma_bus::{PROFILE, WatcherProxy};
use futures_util::StreamExt;
use profile::Profile;
use serde_json::{Value, json};
use std::{fs, time::Duration};
use tokio::process::Command;
use zbus::object_server::SignalEmitter;

async fn state(proxy: &WatcherProxy<'_>) -> Watched {
    serde_json::from_str(&proxy.state().await.unwrap()).unwrap()
}

#[tokio::test]
async fn watcher_preferences_follow_the_profile_and_keep_incidents_local() {
    tokio::time::timeout(Duration::from_secs(30), exercise())
        .await
        .unwrap();
}

async fn exercise() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("bus.conf");
    fs::write(
        &config,
        format!(
            r#"<busconfig><type>session</type><listen>unix:path={}/bus</listen>
        <policy context="default"><allow send_destination="*" eavesdrop="true"/>
        <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            home.path().display()
        ),
    )
    .unwrap();
    let bus = ends::Bus::start(&config, |_| {});
    let path = home.path().join("doma/watcher.json");
    fs::create_dir(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        json!({"watched":{"lowers":true,"left-alone":{"old":"Old"},
        "noticed":[{"id":1,"part":"private title"}]},"last":1})
        .to_string(),
    )
    .unwrap();
    let profile = Profile::default();
    profile.0.lock().unwrap().value = json!({"lowers":false,"left-alone":{"paint":"Paint"}});
    let service = zbus::connection::Builder::address(bus.address.as_str())
        .name(PROFILE.bus)
        .serve_at(PROFILE.path, profile.clone())
        .build()
        .await
        .unwrap();
    let proxy = WatcherProxy::new(&service).await.unwrap();
    let mut owners = proxy.inner().receive_owner_changed().await.unwrap();
    let mut watcher = Command::new(env!("CARGO_BIN_EXE_doma-watcher"))
        .env_clear()
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("XDG_STATE_HOME", home.path())
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert!(owners.next().await.flatten().is_some());
    let first = state(&proxy).await;
    assert!(!first.lowers);
    assert_eq!(json!(first.left_alone), json!({"paint":"Paint"}));
    assert_eq!(first.noticed[0].part, "private title");
    assert!(first.noticed[0].over);
    assert_eq!(profile.0.lock().unwrap().writes, 0);

    proxy.set_lowers(true).await.unwrap();
    proxy.leave_alone("paint", "Paint", false).await.unwrap();
    proxy
        .leave_alone("org.example.App", "Example", true)
        .await
        .unwrap();
    let changed = state(&proxy).await;
    assert!(changed.lowers);
    assert_eq!(
        json!(changed.left_alone),
        json!({"org.example.App":"Example"})
    );
    assert_eq!(
        profile.0.lock().unwrap().value,
        json!({"lowers":true,"left-alone":{"org.example.App":"Example"}})
    );
    let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(file["watched"], json!({"noticed":first.noticed}));

    let mut news = proxy.receive_state_changed().await.unwrap();
    let emitter = SignalEmitter::new(&service, PROFILE.path).unwrap();
    {
        let mut setup = profile.0.lock().unwrap();
        setup.target += 1;
        setup.value = json!({"lowers":false});
    }
    Profile::changed(&emitter, vec!["profile".into()])
        .await
        .unwrap();
    news.next().await.unwrap();
    let restored = state(&proxy).await;
    assert!(!restored.lowers && restored.left_alone.is_empty());
    assert_eq!(restored.noticed, first.noticed);

    // The switch beats the next click to the writer but its signal is late.
    {
        let mut setup = profile.0.lock().unwrap();
        setup.target += 1;
        setup.value = json!({});
    }
    assert!(proxy.set_lowers(true).await.is_err());
    news.next().await.unwrap();
    let reset = state(&proxy).await;
    assert!(reset.lowers && reset.left_alone.is_empty());
    assert_eq!(profile.0.lock().unwrap().writes, 3);
    assert_eq!(profile.0.lock().unwrap().value, json!({}));
    proxy.clear().await.unwrap();
    assert!(state(&proxy).await.noticed.is_empty());
    assert_eq!(profile.0.lock().unwrap().writes, 3);
    watcher.kill().await.unwrap();
}
