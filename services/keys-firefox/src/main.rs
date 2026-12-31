//! `doma-keys-firefox MANIFEST ADD-ON`, as Firefox starts it. It carries whole messages between Firefox and the service, in both
//! directions, and ends with either of them. It holds no key and decides nothing. Nobody hears a message that is too long.

use anyhow::{Context, Result, bail};
use doma_keys::door;
use doma_keys_firefox::frames;
use rustix::process::{DumpableBehavior, set_dumpable_behavior};
use std::os::unix::net::UnixStream;
use std::{env, io, process, thread};

const ADD_ON: &str = "keys@doma.os";
/// Firefox has these in its own environment if a program controls it.
const CONTROLS: [&str; 2] = ["MOZ_MARIONETTE", "MOZ_REMOTE_AGENT"];

fn main() -> Result<()> {
    // The service believes what comes from here, so no other program of the owner may get in.
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    // Firefox only starts it for the add-on in the manifest, and says here for which.
    if env::args().nth(2).as_deref() != Some(ADD_ON) {
        bail!("Only the add-on of Doma Keys in Firefox starts this program.");
    }
    let folder = door::folder().context("On this screen, there is no Doma Keys.")?;
    let socket = folder.join("firefox/socket");
    let service = UnixStream::connect(&socket)
        .with_context(|| format!("Doma Keys doesn't answer at {}.", socket.display()))?;
    let is_driven = CONTROLS.iter().any(|name| env::var_os(name).is_some());
    door::greet_back(&service, is_driven)?;
    let (mut from, mut to) = (service.try_clone()?, service);
    thread::spawn(move || {
        let mut firefox = io::stdout().lock();
        while let Ok(Some(message)) = frames::read(&mut from) {
            if frames::write(&mut firefox, &message).is_err() {
                break;
            }
        }
        process::exit(0);
    });
    let mut firefox = io::stdin().lock();
    loop {
        match frames::read(&mut firefox) {
            Ok(Some(message)) => frames::write(&mut to, &message)?,
            Ok(None) => return Ok(()),
            // One page has made it, and the others still wait for their answers.
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
            Err(error) => return Err(error.into()),
        }
    }
}
