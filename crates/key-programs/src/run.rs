//! `doma keys run -- command`: a command with the values of a project in its environment.
//!
//! The command and all that it starts have the values, and so does every program of the owner that looks into `/proc`. What this is good
//! for: nothing lies in a file, and nothing stands in the output that an agent reads and keeps.

use crate::{env, files};
use doma_keys::{Client, Find, Refusal, Values, Wants};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::fstat;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use std::fs::File;
use std::io::{self, IsTerminal, PipeReader, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use zeroize::Zeroizing;

/// Shorter values are words such as `true`, and hiding those would only show what they are.
const SHORTEST: usize = 6;
const HIDDEN: &[u8] = b"<hidden by Doma Keys>";

/// Where the values of a command come from.
#[derive(Debug, Clone, Default)]
pub struct From<'a> {
    /// The folder in which somebody has typed it.
    pub folder: PathBuf,
    /// Another file with references than the `.env` of the folder: `.env.production`.
    pub file: Option<&'a Path>,
    /// All values of this entry, whatever a file says.
    pub entry: Option<&'a str>,
}

/// Why there are none. Each is a sentence for people.
#[derive(Debug, thiserror::Error)]
pub enum Missing {
    #[error("{0}")]
    Keys(#[source] Refusal),
    #[error("{0}")]
    Odd(String),
}

/// Fetches what a command needs. **Doma Keys asks the owner,** once for each entry, and shows the command. What a `.env` names comes first.
/// Without one, it is everything that the project in this folder has.
pub fn gather(keys: &mut Client, from: &From<'_>, command: &str) -> Result<Values, Missing> {
    let wants = || Wants::Start {
        command: command.into(),
    };
    let nothing = |of: &str| {
        Missing::Odd(format!(
            "Doma Keys has nothing for {of}. “doma keys move .env” moves the values of a project there."
        ))
    };
    let values = if let Some(entry) = from.entry {
        let found = keys.give(Find::Title(entry.into()), &[], wants());
        found.map_err(|why| match why {
            Refusal::NoSuchEntry => Missing::Odd(format!("Doma Keys has no “{entry}”.")),
            why => Missing::Keys(why),
        })?
    } else {
        match references(from)? {
            Some((file, named)) => from_references(keys, &file, named, &wants)?,
            None => {
                let folder = from.folder.to_string_lossy();
                let found = keys.give(Find::Folder(folder.into()), &[], wants());
                found.map_err(|why| match why {
                    Refusal::NoSuchEntry => nothing("the project in this folder"),
                    why => Missing::Keys(why),
                })?
            }
        }
    };
    // Nobody could start anything with these.
    let is_odd = |(name, value): &(String, doma_keys::Secret)| {
        name.is_empty() || name.contains(['=', '\0']) || value.reveal().contains('\0')
    };
    match values.iter().any(is_odd) {
        true => Err(Missing::Odd(
            "One of the values can't be in the environment of a program.".into(),
        )),
        false => Ok(values),
    }
}

/// The name for the command, the entry, and the name in there.
type Named = (String, String, String);

/// What the `.env` of this folder names, or the one of a folder around it. `None` if there is no reference in it.
fn references(from: &From<'_>) -> Result<Option<(PathBuf, Vec<Named>)>, Missing> {
    let read = |file: &Path| {
        let file = files::real(file)?;
        files::read(&file)
    };
    let odd = |file: &Path, error: io::Error| {
        Missing::Odd(format!("{} can't be read: {error}.", file.display()))
    };
    let (file, text) = match from.file {
        Some(file) => {
            let file = from.folder.join(file);
            let text = read(&file).map_err(|error| odd(&file, error))?;
            let text = text.ok_or_else(|| odd(&file, io::ErrorKind::NotFound.into()))?;
            (file, text)
        }
        None => {
            let mut found = None;
            for folder in from.folder.ancestors() {
                let file = folder.join(".env");
                if let Some(text) = read(&file).map_err(|error| odd(&file, error))? {
                    found = Some((file, text));
                    break;
                }
            }
            let Some(found) = found else { return Ok(None) };
            found
        }
    };
    let mut named: Vec<Named> = Vec::new();
    for value in env::values(&text.text) {
        // Of two with the same name, the last one counts.
        named.retain(|(name, ..)| *name != value.name);
        if let Some((entry, of)) = value.reference() {
            named.push((value.name.clone(), entry.into(), of.into()));
        }
    }
    match (named.is_empty(), from.file) {
        (false, _) => Ok(Some((file, named))),
        (true, None) => Ok(None),
        (true, Some(_)) => Err(Missing::Odd(format!(
            "{} names nothing in Doma Keys. “doma keys move” moves its values there.",
            file.display()
        ))),
    }
}

fn from_references(
    keys: &mut Client,
    file: &Path,
    named: Vec<Named>,
    wants: &dyn Fn() -> Wants,
) -> Result<Values, Missing> {
    let mut entries: Vec<&str> = Vec::new();
    for (_, entry, _) in &named {
        if !entries.contains(&entry.as_str()) {
            entries.push(entry);
        }
    }
    let mut found = Vec::new();
    for entry in entries {
        let own = named.iter().filter(|(_, of, _)| of == entry);
        let mut fields: Vec<&str> = own.clone().map(|(.., name)| name.as_str()).collect();
        fields.sort();
        fields.dedup();
        let mut given = keys.give(Find::Title(entry.into()), &fields, wants());
        // It has another name by now, or two projects have the same one. Then it is the one of this folder.
        if matches!(given, Err(Refusal::NoSuchEntry | Refusal::Several))
            && let Some(origin) = crate::moving::env_origin(file)
        {
            given = match keys.give(Find::From(origin), &fields, wants()) {
                Err(Refusal::NoSuchEntry) => given,
                own => own,
            };
        }
        let given = given.map_err(|why| match why {
            Refusal::NoSuchEntry => Missing::Odd(format!(
                "Doma Keys has no “{entry}” with {}, which {} names.",
                fields.join(", "),
                file.display()
            )),
            why => Missing::Keys(why),
        })?;
        for (name, _, of) in own {
            let value = given.iter().find(|(given, _)| given == of);
            found.extend(value.map(|(_, value)| (name.clone(), value.clone())));
        }
    }
    Ok(found)
}

/// If the command crashes, systemd writes its whole environment into the journal, and every program of the owner can read that. With a limit of 0
/// it does that, too. With 1, the kernel doesn't tell it. Whoever wants to look into a crash can raise it again with `ulimit -c`.
fn crashes_quietly() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let limit = Rlimit {
        current: Some(1),
        ..getrlimit(Resource::Core)
    };
    if let Err(error) = setrlimit(Resource::Core, limit) {
        tracing::debug!("a crash would show the values: {error}");
    }
}

/// Runs it and gives back how it ended. Somebody at a terminal gets the command itself, with its colors and questions. Where the output
/// goes to a program or a file, the values in it are hidden.
pub fn run(mut command: Command, values: &Values) -> io::Result<i32> {
    crashes_quietly();
    command.envs(values.iter().map(|(name, value)| (name, value.reveal())));
    let (out, err) = (io::stdout(), io::stderr());
    let (hide_out, hide_err) = (!out.is_terminal(), !err.is_terminal());
    if !hide_out && !hide_err {
        return Err(command.exec());
    }
    let identity = |of: &dyn AsFd| fstat(of).map(|it| (it.st_dev, it.st_ino)).ok();
    let mut pipes: Vec<(PipeReader, OwnedFd)> = Vec::new();
    // `2>&1` stays in order only if both go through the same pipe.
    if hide_out && hide_err && identity(&out) == identity(&err) {
        let (read, write) = io::pipe()?;
        command
            .stdout(Stdio::from(write.try_clone()?))
            .stderr(Stdio::from(write));
        pipes.push((read, out.as_fd().try_clone_to_owned()?));
    } else {
        for (hide, to, is_out) in [
            (hide_out, out.as_fd(), true),
            (hide_err, err.as_fd(), false),
        ] {
            if hide {
                let (read, write) = io::pipe()?;
                if is_out {
                    command.stdout(Stdio::from(write))
                } else {
                    command.stderr(Stdio::from(write))
                };
                pipes.push((read, to.try_clone_to_owned()?));
            }
        }
    }
    let signals = Signals::hold()?;
    signals.not_for(&mut command);
    let mut child = command.spawn()?;
    drop(command);
    let process = Pid::from_child(&child);
    signals.pass_on(pidfd_open(process, PidfdFlags::empty())?);
    let status = thread::scope(|scope| {
        for (mut from, to) in pipes {
            scope.spawn(move || {
                let mut to = Hide::new(File::from(to), values);
                let mut bytes = Zeroizing::new(vec![0; 64 * 1024]);
                while let Ok(count @ 1..) = from.read(&mut bytes) {
                    if to.write_all(&bytes[..count]).is_err() {
                        return;
                    }
                }
                let _ = to.finish();
            });
        }
        child.wait()
    })?;
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}

/// Whoever ends this program means the command. This one stays until the command has said its last words.
struct Signals(libc::sigset_t);

impl Signals {
    /// From here on, they wait for [`Signals::pass_on`].
    fn hold() -> io::Result<Signals> {
        // SAFETY: the set is only read once it has been filled.
        unsafe {
            let mut set = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT] {
                libc::sigaddset(&mut set, signal);
            }
            match libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) {
                0 => Ok(Signals(set)),
                error => Err(io::Error::from_raw_os_error(error)),
            }
        }
    }

    /// A command would wait for them for ever, too.
    fn not_for(&self, command: &mut Command) {
        let held = self.0;
        // SAFETY: that is one call to the kernel, without memory from before the fork.
        unsafe {
            command.pre_exec(move || {
                match libc::sigprocmask(libc::SIG_UNBLOCK, &held, std::ptr::null_mut()) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                }
            });
        }
    }

    fn pass_on(self, to: OwnedFd) {
        thread::spawn(move || {
            loop {
                // SAFETY: the kernel fills it before anybody reads it.
                let (signal, about) = unsafe {
                    let mut about: libc::siginfo_t = std::mem::zeroed();
                    (libc::sigwaitinfo(&self.0, &mut about), about)
                };
                let Some(named) = Signal::from_named_raw(signal) else {
                    continue;
                };
                let now = Timespec::default();
                let has_ended = poll(&mut [PollFd::new(&to, PollFlags::IN)], Some(&now));
                if has_ended.is_ok_and(|ended| ended > 0) {
                    // What it has left in the background still writes, and nobody waits for that any more.
                    std::process::exit(128 + signal);
                }
                // Ctrl+C in a terminal gets to the command without help.
                if about.si_code != libc::SI_KERNEL {
                    let _ = pidfd_send_signal(&to, named);
                }
            }
        });
    }
}

/// Writes on what it gets, without the values. It keeps back only what may be the beginning of one.
pub struct Hide<W: Write> {
    to: W,
    values: Vec<Zeroizing<Vec<u8>>>,
    kept: Zeroizing<Vec<u8>>,
}

impl<W: Write> Hide<W> {
    pub fn new(to: W, values: &Values) -> Hide<W> {
        let lines = values
            .iter()
            .flat_map(|(_, value)| std::iter::once(value.reveal()).chain(value.reveal().lines()));
        let long = lines.map(str::trim).filter(|value| value.len() >= SHORTEST);
        let mut values: Vec<_> = long
            .map(|value| Zeroizing::new(value.as_bytes().to_vec()))
            .collect();
        // A longer value may begin with a shorter one.
        values.sort_by_key(|value| std::cmp::Reverse(value.len()));
        values.dedup();
        Hide {
            to,
            values,
            kept: Zeroizing::default(),
        }
    }

    fn pass(&mut self, is_end: bool) -> io::Result<()> {
        let bytes = Zeroizing::new(std::mem::take(&mut *self.kept));
        let (mut at, mut from) = (0, 0);
        while at < bytes.len() {
            let rest = &bytes[at..];
            if !is_end
                && self
                    .values
                    .iter()
                    .any(|value| rest.len() < value.len() && value.starts_with(rest))
            {
                break;
            }
            if let Some(value) = self.values.iter().find(|value| rest.starts_with(value)) {
                self.to.write_all(&bytes[from..at])?;
                self.to.write_all(HIDDEN)?;
                at += value.len();
                from = at;
            } else {
                at += 1;
            }
        }
        self.to.write_all(&bytes[from..at])?;
        self.kept.extend(&bytes[at..]);
        self.to.flush()
    }

    pub fn finish(mut self) -> io::Result<W> {
        self.pass(true)?;
        Ok(self.to)
    }
}

impl<W: Write> Write for Hide<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.kept.extend(bytes);
        self.pass(false)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::Secret;

    #[test]
    fn a_value_is_hidden_wherever_the_output_is_cut() {
        let values: Values = vec![
            ("A".into(), Secret::new("sk_live_123456")),
            ("B".into(), Secret::new("sk_live_")),
            ("C".into(), Secret::new("true")),
        ];
        let text = b"key=sk_live_123456, sk_live_12 true sk_l";
        for cut in 0..text.len() {
            let mut hide = Hide::new(Vec::new(), &values);
            hide.write_all(&text[..cut]).unwrap();
            hide.write_all(&text[cut..]).unwrap();
            let shown = String::from_utf8(hide.finish().unwrap()).unwrap();
            assert_eq!(
                shown, "key=<hidden by Doma Keys>, <hidden by Doma Keys>12 true sk_l",
                "{cut}"
            );
        }
    }
}
