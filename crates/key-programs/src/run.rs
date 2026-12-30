//! `doma keys run -- command`: a command with the values of a project in its environment.
//!
//! The command and all that it starts have the values, and so does every program of the owner that looks into `/proc`. What this is good
//! for: nothing lies in a file, and nothing stands in the output that an agent reads and keeps.

use rustix::fs::fstat;

use std::fs::File;
use std::io::{self, IsTerminal, PipeReader, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, Stdio};
use std::thread;
use zeroize::Zeroizing;

pub type Values = Vec<(String, Zeroizing<String>)>;
/// Shorter values are words such as `true`, and hiding those would only show what they are.
const SHORTEST: usize = 6;
const HIDDEN: &[u8] = b"<hidden by Doma Keys>";

/// What a `.env` says that comes from Doma Keys: `DATABASE_URL=doma://shop/DATABASE_URL`. Gives the names in there, with entry and value.
pub fn references(env: &str) -> Vec<(String, String, String)> {
    let line = |line: &str| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (name, value) = line.split_once('=').filter(|_| !line.starts_with('#'))?;
        let (entry, of) = value
            .trim()
            .trim_matches(['"', '\''])
            .strip_prefix("doma://")?
            .split_once('/')?;
        Some((name.trim().into(), entry.into(), of.into()))
    };
    env.lines().filter_map(line).collect()
}

/// Runs it and gives back how it ended. Somebody at a terminal gets the command itself, with its colors and questions. Where the output
/// goes to a program or a file, the values in it are hidden.
pub fn run(mut command: Command, values: &Values) -> io::Result<i32> {
    command.envs(values.iter().map(|(name, value)| (name, value.as_str())));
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
    signals.pass_on(child.id());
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

    fn pass_on(self, to: u32) {
        thread::spawn(move || {
            loop {
                // SAFETY: the kernel fills it before anybody reads it, and the number is that of a child that nobody has waited for.
                unsafe {
                    let mut about: libc::siginfo_t = std::mem::zeroed();
                    let signal = libc::sigwaitinfo(&self.0, &mut about);
                    // Ctrl+C in a terminal gets to the command without help.
                    if signal > 0 && about.si_code != libc::SI_KERNEL {
                        libc::kill(to as libc::pid_t, signal);
                    }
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
            .flat_map(|(_, value)| std::iter::once(value.as_str()).chain(value.lines()));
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
        let bytes = std::mem::take(&mut *self.kept);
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

    #[test]
    fn a_value_is_hidden_wherever_the_output_is_cut() {
        let values: Values = vec![
            ("A".into(), Zeroizing::new("sk_live_123456".into())),
            ("B".into(), Zeroizing::new("sk_live_".into())),
            ("C".into(), Zeroizing::new("true".into())),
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

    #[test]
    fn references_are_found_in_a_file() {
        let env = "PORT=80\nA=doma://shop/DATABASE_URL\nexport B=\"doma://shop/KEY\"\n# C=doma://x/y\nD=doma://no";
        let found = references(env);
        assert_eq!(found[0], ("A".into(), "shop".into(), "DATABASE_URL".into()));
        assert_eq!(found[1], ("B".into(), "shop".into(), "KEY".into()));
        assert_eq!(found.len(), 2);
    }
}
