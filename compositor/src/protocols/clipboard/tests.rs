//! One process with separate connections for the window, the copy, the comparison and the clear.
//! Use a real Wayland socket for each. Only the choice of executable is made here instead of by Nix.

#[path = "../../../tests/common/mod.rs"]
mod common;

use common::{
    app::{App, Notes, Seen},
    *,
};
use std::{
    fs::File,
    io::Write,
    os::{fd::AsFd, unix::net::UnixListener},
    sync::{Arc, Mutex},
};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
    ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
    ext_data_control_offer_v1::ExtDataControlOfferV1 as Offer,
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
};

type Offered = Arc<Mutex<Option<Offer>>>;

delegate_noop!(Notes: Manager);
delegate_noop!(Notes: ignore Offer);

impl Dispatch<Device, Offered> for Notes {
    fn event(
        _: &mut Self,
        _: &Device,
        event: device::Event,
        offered: &Offered,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let device::Event::Selection { id } = event {
            *offered.lock().unwrap() = id;
        }
    }

    event_created_child!(Notes, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, ()),
    ]);
}

impl Dispatch<Source, &'static str> for Notes {
    fn event(
        notes: &mut Self,
        _: &Source,
        event: source::Event,
        text: &&'static str,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } => {
                File::from(fd).write_all(text.as_bytes()).unwrap();
                notes.seen.push(Seen::Asked(mime_type));
            }
            source::Event::Cancelled => notes.seen.push(Seen::DragCancelled),
            _ => {}
        }
    }
}

fn helper(session: &Session) -> App {
    App::connect(&session.folder().join("proxy"))
}

fn start() -> (Session, std::io::PipeWriter, std::thread::JoinHandle<()>) {
    let session = Session::with(&["800x600"], |options| {
        options.app_proxy = Some(std::process::id() as i32)
    });
    session.call(|state| state.protocols.helpers.program = std::env::current_exe().ok());
    let listener = UnixListener::bind(session.folder().join("proxy")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let (ends, keep) = std::io::pipe().unwrap();
    let path = session.socket();
    let thread = std::thread::spawn(move || {
        doma_app_proxy::proxy::Proxy::new(listener, path, ends.into())
            .unwrap()
            .run()
            .unwrap();
    });
    (session, keep, thread)
}

fn device(app: &mut App) -> (Device, Option<Offer>) {
    let manager: Manager = app.bind();
    let offered = Offered::default();
    let device = manager.get_data_device(app.seat(), app.handle(), offered.clone());
    app.roundtrip();
    (device, offered.lock().unwrap().take())
}

fn copy(app: &mut App, text: &'static str) -> Source {
    let manager: Manager = app.bind();
    let source = manager.create_data_source(app.handle(), text);
    source.offer("text/plain".into());
    device(app).0.set_selection(Some(&source));
    app.roundtrip();
    source
}

fn compare(session: &Session, source: &mut App) {
    let mut reader = helper(session);
    let offer = device(&mut reader).1.unwrap();
    source.take();
    assert_eq!(
        reader.read(source, |fd| offer.receive("text/plain".into(), fd.as_fd())),
        "dummy"
    );
}

#[test]
fn only_the_focused_program_can_copy_from_another_connection() {
    let (session, keep, thread) = start();
    let mut window = helper(&session);
    let mut writer = helper(&session);
    let mut other = session.app();
    assert!(!other.has_global("ext_data_control_manager_v1"));
    other.window("Other", (200, 200), GREEN);
    other.copy("ordinary", 0);
    assert!(device(&mut writer).1.is_none());
    copy(&mut writer, "rejected");
    assert!(writer.saw(&Seen::DragCancelled));
    window.window("Window", (200, 200), RED);
    assert_eq!(window.paste(&mut other), "ordinary");
    writer.take();
    copy(&mut writer, "dummy");
    window.roundtrip();
    another_process_cannot_copy_or_read(&session);
    assert_eq!(window.paste(&mut writer), "dummy");
    session.call(|state| state.cover());
    writer.take();
    copy(&mut writer, "rejected");
    assert!(writer.saw(&Seen::DragCancelled));
    drop((writer, window, keep));
    thread.join().unwrap();
}

#[test]
fn clearing_needs_the_very_copy_the_helper_checked() {
    let (session, keep, thread) = start();
    let mut window = helper(&session);
    let mut writer = helper(&session);
    window.window("Window", (200, 200), RED);
    let old = copy(&mut writer, "dummy");
    let mut timer = helper(&session);
    device(&mut timer).0.set_selection(None);
    timer.roundtrip();
    compare(&session, &mut writer);
    let (earlier, old_offer) = device(&mut timer);
    copy(&mut writer, "dummy");
    // A previous offer cannot read or arm the replacement, even before the old source is destroyed.
    let (read, write) = rustix::pipe::pipe().unwrap();
    old_offer
        .unwrap()
        .receive("text/plain".into(), write.as_fd());
    drop(write);
    timer.roundtrip();
    assert!(readable(&read, std::time::Instant::now() + PATIENCE));
    assert_eq!(rustix::io::read(read, &mut [0_u8; 1]).unwrap(), 0);
    old.destroy();
    writer.roundtrip();
    compare(&session, &mut writer);
    earlier.set_selection(None);
    timer.roundtrip();
    let mut other = session.app();
    other.window("Other", (200, 200), GREEN);
    writer.take();
    assert_eq!(other.paste(&mut writer), "dummy");
    other.take();
    let latest = device(&mut timer).0;
    latest.set_selection(None);
    timer.roundtrip();
    other.roundtrip();
    assert!(other.saw(&Seen::Clipboard(None)));
    assert!(device(&mut timer).1.is_none());
    other.copy("ordinary", 0);
    latest.set_selection(None);
    timer.roundtrip();
    assert!(device(&mut timer).1.is_none());
    let mut receiver = session.app();
    receiver.window("Receiver", (200, 200), BLUE);
    assert_eq!(receiver.paste(&mut other), "ordinary");
    drop((writer, window, timer, keep));
    thread.join().unwrap();
}

// Same executable, different kernel credentials. Run the stand-in through the same proxy.
fn another_process_cannot_copy_or_read(session: &Session) {
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .env_clear()
        .env("DOMA_HELPER_TEST_SOCKET", session.folder().join("proxy"))
        .args([
            "--exact",
            "protocols::clipboard::tests::second_process",
            "--ignored",
        ])
        .spawn()
        .unwrap();
    let ended = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).unwrap();
    if !readable(ended, std::time::Instant::now() + PATIENCE) {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the other process did not finish");
    }
    assert!(child.wait().unwrap().success());
}

#[test]
#[ignore = "started by only_the_focused_program_can_copy_from_another_connection"]
fn second_process() {
    let Some(path) = std::env::var_os("DOMA_HELPER_TEST_SOCKET") else {
        return;
    };
    let mut app = App::connect(std::path::Path::new(&path));
    assert!(device(&mut app).1.is_none());
    copy(&mut app, "rejected");
    assert!(app.saw(&Seen::DragCancelled));
}

#[test]
fn the_same_pid_with_a_different_executable_loses_clipboard_access() {
    let (session, keep, thread) = start();
    let mut window = helper(&session);
    let mut writer = helper(&session);
    window.window("Window", (200, 200), RED);
    copy(&mut writer, "dummy");
    compare(&session, &mut writer);
    let mut timer = helper(&session);
    let (clear, offer) = device(&mut timer);

    // Model exec by changing which executable matches, leaving both connections and /proc in place.
    session.call(|state| state.protocols.helpers.program = Some("/another/program".into()));
    assert!(device(&mut timer).1.is_none());
    let (read, write) = rustix::pipe::pipe().unwrap();
    offer.unwrap().receive("text/plain".into(), write.as_fd());
    drop(write);
    clear.set_selection(None);
    timer.roundtrip();
    assert!(readable(&read, std::time::Instant::now() + PATIENCE));
    assert_eq!(rustix::io::read(read, &mut [0_u8; 1]).unwrap(), 0);
    writer.take();
    copy(&mut writer, "rejected");
    assert!(writer.saw(&Seen::DragCancelled));
    session.call(|state| state.protocols.helpers.program = std::env::current_exe().ok());
    compare(&session, &mut writer);
    drop((writer, window, timer, keep));
    thread.join().unwrap();
}
