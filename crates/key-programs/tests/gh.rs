//! The real `gh` against a made-up GitHub. It has no network at all, so whatever works went through Doma's socket.
//!
//! `DOMA_GH` names the program: `nix build --inputs-from . nixpkgs#gh`.

mod common;

use common::{command, text};
use doma_key_programs::fake::{Answer, Desk};
use doma_key_programs::github::Way;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

type Seen = Arc<Mutex<Vec<String>>>;

/// Answers one request for each connection, and notes who asked for what with which token.
fn github() -> (SocketAddr, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Seen::default();
    let notes = seen.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let notes = notes.clone();
            thread::spawn(move || one(stream, &notes));
        }
    });
    (address, seen)
}

fn one(mut stream: TcpStream, seen: &Seen) {
    let mut read = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    read.read_line(&mut first).unwrap();
    let (mut host, mut token, mut length, mut pieces) =
        (String::new(), "no token".to_owned(), 0, false);
    loop {
        let mut line = String::new();
        read.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(": ") else {
            break;
        };
        match name.to_lowercase().as_str() {
            "host" => host = value.into(),
            "authorization" => token = value.into(),
            "content-length" => length = value.parse().unwrap(),
            "transfer-encoding" => pieces = true,
            _ => {}
        }
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).unwrap();
    while pieces {
        let mut size = String::new();
        read.read_line(&mut size).unwrap();
        let mut piece = vec![0; usize::from_str_radix(size.trim(), 16).unwrap() + 2];
        read.read_exact(&mut piece).unwrap();
        pieces = piece.len() > 2;
        body.extend(&piece[..piece.len() - 2]);
    }
    let first = first.trim().trim_end_matches(" HTTP/1.1").to_owned();
    let query = String::from_utf8_lossy(&body);
    let is_query = first.ends_with("/graphql");
    let what = if is_query {
        query
            .split(['(', '{'])
            .nth(1)
            .unwrap_or_default()
            .trim_start_matches("\"query\":\"")
            .to_owned()
    } else {
        String::new()
    };
    seen.lock()
        .unwrap()
        .push(format!("{first} {host} {what} {} [{token}]", body.len()));
    let release = r#"{"id":1,"tag_name":"v1","upload_url":"https://uploads.github.com/repos/sam/shop/releases/1/assets{?name,label}",
        "assets":[{"id":2,"name":"old.bin","url":"https://api.github.com/repos/sam/shop/releases/assets/2","size":4}]}"#;
    let (status, more, answer) = match first.as_str() {
        "GET /" => ("200 OK", "X-Oauth-Scopes: repo, read:org\r\n", "{}"),
        _ if is_query && query.contains("mutation PullRequestCreate") => (
            "200 OK",
            "",
            r#"{"data":{"createPullRequest":{"pullRequest":{"id":"P1","url":"https://github.com/sam/shop/pull/8"}}}}"#,
        ),
        _ if is_query && query.contains("repo_000") => (
            "200 OK",
            "",
            r#"{"data":{"viewer":{"login":"sam"},"repo_000":{"id":"R1","name":"shop","owner":{"login":"sam"},"viewerPermission":"WRITE",
               "defaultBranchRef":{"name":"main"},"isPrivate":true}}}"#,
        ),
        _ if is_query && query.contains("UserCurrent") => {
            ("200 OK", "", r#"{"data":{"viewer":{"login":"sam"}}}"#)
        }
        _ if is_query => (
            "200 OK",
            "",
            r#"{"data":{"repository":{"id":"R1","name":"shop","owner":{"login":"sam"},"hasIssuesEnabled":true,"viewerPermission":"WRITE",
               "defaultBranchRef":{"name":"main"},"pullRequests":{"totalCount":1,"nodes":[{"number":7,"title":"Fix the tray","state":"OPEN",
               "headRefName":"fix-tray","createdAt":"2026-12-30T10:00:00Z"}],"pageInfo":{"hasNextPage":false}}}}}"#,
        ),
        "GET /repos/sam/shop/releases/tags/v1" => ("200 OK", "", release),
        "GET /repos/sam/shop/releases/assets/2" => (
            "302 Found",
            "Location: https://release-assets.githubusercontent.com/old\r\n",
            "",
        ),
        "GET /old" => ("200 OK", "", "four"),
        _ if host == "uploads.github.com" => (
            "201 Created",
            "",
            r#"{"id":3,"name":"new.bin","state":"uploaded"}"#,
        ),
        _ => ("200 OK", "", "{}"),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n{more}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        answer.len()
    );
    let _ = stream.write_all((head + answer).as_bytes());
}

#[test]
#[ignore = "needs gh, named in DOMA_GH"]
fn gh_does_its_work_without_a_token_and_without_a_network() {
    let gh = std::env::var("DOMA_GH").unwrap();
    let home = tempfile::tempdir().unwrap();
    let (address, seen) = github();
    let desk = Desk::new(|_| Answer::Once);
    let socket = home.path().join("gh");
    desk.github(&socket, Way::Test(address));
    let settings = home.path().join(".config/gh");
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("config.yml"),
        format!("version: 1\nhttp_unix_socket: {}\n", socket.display()),
    )
    .unwrap();
    let account = "oauth_token: kept-in-doma-keys\n    user: sam\n    git_protocol: ssh\n    users:\n        sam:\n            ";
    fs::write(
        settings.join("hosts.yml"),
        format!("github.com:\n    {account}oauth_token: kept-in-doma-keys\n"),
    )
    .unwrap();
    fs::write(home.path().join("new.bin"), vec![7; 3_000_000]).unwrap();
    let gh = |words: &[&str]| {
        let mut run = command(home.path(), "unshare");
        run.args(["-rn", "--", &gh])
            .args(words)
            .env("GH_NO_UPDATE_NOTIFIER", "1");
        let output = run.output().unwrap();
        println!("$ gh {}\n{}", words.join(" "), text(&output));
        assert!(output.status.success());
        text(&output)
    };
    assert!(gh(&["auth", "status"]).contains("Logged in to github.com account sam"));
    assert!(gh(&["pr", "list", "-R", "sam/shop"]).contains("Fix the tray"));
    assert!(
        gh(&[
            "pr", "create", "-R", "sam/shop", "--title", "A", "--body", "B", "--head", "fix-tray"
        ])
        .contains("/pull/8")
    );
    gh(&["release", "upload", "v1", "new.bin", "-R", "sam/shop"]);
    gh(&["release", "download", "v1", "-R", "sam/shop"]);
    assert_eq!(fs::read(home.path().join("old.bin")).unwrap(), b"four");
    gh(&["api", "-X", "DELETE", "repos/sam/old"]);
    gh(&["api", "repos/sam/shop/issues", "-f", "title=A"]);
    let mut bot = command(home.path(), "unshare");
    let bot = bot
        .args([
            "-rn",
            "--",
            &std::env::var("DOMA_GH").unwrap(),
            "api",
            "bot",
        ])
        .env("GH_TOKEN", "gho_of_a_bot");
    assert!(bot.output().unwrap().status.success());
    assert!(
        seen.lock()
            .unwrap()
            .last()
            .unwrap()
            .ends_with("[token gho_of_a_bot]")
    );
    assert_eq!(gh(&["auth", "token"]).trim(), "kept-in-doma-keys");
    let seen = seen.lock().unwrap();
    println!(
        "GitHub saw:\n{}\n\nDoma:\n{}",
        seen.join("\n"),
        desk.log.lock().unwrap().join("\n")
    );
    println!("\nQuestions:\n{}", desk.asked.lock().unwrap().join("\n"));
    for line in &*seen {
        let is_ours = line.contains(" api.github.com ") || line.contains(" uploads.github.com ");
        assert_eq!(
            line.contains("gho_kept_in_doma_keys"),
            is_ours && !line.contains("bot"),
            "{line}"
        );
        assert!(!line.contains("kept-in-doma-keys"), "{line}");
    }
    assert!(
        seen.iter()
            .any(|line| line.contains("uploads.github.com") && line.contains(" 3000000 "))
    );
}

#[test]
fn a_no_is_an_answer_of_github_that_gh_understands() {
    use doma_key_programs::github::{Request, Tokens, pass_on};
    struct Never;
    impl Tokens for Never {
        fn token(&self, _: &Request) -> Option<zeroize::Zeroizing<String>> {
            None
        }
    }
    struct Line(std::io::Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Line {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(into)
        }
    }
    impl Write for Line {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.1.write(bytes)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let nowhere = Way::Test("127.0.0.1:1".parse().unwrap());
    let mut line = Line(
        std::io::Cursor::new(b"GET /user HTTP/1.1\r\nHost: api.github.com\r\nAuthorization: token kept-in-doma-keys\r\n\r\n".to_vec()),
        Vec::new(),
    );
    pass_on(&mut line, &nowhere, &Never).unwrap();
    assert!(String::from_utf8_lossy(&line.1).starts_with("HTTP/1.1 403"));
}
