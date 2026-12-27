//! Sets of apps, with a stand-in for Nix. `real_nix.rs` has a real one.

use doma_activation_helper::error::Kind;
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places, Units};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

struct Bench {
    folder: tempfile::TempDir,
    nix: Nix,
    /// What `doma/make-apps.nix` of a system leads to.
    maker: PathBuf,
}

impl Bench {
    fn new() -> Bench {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for place in ["bin", "store"] {
            fs::create_dir(root.join(place)).unwrap();
        }
        let nix = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin/nix");
        // A copy could still be open for writing in a program that another test starts at this moment.
        symlink(nix, root.join("bin/nix")).unwrap();
        let maker = root.join(format!("store/{:032}-make-apps.nix", 1));
        fs::write(&maker, "").unwrap();
        let nix = Nix::new(Places {
            nix: root.join("bin"),
            store: root.join("store"),
            units: Units::None,
            ..Places::default()
        });
        Bench { folder, nix, maker }
    }

    fn at(&self, place: &str) -> PathBuf {
        self.folder.path().join(place)
    }

    fn read(&self, place: &str) -> String {
        fs::read_to_string(self.at(place)).unwrap_or_default()
    }

    /// Takes away every plan, as Nix does with what nobody keeps.
    fn clear_away_plans(&self) {
        for entry in fs::read_dir(self.at("store")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|end| end == "drv") {
                fs::remove_file(path).unwrap();
            }
        }
    }
}

fn apps(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[tokio::test]
async fn the_maker_of_a_system_makes_a_set_and_it_is_kept() {
    let bench = Bench::new();
    let maker = bench.maker.display();
    let wanted = apps(&["steam", "blender", "steam"]);
    let plan = bench
        .nix
        .work_out_set(&bench.maker, &wanted, None)
        .await
        .unwrap();
    // One text with all of them, also those that the maker leaves out.
    let asked = format!("{maker} --argstr apps [\"blender\",\"steam\"] drvPath");
    assert_eq!(bench.read("sets").trim_end(), asked);
    assert_eq!(bench.read("builds"), "", "nothing is built yet");
    let other_order = apps(&["blender", "steam"]);
    let same = bench
        .nix
        .work_out_set(&bench.maker, &other_order, None)
        .await;
    assert_eq!(same.unwrap(), plan);

    let link = bench.at("root");
    let mut said = Vec::new();
    let set = bench
        .nix
        .build_set(&plan, Some(&link), |now| said.push(now.text));
    let set = set.await.unwrap();
    assert_eq!(fs::canonicalize(&link).unwrap(), set);
    let inside = fs::read_to_string(set.join("doma/apps.json")).unwrap();
    assert_eq!(inside, "[\"blender\",\"steam\"]\n");
    assert_eq!(said, ["Building doma-apps", "Building doma-apps"]);
    // Nothing would compare what comes from the caches on GitHub, which nobody signs.
    let builds = bench.read("builds");
    let caches = "--option substituters https://cache.nixos.org/ https://cache.example ";
    assert!(builds.contains(caches), "{builds}");
    assert!(!builds.contains("programs-main"), "{builds}");
}

/// Working out one more app only takes long if nobody says what is known about the others.
#[tokio::test]
async fn the_maker_hears_which_set_is_there() {
    let bench = Bench::new();
    let one = apps(&["krita"]);
    let plan = bench.nix.work_out_set(&bench.maker, &one, None).await;
    let plan = plan.unwrap();
    let set = bench.nix.build_set(&plan, None, |_| {}).await.unwrap();
    let wanted = apps(&["blender", "krita"]);
    let more = bench.nix.work_out_set(&bench.maker, &wanted, Some(&set));
    let more = more.await.unwrap();
    let asked = bench.read("sets");
    let last = asked.lines().last().unwrap();
    let known = format!("--argstr known {} drvPath", set.display());
    assert!(last.ends_with(&known), "{last}");

    // It is only for the time that it saves. If the plan is gone, that set may be gone as well.
    bench.clear_away_plans();
    bench.nix.build_set(&more, None, |_| {}).await.unwrap();
    let asked = bench.read("sets");
    assert!(!asked.lines().last().unwrap().contains("known"));
}

/// Nothing keeps a plan, and Nix can clear away at any time.
#[tokio::test]
async fn a_plan_that_is_gone_is_worked_out_once_more() {
    let bench = Bench::new();
    let wanted = apps(&["krita"]);
    let plan = bench
        .nix
        .work_out_set(&bench.maker, &wanted, None)
        .await
        .unwrap();
    bench.clear_away_plans();
    let set = bench.nix.build_set(&plan, None, |_| {}).await.unwrap();
    let inside = fs::read_to_string(set.join("doma/apps.json")).unwrap();
    assert_eq!(inside, "[\"krita\"]\n");
    let asked = bench.read("sets");
    let asked: Vec<&str> = asked.lines().collect();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0], asked[1]);
}

/// The window shows it, so there is nothing around it.
#[tokio::test]
async fn what_goes_wrong_is_said_as_nix_says_it() {
    let bench = Bench::new();
    let wanted = apps(&["blendr"]);
    let sentence =
        "software.apps: nixpkgs has no package named \"blendr\". Did you mean \"blender\"?";
    let said = format!(
        "error:\n       … while evaluating derivation 'doma-apps'\n\n       error: {sentence}\n"
    );
    fs::write(bench.at("eval-fails"), said).unwrap();
    let error = bench.nix.work_out_set(&bench.maker, &wanted, None).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind, Kind::BuildFailed);
    assert_eq!(error.text, sentence);
    fs::remove_file(bench.at("eval-fails")).unwrap();

    fs::write(bench.at("build-fails"), "").unwrap();
    let plan = bench
        .nix
        .work_out_set(&bench.maker, &wanted, None)
        .await
        .unwrap();
    let error = bench.nix.build_set(&plan, None, |_| {}).await.unwrap_err();
    assert_eq!(error.text, "builder failed with exit code 3");
    // The plan is still there, so working it out again would change nothing.
    assert_eq!(bench.read("sets").lines().count(), 1);
    assert_eq!(bench.read("builds").lines().count(), 1);
}

#[tokio::test]
async fn only_a_maker_in_the_store_is_asked() {
    let bench = Bench::new();
    let elsewhere = bench.at("make-apps.nix");
    fs::write(&elsewhere, "").unwrap();
    for maker in [elsewhere, bench.maker.join("x"), PathBuf::new()] {
        let asked = bench
            .nix
            .work_out_set(&maker, &apps(&["krita"]), None)
            .await;
        assert!(asked.is_err(), "{}", maker.display());
    }
    assert_eq!(bench.read("calls"), "");
}
