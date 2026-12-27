//! Minesweeper as an app: menus, clicks and keys become a game, and the clock runs beside it.

use crate::board::{Act, Done};
use crate::game::{Game, Phase};
use crate::levels::{Best, BestTimes, LONGEST, LONGEST_NAME, Level, NOBODY, Size};
use crate::view::{self, ids};
use doma_toolkit::*;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, RandomState};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "minesweeper",
    name: "Minesweeper",
};

/// A dialog over the window.
pub(crate) enum Dialog {
    /// A board of your own, as it is being chosen.
    Custom(Size),
    Best,
    /// Who was the fastest, for this level and in so many seconds.
    Name(Level, u32, String),
}

pub struct Minesweeper {
    pub(crate) game: Game,
    /// None for a board of your own.
    pub(crate) level: Option<Level>,
    /// The size of the last one of these.
    own: Size,
    /// The right button also puts question marks.
    pub(crate) questions: bool,
    pub(crate) best: BestTimes,
    /// Who was asked for a name last.
    name: String,
    /// The board of the next game, if somebody has asked for one.
    seed: Option<u64>,
    /// The field that the mouse holds down, and whether it also holds those around it.
    pub(crate) held: Option<(usize, bool)>,
    /// The field that the keyboard is at.
    pub(crate) cursor: usize,
    /// Somebody plays with the keyboard.
    pub(crate) shows_cursor: bool,
    pub(crate) dialog: Option<Dialog>,
    /// When the first field was opened, as long as the game runs.
    began: Option<Timestamp>,
    /// What the clock shows.
    pub(crate) seconds: u32,
    /// The clock goes on by itself in a moment.
    ticks: bool,
    /// Somebody can see the window.
    is_shown: bool,
}

/// All that is remembered.
#[derive(Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Saved {
    level: Option<Level>,
    own: Size,
    questions: bool,
    best: BestTimes,
    name: String,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved {
            level: Some(Level::Beginner),
            own: Level::Beginner.size(),
            questions: true,
            best: BestTimes::default(),
            name: NOBODY.into(),
        }
    }
}

pub enum Msg {
    /// A second is over.
    Tick,
    AboutOpened(zbus::Result<u32>),
}

/// The number after `--seed`.
fn seed(args: &[String]) -> Option<u64> {
    let at = args.iter().position(|arg| arg == "--seed")?;
    args.get(at + 1)?.parse().ok()
}

/// Where the keyboard begins.
fn middle(size: Size) -> usize {
    size.high / 2 * size.wide + size.wide / 2
}

async fn open_about() -> zbus::Result<u32> {
    let bus = zbus::Connection::session().await?;
    let session = doma_bus::SessionProxy::new(&bus).await?;
    session.open("about", &[], "").await
}

impl Minesweeper {
    pub fn new(start: Start, _: &mut Cx<Msg>) -> Minesweeper {
        let saved: Saved = start.saved_as();
        let own = saved.own.within_limits();
        let size = saved.level.map_or(own, Level::size);
        let mut app = Minesweeper {
            game: Game::new(size, 0),
            level: saved.level,
            own,
            questions: saved.questions,
            best: saved.best,
            name: saved.name,
            seed: seed(&start.args),
            held: None,
            cursor: middle(size),
            shows_cursor: false,
            dialog: None,
            began: None,
            seconds: 0,
            ticks: false,
            is_shown: true,
        };
        app.new_game();
        app
    }

    fn new_game(&mut self) {
        let size = self.level.map_or(self.own, Level::size);
        let seed = match &mut self.seed {
            Some(seed) => {
                let this = *seed;
                *seed = seed.wrapping_add(1);
                this
            }
            // The keys of a new one are random.
            None => RandomState::new().hash_one(0),
        };
        if self.game.size() != size {
            self.cursor = middle(size);
        }
        self.game = Game::new(size, seed);
        self.held = None;
        self.began = None;
        self.seconds = 0;
    }

    fn play(&mut self, level: Option<Level>) {
        self.level = level;
        self.new_game();
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        match act {
            Act::Hold { at, around } => {
                self.held = at.map(|at| (at, around));
                self.shows_cursor = false;
                self.cursor = at.unwrap_or(self.cursor);
            }
            Act::LetGo(done) => {
                self.held = None;
                self.done(done, cx);
            }
            Act::Mark(at) => {
                (self.cursor, self.shows_cursor) = (at, false);
                self.game.mark(at, self.questions);
            }
            Act::Go(at) => (self.cursor, self.shows_cursor) = (at, true),
            Act::Use => {
                let at = self.cursor;
                let is_number = self.game.is_number(at);
                let done = if is_number { Done::Around } else { Done::Open };
                self.done(Some(done(at)), cx);
            }
            Act::MarkHere => self.game.mark(self.cursor, self.questions),
        }
    }

    fn done(&mut self, done: Option<Done>, cx: &mut Cx<Msg>) {
        let before = self.game.phase();
        match done {
            Some(Done::Open(at)) => self.game.open(at),
            Some(Done::Around(at)) => self.game.open_around(at),
            None => {}
        }
        let phase = self.game.phase();
        if phase == before {
            return;
        }
        if before == Phase::Ready {
            self.began = Some(cx.now().timestamp());
        }
        self.look_at_clock(cx);
        if !self.game.is_on() {
            self.began = None;
        }
        if let (Phase::Won, Some(level)) = (phase, self.level)
            && self.best.is_beaten_by(level, self.seconds)
        {
            self.dialog = Some(Dialog::Name(level, self.seconds, self.name.clone()));
        }
    }

    /// Reads the clock, and asks for the next second as long as somebody watches a game that runs. It begins with 1.
    fn look_at_clock(&mut self, cx: &mut Cx<Msg>) {
        let Some(began) = self.began else { return };
        let passed = cx.now().timestamp().duration_since(began).unsigned_abs();
        let now = u32::try_from(passed.as_secs()).map_or(LONGEST, |s| s.saturating_add(1));
        self.seconds = self.seconds.max(now.min(LONGEST));
        let goes_on = self.game.is_on() && self.seconds < LONGEST;
        if goes_on && self.is_shown && !self.ticks {
            self.ticks = true;
            let rest = Duration::from_nanos(u64::from(1_000_000_000 - passed.subsec_nanos()));
            cx.after(rest, Msg::Tick);
        }
    }

    /// Writes down who was the fastest, and shows all three.
    fn remember(&mut self) {
        let Some(Dialog::Name(level, seconds, name)) = self.dialog.take() else {
            return;
        };
        let name = name.trim();
        let name = if name.is_empty() { NOBODY } else { name };
        self.name = name.to_owned();
        let best = Best {
            seconds,
            name: name.to_owned(),
        };
        self.best.set(level, best);
        self.dialog = Some(Dialog::Best);
    }

    fn in_dialog(&mut self, id: &str, what: What) {
        match (&mut self.dialog, id, what) {
            // Without an answer it is the name from before.
            (Some(Dialog::Name(..)), ids::NAME_OK, What::Activate)
            | (Some(Dialog::Name(..)), _, What::Close | What::Cancel) => self.remember(),
            (Some(Dialog::Name(_, _, name)), ids::NAME, What::Change(Value::Text(text))) => {
                *name = text.chars().take(LONGEST_NAME).collect();
            }
            (Some(Dialog::Custom(size)), id, What::Change(Value::Number(number))) => {
                let number = number as usize;
                match id {
                    ids::HIGH => size.high = number,
                    ids::WIDE => size.wide = number,
                    _ => size.mines = number,
                }
                *size = size.within_limits();
            }
            (Some(Dialog::Custom(size)), ids::CUSTOM_OK, What::Activate) => {
                self.own = *size;
                self.dialog = None;
                self.play(None);
            }
            (Some(Dialog::Best), ids::RESET, What::Activate) => self.best = BestTimes::default(),
            (_, ids::CUSTOM_CANCEL | ids::BEST_OK, What::Activate)
            | (_, _, What::Close | What::Cancel) => self.dialog = None,
            _ => {}
        }
    }
}

impl App for Minesweeper {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self, Look::built_in())
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let look = cx.look();
        match &self.dialog {
            Some(Dialog::Custom(size)) if window == view::CUSTOM => view::custom(*size, look),
            Some(Dialog::Best) if window == view::BEST => view::best(self, look),
            Some(Dialog::Name(level, _, name)) if window == view::NAME => view::name(*level, name),
            _ => view::main_view(self, look),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window != view::MAIN {
            return self.in_dialog(&event.id, event.what);
        }
        match (event.id.as_str(), event.what) {
            (view::BOARD, What::Custom(act)) => {
                if let Ok(act) = serde_json::from_value(act) {
                    self.act(act, cx);
                }
            }
            (view::FACE | ids::NEW, What::Activate) => self.new_game(),
            (ids::OWN, What::Activate) => self.dialog = Some(Dialog::Custom(self.game.size())),
            (ids::QUESTIONS, What::Activate) => self.questions = !self.questions,
            (ids::TIMES, What::Activate) => self.dialog = Some(Dialog::Best),
            (ids::ABOUT, What::Activate) => {
                cx.spawn(async { Msg::AboutOpened(open_about().await) });
            }
            (ids::CLOSE, What::Activate) | (_, What::Close) => cx.quit(),
            (id, What::Activate) => {
                let level = ids::LEVELS.iter().position(|level| *level == id);
                if let Some(level) = level {
                    self.play(Some(Level::ALL[level]));
                }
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
                self.look_at_clock(cx);
            }
            Msg::AboutOpened(Ok(_)) => {}
            Msg::AboutOpened(Err(error)) => {
                tracing::warn!("System Properties can't be opened: {error}")
            }
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(Saved {
            level: self.level,
            own: self.own,
            questions: self.questions,
            best: self.best.clone(),
            name: self.name.clone(),
        })
        .unwrap_or_default()
    }
}
