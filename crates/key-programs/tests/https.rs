//! `git` over https against a made-up server: what a credential helper gets to know, and who asks it.

mod common;

use common::command;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

#[test]
fn a_credential_helper_knows_the_address_and_what_git_does() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let notes = seen.clone();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut lines = BufReader::new(stream.try_clone().unwrap())
                .lines()
                .map_while(Result::ok);
            let first = lines.next().unwrap_or_default();
            let fields: Vec<String> = lines.take_while(|line| !line.is_empty()).collect();
            let token = fields
                .iter()
                .find_map(|line| line.strip_prefix("Authorization: "))
                .unwrap_or("no token");
            notes.lock().unwrap().push(format!("{first} [{token}]"));
            let answer = if token == "no token" {
                "HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"GitHub\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            } else {
                // A repository without any branch.
                let body = "001e# service=git-upload-pack\n000000000000";
                let kind = "Content-Type: application/x-git-upload-pack-advertisement";
                format!(
                    "HTTP/1.1 200 OK\r\n{kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            };
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    let home = tempfile::tempdir().unwrap();
    let helper = home.path().join("helper");
    let script = "#!/bin/sh\necho \"$1\" >> asked\ncat >> asked\nps -o args= -p $PPID >> asked\n[ \"$1\" = get ] || exit 0\n\
                  echo capability[]=authtype\necho authtype=Bearer\necho credential=gho_secret\necho ephemeral=1\n";
    fs::write(&helper, script).unwrap();
    common::run(std::process::Command::new("chmod").arg("700").arg(&helper));
    let mut git = command(home.path(), "git");
    git.args([
        "-c",
        &format!("credential.helper={}", helper.display()),
        "-c",
        "credential.useHttpPath=true",
    ]);
    let said = common::run(
        git.args([
            "ls-remote",
            &format!("http://127.0.0.1:{port}/sam/shop.git"),
        ])
        .env("GIT_TERMINAL_PROMPT", "0"),
    );
    let asked = fs::read_to_string(home.path().join("asked")).unwrap();
    println!("{said}\n{:#?}\n{asked}", seen.lock().unwrap());
    assert!(
        asked.contains("path=sam/shop.git") && asked.contains("wwwauth[]=Basic realm=\"GitHub\"")
    );
    assert!(
        seen.lock()
            .unwrap()
            .last()
            .unwrap()
            .ends_with("[Bearer gho_secret]")
    );
}
