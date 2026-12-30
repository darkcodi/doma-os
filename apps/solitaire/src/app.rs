//! Solitaire as an app: menus, the mouse and the keyboard become steps of a game, and the clock runs beside it.

use crate::cursor::Cursor;
use crate::faces::Back;
use crate::felt::Act;
use crate::game::{Draw, Game, Kept, Move, Pile, Rules, Scoring};
use crate::view::{self, ids};
use doma_toolkit::*;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, RandomState};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "solitaire",
    name: "Solitaire",
};

/// A dialog over the window, with what is chosen in it so far.
pub(crate) enum Dialog {
    Deck(Back),
    Options(Options),
    /// After a win.
    Again,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(crate) struct Options {
    pub rules: Rules,
    pub status_bar: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            rules: Rules::default(),
            status_bar: true,
        }
    }
}

/// The cards jump, or they have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Party {
    GoesOn,
    IsOver,
}

pub struct Solitaire {
    pub(crate) game: Game,
    pub(crate) options: Options,
    pub(crate) back: Back,
    /// The number of the next deal, if somebody has asked for one.
    seed: Option<u64>,
    /// The cards that hang on the mouse.
    pub(crate) lifted: Option<(Pile, usize)>,
    pub(crate) cursor: Cursor,
    /// Somebody plays with the keyboard.
    pub(crate) shows_cursor: bool,
    pub(crate) party: Option<Party>,
    pub(crate) dialog: Option<Dialog>,
    /// Since when the clock runs, and what it showed then.
    began: Option<(Timestamp, u32)>,
    /// It goes on by itself in a moment.
    ticks: bool,
    /// Somebody can see the window.
    is_shown: bool,
    /// The game after its last step. A second more is no reason to write to the disk.
    kept: Kept,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Choices {
    back: Back,
    #[serde(flatten)]
    options: Options,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// Replaying a deal needs the rules it began with, even after a profile switch.
    game: Option<Kept>,
}

pub enum Msg {
    /// A second is over.
    Tick,
    AboutOpened(zbus::Result<u32>),
}

/// What follows a word on the command line.
fn after<'a>(args: &'a [String], word: &str) -> Option<&'a str> {
    let at = args.iter().position(|arg| arg == word)?;
    args.get(at + 1).map(String::as_str)
}

async fn open_about() -> zbus::Result<u32> {
    let bus = zbus::Connection::session().await?;
    let session = doma_bus::SessionProxy::new(&bus).await?;
    session.open("about", &[], "").await
}

impl Solitaire {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Solitaire {
        let saved: Saved = start.saved_as();
        let choices: Choices = cx.preferences_as();
        let seed = after(&start.args, "--seed").and_then(|seed| seed.parse().ok());
        // Whoever asks for a deal wants that one, and not the game from before.
        let before = saved.game.as_ref().filter(|_| seed.is_none());
        let before = before.and_then(Game::again).filter(|game| !game.is_won());
        let is_new = before.is_none();
        let game = before.unwrap_or_else(|| Game::deal(0, choices.options.rules));
        let mut app = Solitaire {
            kept: game.kept(),
            game,
            options: choices.options,
            back: choices.back,
            seed,
            lifted: None,
            cursor: Cursor::default(),
            shows_cursor: false,
            party: None,
            dialog: None,
            began: None,
            ticks: false,
            is_shown: true,
        };
        if is_new {
            app.deal();
        } else {
            app.apply_rules_to_unplayed_deal();
        }
        if let Some(moves) = after(&start.args, "--play") {
            if let Err(problem) = app.game.play_all(moves) {
                tracing::warn!("not all of these moves were possible: {problem}");
            }
            app.kept = app.game.kept();
        }
        app
    }

    fn apply_rules_to_unplayed_deal(&mut self) {
        if self.game.rules() != self.options.rules
            && self.kept.moves.is_empty()
            && self.began.is_none()
            && self.game.seconds() == 0
        {
            self.game = Game::deal(self.kept.seed, self.options.rules);
            self.kept = self.game.kept();
        }
    }

    fn deal(&mut self) {
        let seed = match &mut self.seed {
            Some(seed) => {
                let this = *seed;
                *seed = seed.wrapping_add(1);
                this
            }
            // The keys of a new one are random. A number that is this short can be read and typed.
            None => RandomState::new().hash_one(0) >> 32,
        };
        self.game = Game::deal(seed, self.options.rules);
        self.kept = self.game.kept();
        (self.lifted, self.party, self.began) = (None, None, None);
        self.cursor = Cursor::default();
    }

    /// Does a step of the game, if it is one.
    fn play(&mut self, one: Move, cx: &mut Cx<Msg>) {
        self.then(cx, |game| game.play(one));
    }

    /// Everything that can change the game. The clock begins with the first step.
    fn then(&mut self, cx: &mut Cx<Msg>, step: impl FnOnce(&mut Game) -> bool) {
        self.look_at_clock(cx);
        if step(&mut self.game) {
            if self.began.is_none() && !self.game.is_won() {
                self.began = Some((cx.now().timestamp(), self.game.seconds()));
                self.look_at_clock(cx);
            }
            self.kept = self.game.kept();
        }
        self.cursor.stay(self.game.table());
        if self.game.is_won() && self.party.is_none() {
            (self.party, self.began) = (Some(Party::GoesOn), None);
        }
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        let by_keys = matches!(act, Act::Go(_) | Act::Use | Act::SendHome | Act::LetGo);
        if act == Act::PartyOver {
            if self.party == Some(Party::GoesOn) {
                self.party = Some(Party::IsOver);
                self.dialog = Some(Dialog::Again);
            }
            return;
        }
        if by_keys && !self.shows_cursor {
            // Nobody uses a card without having seen which one it is.
            self.shows_cursor = true;
            return;
        }
        if !by_keys {
            self.shows_cursor = false;
            self.cursor.taken = None;
        }
        match act {
            Act::Pack => self.play(self.next_of_pack(), cx),
            Act::Turn(row) => self.play(Move::Turn(row), cx),
            Act::Home(pile) => self.send_home(pile, cx),
            Act::AllHome => self.then(cx, Game::play_home),
            Act::Lift(pile, count) => {
                let is_there = count > 0 && self.game.table().free(pile).len() >= count;
                self.lifted = (is_there && !self.game.is_won()).then_some((pile, count));
            }
            Act::Drop(to) => {
                if let (Some((from, count)), Some(to)) = (self.lifted.take(), to) {
                    self.play(Move::Take { from, count, to }, cx);
                    self.cursor = Cursor::at(to);
                }
            }
            Act::Go(way) => self.cursor.go(way, self.game.table()),
            Act::Use => {
                if let Some(one) = self.cursor.use_it(self.game.table()) {
                    self.play(one, cx);
                }
            }
            Act::SendHome => {
                self.cursor.taken = None;
                self.send_home(self.cursor.pile, cx);
            }
            Act::LetGo => self.cursor.taken = None,
            Act::PartyOver => {}
        }
    }

    fn next_of_pack(&self) -> Move {
        match self.game.table().pack.is_empty() {
            true => Move::Again,
            false => Move::Draw,
        }
    }

    fn send_home(&mut self, from: Pile, cx: &mut Cx<Msg>) {
        if let Some(one) = self.game.home_of(from) {
            self.play(one, cx);
        }
    }

    /// Reads the clock, and asks for the next second as long as somebody watches a game that runs.
    fn look_at_clock(&mut self, cx: &mut Cx<Msg>) {
        let Some((began, before)) = self.began.filter(|_| self.game.rules().timed) else {
            return;
        };
        let passed = cx.now().timestamp().duration_since(began).unsigned_abs();
        let seconds = u32::try_from(passed.as_secs()).unwrap_or(u32::MAX);
        self.game.set_seconds(before.saturating_add(seconds));
        if self.is_shown && !self.ticks && !self.game.is_won() {
            self.ticks = true;
            let rest = 1_000_000_000 - u64::from(passed.subsec_nanos());
            cx.after(Duration::from_nanos(rest), Msg::Tick);
        }
    }

    fn in_dialog(&mut self, id: &str, what: What, cx: &mut Cx<Msg>) {
        let chosen = Back::ALL
            .into_iter()
            .find(|back| view::back_id(*back) == id);
        match (&mut self.dialog, id, what) {
            (Some(Dialog::Deck(back)), _, What::Activate) if chosen.is_some() => {
                *back = chosen.unwrap_or(*back);
            }
            (Some(Dialog::Deck(back)), ids::DECK_OK, What::Activate)
            | (Some(Dialog::Deck(back)), _, What::Open(_)) => {
                self.back = chosen.unwrap_or(*back);
                self.dialog = None;
                cx.preferences_changed();
            }
            (Some(Dialog::Options(options)), ids::OPTIONS_OK, What::Activate) => {
                let is_new = options.rules != self.options.rules;
                self.options = *options;
                self.dialog = None;
                cx.preferences_changed();
                if is_new {
                    self.deal();
                }
            }
            (Some(Dialog::Options(options)), id, What::Change(Value::Bool(on))) => match id {
                ids::TIMED => options.rules.timed = on,
                ids::STATUS_BAR => options.status_bar = on,
                _ => options.choose(id),
            },
            (Some(Dialog::Again), ids::AGAIN_DEAL, What::Activate) => {
                self.dialog = None;
                self.deal();
            }
            (Some(_), ids::DECK_CANCEL | ids::OPTIONS_CANCEL | ids::AGAIN_NO, What::Activate)
            | (Some(_), _, What::Close | What::Cancel) => {
                self.dialog = None;
                self.party = None;
            }
            _ => {}
        }
    }
}

impl Options {
    /// One of the round choices.
    fn choose(&mut self, id: &str) {
        match id {
            ids::DRAW_ONE => self.rules.draw = Draw::One,
            ids::DRAW_THREE => self.rules.draw = Draw::Three,
            ids::STANDARD => self.rules.scoring = Scoring::Standard,
            ids::VEGAS => self.rules.scoring = Scoring::Vegas,
            ids::NO_SCORE => self.rules.scoring = Scoring::None,
            _ => {}
        }
    }
}

impl App for Solitaire {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn preferences(&self) -> serde_json::Value {
        serde_json::to_value(Choices {
            back: self.back,
            options: self.options,
        })
        .unwrap_or_default()
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let Choices { back, options } = cx.preferences_as();
        // Follow the profile for untouched controls without losing a choice
        // that is still waiting for OK.
        fn refresh<T: PartialEq>(draft: &mut T, old: T, new: T) {
            if *draft == old {
                *draft = new;
            }
        }
        match &mut self.dialog {
            Some(Dialog::Deck(draft)) => refresh(draft, self.back, back),
            Some(Dialog::Options(draft)) => {
                let old = self.options;
                refresh(&mut draft.status_bar, old.status_bar, options.status_bar);
                refresh(&mut draft.rules.draw, old.rules.draw, options.rules.draw);
                refresh(
                    &mut draft.rules.scoring,
                    old.rules.scoring,
                    options.rules.scoring,
                );
                refresh(&mut draft.rules.timed, old.rules.timed, options.rules.timed);
            }
            _ => {}
        }
        self.back = back;
        self.options = options;
        self.apply_rules_to_unplayed_deal();
    }

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self, Look::built_in())
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match &self.dialog {
            Some(Dialog::Deck(back)) if window == view::DECK => view::deck(*back, cx.look()),
            Some(Dialog::Options(options)) if window == view::OPTIONS => view::options(options),
            Some(Dialog::Again) if window == view::AGAIN => view::again(),
            _ => view::main_view(self, cx),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window != view::MAIN {
            return self.in_dialog(&event.id, event.what, cx);
        }
        match (event.id.as_str(), event.what) {
            (view::TABLE, What::Custom(act)) => {
                if let Ok(act) = serde_json::from_value(act) {
                    self.act(act, cx);
                }
            }
            (ids::DEAL, What::Activate) => self.deal(),
            (ids::UNDO, What::Activate) => {
                self.lifted = None;
                self.cursor.taken = None;
                self.then(cx, Game::undo);
            }
            (ids::DECK, What::Activate) => self.dialog = Some(Dialog::Deck(self.back)),
            (ids::OPTIONS, What::Activate) => self.dialog = Some(Dialog::Options(self.options)),
            (ids::ABOUT, What::Activate) => {
                cx.spawn(async { Msg::AboutOpened(open_about().await) });
            }
            (ids::CLOSE, What::Activate) | (_, What::Close) => {
                self.look_at_clock(cx);
                self.kept = self.game.kept();
                cx.quit();
            }
            (_, What::Shown(shown)) => {
                self.is_shown = shown;
                self.look_at_clock(cx);
            }
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Tick => {
                self.ticks = false;
                if self.is_shown {
                    self.look_at_clock(cx);
                }
            }
            Msg::AboutOpened(Ok(_)) => {}
            Msg::AboutOpened(Err(error)) => {
                tracing::warn!("System Properties can't be opened: {error}")
            }
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(Saved {
            game: Some(self.kept.clone()),
        })
        .unwrap_or_default()
    }
}
