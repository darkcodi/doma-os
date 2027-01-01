//! Sets of apps with the real Nix and the real maker, without a system around them.
//!
//! It needs a Nix whose service this user may ask, the maker of a system, and a network the first time:
//!
//! ```sh
//! DOMA_NIX=/root/.nix-profile/bin/nix DOMA_TEST_MAKER=/nix/store/…-make-apps.nix real_sets-… --ignored --nocapture
//! ```

use doma_bus::types::{Job, JobState};
use doma_profile::{Change, Computers};
use doma_profile_service::builds;
use doma_profile_service::own::{self, Agreed};
use doma_profile_service::places::Places;
use doma_profile_service::service::{News, Service};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc::UnboundedReceiver;

struct Bench {
    folder: tempfile::TempDir,
    service: Arc<Service>,
    news: UnboundedReceiver<News>,
}

impl Bench {
    fn new() -> Bench {
        let folder = tempfile::tempdir().unwrap();
        let at = |path: &str| folder.path().join(path);
        for place in ["home/.config/doma", "system/doma"] {
            fs::create_dir_all(at(place)).unwrap();
        }
        let maker = std::env::var_os("DOMA_TEST_MAKER").expect("the maker of a system");
        symlink(maker, at("system/doma/make-apps.nix")).unwrap();
        let text = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
        fs::write(at("home/.config/doma/doma.toml"), text).unwrap();
        let places = Places {
            home: at("home"),
            profile: at("home/.config/doma"),
            state: at("home/.local/state/doma"),
            system: at("system"),
            about: at("system.json"),
            greeter: at("greeter"),
            firefox: None,
            programs: at("programs"),
            apps: at("apps"),
            profiles: at("profiles"),
            firmware: at("efivars"),
        };
        let (service, news) = Service::new(places);
        service.reload().unwrap();
        // What is there now counts as active.
        builds::not_active(&service.places, &service.loaded().unwrap()).unwrap();
        Bench {
            folder,
            service,
            news,
        }
    }

    /// Changes the profile, and waits until the apps are there or can't be had. Says how long that took.
    async fn change(&mut self, what: &str, changes: &[Change]) -> Job {
        let begun = Instant::now();
        own::change(&self.service, changes, &Agreed::ToAll).unwrap();
        let id = builds::build(&self.service).await.unwrap();
        loop {
            match self.news.recv().await.unwrap() {
                News::Job(job) if job.id == id && job.state != JobState::Running => {
                    println!("{what}: {:.1} s", begun.elapsed().as_secs_f32());
                    return *job;
                }
                _ => {}
            }
        }
    }

    fn set(&self) -> PathBuf {
        let link = self.folder.path().join("apps/profile");
        link.canonicalize().unwrap()
    }

    fn has(&self, program: &str) -> bool {
        self.set().join("bin").join(program).exists()
    }
}

fn add(app: &str) -> Change {
    Change::AddApp {
        app: app.into(),
        computers: Computers::All,
    }
}

fn remove(app: &str) -> Change {
    Change::RemoveApp {
        app: app.into(),
        computers: Computers::All,
    }
}

#[tokio::test]
#[ignore = "needs a real Nix"]
async fn apps_come_and_go_with_the_real_nix() {
    let mut bench = Bench::new();
    let job = bench.change("The first app", &[add("hello")]).await;
    assert_eq!(job.state, JobState::Done, "{job:?}");
    assert!(bench.has("hello"));
    let first = bench.set();
    let job = bench.change("One more", &[add("foot")]).await;
    assert_eq!(job.state, JobState::Done, "{job:?}");
    assert!(bench.has("hello") && bench.has("foot"));
    let job = bench.change("One less", &[remove("foot")]).await;
    assert_eq!(job.state, JobState::Done, "{job:?}");
    assert_eq!(bench.set(), first, "the same apps are the same set");

    let odd = [add("hallo-there"), add("tree"), add("cowsay")];
    let job = bench
        .change("Three, and one of them isn't there", &odd)
        .await;
    assert_eq!(job.state, JobState::Failed);
    let why = job.error.unwrap();
    assert!(
        why.starts_with("software.apps: nixpkgs has no package named \"hallo-there\"."),
        "{why}"
    );
    assert!(bench.has("hello") && bench.has("tree") && bench.has("cowsay"));
    // Nix keeps it as long as somebody may want it back.
    let output = std::process::Command::new(std::env::var_os("DOMA_NIX").unwrap())
        .args(["--extra-experimental-features", "nix-command"])
        .args(["path-info", first.to_str().unwrap()])
        .output();
    assert!(output.unwrap().status.success());
}
