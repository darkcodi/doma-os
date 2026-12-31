//! **Computers…**: which of the owner's computers have the same entries, letting one in with 12 digits, removing a lost one, and what the Git
//! host has to know. Package 7.
//!
//! Letting a computer in gives it everything, so the guard asks about that in its own window, and this one has no question of its own.
//! Removing one takes only rights away. That is asked here.

use crate::host::{self, Host};
use crate::part::{self, Msg, Part as Window, Stays};
use crate::profile::{self, Own};
use crate::when;
use crate::words::{self, Words, listed, mark};
use doma_guard::clean;
use doma_keys::{
    AtHost, Computer, Event as Happened, GoneComputer, HostKey, Refusal, Reply, Request, State,
    Status, Travel, Why, github,
};
use doma_toolkit::*;
use jiff::ZonedDateTime;
use std::path::PathBuf;

const KEY: &str = "computers";
const LIST: &str = "computers.list";

const STATUS: u32 = 1;
const LIST_OF: u32 = 2;
const AT_HOST: u32 = 3;
const PROFILE: u32 = 4;
const DID: u32 = 5;
const ROWS: u32 = 6;
const TAKEN: u32 = 7;

/// After the owner has said that both screens show the same number.
const COMPARED: &str =
    "This takes a few seconds. If nothing happens, click Let it in on the other computer first.";

pub struct Computers {
    /// The window for the words is open in the place of this one.
    words: Option<Words>,
    status: Status,
    list: Vec<Computer>,
    /// Those that want to be let in, and the code of this one if it asks itself.
    asking: Vec<doma_keys::Asking>,
    at: AtHost,
    own: Own,
    chosen: Option<usize>,
    /// The owner is asked whether this one goes.
    removing: Option<String>,
    /// To GitHub, if the token of `gh` is in Doma Keys.
    way: Option<PathBuf>,
    /// The owner has just said that both screens show the same number.
    has_compared: bool,
    busy: &'static str,
    trouble: String,
    said: String,
}

pub fn open() -> Option<Box<dyn Window>> {
    Some(Box::new(Computers {
        words: None,
        status: Status::default(),
        list: Vec::new(),
        asking: Vec::new(),
        at: AtHost::default(),
        own: Own::default(),
        chosen: None,
        removing: None,
        way: None,
        has_compared: false,
        busy: "",
        trouble: String::new(),
        said: String::new(),
    }))
}

struct FromProfile(Result<Own, String>);
/// The key of this computer, and whether it is gone from GitHub.
struct Taken(String, Result<bool, String>);

/// Where the entries are, in one sentence.
fn state(status: &Status, others: &[String], now: &ZonedDateTime) -> (&'static str, String) {
    let others_have = listed(others);
    match &status.travel {
        _ if !status.is_open() => ("warning", "Doma Keys is locked.".into()),
        Travel::NoWords | Travel::Other => (
            "warning",
            "Your entries are only on this computer. The 24 words bring them back, and let other computers have them.".into(),
        ),
        Travel::Found { computers, .. } => (
            "info",
            format!(
                "Your repository has the entries of {}. This computer doesn’t belong to them yet.",
                listed(computers)
            ),
        ),
        Travel::OnlyHere { why } => ("warning", why_only_here(*why).into()),
        Travel::Together { last, waits } => {
            let when = last.map(|at| when::last_with_time(at, now));
            let who = match others.is_empty() {
                true => "Everything is in your repository.".to_owned(),
                false => format!("Everything is in your repository, where {others_have} can get it."),
            };
            match (when, waits) {
                (None, _) => ("info", "Your entries are on their way to your repository.".into()),
                (Some(when), true) => (
                    "info",
                    format!("Something new here is on its way. Before that, everything was there: {when}."),
                ),
                (Some(when), false) => ("ok", format!("{who} Last looked: {when}.")),
            }
        }
    }
}

fn why_only_here(why: Why) -> &'static str {
    match why {
        Why::NoRepository => {
            "Your profile has no repository, so nothing leaves this computer. Choose one in Control Panel, under Git."
        }
        Why::NotPrivate => {
            "Everybody can read your repository, so Doma sends nothing there. Make it private at your Git host."
        }
        Why::NobodyKnows => {
            "Doma can’t ask this server who can read your repository, so it sends nothing before you say that it is only you."
        }
        Why::Removed => {
            "Another computer has taken this one off the list. It keeps what it has and gets nothing new."
        }
        Why::MayNotSend => {
            "Your Git host doesn’t let this computer write to the repository yet. Add its key there, in Control Panel under Git."
        }
        Why::Other => "Nothing leaves this computer right now.",
    }
}

impl Computers {
    fn read(&self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, LIST_OF, Request::Computers);
        part::ask(cx, KEY, AT_HOST, Request::AtHost);
    }

    fn others(&self) -> Vec<String> {
        let others = self.list.iter().filter(|computer| !computer.is_this);
        others.map(|computer| computer.name.clone()).collect()
    }

    fn is_outside(&self) -> bool {
        matches!(
            self.status.travel,
            Travel::Found { .. } | Travel::OnlyHere { why: Why::Removed }
        )
    }

    fn own_code(&self) -> Option<&str> {
        let own = self
            .asking
            .iter()
            .find(|asking| asking.name == self.status.computer);
        own.map(|asking| asking.code.as_str())
            .filter(|_| self.is_outside())
    }

    fn does(&mut self, busy: &'static str, request: Request, cx: &mut Cx<Msg>) {
        self.busy = busy;
        self.trouble.clear();
        self.said.clear();
        part::ask(cx, KEY, DID, request);
    }

    fn says(&self) -> View {
        let (words, is_trouble) = match (self.busy, self.trouble.is_empty()) {
            ("", false) => (self.trouble.as_str(), true),
            ("", true) => (self.said.as_str(), false),
            (busy, _) => (busy, false),
        };
        let line = label("computers.says", words).wrapped();
        let line = match is_trouble {
            true => line.ink(Paint::Warn),
            false => line.soft(),
        };
        line.min_height(16.0).margins(6.0, 0.0, 0.0, 0.0)
    }

    fn table(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.keys_parts;
        let columns = Columns::new([
            Column::growing("name", "Name", sizes.name).unsorted(),
            Column::new("last", "Last change", sizes.last_change).unsorted(),
        ])
        .fit(cx, LIST);
        List::new(LIST, self.list.len())
            .name("Your computers")
            .columns(&columns)
            .selection(&Selection::maybe(self.chosen))
            .show(cx, |at| {
                let computer = &self.list[at];
                let name = clean(&computer.name, 60);
                let last = computer.last.map(|at| when::last(at, cx.now()));
                let shown = match computer.is_this {
                    true => format!("{name} (this one)"),
                    false => name.clone(),
                };
                let cells = [
                    named("computer", shown, false),
                    text(last.unwrap_or_else(|| "Nothing yet".into())),
                ];
                columns
                    .row(cx, cells)
                    .id(format!("computers.line.{at}"))
                    .role(Kit::ListItem)
                    .name(name)
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .height(sizes.computers)
    }

    /// Computers that want to be let in.
    fn questions(&self) -> impl Iterator<Item = View> {
        let asks = self
            .asking
            .iter()
            .filter(|asking| asking.name != self.status.computer);
        let is_free = self.busy.is_empty();
        asks.enumerate().map(move |(at, asking)| {
            let name = clean(&asking.name, 40);
            let mut list = self.list.iter();
            let takes_a_place = list.any(|computer| computer.name == asking.name);
            let more = match takes_a_place {
                true => format!(
                    "You have a {name} already. This one takes its place, and the one from before gets nothing new. Let it in only if it is \
                     yours and shows the same number:"
                ),
                false => format!("Let it in only if it is yours and {name} shows the same number:"),
            };
            column([
                text(format!("{name} wants to have your entries")).strong(),
                label(format!("computers.asks.{at}"), more).wrapped(),
                row([
                    label(format!("computers.code.{at}"), clean(&asking.code, 20))
                        .text(Type::Mono)
                        .strong()
                        .grow(),
                    button(format!("computers.let-in.{at}"), "Let it in…").enabled(is_free),
                    button(format!("computers.send-away.{at}"), "Turn away").enabled(is_free),
                ])
                .gap(6.0)
                .align(Align::Center),
            ])
            .gap(4.0)
            .padding(8.0)
            .surface(Part::Sunk)
            .margins(8.0, 0.0, 0.0, 0.0)
        })
    }

    /// For a computer that doesn't belong to the others.
    fn ways_in(&self) -> View {
        let is_free = self.busy.is_empty();
        let others = match &self.status.travel {
            Travel::Found { computers, .. } if computers.len() == 1 => listed(computers),
            _ => "one of them".into(),
        };
        if let Some(code) = self.own_code() {
            return column([
                text(format!("Now go to {others}")).strong(),
                paragraph(
                    "Open Doma Keys there, and then Computers… in the menu Tools. If it shows this number, click Let it in there. Then come back \
                     and click here.",
                ),
                label("computers.own-code", clean(code, 20))
                    .text(Type::Mono)
                    .strong()
                    .margins(4.0, 0.0, 0.0, 0.0),
                row([
                    button("computers.same", "Both show this number")
                        .on_return()
                        .enabled(is_free),
                    button("computers.words", "Type the 24 words instead…").enabled(is_free),
                ])
                .gap(6.0)
                .margins(4.0, 0.0, 0.0, 0.0),
            ])
            .gap(4.0)
            .margins(8.0, 0.0, 0.0, 0.0);
        }
        column([
            paragraph(format!(
                "Type the 24 words, or go to {others} and let this computer in there."
            )),
            row([
                button("computers.words", "Type the 24 words…").enabled(is_free),
                button("computers.ask", format!("Ask {others}")).enabled(is_free),
            ])
            .gap(6.0),
        ])
        .gap(6.0)
        .margins(8.0, 0.0, 0.0, 0.0)
    }

    fn host(&self) -> Host {
        Host::of(self.own.address.as_deref().unwrap_or_default())
    }

    fn paper(&self) -> View {
        let is_free = self.busy.is_empty();
        let host = self.host();
        let line = |id: &str, icon_name: &str, words: String, does: View| {
            row([
                icon(icon_name, 16.0),
                label(id, words).wrapped().grow(),
                does.rigid(),
            ])
            .gap(8.0)
            .align(Align::Center)
        };
        let paper = match &self.at.paper {
            Some(paper) => {
                let (by, mark) = (clean(&paper.by, 40), mark(&paper.mark));
                let words = format!("The paper has the mark {mark}. You first typed it on {by}.");
                line(
                    "computers.paper",
                    "key",
                    words,
                    button("computers.words", "24 words…").enabled(is_free),
                )
            }
            None => line(
                "computers.paper",
                "warning",
                "There are no 24 words yet.".into(),
                button("computers.words", "Type the 24 words…").enabled(is_free),
            ),
        };
        let reads = self.at.paper.as_ref().and_then(|paper| {
            host.page_for_one()?;
            let name = host.name();
            Some(match paper.is_at_host {
                Some(true) => line(
                    "computers.reads",
                    "ok",
                    format!(
                        "With the paper alone, a new computer can read your repository at {name}."
                    ),
                    View::new(),
                ),
                _ => line(
                    "computers.reads",
                    "warning",
                    format!("The paper alone can’t read your repository at {name} yet."),
                    button("computers.paper-reads", "Let it…").enabled(is_free),
                ),
            })
        });
        let gone = self.at.removed.iter().enumerate().map(|(at, gone)| {
            let name = clean(&gone.name, 40);
            let words = format!(
                "{} still lets {name} read and change your repository.",
                host_name(&host)
            );
            let does = row([
                button(format!("computers.take-away.{at}"), "Take its key away…").enabled(is_free),
                button(format!("computers.is-gone.{at}"), "It is gone").enabled(is_free),
            ])
            .gap(6.0);
            line(&format!("computers.gone.{at}"), "warning", words, does)
        });
        let lines = [paper].into_iter().chain(reads).chain(gone);
        group("computers.host", "If everything is lost", lines).gap(6.0)
    }

    fn remove(&self, name: &str) -> View {
        let name = clean(name, 40);
        dialog(
            "warning",
            [
                label("computers.what", format!("Take {name} off the list?"))
                    .wrapped()
                    .strong(),
                paragraph(format!(
                    "{name} gets nothing new from then on, and nothing that it writes counts any more."
                ))
                .margins(6.0, 0.0, 0.0, 0.0),
                paragraph(
                    "It keeps what it knows. If it was lost or stolen, To look at has the passwords that you should change then.",
                )
                .margins(6.0, 0.0, 0.0, 0.0),
            ],
            [
                button("computers.remove-it", "Remove").on_return(),
                button("computers.keep-it", "Cancel").on_escape(),
            ],
        )
    }

    fn main(&self, cx: &ViewCx) -> View {
        let is_free = self.busy.is_empty();
        let (icon_name, words) = state(&self.status, &self.others(), cx.now());
        let state = row([
            icon(icon_name, 16.0),
            label("computers.state", words).wrapped().grow(),
        ])
        .gap(8.0)
        .align(Align::Start)
        .margins(0.0, 0.0, 8.0, 0.0);
        let chosen = self.chosen.and_then(|at| self.list.get(at));
        let may_go = chosen.is_some_and(|computer| !computer.is_this) && is_free;
        let table = column([
            self.table(cx),
            row([button("computers.remove", "Remove…").enabled(may_go)])
                .align_self(Align::End)
                .margins(6.0, 0.0, 0.0, 0.0),
        ]);
        let only_i = matches!(
            self.status.travel,
            Travel::OnlyHere {
                why: Why::NobodyKnows
            }
        );
        let only_i = only_i.then(|| {
            check_box("computers.only-i", "Only I can read this repository", false)
                .enabled(is_free)
                .margins(0.0, 0.0, 8.0, 0.0)
        });
        let rest: Vec<View> = match self.is_outside() {
            true => vec![self.ways_in()],
            false => [table]
                .into_iter()
                .chain(self.questions())
                .chain([self.paper().margins(10.0, 0.0, 0.0, 0.0)])
                .collect(),
        };
        let rest = match self.status.state == State::Open {
            true => rest,
            false => Vec::new(),
        };
        dialog(
            "computer",
            [state]
                .into_iter()
                .chain(only_i)
                .chain(rest)
                .chain([self.says()]),
            [button("computers.close", "Close").on_escape()],
        )
    }

    fn begin(&mut self, mut words: Words, cx: &mut Cx<Msg>) {
        words.opened(cx);
        self.words = Some(words);
    }

    /// The window for the words has closed.
    fn is_back(&mut self, cx: &mut Cx<Msg>) -> Stays {
        self.words = None;
        self.opened(cx);
        Stays::Open
    }

    fn take_away(&mut self, gone: GoneComputer, cx: &mut Cx<Msg>) {
        let host = self.host();
        let line = gone.line.clone().unwrap_or_default();
        match (host, self.way.clone()) {
            (Host::GitHub { owner, name }, Some(way)) if !line.is_empty() => {
                self.busy = "Doma asks you in a window of its own…";
                self.trouble.clear();
                self.said.clear();
                cx.work(move || Msg::Done {
                    to: KEY,
                    what: TAKEN,
                    done: Box::new(Taken(
                        gone.name,
                        host::take_away(&way, &owner, &name, &line),
                    )),
                });
            }
            (host, _) => {
                if let Some(page) = host.page_for_all() {
                    part::site(cx, &page);
                }
                let name = clean(&gone.name, 40);
                self.said =
                    format!("Delete the key of {name} on that page, and then click It is gone.");
            }
        }
    }
}

fn host_name(host: &Host) -> String {
    match host.name() {
        name if name == "your Git host" => "Your Git host".into(),
        name => name,
    }
}

impl Window for Computers {
    fn key(&self) -> &'static str {
        match &self.words {
            Some(words) => words.key(),
            None => KEY,
        }
    }

    fn window(&self) -> WindowSpec {
        if let Some(words) = &self.words {
            return words.window();
        }
        let width = Look::built_in().size.keys_parts.computers_window;
        WindowSpec::dialog(KEY, "Computers", "keys", width).icon("computer")
    }

    fn view(&self, cx: &ViewCx) -> View {
        match (&self.words, &self.removing) {
            (Some(words), _) => words.view(cx),
            (_, Some(name)) => self.remove(name),
            _ => self.main(cx),
        }
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, STATUS, Request::Status);
        part::ask(cx, KEY, ROWS, Request::Rows { apps: false });
        // Another computer may have done something.
        part::ask(cx, KEY, DID, Request::Look);
        self.read(cx);
        let profile = profile::profile();
        cx.work(move || Msg::Done {
            to: KEY,
            what: PROFILE,
            done: Box::new(FromProfile(profile.read())),
        });
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        if let Some(words) = &mut self.words {
            return match words.event(event, cx) {
                Stays::Closes => self.is_back(cx),
                Stays::Open => Stays::Open,
            };
        }
        let is_free = self.busy.is_empty();
        let id = event.id.as_str();
        let number = |start: &str| id.strip_prefix(start)?.parse::<usize>().ok();
        match (id, event.what) {
            ("", What::Close | What::Cancel) if self.removing.is_some() => self.removing = None,
            ("computers.keep-it", What::Activate) => self.removing = None,
            ("", What::Close | What::Cancel) | ("computers.close", What::Activate) => {
                return Stays::Closes;
            }
            (LIST, What::Select(selection)) => self.chosen = selection.lead,
            (LIST, What::Key(key)) if key.is(Key::Delete) && is_free => self.asks_to_remove(),
            ("computers.remove", What::Activate) if is_free => self.asks_to_remove(),
            ("computers.remove-it", What::Activate) => {
                if let Some(name) = self.removing.take() {
                    self.chosen = None;
                    let words = None;
                    self.does(
                        "Making a new key…",
                        Request::RemoveComputer { name, words },
                        cx,
                    );
                }
            }
            ("computers.words", What::Activate) if is_free => self.begin(words::begin(), cx),
            ("computers.paper-reads", What::Activate) if is_free => {
                self.begin(words::for_the_paper(), cx);
            }
            ("computers.ask", What::Activate) if is_free => {
                self.does("Asking…", Request::AskToEnter, cx);
            }
            ("computers.same", What::Activate) if is_free => {
                if let Some(code) = self.own_code().map(Into::into) {
                    self.does("Looking…", Request::SameCode { code }, cx);
                    self.has_compared = true;
                }
            }
            ("computers.only-i", What::Change(Value::Bool(yes))) if is_free => {
                self.does("Sending…", Request::OnlyIReadIt { yes }, cx);
            }
            (_, What::Activate) if is_free => {
                let others = self
                    .asking
                    .iter()
                    .filter(|asking| asking.name != self.status.computer);
                let others: Vec<doma_keys::Asking> = others.cloned().collect();
                let asking = |start| others.get(number(start)?).cloned();
                let gone = |start| self.at.removed.get(number(start)?).cloned();
                if let Some(one) = asking("computers.let-in.") {
                    let (name, code) = (one.name, one.code);
                    self.does(
                        "Doma asks you in a window of its own…",
                        Request::LetIn { name, code },
                        cx,
                    );
                } else if let Some(one) = asking("computers.send-away.") {
                    let (name, code) = (one.name, one.code);
                    self.does("Turning it away…", Request::SendAway { name, code }, cx);
                } else if let Some(gone) = gone("computers.take-away.") {
                    self.take_away(gone, cx);
                } else if let Some(gone) = gone("computers.is-gone.") {
                    let key = HostKey::Computer(gone.name);
                    self.does("", Request::IsAtHost { key, yes: false }, cx);
                }
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        if let Msg::Happened(Happened::Status(status)) = &message {
            self.status = status.clone();
        }
        if let Some(words) = &mut self.words {
            return match words.message(message, cx) {
                Stays::Closes => self.is_back(cx),
                Stays::Open => Stays::Open,
            };
        }
        match message {
            Msg::Happened(Happened::Status(_) | Happened::Changed) => {
                if !self.is_outside() && self.said == COMPARED {
                    self.said.clear();
                }
                self.read(cx);
            }
            Msg::Answer { what, answer, .. } => match (what, answer) {
                (STATUS, Ok(Reply::Status(status))) => self.status = status,
                (LIST_OF, Ok(Reply::Computers { list, asking })) => {
                    let chosen = self.chosen.and_then(|at| self.list.get(at)).cloned();
                    self.chosen = chosen
                        .and_then(|chosen| list.iter().position(|one| one.name == chosen.name));
                    (self.list, self.asking) = (list, asking);
                }
                (AT_HOST, Ok(Reply::AtHost(at))) => self.at = at,
                (ROWS, Ok(Reply::Rows(rows))) => {
                    let mut rows = rows.iter();
                    let has = rows.any(|row| row.deleted.is_none() && row.from == github::TOKEN);
                    self.way = host::way().filter(|_| has);
                }
                (DID, answer) => {
                    self.busy = "";
                    let has_compared = std::mem::take(&mut self.has_compared);
                    match answer {
                        Ok(_) if has_compared => {
                            self.said = COMPARED.into();
                        }
                        Err(Refusal::No | Refusal::Nobody) | Ok(_) => {}
                        Err(why) => self.trouble = why.to_string(),
                    }
                    self.read(cx);
                }
                // The state says that it is locked.
                (_, Err(Refusal::Locked)) => {}
                (_, Err(why)) => self.trouble = why.to_string(),
                _ => {}
            },
            Msg::Done { what, done, .. } => match what {
                PROFILE => {
                    if let Ok(own) = done.downcast::<FromProfile>() {
                        self.own = own.0.unwrap_or_default();
                    }
                }
                TAKEN => {
                    self.busy = "";
                    if let Ok(taken) = done.downcast::<Taken>() {
                        let Taken(name, is_gone) = *taken;
                        let shown = clean(&name, 40);
                        match is_gone {
                            Ok(found) => {
                                let key = HostKey::Computer(name);
                                self.does("", Request::IsAtHost { key, yes: false }, cx);
                                self.said = match found {
                                    true => format!("GitHub doesn’t let {shown} in any more."),
                                    false => format!("GitHub doesn’t know the key of {shown}."),
                                };
                            }
                            Err(why) => {
                                self.trouble = why;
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

impl Computers {
    fn asks_to_remove(&mut self) {
        let chosen = self.chosen.and_then(|at| self.list.get(at));
        self.removing = chosen
            .filter(|computer| !computer.is_this)
            .map(|computer| computer.name.clone());
    }
}
