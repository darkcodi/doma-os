//! Two launches from the permission service to revocation on a private network.
use super::*;
use doma_launch_proof::launch::Tool;
use doma_launch_proof::picker;
use doma_permissions::{Address, Change, From, Kind, Program};
use doma_room::managed::Broker;
use doma_room_net::{netlink, shared::Queue};
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::cell::RefCell;
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::Path;
use std::rc::Rc;

pub const OWNER: u32 = 65534;
pub const LAUNCHER: &str = "/opt/proof/doma-room";
pub(super) use doma_room::managed::network::QUEUE;

pub(super) fn install() -> Result<()> {
    netlink::Netlink::open()?.change(netlink::turn_on(1, 0))?;
    doma_room::managed::network::install_guest()
}

pub(super) async fn expect(line: &tokio::net::UnixDatagram, wanted: u8) -> Result<()> {
    let mut data = [0; 512];
    let n = line.recv(&mut data).await?;
    ensure!(
        data[..n] == [wanted],
        "{}",
        String::from_utf8_lossy(&data[..n])
    );
    Ok(())
}

pub async fn prove(cargo: bool, push: bool) -> Result<()> {
    // In this guest libc defaults to DNS on loopback. Do not run with
    // another name service or an independent source of host addresses.
    for path in [
        "/run/nscd/socket",
        "/var/run/nscd/socket",
        "/etc/nsswitch.conf",
        "/etc/resolv.conf",
        "/etc/hosts",
    ] {
        ensure!(!fs::exists(path)?, "Unexpected resolver input: {path}");
    }
    install()?;
    unrelated_owner().await?;
    run_launcher(cargo.then_some(if push { "--push" } else { "--cargo" })).await?;
    if !cargo {
        #[cfg(feature = "nested-proof")]
        nested::prove().await?;
        Box::pin(sign_in::both()).await?;
    }
    Ok(())
}

pub(super) async fn run_launcher(mode: Option<&str>) -> Result<()> {
    // Just as in the service's private bus tests, the disposable launcher
    // has the real role's executable name. Leave the driver in place.
    fs::hard_link("/opt/proof/managed", LAUNCHER)?;
    let mut launcher = tokio::process::Command::new(LAUNCHER);
    launcher.arg("--isolated").args(mode);
    let status = launcher.kill_on_drop(true).status().await?;
    ensure!(status.success(), "The managed launcher failed: {status}");
    Ok(())
}

pub async fn workers(cargo: bool, push: bool) -> Result<()> {
    launch(false, cargo, false).await?;
    launch(true, cargo, push).await
}

// The queue is absent. An ordinary process of the same owner must still
// reach a local service without passing through any managed app's Gate.
async fn unrelated_owner() -> Result<()> {
    use rustix::{
        process::{Gid, Uid},
        thread,
    };
    let server = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let address = server.local_addr()?;
    std::thread::spawn(move || -> io::Result<()> {
        thread::set_thread_groups(&[])?;
        let (uid, gid) = (Uid::from_raw(OWNER), Gid::from_raw(OWNER));
        thread::set_thread_res_gid(gid, gid, gid)?;
        thread::set_thread_res_uid(uid, uid, uid)?;
        std::net::UdpSocket::bind("127.0.0.1:0")?.send_to(b"u", address)?;
        Ok(())
    })
    .join()
    .unwrap()?;
    let mut bytes = [0; 2];
    ensure!(
        timeout(Duration::from_secs(1), server.recv(&mut bytes)).await?? == 1 && bytes[0] == b'u'
    );
    println!("An unrelated process of the same owner reached loopback with the queue unbound.");
    Ok(())
}

fn deny_site(fixture: &Fixture, app: &str) -> Result<()> {
    fixture.service.change(
        app,
        &[Change::Address {
            address: Address {
                address: "deny.example".into(),
                allow: false,
                last_used: None,
                until_closed: false,
            },
        }],
    )?;
    Ok(())
}

async fn launch(xdg: bool, cargo: bool, push: bool) -> Result<()> {
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let app = format!("proof.{digest}");
    let grep = std::env::var("DOMA_PROOF_GREP")?;
    let denied = std::env::var("DOMA_PROOF_DENIED")?;
    let mut tools = vec![
        Tool::installed(Path::new(&grep))?,
        Tool::installed(Path::new(&denied))?,
    ];
    if cargo {
        tools.push(Tool::guest_cargo()?);
    }
    let root = tempfile::tempdir()?;
    if xdg {
        profile::directory(root.path(), Path::new(&grep))?;
    }
    let fixture = Fixture::launcher(root.path()).await?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    for folder in ["work", "other"] {
        fs::create_dir_all(home.join(folder))?;
        let path = home.join(folder).join("note");
        fs::write(&path, if folder == "work" { "n" } else { "outside\n" })?;
        chown(path, Some(OWNER), None)?;
    }
    chown(&home, Some(OWNER), Some(OWNER))?;
    if !cargo {
        let saved = home.join("saved");
        fs::create_dir(&saved)?;
        chown(&saved, Some(OWNER), Some(OWNER))?;
        fs::write(saved.join("note"), "remembered")?;
        chown(saved.join("note"), Some(OWNER), Some(OWNER))?;
        fixture.remember_project(&app)?;
    }
    #[cfg(feature = "cargo-proof")]
    let mut project_build = if cargo && xdg {
        Some(cargo::Project::prepare(home.join("work")).await?)
    } else {
        None
    };
    let original = xdg
        .then(|| profile::Original::prepare(&home, &app))
        .transpose()?;
    let runtime = root.path().join("display");
    let (mut compositor, pins, input) = display::private(&runtime, OWNER, !xdg).await?;
    if xdg && !cargo {
        Box::pin(profile::first::prove(&fixture, &home, &digest, &pins)).await?;
    }
    let queue = Queue::bind(QUEUE).await?;
    deny_site(&fixture, &app)?;
    let allow = |name: &str| Change::Program {
        program: Program {
            program: name.into(),
            from: From::YourApps,
            answer: Some(Level::Yes),
            last_started: None,
            until_closed: false,
        },
    };
    fixture.service.change(&app, &[allow("grep")])?;
    if cargo && xdg {
        // A tool needs a Yes before its inode can be pinned for execution.
        fixture.service.change(&app, &[allow("cargo")])?;
    }
    if push {
        for name in ["git", "ssh"] {
            let path = Path::new("/run/current-system/sw/bin")
                .join(name)
                .canonicalize()?;
            tools.push(Tool::installed(&path)?);
            fixture.service.change(&app, &[allow(name)])?;
        }
    }
    let (opening, service) = Box::pin(fixture.open(&digest)).await?;
    let doma_room::managed::Opening {
        group,
        live,
        image,
        run,
    } = opening;
    ensure!(image.for_app("another").is_err());
    let who = group.identity().clone();
    let live = pins.attach(&group, live)?;
    drop(pins);
    let (live, builds) = builds::start(root.path(), &group, live).await?;
    #[cfg(feature = "push-proof")]
    let (live, agent, mut sources) = if push {
        let (server, listener, sources) = capture::private(root.path()).await?;
        // Only a registry connection. Git and SSH never need native stream buffers.
        let live = live.with_capture(&group, OWNER, server, listener)?;
        let (live, agent) = push::Agent::start(root.path(), &group, live)?;
        (live, Some(agent), Some(sources))
    } else {
        (live, None, None)
    };
    let mut source = display::offer(&runtime, OWNER, input.is_some()).await?;
    // This process is also the fixture's trusted picker. Pin it before
    // starting the worker. No PID from the wire is ever trusted.
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let mut broker = Broker::install(group, portal, home.clone())?;
    let reads = !xdg && !cargo;
    if reads {
        let inbox = home.join("Inbox");
        fs::create_dir(&inbox)?;
        chown(&inbox, Some(OWNER), Some(OWNER))?;
        for leaf in ["poem", "letter", ".hidden"] {
            let file = inbox.join(leaf);
            fs::write(&file, leaf)?;
            chown(file, Some(OWNER), Some(OWNER))?;
        }
        broker.watch_reads(&inbox)?;
        fixture.service.change(
            &app,
            &[Change::Level {
                kind: Kind::Folders,
                level: Level::Ask,
            }],
        )?;
    }
    let mut child = None;
    let mut finished = None;
    let exercise = async {
        let args = [
            if cargo { "--cargo-worker" } else { "--worker" }.into(),
            grep.into(),
            denied.into(),
            broker.group().registration().as_os_str().into(),
            if xdg { app.as_str() } else { "" }.into(),
        ];
        let (exit, line) = if xdg {
            broker
                .launch_xdg(&live, &image, OWNER, &args, &tools)
                .await?
        } else {
            broker.launch(&live, &image, OWNER, &args, &tools).await?
        };
        // SAFETY: AsyncFd takes ownership and keeps the pidfd stable.
        let exit = child.insert(unsafe { tokio::io::unix::AsyncFd::register(exit)? });
        tokio::select! {
            biased;
            _ = exit.readable() => anyhow::bail!("The verified executable ended before its first access."),
            result = expect(&line, b'r') => result?,
        }
        ensure!(doma_launch_proof::registered(exit.get_ref().as_fd())?.as_ref() == Some(&who));
        if !cargo {
            ensure!(fs::read(home.join("saved/note"))? == b"remembered");
            println!(
                "The saved project was read-only before selection. Other projects stayed closed."
            );
        }
        if !xdg && !cargo {
            Box::pin(lifetime::prove(exit.get_ref().as_fd(), &who)).await?;
        }
        if let Some(original) = &original {
            original.check(&home, &app)?;
        }
        if let Some(input) = input {
            ensure!(live.answers().borrow().0.level(Kind::Clipboard) == Level::No);
            tokio::task::spawn_blocking(move || window::ctrl_v(input)).await??;
            // The compositor permits multiple formats for two seconds.
            // Keep the very same source live through that deadline or an
            // empty read could just mean that the source disappeared.
            let expires = tokio::time::Instant::now() + Duration::from_secs(2);
            line.send(b"v").await?;
            expect(&line, b'v').await?;
            if let Ok(exit) = tokio::time::timeout_at(expires, source.wait()).await {
                anyhow::bail!("The clipboard source ended early: {:?}", exit?);
            }
            line.send(b"n").await?;
            expect(&line, b'r').await?;
            ensure!(live.answers().borrow().0.level(Kind::Clipboard) == Level::No);
            println!(
                "One Ctrl+V allowed both selections. Both were refused again after two seconds."
            );
        }
        // Retry the refused Cargo request and the same paste offer once the
        // supervised launch has both new answers.
        fixture.service.change(
            &app,
            &[
                allow("cargo"),
                Change::Level {
                    kind: Kind::Clipboard,
                    level: Level::Yes,
                },
            ],
        )?;
        live.answers()
            .wait_for(|(app, _)| {
                app.level(Kind::Clipboard) == Level::Yes
                    && app
                        .programs
                        .iter()
                        .any(|p| p.program == "cargo" && p.answer == Some(Level::Yes))
            })
            .await?;
        line.send(b"p").await?;
        expect(&line, b'c').await?;
        ensure!(source.wait().await?.success());
        display::paste(&runtime, OWNER).await?;
        let picker = async {
            Fixture::choose_on(&service, &run).await?;
            let project = home.join("work");
            tokio::task::spawn_blocking(move || {
                picker::confirm(&who, vec![project], picker::Access::Change)
            })
            .await??;
            Ok(())
        };
        if reads {
            Box::pin(fixture.reads(&app, &line, picker)).await?;
            println!(
                "The first read resumed once. Its sibling was refused. An unrelated open and the picker finished while questions waited."
            );
        } else {
            picker.await?;
        }
        line.send(b"g").await?;
        expect(&line, b'e').await?;
        ensure!(fs::read(home.join("work/note"))? == b"y");
        fs::write(home.join("work/note"), "outside\n")?;
        #[cfg(feature = "cargo-proof")]
        if let Some(build) = &project_build {
            build.edit()?;
        }
        line.send(if cargo && xdg { b"B" } else { b"x" }).await?;
        expect(&line, b'b').await?;
        #[cfg(feature = "cargo-proof")]
        if let Some(build) = &mut project_build {
            build.verify().await?;
        }
        #[cfg(feature = "push-proof")]
        if let Some(agent) = agent {
            agent
                .exercise(&line, &home.join("work/managed_example"))
                .await?;
        }
        builds.check_peer_and_stop().await?;
        #[cfg(feature = "push-proof")]
        if push {
            ensure!(live.answers().borrow().0.level(Kind::Microphone) == Level::No);
            push::adopt(root.path(), broker.group(), exit, &line).await?;
        }
        expect(&line, b'y').await?;
        if push {
            ensure!(fs::read(home.join("work/note"))? == b"child");
            ensure!(fs::read(home.join("other/note"))? == b"outside\n");
        }
        // Cancelling the work must not close stdin and let the worker
        // exit on EOF before the broker kills the group.
        finished = Some(line);
        fixture.revoke(&app)?;
        std::future::pending().await
    };
    // The offline resolver answers every name. Only the app's gate can
    // refuse one. Check which queries actually crossed that boundary.
    let resolver = Rc::new(RefCell::new(Resolver::default()));
    if push {
        // Prewarm the guest cache before the worker's first query.
        let mut server = resolver.borrow_mut();
        server.answer("deny.example".into());
        server.queries.clear();
    }
    let server = resolver.clone();
    let lookup = move |name: String| std::future::ready(Ok(server.borrow_mut().answer(name)));
    // Keep a single copy of the project and push state through the nested
    // network, clipboard and capture supervision futures.
    let result = broker.run(&live, queue, lookup, Box::pin(exercise)).await;
    let Some(exit) = child else {
        broker.finish()?;
        anyhow::bail!("No child started: {:?}", result?);
    };
    exit.readable().await?.retain_ready();
    let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
    broker.finish()?;
    compositor.kill().await?;
    #[cfg(feature = "push-proof")]
    if let Some(sources) = &mut sources {
        for server in sources.iter_mut().rev() {
            server.kill().await?;
        }
    }
    eprintln!("Managed process status: {status:?}");
    eprintln!(
        "Names sent to the offline resolver: {:?}",
        resolver.borrow().queries
    );
    ensure!(
        result? == End::Revoked
            && finished.is_some()
            && status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL)
    );
    let resolver = resolver.borrow();
    if push {
        ensure!(resolver.queries == ["libc.example", "site.example", "libc.example"]);
        ensure!(resolver.hits == ["libc.example"]);
        println!(
            "After Git, the worker exited. Its child kept only the selected project, received only the allowed cached name and saw no microphone. Revocation killed the child."
        );
    } else {
        ensure!(resolver.queries == ["libc.example", "site.example"]);
    }
    if let Some(original) = original {
        original.check(&home, &app)?;
        println!(
            "Existing XDG contents, saved files, private read-only machine ID, unchanged launcher mounts and refused private data passed."
        );
    }
    println!(
        "Verified launch, rejected build peer, offline Doma Build handshake, Wayland sync, sealed keymap, denied and allowed paste, copy, external edit, inherited grep permissions, denied tool, DNS and revocation passed."
    );
    Ok(())
}

#[derive(Default)]
struct Resolver {
    cache: std::collections::HashMap<String, std::net::IpAddr>,
    queries: Vec<String>,
    hits: Vec<String>,
}

impl Resolver {
    fn answer(&mut self, name: String) -> Vec<std::net::IpAddr> {
        self.queries.push(name.clone());
        if let Some(&ip) = self.cache.get(&name) {
            self.hits.push(name);
            return vec![ip];
        }
        let ip = [203, 0, 113, 6].into();
        self.cache.insert(name, ip);
        vec![ip]
    }
}

#[tokio::test]
async fn denied_name_never_reaches_the_offline_resolver() -> Result<()> {
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new(root.path()).await?;
    let who = doma_launch_proof::Identity {
        app: "one".into(),
        group: 101,
    };
    deny_site(&fixture, &who.app)?;
    let live = fixture
        .live(&who, fixture.start(&who.app, Level::Yes).await?)
        .await?;
    let mut resolver = Resolver::default();
    let ip = std::net::IpAddr::from([203, 0, 113, 6]);
    ensure!(resolver.answer("deny.example".into()) == [ip]);
    ensure!(resolver.answer("libc.example".into()) == [ip]);
    let network = live.network();
    let mut lookup = |name| std::future::ready(Ok(resolver.answer(name)));
    ensure!(network.resolve("libc.example", &mut lookup).await? == [ip]);
    let denied = network.resolve("deny.example", &mut lookup).await;
    ensure!(denied.unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    ensure!(resolver.hits == ["libc.example"]);
    Ok(())
}

#[test]
fn combined_guest_keeps_launch_state_off_the_stack() {
    // Constructing these futures does not run guest setup or any system calls.
    const LIMIT: usize = 32 * 1024;
    let launch = size_of_val(&launch(true, true, true));
    let combined = size_of_val(&prove(true, true));
    assert!(
        launch < LIMIT && combined < LIMIT,
        "launch {launch} bytes, combined {combined} bytes"
    );
}
