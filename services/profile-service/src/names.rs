//! What the versions in the menu before the start are called: the same as in History.
//!
//! A commit has a name, and the menu has systems. Which system a version leads to is worked out as for the timeline. If
//! several versions in a row lead to the same one, because only the wallpaper has changed for instance, it has the name of the
//! first of them: that is the one that made it. A system that was never committed has none, and is called *Version 12*.
//!
//! The activation helper writes the list, because this program can't. Nothing happens at rest: a commit and a switch are the
//! only things that can bring a new name.

use crate::builds;
use crate::error::Result;
use crate::service::{Now, Service};
use crate::visits;
use doma_bus::ActivationProxy;
use doma_bus::types::Generation;
use std::collections::BTreeMap;
use std::sync::Arc;

/// By the number of the generation.
type Names = BTreeMap<u64, String>;

/// Never ends.
pub async fn follow(service: Arc<Service>) {
    // The first time ever, the versions from before get their names, too.
    if service.places.state.join(SAID).exists() {
        service.names_matter.notified().await;
    }
    loop {
        if let Err(failure) = say(&service).await {
            // An older helper doesn't know what this is about. The menu then has numbers.
            tracing::info!("The menu before the start doesn't get the names: {failure}");
        }
        service.names_matter.notified().await;
    }
}

/// What the helper has been told last.
const SAID: &str = "names.json";

async fn say(service: &Arc<Service>) -> Result<()> {
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Ok(());
    };
    let helper = ActivationProxy::new(&bus).await?;
    let generations: Vec<Generation> = serde_json::from_str(&helper.generations().await?)?;
    let look = move |service: &Arc<Service>| {
        let names = names(service, &generations)?;
        let said = service
            .places
            .read_own(&service.places.state.join(SAID))
            .unwrap_or_default();
        let new = serde_json::from_slice::<Names>(&said).ok().as_ref() != Some(&names);
        Ok(new.then_some(names))
    };
    let Some(names) = service.apart(look).await? else {
        return Ok(());
    };
    let list: Vec<(u64, &str)> = names
        .iter()
        .map(|(number, name)| (*number, &**name))
        .collect();
    helper.name_versions(&list).await?;
    service
        .apart(move |service| {
            service.places.write_own(
                &service.places.state.join(SAID),
                &serde_json::to_vec(&names)?,
            )
        })
        .await
}

fn names(service: &Service, generations: &[Generation]) -> Result<Names> {
    let mut names = Names::new();
    let Now::Good(loaded) = service.now() else {
        return Ok(names);
    };
    let present = builds::present_keys(service, &loaded)?;
    let systems = builds::systems(&service.places);
    // The running system may have been built elsewhere, as by the installer.
    let runs = builds::not_active(&service.places, &loaded)?.is_empty();
    // The newest first, so the first one that has led to a system has the last word.
    for version in service.repository()?.versions(visits::LOOKED_AT as u32)? {
        let keys = visits::leads_of(service, &version.id, &present).map(|leads| leads.keys);
        let ready = keys.as_ref().and_then(|keys| keys.find(&systems));
        let ready = ready.map(|(_, ready)| ready);
        let present = runs
            && keys
                .as_ref()
                .is_some_and(|keys| keys.is_same(&present, &service.places));
        for generation in generations {
            let built = ready.is_some_and(|ready| {
                generation.snapshot.as_ref() == Some(&ready.snapshot)
                    || ready.system.as_os_str() == generation.system.as_str()
            });
            let same = built || (present && generation.current);
            if same && !version.local {
                names.insert(
                    generation.number,
                    visits::first_line(&version.message).into(),
                );
            }
        }
    }
    Ok(names)
}
