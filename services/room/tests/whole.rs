//! Programs and links in a whole room, made by the real `doma-room`. `programs.rs` and `outside.rs` try each part by itself.

mod common;

use common::Computer;
use doma_permissions::{App, FileRule, From, Kind, Level, May, Program, Request, Verdict};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    let mut all = std::env::split_paths(&path).map(|folder| folder.join(name));
    all.find(|path| path.exists()).unwrap()
}

/// Which app was opened, and with what.
type Opened = Arc<Mutex<Vec<(String, Vec<String>)>>>;

#[derive(Default)]
struct Session(Opened);

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn open(&self, app: String, files: Vec<String>, _token: String) -> u32 {
        self.0.lock().unwrap().push((app, files));
        1
    }
}

fn answer(program: &str, from: From, answer: Level) -> Program {
    Program {
        program: program.into(),
        from,
        answer: Some(answer),
        last_started: None,
        until_closed: false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_asks_for_programs_and_brings_them() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().answer = Some(Verdict::Yes);
    // The app is a shell, so it brings only itself. The rest comes from outside.
    let script = "echo path=$PATH; echo jq=$(echo '[1,2]' | jq -c 'map(.+1)'); echo again=$(jq -n 3); \
        sudo -n true; echo sudo=$?; echo tmp=$(cd /tmp; echo 7 > x; jq . x); /run/doma-room/programs/doma-room inside; echo starter=$?; \
        if command -v systemd-run; then systemd-run true; else echo other=way; fi";
    let room = computer.run("film", &[], &program("bash"), &["-c", script]);
    let (said, code) = room.end().await;
    let expected = [
        ("jq", "[2,3]"),
        ("again", "3"),
        ("sudo", "127"),
        ("tmp", "7"),
        ("starter", "126"),
        ("other", "way"),
    ];
    for (name, value) in expected {
        assert_eq!(said[name], value, "{name}: {said:?}");
    }
    assert_eq!(code, 0);
    let asked = &computer.said.lock().unwrap().asked;
    let jq = |request: &&Request| matches!(request, Request::Program { program, from: From::YourApps, .. } if program == "jq");
    assert!(asked.iter().any(|request| jq(&request)), "{asked:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_of_the_owner_covers_the_program() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let git = program("git").canonicalize().unwrap();
    computer.said.lock().unwrap().app = App {
        programs: vec![
            answer("git-shell", From::App, Level::No),
            answer("jq", From::YourApps, Level::No),
        ],
        levels: [(Kind::Programs, Level::Ask)].into(),
        ..App::default()
    };
    // `git` starts another program of its own package as an alias, and that one shows what is in the room.
    let shell = git.with_file_name("git-shell");
    let alias = format!(
        "alias.x=![ -s {0} ] && echo size=full || echo size=empty; {0} -c x; echo end=$?; jq --version; echo jq=$?; :",
        shell.display()
    );
    let room = computer.run("film", &[], &git, &["-c", &alias, "x"]);
    let (said, _) = room.end().await;
    assert_eq!(said.get("end").map(String::as_str), Some("126"), "{said:?}");
    assert_eq!([&said["size"], &said["jq"]], ["empty", "126"]);
    assert!(computer.said.lock().unwrap().asked.iter().all(|request| {
        !matches!(request, Request::Program { program, .. } if program == "git-shell" || program == "jq")
    }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_goes_through_the_session() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().answer = Some(Verdict::Yes);
    let apps = computer.home().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        apps.join("browser.desktop"),
        "[Desktop Entry]\nName=Browser\nMimeType=x-scheme-handler/https;text/plain;\n",
    )
    .unwrap();
    // Whatever is installed on the computer that runs this.
    let config = computer.home().join(".config");
    std::fs::create_dir_all(&config).unwrap();
    let chosen = "[Default Applications]\nx-scheme-handler/https=browser.desktop\ntext/plain=browser.desktop\n";
    std::fs::write(config.join("mimeapps.list"), chosen).unwrap();
    let session = Session::default();
    let opened = session.0.clone();
    let _bus = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at("/os/doma/Session", session)
        .name("os.doma.Session")
        .build()
        .await
        .unwrap();
    std::fs::write(computer.home().join("letter.txt"), "x").unwrap();
    let script = "xdg-open https://a.example/; echo link=$?; echo hi > ~/.cache/own.txt; xdg-open ~/.cache/own.txt; echo own=$?; \
        xdg-open ~/letter.txt; echo letter=$?; xdg-open ~/.ssh/id; echo key=$?; \
        cat /run/doma-room/share/applications/mimeapps.list | grep https";
    let room = computer.run("film", &[], &program("bash"), &["-c", script]);
    let (said, _) = room.end().await;
    for (name, value) in [
        ("link", "0"),
        ("own", "0"),
        ("letter", "0"),
        ("key", "4"),
        ("x-scheme-handler/https", "doma-open.desktop;"),
    ] {
        assert_eq!(said[name], value, "{name}: {said:?}");
    }
    let letter = computer.home().join("letter.txt").display().to_string();
    let opened = opened.lock().unwrap();
    let one = |file: &str| ("browser".to_owned(), vec![file.to_owned()]);
    assert_eq!(
        [&opened[0], &opened[2]],
        [&one("https://a.example/"), &one(&letter)]
    );
    // Nobody else sees the home folder of the app, so the browser gets a copy.
    let copy = PathBuf::from(&opened[1].1[0]);
    assert!(
        copy.starts_with(computer.runtime().join("doma/opened")),
        "{copy:?}"
    );
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "hi\n");
    let asked = &computer.said.lock().unwrap().asked;
    assert!(
        asked
            .iter()
            .any(|request| matches!(request, Request::Open { with, .. } if with == "browser")),
        "{asked:?}"
    );
}

/// An app can make a view of the disk of its own, as Firefox does for its sandbox, and put its own file there where the owner has one.
/// The other app sees the owner's under that name.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_of_its_own_shows_nobody_else_what_the_app_may_not_read() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    {
        let mut said = computer.said.lock().unwrap();
        // It may start programs and open them in others, and no file of the owner.
        said.answer = Some(Verdict::Yes);
        said.app.levels.insert(Kind::Folders, Level::No);
        said.app.files.push(FileRule {
            path: "~/Free".into(),
            may: May::Read,
            is_folder: true,
            last_used: None,
            until_closed: false,
        });
    }
    let apps = computer.home().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    let entry = "[Desktop Entry]\nName=Browser\nMimeType=text/plain;\n";
    std::fs::write(apps.join("browser.desktop"), entry).unwrap();
    let config = computer.home().join(".config");
    std::fs::create_dir_all(&config).unwrap();
    let chosen = "[Default Applications]\ntext/plain=browser.desktop\n";
    std::fs::write(config.join("mimeapps.list"), chosen).unwrap();
    let session = Session::default();
    let opened = session.0.clone();
    let _bus = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at("/os/doma/Session", session)
        .name("os.doma.Session")
        .build()
        .await
        .unwrap();
    for folder in ["Secret", "Free"] {
        let folder = computer.home().join(folder);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("key.txt"), "the owner's").unwrap();
    }
    let unshare = program("unshare").canonicalize().unwrap();
    let mount = unshare.with_file_name("mount");
    let script = format!(
        "unshare --version > /dev/null; mkdir /tmp/fake; echo its own > /tmp/fake/key.txt; \
         cat ~/Secret/key.txt 2> /dev/null; echo direct=$?; \
         {} --user --map-root-user --mount $BASH -c \
         '{} --bind /tmp/fake ~/Secret; echo mounted=$?; read text < ~/Secret/key.txt; echo shown=$text; \
          xdg-open ~/Secret/key.txt; echo opened=$?; xdg-open ~/Secret; echo folder=$?; \
          {1} --bind /tmp/fake ~/Free; xdg-open ~/Free/key.txt; echo free=$?'",
        unshare.display(),
        mount.display()
    );
    let room = computer.run("film", &[], &program("bash"), &["-c", &script]);
    let (said, _) = room.end().await;
    for (name, value) in [("direct", "1"), ("mounted", "0"), ("shown", "its own")] {
        assert_eq!(said[name], value, "{name}: {said:?}");
    }
    let opened = opened.lock().unwrap();
    let secrets = opened.iter().flat_map(|(_, files)| files);
    let secrets: Vec<_> = secrets.filter(|file| file.contains("Secret")).collect();
    assert!(secrets.is_empty(), "the browser gets {secrets:?}: {said:?}");
    assert_eq!(said["folder"], "4", "{said:?}");
    // What the other app gets each time is what this one has there: a copy of its own file.
    let said = |name: &str| said[name].as_str();
    assert_eq!((said("opened"), said("free"), opened.len()), ("0", "0", 2));
    for (_, files) in opened.iter() {
        let copy = Path::new(&files[0]);
        let is_copy = copy.starts_with(computer.runtime().join("doma/opened"));
        assert!(is_copy, "{copy:?}");
        assert_eq!(std::fs::read_to_string(copy).unwrap(), "its own\n");
    }
}

/// An FHS/Flathub app with **Allow everything** still runs inside `bubble::everything`'s user and PID namespaces, so `xdg-open`,
/// `gio open` and `gtk-launch` must still route out through `doma-room` and the session manager instead of spawning the target app inside
/// that namespace.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_with_everything_still_opens_links_through_the_session() {
    use std::os::unix::fs::PermissionsExt;
    let Some(computer) = Computer::new().await else {
        return;
    };
    computer.said.lock().unwrap().app.everything = true;

    let apps = computer.home().join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    for (id, name, mime) in [
        (
            "browser",
            "Browser",
            "x-scheme-handler/https;x-scheme-handler/http;text/plain;",
        ),
        ("custom", "Custom", "x-scheme-handler/custom;"),
        ("explorer", "Explorer", "inode/directory;"),
    ] {
        std::fs::write(
            apps.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\nName={name}\nMimeType={mime}\n"),
        )
        .unwrap();
    }
    let config = computer.home().join(".config");
    std::fs::create_dir_all(&config).unwrap();
    let chosen = "[Default Applications]\n\
        x-scheme-handler/https=browser.desktop\n\
        x-scheme-handler/http=browser.desktop\n\
        x-scheme-handler/custom=custom.desktop\n\
        text/plain=browser.desktop\n\
        inode/directory=explorer.desktop\n";
    std::fs::write(config.join("mimeapps.list"), chosen).unwrap();

    let session = Session::default();
    let opened = session.0.clone();
    let _bus = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at("/os/doma/Session", session)
        .name("os.doma.Session")
        .build()
        .await
        .unwrap();

    // A minimal FHS root and unpacked download with its own `/usr/bin/xdg-open`, `/opt/doc.txt`, and a real `gio` for non-`open` calls.
    let root = computer.runtime().join("fhs-root");
    let app_dir = computer.home().join("download");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::create_dir_all(app_dir.join("files/usr/bin")).unwrap();
    std::fs::create_dir_all(app_dir.join("files/opt")).unwrap();
    let fake_xdg = app_dir.join("files/usr/bin/xdg-open");
    std::fs::write(&fake_xdg, "#!/bin/sh\nexit 99\n").unwrap();
    std::fs::set_permissions(&fake_xdg, PermissionsExt::from_mode(0o755)).unwrap();
    let bash = program("bash");
    let real_gio = app_dir.join("files/usr/bin/gio");
    std::fs::write(
        &real_gio,
        format!("#!{}\necho \"real-gio:$*\"\n", bash.display()),
    )
    .unwrap();
    std::fs::set_permissions(&real_gio, PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(app_dir.join("files/opt/doc.txt"), "from opt\n").unwrap();

    std::fs::write(computer.home().join("letter.txt"), "hello\n").unwrap();
    std::fs::write(config.join("note.txt"), "dotfile\n").unwrap();
    let tmp_file = computer.runtime().join("outside.txt");
    std::fs::write(&tmp_file, "tmp\n").unwrap();

    let script = format!(
        "export PATH=\"$PATH:/usr/bin\"; \
         echo which=$(command -v xdg-open); \
         xdg-open https://a.example/; echo https=$?; \
         xdg-open http://b.example/; echo http=$?; \
         xdg-open custom://callback?code=1; echo custom=$?; \
         /usr/bin/xdg-open https://direct.example/; echo direct=$?; \
         gio open https://gio.example/; echo gio_open=$?; \
         echo gio_other=$(gio info hello); \
         gtk-launch browser.desktop; echo launch=$?; \
         xdg-open ~/letter.txt; echo home=$?; \
         xdg-open ~/.config/note.txt; echo dotfile=$?; \
         xdg-open ~/.config; echo dotdir=$?; \
         xdg-open {tmp}; echo tmp=$?; \
         xdg-open /opt/doc.txt; echo opt=$?",
        tmp = tmp_file.display(),
    );
    let options = [
        "--root",
        root.to_str().unwrap(),
        "--app-dir",
        app_dir.to_str().unwrap(),
    ];
    let room = computer.run(
        "download.film.0123456789abcdef0123456789abcdef",
        &options,
        &bash,
        &["-c", &script],
    );
    let (said, code) = room.end().await;
    assert_eq!(code, 0, "{said:?}");
    for (name, value) in [
        ("which", "/run/doma-room/openers/xdg-open"),
        ("https", "0"),
        ("http", "0"),
        ("custom", "0"),
        ("direct", "0"),
        ("gio_open", "0"),
        ("gio_other", "real-gio:info hello"),
        ("launch", "0"),
        ("home", "0"),
        ("dotfile", "0"),
        ("dotdir", "0"),
        ("tmp", "0"),
        ("opt", "0"),
    ] {
        assert_eq!(
            said.get(name).map(String::as_str),
            Some(value),
            "{name}: {said:?}"
        );
    }

    let letter = computer.home().join("letter.txt").display().to_string();
    let dotfile = config.join("note.txt").display().to_string();
    let dotdir = config.display().to_string();
    let tmp = tmp_file.display().to_string();
    let opened = opened.lock().unwrap();
    let one = |app: &str, file: &str| (app.to_owned(), vec![file.to_owned()]);
    assert_eq!(opened.len(), 11, "{opened:?}");
    assert_eq!(
        &opened[..10],
        &[
            one("browser", "https://a.example/"),
            one("browser", "http://b.example/"),
            one("custom", "custom://callback?code=1"),
            one("browser", "https://direct.example/"),
            one("browser", "https://gio.example/"),
            ("browser".to_owned(), Vec::new()),
            one("browser", &letter),
            one("browser", &dotfile),
            one("explorer", &dotdir),
            one("browser", &tmp),
        ]
    );
    // `/opt/doc.txt` exists only in the FHS overlay, so it is copied out for the host app.
    let (app, files) = &opened[10];
    assert_eq!((app.as_str(), files.len()), ("browser", 1));
    let copy = Path::new(&files[0]);
    assert!(
        copy.starts_with(computer.runtime().join("doma/opened")),
        "{copy:?}"
    );
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "from opt\n");

    // Allow everything asks no permission questions and cleans up cleanly on exit.
    assert!(
        computer.said.lock().unwrap().asked.is_empty(),
        "{:?}",
        computer.said.lock().unwrap().asked
    );
    assert_eq!(computer.rooms(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn doma_room_open_forwards_uris_and_activation_token_to_session() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    type OpenedWithToken = Arc<Mutex<Vec<(String, Vec<String>, String)>>>;
    #[derive(Default)]
    struct TokenSession(OpenedWithToken);
    #[zbus::interface(name = "os.doma.Session1")]
    impl TokenSession {
        fn open(&self, app: String, files: Vec<String>, token: String) -> u32 {
            self.0.lock().unwrap().push((app, files, token));
            1
        }
    }
    let session = TokenSession::default();
    let opened = session.0.clone();
    let _bus = zbus::connection::Builder::address(computer.bus.address.as_str())
        .serve_at("/os/doma/Session", session)
        .name("os.doma.Session")
        .build()
        .await
        .unwrap();

    let status = tokio::process::Command::new(env!("CARGO_BIN_EXE_doma-room"))
        .args([
            "open",
            "download.debian.0123456789abcdef0123456789abcdef",
            "claude://auth?code=123",
        ])
        .env("DBUS_SESSION_BUS_ADDRESS", &computer.bus.address)
        .env("XDG_ACTIVATION_TOKEN", "tok-42")
        .status()
        .await
        .unwrap();
    assert!(status.success(), "{status}");

    let status = tokio::process::Command::new(env!("CARGO_BIN_EXE_doma-room"))
        .args(["open", "org.example.BusOnly"])
        .env("DBUS_SESSION_BUS_ADDRESS", &computer.bus.address)
        .env_remove("XDG_ACTIVATION_TOKEN")
        .status()
        .await
        .unwrap();
    assert!(status.success(), "{status}");

    let opened = opened.lock().unwrap();
    assert_eq!(
        *opened,
        vec![
            (
                "download.debian.0123456789abcdef0123456789abcdef".into(),
                vec!["claude://auth?code=123".into()],
                "tok-42".into(),
            ),
            ("org.example.BusOnly".into(), Vec::new(), String::new()),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_a_running_download_room_delivers_custom_uri_arguments() {
    let Some(computer) = Computer::new().await else {
        return;
    };
    let root = computer.runtime().join("fhs-root");
    let app_dir = computer.home().join("download");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::create_dir_all(app_dir.join("files/usr/bin")).unwrap();
    let bash = program("bash");
    let options = [
        "--source",
        "download",
        "--root",
        root.to_str().unwrap(),
        "--app-dir",
        app_dir.to_str().unwrap(),
    ];
    let id = "download.debian.0123456789abcdef0123456789abcdef";

    for everything in [false, true] {
        computer.said.lock().unwrap().app.everything = everything;
        let cache = if everything {
            computer.home().join(".cache")
        } else {
            computer.own_home(id).join(".cache")
        };
        std::fs::create_dir_all(&cache).unwrap();
        let fifo = cache.join("uri.fifo");
        let _ = std::fs::remove_file(&fifo);
        let c_fifo = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);

        // Pure bash builtins + FIFO: no external binaries or sleeps needed in minimal FHS root.
        let wait_script = "echo ready=1; read -r line < \"$HOME/.cache/uri.fifo\"; echo got=$line";
        let mut first = computer.run(id, &options, &bash, &["-c", wait_script]);
        assert_eq!(first.line().await.unwrap(), ("ready".into(), "1".into()));

        let join_script = "printf '%s\\n' \"$1\" > \"$HOME/.cache/uri.fifo\"";
        let (_, join_code) = computer
            .run(
                id,
                &options,
                &bash,
                &["-c", join_script, "app", "claude://callback?code=abc"],
            )
            .end()
            .await;
        assert_eq!(join_code, 0, "everything={everything}");
        let (said, first_code) = first.end().await;
        assert_eq!(first_code, 0, "everything={everything}: {said:?}");
        assert_eq!(
            said.get("got").map(String::as_str),
            Some("claude://callback?code=abc"),
            "everything={everything}: {said:?}"
        );
        let _ = std::fs::remove_file(&fifo);
        assert_eq!(computer.rooms(), [""; 0]);
    }
}
