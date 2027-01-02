//! Only the guest's account speaks on this bus. Root starts and stops its
//! own children and exercises the launcher's ordinary client.
use super::{fixture, kernel::OWNER};
use anyhow::{Context, Result, ensure};
use doma_permissions::{App, Kind, Level, Request, Verdict, files::file_name};
use doma_room::managed::Launcher;
use futures_util::StreamExt;
use std::{fs, os::fd::AsFd, os::unix::fs::chown, path::Path, process::Stdio};
use tokio::{io::AsyncBufReadExt, io::BufReader, process::Command};

const HOME: &str = "/home/fixture";
const RUNTIME: &str = "/run/user/65534";
const DRIVER: &str = "/opt/proof/managed";

fn owner(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .gid(OWNER)
        .uid(OWNER)
        .current_dir(HOME)
        .env_clear()
        .env("HOME", HOME)
        .env("DOMA_STATE", HOME)
        .env("XDG_RUNTIME_DIR", RUNTIME)
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={RUNTIME}/bus"),
        )
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

// Wait as an ordinary observer. No application or service name belongs to it.
#[tokio::main(flavor = "current_thread")]
pub async fn ready() -> Result<()> {
    ensure!(
        std::env::var("DOMA_TEST_VM").as_deref() == Ok("yes")
            && rustix::process::geteuid().as_raw() == OWNER
            && std::env::current_exe()? == Path::new(DRIVER)
    );
    let connection = zbus::Connection::session().await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    for name in [doma_bus::PERMISSIONS.bus, doma_bus::POINTERS.bus] {
        let mut changes = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await?;
        while !bus.name_has_owner(name.try_into()?).await? {
            changes
                .next()
                .await
                .context("The bus closed before startup")?;
        }
    }
    Ok(())
}

pub async fn prove() -> Result<()> {
    // Require the original process handles from the bus even at Start,
    // before the launcher creates its first child group.
    fs::create_dir(doma_launch_proof::GROUPS)?;
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let mut app = App::new(&format!("proof.{digest}"));
    app.decided = true;
    app.levels.insert(Kind::Internet, Level::Yes);
    app.levels.insert(Kind::Microphone, Level::No);
    let file = Path::new(HOME)
        .join("permissions")
        .join(file_name(&app.app));
    fs::write(&file, serde_json::to_vec(&app)?)?;
    chown(file, Some(OWNER), Some(OWNER))?;

    let config = fixture::bus_config(Path::new(RUNTIME))?;
    chown(&config, Some(OWNER), Some(OWNER))?;
    let mut bus = owner("/usr/bin/dbus-daemon")
        .arg("--config-file")
        .arg(config)
        .args(["--nofork", "--nopidfile", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()?;
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap())
        .read_line(&mut address)
        .await?;
    ensure!(
        address.starts_with(&format!("unix:path={RUNTIME}/bus,")),
        "No private bus"
    );
    let mut permissions = owner("/opt/proof/doma-permission-service").spawn()?;
    let mut portal = owner("/opt/proof/doma-portal").spawn()?;
    let ready = owner(DRIVER)
        .arg("--owner-ready")
        .env("DOMA_TEST_VM", "yes")
        .status()
        .await?;
    ensure!(ready.success(), "The private bus observer failed: {ready}");

    let (opening, held) = Launcher::open_owner_guest(&digest, OWNER, OWNER, 1)
        .await?
        .context("Expected the saved Start answer")?;
    ensure!(opening.group.owner() == OWNER && opening.group.identity().app == app.app);
    let pid = portal.id().context("Missing portal")?;
    ensure!(doma_launch_proof::registered_peer(held.as_fd(), pid)?.is_none());
    let gate = opening.live.gate();
    let site = Request::Internet {
        name: Some("site.example".into()),
        ip: None,
        port: None,
    };
    let mut killed = false;
    let result = opening
        .live
        .supervise(async {
            // Ask across the connection even when the local copy knows the answer.
            ensure!(gate.ask(site.clone()).await == Verdict::Yes);
            ensure!(gate.ask(Request::Microphone).await == Verdict::No);
            permissions.start_kill()?;
            killed = true;
            std::future::pending().await
        })
        .await;
    if !killed {
        anyhow::bail!("The run ended before service loss: {result:?}");
    }
    ensure!(result.is_err() && !permissions.wait().await?.success());
    ensure!(doma_launch_proof::registered_peer(held.as_fd(), pid)?.is_none());
    ensure!(gate.ask(site).await == Verdict::No);
    drop(opening);
    portal.kill().await?;
    bus.kill().await?;
    println!(
        "The owner's client obtained Start, Yes and No. Losing the permission service stopped the run with the original portal still alive."
    );
    Ok(())
}
