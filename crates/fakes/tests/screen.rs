//! `doma-fake` works on a virtual screen and nowhere else, and ends with it.

mod common;

use common::{DEADLINE, PROGRAM, Screen, error, in_a_screen, in_time, text};
use doma_bus::types::Ask;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Stdio;

const ALL: [&str; 6] = [
    "activation",
    "folders",
    "confirm",
    "login",
    "computer",
    "nix",
];

#[test]
fn it_refuses_to_run_anywhere_else() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("home")).unwrap();
    for part in ALL {
        let mut command = in_a_screen(folder.path(), PROGRAM);
        let output = command
            .arg(part)
            .env_remove("DOMA_SCREEN")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{part}");
        assert!(
            text(&output).contains("DOMA_SCREEN isn't set"),
            "{}",
            text(&output)
        );
    }
    // A terminal of the owner in which somebody has set the variable.
    let user = rustix::process::getuid().as_raw();
    for part in &ALL[..3] {
        for address in [
            "",
            &format!("unix:path=/run/user/{user}/bus"),
            "unix:path=/run/dbus/system_bus_socket",
        ] {
            let output = in_a_screen(folder.path(), PROGRAM)
                .arg(part)
                .env("DBUS_SESSION_BUS_ADDRESS", address)
                .env("DBUS_SYSTEM_BUS_ADDRESS", address)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{part} {address}");
            assert!(text(&output).contains("BUS_ADDRESS"), "{}", text(&output));
        }
    }
    assert_eq!(
        fs::read_dir(folder.path().join("home")).unwrap().count(),
        1,
        "only its own state"
    );
}

#[test]
fn it_moves_nothing_in_a_real_home_folder() {
    if rustix::process::getuid().is_root() {
        // To root, the folder around every home folder is its own.
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let output = in_a_screen(folder.path(), PROGRAM)
        .arg("folders")
        .env("HOME", "/usr/share")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        text(&output).contains("isn't the home folder of a virtual screen"),
        "{}",
        text(&output)
    );
    assert!(!folder.path().join("persistent").exists());
}

#[tokio::test]
async fn it_ends_with_the_bus() {
    let mut screen = Screen::new().await;
    screen.activation().await.generations().await.unwrap();
    screen.folders().await.list().await.unwrap();
    let bus = zbus::fdo::DBusProxy::new(&screen.connection).await.unwrap();
    let mut processes = Vec::new();
    for name in ["os.doma.Activation", "os.doma.Folders"] {
        let pid = bus
            .get_connection_unix_process_id(name.try_into().unwrap())
            .await
            .unwrap();
        let pid = rustix::process::Pid::from_raw(pid.cast_signed()).unwrap();
        processes
            .push(rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).unwrap());
    }
    screen.bus.end();
    let limit = rustix::time::Timespec {
        tv_sec: DEADLINE.as_secs().cast_signed(),
        tv_nsec: 0,
    };
    for process in &processes {
        let mut ended = [rustix::event::PollFd::new(
            process,
            rustix::event::PollFlags::IN,
        )];
        assert_eq!(rustix::event::poll(&mut ended, Some(&limit)).unwrap(), 1);
    }
}

fn question() -> String {
    let ask = Ask {
        program: "/usr/bin/example".into(),
        pid: 4711,
        wants: "activate a new version".into(),
        differences: Vec::new(),
        files: Vec::new(),
    };
    serde_json::to_string(&ask).unwrap()
}

#[tokio::test]
async fn the_owner_says_what_the_fixture_wants() {
    let ask = question();
    let screen = Screen::with(&[("DOMA_CONFIRM", "no")]).await;
    let prompt = screen.confirm().await;
    assert_eq!(prompt.ask(&ask).await.unwrap(), "no");
    screen.wish("confirm = \"yes\"");
    assert_eq!(prompt.ask(&ask).await.unwrap(), "yes");
    assert_eq!(error(prompt.ask("{\"title\":1}").await).0, "Refused");
    let calls = screen.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0]["arguments"][0]["wants"], "activate a new version");
    assert_eq!(calls[0]["answer"], "no");

    let screen = Screen::new().await;
    assert_eq!(screen.confirm().await.ask(&ask).await.unwrap(), "yes");
}

#[test]
fn with_ask_the_real_prompt_starts() {
    // A concurrent fork can inherit a writable copy until exec and make it fail with ETXTBSY.
    // Hard-link the built program so current_exe finds the prompt in this test's own folder.
    let fake = fs::canonicalize(PROGRAM).unwrap();
    let folder = tempfile::tempdir_in(fake.parent().unwrap()).unwrap();
    let program = folder.path().join("doma-fake");
    fs::hard_link(fake, &program).unwrap();
    let prompt = folder.path().join("doma-confirm");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin/doma-confirm");
    symlink(fixture, &prompt).unwrap();
    let start = || {
        let mut command = in_a_screen(folder.path(), program.to_str().unwrap());
        command
            .arg("confirm")
            .env("DOMA_CONFIRM", "ask")
            .output()
            .unwrap()
    };
    assert_eq!(start().stdout, b"the real one\n");
    fs::remove_file(&prompt).unwrap();
    let output = start();
    assert!(!output.status.success() && text(&output).contains("doma-confirm can't be started"));
}

/// Says something to the login service, as a greeter does.
fn say(stream: &mut UnixStream, request: Value) -> Value {
    let request = request.to_string();
    stream
        .write_all(&(request.len() as u32).to_ne_bytes())
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut length = [0; 4];
    stream.read_exact(&mut length).unwrap();
    let mut answer = vec![0; u32::from_ne_bytes(length) as usize];
    stream.read_exact(&mut answer).unwrap();
    serde_json::from_slice(&answer).unwrap()
}

fn connect(socket: &Path) -> UnixStream {
    let stream = UnixStream::connect(socket).unwrap();
    stream.set_read_timeout(Some(DEADLINE)).unwrap();
    stream
}

#[test]
fn amber_signs_in_and_nobody_else() {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("greetd.sock");
    // Left by one that was cut off.
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    // The greeter says that it is there, and ends once somebody has signed in.
    let mut login = in_a_screen(folder.path(), PROGRAM)
        .args(["login", "--", "sh", "-c", "echo $GREETD_SOCK; read line"])
        .env("GREETD_SOCK", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(login.stdout.take().unwrap());
    let mut line = String::new();
    said.read_line(&mut line).unwrap();
    assert_eq!(line.trim(), socket.to_str().unwrap());

    let create = |user: &str| json!({"type": "create_session", "username": user});
    let password = |text: &str| json!({"type": "post_auth_message_response", "response": text});
    let start = json!({"type": "start_session", "cmd": ["doma-session-manager"], "env": ["XDG_SESSION_TYPE=wayland"]});
    let success = json!({"type": "success"});
    let mut greeter = connect(&socket);
    let asks = say(&mut greeter, create("amber"));
    assert_eq!(
        asks,
        json!({"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "})
    );
    let no = say(&mut greeter, password("wrong"));
    assert_eq!(
        (&no["type"], &no["error_type"]),
        (&json!("error"), &json!("auth_error"))
    );
    // The failed attempt stays, also for the next greeter, until somebody cancels it.
    let mut greeter = connect(&socket);
    assert_eq!(say(&mut greeter, create("amber"))["error_type"], "error");
    assert_eq!(
        say(&mut greeter, json!({"type": "cancel_session"})),
        success
    );
    assert_eq!(
        say(&mut greeter, create("somebody"))["type"],
        "auth_message"
    );
    assert_eq!(
        say(&mut greeter, password("amber"))["error_type"],
        "auth_error"
    );
    assert_eq!(
        say(&mut greeter, json!({"type": "cancel_session"})),
        success
    );
    assert_eq!(say(&mut greeter, create("amber"))["type"], "auth_message");
    assert_eq!(say(&mut greeter, start.clone())["error_type"], "error");
    assert_eq!(say(&mut greeter, password("amber")), success);
    assert_eq!(say(&mut greeter, start), success);

    login.stdin.take().unwrap().write_all(b"\n").unwrap();
    let mut session = String::new();
    said.read_to_string(&mut session).unwrap();
    assert!(login.wait().unwrap().success());
    let session: Value = serde_json::from_str(&session).unwrap();
    assert_eq!(session["cmd"], json!(["doma-session-manager"]));
    assert!(!socket.exists());
    let calls = fs::read_to_string(
        folder
            .path()
            .join("home/.local/state/doma/fake-calls.jsonl"),
    )
    .unwrap();
    assert!(
        calls.contains("create_session") && !calls.contains("wrong"),
        "{calls}"
    );
}

#[tokio::test]
async fn a_greeter_that_fails_is_noticed() {
    let folder = tempfile::tempdir().unwrap();
    let mut command = in_a_screen(folder.path(), PROGRAM);
    command
        .args(["login", "--", "false"])
        .env("GREETD_SOCK", folder.path().join("s"));
    let output =
        in_time(async { tokio::task::spawn_blocking(move || command.output()).await }).await;
    let output = output.unwrap().unwrap();
    assert!(!output.status.success() && text(&output).contains("greeter has failed"));
}
