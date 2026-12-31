//! Each version is an entry in the menu before the start: which number it has, what the menu hears, and what happens after somebody
//! has chosen one and signs in.

mod common;

use common::{Activation, Computer, Listener, Network, PROFILE, Prompt, Signal, git, in_time};
use doma_bus::types::{Job, JobState, PendingState, Reach, Status, Version, Visit};
use doma_profile::{Change, Computers};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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

fn set(key: &str, value: Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

/// A computer with two systems and five versions. *Start* has the system of the installation, *Steam* and *Krita* have
/// generation 1, and *Printing* has generation 2.
struct Session {
    computer: Computer,
    helper: Activation,
    listener: Listener,
    network: Network,
    /// Those of the helper and of the confirmation prompt.
    buses: [zbus::Connection; 2],
}

const ALL: [(u32, &str); 4] = [(4, "Printing"), (3, "Krita"), (2, "Steam"), (1, "Start")];

impl Session {
    async fn new() -> Session {
        let mut session = Session::empty(|_| {}).await;
        session.helper.menu_is(1, &ALL[3..]).await;
        session.change(&[add("steam")]).await;
        session.activate().await;
        session.commit("Steam").await;
        session.helper.menu_is(2, &ALL[2..]).await;
        session.change(&[add("krita")]).await;
        session.commit("Krita\n\nFor the poster").await;
        session.helper.menu_is(3, &ALL[1..]).await;
        session
            .change(&[set("services.printing", json!(true))])
            .await;
        session.activate().await;
        session.commit("Printing").await;
        session.helper.menu_is(4, &ALL).await;
        session
    }

    async fn empty(how: impl FnOnce(&Computer)) -> Session {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", PROFILE);
        computer.commit_by_hand();
        how(&computer);
        let helper = Activation::default();
        let bus = helper.on(&computer).await;
        let (_, prompt) = Prompt::on(&computer, "yes").await;
        let network = Network::on(&computer).await;
        computer.start().await;
        let listener = computer.listen().await;
        // Notes down what is running.
        computer.status().await;
        Session {
            computer,
            helper,
            listener,
            network,
            buses: [bus, prompt],
        }
    }

    async fn change(&self, changes: &[Change]) {
        self.computer.apply(changes).await.unwrap();
        self.computer.settled().await;
    }

    async fn end_of(&mut self, job: zbus::Result<String>) -> Job {
        self.listener.end_of(&job.unwrap()).await
    }

    async fn activate(&mut self) {
        let profile = self.computer.proxy().await;
        let built = in_time(profile.build()).await;
        let built = self.end_of(built).await;
        let snapshot = built.result.unwrap()["snapshot"]
            .as_str()
            .unwrap()
            .to_owned();
        let activated = in_time(profile.activate(&snapshot)).await;
        assert_eq!(self.end_of(activated).await.state, JobState::Done);
    }

    async fn commit(&self, message: &str) -> String {
        let profile = self.computer.proxy().await;
        in_time(profile.commit(message, &[])).await.unwrap()
    }

    async fn visit(&mut self, version: &str) {
        let profile = self.computer.proxy().await;
        let job = in_time(profile.visit(version)).await;
        let end = self.end_of(job).await;
        assert_eq!(end.state, JobState::Done, "{end:?}");
    }

    async fn end_visit(&mut self) {
        let profile = self.computer.proxy().await;
        let job = in_time(profile.end_visit()).await;
        let end = self.end_of(job).await;
        assert_eq!(end.state, JobState::Done, "{end:?}");
    }

    /// The next end of a way to a version.
    async fn end_of_a_visit(&mut self) -> Job {
        loop {
            if let Signal::Job(job) = self.listener.next().await
                && job.kind == "visit"
                && job.state != JobState::Running
            {
                break job;
            }
        }
    }

    /// The computer is started, and this is chosen in the menu. Then somebody signs in.
    async fn starts(&mut self, system: Option<u64>, number: Option<u32>) {
        self.computer
            .starts_with(&self.helper, system, number)
            .await;
        self.listener = self.computer.listen().await;
    }

    fn state(&self, name: &str) -> Value {
        let text = fs::read(self.computer.home(".local/state/doma").join(name)).unwrap();
        serde_json::from_slice(&text).unwrap()
    }

    /// Waits until one of the files says this. Nobody else tells anybody.
    async fn says(&self, name: &str, what: impl Fn(&Value) -> bool + Send + 'static) {
        let file = self.computer.home(".local/state/doma").join(name);
        let is_it = move || {
            let text = fs::read(&file).unwrap_or_default();
            serde_json::from_slice(&text).is_ok_and(|now| what(&now))
        };
        let waits = tokio::task::spawn_blocking(move || common::kill_when(is_it, 0));
        waits.await.unwrap();
    }

    /// Waits until the helper was asked for so much.
    async fn asks_for(&self, calls: usize) {
        let asked = std::sync::Arc::clone(&self.helper.calls);
        let is_it = move || asked.lock().unwrap().len() >= calls;
        let waits = tokio::task::spawn_blocking(move || common::kill_when(is_it, 0));
        waits.await.unwrap();
    }

    /// Waits until nothing is left to do about this start.
    async fn is_told(&self) {
        self.says("arrival.json", |arrival| arrival["told"] == true)
            .await;
    }

    /// Waits until the version has everything that is of today, and the job for that is over.
    async fn is_built(&self) {
        self.says("arrival.json", |arrival| arrival["to-build"].is_null())
            .await;
    }

    fn id(&self, name: &str) -> String {
        self.computer.git(&[
            "log",
            "-1",
            "--format=%H",
            &format!("--grep=^{name}"),
            "main",
        ])
    }

    fn system(&self, number: u64) -> PathBuf {
        let generations = self.helper.generations.lock().unwrap();
        let mut generations = generations.iter();
        let found = generations.find(|generation| generation.number == number);
        found.unwrap().system.clone().into()
    }

    /// How often the helper has heard something.
    fn said(&self) -> usize {
        self.helper.offers.lock().unwrap().len()
    }
}

#[tokio::test]
async fn each_version_has_a_number_and_keeps_it() {
    let mut session = Session::new().await;
    let notes = session.state("versions.json");
    assert_eq!((&notes["next"], &notes["waiting"]), (&json!(5), &json!([])));
    let krita = &notes["notes"][2];
    assert_eq!(
        (&krita["number"], &krita["name"]),
        (&json!(3), &json!("Krita"))
    );
    assert_eq!(krita["commit"], json!(session.id("Krita")));
    assert_eq!(krita["system"], json!(session.system(1)));
    // The set with Krita. *Printing* has the same apps and another system, whose maker is the same.
    assert_eq!(krita["set"], json!(session.computer.set()));
    let last = session
        .helper
        .offers
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    let systems: Vec<PathBuf> = last.versions.iter().map(|one| (&one.2).into()).collect();
    let (one, two) = (session.system(1), session.system(2));
    assert_eq!(systems[..3], [two, one.clone(), one]);

    // Something isn't committed: the computer as it was left has a line of its own.
    session.change(&[add("gimp")]).await;
    let with_left: Vec<(u32, &str)> = [&[(0, "")], &ALL[..]].concat();
    session.helper.menu_is(0, &with_left).await;
    let said = session.said();
    session.change(&[add("inkscape")]).await;
    // Undone by hand. It is version 4 again.
    let text = session.computer.git(&["show", "HEAD:doma.toml"]);
    session
        .computer
        .write(".config/doma/doma.toml", format!("{text}\n"));
    session.helper.menu_is(4, &ALL).await;
    let offers = session.helper.offers.lock().unwrap()[said - 1..].to_vec();
    assert_eq!(
        offers.len(),
        2,
        "another change says nothing new: {offers:#?}"
    );

    // Each service says it once: nobody knows what an older helper has written meanwhile.
    let is_noted = |notes: &Value| notes["sent"]["here"] == 4;
    session.says("versions.json", is_noted).await;
    session.computer.stop().await;
    session.computer.start().await;
    session.helper.hears_more_than(said + 1).await;
    session.helper.menu_is(4, &ALL).await;
    session.change(&[set("night-light.on", json!(true))]).await;
    session.helper.menu_is(0, &with_left).await;
    assert_eq!(session.said(), said + 3);
    session.commit("Night light").await;
    let night: Vec<(u32, &str)> = [&[(5, "Night light")], &ALL[..]].concat();
    session.helper.menu_is(5, &night).await;
    let said = session.said();
    session.starts(None, None).await;
    session.helper.hears_more_than(said).await;
    assert_eq!(session.said(), said + 1);
    session.helper.menu_is(5, &night).await;
}

/// A new Wi-Fi or another keyboard leads every older version to a system that was never built. The menu still has them.
#[tokio::test]
async fn what_doesnt_travel_in_time_takes_no_version_away() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    let all: Vec<(u32, &str)> = [&[(5, "Keyboard")], &ALL[..]].concat();
    session.helper.menu_is(5, &all).await;
    let last = session
        .helper
        .offers
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(PathBuf::from(&last.versions[1].2), session.system(2));

    // Built first and committed before it is activated: until then, another system starts.
    session.change(&[set("system.keyboard", json!("fr"))]).await;
    session.commit("Keyboard again").await;
    let waits: Vec<(u32, &str)> = [&[(0, "Keyboard again")], &all[..]].concat();
    session.helper.menu_is(0, &waits).await;
    session.activate().await;
    let all: Vec<(u32, &str)> = [&[(6, "Keyboard again")], &all[..]].concat();
    session.helper.menu_is(6, &all).await;
}

/// Versions that somebody makes with Git, or that come from another computer.
#[tokio::test]
async fn versions_from_elsewhere_get_their_notes_as_soon_as_everything_is_there() {
    let session = Session::new().await;
    session.network.costs(true);
    session.computer.asked_nix();
    let text = session.computer.doma_toml();
    let elsewhere = session.computer.outside("elsewhere");
    let (from, to) = (
        session.computer.home(".config/doma"),
        elsewhere.to_str().unwrap(),
    );
    git(&from, &["clone", "--quiet", from.to_str().unwrap(), to]);
    let commit = |text: &str, message: &str| {
        fs::write(elsewhere.join("doma.toml"), text).unwrap();
        git(
            &elsewhere,
            &["commit", "--quiet", "--all", "--message", message],
        );
    };
    // Their apps aren't here, and nobody has asked for them.
    let with = |apps: &str| text.replace("\"krita\"", apps);
    commit(&with("\"krita\", \"inkscape\""), "Inkscape");
    commit(&with("\"inkscape\""), "Not Krita");
    // Its system isn't here either.
    commit(
        &text.replace("[software]", "[software]\nunfree = [\"x\"]"),
        "Never here",
    );
    commit(
        &format!("{text}\n[night-light]\non = true\n"),
        "Night light",
    );
    session
        .computer
        .git(&["pull", "--quiet", "--ff-only", to, "main"]);
    let last = [(5, "Night light")];
    session
        .helper
        .menu_is(5, &[&last[..], &ALL[..]].concat())
        .await;
    let asked = session.computer.asked_nix().join("\n");
    assert!(!asked.contains("inkscape"), "{asked}");
    let waiting = ["Never here", "Not Krita", "Inkscape"].map(|name| session.id(name));
    assert_eq!(session.state("versions.json")["waiting"], json!(waiting));

    // Once Inkscape is here, all apps of both are, and only the second set still has to be put together. That doesn't happen
    // where every byte costs money, in case that something is missing after all.
    session.change(&[add("inkscape")]).await;
    let more = [(0, ""), (5, "Night light"), (6, "Inkscape")];
    session
        .helper
        .menu_is(0, &[&more[..], &ALL[..]].concat())
        .await;
    session.network.costs(false);
    session.network.connected().await;
    let more = [
        (0, ""),
        (5, "Night light"),
        (7, "Not Krita"),
        (6, "Inkscape"),
    ];
    session
        .helper
        .menu_is(0, &[&more[..], &ALL[..]].concat())
        .await;
    assert_eq!(session.computer.apps(), ["firefox", "inkscape", "krita"]);
    let waiting = json!([session.id("Never here")]);
    assert_eq!(session.state("versions.json")["waiting"], waiting);
    session.change(&[remove("inkscape")]).await;

    // Put together anew by hand. The one from before is gone, and so is its line.
    session
        .computer
        .git(&["commit", "--quiet", "--amend", "--message", "Night"]);
    let more = [(8, "Night"), (7, "Not Krita"), (6, "Inkscape")];
    session
        .helper
        .menu_is(8, &[&more[..], &ALL[..]].concat())
        .await;
}

/// A new computer gets a history full of apps that the profile doesn't have any more. None of them comes for a line in the menu.
#[tokio::test]
async fn a_line_in_the_menu_is_no_reason_for_a_download() {
    let session = Session::empty(|computer| {
        for app in ["blender", "inkscape", "gimp"] {
            let with = PROFILE.replace(
                "[software]\napps = [",
                &format!("[software]\napps = [\n  \"{app}\","),
            );
            for (text, message) in [(&*with, app), (PROFILE, "Without it")] {
                computer.write(".config/doma/doma.toml", text);
                computer.git(&["commit", "--quiet", "--all", "--message", message]);
            }
        }
    })
    .await;
    let without = [(1, "Without it"), (2, "Without it"), (3, "Without it")];
    let start = [(4, "Start")];
    session
        .helper
        .menu_is(1, &[&without[..], &start[..]].concat())
        .await;
    // One that the owner installs is on the disk, and then its versions can be chosen.
    session.change(&[add("gimp")]).await;
    let gimp = [
        (0, ""),
        (1, "Without it"),
        (5, "gimp"),
        (2, "Without it"),
        (3, "Without it"),
        (4, "Start"),
    ];
    session.helper.menu_is(0, &gimp).await;
    let asked = session.computer.asked_nix();
    let others = |call: &&String| call.contains("blender") || call.contains("inkscape");
    assert_eq!(asked.iter().find(others), None, "{asked:?}");
}

#[tokio::test]
async fn on_a_visit_the_menu_leads_there_and_back() {
    let mut session = Session::new().await;
    // Nothing was left uncommitted, so Return leads to a version like the others.
    session.visit(&session.id("Krita")).await;
    session.helper.menu_is(3, &ALL).await;
    session.end_visit().await;
    session.helper.menu_is(4, &ALL).await;
    session.change(&[add("gimp")]).await;
    session.visit(&session.id("Steam")).await;
    let with_left: Vec<(u32, &str)> = [&[(0, "")], &ALL[..]].concat();
    session.helper.menu_is(2, &with_left).await;
    let last = session
        .helper
        .offers
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(PathBuf::from(&last.versions[0].2), session.system(2));

    // Kept, it is a new version.
    let profile = session.computer.proxy().await;
    in_time(profile.keep_version()).await.unwrap();
    let name = "Back to \"Steam\"";
    session
        .helper
        .menu_is(5, &[&[(5, name)], &ALL[..]].concat())
        .await;
}

/// Doma 0.2.1 goes on from one visit to the next and doesn't write down where that leads. What stands there is about the version
/// before.
#[tokio::test]
async fn an_older_doma_can_go_on_with_a_visit() {
    let mut session = Session::new().await;
    session.commit_night_light().await;
    let all: Vec<(u32, &str)> = [&[(5, "Night light")], &ALL[..]].concat();
    session.helper.menu_is(5, &all).await;
    session.visit(&session.id("Krita")).await;
    session.helper.menu_is(3, &all).await;

    // Its service, and then this one again.
    session.computer.stop().await;
    let profile = session.computer.home(".config/doma");
    let options = doma_history::Options::default();
    let repository = doma_history::Repository::open(&profile, options).unwrap();
    repository.visit(&session.id("Printing")).unwrap();
    drop(repository);
    let helper = doma_bus::ActivationProxy::new(&session.computer.connection).await;
    in_time(helper.unwrap().go_to(2, "now")).await.unwrap();
    session.computer.start().await;
    session.helper.menu_is(4, &all).await;
    let its = &session.state("versions.json")["notes"][3];
    assert_eq!(its["system"], json!(session.system(2)));
    assert_eq!(its["set"], json!(session.computer.set()));

    // The visit goes on after a start.
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Printing");
}

/// After the first update, the helper of Doma 0.2.1 is still there for half a minute. The menu has everything as soon as the next
/// one is.
#[tokio::test]
async fn the_next_helper_hears_what_an_older_one_didnt_understand() {
    let mut session = Session::new().await;
    session.computer.stop().await;
    let is_older = Arc::new(Mutex::new(Some(0)));
    let newer = session.helper.clone();
    let mut older = newer.clone();
    older.older = Arc::clone(&is_older);
    let name = doma_bus::ACTIVATION.bus;
    session.buses[0].release_name(name).await.unwrap();
    session.buses[0] = older.on(&session.computer).await;
    session.computer.start().await;
    session.commit_night_light().await;
    in_time(async {
        while *is_older.lock().unwrap() != Some(5) {
            newer.offered.notified().await;
        }
    })
    .await;
    let said = session.said();
    let next = newer.on(&session.computer).await;
    assert_eq!(session.said(), said);
    session.buses[0].release_name(name).await.unwrap();
    session.buses[0] = next;
    let all: Vec<(u32, &str)> = [&[(5, "Night light")], &ALL[..]].concat();
    session.helper.menu_is(5, &all).await;
}

/// What a visit in History leads to is noted as well: a version whose system had to be built again.
#[tokio::test]
async fn a_visited_version_has_the_system_that_was_built_for_it() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    let krita = session.id("Krita");
    let its = |session: &Session| {
        let notes = session.state("versions.json");
        let notes = notes["notes"].as_array().unwrap().clone();
        let note = notes
            .into_iter()
            .find(|note| note["commit"] == json!(krita))
            .unwrap();
        (note["number"].clone(), note["system"].clone())
    };
    assert_eq!(its(&session), (json!(3), json!(session.system(1))));
    session.visit(&krita).await;
    let all: Vec<(u32, &str)> = [&[(5, "Keyboard")], &ALL[..]].concat();
    session.helper.menu_is(3, &all).await;
    // With the German keyboard, which is that of today.
    assert_eq!(its(&session), (json!(3), json!(session.system(4))));
}

#[tokio::test]
async fn whoever_chooses_a_version_finds_it_and_comes_back_to_it() {
    let mut session = Session::new().await;
    session
        .change(&[remove("krita"), set("night-light.on", json!(true))])
        .await;
    let before = session.computer.doma_toml();
    let calls = session.helper.calls().len();
    session.starts(Some(1), Some(3)).await;
    // The first answer has everything already.
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Krita\n\nFor the poster");
    assert_eq!(status.notice, None);
    session.is_told().await;
    // No build. The next start without a choice leads here as well.
    assert_eq!(session.helper.calls()[calls..], ["go to 1 next-boot"]);
    let with_left: Vec<(u32, &str)> = [&[(0, "")], &ALL[..]].concat();
    session.helper.menu_is(3, &with_left).await;
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Krita\n\nFor the poster");
    assert!(status.pending.is_empty(), "{:?}", status.pending);
    assert_eq!(session.helper.calls().len(), calls + 1);

    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 now");
    assert_eq!(session.computer.doma_toml(), before);
    assert_eq!(session.computer.settled().await, ["firefox"]);
    session.helper.menu_is(0, &with_left).await;

    // One with the running system: only the settings and the apps are others.
    let calls = session.helper.calls().len();
    session.commit("Night light").await;
    session.starts(None, Some(4)).await;
    session.is_told().await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Printing");
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    assert_eq!(session.helper.calls().len(), calls);
}

/// The computer as it was left, chosen on a visit: that is where the next start leads as well.
#[tokio::test]
async fn whoever_chooses_the_way_back_stays_there() {
    let mut session = Session::new().await;
    session.change(&[add("gimp")]).await;
    let before = session.computer.doma_toml();
    session.visit(&session.id("Krita")).await;
    let with_left: Vec<(u32, &str)> = [&[(0, "")], &ALL[..]].concat();
    session.helper.menu_is(3, &with_left).await;
    session.starts(Some(2), Some(0)).await;
    let status = session.computer.status().await;
    assert!(
        status.visiting.is_none() && status.pending.is_empty(),
        "{status:?}"
    );
    assert_eq!(session.computer.doma_toml(), before);
    session.is_told().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 next-boot");
    session.helper.menu_is(0, &with_left).await;
}

/// The menu starts the system with the keyboard of then. After the sign-in, the version gets the one of today, as from History.
#[tokio::test]
async fn what_doesnt_travel_in_time_comes_after_the_sign_in() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    let calls = session.helper.calls().len();
    session.network.costs(true);
    session.starts(Some(1), Some(3)).await;
    session.is_told().await;
    let is_over = |status: &Status| !status.pending.is_empty();
    session.computer.status_until(is_over).await;
    assert_eq!(session.helper.calls()[calls..], ["go to 1 next-boot"]);
    // Building can cost money, so it waits.
    session.network.costs(false);
    session.network.connected().await;
    session
        .computer
        .status_until(|status| status.pending.is_empty())
        .await;
    session.is_built().await;
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "switch now"]
    );
    let status = session.computer.status().await;
    assert!(status.pending.is_empty(), "{:?}", status.pending);
    assert_eq!(status.visiting.unwrap().message, "Krita\n\nFor the poster");
    assert_eq!(session.computer.setup().await.system.keyboard, "de");
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 3 now");

    // With a network, the same job does it.
    let calls = session.helper.calls().len();
    session.starts(Some(1), Some(2)).await;
    let ends = session.end_of_a_visit().await;
    assert_eq!(ends.state, JobState::Done, "{ends:?}");
    assert_eq!(ends.result.unwrap()["needs-restart"], false);
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "switch now"]
    );
}

/// A window that is opened after the sign-in knows nothing about that job, and offers Return.
#[tokio::test]
async fn nobody_waits_for_what_comes_after_the_sign_in() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    let calls = session.helper.calls().len();
    let _never = session.helper.holds();
    session.starts(Some(1), Some(3)).await;
    session.asks_for(calls + 2).await;
    session.end_visit().await;
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "go to 3 now"]
    );
    assert!(session.computer.status().await.visiting.is_none());

    // Whoever stays with that version also starts it from now on.
    let calls = session.helper.calls().len();
    session.starts(Some(1), Some(3)).await;
    session.asks_for(calls + 2).await;
    let profile = session.computer.proxy().await;
    in_time(profile.keep_version()).await.unwrap();
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare"]
    );
    assert!(session.computer.status().await.visiting.is_none());
}

#[tokio::test]
async fn a_version_that_couldnt_be_reached_is_said_once() {
    let mut session = Session::new().await;
    let merge = session.computer.home(".config/doma/.git/MERGE_HEAD");
    session.computer.stop().await;
    fs::write(&merge, session.id("Steam")).unwrap();
    session.starts(Some(1), Some(3)).await;
    let status = session
        .computer
        .status_until(|status| status.notice.is_some())
        .await;
    let notice = status.notice.unwrap();
    let why = "Doma couldn't go to \"Krita\", which was chosen before the start. ";
    assert!(
        notice.starts_with(why) && notice.contains("merge"),
        "{notice}"
    );
    assert!(status.visiting.is_none());
    session.is_told().await;
    assert_eq!(session.computer.status().await.notice, Some(notice));
    // Whoever goes on doesn't have to see it any more.
    fs::remove_file(&merge).unwrap();
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    assert_eq!(session.computer.status().await.notice, None);
    session.starts(None, None).await;
    assert_eq!(session.computer.status().await.notice, None);
}

/// The power goes when the helper has done its part, and before it has said so.
#[tokio::test]
async fn whoever_has_signed_in_once_comes_back_to_the_version() {
    let mut session = Session::new().await;
    let answers = session.helper.holds_answers();
    session.starts(Some(1), Some(3)).await;
    session.helper.is_called("go to 1 next-boot").await;
    session.computer.stop().await;
    answers();
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Krita\n\nFor the poster");
    assert!(status.pending.is_empty(), "{:?}", status.pending);
}

/// Something wasn't committed when a version was chosen. As soon as another system starts by default, the menu still has the way
/// back to it, however long the rest takes.
#[tokio::test]
async fn the_way_back_is_in_the_menu_all_the_time() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    session.change(&[add("gimp")]).await;
    let all: Vec<(u32, &str)> = [&[(0, ""), (5, "Keyboard")], &ALL[..]].concat();
    session.helper.menu_is(0, &all).await;
    let said = session.said();
    let (answers, builds) = (session.helper.holds_answers(), session.helper.holds());
    session.starts(Some(1), Some(3)).await;
    session.helper.is_called("go to 1 next-boot").await;
    let offers = session.helper.offers.lock().unwrap()[said..].to_vec();
    let last = offers.last().expect("the menu knows nothing of it");
    let names: Vec<(u32, &str)> = last.versions.iter().map(|one| (one.0, &*one.1)).collect();
    assert_eq!((last.here, &*names), (3, &*all));
    assert_eq!(PathBuf::from(&last.versions[0].2), session.system(3));
    answers();
    session.helper.is_called("prepare").await;
    builds();
    session
        .computer
        .status_until(|status| status.pending.is_empty())
        .await;
    session.helper.menu_is(3, &all).await;
    // As the helper takes it: with 0 for `here`, line 0 would be whatever starts by default.
    let offers = session.helper.offers.lock().unwrap()[said..].to_vec();
    assert!(offers.iter().all(|offer| offer.here != 0), "{offers:?}");
}

/// The same with a version from before there were sets. It has no line, and it is where the computer starts.
#[tokio::test]
async fn the_way_back_is_in_the_menu_without_the_version_itself() {
    let mut session = Session::empty(|_| {}).await;
    *session.helper.makes_older.lock().unwrap() = true;
    session.change(&[add("steam")]).await;
    session.activate().await;
    session.commit("Steam").await;
    *session.helper.makes_older.lock().unwrap() = false;
    session
        .change(&[set("services.printing", json!(true))])
        .await;
    session.activate().await;
    session.commit("Printing").await;
    session.change(&[add("gimp")]).await;
    // Another kernel.
    fs::write(session.system(1).join("kernel"), "").unwrap();
    session.visit(&session.id("Steam")).await;
    let on_the_visit = in_time(async {
        loop {
            let last = session.helper.offers.lock().unwrap().last().cloned();
            if let Some(last) = last.filter(|last| last.here != 0) {
                break last;
            }
            session.helper.offered.notified().await;
        }
    });
    let last = on_the_visit.await;
    let names: Vec<&str> = last.versions.iter().map(|one| &*one.1).collect();
    assert_eq!(names, ["", "Printing", "Start"], "{last:?}");
    assert_eq!(last.versions[0].0, 0);
    assert_eq!(PathBuf::from(&last.versions[0].2), session.system(2));
    assert!(
        last.versions.iter().all(|one| one.0 != last.here),
        "{last:?}"
    );
}

/// A new password under the same name. The version names nothing else than before.
#[tokio::test]
async fn a_version_gets_the_wifi_password_of_today() {
    let mut session = Session::empty(|_| {}).await;
    session.computer.set_up_secrets().await;
    session
        .computer
        .set_secret("wifi-home", b"correct horse")
        .await;
    let home = json!([{"name": "Home", "password": "wifi-home"}]);
    session.change(&[set("wifi", home)]).await;
    session.activate().await;
    session.commit("Wi-Fi").await;
    session
        .computer
        .set_secret("wifi-home", b"battery staple")
        .await;
    session
        .change(&[set("services.printing", json!(true))])
        .await;
    session.activate().await;
    session.commit("Printing").await;
    session
        .helper
        .menu_is(3, &[(3, "Printing"), (2, "Wi-Fi"), (1, "Start")])
        .await;
    let calls = session.helper.calls().len();
    let answers = session.helper.holds_answers();
    session.starts(Some(1), Some(2)).await;
    answers();
    session.helper.is_called("go to 1 next-boot").await;
    let end = session.end_of_a_visit().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "switch now"]
    );
    let sent = session.helper.passwords.lock().unwrap().clone();
    let [.., today, last] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_eq!(last["secrets"]["wifi-home"], today["secrets"]["wifi-home"]);
    assert_ne!(
        last["secrets"]["wifi-home"],
        sent[0]["secrets"]["wifi-home"]
    );
    session.is_built().await;
    // That was all.
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Wi-Fi");
    assert_eq!(session.helper.calls().len(), calls + 3);
}

/// The first version of a computer names what its installation runs.
fn is_installed(computer: &Computer) {
    computer.is_installed();
    computer.git(&["add", "--all"]);
    computer.git(&["commit", "--quiet", "--amend", "--no-edit"]);
}

const WIFI: &str = "\n[[wifi]]\nname = \"Home\"\npassword = \"wifi-home\"\n";

/// The same with a password for the Wi-Fi.
fn is_installed_with_wifi(computer: &Computer) {
    computer.write(".config/doma/doma.toml", format!("{PROFILE}{WIFI}"));
    is_installed(computer);
}

/// The same with an earlier version, which has a service and no Wi-Fi.
fn is_installed_with_two_versions(computer: &Computer) {
    let printing = format!("{PROFILE}\n[services]\nprinting = true\n");
    computer.write(".config/doma/doma.toml", printing);
    computer.git(&["add", "--all"]);
    computer.git(&["commit", "--quiet", "--amend", "--no-edit"]);
    computer.write(".config/doma/doma.toml", format!("{PROFILE}{WIFI}"));
    computer.is_installed();
    computer.git(&["add", "--all"]);
    computer.git(&["commit", "--quiet", "--message", "Install"]);
}

const BUILT: [&str; 2] = ["prepare", "switch now"];

impl Session {
    fn running(&self) -> PathBuf {
        self.computer.outside("system").canonicalize().unwrap()
    }

    async fn printing(&mut self) {
        let printing = set("services.printing", json!(true));
        self.change(&[printing]).await;
        self.activate().await;
        self.commit("Printing").await;
    }

    async fn password(&self, password: &[u8]) {
        self.computer.set_secret("wifi-home", password).await;
    }

    /// The system of the installation says that it has these passwords.
    fn first_one_has(&self, passwords: &Value) {
        let list = self.system(1).join("doma/passwords.json");
        fs::write(list, passwords.to_string()).unwrap();
    }

    /// Those of today, as such a system would say it.
    fn passwords(&self) -> Value {
        let secret = self.computer.home(".config/doma/secrets/wifi-home.age");
        json!({"wifi-home": common::sha256(&fs::read(secret).unwrap())})
    }

    /// What the helper was asked on the way there.
    async fn there_and_back(&mut self, version: &str) -> Vec<String> {
        let calls = self.helper.calls().len();
        self.visit(version).await;
        let calls = self.helper.calls().split_off(calls);
        self.end_visit().await;
        calls
    }

    async fn reach(&self, version: &str) -> Reach {
        let profile = self.computer.proxy().await;
        let visit = in_time(profile.compare(version)).await.unwrap();
        let visit: Visit = serde_json::from_str(&visit).unwrap();
        visit.version.reach
    }

    async fn states(&self) -> Vec<PendingState> {
        let status = self.computer.status().await;
        status.pending.iter().map(|one| one.state).collect()
    }
}

/// The way through the menu and the one from History lead to the same system, also if nobody here has built it.
#[tokio::test]
async fn the_first_visit_leads_to_the_system_of_the_installation() {
    let mut session = Session::empty(is_installed).await;
    let start = session.computer.git(&["rev-parse", "HEAD"]);
    session.change(&[add("krita")]).await;
    let krita = session.commit("Krita").await;
    let all = [(3, "Printing"), (2, "Krita"), (1, "Start")];
    session.helper.menu_is(2, &all[1..]).await;
    // Newer versions of everything, and one more service.
    let lock = common::lock('2');
    session.computer.write(".config/doma/flake.lock", lock);
    session.printing().await;
    session.helper.menu_is(3, &all).await;
    let installed = session.system(1);
    assert_ne!(session.running(), installed);

    let profile = session.computer.proxy().await;
    let versions = in_time(profile.versions(0)).await.unwrap();
    let versions: Vec<Version> = serde_json::from_str(&versions).unwrap();
    assert_eq!(versions[1].reach, Reach::RightAway);
    let calls = session.helper.calls().len();
    session.visit(&krita).await;
    assert_eq!(session.helper.calls()[calls..], ["switch again 1 now"]);
    assert_eq!(session.running(), installed);
    assert_eq!(session.computer.settled().await, ["firefox", "krita"]);
    assert!(session.states().await.is_empty());
    session.helper.menu_is(2, &all).await;
    session.visit(&start).await;
    assert_eq!(session.computer.settled().await, ["firefox"]);
    assert_eq!(session.helper.calls().len(), calls + 1);
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 now");

    // The other way leads there as well, and stays there.
    let calls = session.helper.calls().len();
    session.starts(Some(3), Some(2)).await;
    session.is_told().await;
    session.is_built().await;
    assert_eq!(session.helper.calls()[calls..], ["go to 3 next-boot"]);
    assert_eq!(session.running(), installed);

    // Once that system isn't one of the versions any more, another one is built.
    session.end_visit().await;
    let known = |one: &doma_bus::types::Generation| *one.system != *installed.as_os_str();
    session.helper.generations.lock().unwrap().retain(known);
    assert_eq!(session.there_and_back(&krita).await, BUILT);
}

/// The same with another kernel: until the restart, everything can still be taken back.
#[tokio::test]
async fn the_system_of_the_installation_can_wait_for_a_restart() {
    let mut session = Session::empty(is_installed).await;
    let start = session.id("Start");
    session.helper.menu_is(1, &ALL[3..]).await;
    session.printing().await;
    fs::write(session.system(1).join("kernel"), "").unwrap();
    session.starts(None, None).await;
    let profile = session.computer.proxy().await;
    let visit = in_time(profile.compare(&start)).await.unwrap();
    let visit: Visit = serde_json::from_str(&visit).unwrap();
    assert_eq!(visit.version.reach, Reach::Restart);
    let why = "It needs a restart, because the kernel is different.";
    assert_eq!(visit.restart.as_deref(), Some(why));
    session.visit(&start).await;
    let last = session.helper.calls().last().unwrap().clone();
    assert_eq!(last, "switch again 1 next-boot");
    assert_eq!(session.states().await, [PendingState::NeedsRestart]);
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 now");
    assert!(session.states().await.is_empty());
}

/// The first system with sets of apps, which Doma 0.2.1 has built. If the helper makes it once more, it is another one.
#[tokio::test]
async fn the_first_visit_leads_to_the_system_that_an_older_doma_has_built() {
    let mut session = Session::empty(|_| {}).await;
    session.change(&[add("steam")]).await;
    session.activate().await;
    let steam = session.commit("Steam").await;
    let all = [(3, "Printing"), (2, "Steam"), (1, "Start")];
    session.helper.menu_is(2, &all[1..]).await;
    session.computer.stop().await;
    session.computer.notes_it_like_an_older_one();
    *session.helper.has_forgotten.lock().unwrap() = true;
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    session.printing().await;
    session.helper.menu_is(3, &all).await;
    let calls = session.helper.calls().len();
    session.visit(&steam).await;
    assert_eq!(session.helper.calls()[calls..], ["switch again 1 now"]);
    assert_eq!(session.running(), session.system(1));
}

/// After a visit to a version from before, its helper can still be there.
#[tokio::test]
async fn with_an_older_helper_a_visit_builds() {
    let mut session = Session::new().await;
    let krita = session.id("Krita");
    let again = ["switch again 1 now"];
    assert_eq!(session.there_and_back(&krita).await, again);
    *session.helper.older.lock().unwrap() = Some(0);
    assert_eq!(session.there_and_back(&krita).await, BUILT);
}

/// An installation can have passwords in its system. It only counts as the right one if it says that they are those of today.
#[tokio::test]
async fn an_installation_has_to_say_which_passwords_it_has() {
    let mut session = Session::empty(is_installed_with_wifi).await;
    let start = session.id("Start");
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    session.printing().await;
    let today = session.passwords();
    let again = ["switch again 1 now"];
    session.first_one_has(&today);
    assert_eq!(session.there_and_back(&start).await, again);

    // It has none, or one more that isn't there any more. Or it is from before systems said that.
    let mut more = today.clone();
    more["old"] = json!("0".repeat(64));
    for says in [json!({}), more, json!("")] {
        session.first_one_has(&says);
        assert_eq!(session.reach(&start).await, Reach::Build, "{says}");
    }
    let list = session.system(1).join("doma/passwords.json");
    fs::remove_file(list).unwrap();
    assert_eq!(session.reach(&start).await, Reach::Build);
    assert_eq!(session.there_and_back(&start).await, BUILT);
}

/// A password that was deleted by hand is still in the system. The Wi-Fi names it in all versions.
#[tokio::test]
async fn a_system_with_a_password_that_is_gone_is_the_wrong_one() {
    let mut session = Session::empty(is_installed_with_wifi).await;
    let start = session.id("Start");
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    session.first_one_has(&session.passwords());
    session.printing().await;
    let secret = session.computer.home(".config/doma/secrets/wifi-home.age");
    fs::remove_file(secret).unwrap();
    session.commit("Gone").await;
    assert_eq!(session.there_and_back(&start).await, BUILT);
}

/// Nobody knows whether the password in there is that of today. So it stays the system that somebody has chosen. Once a visit has
/// found that it is, a new password shows.
#[tokio::test]
async fn the_menu_stays_with_an_installation_until_a_password_changes() {
    let mut session = Session::empty(is_installed_with_wifi).await;
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    let version = session.commit("Password").await;
    let all = [(3, "Printing"), (2, "Password"), (1, "Start")];
    session.helper.menu_is(2, &all[1..]).await;
    session.printing().await;
    session.helper.menu_is(3, &all).await;
    let from_the_menu = async |session: &mut Session| {
        let calls = session.helper.calls().len();
        session.starts(Some(1), Some(2)).await;
        session.is_told().await;
        session.is_built().await;
        let calls = session.helper.calls().split_off(calls);
        session.end_visit().await;
        calls
    };
    let stays = ["go to 1 next-boot"];
    assert_eq!(from_the_menu(&mut session).await, stays);

    session.first_one_has(&session.passwords());
    let again = ["switch again 1 now"];
    assert_eq!(session.there_and_back(&version).await, again);
    assert_eq!(from_the_menu(&mut session).await, stays);
    session.password(b"battery staple").await;
    let built = ["go to 1 next-boot", "prepare", "switch now"];
    assert_eq!(from_the_menu(&mut session).await, built);
}

/// A Return only compares the settings. So it says nothing about the password in the system that it leads to.
#[tokio::test]
async fn a_return_with_a_restart_says_nothing_about_passwords() {
    let mut session = Session::empty(is_installed_with_two_versions).await;
    let (install, start) = (session.id("Install"), session.id("Start"));
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    session.commit("Password").await;
    *session.helper.needs_restart.lock().unwrap() = true;
    session.visit(&start).await;
    session.starts(None, None).await;
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 1 next-boot");
    let states = session.states().await;
    assert!(states.iter().all(|one| *one == PendingState::NeedsRestart));
    session.starts(None, None).await;
    *session.helper.needs_restart.lock().unwrap() = false;
    let latest = set("system.kernel", json!("latest"));
    session.change(&[latest]).await;
    session.activate().await;
    session.commit("Kernel").await;
    assert_eq!(session.there_and_back(&install).await, BUILT);
}

/// A restart brings everything that Your changes names, although the system has another password than that of today.
#[tokio::test]
async fn a_return_to_an_installation_with_an_older_password_only_needs_a_restart() {
    let mut session = Session::empty(is_installed_with_two_versions).await;
    let start = session.id("Start");
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    session.first_one_has(&session.passwords());
    session.password(b"battery staple").await;
    session.commit("Password").await;
    *session.helper.needs_restart.lock().unwrap() = true;
    session.visit(&start).await;
    session.starts(None, None).await;
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 1 next-boot");
    let needs_restart = [PendingState::NeedsRestart; 2];
    assert_eq!(session.states().await, needs_restart);
    // With yet another one, there is something to activate again.
    session.password(b"one more").await;
    assert_eq!(session.states().await, [PendingState::Waiting; 2]);
}

/// Doma 0.2.1 has noted it with all apps, and this one notes it without them as well.
#[tokio::test]
async fn a_system_with_two_keys_waits_for_a_restart_under_both() {
    let mut session = Session::empty(|_| {}).await;
    session.change(&[add("steam")]).await;
    session.activate().await;
    let steam = session.commit("Steam").await;
    let all = [(3, "Printing"), (2, "Steam"), (1, "Start")];
    session.helper.menu_is(2, &all[1..]).await;
    session.computer.stop().await;
    session.computer.notes_it_like_an_older_one();
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    session.printing().await;
    session.helper.menu_is(3, &all).await;
    let its = session.system(1);
    // Another kernel.
    fs::write(its.join("kernel"), "").unwrap();
    session.visit(&steam).await;
    let last = session.helper.calls().last().unwrap().clone();
    assert_eq!(last, "switch again 1 next-boot");
    let systems = session.state("systems.json");
    let waits = systems.as_object().unwrap().values().map(|line| {
        let is_it = line["system"] == json!(its);
        assert_eq!(line["waits-since"].is_string(), is_it, "{systems}");
        is_it
    });
    assert_eq!(waits.filter(|is_it| *is_it).count(), 2);
    assert_eq!(session.states().await, [PendingState::NeedsRestart]);
}

/// A version gets the password of today as well. The second time, its system is there.
#[tokio::test]
async fn a_visit_takes_no_system_with_an_older_password() {
    let mut session = Session::empty(|_| {}).await;
    session.computer.set_up_secrets().await;
    session.password(b"correct horse").await;
    let home = json!([{"name": "Home", "password": "wifi-home"}]);
    session.change(&[set("wifi", home)]).await;
    session.activate().await;
    let wifi = session.commit("Wi-Fi").await;
    session.printing().await;
    let first = ["switch again 1 now"];
    assert_eq!(session.there_and_back(&wifi).await, first);
    session.password(b"battery staple").await;
    assert_eq!(session.there_and_back(&wifi).await, BUILT);
    let sent = session.helper.passwords.lock().unwrap().clone();
    let [first, .., last] = &sent[..] else {
        panic!("{sent:?}")
    };
    assert_ne!(last["secrets"]["wifi-home"], first["secrets"]["wifi-home"]);
    let second = ["switch again 4 now"];
    assert_eq!(session.there_and_back(&wifi).await, second);
}

/// Nobody has signed in after the restart, and the computer is started once more.
#[tokio::test]
async fn a_visit_with_a_restart_is_there_after_each_start() {
    let mut session = Session::new().await;
    let krita = session.id("Krita");
    // Another kernel.
    fs::write(session.system(1).join("kernel"), "").unwrap();
    session.starts(None, None).await;
    session.visit(&krita).await;
    let calls = session.helper.calls();
    assert_eq!(calls.last().unwrap(), "switch again 1 next-boot");
    let (computer, helper) = (&mut session.computer, &session.helper);
    computer.is_started(helper, None, None, "unlimited").await;
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().id, krita);
    assert!(status.pending.is_empty(), "{:?}", status.pending);
    assert_eq!(session.running(), session.system(1));
    assert_eq!(session.helper.calls(), calls);

    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 next-boot");
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());
    assert_eq!(session.running(), session.system(2));
}

/// The power fails before the helper has done anything, or once it has done everything and nobody has heard of it.
#[tokio::test]
async fn a_visit_that_the_power_ends_leads_there_or_back() {
    let mut session = Session::new().await;
    let krita = session.id("Krita");
    let before = session.computer.doma_toml();
    let (home, there) = (session.system(2), session.system(1));
    let calls = session.helper.calls().len();
    // It never goes on.
    let _held = session.helper.holds();
    let profile = session.computer.proxy().await;
    in_time(profile.visit(&krita)).await.unwrap();
    session.asks_for(calls + 1).await;
    assert_ne!(session.computer.doma_toml(), before);
    *session.helper.wait.lock().unwrap() = None;
    let (computer, helper) = (&mut session.computer, &session.helper);
    computer.is_started(helper, None, None, "unlimited").await;
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());
    assert_eq!(session.computer.doma_toml(), before);
    assert_eq!(session.running(), home);

    let _held = session.helper.holds_answers();
    let profile = session.computer.proxy().await;
    in_time(profile.visit(&krita)).await.unwrap();
    let runs = session.computer.outside("system");
    let is_there = move || runs.canonicalize().is_ok_and(|runs| runs == there);
    let waits = tokio::task::spawn_blocking(move || common::kill_when(is_there, 0));
    waits.await.unwrap();
    *session.helper.answers.lock().unwrap() = None;
    let (computer, helper) = (&mut session.computer, &session.helper);
    computer.is_started(helper, None, None, "unlimited").await;
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().id, krita);
    assert!(status.pending.is_empty(), "{:?}", status.pending);
    assert_eq!(session.running(), session.system(1));
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 now");
    assert_eq!(session.running(), home);
    assert_eq!(session.computer.doma_toml(), before);
}

/// The same if only the service ends: whatever the helper has done by then, Return leads home.
#[tokio::test]
async fn a_visit_that_a_kill_ends_has_a_way_back() {
    for helper_is_done in [false, true] {
        let mut session = Session::new().await;
        let krita = session.id("Krita");
        let before = session.computer.doma_toml();
        let (home, there) = (session.running(), session.system(1));
        let calls = session.helper.calls().len();
        // Neither ever goes on.
        match helper_is_done {
            true => drop(session.helper.holds_answers()),
            false => drop(session.helper.holds()),
        }
        let profile = session.computer.proxy().await;
        in_time(profile.visit(&krita)).await.unwrap();
        session.asks_for(calls + 1).await;
        if helper_is_done {
            let runs = session.computer.outside("system");
            let is_there = move || runs.canonicalize().is_ok_and(|runs| runs == there);
            let waits = tokio::task::spawn_blocking(move || common::kill_when(is_there, 0));
            waits.await.unwrap();
        }
        session.computer.stop().await;
        *session.helper.wait.lock().unwrap() = None;
        *session.helper.answers.lock().unwrap() = None;
        session.computer.start().await;
        session.listener = session.computer.listen().await;
        let status = session.computer.status().await;
        assert_eq!(status.visiting.unwrap().id, krita);
        session.end_visit().await;
        let status = session.computer.status().await;
        assert!(status.visiting.is_none() && status.pending.is_empty());
        assert_eq!(session.running(), home);
        assert_eq!(session.computer.doma_toml(), before);
    }
}

/// Kept, it is where the computer is from then on, also after something newer that was taken back.
#[tokio::test]
async fn a_version_from_before_that_is_kept_stays() {
    let mut session = Session::new().await;
    session.visit(&session.id("Krita")).await;
    let profile = session.computer.proxy().await;
    in_time(profile.keep_version()).await.unwrap();
    let kept = session.system(1);
    session.starts(None, None).await;
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());
    assert_eq!(session.running(), kept);

    *session.helper.needs_restart.lock().unwrap() = true;
    let latest = set("system.kernel", json!("latest"));
    session.change(&[latest]).await;
    session.activate().await;
    assert_eq!(session.states().await, [PendingState::NeedsRestart]);
    let calls = session.helper.calls().len();
    let as_before = Change::Unset {
        key: "system.kernel".into(),
        computers: Computers::All,
    };
    session.change(&[as_before]).await;
    session.asks_for(calls + 1).await;
    // The number that the visit has made, and not the one from before it.
    assert_eq!(session.helper.calls()[calls..], ["go to 3 now"]);
    session.starts(None, None).await;
    assert_eq!(session.running(), kept);
    assert!(session.states().await.is_empty());
}

/// What is about the owner and this computer is that of today. The first visit after a change builds, and after that, both ways lead
/// to what was built.
#[tokio::test]
async fn a_visit_takes_no_system_with_an_older_keyboard_or_account() {
    let mut session = Session::new().await;
    let krita = session.id("Krita");
    let again = ["switch again 1 now"];
    assert_eq!(session.there_and_back(&krita).await, again);
    let account = [
        set("account.name", json!("amber")),
        set("account.full-name", json!("Amber Fields")),
    ];
    let changes = [
        ("Keyboard", &[set("system.keyboard", json!("de"))][..]),
        ("Account", &account),
    ];
    for (key, changes) in changes {
        session.change(changes).await;
        session.activate().await;
        session.commit(key).await;
        assert_eq!(session.reach(&krita).await, Reach::Build, "{key}");
        assert_eq!(session.there_and_back(&krita).await, BUILT, "{key}");
        assert_eq!(session.reach(&krita).await, Reach::RightAway, "{key}");
        let built = session.helper.generations.lock().unwrap()[0].number;
        let again = session.there_and_back(&krita).await;
        assert_eq!(again, [format!("switch again {built} now")], "{key}");

        let calls = session.helper.calls().len();
        session.starts(Some(built), Some(3)).await;
        session.is_told().await;
        session.is_built().await;
        let calls = session.helper.calls().split_off(calls);
        assert!(!calls.contains(&"prepare".to_owned()), "{key}: {calls:?}");
        assert_eq!(session.running(), session.system(built), "{key}");
        session.end_visit().await;
    }
}

/// The system of a version doesn't have to know the Wi-Fi of today.
#[tokio::test]
async fn what_doesnt_travel_in_time_waits_for_a_network() {
    let mut session = Session::new().await;
    session.change(&[set("system.keyboard", json!("de"))]).await;
    session.activate().await;
    session.commit("Keyboard").await;
    let no_network = "The version couldn't be built.\n\nerror: unable to download \
                      'https://cache.nixos.org/x.narinfo': Could not resolve host: cache.nixos.org";
    let is_built = |status: &Status| status.pending.is_empty() && status.visiting.is_some();
    let calls = session.helper.calls().len();
    let fails = |why: Option<&str>| *session.helper.fails.lock().unwrap() = why.map(str::to_owned);
    fails(Some(no_network));
    let answers = session.helper.holds_answers();
    let helper = session.helper.clone();
    session.starts(Some(1), Some(3)).await;
    answers();
    assert_eq!(session.end_of_a_visit().await.state, JobState::Failed);
    *helper.fails.lock().unwrap() = None;
    session.network.connected().await;
    session.computer.status_until(is_built).await;
    session.is_built().await;
    assert_eq!(
        helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "prepare", "switch now"]
    );
    session.end_visit().await;

    // It doesn't come before the next start.
    *helper.fails.lock().unwrap() = Some(no_network.into());
    let answers = helper.holds_answers();
    session.starts(Some(1), Some(2)).await;
    answers();
    assert_eq!(session.end_of_a_visit().await.state, JobState::Failed);
    *helper.fails.lock().unwrap() = None;
    let calls = helper.calls().len();
    // What the owner has begun to change by hand isn't put aside for that.
    let text = session.computer.doma_toml();
    let edited = text.replace("\"firefox\"", "\"firefox\", \"gimp\"");
    let write = |session: &Session, text: &str| {
        session.computer.write(".config/doma/doma.toml", text);
    };
    write(&session, &edited);
    session.starts(None, None).await;
    assert_eq!(session.computer.settled().await, ["firefox", "gimp"]);
    assert_eq!(helper.calls().len(), calls);
    assert_eq!(session.computer.doma_toml(), edited);
    write(&session, &text);
    session.starts(None, None).await;
    let status = session.computer.status_until(is_built).await;
    assert_eq!(status.visiting.unwrap().message, "Steam");
    assert_eq!(helper.calls()[calls..], ["prepare", "switch now"]);
    assert_eq!(session.computer.setup().await.system.keyboard, "de");
    session.is_built().await;
    session.starts(None, None).await;
    session.computer.status_until(is_built).await;
    assert_eq!(helper.calls().len(), calls + 2);
}

/// On a full disk, nothing can be done before the sign-in, and nobody could even write that down.
#[tokio::test]
async fn a_full_disk_is_said_as_well() {
    let mut session = Session::new().await;
    let (computer, helper) = (&mut session.computer, &session.helper);
    computer.is_started(helper, Some(1), Some(3), "0").await;
    computer.start().await;
    let has_notice = |status: &Status| status.notice.is_some();
    let status = computer.status_until(has_notice).await;
    assert!(status.visiting.is_none());
    assert_eq!(
        status.notice.unwrap(),
        "Doma couldn't go to \"Krita\", which was chosen before the start. Nothing could be written to the disk."
    );
    session.is_told().await;
    // The next service in the same start has nothing to say any more.
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    assert_eq!(session.state("arrival.json")["boot"], boot.trim());
}

/// Nix makes a set, and its files are still on their way to the disk. If the power fails then, the next start goes by the links
/// that are there, before anybody has looked at the files.
#[tokio::test]
async fn a_start_takes_no_set_that_may_not_be_on_the_disk() {
    let mut session = Session::new().await;
    let (computer, helper) = (&mut session.computer, &session.helper);
    let before = computer.set();
    fs::write(computer.nix("kill/link"), "").unwrap();
    // The service can be gone before it has answered.
    let _ = computer.apply(&[add("gimp")]).await;
    computer.dies().await;
    computer.is_started(helper, None, None, "unlimited").await;
    assert_eq!(computer.set(), before);

    // After the sign-in, it is made once more, and from then on it can be chosen.
    computer.start().await;
    let all = ["firefox", "gimp", "krita"];
    let is_there = |status: &Status| status.pending.is_empty() && computer.apps() == all;
    computer.status_until(is_there).await;
    let new = computer.set();
    computer.is_started(helper, None, None, "unlimited").await;
    assert_eq!(computer.set(), new);
}

/// The menu mustn't offer a version whose apps are gone.
#[tokio::test]
async fn the_menu_hears_of_a_set_before_it_goes() {
    let mut session = Session::new().await;
    session.change(&[add("gimp")]).await;
    session.change(&[remove("krita")]).await;
    session.commit("GIMP").await;
    let all: Vec<(u32, &str)> = [&[(5, "GIMP")], &ALL[..]].concat();
    session.helper.menu_is(5, &all).await;
    session.computer.stop().await;
    let sets = session.computer.home(".local/state/doma/app-sets.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&sets).unwrap()).unwrap();
    for line in old.as_object_mut().unwrap().values_mut() {
        line["used"] = "2020-01-01T00:00:00Z".into();
    }
    fs::write(&sets, old.to_string()).unwrap();
    let folder = session.computer.outside("apps/amber/doma");
    let roots = || fs::read_dir(&folder).unwrap().count();
    let before = roots();
    // As long as nobody can tell the menu, they stay.
    *session.helper.offers_fail.lock().unwrap() = true;
    session.computer.start().await;
    in_time(session.helper.changed.notified()).await;
    session.change(&[set("night-light.on", json!(true))]).await;
    assert_eq!(roots(), before);
    session.computer.stop().await;
    *session.helper.offers_fail.lock().unwrap() = false;
    let said = session.said();
    session.computer.asked_nix();
    session.computer.start().await;
    let calls = session.computer.nix("calls");
    let cleared = move || fs::read_to_string(&calls).is_ok_and(|calls| calls.contains("gc"));
    tokio::task::spawn_blocking(move || common::kill_when(cleared, 0))
        .await
        .unwrap();
    assert!(roots() < before);
    let offers = session.helper.offers.lock().unwrap()[said..].to_vec();
    let without = offers
        .iter()
        .find(|offer| offer.versions.len() < all.len() + 1)
        .unwrap();
    assert_eq!(without.roots, before, "{offers:?}");
}

/// Each app moves the link by itself. So the set before the present one can be one that no version had.
#[tokio::test]
async fn the_version_before_the_last_one_keeps_its_apps() {
    let mut session = Session::new().await;
    session.change(&[add("gimp")]).await;
    session.change(&[remove("krita")]).await;
    session.commit("GIMP").await;
    let all: Vec<(u32, &str)> = [&[(5, "GIMP")], &ALL[..]].concat();
    session.helper.menu_is(5, &all).await;
    session.computer.stop().await;
    let sets = session.computer.home(".local/state/doma/app-sets.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&sets).unwrap()).unwrap();
    for line in old.as_object_mut().unwrap().values_mut() {
        let used: jiff::Timestamp = line["used"].as_str().unwrap().parse().unwrap();
        line["used"] = json!(used - jiff::SignedDuration::from_hours(8 * 24));
    }
    fs::write(&sets, old.to_string()).unwrap();
    session.computer.start().await;
    // *Printing* and *Krita* have the same apps. Nobody needs those of the first two any more.
    session.helper.menu_is(5, &all[..3]).await;
    let profile = session.computer.proxy().await;
    let krita = in_time(profile.compare(&session.id("Krita"))).await;
    let krita: Visit = serde_json::from_str(&krita.unwrap()).unwrap();
    assert_eq!(krita.version.reach, Reach::RightAway);
}

/// **Start fresh** in Welcome. The menu hears of the first version by itself, because nothing else may happen before the computer
/// starts again.
#[tokio::test]
async fn the_first_version_of_a_new_computer_is_in_the_menu() {
    let mut computer = Computer::empty().await;
    fs::remove_file(computer.home(".local/state/doma/local.toml")).unwrap();
    for (name, text) in [
        (
            "hardware.json",
            r#"{"computer":"desktop","hardware":{"platform":"x86_64-linux"}}"#,
        ),
        (
            "setup.json",
            r#"{"schema":1,"name":"Installed","build":"1.0"}"#,
        ),
        ("flake.lock", "{}"),
        ("snapshot.json", r#"{"files":{}}"#),
    ] {
        fs::write(computer.outside("system/doma").join(name), text).unwrap();
    }
    computer.has_apps(&[]);
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    computer.start().await;
    let profile = computer.proxy().await;
    in_time(profile.create("Installed", "desktop"))
        .await
        .unwrap();
    helper.menu_is(1, &ALL[3..]).await;
}

/// The unit isn't there in a system from before the sets, so nobody has to know any numbers.
#[tokio::test]
async fn an_older_system_offers_nothing() {
    let session = Session::empty(Computer::is_older).await;
    session.commit_night_light().await;
    in_time(session.helper.named.notified()).await;
    assert!(session.helper.offers.lock().unwrap().is_empty());
    assert!(
        !session
            .computer
            .home(".local/state/doma/versions.json")
            .exists()
    );
}

impl Session {
    async fn commit_night_light(&self) {
        self.change(&[set("night-light.on", json!(true))]).await;
        self.commit("Night light").await;
    }
}

/// The same version, and another system runs: such as Doma from a folder, which no profile names.
#[tokio::test]
async fn a_version_goes_along_with_another_system() {
    let mut session = Session::new().await;
    session.computer.stop().await;
    let old = session.system(2);
    let new = old.with_file_name(
        old.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .replace("desktop", "folder"),
    );
    let copied = std::process::Command::new("cp")
        .arg("-a")
        .args([&old, &new])
        .status();
    assert!(copied.unwrap().success());
    {
        let mut generations = session.helper.generations.lock().unwrap();
        let mut generation = generations[0].clone();
        generation.number = 3;
        generation.system = new.display().to_string();
        generations.insert(0, generation);
    }
    session.computer.start().await;
    in_time(
        doma_bus::ActivationProxy::new(&session.computer.connection)
            .await
            .unwrap()
            .go_to(3, "now"),
    )
    .await
    .unwrap();
    session.starts(None, None).await;
    let new = json!(new);
    let has_moved = move |notes: &Value| notes["notes"][3]["system"] == new;
    session.says("versions.json", has_moved).await;
    let notes = session.state("versions.json");
    assert_eq!(
        (&notes["notes"][3]["number"], &notes["next"]),
        (&json!(4), &json!(5))
    );
    session.helper.menu_is(4, &ALL).await;

    // Once a system is gone, so are its lines. The number isn't given again.
    session.computer.stop().await;
    fs::remove_dir_all(session.system(1)).unwrap();
    session.computer.start().await;
    session.helper.menu_is(4, &[ALL[0], ALL[3]]).await;
    session.change(&[set("night-light.on", json!(true))]).await;
    session.commit("Night light").await;
    session
        .helper
        .menu_is(5, &[(5, "Night light"), ALL[0], ALL[3]])
        .await;
}

/// A version whose system has its apps in it, from before there were sets, only starts that system. So it has no line.
#[tokio::test]
async fn versions_from_before_the_sets_have_no_line() {
    let mut session = Session::empty(|_| {}).await;
    session.helper.menu_is(1, &ALL[3..]).await;
    *session.helper.makes_older.lock().unwrap() = true;
    session.change(&[add("steam")]).await;
    session.activate().await;
    session.commit("Steam").await;
    let said = session.said();
    *session.helper.makes_older.lock().unwrap() = false;
    session
        .change(&[set("services.printing", json!(true))])
        .await;
    session.activate().await;
    session.commit("Printing").await;
    let printing = |number| [(number, "Printing"), (1, "Start")];
    let named = in_time(async {
        loop {
            if let (here @ 2.., _) = session.helper.menu() {
                break here;
            }
            session.helper.offered.notified().await;
        }
    });
    let number = named.await;
    session.helper.menu_is(number, &printing(number)).await;
    assert!(session.said() > said);
}

/// The profile isn't there any more when somebody signs in. Then nothing is left to do.
#[tokio::test]
async fn an_arrival_that_is_over_changes_nothing() {
    let mut session = Session::new().await;
    let calls = session.helper.calls();
    session.computer.stop().await;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let arrival = json!({"boot": boot.trim(), "went-to": session.id("Krita"), "why": "chosen", "told": false});
    session
        .computer
        .write(".local/state/doma/arrival.json", arrival.to_string());
    session.helper.runs(1);
    session.computer.start().await;
    session.is_told().await;
    assert_eq!(session.helper.calls(), calls);
}
