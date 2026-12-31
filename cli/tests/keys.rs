//! `doma keys` against a made-up Doma Keys, which answers through the same door as the real one.

use doma_guard::Answer;
use doma_keys::fake::{Fake, PASSWORD, content};
use doma_keys::{Core, NewEntry, Role, Secret, State, Travel, field};
use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

struct World {
    home: tempfile::TempDir,
    keys: Fake,
}

impl World {
    /// With the entries of the approved pictures. `role` is whoever starts the command.
    fn new(role: Role) -> World {
        let home = tempfile::tempdir().unwrap();
        let keys = Fake::with_content_at(&content::now());
        std::fs::create_dir(home.path().join("keys")).unwrap();
        keys.serve(&home.path().join("keys/owner"), role).unwrap();
        World { home, keys }
    }

    fn at(&self, file: &str) -> PathBuf {
        self.home.path().join(file)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::create_dir_all(self.at(file).parent().unwrap()).unwrap();
        std::fs::write(self.at(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.at(file)).unwrap()
    }

    fn doma(&self, words: &[&str]) -> Command {
        let mut doma = Command::new(env!("CARGO_BIN_EXE_doma"));
        doma.arg("keys")
            .args(words)
            .env("HOME", self.home.path())
            .env("DOMA_KEYS", self.at("keys"))
            .current_dir(self.home.path())
            .stdin(Stdio::null());
        for name in ["XDG_CONFIG_HOME", "GH_CONFIG_DIR", "CARGO_HOME"] {
            doma.env_remove(name);
        }
        doma
    }

    fn said(&self, words: &[&str]) -> (i32, String) {
        said(&self.doma(words).output().unwrap())
    }

    /// Something comes through a pipe.
    fn hears(&self, words: &[&str], input: &str) -> (i32, String) {
        let mut doma = self.doma(words);
        let doma = doma.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut doma = doma.stderr(Stdio::piped()).spawn().unwrap();
        // It can have ended without reading.
        let _ = doma.stdin.take().unwrap().write_all(input.as_bytes());
        said(&doma.wait_with_output().unwrap())
    }

    fn value(&self, title: &str, name: &str) -> String {
        let rows = self.keys.rows();
        let row = rows.iter().find(|row| row.title == title).unwrap();
        self.keys.value(&row.id, name).unwrap().reveal().to_owned()
    }

    /// A project in a folder that is really there.
    fn project(&self, title: &str, folder: &str, values: &[(&str, &str)]) {
        std::fs::create_dir_all(self.at(folder)).unwrap();
        let values = values
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)));
        let folder = self.at(folder);
        self.keys
            .add(NewEntry::project(title, folder.to_str().unwrap(), values));
    }
}

fn said(output: &Output) -> (i32, String) {
    let text = [&output.stdout, &output.stderr].map(|text| String::from_utf8_lossy(text));
    (output.status.code().unwrap(), text.concat())
}

#[test]
fn it_says_how_it_is_and_what_is_there() {
    let world = World::new(Role::Program);
    let (code, text) = world.said(&["status"]);
    assert_eq!(
        (code, text.as_str()),
        (
            0,
            "Doma Keys is open.\nYour other computers have the same entries.\n"
        )
    );
    let (_, text) = world.said(&["list"]);
    assert!(text.starts_with("SSH keys\n  PC\n  Server\n"), "{text}");
    assert!(
        text.contains("\n  crates.io   ends on 11 January 2027\n"),
        "{text}"
    );
    assert!(text.contains("\n  shop         DATABASE_URL, "), "{text}");
    for hidden in ["Bank", "GitHub", "made-up"] {
        assert!(!text.contains(hidden), "{text}");
    }
    let (_, json) = world.said(&["list", "--json"]);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json[1]["name"], "gh");
    assert_eq!(json[1]["from"], "gh:github.com");

    world.keys.set_state(State::Locked);
    world.write(
        ".config/gh/hosts.yml",
        "github.com:\n    oauth_token: gho_madeup\n    user: sam\n",
    );
    let (code, text) = world.said(&["status"]);
    assert_eq!(code, 0);
    assert!(text.contains("doma keys unlock"), "{text}");
    assert!(
        text.contains("“doma keys move gh” moves it here."),
        "{text}"
    );
    // `gh auth login` puts it into the keyring where it finds one, and leaves only the name.
    world.write(
        ".config/gh/hosts.yml",
        "github.com:\n    git_protocol: ssh\n    users:\n        sam:\n    user: sam\n",
    );
    let (_, text) = world.said(&["status"]);
    assert!(
        text.contains("gh has a token in the keyring") && text.contains("“doma keys move gh”"),
        "{text}"
    );
    let (code, _) = world.said(&["get", "gh"]);
    assert_eq!(code, 9);
    let mut nowhere = world.doma(&["status"]);
    let (code, text) = said(&nowhere.env("DOMA_KEYS", "/nonexistent").output().unwrap());
    assert!(
        code == 9 && text.starts_with("Doma Keys isn't there."),
        "{text}"
    );
}

#[test]
fn a_value_comes_out_only_after_a_yes() {
    let world = World::new(Role::Typed);
    world.keys.will_say(Answer::No);
    let (code, text) = world.said(&["get", "gh"]);
    assert_eq!((code, text.as_str()), (3, "You didn't allow it.\n"));
    for (words, value) in [
        (&["get", "gh"][..], "made-up gh token\n"),
        (&["get", "shop", "STRIPE_KEY"], "made-up shop STRIPE_KEY\n"),
        (&["get", "shop/STRIPE_KEY"], "made-up shop STRIPE_KEY\n"),
        (
            &["get", "doma://shop/STRIPE_KEY"],
            "made-up shop STRIPE_KEY\n",
        ),
        (&["get", "cargo:crates-io"], "made-up crates.io token\n"),
    ] {
        let before = world.keys.asked().len();
        assert_eq!(world.said(words), (0, value.into()), "{words:?}");
        assert_eq!(world.keys.asked().len(), before + 1, "{words:?}");
    }
    let (_, all) = world.said(&["get", "weather-bot"]);
    assert!(
        all.ends_with("\nWEATHER_KEY='made-up weather-bot WEATHER_KEY'\n"),
        "{all}"
    );
    let before = world.keys.asked().len();
    // The answer for a login is the same as for nothing.
    for name in ["Bank", "Nothing", "shop/NOTHING"] {
        assert_eq!(world.said(&["get", name]).0, 4, "{name}");
    }
    assert_eq!(world.said(&["get", "PC"]).0, 3);
    assert_eq!(
        world.keys.asked().len(),
        before,
        "nobody is asked for nothing"
    );
}

#[test]
fn something_new_goes_in_through_a_pipe() {
    let world = World::new(Role::Typed);
    let (code, text) = world.hears(&["add", "Weather", "--server", "a.example"], "first1\n");
    assert_eq!(
        (code, text.as_str()),
        (0, "Doma Keys has it now, in “Weather”.\n")
    );
    assert_eq!(world.value("Weather", "token"), "first1");
    assert!(
        world.keys.asked().is_empty(),
        "somebody has typed it, and nothing was there"
    );
    let (code, text) = world.hears(&["add", "Weather"], "second2");
    assert!(code == 3 && text.contains("--replace"), "{text}");
    assert!(
        !text.contains("first1") && !text.contains("second2"),
        "{text}"
    );
    let (code, _) = world.hears(&["add", "Weather", "--replace"], "second2");
    assert_eq!(
        (code, world.value("Weather", "token").as_str()),
        (0, "second2")
    );

    std::fs::create_dir(world.at("tray")).unwrap();
    world.keys.set_travel(Travel::NoWords);
    let (code, text) = world.hears(&["add", "KEY", "--project", "tray"], "three");
    assert!(code == 0 && text.contains("24 words"), "{text}");
    assert_eq!(world.value("tray", "env/KEY"), "three");
    let (code, _) = world.hears(&["add", "OTHER", "--project", "tray"], "four");
    assert_eq!(
        (code, world.value("tray", "env/KEY").as_str()),
        (0, "three")
    );
    assert_eq!(world.value("tray", "env/OTHER"), "four");
    assert_eq!(world.hears(&["add", "x", "--for", "curl"], "x").0, 3);
    assert_eq!(world.hears(&["add", "x"], "").0, 3);

    let world = World::new(Role::Program);
    world.keys.will_say(Answer::No);
    let (code, _) = world.hears(&["add", "Weather"], "one");
    assert_eq!((code, world.keys.asked().len()), (3, 1), "an agent asks");
}

#[test]
fn a_command_gets_the_values_of_its_project_and_a_pipe_sees_none() {
    let world = World::new(Role::Program);
    world.project("tray", "tray", &[("KEY", "sk_madeup_1"), ("PORT", "80")]);
    std::fs::create_dir(world.at("tray/src")).unwrap();
    let run = |folder: &str, words: &[&str]| {
        let mut doma = world.doma(&["run"]);
        said(
            &doma
                .args(words)
                .current_dir(world.at(folder))
                .output()
                .unwrap(),
        )
    };
    let script = [
        "--",
        "sh",
        "-c",
        "echo $PORT $KEY; echo no $KEY >&2; exit 7",
    ];
    assert_eq!(
        run("tray/src", &script),
        (
            7,
            "80 <hidden by Doma Keys>\nno <hidden by Doma Keys>\n".into()
        )
    );
    let question = world.keys.asked().pop().unwrap();
    assert_eq!(question.wants, "start with the values of tray");
    assert_eq!(question.facts[1].1, "KEY, PORT");

    // What the file names, from several entries, and under other names.
    world.write(
        "tray/.env",
        "PORT=90\nMINE=doma://tray/KEY\nCLAUDE='doma://Claude API/token'\n",
    );
    let script = ["sh", "-c", "echo ${#MINE} ${#CLAUDE} [$KEY] [$PORT]"];
    let (code, text) = run("tray/src", &script);
    assert_eq!((code, text.as_str()), (0, "11 24 [] []\n"));
    assert_eq!(world.keys.asked().len(), 3, "one for each entry");
    // Somebody has given it another name, and it is still the one of this folder.
    world.write("tray/.env", "KEY=doma://old-name/KEY\n");
    assert_eq!(run("tray", &["sh", "-c", "echo ${#KEY}"]).1, "11\n");
    let (code, text) = run("tray", &["--entry", "shop", "sh", "-c", "echo $S3_KEY"]);
    assert_eq!((code, text.as_str()), (0, "<hidden by Doma Keys>\n"));

    let before = world.keys.asked().len();
    world.write("tray/.env", "KEY=doma://tray/GONE\n");
    let (code, text) = run("tray", &["true"]);
    assert!(code == 4 && text.contains("no “tray” with GONE"), "{text}");
    std::fs::create_dir(world.at("empty")).unwrap();
    let (code, text) = run("empty", &["true"]);
    assert!(code == 4 && text.contains("doma keys move .env"), "{text}");
    assert_eq!(world.keys.asked().len(), before);
    std::fs::remove_file(world.at("tray/.env")).unwrap();
    world.keys.will_say(Answer::Nobody);
    assert_eq!(run("tray", &["touch", "started"]).0, 3);
    assert!(!world.at("tray/started").exists());
    let (code, text) = run("tray", &["no-such-program"]);
    assert!(code == 4 && text.contains("no such program"), "{text}");
}

/// systemd would write the whole environment of a crash into the journal.
#[test]
fn a_crash_tells_nobody_the_values() {
    let world = World::new(Role::Program);
    world.project("tray", "tray", &[("KEY", "sk_madeup_1")]);
    let limits = ["run", "--entry", "tray", "--", "cat", "/proc/self/limits"];
    let (code, text) = world.said(&limits);
    let core = text.lines().find(|line| line.starts_with("Max core file"));
    let core = core.unwrap_or_default().split_whitespace().nth(4);
    assert_eq!((code, core), (0, Some("1")), "{text}");
}

#[test]
fn whoever_ends_it_ends_the_command() {
    let world = World::new(Role::Program);
    world.project("tray", "tray", &[("KEY", "sk_madeup_1")]);
    let script = "trap 'kill $!; echo last words of $KEY; exit 3' TERM; echo ready; sleep 60 >/dev/null & wait";
    let mut doma = world.doma(&["run", "--entry", "tray", "--", "sh", "-c", script]);
    let mut doma = doma.stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(doma.stdout.take().unwrap());
    let mut text = String::new();
    output.read_line(&mut text).unwrap();
    kill_process(Pid::from_child(&doma), Signal::TERM).unwrap();
    assert_eq!(doma.wait().unwrap().code(), Some(3));
    output.read_to_string(&mut text).unwrap();
    assert_eq!(text, "ready\nlast words of <hidden by Doma Keys>\n");
}

/// A server in the background keeps the pipe open. The command itself has ended, and its number can be that of another program by now.
#[test]
fn it_can_be_ended_while_something_in_the_background_still_writes() {
    let world = World::new(Role::Program);
    world.project("tray", "tray", &[("KEY", "sk_madeup_1")]);
    let script = "sleep 20 & echo $!";
    let mut doma = world.doma(&["run", "--entry", "tray", "--", "sh", "-c", script]);
    let mut doma = doma.stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(doma.stdout.take().unwrap());
    let mut text = String::new();
    output.read_line(&mut text).unwrap();
    let children = format!("/proc/{0}/task/{0}/children", doma.id());
    let until = Instant::now() + Duration::from_secs(10);
    while !std::fs::read_to_string(&children).unwrap().is_empty() {
        assert!(Instant::now() < until, "the command has ended");
        std::thread::yield_now();
    }
    kill_process(Pid::from_child(&doma), Signal::TERM).unwrap();
    let code = doma.wait().unwrap().code();
    let sleep = Pid::from_raw(text.trim().parse().unwrap()).unwrap();
    let _ = kill_process(sleep, Signal::KILL);
    assert_eq!(code, Some(128 + 15));
}

/// Runs it as somebody at a terminal does, and types this once it asks. Gives back everything that the terminal has shown.
fn at_a_terminal(mut command: Command, asks: &str, typed: &str) -> (i32, String) {
    let terminal = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&terminal).unwrap();
    unlockpt(&terminal).unwrap();
    let name = ptsname(&terminal, Vec::new()).unwrap();
    let inside = File::options()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap();
    command
        .stdin(inside.try_clone().unwrap())
        .stdout(inside.try_clone().unwrap())
        .stderr(inside);
    // SAFETY: two calls to the kernel, without memory from before the fork.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()?;
            rustix::process::ioctl_tiocsctty(std::io::stdin())?;
            Ok(())
        });
    }
    let mut child = command.spawn().unwrap();
    drop(command);
    let mut terminal = File::from(terminal);
    let (mut shown, mut has_typed) = (String::new(), false);
    let mut bytes = [0; 1024];
    // It ends with an error once nobody has the other side open.
    while let Ok(count @ 1..) = terminal.read(&mut bytes) {
        shown += &String::from_utf8_lossy(&bytes[..count]);
        if !has_typed && shown.contains(asks) {
            terminal.write_all(typed.as_bytes()).unwrap();
            has_typed = true;
        }
    }
    (child.wait().unwrap().code().unwrap(), shown)
}

#[test]
fn what_somebody_types_at_a_terminal_doesnt_show() {
    let world = World::new(Role::Typed);
    world.keys.set_state(State::Locked);
    let (code, shown) = at_a_terminal(world.doma(&["unlock"]), "Your password: ", "wrong\r");
    assert_eq!(code, 3);
    assert!(
        shown.contains("That isn't the password.") && !shown.contains("wrong\r"),
        "{shown}"
    );
    let typed = format!("x\u{15}{PASSWORD}\r");
    let (code, shown) = at_a_terminal(world.doma(&["unlock"]), "Your password: ", &typed);
    assert_eq!(
        (code, shown.as_str()),
        (0, "Your password: \r\nDoma Keys is open.\r\n")
    );
    // Ctrl+C, and the terminal is as before.
    let mut shell = world.doma(&[]);
    let doma = shell.get_program().to_owned();
    shell = Command::new("sh");
    let script = "stty -a > before; \"$0\" keys add Weather; echo \"ended $?\"; stty -a > after";
    shell
        .args(["-c", script])
        .arg(doma)
        .env("HOME", world.home.path())
        .env("DOMA_KEYS", world.at("keys"))
        .current_dir(world.home.path());
    let (_, shown) = at_a_terminal(shell, "Weather (it doesn't show): ", "secr\u{3}");
    assert!(shown.contains("Nothing was done.\r\nended 3"), "{shown}");
    assert_eq!(world.read("before"), world.read("after"));
}

#[test]
fn at_a_terminal_a_command_is_itself() {
    let world = World::new(Role::Typed);
    world.project("tray", "tray", &[("KEY", "sk_madeup_1")]);
    let mut doma = world.doma(&["run", "--", "sh", "-c", "test -t 1 && echo $KEY; exit 5"]);
    doma.current_dir(world.at("tray"));
    let (code, shown) = at_a_terminal(doma, "nothing", "");
    assert_eq!((code, shown.as_str()), (5, "sk_madeup_1\r\n"));
}

#[test]
fn a_program_cant_try_passwords() {
    let world = World::new(Role::Program);
    world.keys.set_state(State::Locked);
    let (code, text) = world.hears(&["unlock"], PASSWORD);
    assert!(code == 3 && text.contains("somebody who types"), "{text}");
    assert!(!world.keys.status().is_open());
    let world = World::new(Role::Program);
    assert_eq!(world.said(&["lock"]).0, 0);
    assert!(!world.keys.status().is_open());
}

#[test]
fn a_token_moves_and_goes_back() {
    let hosts = "github.com:\n    oauth_token: gho_madeup\n    user: sam\n";
    let world = World::new(Role::Typed);
    world.write(".config/gh/hosts.yml", hosts);
    let (code, text) = world.said(&["move", "gh"]);
    assert!(code == 3 && text.contains("--replace"), "{text}");
    let (code, text) = world.said(&["move", "gh", "--replace", "--dry-run"]);
    assert!(
        code == 0 && text.starts_with("Nothing has changed yet."),
        "{text}"
    );
    assert_eq!(world.read(".config/gh/hosts.yml"), hosts);
    let (code, text) = world.said(&["move", "gh", "--replace"]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.starts_with("Doma Keys has it now, in “gh”.\n") && !text.contains("gho_"),
        "{text}"
    );
    assert_eq!(world.value("gh", "token"), "gho_madeup");
    assert!(!world.read(".config/gh/hosts.yml").contains("gho_"));
    let socket = format!("http_unix_socket: {}\n", world.at("keys/gh").display());
    assert_eq!(world.read(".config/gh/config.yml"), socket);
    std::fs::write(world.at("keys/gh"), "").unwrap();
    assert!(
        world
            .said(&["status"])
            .1
            .ends_with("gh gets its token from here.\n"),
        "its socket is there"
    );
    std::fs::remove_file(world.at("keys/gh")).unwrap();
    let (_, text) = world.said(&["status"]);
    assert!(text.contains("“doma keys move gh --back”"), "{text}");
    let (code, text) = world.said(&["move", "gh"]);
    assert!(
        code == 0 && text.starts_with("gh has no token of its own."),
        "{text}"
    );
    world.keys.will_say(Answer::No);
    assert_eq!(world.said(&["move", "gh", "--back"]).0, 3);
    let (code, text) = world.said(&["move", "gh", "--back"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(world.read(".config/gh/hosts.yml"), hosts);
    assert_eq!(world.said(&["move", "cargo"]).0, 0);
    assert_eq!(world.said(&["move", "README"]).0, 3);
}

#[test]
fn a_project_goes_on_after_its_env_file_has_moved() {
    let world = World::new(Role::Typed);
    let text = "PORT=80\nKEY=sk_madeup_1\n";
    world.write("tray/.env", text);
    let in_tray = |words: &[&str]| {
        said(
            &world
                .doma(words)
                .current_dir(world.at("tray"))
                .output()
                .unwrap(),
        )
    };
    let (code, said) = in_tray(&["move", ".env", "--all"]);
    assert!(code == 0 && said.contains("doma keys run --"), "{said}");
    assert_eq!(
        world.read("tray/.env"),
        "PORT=doma://tray/PORT\nKEY=doma://tray/KEY\n"
    );
    assert_eq!(
        in_tray(&["run", "--", "sh", "-c", "echo $PORT ${#KEY}"]),
        (0, "80 11\n".into())
    );
    assert_eq!(in_tray(&["move", ".env", "--back"]).0, 0);
    assert_eq!(world.read("tray/.env"), text);
    let row = world
        .keys
        .rows()
        .into_iter()
        .find(|row| row.title == "tray")
        .unwrap();
    assert_eq!(
        world.keys.value(&row.id, field::WAS_IN).unwrap().reveal(),
        "~/tray/.env"
    );
}

/// Somebody has deleted a file by hand after its key moved. Nobody has said when, so `doma hit` counts until now, and notes it for the next time.
#[test]
fn doma_hit_notes_what_has_left_its_file() {
    for (role, is_noted) in [(Role::Typed, true), (Role::Program, false)] {
        let world = World::new(role);
        let still = |folder: &str| {
            let rows = world.keys.rows().into_iter();
            let mut files = rows.flat_map(|row| row.was_in);
            let file = format!("~/{folder}/.env");
            files.find(|was| was.file == file).unwrap().still
        };
        for folder in ["tray", "shop-two"] {
            let value = ("KEY".to_owned(), "sk_madeup_12345".into());
            let place = format!("~/{folder}");
            let entry = NewEntry::project(folder, &place, [value]);
            world.keys.add(entry.moved_from(&format!("{place}/.env")));
        }
        world.write("shop-two/.env", "KEY=sk_madeup_12345\n");
        assert!(still("tray") && still("shop-two"));
        let mut hit = Command::new(env!("CARGO_BIN_EXE_doma"));
        hit.args(["hit", "made-up-crate@1.2.3"])
            .env("HOME", world.at(""))
            .env("DOMA_KEYS", world.at("keys"))
            // Nobody waits for a guard that isn't there.
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .stdin(Stdio::null());
        said(&hit.output().unwrap());
        assert_eq!(!still("tray"), is_noted);
        assert!(still("shop-two"), "the key is still in there");
    }
}
