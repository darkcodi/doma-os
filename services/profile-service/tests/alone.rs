//! A `doma` command that works without the service: nobody follows what the profile wants, so only **Build** gets the apps.
//!
//! One test for one process, because these places are named by variables.

mod common;

use common::{Computer, PROFILE, in_time};
use doma_bus::types::{Job, JobState, PendingState};
use doma_profile::{Change, Computers};
use doma_profile_service::own::{self, Agreed};
use doma_profile_service::places::Places;
use doma_profile_service::service::{News, Service};
use doma_profile_service::{builds, changes};

#[tokio::test]
async fn build_gets_the_apps_and_nothing_else_does() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", PROFILE);
    computer.commit_by_hand();
    // What is there from the start is there.
    computer.start().await;
    computer.stop().await;
    // SAFETY: This is the only test in this process, and nobody else reads them at the moment.
    unsafe {
        std::env::set_var("DOMA_SCREEN", "test");
        std::env::set_var("DOMA_STORE", computer.outside("store"));
        std::env::set_var("DOMA_NIX", computer.nix("nix"));
    }
    let places = Places {
        home: computer.home(""),
        profile: computer.home(".config/doma"),
        state: computer.home(".local/state/doma"),
        system: computer.outside("system"),
        about: computer.outside("system.json"),
        greeter: computer.outside("greeter"),
        firefox: None,
        programs: computer.outside("programs"),
        apps: computer.outside("apps/amber"),
        profiles: computer.outside("profiles"),
        firmware: computer.outside("efivars"),
    };
    let (service, mut news) = Service::new(places);
    service.reload().unwrap();
    let add = Change::AddApp {
        app: "krita".into(),
        computers: Computers::All,
    };
    own::change(&service, &[add], &Agreed::ToAll).unwrap();
    let status = in_time(changes::status(&service)).await.unwrap();
    assert_eq!(status.pending[0].state, PendingState::Waiting);
    assert_eq!(computer.apps(), ["firefox"]);

    let job = in_time(builds::build(&service)).await.unwrap();
    let end: Job = in_time(async {
        loop {
            if let Some(News::Job(said)) = news.recv().await
                && said.id == job
                && said.state != JobState::Running
            {
                return *said;
            }
        }
    })
    .await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(computer.apps(), ["firefox", "krita"]);
}
