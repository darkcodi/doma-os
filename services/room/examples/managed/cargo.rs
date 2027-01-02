//! A real local server and compiler in the disposable guest. The verified
//! worker receives only the selected source tree and its private listener.
use super::kernel::OWNER;
use anyhow::{Context, Result, ensure};
use doma_build_server::{Record, State};
use doma_launch_proof::launch::Tool;
use std::{
    ffi::CString,
    fs,
    os::unix::fs::chown,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    net::UnixDatagram,
    process::{Child, Command},
};

const PROJECT: &str = "managed_example";
const ARGS: &[&str] = &[
    "build",
    "--offline",
    "--manifest-path=work/managed_example/Cargo.toml",
];

/// Inside the verified group. Cargo sees only the private XDG state and the
/// listener supplied by the launcher. Its normal transfer checks run unchanged.
pub fn build() -> Result<()> {
    use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
    for path in ["other/note", ".config/owner", "/dev/urandom"] {
        let result = openat2(
            CWD,
            path,
            OFlags::RDONLY,
            Mode::empty(),
            ResolveFlags::empty(),
        );
        ensure!(
            matches!(result, Err(rustix::io::Errno::ACCESS)),
            "Expected a refusal for {path}, got {result:?}"
        );
    }
    for result in [
        fs::create_dir("other/target"),
        fs::rename("work/managed_example/Cargo.toml", "other/note"),
        fs::remove_file("other/note"),
    ] {
        ensure!(result.is_err_and(|error| error.raw_os_error() == Some(libc::EACCES)));
    }
    let env = [
        "HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "DOMA_ROOM_BUILDS",
    ]
    .map(|key| Ok(CString::new(format!("{key}={}", std::env::var(key)?))?))
    .into_iter()
    .collect::<Result<Vec<_>>>()?;
    let log = PathBuf::from(std::env::var("XDG_STATE_HOME")?).join("cargo.log");
    let output = fs::File::create_new(&log)?;
    let code = super::worker::tool(Tool::GUEST_CARGO, ARGS, &env, Some(&output))?;
    ensure!(
        code == 0,
        "Doma Cargo exited with {code}: {}",
        fs::read_to_string(log)?
    );
    let history = State::discover()?.history()?;
    ensure!(
        history.len() == 1 && history[0].status == Some(0) && history[0].project == PROJECT,
        "The private Cargo report is missing or incorrect."
    );
    Ok(())
}

pub struct Project {
    root: PathBuf,
    marker: String,
    daemon: Child,
}

fn installed(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize()?;
    ensure!(path.starts_with("/nix/store"));
    doma_launch_proof::protected(&path)?;
    Ok(path)
}

impl Project {
    pub async fn prepare(root: PathBuf) -> Result<Self> {
        // Ordinary ownership would allow these changes without the file rules.
        chown(
            root.parent().unwrap().join("other"),
            Some(OWNER),
            Some(OWNER),
        )?;
        let root = root.join(PROJECT);
        fs::create_dir(&root)?;
        let tools = installed(Path::new(&fs::read_to_string("/work/build-env")?))?;
        ensure!(tools.ends_with("bin/doma-build-env"));
        let bin = Path::new("/run/current-system/sw/bin");
        let home = PathBuf::from(std::env::var("DOMA_BUILD_STATE")?);
        let notify = home.join("ready");
        let ready = UnixDatagram::bind(&notify)?;
        chown(&notify, Some(OWNER), Some(OWNER))?;
        let mut daemon = Command::new(tools)
            .arg(installed(&bin.join("doma-build-server"))?)
            .args(["serve", "--parallel", "1", "--processors", "1"])
            .env_clear()
            .env("HOME", &home)
            .env("DOMA_BUILD_STATE", &home)
            .env("DOMA_BUILD_CACHE", home.join("cache"))
            .env(
                "DOMA_BUILD_WORKER",
                installed(&bin.join("doma-build-worker"))?,
            )
            .env("NOTIFY_SOCKET", &notify)
            .current_dir(&home)
            .uid(OWNER)
            .gid(OWNER)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("Start the guest's build server")?;
        let mut message = [0; 32];
        tokio::select! {
            status = daemon.wait() => anyhow::bail!("Build server exited at startup: {:?}", status?),
            n = ready.recv(&mut message) => ensure!(&message[..n?] == b"READY=1"),
        }
        fs::create_dir(root.join("src"))?;
        fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname='{PROJECT}'\nversion='0.1.0'\nedition='2024'\n"),
        )?;
        fs::write(root.join("src/main.rs"), "fn main() {}")?;
        for path in ["", "Cargo.toml", "src", "src/main.rs"] {
            chown(root.join(path), Some(OWNER), Some(OWNER))?;
        }
        let marker = format!(
            "external-edit-{}",
            home.file_name().unwrap().to_string_lossy()
        );
        Ok(Self {
            root,
            marker,
            daemon,
        })
    }

    pub fn edit(&self) -> Result<()> {
        let changed = self.root.join("src/edited");
        fs::write(
            &changed,
            format!("fn main() {{ println!(\"{}\"); }}", self.marker),
        )?;
        chown(&changed, Some(OWNER), Some(OWNER))?;
        fs::rename(changed, self.root.join("src/main.rs"))?;
        Ok(())
    }

    pub async fn verify(&mut self) -> Result<()> {
        let program = fs::read(self.root.join("target/debug").join(PROJECT))?;
        ensure!(
            program.starts_with(b"\x7fELF")
                && program
                    .windows(self.marker.len())
                    .any(|w| w == self.marker.as_bytes()),
            "The returned program is missing the outside edit."
        );
        let job = finished(&State::discover()?).await?;
        ensure!(
            job.by == "Verified worker"
                && job.project == PROJECT
                && job.server_id == "local"
                && job.status == Some(0)
                && job.args == ARGS
                && job.transfer.uploaded_files == 2
                && job.transfer.downloaded_files == 1
                && job.report.as_ref().is_some_and(|report| report.status == 0),
            "Unexpected build report: {job:?}"
        );
        self.daemon.kill().await?;
        println!(
            "Doma Cargo built the external edit offline and the local Doma Build server recorded one successful build for the verified worker."
        );
        Ok(())
    }
}

// for-room sends the final reply before it replaces its own report. Stopping
// the listener at the reply would sometimes kill the writer in between.
async fn finished(state: &State) -> Result<Record> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use tokio::io::{Interest, unix::AsyncFd};
    let changes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    inotify::add_watch(&changes, state.history_dir(), WatchFlags::MOVED_TO)?;
    // SAFETY: this registration owns the nonblocking descriptor until drop.
    let changes = unsafe { AsyncFd::register(changes) }?;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let mut history = state.history()?;
            ensure!(history.len() == 1, "Expected a single build report.");
            let job = history.pop().unwrap();
            if job.report.is_some() && job.status.is_some() {
                return Ok(job);
            }
            changes
                .async_io(Interest::READABLE, |fd| {
                    rustix::io::read(fd, &mut [0; 4096]).map_err(Into::into)
                })
                .await?;
        }
    })
    .await
    .context("Waiting for the outside build report")?
}

#[tokio::test]
async fn the_build_listener_stays_until_the_final_report_is_saved() -> Result<()> {
    let home = tempfile::tempdir()?;
    let state = State::new(home.path().join("state"), home.path().join("cache"));
    let history = state.history_dir();
    fs::create_dir_all(&history)?;
    let mut record = Record {
        id: "a".repeat(32),
        ..Record::default()
    };
    let path = history.join(format!("{}.json", record.id));
    fs::write(&path, serde_json::to_vec(&record)?)?;
    let mut waiting = std::pin::pin!(finished(&state));
    assert!(futures_util::poll!(&mut waiting).is_pending());
    record.status = Some(0);
    record.report = Some(Default::default());
    let new = history.join("new");
    fs::write(&new, serde_json::to_vec(&record)?)?;
    fs::rename(new, path)?;
    assert_eq!(waiting.await?.status, Some(0));
    assert_eq!(finished(&state).await?.status, Some(0));
    Ok(())
}
