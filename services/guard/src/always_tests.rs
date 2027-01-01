//! Claude Code from a made-up store in a made-up `/proc`, and a script in place of the window.

use super::*;
use crate::Guard;
use crate::files::store::tests::{Computer, From, elf};
use crate::guard::Setup;
use crate::window::{Desktop, Window};
use doma_guard::{Answer, Verdict};
use doma_who::fake::{self, CLAUDE, Made, SHELL};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

/// Says what it was asked, and answers what the test has written.
const WINDOW: &str = r#"#!/bin/sh
here=${0%/*}
cat >> "$here/shown"; echo >> "$here/shown"
echo "{\"answer\":\"$(cat "$here/answer")\"}"
"#;
/// A name here, and nothing that starts.
const NODE: &str = concat!("bin/", "node");
const GH: i32 = 3200;
/// Where a library is in the memory of Claude Code that it has written to `/tmp`.
const AT: usize = 0x36000;

fn library() -> Vec<u8> {
    (0..10_000_u32)
        .map(|at| (at.wrapping_mul(2_654_435_761) >> 13) as u8 | 1)
        .collect()
}

struct World {
    computer: Computer,
    all: Vec<Made<'static>>,
    maps: String,
    memory: Vec<u8>,
    user: &'static str,
    question: Question,
}

fn leaked(text: String) -> &'static str {
    text.leak()
}

impl World {
    fn new() -> World {
        let computer = Computer::new();
        computer.has("glibc-2.44", From::Cache, &["lib/libc.so.6"], &[]);
        computer.has("alsa-lib-1.2", From::Cache, &["lib/libasound.so.2"], &[]);
        let at = |name: &str| computer.folder.path().join(name);
        fs::write(at("question"), WINDOW).unwrap();
        fs::set_permissions(at("question"), fs::Permissions::from_mode(0o755)).unwrap();
        let mut world = World {
            computer,
            all: fake::claude(GH),
            maps: String::new(),
            memory: library(),
            user: "user:[1]",
            question: Question {
                kind: Kind::Key,
                item: "0123@git@SHA256:github".into(),
                wants: "push to GitHub".into(),
                covers: "fetch, push and sign commits at GitHub".into(),
                may: "fetch, push and sign at GitHub".into(),
                at: "GitHub".into(),
                minutes: 240,
                always: true,
                ..Question::default()
            },
        };
        world.installs("claude-code-2.1.331");
        let libc = world.place("glibc-2.44", "lib/libc.so.6");
        world.loads(&format!("{libc}\n7f20-7f21 r-xp 0 00:00 0 [vdso]"));
        world.loads("/tmp/#2209 (deleted)");
        world
    }

    fn place(&self, package: &str, file: &str) -> String {
        let store = self.computer.folder.path().join("store");
        let file = store.join(Computer::name(package)).join(file);
        file.to_str().unwrap().to_owned()
    }

    /// Built here, as it isn't free, and the system works out where it has to be.
    fn installs(&mut self, version: &str) {
        let needs = ["glibc-2.44", "alsa-lib-1.2"];
        let files = ["bin/.claude-wrapped"];
        let name = self.computer.has(version, From::Built, &files, &needs);
        let file = self.place(version, files[0]);
        let text = [elf(true), vec![7; 5 << 20], library(), vec![9; 9000]].concat();
        fs::remove_file(&file).unwrap();
        fs::write(&file, text).unwrap();
        {
            let mut nix = self.computer.nix.0.lock().unwrap();
            nix.apps = vec![("claude-code".into(), vec![name.clone()])];
            nix.works_out = BTreeMap::from([("claude-code".into(), BTreeSet::from([name]))]);
            // Another system, so what wasn't real before can be now.
            nix.systems.insert(version.into(), BTreeSet::new());
        }
        self.claude().file = leaked(file);
    }

    fn loads(&mut self, file: &str) {
        let end = AT + self.memory.len().next_multiple_of(4096);
        self.maps += &format!("{AT:x}-{end:x} r-xp 00036000 00:21 2209     {file}\n");
    }

    fn at(&mut self, pid: i32) -> &mut Made<'static> {
        self.all.iter_mut().find(|made| made.pid == pid).unwrap()
    }

    fn claude(&mut self) -> &mut Made<'static> {
        self.at(CLAUDE)
    }

    /// This program between two others.
    fn between(
        &mut self,
        above: i32,
        below: i32,
        file: &'static str,
        words: &'static [&'static str],
    ) {
        self.at(below).parent = 3150;
        self.all.push(Made {
            pid: 3150,
            parent: above,
            file,
            words,
            ..Made::default()
        });
    }

    fn file(&self) -> PathBuf {
        self.computer.folder.path().join("always.json")
    }

    /// Asks a guard that has just started. Returns what it says, and what the window got if there was one.
    async fn asks(&self, answer: &str) -> (Verdict, Option<serde_json::Value>) {
        let folder = self.computer.folder.path();
        let _ = fs::remove_dir_all(folder.join("proc"));
        let _ = fs::remove_file(folder.join("shown"));
        fs::write(folder.join("answer"), answer).unwrap();
        let proc = fake::proc(folder, &self.all);
        fake::namespace(&proc, "self", "user:[1]");
        fake::namespace(&proc, &CLAUDE.to_string(), self.user);
        let claude = proc.join(CLAUDE.to_string());
        fs::write(claude.join("maps"), &self.maps).unwrap();
        fs::write(
            claude.join("mem"),
            [vec![0; AT], self.memory.clone(), vec![0; 4096]].concat(),
        )
        .unwrap();
        let guard = Guard::new(Setup {
            reader: Reader::new(proc, Vec::new()),
            folder: folder.into(),
            home: "/home/sam".into(),
            window: Window {
                program: folder.join("question"),
                desktop: Desktop::Own,
            },
            patience: Duration::from_secs(60),
            shells: None,
        });
        guard.can_prove(Arc::new(self.computer.store()));
        let chain = guard.reader.of_pid(GH).unwrap();
        let me = doma_who::hold(std::process::id() as i32).unwrap();
        let verdict = guard.ask(&self.question, &chain, me).await;
        let line = guard.log.read(None).unwrap().remove(0);
        assert_eq!(line.answer, verdict.answer, "each use is in the log");
        let shown = fs::read_to_string(folder.join("shown")).ok();
        (
            verdict,
            shown.map(|text| serde_json::from_str(&text).unwrap()),
        )
    }

    async fn allows(&self) {
        let (verdict, shown) = self.asks("always").await;
        assert_eq!((verdict.answer, verdict.until), (Answer::Always, None));
        assert_eq!(shown.unwrap()["always"], true);
    }

    async fn is_quiet(&self) {
        let (verdict, shown) = self.asks("no").await;
        assert_eq!((verdict.answer, shown), (Answer::Always, None));
    }

    /// Somebody is asked, and **Always** is there or not. If it isn't, such an answer counts for nothing.
    async fn is_asked(&self, offers: bool, why: &str) {
        let before = fs::read(self.file()).ok();
        let (verdict, shown) = self.asks("always").await;
        let shown = shown.unwrap_or_else(|| panic!("{why}: nobody was asked"));
        assert_eq!(shown["always"], offers, "{why}");
        let expected = if offers {
            Answer::Always
        } else {
            Answer::Nobody
        };
        assert_eq!(verdict.answer, expected, "{why}");
        if !offers {
            assert_eq!(fs::read(self.file()).ok(), before, "{why}");
        }
    }
}

#[tokio::test]
async fn it_holds_for_each_session_after_a_restart_and_after_an_update() {
    let mut world = World::new();
    world.allows().await;
    world.is_quiet().await;
    // Another process in another folder.
    world.claude().start = 3000;
    world.claude().folder = "/home/sam/Projects/shop";
    world.is_quiet().await;
    world.installs("claude-code-2.2.0");
    world.is_quiet().await;
    // Its starter names a library of its own.
    let alsa = format!("LD_LIBRARY_PATH={}", world.place("alsa-lib-1.2", "lib"));
    let environment = vec![leaked(alsa), "NODE_ENV=test", "HOME=/home/sam"];
    world.claude().environment = environment.leak();
    world.is_quiet().await;
    // What systemd has started, and what somebody has typed into tmux.
    world.claude().unit = "night.service";
    world.claude().parent = 1;
    world.is_quiet().await;
}

#[tokio::test]
async fn it_is_for_one_item() {
    for item in [
        "0123@git@SHA256:another",
        "4567@git@SHA256:github",
        "0123@root@SHA256:github",
        "0123#gh",
    ] {
        let mut world = World::new();
        world.allows().await;
        world.question.item = item.into();
        world.is_asked(true, item).await;
    }
}

#[tokio::test]
async fn what_is_never_offered() {
    type Change = fn(&mut Question);
    let changes: [(&str, Change); 5] = [
        ("Ask every time", |question| question.minutes = 0),
        ("a use without it", |question| question.always = false),
        ("the program sees the value", |question| {
            question.seen = true
        }),
        ("root", |question| question.kind = Kind::Root),
        ("no words", |question| question.covers.clear()),
    ];
    for (why, change) in changes {
        let mut world = World::new();
        world.allows().await;
        change(&mut world.question);
        world.is_asked(false, why).await;
    }
}

#[tokio::test]
async fn whoever_isnt_surely_claude_code_has_to_ask() {
    type Change = fn(&mut World);
    let changes: [(&str, Change); 21] = [
        ("a copy in the home folder", |world| {
            let copy = world.computer.folder.path().join("home/.local/bin/claude");
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::copy(world.claude().file, &copy).unwrap();
            world.claude().file = leaked(copy.to_str().unwrap().into());
        }),
        ("somebody has put it into the store", |world| {
            let files = ["bin/.claude-wrapped"];
            world
                .computer
                .has("claude-code-9.9", From::Added, &files, &[]);
            world.claude().file = leaked(world.place("claude-code-9.9", files[0]));
        }),
        ("somebody has built it", |world| {
            let files = ["bin/.claude-wrapped"];
            world
                .computer
                .has("claude-code-9.8", From::Built, &files, &[]);
            world.claude().file = leaked(world.place("claude-code-9.8", files[0]));
        }),
        ("another package has such a file", |world| {
            let files = ["bin/claude"];
            world.computer.has("fun-1.0", From::Cache, &files, &[]);
            world.claude().file = leaked(world.place("fun-1.0", files[0]));
        }),
        ("a language", |world| {
            world.computer.has("nodejs-24.1", From::Cache, &[NODE], &[]);
            world.claude().file = leaked(world.place("nodejs-24.1", NODE));
            world.claude().words = &["", "/x/node_modules/@anthropic-ai/claude-code/cli.js"];
        }),
        ("LD_PRELOAD", |world| {
            world.claude().environment = &["LD_PRELOAD=/tmp/x.so"]
        }),
        ("LD_AUDIT", |world| {
            world.claude().environment = &["A=b", "LD_AUDIT=/tmp/x.so"]
        }),
        ("NODE_OPTIONS", |world| {
            world.claude().environment = &["NODE_OPTIONS=--require /tmp/x.js"];
        }),
        ("BUN_OPTIONS", |world| {
            world.claude().environment = &["BUN_OPTIONS=--preload /tmp/x.js"]
        }),
        ("BUN_BE_BUN", |world| {
            world.claude().environment = &["BUN_BE_BUN=1"]
        }),
        ("LD_LIBRARY_PATH", |world| {
            world.claude().environment = &["LD_LIBRARY_PATH=/tmp"]
        }),
        ("a library from elsewhere", |world| {
            world.maps += "1000-9000 r-xp 0 00:21 7 /home/sam/x.so\n";
        }),
        ("a library that somebody has built", |world| {
            world
                .computer
                .has("evil-1.0", From::Built, &["lib/x.so"], &[]);
            let library = world.place("evil-1.0", "lib/x.so");
            world.loads(&library);
        }),
        ("another library in /tmp", |world| world.memory[9000] ^= 2),
        ("a container", |world| world.user = "user:[2]"),
        ("npm above it", |world| {
            world.between(
                SHELL,
                CLAUDE,
                concat!("/nix/store/n-npm/bin/", "npm"),
                &["npm", "run", "x"],
            );
        }),
        ("npm in node above it", |world| {
            let words = &["", "/nix/store/n-npm/lib/npm-cli.js", "install"];
            world.between(
                SHELL,
                CLAUDE,
                concat!("/nix/store/n-nodejs/bin/", "node"),
                words,
            );
        }),
        ("a build script above it", |world| {
            let script =
                "/home/sam/shop/target/debug/build/ring-0123456789abcdef/build-script-build";
            world.between(SHELL, CLAUDE, script, &["build-script-build"]);
        }),
        ("make below it", |world| {
            world.between(
                CLAUDE,
                CLAUDE + 1,
                "/nix/store/m-gnumake/bin/make",
                &["make"],
            );
        }),
        ("just below it", |world| {
            world.between(
                CLAUDE,
                CLAUDE + 1,
                "/nix/store/j-just/bin/just",
                &["just", "push"],
            );
        }),
        ("whatever has started it has ended", |world| {
            world.claude().parent = 1;
            world.claude().unit = "doma-tab-97002.scope";
        }),
    ];
    for (why, change) in changes {
        let mut world = World::new();
        world.allows().await;
        change(&mut world);
        world.is_asked(false, why).await;
    }
}

#[tokio::test]
async fn what_is_taken_back_or_damaged_asks_again() {
    let world = World::new();
    world.allows().await;
    let always = || Always::open(world.file(), Changed::default());
    let list = always().list();
    assert_eq!(list.len(), 1);
    let (grant, by) = (&list[0], &list[0].by);
    assert!(grant.always && grant.until == Timestamp::MAX && grant.at == "GitHub");
    assert_eq!(grant.wants, "fetch, push and sign at GitHub");
    assert_eq!(by.words(), "Claude Code");
    assert_eq!(by.line, "claude-code from nixpkgs, in every version");

    // The number of something else takes nothing back.
    always().take_back(1).unwrap();
    world.is_quiet().await;
    always().take_back(grant.id).unwrap();
    world.is_asked(true, "taken back").await;
    assert!(
        always().list()[0].id > grant.id,
        "a late click is for the one before"
    );

    let good = fs::read_to_string(world.file()).unwrap();
    let odd = [
        good[..good.len() / 2].to_owned(),
        String::new(),
        "[]".into(),
        "{}".into(),
        good.replace("claude-code:bin/claude", "*:bin/claude"),
        good.replace("claude-code:bin/claude", "bash:bin/bash"),
        good.replace("0123@git@SHA256:github", ""),
    ];
    for text in odd {
        fs::write(world.file(), &text).unwrap();
        world.is_asked(true, &text).await;
    }
}

/// It can't be written down, so it was a yes for this once.
#[tokio::test]
async fn what_isnt_on_the_disk_doesnt_count() {
    let world = World::new();
    fs::create_dir(world.file().with_extension("new")).unwrap();
    let (verdict, _) = world.asks("always").await;
    assert_eq!(verdict.answer, Answer::Once);
    assert!(!world.file().exists());
    world.is_asked_once_more().await;
}

impl World {
    async fn is_asked_once_more(&self) {
        let (_, shown) = self.asks("no").await;
        assert!(shown.is_some());
    }
}

/// Without an answer of Nix, nobody knows, and nothing is offered. The next time can be another one.
#[tokio::test]
async fn while_nix_says_nothing_nothing_is_certain() {
    let world = World::new();
    world.computer.nix.0.lock().unwrap().is_silent = true;
    world.is_asked(false, "silent").await;
    world.computer.nix.0.lock().unwrap().is_silent = false;
    world.allows().await;
    world.computer.nix.0.lock().unwrap().is_silent = true;
    world.is_quiet().await;
}
