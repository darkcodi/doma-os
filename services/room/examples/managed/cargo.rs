//! A real local server and compiler in the disposable guest. The verified
//! worker receives only the selected source tree and its private listener.
use super::kernel::OWNER;
use anyhow::{Context, Result, ensure};
use doma_build_server::{
    State,
    managed_proof::{OUTPUT, PROJECT},
};
use std::{
    fs,
    os::unix::fs::chown,
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{
    net::UnixDatagram,
    process::{Child, Command},
};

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
        self.daemon.kill().await?;
        let program = fs::read(self.root.join(OUTPUT))?;
        ensure!(
            program.starts_with(b"\x7fELF")
                && program
                    .windows(self.marker.len())
                    .any(|w| w == self.marker.as_bytes()),
            "The returned program is missing the outside edit."
        );
        let history = State::discover()?.history()?;
        ensure!(history.len() == 1, "Expected a single build report.");
        let job = &history[0];
        ensure!(
            job.by == "Verified worker"
                && job.project == PROJECT
                && job.server_id == "local"
                && job.status == Some(0)
                && job.args == ["build", "--offline"]
                && job.transfer.uploaded_files == 2
                && job.transfer.downloaded_files == 1
                && job.report.as_ref().is_some_and(|report| report.status == 0),
            "Unexpected build report: {job:?}"
        );
        println!(
            "The local Doma Build server compiled the external edit offline and recorded one successful build for the verified worker."
        );
        Ok(())
    }
}
