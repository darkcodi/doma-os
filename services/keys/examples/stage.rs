//! Everybody around Doma Keys in the machine of `trial/apps.nix`, in one program that does what its name says:
//!
//! - `doma-session-manager` starts the desk, the way to the app of 1Password, and whatever `/run/trial/open` asks for, as the real one does for its own parts.
//! - `doma-keys-desk` hands over the session bus and the files of oo7, and takes them away after 30 days.
//! - Under every other name it is an app that saves and reads passwords: `chromium save cookies KEY`, `chromium read cookies`,
//!   `stranger read cookies`. It says what it got, or why it got nothing. `stranger nonsense` sends something that nobody could have sealed.

use doma_keys::{Client, Event, old};
use std::collections::HashMap;
use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::time::Duration;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};

fn main() -> ExitCode {
    let own = std::env::current_exe().unwrap_or_default();
    let name = own.file_name().unwrap_or_default();
    let name = name.to_string_lossy().into_owned();
    let words: Vec<String> = std::env::args().skip(1).collect();
    let done = match name.as_str() {
        "doma-session-manager" => manage(),
        "doma-keys-desk" => desk(),
        name => app(name, &words).map(|text| println!("{text}")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            println!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn manage() -> Result<(), Box<dyn Error>> {
    // The trial waits for this file, and there is nothing else to see of a session in there.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    std::fs::write("/tmp/session", now.as_secs_f64().to_string())?;
    let own = std::env::current_exe()?;
    Command::new(own.with_file_name("doma-keys-desk")).spawn()?;
    // Only in the machine with 1Password. It is the real one.
    let link = own.with_file_name("doma-keys-link");
    if link.exists() {
        Command::new(link).spawn()?;
    }
    loop {
        // One line for each program: its name, and what it is told. It opens anew for each writer.
        for line in BufReader::new(File::open("/run/trial/open")?).lines() {
            let line = line?;
            let mut words = line.split(' ');
            let Some(name) = words.next() else { continue };
            let said = Command::new(own.with_file_name(name))
                .args(words)
                .output()?;
            let mut to = OpenOptions::new().write(true).open("/run/trial/said")?;
            to.write_all(&said.stdout)?;
        }
    }
}

fn desk() -> Result<(), Box<dyn Error>> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")?;
    let place = address.strip_prefix("unix:path=").ok_or("no bus")?;
    let place = place.split(',').next().unwrap_or(place);
    let folder = old::folder().ok_or("no home folder")?;
    loop {
        if let Err(why) = hand_over(place, &folder) {
            println!("desk: {why}");
        }
        // The service was replaced, or isn't there.
        std::thread::sleep(Duration::from_millis(300));
    }
}

fn hand_over(bus: &str, folder: &Path) -> Result<(), Box<dyn Error>> {
    let buses = [UnixStream::connect(bus)?, UnixStream::connect(bus)?];
    let files = old::files(folder);
    let all = buses.iter().map(AsFd::as_fd);
    let all: Vec<_> = all.chain(files.iter().map(AsFd::as_fd)).collect();
    println!("desk: hands over {} files", files.len());
    for event in Client::connect()?.be_the_desk(&all)? {
        if let Event::OldMayGo { files } = event {
            println!("desk: {} files are gone", old::remove(folder, &files)?);
        }
    }
    Ok(())
}

fn app(name: &str, words: &[String]) -> Result<String, Box<dyn Error>> {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.enable_all().build()?.block_on(async {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        // The library of Mail, without the file that it takes in a sandbox.
        let ring = oo7::Keyring::host().await?;
        let own = |what: &str| [("application".to_owned(), what.to_owned())];
        match words[..] {
            ["save", what, value] => {
                let own = own(what);
                let own: Vec<(&str, &str)> =
                    own.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                ring.create_item(&format!("{what} of {name}"), &own, value, true)
                    .await?;
                Ok("saved".into())
            }
            ["read", what] => {
                let own = own(what);
                let own: Vec<(&str, &str)> =
                    own.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
                let items = ring.search_items(&own).await?;
                let item = items.first().ok_or("nothing")?;
                if item.is_locked().await? {
                    // This is where the window comes.
                    item.unlock().await?;
                }
                let secret = item.secret().await?;
                Ok(String::from_utf8_lossy(secret.as_bytes()).into_owned())
            }
            ["nonsense"] => nonsense().await,
            _ => Err("save WHAT VALUE, read WHAT, or nonsense".into()),
        }
    })
}

async fn nonsense() -> Result<String, Box<dyn Error>> {
    const PLACE: &str = "/org/freedesktop/secrets";
    let bus = zbus::Connection::session().await?;
    let to = Some("org.freedesktop.secrets");
    let of = Some("org.freedesktop.Secret.Service");
    let number = Variant::from(vec![7_u8; 128]);
    let begins = ("dh-ietf1024-sha256-aes128-cbc-pkcs7", number);
    let begun = bus.call_method(to, PLACE, of, "OpenSession", &begins);
    let (_, session): (OwnedVariant, OwnedObjectPath) = begun.await?.body().deserialize()?;
    let secret = (session, vec![7_u8; 3], vec![7_u8; 16], "text/plain");
    let of = Some("org.freedesktop.Secret.Collection");
    let place = format!("{PLACE}/collection/login");
    let body = (HashMap::<&str, Variant<'_>>::new(), secret, true);
    bus.call_method(to, place, of, "CreateItem", &body).await?;
    Ok("saved".into())
}
