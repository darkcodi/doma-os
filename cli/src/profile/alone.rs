//! Without a profile service, the command is one itself: in CI, on a computer that doesn't run Doma, and for the folder of
//! another profile. It serves the real thing to itself over a pair of sockets, so there is one way to do everything.
//!
//! Without the helpers that run as root, only the files change: a folder to keep gets its rule, and nobody moves it. The
//! confirmation prompt isn't asked, because whoever runs this command can edit the files anyway.

use crate::error::{Error, Result};
use crate::paths;
use doma_profile_service::bus::{Interface, speak};
use doma_profile_service::places::Places;
use doma_profile_service::{Failure, Service};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        Error::new(failure.code.into_owned(), failure.text)
    }
}

/// Answers for the prompt that nobody could see.
struct Yes;

#[zbus::interface(name = "os.doma.Confirm1")]
impl Yes {
    async fn ask(&self, _ask: String) -> String {
        "yes".into()
    }
}

/// Serves the profile in this folder, and returns the other end of the line, too.
pub async fn serve(folder: PathBuf, usual: bool) -> Result<(Arc<Service>, zbus::Connection)> {
    if !usual {
        // The helpers know the folders of this computer by the owner's own profile. What another one keeps is none of
        // their business.
        // SAFETY: this program has a single thread until the service below starts to work.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent") };
    }
    let places = places(folder, usual)?;
    let (service, news) = Service::new(places);
    service.apart(|service| service.reload()).await?;
    let failed = |e: String| Error::failed(format!("The command can't talk to itself: {e}."));
    let (near, far) = std::os::unix::net::UnixStream::pair().map_err(|e| failed(e.to_string()))?;
    let interface = Interface {
        service: Arc::clone(&service),
    };
    let name = doma_bus::PROFILE;
    let theirs = zbus::connection::Builder::unix_stream(far)
        .server(zbus::Guid::generate())
        .p2p()
        .serve_at(name.path, interface);
    let ours = zbus::connection::Builder::unix_stream(near)
        .p2p()
        .serve_at(doma_bus::CONFIRM.path, Yes);
    let both = tokio::try_join!(theirs.build(), ours.build());
    let (theirs, ours) = both.map_err(|e| failed(e.to_string()))?;
    service.is_on(&theirs);
    let emitter = zbus::object_server::SignalEmitter::new(&theirs, name.path);
    let emitter = emitter.map_err(|e| failed(e.to_string()))?.into_owned();
    // Ends with the program.
    tokio::spawn(speak(Arc::clone(&service), emitter, news));
    Ok((service, ours))
}

/// The owner's own profile has its usual state. Every other one has a state of its own, so that what is known about one
/// never decides about the files of another.
fn places(profile: PathBuf, usual: bool) -> Result<Places> {
    let nowhere = PathBuf::from("/nonexistent");
    let mut places = Places {
        profile: paths::absolute(&profile)?,
        greeter: nowhere.clone(),
        ..Places::here()?
    };
    if usual {
        return Ok(places);
    }
    places.system = nowhere;
    let own = places.local();
    let name = places
        .profile
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let key = format!("{name}-{:016x}", paths::number_of(&places.profile));
    places.state = places.state.join("elsewhere").join(key);
    fs::create_dir_all(&places.state).map_err(Error::writing(&places.state))?;
    // Only another checkout of this repository can share an installation binding.
    // A standalone template has no installation of its own.
    if places.profile.join("doma.toml").is_file()
        && doma_profile::host_of(&places.profile).is_none()
        && let Ok(text) = fs::read_to_string(&own)
        && let Ok(mut local) = toml::from_str::<toml::Table>(&text)
    {
        local.remove("installation");
        fs::write(places.local(), local.to_string()).map_err(Error::writing(&places.local()))?;
        return Ok(places);
    }
    match fs::copy(&own, places.local()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::writing(&own)(e)),
        _ => Ok(places),
    }
}

/// Whether there is a profile in this folder.
pub fn has_profile(folder: &Path) -> bool {
    folder.join("doma.toml").exists() || folder.join("hosts").is_dir()
}
