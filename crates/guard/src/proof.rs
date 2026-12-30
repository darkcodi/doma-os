//! How a service of Doma proves that a connection to a bus is its own.
//!
//! A bus names the process that has opened a connection. That says little: a program can open one, leave it to another process and then turn
//! into `doma-profile-service` with `exec`. The kernel still names the same process, and its file is Doma's own.
//!
//! So the service says it itself, over a socket on which the kernel names the sender of each message. The guard looks at the program, and
//! only then sends a number that nobody knows. If the same process sends it back, then it was already that program when it read it, and the
//! real one says nothing but the truth about its connections. Whoever got a connection from it is another process.
//!
//! Windows don't need this, see `doma_who::MARK`.

use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// Everybody may knock here.
pub const SOCKET: &str = "/run/doma-guard/proof.sock";
/// A line is never longer.
pub const LONGEST: usize = 512;
/// How long the other side may take for a line.
pub const PATIENCE: Duration = Duration::from_secs(2);
/// The guard says this first. From then on, the kernel adds the sender to each message.
pub const HELLO: &str = "doma-guard";
pub const YES: &str = "yes";

/// A connection to a bus.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Connection {
    pub bus: Bus,
    /// `:1.57`. A bus gives each name only once.
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bus {
    System,
    /// The one of the owner's session.
    Session,
}

/// Says to the guard that this connection belongs to this process. `false` if it doesn't believe that, or isn't there. It waits for the
/// guard, for some seconds at most.
pub fn say(socket: &Path, own: &Connection) -> io::Result<bool> {
    let stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let mut lines = BufReader::new(&stream).lines();
    let mut next = || {
        lines
            .next()
            .unwrap_or(Err(io::ErrorKind::UnexpectedEof.into()))
    };
    if next()? != HELLO {
        return Ok(false);
    }
    let line = serde_json::to_string(own)?;
    (&stream).write_all(format!("{line}\n").as_bytes())?;
    let number = next()?;
    (&stream).write_all(format!("{number}\n").as_bytes())?;
    Ok(next()? == YES)
}
