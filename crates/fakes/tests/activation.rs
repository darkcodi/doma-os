//! `doma-fake activation` as the profile service sees it.

mod common;

use common::{Screen, error, in_time};
use doma_activation_helper::flake::Machine;
use doma_activation_helper::helper::prepared_id;
use doma_bus::types::Prepared;
use doma_profile::Hardware;
use doma_snapshot::{Snapshot, Source};
use futures_util::StreamExt;
use std::fs::{self, File};
use std::io::Write;
use std::os::fd::AsFd;

fn machine() -> Machine {
    Machine {
        computer: "thinkpad".into(),
        hardware: Hardware {
            platform: "x86_64-linux".into(),
            ..Hardware::default()
        },
    }
}

/// Freezes a profile with these lines at its end.
fn snapshot(screen: &Screen, more: &str) -> Snapshot {
    let text = format!("schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n{more}\n");
    screen.write("profile/doma.toml", &text);
    let source = Source::Folder {
        path: screen.path("profile"),
        entry: None,
    };
    doma_snapshot::resolve(&source, None, None, &screen.path("snapshots")).unwrap()
}

async fn prepare(screen: &Screen, snapshot: &Snapshot) -> zbus::Result<Prepared> {
    let folder = File::open(&snapshot.folder).unwrap();
    let hardware = screen.path("hardware.json");
    File::create(&hardware)
        .unwrap()
        .write_all(&machine().to_json().unwrap())
        .unwrap();
    let hardware = File::open(hardware).unwrap();
    let proxy = screen.activation().await;
    let answer = in_time(proxy.prepare(folder.as_fd().into(), hardware.as_fd().into())).await?;
    Ok(serde_json::from_str(&answer).unwrap())
}

#[tokio::test]
async fn a_version_is_prepared_under_the_id_that_the_real_helper_gives_it() {
    let screen = Screen::new().await;
    let snapshot = snapshot(&screen, "");
    let mut progress = screen.activation().await.receive_preparing().await.unwrap();
    let prepared = prepare(&screen, &snapshot).await.unwrap();
    assert_eq!(prepared.id, prepared_id(&snapshot.id, &machine()).unwrap());
    assert_eq!(prepared.snapshot, snapshot.id);
    assert!(!prepared.needs_restart);

    // It is known by that ID before the answer comes, and ends with 100.
    let mut percents = Vec::new();
    while percents.last() != Some(&100) {
        let signal = in_time(progress.next()).await.unwrap();
        let args = signal.args().unwrap();
        assert_eq!(args.prepared, prepared.id);
        percents.push(args.percent);
    }
    assert_eq!(percents[0], -1);
    assert!(percents.is_sorted(), "{percents:?}");

    // Whoever wants to know what a system was made from finds it where a real one has it.
    let system = std::path::Path::new(&prepared.system);
    for name in ["setup.json", "snapshot.json"] {
        assert_eq!(
            fs::read(system.join("doma").join(name)).unwrap(),
            fs::read(snapshot.folder.join(name)).unwrap(),
            "{name}"
        );
    }
    assert_eq!(
        fs::read(system.join("doma/hardware.json")).unwrap(),
        machine().to_json().unwrap()
    );
}

#[tokio::test]
async fn versions_come_and_go() {
    let screen = Screen::new().await;
    screen.wish("takes-ms = 1");
    let proxy = screen.activation().await;
    let first = prepare(&screen, &snapshot(&screen, "")).await.unwrap();
    let before = screen.generations().await;
    assert_eq!(before.len(), 1);
    assert!(before[0].current && before[0].booted && before[0].snapshot.is_none());

    proxy.switch(&first.id, "now").await.unwrap();
    let second = snapshot(&screen, "[software]\napps = [\"blender\"]");
    let second = prepare(&screen, &second).await.unwrap();
    proxy.switch(&second.id, "next-boot").await.unwrap();
    // A second time changes nothing.
    proxy.switch(&second.id, "next-boot").await.unwrap();
    let list = screen.generations().await;
    let numbers: Vec<_> = list
        .iter()
        .map(|g| (g.number, g.current, g.booted))
        .collect();
    assert_eq!(
        numbers,
        [(3, false, false), (2, true, false), (1, false, true)]
    );
    assert_eq!(list[1].snapshot.as_ref(), Some(&first.snapshot));

    proxy.go_to(3, "now").await.unwrap();
    assert!(screen.generations().await[0].current);
    assert_eq!(error(proxy.go_to(9, "now").await).0, "NotFound");
    assert_eq!(error(proxy.switch("0-0", "now").await).0, "NotFound");
    assert_eq!(error(proxy.switch(&first.id, "later").await).0, "Refused");
    assert_eq!(error(proxy.switch_again(9, "now").await).0, "NotFound");
    assert_eq!(error(proxy.switch_again(3, "later").await).0, "Refused");

    // 3 runs and 2 was before it. 1 is what the computer was started with.
    assert_eq!(proxy.tidy(0).await.unwrap(), 0);
    // The system of version 2 once more, and nobody has to prepare it.
    proxy.switch_again(2, "now").await.unwrap();
    let four = &screen.generations().await[0];
    assert_eq!((four.number, four.current), (4, true));
    assert_eq!(four.system, first.system);
    proxy.switch(&second.id, "now").await.unwrap();
    assert_eq!(proxy.tidy(7).await.unwrap(), 0);
    assert_eq!(proxy.tidy(0).await.unwrap(), 2);
    let left: Vec<_> = screen
        .generations()
        .await
        .iter()
        .map(|g| g.number)
        .collect();
    assert_eq!(left, [5, 4, 1]);

    let calls = screen.calls();
    let switch = calls.iter().find(|call| call["call"] == "Switch").unwrap();
    assert_eq!(switch["helper"], "activation");
    assert_eq!(switch["arguments"][0], first.id.as_str());
    assert!(switch["error"].is_null());
    let refused = calls.iter().rfind(|call| !call["error"].is_null()).unwrap();
    assert_eq!(refused["error"]["name"], "os.doma.Error.Refused");
}

#[tokio::test]
async fn what_is_wrong_with_a_snapshot_is_noticed_here_already() {
    let screen = Screen::new().await;
    screen.wish("takes-ms = 1");
    let mut snapshot = snapshot(&screen, "");
    let copy = screen.path("copy").join(&snapshot.id);
    fs::create_dir_all(&copy).unwrap();
    for entry in fs::read_dir(&snapshot.folder).unwrap().flatten() {
        fs::write(
            copy.join(entry.file_name()),
            fs::read(entry.path()).unwrap(),
        )
        .unwrap();
    }
    snapshot.folder = copy.clone();
    prepare(&screen, &snapshot).await.unwrap();

    let setup = fs::read_to_string(copy.join("setup.json")).unwrap();
    fs::write(copy.join("setup.json"), setup.replace("Test", "Best")).unwrap();
    assert_eq!(error(prepare(&screen, &snapshot).await).0, "Refused");
    fs::remove_file(copy.join("snapshot.json")).unwrap();
    let (name, text) = error(prepare(&screen, &snapshot).await);
    assert!(
        name == "Refused" && text.contains("isn't a snapshot"),
        "{text}"
    );
}

#[tokio::test]
async fn a_test_can_let_it_fail_and_then_work() {
    let screen = Screen::new().await;
    let snapshot = snapshot(&screen, "");
    let proxy = screen.activation().await;
    screen.wish("fail = \"prepare\"\ntakes-ms = 1");
    assert_eq!(error(prepare(&screen, &snapshot).await).0, "BuildFailed");
    screen.wish("fail = \"switch\"\ntakes-ms = 1");
    let prepared = prepare(&screen, &snapshot).await.unwrap();
    assert_eq!(error(proxy.switch(&prepared.id, "now").await).0, "Failed");
    assert_eq!(screen.generations().await.len(), 1);
    screen.wish("takes-ms = 1");
    proxy.switch(&prepared.id, "now").await.unwrap();
    assert_eq!(screen.generations().await.len(), 2);
    // A typing mistake doesn't let a test pass.
    screen.wish("fails = true");
    let (name, text) = error(prepare(&screen, &snapshot).await);
    assert!(name == "Failed" && text.contains("fake.toml"), "{text}");
}

#[tokio::test]
async fn another_kernel_needs_a_restart() {
    let screen = Screen::new().await;
    screen.wish("takes-ms = 1");
    let proxy = screen.activation().await;
    let usual = prepare(&screen, &snapshot(&screen, "")).await.unwrap();
    // Nobody knows what the first version was made from, so whatever comes first can start right away.
    proxy.switch(&usual.id, "now").await.unwrap();
    let app = snapshot(&screen, "[software]\napps = [\"blender\"]");
    assert!(!prepare(&screen, &app).await.unwrap().needs_restart);
    let latest = snapshot(&screen, "[system]\nkernel = \"latest\"");
    let prepared = prepare(&screen, &latest).await.unwrap();
    assert!(prepared.needs_restart);
    let (name, text) = error(proxy.switch(&prepared.id, "now").await);
    assert!(name == "Refused" && text.contains("restart"), "{text}");
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    assert!(!screen.generations().await[0].current);

    screen.wish("takes-ms = 1\nneeds-restart = true");
    let marked = prepare(&screen, &app).await.unwrap();
    assert!(marked.needs_restart);
    assert_eq!(marked.reasons, ["kernel"]);
    // Somebody who compares the systems sees it as well, as with real ones.
    let differs = |prepared: &Prepared| {
        fs::read(std::path::Path::new(&prepared.system).join("kernel")).is_ok()
    };
    assert!(differs(&marked) && differs(&prepared));
    // What runs already needs none. Only the next start changes, back to this version.
    let runs = screen.generations().await;
    let runs = runs.iter().find(|version| version.current).unwrap().number;
    proxy.go_to(runs, "now").await.unwrap();
}

#[tokio::test]
async fn an_app_of_the_system_is_there_as_long_as_a_version_with_it_runs() {
    let screen = Screen::new().await;
    screen.write(
        "home/.config/doma/doma.toml",
        "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n[software]\napps = [\"steam\", \"krita\"]\n",
    );
    let apps = || {
        let folder = screen.path("system/sw/share/applications");
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    // What the profile says when the screen begins is installed already.
    assert_eq!(screen.generations().await.len(), 1);
    // All others are in a set of apps, which isn't the business of the helper.
    assert_eq!(apps(), ["steam.desktop"]);

    let snapshot = snapshot(
        &screen,
        "[software]\napps = [\"steam\", \"krita\", \"gparted\"]",
    );
    let prepared = prepare(&screen, &snapshot).await.unwrap();
    assert_eq!(apps(), ["steam.desktop"], "it only was built");
    let proxy = screen.activation().await;
    proxy.switch(&prepared.id, "next-boot").await.unwrap();
    assert_eq!(apps(), ["steam.desktop"], "it waits for a restart");
    proxy.switch(&prepared.id, "now").await.unwrap();
    assert_eq!(apps(), ["gparted.desktop", "steam.desktop"]);
    proxy.go_to(1, "now").await.unwrap();
    assert_eq!(apps(), ["steam.desktop"]);
}
