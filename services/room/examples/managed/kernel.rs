//! Two launches from the permission service to revocation on a private network.
use super::*;
use doma_launch_proof::launch::{Tool, Verified};
use doma_launch_proof::{group::Group, picker};
use doma_permissions::{Address, Change, From, Kind, Program};
use doma_room::managed::Broker;
use doma_room_net::{netlink, shared::Queue};
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::cell::RefCell;
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;

pub const OWNER: u32 = 65534;
pub(super) const QUEUE: u16 = 1043;

pub(super) fn install() -> Result<()> {
    netlink::Netlink::open()?.change(netlink::turn_on(1, 0))?;
    // nft resolves the protected ancestor's cgroup ID when the rule is
    // loaded. Keep that ancestor for the entire guest, across broker exits.
    let groups = Path::new(doma_launch_proof::GROUPS);
    fs::create_dir(groups)?;
    doma_launch_proof::protected(groups)?;
    let name = groups.strip_prefix("/sys/fs/cgroup")?.to_str().unwrap();
    let mut nft = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    writeln!(
        nft.stdin.take().unwrap(),
        "table inet managed {{
        chain check {{
            type filter hook output priority filter; policy accept;
            socket cgroupv2 level 1 \"{name}\" meta l4proto {{ tcp, udp }} queue num {QUEUE}
            socket cgroupv2 level 1 \"{name}\" drop
        }}
    }}"
    )?;
    ensure!(nft.wait()?.success(), "nft refused the private test rules.");
    Ok(())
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
    launch(false, cargo, false).await?;
    launch(true, cargo, push).await?;
    if !cargo {
        #[cfg(feature = "nested-proof")]
        nested::prove().await?;
        Box::pin(sign_in::both()).await?;
    }
    Ok(())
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

async fn start(fixture: &Fixture, app: &str) -> Result<doma_permissions::Started> {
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
    fixture.start(app, Level::Yes).await
}

async fn launch(xdg: bool, cargo: bool, push: bool) -> Result<()> {
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let app = format!("proof.{digest}");
    let image = Verified::open(&app, &std::env::current_exe()?, &digest)?;
    ensure!(image.for_app("another").is_err());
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
    let fixture = Fixture::new(root.path()).await?;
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
    if xdg && !cargo {
        Box::pin(profile::first::prove(&fixture, &home, &digest)).await?;
    }
    let queue = Queue::bind(QUEUE).await?;
    let start = start(&fixture, &app).await?;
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
    let run = start.run.clone();
    let group = Group::create(1, &start.app, OWNER)?;
    let who = group.identity().clone();
    let live = fixture.live(&who, start).await?;
    let runtime = root.path().join("display");
    let (mut compositor, pins, input) = display::private(&runtime, OWNER, !xdg).await?;
    let live = pins.attach(&group, live)?;
    drop(pins);
    let (live, builds) = builds::start(root.path(), &group, live).await?;
    #[cfg(feature = "push-proof")]
    let (live, agent) = if push {
        let (live, agent) = push::Agent::start(root.path(), &group, live)?;
        (live, Some(agent))
    } else {
        (live, None)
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
            fixture.choose(&run).await?;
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
        expect(&line, b'y').await?;
        // Cancelling the work must not close stdin and let the worker
        // exit on EOF before the broker kills the group.
        finished = Some(line);
        fixture.revoke(&app)?;
        std::future::pending().await
    };
    // The offline resolver answers every name. Only the app's gate can
    // refuse one. Check which queries actually crossed that boundary.
    let names = Rc::new(RefCell::new(Vec::new()));
    let seen = names.clone();
    let lookup = move |name: String| {
        seen.borrow_mut().push(name);
        async { Ok(vec![[203, 0, 113, 6].into()]) }
    };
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
    eprintln!("Managed process status: {status:?}");
    eprintln!("Names sent to the offline resolver: {:?}", names.borrow());
    ensure!(
        result? == End::Revoked
            && finished.is_some()
            && status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL)
    );
    ensure!(names.borrow().as_slice() == ["libc.example", "site.example"]);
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

#[tokio::test]
async fn denied_name_never_reaches_the_offline_resolver() -> Result<()> {
    let root = tempfile::tempdir()?;
    let fixture = Fixture::new(root.path()).await?;
    let who = doma_launch_proof::Identity {
        app: "one".into(),
        group: 101,
    };
    let live = fixture.live(&who, start(&fixture, &who.app).await?).await?;
    let ip = [203, 0, 113, 6].into();
    let network = live.network();
    ensure!(
        network
            .resolve("libc.example", |_| async { Ok(vec![ip]) })
            .await?
            == [ip]
    );
    let denied = network
        .resolve("deny.example", |_| async { panic!("reached DNS") })
        .await;
    ensure!(denied.unwrap_err().kind() == io::ErrorKind::PermissionDenied);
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
