//! What Doma Keys says about itself.

use crate::Id;
use crate::newer::or_newer;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Whether it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// There is none yet, and nothing of an earlier one either. The next sign-in makes it.
    #[default]
    New,
    /// Somebody has just typed the password, and this is over within a second.
    Opening,
    /// What opens it is on the disk. **Never say so before that:** entries would be saved with a key that nobody has after a restart.
    Open,
    /// The screen is locked, or somebody chose **Lock**. SSH keys, tokens and projects with a running permission still work.
    Locked,
    /// The password that signs in is another one than the one that opens this. It was changed while Doma Keys was locked. The old one, typed
    /// once, repairs it, and so do the 24 words.
    OtherPassword,
    /// There are entries, but nothing that a password could open. The 24 words repair it. **No new key is made then,** and apps hear that
    /// it is locked, not that there is nothing.
    Damaged,
    /// From a newer Doma. It isn't open.
    #[serde(other)]
    Other,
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
    /// A sentence about what is wrong, such as a full disk. Empty if nothing is.
    pub problem: String,
    /// Whether it is the same as 1Password. Everybody may know that, and nobody whose account it is.
    pub one_password: crate::one_password::Standing,
    pub add_on: AddOn,
}

/// Whether Firefox has the add-on of Doma Keys. Doma has Firefox load it at each start, because Mozilla hasn't signed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AddOn {
    /// This Firefox hasn't started with it yet, or a new Firefox doesn't load it any more. **Nothing fills in sign-ins then but the add-on of
    /// another program,** and that one has to stay.
    NotYet,
    There,
    /// The owner doesn't want it: `keys.firefox` or `security.doma-keys`.
    Off,
    /// Nobody has said it, such as an older service. No window says anything about it then.
    #[default]
    #[serde(other)]
    Unknown,
}

impl Status {
    pub fn is_open(&self) -> bool {
        self.state == State::Open
    }

    /// Whether a key may leave its old file, and an import its table. **Before the 24 words are typed, one forgotten password would lose
    /// everything,** so until then the files stay, and the button leads to the words.
    pub fn files_may_go(&self) -> bool {
        self.is_open()
            && matches!(
                self.travel,
                Travel::OnlyHere { .. } | Travel::Together { .. }
            )
    }

    /// The words, or an empty start, can repair it.
    pub fn is_stuck(&self) -> bool {
        matches!(self.state, State::OtherPassword | State::Damaged)
    }
}

/// Whether another computer has the same entries, and what would bring them back.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
pub enum Travel {
    /// Nobody has typed the 24 words yet. **If this computer is lost, everything is.**
    #[default]
    NoWords,
    /// The repository has entries of another computer. Before this one takes them, it needs the words or a yes over there, and the owner
    /// sees who has written them last, because a new computer can't notice that somebody has put an old set there.
    Found {
        #[serde(default)]
        at: Option<Timestamp>,
        /// Also the computer on whose paper the words are.
        #[serde(default)]
        by: String,
        /// All that are in there. *Are these all yours?* A computer that was removed could have written an old set.
        #[serde(default)]
        computers: Vec<String>,
    },
    /// The words bring back what is on this computer, and nothing leaves it.
    OnlyHere { why: Why },
    Together {
        /// When the repository had last what this computer has. Only a set that came back from there says so, and not whoever carries it.
        #[serde(default)]
        last: Option<Timestamp>,
        /// Something here hasn't left yet, such as without a network.
        #[serde(default)]
        waits: bool,
    },
    /// From a newer Doma.
    Other,
}
or_newer!(Travel, Travel::Other);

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
    /// This computer can read the repository but not write to it yet. Its key has to be added there.
    MayNotSend,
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

/// A window shows many of one sort as one line: *laptop knew 400 passwords*.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
pub enum About {
    /// Easy to guess.
    Weak,
    /// The same password as in these.
    SameAs(Vec<Id>),
    /// So many times it was in the leaks of others, see [`crate::Request::Leaked`].
    Leaked(u32),
    /// A token that ends soon, or has ended.
    Ends(jiff::civil::Date),
    /// A computer that was removed knows it.
    KnownTo(String),
    /// This computer was removed, and its key is still at the Git host.
    StillAtHost(String),
    /// This computer has the name of one that was there before, and took its place. If that one was lost, there is something to change, see
    /// [`crate::Request::WasLost`].
    TookAPlace(String),
    /// See [`Travel::NoWords`].
    NoWords,
    /// See [`Travel::OnlyHere`].
    OnlyHere(Why),
    /// See [`AddOn::NotYet`].
    NoAddOn,
    /// The recovery key of the profile has other words than Doma Keys, so there are two papers. **The window finds that out,** because the
    /// service doesn't know the profile.
    TwoPapers {
        /// The marks of both.
        profile: String,
        keys: String,
    },
    /// Doma has made a password for a site and filled it in, and nobody has said that the site took it. See
    /// [`crate::field::NEW_PASSWORD`].
    NotConfirmed,
    /// Both computers had another value for the same thing. The newer one counts, and the other is the first under **Earlier values**.
    HadAnother,
    /// An app had made another key in an older Doma. What was here first still counts, and the other one is an earlier value.
    AnotherKey,
    /// Passwords of apps from before Doma Keys, which another password opens.
    OldPasswords,
    /// The set in the repository had something wrong with it: it was older than before, or not whole. Nothing is lost.
    WentBack,
    /// So many files on this disk don't open. They stay as they are, and the other computer or an encrypted copy brings them back.
    Unreadable(u32),
    /// So many entries are from a newer Doma on another computer. This one hands them on as they are, and can't show them.
    Newer(u32),
    /// These logins are for the same account of the same site, with another password each. 1Password and an import can bring that along.
    Twice(Vec<Id>),
    /// Something about 1Password, see [`crate::one_password::hints`].
    OnePassword(crate::one_password::Matter),
    /// From a newer Doma. A window leaves it out.
    Other,
}
or_newer!(About, About::Other);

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_newer_word_doesnt_make_the_rest_unreadable() {
        let status =
            json!({ "state": "frozen", "travel": { "by-ship": { "days": 3 } }, "computer": "pc" });
        let status: Status = serde_json::from_value(status).unwrap();
        assert_eq!(
            (status.state, &status.travel),
            (State::Other, &Travel::Other)
        );
        assert_eq!(status.computer, "pc");
        assert!(!status.is_open() && !status.files_may_go());
        let hints =
            json!([{ "about": { "haunted": 3 } }, { "about": "weak" }, { "about": "cursed" }]);
        let hints: Vec<Hint> = serde_json::from_value(hints).unwrap();
        let about: Vec<About> = hints.into_iter().map(|hint| hint.about).collect();
        assert_eq!(about, [About::Other, About::Weak, About::Other]);
        for travel in [
            Travel::NoWords,
            Travel::OnlyHere {
                why: Why::MayNotSend,
            },
            Travel::Together {
                last: None,
                waits: true,
            },
        ] {
            let text = serde_json::to_string(&travel).unwrap();
            assert_eq!(serde_json::from_str::<Travel>(&text).unwrap(), travel);
        }
    }

    #[test]
    fn no_file_goes_before_the_words_are_typed() {
        let with = |state, travel| Status {
            state,
            travel,
            ..Status::default()
        };
        let together = Travel::Together {
            last: None,
            waits: false,
        };
        assert!(with(State::Open, together.clone()).files_may_go());
        assert!(!with(State::Locked, together).files_may_go());
        assert!(!with(State::Open, Travel::NoWords).files_may_go());
        assert!(!with(State::Open, Travel::Other).files_may_go());
    }
}
