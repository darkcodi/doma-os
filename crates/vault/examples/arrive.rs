//! What the setup of a new computer leaves for its first sign-in, for the trial machine of `services/keys`: `arrive FILE PASSWORD` writes a
//! file with one login that another computer has made.

use doma_secrets::RecoveryKey;
use doma_vault::{Entry, Files, InMemory, Stamp, Vault};
use std::error::Error;
use std::sync::Arc;

fn main() -> Result<(), Box<dyn Error>> {
    let mut words = std::env::args().skip(1);
    let (Some(file), Some(password)) = (words.next(), words.next()) else {
        return Err("arrive FILE PASSWORD".into());
    };
    let folder = tempfile::tempdir()?;
    let paper = RecoveryKey::generate();
    let begin = |name: &str| -> doma_vault::Result<(Vault, Arc<InMemory>)> {
        let own = Arc::<InMemory>::default();
        let vault = Vault::begin(&folder.path().join(name), own.clone(), name)?;
        Ok((vault, own))
    };
    let (mut other, _) = begin("maple")?;
    other.set_words(&paper, 1)?;
    let at = Stamp {
        time: 1,
        by: "maple".into(),
    };
    let mut login = Entry::new("login", at.clone());
    login.set("title", Some("From maple"), at.clone());
    login.set("password", Some("made-up"), at);
    other.add(login)?;
    let there = other.to_send(&Files::new(), 1)?.ok_or("nothing to send")?;
    let (mut setup, own) = begin("trial")?;
    setup.enter(Some(&paper), &there, 2)?;
    std::fs::write(file, setup.pack(&*own, password.as_bytes(), 2)?)?;
    Ok(())
}
