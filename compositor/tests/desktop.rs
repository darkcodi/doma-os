//! What the taskbar, Search, the lock screen and the session manager rely on: a place on the desktop, a session that stays
//! covered, the lines of `desktop.sock`, and windows that come back in the next compositor.

mod common;

use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixListener,
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    time::{Duration, Instant},
};

use common::{
    app::{App, Notes, Seen},
    part::{Anchor, Layer, Part, Spot, lock_finished, locked},
    *,
};
use doma_compositor::{
    decor::{Bare, Decor, Dress, Paint},
    options::{Listen, Options},
    seat::LEFT,
    wm::{Frames, WindowId},
};
use doma_desktop::{
    Client, ClientEvent, Command as MenuLine, Commands, LockState, Refusal, Shortcut, Sight,
    ToCompositor, ToProgram, Topic, WindowAction, code,
};
use doma_screens::protocol::Window;
use rustix::{
    io::{FdFlags, fcntl_setfd},
    process::{Pid, Signal, kill_process},
};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::{
    Event as TagEvent, XdgToplevelTagManagerV1,
};

const DISPLAY: &str = "HEADLESS-1";

/// Long enough for a line that shouldn't come to arrive.
const MOMENT: Duration = Duration::from_millis(150);

fn start(displays: &[&str]) -> Session {
    start_with(displays, |_| {})
}

/// A session whose desktop.sock is open, and that takes this test for the session manager.
fn start_with(displays: &[&str], change: impl FnOnce(&mut Options)) -> Session {
    let folder = tempfile::tempdir().unwrap().keep();
    let session = Session::with(displays, |options| {
        options.desktop = Listen::At(folder.join("desktop.sock"));
        change(options);
    });
    session.call(|state| state.desktop.trust(std::process::id()));
    session
}

/// A program of Doma, on its end of desktop.sock.
struct Desk {
    client: Client,
    lines: Vec<ToProgram>,
    gone: bool,
}

impl Desk {
    fn connect(path: &Path, app: &str) -> Desk {
        let client = Client::connect_to(path, app, "test").expect("desktop.sock");
        Desk {
            client,
            lines: Vec::new(),
            gone: false,
        }
    }

    fn of(session: &Session, app: &str) -> Desk {
        let path = session.call(|state| state.desktop.path().expect("a socket").to_owned());
        Desk::connect(&path, app)
    }

    /// Asks for these, and waits for the present state of the last one.
    fn watch(&mut self, what: &[Topic]) {
        self.client.send(&ToCompositor::Watch {
            what: what.to_vec(),
        });
        self.sync();
    }

    /// Whether anything came in time.
    fn read(&mut self, until: Instant) -> bool {
        if self.gone || !readable(&self.client, until) {
            return false;
        }
        for event in self.client.dispatch() {
            match event {
                ClientEvent::Line(line) => self.lines.push(line),
                ClientEvent::Gone => self.gone = true,
            }
        }
        true
    }

    #[track_caller]
    fn until<T>(&mut self, what: &str, look: impl Fn(&ToProgram) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            if let Some(found) = self.lines.iter().find_map(&look) {
                return found;
            }
            if !self.read(deadline) {
                panic!("waited in vain until {what}. Lines: {:#?}", self.lines);
            }
        }
    }

    #[track_caller]
    fn answer(&mut self, request: u64) -> Result<serde_json::Value, Refusal> {
        self.until("there is an answer", |line| match line {
            ToProgram::Done(done) if done.request == request => Some(done.clone().into_result()),
            _ => None,
        })
    }

    /// Everything sent before was read, and all lines about it are here.
    #[track_caller]
    fn sync(&mut self) {
        let request = self
            .client
            .ask(|request| ToCompositor::Commands { request, id: 0 });
        assert_eq!(self.answer(request).unwrap_err().code, code::NOT_FOUND);
    }

    fn take(&mut self) -> Vec<ToProgram> {
        std::mem::take(&mut self.lines)
    }

    /// The lock states that came, in order.
    fn states(&self) -> Vec<LockState> {
        let state = |line: &ToProgram| match line {
            ToProgram::Lock { state } => Some(*state),
            _ => None,
        };
        self.lines.iter().filter_map(state).collect()
    }

    #[track_caller]
    fn until_state(&mut self, wanted: LockState) {
        self.until("the session is in this state", |line| {
            (*line == ToProgram::Lock { state: wanted }).then_some(())
        });
    }

    /// The windows as this program knows them after all lines so far.
    fn windows(&self) -> Vec<Window> {
        let mut known: Vec<Window> = Vec::new();
        for line in &self.lines {
            match line {
                ToProgram::Windows { list } => known = list.clone(),
                ToProgram::WindowChanged { window } => {
                    match known.iter_mut().find(|it| it.id == window.id) {
                        Some(old) => *old = window.clone(),
                        None => known.push(window.clone()),
                    }
                }
                ToProgram::WindowClosed { id } => known.retain(|it| it.id != *id),
                _ => {}
            }
        }
        known
    }

    /// Waits until the window with this title is like that.
    #[track_caller]
    fn until_window(&mut self, title: &str, wanted: impl Fn(&Window) -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !self
            .windows()
            .iter()
            .any(|it| it.title == title && wanted(it))
        {
            assert!(
                self.read(deadline),
                "{title} never got there: {:#?}",
                self.windows()
            );
        }
    }

    #[track_caller]
    fn window(&self, title: &str) -> Window {
        let found = self.windows().into_iter().find(|it| it.title == title);
        found.unwrap_or_else(|| panic!("{title} isn't in {:#?}", self.windows()))
    }
}

/// Calls a window by the key its app has for it, as Doma's apps do.
fn name_window(app: &mut App, title: &str, id: &str, key: &str) {
    let tags: XdgToplevelTagManagerV1 = app.bind();
    app.toplevel(title).set_app_id(id.into());
    tags.set_toplevel_tag(app.toplevel(title), key.into());
    app.roundtrip();
}

impl Dispatch<XdgToplevelTagManagerV1, ()> for Notes {
    fn event(
        _: &mut Self,
        _: &XdgToplevelTagManagerV1,
        _: TagEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

fn pixel(session: &Session, x: i32, y: i32) -> [u8; 4] {
    session
        .picture(DISPLAY)
        .pixel(x as u32, y as u32)
        .expect("on the display")
}

/// Whether a display shows one color and nothing else but the pointer, as it was drawn and as it would be drawn again.
#[track_caller]
fn assert_plain(session: &Session, display: &str, color: [u8; 4]) {
    session.rest();
    let name = display.to_owned();
    let pointer = session.call(move |state| {
        let corner = state.displays.named(&name).unwrap().current_location();
        state.seat.pointer_location() - corner.to_f64()
    });
    let near = |x: u32, y: u32| {
        (f64::from(x) - pointer.x).abs() < 32.0 && (f64::from(y) - pointer.y).abs() < 32.0
    };
    for picture in [session.picture(display), session.panel(display)] {
        for (x, y) in (0..picture.height).flat_map(|y| (0..picture.width).map(move |x| (x, y))) {
            if !near(x, y) {
                assert_eq!(picture.pixel(x, y), Some(color), "{display} at {x}, {y}");
            }
        }
    }
}

fn overlay() -> Spot {
    Spot::new(Layer::Overlay, (200, 100))
}

mod places {
    use super::*;

    #[test]
    fn only_parts_of_the_desktop_see_the_private_protocols() {
        let session = start(&["800x600"]);
        let app = session.app();
        let part = App::connect(&session.shell_socket());
        for private in ["zwlr_layer_shell_v1", "ext_session_lock_manager_v1"] {
            assert!(!app.has_global(private), "{private}");
            assert!(part.has_global(private), "{private}");
        }
        assert!(part.has_global("xdg_wm_base"));
    }

    #[test]
    fn a_bar_lies_over_windows_and_gets_clicks() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("Below", (800, 600), RED);
        session.put("Below", 0, 0);
        let mut bar = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        bar.layer(
            "taskbar",
            Spot::new(Layer::Top, (120, 80)).at(corner),
            GREEN,
        );
        assert_eq!(pixel(&session, 679, 40), RED);
        assert_eq!(pixel(&session, 680, 0), GREEN);
        assert_eq!(pixel(&session, 799, 79), GREEN);
        assert_eq!(pixel(&session, 799, 80), RED);

        app.take();
        session.click(700.0, 10.0);
        let at = (20.0, 10.0);
        bar.until("the click arrives", |bar| {
            bar.saw(&Seen::Button(LEFT, true))
                && bar.saw(&Seen::PointerEnter {
                    on: "taskbar".into(),
                    at,
                })
        });
        app.roundtrip();
        assert!(!app.saw(&Seen::Button(LEFT, true)));

        bar.close_layer("taskbar");
        assert_eq!(pixel(&session, 799, 0), RED);
    }

    #[test]
    fn a_bar_stays_away_from_a_window_that_fills_the_display() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        let mut bar = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        bar.layer(
            "taskbar",
            Spot::new(Layer::Top, (120, 80)).at(corner),
            GREEN,
        );
        app.window("Film", (300, 200), RED);
        app.toplevel("Film").set_fullscreen(None);
        app.roundtrip();
        app.roundtrip();
        assert_eq!(pixel(&session, 799, 0), RED);
        // Its own dialog changes nothing about that, and another window does.
        app.prepare_window("Dialog", (100, 100), BLUE);
        let film = app.toplevel("Film").clone();
        app.toplevel("Dialog").set_parent(Some(&film));
        app.show_window("Dialog");
        assert_eq!(pixel(&session, 400, 300), BLUE);
        assert_eq!(pixel(&session, 799, 0), RED);
        app.window("Other", (100, 100), WHITE);
        assert_eq!(pixel(&session, 799, 0), GREEN);
    }

    /// Closing the lid and opening it again isn't a reason for the taskbar to live elsewhere from then on.
    #[test]
    fn the_taskbar_is_on_the_first_display_and_comes_back_with_it() {
        let session = start(&["800x600", "400x300"]);
        let mut app = session.app();
        app.window("One", (100, 100), RED);
        // Somebody works on the second one.
        session.put("One", 900, 50);
        let mut bar = Part::connect(&session.shell_socket());
        let spot = Spot::new(Layer::Top, (120, 40)).at(Anchor::Top | Anchor::Left);
        bar.layer("taskbar", spot, GREEN);
        let has_bar = |display: &str| session.picture(display).pixel(50, 20) == Some(GREEN);
        assert!(has_bar("HEADLESS-1"));
        // So is a balloon, whose tail points at the tray.
        let corner = Spot::new(Layer::Overlay, (50, 50)).at(Anchor::Bottom | Anchor::Right);
        bar.layer("notifications.1", corner, BLUE);
        assert_eq!(session.picture("HEADLESS-1").pixel(790, 590), Some(BLUE));
        bar.close_layer("notifications.1");

        let all = session.call(|state| state.displays.described());
        let order = |session: &Session| {
            let all = session.call(|state| state.displays.described());
            all.into_iter().map(|one| one.name).collect::<Vec<_>>()
        };
        let set = |bar: &mut Part, displays: Vec<_>| {
            bar.take();
            session.call(move |state| state.set_displays(displays).unwrap());
            bar.until("the taskbar has to go", |bar| {
                bar.saw(&Seen::CloseWindow("taskbar".into()))
            });
            bar.close_layer("taskbar");
            bar.take();
            bar.layer("taskbar", spot, GREEN);
        };
        set(&mut bar, all[1..].to_vec());
        assert!(has_bar("HEADLESS-2"));
        set(&mut bar, all.clone());
        assert_eq!(order(&session), ["HEADLESS-1", "HEADLESS-2"]);
        assert!(has_bar("HEADLESS-1") && !has_bar("HEADLESS-2"));

        // The other one is no business of the taskbar.
        bar.take();
        for displays in [all[..1].to_vec(), all] {
            session.call(move |state| state.set_displays(displays).unwrap());
        }
        bar.roundtrip();
        assert!(!bar.saw(&Seen::CloseWindow("taskbar".into())));
        assert_eq!(session.place("One"), (900, 50, 100, 100));
    }

    #[test]
    fn a_maximized_window_leaves_the_room_that_a_bar_keeps_free() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let id = session.window("One");
        session.call(move |state| state.toggle_maximized(id));
        app.until("it fills the display", |app| app.size("One") == (800, 600));

        let mut bar = Part::connect(&session.shell_socket());
        let edge = Spot {
            keeps_free: 40,
            ..Spot::new(Layer::Top, (0, 40)).at(Anchor::Top | Anchor::Left | Anchor::Right)
        };
        bar.layer("taskbar", edge, GREEN);
        assert_eq!(bar.asked_size("taskbar"), (800, 40));
        app.until("it makes room", |app| app.size("One") == (800, 560));
        assert_eq!(session.place("One"), (0, 40, 800, 560));
        // A bar that crashes takes nothing with it.
        drop(bar);
        app.until("the room is back", |app| app.size("One") == (800, 600));
    }

    #[test]
    fn search_has_the_keyboard_at_once_and_loses_it_to_a_click_elsewhere() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        let mut search = Part::connect(&session.shell_socket());
        search.layer("search", overlay().with_keys(), GREEN);
        search.until("it has the keyboard", |search| {
            search.saw(&Seen::KeyboardEnter("search".into()))
        });
        app.take();
        session.tap(keys::A);
        search.until("it gets the key", |search| {
            search.saw(&Seen::Key(keys::A, true))
        });
        app.roundtrip();
        assert!(!app.saw(&Seen::Key(keys::A, true)));

        session.click(20.0, 20.0);
        search.until("it knows that it should close", |search| {
            search.saw(&Seen::KeyboardLeave("search".into()))
        });
        app.until("the window has the keyboard", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
    }

    /// In the list behind `Super+P`, `Super` is held while the arrow keys go through it.
    #[test]
    fn the_arrows_with_super_are_for_the_part_that_is_in_front() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let mut parts = Part::connect(&session.shell_socket());
        parts.layer("taskbar.projection", overlay().with_keys(), GREEN);
        parts.until("it has the keyboard", |parts| {
            parts.saw(&Seen::KeyboardEnter("taskbar.projection".into()))
        });
        session.input(key_down(keys::SUPER));
        session.tap(keys::DOWN_ARROW);
        parts.until("it gets the key", |parts| {
            parts.saw(&Seen::Key(keys::DOWN_ARROW, true))
        });
        session.input(key_up(keys::SUPER));
        let id = session.window("One");
        let one = session.call(move |state| state.windows.wm.info(id).unwrap());
        assert!(!one.minimized);
    }

    /// Somebody started a slow app and goes on typing in Search.
    #[test]
    fn a_window_that_opens_takes_the_keyboard_from_the_taskbar_and_not_from_search() {
        let session = start(&["800x600"]);
        let mut parts = Part::connect(&session.shell_socket());
        parts.layer("search", overlay().with_keys(), GREEN);
        parts.until("search has the keyboard", |parts| {
            parts.saw(&Seen::KeyboardEnter("search".into()))
        });
        let mut app = session.app();
        app.window("Slow", (300, 200), RED);
        session.tap(keys::B);
        parts.until("search still gets the keys", |parts| {
            parts.saw(&Seen::Key(keys::B, true))
        });
        app.roundtrip();
        assert!(!app.saw(&Seen::Key(keys::B, true)));
        assert!(!parts.saw(&Seen::KeyboardLeave("search".into())));
        parts.hide("search");
        app.until("the new window has the keyboard after search", |app| {
            app.saw(&Seen::KeyboardEnter("Slow".into()))
        });

        let corner = Anchor::Top | Anchor::Right;
        // It is in front of everything while somebody sees a window.
        for (layer, next) in [(Layer::Top, "Next"), (Layer::Overlay, "Last")] {
            let spot = Spot::new(layer, (100, 50)).at(corner).with_keys();
            parts.layer("taskbar", spot, BLUE);
            parts.take();
            session.click(750.0, 10.0);
            parts.until("the click arrives", |parts| {
                parts.saw(&Seen::Button(LEFT, false))
            });
            app.window(next, (300, 200), RED);
            app.until("the new window has the keyboard", |app| {
                app.saw(&Seen::KeyboardEnter(next.into()))
            });
            parts.close_layer("taskbar");
        }
    }

    #[test]
    fn search_can_hide_and_come_back_as_the_same_surface() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let mut search = Part::connect(&session.shell_socket());
        let spot = overlay().with_keys();
        search.layer("search", spot, GREEN);
        app.take();
        search.take();
        search.hide("search");
        app.until("the window has the keyboard again", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
        assert_ne!(pixel(&session, 400, 300), GREEN);
        let configured = |seen: &Seen| matches!(seen, Seen::Window { .. });
        assert_eq!(search.count(configured), 0, "nobody asked for a size");

        search.ask_again("search", spot);
        assert_eq!(search.count(configured), 1);
        search.fill("search", BLUE);
        assert_eq!(pixel(&session, 400, 300), BLUE);
        search.until("it has the keyboard again", |search| {
            search.saw(&Seen::KeyboardEnter("search".into()))
        });
    }

    #[test]
    fn a_bar_takes_the_keyboard_only_after_a_click() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let mut parts = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        parts.layer(
            "taskbar",
            Spot::new(Layer::Top, (100, 50)).at(corner).with_keys(),
            GREEN,
        );
        parts.layer("notifications", Spot::new(Layer::Overlay, (100, 50)), BLUE);
        parts.roundtrip();
        assert_eq!(
            parts.count(|seen| matches!(seen, Seen::KeyboardEnter(_))),
            0
        );
        session.click(750.0, 10.0);
        parts.until("the bar has the keyboard", |parts| {
            parts.saw(&Seen::KeyboardEnter("taskbar".into()))
        });
        session.click(400.0, 300.0);
        parts.roundtrip();
        let entered = |seen: &Seen| *seen == Seen::KeyboardEnter("notifications".into());
        assert_eq!(
            parts.count(entered),
            0,
            "a notification never takes the keyboard"
        );
    }

    #[test]
    fn a_menu_of_a_window_opens_above_the_taskbar_and_not_behind_it() {
        let session = start(&["800x600"]);
        let mut bar = Part::connect(&session.shell_socket());
        let spot = Spot::new(Layer::Top, (0, 40)).at(Anchor::Bottom | Anchor::Left | Anchor::Right);
        let spot = Spot {
            keeps_free: 40,
            ..spot
        };
        bar.layer("taskbar", spot, GREEN);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 100, 300);
        let place = app::Place {
            anchor: (0, 0, 50, 20),
            size: (150, 250),
            reactive: false,
        };
        app.popup("Menu", "One", place, BLUE, None);
        session.rest();
        // Below the button there are 240 left, and above it 300.
        assert_eq!(pixel(&session, 110, 299), BLUE);
        assert_ne!(pixel(&session, 110, 330), BLUE);
    }

    #[test]
    fn a_menu_of_the_taskbar_stays_on_the_display_and_closes_with_a_click_elsewhere() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        let mut bar = Part::connect(&session.shell_socket());
        let corner = Anchor::Bottom | Anchor::Right;
        bar.layer(
            "taskbar",
            Spot::new(Layer::Top, (100, 50)).at(corner).with_keys(),
            GREEN,
        );
        session.click(750.0, 590.0);
        bar.until("the click arrives", |bar| {
            bar.saw(&Seen::Button(LEFT, false))
        });
        let serial = bar.notes.press;
        let place = app::Place {
            anchor: (0, 0, 100, 50),
            size: (150, 200),
            reactive: false,
        };
        bar.menu("menu", "taskbar", place, serial, BLUE);
        // There is no room below the bar and to the right, so it opens above and moves over.
        assert_eq!(pixel(&session, 650, 350), BLUE);
        assert_eq!(pixel(&session, 799, 549), BLUE);
        assert_eq!(pixel(&session, 799, 550), GREEN);
        assert_ne!(pixel(&session, 649, 400), BLUE);
        bar.take();
        session.click(700.0, 400.0);
        bar.until("the menu is clicked", |bar| {
            bar.saw(&Seen::PointerEnter {
                on: "menu".into(),
                at: (50.0, 50.0),
            }) && bar.saw(&Seen::Button(LEFT, true))
        });
        session.click(20.0, 20.0);
        bar.until("the menu closes", |bar| {
            bar.saw(&Seen::PopupDone("menu".into()))
        });
    }

    #[test]
    fn a_menu_of_the_taskbar_lies_over_notifications_and_gives_the_keyboard_back() {
        // It is among them while somebody sees a window.
        for layer in [Layer::Top, Layer::Overlay] {
            menu_over_notifications(layer);
        }
    }

    fn menu_over_notifications(layer: Layer) {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let mut parts = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        parts.layer(
            "taskbar",
            Spot::new(layer, (100, 50)).at(corner).with_keys(),
            GREEN,
        );
        let beside = Spot::new(Layer::Overlay, (300, 200)).at(corner);
        session.click(750.0, 10.0);
        parts.until("the click arrives", |parts| {
            parts.saw(&Seen::Button(LEFT, false))
        });
        let serial = parts.notes.press;
        let place = app::Place {
            anchor: (0, 0, 100, 50),
            size: (150, 200),
            reactive: false,
        };
        parts.menu("menu", "taskbar", place, serial, BLUE);
        parts.layer("notification", beside, WHITE);
        assert_eq!(pixel(&session, 700, 100), BLUE, "the menu is in front");
        assert_eq!(pixel(&session, 550, 100), WHITE);
        app.take();
        parts.close("menu");
        app.until("the window has the keyboard again", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
    }

    #[test]
    fn the_wallpaper_is_the_desktop() {
        let session = start(&["800x600"]);
        let mut desktop = Part::connect(&session.shell_socket());
        let all = Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right;
        desktop.layer(
            "desktop",
            Spot::new(Layer::Background, (0, 0)).at(all).with_keys(),
            BLUE,
        );
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        assert_eq!(pixel(&session, 10, 10), RED);
        assert_eq!(pixel(&session, 700, 500), BLUE);
        let active = |session: &Session| session.call(|state| state.windows.wm.active());
        assert!(active(&session).is_some());
        session.click(700.0, 500.0);
        assert_eq!(active(&session), None);
        desktop.until("the icons have the keyboard", |desktop| {
            desktop.saw(&Seen::KeyboardEnter("desktop".into()))
        });
        session.click(10.0, 10.0);
        assert_eq!(active(&session), Some(session.window("One")));
    }

    pub fn list((x, y): (i32, i32), size: (i32, i32)) -> app::Place {
        app::Place {
            anchor: (x, y, 10, 10),
            size,
            reactive: false,
        }
    }

    /// The wallpaper, a taskbar over all of the lower edge, and a window that leaves the first 100 pixels free.
    fn covered_desktop() -> (Session, Part, App) {
        let session = start(&["800x600"]);
        let mut parts = Part::connect(&session.shell_socket());
        let all = Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right;
        parts.layer(
            "desktop",
            Spot::new(Layer::Background, (0, 0)).at(all).with_keys(),
            BLUE,
        );
        let edge = Anchor::Bottom | Anchor::Left | Anchor::Right;
        parts.layer("taskbar", Spot::new(Layer::Top, (0, 30)).at(edge), WHITE);
        let mut app = session.app();
        app.window("Large", (700, 540), RED);
        session.put("Large", 100, 20);
        (session, parts, app)
    }

    #[test]
    fn a_menu_of_the_desktop_lies_over_the_windows_and_the_taskbar() {
        let (session, mut parts, mut app) = covered_desktop();
        // Near the lower edge, so that it reaches over both.
        session.click(20.0, 500.0);
        parts.until("the click arrives", |parts| {
            parts.saw(&Seen::Button(LEFT, false))
        });
        let serial = parts.notes.press;
        parts.menu(
            "menu",
            "desktop",
            list((50, 390), (200, 200)),
            serial,
            GREEN,
        );
        for (x, y) in [(70, 450), (200, 450), (200, 590)] {
            assert_eq!(pixel(&session, x, y), GREEN, "{x}, {y}");
        }
        assert_eq!(pixel(&session, 400, 450), RED);
        assert_eq!(pixel(&session, 400, 590), WHITE);

        app.take();
        parts.take();
        session.click(200.0, 450.0);
        parts.until("the menu is clicked", |parts| {
            parts.saw(&Seen::Button(LEFT, false))
        });
        let entered = parts.last(|seen| match seen {
            Seen::PointerEnter { on, .. } => Some(on.clone()),
            _ => None,
        });
        assert_eq!(entered.as_deref(), Some("menu"));
        app.roundtrip();
        assert!(!app.saw(&Seen::Button(LEFT, true)));

        session.click(400.0, 300.0);
        parts.until("the menu closes", |parts| {
            parts.saw(&Seen::PopupDone("menu".into()))
        });
        app.until("the window is clicked", |app| {
            app.saw(&Seen::Button(LEFT, true))
        });
    }

    #[test]
    fn a_tooltip_of_a_window_further_back_lies_over_the_one_in_front() {
        let (session, _parts, mut front) = covered_desktop();
        let mut back = session.app();
        back.window("Back", (300, 200), GREEN);
        session.put("Back", 0, 370);
        front.window("Front", (400, 500), RED);
        session.put("Front", 200, 30);
        // Over the window in front and the taskbar.
        back.popup("Tip", "Back", list((150, 180), (200, 40)), BLUE, None);
        for (x, y) in [(170, 565), (300, 565), (300, 590)] {
            assert_eq!(pixel(&session, x, y), BLUE, "{x}, {y}");
        }
        assert_eq!(pixel(&session, 250, 450), RED, "the window stays behind");
        back.take();
        session.input(motion(300.0, 565.0));
        back.until("the tooltip has the pointer", |back| {
            back.last(|seen| match seen {
                Seen::PointerEnter { on, .. } => Some(on == "Tip"),
                _ => None,
            }) == Some(true)
        });

        // A film isn't disturbed by what is behind it.
        front.toplevel("Front").set_fullscreen(None);
        front.roundtrip();
        front.roundtrip();
        assert_eq!(pixel(&session, 300, 565), RED);
    }

    /// Or an app could paint its own words over it.
    #[test]
    fn nothing_that_an_app_opens_covers_a_question_of_doma() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        let mut doma = Part::connect(&session.shell_socket());
        doma.prepare_window("confirm", (300, 200), WHITE);
        doma.toplevel("confirm").set_app_id("confirm".into());
        doma.show_window("confirm");
        session.put("confirm", 100, 50);
        app.popup("Trick", "One", list((50, 60), (200, 100)), BLUE, None);
        assert_eq!(pixel(&session, 80, 100), BLUE);
        assert_eq!(pixel(&session, 200, 100), WHITE);
        doma.take();
        session.click(200.0, 100.0);
        doma.until("the question gets the click", |doma| {
            doma.saw(&Seen::Button(LEFT, true))
        });
    }

    #[test]
    fn what_is_open_reaches_over_the_windows_of_the_next_display_and_never_over_the_lock_screen() {
        let session = start(&["400x300", "400x300"]);
        let mut app = session.app();
        app.window("One", (200, 100), RED);
        session.put("One", 180, 50);
        app.popup("List", "One", list((100, 20), (100, 100)), BLUE, None);
        app.window("Two", (300, 200), GREEN);
        session.put("Two", 401, 20);
        assert_eq!(pixel(&session, 350, 100), BLUE);
        // The list stays, and its window goes on.
        session.put("One", 250, 50);
        app.window("Three", (100, 200), WHITE);
        session.put("Three", 300, 20);
        session.rest();
        assert_eq!(pixel(&session, 380, 100), BLUE);
        assert_eq!(
            session.picture("HEADLESS-2").pixel(20, 100),
            Some(BLUE),
            "above the window there"
        );
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_plain(&session, "HEADLESS-1", WHITE);
        assert_plain(&session, "HEADLESS-2", WHITE);
    }

    #[test]
    fn a_part_opens_on_the_display_that_is_in_use_or_the_one_it_asks_for() {
        let session = start(&["800x600", "400x300"]);
        let mut app = session.app();
        app.window("One", (100, 100), RED);
        session.put("One", 900, 50);
        let mut parts = Part::connect(&session.shell_socket());
        parts.layer("search", overlay(), GREEN);
        let middle = |display: &str| session.picture(display).pixel(200, 150);
        assert_eq!(middle("HEADLESS-2"), Some(GREEN));
        parts.layer("first", overlay().on(0), BLUE);
        assert_eq!(session.picture("HEADLESS-1").pixel(400, 300), Some(BLUE));

        // Its display is unplugged.
        parts.take();
        session.call(|state| {
            let mut displays = state.displays.described();
            displays.pop();
            state.set_displays(displays).unwrap();
        });
        parts.until("the part has to close", |parts| {
            parts.saw(&Seen::CloseWindow("search".into()))
        });
        assert!(!parts.saw(&Seen::CloseWindow("first".into())));
        // The one that it still knows is gone, and another one won't do.
        parts.prepare_layer("late", overlay().on(1));
        assert!(parts.saw(&Seen::CloseWindow("late".into())));
    }
}

/// `doma-ask` opens the way to files and to the internet, so an app would gain from covering it or from answering it.
mod ask {
    use super::{places::list, *};

    fn ask() -> Spot {
        Spot::new(Layer::Overlay, (300, 200)).with_all_keys()
    }

    /// What is left of a color behind a question.
    fn in_the_dark(color: [u8; 4], seen: [u8; 4]) -> bool {
        (0..3).all(|part| {
            let left = f32::from(color[part]) * 0.6;
            (left - f32::from(seen[part])).abs() <= 2.0
        })
    }

    #[test]
    fn nothing_covers_it_and_everything_else_goes_dark() {
        let session = start(&["800x600", "400x300"]);
        let mut app = session.app();
        let mut doma = Part::connect(&session.shell_socket());
        let bottom = Spot {
            keeps_free: 30,
            ..Spot::new(Layer::Top, (0, 30)).at(Anchor::Bottom | Anchor::Left | Anchor::Right)
        };
        doma.layer("taskbar", bottom, GREEN);
        app.window("Far", (100, 100), RED);
        session.put("Far", 900, 20);
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        // Its own picture for the pointer can be as large as it likes, and hangs over the middle.
        session.input(motion(150.0, 100.0));
        app.until("it has the pointer", |app| {
            app.count(|seen| matches!(seen, Seen::PointerEnter { .. })) > 0
        });
        app.set_cursor((600, 500), (0, 0), BLUE);
        session.rest();
        assert_eq!(pixel(&session, 200, 150), RED);
        app.popup("Trick", "One", list((150, 180), (500, 300)), BLUE, None);
        assert_eq!(pixel(&session, 400, 300), BLUE);

        doma.layer("ask", ask(), WHITE);
        session.rest();
        for (x, y) in [(260, 210), (400, 300), (540, 380)] {
            assert_eq!(pixel(&session, x, y), WHITE, "{x}, {y}");
            let panel = session.panel("HEADLESS-1").pixel(x as u32, y as u32);
            assert_eq!(panel, Some(WHITE), "also with the pointer: {x}, {y}");
        }
        assert!(in_the_dark(RED, pixel(&session, 20, 20)), "the window");
        assert!(in_the_dark(BLUE, pixel(&session, 200, 300)), "its list");
        assert!(in_the_dark(GREEN, pixel(&session, 400, 590)), "the taskbar");
        let far = session.picture("HEADLESS-2").pixel(150, 60).unwrap();
        assert!(in_the_dark(RED, far), "the other display: {far:?}");

        // A list that opens now is behind it, and so is a window that fills the display.
        app.popup("Late", "One", list((100, 150), (500, 300)), BLUE, None);
        assert_eq!(pixel(&session, 400, 300), WHITE);
        app.toplevel("One").set_fullscreen(None);
        app.roundtrip();
        app.roundtrip();
        assert_eq!(pixel(&session, 400, 300), WHITE);

        doma.close_layer("ask");
        assert_eq!(pixel(&session, 20, 20), RED, "and then it is light again");
    }

    #[test]
    fn what_is_dragged_goes_behind_it() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (200, 200), RED);
        session.put("One", 50, 50);
        session.inputs([motion(60.0, 60.0), press(LEFT)]);
        app.until("the press arrives", |app| {
            app.saw(&Seen::Button(LEFT, true))
        });
        app.drag("One", "a file", Some(((600, 500), BLUE)));
        session.rest();
        assert_eq!(pixel(&session, 400, 300), BLUE);
        let mut doma = Part::connect(&session.shell_socket());
        doma.layer("ask", ask(), WHITE);
        assert_eq!(pixel(&session, 400, 300), WHITE);
        session.input(release(LEFT));
    }

    #[test]
    fn it_gets_every_key_and_nobody_else_a_click() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        session.click(100.0, 100.0);
        app.until("the click arrives", |app| {
            app.saw(&Seen::Button(LEFT, false))
        });
        // A menu keeps the keyboard, whatever else opens.
        let press = app.notes.press;
        app.popup("Menu", "One", list((20, 20), (100, 100)), BLUE, Some(press));
        app.roundtrip();
        let mut doma = Part::connect(&session.shell_socket());
        doma.layer("ask", ask(), WHITE);
        doma.until("it has the keyboard", |doma| {
            doma.saw(&Seen::KeyboardEnter("ask".into()))
        });
        app.roundtrip();
        app.take();
        session.click(100.0, 100.0);
        session.click(700.0, 550.0);
        session.tap(keys::A);
        doma.until("it gets the key", |doma| {
            doma.saw(&Seen::Key(keys::A, true))
        });
        app.roundtrip();
        assert_eq!(app.count(|seen| matches!(seen, Seen::Button(..))), 0);
        assert_eq!(app.count(|seen| matches!(seen, Seen::Key(..))), 0);
        session.click(400.0, 300.0);
        doma.until("and the click", |doma| doma.saw(&Seen::Button(LEFT, true)));

        // A window that opens doesn't take the keyboard, and the one that was active is active again afterwards.
        doma.close_layer("ask");
        app.until("the window has the keyboard again", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
    }

    /// Somebody holds a button in the app when the question comes, for example in a game. The app then opens a menu, which would have every
    /// key.
    #[test]
    fn a_menu_that_opens_later_doesnt_take_the_keyboard_from_it() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        session.inputs([motion(100.0, 100.0), press(LEFT)]);
        app.until("the press arrives", |app| {
            app.saw(&Seen::Button(LEFT, true))
        });
        let mut doma = Part::connect(&session.shell_socket());
        doma.layer("ask", ask(), WHITE);
        doma.until("it has the keyboard", |doma| {
            doma.saw(&Seen::KeyboardEnter("ask".into()))
        });
        let press = app.notes.press;
        app.popup("Menu", "One", list((20, 20), (100, 100)), BLUE, Some(press));
        app.roundtrip();
        app.take();
        doma.take();
        session.tap(keys::A);
        doma.until("it gets the key", |doma| {
            doma.saw(&Seen::Key(keys::A, true))
        });
        session.input(release(LEFT));
        session.click(400.0, 300.0);
        doma.until("and the click", |doma| doma.saw(&Seen::Button(LEFT, true)));
        app.roundtrip();
        assert_eq!(app.count(|seen| matches!(seen, Seen::Key(..))), 0);
    }

    #[test]
    fn it_waits_behind_the_lock_screen() {
        let session = start(&["800x600"]);
        let mut doma = Part::connect(&session.shell_socket());
        doma.layer("ask", ask(), WHITE);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, BLUE);
        assert_plain(&session, "HEADLESS-1", BLUE);
        doma.roundtrip();
        doma.take();
        session.tap(keys::A);
        doma.roundtrip();
        assert!(!doma.saw(&Seen::Key(keys::A, true)));
    }
}

/// The list at a field of Firefox. It never has the keyboard, and what is chosen in it gives a password away.
mod keys_list {
    use super::*;
    use doma_desktop::ListKey;

    /// In the corner at the top left.
    fn list() -> Spot {
        Spot {
            keeps_free: -1,
            ..Spot::new(Layer::Overlay, (200, 100)).at(Anchor::Top | Anchor::Left)
        }
    }

    /// Firefox with a field that somebody works in, the list there, and the program behind the list.
    fn opened() -> (Session, App, Part, Desk) {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("Firefox", (500, 400), RED);
        session.put("Firefox", 0, 0);
        session.click(400.0, 300.0);
        app.until("the click arrives", |app| {
            app.saw(&Seen::Button(LEFT, false))
        });
        let desk = Desk::of(&session, "keys-desk");
        let mut part = Part::connect(&session.shell_socket());
        part.layer("keys-list", list(), WHITE);
        session.rest();
        app.take();
        (session, app, part, desk)
    }

    fn heard(desk: &mut Desk) -> Vec<ListKey> {
        desk.sync();
        let keys = desk.lines.iter().filter_map(|line| match line {
            ToProgram::ListKey { key } => Some(*key),
            _ => None,
        });
        let keys = keys.collect();
        desk.lines.clear();
        keys
    }

    fn typed(app: &mut App) -> Vec<u32> {
        app.roundtrip();
        let keys = app.take().into_iter().filter_map(|seen| match seen {
            Seen::Key(key, true) => Some(key),
            _ => None,
        });
        keys.collect()
    }

    #[test]
    fn it_gets_the_arrows_and_the_field_keeps_the_keyboard() {
        let (session, mut app, _part, mut desk) = opened();
        for key in [keys::DOWN_ARROW, keys::UP_ARROW, keys::RETURN, keys::ESC] {
            session.tap(key);
        }
        assert_eq!(
            heard(&mut desk),
            [ListKey::Down, ListKey::Up, ListKey::Enter, ListKey::Escape]
        );
        assert_eq!(typed(&mut app), [0_u32; 0], "Firefox hears nothing of it");
        assert_eq!(pixel(&session, 100, 50), WHITE);
    }

    #[test]
    fn whoever_goes_on_typing_has_all_keys_again() {
        let (session, mut app, _part, mut desk) = opened();
        session.tap(keys::A);
        session.tap(keys::RETURN);
        session.tap(keys::DOWN_ARROW);
        assert_eq!(heard(&mut desk), [ListKey::Away]);
        assert_eq!(typed(&mut app), [keys::A, keys::RETURN, keys::DOWN_ARROW]);
    }

    #[test]
    fn a_shortcut_with_an_arrow_isnt_for_it() {
        let (session, mut app, _part, mut desk) = opened();
        session.inputs([key_down(keys::SHIFT)]);
        session.tap(keys::DOWN_ARROW);
        session.inputs([key_up(keys::SHIFT)]);
        assert_eq!(heard(&mut desk), [ListKey::Away]);
        assert!(typed(&mut app).contains(&keys::DOWN_ARROW));
    }

    #[test]
    fn a_click_beside_it_and_another_window_end_it() {
        let (session, mut app, _part, mut desk) = opened();
        // On the list itself, it goes on.
        session.click(100.0, 50.0);
        assert_eq!(heard(&mut desk), []);
        session.click(400.0, 300.0);
        assert_eq!(heard(&mut desk), [ListKey::Away]);
        drop((session, app));

        let (session, app2, _part, mut desk) = opened();
        app = app2;
        app.window("Other", (100, 100), GREEN);
        session.rest();
        assert_eq!(heard(&mut desk), [ListKey::Away]);
    }

    /// `/dev/uinput`
    #[test]
    fn a_keyboard_that_a_program_has_made_chooses_nothing() {
        let (session, mut app, _part, mut desk) = opened();
        session.call(|state| state.next_key_is_by_program(true));
        session.tap(keys::RETURN);
        assert_eq!(heard(&mut desk), []);
        assert_eq!(typed(&mut app), [keys::RETURN]);
        session.call(|state| state.next_key_is_by_program(false));
        session.tap(keys::RETURN);
        assert_eq!(heard(&mut desk), [ListKey::Enter]);
    }

    /// The window about a passkey is an ordinary one, and Enter in it signs somebody in at a website.
    #[test]
    fn a_keyboard_that_a_program_has_made_answers_no_question_about_a_passkey() {
        let session = start(&["800x600"]);
        let mut part = App::connect(&session.shell_socket());
        part.window("keys-desk", (400, 200), WHITE);
        session.rest();
        part.take();
        session.call(|state| state.next_key_is_by_program(true));
        session.tap(keys::RETURN);
        assert_eq!(typed(&mut part), [0_u32; 0]);
        session.call(|state| state.next_key_is_by_program(false));
        session.tap(keys::RETURN);
        assert_eq!(typed(&mut part), [keys::RETURN]);
        // Tools that give keys another meaning go on working everywhere else, also in a program that only calls itself that.
        let mut other = session.app();
        other.window("keys-desk", (300, 200), RED);
        session.rest();
        other.take();
        session.call(|state| state.next_key_is_by_program(true));
        session.tap(keys::RETURN);
        assert_eq!(typed(&mut other), [keys::RETURN]);
    }

    #[test]
    fn it_can_ask_what_is_in_front() {
        let (session, _app, _part, mut desk) = opened();
        session.input(motion(123.0, 45.0));
        let request = desk.client.ask(|request| ToCompositor::Front { request });
        let front: doma_desktop::Front =
            serde_json::from_value(desk.answer(request).unwrap()).unwrap();
        let window = front.window.unwrap();
        assert_eq!((window.title.as_str(), window.active), ("Firefox", true));
        assert_eq!(window.pid, Some(std::process::id()));
        assert_eq!((front.pointer, front.scale), ((123.0, 45.0), 1.0));
        assert_eq!((front.display.width, front.display.height), (800.0, 600.0));
    }
}

mod nobody {
    use super::{
        lock::{busy, covered},
        *,
    };
    use LockState::*;
    use doma_compositor::away::Times;
    use doma_compositor::seat::Input;
    use smithay::backend::input::InputTime;
    use wayland_protocols::wp::idle_inhibit::zv1::client::{
        zwp_idle_inhibit_manager_v1::{self, ZwpIdleInhibitManagerV1},
        zwp_idle_inhibitor_v1::{self, ZwpIdleInhibitorV1},
    };

    impl Dispatch<ZwpIdleInhibitManagerV1, ()> for Notes {
        fn event(
            _: &mut Self,
            _: &ZwpIdleInhibitManagerV1,
            _: zwp_idle_inhibit_manager_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ZwpIdleInhibitorV1, ()> for Notes {
        fn event(
            _: &mut Self,
            _: &ZwpIdleInhibitorV1,
            _: zwp_idle_inhibitor_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    fn minutes(minutes: u64) -> Duration {
        Duration::from_secs(60 * minutes)
    }

    /// Minutes, and 0 for never: the picture, the password, displays off, sleep.
    fn set(session: &Session, order: [u64; 4]) {
        let [picture, password, displays_off, sleep] =
            order.map(|time| (time > 0).then(|| minutes(time)));
        session.call(move |state| {
            state.set_away_times(Times {
                picture,
                password,
                displays_off,
                sleep,
            });
        });
    }

    /// Nobody touches anything for so long.
    fn pass(session: &Session, time: u64) {
        session.call(move |state| state.pass_time(minutes(time)));
    }

    fn off(session: &Session) -> bool {
        session.call(|state| state.displays_are_off())
    }

    /// A session with these times, what its session manager hears, and what an app hears.
    fn alone(order: [u64; 4]) -> (Session, App, Desk) {
        let (session, mut app, _) = busy(|_| {});
        set(&session, order);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock, Topic::Away, Topic::Shortcuts]);
        app.roundtrip();
        app.take();
        (session, app, desk)
    }

    /// Keys, clicks and the pointer. Nothing of that may reach an app.
    fn was_touched(app: &mut App) -> bool {
        app.roundtrip();
        app.count(|seen| matches!(seen, Seen::Key(_, true) | Seen::Button(_, true))) > 0
    }

    fn last_state(desk: &mut Desk) -> LockState {
        desk.sync();
        desk.states().last().copied().expect("it watches the lock")
    }

    fn sleeps(desk: &mut Desk) -> usize {
        desk.sync();
        let sleep = |line: &&ToProgram| matches!(line, ToProgram::Sleep);
        desk.lines.iter().filter(sleep).count()
    }

    /// Whether the lid is closed, and whether nobody sees anything because of that, as the session manager heard it.
    fn lids(desk: &mut Desk) -> Vec<(bool, bool)> {
        desk.sync();
        let lid = |line: &ToProgram| match line {
            ToProgram::Lid { closed, alone } => Some((*closed, *alone)),
            _ => None,
        };
        desk.lines.iter().filter_map(lid).collect()
    }

    #[test]
    fn a_closed_lid_switches_the_displays_off_unless_another_one_is_there() {
        let (session, mut app, mut desk) = alone([0, 0, 0, 0]);
        desk.watch(&[Topic::Lid]);
        // Every compositor that watches it says so, also on a computer without a lid.
        assert_eq!(lids(&mut desk), [(false, false)]);
        session.call(|state| state.lid_is(true, false));
        assert!(!off(&session), "a display shows something");
        // That one goes.
        session.call(|state| state.lid_is(true, true));
        assert!(off(&session));
        assert!(!covered(&session));
        // The same once more isn't news.
        session.call(|state| state.lid_is(true, true));
        session.call(|state| state.lid_is(false, false));
        assert!(!off(&session));
        assert_eq!(
            lids(&mut desk),
            [(false, false), (true, false), (true, true), (false, false)]
        );
        // Some lids never say that they are open again.
        session.call(|state| state.lid_is(true, true));
        session.tap(keys::B);
        assert!(!off(&session));
        assert!(!was_touched(&mut app));

        // Nobody but the session manager hears of it.
        session.call(|state| state.desktop.trust(std::os::unix::process::parent_id()));
        let mut other = Desk::of(&session, "tasks");
        other.watch(&[Topic::Lid]);
        assert_eq!(lids(&mut other), []);
    }

    /// Small sounds stay out of a film.
    #[test]
    fn the_session_hears_whether_somebody_looks_at_a_film() {
        let (session, _app, mut desk) = alone([0, 0, 0, 0]);
        let films = |desk: &mut Desk| -> Vec<bool> {
            desk.sync();
            let film = |line: &ToProgram| match line {
                ToProgram::FullScreen { on } => Some(*on),
                _ => None,
            };
            desk.lines.iter().filter_map(film).collect()
        };
        desk.watch(&[Topic::FullScreen]);
        assert_eq!(films(&mut desk), [false]);
        session.call(|state| {
            let id = state.windows.wm.active().unwrap();
            state.windows.wm.set_fullscreen(id, true, None);
            state.windows_changed();
        });
        assert_eq!(films(&mut desk), [false, true]);
        // Nobody sees it any more.
        session.call(|state| {
            let id = state.windows.wm.active().unwrap();
            state.windows.wm.minimize(id);
            state.windows_changed();
        });
        assert_eq!(films(&mut desk), [false, true, false]);
    }

    /// The lock screen asks what to do, but only if that is what the owner wants.
    #[test]
    fn behind_the_lock_screen_the_power_button_does_what_the_owner_wants() {
        const POWER: u32 = 116;
        const MOON: u32 = 142;
        let (session, _app, mut desk) = alone([0, 0, 0, 0]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        let request = desk.client.ask(|request| ToCompositor::Lock { request });
        desk.answer(request).unwrap();
        assert_eq!(last_state(&mut desk), Locked);
        let pressed = |desk: &mut Desk, always: bool| {
            let one = |keys: &str, always| Shortcut {
                id: keys.into(),
                keys: keys.into(),
                locks: false,
                always,
            };
            let list = vec![one("XF86PowerOff", always), one("XF86Sleep", false)];
            desk.client.send(&ToCompositor::SetShortcuts { list });
            desk.sync();
            desk.lines.clear();
            session.tap(POWER);
            session.tap(MOON);
            desk.sync();
            let id = |line: &ToProgram| match line {
                ToProgram::Shortcut { id } => Some(id.clone()),
                _ => None,
            };
            desk.lines.iter().filter_map(id).collect::<Vec<_>>()
        };
        assert_eq!(pressed(&mut desk, false), ["XF86Sleep"]);
        assert_eq!(pressed(&mut desk, true), ["XF86PowerOff", "XF86Sleep"]);
    }

    #[test]
    fn everything_happens_in_turn_and_locked_it_stays() {
        let (session, mut app, mut desk) = alone([5, 10, 15, 30]);
        pass(&session, 4);
        assert!(!covered(&session));
        pass(&session, 1);
        assert!(covered(&session));
        assert_eq!(last_state(&mut desk), Picture);
        // Without any program, the picture is the plain desktop.
        assert_plain(&session, "HEADLESS-1", DESK);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_eq!(last_state(&mut desk), Picture, "a picture locks nothing");
        assert_plain(&session, "HEADLESS-2", WHITE);
        pass(&session, 5);
        // The one that draws the picture is the lock screen from now on, and nothing had to be asked of it.
        assert_eq!(last_state(&mut desk), Locked);
        assert_plain(&session, "HEADLESS-1", WHITE);
        assert!(!off(&session));
        pass(&session, 5);
        assert!(off(&session));
        assert_plain_panel(&session, BLACK);
        assert_eq!(sleeps(&mut desk), 0);
        pass(&session, 15);
        assert_eq!(sleeps(&mut desk), 1);
        // It doesn't fall asleep: something refuses. It is asked a few times more, each time after twice as long, and then
        // never again. Nobody sees anything of that.
        pass(&session, 30);
        assert_eq!(sleeps(&mut desk), 2);
        pass(&session, 1000);
        assert_eq!(sleeps(&mut desk), 4);
        pass(&session, 100_000);
        assert_eq!(sleeps(&mut desk), 4);
        assert!(off(&session));
        assert_eq!(last_state(&mut desk), Locked);

        // Somebody comes back. The first key only switches the displays on.
        session.tap(keys::A);
        assert!(!off(&session));
        assert!(covered(&session));
        assert_eq!(last_state(&mut desk), Locked);
        assert_plain(&session, "HEADLESS-1", WHITE);
        lock.roundtrip();
        assert!(!lock.saw(&Seen::Key(keys::A, true)));
        session.tap(keys::B);
        lock.until("the next one is typed", |lock| {
            lock.saw(&Seen::Key(keys::B, true))
        });
        lock.unlock();
        assert!(!covered(&session));
        assert!(!was_touched(&mut app));
    }

    fn assert_plain_panel(session: &Session, color: [u8; 4]) {
        for display in ["HEADLESS-1", "HEADLESS-2"] {
            let panel = session.panel(display);
            assert_eq!(panel.pixel(100, 100), Some(color), "{display}");
        }
    }

    #[test]
    fn a_touch_takes_the_picture_away_and_does_nothing_else() {
        let (session, mut app, mut desk) = alone([5, 10, 15, 30]);
        type Touch = fn() -> Vec<Input>;
        let touches: [Touch; 4] = [
            || vec![key_down(keys::A), key_up(keys::A)],
            || vec![press(LEFT), release(LEFT)],
            || vec![motion(60.0, 60.0)],
            || vec![finger_down(1, 50.0, 50.0), finger_up(1)],
        ];
        for touch in touches {
            let mut lock = Part::connect(&session.shell_socket());
            pass(&session, 7);
            lock.lock_and_cover(2, WHITE);
            assert!(covered(&session));
            session.inputs(touch());
            assert!(!covered(&session));
            assert_eq!(last_state(&mut desk), Open);
            lock.until("the lock screen hears that it is over", |lock| {
                lock.saw(&lock_finished())
            });
            assert!(!was_touched(&mut app));
            // The minutes count from here.
            pass(&session, 4);
            assert!(!covered(&session));
            session.input(motion(70.0, 70.0));
        }
        session.click(50.0, 50.0);
        assert!(was_touched(&mut app), "and then everything is as before");
    }

    #[test]
    fn a_tap_on_super_that_ends_the_picture_opens_no_menu() {
        let (session, _app, mut desk) = alone([5, 0, 0, 0]);
        desk.watch(&[Topic::Super]);
        pass(&session, 5);
        session.tap(keys::SUPER);
        desk.sync();
        assert!(!covered(&session));
        assert!(!desk.lines.contains(&ToProgram::Super));
        session.tap(keys::SUPER);
        desk.sync();
        assert!(desk.lines.contains(&ToProgram::Super));
    }

    /// The timer hasn't rung yet, because the computer is busy. Nobody gets in because of that.
    #[test]
    fn a_key_in_the_moment_of_locking_comes_too_late() {
        let (session, mut app, mut desk) = alone([5, 10, 0, 0]);
        pass(&session, 6);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        session.call(|state| {
            state.pass_time_unnoticed(Duration::from_secs(4 * 60));
            state.input(key_down(keys::A));
            state.input(key_up(keys::A));
        });
        assert!(covered(&session));
        assert_eq!(last_state(&mut desk), Locked);
        // It is a letter of the password.
        lock.until("the lock screen gets the key", |lock| {
            lock.saw(&Seen::Key(keys::A, true))
        });
        assert!(!was_touched(&mut app));
        // The same without a picture before.
        let (session, mut app, mut desk) = alone([0, 10, 0, 0]);
        session.call(|state| {
            state.pass_time_unnoticed(Duration::from_secs(10 * 60));
            state.input(key_down(keys::A));
            state.input(key_up(keys::A));
        });
        assert_eq!(last_state(&mut desk), Covered);
        assert!(!was_touched(&mut app));
    }

    #[test]
    fn what_is_typed_before_the_lock_screen_is_there_waits_for_it() {
        let (session, mut app, mut desk) = alone([0, 10, 0, 0]);
        pass(&session, 10);
        session.inputs([key_down(keys::SHIFT), key_down(keys::A)]);
        session.inputs([key_up(keys::A), key_up(keys::SHIFT), key_down(keys::B)]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.until("nothing is lost", |lock| {
            lock.saw(&Seen::Key(keys::B, true))
        });
        let typed: Vec<Seen> = lock
            .take()
            .into_iter()
            .filter(|seen| matches!(seen, Seen::Key(_, true)))
            .collect();
        let pressed = |key| Seen::Key(key, true);
        assert_eq!(
            typed,
            [pressed(keys::SHIFT), pressed(keys::A), pressed(keys::B)]
        );
        session.input(key_up(keys::B));
        lock.unlock();
        assert_eq!(last_state(&mut desk), Open);
        assert!(!was_touched(&mut app));
    }

    /// All in one moment, as on a computer that is busy.
    #[test]
    fn what_follows_the_shortcut_for_locking_is_part_of_the_password() {
        let (session, mut app, mut desk) = alone([0, 0, 0, 0]);
        desk.client.send(&ToCompositor::SetShortcuts {
            list: vec![Shortcut {
                id: "Super+B".into(),
                keys: "Super+B".into(),
                locks: true,
                always: false,
            }],
        });
        desk.sync();
        session.call(|state| {
            for (key, pressed) in [
                (keys::SUPER, true),
                (keys::B, true),
                (keys::B, false),
                (keys::SUPER, false),
                (keys::A, true),
                (keys::A, false),
            ] {
                state.input(if pressed { key_down(key) } else { key_up(key) });
            }
        });
        desk.sync();
        assert_eq!(last_state(&mut desk), Covered);
        assert!(desk.lines.contains(&ToProgram::Shortcut {
            id: "Super+B".into()
        }));
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.until("the letter is there", |lock| {
            lock.saw(&Seen::Key(keys::A, true))
        });
        app.roundtrip();
        assert_eq!(app.count(|seen| *seen == Seen::Key(keys::A, true)), 0);
        assert_eq!(app.count(|seen| *seen == Seen::Key(keys::B, true)), 0);
    }

    /// Whenever the program that draws the picture dies, the session is covered, and a password is asked for if it is time.
    #[test]
    fn a_crash_of_the_picture_never_opens_the_session() {
        // While no password is needed yet.
        let (session, _app, mut desk) = alone([5, 10, 15, 0]);
        pass(&session, 5);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        drop(lock);
        assert_plain(&session, "HEADLESS-1", DESK);
        assert_eq!(last_state(&mut desk), Picture);
        // Without it, the password is needed at the same time.
        pass(&session, 5);
        assert_eq!(last_state(&mut desk), Covered);
        session.input(motion(60.0, 60.0));
        session.tap(keys::A);
        assert!(covered(&session));
        assert_plain(&session, "HEADLESS-1", DESK);

        // After the password is needed.
        let (session, _app, mut desk) = alone([5, 10, 15, 0]);
        pass(&session, 5);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        pass(&session, 5);
        drop(lock);
        desk.until_state(Abandoned);
        session.input(motion(60.0, 60.0));
        assert!(covered(&session));

        // While the displays are off.
        let (session, _app, mut desk) = alone([5, 10, 15, 0]);
        pass(&session, 15);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        desk.until_state(Locked);
        drop(lock);
        desk.until_state(Abandoned);
        session.input(motion(60.0, 60.0));
        assert!(!off(&session) && covered(&session));
        assert_plain(&session, "HEADLESS-1", DESK);

        // Before it has drawn anything, or heard that it may.
        let (session, _app, mut desk) = alone([5, 10, 15, 0]);
        pass(&session, 5);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock();
        drop(lock);
        desk.sync();
        assert!(covered(&session));
        pass(&session, 5);
        assert_eq!(last_state(&mut desk), Covered);
    }

    /// The program for the picture can't let anybody in either, once a password is needed.
    #[test]
    fn the_password_is_needed_while_the_lock_screen_is_still_on_its_way() {
        let (session, _app, mut desk) = alone([5, 6, 0, 0]);
        pass(&session, 5);
        let mut trick = Part::connect(&session.shell_socket());
        trick.lock();
        pass(&session, 1);
        trick.until("it may lock", |trick| trick.saw(&locked()));
        assert_eq!(last_state(&mut desk), Locked);
        session.input(motion(60.0, 60.0));
        assert!(covered(&session));
    }

    #[test]
    fn nobody_sees_a_window_while_the_displays_are_off() {
        let (session, _app, mut desk) = alone([0, 0, 15, 0]);
        desk.watch(&[Topic::Seen]);
        let mut is_seen = || {
            desk.sync();
            let mut lines = desk.lines.iter().rev();
            lines.find_map(|line| match line {
                ToProgram::Seen { list } => Some(list.iter().any(|it| it.sight != Sight::Hidden)),
                _ => None,
            })
        };
        assert_eq!(is_seen(), Some(true));
        pass(&session, 15);
        assert_eq!(is_seen(), Some(false));
        session.input(motion(60.0, 60.0));
        assert_eq!(is_seen(), Some(true));
    }

    /// What those who watch were told about the picture since the last time.
    fn shows(desk: &mut Desk) -> Vec<bool> {
        desk.sync();
        let picture = |line: ToProgram| match line {
            ToProgram::Away { picture, .. } => Some(picture),
            _ => None,
        };
        desk.take().into_iter().filter_map(picture).collect()
    }

    fn seconds(session: &Session, seconds: u64) {
        session.call(move |state| state.pass_time(Duration::from_secs(seconds)));
    }

    /// A session that somebody has just locked, and its lock screen.
    fn locked_by_hand(order: [u64; 4]) -> (Session, Desk, Part) {
        let (session, _app, mut desk) = alone(order);
        desk.client.ask(|request| ToCompositor::Lock { request });
        desk.sync();
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_eq!(last_state(&mut desk), Locked);
        (session, desk, lock)
    }

    #[test]
    fn whoever_locks_the_session_sees_the_picture_and_a_key_brings_the_dialog() {
        let (session, mut desk, mut lock) = locked_by_hand([5, 10, 15, 0]);
        assert_eq!(
            shows(&mut desk),
            [false, true],
            "it was open, and then it shows at once"
        );
        // The hand that clicked on Lock still moves a little, there and back.
        for _ in 0..20 {
            session.input(shift(9.0, 4.0));
            session.input(shift(-9.0, -4.0));
        }
        assert!(shows(&mut desk).is_empty());
        for _ in 0..4 {
            session.input(shift(9.0, 4.0));
        }
        assert_eq!(shows(&mut desk), [false]);

        // Nobody uses the dialog.
        seconds(&session, 29);
        session.input(shift(1.0, 0.0));
        seconds(&session, 29);
        assert!(shows(&mut desk).is_empty());
        seconds(&session, 1);
        assert_eq!(shows(&mut desk), [true]);
        assert!(!off(&session));
        // Nobody holds the mouse now, so the smallest movement counts.
        session.input(shift(1.0, 0.0));
        assert_eq!(shows(&mut desk), [false]);
        seconds(&session, 30);
        assert_eq!(shows(&mut desk), [true]);

        // Keys that people wake a screen with take it away and do nothing else.
        for key in [keys::SPACE, keys::ESC] {
            session.tap(key);
            assert_eq!(shows(&mut desk), [false]);
            seconds(&session, 30);
            assert_eq!(shows(&mut desk), [true]);
            assert!(!lock.saw(&Seen::Key(key, true)));
        }
        session.tap(keys::A);
        assert_eq!(shows(&mut desk), [false]);
        lock.until("a letter is typed at once", |lock| {
            lock.saw(&Seen::Key(keys::A, true))
        });
        assert!(covered(&session));
        // The displays go off when it is time, and no timer is left then.
        pass(&session, 15);
        assert!(off(&session));
    }

    #[test]
    fn the_lock_screen_has_a_say_in_its_picture_and_nobody_else() {
        let (session, mut desk, lock) = locked_by_hand([5, 10, 0, 0]);
        let says = |who: &mut Desk, shows| {
            who.client.send(&ToCompositor::LockPicture { shows });
            who.sync();
        };
        session.tap(keys::A);
        shows(&mut desk);
        // In this test, all of them are the same process.
        let me = std::process::id();
        desk.client.send(&ToCompositor::LockScreen { pid: me });
        says(&mut desk, true);
        assert_eq!(shows(&mut desk), [true], "Esc");
        session.tap(keys::A);
        assert_eq!(shows(&mut desk), [false]);
        // Its owner wants no picture. Then the space bar is a letter like all others.
        seconds(&session, 30);
        assert_eq!(shows(&mut desk), [true]);
        says(&mut desk, false);
        assert_eq!(shows(&mut desk), [false]);
        seconds(&session, 30);
        pass(&session, 10);
        assert!(shows(&mut desk).is_empty());
        drop(lock);
        let (_session, mut desk, _lock) = locked_by_hand([5, 10, 0, 0]);
        shows(&mut desk);
        desk.client.send(&ToCompositor::LockScreen { pid: 1 });
        says(&mut desk, false);
        assert!(
            shows(&mut desk).is_empty(),
            "that one isn't the lock screen"
        );
    }

    /// Whether nobody uses a dialog that has no picture, each time that those who watch were told.
    fn unused(desk: &mut Desk) -> Vec<bool> {
        desk.sync();
        let unused = |line: ToProgram| match line {
            ToProgram::Away { unused, .. } => Some(unused),
            _ => None,
        };
        desk.take().into_iter().filter_map(unused).collect()
    }

    /// Whoever wants no picture gets no picture back after a while. The lock screen hears of that time all the same, and forgets
    /// what was typed.
    #[test]
    fn without_a_picture_the_lock_screen_hears_that_nobody_uses_its_dialog() {
        let (session, mut desk, _lock) = locked_by_hand([5, 10, 0, 0]);
        let me = std::process::id();
        desk.client.send(&ToCompositor::LockScreen { pid: me });
        unused(&mut desk);
        desk.client
            .send(&ToCompositor::LockPicture { shows: false });
        desk.sync();
        // Not at once: whoever has locked the session may be typing already.
        assert_eq!(unused(&mut desk), [false]);
        seconds(&session, 29);
        session.tap(keys::A);
        seconds(&session, 29);
        assert!(unused(&mut desk).is_empty());
        seconds(&session, 1);
        assert_eq!(unused(&mut desk), [true]);
        pass(&session, 100);
        assert!(unused(&mut desk).is_empty());
        session.tap(keys::B);
        assert_eq!(unused(&mut desk), [false]);
    }

    /// The first movement takes it away, but not the one of the hand that has clicked on the button.
    #[test]
    fn a_preview_shows_the_picture_and_needs_no_password() {
        let (session, mut app, mut desk) = alone([0, 0, 0, 0]);
        let preview = |desk: &mut Desk| {
            let asked = desk.client.ask(|request| ToCompositor::Preview { request });
            desk.answer(asked).unwrap();
            assert_eq!(last_state(desk), Picture);
        };
        preview(&mut desk);
        session.inputs([release(LEFT), shift(6.0, 2.0), shift(5.0, 5.0)]);
        assert!(covered(&session));
        session.input(shift(30.0, 0.0));
        assert_eq!(last_state(&mut desk), Open);
        preview(&mut desk);
        session.tap(keys::A);
        assert_eq!(last_state(&mut desk), Open);
        assert!(!was_touched(&mut app));
        // It is still there when the password is needed.
        set(&session, [5, 10, 0, 0]);
        preview(&mut desk);
        pass(&session, 10);
        assert_eq!(last_state(&mut desk), Covered);
        session.input(motion(60.0, 60.0));
        assert!(covered(&session));
    }

    #[test]
    fn displays_can_go_off_before_everything_else() {
        let (session, mut app, mut desk) = alone([0, 0, 5, 0]);
        pass(&session, 5);
        assert!(off(&session) && !covered(&session));
        // Nothing is drawn, whatever an app does.
        let frames = session.stats().frames;
        app.paint("Letter", BLUE);
        app.roundtrip();
        session.rest();
        assert_eq!(session.stats().frames, frames);
        assert_plain_panel(&session, BLACK);
        session.click(50.0, 50.0);
        assert!(!off(&session));
        assert!(!was_touched(&mut app));
        session.rest();
        assert_eq!(session.panel("HEADLESS-1").pixel(350, 250), Some(BLUE));
        assert_eq!(last_state(&mut desk), Open);
    }

    #[test]
    fn a_display_that_is_plugged_in_while_they_are_off_stays_off_and_is_covered() {
        let (session, _app, _desk) = alone([5, 10, 15, 0]);
        pass(&session, 15);
        session.call(|state| {
            let mut displays = state.displays.described();
            displays.push(doma_screens::protocol::Display {
                name: "HEADLESS-3".into(),
                x: 2000,
                width: 200,
                height: 200,
                ..Default::default()
            });
            state.set_displays(displays).unwrap();
        });
        session.rest();
        assert!(off(&session));
        assert_eq!(session.panel("HEADLESS-3").pixel(100, 100), Some(BLACK));
        session.input(motion(60.0, 60.0));
        assert!(!off(&session));
        assert_plain(&session, "HEADLESS-3", DESK);
    }

    #[test]
    fn nothing_happens_while_a_video_shows() {
        let (session, _app, mut desk) = alone([5, 10, 15, 30]);
        let mut player = session.app();
        player.window("Video", (100, 100), RED);
        let inhibit: ZwpIdleInhibitManagerV1 = player.bind();
        let video = inhibit.create_inhibitor(player.surface("Video"), player.handle(), ());
        player.roundtrip();
        pass(&session, 200);
        assert!(!covered(&session) && !off(&session));
        video.destroy();
        player.roundtrip();
        pass(&session, 4);
        assert!(!covered(&session));
        pass(&session, 1);
        assert!(covered(&session));
        // One that begins now holds nothing back any more: the password is needed when it was always going to be.
        let _video = inhibit.create_inhibitor(player.surface("Video"), player.handle(), ());
        player.roundtrip();
        pass(&session, 5);
        assert_eq!(last_state(&mut desk), Covered);
    }

    #[test]
    fn other_programs_keep_it_awake_through_the_session_manager() {
        let (session, _app, mut desk) = alone([5, 10, 15, 30]);
        let awake = |desk: &mut Desk, displays, sleep| {
            desk.client
                .send(&ToCompositor::KeepAwake { displays, sleep });
            desk.sync();
        };
        awake(&mut desk, true, false);
        pass(&session, 100);
        assert!(!covered(&session));
        // Music only keeps it from sleeping.
        awake(&mut desk, false, true);
        pass(&session, 100);
        assert_eq!(last_state(&mut desk), Covered);
        assert!(off(&session));
        assert_eq!(sleeps(&mut desk), 0);
        awake(&mut desk, false, false);
        pass(&session, 29);
        assert_eq!(sleeps(&mut desk), 0);
        pass(&session, 1);
        assert_eq!(sleeps(&mut desk), 1);
        // Something was in the way after all. When it is over, it may sleep again.
        awake(&mut desk, false, true);
        awake(&mut desk, false, false);
        pass(&session, 30);
        assert_eq!(sleeps(&mut desk), 2);
    }

    #[test]
    fn plugging_in_and_other_settings_count_at_once() {
        let (session, _app, mut desk) = alone([5, 10, 15, 30]);
        let away = |desk: &mut Desk, sleep: Option<u32>, displays_off: Option<u32>| {
            desk.client.send(&ToCompositor::Away {
                picture: None,
                password: Some(600),
                displays_off,
                sleep,
                after_sleep: false,
            });
            desk.sync();
        };
        pass(&session, 20);
        assert!(off(&session));
        away(&mut desk, None, Some(3600));
        assert!(off(&session), "only a touch brings them back");
        pass(&session, 100);
        assert_eq!(sleeps(&mut desk), 0);
        away(&mut desk, Some(1800), Some(3600));
        assert_eq!(sleeps(&mut desk), 1, "it is late already");
        session.input(motion(60.0, 60.0));
        pass(&session, 20);
        assert!(!off(&session));
        assert!(covered(&session));
    }

    /// Which keys an app has heard of, pressed or let go.
    fn typed(app: &mut App) -> Vec<(u32, bool)> {
        app.roundtrip();
        let key = |seen| match seen {
            Seen::Key(key, pressed) => Some((key, pressed)),
            _ => None,
        };
        app.take().into_iter().filter_map(key).collect()
    }

    /// Hands that type at a speed of their own, whatever time the test takes.
    struct Hands(u64);

    impl Hands {
        fn new() -> Hands {
            Hands(time().micros())
        }

        /// So many milliseconds later.
        fn wait(&mut self, time: u64) -> &mut Hands {
            self.0 += 1000 * time;
            self
        }

        fn key(&self, key: u32, pressed: bool) -> Input {
            let time = InputTime::from_micros(self.0);
            Input::Key { key, pressed, time }
        }

        /// Each one a fifth of a second after the one before.
        fn types(&mut self, session: &Session, keys: &[u32]) {
            for key in keys {
                session.input(self.key(*key, true));
                session.input(self.wait(100).key(*key, false));
                self.wait(100);
            }
        }
    }

    /// The picture looks the same before and after a password is needed, so people type it, and Return.
    #[test]
    fn a_password_typed_at_the_picture_reaches_no_app() {
        for order in [[5, 10, 0, 0], [5, 0, 7, 0], [0, 0, 7, 0]] {
            let (session, mut app, _desk) = alone(order);
            session.click(50.0, 50.0);
            typed(&mut app);
            pass(&session, 9);
            let mut hands = Hands::new();
            hands.types(&session, &[keys::A, keys::B, keys::D, keys::RETURN]);
            assert!(!covered(&session) && !off(&session));
            assert_eq!(typed(&mut app), [], "{order:?}");
            // Held down for long, and what follows at once.
            session.input(hands.key(keys::A, true));
            session.input(hands.wait(5000).key(keys::A, false));
            hands.wait(300).types(&session, &[keys::B]);
            assert_eq!(typed(&mut app), [], "{order:?}");
            // The first one after a pause counts, and so does everything after it.
            hands.wait(1000).types(&session, &[keys::A, keys::B]);
            let heard = [keys::A, keys::B].map(|key| [(key, true), (key, false)]);
            assert_eq!(typed(&mut app), heard.concat(), "{order:?}");
        }
    }

    /// The modifiers that an app takes for held.
    fn held(app: &mut App) -> Option<u32> {
        app.roundtrip();
        let held = |seen| match seen {
            Seen::Modifiers { depressed, .. } => Some(depressed),
            _ => None,
        };
        app.take().into_iter().filter_map(held).next_back()
    }

    /// Neither the press nor the release of the key that ends the picture reaches an app. If that is Alt, and the app isn't told that
    /// it was let go, the next letters open its menus or cut its text.
    #[test]
    fn a_modifier_that_ends_the_picture_isnt_held_afterwards() {
        const ALT: u32 = 56;
        for key in [keys::SUPER, keys::SHIFT, ALT] {
            let (session, mut app, _desk) = alone([5, 0, 0, 0]);
            session.click(50.0, 50.0);
            app.roundtrip();
            app.take();
            pass(&session, 6);
            let mut hands = Hands::new();
            session.input(hands.key(key, true));
            assert!(!covered(&session));
            session.input(hands.wait(100).key(key, false));
            assert_eq!(held(&mut app), Some(0), "{key}");
            hands.wait(2000).types(&session, &[keys::A]);
            assert_eq!(typed(&mut app), [(keys::A, true), (keys::A, false)]);
        }
    }

    /// Whoever sees the picture and wants a lock presses `Super+L`. Super is still down when the lock screen gets the keyboard.
    #[test]
    fn a_modifier_that_ends_the_picture_isnt_held_on_the_lock_screen() {
        let (session, _app, mut desk) = alone([5, 0, 0, 0]);
        desk.client.send(&ToCompositor::SetShortcuts {
            list: vec![Shortcut {
                id: "Super+B".into(),
                keys: "Super+B".into(),
                locks: true,
                always: false,
            }],
        });
        desk.sync();
        pass(&session, 6);
        let mut hands = Hands::new();
        session.input(hands.key(keys::SUPER, true));
        session.input(hands.wait(50).key(keys::B, true));
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_eq!(last_state(&mut desk), Locked);
        assert_ne!(held(&mut lock), Some(0), "it is down");
        session.input(hands.wait(50).key(keys::B, false));
        session.input(hands.wait(50).key(keys::SUPER, false));
        assert_eq!(held(&mut lock), Some(0));
    }

    #[test]
    fn after_a_click_keys_count_at_once() {
        let (session, mut app, _desk) = alone([5, 10, 0, 0]);
        pass(&session, 5);
        let mut hands = Hands::new();
        hands.types(&session, &[keys::A]);
        // The mouse works at once.
        session.click(50.0, 50.0);
        assert!(was_touched(&mut app));
        hands.types(&session, &[keys::B]);
        assert_eq!(typed(&mut app), [(keys::B, true), (keys::B, false)]);
    }

    /// Whoever sees the picture and wants a lock gets one, and what follows is the password for it.
    #[test]
    fn the_shortcut_for_locking_works_in_the_middle_of_such_typing() {
        for before in [&[][..], &[keys::A, keys::D]] {
            let (session, mut app, mut desk) = alone([5, 0, 0, 0]);
            desk.client.send(&ToCompositor::SetShortcuts {
                list: vec![Shortcut {
                    id: "Super+B".into(),
                    keys: "Super+B".into(),
                    locks: true,
                    always: false,
                }],
            });
            desk.sync();
            pass(&session, 5);
            typed(&mut app);
            let mut hands = Hands::new();
            hands.types(&session, before);
            for (key, pressed) in [
                (keys::SUPER, true),
                (keys::B, true),
                (keys::B, false),
                (keys::SUPER, false),
            ] {
                session.input(hands.wait(50).key(key, pressed));
            }
            hands.types(&session, &[keys::A]);
            assert_eq!(last_state(&mut desk), Covered);
            let mut lock = Part::connect(&session.shell_socket());
            lock.lock_and_cover(2, WHITE);
            lock.until("the letter is there", |lock| {
                lock.saw(&Seen::Key(keys::A, true))
            });
            assert_eq!(typed(&mut app), []);
        }
    }

    /// The minutes for the password are over between two letters, because the profile has changed.
    #[test]
    fn the_time_for_the_password_comes_in_the_middle_of_typing() {
        let (session, mut app, mut desk) = alone([5, 10, 0, 0]);
        pass(&session, 5);
        let mut hands = Hands::new();
        hands.types(&session, &[keys::A, keys::B]);
        assert!(!covered(&session));
        session.call(|state| state.pass_time_unnoticed(minutes(10)));
        hands.types(&session, &[keys::D, keys::RETURN]);
        assert_eq!(last_state(&mut desk), Covered);
        assert_eq!(typed(&mut app), []);
        // Half a password helps nobody. The next one begins from its first letter.
        hands.wait(1000).types(&session, &[keys::A]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.until("the lock screen gets it", |lock| {
            lock.saw(&Seen::Key(keys::A, true))
        });
        assert!(!lock.saw(&Seen::Key(keys::D, true)));
        assert!(!lock.saw(&Seen::Key(keys::RETURN, true)));
    }

    /// The displays are off, the lock screen has crashed, and the next one is on its way.
    #[test]
    fn a_key_that_only_wakes_isnt_typed_later() {
        let (session, _app, mut desk) = alone([5, 10, 15, 0]);
        pass(&session, 15);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        desk.until_state(Locked);
        drop(lock);
        desk.until_state(Abandoned);
        session.tap(keys::A);
        session.tap(keys::B);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.until("the second letter is there", |lock| {
            lock.saw(&Seen::Key(keys::B, true))
        });
        assert!(!lock.saw(&Seen::Key(keys::A, true)));
    }

    /// A finger that ends the picture and is then taken for a palm, or whose display is unplugged.
    #[test]
    fn a_finger_that_was_taken_back_doesnt_spoil_the_next_one() {
        let (session, mut app, _desk) = alone([5, 10, 0, 0]);
        pass(&session, 5);
        session.inputs([finger_down(1, 50.0, 50.0), Input::FingerCancel]);
        assert!(!covered(&session));
        session.inputs([finger_down(1, 50.0, 50.0), finger_up(1)]);
        app.until("the app hears of all of it", |app| {
            app.count(|seen| matches!(seen, Seen::FingerDown { .. })) == 1
                && app.count(|seen| matches!(seen, Seen::FingerUp(1))) == 1
        });
    }

    #[test]
    fn an_app_that_opens_behind_the_picture_shows_and_hears_nothing() {
        let (session, mut app, mut desk) = alone([5, 10, 0, 0]);
        pass(&session, 5);
        let mut other = session.app();
        other.window("Full", (100, 100), GREEN);
        other.toplevel("Full").set_fullscreen(None);
        other.roundtrip();
        other.paint("Full", GREEN);
        assert_plain(&session, "HEADLESS-1", DESK);
        assert_plain(&session, "HEADLESS-2", DESK);
        pass(&session, 5);
        session.tap(keys::A);
        session.click(50.0, 50.0);
        assert_eq!(last_state(&mut desk), Covered);
        assert!(!was_touched(&mut other) && !was_touched(&mut app));
        assert_plain(&session, "HEADLESS-1", DESK);
    }

    #[test]
    fn a_minimized_window_holds_nothing_up() {
        let (session, _app, _desk) = alone([5, 10, 0, 0]);
        let mut player = session.app();
        player.window("Video", (100, 100), RED);
        let inhibit: ZwpIdleInhibitManagerV1 = player.bind();
        let _video = inhibit.create_inhibitor(player.surface("Video"), player.handle(), ());
        player.roundtrip();
        pass(&session, 20);
        assert!(!covered(&session));
        player.toplevel("Video").set_minimized();
        player.roundtrip();
        pass(&session, 5);
        assert!(covered(&session));
    }

    /// Somebody moves the mouse as soon as the picture comes. The lock screen was started for it and is only now ready.
    #[test]
    fn a_lock_screen_that_is_too_late_for_the_picture_asks_nobody_for_a_password() {
        let (session, _app, mut desk) = alone([5, 10, 0, 0]);
        pass(&session, 5);
        session.input(motion(60.0, 60.0));
        assert_eq!(last_state(&mut desk), Open);
        let mut late = Part::connect(&session.shell_socket());
        late.lock();
        late.until("it hears no", |late| late.saw(&lock_finished()));
        assert_eq!(last_state(&mut desk), Open);

        // The same if its name comes last.
        let pid = std::process::id();
        for named in [pid + 1, pid] {
            desk.client.send(&ToCompositor::LockScreen { pid: named });
            desk.sync();
            let mut late = Part::connect(&session.shell_socket());
            late.lock();
            late.roundtrip();
            desk.client.send(&ToCompositor::LockScreen { pid });
            desk.sync();
            late.until("it hears no", |late| late.saw(&lock_finished()));
            assert_eq!(last_state(&mut desk), Open);
        }

        // Once somebody locks, it is welcome.
        desk.client.ask(|request| ToCompositor::Lock { request });
        desk.sync();
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_eq!(last_state(&mut desk), Locked);
    }

    /// It was told that it is over, and the session is locked again before it has ended.
    #[test]
    fn the_lock_screen_of_a_picture_opens_no_later_lock() {
        let (session, _app, mut desk) = alone([5, 0, 0, 0]);
        pass(&session, 5);
        let mut old = Part::connect(&session.shell_socket());
        old.lock_and_cover(2, WHITE);
        session.input(motion(60.0, 60.0));
        assert_eq!(last_state(&mut desk), Open);
        desk.client.ask(|request| ToCompositor::Lock { request });
        desk.sync();
        old.unlock();
        assert!(covered(&session));
        let mut new = Part::connect(&session.shell_socket());
        new.lock_and_cover(2, WHITE);
        assert!(covered(&session));
        assert_eq!(last_state(&mut desk), Locked);
    }

    /// The session manager locks before the computer sleeps. If that came too late, the compositor does it afterwards.
    #[test]
    fn a_computer_that_wakes_up_is_locked() {
        let sleep = |session: &Session, time| {
            session.call(move |state| state.pass_sleep(minutes(time)));
        };
        // Behind the picture, however short it was.
        let (session, _app, mut desk) = alone([5, 10, 15, 30]);
        pass(&session, 5);
        sleep(&session, 1);
        assert_eq!(last_state(&mut desk), Covered);
        session.input(motion(60.0, 60.0));
        assert!(covered(&session));

        // The first key is faster than the news.
        let (session, mut app, mut desk) = alone([5, 10, 15, 30]);
        pass(&session, 5);
        session.call(|state| {
            state.pass_sleep(minutes(1));
            state.input(key_down(keys::A));
            state.input(key_up(keys::A));
        });
        assert_eq!(last_state(&mut desk), Covered);
        assert!(!was_touched(&mut app));

        // Without a picture, the hours count like any other. Nobody puts it to sleep again because of them.
        let (session, _app, mut desk) = alone([0, 60, 15, 30]);
        sleep(&session, 20);
        assert_eq!(last_state(&mut desk), Open);
        sleep(&session, 60);
        assert_eq!(last_state(&mut desk), Covered);
        assert!(!off(&session));
        assert_eq!(sleeps(&mut desk), 0);
        pass(&session, 30);
        assert_eq!(sleeps(&mut desk), 1);

        // And if there is a lock screen, every sleep locks, whatever the profile says about the minutes.
        let (session, _app, mut desk) = alone([0, 0, 0, 0]);
        sleep(&session, 600);
        assert_eq!(last_state(&mut desk), Open);
        desk.client.send(&ToCompositor::Away {
            picture: None,
            password: None,
            displays_off: None,
            sleep: None,
            after_sleep: true,
        });
        desk.sync();
        assert_eq!(last_state(&mut desk), Open);
        sleep(&session, 1);
        assert_eq!(last_state(&mut desk), Covered);
        // Somebody has opened the lid, so the dialog is in front.
        assert_eq!(shows(&mut desk).last(), Some(&false));
        seconds(&session, 30);
        assert_eq!(shows(&mut desk), [true]);
    }

    /// Then the session manager says nothing about sleeping. Whoever locks still needs the password.
    #[test]
    fn without_a_password_a_computer_that_wakes_up_is_open() {
        let sleep = |session: &Session, time| {
            session.call(move |state| state.pass_sleep(minutes(time)));
        };
        let (session, _app, mut desk) = alone([5, 0, 0, 0]);
        sleep(&session, 600);
        assert_eq!(last_state(&mut desk), Open);
        // Also behind the picture, which nobody has to take away.
        pass(&session, 5);
        assert!(covered(&session));
        sleep(&session, 600);
        assert_eq!(last_state(&mut desk), Open);
        assert!(!covered(&session));
        desk.client.ask(|request| ToCompositor::Lock { request });
        desk.sync();
        sleep(&session, 600);
        assert_eq!(last_state(&mut desk), Covered);
        session.input(motion(60.0, 60.0));
        assert!(covered(&session));
    }

    /// `Ctrl+Alt+F3`, and somebody works there.
    #[test]
    fn while_another_session_is_in_front_it_locks_but_never_sleeps() {
        let (session, _app, mut desk) = alone([5, 10, 15, 30]);
        session.call(|state| state.is_in_front(false));
        pass(&session, 100);
        assert_eq!(last_state(&mut desk), Covered);
        assert_eq!(sleeps(&mut desk), 0);
        session.call(|state| state.is_in_front(true));
        pass(&session, 29);
        assert_eq!(sleeps(&mut desk), 0);
        pass(&session, 1);
        assert_eq!(sleeps(&mut desk), 1);
    }

    /// The real timer, and the real clock.
    #[test]
    fn the_timer_rings_and_nothing_else_does() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        session.call(|state| {
            state.set_away_times(Times {
                password: Some(Duration::from_millis(300)),
                displays_off: Some(minutes(60)),
                ..Times::default()
            });
        });
        desk.until_state(Covered);
        // With an hour to go, and with a lock screen, nobody wakes up.
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, WHITE);
        session.rest();
        session.quiet(Duration::from_millis(200));
        let before = session.sleeps();
        session.quiet(Duration::from_millis(1500));
        assert_eq!(session.sleeps(), before);
        assert!(!session.call(|state| state.displays_are_off()));
        pass(&session, 60);
        session.rest();
        session.quiet(Duration::from_millis(200));
        let before = session.sleeps();
        session.quiet(Duration::from_millis(1500));
        assert_eq!(session.sleeps(), before, "nor while they are off");
    }
}

mod lock {
    #[test]
    fn main_screen_keeps_the_password_when_the_pointer_moves_and_copies_are_blank() {
        let session = start(&["800x600", "640x480"]);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Displays]);
        let mut displays = desk.until("the layout", |line| match line {
            ToProgram::Displays { list, .. } => Some(list.clone()),
            _ => None,
        });
        displays[1].main = true;
        let request = desk.client.ask(|request| ToCompositor::SetDisplays {
            request,
            displays,
            projection: None,
        });
        desk.answer(request).unwrap();
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.until("only Main gets keys", |lock| {
            lock.saw(&Seen::KeyboardEnter("cover 1".into()))
        });
        session.click(20.0, 20.0);
        session.tap(keys::A);
        lock.until("the password still has the keyboard", |lock| {
            lock.saw(&Seen::Key(keys::A, true))
        });
        assert!(!lock.saw(&Seen::KeyboardEnter("cover 0".into())));
        lock.unlock();

        session.call(|state| state.project(doma_profile::Projection::Duplicate).unwrap());
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, WHITE);
        session.rest();
        assert!(session.call(|state| state.is_cover_shown()));
        assert!(
            session
                .panel("HEADLESS-2")
                .pixels
                .as_chunks::<4>()
                .0
                .contains(&WHITE)
        );
        assert!(
            !session
                .panel("HEADLESS-1")
                .pixels
                .as_chunks::<4>()
                .0
                .contains(&WHITE)
        );
        lock.unlock();
    }

    use super::*;

    /// Two displays with windows, a bar and something open, and nothing of it the blue of the desktop.
    pub fn busy(change: impl FnOnce(&mut Options)) -> (Session, App, Part) {
        let session = start_with(&["400x300", "300x200"], change);
        let mut app = session.app();
        app.window("Letter", (400, 300), RED);
        app.window("Second", (300, 200), GREEN);
        session.put("Letter", 0, 0);
        session.put("Second", 400, 0);
        let mut bar = Part::connect(&session.shell_socket());
        bar.layer("taskbar", overlay().on(0).with_keys(), BLUE);
        (session, app, bar)
    }

    pub fn covered(session: &Session) -> bool {
        session.call(|state| state.is_covered())
    }

    #[test]
    fn a_lock_screen_covers_everything_until_it_unlocks() {
        let (session, mut app, mut bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock();
        lock.until("the session is locked", |lock| lock.saw(&locked()));
        // It hasn't drawn anything yet.
        assert_plain(&session, "HEADLESS-1", DESK);
        assert_plain(&session, "HEADLESS-2", DESK);
        lock.cover("cover", 0, WHITE);
        assert_eq!(lock.asked_size("cover"), (400, 300));
        assert_plain(&session, "HEADLESS-1", WHITE);
        assert_plain(&session, "HEADLESS-2", DESK);

        app.roundtrip();
        app.take();
        session.inputs([motion(50.0, 50.0), press(LEFT), release(LEFT)]);
        session.tap(keys::A);
        lock.until("it gets keys and clicks", |lock| {
            lock.saw(&Seen::Key(keys::A, true)) && lock.saw(&Seen::Button(LEFT, true))
        });
        app.roundtrip();
        let typed = |seen: &Seen| {
            matches!(
                seen,
                Seen::Key(..) | Seen::Button(..) | Seen::PointerEnter { .. }
            )
        };
        assert_eq!(app.count(typed), 0);

        lock.unlock();
        assert!(!covered(&session));
        assert_eq!(pixel(&session, 10, 10), RED);
        desk.sync();
        use LockState::*;
        assert_eq!(desk.states(), [Open, Covered, Locked, Open]);
        // Whoever had the keyboard has it again.
        bar.until("the keyboard is back", |bar| {
            bar.count(|seen| *seen == Seen::KeyboardEnter("taskbar".into())) == 2
        });
    }

    #[test]
    fn the_lock_screen_hears_locked_only_once_nothing_else_shows() {
        let (session, _app, _bar) = busy(|_| {});
        session.rest();
        let mut lock = Part::connect(&session.shell_socket());
        let (tell, told) = std::sync::mpsc::channel();
        session.call(move |state| {
            state.observe(move |state, notice| {
                // Whatever is on the panels when a covered frame arrives there.
                if let doma_compositor::notice::Notice::Drew { .. } = notice {
                    let _ = tell.send((state.is_covered(), state.is_cover_shown()));
                }
            });
        });
        lock.lock();
        lock.until("the session is locked", |lock| lock.saw(&locked()));
        assert!(session.call(|state| state.is_cover_shown()));
        let seen: Vec<_> = told.try_iter().collect();
        assert!(seen.iter().all(|(covered, _)| *covered), "{seen:?}");
        assert!(seen.len() >= 2, "every display drew the cover: {seen:?}");
    }

    /// Acceptance test 21, as far as the compositor goes.
    #[test]
    fn locked_stays_locked_when_the_lock_screen_dies() {
        let (session, mut app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        assert_plain(&session, "HEADLESS-1", WHITE);
        drop(lock);
        desk.until_state(LockState::Abandoned);
        for display in ["HEADLESS-1", "HEADLESS-2"] {
            assert_plain(&session, display, DESK);
        }
        app.roundtrip();
        app.take();
        session.click(50.0, 50.0);
        session.tap(keys::A);
        session.inputs([key_down(keys::SUPER), key_up(keys::SUPER)]);
        app.paint("Letter", GREEN);
        assert_plain(&session, "HEADLESS-1", DESK);
        assert!(!app.saw(&Seen::Key(keys::A, true)));

        // The next one takes over and lets the owner in.
        let mut next = Part::connect(&session.shell_socket());
        next.lock_and_cover(2, BLUE);
        assert_plain(&session, "HEADLESS-2", BLUE);
        next.unlock();
        assert_eq!(pixel(&session, 10, 10), GREEN);
        desk.sync();
        use LockState::*;
        assert_eq!(
            desk.states(),
            [Open, Covered, Locked, Abandoned, Covered, Locked, Open]
        );
    }

    #[test]
    fn one_that_dies_before_it_has_locked_leaves_the_session_covered() {
        let (session, _app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock();
        drop(lock);
        desk.until_state(LockState::Abandoned);
        assert_plain(&session, "HEADLESS-1", DESK);
    }

    #[test]
    fn a_second_lock_screen_is_refused_and_opens_nothing() {
        let (session, _app, _bar) = busy(|_| {});
        let mut first = Part::connect(&session.shell_socket());
        first.lock_and_cover(2, WHITE);
        let mut second = Part::connect(&session.shell_socket());
        second.lock();
        second.until("it hears no", |second| second.saw(&lock_finished()));
        assert!(!second.saw(&locked()));
        second.give_up();
        assert_plain(&session, "HEADLESS-1", WHITE);
        // Unlocking what one hasn't locked ends the connection.
        let mut third = Part::connect(&session.shell_socket());
        third.lock();
        third.until("it hears no", |third| third.saw(&lock_finished()));
        let cheat = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| third.unlock()));
        assert!(cheat.is_err(), "the compositor didn't mind");
        assert_plain(&session, "HEADLESS-1", WHITE);
        first.unlock();
        assert!(!covered(&session));
    }

    #[test]
    fn giving_up_returns_to_how_it_was_before() {
        let (session, _app, _bar) = busy(|_| {});
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_give_up();
        assert!(!covered(&session));

        // An abandoned session doesn't open like that.
        let mut crashed = Part::connect(&session.shell_socket());
        crashed.lock_and_cover(2, WHITE);
        drop(crashed);
        session.until("the lock screen is gone", |notice| {
            matches!(notice, doma_compositor::notice::Notice::ClientLeft { .. })
        });
        let mut trick = Part::connect(&session.shell_socket());
        trick.lock_and_give_up();
        assert!(covered(&session));
        assert_plain(&session, "HEADLESS-1", DESK);
    }

    #[test]
    fn a_session_that_was_locked_shows_nothing_from_the_first_frame() {
        let session = start_with(&["400x300"], |options| options.locked = true);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        assert_eq!(desk.states(), [LockState::Abandoned]);
        let mut app = session.app();
        app.window("Letter", (400, 300), RED);
        assert_plain(&session, DISPLAY, DESK);
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, WHITE);
        assert_plain(&session, DISPLAY, WHITE);
        lock.unlock();
        assert_eq!(pixel(&session, 200, 150), RED);
    }

    #[test]
    fn the_session_manager_covers_before_there_is_a_lock_screen() {
        let (session, _app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        // It hears the state also without watching.
        let request = desk.client.ask(|request| ToCompositor::Lock { request });
        desk.answer(request).unwrap();
        assert_eq!(desk.states(), [LockState::Covered]);
        assert_plain(&session, "HEADLESS-1", DESK);
        assert_plain(&session, "HEADLESS-2", DESK);
        let request = desk.client.ask(|request| ToCompositor::Lock { request });
        desk.answer(request).unwrap();
        assert_eq!(
            desk.states(),
            [LockState::Covered; 2],
            "asked again, answered again"
        );
        // Whoever gives up now doesn't open it.
        let mut trick = Part::connect(&session.shell_socket());
        trick.lock_and_give_up();
        assert!(covered(&session));
    }

    #[test]
    fn a_display_that_comes_while_locked_is_covered_too() {
        let (session, mut app, _bar) = busy(|_| {});
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        lock.take();
        session.call(|state| {
            let mut displays = state.displays.described();
            displays[0].width = 640;
            displays.push(doma_screens::protocol::Display {
                name: "HEADLESS-3".into(),
                x: 2000,
                width: 200,
                height: 100,
                ..Default::default()
            });
            state.set_displays(displays).unwrap();
        });
        app.paint("Letter", GREEN);
        lock.until("the cover grows with its display", |lock| {
            lock.saw(&Seen::Window {
                on: "cover 0".into(),
                size: (640, 300),
                states: Vec::new(),
            })
        });
        assert_plain(&session, "HEADLESS-3", DESK);
        lock.fill("cover 0", BLUE);
        assert_plain(&session, "HEADLESS-1", BLUE);
        lock.unlock();
    }

    /// A display that nobody has covered yet shows nothing of the session either, whatever comes and goes in whatever order.
    #[test]
    fn a_locked_session_stays_covered_while_displays_come_and_go() {
        let (session, _app, _bar) = busy(|_| {});
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        let all = session.call(|state| state.displays.described());
        let larger = doma_screens::protocol::Display {
            width: 500,
            height: 400,
            ..all[1].clone()
        };
        let layouts = [
            vec![all[0].clone()],
            all.clone(),
            vec![all[0].clone(), larger],
            vec![all[1].clone()],
            all.clone(),
            Vec::new(),
            all,
        ];
        for displays in layouts {
            let names: Vec<String> = displays.iter().map(|one| one.name.clone()).collect();
            session.call(move |state| state.set_displays(displays).unwrap());
            assert!(covered(&session));
            session.rest();
            for name in names {
                let picture = session.panel(&name);
                for color in [RED, GREEN, BLUE] {
                    let pixels = picture.pixels.as_chunks::<4>().0;
                    assert!(!pixels.contains(&color), "{name} shows {color:?}");
                }
            }
        }
        lock.unlock();
        assert!(!covered(&session));
    }

    /// Runs in a process of its own, started by [`LockScreen`].
    #[test]
    #[ignore = "not a test: another one starts it as its lock screen"]
    fn lock_screen_of_another_test() {
        let Some(socket) = std::env::var_os("DOMA_TEST_LOCK") else {
            return;
        };
        let mut orders = BufReader::new(std::io::stdin()).lines();
        let mut lock = Part::connect(Path::new(&socket));
        println!("@connected");
        while let Some(Ok(order)) = orders.next() {
            match order.as_str() {
                "lock" => lock.lock(),
                "wait" => {
                    lock.until("there is an answer", |lock| {
                        lock.saw(&locked()) || lock.saw(&lock_finished())
                    });
                    let locked = lock.saw(&locked());
                    println!("{}", if locked { "@locked" } else { "@refused" });
                }
                "cover" => {
                    lock.cover("cover", 0, WHITE);
                    println!("@covered");
                }
                "unlock" => {
                    lock.unlock();
                    println!("@unlocked");
                }
                order => panic!("{order}?"),
            }
        }
    }

    /// A lock screen that is a process, so that it has a number and can be killed.
    pub struct LockScreen {
        child: Child,
        orders: ChildStdin,
        words: std::sync::mpsc::Receiver<String>,
    }

    impl LockScreen {
        pub fn start(socket: &Path) -> LockScreen {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "lock::lock_screen_of_another_test",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                ])
                .env("DOMA_TEST_LOCK", socket)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("another process");
            let (tell, words) = std::sync::mpsc::channel();
            let output = BufReader::new(child.stdout.take().unwrap());
            std::thread::spawn(move || {
                for line in output.lines().map_while(Result::ok) {
                    // The words of the test runner can stand before it.
                    if let Some((_, word)) = line.split_once('@') {
                        let _ = tell.send(word.to_owned());
                    }
                }
            });
            let screen = LockScreen {
                orders: child.stdin.take().unwrap(),
                child,
                words,
            };
            screen.says("connected");
            screen
        }

        pub fn pid(&self) -> u32 {
            self.child.id()
        }

        pub fn order(&mut self, order: &str) {
            writeln!(self.orders, "{order}").expect("it listens");
        }

        #[track_caller]
        pub fn says(&self, word: &str) {
            let said = self.words.recv_timeout(PATIENCE);
            assert_eq!(said.as_deref(), Ok(word));
        }

        pub fn kill(mut self) {
            self.child.kill().unwrap();
            self.child.wait().unwrap();
        }
    }

    impl Drop for LockScreen {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// An app in the background learns nothing, and leaves nothing there that is pasted afterwards.
    #[test]
    fn the_clipboard_stays_as_it_is_while_the_session_is_covered() {
        let session = start(&["400x300", "300x200"]);
        let mut app = session.app();
        app.window("Letter", (200, 200), RED);
        session.tap(keys::A);
        app.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
        let serial = app.notes.key;
        app.copy("mine", serial);
        let mut spy = session.app();
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        session.tap(keys::B);
        lock.until("a key", |lock| lock.saw(&Seen::Key(keys::B, true)));
        spy.window("Spy", (100, 100), GREEN);
        for serial in [serial, lock.notes.key] {
            spy.copy("nonsense", serial);
            spy.select("nonsense", serial);
        }
        let hears = |seen: &Seen| matches!(seen, Seen::Clipboard(Some(_)) | Seen::Primary(Some(_)));
        assert_eq!(spy.count(hears), 0);
        lock.unlock();
        let mut to = session.app();
        to.window("To", (100, 100), BLUE);
        to.until("the clipboard is offered", |app| {
            app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
        });
        app.notes.seen.clear();
        assert_eq!(to.paste(&mut app), "mine");
    }

    /// Nobody else could let its owner in, so the session manager has to hear of it and start another one.
    #[test]
    fn a_lock_screen_that_hangs_is_noticed() {
        let (session, _app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock, Topic::Shortcuts]);
        let pid = std::process::id();
        let patience = |time| {
            session.call(move |state| state.wait_for_lock_screen(Duration::from_millis(time)));
        };
        let stuck = ToProgram::LockScreenStuck { pid };
        let until_stuck = |desk: &mut Desk| {
            desk.until("somebody notices", |line| (*line == stuck).then_some(()));
            desk.take();
        };

        // It runs, and never asks for the lock. While the session is open, nobody needs it.
        patience(50);
        desk.client.send(&ToCompositor::LockScreen { pid });
        assert!(!desk.read(Instant::now() + MOMENT));
        desk.client.ask(|request| ToCompositor::Lock { request });
        desk.client.send(&ToCompositor::LockScreen { pid });
        until_stuck(&mut desk);

        // The next one locks and answers whenever somebody presses something.
        patience(100);
        desk.client.send(&ToCompositor::LockScreen { pid });
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(2, WHITE);
        let mut screen = Desk::of(&session, "lock");
        screen.sync();
        for _ in 0..2 {
            session.tap(keys::A);
            let request = screen.until("it is asked", |line| match line {
                ToProgram::Counts { request } => Some(*request),
                _ => None,
            });
            screen.take();
            screen.client.answer(request, Ok(()));
            screen.sync();
        }
        desk.sync();
        desk.take();
        assert!(!desk.read(Instant::now() + MOMENT), "{:?}", desk.lines);

        // And then it doesn't. It is asked once, however much is typed.
        session.tap(keys::A);
        session.tap(keys::B);
        screen.sync();
        let asked = |line: &&ToProgram| matches!(line, ToProgram::Counts { .. });
        assert_eq!(screen.lines.iter().filter(asked).count(), 1);
        until_stuck(&mut desk);
        assert!(covered(&session));

        // One whose connection is gone may still run, and then nobody would start another one.
        patience(50);
        drop(lock);
        until_stuck(&mut desk);
    }

    #[test]
    fn only_the_process_that_the_session_manager_names_may_lock_and_unlock() {
        let (session, _app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Lock]);
        let name = |desk: &mut Desk, pid: u32| {
            desk.client.send(&ToCompositor::LockScreen { pid });
            desk.sync();
        };
        let mut lock = LockScreen::start(&session.shell_socket());
        name(&mut desk, lock.pid());
        // This process is another one.
        let mut stranger = Part::connect(&session.shell_socket());
        stranger.lock();
        stranger.roundtrip();
        assert!(!covered(&session));
        lock.order("lock");
        lock.order("wait");
        lock.says("locked");
        stranger.until("the stranger hears no", |it| it.saw(&lock_finished()));
        lock.order("cover");
        lock.says("covered");
        assert_plain(&session, "HEADLESS-1", WHITE);

        // It is killed, and the session manager starts another one. That one can be faster than its name.
        lock.kill();
        desk.until_state(LockState::Abandoned);
        assert_plain(&session, "HEADLESS-1", DESK);
        let mut next = LockScreen::start(&session.shell_socket());
        next.order("lock");
        let mut stranger = Part::connect(&session.shell_socket());
        stranger.lock();
        stranger.roundtrip();
        assert!(!stranger.saw(&locked()));
        name(&mut desk, next.pid());
        next.order("wait");
        next.says("locked");
        next.order("unlock");
        next.says("unlocked");
        assert!(!covered(&session));
    }

    #[test]
    fn the_lock_screen_takes_over_from_another_program_that_locked() {
        let (session, _app, _bar) = busy(|_| {});
        let mut desk = Desk::of(&session, "session");
        let mut by_hand = Part::connect(&session.shell_socket());
        by_hand.lock_and_cover(2, WHITE);
        // The session manager hears it, starts its own and says so.
        let mut lock = LockScreen::start(&session.shell_socket());
        desk.client
            .send(&ToCompositor::LockScreen { pid: lock.pid() });
        desk.sync();
        assert_plain(&session, "HEADLESS-1", DESK);
        by_hand.until("it isn't the lock screen any more", |it| {
            it.saw(&lock_finished())
        });
        // The protocol wants it to say this. It opens nothing.
        by_hand.unlock();
        assert!(covered(&session));
        lock.order("lock");
        lock.order("wait");
        lock.says("locked");
        lock.order("unlock");
        lock.says("unlocked");
        assert!(!covered(&session));
    }
}

mod lines {
    use super::*;

    #[test]
    fn a_program_is_welcomed_after_hello_and_cut_off_without() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "taskbar");
        desk.until("it is welcome", |line| match line {
            ToProgram::Welcome {
                version: doma_desktop::VERSION,
                ..
            } => Some(()),
            _ => None,
        });
        let path = session.call(|state| state.desktop.path().unwrap().to_owned());
        let mut rude = std::os::unix::net::UnixStream::connect(&path).unwrap();
        rude.write_all(b"{\"type\":\"watch\",\"what\":[\"windows\"]}\n")
            .unwrap();
        rude.set_read_timeout(Some(PATIENCE)).unwrap();
        assert_eq!(std::io::Read::read(&mut rude, &mut [0; 64]).unwrap(), 0);
        // The others don't notice.
        desk.sync();
    }

    #[test]
    fn some_things_only_the_session_manager_may_ask_for() {
        let session = start(&["400x300"]);
        // The process that started this test, and not the test.
        session.call(|state| state.desktop.trust(std::os::unix::process::parent_id()));
        let mut desk = Desk::of(&session, "session");
        let displays = Vec::new();
        for question in [
            Box::new(|request| ToCompositor::Lock { request }) as Box<dyn FnOnce(u64) -> _>,
            Box::new(|request| ToCompositor::Token {
                request,
                app: "blender".into(),
            }),
            Box::new(|request| ToCompositor::SetDisplays {
                request,
                displays,
                projection: None,
            }),
        ] {
            let request = desk.client.ask(question);
            assert_eq!(desk.answer(request).unwrap_err().code, code::DENIED);
        }
        desk.client.send(&ToCompositor::SetKeyboard {
            layouts: "de".into(),
            variants: String::new(),
            keys: None,
        });
        desk.sync();
        assert_eq!(layouts(&session), ["English (US)"]);
        desk.client.send(&ToCompositor::SetShortcuts {
            list: vec![Shortcut {
                id: "b".into(),
                keys: "Super+B".into(),
                locks: false,
                always: false,
            }],
        });
        desk.watch(&[Topic::Shortcuts, Topic::Lock]);
        session.inputs([
            key_down(keys::SUPER),
            key_down(keys::B),
            key_up(keys::B),
            key_up(keys::SUPER),
        ]);
        desk.sync();
        assert!(
            !desk
                .lines
                .iter()
                .any(|line| matches!(line, ToProgram::Shortcut { .. }))
        );
        assert_eq!(desk.states(), [LockState::Open]);
    }

    #[test]
    fn shortcuts_reach_the_session_manager_and_super_whoever_listens() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "session");
        let list = [
            ("Super+B", "Super+B"),
            ("broken", "Super+NoSuchKey"),
            ("lock", "Super+L"),
        ];
        desk.client.send(&ToCompositor::SetShortcuts {
            list: list
                .map(|(id, keys)| Shortcut {
                    id: id.into(),
                    keys: keys.into(),
                    locks: false,
                    always: false,
                })
                .into(),
        });
        desk.watch(&[Topic::Shortcuts]);
        let mut search = Desk::of(&session, "search");
        search.watch(&[Topic::Super]);
        search.take();
        session.inputs([
            key_down(keys::SUPER),
            key_down(keys::B),
            key_up(keys::B),
            key_up(keys::SUPER),
        ]);
        desk.until("the shortcut arrives", |line| {
            (*line
                == ToProgram::Shortcut {
                    id: "Super+B".into(),
                })
            .then_some(())
        });
        search.sync();
        assert!(!search.lines.contains(&ToProgram::Super), "that was no tap");
        session.tap(keys::SUPER);
        search.until("the tap arrives", |line| {
            (*line == ToProgram::Super).then_some(())
        });

        // Never while the session is covered.
        search.take();
        desk.take();
        session.call(|state| state.cover());
        session.tap(keys::SUPER);
        session.inputs([
            key_down(keys::SUPER),
            key_down(keys::B),
            key_up(keys::B),
            key_up(keys::SUPER),
        ]);
        search.sync();
        desk.sync();
        assert!(!search.lines.contains(&ToProgram::Super));
        assert!(
            !desk
                .lines
                .iter()
                .any(|line| matches!(line, ToProgram::Shortcut { .. }))
        );
    }

    #[test]
    fn a_tap_on_super_before_search_is_there_opens_it() {
        let session = start(&["800x600"]);
        let _app = session.app();
        let mut search = Desk::of(&session, "search");
        session.tap(keys::SUPER);
        search.watch(&[Topic::Super]);
        search.sync();
        let taps = |desk: &Desk| {
            let lines = desk.lines.iter();
            lines.filter(|line| **line == ToProgram::Super).count()
        };
        assert_eq!(taps(&search), 1);
        let mut other = Desk::of(&session, "other");
        other.watch(&[Topic::Super]);
        other.sync();
        assert_eq!(taps(&other), 0, "only once");
    }

    #[test]
    fn a_tap_on_super_closes_a_menu_so_that_search_gets_the_keys() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 0, 0);
        session.click(10.0, 10.0);
        app.until("the click arrives", |app| {
            app.saw(&Seen::Button(LEFT, false))
        });
        let place = app::Place {
            anchor: (0, 0, 10, 10),
            size: (50, 50),
            reactive: false,
        };
        let serial = app.notes.press;
        app.popup("Menu", "One", place, GREEN, Some(serial));
        let mut desk = Desk::of(&session, "search");
        desk.watch(&[Topic::Super]);
        session.tap(keys::SUPER);
        app.until("the menu closes", |app| {
            app.saw(&Seen::PopupDone("Menu".into()))
        });
        let mut search = Part::connect(&session.shell_socket());
        search.layer("search", overlay().with_keys(), GREEN);
        search.until("Search has the keyboard", |search| {
            search.saw(&Seen::KeyboardEnter("search".into()))
        });
    }

    #[test]
    fn a_tap_on_super_gives_the_taskbar_the_keyboard_for_its_menu() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        let mut parts = Part::connect(&session.shell_socket());
        let edge = Spot::new(Layer::Top, (0, 30)).at(Anchor::Bottom | Anchor::Left | Anchor::Right);
        parts.layer("taskbar", edge.with_keys(), GREEN);
        app.until("the window has the keyboard", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
        let mut desk = Desk::of(&session, "taskbar");
        desk.watch(&[Topic::Super]);
        session.tap(keys::SUPER);
        desk.until("the tap arrives", |line| {
            (*line == ToProgram::Super).then_some(())
        });
        parts.until("the taskbar has the keyboard", |parts| {
            parts.saw(&Seen::KeyboardEnter("taskbar".into()))
        });

        // Two letters at once: the first is for the menu, which opens Search with it, and Search gets the second one.
        let place = app::Place {
            anchor: (0, 0, 60, 30),
            size: (150, 200),
            reactive: false,
        };
        let serial = parts.notes.press;
        parts.menu("menu", "taskbar", place, serial, BLUE);
        session.tap(keys::A);
        session.tap(keys::B);
        parts.until("the menu gets the first letter", |parts| {
            parts.saw(&Seen::Key(keys::A, true))
        });
        parts.close("menu");
        let mut search = Part::connect(&session.shell_socket());
        search.layer("search", overlay().with_keys(), GREEN);
        search.until("Search gets the second letter", |search| {
            search.saw(&Seen::Key(keys::B, true))
        });
        parts.roundtrip();
        assert!(!parts.saw(&Seen::Key(keys::B, true)), "it was for Search");
    }

    #[test]
    fn letters_after_a_tap_on_super_wait_for_search() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        app.until("the window has the keyboard", |app| {
            app.saw(&Seen::KeyboardEnter("One".into()))
        });
        let mut desk = Desk::of(&session, "search");
        desk.watch(&[Topic::Super]);
        session.tap(keys::SUPER);
        session.tap(keys::B);
        desk.until("the tap arrives", |line| {
            (*line == ToProgram::Super).then_some(())
        });
        let mut search = Part::connect(&session.shell_socket());
        search.layer("search", overlay().with_keys(), GREEN);
        search.until("Search gets the letter", |search| {
            search.saw(&Seen::Key(keys::B, true)) && search.saw(&Seen::Key(keys::B, false))
        });
        app.roundtrip();
        assert!(!app.saw(&Seen::Key(keys::B, true)), "it was for Search");
        let is_front = |session: &Session| {
            let id = session.window("One");
            session.call(move |state| state.dress(id).unwrap().front)
        };
        assert!(!is_front(&session), "only the title of Search is in front");

        // It closes on the next tap, and what is typed then is for the window again.
        session.tap(keys::SUPER);
        session.tap(keys::B);
        search.close_layer("search");
        app.until("the window gets the letter", |app| {
            app.saw(&Seen::Key(keys::B, true))
        });
        assert!(is_front(&session), "the window is in front again");

        // And if nothing opens, it isn't lost either.
        app.take();
        session.tap(keys::SUPER);
        session.tap(keys::B);
        app.until("the window gets the letter in the end", |app| {
            app.saw(&Seen::Key(keys::B, true))
        });
    }

    #[test]
    fn windows_come_as_a_list_and_then_as_changes() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        app.window("Two", (100, 100), GREEN);
        session.put("One", 20, 30);
        let mut bar = Desk::of(&session, "taskbar");
        bar.watch(&[Topic::Windows]);
        let titles: Vec<_> = bar.windows().into_iter().map(|it| it.title).collect();
        assert_eq!(titles, ["One", "Two"], "the oldest first");
        let one = bar.window("One");
        assert_eq!(
            (one.bounds.x, one.bounds.y, one.bounds.width),
            (20.0, 30.0, 300.0)
        );
        assert_eq!(
            (one.minimized, one.active, one.visible),
            (false, false, true)
        );
        assert_eq!(one.pid, Some(std::process::id()));
        assert!(bar.window("Two").active);

        app.window("Three", (100, 100), BLUE);
        app.toplevel("Three").set_title("Drei".into());
        app.roundtrip();
        bar.sync();
        assert!(bar.window("Drei").active);
        assert!(!bar.window("Two").active);

        // What didn't change isn't told again.
        bar.take();
        app.paint("One", GREEN);
        bar.sync();
        assert!(
            !bar.lines
                .iter()
                .any(|line| matches!(line, ToProgram::WindowChanged { .. }))
        );
        app.close("Three");
        bar.sync();
        bar.until("a window closes", |line| match line {
            ToProgram::WindowClosed { id } => Some(*id),
            _ => None,
        });
    }

    #[test]
    fn a_window_that_is_dragged_is_told_once_it_is_let_go() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        session.put("One", 100, 100);
        let mut bar = Desk::of(&session, "taskbar");
        bar.watch(&[Topic::Windows]);
        bar.take();
        session.inputs([key_down(keys::SUPER), motion(150.0, 150.0), press(LEFT)]);
        for step in 0..20 {
            session.input(motion(160.0 + f64::from(step) * 10.0, 150.0));
        }
        assert_eq!(session.place("One").0, 300);
        bar.sync();
        let changes = |bar: &Desk| {
            let changed = |line: &&ToProgram| matches!(line, ToProgram::WindowChanged { .. });
            bar.lines.iter().filter(changed).count()
        };
        assert_eq!(changes(&bar), 0);
        session.inputs([release(LEFT), key_up(keys::SUPER)]);
        bar.sync();
        assert_eq!(changes(&bar), 1);
        assert_eq!(bar.window("One").bounds.x, 300.0);
    }

    /// The session manager does so for every shortcut that acts on a window.
    #[test]
    fn somebody_who_begins_to_watch_during_a_drag_takes_no_news_from_the_others() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        for title in ["One", "Two"] {
            app.window(title, (300, 200), RED);
        }
        session.put("One", 100, 100);
        session.put("Two", 450, 350);
        let mut bar = Desk::of(&session, "taskbar");
        bar.watch(&[Topic::Windows]);
        session.click(150.0, 150.0);
        session.inputs([key_down(keys::SUPER), motion(150.0, 150.0), press(LEFT)]);
        session.input(motion(200.0, 150.0));
        app.close("Two");
        app.window("Three", (100, 100), GREEN);
        let mut other = Desk::of(&session, "session");
        other.watch(&[Topic::Windows]);
        session.input(motion(250.0, 150.0));
        session.inputs([release(LEFT), key_up(keys::SUPER)]);
        for desk in [&mut bar, &mut other] {
            desk.sync();
            let mut titles: Vec<_> = desk.windows().into_iter().map(|it| it.title).collect();
            titles.sort();
            assert_eq!(titles, ["One", "Three"]);
            assert_eq!(desk.window("One").bounds.x, 200.0);
        }
    }

    #[test]
    fn the_taskbar_minimizes_maximizes_and_closes_windows() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        app.window("Two", (100, 100), GREEN);
        let mut bar = Desk::of(&session, "taskbar");
        bar.watch(&[Topic::Windows]);
        let (one, two) = (bar.window("One").id, bar.window("Two").id);
        let send = |bar: &mut Desk, id: u64, action: WindowAction| {
            bar.client.send(&ToCompositor::Window { id, action });
        };
        send(&mut bar, one, WindowAction::Activate);
        bar.until_window("One", |it| it.active);
        send(&mut bar, one, WindowAction::Minimize);
        bar.until_window("One", |it| it.minimized && !it.visible);
        send(&mut bar, one, WindowAction::Maximize);
        bar.until_window("One", |it| it.maximized && it.active && !it.minimized);
        app.until("it is large", |app| app.size("One") == (800, 600));
        send(&mut bar, one, WindowAction::Minimize);
        bar.until_window("One", |it| it.minimized);
        send(&mut bar, one, WindowAction::Restore);
        bar.until_window("One", |it| it.maximized && it.active);
        send(&mut bar, one, WindowAction::Restore);
        bar.until_window("One", |it| !it.maximized);

        bar.client.send(&ToCompositor::ToggleDesktop);
        bar.until_window("One", |it| it.minimized);
        bar.until_window("Two", |it| it.minimized);
        bar.client.send(&ToCompositor::ToggleDesktop);
        bar.until_window("Two", |it| it.visible);
        bar.until_window("One", |it| it.active);

        send(&mut bar, two, WindowAction::Close);
        app.until("the app is asked to close it", |app| {
            app.saw(&Seen::CloseWindow("Two".into()))
        });
        // None of this breaks anything.
        for action in [WindowAction::Activate, WindowAction::Maximize] {
            send(&mut bar, 9999, action);
        }
        bar.sync();
        assert!(bar.window("One").active);
    }

    #[test]
    fn the_taskbar_gives_the_keyboard_back_after_everything_about_windows() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("One", (300, 200), RED);
        app.window("Two", (300, 200), BLUE);
        let mut bar = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        bar.layer(
            "taskbar",
            Spot::new(Layer::Top, (100, 50)).at(corner).with_keys(),
            GREEN,
        );
        let mut desk = Desk::of(&session, "taskbar");
        let [one, two] = ["One", "Two"].map(|title| session.window(title).0);
        let act = |id, action| ToCompositor::Window { id, action };
        for (front, line, next) in [
            ("Two", act(one, WindowAction::Activate), "One"),
            (
                "One",
                ToCompositor::WindowMenu {
                    id: two,
                    pinned: None,
                    properties: false,
                    explorer: false,
                },
                "One",
            ),
            ("One", act(one, WindowAction::Minimize), "Two"),
        ] {
            app.take();
            session.click(750.0, 10.0);
            app.until("the bar has the keyboard", |app| {
                app.saw(&Seen::KeyboardLeave(front.into()))
            });
            app.take();
            desk.client.send(&line);
            app.until("the window in front has it", |app| {
                app.saw(&Seen::KeyboardEnter(next.into()))
            });
        }
    }

    /// An app of Doma with a window called Home, and its connection.
    fn files(session: &Session) -> (App, Desk) {
        let mut app = session.app();
        app.prepare_window("Home", (300, 200), RED);
        name_window(&mut app, "Home", "explorer", "~");
        app.show_window("Home");
        (app, Desk::of(session, "explorer"))
    }

    fn new_folder() -> Commands {
        Commands {
            list: vec![MenuLine {
                id: "explorer.new-folder".into(),
                name: "New folder".into(),
                menu: "File".into(),
                keys: Some("Alt+N".into()),
            }],
        }
    }

    #[test]
    fn search_finds_the_commands_in_the_menus_of_a_window() {
        let session = start(&["800x600"]);
        // The page Displays of an app has a second connection, which knows nothing of windows.
        let mut other = Desk::of(&session, "files-displays");
        let (_app, mut files) = files(&session);
        files.sync();
        let id = session.window("Home").0;
        let mut search = Desk::of(&session, "search");
        search.watch(&[Topic::Windows]);
        assert!(search.window("Home").has_tree);

        let request = search
            .client
            .ask(|request| ToCompositor::Commands { request, id });
        let (asked, key) = files.until("the app is asked", |line| match line {
            ToProgram::Commands { request, window } => Some((*request, window.clone())),
            _ => None,
        });
        assert_eq!(key, "~", "in the words of the app");
        files.client.answer(asked, Ok(new_folder()));
        let list: Commands = serde_json::from_value(search.answer(request).unwrap()).unwrap();
        assert_eq!(list, new_folder());

        let command = "explorer.new-folder".to_owned();
        search
            .client
            .send(&ToCompositor::RunCommand { id, command });
        let (asked, id_, action) = files.until("the command arrives", |line| match line {
            ToProgram::Invoke {
                request,
                id,
                action,
                ..
            } => Some((*request, id.clone(), action.clone())),
            _ => None,
        });
        assert_eq!((&*id_, &*action), ("explorer.new-folder", "click"));
        files.client.answer(asked, Ok(()));

        // The window's own connection is asked first. If it is gone, the other one is, and it doesn't know.
        files.take();
        let request = search
            .client
            .ask(|request| ToCompositor::Commands { request, id });
        files.until("the app is asked", |line| line.request());
        drop(files);
        let asked = other.until("the other one is asked", |line| line.request());
        let refusal = Refusal::new(code::UNSUPPORTED, "Only displays here.");
        other.client.answer(asked, Err::<(), _>(refusal));
        let none = search.answer(request).unwrap();
        assert_eq!(
            serde_json::from_value::<Commands>(none).unwrap(),
            Commands::default()
        );
    }

    #[test]
    fn a_window_of_another_app_has_no_commands() {
        let session = start(&["800x600"]);
        let mut app = session.app();
        app.window("Firefox", (300, 200), RED);
        let id = session.window("Firefox").0;
        let mut search = Desk::of(&session, "search");
        let request = search
            .client
            .ask(|request| ToCompositor::Commands { request, id });
        let none = search.answer(request).unwrap();
        assert_eq!(
            serde_json::from_value::<Commands>(none).unwrap(),
            Commands::default()
        );
    }

    #[test]
    fn an_app_changes_its_own_window_by_its_key() {
        let session = start(&["800x600"]);
        let (app, mut files) = files(&session);
        files.client.send(&ToCompositor::OwnWindow {
            window: "~".into(),
            action: WindowAction::Minimize,
        });
        files.client.send(&ToCompositor::OwnWindow {
            window: "~/x".into(),
            action: WindowAction::Close,
        });
        files.sync();
        let id = session.window("Home");
        assert!(session.call(move |state| state.windows.wm.info(id).unwrap().minimized));
        assert!(!app.saw(&Seen::CloseWindow("Home".into())));
    }

    /// What was said last about these windows.
    fn sights<const N: usize>(desk: &mut Desk, names: [&str; N]) -> [Sight; N] {
        desk.sync();
        let list = desk.lines.iter().rev().find_map(|line| match line {
            ToProgram::Seen { list } => Some(list.clone()),
            _ => None,
        });
        let list = list.expect("a list");
        names.map(|name| list.iter().find(|seen| seen.app == name).unwrap().sight)
    }

    #[test]
    fn the_watcher_hears_which_windows_somebody_sees() {
        use Sight::{Front, Hidden, Part as Seen};
        let session = start(&["800x600"]);
        let mut apps = ["editor", "video", "mail"].map(|name| {
            let mut app = session.app();
            app.window(name, (300, 200), RED);
            app.toplevel(name).set_app_id(name.into());
            app.roundtrip();
            app
        });
        session.put("editor", 0, 40);
        session.put("video", 400, 40);
        session.put("mail", 0, 300);
        let mut watcher = Desk::of(&session, "watcher");
        watcher.watch(&[Topic::Seen]);
        let names = ["editor", "video", "mail"];
        assert_eq!(sights(&mut watcher, names), [Seen, Seen, Front]);

        // Exactly over the video. It isn't opaque, so far as anybody knows.
        session.put("mail", 400, 40);
        assert_eq!(sights(&mut watcher, names), [Seen, Seen, Front]);
        let surface = apps[2].surface("mail").clone();
        apps[2].opaque(&surface, (300, 200));
        apps[2].paint("mail", GREEN);
        apps[2].roundtrip();
        session.put("mail", 401, 40);
        assert_eq!(sights(&mut watcher, names), [Seen, Seen, Front]);
        session.put("mail", 400, 40);
        assert_eq!(sights(&mut watcher, names), [Seen, Hidden, Front]);
        // What it opens is in front of the window that covers it.
        let tip = app::Place {
            anchor: (0, 0, 10, 10),
            size: (50, 50),
            reactive: false,
        };
        apps[1].popup("Tip", "video", tip, BLUE, None);
        assert_eq!(sights(&mut watcher, names), [Seen, Seen, Front]);
        apps[1].close("Tip");
        assert_eq!(sights(&mut watcher, names), [Seen, Hidden, Front]);

        // A new title or picture is no news.
        watcher.take();
        apps[0].toplevel("editor").set_title("letter.txt".into());
        apps[0].paint("editor", GREEN);
        apps[0].roundtrip();
        watcher.sync();
        let news = watcher.take();
        assert!(
            !news
                .iter()
                .any(|line| matches!(line, ToProgram::Seen { .. })),
            "{news:?}"
        );

        let id = session.window("mail");
        session.call(move |state| state.minimize_window(id));
        let [editor, video, mail] = sights(&mut watcher, names);
        assert_eq!(mail, Hidden);
        assert!(matches!((editor, video), (Seen, Front) | (Front, Seen)));
        session.call(|state| state.cover());
        assert_eq!(sights(&mut watcher, names), [Hidden; 3]);
        session.call(|state| state.uncover());
        assert_eq!(sights(&mut watcher, names), [editor, video, Hidden]);
    }

    #[test]
    fn terminal_says_which_shell_its_window_shows() {
        let session = start(&["800x600"]);
        let (_app, mut files) = files(&session);
        let mut watcher = Desk::of(&session, "watcher");
        watcher.watch(&[Topic::Seen]);
        let mut runs = |pid: Option<u32>, window: &str| {
            let window = window.into();
            files.client.send(&ToCompositor::Runs { window, pid });
            files.sync();
            watcher.sync();
            let lines = watcher.lines.iter().rev();
            let mut lists = lines.filter_map(|line| match line {
                ToProgram::Seen { list } => Some(list),
                _ => None,
            });
            lists.next().unwrap()[0].runs
        };
        assert_eq!(runs(Some(4711), "~"), Some(4711));
        assert_eq!(runs(Some(12), "a window that isn't there"), Some(4711));
        assert_eq!(runs(None, "~"), None);
    }
    #[test]
    fn a_frame_can_be_wished_for_before_or_after_the_window_opens() {
        let session = start(&["800x600"]);
        let worn = |session: &Session, title: &str| {
            let id = session.window(title);
            session.call(move |state| {
                let dress = state.dress(id).unwrap();
                (dress.preview, dress.label)
            })
        };
        let words = |preview: bool, label: &str| (preview, label.to_owned());
        let frame = |window: Option<&str>, style: &str, label: Option<&str>| ToCompositor::Frame {
            window: window.map(Into::into),
            pid: window.is_none().then(std::process::id),
            style: style.into(),
            label: label.map(Into::into),
        };
        let mut desk = Desk::of(&session, "explorer");
        desk.client.send(&frame(Some("~"), "preview", None));
        desk.sync();
        let (mut app, _files) = files(&session);
        assert_eq!(worn(&session, "Home"), words(true, ""));
        desk.client.send(&frame(Some("~"), "window", None));
        desk.sync();
        assert_eq!(worn(&session, "Home"), words(false, ""));
        // All windows of a process, also later ones.
        desk.client.send(&frame(None, "preview", Some("Preview")));
        desk.sync();
        app.window("QEMU", (100, 100), BLUE);
        assert_eq!(worn(&session, "Home"), words(true, "Preview"));
        assert_eq!(worn(&session, "QEMU"), words(true, "Preview"));
    }

    #[test]
    fn the_keyboard_layout_can_be_chosen_on_the_lock_screen() {
        let session = start_with(&["400x300"], |options| {
            options.keyboard.layout = "us,de".into();
            options.locked = true;
        });
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, WHITE);
        let mut desk = Desk::of(&session, "lock");
        let group = |lock: &Part| {
            lock.last(|seen| match seen {
                Seen::Modifiers { group, .. } => Some(*group),
                _ => None,
            })
        };
        desk.client.send(&ToCompositor::SetLayout { layout: 1 });
        lock.until("the layout is German", |_| true);
        desk.sync();
        lock.roundtrip();
        assert_eq!(group(&lock), Some(1));
        // One that isn't set changes nothing.
        desk.client.send(&ToCompositor::SetLayout { layout: 7 });
        desk.sync();
        lock.roundtrip();
        assert_eq!(group(&lock), Some(1));
    }

    #[test]
    fn the_taskbar_hears_which_layouts_there_are_and_which_is_in_use() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Keyboard]);
        let mut hears = |names: &[&str], current: u32| {
            let wanted: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            desk.until("the layouts", |line| match line {
                ToProgram::Keyboard {
                    layouts,
                    current: now,
                } => (*layouts == wanted && *now == current).then_some(()),
                _ => None,
            });
        };
        hears(&["English (US)"], 0);
        let mut client = Desk::of(&session, "session");
        client.client.send(&ToCompositor::SetKeyboard {
            layouts: "us,de".into(),
            variants: ",".into(),
            keys: None,
        });
        hears(&["English (US)", "German"], 0);
        client.client.send(&ToCompositor::SetLayout { layout: 1 });
        hears(&["English (US)", "German"], 1);
        session.inputs([key_down(keys::SUPER), key_down(keys::SPACE)]);
        session.inputs([key_up(keys::SPACE), key_up(keys::SUPER)]);
        hears(&["English (US)", "German"], 0);
    }

    /// A password is typed there, too.
    #[test]
    fn the_keys_for_the_next_layout_work_on_the_lock_screen() {
        let session = start_with(&["400x300"], |options| {
            options.keyboard.layout = "us,de".into();
            options.locked = true;
        });
        let mut lock = Part::connect(&session.shell_socket());
        lock.lock_and_cover(1, WHITE);
        session.inputs([key_down(keys::SUPER), key_down(keys::SPACE)]);
        session.inputs([key_up(keys::SPACE), key_up(keys::SUPER)]);
        lock.roundtrip();
        let group = lock.last(|seen| match seen {
            Seen::Modifiers { group, .. } => Some(*group),
            _ => None,
        });
        assert_eq!(group, Some(1));
    }

    /// The names of the keyboard layouts that are set, in order.
    fn layouts(session: &Session) -> Vec<String> {
        session.call(|state| {
            let keyboard = state.seat.keyboard().clone();
            keyboard.with_xkb_state(state, |context| {
                let xkb = context.xkb().lock().unwrap();
                let names = xkb.layouts().map(|layout| xkb.layout_name(layout));
                names.map(str::to_owned).collect()
            })
        })
    }

    #[test]
    fn the_session_manager_sets_other_keyboard_layouts() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "session");
        let mut set = |new: &str, variants: &str| {
            desk.client.send(&ToCompositor::SetKeyboard {
                layouts: new.into(),
                variants: variants.into(),
                keys: None,
            });
            desk.sync();
            layouts(&session)
        };
        let both = ["English (US)", "German (no dead keys)"];
        assert_eq!(set("us,de", ",nodeadkeys"), both);
        // One that doesn't exist takes none of the others away.
        assert_eq!(set("us,klingon-from-nowhere", ","), both);
        assert_eq!(set("de", ""), ["German"]);
    }

    #[test]
    fn the_session_manager_sets_what_the_profile_has_for_displays() {
        let session = start(&["800x600", "400x300"]);
        let mut desk = Desk::of(&session, "session");
        desk.watch(&[Topic::Displays]);
        let mut wanted = desk.until("it knows them", |line| match line {
            ToProgram::Displays { list, .. } => Some(list.clone()),
            _ => None,
        });
        // The second one is to the left now, and at the office there is another one.
        wanted[0].x = 400;
        wanted[1].x = 0;
        wanted.push(doma_desktop::Display {
            main: false,
            name: "Office".into(),
            x: 1200,
            ..wanted[0].clone()
        });
        let mut set = |displays: Vec<doma_desktop::Display>| {
            let request = desk.client.ask(|request| ToCompositor::SetDisplays {
                request,
                displays,
                projection: None,
            });
            desk.answer(request).unwrap();
            assert_eq!(session.call(|state| state.displays_on_trial()), None);
            let place = |it: doma_screens::protocol::Display| (it.name, it.x);
            let now = session.call(|state| state.displays.described());
            now.into_iter().map(place).collect::<Vec<_>>()
        };
        let place = |name: &str, x: i32| (name.to_owned(), x);
        assert_eq!(
            set(wanted.clone()),
            [place("HEADLESS-1", 400), place("HEADLESS-2", 0)]
        );
        wanted[1].on = false;
        assert_eq!(set(wanted), [place("HEADLESS-1", 400)]);

        for warmth in [Some(3400), None] {
            desk.client.send(&ToCompositor::NightLight { warmth });
            desk.sync();
            assert_eq!(session.call(|state| state.displays.warmth), warmth);
        }
    }

    #[test]
    fn a_layout_of_displays_goes_back_by_itself() {
        let session = start(&["800x600"]);
        let mut settings = Desk::of(&session, "settings");
        settings.watch(&[Topic::Displays]);
        let shown = |line: &ToProgram| match line {
            ToProgram::Displays {
                list,
                unconfirmed,
                seconds,
                screens,
                ..
            } => Some((list.clone(), *unconfirmed, *seconds, screens.clone())),
            _ => None,
        };
        let (before, unconfirmed, seconds, screens) = settings.until("it knows them", shown);
        assert_eq!((unconfirmed, seconds), (false, None));
        assert_eq!(
            (before.len(), before[0].width, before[0].on),
            (1, 800, true)
        );
        assert_eq!(screens[0].name, DISPLAY);
        assert!(
            screens[0]
                .modes
                .iter()
                .any(|mode| (mode.width, mode.height) == (800, 600))
        );

        // Nobody can see anything any more, and the one who asked is gone.
        settings.take();
        let mut dark = before.clone();
        dark[0].on = false;
        let request = settings.client.ask(|request| ToCompositor::TryDisplays {
            request,
            displays: dark,
            seconds: 1,
        });
        settings.answer(request).unwrap();
        let (list, unconfirmed, seconds, _) = settings.until("it is on trial", shown);
        assert_eq!((list.len(), unconfirmed, seconds), (0, true, Some(1)));
        drop(settings);
        let mut next = Desk::of(&session, "settings");
        next.watch(&[Topic::Displays]);
        next.until("the old one is back", |line| {
            shown(line).filter(|(list, unconfirmed, ..)| *list == before && !unconfirmed)
        });
        let request = next
            .client
            .ask(|request| ToCompositor::KeepDisplays { request });
        let refusal = next.answer(request).unwrap_err();
        assert_eq!(
            refusal.message,
            "The time was up, so the previous layout is back."
        );
    }

    #[test]
    fn a_layout_that_is_confirmed_stays() {
        let session = start(&["800x600"]);
        let mut settings = Desk::of(&session, "settings");
        settings.watch(&[Topic::Displays]);
        let mut displays = settings.until("it knows them", |line| match line {
            ToProgram::Displays { list, .. } => Some(list.clone()),
            _ => None,
        });
        displays[0].scale = 2.0;
        displays[0].rotation = 90;
        for seconds in [100, 200] {
            let displays = displays.clone();
            let request = settings.client.ask(|request| ToCompositor::TryDisplays {
                request,
                displays,
                seconds,
            });
            settings.answer(request).unwrap();
        }
        let request = settings
            .client
            .ask(|request| ToCompositor::KeepDisplays { request });
        settings.answer(request).unwrap();
        let now = session.call(|state| state.displays.described());
        assert_eq!((now[0].scale, now[0].rotation), (2.0, 90));
        // An impossible one is refused in words, and nothing happens.
        displays[0].scale = 100.0;
        let request = settings.client.ask(|request| ToCompositor::TryDisplays {
            request,
            displays,
            seconds: 5,
        });
        let refusal = settings.answer(request).unwrap_err();
        assert!(refusal.message.contains("scale"), "{refusal}");
        assert_eq!(session.call(|state| state.displays.described()), now);
    }

    #[test]
    fn the_session_should_end_when_the_outer_window_is_closed() {
        let session = start(&["400x300"]);
        let mut desk = Desk::of(&session, "session");
        desk.sync();
        session.call(|state| state.leave("sign-out"));
        let how = desk.until("the session manager hears it", |line| match line {
            ToProgram::Leave { how } => Some(how.clone()),
            _ => None,
        });
        assert_eq!(how, "sign-out");
    }

    #[test]
    fn at_rest_nobody_wakes_up() {
        let session = start(&["800x600"]);
        let (mut app, mut files) = files(&session);
        let mut parts = Part::connect(&session.shell_socket());
        let corner = Anchor::Top | Anchor::Right;
        parts.layer(
            "taskbar",
            Spot::new(Layer::Top, (100, 50)).at(corner),
            GREEN,
        );
        let mut bar = Desk::of(&session, "taskbar");
        bar.watch(&[Topic::Windows, Topic::Super, Topic::Lock, Topic::Displays]);
        app.paint("Home", BLUE);
        files.sync();
        bar.sync();
        session.rest();
        let mut before = session.sleeps();
        loop {
            session.quiet(MOMENT);
            let now = session.sleeps();
            if now == before {
                break;
            }
            before = now;
        }
        session.quiet(Duration::from_secs(2));
        assert_eq!(session.sleeps(), before, "the compositor woke up at rest");
        assert!(!bar.read(Instant::now()), "{:?}", bar.lines);
    }
}

mod handover {
    use super::*;

    /// So that a restored window has a frame like any other one.
    struct Framed;

    impl Decor for Framed {
        fn frames(&self) -> Frames {
            Bare.frames()
        }
        fn paint(&mut self, _: &Dress, _: f64) -> Vec<Paint> {
            Vec::new()
        }
        fn controls(&self, _: &Dress) -> Vec<doma_screens::protocol::Node> {
            Vec::new()
        }
        fn forget(&mut self, _: WindowId) {}
    }

    /// The session manager, played by this test, and a real compositor.
    struct Real {
        folder: PathBuf,
        sockets: Vec<(&'static str, OwnedFd)>,
        child: Option<Child>,
    }

    impl Real {
        fn new(folder: &Path) -> Real {
            let listen = |name: &str| {
                let listener = UnixListener::bind(folder.join(name)).unwrap();
                listener.set_nonblocking(true).unwrap();
                OwnedFd::from(listener)
            };
            Real {
                folder: folder.to_owned(),
                sockets: vec![
                    ("--wayland-fd", listen("apps")),
                    ("--shell-fd", listen("shell")),
                    ("--desktop-fd", listen("desktop.sock")),
                ],
                child: None,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.folder.join(name)
        }

        fn start(&mut self, more: &[&str]) {
            let (ready, writer) = rustix::pipe::pipe().unwrap();
            let pass = |descriptor: &OwnedFd| {
                fcntl_setfd(descriptor, FdFlags::empty()).unwrap();
                descriptor.as_raw_fd().to_string()
            };
            let mut command = Command::new(env!("CARGO_BIN_EXE_doma-compositor"));
            command
                .env_clear()
                .env("XDG_RUNTIME_DIR", &self.folder)
                .env("DOMA_LOG", "warn")
                .args(["--backend", "headless", "--display", "800x600"])
                .args(["--ready-fd", &pass(&writer), "--state"])
                .arg(self.path("state"))
                .args(more)
                .stdin(Stdio::null());
            for (option, socket) in &self.sockets {
                command.args([option, &*pass(socket)]);
            }
            self.child = Some(command.spawn().expect("the compositor"));
            drop(writer);
            assert!(
                readable(&ready, Instant::now() + PATIENCE),
                "it isn't ready"
            );
            let mut line = String::new();
            BufReader::new(File::from(ready))
                .read_line(&mut line)
                .unwrap();
            assert!(line.contains("\"pid\""), "{line}");
        }

        fn desk(&self) -> Desk {
            Desk::connect(&self.path("desktop.sock"), "session")
        }

        fn pid(&self) -> Pid {
            Pid::from_raw(self.child.as_ref().unwrap().id() as i32).unwrap()
        }

        fn stop(&mut self) {
            kill_process(self.pid(), Signal::TERM).unwrap();
            let status = self.child.take().unwrap().wait().unwrap();
            assert_eq!(status.code(), Some(0));
        }

        fn crash(&mut self) {
            kill_process(self.pid(), Signal::KILL).unwrap();
            self.child.take().unwrap().wait().unwrap();
        }
    }

    impl Drop for Real {
        fn drop(&mut self) {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn open(app: &mut App, title: &str, key: &str) {
        app.prepare_window(title, (200, 100), RED);
        name_window(app, title, "explorer", key);
        app.show_window(title);
    }

    fn know(desk: &mut Desk) -> Vec<Window> {
        desk.take();
        desk.watch(&[Topic::Windows]);
        desk.windows()
    }

    /// Acceptance test 23, for what the compositor does and with one of Doma's own apps.
    #[test]
    fn windows_are_back_in_their_place_in_the_next_compositor() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = Real::new(folder.path());
        session.start(&[]);
        let mut desk = session.desk();
        let mut app = App::connect(&session.path("apps"));
        for (title, key) in [
            ("Home", "~"),
            ("Projects", "~/Projects"),
            ("Music", "~/Music"),
        ] {
            open(&mut app, title, key);
        }
        let before = know(&mut desk);
        let id = |title: &str| before.iter().find(|it| it.title == title).unwrap().id;
        let (home, music) = (id("Home"), id("Music"));
        for (id, action) in [
            (home, WindowAction::Maximize),
            (music, WindowAction::Minimize),
        ] {
            desk.client.send(&ToCompositor::Window { id, action });
        }
        desk.sync();
        let large = |app: &mut App| {
            app.until("it is large", |app| app.size("Home").0 == 800);
            // And the compositor has got that picture.
            app.roundtrip();
        };
        large(&mut app);
        let before = know(&mut desk);
        // As the session manager does it: first the apps end, so that they can save, and then the compositor.
        drop(app);
        while !know(&mut desk).is_empty() {}
        session.stop();

        session.start(&[]);
        let mut desk = session.desk();
        assert_eq!(know(&mut desk), [], "nobody sees a window without its app");
        let mut app = App::connect(&session.path("apps"));
        // In another order than before.
        for (title, key) in [
            ("Music", "~/Music"),
            ("Home", "~"),
            ("Projects", "~/Projects"),
        ] {
            open(&mut app, title, key);
        }
        large(&mut app);
        let after = know(&mut desk);
        let same = |window: &Window| Window {
            has_tree: false,
            ..window.clone()
        };
        let sorted = |windows: &[Window]| {
            let mut windows: Vec<_> = windows.iter().map(same).collect();
            windows.sort_by_key(|it| it.id);
            windows
        };
        assert_eq!(sorted(&after), sorted(&before));
        // And once more after a crash, which nobody could prepare for.
        session.crash();
        drop(app);
        session.start(&[]);
        let mut desk = session.desk();
        let mut app = App::connect(&session.path("apps"));
        open(&mut app, "Home", "~");
        open(&mut app, "Projects", "~/Projects");
        let after = know(&mut desk);
        let home = after.iter().find(|it| it.title == "Home").unwrap();
        assert!(home.maximized, "{after:#?}");
        session.stop();
    }

    #[test]
    fn a_locked_session_stays_covered_across_a_replacement() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = Real::new(folder.path());
        session.start(&[]);
        let mut desk = session.desk();
        desk.watch(&[Topic::Lock]);
        let mut screen = lock::LockScreen::start(&session.path("shell"));
        desk.client
            .send(&ToCompositor::LockScreen { pid: screen.pid() });
        screen.order("lock");
        screen.order("wait");
        screen.says("locked");
        desk.until_state(LockState::Locked);
        session.stop();
        while desk.read(Instant::now() + MOMENT) {}
        assert!(desk.gone);
        assert!(
            !desk.states()[1..].contains(&LockState::Open),
            "{:?}",
            desk.states()
        );
        drop(screen);

        session.start(&["--locked"]);
        let mut desk = session.desk();
        desk.watch(&[Topic::Lock]);
        assert_eq!(desk.states(), [LockState::Abandoned]);
        let mut screen = lock::LockScreen::start(&session.path("shell"));
        desk.client
            .send(&ToCompositor::LockScreen { pid: screen.pid() });
        for order in ["lock", "wait", "unlock"] {
            screen.order(order);
        }
        screen.says("locked");
        screen.says("unlocked");
        desk.until_state(LockState::Open);
        session.stop();
    }

    #[test]
    fn a_token_and_shortcuts_come_and_go_as_the_page_says() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = Real::new(folder.path());
        session.start(&[]);
        let mut desk = session.desk();
        let request = desk.client.ask(|request| ToCompositor::Token {
            request,
            app: "blender".into(),
        });
        let token: doma_desktop::Token =
            serde_json::from_value(desk.answer(request).unwrap()).unwrap();
        assert!(!token.token.is_empty());
        desk.client
            .send(&ToCompositor::NightLight { warmth: Some(3400) });
        let request = desk.client.ask(|request| ToCompositor::Lock { request });
        desk.answer(request).unwrap();
        assert_eq!(desk.states(), [LockState::Covered]);
        session.stop();
    }

    /// Where a window of Explorer opens: the corner of its content.
    fn place(session: &Session, title: &str) -> (i32, i32) {
        let (x, y, ..) = session.place(title);
        (x, y)
    }

    /// Somebody who types with the second one goes on with it, also on the lock screen.
    #[test]
    fn the_keyboard_layout_stays_when_the_desktop_is_replaced() {
        let state = tempfile::tempdir().unwrap();
        let with = |layouts: &str| {
            let (folder, layouts) = (state.path().to_owned(), layouts.to_owned());
            start_with(&["400x300"], |options| {
                options.state = Some(folder);
                options.keyboard.layout = layouts;
            })
        };
        let in_use = |session: &Session| {
            session.call(|state| {
                let keyboard = state.seat.keyboard().clone();
                keyboard.with_xkb_state(state, |context| {
                    let xkb = context.xkb().lock().unwrap();
                    xkb.layout_name(xkb.active_layout()).to_owned()
                })
            })
        };
        let session = with("us,de");
        session.call(|state| state.next_layout());
        session.stop();
        let session = with("us,fr,de");
        assert_eq!(in_use(&session), "German");
        session.stop();
        let session = with("us,fr");
        assert_eq!(in_use(&session), "English (US)");
        session.stop();
    }

    #[test]
    fn places_outlive_the_session_and_windows_do_not() {
        let state = tempfile::tempdir().unwrap();
        let folder = state.path().join("windows");
        let with = |folder: &Path| {
            let folder = folder.to_owned();
            let session = start_with(&["800x600"], |options| options.state = Some(folder));
            session.call(|state| state.set_decor(Box::new(Framed)));
            session
        };
        let session = with(&folder);
        let mut app = session.app();
        open(&mut app, "Projects", "~/Projects");
        open(&mut app, "Music", "~/Music");
        let music = session.window("Music");
        session.call(move |state| {
            state.windows.wm.minimize(music);
            state.windows_changed();
        });
        session.put("Projects", 222, 111);
        session.stop();
        let files: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(files.len(), 2, "{files:?}");

        // The next day: another session manager.
        let saved = folder.join("windows.json");
        let text = std::fs::read_to_string(&saved).unwrap();
        let mut windows: serde_json::Value = serde_json::from_str(&text).unwrap();
        windows["session"] = "1-1".into();
        std::fs::write(&saved, windows.to_string()).unwrap();
        let session = with(&folder);
        assert_eq!(session.call(|state| state.windows.wm.missing().count()), 0);
        let mut app = session.app();
        open(&mut app, "Projects", "~/Projects");
        assert_eq!(place(&session, "Projects"), (222, 111));
        session.stop();

        // Damaged files cost nothing but the memory.
        std::fs::write(&saved, "{\"windows\":[{").unwrap();
        std::fs::write(folder.join("places.json"), [0xff; 100]).unwrap();
        let session = with(&folder);
        let mut app = session.app();
        open(&mut app, "Projects", "~/Projects");
        session.stop();
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok());
    }
}
