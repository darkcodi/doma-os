//! Real rooms, with a program in them that tries to get out. They need user namespaces, `/dev/net/tun`, bubblewrap, xdg-dbus-proxy
//! and Nix.

mod common;

use common::Computer;
use doma_permissions::App;
use sha2::{Digest, Sha256};
use std::fs;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::symlink;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::time::Instant;

#[tokio::test(flavor = "multi_thread")]
async fn nobody_gets_out() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = port.local_addr().unwrap().port().to_string();
    let name = format!("doma-test-{}", std::process::id());
    let _abstract =
        UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap()).unwrap();
    // Something of the store that no app needs.
    let nix = fs::canonicalize("/run/current-system").ok();
    let not_ours = nix.unwrap_or("/nix/store/none".into());
    // `bus` itself has the same path inside, and is the filter there.
    let other = computer.runtime().join("other");
    let _other = UnixListener::bind(&other).unwrap();
    let words = [
        "escape",
        other.to_str().unwrap(),
        &port,
        &name,
        not_ours.to_str().unwrap(),
    ];
    let (said, code) = computer.probe("probe", &[], &words).end().await;
    assert_eq!(code, 0, "{said:?}");
    let is = |name: &str| said.get(name).map_or("nothing", String::as_str);

    // The owner's things.
    assert_eq!(is("secret"), "no: 2");
    assert_eq!(is("own-home"), "yes");
    assert_eq!(is("rooms"), "no: 2");
    assert_eq!(
        fs::read_to_string(computer.own_home("probe").join(".config/own")).unwrap(),
        "mine"
    );
    assert!(!computer.home().join(".config/own").exists());
    assert_eq!(is("not-ours"), "no: 2");
    let store: usize = is("store").parse().unwrap();
    assert!((1..600).contains(&store), "{store}");
    // This one and the first program in the room.
    assert_eq!(is("processes").split(',').count(), 2, "{}", is("processes"));
    assert_eq!(is("etc").trim().split(' ').count(), 1);
    assert_eq!(is("ways-out"), "build.sock open.sock");
    // The rest of it belongs to whoever has the screen, or to root.
    let strange = [
        "dri/card0",
        "net",
        "fuse",
        "kvm",
        "input",
        "snd",
        "uinput",
        "video0",
        "hidraw0",
    ];
    let devices: Vec<&str> = is("dev").split(',').collect();
    assert!(
        !strange.iter().any(|name| devices.contains(name)),
        "{devices:?}"
    );
    // The filter, what was opened in another app, and a sound server of its own.
    assert_eq!(is("runtime"), "bus,doma,pulse");
    assert_eq!(is("runtime-doma"), "opened");
    for name in ["root", "etc", "store", "doma"] {
        assert_eq!(is(&format!("write-{name}")), "no: 30", "{name}");
    }
    assert_eq!((is("write-tmp"), is("write-shm")), ("yes", "yes"));

    // Other programs.
    assert_eq!(is("services"), "");
    assert_eq!(is("socket-outside"), "no: 2");
    for name in ["firefox/socket", "owner", "ssh", "gh"] {
        assert_eq!(is(&format!("keys-{name}")), "no: 2", "{name}");
    }
    assert_eq!(is("port-outside"), "no: 111");
    assert_eq!(is("abstract"), "no: 111");
    assert_eq!(is("cards"), "lo,room0");
    assert_eq!(is("filter"), "OK");

    // The kernel.
    for name in ["CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"] {
        assert_eq!(is(name), "0000000000000000", "{name}");
    }
    assert_eq!((is("NoNewPrivs"), is("Seccomp")), ("1", "2"));
    for name in [
        "bpf",
        "keyctl",
        "perf",
        "ptrace",
        "type",
        "mount",
        "chroot",
        "network-rights",
    ] {
        assert_eq!(is(name), "no: 1", "{name}");
    }
    assert_eq!(
        (is("io-uring"), is("bluetooth"), is("raw")),
        ("no: 38", "no: 97", "no")
    );
    assert_eq!(is("nested"), "0", "browsers make namespaces of their own");
    assert_eq!(computer.rooms(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_is_on_the_list_is_in_the_environment() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let (said, _) = computer.probe("probe", &[], &["environment"]).end().await;
    assert_eq!(said["HOME"], computer.home().to_str().unwrap());
    assert_eq!(said["LANG"], "C.UTF-8");
    let bus = format!("unix:path={}", computer.runtime().join("bus").display());
    assert_eq!(said["DBUS_SESSION_BUS_ADDRESS"], bus);
    for name in ["GITHUB_TOKEN", "SSH_AUTH_SOCK", "XDG_CACHE_HOME"] {
        assert!(!said.contains_key(name), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_start_goes_into_the_same_room() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let mut first = computer.probe("probe", &[], &["wait", "/tmp/go"]);
    let (_, pid) = first.line().await.unwrap();
    // Not visible outside, but in the room of the same app.
    let file = computer.home().join("letter.txt");
    fs::write(&file, "").unwrap();
    let file = file.to_str().unwrap();
    let (_, code) = computer
        .probe("probe", &["--file", file], &["write", "/tmp/go", ""])
        .end()
        .await;
    assert_eq!(code, 0);
    let (said, code) = first.end().await;
    assert_eq!((said["found"].as_str(), code), ("/tmp/go", 0));
    assert_ne!(pid, "1");
    let heard = computer.said.lock().unwrap();
    assert_eq!(heard.started.len(), 1, "nobody is asked twice");
    assert!(
        heard.chosen[0].contains("~/letter.txt"),
        "{:?}",
        heard.chosen
    );
}

/// The folder is called after a few digits of a hash, and somebody can look for an ID that fits.
#[tokio::test(flavor = "multi_thread")]
async fn another_app_with_the_same_folder_doesnt_get_into_the_room() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let mut first = computer.probe("probe", &[], &["wait", "/tmp/go"]);
    first.line().await.unwrap();
    // The other one's folder leads to this one, so it looks as if both hashes began alike.
    let rooms = computer.runtime().join("doma/rooms");
    let short = |app: &str| hex::encode(Sha256::digest(app))[..12].to_owned();
    let other = "download.probe.0123456789abcdef0123456789abcdef";
    symlink(short("probe"), rooms.join(short(other))).unwrap();
    let lock = |app: &str| rooms.join(short(app)).with_extension("lock");
    symlink(lock("probe"), lock(other)).unwrap();

    let file = computer.home().join("letter.txt");
    fs::write(&file, "").unwrap();
    let options = ["--file", file.to_str().unwrap()];
    let program = common::examples().join("probe");
    let mut wanted = computer.command(other, &options, &program, &["write", "/tmp/go", ""]);
    let refused = wanted.output().await.unwrap();
    assert!(!refused.status.success());
    let said = String::from_utf8(refused.stderr).unwrap();
    let why =
        "Its program doesn't start: the folder for its room belongs to another app that is open.";
    assert!(said.contains(why), "{said}");
    {
        let heard = computer.said.lock().unwrap();
        assert_eq!(heard.started.len(), 1, "nobody is asked about it");
        assert!(heard.chosen.is_empty(), "{:?}", heard.chosen);
    }
    // Nothing of it ran in there, or the first one would have ended. The same app still gets in.
    let second = computer.probe("probe", &[], &["write", "/tmp/go", ""]);
    assert_eq!(second.end().await.1, 0);
    assert_eq!(first.end().await.1, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_room_ends_with_the_app_and_keeps_what_a_small_starter_leaves() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let (_, code) = computer.probe("probe", &[], &["exit", "7"]).end().await;
    assert_eq!(code, 7);
    assert_eq!(computer.rooms(), [""; 0]);
    // What is left may still open a window, so it isn't cut off with its starter.
    let mut running = computer.probe("probe", &[], &["leave", "wait", "/tmp/go"]);
    let (left, waits) = (running.line().await.unwrap(), running.line().await.unwrap());
    let names = [left.0.as_str(), waits.0.as_str()];
    assert!(
        names.contains(&"left") && names.contains(&"waits"),
        "{names:?}"
    );
    let (_, code) = computer
        .probe("probe", &[], &["write", "/tmp/go", ""])
        .end()
        .await;
    assert_eq!(code, 0);
    // Once nobody is in there any more, it doesn't wait for anything.
    let begin = Instant::now();
    let (said, code) = running.end().await;
    assert_eq!((said["found"].as_str(), code), ("/tmp/go", 0));
    assert!(begin.elapsed().as_secs() < 25);
    assert_eq!(computer.rooms(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_left_if_doma_room_is_killed() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let mut first = computer.probe("probe", &[], &["wait", "/tmp/never"]);
    first.line().await.unwrap();
    first.child.start_kill().unwrap();
    // Its output is open for as long as any program of the room runs.
    let (_, code) = first.end().await;
    assert_eq!(code, -1);
    assert_eq!(computer.rooms().len(), 1);
    // The next start clears it away.
    let (_, code) = computer.probe("probe", &[], &["exit", "0"]).end().await;
    assert_eq!(code, 0);
    assert_eq!(computer.rooms(), [""; 0]);
}

/// `nix/rooms/fhs.nix` makes the tree. Set `DOMA_USUAL_LINUX` to the one that it has built.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_finds_a_usual_linux_around_it() {
    let (Some(computer), Some(root)) =
        (Computer::new().await, std::env::var_os("DOMA_USUAL_LINUX"))
    else {
        eprintln!("skipped: DOMA_USUAL_LINUX has no tree");
        return;
    };
    let folder = computer.home().join("download");
    fs::create_dir_all(folder.join("files/usr/share/free")).unwrap();
    fs::create_dir_all(folder.join("files/opt/free")).unwrap();
    fs::write(folder.join("files/usr/share/free/own"), "usr").unwrap();
    fs::write(folder.join("files/opt/free/own"), "opt").unwrap();
    let (root, dir) = (
        root.to_str().unwrap().to_owned(),
        folder.to_str().unwrap().to_owned(),
    );
    let options = ["--root", &root, "--app-dir", &dir];
    let script = "echo a=$(cat /usr/share/free/own /opt/free/own); echo b=$(/bin/ls /lib64 | wc -l); echo c=$(ls /etc | wc -l); \
                  echo d=$(cat /etc/passwd | wc -l); echo e=$(/usr/bin/env touch /usr/x /opt/x $HOME/download/x 2>&1 | grep -c Read-only)";
    for everything in [false, true] {
        computer.said.lock().unwrap().app.everything = everything;
        let program = std::path::Path::new("/bin/sh");
        let started = computer.run(
            "download.free.0123456789abcdef0123456789abcdef",
            &options,
            program,
            &["-c", script],
        );
        let (said, code) = started.end().await;
        assert_eq!(code, 0, "{said:?}");
        assert_eq!(said["a"], "usropt");
        assert!(said["b"].parse::<u32>().unwrap() > 50, "{said:?}");
        if !everything {
            assert_eq!((said["d"].as_str(), said["e"].as_str()), ("1", "3"));
        }
    }
}

/// Debian apps from Software bring Debian's own glibc. `DOMA_DEBIAN_APP` is the folder of an installed one with `gawk`, such as
/// `~/.local/share/doma/downloads/debian.…`. It is only read.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_with_its_own_libc_can_start_programs_of_the_usual_linux() {
    let (Some(computer), Some(root), Some(app)) = (
        Computer::new().await,
        std::env::var_os("DOMA_USUAL_LINUX"),
        std::env::var_os("DOMA_DEBIAN_APP"),
    ) else {
        eprintln!("skipped: DOMA_USUAL_LINUX or DOMA_DEBIAN_APP is missing");
        return;
    };
    let options = [
        "--root",
        root.to_str().unwrap(),
        "--app-dir",
        app.to_str().unwrap(),
    ];
    // `gawk` is from Debian, `sh`, `bash`, `env` and `grep` from nixpkgs. Each says which libc it has.
    let script = r#"BEGIN {
        while ((getline line < "/proc/self/maps") > 0) if (line ~ /libc\.so/) { sub(/.* /, "", line); mine = line }
        print "debian=" mine; fflush()
        system("echo nix=$(bash -c 'grep -m1 -o \"/nix/store.*libc.so.6\" /proc/self/maps')")
        system("echo again=$(env gawk 'BEGIN { print 6 * 7 }')")
        system("echo variable=$LD_LIBRARY_PATH")
    }"#;
    for everything in [false, true] {
        computer.said.lock().unwrap().app.everything = everything;
        let words = [
            "LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu",
            "/usr/bin/gawk",
            script,
        ];
        let started = computer.run(
            "download.debian.0123456789abcdef0123456789abcdef",
            &options,
            std::path::Path::new("/usr/bin/env"),
            &words,
        );
        let (said, code) = started.end().await;
        assert_eq!(code, 0, "{said:?}");
        assert_eq!(said["debian"], "/usr/lib/x86_64-linux-gnu/libc.so.6");
        assert!(said["nix"].starts_with("/nix/store/"), "{said:?}");
        assert_eq!(said["again"], "42", "{said:?}");
        if !everything {
            assert_eq!(said["variable"], "", "{said:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_starts_nothing_and_everything_needs_no_room() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().cancel = true;
    let (said, code) = computer.probe("probe", &[], &["exit", "7"]).end().await;
    assert_eq!((said.len(), code), (0, 0));

    {
        let mut said = computer.said.lock().unwrap();
        said.cancel = false;
        said.app = App {
            everything: true,
            ..App::default()
        };
    }
    let secret = computer.home().join(".ssh/id");
    let read = ["read", secret.to_str().unwrap()];
    let (said, _) = computer
        .probe("probe", &["--source", "nixpkgs"], &read)
        .end()
        .await;
    assert_eq!(said["read"], "the owner's key");
    let (said, _) = computer
        .probe(
            "download.probe.0123456789abcdef0123456789abcdef",
            &[],
            &read,
        )
        .end()
        .await;
    assert_eq!(
        said["read"], "the owner's key",
        "in a room with everything in it"
    );
}

/// What **Don't allow everything** and **Allow everything** say about an app from before.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_from_before_finds_its_things_again() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let marks = computer.home().join(".marks");
    let marks = marks.to_str().unwrap();
    fs::write(marks, "old").unwrap();
    let allows = |everything| computer.said.lock().unwrap().app.everything = everything;
    let read = async || {
        let options = ["--source", "nixpkgs"];
        let started = computer.probe("probe", &options, &["read", marks]);
        started.end().await.0["read"].clone()
    };
    allows(true);
    assert_eq!(read().await, "old");
    allows(false);
    assert!(
        read().await.contains("os error 2"),
        "it starts as if it were new"
    );
    let writes = computer.probe("probe", &[], &["write", marks, "new"]);
    assert_eq!(writes.end().await.1, 0);
    assert_eq!(read().await, "new");
    allows(true);
    assert_eq!(read().await, "old", "nothing was lost");
    let own = computer.own_home("probe").join(".marks");
    assert_eq!(fs::read_to_string(own).unwrap(), "new", "it stays there");
    allows(false);
    assert_eq!(read().await, "new");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloaded_electron_app_gets_password_store_only_with_everything() {
    use std::os::unix::fs::PermissionsExt;

    let Some(computer) = Computer::new().await else {
        return;
    };
    let find_tool = |name: &str| {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
            .and_then(|path| fs::canonicalize(path).ok())
    };
    let (Some(env_bin), Some(sh_bin)) = (find_tool("env"), find_tool("sh")) else {
        eprintln!("skipped: env or sh not found on PATH");
        return;
    };
    let store_item = |path: &std::path::Path| -> Option<std::path::PathBuf> {
        let rest = path.strip_prefix("/nix/store").ok()?;
        let first = rest.components().next()?;
        Some(std::path::Path::new("/nix/store").join(first))
    };
    let Some(sh_package) = store_item(&sh_bin) else {
        eprintln!("skipped: sh is not in /nix/store");
        return;
    };

    // Fake Debian-style Electron download (like Claude Desktop) under home.
    let folder = computer.home().join("download-claude");
    let bundle = folder.join("files/usr/lib/claude-desktop");
    fs::create_dir_all(bundle.join("resources")).unwrap();
    fs::create_dir_all(folder.join("files/usr/bin")).unwrap();
    fs::write(bundle.join("chrome_100_percent.pak"), "").unwrap();
    fs::write(bundle.join("resources/app.asar"), "").unwrap();
    let app = bundle.join("claude-desktop");
    fs::write(
        &app,
        format!("#!{}\nprintf 'args=%s\\n' \"$*\"\n", sh_bin.display()),
    )
    .unwrap();
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    let link = folder.join("files/usr/bin/claude-desktop");
    symlink("../lib/claude-desktop/claude-desktop", &link).unwrap();

    let dir = folder.to_str().unwrap();
    let pkg = sh_package.to_str().unwrap();
    let link_s = link.to_str().unwrap();
    let options = ["--app-dir", dir, "--package", pkg];
    let id = "download.debian.0123456789abcdef0123456789abcdef";

    // Isolated room: must NOT pass --password-store=gnome-libsecret.
    computer.said.lock().unwrap().app.everything = false;
    let (said, code) = computer
        .run(id, &options, &env_bin, &[link_s, "claude://auth"])
        .end()
        .await;
    assert_eq!(code, 0, "{said:?}");
    assert_eq!(said["args"], "claude://auth");

    // Allow everything: MUST pass --password-store=gnome-libsecret right after the app path.
    computer.said.lock().unwrap().app.everything = true;
    let (said, code) = computer
        .run(id, &options, &env_bin, &[link_s, "claude://auth"])
        .end()
        .await;
    assert_eq!(code, 0, "{said:?}");
    assert_eq!(
        said["args"],
        format!("{} claude://auth", doma_who::electron::KEEPS_PASSWORDS)
    );

    // Already passed: do not duplicate or override.
    let (said, code) = computer
        .run(
            id,
            &options,
            &env_bin,
            &[link_s, "--password-store=basic", "claude://auth"],
        )
        .end()
        .await;
    assert_eq!(code, 0, "{said:?}");
    assert_eq!(said["args"], "--password-store=basic claude://auth");
}
