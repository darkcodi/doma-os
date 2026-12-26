//! **Try**, from the click to the last file, with stand-ins for Nix, QEMU and its helpers. `crates/preview` tests the
//! machine itself.

use doma_bus::ProfileProxy;
use doma_bus::types::{Job, JobState, Opened, PreviewRunning, SharedFile};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::future::Future;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(60);
const HASH: &str = "0123456789abcdfghijklmnpqrsvwxyz";
const LOCK: &str = r#"{"nodes":{"doma":{"original":{"type":"github","owner":"darkcodi","repo":"doma-os"},"locked":{"type":"github","owner":"darkcodi","repo":"doma-os","rev":"1111111111111111111111111111111111111111","narHash":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}},"root":{"inputs":{"doma":"doma"}}},"root":"root","version":7}"#;

fn write(path: impl AsRef<Path>, text: &str, mode: u32) {
    let path = path.as_ref();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
}

/// The service in a process of its own, on a message bus of its own.
struct Session {
    bus: Child,
    service: Child,
    profile: ProfileProxy<'static>,
    jobs: doma_bus::JobChangedStream,
}

impl Drop for Session {
    fn drop(&mut self) {
        for child in [&mut self.service, &mut self.bus] {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Session {
    async fn start(root: &Path, variables: &[(&str, PathBuf)]) -> Session {
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#,
            root.display()
        );
        write(root.join("bus.conf"), &config, 0o644);
        let mut bus = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(root.join("bus.conf"))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        let mut said = BufReader::new(bus.stdout.as_mut().unwrap());
        said.read_line(&mut address).unwrap();
        let address = address.trim();
        let connection = zbus::connection::Builder::address(address)
            .build()
            .await
            .unwrap();
        let name = doma_bus::PROFILE.bus;
        let names = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
        let mut owners = names
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        let service = Command::new(env!("CARGO_BIN_EXE_doma-profile-service"))
            .arg("--system")
            .arg(root.join("system"))
            .arg("--about")
            .arg(root.join("system.json"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", root.join("home"))
            .env("DOMA_SCREEN", "test")
            .env("DOMA_LOG", "warn")
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", address)
            .envs(variables.iter().map(|(name, value)| (name, value)))
            .spawn()
            .unwrap();
        in_time(owners.next()).await.unwrap();
        let profile = ProfileProxy::new(&connection).await.unwrap();
        let jobs = profile.receive_job_changed().await.unwrap();
        Session {
            bus,
            service,
            profile,
            jobs,
        }
    }

    /// Waits for the next word of a job that fits.
    async fn until(&mut self, id: &str, fits: impl Fn(&Job) -> bool) -> Job {
        in_time(async {
            loop {
                let signal = self.jobs.next().await.expect("the service is there");
                let job: Job = serde_json::from_str(signal.args().unwrap().job()).unwrap();
                if job.id == id && fits(&job) {
                    return job;
                }
                assert!(job.id != id || job.state != JobState::Failed, "{job:?}");
            }
        })
        .await
    }

    async fn files(&self, job: &str) -> Vec<String> {
        let files = in_time(self.profile.preview_files(job)).await.unwrap();
        let files: Vec<SharedFile> = serde_json::from_str(&files).unwrap();
        files.into_iter().map(|file| file.path).collect()
    }
}

async fn in_time<F: Future>(work: F) -> F::Output {
    tokio::time::timeout(DEADLINE, work).await.expect("in time")
}

fn runs(job: &Job) -> bool {
    job.state == JobState::Running && job.result.is_some()
}

fn ended(job: &Job) -> bool {
    !matches!(job.state, JobState::Running | JobState::Waiting)
}

#[tokio::test]
async fn somebody_elses_desktop_from_the_click_to_the_last_file() {
    // Socket paths have to be short.
    let folder = tempfile::Builder::new()
        .prefix("t")
        .tempdir_in("/tmp")
        .unwrap();
    let at = |path: &str| folder.path().join(path);
    let variables = [
        ("DOMA_STORE", at("store")),
        ("DOMA_NIX", at("nix/nix")),
        ("XDG_RUNTIME_DIR", at("run")),
        ("DOMA_VIRTIOFSD", at("virtiofsd")),
        ("DOMA_BWRAP", at("bwrap")),
        ("DOMA_PASST", at("passt")),
    ];
    for role in ["qemu", "virtiofsd", "bwrap", "passt"] {
        let me = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\nROLE={role} exec '{}' --exact --ignored --nocapture stand_in -- \"$@\"\n",
            me.display()
        );
        write(at(role), &script, 0o755);
    }
    std::fs::create_dir(at("run")).unwrap();
    let store = at("store");
    let store = store.display();
    // The running system names its QEMU, and nobody has downloaded that yet.
    write(
        at("system/doma/qemu"),
        &format!("{store}/{HASH}-qemu"),
        0o644,
    );
    let (qemu, arch) = (at("qemu"), std::env::consts::ARCH);
    let qemu = qemu.display();
    write(
        at("nix/nix"),
        &format!(
            r#"#!/bin/sh
for word; do case "$word" in
  *#nixosConfigurations.preview.config.system.build.toplevel.drvPath) echo '"{store}/{HASH}-system.drv"'; exit;;
  "{store}/{HASH}-system.drv^out") echo '[{{"outputs":{{"out":"{store}/{HASH}-system"}}}}]'; exit;;
  "{store}/{HASH}-qemu") mkdir -p "$word/bin" && cp {qemu} "$word/bin/qemu-system-{arch}"; exit;;
  path-info) echo "{store}/{HASH}-system"; exit;;
esac; done
echo "error: not expected: $*" >&2; exit 1
"#
        ),
        0o755,
    );
    for (part, text) in [
        ("kernel", ""),
        ("initrd", ""),
        ("init", ""),
        ("kernel-params", "quiet"),
    ] {
        write(at(&format!("store/{HASH}-system/{part}")), text, 0o644);
    }
    let mine =
        "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n[files]\n\"~/film\" = { include = true }\n";
    write(at("home/.config/doma/doma.toml"), mine, 0o644);
    write(at("home/film/script.txt"), "first draft", 0o644);
    write(at("home/diary.txt"), "nobody's business", 0o644);
    let theirs =
        "schema = 1\nname = \"Mira's studio\"\nbuild = \"1.0\"\n[software]\napps = [\"blender\"]\n";
    write(at("mira/doma.toml"), theirs, 0o644);
    write(at("mira/flake.lock"), LOCK, 0o644);

    let mut session = Session::start(folder.path(), &variables).await;
    let service = session.profile.clone();
    let source = at("mira");
    let opened = in_time(service.open(source.to_str().unwrap(), ""))
        .await
        .unwrap();
    let opened: Opened = serde_json::from_str(&opened).unwrap();
    assert!(service.preview_files("job-1").await.is_err());

    let job = service.try_desktop(&opened.snapshot).await.unwrap();
    let running = session.until(&job, runs).await;
    let running: PreviewRunning = serde_json::from_value(running.result.unwrap()).unwrap();
    assert!(UnixStream::connect(running.display.unwrap()).is_ok());

    // Somebody works in it: with a file of mine, with a new one, and with the settings.
    let previews = std::fs::read_dir(at("home/.local/state/doma/previews")).unwrap();
    let inside = previews
        .flatten()
        .map(|entry| entry.path().join("home"))
        .find(|path| path.is_dir())
        .unwrap();
    assert!(!inside.join("Your files/diary.txt").exists());
    let work = |path: &str, text: &str| write(inside.join(path), text, 0o644);
    work("Your files/film/script.txt", "second draft");
    work("notes.txt", "a note");
    work(".cache/app/x", "junk");
    let profile = std::fs::read_to_string(inside.join(".config/doma/doma.toml")).unwrap();
    work(
        ".config/doma/doma.toml",
        &profile.replace("\"blender\"", "\"blender\", \"foot\""),
    );

    let paths = session.files(&job).await;
    assert_eq!(paths, ["~/Your files/film/script.txt", "~/notes.txt"]);
    let chosen: Vec<&str> = paths.iter().map(String::as_str).collect();
    let taken = in_time(service.take_files(&job, &chosen)).await.unwrap();
    assert_eq!(taken, ["~/film/script (from preview).txt", "~/notes.txt"]);
    let read = |path: &str| std::fs::read_to_string(at(path)).unwrap();
    assert_eq!(read("home/film/script.txt"), "first draft");

    // What was changed inside can be kept, and still says where it came from.
    let changed = in_time(service.preview_setup(&job)).await.unwrap();
    assert_ne!(changed, opened.snapshot);
    in_time(service.end_preview(&job)).await.unwrap();
    let done = session.until(&job, ended).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let files = &done.result.unwrap()["new-files"];
    assert_eq!(files.as_array().unwrap().len(), 2);
    assert!(!inside.exists());
    assert!(service.preview_files(&job).await.is_err());
    in_time(service.save_as(&changed, "~/mira")).await.unwrap();
    assert!(read("home/mira/doma.toml").contains("foot"));
    assert!(read("home/mira/origin.toml").contains(source.to_str().unwrap()));
    assert_eq!(
        read("home/.config/doma/doma.toml"),
        mine,
        "still my own setup"
    );

    // Stopping the job ends it as well.
    let job = service.try_desktop(&opened.snapshot).await.unwrap();
    session.until(&job, runs).await;
    service.cancel(&job).await.unwrap();
    let state = session.until(&job, ended).await.state;
    assert_eq!(state, JobState::Cancelled);
    in_time(service.end_preview(&job)).await.unwrap();
}

/// Plays QEMU and its helpers, in processes of their own.
#[test]
#[ignore = "started by the other test"]
fn stand_in() {
    let Ok(role) = std::env::var("ROLE") else {
        return;
    };
    let arguments: Vec<String> = std::env::args()
        .skip_while(|word| word != "--")
        .skip(1)
        .collect();
    let after = |name: &str| {
        let place = arguments.iter().position(|word| word == name).unwrap();
        arguments[place + 1].clone()
    };
    // SAFETY: Doma left these descriptors open for this program, and nothing else in it knows about them.
    let inherited = |number: &str| unsafe { OwnedFd::from_raw_fd(number.parse().unwrap()) };
    match role.as_str() {
        "bwrap" => {
            let place = arguments.iter().position(|word| word == "--").unwrap();
            let error = Command::new(&arguments[place + 1])
                .args(&arguments[place + 2..])
                .exec();
            panic!("{error}");
        }
        "qemu" => {
            let start = "socket,id=control,fd=";
            let control = arguments
                .iter()
                .find_map(|word| word.strip_prefix(start))
                .unwrap();
            machine(UnixStream::from(inherited(control)));
        }
        _ => {
            let socket = inherited(&after("--fd"));
            let mut other = match role.as_str() {
                "virtiofsd" => UnixListener::from(socket).accept().unwrap().0,
                _ => UnixStream::from(socket),
            };
            let _ = other.read_to_end(&mut Vec::new());
        }
    }
    std::process::exit(0);
}

/// Speaks as much of QEMU's protocol as it takes to be turned on and off.
fn machine(control: UnixStream) {
    let say = |line: Value| {
        let _ = (&control).write_all(format!("{line}\r\n").as_bytes());
    };
    say(json!({"QMP": {"version": {}, "capabilities": ["oob"]}}));
    for line in BufReader::new(&control).lines().map_while(Result::ok) {
        let Ok(command) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = &command["id"];
        say(json!({"return": {}, "id": id}));
        match command["execute"].as_str() {
            Some("system_powerdown") => {
                say(
                    json!({"event": "SHUTDOWN", "data": {"guest": true, "reason": "guest-shutdown"}}),
                );
                return;
            }
            Some("quit") => return,
            _ => {}
        }
    }
}
