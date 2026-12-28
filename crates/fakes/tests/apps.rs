//! The apps of a virtual screen: those that it begins with, and what `doma-fake nix` answers to the only one who asks, the `Nix`
//! of `doma-activation-helper`.

mod common;

use common::{PROGRAM, Screen, error, in_a_screen, in_time, text};
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places, Units};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

const PROFILE: &str = "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n\
                       [software]\napps = [\"firefox\", \"steam\"]\n";

/// A screen as `doma screen` leaves it before its session starts.
async fn begun() -> Screen {
    let screen = Screen::new().await;
    screen.write("home/.config/doma/doma.toml", PROFILE);
    let made = in_a_screen(&screen.path(""), PROGRAM)
        .arg("computer")
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", text(&made));
    screen
}

fn nix(screen: &Screen) -> Nix {
    Nix::new(Places {
        nix: screen.path("system/sw/bin"),
        store: screen.path("store"),
        units: Units::None,
        ..Places::default()
    })
}

fn names(folder: PathBuf) -> Vec<String> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<_> = files
        .map(|file| file.file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn maker(screen: &Screen) -> PathBuf {
    let maker = screen.path("system/doma/make-apps.nix");
    maker.canonicalize().unwrap()
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).into()).collect()
}

/// Gets a set as the profile service does. Returns its place, and what was said meanwhile.
async fn get(
    screen: &Screen,
    apps: &[&str],
    root: &Path,
) -> Result<(PathBuf, Vec<(String, Option<u8>)>), String> {
    let nix = nix(screen);
    let known = screen.path("apps/profile").canonicalize().unwrap();
    let work = async {
        let (maker, apps) = (maker(screen), strings(apps));
        let plan = nix.work_out_set(&maker, &apps, Some(&known)).await?;
        let mut said = Vec::new();
        let set = nix.build_set(&plan, Some(root), |now| said.push((now.text, now.percent)));
        Ok((set.await?, said))
    };
    let done: Result<_, doma_activation_helper::error::Error> = in_time(work).await;
    done.map_err(|error| error.to_string())
}

#[tokio::test]
async fn a_screen_begins_with_the_apps_of_its_profile() {
    let screen = begun().await;
    // Steam is a part of the system, and Firefox isn't.
    let files = "share/applications";
    let set = screen.path("apps/profile");
    assert_eq!(names(set.join(files)), ["firefox.desktop"]);
    assert_eq!(names(set.join("bin")), ["firefox"]);
    let system = screen.path("system");
    assert_eq!(names(system.join("sw").join(files)), ["steam.desktop"]);
    let named = fs::read(set.join("doma/apps.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&named).unwrap(),
        json!({"apps": ["firefox"], "in-system": ["steam"]})
    );
    // As after an installation, the system has brought the set along.
    let real = |path: &Path| path.canonicalize().unwrap();
    assert_eq!(real(&system.join("doma/apps")), real(&set));

    // The helper finds the system that is there, and makes no other one.
    let first = screen.generations().await.remove(0);
    assert_eq!(Path::new(&first.system), real(&system));
    let store = names(screen.path("store"));
    let again = in_a_screen(&screen.path(""), PROGRAM)
        .arg("computer")
        .output();
    assert!(again.unwrap().status.success());
    assert_eq!(names(screen.path("store")), store);
}

#[tokio::test]
async fn an_app_arrives_as_with_nix() {
    let screen = begun().await;
    screen.wish("takes-ms = 5");
    let root = screen.path("apps/root");
    let (set, said) = get(&screen, &["steam", "firefox", "krita"], &root)
        .await
        .unwrap();
    assert_eq!(root.canonicalize().unwrap(), set.canonicalize().unwrap());
    assert_eq!(
        names(root.join("share/applications")),
        ["firefox.desktop", "krita.desktop"]
    );
    assert!(root.join("bin/krita").exists());
    // Only the one that wasn't there is downloaded.
    assert!(
        said.iter().all(|(text, _)| text == "Downloading krita"),
        "{said:?}"
    );
    assert_eq!(said.last().unwrap().1, Some(100));
    let parts = fs::read_to_string(root.join("doma/parts")).unwrap();
    assert_eq!(parts.lines().count(), 2);

    // The same apps in another order are the same set, and what is on the disk takes no time.
    screen.wish("takes-ms = 86400000");
    let (same, said) = get(&screen, &["krita", "firefox", "steam"], &root)
        .await
        .unwrap();
    assert_eq!((same, said.len()), (set, 0));

    let calls = screen.calls();
    let calls = calls.iter().filter(|call| call["helper"] == "nix");
    let calls: Vec<_> = calls
        .map(|call| (call["call"].as_str().unwrap(), &call["arguments"]))
        .collect();
    let all = json!(["firefox", "krita", "steam"]);
    let built = json!(["firefox", "krita"]);
    assert_eq!(
        calls,
        [("eval", &all), ("build", &built)].repeat(2),
        "{calls:?}"
    );
}

#[tokio::test]
async fn an_app_can_be_asked_to_fail_and_the_others_arrive() {
    let screen = begun().await;
    let root = screen.path("apps/root");
    for (how, says) in [
        ("build", "krita was asked to fail"),
        ("download", "Could not resolve host"),
        (
            "unknown",
            "software.apps: nixpkgs has no package named \"krita\".",
        ),
    ] {
        screen.wish(&format!("takes-ms = 0\n[app.krita]\nfail = \"{how}\""));
        let error = get(&screen, &["gimp", "krita"], &root).await.unwrap_err();
        assert!(error.contains(says), "{how}: {error}");
        assert!(root.symlink_metadata().is_err(), "{how}");
        get(&screen, &["gimp"], &root).await.unwrap();
        fs::remove_file(&root).unwrap();
    }
    // A name that can't be one of a file is no app either.
    screen.wish("takes-ms = 0");
    let error = get(&screen, &["../evil"], &root).await.unwrap_err();
    assert!(error.contains("no package named \"../evil\""), "{error}");
    // Neither does a typing mistake let a test pass.
    screen.wish("[app.krita]\nfails = true");
    let error = get(&screen, &["gimp"], &root).await.unwrap_err();
    assert!(error.contains("fake.toml"), "{error}");
}

#[tokio::test]
async fn nix_does_nothing_else_on_a_screen() {
    let screen = begun().await;
    let nix = screen.path("system/sw/bin/nix");
    let ask = |arguments: &[&str]| {
        // As Doma starts it, with nothing around it.
        let mut command = std::process::Command::new(&nix);
        let output = command.env_clear().args(arguments).output().unwrap();
        (output.status.success(), text(&output))
    };
    let (worked, said) = ask(&[
        "eval",
        "--json",
        "path:/flake#nixosConfigurations.installer",
    ]);
    assert!(!worked && said.contains("can only get apps"), "{said}");
    assert!(ask(&["store", "gc"]).0);
    // Offers for the menu before the start are only written down.
    let proxy = screen.activation().await;
    proxy
        .offer_versions(3, &[(3, 1_766_000_000, "/nix/store/x", "Krita")])
        .await
        .unwrap();
    let last = screen.calls().pop().unwrap();
    assert_eq!(last["call"], "OfferVersions");
    assert_eq!(last["arguments"][1][0][3], "Krita");
    assert_eq!(error(proxy.go_to(9, "now").await).0, "NotFound");
}

#[tokio::test]
async fn an_app_can_be_held_back_until_somebody_lets_it_go() {
    let screen = begun().await;
    screen.wish("takes-ms = 0\n[app.krita]\nwaits = true");
    let nix = nix(&screen);
    let root = screen.path("apps/root");
    let (maker, apps) = (maker(&screen), strings(&["krita"]));
    let plan = nix.work_out_set(&maker, &apps, None).await.unwrap();
    let mut percents = Vec::new();
    let set = nix.build_set(&plan, Some(&root), |now| {
        percents.extend(now.percent);
        // It is nearly there, and doesn't get further by itself.
        if now.percent == Some(80) {
            assert!(!root.exists());
            screen.wish("takes-ms = 0");
        }
    });
    in_time(set).await.unwrap();
    assert_eq!(percents, [0, 20, 40, 60, 80, 100]);
    assert_eq!(names(root.join("bin")), ["krita"]);
}

/// Such as after a test that was killed, whose folder nobody has removed.
#[tokio::test]
async fn an_app_that_nobody_waits_for_isnt_held_back_for_ever() {
    let screen = begun().await;
    screen.wish("takes-ms = 0\n[app.krita]\nwaits = true");
    let nix = |arguments: &[&str]| {
        let mut nix = tokio::process::Command::new(screen.path("system/sw/bin/nix"));
        nix.args(arguments).kill_on_drop(true);
        nix
    };
    let maker = maker(&screen).display().to_string();
    let apps = ["--argstr", "apps", r#"["krita"]"#, "drvPath"];
    let mut eval = nix(&[&["eval", "--json", "--file", &maker], &apps[..]].concat());
    let plan = in_time(eval.output()).await.unwrap().stdout;
    let plan: String = serde_json::from_slice(&plan).unwrap();
    let (said, says) = std::io::pipe().unwrap();
    let mut build = nix(&["build", "--json", &format!("{plan}^out")])
        .stdout(Stdio::null())
        .stderr(says)
        .spawn()
        .unwrap();
    let mut said = BufReader::new(said).lines();
    assert!(said.any(|line| line.unwrap().contains("[4,5,0,0]")));
    drop(said);
    assert!(!in_time(build.wait()).await.unwrap().success());
}
