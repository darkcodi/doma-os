//! Real pushes of real repositories, with the hook in a system-wide configuration as on a computer with Doma. A script stands in for
//! SSH, so that the address is one on the internet and nothing leaves. Others stand in for the window and for Notepad.

use doma_key_finder::fake;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Desk {
    folder: tempfile::TempDir,
}

const ADDRESS: &str = "git@github.com:me/shop.git";

fn script(file: &Path, text: &str) {
    fs::write(file, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Desk {
    fn new() -> Desk {
        let desk = Desk {
            folder: tempfile::tempdir().unwrap(),
        };
        for folder in ["bin", "home", "state", "run", "shop", "server"] {
            fs::create_dir(desk.at(folder)).unwrap();
        }
        fs::copy(
            env!("CARGO_BIN_EXE_doma-push-check"),
            desk.at("bin/doma-push-check"),
        )
        .unwrap();
        // ssh [options] git@github.com "git-receive-pack 'me/shop.git'"
        script(
            &desk.at("bin/ssh"),
            &format!(
                "for last; do :; done\ncd '{}' && exec sh -c \"$last\"",
                desk.at("server").display()
            ),
        );
        desk.answers("stop");
        // Nobody listens there, so nobody knows who can read the repository.
        desk.github("http://127.0.0.1:1");
        fs::create_dir(desk.at("server/me")).unwrap();
        desk.git(&[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            "../server/me/shop.git",
        ]);
        desk.git(&["init", "--quiet", "-b", "main", "."]);
        desk.git(&["remote", "add", "origin", ADDRESS]);
        desk
    }

    fn at(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// Where the hook asks who can read a repository of GitHub.
    fn github(&self, address: &str) {
        let program = self.at("bin/doma-push-check").display().to_string();
        // As in `nix/modules/git.nix`.
        let hook = format!("test ! -x {program} || {program} --github {address}");
        fs::write(
            self.at("gitconfig"),
            format!("[hook \"doma-keys\"]\n\tevent = pre-push\n\tcommand = {hook}\n"),
        )
        .unwrap();
    }

    /// The window gets each of these clicks, one after the other.
    fn answers(&self, clicks: &str) {
        let lines: String = clicks
            .split(' ')
            .map(|click| format!("echo '{{\"answer\": \"{click}\"}}'\n"))
            .collect();
        let folder = self.folder.path().display();
        script(
            &self.at("bin/doma-question"),
            &format!("cat > '{folder}/asked'\n{lines}"),
        );
        script(
            &self.at("bin/doma-notepad"),
            &format!(
                "printf '%s\\n' \"$@\" > '{folder}/shown.new' && mv '{folder}/shown.new' '{folder}/shown'"
            ),
        );
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("git");
        command
            .args(args)
            .current_dir(self.at("shop"))
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.at("home"))
            .env("DOMA_STATE", self.at("state"))
            .env("XDG_RUNTIME_DIR", self.at("run"))
            .env("WAYLAND_DISPLAY", "none")
            .env("GIT_CONFIG_SYSTEM", self.at("gitconfig"))
            .env("GIT_SSH_COMMAND", self.at("bin/ssh"))
            .env("GIT_SSH_VARIANT", "ssh");
        for who in ["AUTHOR", "COMMITTER"] {
            command
                .env(format!("GIT_{who}_NAME"), "Me")
                .env(format!("GIT_{who}_EMAIL"), "me@shop.org");
        }
        command
    }

    #[track_caller]
    fn git(&self, args: &[&str]) -> String {
        let output = self.command(args).output().unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().into()
    }

    /// Commits this file, and returns the name of the commit.
    fn commit(&self, file: &str, text: &str) -> String {
        let path = self.at("shop").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "-m", &format!("Change {file}")]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn push(&self) -> (bool, String) {
        said(self.command(&["push", "origin", "HEAD"]).output().unwrap())
    }

    /// What the window was asked, or nothing.
    fn asked(&self) -> Option<serde_json::Value> {
        let text = fs::read_to_string(self.at("asked")).ok()?;
        fs::remove_file(self.at("asked")).unwrap();
        Some(serde_json::from_str(&text).unwrap())
    }

    fn there(&self) -> String {
        self.git(&[
            "--git-dir=../server/me/shop.git",
            "for-each-ref",
            "--format=%(objectname)",
            "refs/heads/main",
        ])
    }
}

fn said(output: Output) -> (bool, String) {
    (
        output.status.success(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

fn settings(key: &str) -> String {
    format!("// Settings\n\npub const AWS_SECRET: &str = \"{key}\";\n")
}

#[test]
fn a_push_without_a_key_goes_on_without_a_word() {
    let desk = Desk::new();
    let commit = desk.commit("src/main.rs", "fn main() {}\n");
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
    assert!(!text.contains("Doma"), "{text}");
    assert_eq!(desk.there(), commit);
    assert!(desk.asked().is_none());
}

#[test]
fn a_key_stays_here_and_the_agent_reads_why() {
    let desk = Desk::new();
    desk.commit("src/main.rs", "fn main() {}\n");
    assert!(desk.push().0);
    let before = desk.there();
    let key = fake::aws_secret(1);
    let commit = desk.commit("src/config.rs", &settings(&key));
    let (ok, text) = desk.push();
    assert!(!ok);
    assert_eq!(desk.there(), before);
    for part in [
        "Doma stopped this push, because there is a key in it.",
        "src/config.rs, line 3: AWS_SECRET = \"",
        "(AWS key)",
        &format!("in commit {} \"Change src/config.rs\"", &commit[..8]),
        "It would go to me/shop on GitHub. Doma can't tell whether it is public.",
        "was asked and said no",
        "git commit --amend",
    ] {
        assert!(text.contains(part), "{part} is missing in:\n{text}");
    }
    assert!(!text.contains(&key[4..20]), "{text}");
    assert!(
        !text.contains("--no-verify"),
        "The owner has said no: {text}"
    );
    let asked = desk.asked().unwrap();
    assert_eq!(asked["title"], "Push to GitHub");
    assert_eq!(asked["head"], "This commit has a key in it.");
    assert_eq!(asked["keys"][0]["file"], "src/config.rs");
    assert_eq!(asked["keys"][0]["line"], 3);
    assert!(!asked.to_string().contains(&key[4..20]));
    // The window reads the same one in its own tests.
    let sample = include_str!("../../../apps/question/tests/questions/push.json");
    let sample: serde_json::Value = serde_json::from_str(sample).unwrap();
    let names = |value: &serde_json::Value| -> Vec<String> {
        value.as_object().unwrap().keys().cloned().collect()
    };
    assert_eq!(names(&asked), names(&sample));
    assert_eq!(names(&asked["keys"][0]), names(&sample["keys"][0]));

    // Taking it out on top doesn't help, and the text says so.
    desk.commit("src/config.rs", "// Settings\n");
    let (ok, text) = desk.push();
    assert!(!ok);
    assert!(
        text.contains("Taking it out in a new commit isn't enough"),
        "{text}"
    );
    assert!(
        text.contains(&format!("git rebase -i {}^", &commit[..8])),
        "{text}"
    );
    // Taking it out for real does.
    desk.git(&["reset", "--quiet", "--soft", "HEAD~2"]);
    desk.git(&["commit", "--quiet", "-m", "Without"]);
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
}

#[test]
fn push_anyway_is_remembered_for_this_key_only() {
    let desk = Desk::new();
    desk.answers("push");
    let key = fake::aws_secret(1);
    desk.commit("src/config.rs", &settings(&key));
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
    assert!(!text.contains("Doma"), "{text}");
    assert!(desk.asked().is_some());
    // The same one in another file needs no answer any more.
    desk.answers("stop");
    desk.commit("src/other.rs", &settings(&key));
    assert!(desk.push().0);
    assert!(desk.asked().is_none());
    // Another one does.
    desk.commit("src/other.rs", &settings(&fake::aws_secret(2)));
    assert!(!desk.push().0);
    assert!(desk.asked().is_some());
    let kept = fs::read_to_string(desk.at("state/allowed-keys")).unwrap();
    assert!(!kept.contains(&key[..8]), "the key is in the file");
}

#[test]
fn several_keys_are_one_window() {
    let desk = Desk::new();
    desk.commit("a.toml", &format!("token = \"{}\"\n", fake::github(1)));
    desk.commit("b/.env", "SMTP_PASSWORD=Winter-is-near\n");
    desk.commit("c.pem", &fake::ssh(1, false));
    let (ok, text) = desk.push();
    assert!(!ok);
    assert!(text.contains("there are 3 keys in it"), "{text}");
    let asked = desk.asked().unwrap();
    assert_eq!(asked["head"], "These commits have 3 keys in them.");
    assert_eq!(asked["keys"].as_array().unwrap().len(), 3);
    assert_eq!(
        asked["keys"][2]["file"], "b/.env",
        "the surest come first: {asked}"
    );
}

#[test]
fn show_the_line_opens_notepad_and_asks_on() {
    let desk = Desk::new();
    let key = fake::aws_secret(1);
    desk.commit("src/config.rs", &settings(&key));
    // Somebody has changed the file since. The line is where it is now.
    fs::write(
        desk.at("shop/src/config.rs"),
        format!("\n\n{}", settings(&key)),
    )
    .unwrap();
    let shown = || {
        let start = Instant::now();
        while !desk.at("shown").exists() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "Notepad wasn't started"
            );
            std::thread::yield_now();
        }
        let shown = fs::read_to_string(desk.at("shown")).unwrap();
        fs::remove_file(desk.at("shown")).unwrap();
        shown
    };
    desk.answers("show stop");
    assert!(!desk.push().0);
    let file = desk.at("shop/src/config.rs").canonicalize().unwrap();
    assert_eq!(shown(), format!("--line=5\n{}\n", file.display()));
    // It is only in the commit any more, so that one is shown.
    fs::write(desk.at("shop/src/config.rs"), "").unwrap();
    assert!(!desk.push().0);
    let text = shown();
    let (line, copy) = text.trim_end().split_once('\n').unwrap();
    assert_eq!(line, "--line=3");
    assert!(copy.contains("/run/doma/commits/"), "{copy}");
    assert_eq!(fs::read_to_string(copy).unwrap(), settings(&key));
}

#[test]
fn without_a_desktop_it_stops_and_says_how_to_go_on() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    for (name, value) in [
        ("WAYLAND_DISPLAY", ""),
        ("SSH_CONNECTION", "192.0.2.1 5 192.0.2.2 22"),
    ] {
        let output = desk
            .command(&["push", "origin", "HEAD"])
            .env(name, value)
            .output()
            .unwrap();
        let (ok, text) = said(output);
        assert!(!ok);
        assert!(text.contains("there is no desktop here"), "{text}");
        assert!(text.contains("git push --no-verify"), "{text}");
        assert!(desk.asked().is_none());
    }
    // And that works.
    let (ok, text) = said(
        desk.command(&["push", "--no-verify", "origin", "HEAD"])
            .output()
            .unwrap(),
    );
    assert!(ok, "{text}");
}

#[test]
fn a_window_that_does_not_open_is_no_yes() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    for window in ["exit 3", "echo nonsense", "cat >/dev/null"] {
        script(&desk.at("bin/doma-question"), window);
        let (ok, text) = desk.push();
        assert!(!ok);
        assert!(text.contains("the window didn't open"), "{window}: {text}");
    }
    fs::remove_file(desk.at("bin/doma-question")).unwrap();
    assert!(!desk.push().0);
}

/// Somebody has pressed Ctrl+C, or the time of an agent's command is over.
#[test]
fn the_window_goes_with_the_push() {
    let desk = Desk::new();
    // A shell that waits is between Git and the program.
    let program = desk.at("bin/doma-push-check").display().to_string();
    script(&desk.at("bin/waits"), &format!("{program} \"$@\"\nexit $?"));
    let hook = format!(
        "[hook \"doma-keys\"]\n\tevent = pre-push\n\tcommand = {}\n",
        desk.at("bin/waits").display()
    );
    fs::write(desk.at("gitconfig"), hook).unwrap();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    let folder = desk.folder.path().display().to_string();
    let pid = desk.at("pid");
    script(
        &desk.at("bin/doma-question"),
        &format!(
            "echo $$ > '{folder}/pid.new' && mv '{folder}/pid.new' '{folder}/pid'\nexec sleep 1000"
        ),
    );
    let mut push = desk
        .command(&["push", "origin", "HEAD"])
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let soon = |what: &str, is: &dyn Fn() -> bool| {
        while !is() {
            assert!(start.elapsed() < Duration::from_secs(30), "{what}");
            std::thread::yield_now();
        }
    };
    soon("the window opens", &|| pid.exists());
    let window = fs::read_to_string(&pid).unwrap();
    push.kill().unwrap();
    push.wait().unwrap();
    let state = format!("/proc/{}/cmdline", window.trim());
    soon("the window closes", &|| {
        fs::read(&state).is_ok_and(|words| words.is_empty()) || !Path::new(&state).exists()
    });
}

#[test]
fn the_hooks_of_the_project_run_as_before() {
    let desk = Desk::new();
    let marks = desk.at("marks").display().to_string();
    script(
        &desk.at("shop/.git/hooks/pre-push"),
        &format!("cat >> '{marks}'\necho own >> '{marks}'"),
    );
    let commit = desk.commit("a.txt", "a\n");
    assert!(desk.push().0);
    let text = fs::read_to_string(&marks).unwrap();
    assert!(text.contains(&commit) && text.contains("own"), "{text}");
    // As husky and others do it.
    fs::create_dir(desk.at("shop/.husky")).unwrap();
    fs::rename(
        desk.at("shop/.git/hooks/pre-push"),
        desk.at("shop/.husky/pre-push"),
    )
    .unwrap();
    desk.git(&["config", "core.hooksPath", ".husky"]);
    fs::remove_file(&marks).unwrap();
    desk.commit("b.txt", "b\n");
    assert!(desk.push().0);
    assert!(fs::read_to_string(&marks).unwrap().contains("own"));
    // And both of them can say no.
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    assert!(!desk.push().0);
    desk.git(&["reset", "--quiet", "--hard", "HEAD~1"]);
    script(&desk.at("shop/.husky/pre-push"), "exit 1");
    desk.commit("c.txt", "c\n");
    let (ok, text) = desk.push();
    assert!(!ok && !text.contains("Doma"), "{text}");
}

#[test]
fn only_what_the_other_side_does_not_have() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    assert!(
        said(
            desk.command(&["push", "--no-verify", "origin", "HEAD"])
                .output()
                .unwrap()
        )
        .0
    );
    // It is there already, so nobody has to know again.
    desk.commit("a.txt", "a\n");
    assert!(desk.push().0);
    desk.git(&["branch", "other"]);
    assert!(said(desk.command(&["push", "origin", "other"]).output().unwrap()).0);
    // By its address instead of its name.
    desk.commit("b.txt", "b\n");
    assert!(
        said(
            desk.command(&["push", ADDRESS, "HEAD:refs/heads/third"])
                .output()
                .unwrap()
        )
        .0
    );
    // Deleting sends nothing.
    assert!(
        said(
            desk.command(&["push", "origin", ":other"])
                .output()
                .unwrap()
        )
        .0
    );
    // A tag goes along with what it points to.
    desk.git(&["checkout", "--quiet", "--orphan", "secret"]);
    desk.commit("src/config.rs", &settings(&fake::aws_secret(3)));
    desk.git(&["tag", "-a", "-m", "One", "v1"]);
    let (ok, text) = said(desk.command(&["push", "origin", "v1"]).output().unwrap());
    assert!(!ok && text.contains("src/config.rs"), "{text}");
}

#[test]
fn a_fork_needs_no_look_at_the_original() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    desk.git(&["remote", "add", "upstream", "https://github.com/them/shop"]);
    desk.git(&["update-ref", "refs/remotes/upstream/main", "HEAD"]);
    desk.commit("a.txt", "a\n");
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
}

#[test]
fn a_push_that_only_pretends_asks_nobody() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    assert!(
        said(
            desk.command(&["push", "--dry-run", "origin", "HEAD"])
                .output()
                .unwrap()
        )
        .0
    );
    assert!(desk.asked().is_none());
    assert!(!desk.push().0);
}

#[test]
fn a_folder_on_this_computer_is_not_looked_at() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    assert!(
        said(
            desk.command(&["push", "../server/me/shop.git", "HEAD"])
                .output()
                .unwrap()
        )
        .0
    );
}

#[test]
fn a_key_that_only_a_merge_has() {
    let desk = Desk::new();
    desk.commit("a.txt", "a\n");
    assert!(desk.push().0);
    desk.git(&["checkout", "--quiet", "-b", "side"]);
    desk.commit("a.txt", "side\n");
    desk.git(&["checkout", "--quiet", "main"]);
    desk.commit("a.txt", "main\n");
    let _ = desk.command(&["merge", "side"]).output().unwrap();
    desk.commit("a.txt", &format!("both\ntoken = \"{}\"\n", fake::github(5)));
    let (ok, text) = desk.push();
    assert!(!ok && text.contains("a.txt, line 2"), "{text}");
}

#[test]
fn keys_in_tests_are_no_question() {
    let desk = Desk::new();
    desk.commit("tests/data/server.pem", &fake::private_key(1));
    desk.commit(
        "src/lib.rs",
        "#[cfg(test)]\nmod tests {\n    // A key.\n}\n",
    );
    assert!(desk.push().0);
    // The line alone doesn't show that it is in a test, but the file does.
    desk.commit(
        "src/lib.rs",
        &format!(
            "#[cfg(test)]\nmod tests {{\n    // A key.\n    const PASSWORD: &str = \"{}\";\n}}\n",
            fake::aws_secret(4)
        ),
    );
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
}

#[test]
fn odd_names_do_no_harm() {
    let desk = Desk::new();
    let odd = "a \u{202e}\"b\x1b[2J ä.rs";
    desk.commit(odd, &settings(&fake::aws_secret(1)));
    let (ok, text) = desk.push();
    assert!(!ok);
    assert!(text.contains("line 3"), "{text}");
    assert!(!text.contains(['\u{1b}', '\u{202e}']), "{text:?}");
    assert!(!desk.asked().unwrap().to_string().contains('\u{202e}'));
}

#[test]
fn the_first_push_of_a_long_history_has_an_end() {
    let desk = Desk::new();
    let mut text = String::from("reset refs/heads/main\n");
    for number in 1..=1500 {
        // The first ones are older than what is looked at one by one. One key is still in its file, and the other is gone.
        let file = match number {
            1 => settings(&fake::aws_secret(1)),
            2 => settings(&fake::aws_secret(2)),
            3 => String::new(),
            _ => format!("{number}\n"),
        };
        let name = match number {
            1 => "kept.rs".into(),
            2 | 3 => "gone.rs".into(),
            _ => format!("f{number}"),
        };
        text += &format!(
            "commit refs/heads/main\ncommitter Me <me@shop.org> {number} +0000\ndata 2\nm\nM 100644 inline {name}\ndata {}\n{file}\n",
            file.len()
        );
    }
    let mut import = desk
        .command(&["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    import
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    assert!(import.wait().unwrap().success());
    desk.answers("push");
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
    let asked = desk.asked().unwrap();
    assert_eq!(asked["keys"].as_array().unwrap().len(), 1, "{asked}");
    assert_eq!(asked["keys"][0]["file"], "kept.rs");
}

/// A server that says who can read `me/shop`, as GitHub does.
fn github(is_public: bool) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut connection = connection.unwrap();
            let mut asked = Vec::new();
            let mut part = [0; 4096];
            while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                let long = connection.read(&mut part).unwrap();
                asked.extend_from_slice(&part[..long]);
            }
            let asked = String::from_utf8(asked).unwrap();
            assert!(
                !asked.contains("Authorization"),
                "a stranger doesn't sign in: {asked}"
            );
            let id = "1".repeat(40);
            let line = format!("{id} HEAD\0agent=git\n");
            let body = format!(
                "001e# service=git-upload-pack\n0000{:04x}{line}0000",
                line.len() + 4
            );
            let answer = match is_public && asked.starts_with("GET /me/shop/info/refs") {
                true => format!("200 OK\r\nContent-Type: application/x-git-upload-pack-advertisement\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
                false => "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"GitHub\"\r\nContent-Length: 0\r\n\r\n".to_string(),
            };
            let _ = connection.write_all(format!("HTTP/1.1 {answer}").as_bytes());
        }
    });
    address
}

#[test]
fn it_says_who_can_read_the_repository() {
    for (is_public, word) in [
        (true, "me/shop, which is public"),
        (false, "me/shop, which is private"),
    ] {
        let desk = Desk::new();
        desk.github(&github(is_public));
        // What signs the owner in must not be used for a look as a stranger.
        fs::write(
            desk.at("home/.gitconfig"),
            "[credential]\n\thelper = \"!f() { echo username=me; echo password=x; }; f\"\n",
        )
        .unwrap();
        desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
        assert!(!desk.push().0);
        assert_eq!(desk.asked().unwrap()["to"], word);
    }
}

#[test]
fn the_profile_turns_it_off() {
    let desk = Desk::new();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    let profile = desk.at("home/.config/doma");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("doma.toml"),
        "schema = 1\nname = \"Mine\"\n\n[security]\nkeys-in-pushes = false\n",
    )
    .unwrap();
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
    assert!(desk.asked().is_none());
}

/// As in a container that has the settings of this computer and not its programs.
#[test]
fn without_the_program_a_push_goes_on() {
    let desk = Desk::new();
    fs::remove_file(desk.at("bin/doma-push-check")).unwrap();
    desk.commit("src/config.rs", &settings(&fake::aws_secret(1)));
    let (ok, text) = desk.push();
    assert!(ok, "{text}");
}

/// If something is broken here, the owner can still push.
#[test]
fn a_repository_that_is_damaged_can_still_be_pushed_as_far_as_git_can() {
    let desk = Desk::new();
    desk.commit("a.txt", "a\n");
    // Its hook stays, but Git in there answers nothing.
    let hook = desk.at("bin/doma-push-check");
    let mut child = desk.command(&["--version"]);
    let output = Command::new(&hook)
        .args(["origin", ADDRESS])
        .current_dir(desk.at("shop"))
        .env("GIT_DIR", "/nonexistent")
        .stdin(std::process::Stdio::from({
            let file = desk.at("lines");
            fs::write(
                &file,
                format!(
                    "refs/heads/main {} refs/heads/main {}\n",
                    "a".repeat(40),
                    "0".repeat(40)
                ),
            )
            .unwrap();
            fs::File::open(file).unwrap()
        }))
        .output()
        .unwrap();
    assert!(child.output().unwrap().status.success());
    assert!(output.status.success());
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(
        text.contains("Doma couldn't look for keys in this push"),
        "{text}"
    );
}
