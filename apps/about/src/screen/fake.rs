//! A machine that speaks like QEMU, on sockets of its own.

use super::{CLIPBOARD, CONSOLE, LISTENER, TEXT};
use std::os::unix::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

/// Red, green and blue from above, in the order of most machines.
pub const BGRX: u32 = 0x2002_0888;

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

/// The clipboard inside, with a text in it.
struct Clipboard(Heard);
#[zbus::interface(name = "org.qemu.Display1.Clipboard")]
impl Clipboard {
    fn register(&self) {
        let _ = self.0.send("the clipboard".into());
    }
    fn grab(&self, _selection: u32, serial: u32, formats: Vec<String>) {
        let _ = self.0.send(format!("copied {serial} {formats:?}"));
    }
    fn request(&self, _selection: u32, _formats: Vec<String>) -> (String, Vec<u8>) {
        (TEXT.into(), b"made inside".into())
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

/// The machine's side of a preview.
pub struct FakeMachine {
    /// Draws. `None` ends that connection.
    pub draw: Option<zbus::Connection>,
    pub machine: Option<zbus::Connection>,
    pub heard: mpsc::UnboundedReceiver<String>,
}

impl FakeMachine {
    /// Waits for a window at this door, and answers it.
    pub async fn answer(door: UnixListener) -> zbus::Result<FakeMachine> {
        let failed = |why: &str| zbus::Error::Failure(why.into());
        let stream = tokio::task::spawn_blocking(move || door.accept());
        let (stream, _) = stream
            .await
            .map_err(|_| failed("nobody waits"))?
            .map_err(|_| failed("nobody came"))?;
        let (listeners, mut arrived) = mpsc::unbounded_channel();
        let (heard_by, heard) = mpsc::unbounded_channel();
        let console = Machine {
            listeners,
            heard: heard_by.clone(),
        };
        let machine = zbus::connection::Builder::unix_stream(stream)
            .server(zbus::Guid::generate())
            .p2p()
            .serve_at(CONSOLE, console)
            .serve_at(CONSOLE, Keys(heard_by.clone()))
            .serve_at(CONSOLE, Pointer(heard_by.clone()))
            .serve_at(CLIPBOARD, Clipboard(heard_by))
            .build()
            .await?;
        let mut heard = heard;
        let stream = arrived.recv().await.ok_or_else(|| failed("no listener"))?;
        let draw = zbus::connection::Builder::unix_stream(stream)
            .server(zbus::Guid::generate())
            .p2p()
            .build()
            .await?;
        // The window takes part in the clipboard before anything else.
        if heard.recv().await.as_deref() != Some("the clipboard") {
            return Err(failed("nobody shares the clipboard"));
        }
        Ok(FakeMachine {
            draw: Some(draw),
            machine: Some(machine),
            heard,
        })
    }

    pub async fn call(
        &self,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) -> zbus::Result<()> {
        let none = None::<zbus::names::BusName<'_>>;
        match &self.draw {
            Some(draw) => draw
                .call_method(none, LISTENER, Some(interface), method, body)
                .await
                .map(drop),
            None => Err(zbus::Error::InvalidReply),
        }
    }

    /// Shows a whole picture: red, green, blue and anything, row by row.
    pub async fn show(&self, width: u32, height: u32, rgba: &[u8]) -> zbus::Result<()> {
        let data: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], 0])
            .collect();
        let body = (width, height, width * 4, BGRX, data);
        self.call("org.qemu.Display1.Listener", "Scanout", &body)
            .await
    }
}
