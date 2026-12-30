//! The key that opens the repository of the owner's profile. It has to be in a file, because the profile service pushes and looks for changes
//! while nobody is there who could allow it.

use doma_bus::ProfileProxy;
use doma_bus::types::{GitState, Repository};
use serde::de::DeserializeOwned;
use std::path::Path;

/// Before this file moves into Doma Keys: if the owner has chosen it for that repository, Doma goes back to its own key, `~/.ssh/doma_ed25519`.
/// `Err` if that one doesn't open the repository yet. Then nothing has changed.
pub fn set_back(home: &Path, file: &Path) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        // Without a session there is no profile service either.
        let Ok(bus) = zbus::Connection::session().await else {
            return Ok(());
        };
        go_back(&bus, home, file).await
    })
}

async fn go_back(bus: &zbus::Connection, home: &Path, file: &Path) -> Result<(), String> {
    let odd = |error: &dyn std::fmt::Display| {
        format!("Doma can't find out whether your profile needs this key: {error}.")
    };
    let profile = ProfileProxy::new(bus).await.map_err(|error| odd(&error))?;
    let state = match profile.git_state().await {
        Err(zbus::Error::MethodError(name, ..))
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" =>
        {
            return Ok(());
        }
        state => state.map_err(|error| odd(&error))?,
    };
    let state: GitState = read(&state).map_err(|error| odd(&error))?;
    let Some(key) = state.key.filter(|key| !key.made_by_doma) else {
        return Ok(());
    };
    let chosen = match key.path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => key.path.clone().into(),
    };
    if chosen != file {
        return Ok(());
    }
    let setup = profile.setup().await.map_err(|error| odd(&error))?;
    let setup: serde_json::Value = read(&setup).map_err(|error| odd(&error))?;
    let change = |error: zbus::Error| format!("Doma can't go back to its own key: {error}.");
    profile.choose_git_key("").await.map_err(change)?;
    let works = async {
        // Makes it, if this computer has none yet.
        profile.git_key().await.map_err(|error| error.to_string())?;
        let Some(address) = setup["git"]["private"].as_str() else {
            return Ok(());
        };
        let found = profile.check_repository(address).await;
        let found: Repository = read(&found.map_err(|error| error.to_string())?)?;
        match found.reachable {
            true => Ok(()),
            false => Err(found.error.unwrap_or_default()),
        }
    };
    if let Err(why) = works.await {
        profile.choose_git_key(&key.path).await.map_err(change)?;
        return Err(format!(
            "This key opens the repository of your profile, and Doma needs it there when nobody is at the computer. First let Doma use a \
             key of its own: in Control Panel, Git, click \"Use the one Doma made\", and add that one to your account. {why}"
        ));
    }
    Ok(())
}

fn read<T: DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|error| error.to_string())
}
