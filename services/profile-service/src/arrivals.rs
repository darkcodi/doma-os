//! **Get changes**: what the owner's other computers pushed (docs/ARCHITECTURE.md, "Getting changes from your other
//! computers").

use crate::builds::{self, Running, build_now, not_active, switch};
use crate::changes::{address, gather, look_now};
use crate::error::{Failure, Result};
use crate::included;
use crate::jobs::{Handle, Order};
use crate::others::place::{Content, Home, Placed};
use crate::others::{self, Here, secrets};
use crate::places::Places;
use crate::service::{News, Now, Service};
use doma_bus::types::{Answer, Incoming};
use doma_history::{FileChange, Outcome, Place, Repository};
use doma_secrets::Replace;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use zeroize::Zeroizing;

/// What getting the changes would do here, and the questions it has.
pub fn incoming(service: &Service) -> Result<Incoming> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    gather(&writer, &loaded)?;
    Ok(service
        .repository()?
        .incoming(&*others::key_holder(service))?)
}

/// Puts what the last look has found together with what is here. Returns the job.
pub async fn get_changes(service: &Arc<Service>, answers: &str) -> Result<String> {
    let answers: Vec<Answer> = match answers.trim() {
        "" => Vec::new(),
        answers => serde_json::from_str(answers)?,
    };
    let service = Arc::clone(service);
    let order = Order::new("get-changes", "Getting changes from your other computers");
    // The same answers twice are one click. Others wait for their turn and find nothing new.
    let order = order.about(serde_json::to_string(&answers)?);
    Ok(Arc::clone(&service.jobs).start(order, |job| async move {
        job.keeps_going(
            "Doma is putting the changes together, and that can't be stopped halfway.",
        )?;
        let version = service.apart(move |service| get(service, &answers)).await?;
        service.tell(News::Status);
        build_the_rest(&service).await;
        Ok(json!({"version": version}))
    }))
}

/// Returns the last version there is now.
fn get(service: &Arc<Service>, answers: &[Answer]) -> Result<Option<String>> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    gather(&writer, &loaded)?;
    let repository = service.repository()?;
    let got = match repository.get_changes(answers, &*others::key_holder(service))? {
        Outcome::Nothing => {
            let last = repository.versions(1)?.into_iter().next();
            return Ok(last.map(|version| version.id));
        }
        Outcome::Questions(questions) => {
            let about: Vec<&str> = questions.iter().map(|question| &*question.about).collect();
            return Err(Failure::new(
                "needs-answer",
                format!(
                    "This was changed on both computers: {}. Choose which one to keep. Nothing has changed yet.",
                    about.join(", ")
                ),
            ));
        }
        Outcome::Got(got) => got,
    };
    for note in &got.notes {
        tracing::info!("{note}");
    }
    writer.reload();
    let after = service.loaded()?;
    let computers = after.profile.computers();
    let here = Here {
        places: &service.places,
        profile: Some(&after.profile),
        setup: &after.setup,
        computer: &after.computer,
        computers: &computers,
        ssh_key: None,
    };
    let mut arrived = Vec::new();
    for file in &got.files {
        match receive(here, &repository, file) {
            Ok(true) if !file.encrypted => arrived.push(file.path.clone()),
            Ok(_) => {}
            // The version is here, and so is every other file. This one is still in the repository.
            Err(failure) => tracing::warn!("{} isn't here yet: {failure}", file.path),
        }
    }
    included::are_here(&service.places, arrived)?;
    included::open_secrets(here);
    Ok(Some(got.version))
}

/// Puts one file from another computer into the home folder. Returns whether it is at its own place now.
fn receive(here: Here, repository: &Repository, file: &FileChange) -> Result<bool> {
    let replace = matches!(file.place, Place::Put);
    let to = match &file.place {
        Place::Put => file.path.as_str(),
        Place::Beside(path) => path,
        Place::Leave | Place::LeftOut => return Ok(false),
    };
    if replace && file.encrypted {
        secrets::open(here)?
            .open_file(&here.places.home, to, Replace::Always)
            .map_err(secrets::failure)?;
        return Ok(true);
    }
    let gone = || Failure::not_found("Its content isn't in the repository.");
    let bytes = repository
        .read(&file.version, &file.stored)?
        .ok_or_else(gone)?;
    let bytes = match file.encrypted {
        true => secrets::open(here)?
            .decrypt(&file.stored, &bytes)
            .map_err(secrets::failure)?,
        false => Zeroizing::new(bytes),
    };
    // Whether it is a link or a program is known from the copy next to the profile.
    let copy = here.places.profile.join(&file.stored);
    let about = std::fs::symlink_metadata(&copy).ok();
    let is_link = about.as_ref().is_some_and(|about| about.is_symlink())
        || file.stored.contains("secrets/links/");
    let content = if is_link {
        use std::os::unix::ffi::OsStrExt;
        Content::Link(Path::new(std::ffi::OsStr::from_bytes(&bytes)))
    } else {
        use std::os::unix::fs::PermissionsExt;
        let program = about.is_some_and(|about| about.permissions().mode() & 0o100 != 0);
        Content::Bytes {
            bytes: &bytes,
            mode: match (file.encrypted, program) {
                (true, _) => 0o600,
                (false, true) => 0o755,
                (false, false) => 0o644,
            },
        }
    };
    if replace {
        put(here.places, to, content)
    } else {
        Home::open(&here.places.home)?.put(to, content, "from your other computer")?;
        Ok(false)
    }
}

/// Writes a file in one step, in place of an older version of it.
fn put(places: &Places, path: &str, content: Content) -> Result<bool> {
    let home = Home::open(&places.home)?;
    if !home.has(path) {
        return match home.put(path, content, "from your other computer")? {
            Placed::There | Placed::Same => Ok(true),
            Placed::Beside(_) => Ok(false),
            Placed::InTheWay => Err(in_the_way(path)),
        };
    }
    // First under another name in the same folder, so that there is the old one or the new one, and never a part.
    let (folder, name) = path.rsplit_once('/').unwrap_or(("~", path));
    let draft = format!("{folder}/.doma-{}-{name}", std::process::id());
    let _ = std::fs::remove_file(places.at_home(&draft));
    match home.put(&draft, content, "new")? {
        Placed::InTheWay => Err(in_the_way(path)),
        _ => {
            let (draft, place) = (places.at_home(&draft), places.at_home(path));
            std::fs::rename(&draft, &place).map_err(|error| {
                let _ = std::fs::remove_file(&draft);
                Failure::io(&place)(error)
            })?;
            Ok(true)
        }
    }
}

fn in_the_way(path: &str) -> Failure {
    Failure::refused(format!(
        "A folder on the way to {path} is a link or a file here, so Doma doesn't write there."
    ))
}

/// Builds what arrived and isn't active, where there is a helper that can. It then waits in the tray.
async fn build_the_rest(service: &Arc<Service>) {
    let needed = service
        .apart(|service| Ok(!not_active(&service.places, &*service.loaded()?)?.is_empty()))
        .await;
    let helper = service.helper(doma_bus::ACTIVATION).await;
    if matches!((needed, helper), (Ok(true), Ok(Some(_))))
        && let Err(failure) = builds::build(service).await
    {
        tracing::warn!("What arrived can't be built: {failure}");
    }
}

// Without a click.

/// Looks for versions of other computers at sign-in and whenever the computer wakes up. If it has no network then, as
/// soon as it does. Never ends.
pub async fn follow(service: Arc<Service>) {
    let mut missed = look_quietly(&service).await;
    let Some(bus) = service.system_bus().await.cloned() else {
        return;
    };
    let streams = tokio::try_join!(
        signals(&bus, "org.freedesktop.login1", "Manager", "PrepareForSleep"),
        signals(&bus, "org.freedesktop.NetworkManager", "", "StateChanged"),
    );
    let (mut sleeps, mut networks) = match streams {
        Ok(streams) => streams,
        Err(error) => {
            tracing::warn!("Nobody says when the computer wakes up: {error}");
            return;
        }
    };
    loop {
        tokio::select! {
            Some(Ok(message)) = sleeps.next() => {
                if message.body().deserialize::<bool>().is_ok_and(|begins| !begins) {
                    missed = look_quietly(&service).await;
                }
            }
            Some(Ok(message)) = networks.next() => {
                // The number for a connection that reaches the internet.
                if missed && message.body().deserialize::<u32>().is_ok_and(|state| state == 70) {
                    missed = look_quietly(&service).await;
                }
            }
            else => return,
        }
    }
}

/// What a service of the system says with one of its signals.
async fn signals(
    bus: &zbus::Connection,
    name: &'static str,
    part: &str,
    signal: &'static str,
) -> zbus::Result<zbus::MessageStream> {
    let interface = match part {
        "" => name.to_owned(),
        part => format!("{name}.{part}"),
    };
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(name)
        .interface(interface)
        .member(signal)
        .build()?;
    zbus::MessageStream::for_match_rule(rule, bus, None).await
}

/// Nobody asked, so nobody is told if the repository can't be reached. Returns whether it couldn't.
async fn look_quietly(service: &Arc<Service>) -> bool {
    let (address, automatic) = match service.now() {
        Now::Good(loaded) => (address(&loaded).is_ok(), loaded.setup.changes.automatic),
        _ => return false,
    };
    if !address {
        return false;
    }
    match look_now(service, &Handle::nobodys(&service.jobs)).await {
        Ok(found) => {
            if found > 0 && automatic {
                let order = Order::new("get-changes", "Getting changes from your other computers");
                let others = Arc::clone(service);
                service
                    .jobs
                    .start(order.about("automatic"), |job| async move {
                        without_a_click(&others, &job).await
                    });
            }
            false
        }
        Err(failure) => {
            tracing::info!("Doma didn't look for new versions: {failure}");
            failure.code == "not-reachable"
        }
    }
}

/// The owner has turned this on for this computer. It stops where only the owner can decide.
async fn without_a_click(service: &Arc<Service>, job: &Handle) -> Result<Value> {
    if service.apart(|service| service.visiting()).await?.is_some() {
        return Ok(Value::Null);
    }
    let version = match service.apart(|service| get(service, &[])).await {
        Ok(version) => version,
        // They wait in the tray.
        Err(failure) if failure.code == "needs-answer" => return Ok(Value::Null),
        Err(failure) => return Err(failure),
    };
    service.tell(News::Status);
    let result = json!({"version": version});
    let needed = service
        .apart(|service| Ok(!not_active(&service.places, &*service.loaded()?)?.is_empty()))
        .await?;
    if !needed || service.helper(doma_bus::ACTIVATION).await?.is_none() {
        return Ok(result);
    }
    let (wanted, prepared) = build_now(service, job, None).await?;
    service.tell(News::Status);
    if prepared.needs_restart {
        return Ok(result);
    }
    job.keeps_going("Doma is switching to the new version, and that can't be stopped halfway.")?;
    let present = service
        .apart(|service| {
            let places = &service.places;
            Ok(Running::of(places, &places.profile, &*service.loaded()?))
        })
        .await?;
    let built = Running {
        setup: wanted.snapshot.setup.clone(),
        ..present.clone()
    };
    // Somebody may have changed something while this was built. That waits for a click of its own.
    if built.leads_to(&present) {
        switch(service, &prepared, &wanted.key, present).await?;
    }
    Ok(result)
}
