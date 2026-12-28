//! Shortcuts: which keys open or do what.

pub mod pictures;

use super::scope::Scope;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page};
use crate::view;
use doma_profile::{
    Change, NextLayout, Setup, Shortcut, app_title, canonical_keys, next_layout_is_taken,
};
use doma_toolkit::{Event, View, ViewCx};
use serde_json::{Value, json};

/// Shortcuts that Doma has from the start: how the list writes the keys, the keys themselves, and what they do. One of the
/// owner's on the same keys takes their place. Keys with a picture of what they do aren't among them, see
/// [`pictures`]. The session manager has the first ones (`setup.rs`), the compositor the rest
/// (`seat/shortcuts.rs`).
const BUILT_IN: &[(&str, &[&str], &str)] = &[
    ("Super", &["Super"], "Open the Start menu"),
    ("Super+E", &["Super+E"], "Opens Explorer"),
    ("Super+T", &["Super+T"], "Opens Terminal"),
    ("Super+Pause", &["Super+Pause"], "Opens System Properties"),
    (
        "Ctrl+Alt+Del",
        &["Ctrl+Alt+Delete"],
        "Lock, sign out, shut down or open Task Manager",
    ),
    (
        "Ctrl+Shift+Esc",
        &["Ctrl+Shift+Escape"],
        "Opens Task Manager",
    ),
    ("Super+L", &["Super+L"], "Lock the screen"),
    ("Super+D", &["Super+D"], "Show the desktop"),
    ("Super+Up", &["Super+Up"], "Maximize the window"),
    (
        "Super+Down",
        &["Super+Down"],
        "Restore or minimize the window",
    ),
    (
        "Super+Left",
        &["Super+Left"],
        "Put the window onto the left half",
    ),
    (
        "Super+Right",
        &["Super+Right"],
        "Put the window onto the right half",
    ),
    (
        "Super+Shift+Left",
        &["Shift+Super+Left"],
        "Move the window to the display on the left",
    ),
    (
        "Super+Shift+Right",
        &["Shift+Super+Right"],
        "Move the window to the display on the right",
    ),
    (
        "Super+Shift+Up",
        &["Shift+Super+Up"],
        "Move the window to the display above",
    ),
    (
        "Super+Shift+Down",
        &["Shift+Super+Down"],
        "Move the window to the display below",
    ),
    ("Alt+F4", &["Alt+F4"], "Close the window"),
    ("Super+Q", &["Super+Q"], "Close the window"),
    ("Alt+Tab", &["Alt+Tab"], "Go to the next window"),
    ("Alt+Shift+Tab", &["Alt+Shift+Tab"], "Go back one window"),
    (
        "Super+P",
        &["Super+P"],
        "Change what a second display shows",
    ),
    ("Print", &["Print"], "Take a picture of the screen"),
];

/// Doma's own apps that a shortcut can open, by the names that the profile has for them.
const OWN_APPS: &[(&str, &str)] = &[
    ("explorer", "Doma Explorer"),
    ("settings", "Control Panel"),
    ("software", "Software"),
    ("updates", "Doma Update"),
    ("history", "History"),
    ("search", "Search"),
    ("share", "Share"),
    ("about", "System Properties"),
    ("calculator", "Calculator"),
    ("notepad", "Notepad"),
    ("paint", "Paint"),
    ("terminal", "Terminal"),
    ("devices", "Device Manager"),
    ("minesweeper", "Minesweeper"),
    ("events", "Event Viewer"),
    ("printers", "Printers"),
    ("services", "Services"),
    ("solitaire", "Solitaire"),
    ("viewer", "Picture Viewer"),
    ("tasks", "Task Manager"),
];

/// What Doma itself can do. The words are the ones in the list, and the menu of a new shortcut has them too.
const ACTIONS: &[(&str, &str)] = &[
    ("lock", "Lock the screen"),
    ("screenshot", "Take a picture of the screen"),
    ("project", "Change what a second display shows"),
    ("close-window", "Close the window"),
    ("next-window", "Go to the next window"),
    ("minimize-window", "Minimize the window"),
    ("maximize-window", "Maximize the window"),
    ("other-display", "Move the window to the other display"),
    ("nothing", "Do nothing"),
];

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// As they are written, such as `Super+B`. Each part is a key to press.
    pub keys: String,
    /// The app whose icon goes with it.
    pub app: Option<String>,
    pub text: String,
    /// **Part of Doma**: can be replaced but not removed.
    pub built_in: bool,
    /// This computer has it for itself.
    pub only_here: bool,
}

/// What a shortcut does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    /// By its name in the profile.
    Open(String),
    Do(String),
}

impl Does {
    /// For a control's ID and for the saved state: `blender`, `do.lock`.
    pub fn id(&self) -> String {
        match self {
            Does::Open(app) => app.clone(),
            Does::Do(action) => format!("do.{action}"),
        }
    }

    pub fn from_id(id: &str) -> Does {
        match id.strip_prefix("do.") {
            Some(action) => Does::Do(action.into()),
            None => Does::Open(id.into()),
        }
    }

    /// As the chooser shows it: `Blender`, `Lock the screen`.
    pub fn name(&self) -> String {
        match self {
            Does::Open(app) => app_name(app),
            Does::Do(action) => action_name(action),
        }
    }
}

/// The form below the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// As it was pressed or typed.
    pub keys: String,
    pub does: Option<Does>,
    /// Why it can't be saved like this.
    pub problem: Option<String>,
}

pub struct Shortcuts {
    pub scope: Scope,
    /// The keys of the line that is selected.
    selected: Option<String>,
    form: Option<Form>,
}

impl Shortcuts {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Shortcuts {
        Shortcuts {
            scope: Scope::of_many("shortcut"),
            selected: None,
            form: None,
        }
    }

    /// The owner's shortcuts by their keys, and then what Doma has from the start.
    pub fn rows(&self, desk: &Desk) -> Vec<Row> {
        let Some(setup) = desk.setup() else {
            return Vec::new();
        };
        // The profile has them in an order of its own. A new one goes to its place at once and stays there.
        let mut own: Vec<&Shortcut> = setup.shortcuts.iter().collect();
        own.sort_by(|a, b| a.keys.cmp(&b.keys));
        let own = own.into_iter().map(|shortcut| {
            let (app, text) = says(shortcut);
            Row {
                keys: shortcut.keys.clone(),
                app,
                text,
                built_in: false,
                only_here: desk.several() && desk.is_own(&format!("shortcut.{}", shortcut.keys)),
            }
        });
        let built_in = BUILT_IN
            .iter()
            // As long as one of the keys still does it.
            .filter(|(_, keys, _)| {
                let taken = |keys: &&str| setup.shortcuts.iter().any(|s| s.keys == *keys);
                !keys.iter().all(taken)
            })
            .map(|(keys, _, text)| Row {
                keys: (*keys).into(),
                app: None,
                text: (*text).into(),
                built_in: true,
                only_here: false,
            });
        // Only somebody with several layouts has a use for it, and which keys do it is in Keyboard Properties.
        let taken = next_layout_is_taken(NextLayout::SuperSpace, &setup.shortcuts);
        let next_layout = (goes_to_next_layout(setup) && !taken).then(|| Row {
            keys: NextLayout::SuperSpace.title().into(),
            app: None,
            text: "Go to the next keyboard layout".into(),
            built_in: true,
            only_here: false,
        });
        own.chain(built_in).chain(next_layout).collect()
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, keys: &str) {
        self.selected = Some(keys.to_owned());
    }

    /// Whether **Remove** can be used.
    pub fn can_remove(&self, desk: &Desk) -> bool {
        self.selected.as_ref().is_some_and(|keys| {
            desk.setup()
                .is_some_and(|setup| setup.shortcuts.iter().any(|s| s.keys == *keys))
        })
    }

    pub fn remove(&mut self, desk: &Desk, cx: &mut Cx<()>) {
        if !self.can_remove(desk) {
            return;
        }
        // The selection stays where it was, so that several can go one after the other.
        let rows = self.rows(desk);
        let Some(keys) = self.selected.take() else {
            return;
        };
        let at = rows.iter().position(|row| row.keys == keys).unwrap_or(0);
        self.selected = rows
            .get(at + 1)
            .filter(|row| !row.built_in)
            .or_else(|| at.checked_sub(1).and_then(|before| rows.get(before)))
            .map(|row| row.keys.clone());
        cx.apply(vec![Change::RemoveShortcut {
            keys,
            computers: self.scope.computers(desk),
        }]);
    }

    /// **Add…**
    pub fn add(&mut self, cx: &mut Cx<()>) {
        if self.form.is_none() {
            self.form = Some(Form::default());
        }
        cx.focus("settings.shortcut.keys");
    }

    pub fn form(&self) -> Option<&Form> {
        self.form.as_ref()
    }

    pub fn cancel(&mut self) {
        self.form = None;
    }

    /// A combination was pressed, or something was typed.
    pub fn set_keys(&mut self, keys: impl Into<String>) {
        if let Some(form) = &mut self.form {
            form.keys = keys.into();
            form.problem = None;
        }
    }

    pub fn set_does(&mut self, does: Does) {
        if let Some(form) = &mut self.form {
            form.does = Some(does);
            form.problem = None;
        }
    }

    /// What the chooser offers: the owner's apps, Doma's own, and what Doma can do.
    pub fn choices(&self, desk: &Desk) -> Vec<Does> {
        let mut apps: Vec<String> = desk
            .setup()
            .map(|setup| setup.software.apps.clone())
            .unwrap_or_default();
        apps.sort_by_key(|app| app_name(app).to_lowercase());
        let own = OWN_APPS.iter().map(|(app, _)| app.to_string());
        apps.into_iter()
            .chain(own)
            .map(Does::Open)
            .chain(ACTIONS.iter().map(|(name, _)| Does::Do(name.to_string())))
            .collect()
    }

    /// What the form has to say: why it can't be saved, or what saving it does to a shortcut that is there already.
    /// Not while something is still being typed.
    pub fn note(&self, desk: &Desk) -> Option<String> {
        let form = self.form.as_ref()?;
        if let Some(problem) = &form.problem {
            return Some(problem.clone());
        }
        let keys = canonical_keys(&form.keys).ok()?;
        if let Some(now) = in_use(desk.setup()?, &keys) {
            return Some(match pictures::written(&keys) {
                name if name != keys => format!("The {name} now {now}. Saving replaces that."),
                _ => format!("Now {now}. Saving replaces that."),
            });
        }
        types(&keys).map(|key| format!("Then you can't type {key} any more."))
    }

    /// Whether **Save** can be used.
    pub fn can_save(&self, desk: &Desk) -> bool {
        desk.setup().is_some()
            && self
                .form
                .as_ref()
                .is_some_and(|form| !form.keys.trim().is_empty() && form.does.is_some())
    }

    pub fn save(&mut self, desk: &Desk, cx: &mut Cx<()>) {
        if !self.can_save(desk) {
            return;
        }
        let Some(form) = &mut self.form else { return };
        let keys = match canonical_keys(&form.keys) {
            Ok(keys) => keys,
            Err(problem) => {
                form.problem = Some(capital(&problem.message));
                cx.focus("settings.shortcut.keys");
                return;
            }
        };
        let mut shortcut = Shortcut {
            keys: keys.clone(),
            open: None,
            action: None,
            run: None,
        };
        match form.does.take() {
            Some(Does::Open(app)) => shortcut.open = Some(app),
            Some(Does::Do(action)) => shortcut.action = Some(action),
            None => return,
        }
        self.form = None;
        self.selected = Some(keys);
        cx.apply(vec![Change::SetShortcut {
            shortcut,
            computers: self.scope.computers(desk),
        }]);
    }

    /// Which computers the next changes count for.
    pub fn choose(&mut self, reach: Reach) {
        match reach {
            Reach::All => self.scope.next_for_all(),
            Reach::Here => self.scope.only_here(),
        }
    }
}

fn app_name(app: &str) -> String {
    match OWN_APPS.iter().find(|(name, _)| *name == app) {
        Some((_, title)) => (*title).into(),
        None => app_title(app),
    }
}

/// The same in a sentence, where Explorer is enough.
fn app_in_words(app: &str) -> String {
    match app {
        "explorer" => "Explorer".into(),
        app => app_name(app),
    }
}

fn action_name(action: &str) -> String {
    if let Some((_, words)) = ACTIONS.iter().find(|(name, _)| *name == action) {
        return (*words).into();
    }
    // Something a newer Doma can do.
    capital(&action.replace('-', " "))
}

/// What a shortcut does, for the list, and the app whose icon goes with it.
fn says(shortcut: &Shortcut) -> (Option<String>, String) {
    match (&shortcut.open, &shortcut.action, &shortcut.run) {
        (Some(app), ..) => (Some(app.clone()), format!("Opens {}", app_in_words(app))),
        (_, Some(action), _) => (None, action_name(action)),
        (.., Some(command)) => (None, format!("Runs {command}")),
        _ => (None, String::new()),
    }
}

/// `Super+Space` changes over between several keyboard layouts.
fn goes_to_next_layout(setup: &Setup) -> bool {
    setup.keyboard.next_layout == NextLayout::SuperSpace && setup.system.keyboard.contains(',')
}

/// What these keys do so far, for the middle of a sentence.
fn in_use(setup: &Setup, keys: &str) -> Option<String> {
    if let Some(there) = setup.shortcuts.iter().find(|s| s.keys == keys) {
        return Some(match (&there.open, &there.action, &there.run) {
            (Some(app), ..) => format!("opens {}", app_in_words(app)),
            (_, Some(action), _) => does_words(action),
            (.., Some(command)) => format!("runs {command}"),
            _ => return None,
        });
    }
    let does = match keys {
        "Super+E" => "opens Explorer",
        "Super+T" => "opens Terminal",
        "Super+Pause" => "opens System Properties",
        "Ctrl+Alt+Delete" => "opens a box with Lock, Sign out and Task Manager",
        "Ctrl+Shift+Escape" => "opens Task Manager",
        "Super+L" => "locks the screen",
        "Super+D" => "shows the desktop",
        "Super+Up" => "maximizes the window",
        "Super+Down" => "restores or minimizes the window",
        "Super+Left" => "puts the window onto the left half",
        "Super+Right" => "puts the window onto the right half",
        "Shift+Super+Left" => "moves the window to the display on the left",
        "Shift+Super+Right" => "moves the window to the display on the right",
        "Shift+Super+Up" => "moves the window to the display above",
        "Shift+Super+Down" => "moves the window to the display below",
        "Alt+F4" | "Super+Q" => "closes the window",
        "Alt+Tab" => "goes to the next window",
        "Alt+Shift+Tab" => "goes back one window",
        "Super+P" => "changes what a second display shows",
        "Print" => "takes a picture of the screen",
        "Super+space" if goes_to_next_layout(setup) => "goes to the next keyboard layout",
        keys => pictures::does(keys)?,
    };
    Some(does.into())
}

fn does_words(action: &str) -> String {
    match action {
        "lock" => "locks the screen".into(),
        "screenshot" => "takes a picture of the screen".into(),
        "project" => "changes what a second display shows".into(),
        "close-window" => "closes the window".into(),
        "next-window" => "goes to the next window".into(),
        "minimize-window" => "minimizes the window".into(),
        "maximize-window" => "maximizes the window".into(),
        "other-display" => "moves the window to the other display".into(),
        "nothing" => "does nothing".into(),
        other => format!("does something else: {}", other.replace('-', " ")),
    }
}

/// The character that a combination takes away, because nothing but Shift comes with it.
fn types(keys: &str) -> Option<String> {
    let key = keys.strip_prefix("Shift+").unwrap_or(keys);
    let named = [
        "Return",
        "Tab",
        "space",
        "BackSpace",
        "Delete",
        "minus",
        "equal",
        "comma",
        "period",
        "slash",
        "backslash",
        "semicolon",
        "apostrophe",
        "grave",
    ];
    if key.chars().count() == 1 {
        Some(key.into())
    } else {
        named.contains(&key).then(|| match key {
            "space" => "a space".into(),
            _ => key.into(),
        })
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

impl Page for Shortcuts {
    type Msg = ();

    fn key(&self) -> &'static str {
        "shortcuts"
    }

    fn show(&mut self, _: &Desk, _: &mut Cx<()>) {}

    fn message(&mut self, _: (), _: &Desk, _: &mut Cx<()>) {}

    fn go_to(&mut self, place: &str, _: &Desk, cx: &mut Cx<()>) -> Option<String> {
        (place == "add").then(|| {
            self.add(cx);
            "settings.shortcut.keys".into()
        })
    }

    fn hide(&mut self) {
        self.scope.close();
    }

    fn save(&self) -> Value {
        let form = self
            .form
            .as_ref()
            .map(|form| json!({"keys": form.keys, "does": form.does.as_ref().map(Does::id)}));
        json!({ "only-here": self.scope.save(), "selected": self.selected, "new": form })
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["only-here"] == true);
        self.selected = saved["selected"].as_str().map(str::to_owned);
        self.form = saved["new"].as_object().map(|new| Form {
            keys: new
                .get("keys")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            does: new.get("does").and_then(Value::as_str).map(Does::from_id),
            problem: None,
        });
    }

    fn takes_back(&self, _: &str, _: &Desk) -> bool {
        self.form.is_some()
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::shortcuts::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
        view::shortcuts::event(self, event, desk, cx)
    }

    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize> {
        view::shortcuts::row_of(self, list, name, desk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Bench, Fake, PROFILE};

    fn bench() -> Bench {
        let mut bench = Bench::of(Shortcuts::new());
        bench.settle();
        bench
    }

    fn rows(bench: &Bench) -> Vec<(String, String)> {
        let rows = bench.page::<Shortcuts>().rows(bench.frame.desk());
        rows.into_iter().map(|row| (row.keys, row.text)).collect()
    }

    fn note(bench: &Bench) -> Option<String> {
        bench.page::<Shortcuts>().note(bench.frame.desk())
    }

    fn act(bench: &mut Bench, run: impl FnOnce(&mut Shortcuts, &Desk, &mut Cx<()>)) {
        bench.on::<Shortcuts>(run);
    }

    fn save(bench: &mut Bench, keys: &str, does: Does) {
        act(bench, |page, desk, cx| {
            page.add(cx);
            page.set_keys(keys);
            page.set_does(does);
            page.save(desk, cx);
        });
        bench.settle();
    }

    fn open(app: &str) -> Does {
        Does::Open(app.into())
    }

    /// As the profile writes them, or one of the owner's on the same keys wouldn't be recognized.
    #[test]
    fn every_key_of_domas_own_has_its_canonical_name() {
        for keys in BUILT_IN.iter().flat_map(|(_, keys, _)| *keys) {
            if *keys != "Super" {
                assert_eq!(doma_profile::canonical_keys(keys).unwrap(), *keys);
            }
        }
    }

    #[test]
    fn lists_the_owners_by_keys_and_domas_own_at_the_end() {
        let bench = bench();
        assert_eq!(
            rows(&bench),
            [
                ("Super+E", "Opens Explorer"),
                ("Super+Return", "Opens Software"),
                ("Super", "Open the Start menu"),
                ("Super+T", "Opens Terminal"),
                ("Super+Pause", "Opens System Properties"),
                (
                    "Ctrl+Alt+Del",
                    "Lock, sign out, shut down or open Task Manager"
                ),
                ("Ctrl+Shift+Esc", "Opens Task Manager"),
                ("Super+L", "Lock the screen"),
                ("Super+D", "Show the desktop"),
                ("Super+Up", "Maximize the window"),
                ("Super+Down", "Restore or minimize the window"),
                ("Super+Left", "Put the window onto the left half"),
                ("Super+Right", "Put the window onto the right half"),
                (
                    "Super+Shift+Left",
                    "Move the window to the display on the left"
                ),
                (
                    "Super+Shift+Right",
                    "Move the window to the display on the right"
                ),
                ("Super+Shift+Up", "Move the window to the display above"),
                ("Super+Shift+Down", "Move the window to the display below"),
                ("Alt+F4", "Close the window"),
                ("Super+Q", "Close the window"),
                ("Alt+Tab", "Go to the next window"),
                ("Alt+Shift+Tab", "Go back one window"),
                ("Super+P", "Change what a second display shows"),
                ("Print", "Take a picture of the screen"),
            ]
            .map(|(k, t)| (k.to_string(), t.to_string()))
        );
    }

    #[test]
    fn super_and_space_are_listed_with_several_keyboard_layouts() {
        let mut bench = bench();
        let next = (
            "Super+Space".to_owned(),
            "Go to the next keyboard layout".to_owned(),
        );
        assert!(!rows(&bench).contains(&next));
        bench.act(|frame, cx| {
            frame.with_desk(cx, |desk, cx| {
                let change = Change::Set {
                    key: "system.keyboard".into(),
                    value: "us,de".into(),
                    computers: desk.reach(Reach::All),
                };
                desk.apply(vec![change], None, cx);
            });
        });
        bench.settle();
        assert_eq!(rows(&bench).last(), Some(&next));
    }

    #[test]
    fn a_new_shortcut_goes_into_the_profile_without_a_build() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.add(cx));
        assert_eq!(bench.focused.as_deref(), Some("settings.shortcut.keys"));
        let can_save = |bench: &Bench| bench.page::<Shortcuts>().can_save(bench.frame.desk());
        assert!(!can_save(&bench));
        act(&mut bench, |page, _, _| page.set_keys("super + b"));
        assert!(!can_save(&bench));
        act(&mut bench, |page, _, _| page.set_does(open("blender")));
        assert!(can_save(&bench));
        act(&mut bench, |page, desk, cx| page.save(desk, cx));
        assert_eq!(rows(&bench)[0], ("Super+B".into(), "Opens Blender".into()));
        bench.settle();
        assert_eq!(rows(&bench)[0], ("Super+B".into(), "Opens Blender".into()));
        assert!(bench.page::<Shortcuts>().form().is_none());
        assert_eq!(bench.page::<Shortcuts>().selected(), Some("Super+B"));
        let file = bench.fake.file("doma.toml");
        assert!(
            file.contains("keys = \"Super+B\"\nopen = \"blender\""),
            "{file}"
        );
        assert!(bench.fake.sent("build").is_empty());
    }

    #[test]
    fn keys_in_use_say_what_they_do_now() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| page.add(cx));
        for (keys, says) in [
            ("Super+E", Some("Now opens Explorer. Saving replaces that.")),
            ("super+e", Some("Now opens Explorer. Saving replaces that.")),
            (
                "Super+Q",
                Some("Now closes the window. Saving replaces that."),
            ),
            (
                "Super+D",
                Some("Now shows the desktop. Saving replaces that."),
            ),
            (
                "Alt+Tab",
                Some("Now goes to the next window. Saving replaces that."),
            ),
            (
                "Shift+Alt+Tab",
                Some("Now goes back one window. Saving replaces that."),
            ),
            (
                "Super+Down",
                Some("Now restores or minimizes the window. Saving replaces that."),
            ),
            (
                "Super+Left",
                Some("Now puts the window onto the left half. Saving replaces that."),
            ),
            (
                "Super+Shift+Right",
                Some("Now moves the window to the display on the right. Saving replaces that."),
            ),
            ("Super+7", None),
            ("Super+B", None),
            // Still being typed.
            ("Super+", None),
            ("Su", None),
            ("", None),
            ("B", Some("Then you can't type B any more.")),
            ("Shift+Return", Some("Then you can't type Return any more.")),
            ("F5", None),
        ] {
            act(&mut bench, |page, _, _| page.set_keys(keys));
            assert_eq!(note(&bench).as_deref(), says, "{keys}");
        }
    }

    #[test]
    fn a_shortcut_on_the_same_keys_replaces_the_old_one() {
        let mut bench = bench();
        save(&mut bench, "Super+E", open("firefox"));
        let rows = rows(&bench);
        assert_eq!(rows.iter().filter(|(keys, _)| keys == "Super+E").count(), 1);
        assert!(rows.contains(&("Super+E".into(), "Opens Firefox".into())));
    }

    #[test]
    fn a_built_in_one_is_replaced_and_comes_back() {
        let mut bench = bench();
        save(&mut bench, "Super+Q", Does::Do("nothing".into()));
        assert!(rows(&bench).contains(&("Super+Q".into(), "Do nothing".into())));
        assert!(!rows(&bench).contains(&("Super+Q".into(), "Close the window".into())));
        act(&mut bench, |page, desk, cx| page.remove(desk, cx));
        bench.settle();
        assert!(rows(&bench).contains(&("Super+Q".into(), "Close the window".into())));
    }

    #[test]
    fn what_isnt_a_shortcut_says_why_and_keeps_the_form() {
        let mut bench = bench();
        save(&mut bench, "Supr+B", open("blender"));
        let page = bench.page::<Shortcuts>();
        assert_eq!(page.form().unwrap().keys, "Supr+B");
        assert_eq!(page.form().unwrap().does, Some(open("blender")));
        assert_eq!(
            note(&bench).unwrap(),
            "Unknown key \"Supr\" in \"Supr+B\". Did you mean \"Super\"?"
        );
        assert!(bench.fake.sent("apply").is_empty());
        act(&mut bench, |page, _, _| page.set_keys("Super+B"));
        assert_eq!(note(&bench), None);
    }

    #[test]
    fn removes_what_the_owner_added_and_nothing_else() {
        let mut bench = bench();
        let can = |bench: &Bench| bench.page::<Shortcuts>().can_remove(bench.frame.desk());
        assert!(!can(&bench));
        act(&mut bench, |page, _, _| page.select("Super+Q"));
        assert!(!can(&bench));
        act(&mut bench, |page, desk, cx| page.remove(desk, cx));
        act(&mut bench, |page, _, _| page.select("Super+Return"));
        assert!(can(&bench));
        act(&mut bench, |page, desk, cx| page.remove(desk, cx));
        assert_eq!(rows(&bench)[0].0, "Super+E");
        assert_eq!(bench.page::<Shortcuts>().selected(), Some("Super+E"));
        bench.settle();
        assert!(!bench.fake.file("doma.toml").contains("Super+Return"));
        assert_eq!(bench.fake.sent("apply").len(), 1);
    }

    /// The keys of the lines that say that they are only here.
    fn only_here(bench: &Bench) -> Vec<String> {
        let rows = bench.page::<Shortcuts>().rows(bench.frame.desk());
        let own = rows.into_iter().filter(|row| row.only_here);
        own.map(|row| row.keys).collect()
    }

    fn is_different(bench: &Bench) -> bool {
        let page = bench.page::<Shortcuts>();
        page.scope.is_different(bench.frame.desk())
    }

    #[test]
    fn one_shortcut_only_here_and_the_next_one_for_all() {
        let mut bench = bench();
        assert!(!is_different(&bench));
        act(&mut bench, |page, _, _| page.choose(Reach::Here));
        save(&mut bench, "Super+B", open("blender"));
        let here = "hosts/desktop/doma.toml";
        assert!(bench.fake.file(here).contains("Super+B"));
        assert!(!bench.fake.file("doma.toml").contains("Super+B"));
        assert_eq!(only_here(&bench), ["Super+B"]);

        // The person closes Control Panel and opens it again.
        bench.act(|frame, _| frame.end());
        let saved = bench.frame.save();
        let mut again = Bench::start(
            bench.fake.clone(),
            vec![Box::new(Shortcuts::new())],
            Some(&saved),
            &[],
        );
        again.settle();
        save(&mut again, "Super+F", open("firefox"));
        assert!(again.fake.file("doma.toml").contains("Super+F"));
        assert!(!again.fake.file(here).contains("Super+F"));
        assert_eq!(only_here(&again), ["Super+B"]);
        assert!(is_different(&again));
    }

    #[test]
    fn same_as_the_others_brings_back_theirs() {
        let mut bench = bench();
        act(&mut bench, |page, _, _| page.choose(Reach::Here));
        save(&mut bench, "Super+E", open("firefox"));
        act(&mut bench, |page, desk, cx| {
            page.scope.same_as_others(desk, cx)
        });
        bench.settle();
        assert!(rows(&bench).contains(&("Super+E".into(), "Opens Explorer".into())));
        assert!(!is_different(&bench));
        assert_eq!(
            bench.page::<Shortcuts>().scope.reach(bench.frame.desk()),
            Reach::All
        );
    }

    #[test]
    fn same_as_the_others_brings_back_what_was_removed_only_here() {
        let mut bench = bench();
        act(&mut bench, |page, desk, cx| {
            page.choose(Reach::Here);
            page.select("Super+E");
            page.remove(desk, cx);
        });
        assert!(is_different(&bench));
        bench.settle();
        let left = bench.page::<Shortcuts>().rows(bench.frame.desk());
        assert!(
            !left
                .iter()
                .any(|row| row.keys == "Super+E" && !row.built_in)
        );
        // It still says so later, whatever was chosen last.
        act(&mut bench, |page, _, _| page.choose(Reach::All));
        assert!(is_different(&bench));
        act(&mut bench, |page, desk, cx| {
            page.scope.same_as_others(desk, cx)
        });
        bench.settle();
        assert!(rows(&bench).contains(&("Super+E".into(), "Opens Explorer".into())));
        assert!(bench.fake.file("doma.toml").contains("Super+E"));
        assert!(
            !bench
                .fake
                .file("hosts/thinkpad/doma.toml")
                .contains("Super+E")
        );
        assert!(!is_different(&bench));
    }

    #[test]
    fn a_refused_shortcut_disappears_again() {
        let mut bench = bench();
        bench
            .fake
            .refuse("apply", "doma.toml can't be saved: no space left.");
        save(&mut bench, "Super+B", open("blender"));
        assert_eq!(rows(&bench)[0].0, "Super+E");
        assert!(bench.frame.desk().trouble().is_some());
    }

    #[test]
    fn commands_and_actions_written_by_hand_are_listed() {
        let profile = format!(
            "{PROFILE}\n[[shortcut]]\nkeys = \"Super+T\"\nrun = \"echo hello\"\n\n[[shortcut]]\nkeys = \"Super+L\"\ndo = \"lock\"\n\n[[shortcut]]\nkeys = \"Super+8\"\ndo = \"zoom-window\"\n"
        );
        let mut bench = Bench::new(
            Fake::with(&profile, &["desktop"]),
            vec![Box::new(Shortcuts::new())],
        );
        bench.settle();
        let texts: Vec<String> = rows(&bench).into_iter().map(|(_, text)| text).collect();
        assert_eq!(
            texts[..5],
            [
                "Maximize the window",
                "Opens Explorer",
                "Lock the screen",
                "Opens Software",
                "Runs echo hello"
            ]
        );
    }

    #[test]
    fn offers_installed_apps_first() {
        let bench = bench();
        let choices = bench.page::<Shortcuts>().choices(bench.frame.desk());
        let names: Vec<String> = choices.iter().map(Does::name).collect();
        assert_eq!(names[..3], ["Firefox", "Doma Explorer", "Control Panel"]);
        assert!(names.contains(&"Lock the screen".to_string()));
        for does in choices {
            assert_eq!(Does::from_id(&does.id()), does);
        }
    }

    #[test]
    fn a_form_that_is_half_filled_in_outlives_a_restart() {
        let mut bench = bench();
        act(&mut bench, |page, _, cx| {
            page.add(cx);
            page.set_keys("Super+B");
            page.set_does(open("blender"));
        });
        let saved = bench.frame.save();
        let again = Bench::start(
            Fake::new(),
            vec![Box::new(Shortcuts::new())],
            Some(&saved),
            &[],
        );
        assert_eq!(
            again.page::<Shortcuts>().form(),
            bench.page::<Shortcuts>().form()
        );
    }

    #[test]
    fn search_opens_the_form() {
        let bench = Bench::start(
            Fake::new(),
            vec![Box::new(Shortcuts::new())],
            None,
            &["doma:settings/shortcuts/add"],
        );
        assert!(bench.page::<Shortcuts>().form().is_some());
        assert_eq!(bench.focused.as_deref(), Some("settings.shortcut.keys"));
    }
}
