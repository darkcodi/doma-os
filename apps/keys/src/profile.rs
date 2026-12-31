//! What the profile of this computer has to do with the 24 words: there is one paper for everything, so the words of Doma Keys also open the
//! passwords and encrypted files of the profile. And the address of the repository in which all of it is.

use doma_bus::ProfileProxy;
use doma_bus::types::{Access, Secrets};
use doma_guard::proof::{Bus, SOCKET};
use doma_secrets::RecoveryKey;
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const PATIENCE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Own {
    /// The mark of the recovery key that it has, `7C429B16D830`.
    pub mark: Option<String>,
    /// There is a recovery key, and this computer can't read what it opens yet.
    pub is_closed: bool,
    /// Of the owner's repository.
    pub address: Option<String>,
}

/// What came of handing the words over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Took {
    /// It had them already.
    Same,
    /// It had none.
    First,
    /// It had others. They open only earlier versions now.
    Another,
    /// They have let this computer in.
    LetIn,
}

/// Everything in here may wait, so call it from a thread of its own.
pub trait Profile: Send + Sync {
    fn read(&self) -> Result<Own, String>;
    fn take(&self, words: &str) -> Result<Took, String>;
}

thread_local! {
    static OTHER: RefCell<Option<Arc<dyn Profile>>> = const { RefCell::new(None) };
}

/// From now on, this thread has another profile. For tests.
pub fn is(profile: Arc<dyn Profile>) {
    OTHER.set(Some(profile));
}

pub(crate) fn profile() -> Arc<dyn Profile> {
    OTHER
        .with_borrow(Clone::clone)
        .unwrap_or_else(|| Arc::new(Here::default()))
}

/// The real one, over the message bus of the session.
struct Here {
    /// Another bus, in a test.
    bus: Option<String>,
    /// Where the guard hears which connections are those of this window.
    guard: PathBuf,
}

impl Default for Here {
    fn default() -> Here {
        Here {
            bus: None,
            guard: SOCKET.into(),
        }
    }
}

fn sentence(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) => why,
        error => {
            tracing::warn!("the profile service: {error}");
            "The part of Doma that has your profile doesn't answer.".into()
        }
    }
}

/// Only where the profile service hears them goes over the bus. Every program that listens there gets a copy of each open file.
fn aside(words: Zeroizing<String>) -> zbus::Result<zbus::OwnedFd> {
    let is_it = |pid| doma_who::is_fellow_service(pid, "doma-profile-service");
    let place = doma_keys::aside::offer(words, is_it)?;
    let (reader, mut writer) = std::io::pipe()?;
    writer.write_all(place.as_bytes())?;
    Ok(std::os::fd::OwnedFd::from(reader).into())
}

impl Here {
    fn on_the_bus<T, W>(&self, work: impl FnOnce(ProfileProxy<'static>) -> W) -> Result<T, String>
    where
        W: Future<Output = zbus::Result<T>>,
    {
        let failed = |error: std::io::Error| error.to_string();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        runtime.map_err(failed)?.block_on(async {
            let asked = async {
                let bus = match &self.bus {
                    None => zbus::Connection::session().await?,
                    Some(address) => {
                        let bus = zbus::connection::Builder::address(address.as_str());
                        bus.build().await?
                    }
                };
                work(ProfileProxy::new(&bus).await?).await
            };
            match tokio::time::timeout(PATIENCE, asked).await {
                Ok(done) => done.map_err(sentence),
                Err(_) => Err("The part of Doma that has your profile doesn't answer.".into()),
            }
        })
    }
}

fn is_closed(access: &str) -> bool {
    let access = serde_json::from_str::<Access>(access);
    matches!(access, Ok(Access::Asking { .. } | Access::NotAllowed))
}

impl Profile for Here {
    fn read(&self) -> Result<Own, String> {
        let (access, secrets, setup) = self.on_the_bus(|profile| async move {
            let (access, secrets) = (profile.access().await?, profile.secrets().await?);
            // A profile that is broken right now has no address, and the words count all the same.
            Ok((access, secrets, profile.setup().await.unwrap_or_default()))
        })?;
        let secrets: Secrets = serde_json::from_str(&secrets).unwrap_or_default();
        let setup: Option<doma_profile::Setup> = serde_json::from_str(&setup).ok();
        Ok(Own {
            is_closed: is_closed(&access),
            mark: secrets.recovery_id,
            address: setup.and_then(|setup| setup.git.private),
        })
    }

    fn take(&self, words: &str) -> Result<Took, String> {
        let own = self.read()?;
        let typed = RecoveryKey::parse(words).map_err(|error| error.to_string())?;
        let took = match own {
            Own {
                is_closed: true, ..
            } => Took::LetIn,
            Own { mark: None, .. } => Took::First,
            Own { mark, .. } if mark.as_deref() == Some(&typed.id()) => return Ok(Took::Same),
            _ => Took::Another,
        };
        let words = Zeroizing::new(typed.words().to_string());
        self.on_the_bus(|profile| async move {
            // This window can't be looked into, so only the guard can say to the profile service that it is Doma's own. Otherwise that would ask
            // the owner about a program that nobody knows.
            let bus = profile.inner().connection();
            doma_guard::prove_at(&self.guard, bus, Bus::Session).await;
            match took {
                Took::LetIn => profile.recover(aside(words)?.into()).await,
                _ => profile.set_recovery_key(aside(words)?.into()).await,
            }
        })?;
        Ok(took)
    }
}

#[cfg(test)]
mod tests;
