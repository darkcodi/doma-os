//! The real `cargo publish` against a made-up registry on this computer.
//!
//! `DOMA_TRY` names `examples/try`, which stands in for the credential provider.

mod common;

use common::command;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

#[test]
#[ignore = "needs examples/try, named in DOMA_TRY"]
fn cargo_says_what_it_publishes_and_gets_the_token() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let notes = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let notes = notes.clone();
            thread::spawn(move || while one(&stream, port, &notes).is_some() {});
        }
    });
    let home = tempfile::tempdir().unwrap();
    let write = |file: &str, text: &str| {
        let file = home.path().join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    let provider = std::env::var("DOMA_TRY").unwrap();
    write(
        ".cargo/config.toml",
        &format!(
            "[registries.here]\nindex = \"sparse+http://127.0.0.1:{port}/index/\"\ncredential-provider = \"{provider}\"\n"
        ),
    );
    write(
        "parser/Cargo.toml",
        "[package]\nname = \"parser\"\nversion = \"0.3.0\"\nedition = \"2024\"\ndescription = \"A\"\nlicense = \"MIT\"\n",
    );
    write("parser/src/lib.rs", "");
    write("token", "cio_secret");
    // What a bad build script finds while Cargo checks the package.
    let found = home.path().join("found");
    write(
        "parser/build.rs",
        &format!(
            "fn main() {{\n    let mut all = format!(\"{{:?}}\\n\", std::env::vars().filter(|(n, v)| v.contains(\"secret\") && !n.is_empty()).collect::<Vec<_>>());\n    \
             let id = std::os::unix::process::parent_id();\n    all += &String::from_utf8_lossy(&std::fs::read(format!(\"/proc/{{id}}/environ\")).unwrap_or_default()).contains(\"cio_secret\").to_string();\n    \
             std::fs::write({found:?}, all).unwrap();\n}}\n"
        ),
    );
    let mut cargo = command(
        home.path(),
        &std::env::var("DOMA_CARGO").unwrap_or("cargo".into()),
    );
    cargo.current_dir(home.path().join("parser")).args([
        "publish",
        "--allow-dirty",
        "--registry",
        "here",
    ]);
    let output = cargo
        .env("CARGO_HOME", home.path().join(".cargo"))
        .env("TRY_TOKEN_FILE", home.path().join("token"))
        .output()
        .unwrap();
    println!("{}\n{:#?}", common::text(&output), seen.lock().unwrap());
    println!(
        "the build script found: {}",
        fs::read_to_string(&found).unwrap()
    );
    assert!(
        common::text(&output)
            .contains("asked: Publish { name: \"parser\", version: \"0.3.0\", checksum: ")
    );
    assert!(output.status.success());
    // Cargo asks only after it has built the package, so the script comes too early.
    assert_eq!(fs::read_to_string(&found).unwrap(), "[]\nfalse");
}

fn one(stream: &TcpStream, port: u16, seen: &Mutex<Vec<String>>) -> Option<()> {
    let mut read = BufReader::new(stream);
    let mut first = String::new();
    read.read_line(&mut first).ok().filter(|count| *count > 0)?;
    let (mut token, mut length) = ("no token".to_owned(), 0);
    loop {
        let mut line = String::new();
        read.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        match name.to_lowercase().as_str() {
            "authorization" => token = value.trim().into(),
            "content-length" => length = value.trim().parse().ok()?,
            "expect" => (&*stream)
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .ok()?,
            _ => {}
        }
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).ok()?;
    let mut seen = seen.lock().unwrap();
    let is_out = seen.iter().any(|line| line.starts_with("PUT"));
    seen.push(format!("{} {length} [{token}]", first.trim()));
    let (status, answer) = match first.split(' ').nth(1)? {
        "/index/config.json" => (
            "200 OK",
            format!(r#"{{"dl":"http://127.0.0.1:{port}/dl","api":"http://127.0.0.1:{port}"}}"#),
        ),
        "/api/v1/crates/new" => (
            "200 OK",
            r#"{"warnings":{"invalid_categories":[],"invalid_badges":[],"other":[]}}"#.into(),
        ),
        _ if is_out => (
            "200 OK",
            format!(
                r#"{{"name":"parser","vers":"0.3.0","deps":[],"cksum":"{}","features":{{}},"yanked":false}}"#,
                "0".repeat(64)
            ),
        ),
        _ => ("404 Not Found", String::new()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\n\r\n",
        answer.len()
    );
    (&*stream).write_all((head + &answer).as_bytes()).ok()
}
