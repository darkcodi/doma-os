//! What the windows know and do.
//!
//! The list follows systemd. Only the memory has no signal, so it is read when somebody looks at the window, and again every few
//! seconds while it is the one in front.

use crate::outside::{Here, Known, Line, Outside};
use crate::rows::{self, Key, Row, is_switched_on, usually};
use crate::{sheet, view};
use doma_bus::types::PendingState;
use doma_profile::{Change, Computers};
use doma_toolkit::*;
use doma_units::act::Act;
use doma_units::systemd::{Service, Starts, State};
use doma_units::table::{self, Needs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "services",
    name: "Services",
};

/// How often the memory is read while the window is in front.
const AGAIN: Duration = Duration::from_secs(4);
/// The setting for how a service starts, before its name.
const START: &str = "service-start";

pub enum Msg {
    /// Of the system, or of whoever is signed in. `None` once systemd has nothing to say any more.
    Services(bool, Option<Vec<Service>>),
    Known(Option<Box<Known>>),
    Memory(Vec<(Key, u64)>),
    /// It is time to read the memory again, unless something came in between.
    Again(u64),
    Lines(Key, Vec<Line>),
    Did(Key, Act, Result<(), String>),
    Written(Result<(), String>),
    Opened(bool),
}

/// The properties of one, in a window of their own.
pub(crate) struct Sheet {
    pub key: Key,
    /// What was chosen and isn't applied.
    pub starts: Option<Starts>,
    /// `None` until they are read.
    pub lines: Option<Vec<Line>>,
    /// They are read right now, and once more if it has written something since then.
    is_reading: bool,
    again: bool,
}

/// Whether to stop one that the system needs.
pub(crate) struct Asking {
    pub key: Key,
    pub act: Act,
    /// The window it is asked in front of.
    pub above: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Preferences {
    system: bool,
    columns: serde_json::Value,
}

impl Preferences {
    fn columns(&self) -> Columns {
        view::columns().sorted_by("name").restored(&self.columns)
    }
}

pub struct Services {
    outside: Box<dyn Outside>,
    /// What systemd has. `None` until it has answered.
    system: Option<Vec<Service>>,
    session: Option<Vec<Service>>,
    /// systemd doesn't answer.
    pub(crate) is_gone: bool,
    pub(crate) known: Option<Known>,
    pub(crate) memory: HashMap<Key, u64>,
    /// The system's are in the list, too.
    pub(crate) all: bool,
    /// An address can show a system service without changing this choice.
    show_system: bool,
    pub(crate) columns: Columns,
    rows: Vec<Row>,
    chosen: Option<Key>,
    /// What was asked to start, stop or restart, and isn't done yet.
    pub(crate) busy: BTreeSet<Key>,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) asking: Option<Asking>,
    pub(crate) trouble: Option<(String, String)>,
    shown: bool,
    /// The windows of this app that have the keyboard: one or none.
    front: BTreeSet<String>,
    turn: u64,
    reading: bool,
    /// What an address has asked for, until the list is there.
    wanted: Option<(Key, bool)>,
}

impl Services {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Services {
        Services::with(Here, start, cx)
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> Services {
        let preferences: Preferences = cx.preferences_as();
        let mut app = Services {
            outside: Box::new(outside),
            system: None,
            session: None,
            is_gone: false,
            known: None,
            memory: HashMap::new(),
            all: preferences.system,
            show_system: preferences.system,
            columns: preferences.columns(),
            rows: Vec::new(),
            chosen: None,
            busy: BTreeSet::new(),
            sheets: Vec::new(),
            asking: None,
            trouble: None,
            shown: true,
            front: BTreeSet::new(),
            turn: 0,
            reading: false,
            wanted: None,
        };
        app.go_to(&start.args);
        app.outside.follow(cx);
        app
    }

    /// `doma:services/docker` and `doma:services/properties/docker`. Everything else is the list.
    fn go_to(&mut self, args: &[String]) {
        let place = args
            .iter()
            .find_map(|word| word.strip_prefix("doma:services/"));
        let Some(place) = place else { return };
        let (place, opens) = match place.strip_prefix("properties/") {
            Some(place) => (place, true),
            None => (place, false),
        };
        self.wanted = Some((Key::read(place), opens));
    }

    /// Once the list is there, the one that an address has named is chosen.
    fn arrive(&mut self, cx: &mut Cx<Msg>) {
        if !self.is_ready() {
            return;
        }
        let Some((key, opens)) = self.wanted.take() else {
            return;
        };
        if self.row(&key).is_none() && !self.all {
            self.all = true;
            self.arrange();
            // Nobody needs the whole list for a name that isn't in there either.
            if self.row(&key).is_none() {
                self.all = false;
                self.arrange();
            }
        }
        if let Some(at) = self.rows.iter().position(|row| row.key == key) {
            self.chosen = Some(key.clone());
            cx.reveal(view::MAIN, view::LIST, at);
            if opens {
                self.open_sheet(key, cx);
            }
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.system.is_some() || self.is_gone
    }

    // --- The list -------------------------------------------------------------------------------------------------------

    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub(crate) fn row(&self, key: &Key) -> Option<&Row> {
        self.rows.iter().find(|row| row.key == *key)
    }

    pub(crate) fn chosen(&self) -> Option<&Row> {
        self.row(self.chosen.as_ref()?)
    }

    pub(crate) fn chosen_at(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.rows.iter().position(|row| row.key == *chosen)
    }

    /// The one that a window of properties is about, also if the list doesn't have it right now.
    pub(crate) fn any(&self, key: &Key) -> Option<Row> {
        self.row(key)
            .cloned()
            .or_else(|| self.make_rows(true).into_iter().find(|row| row.key == *key))
    }

    fn make_rows(&self, all: bool) -> Vec<Row> {
        let list = |list: &Option<Vec<Service>>| list.clone().unwrap_or_default();
        let setup = self.known.as_ref().map(|known| &known.setup);
        rows::rows(&list(&self.system), &list(&self.session), setup, all)
    }

    fn arrange(&mut self) {
        let mut rows = self.make_rows(self.all);
        let (by, backwards) = self.columns.sort().unwrap_or(("name", false));
        match by {
            "state" => rows.sort_by_key(|row| (row.state_word().is_empty(), row.state_word())),
            "starts" => rows.sort_by_key(|row| rows::starts_word(row.starts)),
            "memory" => rows.sort_by_key(|row| self.memory.get(&row.key).copied().unwrap_or(0)),
            "about" => rows.sort_by_cached_key(|row| row.about.to_lowercase()),
            _ => {}
        }
        if backwards {
            rows.reverse();
        }
        self.rows = rows;
    }

    /// The windows about a service that has vanished end, and don't come back with it. While systemd is away, they wait.
    fn forget_what_is_gone(&mut self, session: bool) {
        let list = if session { &self.session } else { &self.system };
        if list.is_none() {
            return;
        }
        let sheets = self.sheets.iter().map(|sheet| &sheet.key);
        let keys = sheets.chain(self.asking.iter().map(|asking| &asking.key));
        let gone: BTreeSet<Key> = keys
            .filter(|key| key.session == session && self.any(key).is_none())
            .cloned()
            .collect();
        self.sheets.retain(|sheet| !gone.contains(&sheet.key));
        self.asking.take_if(|asking| gone.contains(&asking.key));
    }

    // --- Memory ---------------------------------------------------------------------------------------------------------

    fn read_memory(&mut self, cx: &mut Cx<Msg>) {
        self.turn += 1;
        if !self.shown || self.reading {
            return;
        }
        let of = |session: bool, list: &Option<Vec<Service>>| -> Vec<(Key, String)> {
            let list = list
                .iter()
                .flatten()
                .filter(|service| service.state != State::Off);
            list.filter_map(|service| {
                Some((
                    Key {
                        session,
                        unit: service.unit.clone(),
                    },
                    service.group.clone()?,
                ))
            })
            .collect()
        };
        let mut groups = of(false, &self.system);
        groups.extend(of(true, &self.session));
        if !groups.is_empty() {
            self.reading = true;
            self.outside.memory(groups, cx);
        }
    }

    // --- Start, stop, restart ----------------------------------------------------------------------------------------------

    pub(crate) fn can(&self, row: &Row, act: Act) -> bool {
        if !row.can_act() || self.busy.contains(&row.key) {
            return false;
        }
        // The helper refuses the others.
        let starts = table::can_be_started(&row.key.unit, row.key.session);
        match act {
            Act::Start => !row.is_on() && row.starts != Starts::Never && starts,
            Act::Stop => row.is_on(),
            Act::Restart => row.is_on() && starts,
        }
    }

    /// Asks first, if the system needs it.
    fn want(&mut self, key: Option<Key>, act: Act, above: &str, cx: &mut Cx<Msg>) {
        let Some(row) = key
            .and_then(|key| self.any(&key))
            .filter(|row| self.can(row, act))
        else {
            return;
        };
        let ends = row.ends();
        let asks = match act {
            Act::Start => false,
            Act::Stop => row.is_systems(),
            Act::Restart => ends,
        };
        match asks {
            true => {
                self.asking = Some(Asking {
                    key: row.key,
                    act,
                    above: above.into(),
                })
            }
            false => self.act(row.key, act, cx),
        }
    }

    fn act(&mut self, key: Key, act: Act, cx: &mut Cx<Msg>) {
        self.busy.insert(key.clone());
        self.outside.act(key, act, cx);
    }

    // --- Properties -----------------------------------------------------------------------------------------------------

    fn open_sheet(&mut self, key: Key, cx: &mut Cx<Msg>) {
        if self.any(&key).is_none() {
            return;
        }
        if self.sheets.iter().any(|sheet| sheet.key == key) {
            return cx.raise(sheet::window(&key));
        }
        self.sheets.push(Sheet {
            key: key.clone(),
            starts: None,
            lines: None,
            is_reading: false,
            again: false,
        });
        if key.unit != "search-index" {
            self.read_lines(&key, cx);
        }
    }

    /// One at a time: a service that crashes again and again would start more and more of them.
    fn read_lines(&mut self, key: &Key, cx: &mut Cx<Msg>) {
        let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.key == *key) else {
            return;
        };
        if std::mem::replace(&mut sheet.is_reading, true) {
            sheet.again = true;
        } else {
            self.outside.lines(key.clone(), cx);
        }
    }

    /// How it starts by the profile, whether that is active or not.
    pub(crate) fn starts(&self, row: &Row) -> Starts {
        let setup = self.known.as_ref().map(|known| &known.setup);
        if let (Some(switch), Some(known), Some(setup)) = (row.switch(), row.known, setup) {
            let is_on = is_switched_on(setup, switch);
            return if is_on { usually(known) } else { Starts::Never };
        }
        match setup
            .and_then(|setup| setup.service_start.get(&row.key.unit))
            .map(String::as_str)
        {
            Some("never") if !row.key.session => Starts::Never,
            Some("when-needed") if !row.key.session => Starts::WhenNeeded,
            Some("by-itself") if !row.key.session => Starts::ByItself,
            // It was never, and that is gone from the profile, but the system still has it.
            _ if row.starts == Starts::Never => match row
                .service
                .as_ref()
                .is_some_and(|service| service.has_trigger)
            {
                true => Starts::WhenNeeded,
                false => Starts::ByItself,
            },
            _ => row.starts,
        }
    }

    /// The ways in which it could start.
    pub(crate) fn ways(&self, row: &Row) -> Vec<Starts> {
        if let (Some(_), Some(known)) = (row.switch(), row.known) {
            return vec![usually(known), Starts::Never];
        }
        let is_triggered = row
            .service
            .as_ref()
            .is_some_and(|service| service.has_trigger);
        let waits = is_triggered
            || row.starts == Starts::WhenNeeded
            || self.starts(row) == Starts::WhenNeeded;
        let all = [
            (Starts::ByItself, true),
            (Starts::WhenNeeded, waits),
            (Starts::Never, true),
        ];
        all.into_iter()
            .filter(|(_, is_there)| *is_there)
            .map(|(way, _)| way)
            .collect()
    }

    /// Whether the profile says how it starts.
    pub(crate) fn has_own(&self, row: &Row) -> bool {
        let setup = self.known.as_ref().map(|known| &known.setup);
        setup.is_some_and(|setup| {
            !row.key.session && setup.service_start.contains_key(&row.key.unit)
        })
    }

    /// Why nobody can choose here how it starts.
    pub(crate) fn always(&self, row: &Row) -> Option<&'static str> {
        match row.needs {
            _ if row.key.session => {
                Some("It belongs to your session, and starts and ends with it.")
            }
            // Somebody has written it into the profile by hand, so it can go from there.
            Some(Needs::Base) if !self.has_own(row) => Some(
                "This computer can't start or be repaired without it, so this can't be changed.",
            ),
            _ => None,
        }
    }

    /// Where a change stands that isn't active yet.
    pub(crate) fn pending(&self, row: &Row) -> Option<PendingState> {
        let own = format!("{START}.{}", row.key.unit);
        let key = row.switch().unwrap_or(&own);
        let mut pending = self.known.as_ref()?.pending.iter();
        Some(
            pending
                .find(|pending| pending.difference.key == key && !row.key.session)?
                .state,
        )
    }

    /// Writes how it starts into the profile, if that is new.
    fn apply(&mut self, at: usize, cx: &mut Cx<Msg>) {
        let Some(way) = self.sheets[at].starts.take() else {
            return;
        };
        let Some(row) = self.any(&self.sheets[at].key.clone()) else {
            return;
        };
        if way == self.starts(&row) || self.always(&row).is_some() {
            return;
        }
        let computers = Computers::All;
        if let Some(switch) = row.switch() {
            let change = Change::Set {
                key: switch.into(),
                value: (way != Starts::Never).into(),
                computers,
            };
            // The session reads this one itself.
            let is_live = row.known.is_some_and(|known| known.made_by_session);
            return self.outside.write(vec![change], !is_live, cx);
        }
        let key = format!("{START}.{}", row.key.unit);
        let has_own = self.has_own(&row);
        let word = match way {
            Starts::Never => Some("never"),
            // Without a line in the profile, it is as it was.
            _ if has_own => None,
            Starts::WhenNeeded => Some("when-needed"),
            Starts::ByItself => Some("by-itself"),
        };
        let change = match word {
            Some(word) => Change::Set {
                key,
                value: word.into(),
                computers,
            },
            None => Change::Unset { key, computers },
        };
        self.outside.write(vec![change], true, cx);
    }

    // --- Events ---------------------------------------------------------------------------------------------------------

    fn sheet_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some(at) = self
            .sheets
            .iter()
            .position(|sheet| sheet::window(&sheet.key) == event.window)
        else {
            return;
        };
        let key = self.sheets[at].key.clone();
        match (event.id.as_str(), &event.what) {
            ("service.start", What::Activate) => {
                self.want(Some(key), Act::Start, &event.window, cx)
            }
            ("service.stop", What::Activate) => self.want(Some(key), Act::Stop, &event.window, cx),
            ("service.restart", What::Activate) => {
                self.want(Some(key), Act::Restart, &event.window, cx)
            }
            ("service.events", What::Activate) => {
                self.outside.open("events", vec![events_of(&key)], cx)
            }
            ("service.changes", What::Activate) => self.outside.open("changes", Vec::new(), cx),
            ("service.apply", What::Activate) => self.apply(at, cx),
            ("service.ok", What::Activate) => {
                self.apply(at, cx);
                self.sheets.remove(at);
            }
            ("", What::Close | What::Cancel) | ("service.cancel", What::Activate) => {
                self.sheets.remove(at);
            }
            (id, What::Activate | What::Change(_)) => {
                let way = sheet::WAYS
                    .iter()
                    .find(|(_, name)| *name == id)
                    .map(|(way, _)| *way);
                if let Some(way) = way {
                    self.sheets[at].starts = Some(way);
                }
            }
            _ => {}
        }
    }

    fn choose_system(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.all = on;
        self.show_system = on;
        self.arrange();
        cx.preferences_changed();
    }

    fn main_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let chosen = self.chosen.clone();
        match (event.id.as_str(), event.what) {
            ("", What::Close) | ("services.close", What::Activate) => cx.quit(),
            ("", What::Shown(shown)) => {
                self.shown = shown;
                self.read_memory(cx);
            }
            (view::LIST, What::Select(chosen)) => {
                self.chosen = chosen
                    .lead
                    .and_then(|at| Some(self.rows.get(at)?.key.clone()));
            }
            (view::LIST, What::Columns(columns)) => {
                self.columns = columns;
                self.arrange();
                cx.preferences_changed();
            }
            (view::LIST, What::Open(_)) | ("services.properties", What::Activate) => {
                if let Some(key) = chosen {
                    self.open_sheet(key, cx);
                }
            }
            ("services.system", What::Change(Value::Bool(on))) => {
                self.choose_system(on, cx);
            }
            ("services.system.menu", What::Activate) => self.choose_system(!self.all, cx),
            ("services.events-of", What::Activate) => {
                if let Some(key) = chosen {
                    self.outside.open("events", vec![events_of(&key)], cx);
                }
            }
            ("services.changes", What::Activate) => self.outside.open("changes", Vec::new(), cx),
            ("services.tasks", What::Activate) => self.outside.open("tasks", Vec::new(), cx),
            ("services.events", What::Activate) => self.outside.open("events", Vec::new(), cx),
            ("services.search", What::Activate) => self.outside.open("search", Vec::new(), cx),
            ("services.about", What::Activate) => self.outside.open("about", Vec::new(), cx),
            (id, What::Activate) => {
                // The links at the left do the same as the buttons and the menus.
                let act = id
                    .strip_prefix("services.link.")
                    .or_else(|| id.strip_prefix("services."));
                match act.and_then(Act::parse) {
                    Some(act) => self.want(chosen, act, view::MAIN, cx),
                    None if id == "services.link.properties" => {
                        if let Some(key) = chosen {
                            self.open_sheet(key, cx);
                        }
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }
}

/// The lines of one service in Event Viewer.
fn events_of(key: &Key) -> String {
    format!("doma:events/service/{}", key.text())
}

impl App for Services {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(Preferences {
            system: self.show_system,
            columns: self.columns.saved(),
        })
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let preferences: Preferences = cx.preferences_as();
        if self.show_system != preferences.system {
            self.show_system = preferences.system;
            self.all = preferences.system;
        }
        self.columns = preferences.columns();
        self.arrange();
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut all = vec![view::spec()];
        for sheet in &self.sheets {
            if let Some(row) = self.any(&sheet.key) {
                all.push(sheet::spec(&row));
            }
        }
        if let Some(asking) = &self.asking {
            let name = self
                .any(&asking.key)
                .map(|row| row.name)
                .unwrap_or_default();
            let act = if asking.act == Act::Stop {
                "Stop"
            } else {
                "Restart"
            };
            all.push(
                WindowSpec::alert(view::ASK, format!("{act} {name}"), asking.above.as_str())
                    .icon("services"),
            );
        }
        if self.trouble.is_some() {
            all.push(WindowSpec::alert(view::TROUBLE, APP.name, view::MAIN));
        }
        all
    }

    /// Half a window of nothing isn't worth opening. systemd answers in a few hundredths of a second.
    fn not_yet(&self, window: &str) -> bool {
        window == view::MAIN && !self.is_ready()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            view::MAIN => view::main(self, cx),
            view::ASK => self
                .asking
                .as_ref()
                .and_then(|asking| view::question(self, asking))
                .unwrap_or_default(),
            view::TROUBLE => {
                let (what, why) = self
                    .trouble
                    .as_ref()
                    .map(|(what, why)| (&**what, &**why))
                    .unwrap_or_default();
                let ok = button("trouble.ok", "OK").on_return().on_escape();
                alert("trouble", "warning", what, why, [ok])
            }
            _ => {
                let sheet = self
                    .sheets
                    .iter()
                    .find(|sheet| sheet::window(&sheet.key) == window);
                sheet
                    .and_then(|sheet| sheet::view(self, sheet, cx))
                    .unwrap_or_default()
            }
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        view::row_menu(self)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if let (What::Active(active), "") = (&event.what, event.id.as_str()) {
            match active {
                true => self.front.insert(event.window.clone()),
                false => self.front.remove(&event.window),
            };
            if *active {
                self.read_memory(cx);
            }
            return;
        }
        match event.window.as_str() {
            view::MAIN => self.main_event(event, cx),
            view::ASK => match (event.id.as_str(), &event.what) {
                ("ask.yes", What::Activate) => {
                    if let Some(asking) = self.asking.take() {
                        self.act(asking.key, asking.act, cx);
                    }
                }
                ("ask.no", What::Activate) | (_, What::Close | What::Cancel) => self.asking = None,
                _ => {}
            },
            view::TROUBLE => {
                if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                    self.trouble = None;
                }
            }
            _ => self.sheet_event(&event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Services(session, services) => {
                if !session {
                    self.is_gone = services.is_none();
                }
                let place = if session {
                    &mut self.session
                } else {
                    &mut self.system
                };
                let before = std::mem::replace(place, services);
                self.arrange();
                self.arrive(cx);
                self.read_memory(cx);
                self.forget_what_is_gone(session);
                // It has said something when it began or ended.
                let now = if session { &self.session } else { &self.system };
                let state = |list: &Option<Vec<Service>>, unit: &str| {
                    let one = list.iter().flatten().find(|service| service.unit == unit)?;
                    Some((one.state, one.since))
                };
                let keys = self.sheets.iter().map(|sheet| sheet.key.clone());
                let keys: Vec<Key> = keys
                    .filter(|key| {
                        key.session == session && state(&before, &key.unit) != state(now, &key.unit)
                    })
                    .collect();
                for key in keys {
                    self.read_lines(&key, cx);
                }
            }
            Msg::Known(known) => {
                self.known = known.map(|known| *known);
                self.arrange();
            }
            Msg::Memory(memory) => {
                self.reading = false;
                self.memory = memory.into_iter().collect();
                if self.columns.sort().is_some_and(|(by, _)| by == "memory") {
                    self.arrange();
                }
                self.turn += 1;
                if self.shown && !self.front.is_empty() {
                    cx.after(AGAIN, Msg::Again(self.turn));
                }
            }
            Msg::Again(turn) => {
                if turn == self.turn && !self.front.is_empty() {
                    self.read_memory(cx);
                }
            }
            Msg::Lines(key, lines) => {
                if let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.key == key) {
                    sheet.lines = Some(lines);
                    sheet.is_reading = false;
                    if std::mem::take(&mut sheet.again) {
                        self.read_lines(&key, cx);
                    }
                }
            }
            Msg::Did(key, act, did) => {
                self.busy.remove(&key);
                if let Err(why) = did {
                    let name = self.any(&key).map_or(key.unit, |row| row.name);
                    let act = match act {
                        Act::Start => "started",
                        Act::Stop => "stopped",
                        Act::Restart => "restarted",
                    };
                    self.trouble = Some((format!("{name} wasn't {act}."), why));
                }
            }
            Msg::Written(done) => {
                if let Err(why) = done {
                    self.trouble = Some(("Your profile wasn't changed.".into(), why));
                }
            }
            Msg::Opened(opened) => {
                if !opened {
                    let why = "The part of Doma that starts apps doesn't answer.";
                    self.trouble = Some(("That window can't be opened.".into(), why.into()));
                }
            }
        }
    }

    fn called(&mut self, words: Vec<String>, cx: &mut Cx<Msg>) {
        self.go_to(&words);
        self.arrive(cx);
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let key = Key::read(name.strip_prefix(view::ROW)?);
        (list == view::LIST)
            .then(|| self.rows.iter().position(|row| row.key == key))
            .flatten()
    }
}
