//! Anything can happen, in any order: apps open, draw, change their mind and vanish, while somebody drags, clicks, types and
//! plugs in displays. With the tabs of the design, and over the real wire.
//!
//! After every few steps, what was drawn bit by bit has to look like a picture that is drawn from nothing. At the end, the
//! compositor rests and has kept nothing.
//!
//! The steps come from a number, so the same number takes the same steps. `DOMA_SEED` sets the first one and `DOMA_ROUNDS` how
//! many follow it: `DOMA_ROUNDS=500 cargo test -p doma-compositor --test anything` goes on for a while.

mod common;

use std::{fmt::Write as _, sync::Arc};

use common::{app::Place, keys, *};
use doma_compositor::{
    frame::Frames,
    notice::Notice,
    options::parse_display,
    picture::Picture,
    scene::View,
    seat::{Input, LEFT, MIDDLE, RIGHT},
    wm::WindowId,
};
use doma_look::LookPlace;
use smithay::wayland::compositor::with_states;
use wayland_client::delegate_noop;
use wayland_protocols::xdg::{
    dialog::v1::client::{xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1},
    toplevel_icon::v1::client::{
        xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1,
        xdg_toplevel_icon_v1::XdgToplevelIconV1,
    },
};

delegate_noop!(app::Notes: ignore XdgToplevelIconManagerV1);
delegate_noop!(app::Notes: XdgToplevelIconV1);
delegate_noop!(app::Notes: XdgWmDialogV1);
delegate_noop!(app::Notes: XdgDialogV1);

/// The same number gives the same throws (SplitMix64).
struct Dice(u64);

impl Dice {
    fn throw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From `low` to just below `high`.
    fn between(&mut self, low: i32, high: i32) -> i32 {
        low + (self.throw() % (high - low) as u64) as i32
    }

    fn pick<T: Clone>(&mut self, of: &[T]) -> Option<T> {
        (!of.is_empty()).then(|| of[(self.throw() % of.len() as u64) as usize].clone())
    }

    fn color(&mut self) -> [u8; 4] {
        [RED, GREEN, BLUE, WHITE][(self.throw() % 4) as usize]
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.throw().is_multiple_of(one_in)
    }
}

struct Program {
    app: app::App,
    windows: Vec<String>,
    /// A window and the menu that hangs on it.
    menus: Vec<(String, String)>,
}

/// A desktop with somebody who does whatever comes to mind.
struct Chaos {
    session: Session,
    dice: Dice,
    programs: Vec<Program>,
    names: u32,
    /// What is held down.
    buttons: Vec<u32>,
    keys: Vec<u32>,
    fingers: Vec<u32>,
    log: String,
}

const MOST_WINDOWS: usize = 12;

fn desk(displays: &[&str]) -> Session {
    let session = Session::with(displays, |options| {
        options.backdrop = [0.4, 0.5, 0.6];
    });
    session.call(|state| {
        let tabs = Frames::new(&LookPlace::find()).expect("the look of the design");
        state.set_decor(Box::new(tabs));
    });
    session
}

impl Chaos {
    fn new(seed: u64) -> Chaos {
        Chaos {
            session: desk(&["900x700"]),
            dice: Dice(seed),
            programs: Vec::new(),
            names: 0,
            buttons: Vec::new(),
            keys: Vec::new(),
            fingers: Vec::new(),
            log: String::new(),
        }
    }

    fn note(&mut self, what: std::fmt::Arguments<'_>) {
        self.log.write_fmt(what).unwrap();
        self.log.push('\n');
    }

    fn name(&mut self, kind: &str) -> String {
        self.names += 1;
        format!("{kind}{}", self.names)
    }

    /// Some window of some program.
    fn some_window(&mut self) -> Option<(usize, String)> {
        let all: Vec<(usize, String)> = self
            .programs
            .iter()
            .enumerate()
            .flat_map(|(at, program)| program.windows.iter().map(move |name| (at, name.clone())))
            .collect();
        self.dice.pick(&all)
    }

    /// One that the compositor shows, as the taskbar would name it.
    fn some_id(&mut self) -> Option<WindowId> {
        let all = self.session.call(|state| {
            state
                .windows
                .wm
                .windows()
                .map(|info| info.id)
                .collect::<Vec<_>>()
        });
        self.dice.pick(&all)
    }

    fn spot(&mut self) -> (f64, f64) {
        (
            f64::from(self.dice.between(-20, 1700)),
            f64::from(self.dice.between(-20, 900)),
        )
    }

    fn open(&mut self) {
        let count: usize = self.programs.iter().map(|it| it.windows.len()).sum();
        if count >= MOST_WINDOWS {
            return;
        }
        if self.programs.len() < 3 {
            self.programs.push(Program {
                app: self.session.app(),
                windows: Vec::new(),
                menus: Vec::new(),
            });
        }
        let at = self.dice.between(0, self.programs.len() as i32) as usize;
        let name = self.name("W");
        let size = (self.dice.between(1, 700), self.dice.between(1, 500));
        let color = self.dice.color();
        let kind = self.dice.between(0, 8);
        self.note(format_args!("{at} opens {name}, {size:?}, {kind}"));
        let program = &mut self.programs[at];
        let parent = program.windows.last().cloned();
        program.app.prepare_window(&name, size, color);
        let toplevel = program.app.toplevel(&name).clone();
        match (kind, parent) {
            (0, _) => {
                toplevel.set_min_size(size.0, size.1);
                toplevel.set_max_size(size.0, size.1);
            }
            (1, Some(parent)) => toplevel.set_parent(Some(program.app.toplevel(&parent))),
            (2, _) => toplevel.set_maximized(),
            (3, _) => toplevel.set_fullscreen(None),
            _ => {}
        }
        program.app.show_window(&name);
        program.windows.push(name);
    }

    fn close(&mut self) {
        let Some((at, name)) = self.some_window() else {
            return;
        };
        self.note(format_args!("{at} closes {name}"));
        let program = &mut self.programs[at];
        let menus = program.menus.extract_if(.., |(on, _)| *on == name);
        for (_, menu) in menus.collect::<Vec<_>>() {
            program.app.close(&menu);
        }
        program.app.close(&name);
        program.windows.retain(|other| *other != name);
    }

    fn draw(&mut self) {
        let Some((at, name)) = self.some_window() else {
            return;
        };
        let color = self.dice.color();
        let whole = self.dice.chance(2);
        self.note(format_args!("{at} draws {name}, {whole}"));
        let app = &mut self.programs[at].app;
        if whole {
            app.paint(&name, color);
        } else {
            let (width, height) = app.size(&name);
            app.paint_part(&name, (width / 3, height / 3, width / 3, 7), color);
        }
    }

    fn menu(&mut self) {
        let Some((at, name)) = self.some_window() else {
            return;
        };
        let old = self.programs[at]
            .menus
            .iter()
            .position(|(on, _)| *on == name);
        if let Some(old) = old {
            let (_, menu) = self.programs[at].menus.remove(old);
            self.note(format_args!("{at} closes the menu {menu}"));
            return self.programs[at].app.close(&menu);
        }
        let menu = self.name("M");
        let place = Place {
            anchor: (0, 0, 20, 20),
            size: (self.dice.between(10, 300), self.dice.between(10, 400)),
            reactive: self.dice.chance(2),
        };
        self.note(format_args!("{at} opens the menu {menu} on {name}"));
        let color = self.dice.color();
        let program = &mut self.programs[at];
        program.app.popup(&menu, &name, place, color, None);
        program.menus.push((name, menu));
    }

    fn wish(&mut self) {
        let Some((at, name)) = self.some_window() else {
            return;
        };
        let wish = self.dice.between(0, 7);
        self.note(format_args!("{at} wishes {wish} for {name}"));
        let program = &mut self.programs[at];
        let toplevel = program.app.toplevel(&name);
        match wish {
            0 => toplevel.set_maximized(),
            1 => toplevel.unset_maximized(),
            2 => toplevel.set_fullscreen(None),
            3 => toplevel.unset_fullscreen(),
            4 => toplevel.set_minimized(),
            5 => toplevel.set_title("Another title, and a long one".into()),
            _ => toplevel.set_title(String::new()),
        }
    }

    fn point(&mut self) {
        let (x, y) = self.spot();
        self.note(format_args!("the pointer goes to {x}, {y}"));
        self.session.input(motion(x, y));
    }

    fn button(&mut self) {
        let button = self.dice.pick(&[LEFT, LEFT, LEFT, RIGHT, MIDDLE]).unwrap();
        let held = self.buttons.iter().position(|other| *other == button);
        self.note(format_args!("button {button:#x}, {}", held.is_none()));
        match held {
            Some(at) => {
                self.buttons.remove(at);
                self.session.input(release(button));
            }
            None => {
                self.buttons.push(button);
                self.session.input(press(button));
            }
        }
    }

    /// Takes a window by its tab, moves it about, and perhaps lets it go on the tab of another one.
    fn drag(&mut self) {
        let (Some(id), Some(onto)) = (self.some_id(), self.some_id()) else {
            return;
        };
        self.let_go();
        let logo = self.dice.chance(3);
        let edge = self.dice.chance(3);
        self.note(format_args!(
            "drags {id} to {onto}, super {logo}, edge {edge}"
        ));
        let tab = move |state: &mut doma_compositor::state::State, id| {
            let info = state.windows.wm.info(id)?;
            let tab = info.tab;
            Some(((tab.x, tab.y, tab.width, tab.height), info.content))
        };
        let Some((from, content)) = self.session.call(move |state| tab(state, id)) else {
            return;
        };
        let (x, y) = if edge {
            (content.right() + 1, content.bottom() + 1)
        } else {
            (from.0 + from.2 / 2, from.1 + from.3 / 2)
        };
        if logo {
            self.press_key(keys::SUPER);
        }
        self.session
            .inputs([motion(f64::from(x), f64::from(y)), press(LEFT)]);
        self.buttons.push(LEFT);
        for _ in 0..self.dice.between(1, 6) {
            let (x, y) = self.spot();
            self.session.input(motion(x, y));
            self.everybody_answers();
        }
        if self.dice.chance(2)
            && let Some((to, _)) = self.session.call(move |state| tab(state, onto))
        {
            let (x, y) = (to.0 + to.2 / 4, to.1 + to.3 / 2);
            self.session.input(motion(f64::from(x), f64::from(y)));
        }
        if self.dice.chance(4) {
            self.session.tap(keys::ESC);
        }
        if !self.dice.chance(5) {
            self.let_go();
        }
    }

    fn press_key(&mut self, key: u32) {
        if !self.keys.contains(&key) {
            self.keys.push(key);
            self.session.input(key_down(key));
        }
    }

    fn type_keys(&mut self) {
        const KEYS: &[&[u32]] = &[
            &[keys::A],
            &[keys::ESC],
            &[keys::SUPER],
            &[keys::SUPER, keys::TAB],
            &[keys::SUPER, keys::SHIFT, keys::TAB],
            &[keys::CTRL, keys::ALT, keys::RIGHT_ARROW],
            &[keys::CTRL, keys::ALT, keys::LEFT_ARROW],
        ];
        let combination = self.dice.pick(KEYS).unwrap();
        self.note(format_args!("types {combination:?}"));
        for key in combination {
            self.press_key(*key);
        }
        if !self.dice.chance(5) {
            self.release_keys();
        }
    }

    fn release_keys(&mut self) {
        for key in std::mem::take(&mut self.keys).into_iter().rev() {
            self.session.input(key_up(key));
        }
    }

    fn let_go(&mut self) {
        for button in std::mem::take(&mut self.buttons) {
            self.session.input(release(button));
        }
        self.release_keys();
    }

    fn touch(&mut self) {
        let (x, y) = self.spot();
        let finger = self.dice.between(0, 3) as u32;
        let down = self.fingers.contains(&finger);
        self.note(format_args!("finger {finger}, {down}, {x}, {y}"));
        if !down {
            self.fingers.push(finger);
            self.session.input(finger_down(finger, x, y));
        } else if self.dice.chance(3) {
            self.fingers.retain(|other| *other != finger);
            self.session.input(finger_up(finger));
        } else {
            self.session.input(finger_move(finger, x, y));
        }
        self.session.input(Input::FingerFrame);
    }

    /// What the taskbar and Search do.
    fn arrange(&mut self) {
        let (Some(id), Some(onto)) = (self.some_id(), self.some_id()) else {
            return;
        };
        let what = self.dice.between(0, 7);
        let workspace = self.dice.between(0, 4) as u32;
        self.note(format_args!("arranges {what}: {id}, {onto}, {workspace}"));
        self.session.call(move |state| {
            let wm = &mut state.windows.wm;
            // Refused for dialogs and for windows that are in one stack already.
            let _ = match what {
                0 => wm.stack(id, onto, None),
                1 => wm.send_to_workspace(id, workspace),
                2 => wm.switch_workspace(workspace),
                _ => Ok(()),
            };
            match what {
                3 => wm.unstack(id),
                4 => wm.send_to_back(id),
                5 => wm.minimize(id),
                6 => wm.activate(id),
                _ => {}
            }
            state.windows_changed();
        });
    }

    fn plug(&mut self) {
        let layout: &[&str] = self
            .dice
            .pick(&[
                &["900x700"] as &[_],
                &["900x700", "800x600+900+0"],
                &["1125x875*1.25", "800x600+900+0"],
                &["1600x1200*2"],
                &["1000x500"],
            ])
            .unwrap();
        self.note(format_args!("the displays are {layout:?}"));
        let displays = layout
            .iter()
            .enumerate()
            .map(|(at, display)| {
                let mut display = parse_display(display).unwrap();
                display.name = format!("HEADLESS-{}", at + 1);
                display
            })
            .collect();
        self.session
            .call(move |state| state.set_displays(displays).map_err(|e| e.to_string()))
            .unwrap();
    }

    fn cover(&mut self) {
        self.note(format_args!("covers or uncovers"));
        self.session.call(|state| {
            if state.is_covered() {
                state.uncover();
            } else {
                state.cover();
            }
        });
    }

    fn vanish(&mut self) {
        if self.programs.is_empty() {
            return;
        }
        let at = self.dice.between(0, self.programs.len() as i32) as usize;
        self.note(format_args!("{at} vanishes"));
        self.programs.remove(at);
    }

    /// Apps draw what they were asked for.
    fn everybody_answers(&mut self) {
        for program in &mut self.programs {
            program.app.roundtrip();
            // Whoever is told to close a menu has to.
            let done: Vec<String> = program
                .app
                .take()
                .into_iter()
                .filter_map(|seen| match seen {
                    app::Seen::PopupDone(name) => Some(name),
                    _ => None,
                })
                .collect();
            for menu in done {
                if program.menus.iter().any(|(_, other)| *other == menu) {
                    program.menus.retain(|(_, other)| *other != menu);
                    program.app.close(&menu);
                }
            }
        }
    }

    fn step(&mut self) {
        match self.dice.between(0, 100) {
            0..14 => self.open(),
            14..20 => self.close(),
            20..35 => self.draw(),
            35..42 => self.menu(),
            42..50 => self.wish(),
            50..60 => self.point(),
            60..68 => self.button(),
            68..80 => self.drag(),
            80..85 => self.type_keys(),
            85..88 => self.touch(),
            88..95 => self.arrange(),
            95..97 => self.plug(),
            97..99 => self.cover(),
            _ => self.vanish(),
        }
        self.everybody_answers();
    }

    /// What was drawn bit by bit looks like what is drawn at once.
    fn check(&mut self) {
        self.everybody_answers();
        self.session.rest();
        let displays: Vec<String> = self.session.call(|state| {
            state
                .displays
                .outputs()
                .map(|output| output.name())
                .collect()
        });
        for display in displays {
            let panel = self.session.panel(&display);
            let name = display.clone();
            let fresh = self.session.call(move |state| {
                let output = state.displays.named(&name).expect("the display").clone();
                state.picture(&View::of(&output)).expect("a picture")
            });
            if let Some(what) = difference(&panel, &fresh) {
                let folder = std::env::temp_dir();
                panel.save(&folder.join("anything-panel.png")).unwrap();
                fresh.save(&folder.join("anything-fresh.png")).unwrap();
                panic!(
                    "{display} shows something old: {what}. Pictures are in {}.",
                    folder.display()
                );
            }
        }
    }

    /// Everybody goes, and nothing is left.
    fn end(mut self) {
        self.let_go();
        self.session.input(Input::FingerCancel);
        self.session.call(|state| state.uncover());
        self.programs.clear();
        let deadline = std::time::Instant::now() + PATIENCE;
        while self.session.call(|state| {
            state.windows.wm.windows().count() > 0 || !state.connected_processes().is_empty()
        }) {
            assert!(std::time::Instant::now() < deadline, "windows are left");
            self.session.quiet(std::time::Duration::from_millis(5));
        }
        self.check();
        let picture = self.session.picture("HEADLESS-1");
        let first = picture.pixel(0, 0);
        let bare = picture
            .pixels
            .chunks(4)
            .all(|it| Some(it) == first.as_ref().map(|p| &p[..]));
        assert!(bare, "something of a window is left on the empty desktop");
    }
}

/// Where two pictures differ.
fn difference(one: &Picture, other: &Picture) -> Option<String> {
    if (one.width, one.height) != (other.width, other.height) {
        return Some(format!("{one:?} and {other:?}"));
    }
    let mut count = 0;
    let mut first = None;
    for (at, (a, b)) in one.pixels.chunks(4).zip(other.pixels.chunks(4)).enumerate() {
        if a != b {
            count += 1;
            let at = at as u32;
            first.get_or_insert((at % one.width, at / one.width, a.to_vec(), b.to_vec()));
        }
    }
    first.map(|first| format!("{count} pixels, the first one at {first:?}"))
}

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

#[test]
fn anything_can_happen_in_any_order() {
    let first = number("DOMA_SEED").unwrap_or(1);
    let rounds = number("DOMA_ROUNDS").unwrap_or(4);
    const STEPS: usize = 120;
    for seed in first..first + rounds {
        let mut chaos = Chaos::new(seed);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for step in 0..STEPS {
                chaos.step();
                if step % 4 == 3 {
                    chaos.check();
                }
            }
        }));
        if let Err(panic) = done {
            eprintln!("DOMA_SEED={seed}. The last steps:");
            let steps: Vec<&str> = chaos.log.lines().collect();
            for step in &steps[steps.len().saturating_sub(25)..] {
                eprintln!("  {step}");
            }
            std::panic::resume_unwind(panic);
        }
        chaos.end();
    }
}

/// Memory that is its own, in KiB, and open files, of this process with the compositor in it.
fn kept() -> (u64, usize) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let anonymous = status
        .lines()
        .find_map(|line| line.strip_prefix("RssAnon:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
        .unwrap();
    let files = std::fs::read_dir("/proc/self/fd").unwrap().count();
    (anonymous, files)
}

/// Also an app that stays is asked to do it: connections and windows both have to go without a trace.
#[test]
fn a_thousand_windows_leave_nothing_behind() {
    // The other tests of this file would count as well, so it measures in a process of its own.
    if std::env::var_os("DOMA_ALONE").is_none() {
        let itself = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_thousand_windows_leave_nothing_behind"])
            .arg("--nocapture")
            .env("DOMA_ALONE", "1")
            .status();
        assert!(itself.unwrap().success());
        return;
    }
    let session = desk(&["900x700"]);
    let mut stays = session.app();
    stays.window("Stays", (300, 200), GREEN);
    let mut round = |count: u32| {
        for at in 0..count {
            let mut goes = session.app();
            goes.window("Goes", (200, 150), RED);
            stays.window("Second", (250, 100), BLUE);
            session.inputs([
                motion(f64::from(at % 800), 90.0),
                press(LEFT),
                release(LEFT),
            ]);
            session.tap(keys::A);
            stays.close("Second");
            stays.take();
            drop(goes);
        }
        session.rest();
    };
    // Whatever is loaded once is there after this.
    round(100);
    let (memory, files) = kept();
    let windows = number("DOMA_ROUNDS").unwrap_or(1) as u32 * 400;
    round(windows);
    let (after, files_after) = kept();
    println!("{windows} rounds: from {memory} to {after} KiB");
    // Some room for what the allocator holds on to. What stays of each window would still show.
    assert!(
        files_after <= files + 8,
        "{files} open files became {files_after}"
    );
    assert!(
        after < memory + 1024 + u64::from(windows),
        "{memory} KiB became {after}"
    );
}

/// Goes with whatever belongs to a surface.
struct Canary(#[allow(dead_code)] Arc<()>);

/// Whoever holds on to a surface holds its pictures and their memory, too.
#[test]
fn nobody_holds_on_to_a_window_that_is_closed() {
    type Step = fn(&Session, &mut app::App);
    let steps: &[(&str, Step)] = &[
        ("nothing", |_, _| {}),
        ("a click and a key", |session, app| {
            session.click(100.0, 100.0);
            session.tap(keys::A);
            app.roundtrip();
        }),
        ("a menu", |_, app| {
            let place = Place {
                anchor: (0, 0, 20, 20),
                size: (60, 60),
                reactive: true,
            };
            app.popup("Menu", "One", place, BLUE, None);
            app.close("Menu");
        }),
        ("a second surface", |_, app| {
            app.subsurface("Part", "One", (5, 5), (20, 20), GREEN);
        }),
        ("being a dialog", |_, app| {
            let dialogs: XdgWmDialogV1 = app.bind();
            let dialog = dialogs.get_xdg_dialog(app.toplevel("One"), app.handle(), ());
            dialog.set_modal();
            app.roundtrip();
        }),
        ("an icon", |_, app| {
            let icons: XdgToplevelIconManagerV1 = app.bind();
            let icon = icons.create_icon(app.handle(), ());
            icon.add_buffer(&app.buffer((16, 16), RED), 1);
            icons.set_icon(app.toplevel("One"), Some(&icon));
            app.surface("One").commit();
            app.roundtrip();
        }),
        ("a full screen", |_, app| {
            app.toplevel("One").set_fullscreen(None);
            app.roundtrip();
        }),
    ];
    let mut held = Vec::new();
    for (what, step) in steps {
        for vanishes in [false, true] {
            let session = desk(&["400x300"]);
            let mut app = session.app();
            app.window("One", (200, 150), RED);
            let id = session.window("One");
            step(&session, &mut app);
            let alive = Arc::new(());
            let canary = Canary(alive.clone());
            session.call(move |state| {
                let surface = state.windows.surface(id).expect("the window");
                with_states(&surface, |states| {
                    states.data_map.insert_if_missing_threadsafe(|| canary);
                });
            });
            if vanishes {
                drop(app);
            } else {
                app.close("One");
            }
            session.until("the window closes", |notice| {
                *notice == Notice::WindowClosed(id)
            });
            session.rest();
            session.input(motion(10.0, 10.0));
            session.rest();
            if Arc::strong_count(&alive) > 1 {
                held.push(format!("{what}, vanishes: {vanishes}"));
            }
        }
    }
    assert!(
        held.is_empty(),
        "something still holds the window after: {held:#?}"
    );
}

/// Processor time of the compositor's thread, in microseconds.
#[test]
#[ignore = "measures times, which only count in a release build on a computer that has nothing else to do"]
fn what_everyday_things_cost() {
    for display in ["1440x900@1000", "5120x2160@1000"] {
        let session = desk(&[display]);
        let mut app = session.app();
        for (at, name) in ["One", "Two", "Three", "Four", "Five"].iter().enumerate() {
            app.window(name, (900, 600), [RED, GREEN, BLUE, WHITE][at % 4]);
            session.put(name, 40 + at as i32 * 60, 60 + at as i32 * 40);
        }
        app.roundtrip();
        session.rest();
        let measure = |what: &str, app: &mut app::App, step: &mut dyn FnMut(&mut app::App, i32)| {
            let mut times = Vec::new();
            let before = session.stats();
            for at in 0..200 {
                let start = session.processor();
                step(app, at);
                session.rest();
                times.push((session.processor() - start) / 1000);
            }
            let after = session.stats();
            times.sort_unstable();
            println!(
                "{display:>15} {what:<28} usually {:>6} µs, at most {:>6} µs, {:>9} pixels, {:.1} wakeups, {} frames",
                times[100],
                times[197],
                (after.damaged_pixels - before.damaged_pixels) / 200,
                (after.wakeups - before.wakeups) as f64 / 200.0,
                after.frames - before.frames,
            );
        };
        measure("nothing", &mut app, &mut |_, _| {});
        measure("the pointer moves", &mut app, &mut |_, at| {
            session.input(motion(f64::from(300 + at), f64::from(200 + at)));
        });
        measure("a clock ticks", &mut app, &mut |app, at| {
            app.paint_part("Five", (10, 10, 60, 16), [at as u8, 0, 0, 255]);
        });
        measure("a whole window is drawn", &mut app, &mut |app, at| {
            app.paint("Five", [at as u8, 0, 0, 255]);
        });
        measure("another window is active", &mut app, &mut |app, at| {
            let id = session.window(if at % 2 == 0 { "One" } else { "Five" });
            session.call(move |state| state.activate_window(id));
            app.roundtrip();
        });
        let tab = session.window("Five");
        let tab = session.call(move |state| state.windows.wm.info(tab).unwrap().tab);
        let (x, y) = (f64::from(tab.x + tab.width / 2), f64::from(tab.y + 8));
        session.inputs([motion(x, y), press(LEFT)]);
        measure("a window is moved", &mut app, &mut |_, at| {
            session.input(motion(x + f64::from(at), y + f64::from(at) / 2.0));
        });
        session.input(release(LEFT));
        let (x, y, width, height) = session.place("Five");
        let (x, y) = (f64::from(x + width + 1), f64::from(y + height + 1));
        session.inputs([motion(x, y), press(LEFT)]);
        measure("a window is resized", &mut app, &mut |app, at| {
            session.input(motion(x - f64::from(at), y - f64::from(at)));
            app.roundtrip();
        });
        session.input(release(LEFT));
    }
}
