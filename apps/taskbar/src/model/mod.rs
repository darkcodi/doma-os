//! Everything the taskbar knows and decides. Nothing here draws, waits or talks to anyone.
//!
//! What happens outside arrives as [`News`] through [`Taskbar::hear`]. What the owner does arrives as an [`Act`] through
//! [`Taskbar::act`]. Both return what has to be asked of others, each with a [`Ticket`]. The answer comes back as
//! [`News::Answer`], whenever it does. Until then the taskbar shows what the owner chose, and if it is refused, it shows what is
//! true again and says why.

pub mod apps;
pub mod battery;
pub mod changes;
pub mod clock;
pub mod layouts;
pub mod menu;
mod pins;
pub mod programs;
pub mod project;
pub mod tray;
pub mod windows;

#[cfg(test)]
mod tests;

use apps::Catalog;
use changes::{Changes, Known, Saying};
use doma_bus::types::{BatteryLevel, Job, JobState, Missed, PowerNow, Shared, Status, StaysAwake};
use doma_platform::network::hold_still;
use doma_profile::{Change, Projection};
use jiff::ZonedDateTime;
use layouts::Keys;
use menu::{Entry, Menu};
use programs::{Named, Naming, Places};
use project::{Asked, Choosing, Together};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use tray::{
    Battery, Bluetooth, DARKEST, Item, ItemStatus, Key, Light, Network, Night, Opens, Printing,
    Shows, Sign, Sound, System, Tailscale, Use, Wireless, Wish, next_brightness,
};
use windows::{Area, Window, WindowRow, Windows};

/// Joins an order and its answer.
pub type Ticket = u64;

/// Something has happened.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Another minute.
    Time(ZonedDateTime),

    /// All windows. Replaces what was known.
    Windows(Vec<Window>),
    Window(Window),
    WindowClosed(u64),
    /// Somebody wants to close this window, but its app doesn't answer.
    WantsEnd(u64),
    /// Somebody asked for the taskbar itself, with a shortcut. It takes the keyboard, or gives it back.
    Called,
    /// A key with a picture was pressed, such as the ones for the volume.
    Key(Key),
    /// All displays that are parts of the desktop, and what shows on the ones that are plugged in.
    Displays(Area, Together),

    Apps(Catalog),
    /// The files that were opened last, the latest first.
    Recent(Vec<Recent>),
    /// Which release of Doma this is.
    Version(String),
    Night(Night),
    /// The keyboard layouts by name, and the one in use.
    Layouts(Vec<String>, u32),
    /// What the profile says about them.
    LayoutKeys(Keys),
    /// Where the owner has put apps in the Start menu.
    Places(Places),
    Pins(Option<Vec<String>>),
    TrayIcons(BTreeMap<String, tray::Place>),
    PinWindow(u64, bool),
    /// **Properties** in the menu of a window, or **Open in Explorer**.
    AppProperties {
        id: u64,
        /// The process of the window. `None` if its app is certain, or if nobody knows the process.
        process: Option<u32>,
        explorer: bool,
    },
    Status(Box<Status>),
    Job(Box<Job>),
    /// The profile service has stopped, and hasn't come back.
    ProfileGone,

    Network(Option<Network>),
    Bluetooth(Option<Bluetooth>),
    Tailscale(Option<Tailscale>),
    Printing(Option<Printing>),
    /// None while Build server is off. An empty list means it is idle.
    Builds(Option<Vec<tray::Build>>),
    Sound(Option<Sound>),
    Battery(Option<Battery>),
    /// UPower knows when mains power returns even on a desktop without a battery sign.
    PowerSupply {
        has_lid: bool,
        mains: bool,
    },
    /// What the session manager does with power. Its seconds count from now on.
    Power(PowerNow),
    Brightness(Option<u8>),
    /// Whether the microphone hears.
    Microphone(Option<bool>),
    KeyboardLight(Option<Light>),
    /// The icons of third-party apps.
    Items(Vec<Item>),
    Missed(Vec<Missed>),
    /// Who sees displays or windows right now.
    Sharing(Vec<Shared>),

    Answer(Ticket, Result<Reply, Refusal>),
}

/// What shows for a moment for something that is only on or off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub sign: &'static str,
    /// The sign is grey.
    pub grey: bool,
    pub words: String,
}

/// A file that was opened not long ago.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub path: String,
    pub name: String,
    /// The name of its icon in the look.
    pub icon: &'static str,
}

/// What an order brought.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Done,
    /// Temporary folders with new files in them, starting with `~/`.
    AtRisk(Vec<String>),
    /// The number of the balloon that says so.
    Warned(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Another program asks to wait. The owner can go on anyway.
    pub busy: bool,
    /// A sentence for the owner.
    pub text: String,
}

/// Something to ask of another program. The one who does it always answers, at the latest after a while.
#[derive(Debug, Clone, PartialEq)]
pub struct Sent {
    pub ticket: Ticket,
    pub order: Order,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    /// Starts an app, or shows it if it is running.
    Open {
        app: String,
        files: Vec<String>,
    },
    Window(u64, WindowUse),
    /// Ends the app of a window that doesn't answer, by the number of its process.
    End(u32),
    /// Shows the program of an app in its folder, or that of the process of a window.
    ShowProgram {
        app: String,
        process: Option<u32>,
    },
    /// The menu of a window, at the pointer.
    WindowMenu {
        id: u64,
        pinned: Option<bool>,
        /// Whether the program of its app is known, for **Open in Explorer**.
        explorer: bool,
        /// Otherwise, this process may say which one it is.
        process: Option<u32>,
    },
    /// Types with this one of the keyboard layouts from now on.
    Layout(u32),
    /// Minimizes all windows, or brings them back.
    ToggleDesktop,
    /// Shows this on the displays that are plugged in. With seconds, it goes back after them without a yes.
    Project(Projection, Option<u32>),
    /// What is on trial on the displays stays.
    KeepDisplays,
    /// It goes back at once.
    DropDisplays,
    Lock,
    /// Which folders would lose something by a restart.
    AtRisk,
    /// Keeps these after a restart, by the names that came with [`Reply::AtRisk`].
    Keep(Vec<String>),
    /// Never asks about these again.
    LetGo(Vec<String>),
    Leave {
        how: How,
        anyway: bool,
    },
    /// Changes the profile.
    Apply(Vec<Change>),
    /// Makes the version that is being looked at the current one.
    KeepVersion,
    /// Puts text on the clipboard.
    Copy(String),
    /// Opens a terminal with SSH on a device of the private network.
    Ssh(String),
    /// Changes something about the computer. Never `Wish::Night`, which is in the profile.
    System(Wish),
    /// Looks for networks, because someone wants to see them.
    LookForNetworks,
    /// Looks which apps are installed, and which files were opened last.
    ReadApps,
    /// Does something with the icon of a third-party app.
    Item(String, ItemUse),
    /// Does what a click on a notification does, or one of its buttons. An empty key is the click.
    AnswerMissed(u32, String),
    ForgetMissed(Vec<u32>),
    MarkRead(Vec<u32>),
    /// Takes back what an app sees, by the ID of [`Shared`].
    StopSharing(String),
    /// Tells the owner something, as a notification.
    Tell {
        title: String,
        text: String,
    },
    /// Goes to sleep now.
    Sleep,
    /// Says that the battery is low.
    Warn {
        ups: bool,
        title: String,
        text: String,
    },
    /// Takes that back, by its number.
    TakeBack(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowUse {
    Show,
    Minimize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Restart,
    ShutDown,
    /// Only from the box behind `Ctrl+Alt+Del`.
    SignOut,
}

impl How {
    /// In the order of the dialog.
    pub const ALL: [How; 2] = [How::ShutDown, How::Restart];

    pub fn words(self) -> &'static str {
        match self {
            How::Restart => "Restart",
            How::ShutDown => "Shut down",
            How::SignOut => "Sign out",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemUse {
    /// A click and its Wayland activation token, empty if unavailable.
    Activate(String),
    /// A click with the middle button.
    Secondary,
    /// Its menu is about to open, so it should be up to date.
    MenuOpens,
    /// A line in its menu, by number.
    Choose(i32),
    /// Up is negative.
    Scroll(i32),
}

/// What the owner does.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Open(String),
    /// A page of Control Panel.
    Settings(String),
    /// **Open in Explorer** for this app.
    ShowProgram(String),
    /// What waits for a printer.
    Queue(String),
    /// Opens Search with this text.
    Search(String),
    /// Opens a file with its app.
    File(String),
    /// The window about changes.
    Changes,
    /// A click on a window's button: shows it, or minimizes the one in front.
    Line(u64),
    WindowMenu(u64),
    Pin(String, bool),
    MovePin(String, usize),
    ToggleDesktop,
    Layout(u32),
    Wish(Wish),
    Lock,
    Sleep,
    /// The box behind `Ctrl+Alt+Del`.
    OpenBox,
    AskToSignOut,
    /// The dialog that asks what the computer should do.
    AskToLeave,
    /// Another choice in it.
    LeaveBy(How),
    /// Its button **OK**.
    Leave,
    LeaveAnyway(How),
    /// From that dialog.
    ShowFiles,
    /// **Keep after restart** in it, for all folders that it names.
    KeepRisky,
    /// **Don't warn again**, for everything that it names.
    LetGoRisky,
    Copy(String),
    Ssh(String),
    KeepVersion,
    /// Puts an app into a folder of the Start menu, into none, or with `None` where Doma has it.
    Place(String, Option<String>),
    /// The dialog that asks for the name of a folder.
    NameFolder(Named),
    /// What has been typed in it, and the folder that the new one goes into.
    Name(String),
    Within(String),
    /// Its button **OK**.
    NameDone,
    RemoveFolder(String),
    /// Ends the app that doesn't answer.
    EndSilent,
    Dismiss,
    Item(String, ItemUse),
    /// Unfolds a notification in the list, or folds it again.
    ReadMissed(u32),
    MarkAllRead,
    AnswerMissed(u32, String),
    ForgetMissed(Vec<u32>),
    StopSharing(String),
}

/// A question or a message in a window of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub icon: &'static str,
    pub title: String,
    /// In bold.
    pub text: String,
    pub more: Vec<String>,
    /// From left to right.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// `alert.cancel`
    pub id: &'static str,
    pub text: String,
    pub act: Act,
    /// `Return` presses it.
    pub default: bool,
}

/// What the dialog before a restart shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Leaving {
    pub how: How,
    pub risk: Risk,
}

/// What the computer loses when it is off.
#[derive(Debug, Clone, PartialEq)]
pub enum Risk {
    /// The answer isn't there yet.
    Looking(Ticket),
    Nothing,
    /// Folders with new files in them.
    Folders(Vec<String>),
    /// Nobody could say.
    Unknown,
}

impl Risk {
    /// Older services use a single Home marker for loose files. Never keep all of Home for that marker.
    pub fn folders(&self) -> Vec<String> {
        match self {
            Risk::Folders(all) => all.iter().filter(|one| *one != LOOSE).cloned().collect(),
            _ => Vec::new(),
        }
    }

    fn advice(&self) -> &'static str {
        match (self.folders().len(), self) {
            (0, _) => "To keep a file, move it into a folder that is kept, such as Documents.",
            (1, Risk::Folders(all)) if all.len() == 1 => {
                "Keep it, or let it go without a warning from now on."
            }
            _ => {
                "Keep them, or let them go without a warning from now on. Storage in Control Panel lists them one by one."
            }
        }
    }

    /// What to say about it: a line, and more below that.
    pub fn words(&self) -> Option<(&'static str, String)> {
        Some(match self {
            Risk::Nothing => return None,
            Risk::Looking(_) => (
                "Looking for new files that would be gone…",
                "Temporary folders are empty after the next start.".into(),
            ),
            Risk::Folders(folders) => (
                "These will be gone after the next restart:",
                format!("{}\n{}", folder_names(folders), self.advice()),
            ),
            Risk::Unknown => (
                "Doma can't say which folders have new files.",
                "Temporary folders are empty after the next start. Explorer shows which ones they are."
                    .into(),
            ),
        })
    }
}

/// What the question is about.
#[derive(Debug, Clone, PartialEq)]
enum Asking {
    Leaving(Leaving),
    Busy(How, String),
    CantLeave(How, String),
    /// Nothing is asked any more. It says what happens, until the screen for going down is there.
    Going(How),
    /// The change to make once the version is kept, and what that version is called.
    Visit(Wish, String),
    Folder(Naming),
    /// The app of this window doesn't answer. Whether to end it.
    Silent(u64),
    /// `Ctrl+Alt+Del`: the few things that somebody may need when nothing else works.
    Box,
    SignOut,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Taskbar {
    now: ZonedDateTime,
    windows: Windows,
    /// The displays that are plugged in.
    together: Together,
    choosing: Option<Choosing>,
    staying: Option<Asked>,
    /// What shows on these displays, until the profile has it.
    unwritten: Option<(Vec<String>, Projection)>,
    apps: Catalog,
    places: Places,
    pins: Option<Vec<String>>,
    tray_icons: BTreeMap<String, tray::Place>,
    pin_edits: pins::Edits,
    known: Known,
    system: System,
    wishes: Vec<(Ticket, Wish)>,
    /// The volume to ask for once the present one is set. A slider moves faster than the sound server answers.
    next: Vec<Wish>,
    items: Vec<Item>,
    missed: Vec<Missed>,
    pub(crate) builds: Option<Vec<tray::Build>>,
    shared: Vec<Shared>,
    recent: Vec<Recent>,
    version: String,
    /// What balloons have said and what still is as they said it.
    said: BTreeSet<String>,
    /// The one in the list that shows its whole text.
    reading: Option<u32>,
    /// The owner came here with the keyboard, so what only a pointer gets to is here as well.
    by_key: bool,
    /// The front window when that happened.
    front_before: Option<u64>,
    asking: Option<Asking>,
    /// How long there still is to answer the message about the battery.
    seconds: Option<u32>,
    /// A balloon has said that the battery is low, and this is its number, or 0 if there is none any more.
    warned: Option<u32>,
    mains: bool,
    still: Option<Still>,
    ticket: Ticket,
    waiting: BTreeMap<Ticket, Order>,
    /// What to do once an order is done.
    then: BTreeMap<Ticket, Wish>,
}

/// The networks in the menu while it is open. A list that moves under the pointer makes somebody join the wrong one.
#[derive(Debug, Clone, PartialEq)]
struct Still {
    networks: Vec<Wireless>,
    /// There was nothing in the menu that could move, and this is the order to look for networks. Until it is answered they are
    /// in the best order.
    looks: Option<Ticket>,
}

impl Taskbar {
    pub fn new(now: ZonedDateTime) -> Taskbar {
        Taskbar {
            now,
            windows: Windows::default(),
            together: Together::default(),
            choosing: None,
            staying: None,
            unwritten: None,
            apps: Catalog::default(),
            places: Places::new(),
            pins: None,
            tray_icons: BTreeMap::new(),
            pin_edits: pins::Edits::default(),
            known: Known::default(),
            system: System::default(),
            wishes: Vec::new(),
            next: Vec::new(),
            items: Vec::new(),
            missed: Vec::new(),
            builds: None,
            shared: Vec::new(),
            recent: Vec::new(),
            version: String::new(),
            said: BTreeSet::new(),
            reading: None,
            by_key: false,
            front_before: None,
            asking: None,
            seconds: None,
            warned: None,
            mains: false,
            still: None,
            ticket: 0,
            waiting: BTreeMap::new(),
            then: BTreeMap::new(),
        }
    }

    pub fn now(&self) -> &ZonedDateTime {
        &self.now
    }

    pub fn changes(&self) -> Changes {
        self.known.say(&self.apps)
    }

    /// The buttons of the windows, the oldest window first.
    pub fn rows(&self) -> Vec<WindowRow> {
        self.windows.rows(&self.apps)
    }

    /// `1.0`, beside the name in the Start menu. Empty for a build that isn't a release.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The apps in the Start menu that aren't Doma's own.
    pub fn installed(&self) -> impl Iterator<Item = &apps::App> {
        self.apps.installed()
    }

    /// Placement never removes a sign or an app from the model. Even hidden ones keep receiving news.
    pub fn sign_place(&self, sign: &Sign) -> tray::Place {
        self.tray_icons.get(sign.id).copied().unwrap_or_default()
    }

    pub fn item_place(&self, item: &Item) -> tray::Place {
        self.tray_icons
            .get(&item.preference)
            .copied()
            .unwrap_or_default()
    }

    /// The signs from left to right: changes, the computer, notifications. That somebody is watching and the icons of other
    /// apps come before them.
    pub fn signs(&self) -> Vec<Sign> {
        let system = self.system();
        // What comes and goes is at the left, where it moves nothing else.
        let mut signs = Vec::from_iter(self.changes_sign());
        signs.extend(tray::printer_sign(&system));
        if let Some(jobs) = &self.builds {
            signs.push(Sign {
                number: Some(jobs.len().to_string()),
                opens: Opens::Panel,
                ..Sign::new(
                    "tray.builds",
                    "tray-build-level",
                    "Build server",
                    tray::build_count(jobs),
                )
            });
        }
        signs.extend(system.layouts.sign());
        signs.push(self.awake_sign());
        signs.extend(tray::signs(&system));
        signs.push(self.missed_sign());
        signs
    }

    /// `None` while there is nothing to commit, to get or to wait for.
    fn changes_sign(&self) -> Option<Sign> {
        let sign = |icon: &str, name: String, value: String, line: Option<changes::Line>| {
            let mut hint = name.clone();
            let mut percent = None;
            if let Some(line) = line {
                hint = format!("{hint}\n{}", line.text);
                percent = line.percent;
            }
            Sign {
                hint,
                percent,
                opens: Opens::Window,
                ..Sign::new("taskbar.changes", icon, &name, value)
            }
        };
        match self.changes() {
            // Says nothing rather than something that may be wrong.
            Changes::Loading => None,
            Changes::Unavailable => Some(Sign {
                on: false,
                ..sign("tray-changes", "Your changes".into(), String::new(), None)
            })
            .map(|sign| Sign {
                hint: "Nothing is known about your changes".into(),
                ..sign
            }),
            Changes::Visiting { version, line } => {
                let name = format!("Looking at {version}");
                Some(sign("history", name, "visiting".into(), line))
            }
            Changes::Here {
                count: 0,
                new: None,
                line: None,
            } => None,
            Changes::Here { count, new, line } => {
                let name = match count {
                    0 => "No changes".into(),
                    1 => "1 change".into(),
                    many => format!("{many} changes"),
                };
                let icon = match count {
                    0 => "tray-changes".into(),
                    many => format!("tray-changes-{}", many.min(9)),
                };
                let mut sign = sign(&icon, name, count.to_string(), line);
                if count > 0 {
                    sign.hint =
                        sign.hint
                            .replacen(&sign.name, &format!("{} not committed", sign.name), 1);
                }
                if let Some((versions, from)) = new {
                    sign.hint = format!("{}\n{versions} {}", sign.hint, uncapital(&from));
                }
                Some(sign)
            }
        }
    }

    /// It is always there, so that nobody has to look for it, and nobody wonders tomorrow why the display is still on.
    fn awake_sign(&self) -> Sign {
        let awake = self.system().power.awake;
        let mut value = match awake {
            Some(awake) => self.awake_until(awake).unwrap_or_else(|| "On".into()),
            None => "Off".into(),
        };
        let mut hint = match awake {
            Some(StaysAwake { until: Some(_), .. }) => format!("Staying awake {value}"),
            Some(_) => "Staying awake".into(),
            None => "Stay awake".into(),
        };
        if awake.is_some_and(|awake| awake.closed_lid) {
            for words in [&mut value, &mut hint] {
                words.push_str(", even with the lid closed");
            }
        }
        Sign {
            on: awake.is_some(),
            hint,
            ..Sign::new("tray.awake", "tray-awake", "Stay awake", value)
        }
    }

    /// `until 15:05`. `None` if it has no end.
    fn awake_until(&self, awake: StaysAwake) -> Option<String> {
        let until = jiff::Timestamp::from_second(awake.until?).ok()?;
        let until = until.to_zoned_datetime(self.now.time_zone().clone());
        Some(format!("until {}", clock::ahead(&until, &self.now)))
    }

    /// Notification Center is always beside the clock, where the balloons point.
    fn missed_sign(&self) -> Sign {
        let new = self.missed.iter().filter(|missed| missed.new).count();
        let name = match (self.missed.len(), new) {
            (0, _) => "Notification Center".to_owned(),
            (1, 0) => "1 notification".to_owned(),
            (all, 0) => format!("{all} notifications"),
            (_, new) => format!("{new} unread"),
        };
        let icon = if new == 0 {
            "notifications-read"
        } else {
            "notifications"
        };
        let count = new.to_string();
        Sign {
            hint: format!("Notification Center ({new} unread)"),
            number: Some(count.clone()),
            opens: Opens::Panel,
            ..Sign::new("taskbar.missed", icon, &name, count)
        }
    }

    /// Something that a balloon should say now, unless a notification is on the screen: there is one balloon at a time.
    pub fn next_saying(&self) -> Option<Saying> {
        if self.is_notified() {
            return None;
        }
        self.sayings()
            .into_iter()
            .find(|saying| !self.said.contains(&saying.key))
    }

    /// A notification is on the screen.
    fn is_notified(&self) -> bool {
        self.missed.iter().any(|missed| missed.shown)
    }

    /// Makes room for a notification that has just come. What was being said comes again after it.
    pub fn gives_way(&mut self, key: &str) -> bool {
        self.is_notified() && self.said.remove(key)
    }

    fn sayings(&self) -> Vec<Saying> {
        self.changes().sayings()
    }

    /// How a balloon says this now. `None` if it isn't so any more.
    pub fn saying(&self, key: &str) -> Option<Saying> {
        self.sayings().into_iter().find(|saying| saying.key == key)
    }

    /// Once is enough, until it is about something else.
    pub fn has_said(&mut self, key: &str) {
        self.said.insert(key.to_owned());
    }

    /// What balloons have said, for the next start.
    pub fn said(&self) -> Vec<String> {
        self.said.iter().cloned().collect()
    }

    /// The owner has the window about changes in front.
    pub fn looks_at_changes(&self) -> bool {
        self.windows.front_app() == Some("changes")
    }

    /// `None` while nobody sees anything. Then there is no sign at all.
    pub fn sharing(&self) -> Option<Sign> {
        let value = match self.shared.as_slice() {
            [] => return None,
            [one] => menu::sees(one),
            more => format!("{} apps see your screen", more.len()),
        };
        Some(Sign::new(
            "tray.sharing",
            "tray-screen",
            "Screen sharing",
            value,
        ))
    }

    /// The icons of third-party apps, each with the ID of its control. An item with nothing to say has none.
    pub fn items(&self) -> Vec<(String, &Item)> {
        let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
        self.items
            .iter()
            .filter(|item| item.status != ItemStatus::Passive)
            .map(|item| {
                let count = seen.entry(item.id.as_str()).or_default();
                *count += 1;
                let id = match *count {
                    1 => format!("tray.item.{}", item.id),
                    n => format!("tray.item.{}-{n}", item.id),
                };
                (id, item)
            })
            .collect()
    }

    /// Where the icons are on the bus, shown or not. For the next start.
    pub fn item_keys(&self) -> Vec<String> {
        self.items.iter().map(|item| item.key.clone()).collect()
    }

    /// Whether anything is on the list of notifications.
    pub fn has_missed(&self) -> bool {
        !self.missed.is_empty()
    }

    /// Whether the owner came here with a key. Then the taskbar has the keyboard until something else should have it.
    pub fn is_by_key(&self) -> bool {
        self.by_key
    }

    /// The owner is done here.
    pub fn let_go(&mut self) {
        self.by_key = false;
    }

    /// The state of the computer, with everything the owner has chosen since.
    pub fn system(&self) -> System {
        let mut system = self.system.clone();
        for (_, wish) in &self.wishes {
            wish.apply(&mut system, false);
        }
        for wish in &self.next {
            wish.apply(&mut system, false);
        }
        system
    }

    /// All networks in reach, the best first: the one in use or the one that was just chosen, and then the strongest.
    fn networks(&self) -> Vec<Wireless> {
        let wifi = self.system().network.and_then(|network| network.wifi);
        let mut networks = wifi.map(|wifi| wifi.networks).unwrap_or_default();
        networks.sort_by_key(|network| match network.used {
            Use::Yes => 0,
            Use::Connecting => 1,
            Use::No => 2,
        });
        networks
    }

    /// The networks as the menu shows them. While it is open, none of those that it has changes its place on the display.
    fn shown_networks(&self) -> Vec<Wireless> {
        let mut now = self.networks();
        let Some(still) = self.still.as_ref().filter(|still| still.looks.is_none()) else {
            now.truncate(menu::MOST_LINES);
            return now;
        };
        let best: Vec<String> = now
            .iter()
            .take(menu::MOST_LINES)
            .map(|n| n.id.clone())
            .collect();
        let (mut shown, mut new) = hold_still(
            &still.networks,
            &now,
            |network| network.id.as_str(),
            |network| {
                network.gone = true;
                network.used = Use::No;
            },
        );
        new.retain(|network| best.contains(&network.id));
        // The menu stands on the taskbar and grows upwards, so what is below a new line stays where it is. Above it is only
        // the network in use, where a click does nothing.
        let at = usize::from(shown.first().is_some_and(|first| first.used != Use::No));
        shown.splice(at..at, new);
        shown
    }

    fn keep_still(&mut self) {
        let networks = self.shown_networks();
        if let Some(still) = &mut self.still {
            still.networks = networks;
        }
    }

    fn send(&mut self, order: Order) -> Sent {
        self.ticket += 1;
        self.waiting.insert(self.ticket, order.clone());
        Sent {
            ticket: self.ticket,
            order,
        }
    }

    fn one(&mut self, order: Order) -> Vec<Sent> {
        vec![self.send(order)]
    }

    /// Takes in what has happened.
    pub fn hear(&mut self, news: News) -> Vec<Sent> {
        let sent = self.take_in(news);
        if self.known.status.is_some() {
            let now: BTreeSet<String> = self.sayings().into_iter().map(|one| one.key).collect();
            self.said.retain(|key| now.contains(key));
        }
        // Another window came to the front, and that is where the owner goes on.
        let front = self.windows.front();
        if self.by_key && front.is_some() && front != self.front_before {
            self.by_key = false;
        }
        sent
    }

    fn take_in(&mut self, news: News) -> Vec<Sent> {
        match news {
            News::Time(now) => self.now = now,
            News::Windows(windows) => self.windows.set(windows),
            News::Window(window) => {
                // An app that was installed since the last look, or its icon beside the Start menu would come much later.
                let is_new = self.windows.get(window.id).is_none();
                let is_unknown = is_new && self.apps.find(&window.app).is_none();
                if !window.silent {
                    self.has_answered(window.id);
                }
                self.windows.change(window);
                if is_unknown {
                    return self.one(Order::ReadApps);
                }
            }
            News::WindowClosed(id) => {
                self.has_answered(id);
                self.windows.close(id);
            }
            News::WantsEnd(id) => {
                if self.asking.is_none() {
                    self.asking = Some(Asking::Silent(id));
                }
            }
            News::Key(key) => return self.key(key),
            News::Called => {
                self.by_key = !self.by_key;
                self.front_before = self.windows.front();
            }
            News::Displays(area, together) => {
                self.windows.desktop = area;
                return self.displays_are(together);
            }
            News::Apps(apps) => self.apps = apps,
            News::Recent(recent) => self.recent = recent,
            News::Version(version) => self.version = plain(&version, 10),
            News::Night(night) => self.system.night = Some(night),
            News::Layouts(names, current) => {
                (self.system.layouts.names, self.system.layouts.current) = (names, current);
            }
            News::LayoutKeys(keys) => self.system.layouts.keys = keys,
            News::Places(places) => self.places = places,
            News::TrayIcons(icons) => self.tray_icons = icons,
            News::Pins(pins) => {
                self.pins = pins;
                self.pin_edits.loaded = true;
                return self.next_pin_edit();
            }
            News::PinWindow(id, pinned) => {
                if let Some(app) = self.pinnable_window(id) {
                    return self.act(Act::Pin(app, pinned));
                }
            }
            News::AppProperties {
                id,
                process,
                explorer,
            } => return self.about_window(id, process, explorer),
            News::Status(status) => {
                self.known.status = Some(*status);
                self.known.gone = false;
                return self.write_projection().into_iter().collect();
            }
            News::Job(job) => {
                // Another system is in place, or another set of apps. Such a job can fail for one app after it has changed
                // something for others.
                let new_apps = match job.kind.as_str() {
                    "activate" | "visit" => job.state == JobState::Done,
                    "apps" => !matches!(job.state, JobState::Running | JobState::Waiting),
                    _ => false,
                };
                self.known.job(*job);
                if new_apps {
                    return self.one(Order::ReadApps);
                }
            }
            News::ProfileGone => {
                self.known = Known {
                    gone: true,
                    ..Known::default()
                };
                self.system.night = None;
            }
            News::Network(network) => {
                self.system.network = network;
                self.keep_still();
            }
            News::Bluetooth(bluetooth) => self.system.bluetooth = bluetooth,
            News::Tailscale(tailscale) => self.system.tailscale = tailscale,
            News::Printing(printing) => self.system.printing = printing,
            News::Builds(builds) => self.builds = builds,
            News::Sound(sound) => self.system.sound = sound,
            News::Battery(battery) => {
                self.system.battery = battery;
                return self.warn();
            }
            News::Power(power) => {
                self.seconds = power.warning.and_then(|warning| warning.seconds);
                self.system.power = power;
                return self.warn();
            }
            News::PowerSupply { has_lid, mains } => {
                self.system.has_lid = has_lid;
                self.mains = mains;
                return self.warn();
            }
            News::Brightness(brightness) => self.system.brightness = brightness,
            News::Microphone(on) => self.system.microphone = on,
            News::KeyboardLight(light) => self.system.keyboard_light = light,
            News::Items(items) => self.items = items,
            News::Missed(missed) => {
                self.reading = self
                    .reading
                    .filter(|id| missed.iter().any(|m| m.id == *id && !m.new));
                self.missed = missed;
            }
            News::Sharing(shared) => self.shared = shared,
            News::Answer(ticket, result) => return self.answered(ticket, result),
        }
        Vec::new()
    }

    fn answered(&mut self, ticket: Ticket, result: Result<Reply, Refusal>) -> Vec<Sent> {
        // Nobody waits for it any more, or it was answered twice.
        let Some(order) = self.waiting.remove(&ticket) else {
            return Vec::new();
        };
        if let Some((_, pins)) = self
            .pin_edits
            .writing
            .take_if(|(saving, _)| *saving == ticket)
        {
            let mut sent = Vec::new();
            match result {
                Ok(_) => self.pins = Some(pins),
                Err(refusal) => {
                    if let Some(title) = self.complaint(&order) {
                        sent.extend(self.one(Order::Tell {
                            title,
                            text: refusal.text,
                        }));
                    }
                }
            }
            sent.extend(self.next_pin_edit());
            return sent;
        }
        if let Some(still) = &mut self.still {
            still.looks.take_if(|looks| *looks == ticket);
        }
        let then = self.then.remove(&ticket);
        let wish = self
            .wishes
            .iter()
            .position(|(other, _)| *other == ticket)
            .map(|at| self.wishes.remove(at).1);

        match (&order, result) {
            // Whatever came of it, the dialog says what is left.
            (Order::Keep(_) | Order::LetGo(_), result) => {
                let mut sent = Vec::new();
                if matches!(&self.asking, Some(Asking::Leaving(it)) if it.risk == Risk::Looking(ticket))
                {
                    sent = self.look_after(Order::AtRisk);
                }
                if let (Err(refusal), Some(title)) = (result, self.complaint(&order)) {
                    sent.extend(self.one(Order::Tell {
                        title,
                        text: refusal.text,
                    }));
                }
                sent
            }
            (Order::AtRisk, result) => {
                // The owner may have thought better of it.
                if let Some(Asking::Leaving(leaving)) = &mut self.asking
                    && leaving.risk == Risk::Looking(ticket)
                {
                    leaving.risk = match result {
                        Ok(Reply::AtRisk(folders)) if folders.is_empty() => Risk::Nothing,
                        Ok(Reply::AtRisk(folders)) => Risk::Folders(folders),
                        Ok(Reply::Done | Reply::Warned(_)) | Err(_) => Risk::Unknown,
                    };
                }
                Vec::new()
            }
            (Order::Warn { .. }, Ok(Reply::Warned(id))) => {
                match &mut self.warned {
                    Some(warned) => *warned = id,
                    // It was plugged in meanwhile.
                    None => return self.one(Order::TakeBack(id)),
                }
                Vec::new()
            }
            (Order::Leave { how, .. }, Err(refusal)) => {
                self.asking = Some(if refusal.busy {
                    Asking::Busy(*how, refusal.text)
                } else {
                    Asking::CantLeave(*how, refusal.text)
                });
                Vec::new()
            }
            (order, Ok(_)) => {
                if let Some(wish) = wish {
                    // The news about it may come later, and until then this is the best that is known.
                    wish.apply(&mut self.system, true);
                    if let Some(at) = self.next.iter().position(|next| next.same(&wish)) {
                        let next = self.next.remove(at);
                        if next != wish {
                            return self.wish(next);
                        }
                    }
                }
                if let (Order::KeepVersion, Some(wish)) = (order, then) {
                    // The status that says so may come later.
                    if let Some(status) = &mut self.known.status {
                        status.visiting = None;
                    }
                    return self.wish(wish);
                }
                Vec::new()
            }
            (order, Err(refusal)) => {
                if let Some(wish) = &wish {
                    self.next.retain(|next| !next.same(wish));
                }
                match self.complaint(order) {
                    Some(title) => self.one(Order::Tell {
                        title,
                        text: refusal.text,
                    }),
                    None => Vec::new(),
                }
            }
        }
    }

    /// The question about this window is over, because its app answers again or has gone.
    fn has_answered(&mut self, id: u64) {
        if matches!(self.asking, Some(Asking::Silent(asked)) if asked == id) {
            self.asking = None;
        }
    }

    /// Sends an order that the dialog before a restart waits for.
    fn look_after(&mut self, order: Order) -> Vec<Sent> {
        let sent = self.send(order);
        if let Some(Asking::Leaving(leaving)) = &mut self.asking {
            leaving.risk = Risk::Looking(sent.ticket);
        }
        vec![sent]
    }

    /// What to say when an order was refused. `None`: the owner doesn't need to know.
    fn complaint(&self, order: &Order) -> Option<String> {
        let on_or_off = |on: bool| if on { "on" } else { "off" };
        Some(match order {
            Order::Open { app, .. } => format!("{} didn't open", self.apps.name_of(app)),
            Order::Lock => "The screen isn't locked".into(),
            Order::Sleep => "The computer didn't go to sleep".into(),
            Order::System(Wish::Mode(_)) => "The power mode didn't change".into(),
            Order::System(Wish::StayOn) => "The computer may not stay on".into(),
            Order::System(Wish::ClosedLid(_)) => "Stay awake couldn't be changed".into(),
            Order::System(Wish::StayAwake(awake)) => {
                format!(
                    "Stay awake couldn't be turned {}",
                    on_or_off(awake.is_some())
                )
            }
            Order::System(Wish::Print(_)) => "The printer didn't do that".into(),
            Order::ShowProgram { app, .. } => {
                format!("{} can't be shown in Explorer", self.apps.name_of(app))
            }
            Order::End(_) => "The app is still there".into(),
            Order::Ssh(_) => "The terminal didn't open".into(),
            Order::System(Wish::Tailscale(true)) => "Tailscale didn't connect".into(),
            Order::System(Wish::Tailscale(false)) => "Tailscale didn't disconnect".into(),
            Order::System(Wish::Exit(_)) => "The exit node didn't change".into(),
            Order::Apply(changes) => match changes.first() {
                Some(Change::Set { key, .. } | Change::Unset { key, .. })
                    if key.starts_with("start-menu.") =>
                {
                    "The Start menu didn't change".into()
                }
                Some(Change::Set { key, .. }) if key == "taskbar" => {
                    "The taskbar shortcuts didn't change".into()
                }
                Some(Change::SetProjection { .. }) => "What the screens show isn't saved".into(),
                _ => "Night light didn't change".into(),
            },
            Order::KeepVersion => "This version wasn't kept".into(),
            Order::Keep(_) => "These files or folders aren't kept".into(),
            Order::LetGo(_) => "Doma goes on asking".into(),
            Order::System(Wish::Wifi(on)) => {
                format!("Wi-Fi couldn't be turned {}", on_or_off(*on))
            }
            Order::System(Wish::Bluetooth(on)) => {
                format!("Bluetooth couldn't be turned {}", on_or_off(*on))
            }
            Order::System(Wish::Join(id)) => {
                let name = self
                    .system
                    .network
                    .iter()
                    .filter_map(|network| network.wifi.as_ref())
                    .flat_map(|wifi| &wifi.networks)
                    .find(|network| network.id == *id)
                    .map_or("the network", |network| network.name.as_str());
                format!("No connection to {name}")
            }
            Order::System(Wish::Device { id, connect }) => {
                let name = self
                    .system
                    .bluetooth
                    .iter()
                    .flat_map(|bluetooth| &bluetooth.devices)
                    .find(|device| device.id == *id)
                    .map_or("the device", |device| device.name.as_str());
                if *connect {
                    format!("No connection to {name}")
                } else {
                    format!("{name} is still connected")
                }
            }
            Order::System(Wish::Volume(_)) => "The volume didn't change".into(),
            Order::System(Wish::Output(_)) => "The sound still comes from the same place".into(),
            Order::System(Wish::Input(_)) => "The microphone is still the same".into(),
            Order::System(Wish::Mute(_)) => "The sound didn't change".into(),
            Order::System(Wish::Microphone(_)) => "The microphone didn't change".into(),
            // A key that is held would say it ten times a second. The log has the reason.
            Order::System(Wish::Brightness(_) | Wish::Light(_)) => return None,
            Order::AnswerMissed(..) => "The notification couldn't be opened".into(),
            Order::StopSharing(_) => "The app may still see your screen".into(),
            Order::Window(..)
            | Order::WindowMenu { .. }
            | Order::Layout(_)
            | Order::ToggleDesktop
            | Order::Project(..)
            | Order::KeepDisplays
            | Order::DropDisplays
            | Order::Copy(_)
            | Order::System(Wish::Night(_))
            | Order::AtRisk
            | Order::Leave { .. }
            | Order::LookForNetworks
            | Order::ReadApps
            | Order::Item(..)
            | Order::ForgetMissed(_)
            | Order::MarkRead(_)
            | Order::Warn { .. }
            | Order::TakeBack(_)
            | Order::Tell { .. } => return None,
        })
    }

    /// Does what the owner asked for.
    pub fn act(&mut self, act: Act) -> Vec<Sent> {
        match act {
            Act::Open(app) => self.one(Order::Open {
                app,
                files: Vec::new(),
            }),
            Act::Queue(printer) => self.one(Order::Open {
                app: "printers".into(),
                files: vec![format!("doma:printers/queue/{printer}")],
            }),
            Act::Settings(page) => self.one(Order::Open {
                app: "settings".into(),
                files: vec![format!("doma:settings/{page}")],
            }),
            Act::ShowProgram(app) => self.one(Order::ShowProgram { app, process: None }),
            Act::Search(text) => self.one(Order::Open {
                app: "search".into(),
                files: match text.as_str() {
                    "" => Vec::new(),
                    text => vec![format!("doma:search/{}", menu::in_address(text))],
                },
            }),
            Act::Layout(layout) => self.one(Order::Layout(layout)),
            Act::Changes => self.one(Order::Open {
                app: "changes".into(),
                files: Vec::new(),
            }),
            Act::Line(id) => {
                let Some(window) = self.windows.get(id) else {
                    return Vec::new();
                };
                let front = self.windows.front() == Some(id) && !window.minimized;
                let what = if front {
                    WindowUse::Minimize
                } else {
                    WindowUse::Show
                };
                self.one(Order::Window(id, what))
            }
            Act::WindowMenu(id) => {
                let pinned = self.pinnable_window(id).map(|app| self.is_pinned(&app));
                let window = self.windows.get(id);
                let app = window.and_then(|window| self.apps.find(&window.app));
                let known = app.is_some_and(|app| self.apps.has_program(&app.id));
                self.one(Order::WindowMenu {
                    id,
                    pinned,
                    explorer: known,
                    process: window.and_then(|window| window.pid),
                })
            }
            Act::Pin(..) | Act::MovePin(..) => {
                self.pin_edits.queue.push_back(act);
                self.next_pin_edit()
            }
            Act::ToggleDesktop => self.one(Order::ToggleDesktop),
            Act::File(path) => self.one(Order::Open {
                app: "explorer".into(),
                files: vec![path],
            }),
            Act::Wish(wish) => self.wish(wish),
            Act::Lock => self.one(Order::Lock),
            Act::Sleep => self.one(Order::Sleep),
            Act::Copy(text) => self.one(Order::Copy(text)),
            Act::Ssh(target) => self.one(Order::Ssh(target)),
            Act::StopSharing(id) => self.one(Order::StopSharing(id)),
            Act::OpenBox => {
                self.asking = Some(Asking::Box);
                Vec::new()
            }
            Act::AskToSignOut => {
                self.asking = Some(Asking::SignOut);
                Vec::new()
            }
            Act::AskToLeave => {
                let sent = self.send(Order::AtRisk);
                self.asking = Some(Asking::Leaving(Leaving {
                    how: How::ShutDown,
                    risk: Risk::Looking(sent.ticket),
                }));
                vec![sent]
            }
            Act::LeaveBy(how) => {
                if let Some(Asking::Leaving(leaving)) = &mut self.asking {
                    leaving.how = how;
                }
                Vec::new()
            }
            Act::Leave => match self.leaving() {
                Some(leaving) => {
                    let how = leaving.how;
                    self.act(Act::LeaveAnyway(how))
                }
                None => Vec::new(),
            },
            Act::LeaveAnyway(how) => {
                // After the dialog, a program can still ask to wait. After that question, nothing is asked any more.
                let anyway = matches!(self.asking, Some(Asking::Busy(..)));
                self.asking = Some(Asking::Going(how));
                self.one(Order::Leave { how, anyway })
            }
            Act::ShowFiles => {
                self.asking = None;
                self.act(Act::Open("explorer".into()))
            }
            Act::KeepRisky | Act::LetGoRisky => {
                let Some(Risk::Folders(all)) = self.leaving().map(|leaving| &leaving.risk) else {
                    return Vec::new();
                };
                let order = match act {
                    Act::KeepRisky => Order::Keep(Risk::Folders(all.clone()).folders()),
                    _ => Order::LetGo(all.clone()),
                };
                self.look_after(order)
            }
            Act::EndSilent => {
                let Some(Asking::Silent(id)) = self.asking.take() else {
                    return Vec::new();
                };
                let pid = self.windows.get(id).and_then(|window| window.pid);
                pid.map_or_else(Vec::new, |pid| self.one(Order::End(pid)))
            }
            Act::KeepVersion => match self.asking.take() {
                Some(Asking::Visit(wish, _)) => {
                    let sent = self.send(Order::KeepVersion);
                    self.then.insert(sent.ticket, wish);
                    vec![sent]
                }
                other => {
                    self.asking = other;
                    Vec::new()
                }
            },
            Act::Dismiss => {
                self.asking = None;
                Vec::new()
            }
            Act::Place(app, folder) => {
                self.one(Order::Apply(vec![programs::place(&app, folder.as_deref())]))
            }
            Act::NameFolder(what) => {
                self.asking = Some(Asking::Folder(Naming::new(what, &self.programs())));
                Vec::new()
            }
            Act::Name(name) => {
                if let Some(Asking::Folder(naming)) = &mut self.asking {
                    naming.name = name;
                }
                Vec::new()
            }
            Act::Within(folder) => {
                if let Some(Asking::Folder(naming)) = &mut self.asking {
                    naming.within = folder;
                }
                Vec::new()
            }
            Act::NameDone => {
                let Some(naming) = self.naming().filter(|naming| naming.is_ready()) else {
                    return Vec::new();
                };
                let changes = naming.changes(&self.places);
                self.asking = None;
                self.rearrange(changes)
            }
            Act::RemoveFolder(folder) => self.rearrange(programs::removed(&self.places, &folder)),
            Act::Item(key, what) => self.one(Order::Item(key, what)),
            Act::ReadMissed(id) => {
                self.reading = Some(id);
                self.mark_read(Some(id))
            }
            Act::MarkAllRead => self.mark_read(None),
            Act::AnswerMissed(id, key) => self.one(Order::AnswerMissed(id, key)),
            Act::ForgetMissed(ids) => {
                self.reading = self.reading.filter(|id| !ids.contains(id));
                self.missed.retain(|missed| !ids.contains(&missed.id));
                self.one(Order::ForgetMissed(ids))
            }
        }
    }

    fn mark_read(&mut self, only: Option<u32>) -> Vec<Sent> {
        let mut ids = Vec::new();
        for missed in &mut self.missed {
            if missed.new && only.is_none_or(|id| id == missed.id) {
                missed.new = false;
                ids.push(missed.id);
            }
        }
        if ids.is_empty() {
            Vec::new()
        } else {
            self.one(Order::MarkRead(ids))
        }
    }

    /// Says that the battery is low, once, and takes that back when the computer is plugged in.
    fn warn(&mut self) -> Vec<Sent> {
        let power = &self.system.power;
        let ups = power.warning.is_some_and(|warning| warning.ups);
        let battery = self.system.battery.as_ref();
        // While nobody answers for the session, everything is empty, and that says nothing.
        let over = power.warning.is_none() && *power != PowerNow::default();
        if over || self.mains || (!ups && battery.is_some_and(|battery| battery.plugged_in)) {
            let id = self.warned.take().filter(|id| *id != 0);
            return id.map_or_else(Vec::new, |id| self.one(Order::TakeBack(id)));
        }
        match (&power.warning, self.warned) {
            (Some(warning), None) if battery::is_balloon(warning) && !warning.answered => {
                let (title, text) = if ups {
                    let title = warning.percent.map_or_else(
                        || "The UPS is low".into(),
                        |p| format!("The UPS is low: {p}%"),
                    );
                    (title, "Mains power is off. Save your work now.".into())
                } else if let Some(battery) = battery {
                    battery::balloon(battery, warning.percent)
                } else {
                    return Vec::new();
                };
                self.warned = Some(0);
                self.one(Order::Warn { ups, title, text })
            }
            // The message says more than that.
            (Some(warning), Some(id)) if warning.level > BatteryLevel::Low && id != 0 => {
                self.warned = Some(0);
                self.one(Order::TakeBack(id))
            }
            _ => Vec::new(),
        }
    }

    /// The balloon about the battery, for the next start.
    pub fn warned(&self) -> Option<u32> {
        self.warned
    }

    pub fn has_warned(&mut self, id: Option<u32>) {
        self.warned = id;
    }

    /// What stands in front of everything while the battery is nearly empty and nobody has answered. Closing it is the last
    /// button.
    pub fn message(&self) -> Option<Question> {
        let system = self.system();
        let warning = system.power.warning.filter(|warning| !warning.answered)?;
        if battery::is_balloon(&warning) || matches!(self.asking, Some(Asking::Going(_))) {
            return None;
        }
        Some(battery::message(
            &warning,
            self.seconds,
            system.battery.as_ref(),
        ))
    }

    /// The computer is about to sleep, because somebody has asked for it.
    pub fn falls_asleep(&self) -> bool {
        self.waiting.values().any(|order| *order == Order::Sleep)
    }

    /// Whether the message counts seconds.
    pub fn counts(&self) -> bool {
        self.seconds.is_some_and(|seconds| seconds > 0) && self.message().is_some()
    }

    /// One second less.
    pub fn count(&mut self) {
        self.seconds = self.seconds.map(|seconds| seconds.saturating_sub(1));
    }

    /// What shows for a moment after this key, if this computer has it.
    pub fn shows(&self, key: Key) -> Option<Shows> {
        let system = self.system();
        let wifi = system.network.is_some_and(|network| network.wifi.is_some());
        let bluetooth = system.bluetooth.is_some();
        let (there, shows) = match key {
            Key::Louder | Key::Quieter | Key::Mute => (system.sound.is_some(), Shows::Volume),
            Key::Brighter | Key::Darker | Key::Brightest | Key::Darkest => {
                (system.brightness.is_some(), Shows::Brightness)
            }
            Key::Microphone => (system.microphone.is_some(), Shows::Microphone),
            Key::LightUp | Key::LightDown | Key::LightNext => {
                (system.keyboard_light.is_some(), Shows::Light)
            }
            Key::Touchpad(on) => (true, Shows::Touchpad(on)),
            Key::Wifi => (wifi, Shows::Wifi),
            Key::Bluetooth => (bluetooth, Shows::Bluetooth),
            Key::Radios => (wifi || bluetooth, Shows::Radios),
            Key::Missed | Key::Power | Key::Box | Key::Project(_) => return None,
        };
        there.then_some(shows)
    }

    /// Whether Wi-Fi and Bluetooth are on, as far as this computer has them.
    pub fn radios(&self) -> [Option<bool>; 2] {
        let system = self.system();
        let wifi = system.network.and_then(|network| network.wifi);
        [
            wifi.map(|wifi| wifi.on),
            system.bluetooth.map(|bluetooth| bluetooth.on),
        ]
    }

    /// The sign and the words for what has no slider: `Microphone off`.
    pub fn said_by_key(&self, shows: Shows) -> Option<Said> {
        let said = |sign, grey, words: &str, on: bool| Said {
            sign,
            grey,
            words: format!("{words} {}", if on { "on" } else { "off" }),
        };
        // As the tray shows them: a radio that is off is grey.
        let wifi = |words, on: bool| said("tray-wifi-3", !on, words, on);
        let bluetooth = |on: bool| said("tray-bluetooth", !on, "Bluetooth", on);
        Some(match (shows, self.radios()) {
            (Shows::Volume | Shows::Brightness | Shows::Light, _) => return None,
            (Shows::Microphone, _) => match self.system().microphone? {
                true => said("tray-microphone", false, "Microphone", true),
                false => said("tray-microphone-off", false, "Microphone", false),
            },
            (Shows::Touchpad(true), _) => said("tray-touchpad", false, "Touchpad", true),
            (Shows::Touchpad(false), _) => said("tray-touchpad-off", false, "Touchpad", false),
            (Shows::Wifi, [on, _]) => wifi("Wi-Fi", on?),
            (Shows::Bluetooth, [_, on]) => bluetooth(on?),
            (Shows::Radios, [Some(one), Some(other)]) if one == other => {
                wifi("Wi-Fi and Bluetooth", one)
            }
            (Shows::Radios, [Some(one), Some(other)]) => Said {
                words: format!("{}, {}", wifi("Wi-Fi", one).words, bluetooth(other).words),
                ..wifi("Wi-Fi", one)
            },
            (Shows::Radios, [Some(on), None]) => wifi("Wi-Fi", on),
            (Shows::Radios, [None, on]) => bluetooth(on?),
        })
    }

    /// Does what is on the key.
    fn key(&mut self, key: Key) -> Vec<Sent> {
        if key == Key::Power {
            // A second press asks nothing new, and answers nothing.
            return match self.asking {
                Some(
                    Asking::Leaving(_)
                    | Asking::Busy(..)
                    | Asking::CantLeave(..)
                    | Asking::Going(_),
                ) => Vec::new(),
                _ => self.act(Act::AskToLeave),
            };
        }
        if key == Key::Box {
            // Nothing takes the place of the question that somebody is about to answer.
            return match self.asking {
                Some(Asking::Going(_)) => Vec::new(),
                _ => self.act(Act::OpenBox),
            };
        }
        if let Key::Project(held) = key {
            self.project_key(held);
            return Vec::new();
        }
        let system = self.system();
        let wish = match key {
            Key::Louder | Key::Quieter => system
                .sound
                .map(|sound| Wish::Volume(sound.beside(key == Key::Louder))),
            Key::Mute => system.sound.map(|sound| Wish::Mute(!sound.muted)),
            Key::Microphone => system.microphone.map(|on| Wish::Microphone(!on)),
            // At the end, there is no next one.
            Key::Brighter | Key::Darker => system
                .brightness
                .and_then(|now| next_brightness(now, key == Key::Brighter))
                .map(Wish::Brightness),
            Key::Brightest => system.brightness.map(|_| Wish::Brightness(100)),
            Key::Darkest => system.brightness.map(|_| Wish::Brightness(DARKEST)),
            Key::LightUp | Key::LightDown => system
                .keyboard_light
                .map(|light| Wish::Light(light.beside(key == Key::LightUp))),
            Key::LightNext => system.keyboard_light.map(|light| Wish::Light(light.next())),
            // Somebody else has done it, or the window does.
            Key::Touchpad(_)
            | Key::Wifi
            | Key::Bluetooth
            | Key::Radios
            | Key::Missed
            | Key::Power
            | Key::Box
            | Key::Project(_) => None,
        };
        match wish {
            // There is no such thing here, or nothing to change.
            None => Vec::new(),
            Some(wish) => self.wish(wish),
        }
    }

    fn wish(&mut self, wish: Wish) -> Vec<Sent> {
        if let Wish::Night(night) = wish {
            if self.system().night == Some(night) {
                return Vec::new();
            }
            if let Some(version) = self.known.status.as_ref().and_then(|s| s.visiting.as_ref()) {
                self.asking = Some(Asking::Visit(wish, plain(&version.message, 100)));
                return Vec::new();
            }
        }
        if wish.is_slid() && self.wishes.iter().any(|(_, other)| other.same(&wish)) {
            self.next.retain(|next| !next.same(&wish));
            self.next.push(wish);
            return Vec::new();
        }
        let order = match &wish {
            Wish::Night(night) => Order::Apply(night_changes(*night)),
            other => Order::System(other.clone()),
        };
        let sent = self.send(order);
        self.wishes.retain(|(_, other)| !other.same(&wish));
        self.wishes.push((sent.ticket, wish));
        vec![sent]
    }

    /// A menu has opened. Some of them get news for it.
    pub fn opened(&mut self, menu: &Menu) -> Vec<Sent> {
        match menu {
            Menu::Start => self.one(Order::ReadApps),
            Menu::Wifi => {
                let wifi = self.system().network.and_then(|network| network.wifi);
                let sent = match wifi {
                    Some(wifi) if wifi.on => self.one(Order::LookForNetworks),
                    _ => Vec::new(),
                };
                let mut networks = self.networks();
                networks.truncate(menu::MOST_LINES);
                let looks = sent.first().map(|sent| sent.ticket);
                self.still = Some(Still {
                    looks: looks.filter(|_| networks.is_empty()),
                    networks,
                });
                sent
            }
            Menu::Item(key) => self.one(Order::Item(key.clone(), ItemUse::MenuOpens)),
            _ => Vec::new(),
        }
    }

    /// A menu has closed.
    pub fn closed(&mut self, menu: &Menu) -> Vec<Sent> {
        if *menu == Menu::Wifi {
            self.still = None;
        }
        if *menu == Menu::Missed {
            self.reading = None;
        }
        Vec::new()
    }

    /// The owner has chosen a line in a menu.
    pub fn choose(&mut self, menu: &Menu, id: &str) -> Vec<Sent> {
        let entries = match menu {
            // The menu has just closed. What was in it may be one of those that are too many now.
            Menu::Wifi => self.wifi(&self.networks()),
            menu => self.menu(menu),
        };
        match Entry::find(&entries, id) {
            // It may have been switched off while the menu was open.
            Some(entry) if entry.enabled => match entry.act.clone() {
                Some(act) => self.act(act),
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The menu that belongs to a control: with the main mouse button, or with the other one. What a click on the clock opens is
    /// [`Menu::Clock`].
    pub fn menu_of(&self, control: &str) -> Option<Menu> {
        Some(match control {
            "taskbar.start" => Menu::Start,
            "tray.wifi" => Menu::Wifi,
            "tray.bluetooth" => Menu::Bluetooth,
            "tray.tailscale" => Menu::Tailscale,
            "tray.printer" => Menu::Printer,
            "tray.builds" => Menu::Builds,
            "tray.volume" => Menu::Volume,
            "tray.night-light" => Menu::Night,
            "tray.layout" => Menu::Layout,
            "tray.battery" => Menu::Battery,
            "tray.awake" => Menu::Awake,
            "tray.sharing" => Menu::Sharing,
            "taskbar.clock" => Menu::AboutClock,
            "taskbar" => Menu::Bar,
            "taskbar.missed" => Menu::Missed,
            _ => {
                if let Some(app) = control.strip_prefix("taskbar.quick.") {
                    Menu::Pin(app.into())
                } else if let Some(shown) = control.strip_prefix("taskbar.pins.") {
                    Menu::Pins(shown.parse().ok()?)
                } else if let Some(shown) = control.strip_prefix("taskbar.more.") {
                    Menu::More(shown.parse().ok()?)
                } else {
                    let items = self.items();
                    let (_, item) = items.iter().find(|(id, _)| id == control)?;
                    Menu::Item(item.key.clone())
                }
            }
        })
    }

    /// The window that this button is for.
    pub fn window_of(&self, control: &str) -> Option<u64> {
        let number: usize = control.strip_prefix("taskbar.window.")?.parse().ok()?;
        self.rows().get(number).map(|row| row.id)
    }

    /// The dialog that asks what the computer should do, while it is open.
    pub fn leaving(&self) -> Option<&Leaving> {
        match &self.asking {
            Some(Asking::Leaving(leaving)) => Some(leaving),
            _ => None,
        }
    }

    /// Whether the box behind `Ctrl+Alt+Del` is open.
    pub fn has_box(&self) -> bool {
        self.asking == Some(Asking::Box)
    }

    /// The dialog that asks for the name of a folder, while it is open.
    pub fn naming(&self) -> Option<&Naming> {
        match &self.asking {
            Some(Asking::Folder(naming)) => Some(naming),
            _ => None,
        }
    }

    /// Everything below **Programs** in the Start menu.
    fn programs(&self) -> programs::Folder {
        programs::arrange(&self.apps, &self.places)
    }

    fn rearrange(&mut self, changes: Vec<Change>) -> Vec<Sent> {
        match changes.is_empty() {
            true => Vec::new(),
            false => self.one(Order::Apply(changes)),
        }
    }

    /// What to ask the owner in a window of its own. Closing that window is [`Act::Dismiss`].
    pub fn question(&self) -> Option<Question> {
        let button = |id, text: &str, act| Button {
            id,
            text: text.into(),
            act,
            default: false,
        };
        let cancel = || Button {
            default: true,
            ..button("alert.cancel", "Cancel", Act::Dismiss)
        };
        let go = |how: How| {
            let id = match how {
                How::Restart => "alert.restart",
                How::ShutDown => "alert.shut-down",
                How::SignOut => "alert.sign-out",
            };
            button(id, how.words(), Act::LeaveAnyway(how))
        };
        let question = |how: How, text: &str, more: Vec<String>, buttons| Question {
            icon: "warning",
            title: how.words().into(),
            text: text.into(),
            more,
            buttons,
        };
        Some(match self.asking.as_ref()? {
            Asking::Leaving(_) | Asking::Folder(_) | Asking::Box => return None,
            Asking::Busy(how, text) => question(
                *how,
                text,
                vec!["Work that it hasn't saved can get lost.".into()],
                vec![
                    Button {
                        text: format!("{} anyway", how.words()),
                        ..go(*how)
                    },
                    cancel(),
                ],
            ),
            Asking::CantLeave(how, text) => question(
                *how,
                text,
                vec![],
                vec![Button {
                    default: true,
                    ..button("alert.ok", "OK", Act::Dismiss)
                }],
            ),
            Asking::Going(how) => Question {
                icon: "shutdown",
                ..question(
                    *how,
                    match how {
                        How::Restart => "Restarting",
                        How::ShutDown => "Shutting down",
                        How::SignOut => "Signing out",
                    },
                    vec!["Saving your settings and closing your programs.".into()],
                    vec![],
                )
            },
            Asking::SignOut => Question {
                icon: "shutdown",
                title: "Sign out".into(),
                text: "Sign out now?".into(),
                more: vec!["This closes all your programs. What isn't saved in them is lost.".into()],
                buttons: vec![
                    Button {
                        default: true,
                        ..button("alert.sign-out", "Sign out", Act::LeaveAnyway(How::SignOut))
                    },
                    button("alert.cancel", "Cancel", Act::Dismiss),
                ],
            },
            Asking::Silent(id) => {
                let window = self.windows.get(*id)?;
                let name = self.apps.of_window(&window.app).name;
                Question {
                    icon: "warning",
                    title: "Not responding".into(),
                    text: format!("{name} isn't responding. End it now?"),
                    more: vec![
                        "What isn't saved there is lost. If you wait, it may still come back."
                            .into(),
                    ],
                    buttons: vec![
                        Button {
                            default: true,
                            ..button("alert.end", "End now", Act::EndSilent)
                        },
                        button("alert.cancel", "Cancel", Act::Dismiss),
                    ],
                }
            }
            Asking::Visit(_, version) => Question {
                icon: "history",
                title: "Keep this version?".into(),
                text: format!("You are looking at an earlier version, “{version}”."),
                more: vec![
                    "To change something here, keep this version first. It becomes the current one, and the newer versions stay in History."
                        .into(),
                ],
                buttons: vec![
                    button("alert.cancel", "Cancel", Act::Dismiss),
                    Button {
                        default: true,
                        ..button("alert.keep-this-version", "Keep this version", Act::KeepVersion)
                    },
                ],
            },
        })
    }
}

fn night_changes(night: Night) -> Vec<Change> {
    let set = |key: &str, value| Change::Set {
        key: format!("night-light.{key}"),
        value,
        computers: doma_profile::Computers::All,
    };
    match night.warmth() {
        None => vec![set("on", json!(false))],
        Some(warmth) => vec![set("on", json!(true)), set("warmth", json!(warmth))],
    }
}

/// How the profile service names files that aren't in any folder.
const LOOSE: &str = "~/";

/// An app has made it, and Explorer doesn't show it until it is asked to.
fn is_hidden(folder: &str) -> bool {
    folder.split('/').any(|part| part.starts_with('.'))
}

/// `Renders, Scratch, files right in Home, .thunderbird (of an app)`. The names of the folders alone, unless two have the
/// same. Few people know the hidden ones, so they come last.
fn folder_names(folders: &[String]) -> String {
    const MOST: usize = 8;
    let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let is_loose = |folder: &&String| *folder == LOOSE;
    let (hidden, own): (Vec<&String>, Vec<&String>) = folders
        .iter()
        .filter(|folder| !is_loose(folder))
        .partition(|folder| is_hidden(folder));
    let named = own.into_iter().chain(folders.iter().filter(is_loose));
    let named: Vec<&String> = named.chain(hidden).collect();
    let mut names: Vec<String> = named
        .iter()
        .take(MOST)
        .map(|folder| {
            if is_loose(folder) {
                return "files right in Home".into();
            }
            let name = last(folder);
            let twice = named.iter().filter(|other| last(other) == name).count() > 1;
            let name = plain(if twice { folder } else { &name }, 60);
            match is_hidden(folder) {
                true => format!("{name} (of an app)"),
                false => name,
            }
        })
        .collect();
    match named.len().saturating_sub(MOST) {
        0 => {}
        1 => names.push("and 1 more folder".into()),
        more => names.push(format!("and {more} more folders")),
    }
    names.join(", ")
}

/// Text from another program on one line, without anything that isn't text, and not endlessly long.
pub fn plain(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()) {
        // These change the direction of the text around them.
        let word: String = word
            .chars()
            .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            .collect();
        if word.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count == most {
                out.push('…');
                return out;
            }
            out.push(c);
            count += 1;
        }
    }
    out
}

/// `a, b and c`.
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn uncapital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default()
}
