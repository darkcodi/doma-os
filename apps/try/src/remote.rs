//! From the window to `start.rs`, which runs as root.

use crate::power::{Consent, Session};
use crate::start::{FromStart, ToStart, When};
use crate::stop::Stop;
use crate::work::{Ended, Stage};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

/// The first argument that makes this program the one that starts Doma.
pub const START: &str = "--start";
/// The same, once it is out of the session that it was started in.
pub const START_OUTSIDE: &str = "--start-outside";

/// What pkexec says if the window for the password was closed.
const DISMISSED: i32 = 126;
/// And if this person may not do that, or nothing could ask.
const REFUSED: i32 = 127;

/// How this program is started once more. An AppImage has to be started as a whole, because nobody but its own user can read
/// what is in it.
pub fn myself() -> OsString {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let packaged = || Some(Path::new(&set("DOMA_TRY")?).join("doma-try").into());
    set("APPIMAGE")
        .or_else(packaged)
        .unwrap_or("doma-try".into())
}

/// Asks for the password, and then does everything up to the start.
pub fn start(
    session: &dyn Session,
    yes: Consent,
    image: &Path,
    stop: &Stop,
    say: &mut dyn FnMut(Stage),
) -> Ended {
    say(Stage::Password);
    let mut pkexec = Command::new("pkexec");
    pkexec
        .arg("--disable-internal-agent")
        .arg(myself())
        .arg(START);
    pkexec.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = match pkexec.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ended::Failed(format!("Nothing could ask for your password: {error}."));
        }
    };
    let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else {
        return Ended::Failed("Nothing could ask for your password.".into());
    };
    let ended = follow(session, yes, image, from, to, stop, say);
    let code = child.wait().ok().and_then(|status| status.code());
    match (ended, code) {
        (Some(ended), _) => ended,
        (None, _) if stop.is_stopped() => Ended::Stopped,
        (None, Some(DISMISSED)) => Ended::Stopped,
        (None, Some(REFUSED)) => Ended::Failed(
            "Your Linux didn't allow it. It takes the password of an administrator.".into(),
        ),
        (None, _) => Ended::Failed("What starts Doma has ended by itself.".into()),
    }
}

/// Talks to the other side until it ends. `None` if it went away without a word.
pub fn follow(
    session: &dyn Session,
    yes: Consent,
    image: &Path,
    from: impl Read,
    to: impl Write + Send + 'static,
    stop: &Stop,
    say: &mut dyn FnMut(Stage),
) -> Option<Ended> {
    let to = Arc::new(Mutex::new(to));
    let tell = move |what: &ToStart| {
        let mut to = to.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(mut line) = serde_json::to_vec(what) {
            line.push(b'\n');
            // If the other side is gone, reading ends, too.
            let _ = to.write_all(&line).and_then(|()| to.flush());
        }
    };
    tell(&ToStart::Start {
        has_saved: true,
        clicked_start: true,
        image: image.to_owned(),
    });
    let stops = tell.clone();
    stop.then(move || stops(&ToStart::Stop));
    let mut ended = None;
    for line in BufReader::new(from).lines() {
        let line = line.ok()?;
        match serde_json::from_str(&line).ok()? {
            FromStart::Preparing(percent) => say(Stage::Preparing(percent)),
            // Said before anything closes: this window may be the first.
            FromStart::Ready => {
                let Some(leader) = session.can_sign_out() else {
                    tell(&ToStart::Go(When::Now));
                    continue;
                };
                tell(&ToStart::Go(When::SignedOut { leader }));
                say(Stage::SigningOut);
                if stop.is_stopped() {
                    continue;
                }
                if let Err(error) = session.sign_out(&yes) {
                    stop.now();
                    ended = Some(Ended::Failed(format!(
                        "Your Linux couldn't sign you out: {error}."
                    )));
                }
            }
            FromStart::Loading => say(Stage::Loading),
            FromStart::Starting => {
                say(Stage::Starting);
                ended = Some(Ended::Started);
            }
            FromStart::Stopped => {
                ended.get_or_insert(Ended::Stopped);
            }
            FromStart::Failed(why) => ended = Some(Ended::Failed(why)),
        }
    }
    ended
}
