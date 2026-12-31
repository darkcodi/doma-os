//! The 24 words: typing them the first time, making new ones, coming in with them on a new computer, and letting them read the repository.
//! **The first key, import or login leads here.**
//!
//! The words are in this window only while they are typed or written down. The service checks them, and the guard asks once in its own
//! window before they count for the first time.

use crate::host::{self, Host};
use crate::part::{self, Msg, OtherApp, Part as Window, Stays};
use crate::profile::{self, Own, Took};
use crate::when;
use doma_guard::clean;
use doma_keys::{
    About, AtHost, Event as Happened, Hint, HostKey, Inside, Paper, Refusal, Reply, Request,
    Secret, State, Travel, Why, github,
};
use doma_secrets::RecoveryKey;
use doma_toolkit::*;
use std::path::PathBuf;
use std::sync::Arc;
use zeroize::Zeroizing;

pub(crate) const KEY: &str = "words";
const FIELD: &str = "words.field";

const STATUS: u32 = 1;
const PROFILE: u32 = 2;
const LOOKED: u32 = 3;
const TYPED: u32 = 4;
const MADE: u32 = 5;
const TOOK: u32 = 6;
const AT_HOST: u32 = 7;
const ROWS: u32 = 8;
const ADDED: u32 = 9;
const SAID: u32 = 10;
const LOST: u32 = 11;

/// What the words are typed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// Nobody has typed them for Doma Keys yet.
    First,
    /// Another computer has a set, and this one belongs to it from then on.
    Enter,
    /// They open everything already, and have to vouch for it once more.
    Again,
    /// Another paper takes the place of the old one.
    New,
    /// The recovery key of the profile has a paper of its own, such as after Control Panel has made another one. The owner types the words of
    /// the one that they keep, and it opens both.
    Both,
    /// They are typed long ago, and should be able to read the repository now.
    Paper,
}

enum Step {
    /// It isn't clear yet what they are for.
    Waits,
    /// There are no words anywhere yet.
    Start,
    Type,
    /// To write down.
    Sheet(Arc<Zeroizing<String>>),
    /// Typed back, so that a mistake shows now and not when they are needed.
    Repeat(Arc<Zeroizing<String>>),
    /// What the words have opened, before anything of it is taken.
    Look {
        inside: Inside,
        words: Secret,
        was_lost: bool,
    },
    /// The words may read the repository.
    Paper(Paper),
    /// All is set. The words are only looked at.
    Set(Paper),
    Done,
}

pub struct Words {
    step: Step,
    what_for: For,
    typed: Secret,
    trouble: String,
    /// What it waits for. Nothing can be clicked then.
    busy: &'static str,
    /// The mark of the words that are on the sheet, or of those that open the entries now.
    mark: String,
    /// Where the entries go. The words bring back only what has left this computer.
    travel: Travel,
    /// The profile service has answered.
    knows_profile: bool,
    computer: String,
    others: Vec<String>,
    own: Own,
    /// To GitHub, if the token of `gh` is in Doma Keys.
    way: Option<PathBuf>,
    took: Option<Result<Took, String>>,
}

fn with(step: Step, what_for: For) -> Words {
    Words {
        step,
        what_for,
        typed: Secret::default(),
        trouble: String::new(),
        busy: "",
        mark: String::new(),
        travel: Travel::default(),
        knows_profile: false,
        computer: String::new(),
        others: Vec::new(),
        own: Own::default(),
        way: None,
        took: None,
    }
}

pub fn open() -> Option<Box<dyn Window>> {
    Some(Box::new(begin()))
}

pub(crate) fn begin() -> Words {
    with(Step::Waits, For::First)
}

/// Goes to **Let the paper find your repository** right away.
pub(crate) fn for_the_paper() -> Words {
    with(Step::Waits, For::Paper)
}

/// The words, and their mark.
struct Made(Zeroizing<String>, String);
struct FromProfile(Result<Own, String>);
struct FromTaking(Result<Took, String>);
struct Added(Result<(), String>);

/// `pc`, `pc and laptop`, `pc, laptop and nas`
pub(crate) fn listed(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| clean(name, 40)).collect();
    match names.split_last() {
        None => "another computer".into(),
        Some((last, [])) => last.clone(),
        Some((last, others)) => format!("{} and {last}", others.join(", ")),
    }
}

/// `7C42 9B16 D830`
pub fn mark(mark: &str) -> String {
    let parts = mark.as_bytes().chunks(4);
    let parts: Vec<&str> = parts
        .map(|part| std::str::from_utf8(part).unwrap_or_default())
        .collect();
    parts.join(" ")
}

impl Words {
    fn done(what: u32, done: Box<dyn std::any::Any + Send>) -> Msg {
        Msg::Done {
            to: KEY,
            what,
            done,
        }
    }

    fn turn(&mut self, step: Step, cx: &mut Cx<Msg>) {
        let types = matches!(step, Step::Type | Step::Repeat(_));
        self.step = step;
        self.typed = Secret::default();
        self.trouble.clear();
        self.busy = "";
        if types {
            cx.focus(KEY, FIELD);
        }
    }

    fn make(&mut self, cx: &mut Cx<Msg>) {
        self.trouble.clear();
        self.busy = "Making the words…";
        cx.work(|| {
            let key = RecoveryKey::generate();
            Words::done(MADE, Box::new(Made(key.words(), key.id())))
        });
    }

    fn is_known(&mut self, travel: &Travel, cx: &mut Cx<Msg>) {
        if !matches!(self.step, Step::Waits) {
            return;
        }
        match travel {
            Travel::Found { computers, .. } => {
                self.what_for = For::Enter;
                self.others.clone_from(computers);
                self.turn(Step::Type, cx);
            }
            // Whether there is a paper already, the profile knows.
            Travel::NoWords | Travel::Other => {
                self.what_for = For::First;
                Words::read_profile(cx);
            }
            // And where the repository is.
            _ if self.what_for == For::Paper => Words::read_profile(cx),
            _ => {
                self.what_for = For::Again;
                part::ask(cx, KEY, SAID, Request::ToLookAt);
            }
        }
    }

    fn read_profile(cx: &mut Cx<Msg>) {
        let profile = profile::profile();
        cx.work(move || Words::done(PROFILE, Box::new(FromProfile(profile.read()))));
    }

    fn send(&mut self, cx: &mut Cx<Msg>) {
        if !self.busy.is_empty() || self.typed.is_empty() {
            return;
        }
        let typed = std::mem::take(&mut self.typed);
        self.trouble.clear();
        if let Step::Repeat(right) = &self.step {
            let same = RecoveryKey::parse(typed.reveal()).map(|typed| *typed.words() == ***right);
            self.typed = typed.clone();
            self.trouble = match same {
                Ok(true) => return self.set(typed, cx),
                Ok(false) => "These are other words than those on the sheet.".into(),
                Err(error) => error.to_string(),
            };
            // Whoever has mistyped one goes on typing.
            cx.focus(KEY, FIELD);
            return;
        }
        if self.what_for == For::Both {
            return self.keeps(typed, cx);
        }
        self.typed = typed.clone();
        self.busy = "Looking at the words…";
        match self.what_for {
            For::Again => self.set(typed, cx),
            _ => part::ask(cx, KEY, LOOKED, Request::LookInside { words: typed }),
        }
    }

    /// There are two papers, and the owner has typed the words of the one that they keep.
    fn keeps(&mut self, typed: Secret, cx: &mut Cx<Msg>) {
        let key = RecoveryKey::parse(typed.reveal());
        self.typed = typed.clone();
        self.trouble = match key.map(|key| key.id()) {
            // Doma Keys has them, and the profile gets them now.
            Ok(id) if id == self.mark => return self.was_typed(cx),
            Ok(id) if Some(&id) == self.own.mark.as_ref() => return self.set(typed, cx),
            Ok(id) => format!(
                "These words have the mark {}, and that is another paper.",
                mark(&id)
            ),
            Err(error) => error.to_string(),
        };
        cx.focus(KEY, FIELD);
    }

    /// From now on they count.
    fn set(&mut self, words: Secret, cx: &mut Cx<Msg>) {
        self.busy = match self.what_for {
            // The first time, somebody could choose words of their own and open everything with them later.
            For::First | For::New | For::Both => "Doma asks you in a window of its own…",
            For::Enter => "Bringing both together…",
            For::Again | For::Paper => "Signing with the words…",
        };
        self.typed = words.clone();
        let request = match self.what_for {
            For::New | For::Both => Request::NewWords { words },
            _ => Request::Words { words },
        };
        part::ask(cx, KEY, TYPED, request);
    }

    fn was_typed(&mut self, cx: &mut Cx<Msg>) {
        let words = std::mem::take(&mut self.typed);
        if let Step::Look {
            was_lost, inside, ..
        } = &self.step
            && inside.takes_a_place
        {
            let name = self.computer.clone();
            let answer = match was_lost {
                true => Request::WasLost { name },
                // Otherwise To look at would ask that again.
                false => {
                    let about = About::TookAPlace(name);
                    Request::Ignore {
                        hints: vec![Hint { id: None, about }],
                    }
                }
            };
            part::ask(cx, KEY, LOST, answer);
        }
        if self.what_for == For::Again {
            self.turn(Step::Done, cx);
            return;
        }
        // One paper for everything, so the profile gets them, too.
        self.busy = "Telling your profile…";
        let profile = profile::profile();
        cx.work(move || Words::done(TOOK, Box::new(FromTaking(profile.take(words.reveal())))));
    }

    fn host(&self) -> Host {
        Host::of(self.own.address.as_deref().unwrap_or_default())
    }

    fn knows_the_host(&mut self, at: AtHost, cx: &mut Cx<Msg>) {
        self.busy = "";
        let Some(paper) = at.paper else {
            return self.turn(Step::Done, cx);
        };
        self.mark.clone_from(&paper.mark);
        let is_other = self.own.mark.as_deref() != Some(&paper.mark);
        if self.what_for == For::Again && self.knows_profile && !self.own.is_closed && is_other {
            self.what_for = For::Both;
            return self.turn(Step::Type, cx);
        }
        let is_open = paper.is_at_host != Some(true) && self.host().page_for_one().is_some();
        let next = match (self.what_for, is_open) {
            (For::Again, _) | (For::Paper, false) => Step::Set(paper),
            (_, true) => Step::Paper(paper),
            _ => Step::Done,
        };
        self.turn(next, cx);
    }

    fn says(&self) -> View {
        let words = match self.busy.is_empty() {
            true => self.trouble.as_str(),
            false => self.busy,
        };
        let line = label("words.says", words).wrapped();
        let line = match self.busy.is_empty() {
            true => line.ink(Paint::Warn),
            false => line.soft(),
        };
        line.min_height(18.0).margins(4.0, 0.0, 0.0, 0.0)
    }

    fn field(&self, cx: &ViewCx) -> View {
        text_area(FIELD, self.typed.reveal())
            .hint("All 24 words, one after the other")
            .name("The 24 words")
            .share(0.0)
            .height(cx.look().size.keys.words)
            .disabled(!self.busy.is_empty())
            .first_focus()
    }

    fn title(words: impl Into<String>) -> View {
        label("words.what", words.into()).wrapped().strong()
    }

    fn cancel(&self) -> View {
        button("words.close", "Cancel").on_escape()
    }

    fn start(&self) -> View {
        let is_free = self.busy.is_empty();
        dialog(
            "key",
            [
                Words::title("24 words on paper bring everything back"),
                paragraph(
                    "Until they are there, your entries are only on this computer. If it is lost, or you forget its password, nobody can \
                     bring them back.",
                )
                .margins(6.0, 0.0, 0.0, 0.0),
                paragraph("Doma makes the words, and you write them down. You only need them if something is lost.")
                    .margins(6.0, 0.0, 0.0, 0.0),
                self.says(),
            ],
            [
                button("words.make", "Make the words").on_return().enabled(is_free),
                button("words.have", "I have a paper").enabled(is_free),
                self.cancel(),
            ],
        )
    }

    fn type_them(&self, cx: &ViewCx) -> View {
        let is_free = self.busy.is_empty();
        let (what, more, other) = match self.what_for {
            For::Enter => {
                let others = listed(&self.others);
                (
                    format!("Type the 24 words that you wrote down for {others}"),
                    format!("Your repository has the entries of {others}. This computer then has the same ones, and what is here joins them."),
                    Some(link("words.ask", "The paper isn’t here. Ask the other computer instead")),
                )
            }
            For::Again => (
                "Type the 24 words once more".into(),
                "A computer is gone that was let in with them. Without the words, a new computer couldn’t tell that this set is yours."
                    .to_owned(),
                None,
            ),
            For::Both => {
                let own = mark(&self.mark);
                let (what, more) = match &self.own.mark {
                    Some(other) => (
                        "Type the 24 words of the paper that you keep",
                        format!(
                            "There are two papers. Your recovery key has the one with the mark {}, and Doma Keys the one with {own}. From then on, one of them opens both.",
                            mark(other)
                        ),
                    ),
                    None => (
                        "Type the 24 words of Doma Keys",
                        format!(
                            "They are on the paper with the mark {own}. Your profile has no recovery key yet, and from then on they open that, too."
                        ),
                    ),
                };
                (what.into(), more, Some(link("words.make", "I don’t have the paper. Make new words")))
            }
            _ => {
                let where_from = match &self.own.mark {
                    Some(own) => format!(
                        "They are on the paper with your recovery key, which has the mark {}.",
                        mark(own)
                    ),
                    None => "They are on the paper with the recovery key that you have.".into(),
                };
                (
                    "Type the 24 words of your recovery key".into(),
                    format!("{where_from} From then on they open everything here, also if this computer is lost."),
                    Some(link("words.make", "I don’t have the paper. Make new words")),
                )
            }
        };
        let other = other
            .into_iter()
            .map(|link| row([link.enabled(is_free)]).margins(4.0, 0.0, 0.0, 0.0));
        dialog(
            "key",
            [
                Words::title(what),
                paragraph(more).margins(6.0, 0.0, 8.0, 0.0),
                self.field(cx),
                self.says(),
            ]
            .into_iter()
            .chain(other),
            [
                button("words.next", "Next")
                    .on_return()
                    .enabled(is_free && !self.typed.is_empty()),
                self.cancel(),
            ],
        )
    }

    fn look(&self, inside: &Inside, was_lost: bool, cx: &ViewCx) -> View {
        let is_free = self.busy.is_empty();
        let sizes = &cx.look().size.keys_parts;
        let last = match (inside.at, inside.by.is_empty()) {
            (Some(at), false) => format!(
                ", last changed on {} by {}",
                when::day(at, cx.now()),
                clean(&inside.by, 40)
            ),
            _ => String::new(),
        };
        let entries = crate::app::pieces(inside.entries, "entry").replace("entrys", "entries");
        let computers = inside.computers.iter().map(|name| {
            named("computer", clean(name, 60), false)
                .height(20.0)
                .role(Kit::ListItem)
        });
        let list = column(computers)
            .padding(4.0)
            .max_height(sizes.computers)
            .surface(Part::Sunk)
            .margins(8.0, 0.0, 6.0, 0.0);
        let stranger = (!inside.is_vouched).then(|| {
            paragraph(
                "None of these computers has made this set, and neither have the words. It could be from somebody else. Go on only if you \
                 know why.",
            )
            .id("words.stranger")
            .ink(Paint::Warn)
            .margins(6.0, 0.0, 0.0, 0.0)
        });
        let name = clean(&self.computer, 40);
        let place = inside.takes_a_place.then(|| {
            check_box(
                "words.lost",
                format!("The {name} from before was lost or stolen"),
                was_lost,
            )
            .enabled(is_free)
            .margins(6.0, 0.0, 0.0, 0.0)
        });
        let more = match inside.takes_a_place {
            true => format!(
                "There is a {name} among them already. This computer takes its place, and the one from before gets nothing new."
            ),
            false => "All of them get everything that you put in from now on. If one is gone, go on and remove it under Computers.".into(),
        };
        let content = [
            Words::title("Are these all yours?"),
            label("words.inside", format!("{entries}{last}."))
                .wrapped()
                .margins(6.0, 0.0, 0.0, 0.0),
            list,
            paragraph(more).soft(),
        ];
        dialog(
            "computer",
            content
                .into_iter()
                .chain(place)
                .chain(stranger)
                .chain([self.says()]),
            [
                button("words.mine", "They are mine")
                    .on_return()
                    .enabled(is_free),
                self.cancel(),
            ],
        )
    }

    fn paper(&self, paper: &Paper) -> View {
        let is_free = self.busy.is_empty();
        let host = self.host();
        let name = host.name();
        let address = clean(self.own.address.as_deref().unwrap_or_default(), 200);
        let by_itself = matches!(host, Host::GitHub { .. }) && self.way.is_some();
        let how = match by_itself {
            true => format!(
                "Doma can tell {name} that these words may read your repository. They can’t change anything there."
            ),
            false => format!(
                "Add this line to your repository at {name}, and leave writing off. The words can then read it and change nothing."
            ),
        };
        let line = (!by_itself).then(|| {
            row([
                text_field("words.line", paper.line.as_str())
                    .read_only()
                    .name("The line for the Git host")
                    .grow(),
                button("words.copy", "Copy").enabled(is_free).rigid(),
                button("words.page", "Open the page")
                    .enabled(is_free)
                    .rigid(),
            ])
            .gap(6.0)
            .margins(8.0, 0.0, 0.0, 0.0)
        });
        let address = column([
            text("Write this address below the words:").soft(),
            label("words.address", address).text(Type::Mono).wrapped(),
            paragraph("Whoever finds the paper with the address has everything. You can leave it out and remember it.")
                .soft(),
        ])
        .gap(3.0)
        .margins(10.0, 0.0, 0.0, 0.0);
        let does = match by_itself {
            true => button("words.add", format!("Add it at {name}")),
            false => button("words.added", "I have added it"),
        };
        dialog(
            "key",
            [
                Words::title("Let the paper find your repository"),
                paragraph(
                    "If all your computers are lost, a new one needs your entries before it has a password for anything.",
                )
                .margins(6.0, 0.0, 0.0, 0.0),
                paragraph(how).margins(6.0, 0.0, 0.0, 0.0),
            ]
            .into_iter()
            .chain(line)
            .chain([address, self.says()]),
            [
                does.on_return().enabled(is_free),
                button("words.not-now", "Not now")
                    .on_escape()
                    .enabled(is_free),
            ],
        )
    }

    fn is_set(&self, paper: &Paper) -> View {
        let by = clean(&paper.by, 40);
        dialog(
            "ok",
            [
                Words::title("Your 24 words open everything here"),
                label(
                    "words.set",
                    format!(
                        "You typed them on {by} the first time. The paper has the mark {}.",
                        mark(&paper.mark)
                    ),
                )
                .wrapped()
                .margins(6.0, 0.0, 0.0, 0.0),
                paragraph(
                    "If the paper is lost, or somebody has seen it, make new words. The old ones then open nothing that comes afterwards.",
                )
                .soft()
                .margins(6.0, 0.0, 0.0, 0.0),
                self.says(),
            ],
            [
                button("words.close", "Close").on_return().on_escape(),
                button("words.make", "Make new words…").enabled(self.busy.is_empty()),
            ],
        )
    }

    fn all_done(&self) -> View {
        let what = match self.what_for {
            For::Enter => "This computer has the same entries now",
            For::Again => "The words vouch for this set again",
            _ => "Your 24 words open everything here now",
        };
        let profile = match &self.took {
            Some(Ok(Took::First)) => {
                Some("They are your recovery key, too. So they also open the passwords and files of your profile.".to_owned())
            }
            Some(Ok(Took::Another)) => Some(
                "They also open the passwords and files of your profile now. Keep the paper from before: earlier versions in your repository \
                 still need it."
                    .into(),
            ),
            Some(Ok(Took::LetIn)) => {
                Some("They have opened the passwords and files of your profile, too.".into())
            }
            Some(Err(why)) => Some(format!(
                "The passwords and files of your profile still need their own recovery key. {}",
                clean(why, 200)
            )),
            Some(Ok(Took::Same)) | None => None,
        };
        let apps = (self.what_for == For::Enter).then_some(
            "Passwords that apps have saved aren’t among them. Mail and others ask you to sign in once more.".to_owned(),
        );
        let stays = match self.travel {
            Travel::OnlyHere {
                why: Why::NoRepository,
            } => Some(
                "Nothing leaves this computer yet, because your profile has no repository. If it is lost, the words can’t bring anything back."
                    .to_owned(),
            ),
            _ => None,
        };
        let is_here = stays.is_some();
        let keep = match self.mark.is_empty() {
            true => "Keep the paper away from this computer.".to_owned(),
            false => format!(
                "The paper has the mark {}. Keep it away from this computer.",
                mark(&self.mark)
            ),
        };
        let lines = stays.into_iter().chain(profile).chain(apps).chain([keep]);
        let lines = lines.map(|line| paragraph(line).margins(6.0, 0.0, 0.0, 0.0));
        let close = button("words.close", "Close").on_escape();
        dialog(
            if is_here { "warning" } else { "ok" },
            [Words::title(what)].into_iter().chain(lines),
            match is_here {
                true => vec![
                    button("words.git", "Choose a repository…").on_return(),
                    close,
                ],
                false => vec![close.on_return()],
            },
        )
    }
}

/// The words with their numbers, in four columns.
fn sheet(words: &str) -> View {
    let words: Vec<&str> = words.split(' ').collect();
    let lines = words.len().div_ceil(4);
    let order = (0..lines).flat_map(|line| (0..4).map(move |column| column * lines + line));
    let cells = order.map(|at| {
        let number = text(format!("{}", at + 1)).soft().text_right().width(18.0);
        let word = text(words.get(at).copied().unwrap_or_default());
        row([number, word.text(Type::Mono).grow()]).gap(6.0)
    });
    grid([Track::Share(1.0, 0.0.into()); 4], cells)
        .gap(8.0)
        .line_gap(4.0)
        .padding(9.0)
        .surface(Part::Sunk)
        .margins(9.0, 1.0, 0.0, 1.0)
}

impl Window for Words {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        let width = Look::built_in().size.keys_parts.words;
        WindowSpec::dialog(KEY, "The 24 Words", "keys", width).icon("key")
    }

    fn view(&self, cx: &ViewCx) -> View {
        match &self.step {
            Step::Waits => dialog(
                "key",
                [text("Looking…").soft(), self.says()],
                [button("words.close", "Cancel").on_escape()],
            ),
            Step::Start => self.start(),
            Step::Type => self.type_them(cx),
            Step::Sheet(words) => dialog(
                "key",
                [
                    Words::title("Write these words down, in this order"),
                    sheet(words),
                    paragraph(format!(
                        "Write this mark below them, so you can tell this paper from another one: {}",
                        mark(&self.mark)
                    ))
                    .id("words.mark")
                    .margins(6.0, 0.0, 0.0, 0.0),
                    paragraph("Use paper, and no photo and no file. Whoever has them can open everything.")
                        .soft()
                        .margins(6.0, 0.0, 0.0, 0.0),
                ],
                [
                    button("words.written", "I have written them down").on_return(),
                    self.cancel(),
                ],
            ),
            Step::Repeat(_) => dialog(
                "key",
                [
                    Words::title("Now type them from the paper"),
                    paragraph("So you know that they are right.").margins(6.0, 0.0, 8.0, 0.0),
                    self.field(cx),
                    self.says(),
                ],
                [
                    button("words.next", "Next")
                        .on_return()
                        .enabled(self.busy.is_empty() && !self.typed.is_empty()),
                    button("words.back", "Show them again").enabled(self.busy.is_empty()),
                    self.cancel(),
                ],
            ),
            Step::Look {
                inside, was_lost, ..
            } => self.look(inside, *was_lost, cx),
            Step::Paper(paper) => self.paper(paper),
            Step::Set(paper) => self.is_set(paper),
            Step::Done => self.all_done(),
        }
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, STATUS, Request::Status);
        part::ask(cx, KEY, ROWS, Request::Rows { apps: false });
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        let is_free = self.busy.is_empty();
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("words.close", What::Activate) => {
                return Stays::Closes;
            }
            (FIELD, What::Change(Value::Text(text))) if is_free => {
                self.typed = Secret::new(text);
                self.trouble.clear();
            }
            ("words.next", What::Activate) => self.send(cx),
            ("words.have", What::Activate) if is_free => self.turn(Step::Type, cx),
            ("words.make", What::Activate) if is_free => {
                if matches!(self.step, Step::Set(_)) || self.what_for == For::Both {
                    self.what_for = For::New;
                }
                self.make(cx);
            }
            ("words.written", What::Activate) => {
                if let Step::Sheet(words) = &self.step {
                    let words = words.clone();
                    self.turn(Step::Repeat(words), cx);
                }
            }
            ("words.back", What::Activate) if is_free => {
                if let Step::Repeat(words) = &self.step {
                    let words = words.clone();
                    self.turn(Step::Sheet(words), cx);
                }
            }
            ("words.ask", What::Activate) if is_free => {
                // The window about the computers shows the code.
                self.busy = "Asking…";
                part::ask(cx, KEY, SAID, Request::AskToEnter);
            }
            ("words.lost", What::Change(Value::Bool(on))) => {
                if let Step::Look { was_lost, .. } = &mut self.step {
                    *was_lost = on;
                }
            }
            ("words.mine", What::Activate) if is_free => {
                if let Step::Look { words, .. } = &self.step {
                    let words = words.clone();
                    self.set(words, cx);
                }
            }
            ("words.copy", What::Activate) => {
                if let Step::Paper(paper) = &self.step {
                    cx.copy(paper.line.as_str());
                }
            }
            ("words.git", What::Activate) => {
                part::app(cx, OtherApp::Git);
                return Stays::Closes;
            }
            ("words.page", What::Activate) => {
                if let Some(page) = self.host().page_for_one() {
                    part::site(cx, &page);
                }
            }
            ("words.add", What::Activate) if is_free => {
                if let (Step::Paper(paper), Host::GitHub { owner, name }, Some(way)) =
                    (&self.step, self.host(), self.way.clone())
                {
                    let line = paper.line.clone();
                    self.trouble.clear();
                    self.busy = "Doma asks you in a window of its own…";
                    cx.work(move || {
                        Words::done(
                            ADDED,
                            Box::new(Added(host::add(&way, &owner, &name, &line))),
                        )
                    });
                }
            }
            ("words.added", What::Activate) if is_free => return self.is_at_host(true, cx),
            ("words.not-now", What::Activate) if is_free => return self.is_at_host(false, cx),
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(status)) => {
                self.travel.clone_from(&status.travel);
                if status.state == State::Open {
                    self.is_known(&status.travel, cx);
                }
            }
            Msg::Answer { what, answer, .. } => return self.was_answered(what, answer, cx),
            Msg::Done { what, done, .. } => match what {
                PROFILE => {
                    if let Ok(read) = done.downcast::<FromProfile>() {
                        self.knows_profile = read.0.is_ok();
                        self.own = read.0.unwrap_or_default();
                        let is_typed = matches!(self.what_for, For::Paper | For::Again);
                        if self.took.is_some() || is_typed {
                            part::ask(cx, KEY, AT_HOST, Request::AtHost);
                        } else if matches!(self.step, Step::Waits) {
                            let next = match self.own.mark {
                                Some(_) => Step::Type,
                                None => Step::Start,
                            };
                            self.turn(next, cx);
                        }
                    }
                }
                MADE => {
                    if let Ok(made) = done.downcast::<Made>() {
                        self.mark = made.1;
                        self.turn(Step::Sheet(Arc::new(made.0)), cx);
                    }
                }
                TOOK => {
                    if let Ok(took) = done.downcast::<FromTaking>() {
                        self.took = Some(took.0);
                        // Whose repository it is comes first, and then what the Git host there knows.
                        Words::read_profile(cx);
                    }
                }
                ADDED => {
                    if let Ok(added) = done.downcast::<Added>() {
                        match added.0 {
                            Ok(()) => return self.is_at_host(true, cx),
                            Err(why) => {
                                (self.busy, self.trouble) = ("", why);
                                // The page is always there.
                                self.way = None;
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }
}

impl Words {
    fn is_at_host(&mut self, yes: bool, cx: &mut Cx<Msg>) -> Stays {
        let key = HostKey::Paper;
        part::ask(cx, KEY, SAID, Request::IsAtHost { key, yes });
        if self.what_for == For::Paper {
            // The window about the computers says how it is now.
            return Stays::Closes;
        }
        self.turn(Step::Done, cx);
        Stays::Open
    }

    fn was_answered(
        &mut self,
        what: u32,
        answer: Result<Reply, Refusal>,
        cx: &mut Cx<Msg>,
    ) -> Stays {
        match (what, answer) {
            (STATUS, Ok(Reply::Status(status))) => {
                self.computer.clone_from(&status.computer);
                self.travel.clone_from(&status.travel);
                match status.is_open() {
                    true => self.is_known(&status.travel, cx),
                    false => self.trouble = "Doma Keys is locked.".into(),
                }
            }
            (ROWS, Ok(Reply::Rows(rows))) => {
                let has = rows
                    .iter()
                    .any(|row| row.deleted.is_none() && row.from == github::TOKEN);
                self.way = host::way().filter(|_| has);
            }
            (LOOKED, Ok(Reply::Inside(None))) => {
                let words = self.typed.clone();
                self.set(words, cx);
            }
            (LOOKED, Ok(Reply::Inside(Some(inside)))) => {
                let words = std::mem::take(&mut self.typed);
                let was_lost = false;
                self.what_for = For::Enter;
                self.turn(
                    Step::Look {
                        inside,
                        words,
                        was_lost,
                    },
                    cx,
                );
            }
            (TYPED, Ok(_)) => self.was_typed(cx),
            (AT_HOST, Ok(Reply::AtHost(at))) => self.knows_the_host(at, cx),
            // Whether the words have to vouch for something. Otherwise they are only looked at.
            (SAID, Ok(Reply::Hints(hints))) => {
                let is_needed = hints.iter().any(|hint| hint.about == About::NoWords);
                match is_needed {
                    true => self.turn(Step::Type, cx),
                    // The profile can have another paper by now.
                    false => Words::read_profile(cx),
                }
            }
            (SAID, Ok(Reply::Text(_))) => {
                part::go_to(
                    cx,
                    doma_keys::window::Place::page(doma_keys::window::Page::Computers),
                );
                return Stays::Closes;
            }
            // The profile still has to hear of the words.
            (LOST, _) => {}
            (SAID, _) | (_, Ok(_)) => self.busy = "",
            (_, Err(why)) => {
                self.busy = "";
                self.trouble = match why {
                    Refusal::WrongWords => {
                        "These are the words of another paper. Look at each of them again.".into()
                    }
                    // Whoever has clicked No knows that.
                    Refusal::No | Refusal::Nobody => String::new(),
                    why => why.to_string(),
                };
                if matches!(self.step, Step::Type | Step::Repeat(_)) {
                    cx.focus(KEY, FIELD);
                }
            }
        }
        Stays::Open
    }
}
