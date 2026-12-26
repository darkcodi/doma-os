//! Draws [`Explorer`] with Doma's toolkit, and carries what happens on screen to it.

mod desk;
mod dialogs;
mod field;
mod folder;
mod lists;
mod places;
mod wallpaper;

use crate::disk::watch::Changes;
use crate::home::Home;
use crate::model::{Ask, DESK, Explorer, Folder, Ground, News, Saved, Show, Thing, Window};
use crate::outside::apps::Apps;
use crate::outside::bus::{self, Call, Services};
use crate::outside::{Hands, Work};
use doma_desktop::{ToCompositor, ToProgram, Topic};
use doma_toolkit::*;
use field::{Said, own_form};
use folder::{LIST, menu_item};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wallpaper::{Walls, Wanted};

pub const APP: AppInfo = AppInfo {
    id: "explorer",
    name: "Explorer",
};

/// How long typed letters belong to the same name.
const TYPING: Duration = Duration::from_millis(900);

/// What comes back from the world.
pub enum Msg {
    News(News),
    /// Something that was asked for has ended. What there was to say has been said, but for this.
    Ended(Option<News>),
    Calls(Call),
    /// A wallpaper is ready for this window.
    #[doc(hidden)]
    Painted(String, Wanted, Option<Arc<Picture>>),
    /// Nobody has typed for a moment.
    Typed(u64),
}

/// The world as this app sees it. A test has another one.
pub trait World: 'static {
    /// Something to do on a thread of its own, or the ask back if it isn't about the disk.
    fn work(&self, ask: Ask) -> Result<Work, Ask>;
    /// Asks another program, beside the interface.
    fn send(&self, ask: Ask, cx: &mut Cx<Msg>);
    /// Hears what happens in the world, from the start.
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// Drives are mounted here.
    fn drives(&self, places: Vec<PathBuf>);
    /// The folder of the profile.
    fn profile(&self) -> PathBuf;
}

/// The disk and the other programs of this computer.
pub struct RealWorld {
    home: Home,
    data: PathBuf,
    apps: Apps,
    hands: Option<Hands>,
    services: Arc<Services>,
}

impl RealWorld {
    pub fn new(home: Home) -> Self {
        let apps = Apps::from_environment(home.path());
        let own = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute());
        RealWorld {
            data: own.unwrap_or_else(|| home.path().join(".local/share")),
            hands: None,
            services: Arc::new(Services::new(home.clone(), apps.clone())),
            apps,
            home,
        }
    }
}

impl World for RealWorld {
    fn work(&self, ask: Ask) -> Result<Work, Ask> {
        match &self.hands {
            Some(hands) => hands.work(ask),
            None => Err(ask),
        }
    }

    fn send(&self, ask: Ask, cx: &mut Cx<Msg>) {
        let services = self.services.clone();
        if ask == Ask::Setup {
            let sender = cx.sender();
            let late = move |news| sender.send(Msg::News(news));
            cx.spawn(async move { Msg::Ended(Some(services.setup(late).await)) });
            return;
        }
        cx.spawn(async move { Msg::Ended(services.answer(ask).await) });
    }

    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let sender = cx.sender();
        let changed = move |changes: Changes| sender.send(Msg::News(News::Changed(changes)));
        self.hands = Some(Hands::new(
            self.home.clone(),
            &self.data,
            self.apps.clone(),
            changed,
        ));
        let services = self.services.clone();
        cx.listen(move |sender| async move {
            services
                .listen(move |news| sender.send(Msg::News(news)))
                .await;
        });
        cx.listen(move |sender| async move {
            bus::serve(move |call| sender.send(Msg::Calls(call))).await;
        });
    }

    fn drives(&self, places: Vec<PathBuf>) {
        if let Some(hands) = &self.hands {
            hands.set_drives(places);
        }
    }

    fn profile(&self) -> PathBuf {
        let named = std::env::var_os("DOMA_PROFILE").map(PathBuf::from);
        named
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| self.home.path().join(".config/doma"))
    }
}

impl Drop for RealWorld {
    /// The session ends, or a new version of Doma takes over. A copy that is cut off leaves nothing behind.
    fn drop(&mut self) {
        if let Some(hands) = &self.hands {
            hands.end();
        }
    }
}

/// The app: the model, and what only matters on screen.
pub struct ExplorerApp<W: World> {
    files: Explorer,
    world: W,
    /// Where the keyboard is in each folder, and where a range began: by name, because rows move.
    leads: HashMap<String, Lead>,
    typed: String,
    typing: u64,
    /// Answers that are still missing. Explorer doesn't end before.
    missing: usize,
    boot: String,
    walls: Walls,
    /// How often the look in the profile has changed.
    looks: u64,
    /// The names of all displays that are on. The icons are on the first one.
    displays: Vec<String>,
}

/// The argument that makes Explorer show the desktop.
pub const DESKTOP: &str = "--desktop";

#[derive(Debug, Clone, Default)]
struct Lead {
    lead: Option<OsString>,
    anchor: Option<OsString>,
}

impl<W: World> ExplorerApp<W> {
    pub fn new(home: Home, mut world: W, start: Start, cx: &mut Cx<Msg>) -> Self {
        world.listen(cx);
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let boot = boot.trim().to_owned();
        let saved: Saved = start.saved_as();
        let again = !saved.open.is_empty() && start.args.is_empty();
        let walls = Walls::new(world.profile(), cx.sender());
        let mut app = ExplorerApp {
            files: Explorer::new(home, saved.in_boot(&boot)),
            world,
            leads: HashMap::new(),
            typed: String::new(),
            typing: 0,
            missing: 0,
            boot,
            walls,
            looks: 0,
            displays: Vec::new(),
        };
        if start.args.is_empty() && !again {
            app.files.open_named("~");
        }
        for name in &start.args {
            if name == DESKTOP {
                app.files.show_desk();
                cx.desktop(ToCompositor::Watch {
                    what: vec![Topic::Displays],
                });
            } else {
                app.files.open_named(name);
            }
        }
        app.carry_out(cx);
        app
    }

    pub fn files(&self) -> &Explorer {
        &self.files
    }

    /// Passes on what the model wants from the world.
    fn carry_out(&mut self, cx: &mut Cx<Msg>) {
        let places = self
            .files
            .drives()
            .iter()
            .filter_map(|drive| drive.mounted.clone());
        self.world.drives(places.collect());
        for ask in self.files.asks() {
            if let Ask::Wait { ms, token } = ask {
                cx.after(Duration::from_millis(ms), Msg::News(News::Time(token)));
                continue;
            }
            match self.world.work(ask) {
                Ok(work) => cx.work_with(move |sender| {
                    work(&|news| sender.send(Msg::News(news)));
                    sender.send(Msg::Ended(None));
                }),
                Err(ask) => {
                    self.world.send(ask, cx);
                }
            }
            self.missing += 1;
        }
        if let Some(window) = self.files.take_raise() {
            cx.raise(window);
        }
    }

    /// The selected rows of a folder, as the toolkit counts them.
    fn selection(&self, window: &str, folder: &Folder) -> Selection {
        let lead = self.leads.get(window).cloned().unwrap_or_default();
        let mut selection = Selection::none();
        let mut rows = Vec::new();
        for (at, name) in self.names(window, folder).iter().enumerate() {
            let fixed = window == DESK
                && name
                    .to_str()
                    .is_some_and(|name| self.files.is_fixed_chosen(name));
            if fixed || folder.selected.contains(name) {
                rows.push(at);
            }
            if lead.lead.as_ref() == Some(name) {
                selection.lead = Some(at);
            }
            if lead.anchor.as_ref() == Some(name) {
                selection.anchor = Some(at);
            }
        }
        let (lead, anchor) = (selection.lead, selection.anchor);
        let mut selection: Selection = rows.into_iter().collect();
        // Something that was selected by a new name or a new file is where the keyboard goes on.
        selection.lead = lead
            .filter(|lead| selection.contains(*lead))
            .or(selection.lead)
            .or(lead);
        selection.anchor = anchor
            .filter(|anchor| selection.contains(*anchor))
            .or(selection.anchor);
        selection
    }

    /// What each row or icon is called in the model.
    fn names(&self, window: &str, folder: &Folder) -> Vec<OsString> {
        match window {
            DESK => desk::keys(&self.files, folder),
            _ => folder.shown().map(|entry| entry.name.clone()).collect(),
        }
    }

    /// The key of the desktop's window on a display.
    fn desk_key(&self, display: usize) -> String {
        match self.displays.get(display) {
            Some(name) if self.displays.len() > 1 => format!("{}{name}", desk::OTHER),
            // Nearly always there is one, and then nobody has to know its name.
            _ => DESK.into(),
        }
    }

    /// The model knows only one desktop: the one with the icons.
    fn key_of<'a>(&self, window: &'a str) -> &'a str {
        if window.starts_with(desk::OTHER) && window == self.desk_key(0) {
            DESK
        } else {
            window
        }
    }

    fn desktop_specs(&self) -> impl Iterator<Item = WindowSpec> + '_ {
        let count = match self.files.window(DESK) {
            Some(_) => self.displays.len().max(1),
            None => 0,
        };
        (0..count).map(|at| {
            let bar = Bar {
                name: DESK.into(),
                layer: Layer::Background,
                sides: [true; 4],
                // Under the taskbar as well.
                keeps_free: -1.0,
                keyboard: match at {
                    0 => BarKeyboard::OnDemand,
                    _ => BarKeyboard::None,
                },
                display: self
                    .displays
                    .get(at)
                    .filter(|_| self.displays.len() > 1)
                    .cloned(),
                ..Bar::default()
            };
            WindowSpec::bar(self.desk_key(at), bar, Extent::Fixed(0.0, 0.0))
        })
    }

    /// What is behind the icons of this window, and its file.
    fn wall(&self, window: &str, cx: &ViewCx) -> (Option<Arc<Picture>>, Option<String>) {
        (self.wallpaper(window, cx), self.walls.file(window))
    }

    fn wallpaper(&self, window: &str, cx: &ViewCx) -> Option<Arc<Picture>> {
        // Before anybody knows, no picture is better than the wrong one.
        let picture = self.files.wallpaper()?.clone();
        let (width, height) = cx.window_size();
        let px = |side: f32| u32::try_from(cx.px(side)).unwrap_or(0);
        let size = (px(width), px(height));
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let turn = self.looks;
        self.walls.get(
            window,
            Wanted {
                picture,
                size,
                turn,
            },
        )
    }

    fn select(&mut self, window: &str, selection: &Selection) {
        let Some(folder) = self.files.folder(window) else {
            // The other lists have rows without names.
            let rows: Vec<OsString> = selection.rows().map(|row| row.to_string().into()).collect();
            self.files.select(window, rows);
            return;
        };
        let names = self.names(window, folder);
        let name = |row: Option<usize>| row.and_then(|row| names.get(row).cloned());
        let lead = Lead {
            lead: name(selection.lead),
            anchor: name(selection.anchor),
        };
        let chosen: Vec<OsString> = selection.rows().filter_map(|row| name(Some(row))).collect();
        self.leads.insert(window.to_owned(), lead);
        self.files.select(window, chosen);
    }

    fn said(&mut self, window: &str, said: Said, cx: &mut Cx<Msg>) {
        match said {
            Said::Typed(text) => self.jump(window, &text, cx),
            Said::Placed(places) => {
                let Some(folder) = self.files.folder(window) else {
                    return;
                };
                let names = self.names(window, folder);
                for (row, x, y) in places {
                    if let Some(name) = names.get(row) {
                        self.files.place(window, name, (x, y));
                    }
                }
            }
        }
    }

    /// What is selected in a window, on its way out of it.
    fn carried(&self, window: &str) -> Option<Carried> {
        let folder = self.files.folder(window)?;
        let chosen = folder.chosen();
        let view = if window == DESK { desk::ICONS } else { LIST };
        let own = own_form(view, &folder.path);
        let count = self.selection(window, folder).len();
        let carried = match chosen.first() {
            Some(first) => {
                let paths = chosen.iter().map(|entry| folder.path.join(&entry.name));
                Carried::files(paths)
                    .icon(folder::icon_of(first.kind))
                    .temporary(folder.state_of(&first.name).0.is_temporary())
                    .words(crate::home::shown(&first.name))
            }
            None => {
                let mut fixed = self.files.fixed().into_iter();
                let first = fixed.find(|fixed| self.files.is_fixed_chosen(&fixed.key()))?;
                Carried::default().icon(first.icon).words(first.name)
            }
        };
        let carried = match count {
            0 | 1 => carried,
            many => carried.words(crate::words::items(many as u64)),
        };
        Some(carried.also(own, ""))
    }

    /// Files were let go over a window.
    fn dropped(&mut self, window: &str, dropped: &Dropped) {
        let Some(folder) = self.files.folder(window) else {
            return;
        };
        let paths = dropped.files();
        if paths.is_empty() {
            return;
        }
        let names = self.names(window, folder);
        let onto = dropped.row.and_then(|row| names.get(row));
        let into = match onto {
            Some(name) => {
                let fixed = self.files.fixed();
                let fixed = fixed
                    .iter()
                    .find(|fixed| window == DESK && name == fixed.key().as_str());
                match fixed {
                    Some(fixed) if fixed.thing == Thing::Trash => {
                        self.files.throw_away(Some(window), paths);
                        return;
                    }
                    Some(fixed) => match self.files.folder_of(&fixed.thing) {
                        Some(into) => into,
                        None => return,
                    },
                    None => folder.path.join(name),
                }
            }
            None => folder.path.clone(),
        };
        let at_home = paths
            .iter()
            .all(|path| path.parent() == Some(&*folder.path));
        let ground = dropped.group.and_then(|group| folder.zones.get(group));
        match ground.map(|zone| zone.ground) {
            // Across the line in the same window: only what happens to them is different.
            Some(ground) if at_home => self.files.drop_on(window, ground),
            ground => {
                // In a folder on that ground, they are where that folder is.
                let ground = ground.filter(|_| onto.is_none()).unwrap_or(Ground::Plain);
                self.files
                    .drop_into(Some(window), paths, &into, dropped.copy, ground);
            }
        }
    }

    /// Goes to the first name that begins like this.
    fn jump(&mut self, window: &str, text: &str, cx: &mut Cx<Msg>) {
        self.typed.push_str(&text.to_lowercase());
        self.typing += 1;
        cx.after(TYPING, Msg::Typed(self.typing));
        let Some(folder) = self.files.folder(window) else {
            return;
        };
        let begins = |typed: &str| {
            folder.shown().position(|entry| {
                entry
                    .name
                    .to_string_lossy()
                    .to_lowercase()
                    .starts_with(typed)
            })
        };
        let row = begins(&self.typed).or_else(|| {
            // The same letter again goes on to the next one.
            let first: String = self.typed.chars().next()?.to_string();
            if !self.typed.chars().all(|letter| first.starts_with(letter)) {
                return None;
            }
            let now = self.selection(window, folder).lead?;
            let all: Vec<bool> = folder
                .shown()
                .map(|entry| {
                    entry
                        .name
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with(&first)
                })
                .collect();
            (now + 1..all.len()).chain(0..all.len()).find(|at| all[*at])
        });
        if let Some(row) = row {
            self.select(window, &Selection::one(row));
            cx.reveal(window, LIST, row);
        }
    }

    /// Title, size and kind of a window.
    fn spec(&self, window: &Window) -> Option<WindowSpec> {
        let look = Look::built_in();
        let open = &look.size.open;
        let key = window.key.as_str();
        let title = self.files.title(window);
        // Nothing can hang on the wallpaper, so its questions stand alone.
        let parent = window.parent.clone().filter(|parent| parent != DESK);
        let dialog = |size: [f32; 2]| WindowSpec {
            size: Extent::Framed(size[0], size[1]),
            ..WindowSpec::dialog(
                key,
                title.as_str(),
                parent.clone().unwrap_or_default(),
                size[0],
            )
        };
        Some(match &window.what {
            Show::Folder(folder) => {
                let usual = if self.files.home().is_home(&folder.path) {
                    open.files
                } else if folder.look.icons {
                    open.folder_icons
                } else {
                    open.folder
                };
                let spec = WindowSpec::framed(key, title, usual)
                    .temporary(self.files.is_temporary(window));
                match folder.look.size {
                    // As it was when it was closed. The place is the compositor's business.
                    Some((width, height)) => WindowSpec {
                        size: Extent::Fixed(width, height),
                        ..spec
                    },
                    None => spec,
                }
            }
            Show::Trash(_) => WindowSpec::framed(key, title, open.trash),
            Show::Cleared(_) => WindowSpec::framed(key, title, open.cleared),
            Show::Properties(_) => WindowSpec {
                size: Extent::FitHeight(dialogs::PROPERTIES),
                resizable: false,
                ..WindowSpec::new(key, title, dialogs::PROPERTIES, 0.0)
            },
            Show::Rename(_) => dialog(open.rename),
            Show::Earlier(_) => dialog(open.earlier),
            // Nothing to ask so far, so there is no window either.
            Show::Include(include) if include.silent => return None,
            Show::Include(_) => fit(dialog(open.include)),
            Show::Alert(alert) => {
                // Three buttons with a few words each need more room than the usual two.
                let letters: usize = alert.buttons.iter().map(|b| b.text.chars().count()).sum();
                let more = if letters > 34 { 72.0 } else { 0.0 };
                fit(dialog([
                    look.size.alert.width + more,
                    look.size.alert.height,
                ]))
            }
            Show::Unlock(_) => fit(dialog([look.size.alert.width, look.size.alert.height])),
            // Four buttons.
            Show::Question(_) => fit(dialog([
                look.size.alert.width + 72.0,
                look.size.alert.height,
            ])),
            Show::Progress(_) => fit(dialog([dialogs::PROGRESS, 0.0])),
        })
    }

    /// A command, with what it means for the clipboard of all programs.
    fn click(&mut self, window: &str, id: &str, cx: &mut Cx<Msg>) {
        if id == "explorer.paste" && self.files.pastes_from_others() {
            // They come as `What::PasteFiles`.
            cx.paste_files(window);
            return;
        }
        let key = self.key_of(window).to_owned();
        self.files.click(&key, id);
        if let ("explorer.cut" | "explorer.copy", Some((paths, cut))) = (id, self.files.clipboard())
        {
            cx.copy_as(Carried::taken(paths, cut));
        }
    }

    /// Keys that work in a folder without being in a menu.
    fn key(&mut self, shown: &str, press: &KeyPress, cx: &mut Cx<Msg>) {
        let window = &self.key_of(shown).to_owned();
        if self.files.folder(window).is_none() || press.repeat {
            return;
        }
        let plain = press.mods.is_none();
        match press.key {
            Key::Delete if plain => self.files.click(window, "explorer.move-to-trash"),
            Key::F(2) if plain => self.files.click(window, "explorer.rename"),
            Key::F(5) if plain => self.files.click(window, "explorer.try-again"),
            Key::Backspace if plain => self.files.click(window, "explorer.open-above"),
            Key::Escape if plain => self.files.select(window, []),
            // Hands that come from another desktop.
            Key::Char('c') if press.mods == Mods::CTRL => self.click(shown, "explorer.copy", cx),
            Key::Char('x') if press.mods == Mods::CTRL => self.click(shown, "explorer.cut", cx),
            Key::Char('v') if press.mods == Mods::CTRL => self.click(shown, "explorer.paste", cx),
            _ => {}
        }
    }
}

impl<W: World> App for ExplorerApp<W> {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let shown = self
            .files
            .windows()
            .iter()
            .filter(|window| window.key != DESK)
            .filter_map(|window| self.spec(window));
        self.desktop_specs().chain(shown).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let window = self.key_of(window);
        let Some(shown) = self.files.window(window) else {
            return match window.starts_with(desk::OTHER) {
                true => desk::behind(self.wall(window, cx)),
                false => View::new(),
            };
        };
        match &shown.what {
            Show::Folder(open) if window == DESK => {
                let selection = self.selection(window, open);
                let wallpaper = self.wall(window, cx);
                desk::window(&self.files, open, &selection, wallpaper, cx)
            }
            Show::Folder(open) => {
                let selection = self.selection(window, open);
                folder::window(&self.files, open, &selection, cx)
            }
            Show::Trash(list) => lists::trash(&self.files, list, cx),
            Show::Cleared(list) => lists::cleared(&self.files, list, cx),
            _ => dialogs::window(&self.files, shown, cx),
        }
    }

    fn menu(&self, window: &str, _: &str) -> Vec<MenuItem> {
        let window = self.key_of(window);
        let Some(folder) = self.files.folder(window) else {
            return Vec::new();
        };
        let items = if window == DESK {
            self.files.desk_menu()
        } else if folder.chosen().is_empty() {
            self.files.ground_menu(folder)
        } else {
            self.files.context_menu(folder)
        };
        items.into_iter().map(menu_item).collect()
    }

    /// **Keep after restart**, **Include in repository** and the rest of the menu of what is selected.
    fn more_commands(&self, window: &str) -> Vec<Menu> {
        let key = self.key_of(window);
        let folder = self.files.folder(key).filter(|_| key != DESK);
        let chosen = folder.is_some_and(|folder| !folder.chosen().is_empty());
        let menu =
            chosen.then(|| Menu::new("explorer.menu.selected", "File", self.menu(window, "")));
        menu.into_iter().collect()
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let (window, id) = (self.key_of(&event.window), event.id.as_str());
        match event.what {
            What::Close => self.files.close(window),
            What::Resized { width, height } => self.files.resized(window, (width, height)),
            What::Select(selection) => self.select(window, &selection),
            What::Open(row) => {
                // What is typed next is the name of something in there.
                self.typed.clear();
                match self.files.folder(window) {
                    Some(_) if id != LIST && id != desk::ICONS => return,
                    Some(folder) => {
                        let name = self.names(window, folder).get(row).cloned();
                        let chosen = self.selection(window, folder);
                        match name {
                            // With several selected, `Return` opens them all.
                            Some(_) if chosen.len() > 1 && chosen.contains(row) => {
                                self.files.click(window, "explorer.open");
                            }
                            Some(name) => self.files.open(window, &name),
                            None => {}
                        }
                    }
                    None => self.files.open_row(window, row),
                }
            }
            What::PickUp => {
                if let Some(carried) = self.carried(window) {
                    cx.carry(carried);
                }
            }
            What::Drop(dropped) => self.dropped(window, &dropped),
            What::Custom(said) => {
                if let Ok(said) = serde_json::from_value::<Said>(said) {
                    self.said(window, said, cx);
                }
            }
            What::Change(Value::Text(text)) => self.files.typed(window, id, &text),
            What::Change(Value::Bool(_)) | What::Activate => {
                self.click(&event.window, id, cx);
            }
            What::Submit => self.files.click(window, dialogs::main_button(id)),
            What::Cancel if self.files.folder(window).is_none() => self.files.close(window),
            What::Cancel => self.files.select(window, []),
            What::PasteFiles { files, cut } => self.files.paste_from_others(window, files, cut),
            What::Key(press) => self.key(&event.window, &press, cx),
            _ => return,
        }
        self.carry_out(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ended(news) => {
                self.missing = self.missing.saturating_sub(1);
                if let Some(news) = news {
                    self.files.news(news);
                }
            }
            Msg::News(news) => {
                if let News::ProfileChanged(keys) = &news
                    && (keys.is_empty() || keys.iter().any(|key| key.starts_with("appearance")))
                {
                    self.looks += 1;
                }
                self.files.news(news);
            }
            Msg::Painted(window, order, picture) => self.walls.painted(&window, &order, picture),
            Msg::Calls(call) => match call {
                Call::Activate => self.files.open_named("~"),
                Call::Open(names) => names.iter().for_each(|name| self.files.open_named(name)),
                Call::Show(names) => names.iter().for_each(|name| self.files.show_named(name)),
            },
            Msg::Typed(typing) if typing == self.typing => self.typed.clear(),
            Msg::Typed(_) => {}
        }
        self.carry_out(cx);
    }

    fn clipboard(&mut self, holds: Holds, _: &mut Cx<Msg>) {
        self.files.clipboard_holds(holds.files, holds.own);
    }

    fn desktop(&mut self, line: &ToProgram, _: &mut Cx<Msg>) {
        if let ToProgram::Displays { list, .. } = line {
            let on = list.iter().filter(|display| display.on);
            self.displays = on.map(|display| display.name.clone()).collect();
            let keys: Vec<String> = (0..self.displays.len().max(1))
                .map(|at| self.key_of(&self.desk_key(at)).to_owned())
                .collect();
            self.walls.keep(&keys);
        }
    }

    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        if list != LIST && list != desk::ICONS {
            return None;
        }
        let window = self.key_of(window);
        let folder = self.files.folder(window)?;
        self.names(window, folder)
            .iter()
            .position(|own| own == OsStr::new(name))
    }

    fn stays_without_windows(&self) -> bool {
        self.missing > 0 || self.files.is_busy()
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self.files.save(&self.boot)).unwrap_or_default()
    }
}

/// As wide as this, and as high as its content.
fn fit(spec: WindowSpec) -> WindowSpec {
    let width = match spec.size {
        Extent::Framed(width, _) | Extent::Fixed(width, _) | Extent::FitHeight(width) => width,
        _ => 0.0,
    };
    // The frame and the well on both sides.
    let window = &Look::built_in().size.window;
    let around = 2.0 * (window.border + window.frame + window.well);
    WindowSpec {
        size: Extent::FitHeight(width - around),
        ..spec
    }
}
