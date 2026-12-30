//! Everything that touches the home folder happens in a process of its own, which has the rights of the owner and no others. Root
//! never opens a file in there. A name that leads astray leads to nothing that the owner couldn't reach anyway.

use crate::acts::{Acts, Bring, Save, Take};
use crate::look::{Below, System, Thing, look};
use crate::settings::{Format, Name};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// More than every file that is kept could add up to. Whatever says more is not what it seems.
const MOST: u64 = 256 << 20;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Order {
    Look {
        known: BTreeSet<String>,
    },
    Save(Vec<Save>),
    Take(Vec<Take>),
    Bring(Vec<Bring>),
    /// Settings that come back into their file.
    Settle(Vec<(Below, Format, Changes)>),
    Forget(Vec<Below>),
}

/// Settings by their name, with a new value or without one.
pub type Changes = Vec<(Name, Option<Value>)>;

/// For each part of an order, whether it worked, and what is known about it since.
pub type Done = Vec<Result<Option<Below>, String>>;

#[derive(Debug, Serialize, Deserialize)]
struct Job {
    home: PathBuf,
    system: System,
    order: Order,
}

/// Whose home folder it is, and what the system has.
#[derive(Debug, Clone)]
pub struct Hand {
    pub home: PathBuf,
    pub system: System,
    /// The owner. Without one, the hand has the rights of this process, as in a test.
    pub owner: Option<(u32, u32)>,
    /// The program itself. Its first argument says that it is the hand.
    pub program: PathBuf,
    /// The start of the computer doesn't wait any longer.
    pub patience: Duration,
}

impl Hand {
    pub fn look(&self, known: BTreeSet<String>) -> io::Result<Vec<Thing>> {
        self.ask(Order::Look { known })
    }

    pub fn act(&self, order: Order) -> io::Result<Done> {
        self.ask(order)
    }

    fn ask<T: DeserializeOwned>(&self, order: Order) -> io::Result<T> {
        let job = Job {
            home: self.home.clone(),
            system: self.system.clone(),
            order,
        };
        let job = serde_json::to_vec(&job)?;
        let mut command = Command::new(&self.program);
        command
            .arg("hand")
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some((user, group)) = self.owner {
            // The library takes all other groups away, too.
            command.uid(user).gid(group);
        }
        let mut child = command.spawn()?;
        let answer = talk(&mut child, job, self.patience);
        // It has either ended, or taken too long.
        let _ = child.kill();
        let ended = child.wait()?;
        let answer = answer?;
        if !ended.success() && answer.is_empty() {
            return Err(io::Error::other(format!(
                "The hand has ended early: {ended}"
            )));
        }
        serde_json::from_slice(&answer).map_err(io::Error::other)
    }
}

fn talk(child: &mut Child, job: Vec<u8>, patience: Duration) -> io::Result<Vec<u8>> {
    let (mut to, from) = (child.stdin.take(), child.stdout.take());
    let (send, answer) = mpsc::channel();
    // Threads, because a pipe that nobody reads would keep both waiting. They end with the child.
    std::thread::spawn(move || {
        if let Some(to) = &mut to {
            let _ = to.write_all(&job);
        }
    });
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let read = from.map(|from| from.take(MOST).read_to_end(&mut text));
        let _ = send.send(read.transpose().map(|_| text));
    });
    answer
        .recv_timeout(patience)
        .map_err(|_| io::Error::other("It takes too long to look through the home folder."))?
}

/// The other side: does one job and ends.
pub fn serve() -> io::Result<()> {
    // SAFETY: Both calls only set something about this process.
    unsafe {
        // Whoever has started this must not leave it behind.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
    }
    if rustix::process::geteuid().is_root() {
        return Err(io::Error::other("The hand never works as root."));
    }
    let mut text = Vec::new();
    io::stdin().take(MOST).read_to_end(&mut text)?;
    let job: Job = serde_json::from_slice(&text)?;
    let answer = work(&job)?;
    io::stdout().write_all(&answer)?;
    io::stdout().flush()
}

fn work(job: &Job) -> io::Result<Vec<u8>> {
    let acts = Acts {
        home: &job.home,
        git: &job.system.git,
    };
    let done: Done = match &job.order {
        Order::Look { known } => {
            return Ok(serde_json::to_vec(&look(&job.home, &job.system, known))?);
        }
        Order::Save(all) => all.iter().map(|one| acts.save(one).map(Some)).collect(),
        Order::Take(all) => all.iter().map(|one| acts.take(one)).collect(),
        Order::Bring(all) => all.iter().map(|one| acts.bring(one)).collect(),
        Order::Settle(all) => all
            .iter()
            .map(|(path, format, changes)| {
                acts.take(&Take::Settings {
                    path: path.clone(),
                    format: *format,
                    changes: changes.clone(),
                })
            })
            .collect(),
        Order::Forget(all) => all
            .iter()
            .map(|one| acts.forget(one).map(|()| None))
            .collect(),
    };
    Ok(serde_json::to_vec(&done)?)
}
