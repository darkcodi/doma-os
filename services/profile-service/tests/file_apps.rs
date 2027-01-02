//! Apps from files in the profile: another computer gets them by their address and checksum, and the owner's other ones stay.

mod common;

/// The service itself, which here asks a server of the test instead of the internet.
#[allow(dead_code)]
#[path = "../src/main.rs"]
mod program;

use clap::Parser;
use common::{Computer, Listener, Network, PROFILE, Signal, in_time};
use doma_bus::types::{FileLook, FileOptions, Job, JobState, PendingState, Status};
use doma_downloads::Download;
use doma_profile::{Change, Computers, FileApp};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::{Arc, Mutex};

const LINE: &str = "DOMA_TRIED_LINE";
const SERVER: &str = "DOMA_TRIED_SERVER";
const KEY: &str = "zcode.0123456789abcdef0123456789abcdef";
const ADDRESS: &str = "https://cdn.example/zcode.deb?token=secret";

/// Not a test by itself: the profile service, which [`Session::with`] starts under its own name.
#[test]
fn the_service() {
    let Ok(line) = std::env::var(LINE) else {
        return;
    };
    let server = std::env::var(SERVER).unwrap().parse().unwrap();
    doma_profile_service::file_apps::STAND_IN
        .set(server)
        .unwrap();
    let helper = env!("CARGO_BIN_EXE_doma-profile-service");
    doma_profile_service::downloads::HELPER
        .set(helper.into())
        .unwrap();
    let words = ["doma-profile-service"].into_iter().chain(line.split(' '));
    program::serve(program::Line::parse_from(words), |_| None).unwrap();
}

/// A `.deb` with one app, not packed any further.
fn package(name: &str, version: &str) -> Vec<u8> {
    let tar = |files: &[(&str, String)]| {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o755);
            tar.append_data(&mut header, path, text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap()
    };
    let members = [
        ("debian-binary", b"2.0\n".to_vec()),
        (
            "control.tar",
            tar(&[("control", format!("Package: {name}\nVersion: {version}\n"))]),
        ),
        (
            "data.tar",
            tar(&[
                // Large enough for several pieces.
                (
                    "usr/bin/tool",
                    format!("#!/bin/sh\n{}", version.repeat(300_000)),
                ),
                (
                    "usr/share/applications/tool.desktop",
                    format!("[Desktop Entry]\nName={name}\nExec=tool --v{version} %U\n"),
                ),
            ]),
        ),
    ];
    let mut out = b"!<arch>\n".to_vec();
    for (name, content) in members {
        let odd = content.len() % 2;
        writeln!(out, "{name:<16}{:<32}{:<10}`", 0, content.len()).unwrap();
        out.extend(content);
        out.extend(vec![b'\n'; odd]);
    }
    out
}

fn sum(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// What the server does with a path, which begins with the host.
#[derive(Clone)]
enum Answer {
    File(Vec<u8>),
    /// All of it, whatever part was asked for.
    Whole(Vec<u8>),
    /// Breaks off in the middle each time.
    Breaks(Vec<u8>),
    To(String),
    Error(u16),
    /// Begins and then says nothing more, until the other side goes away.
    Hangs,
}

/// A path and its range.
type Asked = (String, Option<String>);

#[derive(Clone, Default)]
struct Server {
    answers: Arc<Mutex<BTreeMap<String, Answer>>>,
    asked: Arc<Mutex<Vec<Asked>>>,
    asked_again: Arc<tokio::sync::watch::Sender<usize>>,
}

impl Server {
    fn start() -> (Server, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = Server::default();
        let its = server.clone();
        // Ends with this program.
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let its = its.clone();
                std::thread::spawn(move || its.answer(&mut stream.unwrap()));
            }
        });
        (server, address)
    }

    fn has(&self, address: &str, answer: Answer) {
        let path = format!("/{}", address.trim_start_matches("https://"));
        self.answers.lock().unwrap().insert(path, answer);
    }

    fn times(&self) -> usize {
        self.asked.lock().unwrap().len()
    }

    fn answer(&self, stream: &mut TcpStream) -> Option<()> {
        let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
        let path = lines.next()?.ok()?.split(' ').nth(1)?.to_owned();
        let mut range = None;
        for line in lines {
            let line = line.ok()?.to_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(its) = line.strip_prefix("range: bytes=") {
                range = Some(its.to_owned());
            }
        }
        self.asked
            .lock()
            .unwrap()
            .push((path.clone(), range.clone()));
        self.asked_again.send_modify(|times| *times += 1);
        let answer = self.answers.lock().unwrap().get(&path).cloned();
        let mut say = |status: &str, more: &str, length: usize, body: &[u8]| {
            let head = format!(
                "HTTP/1.1 {status}\r\n{more}Content-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).ok()?;
            stream.write_all(body).ok()
        };
        match answer.unwrap_or(Answer::Error(404)) {
            Answer::Hangs => {
                let head = b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nhalf";
                stream.write_all(head).ok()?;
                let _ = stream.read(&mut [0]);
                Some(())
            }
            Answer::Error(code) => say(&format!("{code} No"), "", 0, b""),
            Answer::To(to) => say("302 Found", &format!("Location: {to}\r\n"), 0, b""),
            Answer::Whole(file) => say("200 OK", "", file.len(), &file),
            Answer::File(file) | Answer::Breaks(file) if range.is_none() => {
                let breaks = matches!(self.answers.lock().unwrap()[&path], Answer::Breaks(_));
                let sent = if breaks { file.len() / 2 } else { file.len() };
                say("200 OK", "", file.len(), &file[..sent])
            }
            Answer::File(file) | Answer::Breaks(file) => {
                let range = range?;
                let (first, last) = range.split_once('-')?;
                let first: usize = first.parse().ok()?;
                let end = last.parse().map_or(file.len(), |last: usize| last + 1);
                let Some(part) = file.get(first..end.min(file.len())) else {
                    return say("416 No", "", 0, b"");
                };
                let place = format!(
                    "Content-Range: bytes {first}-{}/{}\r\n",
                    first + part.len() - 1,
                    file.len()
                );
                say("206 Partial Content", &place, part.len(), part)
            }
        }
    }
}

struct Session {
    computer: Computer,
    listener: Listener,
    server: Server,
}

impl Session {
    async fn new() -> Session {
        Session::with(PROFILE).await
    }

    async fn with(profile: &str) -> Session {
        let (session, _) = Session::before(profile, false).await;
        session
    }

    /// On a network that costs money, if `costs`.
    async fn before(profile: &str, costs: bool) -> (Session, Option<Network>) {
        let mut computer = Computer::empty().await;
        let (server, address) = Server::start();
        let programs = computer.outside("programs");
        fs::create_dir_all(&programs).unwrap();
        let service = programs.join("doma-profile-service");
        let text = format!(
            "#!/bin/sh\n{LINE}=\"$*\" {SERVER}={address} XDG_RUNTIME_DIR={} exec {} --exact the_service --nocapture --test-threads=1\n",
            computer.outside("run").display(),
            std::env::current_exe().unwrap().display(),
        );
        fs::write(&service, text).unwrap();
        fs::set_permissions(&service, fs::Permissions::from_mode(0o755)).unwrap();
        let network = match costs {
            true => {
                let network = Network::on(&computer).await;
                network.costs(true);
                Some(network)
            }
            false => None,
        };
        // The stand-in for Nix looks only at what is asked for.
        let maker = computer.outside("store/22222222222222222222222222222222-make-parts.nix");
        fs::write(&maker, "parts").unwrap();
        symlink(maker, computer.outside("system/doma/make-parts.nix")).unwrap();
        server.has(ADDRESS, Answer::File(package("zcode", "1")));
        computer.write(".config/doma/doma.toml", profile);
        computer.start().await;
        let listener = computer.listen().await;
        let session = Session {
            computer,
            listener,
            server,
        };
        (session, network)
    }

    fn save(&self, name: &str, bytes: &[u8]) -> String {
        let name = format!("Downloads/{name}");
        self.computer.write(&name, bytes);
        self.computer.home(&name).to_str().unwrap().to_owned()
    }

    async fn there(&self) -> Vec<Download> {
        let list = self.computer.proxy().await.downloads().await.unwrap();
        serde_json::from_str(&list).unwrap()
    }

    async fn one(&self) -> Download {
        let mut there = self.there().await;
        assert_eq!(there.len(), 1, "{there:?}");
        there.remove(0)
    }

    async fn apply(&self, key: &str, app: Option<&FileApp>) {
        let (key, computers) = (format!("software.files.{key}"), Computers::All);
        let change = match app {
            Some(app) => Change::Set {
                key,
                value: serde_json::to_value(app).unwrap(),
                computers,
            },
            None => Change::Unset { key, computers },
        };
        self.computer.apply(&[change]).await.unwrap();
    }

    async fn profile(&self) -> BTreeMap<String, FileApp> {
        self.computer.setup().await.software.files
    }

    async fn settled(&self) {
        let is_over = |status: &Status| status.pending.is_empty();
        self.computer.status_until(is_over).await;
    }

    async fn is(&self, state: PendingState) -> Status {
        let is = |status: &Status| status.pending.iter().any(|one| one.state == state);
        self.computer.status_until(is).await
    }

    async fn ends(&mut self, job: &str) -> Job {
        in_time(self.listener.end_of(job)).await
    }

    async fn install(&mut self, file: &str, address: Option<&str>, replaces: Option<&str>) -> Job {
        let options = FileOptions {
            address: address.map(String::from),
            replaces: replaces.map(String::from),
        };
        let options = serde_json::to_string(&options).unwrap();
        let proxy = self.computer.proxy().await;
        let job = proxy.install_download(file, &options).await.unwrap();
        self.ends(&job).await
    }

    async fn look(&mut self, file: &str) -> FileLook {
        let proxy = self.computer.proxy().await;
        let job = proxy.look_at_download(file).await.unwrap();
        let done = self.ends(&job).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        serde_json::from_value(done.result.unwrap()).unwrap()
    }

    async fn check(&mut self, file: &str, address: &str) -> Result<Value, String> {
        let proxy = self.computer.proxy().await;
        let job = proxy.check_download_address(file, address).await;
        let done = self.ends(&job.unwrap()).await;
        done.result.ok_or(done.error.unwrap_or_default())
    }

    /// Nothing half-finished is left.
    fn is_clean(&self) {
        for folder in [".cache/doma", ".local/share/doma/downloads"] {
            let all = fs::read_dir(self.computer.home(folder));
            for one in all.into_iter().flatten().flatten() {
                let name = one.file_name().into_string().unwrap();
                let left = name.starts_with(".files-") || name.starts_with(".new-");
                assert!(!left, "{folder}/{name}");
            }
        }
    }
}

fn app(version: &str, file: &[u8]) -> FileApp {
    FileApp {
        title: "ZCode".into(),
        version: Some(version.into()),
        address: ADDRESS.into(),
        sha256: sum(file),
    }
}

/// The profile of the first computer, as the second one gets it.
#[tokio::test]
async fn another_computer_gets_the_app_with_the_same_id() {
    let (first, next) = (package("zcode", "1"), package("zcode", "2"));
    let mut one = Session::new().await;
    let file = one.save("zcode.deb", &first);
    let seen = one.look(&file).await;
    assert_eq!(
        (&*seen.title, seen.version.as_deref()),
        ("zcode", Some("1"))
    );
    assert_eq!((&*seen.file, seen.size), ("zcode.deb", first.len() as u64));
    assert_eq!((seen.sha256, seen.installed), (sum(&first), None));
    assert!(one.there().await.is_empty());
    let done = one.install(&file, Some(ADDRESS), None).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let here = one.one().await;
    assert_eq!(done.result, Some(json!({ "id": here.id })));
    assert_eq!(here.address.as_deref(), Some(ADDRESS));
    let key = here.id.strip_prefix("download.").unwrap().to_owned();
    assert_eq!(one.profile().await[&key].sha256, sum(&first));
    one.settled().await;
    // It was on the disk already.
    assert_eq!(one.server.times(), 0);

    let text = one.computer.doma_toml();
    let two = Session::with(&text).await;
    two.settled().await;
    let there = two.one().await;
    assert_eq!((&there.id, &*there.sha256), (&here.id, &*sum(&first)));
    assert_eq!(there.file, "zcode.deb");
    two.is_clean();

    // An update on the first one keeps the ID on both.
    let file = one.save("zcode-2.deb", &next);
    let seen = one.look(&file).await.installed.unwrap();
    assert_eq!((&seen.id, seen.same), (&here.id, false));
    assert_eq!(seen.address.as_deref(), Some(ADDRESS));
    one.install(&file, Some(ADDRESS), Some(&here.id)).await;
    let here = one.one().await;
    assert_eq!((&*here.version, &*here.sha256), ("2", &*sum(&next)));
    let named = one.profile().await[&key].clone();
    assert_eq!(
        (&*named.sha256, one.profile().await.len()),
        (&*sum(&next), 1)
    );
    two.server.has(ADDRESS, Answer::File(next.clone()));
    two.apply(&key, Some(&named)).await;
    two.settled().await;
    let there = two.one().await;
    assert_eq!((there.id, &*there.version), (here.id.clone(), "2"));

    // Software takes it away, also from the profile.
    let proxy = one.computer.proxy().await;
    proxy.remove_download(&here.id).await.unwrap();
    assert!(one.there().await.is_empty());
    assert!(one.profile().await.is_empty());
    one.settled().await;
    two.apply(&key, None).await;
    two.settled().await;
    assert!(two.there().await.is_empty());
}

#[tokio::test]
async fn an_app_that_is_not_in_the_profile_stays_whatever_the_profile_does() {
    let mut session = Session::new().await;
    let file = session.save("other.deb", &package("other", "1"));
    let done = session.install(&file, None, None).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert!(session.profile().await.is_empty());
    let mine = session.one().await;
    session
        .apply(KEY, Some(&app("1", &package("zcode", "1"))))
        .await;
    session.settled().await;
    assert_eq!(session.there().await.len(), 2);
    session.apply(KEY, None).await;
    session.settled().await;
    assert_eq!(session.there().await, std::slice::from_ref(&mine));

    // Only the profile gets something new, and nobody unpacks it once more.
    let done = session.install(&file, Some(ADDRESS), Some(&mine.id)).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let named = session.one().await;
    assert_eq!((named.added, &named.id), (mine.added, &mine.id));
    assert_eq!(named.address.as_deref(), Some(ADDRESS));
    assert_eq!(session.profile().await.len(), 1);
}

#[tokio::test]
async fn a_version_only_for_this_computer_stays_until_the_profile_has_a_new_one() {
    let mut session = Session::new().await;
    session
        .apply(KEY, Some(&app("1", &package("zcode", "1"))))
        .await;
    session.settled().await;
    let id = session.one().await.id;
    let file = session.save("zcode-2.deb", &package("zcode", "2"));
    let done = session.install(&file, None, Some(&id)).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    session.settled().await;
    // Also after another start, and after **Build**.
    session.computer.stop().await;
    session.computer.start().await;
    let _ = session.computer.proxy().await.build().await;
    session.settled().await;
    assert_eq!(session.one().await.version, "2");
    assert_eq!(
        session.profile().await[KEY].sha256,
        sum(&package("zcode", "1"))
    );

    let third = package("zcode", "3");
    session.server.has(ADDRESS, Answer::File(third.clone()));
    session.apply(KEY, Some(&app("3", &third))).await;
    session.settled().await;
    let there = session.one().await;
    assert_eq!((&*there.id, &*there.version), (&*id, "3"));
}

#[tokio::test]
async fn a_wrong_file_or_a_missing_one_says_so_and_holds_up_nobody() {
    let session = Session::new().await;
    let good = package("zcode", "1");
    session
        .server
        .has("https://evil.example/a", Answer::File(package("evil", "1")));
    session.server.has(
        "https://round.example/",
        Answer::To("/round.example/".into()),
    );
    session
        .server
        .has("https://down.example/a", Answer::Error(503));
    session
        .server
        .has("https://breaks.example/a", Answer::Breaks(good.clone()));
    for (name, host) in [
        ("a", "evil.example/a"),
        ("b", "gone.example/a?token=secret"),
        ("c", "round.example/"),
        ("d", "down.example/a"),
        ("e", "breaks.example/a"),
    ] {
        let mut app = app("1", &good);
        app.address = format!("https://{host}");
        app.title = name.to_uppercase();
        session.apply(&KEY.replace("zcode", name), Some(&app)).await;
    }
    session.apply(KEY, Some(&app("1", &good))).await;
    let status = session.computer.status_until(|status| {
        let mut pending = status.pending.iter();
        status.pending.len() == 4 && pending.all(|one| one.state == PendingState::Failed)
    });
    let status = status.await;
    let errors: Vec<&str> = status
        .pending
        .iter()
        .map(|one| one.error.as_deref().unwrap())
        .collect();
    assert_eq!(
        errors,
        [
            "A can't be installed. evil.example has another file there now.",
            "B can't be installed. gone.example doesn't have this file.",
            "C can't be installed. round.example leads from one address to the next.",
            "D can't be installed. down.example answered with error 503.",
        ]
    );
    // What breaks off goes on where it stopped.
    let there = session.there().await;
    assert_eq!(there.len(), 2, "{there:?}");
    assert!(there.iter().all(|one| one.title == "zcode"));
    session.is_clean();

    // **Build** tries it again.
    session
        .server
        .has("https://down.example/a", Answer::File(good.clone()));
    let _ = session.computer.proxy().await.build().await;
    let is_less = |status: &Status| status.pending.len() == 3;
    session.computer.status_until(is_less).await;
    assert_eq!(session.there().await.len(), 3);
}

#[tokio::test]
async fn nothing_is_downloaded_for_money_without_a_click() {
    let good = package("zcode", "1");
    let other = Session::new().await;
    other.apply(KEY, Some(&app("1", &good))).await;
    let text = other.computer.doma_toml();
    let (session, network) = Session::before(&text, true).await;
    session.is(PendingState::Waiting).await;
    assert_eq!(session.server.times(), 0);
    let network = network.unwrap();
    network.costs(false);
    network.connected().await;
    session.settled().await;
    assert_eq!(session.one().await.version, "1");
}

#[tokio::test]
async fn an_address_is_compared_by_pieces_or_as_a_whole() {
    let mut session = Session::new().await;
    let file = package("zcode", "1");
    let path = session.save("zcode.deb", &file);
    let same = Ok(json!({ "same": true }));
    assert_eq!(session.check(&path, ADDRESS).await, same);
    let asked = session.server.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 5, "{asked:?}");
    assert!(asked.iter().all(|(_, range)| range.is_some()));

    let whole = "https://whole.example/a";
    session.server.has(whole, Answer::Whole(file.clone()));
    assert_eq!(session.check(&path, whole).await, same);
    let moved = "https://moved.example/a";
    session
        .server
        .has(moved, Answer::To("/whole.example/a".into()));
    assert_eq!(session.check(&path, moved).await, same);

    let mut changed = file.clone();
    changed[300_000] ^= 1;
    let (longer, shorter) = ([&*file, b"x"].concat(), file[..file.len() - 1].to_vec());
    let another = Err("whole.example has another file at this address.".to_owned());
    for wrong in [changed.clone(), longer.clone(), shorter.clone()] {
        session.server.has(whole, Answer::Whole(wrong));
        assert_eq!(session.check(&path, whole).await, another);
    }
    *changed.last_mut().unwrap() ^= 1;
    for wrong in [changed, longer, shorter] {
        session.server.has(whole, Answer::File(wrong));
        assert_eq!(session.check(&path, whole).await, another);
    }
    let proxy = session.computer.proxy().await;
    for wrong in ["http://a.example/a", "https://me:word@a.example/a"] {
        assert!(proxy.check_download_address(&path, wrong).await.is_err());
        let options = json!({ "address": wrong }).to_string();
        assert!(proxy.install_download(&path, &options).await.is_err());
    }
    assert!(session.there().await.is_empty());
}

#[tokio::test]
async fn a_server_that_says_nothing_holds_up_nobody_and_a_stop_leaves_nothing() {
    let good = package("zcode", "1");
    let mut session = Session::new().await;
    let slow = "https://slow.example/a";
    session.server.has(slow, Answer::Hangs);
    let mut waits = app("1", &good);
    waits.address = slow.into();
    session
        .apply(&KEY.replace("zcode", "slow"), Some(&waits))
        .await;
    session.apply(KEY, Some(&app("1", &good))).await;
    let is_one = |status: &Status| status.pending.len() == 1;
    session.computer.status_until(is_one).await;
    assert_eq!(session.one().await.title, "zcode");

    // Killed in the middle. The next one tries it again, and nothing of the first one is left.
    session.computer.stop().await;
    let asked = session.server.times();
    let mut listener = session.computer.listen().await;
    session.computer.start().await;
    let job = loop {
        match listener.next().await {
            Signal::Job(job) if job.text == "Downloading ZCode" => break job,
            _ => {}
        }
    };
    session.listener = listener;
    let mut waiting = session.server.asked_again.subscribe();
    in_time(waiting.wait_for(|times| *times > asked))
        .await
        .unwrap();
    assert!(session.server.times() > asked);
    let scratch = fs::read_dir(session.computer.home(".cache/doma")).unwrap();
    let names = scratch.map(|one| one.unwrap().file_name().into_string().unwrap());
    assert_eq!(names.filter(|name| name.starts_with(".files-")).count(), 1);

    // The way of every window: somebody cancels, and it waits until somebody asks again.
    let proxy = session.computer.proxy().await;
    proxy.cancel(&job.id).await.unwrap();
    assert_eq!(session.ends(&job.id).await.state, JobState::Cancelled);
    session.is(PendingState::Waiting).await;
    assert_eq!(session.there().await.len(), 1);
}
