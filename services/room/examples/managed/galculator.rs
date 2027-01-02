//! A real GTK application on the disposable guest's private screen.
use super::{
    End, Fixture, Level, display,
    kernel::{OWNER, QUEUE},
    profile,
};
use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::{group::Group, launch::Verified, registered_peer};
use doma_permissions::Kind;
use doma_room::managed::Broker;
use doma_room_net::shared::Queue;
use rustix::process::{PidfdFlags, getpid, pidfd_open};
use serde_json::{Value, json};
use std::{
    fs, io,
    os::{
        fd::AsFd,
        unix::fs::{PermissionsExt, chown},
    },
    path::Path,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

const APP: &str = "galculator";

async fn screen(input: &mut BufReader<UnixStream>, id: u64, steps: Value) -> Result<Value> {
    let request = json!({"version": 1, "id": id, "steps": steps});
    input
        .get_mut()
        .write_all(format!("{request}\n").as_bytes())
        .await?;
    let mut line = String::new();
    input.read_line(&mut line).await?;
    let reply: Value = serde_json::from_str(&line)?;
    ensure!(
        reply["id"] == id && reply["ok"] == true,
        "Private display: {reply}"
    );
    Ok(reply)
}

pub async fn prove() -> Result<()> {
    let package = fs::read_to_string("/work/galculator")?;
    let (path, digest) = package
        .split_once('\n')
        .context("Missing galculator digest")?;
    let path = Path::new(path);
    ensure!(path.starts_with("/nix/store") && path.ends_with("bin/galculator"));
    let image = Verified::open(APP, path, digest)?;
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    chown(&home, Some(OWNER), Some(OWNER))?;
    let fixture = Fixture::new(root.path()).await?;
    let original = profile::Original::prepare(&home, APP)?;
    let (mut compositor, pins, input) =
        display::private(&root.path().join("display"), OWNER, true).await?;
    let input = input.context("Missing private screen")?;
    input.set_nonblocking(true)?;
    let mut input = BufReader::new(UnixStream::from_std(input)?);
    let mut first = None;
    for visit in 0..2 {
        let start = if visit == 0 {
            fixture.start(APP, Level::No).await?
        } else {
            fixture.reopen(APP).await?
        };
        ensure!(
            Kind::ALL
                .into_iter()
                .all(|k| start.app.level(k) == Level::No)
        );
        let group = Group::create(1, &start.app, OWNER)?;
        let live = pins.attach(&group, fixture.live(group.identity(), start).await?)?;
        let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
        let broker = Broker::install(group, portal, home.clone())?;
        let work = async {
            let (pid, _line, sample) = broker.launch_calculator_check(&live, &image, OWNER).await?;
            let mut wait = Box::pin(broker.wait_for_exit(pid.try_clone()?));
            let ready = tokio::select! {
                result = &mut wait => bail!("galculator exited before showing a window: {:?}, startup category: {:?}", result?, sample.diagnostic()?),
                result = screen(&mut input, 2 * visit + 1, json!([
                    {"do":"wait", "target":{"role":"window"}, "until":{"focused":true}, "timeout-ms":5000},
                    {"do":"windows"}
                ])) => result?,
            };
            let window = &ready["results"][1]["windows"][0];
            let number = window["pid"]
                .as_u64()
                .context("Missing window PID")?
                .try_into()?;
            ensure!(
                window["visible"] == true
                    && window["active"] == true
                    && registered_peer(pid.as_fd(), number)?.as_ref()
                        == Some(broker.group().identity()),
                "Unexpected window: {window}"
            );
            println!(
                "galculator showed a verified window on visit {}.",
                visit + 1
            );
            // Toggle the menu on both visits. An app that forgets the
            // previous setting writes the same value both times.
            screen(
                &mut input,
                2 * visit + 2,
                json!([
                    {"do":"press", "keys":"Ctrl+M"}, {"do":"press", "keys":"Ctrl+Q"}
                ]),
            )
            .await?;
            let status = wait.await?;
            ensure!(
                status.exit_status() == Some(0),
                "galculator failed: {status:?}"
            );
            Ok(())
        };
        let offline = |_| async { Err(io::ErrorKind::PermissionDenied.into()) };
        let result = broker
            .run(&live, Queue::bind(QUEUE).await?, offline, work)
            .await;
        broker.finish()?;
        ensure!(result? == End::Finished);
        original.unchanged(&home, APP)?;
        let config =
            home.join(".local/share/doma/rooms/galculator/home/.config/galculator/galculator.conf");
        let settings =
            fs::read_to_string(&config).context("Missing private galculator settings")?;
        let menu = settings
            .lines()
            .filter_map(|s| s.split_once('='))
            .find(|(k, _)| k.trim() == "show_menu_bar")
            .context("Missing menu setting")?
            .1
            .trim();
        if let Some(previous) = first.replace(menu.to_owned()) {
            ensure!(previous != menu, "galculator forgot its saved menu setting");
        }
    }
    compositor.kill().await?;
    println!(
        "galculator reopened its private XDG settings in a populated Home with all permissions refused."
    );
    Ok(())
}
