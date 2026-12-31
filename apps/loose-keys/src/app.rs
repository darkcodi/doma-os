//! Which keys there are, and what is chosen.

use crate::outside::{self, Can, Outside, Went};
use crate::view;
use doma_keys::window::Page;
use doma_loose_keys::Key;
use doma_loose_keys::outside::Trouble;
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "loose-keys",
    name: "Keys in your files",
};

pub enum Msg {
    /// It goes through all files now.
    Looking,
    Listed(Result<Vec<Key>, String>, Can),
    /// For each key what came of it, or why it is still in its file.
    Moved(Vec<Result<Went, String>>),
    Protecting(Result<(), String>),
    /// Something else is protected now.
    Changed,
    /// Whether it looks once a day, if anybody knows, and whether that could be changed.
    Daily(Option<bool>, Result<(), String>),
    Nothing,
}

pub struct LooseKeys {
    outside: Outside,
    /// None: it is still looking.
    pub(crate) keys: Option<Vec<Key>>,
    pub(crate) is_long: bool,
    pub(crate) can: Can,
    pub(crate) selection: Selection,
    pub(crate) columns: Columns,
    /// Keys are on their way.
    pub(crate) moving: bool,
    /// It looks once a day. None: nobody knows.
    pub(crate) daily: Option<bool>,
    /// What has just happened, below the list until something else is chosen.
    pub(crate) said: Option<String>,
    /// So many keys are in Doma Keys and stay in their files, too, until the owner has typed the 24 words. A window says it.
    pub(crate) waits_for_words: usize,
    /// Why something didn't work.
    pub(crate) trouble: Option<(&'static str, String)>,
}

impl LooseKeys {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> LooseKeys {
        outside::follow(cx);
        LooseKeys::with(Outside::here(), start, cx)
    }

    /// With another home folder, for tests.
    pub fn with(outside: Outside, _: Start, cx: &mut Cx<Msg>) -> LooseKeys {
        outside.list(false, cx);
        outside.daily(None, cx);
        LooseKeys {
            outside,
            keys: None,
            is_long: false,
            can: Can {
                vault: Err(Trouble::Missing),
                gh: false,
                protect: false,
            },
            selection: Selection::maybe(None),
            columns: view::columns(),
            moving: false,
            daily: None,
            said: None,
            waits_for_words: 0,
            trouble: None,
        }
    }

    pub(crate) fn chosen(&self) -> Vec<&Key> {
        let keys = self.keys.as_deref().unwrap_or_default();
        keys.iter()
            .enumerate()
            .filter(|(at, _)| self.selection.contains(*at))
            .map(|(_, key)| key)
            .collect()
    }

    /// The chosen ones that can move.
    pub(crate) fn movable(&self) -> Vec<&Key> {
        self.chosen()
            .into_iter()
            .filter(|key| self.can.moves(key))
            .collect()
    }

    /// The one file that can be protected.
    pub(crate) fn protectable(&self) -> Option<&Key> {
        let chosen = self.chosen();
        let first = *chosen.first()?;
        (self.can.protect && !self.moving && chosen.iter().all(|key| key.path == first.path))
            .then_some(first)
    }

    fn put(&mut self, keys: Vec<Key>) {
        // The next one takes the place of what has gone.
        let first = self.selection.rows().next().unwrap_or(0);
        self.selection = Selection::maybe(keys.len().checked_sub(1).map(|last| first.min(last)));
        self.keys = Some(keys);
        self.is_long = false;
    }

    fn go(&mut self, id: &str, cx: &mut Cx<Msg>) {
        match id {
            view::MOVE if !self.moving => {
                let keys: Vec<Key> = self.movable().into_iter().cloned().collect();
                if !keys.is_empty() {
                    self.moving = true;
                    self.said = None;
                    self.outside.move_in(keys, cx);
                }
            }
            view::PROTECT => {
                if let Some(key) = self.protectable().cloned() {
                    self.outside.protect(key, cx);
                }
            }
            view::FINE if !self.moving => {
                let keys: Vec<Key> = self.chosen().into_iter().cloned().collect();
                if !keys.is_empty() {
                    self.said = None;
                    self.outside.be_fine_with(keys, cx);
                }
            }
            view::SHOW => {
                if let Some(key) = self.chosen().first() {
                    self.outside.show(&key.path, cx);
                }
            }
            view::AGAIN if !self.is_long && !self.moving => {
                self.said = None;
                self.outside.list(true, cx);
            }
            view::DAILY => {
                if let Some(on) = self.daily {
                    self.outside.daily(Some(!on), cx);
                }
            }
            view::CLOSE => self.close(cx),
            _ => {}
        }
    }

    fn close(&mut self, cx: &mut Cx<Msg>) {
        self.outside.stop();
        cx.quit();
    }

    fn moved(&mut self, done: Vec<Result<Went, String>>, cx: &mut Cx<Msg>) {
        self.moving = false;
        let names = done.iter().flatten().filter_map(|went| match went {
            Went::Moved(names) => Some(names),
            _ => None,
        });
        let names: Vec<&String> = names.flatten().collect();
        self.said = match names[..] {
            [] => None,
            [one] => Some(format!(
                "The key is in Doma Keys now, as “{}”.",
                doma_loose_keys::words::clean(one)
            )),
            _ => Some(format!("{} keys are in Doma Keys now.", names.len())),
        };
        let waiting = done.iter().filter(|went| **went == Ok(Went::WaitsForWords));
        self.waits_for_words = waiting.count();
        if done.contains(&Ok(Went::Window)) {
            self.outside.keys(Page::MoveIn, cx);
        }
        self.trouble = done
            .into_iter()
            .find_map(Result::err)
            .map(|why| ("The key couldn't move", why));
    }
}

impl App for LooseKeys {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![view::spec()];
        if self.trouble.is_some() {
            windows.push(WindowSpec::alert(view::TROUBLE, APP.name, view::MAIN));
        }
        if self.waits_for_words > 0 {
            windows.push(WindowSpec::alert(view::WORDS, APP.name, view::MAIN));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match (window, &self.trouble) {
            (view::WORDS, _) => view::words_first(self.waits_for_words),
            (view::TROUBLE, Some((what, why))) => alert(
                "alert",
                "warning",
                *what,
                why.as_str(),
                [button("alert.ok", "OK").on_return().on_escape()],
            ),
            _ => view::main(self, cx),
        }
    }

    fn menu(&self, window: &str, _: &str) -> Vec<MenuItem> {
        if window == view::MAIN {
            view::row_menu(self)
        } else {
            Vec::new()
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window == view::TROUBLE {
            if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                self.trouble = None;
            }
            return;
        }
        if event.window == view::WORDS {
            if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                self.waits_for_words = 0;
                if event.id == view::TYPE {
                    self.outside.keys(Page::Computers, cx);
                }
            }
            return;
        }
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) => self.close(cx),
            (view::LIST, What::Select(selection)) => {
                self.selection = selection;
                self.said = None;
            }
            (view::LIST, What::Columns(columns)) => self.columns = columns,
            (view::LIST, What::Open(_)) => self.go(view::SHOW, cx),
            (id, What::Activate) => self.go(id, cx),
            // A menu that isn't open hears no key.
            ("", What::Key(press)) if press.is(doma_toolkit::Key::F(5)) => self.go(view::AGAIN, cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Looking => (self.keys, self.is_long) = (None, true),
            Msg::Listed(Ok(keys), can) => {
                self.can = can;
                self.put(keys);
            }
            Msg::Listed(Err(why), can) => {
                self.can = can;
                self.put(Vec::new());
                self.trouble = Some(("The list of keys can't be saved", why));
            }
            Msg::Moved(done) => self.moved(done, cx),
            // A look that is going on has asked for that already.
            Msg::Changed if self.keys.is_some() => self.outside.list(false, cx),
            Msg::Protecting(Err(why)) => self.trouble = Some(("The file can't be protected", why)),
            Msg::Daily(on, set) => {
                self.daily = on;
                self.trouble = set
                    .err()
                    .map(|why| ("Your profile wasn't changed", why))
                    .or(self.trouble.take());
            }
            Msg::Protecting(Ok(())) | Msg::Changed | Msg::Nothing => {}
        }
    }
}
