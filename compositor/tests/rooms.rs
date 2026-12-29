//! What an app in a room gets, over the real wire: which protocols, what others have copied, and what is dragged over it.

mod common;

use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixListener,
    },
    path::PathBuf,
    time::{Duration, Instant},
};

use common::{
    app::{App, Notes, Place, Seen},
    *,
};
use doma_compositor::{
    frame::{
        Frames,
        menu::{Choice, Offers},
    },
    options::Listen,
    seat::{LEFT, MIDDLE},
};
use doma_desktop::{Client, ClientEvent, Refusal, ToCompositor, ToProgram, Topic, code};
use doma_look::LookPlace;
use wayland_client::delegate_noop;
use wayland_protocols::{
    wp::security_context::v1::client::{
        wp_security_context_manager_v1::WpSecurityContextManagerV1,
        wp_security_context_v1::WpSecurityContextV1,
    },
    xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1,
};

delegate_noop!(Notes: XdgActivationV1);
delegate_noop!(Notes: WpSecurityContextManagerV1);
delegate_noop!(Notes: WpSecurityContextV1);

const V: u32 = 47;
const INSERT: u32 = 110;

/// A session with `desktop.sock`.
fn start() -> Session {
    Session::with(&["800x600"], |options| {
        let folder = tempfile::tempdir().unwrap().keep();
        options.desktop = Listen::At(folder.join("desktop.sock"));
    })
}

/// The socket of a sandbox, as `doma-room` makes it. Everything in it lives as long as the session does.
fn sandbox(session: &Session, engine: &str, app: &str) -> PathBuf {
    let mut launcher = session.app();
    let path = session.folder().join(format!("{engine}-{app}"));
    let listener = UnixListener::bind(&path).unwrap();
    let (stays_open, closes) = rustix::pipe::pipe().unwrap();
    let manager: WpSecurityContextManagerV1 = launcher.bind();
    let context =
        manager.create_listener(listener.as_fd(), stays_open.as_fd(), launcher.handle(), ());
    context.set_sandbox_engine(engine.into());
    context.set_app_id(app.into());
    context.commit();
    launcher.roundtrip();
    std::mem::forget(closes);
    path
}

fn room(session: &Session, app: &str) -> PathBuf {
    sandbox(session, "os.doma.Room", app)
}

/// The room of an app, on its end of `desktop.sock`.
struct Guard(Client);

impl Guard {
    fn of(session: &Session, app: &str) -> Guard {
        let path = session.call(|state| state.desktop.path().expect("a socket").to_owned());
        let mut client = Client::connect_to(&path, "room", "test").unwrap();
        client.send(&ToCompositor::GuardClipboard { app: app.into() });
        let mut guard = Guard(client);
        // The answer to a question comes after everything before it was read.
        let asked = guard
            .0
            .ask(|request| ToCompositor::KeepDisplays { request });
        guard.until(|line| {
            matches!(line, ToProgram::Done(done) if done.request == asked).then_some(())
        });
        guard
    }

    #[track_caller]
    fn until<T>(&mut self, wanted: impl Fn(ToProgram) -> Option<T>) -> T {
        let deadline = Instant::now() + PATIENCE;
        loop {
            assert!(readable(&self.0, deadline), "waited in vain");
            for event in self.0.dispatch() {
                if let ClientEvent::Line(line) = event
                    && let Some(found) = wanted(line)
                {
                    return found;
                }
            }
        }
    }

    /// The question, and whether somebody has clicked or typed in the app.
    #[track_caller]
    fn question(&mut self) -> (u64, bool) {
        self.until(|line| match line {
            ToProgram::WantsClipboard { request, by_hand } => Some((request, by_hand)),
            _ => None,
        })
    }

    fn answer(&mut self, request: u64, yes: bool) {
        let no = Refusal::new(code::DENIED, "The owner said no.");
        self.0.answer(request, yes.then_some(()).ok_or(no));
    }
}

/// A window of another app that has copied and selected this. `to` has the keyboard afterwards.
fn copied(session: &Session, text: &str) -> App {
    let mut from = session.app();
    from.window("From", (200, 200), RED);
    session.put("From", 500, 100);
    session.tap(keys::A);
    from.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
    let serial = from.notes.key;
    from.copy(text, serial);
    from.select(text, serial);
    // Nobody types any more, so the next window comes to the front.
    session.click(510.0, 110.0);
    from.roundtrip();
    from.take();
    from
}

fn knows(app: &mut App) {
    let text = || Some(vec!["text/plain".to_owned()]);
    app.until("the clipboard is offered", |app| {
        app.saw(&Seen::Clipboard(text())) && app.saw(&Seen::Primary(text()))
    });
}

/// Everything that comes until nobody writes any more.
#[track_caller]
fn all(from: &mut App, reader: OwnedFd) -> String {
    from.roundtrip();
    let mut text = String::new();
    assert!(
        readable(&reader, Instant::now() + PATIENCE),
        "it still waits"
    );
    File::from(reader).read_to_string(&mut text).unwrap();
    text
}

fn is_waiting(reader: &OwnedFd) -> bool {
    !readable(reader, Instant::now() + Duration::from_millis(50))
}

/// Whoever adds a protocol has to decide here whether an app may have it that the owner doesn't trust.
#[test]
fn an_app_in_a_room_sees_just_these_protocols() {
    let session = start();
    let app = App::connect(&room(&session, "blender"));
    let seen: BTreeSet<String> = app.interfaces().into_iter().collect();
    let expected = [
        // Windows and pictures.
        "org_kde_kwin_server_decoration_manager",
        "wl_compositor",
        "wl_output",
        "wl_shm",
        "wl_subcompositor",
        "wp_content_type_manager_v1",
        "wp_fractional_scale_manager_v1",
        "wp_presentation",
        "wp_single_pixel_buffer_manager_v1",
        "wp_viewporter",
        "xdg_toplevel_icon_manager_v1",
        "xdg_toplevel_tag_manager_v1",
        "xdg_wm_base",
        "xdg_wm_dialog_v1",
        "zxdg_decoration_manager_v1",
        "zxdg_output_manager_v1",
        // A dialog of the portal belongs to a window of the app.
        "zxdg_exporter_v2",
        "zxdg_importer_v2",
        // Keys, clicks and pens for its own windows.
        "wl_seat",
        "wp_cursor_shape_manager_v1",
        "xdg_activation_v1",
        "xdg_system_bell_v1",
        "zwp_pointer_constraints_v1",
        "zwp_pointer_gestures_v1",
        "zwp_relative_pointer_manager_v1",
        "zwp_tablet_manager_v2",
        "zwp_text_input_manager_v3",
        // Nothing comes of it, see `thirdparty/keys.rs`.
        "zwp_keyboard_shortcuts_inhibit_manager_v1",
        // Whether somebody is there.
        "ext_idle_notifier_v1",
        "zwp_idle_inhibit_manager_v1",
        // The clipboard, through `protocols/paste.rs`.
        "wl_data_device_manager",
        "zwp_primary_selection_device_manager_v1",
    ];
    let expected: BTreeSet<String> = expected.map(str::to_owned).into();
    let more: Vec<_> = seen.difference(&expected).collect();
    let less: Vec<_> = expected.difference(&seen).collect();
    assert!(
        more.is_empty() && less.is_empty(),
        "new {more:?}, gone {less:?}"
    );
}

#[test]
fn an_app_in_a_room_gets_the_clipboard_at_a_key_for_pasting() {
    let session = start();
    let path = room(&session, "blender");
    let mut from = copied(&session, "secret");
    let mut to = App::connect(&path);
    to.window("To", (200, 200), GREEN);
    knows(&mut to);
    let reader = to.pastes();
    assert_eq!(all(&mut from, reader), "", "nobody has asked for that");

    // A key alone is no wish to paste, and there is nobody who could ask.
    session.tap(V);
    let reader = to.pastes();
    assert_eq!(all(&mut from, reader), "");

    for (held, key) in [(vec![keys::CTRL], V), (vec![keys::SHIFT], INSERT)] {
        let again = copied(&session, "secret");
        drop(std::mem::replace(&mut from, again));
        let window = session.window("To");
        session.call(move |state| state.activate_window(window));
        to.take();
        knows(&mut to);
        for key in &held {
            session.input(key_down(*key));
        }
        session.tap(key);
        for key in &held {
            session.input(key_up(*key));
        }
        assert_eq!(to.paste(&mut from), "secret");
        from.take();
    }

    // Another connection of the same app, such as that of its X server.
    let mut other = App::connect(&path);
    other.window("Other", (200, 200), BLUE);
    knows(&mut other);
    assert_eq!(other.paste(&mut from), "secret", "the key still counts");
}

#[test]
fn the_middle_button_pastes_only_the_selection() {
    let session = start();
    let mut from = copied(&session, "secret");
    let mut to = App::connect(&room(&session, "blender"));
    to.window("To", (200, 200), GREEN);
    session.put("To", 100, 100);
    knows(&mut to);
    session.inputs([motion(150.0, 150.0), press(MIDDLE), release(MIDDLE)]);
    assert_eq!(to.paste_primary(&mut from), "secret");
    let reader = to.pastes();
    assert_eq!(all(&mut from, reader), "");
}

#[test]
fn an_app_in_a_room_can_read_what_it_has_copied_and_others_can_too() {
    let session = start();
    let path = room(&session, "blender");
    let mut app = App::connect(&path);
    app.window("One", (200, 200), GREEN);
    session.tap(keys::A);
    app.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
    let serial = app.notes.key;
    app.copy("its own", serial);
    app.until("its own clipboard", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
    });
    let reader = app.pastes();
    app.roundtrip();
    let mut text = String::new();
    File::from(reader).read_to_string(&mut text).unwrap();
    assert_eq!(text, "its own");

    app.take();
    let mut second = App::connect(&path);
    second.window("Two", (200, 200), RED);
    second.until("the clipboard", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
    });
    assert_eq!(second.paste(&mut app), "its own", "the same app");

    app.take();
    session.inputs([press(LEFT), release(LEFT)]);
    let mut stranger = App::connect(&room(&session, "gimp"));
    stranger.window("Three", (200, 200), BLUE);
    stranger.until("the clipboard", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
    });
    let reader = stranger.pastes();
    assert_eq!(all(&mut app, reader), "", "another room");

    let mut outside = session.app();
    outside.window("Four", (200, 200), BLUE);
    outside.until("the clipboard", |app| {
        app.saw(&Seen::Clipboard(Some(vec!["text/plain".into()])))
    });
    assert_eq!(outside.paste(&mut app), "its own", "no room");
}

#[test]
fn a_menu_for_pasting_is_a_question_and_the_app_waits() {
    let session = start();
    let mut guard = Guard::of(&session, "blender");
    let mut from = copied(&session, "secret");
    let mut to = App::connect(&room(&session, "blender"));
    to.window("To", (200, 200), GREEN);
    session.put("To", 100, 100);
    knows(&mut to);

    // By itself: the room still decides, but nobody is asked.
    let reader = to.pastes();
    let (request, by_hand) = guard.question();
    assert!(!by_hand);
    guard.answer(request, false);
    assert_eq!(all(&mut from, reader), "");

    session.click(150.0, 150.0);
    let first = to.pastes();
    let second = to.pastes_primary();
    let (request, by_hand) = guard.question();
    assert!(by_hand);
    // The desktop goes on meanwhile.
    assert!(is_waiting(&first) && is_waiting(&second));
    session.tap(keys::A);
    to.until("a key", |app| app.saw(&Seen::Key(keys::A, true)));
    guard.answer(request, true);
    assert_eq!(all(&mut from, first), "secret");
    from.take();
    assert_eq!(all(&mut from, second), "secret");

    // It may have given up while the question was open, so what is there now is open for it.
    let reader = to.pastes();
    assert_eq!(all(&mut from, reader), "secret");

    // The next thing that somebody copies isn't.
    let mut from = copied(&session, "another secret");
    let window = session.window("To");
    session.call(move |state| state.activate_window(window));
    to.take();
    knows(&mut to);
    session.click(150.0, 150.0);
    let reader = to.pastes();
    let (request, _) = guard.question();
    guard.answer(request, false);
    assert_eq!(all(&mut from, reader), "");

    // The room ends while the app waits.
    session.click(150.0, 150.0);
    let reader = to.pastes();
    guard.question();
    drop(guard);
    assert_eq!(all(&mut from, reader), "");
}

#[test]
fn an_app_in_a_room_gets_what_is_dropped_and_not_what_passes_by() {
    let session = start();
    let mut from = session.app();
    let mut to = App::connect(&room(&session, "blender"));
    from.window("From", (200, 200), RED);
    to.window("To", (200, 200), GREEN);
    session.put("From", 50, 50);
    session.put("To", 400, 50);
    let drag = |from: &mut App, to: &mut App| {
        from.take();
        to.take();
        session.inputs([motion(60.0, 60.0), press(LEFT)]);
        from.until("the press arrives", |app| {
            app.saw(&Seen::Button(LEFT, true))
        });
        from.drag("From", "a file", None);
        session.input(motion(420.0, 80.0));
        to.until("it hovers over the other app", |app| {
            app.saw(&Seen::DragEnter("To".into()))
        });
        to.looks_at_drag()
    };

    let passes = drag(&mut from, &mut to);
    session.input(motion(60.0, 80.0));
    assert_eq!(all(&mut from, passes), "", "it went on");
    session.input(release(LEFT));

    let hovers = drag(&mut from, &mut to);
    session.input(release(LEFT));
    to.until("it is dropped", |app| app.saw(&Seen::Dropped));
    assert_eq!(all(&mut from, hovers), "a file");
    from.take();
    assert_eq!(to.read_drop(&mut from), "a file");
}

#[test]
fn an_app_in_a_room_stays_open_when_the_desktop_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let direct = folder.path().join("wayland-direct");
    let listener = UnixListener::bind(&direct).unwrap();
    listener.set_nonblocking(true).unwrap();
    let apps = folder.path().join("wayland-0");
    let for_apps = UnixListener::bind(&apps).unwrap();
    for_apps.set_nonblocking(true).unwrap();
    let own = folder.path().to_owned();
    // It serves the room until the test program ends.
    std::thread::spawn(move || {
        let (stays, _open) = std::io::pipe().unwrap();
        let door = doma_app_proxy::door::Door::open(&own, direct, "blender".into()).unwrap();
        doma_app_proxy::proxy::Proxy::new(for_apps, door.path(), stays.into())
            .unwrap()
            .run()
    });
    let desktop = || {
        Session::with(&["800x600"], |options| {
            options.wayland = Listen::Given(listener.try_clone().unwrap().into());
            options.app_proxy = i32::try_from(std::process::id()).ok();
        })
    };
    let session = desktop();
    let mut app = App::connect(&apps);
    assert!(!app.has_global("ext_foreign_toplevel_list_v1"));
    app.window("Room", (200, 200), GREEN);
    let id = session.window("Room");
    let pid = session.call(move |state| state.windows.info(id).unwrap().pid);
    assert_eq!(pid, Some(std::process::id()), "that of the app");
    drop(session);

    let session = desktop();
    session.until("its window is back", |notice| {
        matches!(notice, doma_compositor::notice::Notice::WindowOpened(_))
    });
    session.window("Room");
    // Whoever has made a security context can't make another one inside of it, so this says that it is in a room again.
    let (engine, name) = session.call(|state| {
        let surface = state.seat.keyboard().current_focus().unwrap();
        doma_compositor::clients::sandbox(&surface).unwrap()
    });
    assert_eq!((&*engine, &*name), ("os.doma.Room", "blender"));
}

/// Whether an X client is let in: the greeting of the protocol, and the first byte of the answer.
fn greets_an_x_server(socket: &std::path::Path) -> bool {
    use std::io::Write;
    let mut client = std::os::unix::net::UnixStream::connect(socket).unwrap();
    client.set_read_timeout(Some(PATIENCE)).unwrap();
    client
        .write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    let mut answer = [0];
    client.read_exact(&mut answer).is_ok() && answer == [1]
}

#[tokio::test(flavor = "multi_thread")]
async fn each_room_has_an_x_server_of_its_own_that_starts_when_it_is_needed() {
    let find = |name: &str| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = std::env::split_paths(&path).map(|folder| folder.join(name));
        found.into_iter().find(|path| path.is_file())
    };
    let Some((bubblewrap, satellite)) = find("bwrap").zip(find("xwayland-satellite")) else {
        eprintln!("skipped: bwrap or xwayland-satellite isn't in the PATH");
        return;
    };
    let session = start();
    let connected = |session: &Session| session.call(|state| state.connected_processes().len());
    let before = connected(&session);
    let folders =
        ["blender", "gimp"].map(|app| (tempfile::tempdir().unwrap(), room(&session, app)));
    let servers = folders.each_ref().map(|(folder, wayland)| {
        let programs = doma_room::x11::Programs {
            bubblewrap: bubblewrap.clone(),
            satellite: satellite.clone(),
        };
        doma_room::x11::serve(folder.path(), wayland, programs).unwrap()
    });
    assert_eq!(connected(&session), before, "nobody needs one yet");
    let socket = folders[0].0.path().join("X0");
    let greeted = tokio::task::spawn_blocking(move || greets_an_x_server(&socket));
    assert!(greeted.await.unwrap());
    assert_eq!(
        connected(&session),
        before + 1,
        "only that of the first room"
    );
    drop(servers);
}

#[test]
fn a_window_from_a_machine_says_so_and_no_app_can_hide_it() {
    let session = start();
    let mut machine = App::connect(&room(&session, "vm.free-converter"));
    machine.window("Converter", (200, 200), GREEN);
    session.window("Converter (VM)");
    let long = format!("Free Converter{}", " and more".repeat(200));
    machine.toplevel("Converter").set_title(long);
    machine.roundtrip();
    session.window("Free Converter and more and more… (VM)");
    machine
        .toplevel("Converter")
        .set_title("Paint\u{202e}\u{2066}\n".into());
    machine.roundtrip();
    session.window("Paint (VM)");
    let mut app = App::connect(&room(&session, "blender"));
    app.window("Blender", (200, 200), RED);
    session.window("Blender");
}

/// What is picked in a dialog of the portal is for the app that asks. Such an app could lay a game over it, or a menu, and let the clicks
/// on **Play** fall through onto **Choose**.
#[test]
fn a_click_through_an_app_in_a_room_never_lands_in_a_dialog_of_the_portal() {
    let session = start();
    let mut dialog = session.app();
    dialog.window("Choose a folder", (300, 200), WHITE);
    dialog
        .toplevel("Choose a folder")
        .set_app_id("portal".into());
    dialog.roundtrip();
    session.put("Choose a folder", 100, 100);
    let mut game = App::connect(&room(&session, "game"));
    let clicks = |app: &mut App| {
        app.roundtrip();
        app.count(|seen| matches!(seen, Seen::Button(..)))
    };
    session.click(200.0, 150.0);
    assert_eq!(clicks(&mut dialog), 2, "nothing is in the way");
    game.window("Game", (300, 200), RED);
    game.takes_input("Game", (0, 0, 1, 1));
    session.put("Game", 100, 100);
    session.click(200.0, 150.0);
    assert_eq!(clicks(&mut game), 2, "it shows there");
    assert_eq!(clicks(&mut dialog), 2);

    // The same with a menu, and beside both, the dialog works.
    session.put("Game", 500, 300);
    let below = Place {
        anchor: (-400, -200, 1, 1),
        size: (50, 50),
        reactive: false,
    };
    game.popup("Menu", "Game", below, BLUE, None);
    game.takes_input("Menu", (0, 0, 1, 1));
    session.rest();
    let at = (110.0, 110.0);
    assert_eq!(session.picture("HEADLESS-1").pixel(110, 110), Some(BLUE));
    session.click(at.0, at.1);
    assert_eq!(clicks(&mut dialog), 2);
    session.click(300.0, 250.0);
    assert_eq!(clicks(&mut dialog), 4);

    // Other windows are nobody's way to a right, so an app may still have holes.
    let mut other = session.app();
    other.window("Other", (300, 200), WHITE);
    session.put("Other", 100, 100);
    game.close("Menu");
    game.window("Glass", (300, 200), RED);
    game.takes_input("Glass", (0, 0, 1, 1));
    session.put("Glass", 100, 100);
    session.click(200.0, 150.0);
    assert_eq!(clicks(&mut other), 2);
}

#[test]
fn an_app_in_a_room_cant_say_that_it_is_another_one() {
    let session = start();
    let mut app = App::connect(&room(&session, "download.game.0123"));
    app.window("Firefox", (200, 200), GREEN);
    app.toplevel("Firefox").set_app_id("firefox".into());
    app.roundtrip();
    let mut outside = session.app();
    outside.window("firefox", (200, 200), RED);
    for (title, own) in [("Firefox", "download.game.0123"), ("firefox", "firefox")] {
        let id = session.window(title);
        let app = session.call(move |state| state.windows.info(id).unwrap().app.to_string());
        assert_eq!(app, own);
    }
}

#[test]
fn an_app_in_a_room_cant_open_a_window_below_somebodys_fingers() {
    let session = start();
    let mut bank = session.app();
    bank.window("Bank", (200, 200), WHITE);
    session.tap(keys::A);
    let path = room(&session, "game");
    let mut game = App::connect(&path);
    game.window("Sign in", (200, 200), RED);
    session.tap(keys::A);
    session.input(key_down(keys::CTRL));
    session.tap(V);
    session.input(key_up(keys::CTRL));
    bank.roundtrip();
    game.roundtrip();
    let typed = |app: &App| app.count(|seen| matches!(seen, Seen::Key(_, true)));
    assert_eq!((typed(&bank), typed(&game)), (4, 0));
    let id = session.window("Sign in");
    let waits = session.call(move |state| state.windows.info(id).unwrap().attention);
    assert!(waits, "the taskbar shows it");

    // Unless they have called it themselves, with Return in Explorer.
    session.tap(keys::A);
    let token = session.call(|state| state.activation_token(Some("game")));
    let activation: XdgActivationV1 = game.bind();
    game.prepare_window("Called", (200, 200), RED);
    activation.activate(token, game.surface("Called"));
    game.show_window("Called");
    session.tap(keys::A);
    game.until("the key", |app| app.saw(&Seen::Key(keys::A, true)));
    game.close("Called");
    game.take();

    // After a click, somebody may well want it.
    session.inputs([press(LEFT), release(LEFT)]);
    game.window("Another", (200, 200), RED);
    session.tap(keys::A);
    game.until("the key", |app| app.saw(&Seen::Key(keys::A, true)));
}

/// The menu of a title and that of a button in the taskbar lead to the program of a window. An app in a room can't choose its ID, and
/// everybody else can, so the process of these is named.
#[test]
fn the_menu_of_a_window_leads_to_what_its_process_runs() {
    let session = start();
    session.call(|state| {
        let frames = Frames::new(&LookPlace::find()).expect("the fonts are there");
        state.set_decor(Box::new(frames));
    });
    let mut own = session.app();
    own.window("Own", (300, 200), RED);
    let mut roomed = App::connect(&room(&session, "blender"));
    roomed.window("Roomed", (300, 200), GREEN);
    let choices = |title: &str| {
        let id = session.window(title);
        session.call(move |state| {
            state.open_window_menu(id, (100.0, 100.0).into());
            let menu = state.seat.window_menu().unwrap();
            (0..20).filter_map(|at| menu.choice(at)).collect::<Vec<_>>()
        })
    };
    const E: u32 = 18;
    const I: u32 = 23;
    assert!(
        !choices("Own").contains(&Choice::Properties),
        "nobody would open them"
    );

    let path = session.call(|state| state.desktop.path().expect("a socket").to_owned());
    let mut taskbar = Guard(Client::connect_to(&path, "taskbar", "test").unwrap());
    let what = vec![Topic::Windows];
    taskbar.0.send(&ToCompositor::Watch { what });
    taskbar.until(|line| matches!(line, ToProgram::Windows { .. }).then_some(()));
    let mut chosen = |key| {
        session.tap(key);
        taskbar.until(|line| match line {
            ToProgram::AppProperties {
                id,
                process,
                explorer,
            } => Some((id, process, explorer)),
            _ => None,
        })
    };
    let own_process = Some(std::process::id());
    for (title, process) in [("Own", own_process), ("Roomed", None)] {
        let id = session.window(title).0;
        let there = choices(title);
        assert!(there.contains(&Choice::Properties), "{title}");
        assert!(!there.contains(&Choice::Explorer), "{title}");
        assert_eq!(chosen(I), (id, process, false), "{title}");
        let offers = Offers {
            pinned: Some(true),
            explorer: true,
            properties: true,
        };
        let id_there = session.window(title);
        session.call(move |state| {
            state.window_menu_at(id_there, (100.0, 100.0).into(), offers);
        });
        assert_eq!(chosen(E), (id, process, true), "{title}");
    }
}
