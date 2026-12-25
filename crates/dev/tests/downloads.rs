//! Dependencies that this computer doesn't have yet. The registry is a small one of the test's own.

mod common;

use common::*;
use doma_dev::Cancel;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;

/// Packs a crate and serves it as the only one there is, until the test ends. Returns the address.
fn registry(folder: &Path) -> String {
    write(
        &folder.join("Cargo.toml"),
        "[package]\nname = \"faraway\"\nversion = \"1.0.0\"\nedition = \"2024\"\ndescription = \"x\"\nlicense = \"MIT\"\n\n[workspace]\n",
    );
    write(
        &folder.join("src/lib.rs"),
        "pub fn two() -> u32 {\n    2\n}\n",
    );
    let packed = Command::new("cargo")
        .args(["package", "--offline", "--no-verify", "--quiet"])
        .arg("--target-dir")
        .arg(folder.join("target"))
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(packed.status.success(), "{packed:?}");
    let content = fs::read(folder.join("target/package/faraway-1.0.0.crate")).unwrap();
    let sum = Sha256::digest(&content)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let index = format!(
        r#"{{"name":"faraway","vers":"1.0.0","deps":[],"cksum":"{sum}","features":{{}},"yanked":false}}"#
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let config = format!(r#"{{"dl":"{address}/files"}}"#);
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let client = client.unwrap();
            let path = asked(&client).unwrap_or_default();
            let found: Option<&[u8]> = match path.as_str() {
                "/index/config.json" => Some(config.as_bytes()),
                "/index/fa/ra/faraway" => Some(index.as_bytes()),
                "/files/faraway/1.0.0/download" => Some(&content),
                _ => None,
            };
            let (status, body) = found.map_or(("404 Not Found", &b""[..]), |body| ("200 OK", body));
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = (&client).write_all(&[head.as_bytes(), body].concat());
        }
    });
    address
}

fn asked(client: &TcpStream) -> Option<String> {
    let mut lines = BufReader::new(client).lines().map_while(Result::ok);
    let first = lines.next()?;
    lines.find(|line| line.is_empty());
    first.split(' ').nth(1).map(Into::into)
}

#[test]
fn what_is_missing_is_downloaded() {
    // Cargo keeps downloads in the owner's home folder, and that isn't the place for this one.
    let home = tempfile::tempdir().unwrap();
    let mut test = Command::new(std::env::current_exe().unwrap());
    test.args(["--exact", "downloads", "--ignored", "--nocapture"])
        .env("CARGO_HOME", home.path());
    for proxy in ["http_proxy", "all_proxy", "ALL_PROXY"] {
        test.env_remove(proxy);
    }
    let ended = test.output().unwrap();
    assert!(
        ended.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ended.stdout),
        String::from_utf8_lossy(&ended.stderr)
    );
}

#[test]
#[ignore = "runs in the test above, with a CARGO_HOME of its own"]
fn downloads() {
    let cargo = std::env::var_os("CARGO_HOME").unwrap();
    let project = Project::new();
    let address = registry(&project.folder.path().join("faraway"));
    let task = project.start("faraway", None);
    write(
        &task.worktree.join(".cargo/config.toml"),
        &format!("[registries.here]\nindex = \"sparse+{address}/index/\"\n"),
    );
    let manifest = task.worktree.join("crates/alone/Cargo.toml");
    let text = fs::read_to_string(&manifest).unwrap();
    write(
        &manifest,
        &format!("{text}\n[dependencies]\nfaraway = {{ version = \"1\", registry = \"here\" }}\n"),
    );
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() -> u32 {\n    faraway::two() / 2\n}\n\n#[test]\nfn is_one() {\n    assert_eq!(one(), 1);\n}\n",
    );
    // Cargo's settings are for everything, so the case runs as well.
    write(&task.worktree.join("crates/schema/src/lib.rs"), FIXED);
    let check = || project.check(&task, &[".cargo"], &[]);
    // A check never changes the lock file by itself.
    assert!(!check().passed);
    project
        .engine
        .fetch(&task, &mut |_| {}, &Cancel::new())
        .unwrap();
    let lock = fs::read_to_string(task.worktree.join("Cargo.lock")).unwrap();
    assert!(lock.contains("name = \"faraway\""), "{lock}");
    let result = check();
    assert!(result.passed, "{result:?}");

    // On another computer, the lock file is there and the download isn't.
    fs::remove_dir_all(Path::new(&cargo).join("registry")).unwrap();
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub use faraway::two;\n",
    );
    let result = check();
    assert!(result.passed, "{result:?}");
    assert!(Path::new(&cargo).join("registry/cache").is_dir());
}
