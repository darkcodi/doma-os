//! One tab: a program, its screen, and where the person is in it.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use alacritty_terminal::{
    Term,
    grid::{Dimensions, Scroll},
    index::{Column, Direction, Line, Point},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::TermMode,
    vte::ansi::{Processor, StdSyncHandler},
};
use doma_toolkit::{CellRow, KeyPress, Mods};
use rustix::process::{Pid, PidfdFlags, pidfd_open};

use crate::{
    colors::Palette,
    feed::{self, Call, Colors, Ear, Line as Way, News},
    find::Search,
    keys,
    links::{self, Link},
    mouse,
    screen::{self, Light, Over, Shown},
    settings::Settings,
    shell::{self, Inside, Order, Room, Shell},
    who::{Facts, Seen, Who},
    words,
};

impl Dimensions for Room {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// A place on the screen: a row, counted from the oldest line that is kept, a column, and whether it is in the right half of
/// the cell.
pub type Spot = (usize, usize, bool);

/// How much is marked with a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marks {
    Letters,
    Words,
    Lines,
    Block,
}

/// Everything that a picture of a tab needs.
pub struct Look {
    pub rows: Vec<Arc<CellRow>>,
    pub shown: Shown,
    /// The number of the first row that shows, counted from the oldest line that is kept.
    pub first: usize,
    /// All rows, with those that are kept.
    pub total: usize,
    /// Where the content is scrolled to, in pixels.
    pub at: i32,
    /// The first row of the link under the pointer: its number, its first column and how many it has.
    pub link: Option<(usize, usize, usize)>,
}

/// Where the last picture was, to find out how far the person has scrolled since.
#[derive(Clone, Copy, Default)]
struct Place {
    at: i32,
    history: usize,
    offset: usize,
    /// The first row is above the edge by this many pixels, because two fingers don't scroll by whole lines.
    part: i32,
}

pub struct Session {
    pub number: u64,
    term: Arc<FairMutex<Term<Ear>>>,
    ear: Ear,
    way: Way,
    inside: Inside,
    colors: Colors,
    room: Cell<Room>,
    place: Cell<Place>,
    rows: RefCell<Vec<Arc<CellRow>>>,
    /// The program that this tab is for, unless it is the person's shell.
    given: Option<String>,
    /// It has ended, and what it said last can still be read.
    over: Cell<bool>,
    /// What a program calls itself, and which one. Shells set the title at every prompt, and it doesn't fit any more once
    /// something runs.
    title: RefCell<Option<(String, Option<String>)>>,
    /// What is in front there, and in which folder.
    front: RefCell<(Option<String>, Option<PathBuf>)>,
    facts: Rc<Facts>,
    /// Whether that is root or on another computer. Nobody, if the person doesn't want to know.
    who: RefCell<Seen>,
    marks: Cell<bool>,
    /// How often somebody has looked since `sudo` began to wait for the password. 0 if it doesn't.
    pub waited: Cell<u32>,
    /// It rang, and nobody has looked since.
    pub rang: Cell<bool>,
    pub search: RefCell<Option<Search>>,
    pub link: RefCell<Option<Link>>,
    pub unfinished: RefCell<String>,
    /// Keys that are down, so that a program can hear which one was let go.
    held: RefCell<HashMap<u32, KeyPress>>,
}

impl Session {
    pub fn start(
        number: u64,
        order: &Order,
        settings: &Settings,
        palette: &Palette,
        facts: Rc<Facts>,
        call: impl Fn(Call) + Send + Sync + 'static,
    ) -> io::Result<Session> {
        // The window says how large it is before anything is drawn.
        let room = Room {
            columns: 80,
            rows: 24,
            cell: (8, 17),
        };
        let shell = Shell::start(order, room)?;
        let inside = shell.inside()?;
        let ear = Ear::new(call);
        let term = Term::new(settings.for_emulation(), &room, ear.clone());
        let term = Arc::new(FairMutex::new(term));
        let colors: Colors = Arc::new(Mutex::new(screen::answers(palette.clone())));
        let way = feed::start(shell, room, term.clone(), ear.clone(), colors.clone())?;
        let session = Session {
            number,
            term,
            ear,
            way,
            inside,
            colors,
            room: Cell::new(room),
            place: Cell::default(),
            rows: RefCell::default(),
            given: order.command.first().map(|program| {
                let name = program.rsplit('/').next().unwrap_or_default();
                words::plain(name, 40)
            }),
            over: Cell::new(false),
            title: RefCell::default(),
            front: RefCell::default(),
            facts,
            who: RefCell::default(),
            marks: Cell::new(settings.marks),
            waited: Cell::new(0),
            rang: Cell::new(false),
            search: RefCell::default(),
            link: RefCell::default(),
            unfinished: RefCell::default(),
            held: RefCell::default(),
        };
        // It has a name from the first moment on.
        session.look_inside();
        Ok(session)
    }

    pub fn set(&self, settings: &Settings, palette: &Palette) {
        *self.colors.lock().unwrap_or_else(PoisonError::into_inner) =
            screen::answers(palette.clone());
        self.term.lock().set_options(settings.for_emulation());
        if self.marks.replace(settings.marks) != settings.marks {
            self.look_inside();
        }
    }

    // --- Looking ----------------------------------------------------------------------------------------------------

    /// What shows now, in a window with this room. `at` is where the content is, if somebody has scrolled it since the last
    /// time.
    pub fn look(
        &self,
        room: Room,
        at: Option<i32>,
        palette: &Palette,
        light: Light,
        opens: bool,
    ) -> Look {
        // The emulation has no place for a wide letter in a single column, and ends with a panic.
        let room = Room {
            columns: room.columns.max(2),
            rows: room.rows.max(1),
            ..room
        };
        // Whatever is written from here on is news again.
        self.ear.looked();
        let mut term = self.term.lock();
        let old = self.room.replace(room);
        let is_other = old != room;
        if is_other {
            term.resize(room);
            self.way.resize(room);
        }
        // Another size moves the content, too, and that isn't the person scrolling.
        let at = at.filter(|_| !is_other);
        let place = self.follow(&mut term, at, is_other, i32::from(room.cell.1));
        if old.columns != room.columns
            && let Some(search) = &mut *self.search.borrow_mut()
        {
            search.again(&term);
        }
        let first = place.history - place.offset;
        let total = place.history + term.screen_lines();
        // One more if the first one shows only in part.
        let last = (first + term.screen_lines() + usize::from(place.part > 0)).min(total);
        let line = |row: usize| Line(row as i32 - place.history as i32);
        let mut search = self.search.borrow_mut();
        if let Some(search) = search.as_mut() {
            search.refresh(&term, line(first), line(last));
        }
        let found = search
            .as_mut()
            .map(|search| search.within(&term, line(first), line(last)));
        let link = self.link.borrow();
        let unfinished = self.unfinished.borrow();
        let over = Over {
            selected: term.selection.as_ref().and_then(|own| own.to_range(&term)),
            found: found.as_deref().unwrap_or_default(),
            found_now: search.as_ref().and_then(|search| search.now.clone()),
            link: link
                .as_ref()
                .filter(|_| opens)
                .map(|link| link.cells.clone()),
            unfinished: &unfinished,
        };
        let mut old = self.rows.borrow_mut();
        let (rows, shown) = screen::rows(&term, first..last, palette, &over, light, &old);
        old.clone_from(&rows);
        let columns = term.columns();
        let leads = link.as_ref().map(|link| {
            let (start, end) = (link.cells.start(), link.cells.end());
            let last = match end.line == start.line {
                true => end.column.0,
                false => columns - 1,
            };
            let row = (start.line.0 + place.history as i32).max(0) as usize;
            (row, start.column.0, last + 1 - start.column.0)
        });
        Look {
            link: leads,
            rows,
            shown,
            first,
            total,
            at: place.at,
        }
    }

    /// Finds out where the person is after the program has written something, and the other way round. Whoever is at the end
    /// stays there, and whoever reads further up sees the same lines as before.
    fn follow(&self, term: &mut Term<Ear>, at: Option<i32>, resized: bool, high: i32) -> Place {
        let old = self.place.get();
        let mut part = old.part;
        // Fewer are kept than before, or the program has cleared them.
        let clamp = |term: &mut Term<Ear>| {
            let over = term
                .grid()
                .display_offset()
                .saturating_sub(term.history_size());
            if over > 0 {
                term.scroll_display(Scroll::Delta(-(over as i32)));
            }
        };
        clamp(term);
        if let Some(at) = at.filter(|at| *at != old.at) {
            let row = (at / high).max(0) as usize;
            part = at.max(0) % high;
            let wanted = old.history.saturating_sub(row);
            if wanted == 0 {
                part = 0;
            }
            // Lines that came in between have moved the content on by as many.
            let since = match old.offset {
                0 => term.history_size().saturating_sub(old.history),
                offset => term.grid().display_offset().saturating_sub(offset),
            };
            let wanted = if wanted == 0 { 0 } else { wanted + since };
            let by = wanted as i32 - term.grid().display_offset() as i32;
            term.scroll_display(Scroll::Delta(by));
        }
        let (history, offset) = (term.history_size(), term.grid().display_offset());
        if offset == 0 {
            part = 0;
        }
        // By how many lines everything has moved up. A window that gets higher takes some back.
        let gone = match old.offset {
            _ if resized => history as i32 - old.history as i32,
            0 => history.saturating_sub(old.history) as i32,
            up => offset.saturating_sub(up) as i32,
        };
        if let Some(search) = &mut *self.search.borrow_mut() {
            search.moved(term, gone);
        }
        // Something else is under the pointer now. The next movement or click finds out what.
        if gone != 0 || (history, offset) != (old.history, old.offset) {
            self.link.take();
        }
        let place = Place {
            at: (history - offset) as i32 * high + part,
            history,
            offset,
            part,
        };
        self.place.set(place);
        place
    }

    /// Scrolls for a reason of its own. What moves apart from this is output.
    fn scroll(&self, term: &mut Term<Ear>, to: Scroll) {
        let before = term.grid().display_offset();
        term.scroll_display(to);
        let after = term.grid().display_offset();
        let place = self.place.get();
        self.place.set(Place {
            offset: (place.offset + after).saturating_sub(before),
            ..place
        });
    }

    /// Shows the newest lines again. True if they didn't.
    pub fn go_to_end(&self) -> bool {
        let mut term = self.term.lock();
        let was_up = term.grid().display_offset() > 0;
        self.scroll(&mut term, Scroll::Bottom);
        was_up
    }

    fn show(&self, term: &mut Term<Ear>, line: Line) {
        let (rows, offset) = (
            term.screen_lines() as i32,
            term.grid().display_offset() as i32,
        );
        let row = line.0 + offset;
        if (0..rows).contains(&row) {
            return;
        }
        // Not at the very edge: what is around it helps to understand it.
        self.scroll(term, Scroll::Delta(rows / 3 - row));
    }

    // --- What the program does --------------------------------------------------------------------------------------

    pub fn news(&self) -> News {
        let news = self.ear.take_news();
        if let Some(title) = &news.title {
            self.look_inside();
            let by = self.front.borrow().0.clone();
            let mut own = self.title.borrow_mut();
            // The emulation repeats the title when a setting changes.
            if title.as_ref() != own.as_ref().map(|(title, _)| title) {
                *own = title.clone().map(|title| (title, by));
            }
        }
        news
    }

    /// There was a rest from the news of this tab. True if there are some more already.
    pub fn listen(&self) -> bool {
        self.ear.listen()
    }

    /// Nobody sees this tab, but its name does. So the next output is news again, although nobody has looked at the last one.
    pub fn look_from_behind(&self) {
        self.ear.looked();
        self.look_inside();
    }

    /// Asks the kernel what is in front, for the name and the mark of the tab.
    pub fn look_inside(&self) {
        self.front
            .replace((self.inside.busy_with(), self.inside.folder()));
        let seen = match self.marks.get() {
            true => self.inside.who(&self.facts),
            false => Seen::default(),
        };
        let old = self.who.replace(seen.clone());
        if old.until != seen.until {
            // Whoever ends without a word is noticed, too, and without asking again and again.
            let process = seen.until.and_then(Pid::from_raw);
            let process = process.and_then(|pid| pidfd_open(pid, PidfdFlags::NONBLOCK).ok());
            self.way.watch(process);
        }
    }

    /// What is watched has ended, and the next one may have the same number.
    pub fn is_gone(&self) {
        self.who.borrow_mut().until = None;
    }

    /// `sudo` or one like it waits for the password.
    pub fn asks(&self) -> bool {
        self.who.borrow().asks
    }

    pub fn who(&self) -> Who {
        match self.is_over() {
            true => Who::Person,
            false => self.who.borrow().who.clone(),
        }
    }

    /// The number of its shell, or of what it was opened for.
    pub fn shell(&self) -> u32 {
        self.inside.first()
    }

    pub fn busy_with(&self) -> Option<String> {
        self.inside.busy_with().filter(|_| !self.is_over())
    }

    /// The program has ended. If it was the one that this tab is for, and something went wrong, then the tab stays: nobody
    /// could read the reason otherwise.
    pub fn stays(&self, code: Option<i32>) -> bool {
        // Whoever ends it with `Ctrl+C` knows the reason.
        const STOPPED: i32 = 128 + libc::SIGINT;
        let (Some(name), Some(code)) = (&self.given, code) else {
            return false;
        };
        if matches!(code, 0 | STOPPED) {
            return false;
        }
        self.over.set(true);
        // Out of whatever it was in: the other screen, the mouse, the cursor.
        let words = format!(
            "\x1b[?1049l\x1b[?1000;1002;1003;2004l\x1b[?25l\x1b[0m\r\n\
             “{name}” has ended with the error {code}. Return closes this tab."
        );
        Processor::<StdSyncHandler>::new().advance(&mut *self.term.lock(), words.as_bytes());
        true
    }

    pub fn is_over(&self) -> bool {
        self.over.get()
    }

    pub fn folder(&self) -> Option<PathBuf> {
        self.inside.folder()
    }

    /// What it is called: as the program says, or after the program or the folder.
    pub fn name(&self) -> String {
        if let Some(given) = self.given.as_ref().filter(|_| self.is_over()) {
            return given.clone();
        }
        match self.who() {
            Who::Root(None) => return "root".into(),
            Who::Root(Some(program)) => return format!("root: {program}"),
            Who::Away(computer) => return computer,
            Who::Person => {}
        }
        let front = self.front.borrow();
        if let Some((title, by)) = &*self.title.borrow()
            && *by == front.0
        {
            return short(title);
        }
        if let Some(program) = &front.0 {
            return program.clone();
        }
        let folder = front.1.as_deref().map(|folder| match std::env::home_dir() {
            Some(home) if folder == home => "~".to_string(),
            _ => folder
                .file_name()
                .map_or("/".into(), |name| words::plain(&name.to_string_lossy(), 60)),
        });
        folder.unwrap_or_else(|| "Terminal".into())
    }

    // --- What the person does --------------------------------------------------------------------------------------

    /// True if the program got something for it.
    pub fn press(&self, press: &KeyPress) -> bool {
        let did = if press.repeat {
            keys::Did::Repeat
        } else {
            keys::Did::Press
        };
        if let Some(code) = press.code {
            self.held.borrow_mut().insert(code, press.clone());
        }
        let bytes = keys::bytes(press, did, *self.term.lock().mode());
        let sent = bytes.is_some();
        self.way.write(bytes.unwrap_or_default());
        sent
    }

    pub fn let_go(&self, code: u32, mods: Mods) {
        let press = self.held.borrow_mut().remove(&code);
        let Some(press) = press else { return };
        let press = KeyPress { mods, ..press };
        let bytes = keys::bytes(&press, keys::Did::LetGo, *self.term.lock().mode());
        self.way.write(bytes.unwrap_or_default());
    }

    pub fn write(&self, text: &str) {
        self.way.write(text);
    }

    /// The window has the keyboard now, or not any more.
    pub fn focus(&self, has: bool) {
        if !has {
            self.held.borrow_mut().clear();
        }
        let mut term = self.term.lock();
        term.is_focused = has;
        if term.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.way.write(if has { "\x1b[I" } else { "\x1b[O" });
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Tells the program what the mouse did. False if it doesn't want to know.
    pub fn point(&self, did: mouse::Did, spot: Spot, mods: Mods) -> bool {
        let term = self.term.lock();
        let row = spot
            .0
            .saturating_sub(term.history_size())
            .min(term.screen_lines() - 1);
        let column = spot.1.min(term.columns() - 1);
        let wanted = term.mode().intersects(TermMode::MOUSE_MODE);
        if let Some(bytes) = mouse::bytes(did, (column, row), mods, *term.mode()) {
            self.way.write(bytes);
        }
        wanted
    }

    fn point_at(term: &Term<Ear>, (row, column, right): Spot) -> (Point, Direction) {
        let line = Line(row as i32 - term.history_size() as i32);
        let line = line.clamp(term.topmost_line(), term.bottommost_line());
        let side = if right {
            Direction::Right
        } else {
            Direction::Left
        };
        (
            Point::new(line, Column(column.min(term.columns() - 1))),
            side,
        )
    }

    pub fn mark(&self, spot: Spot, marks: Marks) {
        let mut term = self.term.lock();
        let (point, side) = Session::point_at(&term, spot);
        let kind = match marks {
            Marks::Letters => SelectionType::Simple,
            Marks::Words => SelectionType::Semantic,
            Marks::Lines => SelectionType::Lines,
            Marks::Block => SelectionType::Block,
        };
        term.selection = Some(Selection::new(kind, point, side));
    }

    /// Everything up to here is selected, too.
    pub fn mark_to(&self, spot: Spot) {
        let mut term = self.term.lock();
        let (point, side) = Session::point_at(&term, spot);
        if let Some(own) = &mut term.selection {
            own.update(point, side);
        }
    }

    pub fn mark_all(&self) {
        let mut term = self.term.lock();
        let (first, last) = (term.topmost_line(), term.bottommost_line());
        let mut all = Selection::new(
            SelectionType::Lines,
            Point::new(first, Column(0)),
            Direction::Left,
        );
        all.update(Point::new(last, term.last_column()), Direction::Right);
        term.selection = Some(all);
    }

    /// True if something was selected.
    pub fn unmark(&self) -> bool {
        self.term.lock().selection.take().is_some()
    }

    pub fn has_marked(&self) -> bool {
        let term = self.term.lock();
        term.selection.as_ref().is_some_and(|own| !own.is_empty())
    }

    pub fn marked(&self) -> Option<String> {
        let text = self.term.lock().selection_to_string()?;
        // A selection of lines ends with one more line, and everybody who pastes it would run the last one.
        let text = text.trim_end_matches('\n');
        (!text.is_empty()).then(|| text.to_string())
    }

    /// Writes a text as if the person had typed it. Programs that can tell the difference are told.
    pub fn paste(&self, text: &str) {
        let text = clean(text);
        self.way
            .write(match self.mode().contains(TermMode::BRACKETED_PASTE) {
                true => format!("\x1b[200~{text}\x1b[201~"),
                false => text,
            });
    }

    /// Whether the program in there takes each line of a paste for something that was typed, and runs it at once.
    pub fn runs_each_line(&self) -> bool {
        !self.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Whether a shell gets what is pasted. An editor or Claude Code only takes it as a text.
    pub fn feeds_shell(&self) -> bool {
        if self.runs_each_line() {
            return true;
        }
        let Some(name) = self.inside.busy_with() else {
            return true;
        };
        // Behind `ssh`, something that fills the screen is no shell.
        let fills = self.mode().contains(TermMode::ALT_SCREEN);
        shell::leads_to_shell(&name) && (!fills || shell::is_many(&name))
    }

    /// The link at this place, if there is one.
    pub fn link_at(&self, spot: Spot) -> Option<Link> {
        let term = self.term.lock();
        let (point, _) = Session::point_at(&term, spot);
        links::at(&term, point)
    }

    // --- Searching ------------------------------------------------------------------------------------------------

    pub fn search_for(&self, text: &str) {
        self.with_search(|search, term, from| search.set(text, term, from));
    }

    pub fn search_on(&self, older: bool) {
        self.with_search(|search, term, from| search.go(term, from, older));
    }

    fn with_search(&self, work: impl FnOnce(&mut Search, &Term<Ear>, Point)) {
        let mut term = self.term.lock();
        let mut search = self.search.borrow_mut();
        let search = search.get_or_insert_with(Search::new);
        let last = Line(term.screen_lines() as i32 - 1 - term.grid().display_offset() as i32);
        work(search, &term, Point::new(last, term.last_column()));
        if let Some(now) = &search.now {
            let line = now.start().line;
            self.show(&mut term, line);
        }
    }
}

/// Without what could end the paste or do something by itself. A new line is what the key sends.
fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    text.chars()
        .filter(|sign| matches!(sign, '\t' | '\r') || !sign.is_control())
        .collect()
}

/// Shells call themselves `ana@laptop: ~/Projects`. Who and where is no news on the own computer.
fn short(title: &str) -> String {
    let name = |variable| std::env::var(variable).unwrap_or_default();
    let own = format!("{}@{}:", name("USER"), links::own_name());
    title
        .strip_prefix(&own)
        .map(str::trim)
        .filter(|rest| !rest.is_empty())
        .unwrap_or(title)
        .to_string()
}
