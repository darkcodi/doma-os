//! Over a real message bus, which belongs to the test alone.

use super::*;
use crate::fake::World;
use crate::fake_bus::{Shared, TestBus, serve, speak};
use doma_bus::types::JobState;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn link(bus: &TestBus) -> (Link, UnboundedReceiver<Signal>) {
    let (say, heard) = unbounded_channel();
    let link = Link::on(Some(bus.address().to_owned()), move |signal| {
        let _ = say.send(signal);
    });
    (link, heard)
}

async fn next(heard: &mut UnboundedReceiver<Signal>) -> Signal {
    let next = tokio::time::timeout(Duration::from_secs(20), heard.recv()).await;
    next.expect("a signal within 20 seconds").expect("a signal")
}

#[tokio::test]
async fn questions_and_answers_cross_the_bus() {
    let bus = TestBus::start();
    let world: Shared = Shared::new(World::studio());
    world.with(|world| world.signals.clear());
    let service = serve(Some(bus.address()), world.clone()).await.unwrap();
    let (link, mut heard) = link(&bus);

    // What crosses the bus is what the model would get from the world itself.
    let versions: Vec<String> = world.with(|world| {
        world
            .versions
            .iter()
            .map(|m| m.version.id.clone())
            .collect()
    });
    let calls = [
        Call::Status,
        Call::Setup,
        Call::Versions,
        Call::Compare(versions[3].clone()),
        Call::ChangesIn(versions[1].clone()),
        Call::DiffOf(versions[1].clone()),
        Call::Diff(vec!["id-appearance-wallpaper".into()]),
        Call::Incoming,
        Call::CheckRepository("git@example.org:ana/doma.git".into()),
        Call::AtRisk,
    ];
    for call in calls {
        let expected = world.with(|world| world.answer(&call));
        assert_eq!(link.ask(call.clone()).await, expected, "{call:?}");
    }

    // A job: its ID first, and everything it says.
    let Ok(Reply::Started(id)) = link.ask(Call::Push).await else {
        panic!("no job");
    };
    world.with(|world| while world.step() {});
    speak(&service, &world).await.unwrap();
    let mut last = None;
    while last != Some(JobState::Failed) {
        if let Signal::Job(job) = next(&mut heard).await {
            assert_eq!(job.id, id);
            last = Some(job.state);
        }
    }

    // A refusal keeps its name and its words.
    let commit = Call::Commit {
        message: "x".into(),
        changes: Vec::new(),
    };
    let failure = Failure::new(Code::NeedsChanges, "Get the changes first.");
    world.with(|world| world.refuse.push((commit.clone(), failure.clone())));
    assert_eq!(link.ask(commit).await, Err(failure));
    assert_eq!(
        link.ask(Call::Restart { anyway: true }).await,
        Ok(Reply::Nothing)
    );
    assert_eq!(
        world.with(|world| world.session.clone()),
        [Call::Restart { anyway: true }]
    );
}

#[tokio::test]
async fn a_service_that_comes_and_goes_is_noticed() {
    let bus = TestBus::start();
    let (link, mut heard) = link(&bus);
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));

    let world: Shared = Shared::new(World::new());
    let service = serve(Some(bus.address()), world).await.unwrap();
    assert_eq!(next(&mut heard).await, Signal::Here);
    assert!(link.ask(Call::Status).await.is_ok());

    // The session manager alone isn't the profile.
    service.release_name(doma_bus::SESSION.bus).await.unwrap();
    let Err(failure) = link.ask(Call::Restart { anyway: false }).await else {
        panic!("nobody was there");
    };
    assert_eq!(failure.code, Code::Failed);
    assert!(link.ask(Call::Status).await.is_ok());

    service.close().await.unwrap();
    assert_eq!(next(&mut heard).await, Signal::Gone);
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
}

#[tokio::test]
async fn without_a_bus_it_says_so_and_tries_again_when_asked() {
    let link = Link::on(Some("unix:path=/nonexistent/bus".into()), |_| {});
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
    assert_eq!(link.ask(Call::Status).await, Err(Failure::unavailable()));
}
