//! Against a machine that speaks like QEMU, on sockets of its own.

use super::*;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::time::Duration;
use tokio::time::timeout;

const BGRX: u32 = 0x2002_0888;

/// What a person did, as the machine understood it.
type Heard = mpsc::UnboundedSender<String>;

struct Keys(Heard);
#[zbus::interface(name = "org.qemu.Display1.Keyboard")]
impl Keys {
    fn press(&self, key: u32) {
        let _ = self.0.send(format!("press {key:#x}"));
    }
    fn release(&self, key: u32) {
        let _ = self.0.send(format!("release {key:#x}"));
    }
}

struct Pointer(Heard);
#[zbus::interface(name = "org.qemu.Display1.Mouse")]
impl Pointer {
    fn press(&self, button: u32) {
        let _ = self.0.send(format!("button {button} down"));
    }
    fn release(&self, button: u32) {
        let _ = self.0.send(format!("button {button} up"));
    }
    fn set_abs_position(&self, x: u32, y: u32) {
        let _ = self.0.send(format!("at {x},{y}"));
    }
}

/// Gives the test the socket on which it can draw.
struct Machine {
    listeners: mpsc::UnboundedSender<UnixStream>,
    heard: Heard,
}
#[zbus::interface(name = "org.qemu.Display1.Console")]
impl Machine {
    fn register_listener(&self, listener: zbus::OwnedFd) {
        let stream = UnixStream::from(std::os::fd::OwnedFd::from(listener));
        let _ = self.listeners.send(stream);
    }
    #[zbus(name = "SetUIInfo")]
    fn set_ui_info(&self, _wmm: u16, _hmm: u16, _x: i32, _y: i32, width: u32, height: u32) {
        let _ = self.heard.send(format!("size {width}×{height}"));
    }
}

struct Preview {
    screen: Screen,
    say: mpsc::UnboundedSender<Say>,
    told: mpsc::UnboundedReceiver<Told>,
    heard: mpsc::UnboundedReceiver<String>,
    /// The machine's side of the picture.
    draw: Option<zbus::Connection>,
    machine: Option<zbus::Connection>,
    _folder: tempfile::TempDir,
}

async fn within<T>(what: impl Future<Output = Option<T>>) -> T {
    timeout(Duration::from_secs(10), what)
        .await
        .expect("within ten seconds")
        .expect("somebody is still there")
}

impl Preview {
    async fn start() -> Preview {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("display.sock");
        let door = UnixListener::bind(&socket).unwrap();
        let (say, heard_say) = mpsc::unbounded_channel();
        let (tell, told) = mpsc::unbounded_channel();
        let screen = Screen::default();
        let tell = move |what| {
            let _ = tell.send(what);
        };
        tokio::spawn(show(socket, screen.clone(), heard_say, tell));
        let (stream, _) = tokio::task::spawn_blocking(move || door.accept())
            .await
            .unwrap()
            .unwrap();
        let (listeners, mut arrived) = mpsc::unbounded_channel();
        let (heard_by, heard) = mpsc::unbounded_channel();
        let machine = Machine {
            listeners,
            heard: heard_by.clone(),
        };
        let machine = zbus::connection::Builder::unix_stream(stream)
            .server(zbus::Guid::generate())
            .p2p()
            .serve_at(CONSOLE, machine)
            .serve_at(CONSOLE, Keys(heard_by.clone()))
            .serve_at(CONSOLE, Pointer(heard_by))
            .build()
            .await
            .unwrap();
        let stream = within(arrived.recv()).await;
        let draw = zbus::connection::Builder::unix_stream(stream)
            .server(zbus::Guid::generate())
            .p2p()
            .build()
            .await
            .unwrap();
        Preview {
            screen,
            say,
            told,
            heard,
            draw: Some(draw),
            machine: Some(machine),
            _folder: folder,
        }
    }

    async fn call(
        &self,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) {
        let draw = self.draw.as_ref().unwrap();
        let none = None::<zbus::names::BusName<'_>>;
        draw.call_method(none, LISTENER, Some(interface), method, body)
            .await
            .unwrap();
    }
    async fn scanout(&self, width: u32, height: u32, bgr: [u8; 3]) {
        let pixel = [bgr[0], bgr[1], bgr[2], 0];
        let data = pixel.repeat((width * height) as usize);
        let body = (width, height, width * 4, BGRX, data);
        self.call("org.qemu.Display1.Listener", "Scanout", &body)
            .await;
    }
    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let frame = self.screen.frame();
        let at = ((y * frame.width + x) * 4) as usize;
        frame.rgba[at..at + 4].try_into().unwrap()
    }
}

#[tokio::test]
async fn the_picture_arrives_and_so_does_every_change() {
    let mut preview = Preview::start().await;
    preview.scanout(8, 4, [1, 2, 3]).await;
    assert_eq!(within(preview.told.recv()).await, Told::Changed);
    assert_eq!(preview.pixel(7, 3), [3, 2, 1, 255]);
    let whole = preview.screen.frame().take_changed().unwrap();
    assert_eq!((whole.width, whole.height), (8, 4));

    let update = |x: i32, y: i32| (x, y, 2, 1, 8u32, BGRX, vec![9u8, 8, 7, 0, 9, 8, 7, 0]);
    let listener = "org.qemu.Display1.Listener";
    preview.call(listener, "Update", &update(1, 1)).await;
    preview.call(listener, "Update", &update(5, 2)).await;
    assert_eq!(within(preview.told.recv()).await, Told::Changed);
    assert!(
        preview.told.try_recv().is_err(),
        "told once until it is drawn"
    );
    assert_eq!(preview.pixel(2, 1), [7, 8, 9, 255]);
    let changed = preview.screen.frame().take_changed().unwrap();
    let both = Area {
        x: 1,
        y: 1,
        width: 6,
        height: 2,
    };
    assert_eq!(changed, both);
}

#[tokio::test]
async fn a_machine_that_lies_about_sizes_changes_nothing() {
    let preview = Preview::start().await;
    preview.scanout(8, 4, [1, 2, 3]).await;
    let listener = "org.qemu.Display1.Listener";
    let number = preview.screen.frame().number;
    for (x, y, w, h, stride, format, bytes) in [
        (7, 0, 2, 1, 8u32, BGRX, 8),
        (-1, 0, 1, 1, 4, BGRX, 4),
        (0, 0, 2, 2, 8, BGRX, 8),
        (0, 0, 2, 1, 4, BGRX, 8),
        (0, 0, 0, 0, 0, BGRX, 0),
        (i32::MAX, i32::MAX, i32::MAX, i32::MAX, u32::MAX, BGRX, 8),
        (0, 0, 1, 1, 4, 0x1234, 4),
    ] {
        let body = (x, y, w, h, stride, format, vec![5u8; bytes]);
        preview.call(listener, "Update", &body).await;
    }
    let huge = (u32::MAX, u32::MAX, 4u32, BGRX, vec![0u8; 16]);
    preview.call(listener, "Scanout", &huge).await;
    let frame = preview.screen.frame();
    assert_eq!((frame.width, frame.height), (8, 4));
    assert_eq!(frame.number, number);
}

#[tokio::test]
async fn a_shared_picture_is_read_without_the_socket() {
    let mut preview = Preview::start().await;
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&[4, 5, 6, 0].repeat(16)).unwrap();
    let interface = "org.qemu.Display1.Listener.Unix.Map";
    let handle = zbus::Fd::from(std::os::fd::OwnedFd::from(file.try_clone().unwrap()));
    let body = (handle, 0u32, 4u32, 4u32, 16u32, BGRX);
    preview.call(interface, "ScanoutMap", &body).await;
    assert_eq!(within(preview.told.recv()).await, Told::Changed);
    assert_eq!(preview.pixel(3, 3), [6, 5, 4, 255]);
    preview.screen.frame().take_changed();

    use std::os::unix::fs::FileExt;
    file.write_all_at(&[1, 1, 1, 0], 16 + 4).unwrap();
    preview.call(interface, "UpdateMap", &(1, 1, 1, 1)).await;
    assert_eq!(preview.pixel(1, 1), [1, 1, 1, 255]);
    // The machine makes the file shorter than it said. Nothing breaks.
    file.set_len(8).unwrap();
    preview.call(interface, "UpdateMap", &(0, 0, 4, 4)).await;
    assert_eq!(preview.pixel(3, 3), [6, 5, 4, 255]);
}

#[tokio::test]
async fn keys_and_pointer_go_in() {
    let mut preview = Preview::start().await;
    for what in [
        Say::Press(125),
        Say::Release(125),
        Say::Press(9999),
        Say::Pointer { x: 3, y: 4 },
        Say::Button {
            button: Button::Right,
            down: true,
        },
        Say::Wheel { dx: 0, dy: -1 },
        Say::Size {
            width: 920,
            height: 578,
        },
    ] {
        preview.say.send(what).unwrap();
    }
    for expected in [
        "press 0xdb",
        "release 0xdb",
        "at 3,4",
        "button 2 down",
        "button 3 down",
        "button 3 up",
        "size 920×578",
    ] {
        assert_eq!(within(preview.heard.recv()).await, expected);
    }
}

#[tokio::test]
async fn it_notices_when_the_machine_is_gone() {
    let mut preview = Preview::start().await;
    preview.draw = None;
    preview.machine = None;
    assert!(matches!(within(preview.told.recv()).await, Told::Over(_)));
}

#[tokio::test]
async fn a_picture_on_the_graphics_card_is_reported() {
    let mut preview = Preview::start().await;
    let file = zbus::Fd::from(std::os::fd::OwnedFd::from(tempfile::tempfile().unwrap()));
    let body = (file, 4u32, 4u32, 16u32, 0u32, 0u64, false);
    preview
        .call("org.qemu.Display1.Listener", "ScanoutDMABUF", &body)
        .await;
    assert_eq!(within(preview.told.recv()).await, Told::OnTheCard);
}

#[test]
fn sixteen_bits_become_full_colors() {
    let mut out = [0; 8];
    Format::Rgb565.convert(&[0xff, 0xff, 0x00, 0xf8], &mut out);
    assert_eq!(out, [255, 255, 255, 255, 255, 0, 0, 255]);
}
