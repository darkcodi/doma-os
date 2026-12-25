//! Draws [`Files`] with Doma's toolkit, and carries what happens on screen to it.

mod check;
mod dialogs;
mod entry;
mod field;
mod folder;
mod lists;
mod places;

use crate::disk::watch::Changes;
use crate::home::Home;
use crate::model::{Ask, Files, Folder, Ground, News, Saved, Show, Window};
use crate::outside::apps::Apps;
use crate::outside::bus::{Call, Services};
use crate::outside::{Hands, Work};
use doma_toolkit::*;
use field::Said;
use folder::{LIST, menu_item};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "files",
    name: "Files",
};

/// How long typed letters belong to the same name.
const TYPING: Duration = Duration::from_millis(900);

/// What comes back from the world.
pub enum Msg {
    News(News),
    /// Something that was asked for has ended. What there was to say has been said, but for this.
    Ended(Option<News>),
    Calls(Call),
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
}

/// The disk and the other programs of this computer.
pub struct RealWorld {
    home: Home,
    data: PathBuf,
    apps: Apps,
    hands: Option<Hands>,
    services: Arc<Services>,
    calls: Option<tokio::sync::mpsc::UnboundedReceiver<Call>>,
}

impl RealWorld {
    /// `calls` are what other programs ask of Files, if it can be reached.
    pub fn new(home: Home, calls: Option<tokio::sync::mpsc::UnboundedReceiver<Call>>) -> Self {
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
            calls,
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
        if let Some(mut calls) = self.calls.take() {
            cx.listen(move |sender| async move {
                while let Some(call) = calls.recv().await {
                    sender.send(Msg::Calls(call));
                }
            });
        }
    }

    fn drives(&self, places: Vec<PathBuf>) {
        if let Some(hands) = &self.hands {
            hands.set_drives(places);
        }
    }
}

/// The app: the model, and what only matters on screen.
pub struct FilesApp<W: World> {
    files: Files,
    world: W,
    /// Where the keyboard is in each folder, and where a range began: by name, because rows move.
    leads: HashMap<String, Lead>,
    typed: String,
    typing: u64,
    /// Answers that are still missing. Files doesn't end before.
    missing: usize,
    boot: String,
}

#[derive(Debug, Clone, Default)]
struct Lead {
    lead: Option<OsString>,
    anchor: Option<OsString>,
}

impl<W: World> FilesApp<W> {
    pub fn new(home: Home, mut world: W, start: Start, cx: &mut Cx<Msg>) -> Self {
        world.listen(cx);
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
        let boot = boot.trim().to_owned();
        let saved: Saved = start.saved_as();
        let again = !saved.open.is_empty() && start.args.is_empty();
        let mut app = FilesApp {
            files: Files::new(home, saved.in_boot(&boot)),
            world,
            leads: HashMap::new(),
            typed: String::new(),
            typing: 0,
            missing: 0,
            boot,
        };
        if start.args.is_empty() && !again {
            app.files.open_named("~");
        }
        for name in &start.args {
            app.files.open_named(name);
        }
        app.carry_out(cx);
        app
    }

    pub fn files(&self) -> &Files {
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
            cx.focus(window, LIST);
        }
    }

    /// The selected rows of a folder, as the toolkit counts them.
    fn selection(&self, window: &str, folder: &Folder) -> Selection {
        let lead = self.leads.get(window).cloned().unwrap_or_default();
        let mut selection = Selection::none();
        let mut rows = Vec::new();
        for (at, entry) in folder.shown().enumerate() {
            if folder.selected.contains(&entry.name) {
                rows.push(at);
            }
            if lead.lead.as_ref() == Some(&entry.name) {
                selection.lead = Some(at);
            }
            if lead.anchor.as_ref() == Some(&entry.name) {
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

    fn select(&mut self, window: &str, selection: &Selection) {
        let Some(folder) = self.files.folder(window) else {
            // The other lists have rows without names.
            let rows: Vec<OsString> = selection.rows().map(|row| row.to_string().into()).collect();
            self.files.select(window, rows);
            return;
        };
        let names: Vec<OsString> = folder.shown().map(|entry| entry.name.clone()).collect();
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
            Said::Dropped {
                onto,
                ground,
                places,
                copy,
            } => {
                let Some(folder) = self.files.folder(window) else {
                    return;
                };
                let chosen: Vec<PathBuf> = folder
                    .chosen()
                    .iter()
                    .map(|entry| folder.path.join(&entry.name))
                    .collect();
                if let Some(target) = onto.and_then(|row| folder.shown().nth(row)) {
                    let target = folder.path.join(&target.name);
                    self.files.drop_into(Some(window), chosen, &target, copy);
                } else if let Some(ground) = ground {
                    self.files.drop_on(
                        window,
                        match ground.as_str() {
                            "kept" => Ground::Kept,
                            "temporary" => Ground::Temporary,
                            _ => Ground::Plain,
                        },
                    );
                } else {
                    // Icons were let go on their own ground: that is where they are now.
                    let names: Vec<OsString> =
                        folder.shown().map(|entry| entry.name.clone()).collect();
                    for (row, x, y) in places {
                        if let Some(name) = names.get(row) {
                            self.files.place(window, name, (x, y));
                        }
                    }
                }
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
        let dialog = |size: [f32; 2]| WindowSpec {
            size: Extent::Framed(size[0], size[1]),
            ..WindowSpec::dialog(
                key,
                title.as_str(),
                window.parent.clone().unwrap_or_default(),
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

    /// Keys that work in a folder without being in a menu.
    fn key(&mut self, window: &str, press: &KeyPress) {
        if self.files.folder(window).is_none() || press.repeat {
            return;
        }
        let plain = press.mods.is_none();
        match press.key {
            Key::Delete if plain => self.files.click(window, "files.move-to-trash"),
            Key::F(2) if plain => self.files.click(window, "files.rename"),
            Key::F(5) if plain => self.files.click(window, "files.try-again"),
            Key::Backspace if plain => self.files.click(window, "files.open-above"),
            Key::Escape if plain => self.files.select(window, []),
            // Hands that come from another desktop.
            Key::Char('c') if press.mods == Mods::CTRL => self.files.click(window, "files.copy"),
            Key::Char('x') if press.mods == Mods::CTRL => self.files.click(window, "files.cut"),
            Key::Char('v') if press.mods == Mods::CTRL => self.files.click(window, "files.paste"),
            _ => {}
        }
    }
}

impl<W: World> App for FilesApp<W> {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        self.files
            .windows()
            .iter()
            .filter_map(|window| self.spec(window))
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let Some(shown) = self.files.window(window) else {
            return View::new();
        };
        match &shown.what {
            Show::Folder(open) => {
                let selection = self.selection(window, open);
                folder::window(&self.files, open, &selection, cx)
            }
            Show::Trash(list) => lists::trash(&self.files, list, cx),
            Show::Cleared(list) => lists::cleared(&self.files, list, cx),
            _ => dialogs::window(&self.files, shown, cx),
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        let Some(folder) = self.files.folder(window) else {
            return Vec::new();
        };
        let items = if id == LIST || folder.chosen().is_empty() {
            self.files.ground_menu(folder)
        } else {
            self.files.context_menu(folder)
        };
        items.into_iter().map(menu_item).collect()
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let (window, id) = (event.window.as_str(), event.id.as_str());
        match event.what {
            What::Close => self.files.close(window),
            What::Resized { width, height } => self.files.resized(window, (width, height)),
            What::Select(selection) => self.select(window, &selection),
            What::Open(row) => match self.files.folder(window) {
                Some(_) if id != LIST => return,
                Some(folder) => {
                    let name = folder.shown().nth(row).map(|entry| entry.name.clone());
                    let several = folder.selected.len() > 1;
                    match name {
                        // With several selected, `Return` opens them all.
                        Some(name) if several && folder.selected.contains(&name) => {
                            self.files.click(window, "files.open");
                        }
                        Some(name) => self.files.open(window, &name),
                        None => {}
                    }
                }
                None => self.files.open_row(window, row),
            },
            What::Custom(said) => {
                if let Ok(said) = serde_json::from_value::<Said>(said) {
                    self.said(window, said, cx);
                }
            }
            What::Change(Value::Text(text)) => self.files.typed(window, id, &text),
            What::Change(Value::Bool(_)) | What::Activate => {
                self.files.click(window, id);
                if let ("files.cut" | "files.copy", Some(names)) = (id, self.files.clipboard()) {
                    cx.copy(names);
                }
            }
            What::Submit => self.files.click(window, dialogs::main_button(id)),
            What::Cancel if self.files.folder(window).is_none() => self.files.close(window),
            What::Cancel => self.files.select(window, []),
            What::Key(press) => self.key(window, &press),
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
            Msg::News(news) => self.files.news(news),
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

    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        if list != LIST {
            return None;
        }
        let folder = self.files.folder(window)?;
        folder
            .shown()
            .position(|entry| entry.name == OsStr::new(name))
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
