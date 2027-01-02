//! What travels between the guard and those who ask it, as JSON. **Only add fields, with a default,** because older programs read
//! them.

use doma_who::Chain;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What something is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A command as root.
    Root,
    /// An entry of Doma Keys.
    Key,
    /// A protected file.
    File,
    /// Something that starts by itself.
    Start,
    /// From a newer program.
    #[default]
    #[serde(other)]
    Other,
}

/// What the owner is asked. The guard finds out itself who wants it, and whoever asks here can't say so.
///
/// `Claude Code wants to push to GitHub.` comes from `wants: "push to GitHub"`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Question {
    pub kind: Kind,
    /// A launch already seen by Doma Keys. The guard checks the pidfd again.
    pub launch: Option<Launch>,
    /// In the title of the window: `Root`, `Key for GitHub`.
    pub title: String,
    /// The name of an icon of Doma: `terminal`, `key`.
    pub icon: String,
    /// After the name of the program, without a period.
    pub wants: String,
    /// The exact command, for [`Kind::Root`]. It stands below the sentence.
    pub command: String,
    /// More lines, such as `("Key", "“PC”, which stays here")`. The window adds who has started it.
    pub facts: Vec<(String, String)>,
    /// What an answer is about: the ID of a key, or nothing for root. A longer permission is only for this.
    pub item: String,
    /// Offers **Everything it starts, for …** beside **Once**. 0 doesn't.
    pub minutes: u32,
    /// What `minutes` and **Always** are for, in the words of the choice: `fetch, push and sign commits at GitHub`. Without it, the window says
    /// **Everything it starts** and never offers **Always**.
    pub covers: String,
    /// The same after *Claude Code may*: `fetch, push and sign at GitHub`. For the list of what is allowed.
    pub may: String,
    /// Where, for a short sentence: `GitHub`.
    pub at: String,
    /// It may also be allowed for good, to a program that the guard knows for sure. An **Always** from before only counts for a question that has
    /// this.
    pub always: bool,
    /// Offers **From now on** for a program, by its name: `restic`. Only for [`Kind::File`], where nothing is allowed just once.
    pub for_good: String,
    /// One more sentence below the choices: why **From now on** isn't there, or what the owner should know before they take it.
    pub note: String,
    /// What else the same program was refused lately: the ID and the words of each, `github-token` and `your GitHub token`. Each is a box that
    /// isn't ticked, and what they tick is allowed as far as the rest. The window says it in [`Said::also`].
    pub also: Vec<(String, String)>,
    /// Whom `minutes` are for, if that isn't whoever wants it: `Claude Code`. A build script has ended long before somebody clicks.
    pub for_now: String,
    /// How long the question is open. 0 for 5 minutes, which is also the most. A server can hang up sooner.
    pub seconds: u32,
    /// For the log, in the words of [`Entry`].
    pub program: String,
    pub what: String,
    pub used: String,
    pub seen: bool,
    /// As in [`Entry::private`].
    pub private: bool,
    /// Nobody is asked: only what is allowed already counts. For the time while the screen is locked and nobody could answer.
    pub quiet: bool,
    /// The log has a line about this already. So a yes that still runs isn't written down again.
    pub again: bool,
    /// Why the owner is asked although this looks typed: `~/.bashrc has changed since you signed in.` The guard writes it. Whoever asks because
    /// of [`Who::changed`] passes that on here, and then the window has this line, too.
    pub changed: String,
    /// Offers beside **Once** that the owner has changed it themselves. The guard decides that.
    pub can_be_theirs: bool,
}

/// What came of a question or of something that nobody had to be asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    /// A click on **Allow**, with **Once**.
    Once,
    /// It was allowed for a while, by this question or by an earlier one.
    Until,
    /// A click on **Allow**, with **From now on** or **Always**, by this question or by an earlier one. The program is on the list of whatever it
    /// wanted.
    Always,
    /// A click on **Don't allow**, or the window was closed.
    No,
    /// The owner typed it, so nobody asked.
    Typed,
    /// It was the click itself that did it, in a part of Doma.
    Click,
    /// A rule says no, and nobody asked.
    NotAllowed,
    /// A kernel check let a protected file operation through. A log entry only, never a yes to a question.
    Allowed,
    /// The question was open for too long, or nobody is signed in.
    Nobody,
    /// From a newer program. It is no yes.
    #[default]
    #[serde(other)]
    Other,
}

impl Answer {
    pub fn is_yes(self) -> bool {
        matches!(
            self,
            Answer::Once | Answer::Until | Answer::Always | Answer::Typed | Answer::Click
        )
    }
}

/// The answer to a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Verdict {
    pub answer: Answer,
    /// Until when everything that the program starts may do the same.
    pub until: Option<Timestamp>,
}

/// What the window prints for the guard.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Said {
    pub answer: Answer,
    /// The IDs of [`Question::also`] that are ticked.
    pub also: Vec<String>,
}

/// Who did it, for a list. Nothing in it is needed for a decision.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct By {
    /// `Claude Code`, `A build script of shop`.
    pub name: String,
    /// The last part of the folder that it works in: `doma-os`.
    pub place: String,
    /// `claude › bash › sudo`
    pub line: String,
    /// The owner has typed it.
    pub is_owner: bool,
}

impl By {
    /// With all names cleaned, because they come from strangers.
    pub fn of(chain: &Chain) -> By {
        let asker = chain.asker();
        let folder = asker.folder.as_deref().or(chain.first().folder.as_deref());
        let place = folder.and_then(|folder| folder.file_name());
        By {
            name: crate::clean(&asker.people(), 60),
            place: crate::clean(&place.unwrap_or_default().to_string_lossy(), 60),
            line: crate::clean(&chain.line(), 300),
            is_owner: chain.typed(),
        }
    }

    /// `Claude Code in doma-os`, or `You`.
    pub fn words(&self) -> String {
        if self.is_owner {
            return "You".into();
        }
        match (self.name.as_str(), self.place.as_str()) {
            ("", _) => "A program".into(),
            (name, "") => name.into(),
            (name, place) if name.ends_with(place) => name.into(),
            (name, place) => format!("{name} in {place}"),
        }
    }

    /// The same in the middle of a sentence: `this tab of Terminal`, `a build script of shop`. Other names stay as they are.
    pub fn in_a_sentence(&self) -> String {
        let words = self.words();
        let is_plain = self.is_owner
            || self.name.is_empty()
            || ["A build script of ", "This tab of Terminal"]
                .iter()
                .any(|start| self.name.starts_with(start));
        match (is_plain, words.split_at_checked(1)) {
            (true, Some((first, rest))) => first.to_lowercase() + rest,
            _ => words,
        }
    }
}

/// A line of the log.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Entry {
    pub at: Timestamp,
    pub kind: Kind,
    /// What ran, or what opened a file: `systemctl`.
    pub program: String,
    /// What it did or wanted, exactly: `restart tailscaled`, `~/.ssh/id_ed25519`, `3 commits to fix-tray`.
    pub what: String,
    /// The folder it was in.
    pub folder: String,
    pub by: By,
    pub answer: Answer,
    pub until: Option<Timestamp>,
    /// As in [`Question::item`].
    pub item: String,
    /// What was used, in words for people: `PC`. Empty for root.
    pub used: String,
    /// How often in a row, if it was more than once.
    #[serde(skip_serializing_if = "is_once")]
    pub times: u32,
    /// The program got the value itself and may have kept it. After a bad crate, a token that `cargo` saw has to be replaced, and a key
    /// that never left its vault hasn't.
    pub seen: bool,
    /// Only for the owner: a real part of Doma reads this line, and so does `doma`, typed in a terminal. That there is a login at a bank is
    /// no other program's business.
    pub private: bool,
}

/// What the guard has verified for a live pidfd. A missing answer from an
/// older guard is different from a process outside the managed groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Launch {
    Outside,
    Managed { user: u32, app: String, group: u64 },
}

impl Launch {
    pub fn by(&self) -> Option<By> {
        let Self::Managed { app, .. } = self else {
            return None;
        };
        Some(By {
            name: crate::clean(app, 60),
            line: crate::clean(app, 300),
            ..By::default()
        })
    }
}

/// Who is at the other end of a socket, for the vault of Doma Keys: its user may not look at the owner's programs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Who {
    pub launch: Option<Launch>,
    pub by: By,
    /// The name of a real part of Doma's desktop, as [`Chain::part_of_doma`] has it, or empty.
    pub part: String,
    /// The session manager has started it. So nobody could choose its environment, as with `systemd-run --user`.
    pub from_session: bool,
    /// The name of a service of Doma that systemd has started, such as `doma-profile-service`, as [`Chain::service_of_doma`] has it.
    /// **That alone is no proof:** the connection has to be its own, too.
    pub service: String,
    /// The owner has typed it. That says nothing about what it sends.
    pub typed: bool,
    /// The name of a program of Doma that the owner has typed, or empty.
    pub typed_part: String,
    /// The process first, and then what has started it.
    pub programs: Vec<Program>,
    /// The last part of its group: `app-doma-firefox-4123.scope`.
    pub unit: String,
    /// It looks typed, but the shell has read something that root doesn't know: `~/.bashrc has changed since you signed in.` Then nothing of
    /// `typed` is true in here. Put it into [`Question::changed`] if you ask.
    pub changed: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Program {
    pub pid: i32,
    /// With the number, it names one process for good.
    pub start: u64,
    /// Cleaned, because it comes from strangers.
    pub name: String,
    /// What it was started with, as the kernel keeps it: `ssh`, `git@github.com`, `git-receive-pack 'sam/shop.git'`. They come from strangers and
    /// aren't cleaned, and there can be a password among them, so **never log them**. Long ones are cut, and `…` is at the end then.
    pub words: Vec<String>,
    /// The file it runs, or empty.
    pub file: String,
    pub folder: String,
    /// The owner has typed this one.
    pub typed: bool,
    /// It looks like that, and [`Who::changed`] says why it isn't believed.
    pub looked_typed: bool,
    /// It is the very file that root has installed for everybody under this name, or one of the apps in the owner's profile. A name alone can be
    /// anybody's.
    pub of_system: bool,
    /// As [`Who::part`], for this one.
    pub part: String,
}

impl Who {
    /// So many programs of the chain are named.
    const MOST: usize = 16;
    /// So many words of a program, and so many bytes of each.
    const WORDS: (usize, usize) = (64, 4096);

    pub(crate) fn words(words: &[String]) -> Vec<String> {
        let (most, longest) = Self::WORDS;
        let is_cut = words.len() > most || words.iter().any(|word| word.len() > longest);
        let short = |word: &String| word[..word.floor_char_boundary(longest)].to_owned();
        let words = words.iter().take(most).map(short);
        words.chain(is_cut.then(|| "…".into())).collect()
    }

    /// `unit` as [`doma_who::Reader::unit`] has it.
    pub fn of(chain: &Chain, unit: String) -> Who {
        let path = |path: &Option<std::path::PathBuf>| {
            let path = path.as_deref().unwrap_or("".as_ref());
            path.to_string_lossy().into_owned()
        };
        let programs = chain.programs.iter().take(Self::MOST).enumerate();
        let programs = programs.map(|(at, program)| Program {
            looked_typed: false,
            pid: program.pid,
            start: program.start,
            name: crate::clean(&program.name, 60),
            words: Self::words(&program.words),
            file: path(&program.file),
            folder: path(&program.folder),
            typed: chain.typed_at(at),
            // Only root can compare the files, so the service fills it in.
            of_system: false,
            part: chain.part_of_doma_at(at).unwrap_or_default().into(),
        });
        Who {
            launch: None,
            by: By::of(chain),
            part: chain.part_of_doma().unwrap_or_default().into(),
            from_session: chain.end == doma_who::End::Desktop,
            service: chain.service_of_doma().unwrap_or_default().into(),
            typed: chain.typed(),
            typed_part: chain.typed_part_of_doma().unwrap_or_default().into(),
            programs: programs.collect(),
            unit,
            changed: String::new(),
        }
    }

    /// Even an installed tool that outlives the app belongs to that launch.
    /// Keep the tool facts, but no authority from a terminal or the desktop.
    pub fn launched(&mut self, launch: Launch) {
        if let Some(by) = launch.by() {
            let mut programs = std::mem::take(&mut self.programs);
            for program in &mut programs {
                program.typed = false;
                program.looked_typed = false;
                program.part.clear();
            }
            *self = Self {
                by,
                programs,
                ..Self::default()
            };
        }
        self.launch = Some(launch);
    }

    /// What looks typed isn't, because of this.
    pub fn has_changed(&mut self, why: String) {
        self.by.is_owner = false;
        self.typed = false;
        self.typed_part.clear();
        for program in &mut self.programs {
            program.looked_typed = program.typed;
            program.typed = false;
        }
        self.changed = why;
    }
}

/// What the guard hands to the window: the question, and what it found out about whoever asks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Shown {
    pub question: Question,
    pub by: By,
    /// Where it runs, with `~` for the owner's home.
    pub folder: String,
    /// So many other questions wait behind this one.
    pub waiting: usize,
    /// The guard has made sure which program this is, and **Always** can be offered.
    pub always: bool,
}

/// Something that is allowed right now.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Grant {
    pub id: u64,
    pub kind: Kind,
    pub item: String,
    /// `run as root`, `push to GitHub`: the words of the question.
    pub wants: String,
    pub by: By,
    pub pid: i32,
    pub since: Timestamp,
    /// The end of time for one that is `always`.
    pub until: Timestamp,
    /// It has no end, and `by.line` says which program it is for. `pid` is 0 then.
    pub always: bool,
    /// As in [`Question::at`].
    pub at: String,
    /// As in [`Entry::private`].
    pub private: bool,
}

fn is_once(times: &u32) -> bool {
    *times < 2
}
