//! The real program between `gh` and a made-up GitHub, with a made-up Doma Keys behind it. The real `gh` has no network at all in here, so
//! whatever works went through Doma's socket.
//!
//! `DOMA_GH` names the real one: `nix build --inputs-from . nixpkgs#gh`. Without it, only a few lines of HTTP stand in for it.

use doma_guard::Answer;
use doma_key_programs::moving::{Places, back, gh as plan};
use doma_keys::fake::{self, Fake};
use doma_keys::{Client, Core, NewEntry, Role, Secret, State, Travel, github as rules};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const TOKEN: &str = "gho_madeup_only_doma_knows";

/// Where `gh` gets a token after somebody has said yes in the browser.
const TOKEN_AT: &str = "POST /login/oauth/access_token";

type Seen = Arc<Mutex<Vec<String>>>;

/// Everything that belongs to one computer of Sam.
struct World {
    home: tempfile::TempDir,
    keys: Fake,
    seen: Seen,
    program: Child,
    /// Of the next `gh`, as the guard would find it.
    pid: AtomicI32,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

impl World {
    fn new() -> World {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("run/doma-keys");
        fs::create_dir_all(&folder).unwrap();
        let keys = Fake::new();
        let last = None;
        keys.set_travel(Travel::Together { last, waits: false });
        keys.serve(&folder.join("owner"), Role::Window).unwrap();
        keys.serve(&folder.join("github"), Role::GitHub).unwrap();
        let (address, seen) = github();
        let listener = UnixListener::bind(folder.join("gh")).unwrap();
        let socket = listener.as_raw_fd();
        let program = std::env::var_os("CARGO_BIN_EXE_doma-keys-github");
        let program = program.unwrap_or(env!("CARGO_BIN_EXE_doma-keys-github").into());
        let mut program = Command::new(program);
        program
            .env("DOMA_KEYS", &folder)
            .env("DOMA_GITHUB", address.to_string())
            .env("LISTEN_FDS", "1");
        // SAFETY: two calls to the kernel, as systemd does it. It ends with this test, also if somebody ends that one.
        unsafe {
            program.pre_exec(move || {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                match (socket, libc::dup2(socket, 3)) {
                    (_, -1) => Err(std::io::Error::last_os_error()),
                    // The same one stays closed for the next program otherwise.
                    (3, _) if libc::fcntl(3, libc::F_SETFD, 0) == -1 => {
                        Err(std::io::Error::last_os_error())
                    }
                    _ => Ok(()),
                }
            });
        }
        let program = program.spawn().unwrap();
        World {
            home,
            keys,
            seen,
            program,
            pid: AtomicI32::new(1),
        }
    }

    fn folder(&self) -> PathBuf {
        self.home.path().join("run/doma-keys")
    }

    fn with_token(self) -> World {
        let token = NewEntry::token("gh", rules::TOKEN, "api.github.com", Secret::new(TOKEN));
        self.keys.add(token);
        self
    }

    /// The next process at the socket is another run, below Claude Code.
    fn is_run_by_claude(&self) {
        let mut chain = fake::chain(&[("gh", false), ("bash", false), ("claude", true)]);
        chain.by = fake::asker(Role::Program).by;
        chain.who.programs[0].pid = self.pid.fetch_add(1, Ordering::Relaxed);
        self.keys.everybody_is(chain);
    }

    fn is_typed(&self) {
        let mut chain = fake::chain(&[("gh", true), ("bash", false)]);
        chain.who.programs[0].pid = self.pid.fetch_add(1, Ordering::Relaxed);
        self.keys.everybody_is(chain);
    }

    /// What a program hears that says this at the socket.
    fn say(&self, first: &str) -> String {
        let mut stream = UnixStream::connect(self.folder().join("gh")).unwrap();
        let request = format!(
            "{first} HTTP/1.1\r\nHost: api.github.com\r\nAuthorization: token kept-in-doma-keys\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut heard = String::new();
        stream.read_to_string(&mut heard).unwrap();
        heard
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }

    /// Runs the real one, below Claude Code, without a network.
    fn gh(&self, words: &[&str]) -> (bool, String) {
        self.is_run_by_claude();
        said(&self.command(words).output().unwrap(), words)
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut run = command(self.home.path(), "unshare");
        run.args(["-rn", "--", &std::env::var("DOMA_GH").unwrap()])
            .args(words)
            .env("GH_NO_UPDATE_NOTIFIER", "1");
        run
    }
}

fn said(output: &Output, words: &[&str]) -> (bool, String) {
    let text = [&output.stdout, &output.stderr]
        .map(|text| String::from_utf8_lossy(text).into_owned())
        .concat();
    println!("$ gh {}\n{text}", words.join(" "));
    (output.status.success(), text)
}

/// A command with a home folder and settings of its own.
fn command(home: &Path, program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .current_dir(home);
    for name in [
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "GH_CONFIG_DIR",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "DISPLAY",
        "WAYLAND_DISPLAY",
    ] {
        command.env_remove(name);
    }
    command
}

#[test]
fn whoever_comes_to_the_socket_gets_nothing_without_a_question() {
    let world = World::new().with_token();
    world.keys.will_say(Answer::No);
    let heard = world.say("GET /user");
    assert!(heard.starts_with("HTTP/1.1 403 Forbidden"), "{heard}");
    assert!(heard.contains("You didn't allow it."), "{heard}");
    let question = world.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "use GitHub");
    // Only the program says what it is, and a yes is good for more than this request.
    let facts: Vec<(&str, &str)> = question
        .facts
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    assert_eq!(facts[0].0, "It says");
    assert_eq!(
        facts[1],
        (
            "What",
            "Read, and work on issues, pull requests and releases"
        )
    );
    assert!(world.seen().is_empty(), "nobody has asked GitHub");
    // A yes is for the use of the token, and nobody sees it.
    let heard = world.say("DELETE /repos/sam/shop");
    assert!(heard.starts_with("HTTP/1.1 200"), "{heard}");
    assert!(!heard.contains(TOKEN), "{heard}");
    let question = world.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "delete the repository sam/shop");
    assert_eq!(question.minutes, 0);
    assert!(world.seen()[0].ends_with(&format!("[token {TOKEN}]")));
    // What nobody can read isn't asked about.
    let heard = world.say("POST //graphql");
    assert!(heard.contains("can't tell what this would do"), "{heard}");
    assert_eq!(world.keys.asked().len(), 2);
    let line = world.keys.logged().pop().unwrap();
    assert!(!line.seen && line.used == "gh", "{line:?}");
}

#[test]
fn it_says_what_is_the_matter() {
    let world = World::new();
    let heard = world.say("GET /user");
    assert!(
        heard.contains("Doma Keys has no token for GitHub"),
        "{heard}"
    );
    let world = world.with_token();
    world.keys.set_state(State::Locked);
    let heard = world.say("GET /user");
    assert!(heard.contains("Doma Keys is locked."), "{heard}");
    assert!(world.keys.asked().is_empty());
}

#[test]
fn what_is_typed_needs_no_question_for_everyday_work() {
    let world = World::new().with_token();
    world.is_typed();
    for first in ["GET /user", "POST /repos/sam/shop/issues"] {
        assert!(world.say(first).starts_with("HTTP/1.1 200"));
    }
    assert!(world.keys.asked().is_empty());
    world.say("PUT /repos/sam/shop/collaborators/eve");
    assert_eq!(world.keys.asked().len(), 1);
}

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
    // The first sign-in gets a token that ends, and the next one another kind.
    let is_new = !seen
        .lock()
        .unwrap()
        .iter()
        .any(|line| line.contains(TOKEN_AT));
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
        "POST /login/device/code" => (
            "200 OK",
            "",
            r#"{"device_code":"d","user_code":"ABCD-1234","verification_uri":"https://github.com/login/device","expires_in":60,"interval":1}"#,
        ),
        TOKEN_AT if is_new => (
            "200 OK",
            "",
            r#"{"access_token":"gho_ends","token_type":"bearer","scope":"repo,read:org,gist","expires_in":28800,"refresh_token":"ghr_next","refresh_token_expires_in":15897600}"#,
        ),
        TOKEN_AT => (
            "200 OK",
            "",
            r#"{"access_token":"gho_madeup_only_doma_knows","token_type":"bearer","scope":"repo,read:org,gist"}"#,
        ),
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
        "POST /event-subscriptions" => ("201 Created", "", r#"{"id":"s1"}"#),
        "GET /event-subscriptions/s1/events" => (
            "200 OK",
            "X-Kind: stream\r\n",
            "id: 1\nevent: message\ndata: {\"specversion\":\"1.0\",\"id\":\"1\",\"type\":\"com.github.pull_request.state.changed.v1\",\"data\":{}}\n\n",
        ),
        _ if host == "uploads.github.com" => (
            "201 Created",
            "",
            r#"{"id":3,"name":"new.bin","state":"uploaded"}"#,
        ),
        _ => ("200 OK", "", "{}"),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\n{more}Content-Type: {}\r\nContent-Length: {}\r\n\r\n",
        match more.contains("stream") {
            true => "text/event-stream",
            false => "application/json",
        },
        answer.len()
    );
    let _ = stream.write_all((head + answer).as_bytes());
}

/// From the settings as `gh auth login` leaves them, all the way, and back again.
#[test]
#[ignore = "needs gh, named in DOMA_GH"]
fn gh_does_its_work_without_a_token_and_without_a_network() {
    let world = World::new();
    let home = world.home.path();
    let mut places = Places::below(home);
    places.socket = world.folder().join("gh");
    let settings = home.join(".config/gh");
    fs::create_dir_all(&settings).unwrap();
    let hosts = format!(
        "github.com:\n    users:\n        sam:\n            oauth_token: {TOKEN}\n    git_protocol: ssh\n    oauth_token: {TOKEN}\n    user: sam\n"
    );
    fs::write(settings.join("hosts.yml"), &hosts).unwrap();
    let mut window = Client::at(&world.folder().join("owner")).unwrap();
    // As somebody who has said yes to *Authenticate Git with your GitHub credentials?*
    let setup = ["auth", "setup-git", "--hostname", "github.com"];
    assert!(world.command(&setup).status().unwrap().success());
    plan(&places).unwrap().run(&mut window, false).unwrap();
    let git = fs::read_to_string(home.join(".gitconfig")).unwrap();
    assert_eq!(git.matches("\thelper = doma # In place of gh\n").count(), 2);
    assert!(!git.contains("git-credential"), "{git}");
    let left = fs::read_to_string(settings.join("hosts.yml")).unwrap();
    assert!(!left.contains(TOKEN), "{left}");

    fs::write(home.join("new.bin"), vec![7; 3_000_000]).unwrap();
    let asked = || world.keys.asked().len();
    let works = |words: &[&str]| {
        let (works, text) = world.gh(words);
        assert!(works, "{text}");
        text
    };
    assert!(works(&["auth", "status"]).contains("Logged in to github.com account sam"));
    assert!(works(&["pr", "list", "-R", "sam/shop"]).contains("Fix the tray"));
    let before = asked();
    let create = [
        "pr", "create", "-R", "sam/shop", "--title", "A", "--body", "B", "--head", "fix-tray",
    ];
    assert!(works(&create).contains("/pull/8"));
    assert_eq!(asked(), before + 1, "one command is one question");
    let question = world.keys.asked().pop().unwrap();
    assert_eq!(
        (question.wants.as_str(), question.minutes, question.seconds),
        ("use GitHub", 240, 100)
    );
    assert_eq!(question.program, "gh pr create -R sam/shop");
    works(&["release", "upload", "v1", "new.bin", "-R", "sam/shop"]);
    works(&["release", "download", "v1", "-R", "sam/shop"]);
    assert_eq!(fs::read(home.join("old.bin")).unwrap(), b"four");
    works(&["api", "repos/sam/shop/issues", "-f", "title=A"]);
    works(&["api", "graphql", "-f", "query={ viewer { login } }"]);
    fs::write(home.join("issue.json"), r#"{"title":"A"}"#).unwrap();
    works(&["api", "repos/sam/shop/issues", "--input", "issue.json"]);

    // What `gh pr create` proposes to an agent that waits for a review.
    let listen = [
        "event",
        "listen",
        "--resource",
        "https://github.com/sam/shop/pull/8",
        "--event",
        "com.github.pull_request.state.changed.v1",
        "--timeout",
        "5s",
    ];
    let before = asked();
    assert!(works(&listen).contains("com.github.pull_request.state.changed.v1"));
    assert_eq!(asked(), before + 1, "to wait is no change");

    // Deleting, inviting and publishing ask each time, whatever the owner has allowed for a while.
    world.keys.will_say(Answer::Until);
    works(&["pr", "list", "-R", "sam/shop"]);
    let before = asked();
    works(&["pr", "list", "-R", "sam/shop"]);
    assert_eq!(asked(), before, "that is allowed for a while");
    for (words, wants) in [
        (
            &["api", "-X", "DELETE", "repos/sam/old"][..],
            "delete the repository sam/old",
        ),
        (
            &["api", "-X", "PUT", "repos/sam/shop/collaborators/eve"],
            "change who may work in it, a collaborator of sam/shop",
        ),
        (
            &[
                "repo",
                "edit",
                "sam/shop",
                "--visibility",
                "public",
                "--accept-visibility-change-consequences",
            ],
            "change the settings of the repository sam/shop",
        ),
    ] {
        for _ in 0..2 {
            let before = asked();
            works(words);
            assert_eq!(asked(), before + 1, "{words:?}");
            assert_eq!(world.keys.asked().pop().unwrap().wants, wants);
        }
    }
    world.keys.will_say(Answer::No);
    let (works_not, text) = world.gh(&["api", "-X", "DELETE", "repos/sam/old"]);
    assert!(
        !works_not && text.contains("You didn't allow it."),
        "{text}"
    );

    // Somebody else's token goes through as it is.
    let mut bot = world.command(&["api", "bot"]);
    let bot = bot.env("GH_TOKEN", "gho_of_a_bot").output().unwrap();
    assert!(said(&bot, &["api", "bot"]).0);
    assert!(
        world
            .seen()
            .last()
            .unwrap()
            .ends_with("[token gho_of_a_bot]")
    );
    assert_eq!(works(&["auth", "token"]).trim(), "kept-in-doma-keys");
    let seen = world.seen();
    println!("GitHub saw:\n{}", seen.join("\n"));
    for line in &seen {
        let is_ours = line.contains(" api.github.com ") || line.contains(" uploads.github.com ");
        let has_token = line.contains(TOKEN);
        assert_eq!(has_token, is_ours && !line.contains("bot"), "{line}");
        assert!(!line.contains("kept-in-doma-keys"), "{line}");
    }
    let upload = |line: &&String| line.contains("uploads.github.com") && line.contains(" 3000000 ");
    assert!(seen.iter().any(|line| upload(&line)));

    // Everything back.
    let row = world.keys.rows().pop().unwrap();
    let details = world.keys.details(&row.id).unwrap();
    let value = |name: &str| Ok(world.keys.value(&row.id, name).unwrap());
    back(&places, &details, value)
        .unwrap()
        .unwrap()
        .write()
        .unwrap();
    assert_eq!(
        fs::read_to_string(settings.join("hosts.yml")).unwrap(),
        hosts
    );
    assert_eq!(works(&["auth", "token"]).trim(), TOKEN);
    let (is_there, text) = world.gh(&["api", "user"]);
    assert!(!is_there, "it goes to the internet itself again: {text}");
}

/// `gh` keeps its token in the keyring of the desktop if there is one. The keyring here is one that the test brings: `DOMA_KEYRING` names
/// `oo7-daemon`.
#[test]
#[ignore = "needs gh and a keyring, named in DOMA_GH and DOMA_KEYRING"]
fn a_token_in_the_keyring_moves_too() {
    let world = World::new();
    // `with-token` asks GitHub whose it is.
    let sign_in = "auth login --with-token --hostname github.com --git-protocol ssh";
    with_a_keyring(&world, sign_in, "in_the_keyring");
    assert_eq!(world.keys.rows()[0].user, "sam");
    // `gh auth logout` would have it ended at GitHub, and then Doma Keys has a dead one.
    let seen = world.seen();
    assert!(
        seen.iter().all(|line| !line.starts_with("DELETE")),
        "{seen:?}"
    );
    let row = world.keys.rows().pop().unwrap();
    assert_eq!(world.keys.value(&row.id, "token").unwrap().reveal(), TOKEN);
}

/// What `gh auth login` gets by itself since the end of 2026: a token for eight hours. It stays, and somebody hears what to do.
#[test]
#[ignore = "needs gh and a keyring, named in DOMA_GH and DOMA_KEYRING"]
fn a_token_that_ends_is_changed_for_one_that_stays() {
    let world = World::new();
    let sign_in = "auth login --web --hostname github.com --git-protocol ssh --skip-ssh-key";
    with_a_keyring(&world, sign_in, "one_that_ends_and_one_that_stays");
    let row = world.keys.rows().pop().unwrap();
    assert_eq!(world.keys.value(&row.id, "token").unwrap().reveal(), TOKEN);
}

#[test]
#[ignore = "only below another test"]
fn one_that_ends_and_one_that_stays() {
    let Some(places) = made_up_places() else {
        return;
    };
    let why = plan(&places).err().unwrap().to_string();
    let words = why.split_once("“gh ").unwrap().1.split_once('”').unwrap().0;
    // As the sentence says it.
    let mut gh = Command::new("gh");
    let gh = gh.args(words.split(' ')).env("BROWSER", "true");
    assert!(gh.status().unwrap().success(), "{why}");
    let moved = plan(&places).unwrap();
    let moved = moved.run(&mut Client::connect().unwrap(), false).unwrap();
    assert!(!moved.stays_in_the_keyring);
}

/// Names the home folder that belongs to the test around it.
const MADE_UP_HOME: &str = "DOMA_MADE_UP_HOME";

/// **Never those of whoever runs the tests.** With `--include-ignored`, these parts start by themselves too, and would sign somebody in or out.
fn made_up_places() -> Option<Places> {
    let home = std::env::var_os(MADE_UP_HOME)?;
    let places = Places::of_the_owner()?;
    let is_inside = [&places.home, &places.config, &places.gh, &places.cargo]
        .into_iter()
        .all(|path| path.starts_with(&home));
    is_inside.then_some(places)
}

/// Signs in with these words of `gh`, and then runs this test, with a keyring around both.
fn with_a_keyring(world: &World, sign_in: &str, test: &str) {
    let home = world.home.path();
    let keyring = std::env::var("DOMA_KEYRING").unwrap();
    let gh = std::env::var("DOMA_GH").unwrap();
    let script = format!(
        "printf amber | {keyring} --login >/dev/null 2>&1 & \
         until busctl --user --quiet status org.freedesktop.secrets; do :; done >/dev/null 2>&1; \
         echo {TOKEN} | {gh} {sign_in}; \
         cat .config/gh/hosts.yml; {program} --exact {test} --include-ignored --nocapture; \
         kill $!",
        program = std::env::current_exe().unwrap().display(),
    );
    let settings = home.join(".config/gh");
    fs::create_dir_all(&settings).unwrap();
    fs::write(
        settings.join("config.yml"),
        format!(
            "http_unix_socket: {}\n",
            world.folder().join("gh").display()
        ),
    )
    .unwrap();
    let mut bus = command(home, "timeout");
    let folder = Path::new(&gh).parent().unwrap().display().to_string();
    let path = std::env::var("PATH").unwrap();
    bus.args(["30", "dbus-run-session", "--", "sh", "-c", &script])
        .env("PATH", format!("{folder}:{path}"))
        .env("DOMA_KEYS", world.folder())
        .env("BROWSER", "true")
        .env(MADE_UP_HOME, home)
        .env_remove("CARGO_HOME")
        .env("XDG_RUNTIME_DIR", home.join("run"));
    let output = bus.output().unwrap();
    let (works, text) = said(&output, &["in the keyring"]);
    assert!(works && text.contains("1 passed"), "{text}");
}

/// The part of the test above that runs with that keyring around it.
#[test]
#[ignore = "only below another test"]
fn in_the_keyring() {
    let Some(places) = made_up_places() else {
        return;
    };
    let hosts = || fs::read_to_string(places.gh.join("hosts.yml")).unwrap();
    assert!(!hosts().contains(TOKEN), "gh has put it into the keyring");
    // Settings without a token in them, so that gh can only have it from the keyring.
    let other = places.home.join("other");
    fs::create_dir(&other).unwrap();
    for name in ["hosts.yml", "config.yml"] {
        fs::copy(places.gh.join(name), other.join(name)).unwrap();
    }
    let in_the_keyring = || {
        let mut gh = Command::new("gh");
        let gh = gh.args(["auth", "token"]).env("GH_CONFIG_DIR", &other);
        String::from_utf8(gh.output().unwrap().stdout).unwrap()
    };
    assert_eq!(in_the_keyring().trim(), TOKEN);
    let plan = plan(&places).unwrap();
    assert_eq!(plan.entries().len(), 1);
    let moved = plan.run(&mut Client::connect().unwrap(), false).unwrap();
    assert!(!moved.stays_in_the_keyring);
    let settings = hosts();
    assert_eq!(
        settings.matches("oauth_token: kept-in-doma-keys").count(),
        2
    );
    // Whoever signs out later isn't told that there is no token.
    fs::copy(places.gh.join("hosts.yml"), other.join("hosts.yml")).unwrap();
    let mut out = Command::new("gh");
    out.args(["auth", "logout", "--hostname", "github.com"])
        .env("GH_CONFIG_DIR", &other);
    assert!(out.status().unwrap().success());
    assert_eq!(in_the_keyring(), "");
    assert!(
        hosts().contains("oauth_token: kept-in-doma-keys"),
        "{}",
        hosts()
    );
    assert!(hosts().contains("user: sam"), "{}", hosts());
    let token = Command::new("gh").args(["auth", "token"]).output().unwrap();
    assert_eq!(token.stdout, b"kept-in-doma-keys\n");
}
