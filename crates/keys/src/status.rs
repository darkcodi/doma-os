//! What Doma Keys says about itself.

use crate::Id;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Whether it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// There is none yet. The next sign-in makes it.
    #[default]
    New,
    /// Somebody has just typed the password, and this is over within a second.
    Opening,
    Open,
    /// The screen is locked, or somebody chose **Lock**. SSH keys, tokens and projects with a running permission still work.
    Locked,
    /// The password that signs in is another one than the one that opens this. It was changed while Doma Keys was locked. The old one, typed
    /// once, repairs it, and so do the 24 words.
    OtherPassword,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Status {
    pub state: State,
    /// The passwords of apps. They stay open while the screen is locked.
    pub apps_open: bool,
    /// The name of this computer, as the others see it.
    pub computer: String,
    pub travel: Travel,
}

impl Status {
    pub fn is_open(&self) -> bool {
        self.state == State::Open
    }
}

/// Whether another computer has the same entries, and what would bring them back.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Travel {
    /// Nobody has typed the 24 words yet. **If this computer is lost, everything is.**
    #[default]
    NoWords,
    /// The repository has entries of another computer. Before this one takes them, it needs the words or a yes over there, and the owner
    /// sees who has written them last, because a new computer can't notice that somebody has put an old set there.
    Found {
        #[serde(default)]
        at: Option<Timestamp>,
        #[serde(default)]
        by: String,
    },
    /// The words bring back what is on this computer, and nothing leaves it.
    OnlyHere { why: Why },
    Together {
        #[serde(default)]
        last: Option<Timestamp>,
        /// Something here hasn't left yet, such as without a network.
        #[serde(default)]
        waits: bool,
    },
}

/// Why nothing leaves this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// The profile has no repository.
    NoRepository,
    /// Everybody can read it.
    NotPrivate,
    /// A server that only speaks SSH. Nobody can find out, so the owner has to say it.
    NobodyKnows,
    /// Another computer has taken this one off the list.
    Removed,
    /// From a newer Doma.
    #[default]
    #[serde(other)]
    Other,
}

/// Something that the owner should look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Hint {
    /// `None` if it is about everything.
    #[serde(default)]
    pub id: Option<Id>,
    pub about: About,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum About {
    /// Easy to guess.
    Weak,
    /// The same password as in these.
    SameAs(Vec<Id>),
    /// A token that ends soon, or has ended.
    Ends(jiff::civil::Date),
    /// A computer that was removed knows it.
    KnownTo(String),
    /// See [`Travel::NoWords`].
    NoWords,
    /// See [`Travel::OnlyHere`].
    OnlyHere(Why),
    /// Passwords of apps from before Doma Keys, which another password opens.
    OldPasswords,
    /// The set in the repository had something wrong with it: it was older than before, or not whole. Nothing is lost.
    WentBack,
}

/// One of the owner's computers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Computer {
    pub name: String,
    #[serde(default)]
    pub is_this: bool,
    /// When it has changed something last.
    #[serde(default)]
    pub last: Option<Timestamp>,
}

/// A computer that wants to be let in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Asking {
    pub name: String,
    /// `4821 0937 5512`, the same on both screens. It comes from the keys, so a swapped key shows another one.
    pub code: String,
}
