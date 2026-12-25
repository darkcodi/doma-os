//! Against a machine that speaks like QEMU, on sockets of its own.

use super::fake::{BGRX, FakeMachine};
use super::*;
use std::io::Write;
use std::os::unix::net::UnixListener;
use std::time::Duration;
use tokio::time::timeout;

struct Preview {
    screen: Screen,
    say: mpsc::UnboundedSender<Say>,
    told: mpsc::UnboundedReceiver<Told>,
    machine: FakeMachine,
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
        let (say, said) = mpsc::unbounded_channel();
        let (tell, told) = mpsc::unbounded_channel();
        let screen = Screen::default();
        let tell = move |what| {
            let _ = tell.send(what);
        };
        tokio::spawn(show(socket, screen.clone(), said, tell));
        Preview {
            screen,
            say,
            told,
            machine: FakeMachine::answer(door).await.unwrap(),
            _folder: folder,
        }
    }

    async fn call(
        &self,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) {
        self.machine.call(interface, method, body).await.unwrap();
    }
    async fn scanout(&self, width: u32, height: u32, rgb: [u8; 3]) {
        let pixel = [rgb[0], rgb[1], rgb[2], 0];
        let data = pixel.repeat((width * height) as usize);
        self.machine.show(width, height, &data).await.unwrap();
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
    preview.scanout(8, 4, [3, 2, 1]).await;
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
        assert_eq!(within(preview.machine.heard.recv()).await, expected);
    }
}

#[tokio::test]
async fn it_notices_when_the_machine_is_gone() {
    let mut preview = Preview::start().await;
    preview.machine.draw = None;
    preview.machine.machine = None;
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

#[tokio::test]
async fn both_desktops_share_a_clipboard() {
    let mut preview = Preview::start().await;
    let machine = preview.machine.machine.clone().unwrap();
    let ask = async |method: &str, body: &(dyn Fn(&mut Vec<String>) + Sync)| {
        let mut formats = Vec::new();
        body(&mut formats);
        let none = None::<&str>;
        let name = Some("org.qemu.Display1.Clipboard");
        match method {
            "Register" => {
                machine
                    .call_method(none, CLIPBOARD, name, method, &())
                    .await
            }
            "Grab" => {
                let body = (0_u32, 7_u32, formats);
                machine
                    .call_method(none, CLIPBOARD, name, method, &body)
                    .await
            }
            _ => {
                let body = (0_u32, formats);
                machine
                    .call_method(none, CLIPBOARD, name, method, &body)
                    .await
            }
        }
    };
    let text = |formats: &mut Vec<String>| formats.push(TEXT.into());
    assert!(ask("Request", &text).await.is_err(), "nothing was copied");

    let copied = |number: u32| format!("copied {number} [\"{TEXT}\"]");
    preview
        .say
        .send(Say::Copied("made outside".into()))
        .unwrap();
    assert_eq!(within(preview.machine.heard.recv()).await, copied(1));
    // The agent inside came later, and QEMU counts from the start.
    ask("Register", &|_| {}).await.unwrap();
    assert_eq!(within(preview.machine.heard.recv()).await, copied(1));
    let reply = ask("Request", &text).await.unwrap();
    let (_, content): (String, Vec<u8>) = reply.body().deserialize().unwrap();
    assert_eq!(content, b"made outside");

    ask("Grab", &text).await.unwrap();
    assert_eq!(
        within(preview.told.recv()).await,
        Told::Copied("made inside".into())
    );
    assert!(ask("Request", &text).await.is_err(), "it is inside now");
    preview.say.send(Say::Copied("again".into())).unwrap();
    assert_eq!(within(preview.machine.heard.recv()).await, copied(8));
}
