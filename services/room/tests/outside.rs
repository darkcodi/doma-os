//! Programs, links and files from outside of a room, with the real `doma-outside` in a real bubblewrap.

mod bubble;

use bubble::{Bubble, LONG, Questions, TestGate, gate, program, text};
use doma_permissions::{From, Gate, Request, Verdict};
use doma_room::outside::kinds::{About, Apps};
use doma_room::outside::links::Links;
use doma_room::outside::{Desk, folder, words};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::net::UnixListener;

type Opened = Arc<Mutex<Vec<(String, Vec<String>, String)>>>;

struct TestApps;

impl Apps for TestApps {
    fn find(&self, kind: &str) -> Option<String> {
        let app = match kind {
            "x-scheme-handler/https" => "firefox",
            "x-scheme-handler/claude" => "download.claude",
            "x-scheme-handler/self" => "film",
            "x-scheme-handler/ssh" => "terminal",
            "image/png" => "viewer",
            "text/plain" => "notepad",
            _ => return None,
        };
        Some(app.into())
    }

    fn about(&self, id: &str) -> Option<About> {
        let name = match id {
            "firefox" => "Firefox",
            "download.claude" => "Claude Desktop",
            "film" => "Film",
            "terminal" => "Terminal",
            "viewer" => "Picture Viewer",
            "notepad" => "Notepad",
            _ => return None,
        };
        Some(About {
            name: name.into(),
            is_terminal: id == "terminal",
        })
    }

    fn kind(&self, name: &str) -> Option<String> {
        name.ends_with(".png").then(|| "image/png".into())
    }
}

/// A room with `bash` and `coreutils`, and the stubs for everything in the `PATH` of whoever runs this.
fn app(gate: &Arc<TestGate>) -> (Bubble, Opened) {
    let mut app = Bubble::new(gate, &["bash", "true"]);
    let at = |name: &str| app.folder.path().join(name);
    for folder in ["own", "home/Pictures", "home/Secret"] {
        std::fs::create_dir_all(at(folder)).unwrap();
    }
    let opened = Opened::default();
    let links = Links {
        app: "film".into(),
        name: "Film".into(),
        gate: gate.clone() as Arc<dyn Gate>,
        apps: Arc::new(TestApps),
        open: Arc::new({
            let opened = opened.clone();
            move |app, files, token| {
                opened.lock().unwrap().push((app, files, token));
                Box::pin(std::future::ready(Ok(())))
            }
        }),
        places: Vec::new(),
        home: at("home"),
        own_home: at("own"),
        copies: at("copies"),
        copied: Default::default(),
        everything: false,
    };
    let desk = Desk {
        state: Arc::downgrade(&app.outside),
        gate: gate.clone(),
        name: "Film".into(),
        path: bubble::path(),
        bring: env!("CARGO_BIN_EXE_doma-room-bring").into(),
        known: app.own.iter().cloned().collect(),
        links: Arc::new(links),
    };
    let listener = UnixListener::bind(at("open.sock")).unwrap();
    app.outside.serve(listener, desk);
    let stub = Path::new("/run/doma-room/programs/doma-outside");
    let stubs = folder::links(&bubble::path(), &[], &at("cache"), stub).unwrap();
    let pictures = at("home/Pictures");
    let binds = [
        (env!("CARGO_BIN_EXE_doma-outside").into(), stub.into()),
        (stubs, "/run/doma-room/outside".into()),
        (at("open.sock"), words::SOCKET.into()),
        (pictures.clone(), pictures),
    ];
    let bin = bubble::package("true").join("bin");
    let first = "/run/doma-room/outside/first";
    let path = format!("{first}:{}:/run/doma-room/outside/last", bin.display());
    app.binds.extend(binds);
    app.set.push(("PATH".into(), path.into()));
    (app, opened)
}

async fn yes(questions: &mut Questions, name: &str) -> String {
    let question = questions.next().await;
    let (program, from, command) = question.program();
    assert_eq!((program, from), (name, From::YourApps));
    let command = command.to_owned();
    question.answer(Verdict::Yes);
    command
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_from_outside_behaves_as_if_it_were_there() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("jq", Verdict::Ask)]);
    let (mut app, _) = app(&gate);
    app.set
        .push(("LD_LIBRARY_PATH".into(), "/run/of-the-app".into()));
    app.set.push(("KEPT".into(), "it".into()));
    // Pipes on both sides, a folder of the room, what comes from the app and what doesn't, the exit status, and a pipe that ends early.
    let script = r#"
        mkdir sub; cd sub; echo '{"a": 1}' > file
        cat file | jq -c '[.a, env.KEPT, env.LD_LIBRARY_PATH]' | tr 1 2
        jq -e .none file; echo $?
        jq -n 'range(1000000)' | head -1; echo ${PIPESTATUS[0]}
        jq . missing 2>/dev/null; echo $?
        "#;
    let ask = async {
        assert_eq!(
            yes(&mut questions, "jq").await,
            "jq -c '[.a, env.KEPT, env.LD_LIBRARY_PATH]'"
        );
        gate.answers
            .lock()
            .unwrap()
            .insert("jq".into(), Verdict::Yes);
    };
    let (output, ()) = tokio::join!(app.sh(script), ask);
    assert_eq!(
        text(&output.stdout),
        "[2,\"it\",null]\nnull\n1\n0\n141\n2",
        "{output:?}"
    );
    questions.none();
    let jq = program("jq");
    assert!(
        !app.own.contains(&bubble::package("jq")),
        "{}",
        jq.display()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_is_one_line_and_126() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("jq", Verdict::Ask), ("git", Verdict::No)]);
    let (app, _) = app(&gate);
    let script = "jq --version; echo $?; git --version; echo $?; ls /nix/store | grep -c -e -jq-";
    let ask = async { questions.next().await.answer(Verdict::No) };
    let (output, ()) = tokio::join!(app.sh(script), ask);
    assert_eq!(text(&output.stdout), "126\n126\n0", "{output:?}");
    let errors = text(&output.stderr);
    assert_eq!(
        errors,
        "jq: Film may not start it.\ngit: Film may not start it."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_program_of_the_app_is_not_offered_from_outside() {
    let (gate, mut questions) = gate(Verdict::Ask, &[("jq", Verdict::No)]);
    let mut app = app(&gate).0;
    app.rules.own.push(bubble::package("jq"));
    app.binds
        .push((bubble::package("jq"), bubble::package("jq")));
    let script = format!(
        "{} --version; jq --version; echo $?",
        program("jq").display()
    );
    assert_eq!(text(&app.sh(&script).await.stdout), "126");
    questions.none();
}

#[tokio::test(flavor = "multi_thread")]
async fn signals_and_the_question_end_with_whoever_waits() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("jq", Verdict::Ask)]);
    let (mut app, _) = app(&gate);
    let input = app.folder.path().join("input");
    let (fifo, mode) = (
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    );
    rustix::fs::mknodat(rustix::fs::CWD, &input, fifo, mode, 0).unwrap();
    app.binds.push((input.clone(), "/run/input".into()));
    // `jq` waits for something to read. The first one ends before anybody has answered, the second one while it runs.
    let script = "exec 5<>/run/input; mkfifo pipe; exec 6<>pipe; \
        jq . <&6 & read -u 5; kill -KILL $!; \
        jq . <&6 & read -u 5; kill -TERM $!; wait $!; echo $?";
    let room = app.start(&program("bash"), &["-c", script]).await;
    let next = || std::fs::write(&input, "\n").unwrap();
    let first = questions.next().await;
    next();
    first.dropped().await;
    questions.next().await.answer(Verdict::Yes);
    let real = program("jq");
    let brought = async {
        while app.outside.brought(&real, &real).is_none() {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(LONG, brought).await.unwrap();
    next();
    let output = tokio::task::spawn_blocking(move || room.output());
    let output = tokio::time::timeout(LONG, output).await.unwrap();
    let output = output.unwrap().unwrap();
    assert_eq!(text(&output.stdout), "143", "{output:?}");
}

/// Many packages of nixpkgs put their own tools behind everything else in `PATH`.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_app_brought_goes_before_what_is_outside() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("jq", Verdict::Ask)]);
    let (app, _) = app(&gate);
    let script = r#"
        mkdir own; printf '#!%s\necho mine $1 $KEPT\n' "$BASH" > own/jq; chmod +x own/jq
        export PATH=$PATH:$PWD/own KEPT=it; command -v jq; jq -n
        "#;
    let output = app.sh(script).await;
    let said = text(&output.stdout);
    assert_eq!(
        said, "/run/doma-room/outside/last/jq\nmine -n it",
        "{output:?}"
    );
    questions.none();
}

#[tokio::test(flavor = "multi_thread")]
async fn what_can_make_somebody_else_of_the_app_is_missing() {
    let (gate, mut questions) = gate(Verdict::Yes, &[]);
    let (mut app, _) = app(&gate);
    // Somebody who makes the link himself gets it neither.
    let script = "sudo true; echo $?; for n in sudo doma-room no-such; do ln -s /run/doma-room/programs/doma-outside $n; ./$n; echo $?; done; \
        /run/doma-room/programs/doma-outside; echo $?";
    let output = app.sh(script).await;
    assert_eq!(
        text(&output.stdout),
        "127\n127\n127\n127\n126",
        "{output:?}"
    );
    // The descriptors of a stub can be closed. The program then has empty ones.
    let output = app.sh("jq -n 1 <&- >&- 2>&-; echo $?").await;
    assert_eq!(text(&output.stdout), "0", "{output:?}");
    // Without the socket, nothing hangs.
    app.binds.retain(|(_, to)| to != Path::new(words::SOCKET));
    let output = app.sh("jq -n 1; echo $?").await;
    assert_eq!(text(&output.stdout), "126", "{output:?}");
    questions.none();
}

#[tokio::test(flavor = "multi_thread")]
async fn many_at_once_are_brought_once() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let (app, _) = app(&gate);
    let script =
        "for i in {1..100}; do jq -n 1 & done | sort | uniq -c; git --version | cut -c 1-3";
    let output = app.sh(script).await;
    assert_eq!(
        text(&output.stdout).trim_start(),
        "100 1\ngit",
        "{output:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nonsense_at_the_socket_ends_only_its_line() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let (app, _) = app(&gate);
    let socket = app.folder.path().join("open.sock");
    let long = u32::MAX.to_le_bytes();
    for nonsense in [&long[..], b"\x03\0\0\0xyz", b"\x05\0\0\0start", b"\x01\0\0"] {
        let mut line = tokio::net::UnixStream::connect(&socket).await.unwrap();
        line.write_all(nonsense).await.unwrap();
        line.shutdown().await.unwrap();
        let mut answer = Vec::new();
        // It may be closed before everything was read.
        let _ = line.read_to_end(&mut answer).await;
        assert_eq!(answer, b"");
    }
    assert_eq!(text(&app.sh("jq -n 1").await.stdout), "1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_opens_outside_after_a_yes() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("firefox", Verdict::Ask)]);
    let (mut app, opened) = app(&gate);
    app.set
        .push(("XDG_ACTIVATION_TOKEN".into(), "token".into()));
    let ask = async {
        let question = questions.next().await;
        let wanted = Request::Open {
            with: "firefox".into(),
            name: "Firefox".into(),
            target: "https://a.example/?q=1".into(),
        };
        assert_eq!(question.request, wanted);
        question.answer(Verdict::Yes);
        questions.next().await.answer(Verdict::No);
    };
    let script = "xdg-open 'https://a.example/?q=1'; echo $?; gio open https://b.example; echo $?; \
        xdg-open self:x; echo $?; gtk-launch notepad.desktop; echo $?";
    let (output, ()) = tokio::join!(app.sh(script), ask);
    assert_eq!(text(&output.stdout), "0\n4\n0\n0", "{output:?}");
    assert_eq!(text(&output.stderr), "gio: Film may not open Firefox.");
    let token = || "token".to_owned();
    let wanted = [
        (
            "firefox".into(),
            vec!["https://a.example/?q=1".into()],
            token(),
        ),
        // The app itself is no question.
        ("film".into(), vec!["self:x".into()], token()),
        ("notepad".into(), vec![], token()),
    ];
    assert_eq!(*opened.lock().unwrap(), wanted);
}

#[tokio::test(flavor = "multi_thread")]
async fn strange_links_are_refused_and_terminal_is_always_named() {
    let (gate, mut questions) = gate(Verdict::Ask, &[("terminal", Verdict::Yes)]);
    let (app, opened) = app(&gate);
    let script = "for x in -x --help javascript:1 data:x file://b.example/x other:x ''; do xdg-open \"$x\"; echo -n $?; done; \
        gtk-launch ../x; echo -n $?; gtk-launch none; echo -n $?";
    let output = app.sh(script).await;
    assert_eq!(text(&output.stdout), "444444444", "{output:?}");
    questions.none();
    assert!(opened.lock().unwrap().is_empty());
    // A yes for Terminal some other time doesn't count.
    let ask = async {
        let question = questions.next().await;
        let Request::Open { with, name, target } = &question.request else {
            panic!("{:?}", question.request)
        };
        assert_eq!(
            [with.as_str(), name, target],
            ["terminal:ssh://a.example", "Terminal", "ssh://a.example"]
        );
        question.answer(Verdict::No);
    };
    tokio::join!(app.sh("xdg-open ssh://a.example"), ask);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_opens_only_if_the_app_may_read_it() {
    let (gate, mut questions) = gate(Verdict::Yes, &[]);
    let (app, opened) = app(&gate);
    let at = |name: &str| app.folder.path().join(name);
    std::fs::write(at("home/Pictures/sea.png"), "x").unwrap();
    std::fs::write(at("home/Secret/key"), "secret").unwrap();
    std::fs::write(at("own/.key"), "secret").unwrap();
    std::fs::set_permissions(
        at("home/Pictures/sea.png"),
        PermissionsExt::from_mode(0o644),
    )
    .unwrap();
    std::os::unix::fs::symlink(at("home/Secret/key"), at("home/Pictures/link.png")).unwrap();
    let home = at("home");
    let script = format!(
        "cd {0}/Pictures; xdg-open sea.png; echo $?; xdg-open file://$PWD/sea.png; echo $?; \
         xdg-open link.png; echo $?; xdg-open {0}/Secret/key; echo $?; \
         echo hello > /tmp/a.txt; xdg-open /tmp/a.txt; echo $?; xdg-open /dev/zero; echo $?; mkfifo /tmp/f; xdg-open /tmp/f; echo $?",
        home.display()
    );
    let output = app.sh(&script).await;
    assert_eq!(text(&output.stdout), "0\n0\n4\n4\n0\n4\n4", "{output:?}");
    let opened = opened.lock().unwrap();
    let sea = at("home/Pictures/sea.png").display().to_string();
    let viewer = || ("viewer".to_owned(), vec![sea.clone()], String::new());
    assert_eq!(opened[..2], [viewer(), viewer()]);
    // What only the room has is copied.
    let (app_id, files, _) = &opened[2];
    assert_eq!(
        (app_id.as_str(), files.len(), opened.len()),
        ("notepad", 1, 3)
    );
    let copy = PathBuf::from(&files[0]);
    assert!(copy.starts_with(at("copies")) && copy.ends_with("a.txt"));
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "hello\n");
    questions.none();
}

/// In a view of its own, an app can put its own file where the owner has one. The other app would get the owner's.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_shows_nobody_a_file_that_it_may_not_read() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("~/Secret/key.png", Verdict::Ask)]);
    let (mut app, opened) = app(&gate);
    let at = |name: &str| app.folder.path().join(name);
    std::fs::write(at("home/Secret/key.png"), "the owner's").unwrap();
    std::fs::write(at("own/fake"), "its own").unwrap();
    let (fake, key) = (at("own/fake"), at("home/Secret/key.png"));
    app.binds.push((fake, key.clone()));
    let script = format!("xdg-open {}; echo $?", key.display());
    let ask = async { questions.next().await.answer(Verdict::No) };
    let (output, ()) = tokio::join!(app.sh(&script), ask);
    assert_eq!(text(&output.stdout), "4", "{output:?}");
    assert!(opened.lock().unwrap().is_empty());
}

/// Whoever opens a file with an app gives it the right to change it, and for good. An app that does that itself gets nothing: not for
/// what it may only read, not for a folder, and not for the owner's file with the name of one of its own.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_that_opens_files_with_itself_gets_no_right() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("~/Pictures", Verdict::Ask)]);
    let (mut app, opened) = app(&gate);
    let at = |name: &str| app.folder.path().join(name);
    std::fs::write(at("home/Pictures/a b.png"), "x").unwrap();
    std::fs::write(at("own/.bashrc"), "its own").unwrap();
    std::fs::write(at("home/.bashrc"), "the owner's").unwrap();
    let (own, home) = (at("own/.bashrc"), at("home"));
    app.binds.push((own, home.join(".bashrc")));
    let script = format!(
        "cd {0}; for x in 'Pictures/a b.png' .bashrc Pictures; do gtk-launch film.desktop $PWD/\"$x\"; echo $?; done; \
         gtk-launch notepad.desktop $PWD/Pictures; echo $?",
        home.display()
    );
    let ask = async {
        for _ in 0..2 {
            let question = questions.next().await;
            let wanted = Request::File {
                path: "~/Pictures".into(),
                is_folder: true,
                change: false,
            };
            assert_eq!(question.request, wanted);
            question.answer(Verdict::No);
        }
    };
    let (output, ()) = tokio::join!(app.sh(&script), ask);
    assert_eq!(text(&output.stdout), "0\n0\n4\n4", "{output:?}");
    let address = |name: &str| format!("file://{}/{name}", home.display());
    let own = |name: &str| ("film".to_owned(), vec![address(name)], String::new());
    assert_eq!(
        *opened.lock().unwrap(),
        [own("Pictures/a%20b.png"), own(".bashrc")]
    );
}

/// `cargo test --release -p doma-room --test outside -- --ignored --nocapture measure`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "prints numbers"]
async fn measure() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let (app, _) = app(&gate);
    let script = "t() { s=$EPOCHREALTIME; \"$@\" > /dev/null; e=$EPOCHREALTIME; echo \"$((${e/./} - ${s/./})) us: $*\"; }; \
        t git --version; t git --version; t jq --version; t jq --version";
    println!("{}", text(&app.sh(script).await.stdout));
}

/// The answers of the owner, as the service keeps them.
struct Answers(doma_permissions::App);

impl Gate for Answers {
    fn look(&self, request: &Request) -> Verdict {
        self.0.verdict(&Default::default(), request)
    }
    fn ask(&self, request: Request) -> doma_permissions::Asking {
        panic!("nobody has to be asked: {request:?}")
    }
}

/// A file that is opened with an app is one that it may change from then on. So an app that opens one with itself would turn **Read** into
/// **Read and change**, and undo a no.
#[tokio::test]
async fn an_app_cant_allow_itself_more_by_opening_a_file_with_itself() {
    use doma_permissions::{App, FileRule, May};
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().canonicalize().unwrap().join("home");
    std::fs::create_dir_all(home.join("Pictures/2026")).unwrap();
    for file in ["Pictures/sea.png", "Pictures/2026/own.png"] {
        std::fs::write(home.join(file), "x").unwrap();
    }
    let line = |path: &str, may| FileRule {
        path: path.into(),
        may,
        is_folder: true,
        last_used: None,
        until_closed: false,
    };
    let answers = App {
        files: vec![
            line("~/Pictures", May::Read),
            line("~/Pictures/2026", May::ReadAndChange),
        ],
        ..App::default()
    };
    let opened = Opened::default();
    let links = Arc::new(Links {
        app: "film".into(),
        name: "Film".into(),
        gate: Arc::new(Answers(answers)),
        apps: Arc::new(TestApps),
        open: Arc::new({
            let opened = opened.clone();
            move |app, files, token| {
                opened.lock().unwrap().push((app, files, token));
                Box::pin(std::future::ready(Ok(())))
            }
        }),
        places: Vec::new(),
        home: home.clone(),
        own_home: folder.path().join("own"),
        copies: folder.path().join("copies"),
        copied: Default::default(),
        everything: false,
    });
    let open = |target: String| {
        let flags = rustix::fs::OFlags::PATH | rustix::fs::OFlags::DIRECTORY;
        let root = rustix::fs::open("/", flags, rustix::fs::Mode::empty()).unwrap();
        let links = links.clone();
        async move {
            links
                .open("film", "/", &target, "", Some(Arc::new(root)), None)
                .await
        }
    };
    let at = |path: &str| home.join(path).display().to_string();
    for target in ["Pictures/sea.png", "Pictures"] {
        let said = open(at(target)).await;
        assert!(said.is_err(), "{target}: {:?}", opened.lock().unwrap());
    }
    assert!(opened.lock().unwrap().is_empty());
    open(at("Pictures/2026/own.png")).await.unwrap();
    open("self:x".into()).await.unwrap();
    assert_eq!(opened.lock().unwrap().len(), 2);
}

/// A gate that fails the test if anything queries or prompts it.
struct NoQuestions;

impl Gate for NoQuestions {
    fn look(&self, request: &Request) -> Verdict {
        panic!("Allow everything must not check or ask: {request:?}")
    }
    fn ask(&self, request: Request) -> doma_permissions::Asking {
        panic!("Allow everything must not ask: {request:?}")
    }
}

/// Apps in `bubble::everything` route `xdg-open`, `gio open` and `gtk-launch` through `doma-outside` and `open.sock` without prompting,
/// pass host files/dotfiles/folders directly, and fall back to real `gio` for non-`open` subcommands.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_with_everything_routes_openers_without_prompting() {
    struct AppsWithFolder;
    impl Apps for AppsWithFolder {
        fn find(&self, kind: &str) -> Option<String> {
            match kind {
                "inode/directory" => Some("explorer".into()),
                "x-scheme-handler/http" => Some("firefox".into()),
                "x-scheme-handler/custom" => Some("custom".into()),
                other => TestApps.find(other),
            }
        }
        fn about(&self, id: &str) -> Option<About> {
            match id {
                "explorer" => Some(About {
                    name: "Explorer".into(),
                    is_terminal: false,
                }),
                "custom" => Some(About {
                    name: "Custom".into(),
                    is_terminal: false,
                }),
                other => TestApps.about(other),
            }
        }
        fn kind(&self, name: &str) -> Option<String> {
            TestApps.kind(name)
        }
    }

    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap();
    let home = root.join("home");
    let config = home.join(".config");
    let outside_home = root.join("outside");
    let real_bin = root.join("real-bin");
    let openers_dir = root.join("openers");
    for dir in [&config, &outside_home, &real_bin] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let letter = home.join("letter.txt");
    let dotfile = config.join("note.txt");
    let extra = outside_home.join("report.txt");
    std::fs::write(&letter, "hello\n").unwrap();
    std::fs::write(&dotfile, "dot\n").unwrap();
    std::fs::write(&extra, "outside\n").unwrap();

    let bash = bubble::program("bash");
    let real_gio = real_bin.join("gio");
    std::fs::write(
        &real_gio,
        format!("#!{}\necho \"real-gio:$*\"\n", bash.display()),
    )
    .unwrap();
    std::fs::set_permissions(&real_gio, PermissionsExt::from_mode(0o755)).unwrap();

    let stub = PathBuf::from(env!("CARGO_BIN_EXE_doma-outside"));
    folder::openers(&openers_dir, &stub).unwrap();

    let opened = Opened::default();
    let links = Arc::new(Links {
        app: "film".into(),
        name: "Film".into(),
        gate: Arc::new(NoQuestions),
        apps: Arc::new(AppsWithFolder),
        open: Arc::new({
            let opened = opened.clone();
            move |app, files, token| {
                opened.lock().unwrap().push((app, files, token));
                Box::pin(std::future::ready(Ok(())))
            }
        }),
        places: Vec::new(),
        home: home.clone(),
        own_home: root.join("own"),
        copies: root.join("copies"),
        copied: Default::default(),
        everything: true,
    });
    let state = Arc::new(doma_room::outside::Outside::default());
    let desk = Desk {
        state: Arc::downgrade(&state),
        gate: Arc::new(NoQuestions),
        name: "Film".into(),
        path: Vec::new(),
        bring: PathBuf::new(),
        known: Default::default(),
        links,
    };
    let socket = root.join("open.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    state.serve(listener, desk);

    let run = |program: &str, args: &[&str], extra_path: Option<&Path>| {
        let mut path = vec![openers_dir.clone()];
        if let Some(extra_path) = extra_path {
            path.push(extra_path.to_owned());
        }
        let path = std::env::join_paths(path).unwrap();
        let socket = socket.clone();
        let home = home.clone();
        let program = openers_dir.join(program);
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        async move {
            tokio::process::Command::new(program)
                .args(&args)
                .current_dir(&home)
                .env_clear()
                .env("PATH", path)
                .env("HOME", home)
                .env("DOMA_ROOM_SOCKET", socket)
                .env("XDG_ACTIVATION_TOKEN", "tok")
                .output()
                .await
                .unwrap()
        }
    };

    let letter_str = letter.display().to_string();
    let dotfile_str = dotfile.display().to_string();
    let config_str = config.display().to_string();
    let extra_str = extra.display().to_string();
    for (program, args) in [
        ("xdg-open", &["https://accounts.google.com/o/oauth2"][..]),
        ("xdg-open", &["http://example.com/"][..]),
        ("xdg-open", &["custom://callback?code=1"][..]),
        ("gio", &["open", "https://gio.example/"][..]),
        ("gtk-launch", &["notepad.desktop"][..]),
        ("xdg-open", &["letter.txt"][..]),
        ("xdg-open", &[dotfile_str.as_str()][..]),
        ("xdg-open", &[config_str.as_str()][..]),
        ("xdg-open", &[extra_str.as_str()][..]),
        ("gtk-launch", &["film.desktop", extra_str.as_str()][..]),
    ] {
        let output = run(program, args, Some(&real_bin)).await;
        assert!(
            output.status.success(),
            "{program} {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    // Non-`open` subcommand of `gio` falls back to real `gio` later in PATH.
    let gio_info = run("gio", &["info", "hello"], Some(&real_bin)).await;
    assert!(gio_info.status.success(), "{gio_info:?}");
    assert_eq!(text(&gio_info.stdout), "real-gio:info hello");

    // Without a real `gio` in PATH, non-`open` exits 127 cleanly without bringing programs.
    let gio_missing = run("gio", &["info", "hello"], None).await;
    assert_eq!(gio_missing.status.code(), Some(127), "{gio_missing:?}");

    let tok = || "tok".to_owned();
    let one = |app: &str, target: &str| (app.to_owned(), vec![target.to_owned()], tok());
    let file_uri = format!("file://{extra_str}");
    assert_eq!(
        *opened.lock().unwrap(),
        [
            one("firefox", "https://accounts.google.com/o/oauth2"),
            one("firefox", "http://example.com/"),
            one("custom", "custom://callback?code=1"),
            one("firefox", "https://gio.example/"),
            ("notepad".into(), vec![], tok()),
            one("notepad", &letter_str),
            one("notepad", &dotfile_str),
            one("explorer", &config_str),
            one("notepad", &extra_str),
            one("film", &file_uri),
        ]
    );
    // Host files were passed directly, not copied into `copies`.
    assert!(!root.join("copies").exists());

    // Dropping `Outside` stops the listener task cleanly.
    drop(state);
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn sign_in_opens_only_the_web_link_and_the_return_to_the_app() {
    let home = tempfile::tempdir().unwrap();
    let opened = Opened::default();
    let route = |app: &str, target: &str| {
        let (gate, _) = gate(Verdict::No, &[(target, Verdict::Yes)]);
        Arc::new(Links {
            app: app.into(),
            name: app.into(),
            gate,
            apps: Arc::new(TestApps),
            open: Arc::new({
                let opened = opened.clone();
                move |app, files, token| {
                    opened.lock().unwrap().push((app, files, token));
                    Box::pin(std::future::ready(Ok(())))
                }
            }),
            places: vec![],
            home: home.path().into(),
            own_home: home.path().join(app),
            copies: home.path().join("copies"),
            copied: Default::default(),
            everything: false,
        })
    };
    let app = route("download.claude", "firefox");
    let browser = route("firefox", "download.claude");
    let start = "https://account.example/start?redirect_uri=claude%3A%2F%2Fauth";
    let end = "claude://auth?code=fixture";
    app.clone()
        .open("", "/", start, "", None, None)
        .await
        .unwrap();
    for wrong in [
        "--remote",
        "chrome://browser/content/",
        "resource://gre/",
        "moz-extension://id/",
    ] {
        assert!(
            app.clone()
                .open("firefox.desktop", "/", wrong, "", None, None)
                .await
                .is_err()
        );
    }
    browser.open("", "/", end, "", None, None).await.unwrap();
    assert_eq!(
        *opened.lock().unwrap(),
        [
            ("firefox".to_owned(), vec![start.to_owned()], String::new()),
            (
                "download.claude".to_owned(),
                vec![end.to_owned()],
                String::new()
            ),
        ]
    );
}
