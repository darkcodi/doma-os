//! How large and how slow it gets: `cargo run --release -p doma-vault --example measure -- 500 2000` has 500 entries and
//! changes one of them 2,000 times.

use doma_history::{Cancel, Options, Repository};
use doma_secrets::RecoveryKey;
use doma_vault::{Entry, InMemory, Stamp, Vault};
use std::error::Error;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

fn main() -> Result<(), Box<dyn Error>> {
    let mut numbers = std::env::args().skip(1).map(|n| n.parse::<u64>());
    let entries = numbers.next().transpose()?.unwrap_or(500);
    let changes = numbers.next().transpose()?.unwrap_or(50);
    let dir = tempfile::tempdir()?;
    let host = dir.path().join("host.git");
    let init = ["init", "--quiet", "--bare", "-b", "main"];
    Command::new("git").args(init).arg(&host).status()?;
    let address = host.to_string_lossy().into_owned();
    let (recovery, cancel) = (RecoveryKey::generate(), Cancel::new());
    let (folder, own) = (dir.path().join("vault"), Arc::<InMemory>::default());
    let mut pc = Vault::new(&folder, own.clone(), "pc")?;
    pc.set_words(&recovery, 1)?;
    let repository = Repository::open(&dir.path().join("profile"), Options::default())?;

    let at = |time| Stamp {
        time,
        by: "pc".into(),
    };
    let mut all = Vec::new();
    for i in 0..entries {
        let mut entry = Entry::new("login", at(i));
        for (field, text) in [
            ("title", format!("Site {i}")),
            ("website", format!("https://site{i}.example/login")),
            ("user", "sam@example.org".into()),
            ("password", format!("password-{i}-that-is-long")),
        ] {
            entry.set(field, Some(&text), at(i));
        }
        all.push(entry);
    }
    let timed = Instant::now();
    let names = pc.add_all(all)?;
    println!("{entries} new entries: {:?}", timed.elapsed());

    let timed = Instant::now();
    let there = repository.get_sealed(&address, &cancel)?;
    let files = pc.to_send(&there.files, 1)?.unwrap_or_default();
    repository.send_sealed(&address, &there, &files, false, &cancel)?;
    pc.sent(&files)?;
    let bytes: usize = files.values().map(Vec::len).sum();
    let (kilobytes, files) = (bytes / 1024, files.len());
    println!(
        "first time: {:?}, {kilobytes} KB in {files} files",
        timed.elapsed()
    );

    let timed = Instant::now();
    let there = repository.get_sealed(&address, &cancel)?;
    println!("get again: {:?}", timed.elapsed());
    let timed = Instant::now();
    let nothing = pc.take_in(&there.files, 1)?.is_empty() && pc.to_send(&there.files, 1)?.is_none();
    println!("take in, nothing new ({nothing}): {:?}", timed.elapsed());
    let timed = Instant::now();
    drop(Vault::open(&folder, own, "pc")?);
    println!("open the vault: {:?}", timed.elapsed());
    let (folder, own) = (dir.path().join("vault 2"), Arc::<InMemory>::default());
    let timed = Instant::now();
    Vault::new(&folder, own, "laptop")?.enter(Some(&recovery), &there.files, 1)?;
    println!("a second computer with the words: {:?}", timed.elapsed());

    let timed = Instant::now();
    for i in 0..changes {
        let name = &names[(i % entries) as usize];
        let change = |entry: &mut Entry, at| entry.set("password", Some(&format!("new {i}")), at);
        pc.change(name, 1000 + i, change)?;
        let there = repository.get_sealed(&address, &cancel)?;
        pc.take_in(&there.files, 1000 + i)?;
        let files = pc.to_send(&there.files, 1000 + i)?.unwrap_or_default();
        repository.send_sealed(&address, &there, &files, false, &cancel)?;
        pc.sent(&files)?;
    }
    let each = timed.elapsed() / u32::try_from(changes.max(1))?;
    println!("a change, got and sent: {each:?} each");
    let size = |what: &str| {
        let mut count = Command::new("git");
        let count = count.args(["count-objects", "-vH"]).current_dir(&host);
        let said = count.output().map(|done| done.stdout).unwrap_or_default();
        let said = String::from_utf8_lossy(&said).trim().replace('\n', ", ");
        println!("{what}: {said}");
    };
    size("the repository there");
    let mut tidy = Command::new("git");
    let tidy = tidy.args(["gc", "--quiet", "--prune=now"]);
    tidy.current_dir(&host).status()?;
    size("the same, tidied");
    Ok(())
}
