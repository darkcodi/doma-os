//! Each version is an entry in the menu before the start: which number it has, what the menu hears, and what happens after somebody
//! has chosen one and signs in.

mod common;

use common::{Activation, Computer, Listener, Network, PROFILE, Prompt, Signal, git, in_time};
use doma_bus::types::{Job, JobState, Status};
use doma_profile::{Change, Computers};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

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
    _buses: [zbus::Connection; 2],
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
            _buses: [bus, prompt],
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

    /// Waits until nothing is left to do about this start.
    async fn is_told(&self) {
        self.says("arrival.json", |arrival| arrival["told"] == true)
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

    // Another service in the same start has nothing to say, and one after another start says it again.
    let is_noted = |notes: &Value| notes["sent"]["here"] == 4;
    session.says("versions.json", is_noted).await;
    session.computer.stop().await;
    session.computer.start().await;
    session.change(&[set("night-light.on", json!(true))]).await;
    session.helper.menu_is(0, &with_left).await;
    assert_eq!(session.said(), said + 2);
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
    // Its apps aren't here, and nobody has asked for them.
    commit(
        &text.replace("\"krita\"", "\"krita\", \"inkscape\""),
        "Inkscape",
    );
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
    let waiting = json!([session.id("Never here"), session.id("Inkscape")]);
    assert_eq!(session.state("versions.json")["waiting"], waiting);

    // A download isn't there because of a click. So it waits for a network that costs nothing, and for everybody else.
    session.network.costs(false);
    session.network.connected().await;
    let more = [(5, "Night light"), (6, "Inkscape")];
    session
        .helper
        .menu_is(5, &[&more[..], &ALL[..]].concat())
        .await;
    assert!(session.computer.asked_nix().join("\n").contains("inkscape"));
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    let waiting = json!([session.id("Never here")]);
    assert_eq!(session.state("versions.json")["waiting"], waiting);

    // Put together anew by hand. The one from before is gone, and so is its line.
    session
        .computer
        .git(&["commit", "--quiet", "--amend", "--message", "Night"]);
    let more = [(7, "Night"), (6, "Inkscape")];
    session
        .helper
        .menu_is(7, &[&more[..], &ALL[..]].concat())
        .await;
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
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "switch now"]
    );
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Krita\n\nFor the poster");
    assert_eq!(session.computer.setup().await.system.keyboard, "de");
    session.end_visit().await;
    assert_eq!(session.helper.calls().last().unwrap(), "go to 3 now");

    // With a network, the same job does it.
    let calls = session.helper.calls().len();
    session.starts(Some(1), Some(2)).await;
    let ends = loop {
        if let Signal::Job(job) = session.listener.next().await
            && job.kind == "visit"
            && job.state != JobState::Running
        {
            break job;
        }
    };
    assert_eq!(ends.state, JobState::Done, "{ends:?}");
    assert_eq!(ends.result.unwrap()["needs-restart"], false);
    assert_eq!(
        session.helper.calls()[calls..],
        ["go to 1 next-boot", "prepare", "switch now"]
    );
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
