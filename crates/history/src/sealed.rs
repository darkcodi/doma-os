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
        let ids: BTreeMap<String, Id> = tree
            .iter()
            .filter_map(|(name, entry)| Some((name.as_str()?.to_owned(), entry.id.clone())))
            .collect();
        let contents = store.read(&ids.values().collect::<Vec<_>>())?;
        let files = ids.keys().cloned().zip(contents).collect();
        Ok(Sealed {
            tip: Some(tip),
            files,
            ids,
        })
    }

    /// Puts this set in the place of the one that [`Repository::get_sealed`] got. Refuses if there is another one by
    /// now, and if strangers can read the repository, or nobody knows whether they can.
    pub fn send_sealed(
        &self,
        address: &str,
        there: &Sealed,
        files: &BTreeMap<String, Vec<u8>>,
        cancel: &Cancel,
    ) -> Result<SealedSent> {
        const DOING: &str = "send your keys";
        // Each time, because the owner can open a repository to everybody with one click on a page.
        match self.strangers_can_read(address, cancel)? {
            Some(true) => return Err(Error::PushRefused(OPEN.into())),
            None if web_address(address, &parse(address)?).is_some() => {
                return Err(Error::PushRefused(UNKNOWN.into()));
            }
            _ => {}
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
        let answer = output.text();
        match answer.lines().find(|line| line.starts_with('!')) {
            // Without a branch there is nothing to compare with, so Git says it in other words.
            Some(line) if line.contains("[rejected]") || line.contains("already exists") => {
                Ok(SealedSent::NeedsTheirs)
            }
            Some(line) => Err(Error::PushRefused(
                line.rsplit('\t').next().unwrap_or(line).into(),
            )),
            None => Err(explain(self, DOING, &address, &output)),
        }
    }
}

const OPEN: &str = "Anybody can read it. Your keys only go into a private one.";
const UNKNOWN: &str = "Doma can't find out right now whether strangers can read it.";

fn nothing_there(output: &Output) -> bool {
    output.said.contains("couldn't find remote ref")
}
