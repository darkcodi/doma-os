//! Whether a program that runs here could get something always: `cargo run -p doma-guard-service --example always -- PID`. It only reads, and the
//! guard itself isn't asked. Only root may read the memory of a program, so without root a library that it has written to `/tmp` is a no.

use doma_guard_service::always::{Prover, can_be_asked_about};
use doma_guard_service::files::{nix, store::Store};
use doma_who::Reader;
use std::collections::BTreeSet;
use std::sync::Arc;

fn main() {
    let pid = std::env::args().nth(1).and_then(|pid| pid.parse().ok());
    let reader = Reader::default();
    let chain = reader.of_pid(pid.expect("the number of a process"));
    let chain = chain.expect("no such process");
    let owner = std::env::var("USER").unwrap_or_default();
    let proven = std::env::temp_dir().join(format!("doma-always-{}.json", std::process::id()));
    let nix = Box::new(nix::Real { owner });
    let store = Arc::new(Store::new("/nix/store".into(), proven.clone(), nix));
    println!("What started it: {}", can_be_asked_about(&chain, &reader));
    let program = chain.first();
    let mut folders = BTreeSet::new();
    folders.extend(program.file.as_deref().and_then(nix::name));
    let inside = reader.inside(program);
    println!("Nobody else is in it: {}", inside.is_some());
    for code in inside.into_iter().flat_map(|inside| inside.code) {
        match nix::name(&code.file).filter(|_| !code.is_gone) {
            Some(folder) => _ = folders.insert(folder),
            None => println!("Only in its memory: {}", code.file.display()),
        }
    }
    for folder in folders {
        let is_real = store.are_real(&BTreeSet::from([folder.clone()]));
        println!("{folder}: {is_real}");
    }
    println!(
        "All of it: {:?}",
        Prover::new(store).prove(&reader, program)
    );
    let _ = std::fs::remove_file(proven);
}
