//! **Get changes**: what is new in the repository (docs/ARCHITECTURE.md, "Getting changes from your
//! repository").

use crate::apps::{self, Exactly};
use crate::builds::{self, Next, Running, build_present, not_active, switch};
use crate::caller::Caller;
use crate::changes::{address, gather, look_now};
use crate::error::{Failure, Result};
use crate::included::{self, Seen, Waiting};
use crate::jobs::{Handle, Order};
use crate::others::place::{Content, Home, Placed};
use crate::others::{self, Here, secrets};
use crate::places::Places;
use crate::service::{News, Now, Service, Writer};
use crate::sets;
use doma_bus::types::{Answer, Incoming};
use doma_history::{ANSWERS_KEY, FileChange, Outcome, Place, Repository};
use doma_profile::Difference;
use doma_secrets::Replace;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use zeroize::Zeroizing;

/// What getting the changes would do here, and the questions it has.
pub fn incoming(service: &Service) -> Result<Incoming> {
    with_answers(service, &[])
}

fn with_answers(service: &Service, answers: &[Answer]) -> Result<Incoming> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    gather(&writer, &loaded)?;
    let repository = service.repository()?;
    Ok(repository.incoming_with(answers, &*others::key_holder(service))?)
}

/// Puts what the last look has found together with what is here. Returns the job.
pub async fn get_changes(service: &Arc<Service>, caller: &Caller, answers: &str) -> Result<String> {
    let answers: Vec<Answer> = match answers.trim() {
        "" => Vec::new(),
        answers => serde_json::from_str(answers)?,
    };
    let mut agreed = None;
    if !caller.is_trusted(&service.places).await {
        // If nobody can say what would arrive, nothing does, and the job says why.
        let its = answers.clone();
        let known = service.apart(move |service| Ok(with_answers(service, &its).ok()));
        let coming = known.await?.map(|incoming| incoming.differences);
        let coming = coming.unwrap_or_default();
        let more: Vec<Difference> = coming
            .iter()
            .filter(|one| allows_more(one))
            .cloned()
            .collect();
        let mut asks = apps::at_once(&service.places, coming);
        let wants = match more.is_empty() {
            true => apps::in_the_question(&asks),
            false => "let apps do more than now".into(),
        };
        asks.extend(more.iter().cloned());
        if !asks.is_empty() {
            caller.confirm(&service.places, &wants, asks).await?;
        }
        agreed = Some(more);
    }
    let service = Arc::clone(service);
    let order = Order::new("get-changes", "Getting changes from your repository");
    // The same answers twice are one click. Others wait for their turn and find nothing new.
    let order = order.about(serde_json::to_string(&answers)?);
    Ok(Arc::clone(&service.jobs).start(order, |job| async move {
        job.keeps_going(
            "Doma is putting the changes together, and that can't be stopped halfway.",
        )?;
        let result = service
            .apart(move |service| get(service, &answers, agreed.as_deref()))
            .await?;
        service.tell(News::Status);
        build_the_rest(&service).await;
        Ok(result)
    }))
}

/// Whether an app of this computer could do more afterwards. That counts at once, and no **Activate** comes later that would ask.
fn allows_more(change: &Difference) -> bool {
    change.sensitive && change.key.starts_with(ANSWERS_KEY)
}

/// Returns the job's result: `version`, the last one there is now, and `notes`, what the owner should know about it.
///
/// `agreed`: whatever lets an app do more and isn't among these waits for a click in **Your changes**. `None`: this is that click.
fn get(service: &Arc<Service>, answers: &[Answer], agreed: Option<&[Difference]>) -> Result<Value> {
    let writer = service.write()?;
    let loaded = writer.loaded()?;
    gather(&writer, &loaded)?;
    let repository = service.repository()?;
    let holder = others::key_holder(service);
    if let Some(agreed) = agreed {
        let coming = repository.incoming_with(answers, &*holder)?.differences;
        if coming
            .iter()
            .any(|one| allows_more(one) && !agreed.contains(one))
        {
            return Err(Failure::new(
                "needs-answer",
                "An app would be allowed more than now. Get the changes in Your changes. Nothing has changed yet.",
            ));
        }
    }
    let (version, mut notes) = match repository.get_changes(answers, &*holder)? {
        Outcome::Nothing => {
            let last = repository.versions(1)?.into_iter().next();
            (last.map(|version| version.id), Vec::new())
        }
        Outcome::Questions(questions) => {
            let about: Vec<&str> = questions.iter().map(|question| &*question.about).collect();
            return Err(Failure::new(
                "needs-answer",
                format!(
                    "This was changed here and in your repository: {}. Choose which one to keep. Nothing has changed yet.",
                    about.join(", ")
                ),
            ));
        }
        Outcome::Got(got) => (Some(got.version), got.notes),
    };
    // Before anything that can fail. A newer Doma may have made these versions.
    let (seen, _) = bring_in(&writer)?;
    writer.reload();
    if let Err(failure) = crate::answers::settle_after_a_click(&writer) {
        tracing::warn!("Not every app may do yet what your repository says: {failure}");
    }
    service.protected.after_a_click();
    let after = service.loaded()?;
    let computers = after.profile.computers();
    included::open_secrets(Here {
        places: &service.places,
        profile: Some(&after.profile),
        setup: &after.setup,
        computer: &after.computer,
        computers: &computers,
        ssh_key: None,
    });
    notes.extend(not_here_yet(&seen));
    for note in &notes {
        tracing::info!("{note}");
    }
    Ok(json!({"version": version, "notes": notes}))
}

/// Says which files from the repository can't be written here, if there are any.
pub fn not_here_yet(seen: &Seen) -> Option<String> {
    let (path, first) = seen.waiting.first_key_value()?;
    let which = match seen.waiting.len() {
        1 => format!("{path} from your repository isn't here yet."),
        more => format!("{more} files from your repository aren't here yet, such as {path}."),
    };
    let says = |words: &[&str]| words.iter().any(|words| first.why.contains(words));
    let why = if says(&["Permission denied", "Read-only file system"]) {
        "Doma isn't allowed to write there."
    } else if says(&["No space left", "Disk quota exceeded"]) {
        "The disk is full."
    } else {
        &first.why
    };
    Some(format!(
        "{which} {why} Doma tries again whenever it looks at your changes."
    ))
}

/// Writes the files into the home folder that **Get changes** has brought and that aren't there yet: right afterwards,
/// when the service starts, and before every look at the home folder. So it goes on after a crash, and as soon as there is
/// room again on a full disk. Returns what is known about files now, and whether anything is different.
///
/// What can't be written waits in [`Seen::waiting`].
pub fn bring_in(writer: &Writer) -> Result<(Seen, bool)> {
    let service = writer.service;
    let places = &service.places;
    if !places.profile.join(".git").exists() || service.visiting()?.is_some() {
        return Ok((Seen::read(places), false));
    }
    let repository = service.repository()?;
    // Those whose older file is still in their place. `Repository::arrived` isn't needed for them: the repository sees
    // for itself that there is another file now.
    let arriving = repository.arriving()?;
    let mut seen = Seen::read(places);
    if arriving.is_empty() && seen.waiting.is_empty() {
        return Ok((seen, false));
    }
    let before = seen.clone();
    // The owner has changed the older file since the last try. Nobody has asked them which one they want, so theirs
    // stays, and the other one goes beside it.
    let late = std::mem::take(&mut seen.waiting).into_values();
    let late = late
        .map(|waiting| waiting.change)
        .filter(|late| !arriving.iter().any(|file| file.path == late.path))
        .map(|late| FileChange {
            place: match late.place {
                Place::Put => Place::Beside(late.path.clone()),
                place => place,
            },
            ..late
        });
    let mut wrote = false;
    for change in late.chain(arriving.iter().cloned()) {
        match receive(places, &repository, &change) {
            Ok(at_its_place) => {
                wrote = true;
                if at_its_place && !change.encrypted {
                    seen.is_here(&change.path);
                }
            }
            // The version is here, and so is every other file. This one is still in the repository.
            Err(failure) => {
                let waiting = Waiting {
                    why: failure.text,
                    change,
                };
                if before.waiting.get(&waiting.change.path) != Some(&waiting) {
                    tracing::warn!("{} isn't here yet: {}", waiting.change.path, waiting.why);
                }
                seen.waiting.insert(waiting.change.path.clone(), waiting);
            }
        }
    }
    if seen != before
        && let Err(failure) = seen.write(places)
    {
        // On a full disk, too. The repository has a note of its own.
        tracing::warn!("{failure}");
    }
    let news = wrote || seen.waiting != before.waiting;
    Ok((seen, news))
}

/// Puts encrypted files into the home folder that came while this computer couldn't read them. They are encrypted for it
/// by now, and only in the folder of the repository: the version they came with still can't be read here.
pub fn open_waiting(places: &Places, arriving: &[FileChange]) -> Result<()> {
    let mut seen = Seen::read(places);
    let secrets = secrets::open_at(places)?;
    for file in arriving {
        if !file.encrypted || file.place != Place::Put {
            continue;
        }
        match secrets.open_file(&places.home, &file.path, Replace::Always) {
            Ok(_) => {
                crate::written::note(&file.path);
                seen.waiting.remove(&file.path);
            }
            Err(error) => tracing::warn!("{} isn't here yet: {error}", file.path),
        }
    }
    seen.write(places)
}

/// Puts one file from another computer into the home folder. Returns whether it is at its own place now.
fn receive(places: &Places, repository: &Repository, file: &FileChange) -> Result<bool> {
    let replace = matches!(file.place, Place::Put);
    let to = match &file.place {
        Place::Put => file.path.as_str(),
        Place::Beside(path) => path,
        Place::Leave | Place::LeftOut => return Ok(false),
    };
    if replace && file.encrypted {
        secrets::open_at(places)?
            .open_file(&places.home, to, Replace::Always)
            .map_err(secrets::failure)?;
        crate::written::note(to);
        return Ok(true);
    }
    let gone = || Failure::not_found("Its content isn't in the repository.");
    let bytes = repository
        .read(&file.version, &file.stored)?
        .ok_or_else(gone)?;
    let bytes = match file.encrypted {
        true => secrets::open_at(places)?
            .decrypt(&file.stored, &bytes)
            .map_err(secrets::failure)?,
        false => Zeroizing::new(bytes),
    };
    // Whether it is a link or a program is known from the copy next to the profile.
    let copy = places.active().join(&file.stored);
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
        return put(places, to, content);
    }
    match Home::open(&places.home)?.put(to, content, "from your repository")? {
        Placed::InTheWay => Err(in_the_way(to)),
        placed => Ok(to == file.path && matches!(placed, Placed::There | Placed::Same)),
    }
}

/// Writes a file into the home folder as its copy in the repository is now, in place of what is there.
pub fn back_in_place(places: &Places, path: &str, stored: &str) -> Result<()> {
    let of_one = stored
        .strip_prefix("hosts/")
        .and_then(|rest| rest.split_once('/'));
    if of_one
        .map_or(stored, |(_, rest)| rest)
        .starts_with("secrets/")
    {
        secrets::open_at(places)?
            .open_file(&places.home, path, Replace::Always)
            .map_err(secrets::failure)?;
        crate::written::note(path);
        return Ok(());
    }
    let copy = places.active().join(stored);
    let about = std::fs::symlink_metadata(&copy).map_err(Failure::io(&copy))?;
    if about.is_symlink() {
        let to = std::fs::read_link(&copy).map_err(Failure::io(&copy))?;
        put(places, path, Content::Link(&to))?;
    } else {
        put(places, path, Content::File(&copy))?;
    }
    Ok(())
}

/// Writes a file in one step, in place of an older version of it.
fn put(places: &Places, path: &str, content: Content) -> Result<bool> {
    let home = Home::open(&places.home)?;
    if !home.has(path) {
        return match home.put(path, content, "from your repository")? {
            Placed::There | Placed::Same => Ok(true),
            Placed::Beside(_) => Ok(false),
            Placed::InTheWay => Err(in_the_way(path)),
        };
    }
    // First under another name in the same folder, so that there is the old one or the new one, and never a part.
    let (folder, name) = path.rsplit_once('/').unwrap_or(("~", path));
    // It has the same name every time, so that nothing stays behind for good if this is interrupted.
    let draft = format!("{folder}/.doma-arriving-{name}");
    let _ = std::fs::remove_file(places.at_home(&draft));
    match home.put(&draft, content, "new")? {
        Placed::InTheWay => Err(in_the_way(path)),
        _ => {
            let (draft, place) = (places.at_home(&draft), places.at_home(path));
            std::fs::rename(&draft, &place).map_err(|error| {
                let _ = std::fs::remove_file(&draft);
                Failure::io(&place)(error)
            })?;
            crate::written::note(path);
            Ok(true)
        }
    }
}

fn in_the_way(path: &str) -> Failure {
    Failure::refused(format!(
        "A folder on the way to {path} is a link or a file here, so Doma doesn't write there."
    ))
}

/// Builds what arrived and isn't active, where there is a helper that can. It then waits in Your changes.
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
        sleeps(&bus),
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
                    apps::network_changed(&service).await;
                    service.automatic.retry();
                    service.carrier.woke_up();
                }
            }
            Some(Ok(message)) = networks.next() => {
                // The number for a connection that reaches the internet.
                if message.body().deserialize::<u32>().is_ok_and(|state| state == 70) {
                    if missed {
                        missed = look_quietly(&service).await;
                    }
                    apps::network_changed(&service).await;
                    service.automatic.retry();
                    service.carrier.retry();
                }
            }
            else => return,
        }
    }
}

/// Says `true` before the computer goes to sleep, and `false` once it is awake again.
pub async fn sleeps(bus: &zbus::Connection) -> zbus::Result<zbus::MessageStream> {
    signals(bus, "org.freedesktop.login1", "Manager", "PrepareForSleep").await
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
    if service.is_metered().await {
        // It waits for another network.
        return true;
    }
    match look_now(service, &Handle::nobodys(&service.jobs)).await {
        Ok(found) => {
            if found > 0 && automatic {
                let order = Order::new("get-changes", "Getting changes from your repository");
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
    let result = match service.apart(|service| get(service, &[], Some(&[]))).await {
        Ok(result) => result,
        // They wait in Your changes.
        Err(failure) if failure.code == "needs-answer" => return Ok(Value::Null),
        Err(failure) => return Err(failure),
    };
    service.tell(News::Status);
    let needed = service
        .apart(|service| Ok(!not_active(&service.places, &*service.loaded()?)?.is_empty()))
        .await?;
    if !needed || service.helper(doma_bus::ACTIVATION).await?.is_none() {
        return Ok(result);
    }
    crate::others::updates::pin_build(service, job).await?;
    let (wanted, prepared) = build_present(service, job, None).await?;
    if prepared.needs_restart {
        return Ok(result);
    }
    let system = Path::new(&prepared.system);
    let apps = service.loaded()?.setup.software.apps.clone();
    let set = apps::for_system(service, job, system, &apps, Exactly::WhatIsThere).await?;
    job.keeps_going("Doma is switching to the new version, and that can't be stopped halfway.")?;
    let present = service
        .apart(|service| {
            let places = &service.places;
            Ok(Running::of(places, &places.active(), &*service.loaded()?))
        })
        .await?;
    let built = Running {
        setup: wanted.snapshot.setup.clone(),
        needs: sets::maker(system).map(|_| sets::needs(system)),
        ..present.clone()
    };
    // Somebody may have changed something while this was built. That waits for a click of its own.
    if built.leads_to(&present) {
        let next = Next {
            prepared: &prepared,
            again: None,
            running: present,
            set: set.as_ref(),
            with_apps: None,
        };
        switch(service, next).await?;
    }
    Ok(result)
}
