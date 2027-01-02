use super::*;
use crate::{
    cast::Places,
    service::{
        Windows,
        settings::Pointers,
        testing::{bus, connect, soon},
    },
};
use doma_bus::POINTERS;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::{
    process::{Command, Stdio},
    time::Duration,
};

#[tokio::test]
async fn an_ordinary_program_cannot_hold_the_portal() {
    let dir = tempfile::tempdir().unwrap();
    let bus = bus(dir.path());
    let server = connect(&bus).await;
    let client = connect(&bus).await;
    let portal = Portal::new(Windows, Places::default());
    server
        .object_server()
        .at(POINTERS.path, Pointers::new(portal.clone()))
        .await
        .unwrap();
    server.request_name(NAME).await.unwrap();
    let reply = soon(client.call_method(
        Some(NAME),
        POINTERS.path,
        Some(POINTERS.interface),
        "HoldForLaunch",
        &(),
    ))
    .await;
    assert!(
        matches!(&reply, Err(zbus::Error::FDO(error)) if matches!(**error, fdo::Error::AccessDenied(_))),
        "{reply:?}"
    );
    assert_eq!(*portal.busy.borrow(), 0);
}

#[tokio::test]
async fn one_hold_per_connection_until_disconnect_exit_or_teardown() {
    let dir = tempfile::tempdir().unwrap();
    let bus = bus(dir.path());
    let server = connect(&bus).await;
    server.request_name(NAME).await.unwrap();
    let daemon = fdo::DBusProxy::new(&server).await.unwrap();
    let portal = Portal::new(Windows, Places::default());
    let holds = Holds::default();
    // Exercise the watch separately from authentication. No test process
    // stands in for an installed launcher at the D-Bus interface.
    let watch = async |client: &Connection, pid| {
        let process = pidfd_open(Pid::from_raw(pid).unwrap(), PidfdFlags::empty()).unwrap();
        holds
            .watch(
                portal.busy(),
                &daemon,
                client.unique_name().unwrap(),
                process,
            )
            .await
            .unwrap();
    };
    let client = connect(&bus).await;
    let other = connect(&bus).await;
    let here = std::process::id().cast_signed();
    watch(&client, here).await;
    watch(&client, here).await;
    assert_eq!(*portal.busy.borrow(), 1);
    let mut child = Command::new("cat")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    watch(&other, child.id().cast_signed()).await;
    assert_eq!(*portal.busy.borrow(), 2);
    let mut busy = portal.busy.subscribe();
    client.close().await.unwrap();
    soon(busy.wait_for(|&n| n == 1)).await.unwrap();
    drop(child.stdin.take());
    soon(portal.rest(Duration::ZERO)).await;
    assert!(child.wait().unwrap().success());
    assert!(holds.clients.lock().unwrap().is_empty());

    watch(&other, here).await;
    server.release_name(NAME).await.unwrap();
    soon(portal.rest(Duration::ZERO)).await;
    server.request_name(NAME).await.unwrap();
    watch(&other, here).await;
    drop(holds);
    soon(portal.rest(Duration::ZERO)).await;
}
