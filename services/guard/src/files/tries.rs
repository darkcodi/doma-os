//! On a virtual screen nobody is root, so nothing stops a program from opening a file. There, one that wants to be stopped asks here first
//! (`doma-fake guard-wish open FILE`), and gets the answer that the kernel would give it. Everything after that is as on a real computer:
//! the note, the balloon, the question, and what is allowed from then on.
//!
//! **It is only a stand-in.** What the kernel really does is in `crates/protected`.

use super::Files;
use super::kernel::{Pretended, Seen};
use doma_bus::Error;
use doma_protected::{Doubt, Hook, Process, Reach, Refusal, Thing, running_for};
use doma_who::Chain;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zbus::message::Header;

pub struct Tries {
    pub files: Arc<Files>,
    pub kernel: Pretended,
}

#[zbus::interface(name = "os.doma.PretendedKernel1")]
impl Tries {
    /// Whether the kernel would let whoever calls this open the file.
    async fn opens(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        file: PathBuf,
    ) -> Result<bool, Error> {
        let gone = || Error::NotFound("Whoever asked for this has ended.".into());
        let sender = header.sender().ok_or_else(gone)?;
        let caller = doma_guard::caller(bus, &self.files.guard.reader, sender).await;
        let (chain, _held) = caller.ok_or_else(gone)?;
        let refused = self.kernel.seen().refuses(&chain, &file);
        let Some(thing) = refused else {
            return Ok(true);
        };
        let processes = chain.programs.iter().map(|one| Process {
            id: one.key().0,
            since: one.key().1,
            name: one.name.chars().take(15).collect(),
        });
        let note = Refusal {
            thing,
            what: Hook::Open,
            doubt: Doubt::None,
            processes: processes.collect(),
            program: chain.first().file.clone().unwrap_or_default(),
            file,
        };
        self.files.heard(vec![note]).await;
        Ok(false)
    }
}

impl Seen {
    /// The innermost protected folder around the file counts, then the names that stay open in there, then who may.
    fn refuses(&self, chain: &Chain, file: &Path) -> Option<Thing> {
        let mut place = file.canonicalize().ok()?;
        if place.is_dir() {
            return None;
        }
        let mut below = String::new();
        let thing = loop {
            let held = std::fs::File::open(&place).ok()?;
            let number = super::kernel::number(held.as_fd()).ok()?;
            if let Some(thing) = self.protected.get(&number) {
                break *thing;
            }
            below = place.file_name()?.to_string_lossy().into_owned();
            place.pop();
        };
        let mut open = self.open.iter().filter(|(of, _)| *of == thing);
        let is_open = open.any(|(_, pattern)| match pattern.split_once('*') {
            Some(("", end)) => below.ends_with(end),
            Some((begin, _)) => below.starts_with(begin),
            None => below == *pattern,
        });
        let first = chain.first();
        let is_listed = |program: &PathBuf| self.allowed.contains(&(program.clone(), thing));
        let mut above = chain.programs.iter().enumerate();
        let may = is_open
            || first.file.as_ref().is_some_and(is_listed)
            || above.any(|(at, one)| {
                let Some((until, reach)) = self.processes.get(&(one.key(), thing)) else {
                    return false;
                };
                let reaches = at == 0
                    || *reach == Reach::Family as u8
                    || (*reach == Reach::Copies as u8 && at == 1 && one.file == first.file);
                reaches && until.is_none_or(|until| until > running_for())
            });
        (!may).then_some(thing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::kernel::Kernel;
    use doma_who::Reader;
    use doma_who::fake;
    use std::time::Duration;

    #[test]
    fn it_decides_as_the_kernel_does() {
        let folder = tempfile::tempdir().unwrap();
        let ssh = folder.path().join("ssh");
        std::fs::create_dir(&ssh).unwrap();
        for name in ["work", "work.pub", "config~"] {
            std::fs::write(ssh.join(name), "").unwrap();
        }
        let outside = folder.path().join("letter");
        std::fs::write(&outside, "").unwrap();
        let reader = Reader::new(fake::proc(folder.path(), &fake::claude(4000)), vec![]);
        let chain = reader.of_pid(4000).unwrap();
        let mut kernel = Pretended::default();
        let held = std::fs::File::open(&ssh).unwrap();
        kernel.protect(held.as_fd(), 3, false).unwrap();
        kernel.leave_open(3, "config*").unwrap();
        kernel.leave_open(3, "*.pub").unwrap();
        let refuses = |kernel: &Pretended, file: &Path| kernel.seen().refuses(&chain, file);
        assert_eq!(refuses(&kernel, &ssh.join("work")), Some(3));
        for open in [&ssh, &outside, &ssh.join("work.pub"), &ssh.join("config~")] {
            assert_eq!(refuses(&kernel, open), None, "{open:?}");
        }
        // Whoever has started it, but not only by itself, and not for ever.
        let above = chain.programs.last().unwrap().key();
        let later = Some(running_for() + Duration::from_secs(60));
        for (until, reach, expected) in [
            (later, Reach::Family, None),
            (later, Reach::Itself, Some(3)),
            (Some(Duration::ZERO), Reach::Family, Some(3)),
        ] {
            kernel.allow_process(above, 3, until, reach).unwrap();
            assert_eq!(refuses(&kernel, &ssh.join("work")), expected, "{reach:?}");
        }
        kernel.take_back_process(above, 3).unwrap();
        let program = chain.first().file.clone().unwrap();
        kernel.allow(&program, 3).unwrap();
        assert_eq!(refuses(&kernel, &ssh.join("work")), None);
    }
}
