//! Made-up keys and servers on this computer. Everything ends with the test, also if somebody kills it.

#![allow(dead_code)]

use std::fs;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

const UNTIL_THE_END: &str = r#""$@" & read -r _; kill $!; wait"#;

pub fn find(program: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let places = std::env::split_paths(&path)
        .chain(["/usr/sbin".into(), "/run/current-system/sw/bin".into()]);
    places
        .map(|folder| folder.join(program))
        .find(|file| file.exists())
        .unwrap_or_else(|| panic!("this needs {program}"))
}

/// An SSH server with a key of its own.
pub struct Sshd {
    shell: Child,
    pub port: u16,
    pub host_key: PathBuf,
}

impl Sshd {
    pub fn start(folder: &Path, name: &str, more: &str) -> Sshd {
        let host_key = keygen(folder, &format!("host-{name}"), "ed25519", "");
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let config = folder.join(format!("sshd-{name}"));
        let log = folder.join(format!("sshd-{name}.log"));
        let text = format!(
            "ListenAddress 127.0.0.1:{port}\nSetEnv PATH={}\nHostKey {}\nAuthorizedKeysFile {}\nStrictModes no\nUsePAM no\nPidFile none\n\
             PasswordAuthentication no\nKbdInteractiveAuthentication no\nPubkeyAcceptedAlgorithms +ssh-rsa\nLogLevel DEBUG1\n{more}\n",
            std::env::var("PATH").unwrap(),
            host_key.display(),
            folder.join("authorized").display(),
        );
        fs::write(&config, text).unwrap();
        let shell = Command::new("sh")
            .args(["-c", UNTIL_THE_END, "sh"])
            .arg(find("sshd"))
            .arg("-D")
            .arg("-E")
            .arg(&log)
            .arg("-f")
            .arg(&config)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(
                Instant::now() < end,
                "sshd: {}",
                fs::read_to_string(&log).unwrap_or_default()
            );
            std::thread::yield_now();
        }
        Sshd {
            shell,
            port,
            host_key,
        }
    }

    pub fn known_as(&self, name: &str) -> String {
        let key = fs::read_to_string(self.host_key.with_extension("pub")).unwrap();
        format!("{name} {key}")
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = self.shell.wait();
    }
}

pub fn keygen(folder: &Path, name: &str, kind: &str, passphrase: &str) -> PathBuf {
    let path = folder.join(name);
    let mut make = Command::new("ssh-keygen");
    make.args(["-q", "-t", kind, "-N", passphrase, "-C", name, "-f"])
        .arg(&path);
    if let Some((_, bits)) = name.split_once('.') {
        make.args(["-b", bits]);
    }
    assert!(make.status().unwrap().success(), "{name}");
    path
}

pub fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A command with a home folder and settings of its own.
pub fn command(home: &Path, program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("XDG_CONFIG_HOME", home.join(".config"));
    for name in [
        "SSH_AUTH_SOCK",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "DISPLAY",
        "WAYLAND_DISPLAY",
    ] {
        command.env_remove(name);
    }
    command.current_dir(home);
    command
}

pub fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let said = text(&output);
    assert!(output.status.success(), "{command:?}\n{said}");
    said
}
