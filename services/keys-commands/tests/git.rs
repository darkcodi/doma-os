//! The real `git` over http against a made-up server, with `git-credential-doma` between it and a made-up Doma Keys.

mod common;

use common::{Home, helper, text};
use doma_guard::Answer;
use doma_key_programs::credential::entry;
use doma_keys::{NewEntry, Secret, State, github};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::thread;

type Seen = Arc<Mutex<Vec<String>>>;

/// A repository without any branch, for whoever has a password.
fn server() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Seen::default();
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
                "HTTP/1.1 401 No\r\nWWW-Authenticate: Basic realm=\"Git\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
            } else {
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
    (format!("http://127.0.0.1:{port}"), seen)
}

fn ls_remote(home: &Home, server: &str) -> (bool, String) {
    // With the helper of somebody who has used Git's own way before. It writes everything that it hears into a file.
    let mut git = home.command("git");
    git.args(["-c", "credential.helper=doma"])
        .args(["-c", "credential.helper=store"])
        .args(["ls-remote", &format!("{server}/sam/shop.git")]);
    let output = git.output().unwrap();
    println!("{}", text(&output));
    (output.status.success(), text(&output))
}

#[test]
fn git_gets_a_password_and_no_other_helper_writes_it_down() {
    let (server, seen) = server();
    let home = Home::new();
    let (works, _) = ls_remote(&home, &server);
    assert!(!works, "nobody has a password");
    assert!(home.keys.asked().is_empty());
    home.keys
        .add(entry(&server, "sam", Secret::new("madeup_secret")));
    let (works, said) = ls_remote(&home, &server);
    assert!(works, "{said}");
    // `sam:madeup_secret`
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert!(last.ends_with("[Basic c2FtOm1hZGV1cF9zZWNyZXQ=]"), "{last}");
    let asked = home.keys.asked();
    assert_eq!(asked.len(), 1);
    let host = server.trim_start_matches("http://");
    assert_eq!(asked[0].wants, format!("have the key for {host}"));
    assert_eq!((asked[0].minutes, asked[0].seen), (240, true));
    assert!(!home.path().join(".git-credentials").exists());
}

#[test]
fn after_a_no_git_asks_nobody_else() {
    let (server, _) = server();
    let home = Home::new();
    home.keys
        .add(entry(&server, "sam", Secret::new("madeup_secret")));
    home.keys.will_say(Answer::No);
    let (works, said) = ls_remote(&home, &server);
    assert!(
        !works && said.contains("Doma Keys: You didn't allow it."),
        "{said}"
    );
    assert!(!said.contains("could not read Username"), "{said}");
    home.keys.set_state(State::Locked);
    let (works, said) = ls_remote(&home, &server);
    assert!(!works && said.contains("Doma Keys is locked."), "{said}");
}

/// Nobody can say then whether this server is in there. What worked without Doma Keys goes on working.
#[test]
fn while_it_is_locked_another_helper_still_gets_its_turn() {
    let (server, seen) = server();
    let home = Home::new();
    home.keys.set_state(State::Locked);
    let store = server.replace("http://", "http://sam:own_secret@");
    home.write(".git-credentials", &format!("{store}\n"));
    let (works, said) = ls_remote(&home, &server);
    assert!(works, "{said}");
    let last = seen.lock().unwrap().last().cloned().unwrap();
    assert!(last.ends_with("[Basic c2FtOm93bl9zZWNyZXQ=]"), "{last}");
}

/// What Git would say, without Git.
fn ask(home: &Home, word: &str, said: &str) -> String {
    let mut program = home.command(helper("git-credential-doma"));
    program
        .arg(word)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut program = program.spawn().unwrap();
    let mut to = program.stdin.take().unwrap();
    to.write_all(said.as_bytes()).unwrap();
    drop(to);
    let output = program.wait_with_output().unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn github_takes_the_token_of_gh_and_nobody_else_does() {
    let home = Home::new();
    let token = NewEntry::token(
        "gh",
        github::TOKEN,
        "api.github.com",
        Secret::new("gho_madeup"),
    );
    home.keys.add(token);
    let github = "protocol=https\nhost=github.com\n";
    assert_eq!(
        ask(&home, "get", github),
        "username=x-access-token\npassword=gho_madeup\n"
    );
    assert_eq!(
        ask(&home, "get", &format!("{github}username=sam\n")),
        "username=sam\npassword=gho_madeup\n"
    );
    // `gh auth setup-git` is for this one, too.
    let gist = ask(&home, "get", "protocol=https\nhost=gist.github.com\n");
    assert_eq!(gist, "username=x-access-token\npassword=gho_madeup\n");
    assert_eq!(home.keys.asked().len(), 3);
    for other in [
        "protocol=http\nhost=github.com\n",
        "protocol=https\nhost=gitlab.com\n",
        "protocol=https\nhost=github.com.evil.example\n",
        "protocol=https\nhost=api.github.com\n",
        "protocol=http\nhost=gist.github.com\n",
        "host=github.com\n",
        "",
    ] {
        assert_eq!(ask(&home, "get", other), "", "{other}");
    }
    // Git says these after each use, with the password.
    for word in ["store", "erase", "dance"] {
        let said = format!("{github}username=sam\npassword=x\n");
        assert_eq!(ask(&home, word, &said), "");
    }
    assert_eq!(home.keys.asked().len(), 3);
    // An entry of its own comes first. Somebody who signs in with another name gets nothing, and Git asks them.
    home.keys
        .add(entry("https://github.com", "sam-bot", Secret::new("own")));
    assert_eq!(
        ask(&home, "get", github),
        "username=sam-bot\npassword=own\n"
    );
    assert_eq!(ask(&home, "get", &format!("{github}username=sam\n")), "");
    home.keys.add(entry(
        "https://odd.example",
        "sam",
        Secret::new("a\nhost=evil.example"),
    ));
    let odd = ask(&home, "get", "protocol=https\nhost=odd.example\n");
    assert_eq!(odd, "");
}
