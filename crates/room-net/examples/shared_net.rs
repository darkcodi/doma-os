//! Explicit, privileged network proof. See docs/PROOF_NET.md. All IP traffic,
//! including the two test clients, stays in disposable network namespaces.

#[path = "../tests/common/mod.rs"]
mod common;
#[path = "shared_net/kernel.rs"]
mod kernel;

use common::{Owner, PRINTER, SITE, SITE6, World, at, ip};
use doma_permissions::Verdict::{No, Yes};
use doma_room_net::shared::{Network, Queue};
use kernel::App;
use rustix::mount::{MountFlags, MountPropagationFlags, mount, mount_bind, mount_change};
use rustix::thread::{UnshareFlags, unshare_unsafe};
use std::cell::OnceCell;
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::timeout;

const DOMAIN: &str = "site.example";
const QUEUE: u16 = 1042;
const DEADLINE: Duration = Duration::from_secs(20);

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--isolated") if rustix::process::geteuid().is_root() => (),
        Some(mode @ ("allow" | "deny")) if rustix::process::geteuid().as_raw() == 65534 => {
            return client(mode == "allow", args.next().unwrap().parse().unwrap());
        }
        _ => {
            return Err(io::Error::other(
                "This needs --isolated and a privileged test host.",
            ));
        }
    }
    // SAFETY: still single-threaded. Make all subsequent mount and network
    // changes private before opening any sockets or running nft.
    unsafe { unshare_unsafe(UnshareFlags::NEWNET | UnshareFlags::NEWNS)? };
    mount_change(
        "/",
        MountPropagationFlags::REC | MountPropagationFlags::PRIVATE,
    )?;
    for path in ["/run/nscd", "/var/run/nscd"] {
        if Path::new(path).is_dir() {
            mount("none", path, "tmpfs", MountFlags::RDONLY, None)?;
        }
    }
    for (path, setting) in [
        ("/etc/nsswitch.conf", "hosts: dns\n"),
        (
            "/etc/resolv.conf",
            "nameserver 127.0.0.1\noptions timeout:2 attempts:1\n",
        ),
    ] {
        let mut file = std::fs::File::from(rustix::fs::memfd_create(
            "dns",
            rustix::fs::MemfdFlags::CLOEXEC,
        )?);
        file.write_all(setting.as_bytes())?;
        mount_bind(format!("/proc/self/fd/{}", file.as_raw_fd()), path)?;
    }
    let world = World::new()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tokio::task::LocalSet::new()
        .block_on(&runtime, async { timeout(DEADLINE, prove(world)).await? })
}

fn install() -> io::Result<()> {
    let mut nft = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    // The only two unprivileged programs in this namespace have UID 65534.
    // Even a socket without a mark must go through the queue, where it loses.
    writeln!(
        nft.stdin.take().unwrap(),
        "table inet doma_network_proof {{
    chain check {{
        type filter hook output priority filter; policy accept;
        meta skuid 65534 meta l4proto {{ tcp, udp }} queue num {QUEUE}
        meta skuid 65534 drop
    }}
}}"
    )?;
    if !nft.wait()?.success() {
        return Err(io::Error::other("nft rejected the test rules"));
    }
    Ok(())
}

/// A shared resolver, like nsncd. On a miss ask the test network's DNS server.
/// Neither it nor that server sees a refused name.
async fn resolve(name: String, cache: Rc<OnceCell<Vec<IpAddr>>>) -> io::Result<Vec<IpAddr>> {
    assert_eq!(name, DOMAIN);
    if let Some(numbers) = cache.get() {
        return Ok(numbers.clone());
    }
    let resolver = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    resolver.connect(at(common::NAMES, 53)).await?;
    let mut numbers = Vec::new();
    for kind in [1, 28] {
        let query = common::question(&name, kind);
        resolver.send(&query).await?;
        let mut answer = [0; 512];
        let n = resolver.recv(&mut answer).await?;
        numbers.extend(common::found(&query, &answer[..n]).unwrap());
    }
    Ok(cache.get_or_init(|| numbers).clone())
}

async fn prove(world: World) -> io::Result<()> {
    let one = App::new(101)?;
    let two = App::new(102)?;
    let (yes, no) = (Arc::new(Owner::default()), Arc::new(Owner::default()));
    for owner in [&yes, &no] {
        owner.rule("internet", No);
        owner.rule("home", No);
    }
    yes.rule("internet site.example", Yes);
    let allowed = Rc::new(Network::new(one.id, yes.clone(), DEADLINE)?);
    let blocked = Rc::new(Network::new(two.id, no.clone(), DEADLINE)?);
    let apps = [(one.mark, allowed.clone()), (two.mark, blocked)];
    let queue = Rc::new(Queue::bind(QUEUE).await?);
    install()?;
    let cache = Rc::new(OnceCell::new());
    let resolver = {
        let cache = cache.clone();
        move |name| resolve(name, cache.clone())
    };
    let exercise = async {
        let counters = [SITE, SITE6, PRINTER]
            .map(|host| (world.echo(at(host, 8080)), world.echo_udp(at(host, 8080))));
        let callback = TcpListener::bind("127.0.0.1:0")?;
        let port = callback.local_addr()?.port();
        let cgroup = std::fs::read_to_string("/proc/self/cgroup")?;
        let ours = cgroup.trim().strip_prefix("0::/").unwrap();
        let group = std::fs::metadata(Path::new("/sys/fs/cgroup").join(ours))?.ino();
        assert!(allowed.callback(two.id, &callback, DEADLINE).is_err());
        allowed.callback(group, &callback, DEADLINE)?;
        let mut a = one.worker(true, port)?;
        assert_eq!(a.stdout.take().unwrap().read_u8().await?, 1);
        assert!(cache.get().is_some());
        // The second client knows both numbers already and has the same UID.
        let mut b = two.worker(false, port)?;
        assert!(b.wait().await?.success());
        assert!(no.looked() >= 5);
        for (i, (tcp, udp)) in counters.iter().enumerate() {
            let expected = usize::from(i < 2);
            assert_eq!((tcp.load(SeqCst), udp.load(SeqCst)), (expected, expected));
        }
        assert!(allowed.revoke()? >= 4);
        a.stdin.take().unwrap().write_all(&[1]).await?;
        assert!(a.wait().await?.success());
        println!("The two cgroups stayed separate and revocation ended the four connections.");
        Ok(())
    };
    tokio::select! {
        result = queue.serve(&apps, resolver) => result,
        result = exercise => result,
    }
}

fn client(allowed: bool, port: u16) -> io::Result<()> {
    let wait = Duration::from_millis(350);
    let addresses = (DOMAIN, 8080).to_socket_addrs();
    if allowed {
        let answers = addresses?.collect::<Vec<_>>();
        assert!(answers.contains(&at(SITE, 8080)) && answers.contains(&at(SITE6, 8080)));
    } else {
        assert!(addresses.is_err());
    }
    assert_eq!(
        TcpStream::connect_timeout(&at("127.0.0.1", port), wait).is_ok(),
        allowed
    );
    let mut active = Vec::new();
    for host in [SITE, SITE6, PRINTER] {
        let to = at(host, 8080);
        let tcp = TcpStream::connect_timeout(&to, wait);
        let udp = UdpSocket::bind(if ip(host).is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })?;
        udp.set_read_timeout(Some(wait))?;
        udp.connect(to)?;
        udp.send(&[19])?;
        let mut reply = [0];
        let received = udp.recv(&mut reply);
        if allowed && host != PRINTER {
            assert_eq!(received?, 1);
            assert_eq!(reply, [19]);
            let mut stream = tcp?;
            stream.set_read_timeout(Some(wait))?;
            stream.write_all(&[20])?;
            stream.read_exact(&mut reply)?;
            assert_eq!(reply, [20]);
            active.push((stream, udp));
        } else {
            assert!(tcp.is_err() && received.is_err());
        }
    }
    if allowed {
        std::io::stdout().write_all(&[1])?;
        std::io::stdout().flush()?;
        std::io::stdin().read_exact(&mut [0])?;
        for (mut stream, udp) in active {
            match stream.read(&mut [0]) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
                    ) => {}
                Ok(0) => (),
                other => panic!("TCP was still open: {other:?}"),
            }
            assert!(udp.take_error()?.is_some() || udp.peer_addr().is_err());
        }
    }
    Ok(())
}
