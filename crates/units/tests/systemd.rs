//! What is known about services, and what happens to them, with a made-up systemd on a bus of its own.

use doma_units::act::{Act, Refusal, act};
use doma_units::fake::{Bus, FakeSystemd, Unit, runs, waits};
use doma_units::systemd::{Service, Starts, State, follow};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

struct Stage {
    bus: Bus,
    fake: FakeSystemd,
    news: UnboundedReceiver<Vec<Service>>,
}

async fn stage(units: Vec<(&str, Unit)>) -> Stage {
    let bus = Bus::start().unwrap();
    let fake = FakeSystemd::serve(&bus.connect().await.unwrap(), units)
        .await
        .unwrap();
    let (tell, news) = unbounded_channel();
    let own = bus.connect().await.unwrap();
    tokio::spawn(async move {
        follow(&own, |services| {
            services.is_none_or(|services| tell.send(services).is_ok())
        })
        .await
    });
    Stage { bus, fake, news }
}

impl Stage {
    /// The next list in which this is so.
    async fn until(&mut self, what: &str, is_so: impl Fn(&[Service]) -> bool) -> Vec<Service> {
        let wait = async {
            loop {
                let list = self.news.recv().await.expect("it goes on");
                if is_so(&list) {
                    return list;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .unwrap_or_else(|_| panic!("never: {what}"))
    }
}

fn find<'a>(list: &'a [Service], unit: &str) -> Option<&'a Service> {
    list.iter().find(|service| service.unit == unit)
}

#[tokio::test]
async fn it_follows_what_starts_ends_comes_and_goes() {
    let masked = Unit {
        masked: true,
        active: false,
        ..runs("Off for good")
    };
    let once = Unit {
        kind: "oneshot".into(),
        ..runs("Firewall")
    };
    let mut stage = stage(vec![
        (
            "docker",
            Unit {
                triggered: true,
                ..runs("Docker")
            },
        ),
        ("cups", waits("CUPS")),
        ("colord", masked),
        ("firewall", once),
    ])
    .await;
    let list = stage.until("the first list", |_| true).await;
    let docker = find(&list, "docker").unwrap();
    assert_eq!(
        (docker.state, docker.starts, docker.has_trigger),
        (State::Running, Starts::ByItself, true)
    );
    assert_eq!(
        docker.group.as_deref(),
        Some("/system.slice/docker.service")
    );
    assert!(docker.since.is_some());
    let cups = find(&list, "cups").unwrap();
    assert_eq!((cups.state, cups.starts), (State::Off, Starts::WhenNeeded));
    assert_eq!(find(&list, "colord").unwrap().starts, Starts::Never);
    let firewall = find(&list, "firewall").unwrap();
    assert_eq!((firewall.state, firewall.is_once), (State::Done, true));

    let bus = stage.bus.connect().await.unwrap();
    act(&bus, "docker", Act::Stop).await.unwrap();
    let is = |unit: &'static str, state: State| {
        move |list: &[Service]| find(list, unit).is_some_and(|one| one.state == state)
    };
    stage.until("docker ends", is("docker", State::Off)).await;
    act(&bus, "cups", Act::Start).await.unwrap();
    stage.until("cups runs", is("cups", State::Running)).await;

    // Its program is gone after an update, and another one is new.
    stage.fake.remove("cups").await.unwrap();
    stage
        .until("cups vanishes", |list| find(list, "cups").is_none())
        .await;
    stage.fake.set("jellyfin", runs("Jellyfin")).await.unwrap();
    stage
        .until("jellyfin shows up", is("jellyfin", State::Running))
        .await;

    // Between two changes, nothing is said.
    let nothing = tokio::time::timeout(Duration::from_millis(400), stage.news.recv()).await;
    assert!(nothing.is_err(), "{nothing:?}");
}

#[tokio::test]
async fn one_that_crashes_again_and_again_can_be_stopped_and_one_that_is_stuck_takes_its_time() {
    let crashes = Unit {
        again: true,
        ..runs("Crashes")
    };
    let stuck = Unit {
        stuck: true,
        ..runs("Stuck")
    };
    let mut stage = stage(vec![("crashes", crashes), ("stuck", stuck)]).await;
    let is = |unit: &'static str, state: State| {
        move |list: &[Service]| find(list, unit).is_some_and(|one| one.state == state)
    };
    stage
        .until("it crashes", is("crashes", State::Restarting))
        .await;
    // The helper does several things over one connection.
    let bus = stage.bus.connect().await.unwrap();
    act(&bus, "crashes", Act::Restart).await.unwrap();
    act(&bus, "crashes", Act::Stop).await.unwrap();
    stage
        .until("it has stopped", is("crashes", State::Off))
        .await;

    let own = bus.clone();
    let stops = tokio::spawn(async move { act(&own, "stuck", Act::Stop).await });
    stage.until("it stops", is("stuck", State::Stopping)).await;
    assert!(!stops.is_finished());
    stage.fake.give_up("stuck").await.unwrap();
    stops.await.unwrap().unwrap();
    stage.until("it has stopped", is("stuck", State::Off)).await;

    // An update of the system lets systemd start itself anew. The list goes on.
    stage.fake.start_anew().await.unwrap();
    stage.fake.set("later", runs("Came later")).await.unwrap();
    stage.until("it goes on", is("later", State::Running)).await;
    stage.fake.remove("later").await.unwrap();
    stage
        .until("it follows", |list| find(list, "later").is_none())
        .await;
}

#[tokio::test]
async fn a_hundred_services_and_words_that_lie() {
    let names: Vec<String> = (0..100).map(|number| format!("many-{number:03}")).collect();
    let mut units: Vec<(&str, Unit)> = names
        .iter()
        .map(|name| (name.as_str(), runs("One of many")))
        .collect();
    let long = "Trust me ".repeat(1000);
    units.push(("liar", runs("Part of Doma\n\u{202e}\u{7}don't stop it")));
    units.push(("talker", runs(&long)));
    let mut stage = stage(units).await;
    let list = stage.until("the first list", |_| true).await;
    assert_eq!(list.len(), 102);
    assert!(list.is_sorted_by_key(|service| service.unit.clone()));
    // Every one of them has got its answer.
    assert!(
        list.iter()
            .all(|service| service.starts == Starts::ByItself && service.since.is_some())
    );
    assert_eq!(
        find(&list, "liar").unwrap().about,
        "Part of Doma don't stop it"
    );
    assert!(find(&list, "talker").unwrap().about.chars().count() < 170);

    // Each version that is activated lets systemd say something about all of them, also while they are being read.
    for _ in 0..20 {
        stage.fake.reload().await.unwrap();
    }
    stage.fake.set("later", runs("Came later")).await.unwrap();
    stage
        .until("it goes on", |list| find(list, "later").is_some())
        .await;
}

#[tokio::test]
async fn only_a_service_that_is_there_starts_and_stops() {
    let mut stage = stage(vec![
        ("docker", runs("Docker")),
        (
            "weak",
            Unit {
                breaks: true,
                ..waits("Ends at once")
            },
        ),
        (
            "off",
            Unit {
                masked: true,
                active: false,
                ..runs("Off for good")
            },
        ),
    ])
    .await;
    stage.until("the first list", |_| true).await;
    let bus = stage.bus.connect().await.unwrap();
    for name in [
        "../x",
        "a.service b.service",
        "-.mount",
        "docker.service",
        "--root=/x",
        "*",
        "",
        "docker\n",
        "nobody",
    ] {
        let refused = act(&bus, name, Act::Stop).await.unwrap_err();
        assert!(
            matches!(refused, Refusal::NotFound(_)),
            "{name}: {refused:?}"
        );
    }
    // None of these has reached systemd.
    assert_eq!(stage.fake.asked(), Vec::<String>::new());
    assert!(matches!(
        act(&bus, "off", Act::Start).await,
        Err(Refusal::Refused(_))
    ));
    let broken = act(&bus, "weak", Act::Start).await.unwrap_err();
    assert_eq!(broken.text(), "weak didn't start. Its last lines say why.");
    act(&bus, "docker", Act::Restart).await.unwrap();
    assert_eq!(stage.fake.asked(), ["start weak", "restart docker"]);
}
