//! A real browser and disposable HTTPS issuer. See docs/PROOF_WORKFLOWS.md.
//! The launcher and packet filter need their own privileged checks.
use super::check;
use crate::outside::kinds::Installed;
use anyhow::{Context, Result, ensure};
use rustix::fs::{CWD, Mode, mkfifoat};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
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

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exercise() -> Result<()> {
    fs::create_dir_all(".local/share/applications")?;
    fs::create_dir(".config")?;
    fs::write(
        ".local/share/applications/download.claude.desktop",
        "[Desktop Entry]\nType=Application\nName=Fixture\nExec=/home/handler %u\nMimeType=x-scheme-handler/claude;\n",
    )?;
    fs::write(
        ".config/mimeapps.list",
        "[Default Applications]\nx-scheme-handler/claude=download.claude.desktop;\n",
    )?;
    mkfifoat(CWD, "received", Mode::RUSR | Mode::WUSR)?;
    fs::write(
        "handler",
        "#!/bin/sh\nprintf '%s' \"$1\" > /home/received\n",
    )?;
    fs::set_permissions("handler", fs::Permissions::from_mode(0o700))?;

    let openssl = std::env::var("DOMA_OPENSSL")?;
    let key = Command::new(&openssl)
        .args([
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:P-256",
            "-nodes",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-keyout",
            "key",
            "-out",
            "cert",
            "-days",
            "1",
        ])
        .status()?;
    ensure!(key.success());
    let fingerprint = Command::new(&openssl)
        .args(["x509", "-in", "cert", "-noout", "-fingerprint", "-sha256"])
        .output()?;
    ensure!(fingerprint.status.success());
    let fingerprint = String::from_utf8(fingerprint.stdout)?;
    let (_, fingerprint) = fingerprint
        .trim()
        .split_once('=')
        .context("certificate fingerprint")?;

    // OpenSSL serves a complete HTTP response for each exact request path,
    // including the query. Keep the key outside the response directory.
    fs::create_dir("issuer")?;
    let mut issuer = Running(
        Command::new(openssl)
            .current_dir("issuer")
            .args([
                "s_server",
                "-cert",
                "../cert",
                "-key",
                "../key",
                "-accept",
                "127.0.0.1:0",
                "-HTTP",
                "-ign_eof",
            ])
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut output = BufReader::new(issuer.0.stdout.take().unwrap());
    let address: SocketAddr = loop {
        let mut line = String::new();
        ensure!(
            output.read_line(&mut line)? > 0,
            "issuer stopped before listening"
        );
        if let Some(address) = line.trim().strip_prefix("ACCEPT ") {
            break address.parse()?;
        }
    };
    ensure!(address.ip().is_loopback());
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let other = TcpListener::bind("127.0.0.1:0")?;
    for socket in [None, Some(&listener)] {
        let redirect = match socket {
            None => "claude://auth".to_owned(),
            Some(listener) => format!("http://{}/callback", listener.local_addr()?),
        };
        let mut nonce = [0; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
        let state = hex::encode(nonce);
        let mut start = url::Url::parse(&format!("https://{address}/authorize"))?;
        start
            .query_pairs_mut()
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", &state);
        let response = format!("?code=fixture&state={state}");
        let request = &start[url::Position::BeforePath..];
        fs::write(
            Path::new("issuer").join(&request[1..]),
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {redirect}{response}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )?;
        let profile = tempfile::tempdir()?;
        let profile = profile.path();
        fs::write(
            profile.join("cert_override.txt"),
            format!("{address}:\tOID.2.16.840.1.101.3.4.2.1\t{fingerprint}\tU\tAAAA\n"),
        )?;
        fs::write(
            profile.join("handlers.json"),
            r#"{"defaultHandlersVersion":{},"mimeTypes":{},"schemes":{"claude":{"action":2,"ask":false,"handlers":[{"name":"Fixture","path":"/home/handler"}]}}}"#,
        )?;
        fs::write(
            profile.join("user.js"),
            r#"user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("network.protocol-handler.external.claude", true);
user_pref("network.protocol-handler.prompt-without-user-activation", false);
user_pref("network.protocol-handler.prompt-from-external", false);
"#,
        )?;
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
