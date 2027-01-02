//! A real browser and disposable HTTPS issuer. See docs/PROOF_WORKFLOWS.md.
//! The launcher and packet filter need their own privileged checks.
mod issuer;
use super::check;
use crate::outside::kinds::Installed;
use anyhow::{Context, Result, ensure};
use issuer::{Issuer, Running};
use rustix::fs::{CWD, Mode, mkfifoat};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const PROGRAM: &str = "/firefox-proof";
const APP: &str = "download.claude";

#[tokio::test]
#[ignore = "needs unwrapped Firefox, OpenSSL and Bubblewrap on a Nix host"]
async fn firefox_returns_to_an_app_link_and_a_temporary_listener() -> Result<()> {
    let test = std::env::current_exe()?;
    let network = fs::metadata("/proc/self/ns/net")?.ino();
    if test == Path::new(PROGRAM) {
        ensure!(std::env::var("HOME")? == "/home");
        ensure!(std::env::var("OUTER_NETWORK")?.parse::<u64>()? != network);
        return exercise();
    }

    // The private PID namespace also ends Firefox's children if the test
    // fails or times out. No host profile, session bus, display or network.
    let mut sandbox = tokio::process::Command::new("bwrap");
    sandbox
        .kill_on_drop(true)
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
        ])
        .args([
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
        ])
        .args(["--tmpfs", "/tmp", "--dir", "/home", "--chdir", "/home"])
        .args(["--setenv", "HOME", "/home", "--setenv", "OUTER_NETWORK"])
        .arg(network.to_string())
        .arg("--ro-bind")
        .arg(fs::canonicalize("/bin/sh")?)
        .arg("/bin/sh")
        .arg("--ro-bind")
        .arg(test)
        .arg(PROGRAM);
    for variable in ["DOMA_FIREFOX", "DOMA_OPENSSL"] {
        let path = fs::canonicalize(std::env::var(variable).context(variable)?)?;
        ensure!(
            path.starts_with("/nix/store"),
            "{variable} must be in the Nix store"
        );
        sandbox.args(["--setenv", variable]).arg(path);
    }
    let name = std::thread::current().name().unwrap().to_owned();
    ensure!(
        name.starts_with("workflow::sign_in::firefox::"),
        "missing test name"
    );
    sandbox.args(["--", PROGRAM, "--ignored", "--exact", &name, "--nocapture"]);
    let status = tokio::time::timeout(Duration::from_secs(40), sandbox.status()).await?;
    ensure!(status?.success(), "Firefox sign-in failed");
    Ok(())
}

fn exercise() -> Result<()> {
    issuer::desktop(Path::new("."), APP, "/home/handler")?;
    mkfifoat(CWD, "received", Mode::RUSR | Mode::WUSR)?;
    fs::write(
        "handler",
        "#!/bin/sh\nprintf '%s' \"$1\" > /home/received\n",
    )?;
    fs::set_permissions("handler", fs::Permissions::from_mode(0o700))?;

    let openssl = std::env::var("DOMA_OPENSSL")?;
    let issuer = Issuer::new(
        Path::new("."),
        Path::new(&openssl),
        IpAddr::V4(Ipv4Addr::LOCALHOST),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let other = TcpListener::bind("127.0.0.1:0")?;
    for socket in [None, Some(&listener)] {
        let redirect = match socket {
            None => "claude://auth".to_owned(),
            Some(listener) => format!("http://{}/callback", listener.local_addr()?),
        };
        let (start, response) = issuer.request(&redirect)?;
        let profile = tempfile::tempdir()?;
        let profile = profile.path();
        issuer.profile(profile, "/home/handler")?;
        ensure!(check(&Installed, APP, start.as_str(), Some(&other)).is_err());
        if socket.is_none() {
            ensure!(check(&Installed, "other", start.as_str(), None).is_err());
        }
        check(&Installed, APP, start.as_str(), socket)?;
        let _firefox = Running(
            Command::new(std::env::var("DOMA_FIREFOX")?)
                .args(["--headless", "--no-remote", "--profile"])
                .arg(profile)
                .arg(start.as_str())
                .spawn()?,
        );
        match socket {
            None => assert_eq!(
                fs::read_to_string("received")?,
                format!("{redirect}{response}")
            ),
            Some(listener) => {
                let (mut connection, from) = listener.accept()?;
                ensure!(from.ip().is_loopback());
                let mut request = String::new();
                BufReader::new(&connection).read_line(&mut request)?;
                assert_eq!(request, format!("GET /callback{response} HTTP/1.1\r\n"));
                connection.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
            }
        }
        eprintln!("Firefox returned the issued code and state to {redirect}");
    }
    Ok(())
}
