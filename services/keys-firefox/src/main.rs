//! `doma-keys-firefox MANIFEST ADD-ON`, as Firefox starts it. It carries whole messages between Firefox and the service, in both
//! directions, and ends with either of them. It holds no key and decides nothing. Each message that is too long ends it.

use anyhow::{Context, Result, bail};
use doma_keys_firefox::frames;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::{env, io, process, thread};

const ADD_ON: &str = "keys@doma.os";

fn main() -> Result<()> {
    // Firefox only starts it for the add-on in the manifest, and says here for which.
    if env::args().nth(2).as_deref() != Some(ADD_ON) {
        bail!("Only the add-on of Doma Keys in Firefox starts this program.");
    }
    let runtime = env::var_os("XDG_RUNTIME_DIR").context("There is no XDG_RUNTIME_DIR.")?;
    let socket = PathBuf::from(runtime).join("doma/keys-firefox");
    let service = UnixStream::connect(&socket)
        .with_context(|| format!("Doma Keys doesn't answer at {}.", socket.display()))?;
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
    while let Some(message) = frames::read(&mut firefox)? {
        frames::write(&mut to, &message)?;
    }
    Ok(())
}
