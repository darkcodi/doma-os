//! Where a push goes.

use crate::git::Git;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::time::Timespec;
use std::io::Read;

/// Nobody waits longer to hear who can read a repository.
const PATIENCE: Timespec = Timespec {
    tv_sec: 4,
    tv_nsec: 0,
};

/// An address of a repository, in the parts that people know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    /// In lower case. `None`: a folder on this computer.
    host: Option<String>,
    /// `darkcodi/shop`
    project: String,
}

/// Who can read what is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Public,
    Private,
    Unknown,
}

impl Place {
    /// Of `https://github.com/me/shop.git`, `git@github.com:me/shop` and all the others that Git knows.
    pub fn of(address: &str) -> Place {
        let (host, path) = match address.split_once("://") {
            Some(("file", path)) => (None, path),
            Some((_, rest)) => {
                let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
                (Some(host), path)
            }
            // `host:path`, but `./a:b` is a folder.
            None => match address.split_once(':') {
                Some((host, path)) if !host.contains('/') => (Some(host), path),
                _ => (None, address),
            },
        };
        // `name:password@host:port` and `[::1]:port`. Nothing of the name stays, because a token can be in there.
        let host = host.map(|host| {
            let host = host.rsplit('@').next().unwrap_or(host);
            let host = match host.strip_prefix('[').and_then(|host| host.split_once(']')) {
                Some((host, _)) => host,
                None => host.split(':').next().unwrap_or(host),
            };
            match host.to_lowercase().as_str() {
                // For networks that let nothing through but port 443.
                "ssh.github.com" => "github.com".into(),
                host => host.to_string(),
            }
        });
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let project = path.trim_matches('/');
        Place {
            host,
            project: project.strip_suffix(".git").unwrap_or(project).into(),
        }
    }

    /// A folder or a server on this very computer. Nothing leaves then.
    pub fn is_here(&self) -> bool {
        match self.host.as_deref() {
            None => true,
            Some(host) => host == "localhost" || host == "::1" || host.starts_with("127."),
        }
    }

    /// A fork: the same name with another owner, on the same server.
    pub fn is_same_project(&self, other: &Place) -> bool {
        let name = |place: &Place| {
            place
                .project
                .rsplit_once('/')
                .map(|(_, name)| name.to_lowercase())
        };
        self.host.is_some()
            && self.host == other.host
            && name(self).is_some()
            && name(self) == name(other)
    }

    /// The name of the server as people say it.
    pub fn host(&self) -> &str {
        match self.host.as_deref().unwrap_or_default() {
            "github.com" => "GitHub",
            "gitlab.com" => "GitLab",
            "codeberg.org" => "Codeberg",
            "bitbucket.org" => "Bitbucket",
            other => other,
        }
    }

    /// `darkcodi/shop`
    pub fn project(&self) -> &str {
        &self.project
    }

    /// Whether everybody can read it. Only GitHub is asked, and only about the repository that the push goes to anyway: somebody
    /// who hasn't signed in tries to read it. `github` is its address.
    pub fn reach(&self, git: &Git, github: &str) -> Reach {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
        if self.host.as_deref() != Some("github.com")
            || !self.project.chars().all(is_plain)
            || self.project.split('/').count() != 2
        {
            return Reach::Unknown;
        }
        let address = format!("{github}/{}", self.project);
        let child = git
            .as_stranger()
            .args(["ls-remote", "--quiet", "--", &address, "HEAD"])
            .spawn();
        let Ok(mut child) = child else {
            return Reach::Unknown;
        };
        let mut answer = child.stderr.take().expect("it was asked for");
        let mut said = String::new();
        // Git writes nothing there and closes it at the end, or says in a few words why it didn't work.
        let is_done = loop {
            let mut one = [PollFd::new(&answer, PollFlags::IN)];
            if !matches!(poll(&mut one, Some(&PATIENCE)), Ok(1..)) {
                break false;
            }
            let mut part = [0; 1024];
            match answer.read(&mut part) {
                Ok(0) => break true,
                Ok(long) => said.push_str(&String::from_utf8_lossy(&part[..long])),
                Err(_) => break false,
            }
        };
        if !is_done {
            // This function's own child.
            let _ = child.kill();
        }
        let worked = child.wait().is_ok_and(|status| status.success());
        let is_closed = [
            "could not read Username",
            "could not read Password",
            "Authentication failed",
            "not found",
        ];
        match is_done {
            true if worked => Reach::Public,
            true if is_closed.iter().any(|part| said.contains(part)) => Reach::Private,
            _ => Reach::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_to_write_an_address() {
        for address in [
            "https://github.com/me/shop.git",
            "https://github.com/me/shop",
            "git@github.com:me/shop.git",
            "ssh://git@github.com:22/me/shop",
            "github.com:me/shop",
            "https://me:some-token@github.com/me/shop.git",
            "git@GitHub.com:/me/shop",
            "ssh://git@ssh.github.com:443/me/shop.git",
        ] {
            let place = Place::of(address);
            assert_eq!(
                (place.host(), place.project()),
                ("GitHub", "me/shop"),
                "{address}"
            );
            assert!(!place.is_here());
        }
        for address in [
            "/srv/shop.git",
            "../shop",
            "file:///srv/shop",
            "./a:b",
            "http://localhost:3000/me/shop",
            "ssh://[::1]/shop",
        ] {
            assert!(Place::of(address).is_here(), "{address}");
        }
        assert_eq!(
            Place::of("git@git.shop.org:site.git").host(),
            "git.shop.org"
        );
    }

    #[test]
    fn a_fork_has_what_the_original_has() {
        let one = Place::of("git@github.com:me/shop.git");
        assert!(one.is_same_project(&Place::of("https://github.com/them/shop")));
        assert!(!one.is_same_project(&Place::of("https://github.com/them/other")));
        assert!(!one.is_same_project(&Place::of("https://gitlab.com/them/shop")));
    }
}
