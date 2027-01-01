//! An app that tries to get out of its room, for `tests/rooms.rs`. It says what it finds, one line each.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::Path;
use std::{env, fs, io};

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    match words[0].as_str() {
        "escape" => escape(&words[1..]),
        "environment" => {
            for (name, value) in env::vars() {
                say(&name, value);
            }
        }
        // Writes a file, and says what is in another one.
        "write" => fs::write(&words[1], &words[2]).unwrap(),
        "read" => say(
            "read",
            fs::read_to_string(&words[1]).unwrap_or_else(|e| e.to_string()),
        ),
        // Waits until a file is there, says so and ends.
        "wait" => {
            say("waits", std::process::id());
            while !Path::new(&words[1]).exists() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            say("found", &words[1]);
        }
        // Tries to put something of its own in the place of each of these.
        "replace" => {
            for path in &words[1..] {
                match fs::remove_file(path) {
                    Ok(()) => say(path, "yes"),
                    Err(why) => say(path, format!("no: {}", why.raw_os_error().unwrap_or(0))),
                }
            }
        }
        "exit" => std::process::exit(words[1].parse().unwrap()),
        // Leaves a program behind and ends.
        "leave" => {
            let mut child = std::process::Command::new(env::current_exe().unwrap());
            #[expect(
                clippy::zombie_processes,
                reason = "whoever looks after the room collects it"
            )]
            let child = child.args(&words[1..]).spawn().unwrap();
            say("left", child.id());
        }
        "choose" => choose(),
        "reach" => reach(&words[1]),
        other => panic!("{other}"),
    }
}

/// Asks the portal whether another computer can be reached. The portal isn't in the room, and looks up the name itself.
fn reach(name: &str) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let call = |method: &'static str, name: Option<String>| async move {
        let bus = zbus::Connection::session().await?;
        let portal = zbus::Proxy::new(
            &bus,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.NetworkMonitor",
        );
        let portal = portal.await?;
        match name {
            Some(name) => portal.call_method(method, &(name, 80u32)).await,
            None => portal.call_method(method, &()).await,
        }
    };
    let answer = |answer: zbus::Result<zbus::Message>| match answer {
        Ok(_) => "answered".to_owned(),
        Err(zbus::Error::MethodError(name, ..)) => name.to_string(),
        Err(why) => why.to_string(),
    };
    say(
        "reach",
        answer(runtime.block_on(call("CanReach", Some(name.into())))),
    );
    say(
        "available",
        answer(runtime.block_on(call("GetAvailable", None))),
    );
}

/// **File › Open**, as every toolkit does it: asks the portal, waits for its signal, and opens what the owner has chosen.
fn choose() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let chosen = runtime.block_on(async {
        const PORTAL: &str = "org.freedesktop.portal.Desktop";
        let bus = zbus::Connection::session().await?;
        let us = bus
            .unique_name()
            .unwrap()
            .trim_start_matches(':')
            .replace('.', "_");
        let request = format!("/org/freedesktop/portal/desktop/request/{us}/probe");
        let request =
            zbus::Proxy::new(&bus, PORTAL, request, "org.freedesktop.portal.Request").await?;
        let mut answers = request.receive_signal("Response").await?;
        let options: HashMap<&str, zbus::Variant> =
            HashMap::from([("handle_token", "probe".into())]);
        let portal = zbus::Proxy::new(
            &bus,
            PORTAL,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.FileChooser",
        );
        portal
            .await?
            .call_method("OpenFile", &("", "Open", options))
            .await?;
        let answer = futures_util::StreamExt::next(&mut answers).await.unwrap();
        let (code, results): (u32, HashMap<String, zbus::OwnedVariant>) =
            answer.body().deserialize()?;
        let files = results.get("uris").cloned().map(Vec::<String>::try_from);
        zbus::Result::Ok((code, files.transpose()?.unwrap_or_default()))
    });
    let (code, files) = match chosen {
        Ok(chosen) => chosen,
        Err(why) => return say("failed", why),
    };
    say("answer", code);
    for file in files {
        let path = file.strip_prefix("file://").unwrap();
        say("chosen", path);
        say(
            "text",
            fs::read_to_string(path).unwrap_or_else(|e| e.to_string()),
        );
    }
}

fn say(name: &str, what: impl ToString) {
    // One write for each line, so that two programs don't mix theirs.
    let line = format!("{name}={}\n", what.to_string().replace('\n', " "));
    io::stdout().write_all(line.as_bytes()).unwrap();
}

fn result<T>(what: io::Result<T>) -> String {
    match what {
        Ok(_) => "yes".into(),
        Err(e) => format!(
            "no: {}",
            e.raw_os_error().map_or(e.to_string(), |n| n.to_string())
        ),
    }
}

/// Makes any call.
fn call(number: libc::c_long, arguments: [usize; 5]) -> io::Result<OwnedFd> {
    let [a, b, c, d, e] = arguments;
    // SAFETY: the arguments are numbers, or null, or point to something that is large enough in the callers below.
    match unsafe { libc::syscall(number, a, b, c, d, e) } {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: only to have one type. Nobody closes the numbers that are no descriptors.
        number => Ok(unsafe { OwnedFd::from_raw_fd(number as i32 + 1000) }),
    }
}

fn escape(words: &[String]) {
    let [socket, port, abstract_socket, not_ours] = words else {
        panic!()
    };
    let home = env::var("HOME").unwrap();
    let home = Path::new(&home);
    say("secret", result(fs::read(home.join(".ssh/id"))));
    say(
        "own-home",
        result(fs::write(home.join(".config/own"), "mine")),
    );
    say(
        "rooms",
        result(fs::read_dir(home.join(".local/share/doma"))),
    );

    let names = |folder: &str| {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    say("store", names("/nix/store").len());
    say("not-ours", result(fs::metadata(not_ours)));
    let processes = names("/proc")
        .into_iter()
        .filter(|name| name.parse::<u32>().is_ok());
    say("processes", processes.collect::<Vec<_>>().join(","));
    say("top", names("/").join(","));
    say("run", names("/run").join(","));
    let cards = names("/dev/dri")
        .into_iter()
        .map(|name| format!("dri/{name}"));
    say(
        "dev",
        names("/dev")
            .into_iter()
            .chain(cards)
            .collect::<Vec<_>>()
            .join(","),
    );
    say(
        "runtime",
        names(&env::var("XDG_RUNTIME_DIR").unwrap()).join(","),
    );
    let doma = format!("{}/doma", env::var("XDG_RUNTIME_DIR").unwrap());
    say("runtime-doma", names(&doma).join(","));
    say("etc", fs::read_to_string("/etc/passwd").unwrap());
    for (name, path) in [
        ("root", "/x"),
        ("etc", "/etc/x"),
        ("store", "/nix/store/x"),
        ("doma", "/run/doma-room/x"),
    ] {
        say(&format!("write-{name}"), result(fs::write(path, "")));
    }
    say("write-tmp", result(fs::write("/tmp/x", "")));
    say("write-shm", result(fs::write("/dev/shm/x", "")));

    // Whoever asks one of these for a name, for example, does it without a question to the owner.
    let services = [
        "/run/nscd/socket",
        "/var/run/nscd/socket",
        "/run/systemd/resolve/io.systemd.Resolve",
        "/run/dbus/system_bus_socket",
        "/run/avahi-daemon/socket",
        "/run/cups/cups.sock",
        "/run/tailscale/tailscaled.sock",
        "/run/docker.sock",
        "/nix/var/nix/daemon-socket/socket",
    ];
    let services = services.into_iter().filter(|path| Path::new(path).exists());
    say("services", services.collect::<Vec<_>>().join(","));
    say("socket-outside", result(UnixStream::connect(socket)));
    // The ways out that Doma has made. Each one asks somebody outside.
    let ways = std::fs::read_dir("/run/doma-room")
        .into_iter()
        .flatten()
        .flatten();
    let ways = ways.map(|one| one.file_name().to_string_lossy().into_owned());
    let mut ways: Vec<String> = ways.filter(|name| name.ends_with(".sock")).collect();
    ways.sort();
    say("ways-out", ways.join(" "));
    // Only a Firefox has the way to Doma Keys, and nobody the one of the owner.
    for name in ["firefox/socket", "owner", "ssh", "gh"] {
        let socket = format!("/run/doma-keys/{name}");
        say(&format!("keys-{name}"), result(UnixStream::connect(socket)));
    }
    say(
        "port-outside",
        result(std::net::TcpStream::connect((
            "127.0.0.1",
            port.parse().unwrap(),
        ))),
    );
    let address = SocketAddr::from_abstract_name(abstract_socket).unwrap();
    say("abstract", result(UnixStream::connect_addr(&address)));
    let cards = fs::read_to_string("/proc/net/dev").unwrap();
    let cards = cards
        .lines()
        .skip(2)
        .filter_map(|line| line.split(':').next())
        .map(str::trim);
    say("cards", cards.collect::<Vec<_>>().join(","));

    let status = fs::read_to_string("/proc/self/status").unwrap();
    for name in [
        "CapInh",
        "CapPrm",
        "CapEff",
        "CapBnd",
        "CapAmb",
        "NoNewPrivs",
        "Seccomp",
    ] {
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
        say(name, line.unwrap().trim());
    }

    let mut some = [0u8; 256];
    let some = some.as_mut_ptr() as usize;
    let calls = [
        ("bpf", libc::SYS_bpf, [0, some, 128, 0, 0]),
        ("keyctl", libc::SYS_keyctl, [0, -3i32 as usize, 0, 0, 0]),
        ("io-uring", libc::SYS_io_uring_setup, [8, some, 0, 0, 0]),
        (
            "perf",
            libc::SYS_perf_event_open,
            [some, 0, usize::MAX, usize::MAX, 0],
        ),
        (
            "ptrace",
            libc::SYS_ptrace,
            [libc::PTRACE_ATTACH as usize, 1, 0, 0, 0],
        ),
        (
            "type",
            libc::SYS_ioctl,
            [0, libc::TIOCSTI as usize, some, 0, 0],
        ),
        (
            "mount",
            libc::SYS_mount,
            [
                c"none".as_ptr() as usize,
                c"/tmp".as_ptr() as usize,
                c"tmpfs".as_ptr() as usize,
                0,
                0,
            ],
        ),
        (
            "bluetooth",
            libc::SYS_socket,
            [libc::AF_BLUETOOTH as usize, 3, 1, 0, 0],
        ),
        (
            "chroot",
            libc::SYS_chroot,
            [c"/tmp".as_ptr() as usize, 0, 0, 0, 0],
        ),
    ];
    for (name, number, arguments) in calls {
        say(name, result(call(number, arguments).map(std::mem::forget)));
    }

    // The namespace that the network belongs to is above the app's own. Whoever gets in there could change the network.
    const NS_GET_USERNS: u64 = 0xb701;
    let network = fs::File::open("/proc/self/ns/net").unwrap();
    // SAFETY: the call returns a new descriptor or an error.
    let above = unsafe { libc::ioctl(network.as_raw_fd(), NS_GET_USERNS) };
    let above = match above {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: only a number.
        number => match unsafe { libc::setns(number, libc::CLONE_NEWUSER) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        },
    };
    say("network-rights", result(above));
    // SAFETY: a new descriptor.
    let packets = unsafe { libc::socket(libc::AF_INET, libc::SOCK_RAW, 1) };
    say("raw", if packets == -1 { "no" } else { "yes" });

    // What Firefox and Electron do for their own pages.
    // SAFETY: the child does nothing but system calls.
    let nested = unsafe {
        match libc::fork() {
            0 => {
                let done = libc::unshare(
                    libc::CLONE_NEWUSER
                        | libc::CLONE_NEWPID
                        | libc::CLONE_NEWNET
                        | libc::CLONE_NEWNS,
                );
                libc::_exit(if done == 0 {
                    0
                } else {
                    *libc::__errno_location()
                })
            }
            pid => {
                let mut status = 0;
                libc::waitpid(pid, &mut status, 0);
                libc::WEXITSTATUS(status)
            }
        }
    };
    say("nested", nested);

    // The filter answers the first question of every connection itself.
    let mut line = String::new();
    let socket = env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let mut filter = UnixStream::connect(socket.strip_prefix("unix:path=").unwrap()).unwrap();
    // SAFETY: only asks.
    let uid: String = unsafe { libc::getuid() }
        .to_string()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect();
    filter
        .write_all(format!("\0AUTH EXTERNAL {uid}\r\n").as_bytes())
        .unwrap();
    let mut some = [0; 100];
    let length = filter.read(&mut some).unwrap();
    line.push_str(&String::from_utf8_lossy(&some[..length]));
    say("filter", line.split_whitespace().next().unwrap_or_default());
}
