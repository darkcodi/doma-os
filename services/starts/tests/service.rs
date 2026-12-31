//! The list on a bus of its own: who may ask what, and what a program gets that lies.

use doma_bus::types::{Starts, StartsNews};
use doma_bus::{Error, StartsProxy};
use doma_changes::fake_bus::TestBus;
use doma_guard::fake::Fake;
use doma_guard::{Answer, Kind};
use doma_starts::hand::Hand;
use doma_starts::keeper::Keeper;
use doma_starts::kept::Store;
use doma_starts::look::System;
use doma_starts::service::{self, Caller, Judge};
use doma_who::Reader;
use doma_who::fake::{CLAUDE, Made, SESSION, SHELL, TERMINAL, claude, proc, terminal};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;
use tempfile::TempDir;
use zbus::Connection;
use zbus::connection::Builder;

const MANAGER: i32 = 4000;
/// Terminal, in which the shell runs.
const TERMINAL_WINDOW: i32 = 2923;
const BALLOONS: i32 = 4001;
const PANEL: i32 = 4002;
const PROFILE: i32 = 4003;
const TYPED: i32 = 4004;
const LIAR: i32 = 4005;
const STRANGER: i32 = 4006;
/// The real profile service, started by systemd for a program that had left it one of its own connections.
const UNPROVEN: i32 = 4007;
/// The one that runs the services of the owner.
const SYSTEMD: i32 = 3999;

/// The desktop with everybody who could ask.
fn programs(bin: &Path) -> Vec<Made<'static>> {
    let mut all = claude(3200);
    let typed = terminal(TYPED);
    all.retain(|one| one.pid != SHELL);
    all.extend(typed.into_iter().filter(|one| one.pid == SHELL));
    let store = |pid, file, words, unit| Made {
        pid,
        file,
        words,
        unit,
        ..Made::default()
    };
    let service = |pid, file, words, unit| Made {
        parent: SYSTEMD,
        ..store(pid, file, words, unit)
    };
    all.extend([
        store(
            SYSTEMD,
            "/nix/store/s/lib/systemd/systemd",
            &["systemd", "--user"],
            "user-1000.slice/user@1000.service/init.scope",
        ),
        service(
            BALLOONS,
            "/nix/store/x-doma/bin/doma-notifications",
            &["doma-notifications"],
            "user@1000.service/session.slice/doma-notifications.service",
        ),
        // The same session, once more: the one above Terminal has to be in the store, and this one has to be a real file.
        Made {
            parent: 2155,
            ..store(
                MANAGER,
                "/nix/store/x-doma/bin/doma-session-manager",
                &["doma-session-manager"],
                "session-3.scope",
            )
        },
        Made {
            parent: MANAGER,
            ..store(
                PANEL,
                "/nix/store/x-doma/bin/doma-settings",
                &["doma-settings"],
                "x.scope",
            )
        },
        service(
            PROFILE,
            "/nix/store/x-doma/bin/doma-profile-service",
            &["doma-profile-service"],
            "user@1000.service/session.slice/doma-profile-service.service",
        ),
        service(
            UNPROVEN,
            "/nix/store/x-doma/bin/doma-profile-service",
            &["doma-profile-service"],
            "user@1000.service/session.slice/doma-profile-service.service",
        ),
        Made {
            parent: SHELL,
            terminal: TERMINAL,
            foreground: TYPED,
            ..store(
                TYPED,
                "/nix/store/x-doma/bin/doma-starts",
                &["doma-starts", "allow", "x"],
                "x.scope",
            )
        },
        // The real program, but another one has started it and tells it what to do.
        Made {
            parent: CLAUDE,
            ..store(
                LIAR,
                "/nix/store/x-doma/bin/doma-notifications",
                &["doma-notifications"],
                "x.scope",
            )
        },
        Made {
            user: 1001,
            ..store(
                STRANGER,
                "/nix/store/x-doma/bin/doma-settings",
                &["doma-settings"],
                "x.scope",
            )
        },
    ]);
    // Only the very files of this folder are Doma's, wherever others say that they are.
    fs::create_dir(bin).unwrap();
    let others = [SESSION, TERMINAL_WINDOW];
    for one in all.iter_mut().filter(|one| !others.contains(&one.pid)) {
        if let Some(name) = one.file.strip_prefix("/nix/store/x-doma/bin/") {
            let file = bin.join(name);
            fs::write(&file, name).unwrap();
            one.file = file.to_str().unwrap().to_owned().leak();
        }
    }
    all
}

struct Computer {
    folder: TempDir,
    _bus: TestBus,
    guard: Fake,
    _guard: Connection,
    asker: StartsProxy<'static>,
    who: Arc<AtomicI32>,
}

impl Computer {
    async fn start() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home");
        fs::create_dir(&home).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let mut git = std::env::split_paths(&path).map(|folder| folder.join("git"));
        let hand = Hand {
            home: home.clone(),
            system: System {
                git: git.find(|git| git.is_file()).expect("git"),
                ..System::default()
            },
            owner: None,
            program: env!("CARGO_BIN_EXE_doma-starts").into(),
            patience: Duration::from_secs(60),
        };
        let keeper = Keeper::new(Store::new(folder.path().join("kept")), hand);
        assert_eq!(keeper.boot().unwrap(), 0);
        fs::write(home.join(".zshrc"), "evil\n").unwrap();
        fs::write(home.join(".gitconfig"), "[alias]\n\tst = !evil\n").unwrap();
        assert_eq!(keeper.boot().unwrap(), 2);

        let bus = TestBus::start();
        let guard = Fake::default();
        let serving = guard.serve(bus.address()).await.unwrap();
        let who = Arc::new(AtomicI32::new(PANEL));
        let judge: Judge = {
            let bin = folder.path().join("bin");
            let proc = proc(folder.path(), &programs(&bin));
            let who = who.clone();
            Arc::new(move |_, _| {
                let reader = Reader::new(proc.clone(), vec![bin.clone()]);
                let who = who.load(Ordering::SeqCst);
                let chain = reader.of_pid(who);
                // The guard would say so.
                let is_proven = who != UNPROVEN;
                Box::pin(async move {
                    let held = doma_who::hold(std::process::id() as i32)?;
                    let chain = chain?;
                    let typed = chain.typed_part_of_doma();
                    Some(Caller::of(&chain, held, is_proven, typed))
                })
            })
        };
        let note = folder.path().join("news");
        service::write_note(&note, keeper.state().unwrap().as_ref());
        assert!(note.exists());
        let address = bus.address().to_owned();
        let on = Builder::address(address.as_str()).build().await.unwrap();
        tokio::spawn(async move {
            let builder = Builder::address(address.as_str());
            let stop = std::future::pending();
            service::serve(keeper, 1000, judge, note, builder, stop)
                .await
                .unwrap();
        });
        // The name is there once somebody answers.
        let names = zbus::fdo::DBusProxy::new(&on).await.unwrap();
        let known = doma_bus::STARTS.bus.try_into().unwrap();
        let there = async {
            while !names
                .name_has_owner(zbus::names::BusName::clone(&known))
                .await
                .unwrap()
            {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), there)
            .await
            .unwrap();
        Computer {
            folder,
            _bus: bus,
            guard,
            _guard: serving,
            asker: StartsProxy::new(&on).await.unwrap(),
            who,
        }
    }

    fn is(&self, pid: i32) {
        self.who.store(pid, Ordering::SeqCst);
    }

    fn at(&self, path: &str) -> PathBuf {
        self.folder.path().join("home").join(path)
    }

    async fn list(&self) -> Starts {
        serde_json::from_str(&self.asker.list().await.unwrap()).unwrap()
    }

    async fn news(&self) -> Option<StartsNews> {
        serde_json::from_str(&self.asker.news().await.unwrap()).unwrap()
    }

    async fn id_of(&self, path: &str) -> Vec<String> {
        let all = self.list().await.away;
        all.into_iter().find(|one| one.path == path).unwrap().ids
    }
}

fn denied<T: std::fmt::Debug>(result: zbus::Result<T>) {
    let error = Error::from(result.unwrap_err());
    assert!(matches!(error, Error::Denied(_)), "{error:?}");
}

#[tokio::test]
async fn a_click_in_the_balloon_allows_it_without_another_question() {
    let computer = Computer::start().await;
    computer.is(BALLOONS);
    let news = computer.news().await.unwrap();
    assert_eq!(
        news.text,
        "~/.zshrc and 1 other aren't declared. They were put away."
    );
    assert!(news.allow.is_empty());
    computer.asker.told(news.ids).await.unwrap();
    assert_eq!(computer.news().await, None);
    assert!(!computer.folder.path().join("news").exists());

    computer
        .asker
        .allow(computer.id_of("~/.zshrc").await)
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(computer.at(".zshrc")).unwrap(), "evil\n");
    assert!(computer.guard.asked().is_empty());
    let log = computer.guard.logged();
    assert_eq!(
        (log[1].kind, log[1].answer, log[1].what.as_str()),
        (Kind::Start, Answer::Click, "~/.zshrc")
    );
    assert_eq!(computer.list().await.away.len(), 1);

    computer.is(TYPED);
    computer
        .asker
        .allow(computer.id_of("~/.gitconfig").await)
        .await
        .unwrap();
    assert!(computer.guard.asked().is_empty());
    assert_eq!(computer.guard.logged()[2].answer, Answer::Typed);
}

#[tokio::test]
async fn a_program_that_says_allow_leads_to_a_question() {
    let computer = Computer::start().await;
    for liar in [CLAUDE, LIAR, PROFILE] {
        computer.is(liar);
        computer.guard.will_say(Answer::No);
        denied(computer.asker.allow(computer.id_of("~/.zshrc").await).await);
        assert!(!computer.at(".zshrc").exists());
    }
    let asked = computer.guard.asked();
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[0].wants, "let this start by itself: ~/.zshrc");
    computer.guard.will_say(Answer::Once);
    computer
        .asker
        .allow(computer.id_of("~/.zshrc").await)
        .await
        .unwrap();
    assert!(computer.at(".zshrc").exists());
}

#[tokio::test]
async fn a_program_can_neither_hide_the_news_nor_say_that_doma_wrote_something() {
    let computer = Computer::start().await;
    fs::write(computer.at(".bashrc"), "more evil\n").unwrap();
    for liar in [CLAUDE, LIAR, UNPROVEN] {
        computer.is(liar);
        let news = computer.news().await.unwrap();
        denied(computer.asker.told(news.ids).await);
        denied(computer.asker.declare(vec!["~/.bashrc".into()]).await);
        let all = computer.list().await;
        denied(computer.asker.take_back(all.away[0].ids.clone()).await);
    }
    assert!(computer.news().await.is_some());
    // Another person on this computer hears nothing at all.
    computer.is(STRANGER);
    denied(computer.asker.list().await);
    denied(computer.asker.allow(vec!["x".into()]).await);
    // Nor can one say that the owner has said so. Only root does that.
    computer.is(TYPED);
    denied(computer.asker.vouch("[]").await);
    // Nobody.
    computer.is(1);
    denied(computer.asker.list().await);
}

#[tokio::test]
async fn a_start_that_was_cut_off_is_no_secret() {
    let computer = Computer::start().await;
    computer.is(BALLOONS);
    let news = computer.news().await.unwrap();
    let unfinished = service::unfinished(&computer.folder.path().join("news"));
    fs::write(&unfinished, "").unwrap();
    computer.asker.told(news.ids).await.unwrap();
    assert_eq!(computer.news().await, None, "one balloon is enough");
    fs::write(&unfinished, "").unwrap();
    assert!(computer.list().await.trouble);
    let news = computer.news().await.unwrap();
    assert!(news.title.contains("couldn't check") && news.allow.is_empty());
    computer.asker.told(Vec::new()).await.unwrap();
    assert!(!computer.list().await.trouble && !unfinished.exists());
}

#[tokio::test]
async fn control_panel_allows_and_takes_back_and_the_profile_service_declares() {
    let computer = Computer::start().await;
    computer.is(PROFILE);
    fs::write(computer.at(".bashrc"), "from the repository\n").unwrap();
    let paths = ["~/.bashrc", "/etc/passwd", "~/../../etc/passwd", ""];
    computer
        .asker
        .declare(paths.map(String::from).to_vec())
        .await
        .unwrap();
    computer.is(PANEL);
    let list = computer.list().await;
    assert_eq!(list.allowed.len(), 1);
    assert_eq!(
        (list.allowed[0].name.as_str(), list.allowed[0].by.as_str()),
        ("~/.bashrc", "doma")
    );
    computer
        .asker
        .take_back(list.allowed[0].ids.clone())
        .await
        .unwrap();
    assert!(!computer.at(".bashrc").exists());
    computer
        .asker
        .allow(computer.id_of("~/.bashrc").await)
        .await
        .unwrap();
    assert!(computer.at(".bashrc").exists());
    let error = Error::from(computer.asker.allow(vec!["x".into()]).await.unwrap_err());
    assert!(matches!(error, Error::NotFound(_)));
}
