//! `doma-keys-link`: the way to the app of 1Password. It runs as the owner, for as long as the session, because the app looks which program has
//! connected and lets each one in for itself.
//!
//! **It is as small as it can be.** It makes a connection when the service wants one, hands it over, and closes its own end. It never sees what the
//! two say, so whoever looks into it finds nothing. What else a program of the owner can do with it:
//!
//! | What | What comes of it |
//! | --- | --- |
//! | Start a second one | It is another process, so 1Password asks the owner. The service doesn't talk to it, because the session hasn't started it |
//! | End it | Doma can't reach 1Password until the session manager has started it again. Then 1Password asks once more |
//! | Get into it, to use what 1Password has allowed it | The kernel refuses: only a program that has started another one may look into its memory (`kernel.yama.ptrace_scope` is 1). **It can't forbid more itself,** because then 1Password couldn't see either which program it is |

use doma_keys::link::serve;
use doma_keys::{Client, Refusal, door};
use doma_one_password::app::Places;
use std::path::Path;
use std::time::{Duration, Instant};

/// A service that has just stopped is there again after one of these.
const TRIES: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];
/// Whoever hangs up sooner than this doesn't want it.
const LASTS: Duration = Duration::from_secs(5);

/// Serves this socket until nobody could ever be there. `Err` if the service says that this program may not.
pub fn run(socket: &Path, places: &Places) -> Result<(), Refusal> {
    let mut tries = TRIES.iter();
    loop {
        let Some(pause) = tries.next() else {
            if let Err(why) = door::wait_for(socket) {
                tracing::warn!("Doma Keys isn't there, and nobody says when it comes: {why}");
                return Err(Refusal::NotThere);
            }
            tries = TRIES.iter();
            continue;
        };
        std::thread::sleep(*pause);
        let begun = Instant::now();
        match once(socket, places) {
            Err(Refusal::NotForYou) => return Err(Refusal::NotForYou),
            Err(why) => tracing::debug!("{why}"),
            Ok(()) => {}
        }
        if begun.elapsed() > LASTS {
            tries = TRIES.iter();
        }
    }
}

/// Until the service hangs up.
fn once(socket: &Path, places: &Places) -> Result<(), Refusal> {
    match Client::at(socket)?.be_the_link() {
        Ok(stream) => {
            if let Err(why) = serve(&stream, || places.find()) {
                tracing::debug!("The service has gone: {why}");
            }
            Ok(())
        }
        // One from before the update knows nothing about this. It is replaced at some time, and that ends this connection.
        Err(Refusal::NotKnown) => {
            Client::at(socket)?.watch()?.for_each(drop);
            Ok(())
        }
        Err(why) => Err(why),
    }
}
