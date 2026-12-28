//! What there is of Doma itself: newer versions, and others to choose from.
//!
//! The service that answers is the one behind `crate::ask`. They are here,
//! and go over a connection of their own.

use crate::ask::{Code, Failure};
use doma_bus::ProfileProxy;
use doma_bus::types::{BuildsAt, Updates};
use serde::de::DeserializeOwned;
use std::sync::Arc;
use tokio::sync::OnceCell;

/// A repository with Doma, and the branch whose commits matter.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// Empty for the official one.
    pub repository: String,
    /// Empty for the one that counts if nobody names one.
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The releases, branches and commits of a repository.
    At(Place),
    /// What the last look for newer versions found.
    Updates,
    /// Looks for newer versions.
    Look,
    /// Takes them into the profile.
    Update,
    /// Rebuild and activate the changed local source in one job.
    InstallFolder,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    At(BuildsAt),
    Updates(Updates),
    Job(String),
}

pub type Reply = Result<Answer, Failure>;

/// Who answers.
#[derive(Clone)]
pub enum Offers {
    /// Doma's service, connected once somebody asks.
    Service(Arc<OnceCell<ProfileProxy<'static>>>),
    #[cfg(any(test, feature = "fake"))]
    Fake(fake::StandIn),
}

impl Offers {
    /// On the owner's session bus.
    pub fn on_the_bus() -> Offers {
        Offers::Service(Arc::default())
    }

    pub async fn answer(self, ask: Ask) -> Reply {
        match self {
            Offers::Service(service) => {
                let connect = || async {
                    let bus = zbus::Connection::session().await?;
                    ProfileProxy::new(&bus).await
                };
                let profile = service.get_or_try_init(connect).await;
                answer_from(profile.map_err(failure)?, ask).await
            }
            #[cfg(any(test, feature = "fake"))]
            Offers::Fake(fake) => fake.answer(&ask),
        }
    }
}

async fn answer_from(profile: &ProfileProxy<'_>, ask: Ask) -> Reply {
    match ask {
        Ask::At(Place { repository, branch }) => {
            read(profile.builds_at(&repository, &branch).await).map(Answer::At)
        }
        Ask::Updates => read(profile.updates().await).map(Answer::Updates),
        Ask::Look => profile
            .look_for_updates()
            .await
            .map(Answer::Job)
            .map_err(failure),
        Ask::Update => profile.update().await.map(Answer::Job).map_err(failure),
        Ask::InstallFolder => profile
            .install_updates(Vec::new())
            .await
            .map(Answer::Job)
            .map_err(failure),
    }
}

fn read<T: DeserializeOwned>(answer: zbus::Result<String>) -> Result<T, Failure> {
    serde_json::from_str(&answer.map_err(failure)?).map_err(|e| {
        let text = format!("Doma’s service comes from another version of Doma: {e}.");
        Failure::new(Code::Failed, text)
    })
}

/// What an error on the bus means for the owner.
fn failure(error: zbus::Error) -> Failure {
    let (name, text) = match &error {
        zbus::Error::MethodError(name, text, _) => (name.to_string(), text.clone()),
        zbus::Error::FDO(error) => (
            zbus::DBusError::name(&**error).to_string(),
            Some(error.to_string()),
        ),
        _ => return Failure::gone(),
    };
    match name.rsplit('.').next().unwrap_or_default() {
        "UnknownMethod" | "UnknownInterface" => Failure::new(
            Code::Unknown,
            "Doma’s service comes from an older version that can’t do this yet. Sign in again.",
        ),
        "ServiceUnknown" | "NameHasNoOwner" | "NoReply" | "Disconnected" => Failure::gone(),
        kind => {
            let code = match kind {
                "NotFound" => Code::NotFound,
                _ => Code::Failed,
            };
            let text = text.filter(|text| !text.is_empty());
            let text = text.unwrap_or_else(|| format!("Doma’s service reported {name}."));
            Failure::new(code, text)
        }
    }
}

/// A stand-in for the service, for tests.
#[cfg(any(test, feature = "fake"))]
pub mod fake {
    pub use super::Ask;
    use super::{Answer, Place, Reply};
    use crate::ask::{Code, Failure};
    use doma_bus::types::{BuildAt, BuildsAt, Update, Updates};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone, Default)]
    pub struct Fake {
        /// `None` stands for an older service.
        pub updates: Option<Updates>,
        pub at: BTreeMap<Place, BuildsAt>,
        /// What every question about a repository leads to instead.
        pub refuse: Option<Failure>,
        /// Everything it was asked.
        pub asked: Vec<Ask>,
    }

    /// The first look at the owner's computer in the design.
    pub fn newer() -> Updates {
        Updates {
            checked: Some("2026-12-24T14:03:00+01:00".into()),
            list: vec![Update {
                name: "doma".into(),
                title: "Doma".into(),
                from: "1.0".into(),
                to: "1.0.1".into(),
                text: Some("Fixes the slider for the volume.".into()),
                download: Some(130_000_000),
                ..Update::default()
            }],
            download: Some(130_000_000),
            ..Updates::default()
        }
    }

    pub fn build(build: &str, title: &str, commit: &str, time: &str) -> BuildAt {
        BuildAt {
            build: build.into(),
            title: title.into(),
            commit: commit.repeat(40),
            time: Some(time.into()),
        }
    }

    impl Fake {
        pub fn answer(&mut self, ask: &Ask) -> Reply {
            self.asked.push(ask.clone());
            let old = || Failure::new(Code::Unknown, "Too old.");
            match ask {
                Ask::At(place) => match (&self.refuse, self.at.get(place)) {
                    (Some(failure), _) => Err(failure.clone()),
                    (None, Some(builds)) => Ok(Answer::At(builds.clone())),
                    (None, None) => Err(Failure::new(Code::NotFound, "There is no repository.")),
                },
                Ask::Updates => self.updates.clone().map(Answer::Updates).ok_or_else(old),
                Ask::Look => Ok(Answer::Job("look-1".into())),
                Ask::Update | Ask::InstallFolder => Ok(Answer::Job("update-1".into())),
            }
        }
    }

    /// The stand-in in the hands of a test, while the app asks it.
    #[derive(Clone, Default)]
    pub struct StandIn(Arc<Mutex<Fake>>);

    impl StandIn {
        pub fn new(fake: Fake) -> StandIn {
            StandIn(Arc::new(Mutex::new(fake)))
        }
        pub fn with<T>(&self, look: impl FnOnce(&mut Fake) -> T) -> T {
            look(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
        }
        pub fn answer(&self, ask: &Ask) -> Reply {
            self.with(|fake| fake.answer(ask))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    struct Service;

    /// Like the service of a Doma that can't list builds yet.
    #[zbus::interface(name = "os.doma.Profile1")]
    impl Service {
        fn updates(&self) -> String {
            serde_json::to_string(&fake::newer()).unwrap_or_default()
        }
        fn update(&self) -> Result<String, doma_bus::Error> {
            Err(doma_bus::Error::Unavailable(
                "Doma can’t find github.com.".into(),
            ))
        }
    }

    #[tokio::test]
    async fn an_older_service_answers_what_it_knows() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let guid = zbus::Guid::generate();
        let service = zbus::connection::Builder::unix_stream(theirs)
            .server(guid)
            .p2p()
            .serve_at(doma_bus::PROFILE.path, Service)
            .build();
        let us = zbus::connection::Builder::unix_stream(ours).p2p().build();
        let (_service, us) = tokio::try_join!(service, us).unwrap();
        let profile = ProfileProxy::new(&us).await.unwrap();
        let updates = answer_from(&profile, Ask::Updates).await;
        assert_eq!(updates, Ok(Answer::Updates(fake::newer())));
        let builds = answer_from(&profile, Ask::At(Place::default())).await;
        assert_eq!(builds.unwrap_err().code, Code::Unknown);
        let refused = answer_from(&profile, Ask::Update).await.unwrap_err();
        assert_eq!(refused.text, "Doma can’t find github.com.");
    }
}
