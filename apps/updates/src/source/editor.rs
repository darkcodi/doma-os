//! Local edits to a source never change the profile. Only a checked snapshot can be prepared.

use doma_about::words::{plain, short_revision};
use doma_bus::types::{BuildAt, BuildsAt};
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, repository_address, repository_name};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    #[default]
    Releases,
    Branch,
    ForkReleases,
    ForkBranch,
    Folder,
}

impl Kind {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Releases, "Official releases", "official"),
        (Self::Branch, "Official branch", "main"),
        (Self::ForkReleases, "Fork releases", "fork"),
        (Self::ForkBranch, "Fork branch", "fork-main"),
        (Self::Folder, "Folder", "folder"),
    ];
    pub fn fork(self) -> bool {
        matches!(self, Self::ForkReleases | Self::ForkBranch)
    }
    pub fn branch(self) -> bool {
        matches!(self, Self::Branch | Self::ForkBranch)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Editor {
    pub kind: Kind,
    pub repository: String,
    pub branch: String,
    pub folder: String,
    pub pin: Option<String>,
}

impl Editor {
    pub fn of(build: &str) -> Self {
        let mut editor = Self::default();
        let origin = Origin::of(build);
        let official = origin.is_official();
        match origin {
            Origin::Release(_) => {}
            Origin::Folder(path) => {
                editor.kind = Kind::Folder;
                if path.starts_with(['/', '~']) {
                    editor.folder = path;
                }
            }
            Origin::Repository { address, at } => {
                editor.kind = match (official, &at) {
                    (true, At::Release(_)) => Kind::Releases,
                    (true, _) => Kind::Branch,
                    (false, At::Release(_)) => Kind::ForkReleases,
                    (false, _) => Kind::ForkBranch,
                };
                if !official {
                    editor.repository = repository_name(&address).into();
                }
                match at {
                    At::Branch(name) => editor.branch = name,
                    At::Commit(_) => editor.pin = Some(build.into()),
                    _ => {}
                }
            }
        }
        editor
    }

    pub fn describes(&self, build: &str) -> bool {
        let current = Self::of(build);
        self.kind == current.kind
            && self.pin == current.pin
            && (!self.kind.fork() || self.address() == current.address())
            && (!self.kind.branch() || self.branch_name() == current.branch_name())
            && (self.kind != Kind::Folder || self.folder.trim() == current.folder)
    }

    pub fn address(&self) -> Option<String> {
        if self.kind.fork() {
            repository_address(&self.repository)
        } else {
            Some(OFFICIAL_REPOSITORY.into())
        }
    }

    pub fn branch_name(&self) -> &str {
        if self.branch.is_empty() {
            "main"
        } else {
            &self.branch
        }
    }

    pub fn valid(&self) -> bool {
        if self.kind == Kind::Folder {
            self.folder.trim().starts_with('/') || self.folder.trim().starts_with("~/")
        } else {
            self.address().is_some()
        }
    }

    pub fn branches(&self, offers: &BuildsAt) -> Vec<String> {
        let mut names = offers.branches.clone();
        if !names.iter().any(|name| name == self.branch_name()) {
            names.insert(0, self.branch_name().into());
        }
        names
    }

    pub fn target(&self, offers: &BuildsAt) -> Option<String> {
        if let Some(pin) = &self.pin {
            return Some(pin.clone());
        }
        if self.kind == Kind::Folder {
            return self.valid().then(|| self.folder.trim().to_owned());
        }
        if self.kind.branch() {
            return Some(
                Origin::Repository {
                    address: self.address()?,
                    at: At::Branch(self.branch_name().into()),
                }
                .build(),
            );
        }
        // Follow a finished version before a tester's release.
        offers
            .releases
            .iter()
            .find(|one| !one.title.contains('-'))
            .or_else(|| offers.releases.first())
            .map(|one| one.build.clone())
    }
}

pub(super) fn tidy(mut offers: BuildsAt) -> BuildsAt {
    offers.branches.retain(|name| {
        plain(name) == *name
            && (1..=100).contains(&name.chars().count())
            && !name.starts_with('-')
            && !name.contains(char::is_whitespace)
    });
    offers.branches.truncate(200);
    for list in [&mut offers.releases, &mut offers.commits] {
        list.truncate(20);
        for offer in list {
            offer.title = plain(&offer.title).chars().take(160).collect();
        }
    }
    offers
}

pub(super) fn version_name(offer: &BuildAt) -> String {
    match Origin::of(&offer.build) {
        Origin::Repository {
            at: At::Commit(commit),
            ..
        } => {
            format!("{}    {}", plain(short_revision(&commit)), offer.title)
        }
        _ => format!("Release {}", offer.title),
    }
}
