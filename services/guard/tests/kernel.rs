//! The real service with the real kernel, systemd and OpenSSH, as root. It changes the computer that it runs on, so only the small machine runs
//! it, without a build of Nix:
//!
//! ```sh
//! cargo test -p doma-guard-service --test kernel --no-run
//! cargo run -p doma-small-vm -- files target/debug/deps/kernel-… --with target/debug/doma-guard-service
//! ```

use doma_guard_service::files::places::FileId;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const AMBER: u32 = 1000;
const HOME: &str = "/home/amber";
const SERVICE: &str = "doma-guard-service.service";
const CALLS: [&str; 5] = [
    "busctl",
    "--system",
    "--json=short",
    "call",
    "os.doma.Guard",
];

fn root(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program)
        .args(arguments)
        .output()
        .expect(program);
    let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    assert!(
        output.status.success(),
        "{program} {arguments:?}: {said} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    said
}

/// As the owner. What it said, or why not.
fn amber(line: &str) -> Result<String, String> {
    let output = Command::new("timeout")
        .args(["-s", "KILL", "60", "bash", "-c", line])
        .uid(AMBER)
        .gid(AMBER)
        .env("HOME", HOME)
        .current_dir(HOME)
        .output()
        .unwrap();
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned()),
        false => Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
    }
}

fn shows(what: &str) -> String {
    root("systemctl", &["show", SERVICE, "--value", "-p", what])
}

fn until(what: &str, is: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is() {
        assert!(
            Instant::now() < end,
            "never happened: {what}. {}",
            root("journalctl", &["-n", "30", "--no-pager"])
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Something of the guard, as the owner asks for it.
fn asks(method: &str) -> Value {
    let line = format!(
        "{} /os/doma/Guard os.doma.GuardFiles1 {method}",
        CALLS.join(" ")
    );
    let said: Value = serde_json::from_str(&amber(&line).unwrap()).unwrap();
    serde_json::from_str(said["data"][0].as_str().unwrap()).unwrap()
}

/// The folder in the store of a program that everybody has.
fn package(program: &str) -> PathBuf {
    let real = fs::canonicalize(Path::new("/usr/bin").join(program)).unwrap();
    real.components().take(4).collect()
}

/// What `/var/lib/doma/guard/proven.json` has after the first look, because there is no Nix to ask in here.
fn proven() -> Value {
    let (openssh, all) = (package("ssh-keygen"), {
        // As much as the program loads, which is less than it needs, and enough.
        let loaded = root("ldd", &["/usr/bin/ssh-keygen"]);
        let paths = loaded
            .split_whitespace()
            .filter(|word| word.starts_with("/nix/store/"));
        let folders = paths.map(|path| {
            fs::canonicalize(path)
                .unwrap()
                .components()
                .take(4)
                .collect::<PathBuf>()
        });
        folders.collect::<Vec<PathBuf>>()
    });
    let name = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();
    let mut real = BTreeMap::new();
    for folder in all.iter().chain([&openssh]) {
        let held = fs::File::open(folder).unwrap();
        let FileId(_, number, since) = FileId::of(held.as_fd()).unwrap();
        real.insert(name(folder), json!([number, since]));
    }
    let needs: Vec<String> = real.keys().cloned().collect();
    json!({ "real": real, "needs": { name(&openssh): needs } })
}

/// A computer with an owner, a bus, and the service as `nix/modules/guard.nix` has it.
fn set_up() {
    let write = |place: &str, text: &str| {
        fs::create_dir_all(Path::new(place).parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    };
    let drive = Path::new(&std::env::var_os("DOMA_TEST_DRIVES").unwrap()).join("btrfs/amber");
    fs::create_dir_all(&drive).unwrap();
    fs::create_dir_all(HOME).unwrap();
    root("mount", &["--bind", drive.to_str().unwrap(), HOME]);
    root("chown", &["amber:amber", HOME]);
    let more = "messagebus:x:4:4:bus:/:/bin/false\ndoma-question:x:990:990:window:/:/bin/false\n";
    let passwd = fs::read_to_string("/etc/passwd").unwrap();
    write("/etc/passwd", &(passwd.replace("/tmp/amber", HOME) + more));
    write(
        "/etc/group",
        &(fs::read_to_string("/etc/group").unwrap() + "messagebus:x:4:\ndoma-question:x:990:\n"),
    );
    write("/etc/doma/system.json", r#"{"uid":1000}"#);
    write("/etc/nsswitch.conf", "passwd: files\ngroup: files\n");
    write(
        "/run/bus.conf",
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>system</type><listen>systemd:</listen><auth>EXTERNAL</auth>
<servicedir>/run/bus</servicedir>
<policy context="default"><allow user="*"/><allow own="*"/><allow send_type="method_call"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>"#,
    );
    std::os::unix::fs::symlink("/run", "/var/run").unwrap();
    let programs = std::env::var("DOMA_TEST_PROGRAMS").unwrap();
    let own = "/run/programs/doma-guard-service";
    fs::create_dir_all("/run/programs").unwrap();
    fs::copy(format!("{programs}/doma-guard-service"), own).unwrap();
    fs::set_permissions(own, fs::Permissions::from_mode(0o755)).unwrap();
    // Nix has nothing to say about anything new.
    for (name, says) in [("nix", "{}"), ("nix-store", ""), ("nix-instantiate", "[]")] {
        let place = Path::new("/run/programs/nix").join(name);
        write(
            place.to_str().unwrap(),
            &format!("#!/usr/bin/bash\necho '{says}'\n"),
        );
        fs::set_permissions(place, fs::Permissions::from_mode(0o755)).unwrap();
    }
    write(
        "/run/systemd/system/dbus.socket",
        "[Unit]\nDefaultDependencies=no\n[Socket]\nListenStream=/run/dbus/system_bus_socket\n",
    );
    write(
        "/run/systemd/system/dbus.service",
        "[Unit]\nDefaultDependencies=no\nRequires=dbus.socket\n[Service]\nType=notify\nNotifyAccess=main\n\
         ExecStart=/usr/bin/dbus-daemon --config-file=/run/bus.conf --nofork --nopidfile --systemd-activation\n\
         StandardError=append:/out/bus\n",
    );
    write(
        &format!("/run/systemd/system/{SERVICE}"),
        &format!(
            "[Unit]\nDefaultDependencies=no\nAfter=dbus.service\nWants=dbus.service\nStartLimitIntervalSec=0\n\
             [Service]\nType=dbus\nBusName=os.doma.Guard\nExecStart={own}\nEnvironment=PATH=/run/programs/nix\n\
             Restart=always\nRestartSec=100ms\nTimeoutStartSec=15s\nFileDescriptorStoreMax=128\nNotifyAccess=main\n\
             RuntimeDirectory=doma-guard\nRuntimeDirectoryPreserve=restart\nRuntimeDirectoryMode=0711\n\
             StateDirectory=doma/guard\nStateDirectoryMode=0700\nUMask=0077\nNoNewPrivileges=yes\nRestrictAddressFamilies=AF_UNIX\n\
             CapabilityBoundingSet=CAP_BPF CAP_DAC_OVERRIDE CAP_KILL CAP_PERFMON CAP_SETGID CAP_SETUID CAP_SYS_PTRACE\n\
             StandardOutput=append:/out/guard\nStandardError=append:/out/guard\n"
        ),
    );
    // Doma's bus can start it for others.
    write(
        "/run/bus/os.doma.Guard.service",
        &format!(
            "[D-BUS Service]\nName=os.doma.Guard\nExec=/bin/false\nUser=root\nSystemdService={SERVICE}\n"
        ),
    );
    fs::create_dir_all("/var/lib/doma/guard").unwrap();
    fs::write("/var/lib/doma/guard/proven.json", proven().to_string()).unwrap();
    root("systemctl", &["daemon-reload"]);
    root("systemctl", &["start", "dbus.socket", "dbus.service"]);
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn keys_and_a_large_folder_through_crashes() {
    if std::env::var_os("DOMA_TEST_VM").is_none() {
        eprintln!("This runs only in doma-small-vm.");
        return;
    }
    set_up();
    amber("mkdir -m 700 .ssh && ssh-keygen -q -t ed25519 -N '' -f .ssh/work && echo 'Host x' > .ssh/config").unwrap();
    amber("mkdir -p Documents && cd Documents && for a in $(seq 100); do mkdir $a; for b in $(seq 200); do : > $a/$b; done; done").unwrap();
    // As if somebody had added this folder before.
    let rules = json!({ "rules": { "on": true, "things": { "~/Documents": {} } } });
    fs::write("/var/lib/doma/guard/files.json", rules.to_string()).unwrap();
    let key = |program: &str| amber(&format!("{program} -y -f .ssh/work"));
    let public = key("ssh-keygen").unwrap();

    let start = Instant::now();
    root("systemctl", &["start", SERVICE]);
    println!("\n  ready after {:?}, with 20,000 files", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(8));
    assert_eq!(key("ssh-keygen").as_ref(), Ok(&public));
    let refused = |line: &str| {
        assert!(
            amber(line).unwrap_err().contains("Operation not permitted"),
            "{line}"
        )
    };
    refused("cat .ssh/work");
    refused("cat Documents/7/7");
    refused("mv .ssh other");
    assert_eq!(
        amber("cat .ssh/config && ls Documents | wc -l").unwrap(),
        "Host x\n100"
    );
    amber("echo more >> .ssh/config && mv .ssh/config .ssh/config~ && cp .ssh/config~ .ssh/config")
        .unwrap();
    // Its own file, but not as itself.
    amber("cp $(readlink -f /usr/bin/ssh-keygen) keygen && chmod +x keygen").unwrap();
    assert!(key("./keygen").is_err() && key("unshare -Ur ssh-keygen").is_err());
    // The library of somebody else takes the right away, and nothing else.
    amber("cp $(ldd $(readlink -f /usr/bin/ssh-keygen) | sed -n 's/.*libcrypto[^ ]* => \\([^ ]*\\) .*/\\1/p') libcrypto.so.3").unwrap();
    let with_other = key("LD_PRELOAD=$PWD/libcrypto.so.3 ssh-keygen");
    println!("  with another library: {with_other:?}");
    assert!(with_other.is_err());
    amber("LD_PRELOAD=$PWD/libcrypto.so.3 ssh-keygen -y -f <(echo) 2>&1; ssh-keygen -q -t ed25519 -N '' -f new && rm new new.pub").unwrap();

    // What the owner reads about it.
    let list = asks("Refused");
    let first = list
        .as_array()
        .unwrap()
        .iter()
        .find(|one| one["file"] == "~/.ssh/work" && one["who"] == "cat")
        .unwrap();
    assert_eq!(
        (first["thing"].as_str(), first["why"].as_str()),
        (Some("ssh-keys"), Some("not-listed"))
    );
    let foreign = list
        .as_array()
        .unwrap()
        .iter()
        .any(|one| one["why"] == "foreign-code" && one["from"] == "~");
    assert!(foreign, "{list}");
    let state = asks("State");
    assert_eq!(
        (state["on"].as_bool(), state["trouble"].as_str()),
        (Some(true), Some(""))
    );
    let log = fs::read_to_string("/var/lib/doma/guard/log.jsonl").unwrap();
    assert!(
        log.contains("~/.ssh/work") && log.contains("not-allowed"),
        "{log}"
    );

    // Whoever isn't a part of Doma may say none of these, and changes the list only with a click that nobody makes here.
    let room = r#"'{"app":"firefox","name":"Firefox","program":"/usr/bin/cat"}'"#;
    for lie in [
        "Here".to_owned(),
        "Settle s '{\"was-seen\":true,\"rules\":{\"on\":false}}'".into(),
        format!("Room s {room}"),
        "Picked sh '[\"/home/amber/.ssh/work\"]' 0".into(),
        "Trashed ss ssh-keys /home/amber/.local/share/Trash/files/x".into(),
        "Change s '{\"step\":\"turn-off\"}'".into(),
        "Allow t 1".into(),
    ] {
        let line = format!(
            "{} /os/doma/Guard os.doma.GuardFiles1 {lie}",
            CALLS.join(" ")
        );
        let said = amber(&line);
        // Nobody is signed in, so nobody can say yes.
        assert!(
            said.as_ref().map_or(true, |said| said.contains("nobody")),
            "{lie}: {said:?}"
        );
        refused("cat .ssh/work");
    }
    assert_eq!(asks("State")["on"].as_bool(), Some(true));

    // It is killed and restarted, while somebody tries to get in and `ssh-keygen` goes on working.
    let kept = shows("NFileDescriptorStore");
    println!("  systemd keeps {kept} descriptors");
    let (stop, through, stopped, tries) = (
        AtomicBool::new(false),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    );
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let line = "for i in $(seq 200); do cat .ssh/work Documents/7/7 2>/dev/null && echo in; done; true";
                through.fetch_add(amber(line).unwrap().lines().count(), Ordering::Relaxed);
                tries.fetch_add(200, Ordering::Relaxed);
            }
        });
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let line =
                    "for i in $(seq 20); do ssh-keygen -y -f .ssh/work >/dev/null || echo no; done";
                stopped.fetch_add(amber(line).unwrap().lines().count(), Ordering::Relaxed);
            }
        });
        for time in 1..=3 {
            root("systemctl", &["kill", "-s", "KILL", SERVICE]);
            until("the next one", || {
                shows("NRestarts") == time.to_string() && shows("ActiveState") == "active"
            });
        }
        root("systemctl", &["restart", SERVICE]);
        stop.store(true, Ordering::Relaxed);
    });
    println!(
        "  {} tries while it was gone",
        tries.load(Ordering::Relaxed)
    );
    assert_eq!(
        (
            through.load(Ordering::Relaxed),
            stopped.load(Ordering::Relaxed)
        ),
        (0, 0)
    );
    until("the old descriptors are gone", || {
        shows("NFileDescriptorStore") == kept
    });

    // At rest it sleeps.
    let pid = shows("MainPID");
    let wakeups = || {
        let tasks = fs::read_dir(format!("/proc/{pid}/task")).unwrap().flatten();
        let of = |task: fs::DirEntry| {
            let status = fs::read_to_string(task.path().join("status")).unwrap_or_default();
            let line = status.lines().find_map(|line| {
                line.strip_prefix("voluntary_ctxt_switches:")
                    .map(str::trim)
                    .map(String::from)
            });
            line.and_then(|line| line.parse::<u64>().ok()).unwrap_or(0)
        };
        tasks.map(of).sum::<u64>()
    };
    // It is still busy with what happened for a while.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let before = wakeups();
        std::thread::sleep(Duration::from_secs(5));
        if wakeups() == before {
            break;
        }
        assert!(Instant::now() < end, "it wakes up by itself");
    }

    // A folder that comes later, and one that is made anew. It is protected so soon that a second program is refused already.
    let new_file = || amber("mkdir -p .config/gh; : > .config/gh/$RANDOM");
    until("the folder of the token", || new_file().is_err());
    amber("mv .config other").unwrap_err();
    root("rm", &["-r", &format!("{HOME}/.config/gh")]);
    until("the new one", || new_file().is_err());
    amber(": > .config/other").unwrap();
    one_that_is_kept();

    // It ends again and again. Nothing opens, and systemd goes on trying.
    let own = "/run/programs/doma-guard-service";
    fs::rename(own, "/run/programs/real").unwrap();
    fs::write(own, "#!/usr/bin/bash\nexit 1\n").unwrap();
    fs::set_permissions(own, fs::Permissions::from_mode(0o755)).unwrap();
    root("systemctl", &["kill", "-s", "KILL", SERVICE]);
    let restarts = || shows("NRestarts").parse::<u32>().unwrap();
    let before = restarts();
    until("twenty tries", || restarts() > before + 20);
    refused("cat .ssh/work");
    assert_eq!(key("ssh-keygen").as_ref(), Ok(&public));
    fs::rename("/run/programs/real", own).unwrap();
    until("it is back", || shows("ActiveState") == "active");
    refused("cat .ssh/work");

    // Root can always turn it off, also while Explorer and others ask for it all the time.
    let is_over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut runtime = tokio::runtime::Builder::new_current_thread();
            let runtime = runtime.enable_all().build().unwrap();
            runtime.block_on(async {
                let files = doma_guard::files::Files::system().await.unwrap();
                while !is_over.load(Ordering::Relaxed) {
                    let _ = files.state().await;
                    let _ = files.here().await;
                }
            });
        });
        root("systemctl", &["stop", SERVICE]);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(shows("ActiveState"), "inactive");
        is_over.store(true, Ordering::Relaxed);
    });
    until("everything is open", || {
        amber("cat .ssh/work Documents/7/7").is_ok()
    });
    root("systemctl", &["start", SERVICE]);
    refused("cat .ssh/work");
    root("systemctl", &["stop", SERVICE]);
    until("everything is open again", || {
        amber("cat .ssh/work").is_ok()
    });
    the_next_one_finds_everything();
}

/// What a program can do so that a key is open after the next start: have a link lead somewhere else, rename a folder above, or wait until the
/// Trash is emptied. The rest of these is in `src/files/tests/around.rs`, with a made-up kernel.
fn the_next_one_finds_everything() {
    let refused = |line: &str| {
        let said = amber(line);
        let is_refused = said
            .as_ref()
            .is_err_and(|said| said.contains("Operation not permitted"));
        assert!(is_refused, "{line}: {said:?}");
    };
    amber("mkdir -p dotfiles evil .local/share/keyrings .local/share/Trash/files && echo x > .local/share/keyrings/login && echo x > .local/share/Trash/files/id").unwrap();
    amber("mv .ssh dotfiles/ssh && ln -s dotfiles/ssh .ssh").unwrap();
    amber("echo secret > Documents/7/7 && ln Documents/7/7 second").unwrap();
    amber("echo secret > .netrc && echo x > new").unwrap();
    // Only Explorer may say this, and there is none here.
    let file = "/var/lib/doma/guard/files.json";
    let mut kept: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    let trash = format!("{HOME}/.local/share/Trash/files");
    kept["in-trash"] = json!({ format!("{trash}/id"): { "thing": "ssh-keys", "trash": trash } });
    // A single file, as from the window for keys that lie around.
    kept["rules"]["things"]["~/.netrc"] = json!({});
    fs::write(file, kept.to_string()).unwrap();
    root("systemctl", &["start", SERVICE]);
    for line in [
        "cat dotfiles/ssh/work",
        "mv dotfiles other",
        "cat .local/share/Trash/files/id",
        "mv .local/share/Trash/files other",
        "mv .local/share other",
        "cat .netrc",
        "mv new .netrc",
        "rm -f .netrc",
        "ln .netrc other",
    ] {
        refused(line);
    }
    until("the second name", || amber("cat second").is_err());
    // Whoever may do it puts another file in its place, as editors do.
    let own = |name: &str| format!("{HOME}/{name}");
    root("chmod", &["600", &own("new")]);
    root("mv", &["-f", &own("new"), &own(".netrc")]);
    until("the file that was written anew", || {
        amber("cat .netrc").is_err()
    });

    // The link belongs to everybody. What it leads to now is protected, and what it led to before still is.
    amber("ln -sfn evil .ssh").unwrap();
    until("the other folder", || amber(": > evil/x").is_err());
    // The Trash is emptied.
    fs::remove_file(format!("{trash}/id")).unwrap();
    until("nothing is in the Trash", || {
        let kept = fs::read_to_string(file).unwrap();
        !kept.contains("Trash/files/id")
    });
    refused("mv .local/share other");
    // While the next one starts, nothing of it is open for a moment, not even by its second name.
    let (stop, through) = (AtomicBool::new(false), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let line =
                    "for i in $(seq 200); do cat second dotfiles/ssh/work 2>/dev/null; done; true";
                through.fetch_add(amber(line).unwrap().lines().count(), Ordering::Relaxed);
            }
        });
        for _ in 0..3 {
            root("systemctl", &["restart", SERVICE]);
        }
        stop.store(true, Ordering::Relaxed);
    });
    assert_eq!(through.load(Ordering::Relaxed), 0);
    for line in [
        "cat dotfiles/ssh/work",
        "mv dotfiles other",
        "mv .local/share other",
        "cat second",
    ] {
        refused(line);
    }
    let state = asks("State");
    let trouble = state["rows"][0]["trouble"].as_str().unwrap();
    assert!(trouble.contains("~/dotfiles/ssh"), "{trouble}");
    root("systemctl", &["stop", SERVICE]);
}

/// **Keep after restart** shows a copy of a folder in its place, which is another folder for the kernel. Every program can ask for that and wait
/// for it, so the copy has to be protected before it is shown.
fn one_that_is_kept() {
    let drives = std::env::var("DOMA_TEST_DRIVES").unwrap();
    let place = format!("{HOME}/.ssh");
    let copy = |name: &str| {
        let copy = format!("{drives}/btrfs/{name}");
        root("cp", &["-a", &place, &copy]);
        fs::write(format!("{copy}/here"), "secret\n").unwrap();
        root("chown", &["-R", "amber:amber", &copy]);
        copy
    };
    let is_refused =
        |line: &str| amber(line).is_err_and(|said| said.contains("Operation not permitted"));
    // As the folder helper has it, only that everybody gets into this one, to see when it is protected.
    fs::create_dir_all(format!("{drives}/btrfs/persistent/home/amber")).unwrap();
    fs::create_dir_all("/persistent").unwrap();
    let persistent = format!("{drives}/btrfs/persistent");
    root("mount", &["--bind", &persistent, "/persistent"]);
    let kept = "/persistent/home/amber/.ssh";
    for _ in 0..5 {
        let new = copy("new");
        // How often somebody can read what is in there from the moment on when it is shown.
        let waits = std::thread::spawn(|| {
            amber(
                "until [[ -e .ssh/here ]]; do :; done; for i in $(seq 1000); do read -r _ < .ssh/here && echo in; done 2>/dev/null; true",
            )
        });
        let looks = std::thread::spawn(move || {
            amber(&format!(
                "until [[ -e {kept}/here ]]; do :; done; since=${{EPOCHREALTIME/./}}; \
                 while read -r _ < {kept}/here; do :; done 2>/dev/null; echo $(( ${{EPOCHREALTIME/./}} - since ))"
            ))
        });
        std::thread::sleep(Duration::from_millis(500));
        fs::rename(new, format!("{persistent}/home/amber/.ssh")).unwrap();
        let open = looks.join().unwrap().unwrap();
        println!("  a copy is protected after {open} µs");
        assert!(is_refused(&format!("cat {kept}/here")));
        root("mount", &["--bind", kept, &place]);
        assert_eq!(waits.join().unwrap().unwrap(), "");
        assert!(amber("ssh-keygen -y -f .ssh/work").is_ok());
        root("umount", &["-l", &place]);
        fs::remove_dir_all(kept).unwrap();
    }
    // One from somewhere else, as when root mounts a drive there.
    let other = copy("other");
    root("mount", &["--bind", &other, &place]);
    until("the other folder", || is_refused("cat .ssh/here"));
    root("umount", &["-l", &place]);
    root("umount", &["-l", "/persistent"]);
    assert!(is_refused("cat .ssh/work"));
}
