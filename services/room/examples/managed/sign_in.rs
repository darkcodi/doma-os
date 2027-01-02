//! Two verified fixture workers on one queue. Neither worker is Firefox.
//! The caller never has the browser's channel or any way to address it.
mod client;
pub use client::worker;

use super::{
    End, Fixture, Level, display,
    kernel::{OWNER, QUEUE, expect},
    profile,
};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{
    group::Group,
    launch::{Callback, Verified},
};
use doma_permissions::Change;
use doma_room::{
    managed::Broker,
    outside::kinds::{About, Apps},
    workflow::sign_in::Handoff,
};
use doma_room_net::shared::{Queue, Routes};
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::{
    fs, io,
    net::TcpListener,
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt, chown},
    },
    time::{Duration, Instant},
};
use tokio::{io::unix::AsyncFd, net::UnixDatagram};

const START: &str = "https://issuer.example/start?redirect_uri=";
const APP: &str = "example://auth";
const LINK: &[u8] = b"example://auth?code=fixture&state=one";
const WEB: &str = "firefox";

pub(super) struct Handler(pub(super) String, pub(super) &'static str);

impl Apps for Handler {
    fn find(&self, kind: &str) -> Option<String> {
        (kind == self.1).then(|| self.0.clone())
    }
    fn about(&self, _: &str) -> Option<About> {
        unreachable!()
    }
    fn kind(&self, _: &str) -> Option<String> {
        unreachable!()
    }
}

type Worker = (OwnedFd, UnixDatagram);

pub async fn both() -> Result<()> {
    Queue::bind(QUEUE)
        .await?
        .during(
            |_| async { Err(io::ErrorKind::PermissionDenied.into()) },
            async |routes| {
                for side in ["app", "browser"] {
                    tokio::time::timeout(super::PAIR_LIMIT, Box::pin(pair(side, routes)))
                        .await
                        .with_context(|| format!("Timed out revoking the {side}."))??;
                }
                println!(
                    "Both sign-in pairs used the same queue, resolver socket and network namespace."
                );
                Ok(())
            },
        )
        .await
}

async fn pair(side: &str, routes: &Routes) -> Result<()> {
    let root = tempfile::tempdir()?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    chown(&home, Some(OWNER), Some(OWNER))?;
    let fixture = Fixture::new(root.path()).await?;
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let app = format!("proof.{digest}");
    let mut profiles = Vec::new();
    for id in [app.as_str(), WEB] {
        let original = profile::Original::signed_in(&home, id)?;
        let login = fs::File::open(profile::session(&home, id))?;
        profiles.push((id, original, login));
    }
    let exe = std::env::current_exe()?;
    let caller = Verified::open(&app, &exe, &digest)?;
    let browser = Verified::open(WEB, &exe, &digest)?;
    let first = fixture.start(&app, Level::Yes).await?;
    let second = fixture.start(WEB, Level::Yes).await?;
    let a = Group::create(1, &first.app, OWNER)?;
    let b = Group::create(2, &second.app, OWNER)?;
    let (mut compositor, pins) = display::pinned(&root.path().join("display"), OWNER).await?;
    let live = pins.attach(&a, fixture.live(a.identity(), first).await?)?;
    let web = pins.attach(&b, fixture.live(b.identity(), second).await?)?;
    let slot = Callback::reserve(&a)?;
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let one = Broker::install(a, portal.try_clone()?, home.clone())?;
    let two = Broker::install_browser(b, portal, home.clone())?;
    let mut workers = Vec::new();
    let mut finished = false;
    let result = one
        .run_pair(&live, (&two, &web), routes, async |handoff| {
            let args = [
                "--return".into(),
                slot.number().to_string().into(),
                app.as_str().into(),
            ];
            workers.push(
                one.launch_sign_in_xdg(&live, handoff, &caller, OWNER, &args, &slot)
                    .await?,
            );
            workers.push(
                two.launch_xdg(
                    &web,
                    &browser,
                    OWNER,
                    &["--return".into(), "browser".into(), app.as_str().into()],
                    &[],
                )
                .await?,
            );
            for (_, line) in &workers {
                expect(line, b'r').await?;
            }
            exercise(handoff, &slot, &workers[0], &workers[1], &fixture, &live).await?;
            finished = true;
            fixture.revoke(if side == "app" { &app } else { WEB })?;
            std::future::pending().await
        })
        .await;
    let mut killed = 0;
    for (pid, _line) in workers {
        // SAFETY: the owned pidfd remains stable until deregistration.
        let exit = unsafe { AsyncFd::register(pid)? };
        exit.readable().await?.retain_ready();
        let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
        if status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL) {
            killed += 1;
        }
    }
    one.finish()?;
    two.finish()?;
    compositor.kill().await?;
    ensure!(result? == End::Revoked && finished && killed == 2);
    for (id, original, login) in profiles {
        original.check(&home, id)?;
        let path = profile::session(&home, id);
        let now = fs::metadata(&path)?;
        let before = login.metadata()?;
        ensure!((now.dev(), now.ino()) == (before.dev(), before.ino()));
        ensure!(now.nlink() == 1 && fs::read_to_string(path)? == id);
    }
    ensure!(!home.join(".config/session").try_exists()?);
    println!(
        "Both workers reached the pinned display and used only their own existing XDG sessions in the shared home."
    );
    println!(
        "Verified fixture pair passed both returns and denied substitutions, cancellation, expiry and a second connection. Revoking the {side} stopped both groups."
    );
    Ok(())
}

async fn exercise(
    handoff: &Handoff<'_>,
    slot: &Callback,
    app: &Worker,
    web: &Worker,
    fixture: &Fixture,
    live: &doma_room::managed::Live,
) -> Result<()> {
    let peer = app.0.as_fd();
    let firefox = web.0.as_fd();
    let handler = Handler(handoff.caller.app.clone(), "x-scheme-handler/example");
    let wrong = Handler("other".into(), handler.1);
    ensure!(slot.listener(firefox).is_err());
    let listener = slot
        .listener(peer)
        .context("duplicate the caller's listener")?;
    let second = TcpListener::bind("127.0.0.1:0")?;
    let start = format!("{START}{APP}");
    let link = |socket: &TcpListener| -> io::Result<String> {
        Ok(format!("{START}http://{}/return", socket.local_addr()?))
    };
    let callback = link(&listener)?;
    let other = link(&second)?;
    let refuse = async |handler: &Handler, url: &str, socket: Option<&TcpListener>| -> Result<()> {
        let error = handoff
            .open(peer, firefox, handler, url, socket, async |_, _| {
                panic!("delivered a refused link")
            })
            .await
            .unwrap_err();
        ensure!(error.kind() == io::ErrorKind::PermissionDenied, "{error}");
        Ok(())
    };
    // Internet access alone does not authorize the caller to open a link.
    refuse(&handler, &start, None).await?;
    let mut answers = live.answers();
    fixture.service.change(
        &handler.0,
        &[Change::OpenWith {
            with: WEB.into(),
            level: Some(Level::Yes),
        }],
    )?;
    answers
        .wait_for(|(app, _)| app.open_level(WEB) == Level::Yes)
        .await?;
    refuse(&wrong, &start, None).await?;
    refuse(&handler, &other, Some(&listener)).await?;
    refuse(&handler, &callback, Some(&second)).await?;
    refuse(&handler, &other, Some(&second)).await?;
    let delivered = async |who: &doma_launch_proof::Identity, address: &str| {
        assert_eq!(who, handoff.browser);
        web.1.send(address.as_bytes()).await?;
        expect(&web.1, b'a').await.map_err(io::Error::other)?;
        Ok(())
    };
    handoff
        .open(peer, firefox, &handler, &start, None, delivered)
        .await
        .context("app link")?;
    let mut bytes = [0; 256];
    let n = web.1.recv(&mut bytes).await?;
    ensure!(&bytes[..n] == LINK);
    app.1.send(&bytes[..n]).await?;
    expect(&app.1, b'l').await?;

    let blocked = async |socket: &TcpListener| -> Result<()> {
        web.1
            .send(&socket.local_addr()?.port().to_be_bytes())
            .await?;
        expect(&web.1, b'n').await
    };
    let cancelled = handoff
        .open(
            peer,
            firefox,
            &handler,
            &callback,
            Some(&listener),
            async |_, _| Err(io::ErrorKind::ConnectionAborted.into()),
        )
        .await;
    ensure!(cancelled.unwrap_err().kind() == io::ErrorKind::ConnectionAborted);
    blocked(&listener).await.context("cancelled delivery")?;
    // A refused connection to another real port waits past the short grant.
    let lifetime = Duration::from_millis(50);
    handoff
        .network
        .callback(handoff.caller.group, &listener, lifetime)?;
    let granted = Instant::now();
    blocked(&second).await?;
    ensure!(granted.elapsed() > lifetime);
    blocked(&listener).await.context("expired grant")?;

    handoff
        .open(
            peer,
            firefox,
            &handler,
            &callback,
            Some(&listener),
            delivered,
        )
        .await
        .context("loopback link")?;
    expect(&app.1, b'y').await?;
    expect(&web.1, b'y').await?;
    blocked(&second).await.context("second port")?;
    blocked(&listener).await.context("second connection")?;
    Ok(())
}

#[test]
fn paired_launch_keeps_the_nested_supervisors_off_the_stack() {
    // Measure the actual paired launch without creating a queue or a group.
    fn bytes<F>(_: impl FnOnce(&'static str, &'static Routes) -> F) -> usize {
        size_of::<F>()
    }
    let size = bytes(pair);
    assert!(size < 32 * 1024, "paired launch {size} bytes");
}
