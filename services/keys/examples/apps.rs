//! The Secret Service for a trial with real apps, on the session bus that is there. `trial/box/in-keys.sh` runs it in a closed box, with an app
//! that isn't Doma's. **It keeps everything in memory, and answers each question itself,** as `ANSWER` says, such as `no,no,once`.
//!
//! With `FROM=another`, everything that an app saves belongs to `another` right away, so its next start is a question.
//!
//! With `SEED=another`, a key for Chromium is there already, and `another` has saved it.
//!
//! With `CLOSED=1`, nobody has signed in yet.
//!
//! `OLD` names a file of oo7 that it takes over first, with the password `amber`.

use doma_guard::Who;
use doma_keys::fake::Fake;
use doma_keys::{Asker, Core, Kind, NewEntry, OldFile, Secret, field};
use doma_keys_service::saved::{Saved, to_text};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let keys = Fake::new();
    // As the guard does it, but without its rights.
    keys.finds_with(|process| {
        let reader = doma_who::Reader::default();
        let chain = reader.of_pidfd(process.as_fd())?;
        let who = Who::of(&chain, reader.unit(chain.first().pid));
        Some(Asker::of(who, Some(process)))
    });
    for answer in std::env::var("ANSWER")?.split(',') {
        keys.will_say(serde_json::from_value(answer.into())?);
    }
    if let Some(old) = std::env::var_os("OLD") {
        take_over(&keys, &std::fs::read(old)?)?;
    }
    if let Ok(app) = std::env::var("SEED") {
        keys.add(
            NewEntry::new(Kind::App, "Chromium Safe Storage")
                .with(field::APP, &app)
                .with(field::ATTRIBUTES, "{\"application\":\"chromium\"}")
                .with_secret(field::SAVED, to_text(b"bWFkZS11cCBhbmQgbG9uZw==")),
        );
    }
    if std::env::var_os("CLOSED").is_some() {
        keys.set_apps_open(false);
        keys.set_state(doma_keys::State::OtherPassword);
    }
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")?;
    let place = address.strip_prefix("unix:path=").ok_or("no bus")?;
    let place = place.split(',').next().unwrap_or(place);
    keys.desk(vec![UnixStream::connect(place)?.into()]);

    let feed = keys.watch();
    let watched = keys.clone();
    std::thread::spawn(move || {
        let mut said = 0;
        while feed.next().is_some() {
            let log = watched.logged();
            for line in &log[said..] {
                let (by, unit) = (&line.by, &line.item);
                println!(
                    "{} ({}): {} of {} [{unit}] {:?}",
                    by.name, by.line, line.program, line.used, line.answer
                );
            }
            said = log.len();
            for entry in watched.apps().unwrap_or_default() {
                if let Ok(other) = std::env::var("FROM")
                    && entry.row.about != other
                {
                    let _ = watched.give_to_app(&entry.row.id, &other);
                }
                println!("  there: {:?} of {:?}", entry.row.title, entry.row.about);
            }
        }
    });
    doma_keys_service::apps::serve(Arc::new(keys))?;
    Ok(())
}

fn take_over(keys: &Fake, file: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let folder = tempfile::tempdir()?;
    let key = doma_vault::VaultKey::generate()?;
    let mut saved = Saved::open(folder.path(), key, "pc")?;
    let old = OldFile {
        name: "login.keyring".into(),
        bytes: file.to_vec(),
    };
    saved.take_old(vec![old], Some(&Secret::new("amber")))?;
    for entry in saved.details() {
        let value = saved.value(&entry.row.id, field::SAVED).unwrap_or_default();
        let mut new = NewEntry::new(Kind::App, &entry.row.title).with_secret(field::SAVED, value);
        for own in entry.fields {
            if let Some(value) = own.value {
                new = new.with(&own.name, &value);
            }
        }
        println!("From oo7: {}", entry.row.title);
        keys.add(new);
    }
    Ok(())
}
