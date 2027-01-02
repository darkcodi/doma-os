//! A real GTK application on the disposable guest's private screen.
use super::{
    Fixture, Level, display,
    kernel::{OWNER, QUEUE},
    profile,
};
use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::{Identity, registered_peer};
use doma_permissions::Kind;
use doma_room::managed::{Outcome, ProfileGuest};
use doma_room_net::shared::Queue;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use serde_json::{Value, json};
use std::{
    fs, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::{PermissionsExt, chown},
    },
    path::Path,
    process::Stdio,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    process::Command,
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

async fn focused(
    input: &mut BufReader<UnixStream>,
    visit: u64,
    pid: &OwnedFd,
    expected: Option<&Identity>,
) -> Result<()> {
    let ready = screen(
        input,
        2 * visit + 1,
        json!([
            {"do":"wait", "target":{"role":"window"}, "until":{"focused":true}, "timeout-ms":5000},
            {"do":"windows"}
        ]),
    )
    .await?;
    let window = &ready["results"][1]["windows"][0];
    let number = window["pid"]
        .as_u64()
        .context("Missing window PID")?
        .try_into()?;
    ensure!(
        window["visible"] == true
            && window["active"] == true
            && registered_peer(pid.as_fd(), number)?.as_ref() == expected,
        "Unexpected window: {window}"
    );
    Ok(())
}

async fn toggle_and_quit(input: &mut BufReader<UnixStream>, visit: u64) -> Result<()> {
    // These are the accelerators in galculator's main_frame.ui.
    screen(
        input,
        2 * visit + 2,
        json!([
            {"do":"press", "keys":"Ctrl+M"}, {"do":"press", "keys":"Ctrl+Q"}
        ]),
    )
    .await?;
    Ok(())
}

fn check_menu(config: &Path, first: &mut Option<String>) -> Result<()> {
    let settings = fs::read_to_string(config.join("galculator/galculator.conf"))
        .context("Missing private galculator settings")?;
    let menu = settings
        .lines()
        .filter_map(|s| s.split_once('='))
        .find(|(k, _)| k.trim() == "show_menu_bar")
        .context("Missing menu setting")?
        .1
        .trim();
    ensure!(!menu.is_empty());
    // An app that forgets the previous setting writes the same value twice.
    if let Some(previous) = first.replace(menu.to_owned()) {
        ensure!(previous != menu, "galculator forgot its saved menu setting");
    }
    Ok(())
}

// Run before creating the managed profile. This ordinary guest user has
// a separate compositor and an empty home. Use a non-default config path
// so that a successful visit really checks XDG_CONFIG_HOME.
async fn control(path: &Path) -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    let config = home.join("settings");
    let cache = home.join(".cache");
    let runtime = root.path().join("display");
    for dir in [&home, &config, &cache] {
        fs::create_dir(dir)?;
        chown(dir, Some(OWNER), Some(OWNER))?;
    }
    let (mut compositor, _pins, input) = display::private(&runtime, OWNER, true).await?;
    let input = input.context("Missing private screen")?;
    input.set_nonblocking(true)?;
    let mut input = BufReader::new(UnixStream::from_std(input)?);
    let mut first = None;
    for visit in 0..2 {
        let mut child = Command::new(path)
            .env_clear()
            .envs(doma_launch_proof::launch::display_graphics()?)
            .current_dir(&home)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_CACHE_HOME", &cache)
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("TMPDIR", &runtime)
            .env("WAYLAND_DISPLAY", "wayland-direct")
            .env("XDG_SESSION_TYPE", "wayland")
            .env("LC_ALL", "C")
            .uid(OWNER)
            .gid(OWNER)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let id = child.id().context("Missing control process")?;
        let pid = pidfd_open(Pid::from_raw(id.try_into()?).unwrap(), PidfdFlags::empty())?;
        tokio::select! {
            result = child.wait() => bail!("Control exited before showing a window: {}", result?),
            result = focused(&mut input, visit, &pid, None) => result?,
        }
        toggle_and_quit(&mut input, visit).await?;
        let status = child.wait().await?;
        ensure!(status.success(), "Control failed: {status}");
        check_menu(&config, &mut first)?;
    }
    compositor.kill().await?;
    println!("Ordinary galculator showed both windows and reopened the XDG menu setting.");
    Ok(())
}

pub async fn prove() -> Result<()> {
    let (guest, path) = ProfileGuest::calculator()?;
    control(&path)
        .await
        .context("Ordinary galculator control")?;
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    chown(&home, Some(OWNER), Some(OWNER))?;
    let fixture = Fixture::launcher(root.path()).await?;
    fixture.first_window(APP, true, Level::No).await?;
    let original = profile::Original::prepare(&home, APP)?;
    let (mut compositor, pins, input) =
        display::private(&root.path().join("display"), OWNER, true).await?;
    let input = input.context("Missing private screen")?;
    input.set_nonblocking(true)?;
    let mut input = BufReader::new(UnixStream::from_std(input)?);
    let config = home.join(".local/share/doma/rooms/galculator/home/.config");
    let offline = |_| async { Err(io::ErrorKind::PermissionDenied.into()) };
    let queue = Queue::bind(QUEUE).await?;
    queue.during(offline, async |routes| {
        let mut first = None;
        let mut saved = None;
        for attempt in 0..3 {
            let (launcher, _) = fixture.connection(1).await?;
            let result = launcher.run_profile_guest(
                &guest,
                &home,
                routes,
                |group, live| {
                    ensure!(attempt != 0, "Cancel unexpectedly admitted galculator");
                    let app = live.answers().borrow().0.clone();
                    ensure!(app.decided && !app.everything &&
                        Kind::ALL.into_iter().all(|k| app.level(k) == Level::No));
                    if let Some(previous) = saved.replace(app.levels.clone()) {
                        ensure!(previous == app.levels);
                    }
                    pins.attach(group, live)
                },
                async |broker, _, pid, _line| {
                    let visit = attempt - 1;
                    let mut wait = Box::pin(broker.wait_for_exit(pid.try_clone()?));
                    tokio::select! {
                        result = &mut wait => bail!("galculator exited before showing a window: {:?}", result?),
                        result = focused(&mut input, visit, &pid, Some(broker.group().identity())) => result?,
                    }
                    println!("galculator showed a verified window on visit {attempt}.");
                    toggle_and_quit(&mut input, visit).await?;
                    wait.await
                },
            ).await?;
            original.unchanged(&home, APP)?;
            if attempt == 0 {
                ensure!(matches!(result, Outcome::Cancelled));
                ensure!(!fixture.service.app(APP)?.decided);
                ensure!(!config.join("galculator").try_exists()?);
                println!("Cancel left galculator unopened and its permissions undecided.");
                continue;
            }
            ensure!(matches!(result, Outcome::Exited(status) if status.exit_status() == Some(0)));
            if attempt == 1 {
                fixture.close_first_window().await?;
            }
            ensure!(saved.as_ref() == Some(&fixture.service.app(APP)?.levels));
            check_menu(&config, &mut first)?;
        }
        Ok::<_, anyhow::Error>(())
    }).await?;
    compositor.kill().await?;
    println!(
        "galculator reopened its private XDG settings in a populated Home with all permissions refused."
    );
    Ok(())
}
