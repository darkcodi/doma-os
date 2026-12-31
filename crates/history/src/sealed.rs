//! Carries the sealed files of Doma Keys to the owner's repository and back.
//!
//! This part can't open them and decides nothing. It gets the whole set, and gives back what the set should be instead.
//! The set has a history of its own beside the profile's, so going back in History never brings back an old password.
//!
//! It is under `refs/doma/keys`, and not among the branches. An older Doma, `git clone` and the pages of the Git host
//! don't show it there, and nobody merges it or tidies it away by mistake.

use crate::cancel::Cancel;
use crate::error::{Error, Result};
use crate::git::Output;
use crate::remote::{explain, parse, web_address};
use crate::repository::Repository;
use crate::tree::{Entry, Id, Kind, Name, Tree};
use std::collections::BTreeMap;

/// Where the set is, in the owner's repository.
const THERE: &str = "refs/doma/keys";
/// The same as of the last look, on this computer.
const HERE: &str = "refs/doma/sealed";

/// No file of a set is larger, and no set of Doma Keys. What Git has as a few bytes can be gigabytes afterwards.
const LARGEST: usize = 1 << 20;
const MOST: usize = 48 << 20;

/// The files by their paths, as they are in the owner's repository.
#[derive(Debug, Clone, Default)]
pub struct Sealed {
    /// `None` if nobody has sent any yet.
    tip: Option<Id>,
    pub files: BTreeMap<String, Vec<u8>>,
    /// What Git calls them, so that only new ones are written.
    ids: BTreeMap<String, Id>,
}

/// How sending ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedSent {
    Done,
    /// Another computer was faster. Get the set again, take it in, and send what comes out of that.
    NeedsTheirs,
    /// Strangers can read the repository, so nothing has left.
    NotPrivate,
    /// Nobody can find out who reads it, because the server only speaks SSH. The owner has to say it.
    NobodyKnows,
    /// The server lets this computer read, and not write.
    MayNotSend,
}

impl Repository {
    /// Gets the set. Changes nothing in the profile.
    pub fn get_sealed(&self, address: &str, cancel: &Cancel) -> Result<Sealed> {
        const DOING: &str = "look for new keys";
        let address = parse(address)?;
        let output = {
            let _network = self.network()?;
            self.on_the_network(DOING, &address, cancel)?
                .args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head"])
                .args(["--no-auto-maintenance", "--no-recurse-submodules", "--"])
                .arg(address.whole)
                // Also if it isn't a later version. Whoever takes it in finds out.
                .arg(format!("+{THERE}:{HERE}"))
                .output()?
        };
        if !output.success {
            if nothing_there(&output) {
                return Ok(Sealed::default());
            }
            return Err(explain(self, DOING, &address, &output));
        }
        let turn = self.turn()?;
        let Some(tip) = turn.commit_at(HERE)? else {
            return Ok(Sealed::default());
        };
        let store = turn.passing()?;
        let tree = store.full_tree(&tip)?;
        let mut ids: BTreeMap<String, Id> = tree
            .iter()
            .filter_map(|(name, entry)| Some((name.as_str()?.to_owned(), entry.id.clone())))
            .collect();
        let mut contents = Vec::with_capacity(ids.len());
        let mut left = MOST;
        store.each(&ids.values().collect::<Vec<_>>(), |_, size, content| {
            let broken = |said: String| Error::Git {
                doing: DOING.into(),
                said,
            };
            let mut file = Vec::new();
            // Nobody can use the others, so they stay empty, and the next set puts something else there.
            if size <= LARGEST as u64 {
                let read = content.read_to_end(&mut file);
                read.map_err(|error| broken(error.to_string()))?;
            }
            left = left.checked_sub(file.len()).ok_or_else(|| {
                broken("What is there can't be from Doma Keys. It is far too large.".into())
            })?;
            contents.push(file);
            Ok(())
        })?;
        let files: BTreeMap<String, Vec<u8>> = ids.keys().cloned().zip(contents).collect();
        ids.retain(|path, _| !files[path].is_empty());
        Ok(Sealed {
            tip: Some(tip),
            files,
            ids,
        })
    }

    /// Puts this set in the place of the one that [`Repository::get_sealed`] got. Nothing leaves if there is another one by
    /// now, and if strangers can read the repository.
    ///
    /// `only_the_owner_reads_it`: the owner has said so about a server that can't be asked. A server that says something else counts more.
    pub fn send_sealed(
        &self,
        address: &str,
        there: &Sealed,
        files: &BTreeMap<String, Vec<u8>>,
        only_the_owner_reads_it: bool,
        cancel: &Cancel,
    ) -> Result<SealedSent> {
        const DOING: &str = "send your keys";
        // Each time, because the owner can open a repository to everybody with one click on a page.
        let web = web_address(address, &parse(address)?);
        match (self.strangers_can_read(address, cancel)?, web) {
            (Some(true), _) => return Ok(SealedSent::NotPrivate),
            // A folder or a drive has no strangers.
            (Some(false), _) | (None, None) => {}
            (None, Some(web)) => {
                // Such a host has web pages. If they say nothing right now, they will later.
                if ALWAYS_ASKED.iter().any(|host| web.starts_with(host)) {
                    let host = parse(&web)?.host().to_owned();
                    return Err(Error::Unreachable { host });
                }
                if !only_the_owner_reads_it {
                    return Ok(SealedSent::NobodyKnows);
                }
            }
        }
        let address = parse(address)?;
        let commit = {
            let turn = self.turn()?;
            let store = turn.lasting()?;
            let mut tree = Tree::new();
            for (path, content) in files {
                let id = match (there.files.get(path), there.ids.get(path)) {
                    (Some(same), Some(id)) if same == content => id.clone(),
                    _ => store.write(content)?,
                };
                let kind = Kind::File;
                tree.insert(Name::from(path.as_str()), Entry { kind, id });
            }
            let tree = store.write_full(&tree)?;
            // The same words each time. Who has changed what is only in the sealed files.
            let mut call = store.call(DOING).arg("commit-tree");
            if let Some(tip) = &there.tip {
                call = call.args(["-p", tip.as_str()]);
            }
            let id = call
                .args(["-m", "Keys", tree.as_str()])
                .env("GIT_AUTHOR_NAME", "Doma Keys")
                .env("GIT_AUTHOR_EMAIL", "keys@doma.invalid")
                .env("GIT_COMMITTER_NAME", "Doma Keys")
                .env("GIT_COMMITTER_EMAIL", "keys@doma.invalid")
                .text()?;
            store.id(DOING, &id)?
        };
        let _network = self.network()?;
        let output = self
            .on_the_network(DOING, &address, cancel)?
            .args(["push", "--porcelain", "--no-verify", "--no-follow-tags"])
            .arg("--")
            .arg(address.whole)
            .arg(format!("{}:{THERE}", commit.as_str()))
            .output()?;
        if output.success {
            return Ok(SealedSent::Done);
        }
        if WRITES_NOTHING
            .iter()
            .any(|words| output.said.contains(words))
        {
            return Ok(SealedSent::MayNotSend);
        }
        let answer = output.text();
        match answer.lines().find(|line| line.starts_with('!')) {
            // Without a branch there is nothing to compare with, so Git says it in other words.
            Some(line) if line.contains("[rejected]") || line.contains("already exists") => {
                Ok(SealedSent::NeedsTheirs)
            }
            Some(line) => Err(Error::PushRefused(
                line.rsplit('\t').next().unwrap_or(line).into(),
            )),
            None => match explain(self, DOING, &address, &output) {
                // It has just let this computer read.
                Error::NotLetIn { .. } | Error::NoRepository(_) => Ok(SealedSent::MayNotSend),
                error => Err(error),
            },
        }
    }
}

const ALWAYS_ASKED: [&str; 4] = [
    "https://github.com/",
    "https://gitlab.com/",
    "https://codeberg.org/",
    "https://bitbucket.org/",
];

/// How GitHub, GitLab, Forgejo and Bitbucket say that a key may only read.
const WRITES_NOTHING: [&str; 6] = [
    "marked as read only",
    ".git denied to",
    "not allowed to push",
    "does not have write access",
    "not authorized to write",
    "Write access to repository not granted",
];

fn nothing_there(output: &Output) -> bool {
    output.said.contains("couldn't find remote ref")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// `git` with something else in the place of `ssh`, which speaks for a server that this computer reaches only like that.
    fn repository(folder: &Path, server: &str) -> Repository {
        let ssh = folder.join("ssh");
        std::fs::write(&ssh, server).unwrap();
        std::fs::set_permissions(&ssh, PermissionsExt::from_mode(0o755)).unwrap();
        let options = Options {
            computer: Some("pc".into()),
            ssh,
            ..Options::default()
        };
        Repository::open(&folder.join("profile"), options).unwrap()
    }

    fn files(text: &str) -> BTreeMap<String, Vec<u8>> {
        BTreeMap::from([("mark".into(), text.into())])
    }

    #[test]
    fn a_server_that_only_speaks_ssh_gets_nothing_before_the_owner_says_so() {
        let folder = tempfile::tempdir().unwrap();
        let host = folder.path().join("host.git");
        let made = std::process::Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&host)
            .status();
        assert!(made.unwrap().success());
        // The last word is the command for the server.
        let server = "#!/bin/sh\nfor last; do :; done\nexec sh -c \"$last\"\n";
        let repository = repository(folder.path(), server);
        let address = format!("ssh://nas.invalid{}", host.display());
        let cancel = Cancel::new();
        let there = repository.get_sealed(&address, &cancel).unwrap();
        let send = |only_the_owner, text| {
            let sent =
                repository.send_sealed(&address, &there, &files(text), only_the_owner, &cancel);
            sent.unwrap()
        };
        assert_eq!(send(false, "x"), SealedSent::NobodyKnows);
        assert!(
            repository
                .get_sealed(&address, &cancel)
                .unwrap()
                .files
                .is_empty()
        );
        assert_eq!(send(true, "x"), SealedSent::Done);
        assert_eq!(
            repository.get_sealed(&address, &cancel).unwrap().files,
            files("x")
        );
        // Somebody else was faster.
        assert_eq!(send(true, "y"), SealedSent::NeedsTheirs);
    }

    /// A few bytes in Git can be gigabytes afterwards. Whoever has the repository must not fill the memory of the service that keeps the profile, and
    /// the next set has to take the place of that.
    #[test]
    fn what_is_far_too_large_never_gets_into_the_memory() {
        let folder = tempfile::tempdir().unwrap();
        let host = folder.path().join("host.git");
        let made = std::process::Command::new("git")
            .args(["init", "--quiet", "--bare"])
            .arg(&host)
            .status();
        assert!(made.unwrap().success());
        let repository = repository(folder.path(), "");
        let address = host.to_str().unwrap();
        let cancel = Cancel::new();
        let get = || repository.get_sealed(address, &cancel).unwrap();
        let send = |files: &BTreeMap<String, Vec<u8>>| {
            repository.send_sealed(address, &get(), files, false, &cancel)
        };
        let mut set = files("x");
        set.insert("large".into(), vec![0; LARGEST + 1]);
        assert_eq!(send(&set).unwrap(), SealedSent::Done);
        let there = get();
        assert_eq!(there.files["mark"], b"x");
        assert!(there.files["large"].is_empty());
        set.insert("large".into(), Vec::new());
        assert_eq!(send(&set).unwrap(), SealedSent::Done);
        assert!(get().files["large"].is_empty());
        // Many of them, each small enough.
        for at in 0..=MOST / LARGEST {
            set.insert(at.to_string(), vec![at as u8; LARGEST]);
        }
        assert_eq!(send(&set).unwrap(), SealedSent::Done);
        assert!(repository.get_sealed(address, &cancel).is_err());
    }

    #[test]
    fn a_key_that_may_only_read_is_told_apart_from_a_missing_network() {
        let folder = tempfile::tempdir().unwrap();
        let says = |words: &str| {
            let folder = tempfile::tempdir_in(folder.path()).unwrap();
            let server = format!("#!/bin/sh\necho '{words}' >&2\nexit 1\n");
            let repository = repository(folder.path(), &server);
            repository.send_sealed(
                "ssh://git@nas.invalid/a.git",
                &Sealed::default(),
                &files("x"),
                true,
                &Cancel::new(),
            )
        };
        for words in [
            "ERROR: The key you are authenticating with has been marked as read only.",
            "ERROR: Permission to sam/doma.git denied to deploy key",
            "remote: This deploy key does not have write access to this project.",
            "git@nas.invalid: Permission denied (publickey).",
        ] {
            assert!(matches!(says(words), Ok(SealedSent::MayNotSend)), "{words}");
        }
        let gone = says("ssh: Could not resolve hostname nas.invalid: Name or service not known");
        assert!(matches!(gone, Err(Error::Unreachable { .. })), "{gone:?}");
    }
}
