//! The owner's repository on another computer: looking for new versions, and pushing.
//!
//! Nothing here ever asks for a password. SSH uses the owner's key for Doma and no other, and says no instead of
//! asking. Nobody waits for the network but the caller: the repository is free in the meantime.

use crate::cancel::Cancel;
use crate::error::{Error, Result, at, at_os};
use crate::git::{Output, without_passwords};
use crate::repository::{BeforePush, Options, Outgoing, Repository, Turn, refs};
use crate::step::Step;
use crate::tree::Id;
use doma_bus::types::{IncomingFrom, SharedFile};
use std::collections::BTreeMap;
use std::fs::File;

/// How a push ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushed {
    /// The repository has all versions now. This many were new to it.
    Done { versions: u32 },
    /// The repository has versions that this computer doesn't. Get the changes first.
    NeedsChanges,
}

/// An address that Git can use, and the name of the server for messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Address<'a> {
    pub(crate) whole: &'a str,
    host: String,
    ssh: bool,
}

impl Address<'_> {
    pub(crate) fn host(&self) -> &str {
        &self.host
    }
}

/// What Git may speak. Everything else would start another program.
const PROTOCOLS: &str = "https:http:ssh:git:file";

pub(crate) fn parse(address: &str) -> Result<Address<'_>> {
    let bad = || Error::BadAddress(without_passwords(address));
    if address.is_empty() || address.starts_with('-') || address.chars().any(char::is_control) {
        return Err(bad());
    }
    let host = |authority: &str| {
        let host = authority.rsplit('@').next().unwrap_or(authority);
        match host.strip_prefix('[').and_then(|v6| v6.split_once(']')) {
            Some((v6, _)) => v6.to_owned(),
            None => host.split(':').next().unwrap_or(host).to_owned(),
        }
    };
    if let Some((scheme, rest)) = address.split_once("://") {
        if !PROTOCOLS.split(':').any(|known| known == scheme) {
            return Err(bad());
        }
        let host = host(rest.split('/').next().unwrap_or(rest));
        // SSH would take such a name for an option.
        if host.starts_with('-') || host.is_empty() && scheme != "file" {
            return Err(bad());
        }
        return Ok(Address {
            whole: address,
            host,
            ssh: scheme == "ssh",
        });
    }
    if address.starts_with('/') {
        return Ok(Address {
            whole: address,
            host: address.into(),
            ssh: false,
        });
    }
    // `git@example.org:doma.git`. `ext::sh -c …` runs a program and isn't an address.
    match address.split_once(':') {
        Some((authority, path))
            if !authority.contains('/') && !path.is_empty() && !path.starts_with(':') =>
        {
            let host = host(authority);
            if host.is_empty() || host.starts_with('-') || authority.starts_with('-') {
                return Err(bad());
            }
            Ok(Address {
                whole: address,
                host,
                ssh: true,
            })
        }
        _ => Err(bad()),
    }
}

/// The command that Git runs through a shell to reach a server.
fn ssh_command(options: &Options) -> String {
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    // SSH replaces `%h` and the like in these paths.
    let path = |path: &std::path::Path| quoted(&path.to_string_lossy().replace('%', "%%"));
    let mut command = quoted(&options.ssh.to_string_lossy());
    if let Some(key) = &options.key {
        // No agent: Doma Keys would ask the owner, who may not be there.
        command.push_str(&format!(
            " -i {} -o IdentitiesOnly=yes -o IdentityAgent=none",
            path(key)
        ));
    }
    if let Some(known) = &options.known_hosts {
        let known = known.to_string_lossy().replace('%', "%%");
        command.push_str(&format!(
            " -o {}",
            quoted(&format!("UserKnownHostsFile=\"{known}\""))
        ));
    }
    for option in [
        // Never a question. Whoever would have to answer it may not be there.
        "BatchMode=yes",
        // The first contact with a server is trusted, a server with another key than before never is.
        "StrictHostKeyChecking=accept-new",
        "ConnectTimeout=20",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=4",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "ControlMaster=no",
        "ControlPath=none",
        "LogLevel=ERROR",
    ] {
        command.push_str(" -o ");
        command.push_str(option);
    }
    command
}

/// What went wrong with the network, in words that help.
pub(crate) fn explain(
    repository: &Repository,
    doing: &str,
    address: &Address,
    output: &Output,
) -> Error {
    let host = address.host.clone();
    let says = |words: &[&str]| words.iter().any(|word| output.said.contains(word));
    if says(&[
        "REMOTE HOST IDENTIFICATION HAS CHANGED",
        "Host key verification failed",
    ]) {
        Error::OtherHostKey { host }
    } else if says(&[
        "Permission denied (",
        "Authentication failed",
        "could not read Username",
        "could not read Password",
        "Too many authentication failures",
        "returned error: 403",
    ]) {
        Error::NotLetIn { host }
    } else if says(&[
        "Could not resolve host",
        "Connection refused",
        "Connection timed out",
        "Operation timed out",
        "Connection reset",
        "Connection closed",
        "Network is unreachable",
        "No route to host",
        "Failed to connect",
        "Couldn't connect to server",
        "Could not connect to server",
        "not responding",
    ]) {
        Error::Unreachable { host }
    } else if says(&[
        "not found",
        "does not appear to be a git repository",
        "does not exist",
    ]) {
        Error::NoRepository(without_passwords(address.whole))
    } else {
        repository.git.failed(doing, output)
    }
}

impl Repository {
    /// Everything on the network goes one after the other, without taking the repository from anybody else.
    pub(crate) fn network(&self) -> Result<File> {
        let path = self.own.join("network");
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(at(&path))?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)
            .map_err(at_os(&path))?;
        Ok(lock)
    }

    pub(crate) fn on_the_network<'a>(
        &'a self,
        doing: &'a str,
        address: &Address,
        cancel: &'a Cancel,
    ) -> Result<crate::git::Call<'a>> {
        if let (true, Some(key)) = (address.ssh, &self.options.key)
            && !key.exists()
        {
            return Err(Error::NoKey(key.clone()));
        }
        Ok(self
            .git
            .call(doing)
            .env("GIT_SSH_COMMAND", ssh_command(&self.options))
            .env("GIT_SSH_VARIANT", "ssh")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GIT_ALLOW_PROTOCOL", PROTOCOLS)
            .cancel(cancel))
    }

    pub(crate) fn fetch(&self, address: &str, cancel: &Cancel) -> Result<()> {
        const DOING: &str = "look for new versions";
        let address = parse(address)?;
        let _network = self.network()?;
        let fetch = || -> Result<Output> {
            self.on_the_network(DOING, &address, cancel)?
                .args([
                    "fetch",
                    "--quiet",
                    "--prune",
                    "--no-tags",
                    "--no-write-fetch-head",
                ])
                .args(["--no-auto-maintenance", "--no-recurse-submodules", "--"])
                .arg(address.whole)
                .arg(format!("+refs/heads/*:{}*", refs::REMOTE))
                .output()
        };
        let mut output = fetch()?;
        if output.said.contains(".lock': File exists") && self.remove_stale_locks(false) {
            output = fetch()?;
        }
        if output.success {
            Ok(())
        } else {
            Err(explain(self, DOING, &address, &output))
        }
    }

    /// Looks for versions from other computers. Fetches them, and changes nothing here.
    pub fn look(&self, address: &str, cancel: &Cancel) -> Result<Vec<IncomingFrom>> {
        self.fetch(address, cancel)?;
        self.turn()?.siblings()?;
        self.incoming_from()
    }

    /// Versions that were found the last time and aren't here yet, by the computer they come from. Doesn't use the
    /// network.
    pub fn incoming_from(&self) -> Result<Vec<IncomingFrom>> {
        let turn = self.turn()?;
        let Some(there) = turn.there()? else {
            return Ok(Vec::new());
        };
        let mut found: BTreeMap<String, u32> = BTreeMap::new();
        for commit in turn.new_there(&there)? {
            // What another computer got from others is counted where it was made.
            if commit.parents.len() < 2 {
                *found.entry(commit.computer).or_default() += 1;
            }
        }
        let found = found.into_iter();
        Ok(found
            .map(|(computer, versions)| IncomingFrom { computer, versions })
            .collect())
    }

    /// Pushes every version to the owner's repository. Uncommitted changes and versions that belong to this computer
    /// alone stay here. Never overwrites anything there.
    pub fn push(&self, address: &str, cancel: &Cancel) -> Result<Pushed> {
        self.push_versions(address, cancel, None)
    }

    /// Every version up to the exact tip we send must have been made for this
    /// destination with automatic pushes on. Git always sends the ancestors too.
    pub fn push_known(
        &self,
        address: &str,
        cancel: &Cancel,
        versions: &[String],
    ) -> Result<Pushed> {
        self.push_versions(address, cancel, Some(versions))
    }

    fn push_versions(
        &self,
        address: &str,
        cancel: &Cancel,
        known: Option<&[String]>,
    ) -> Result<Pushed> {
        for attempt in 0..=2 {
            let result = self.send_versions(address, cancel, known)?;
            if result != Pushed::NeedsChanges || self.git.prefix.is_none() || attempt == 2 {
                return Ok(result);
            }
            self.fetch(address, cancel)?;
            if !self.turn()?.siblings()? {
                return Ok(Pushed::NeedsChanges);
            }
        }
        Ok(Pushed::NeedsChanges)
    }

    fn send_versions(
        &self,
        address: &str,
        cancel: &Cancel,
        known: Option<&[String]>,
    ) -> Result<Pushed> {
        const DOING: &str = "push your versions";
        let address = parse(address)?;
        let (head, there, branch, versions) = {
            let turn = self.turn()?;
            let Some(head) = turn.head()? else {
                return Ok(Pushed::Done { versions: 0 });
            };
            let there = turn.there()?;
            let known_there = there.as_ref().map(|id| format!("^{id}"));
            let mut range = vec![head.as_str()];
            range.extend(known_there.as_deref());
            let outgoing = turn.log(&range, &[])?;
            if let Some(known) = known {
                if outgoing.is_empty() {
                    return Ok(Pushed::Done { versions: 0 });
                }
                let integrations = turn.list("refs/doma/siblings/")?;
                if outgoing.iter().any(|c| {
                    !known.contains(&c.id.to_string())
                        && !integrations.values().any(|id| id == &c.id)
                }) {
                    return Err(Error::PushRefused(
                        "Earlier versions need a manual push in Your changes.".into(),
                    ));
                }
            }
            (
                head,
                there,
                turn.branch()?,
                u32::try_from(outgoing.len()).unwrap_or(u32::MAX),
            )
        };
        // It can ask somebody, so nothing else waits for it.
        if let Some(BeforePush(check)) = self.options.before_push.as_ref().filter(|_| versions > 0)
        {
            check(&Outgoing {
                git: &self.options.git,
                folder: &self.git.dir,
                address: address.whole,
                newest: head.as_str(),
                there: there.as_ref().map(|id| id.as_str()),
                cancel,
            })
            .map_err(Error::Held)?;
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
        }
        let _network = self.network()?;
        let output = self
            .on_the_network(DOING, &address, cancel)?
            .args([
                "push",
                "--porcelain",
                "--no-verify",
                "--no-follow-tags",
                "--",
            ])
            .arg(address.whole)
            // This one, even if there is a newer one by now.
            .arg(format!("{head}:refs/heads/{branch}"))
            .output()?;
        if !output.success {
            let answer = output.text();
            let refused = answer.lines().find(|line| line.starts_with('!'));
            return match refused {
                Some(line) if line.contains("[rejected]") => Ok(Pushed::NeedsChanges),
                Some(line) => {
                    let why = line.rsplit('\t').next().unwrap_or(line);
                    let why = why.trim_start_matches("[remote rejected]").trim();
                    Err(Error::PushRefused(why.trim_matches(['(', ')']).into()))
                }
                None => Err(explain(self, DOING, &address, &output)),
            };
        }
        let turn = self.turn()?;
        let name = format!("{}{branch}", refs::REMOTE);
        let step = Step::default().point(&name, turn.resolve(&name)?, Some(head));
        let store = turn.passing()?;
        turn.run(&store, &crate::disk::Disk::default(), &step)?;
        Ok(Pushed::Done { versions })
    }

    /// Whether anybody can read the repository without signing in. `None` if that can't be found out, for example
    /// because the server has no web address or can't be reached. Ask before the first push, and warn.
    pub fn strangers_can_read(&self, address: &str, cancel: &Cancel) -> Result<Option<bool>> {
        const DOING: &str = "find out who can read your repository";
        let parsed = parse(address)?;
        let Some(web) = web_address(address, &parsed) else {
            return Ok(None);
        };
        let stranger = parse(&web)?;
        let output = self
            .git
            .call(DOING)
            .env("GIT_ALLOW_PROTOCOL", "https")
            // As somebody who has nothing to show: no key, no agent, no home folder with a password in it.
            .env("HOME", "/nonexistent")
            .env("SSH_AUTH_SOCK", "")
            .cancel(cancel)
            .args(["ls-remote", "--quiet", "--", &web])
            .output()?;
        if output.success {
            return Ok(Some(true));
        }
        match explain(self, DOING, &stranger, &output) {
            Error::NotLetIn { .. } | Error::NoRepository(_) => Ok(Some(false)),
            _ => Ok(None),
        }
    }

    /// The same for an address that is about to become the one to push to. Doesn't wait long for a host that says nothing,
    /// and `false` if nobody knows.
    pub fn is_open_to_strangers(&self, address: &str) -> bool {
        let cancel = Cancel::new();
        let stops = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(PATIENCE);
            stops.cancel();
        });
        matches!(self.strangers_can_read(address, &cancel), Ok(Some(true)))
    }

    /// Files over this many bytes in versions that haven't been pushed yet. Every Git host has its own limits.
    pub fn large_files(&self, over: u64) -> Result<Vec<SharedFile>> {
        const DOING: &str = "look for large files";
        let turn = self.turn()?;
        let Some(head) = turn.head()? else {
            return Ok(Vec::new());
        };
        let there = turn.commit_at(&format!("{}{}", refs::REMOTE, turn.branch()?))?;
        let not = there.map(|there| format!("^{there}"));
        let call = turn
            .git()
            .call(DOING)
            .args(["rev-list", "--objects", head.as_str()])
            .args(not);
        let objects = call.arg("--").args(turn.git().prefix.iter()).run()?.stdout;
        let sizes = turn
            .git()
            .call(DOING)
            .args([
                "cat-file",
                "--batch-check=%(objecttype) %(objectsize) %(rest)",
            ])
            .input(objects)
            .run()?;
        let sizes = String::from_utf8_lossy(&sizes.stdout).into_owned();
        let mut found: BTreeMap<String, u64> = BTreeMap::new();
        for line in sizes.lines() {
            let Some((size, path)) = line.strip_prefix("blob ").and_then(|l| l.split_once(' '))
            else {
                continue;
            };
            let size = size.parse().unwrap_or(0);
            if size > over {
                let largest = found.entry(path.into()).or_default();
                *largest = size.max(*largest);
            }
        }
        let found = found.into_iter();
        Ok(found
            .map(|(path, size)| SharedFile { path, size })
            .collect())
    }
}

/// How long somebody waits for a host that may have no web address at all.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(15);

/// Where a browser would find the same repository.
pub(crate) fn web_address(address: &str, parsed: &Address) -> Option<String> {
    if parsed.host.starts_with('/') || parsed.host.is_empty() {
        return None;
    }
    let path = match address.split_once("://") {
        Some(("https", rest)) => {
            // With its port, but without a name or password.
            let (authority, path) = rest.split_once('/')?;
            let server = authority.rsplit('@').next()?;
            return Some(format!("https://{server}/{path}"));
        }
        Some(("ssh", rest)) => rest.split_once('/')?.1,
        Some(_) => return None,
        None => address.split_once(':')?.1,
    };
    Some(format!(
        "https://{}/{}",
        parsed.host,
        path.trim_start_matches('/')
    ))
}

impl Turn<'_> {
    /// The newest version in the owner's repository, as of the last look.
    pub(crate) fn there(&self) -> Result<Option<Id>> {
        self.commit_at(&format!("{}{}", refs::REMOTE, self.branch()?))
    }

    /// Versions up to `there` that this computer doesn't have, the newest first.
    pub(crate) fn new_there(&self, there: &Id) -> Result<Vec<crate::versions::Commit>> {
        let not = self.head()?.map(|head| format!("^{head}"));
        let mut what = vec![there.as_str()];
        what.extend(not.as_deref());
        self.log(&what, &[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (address, host, ssh) in [
            ("git@github.com:amber/doma.git", "github.com", true),
            (
                "ssh://git@example.org:2222/~amber/doma",
                "example.org",
                true,
            ),
            ("https://example.org/amber/doma.git", "example.org", false),
            (
                "https://amber:pw@example.org:8443/doma",
                "example.org",
                false,
            ),
            ("server:doma", "server", true),
            ("ssh://git@[::1]:2222/doma", "::1", true),
            (
                "/run/media/amber/stick/doma.git",
                "/run/media/amber/stick/doma.git",
                false,
            ),
            ("file:///srv/doma.git", "", false),
        ] {
            let parsed = parse(address).unwrap();
            assert_eq!((parsed.host.as_str(), parsed.ssh), (host, ssh), "{address}");
        }
    }

    #[test]
    fn what_runs_a_program_is_no_address() {
        for bad in [
            "",
            "--upload-pack=touch /tmp/x",
            "-oProxyCommand=touch /tmp/x",
            "ext::sh -c touch% /tmp/x",
            "fd::3",
            "ssh://-oProxyCommand=touch/x",
            "-host:path",
            "ftp://example.org/x",
            "https:///x",
            "doma",
            "./doma",
            "a\nb:c",
        ] {
            assert!(matches!(parse(bad), Err(Error::BadAddress(_))), "{bad:?}");
        }
    }

    #[test]
    fn a_key_with_a_strange_name_stays_one_word() {
        let options = Options {
            key: Some("/home/o'neil/my %h key".into()),
            ..Options::default()
        };
        let command = ssh_command(&options);
        assert!(
            command.starts_with("'ssh' -i '/home/o'\\''neil/my %%h key' -o IdentitiesOnly=yes"),
            "{command}"
        );
        assert!(command.contains(" -o BatchMode=yes"));
    }

    #[test]
    fn strangers_come_through_the_web() {
        let web = |address: &str| web_address(address, &parse(address).unwrap());
        assert_eq!(
            web("git@github.com:amber/doma.git").as_deref(),
            Some("https://github.com/amber/doma.git")
        );
        assert_eq!(
            web("ssh://git@example.org:2222/amber/doma").as_deref(),
            Some("https://example.org/amber/doma")
        );
        assert_eq!(
            web("https://amber:secret@example.org:8443/doma").as_deref(),
            Some("https://example.org:8443/doma")
        );
        assert_eq!(web("/srv/doma.git"), None);
        assert_eq!(web("file:///srv/doma.git"), None);
    }
}
