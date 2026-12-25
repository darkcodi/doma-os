//! The picture of a preview, and what a person does in it.
//!
//! The machine that a preview runs in offers its display on a private socket. QEMU speaks D-Bus there, straight to
//! whoever connects (its documentation, "D-Bus display"): it calls us with every part of the picture that changed, and
//! takes keys and the pointer. [`show`] is that conversation. The picture is in a [`Screen`], which the window reads when
//! it draws.
//!
//! The system inside belongs to somebody else, so nothing it says about sizes is believed: a part that doesn't fit into
//! the picture, or brings fewer bytes than it says, is left out.

use rustix::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::mpsc;

/// The largest picture there is room for: two of the largest displays side by side.
const LARGEST_SIDE: u32 = 16_384;
const LARGEST: u64 = 16_384 * 8_192;

/// A part of the picture, in its own pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    /// The smallest area with both in it.
    fn with(self, other: Area) -> Area {
        if self.width == 0 || self.height == 0 {
            return other;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Area {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }
}

/// What the display of the other desktop shows now.
#[derive(Debug, Default)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and 255, row by row.
    pub rgba: Vec<u8>,
    /// What changed since the window took it last.
    changed: Option<Area>,
    /// Counts the changes, so that a window can tell two pictures apart.
    pub number: u64,
}

impl Frame {
    /// What has to be drawn again. Asking takes it.
    pub fn take_changed(&mut self) -> Option<Area> {
        self.changed.take()
    }

    /// True if nobody has been told about a change that isn't drawn yet.
    fn note(&mut self, area: Area) -> bool {
        self.number += 1;
        let news = self.changed.is_none();
        self.changed = Some(self.changed.map_or(area, |c| c.with(area)));
        news
    }

    fn whole(&self) -> Area {
        Area {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> bool {
        let fits = (1..=LARGEST_SIDE).contains(&width)
            && (1..=LARGEST_SIDE).contains(&height)
            && width as u64 * height as u64 <= LARGEST;
        if fits && (self.width, self.height) != (width, height) {
            (self.width, self.height) = (width, height);
            self.rgba.clear();
            self.rgba.resize(width as usize * height as usize * 4, 255);
            self.changed = None;
        }
        fits
    }

    /// Copies rows of pixels into the picture. True if they fit and make sense.
    fn put(&mut self, area: Area, format: Format, stride: usize, data: &[u8]) -> bool {
        let inside = area
            .x
            .checked_add(area.width)
            .is_some_and(|r| r <= self.width)
            && area
                .y
                .checked_add(area.height)
                .is_some_and(|b| b <= self.height);
        let row = area.width as usize * format.bytes();
        let enough = area.height > 0
            && stride >= row
            && (stride as u64 * (area.height as u64 - 1) + row as u64) <= data.len() as u64;
        if !inside || !enough || row == 0 {
            return false;
        }
        for line in 0..area.height as usize {
            let from = &data[line * stride..][..row];
            let at = ((area.y as usize + line) * self.width as usize + area.x as usize) * 4;
            let to = &mut self.rgba[at..at + area.width as usize * 4];
            format.convert(from, to);
        }
        true
    }

    fn clear(&mut self) {
        self.rgba.fill(0);
        self.rgba
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|a| *a = 255);
    }
}

/// The picture, shared between the conversation and the window. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct Screen(Arc<Mutex<Frame>>);

impl Screen {
    pub fn frame(&self) -> MutexGuard<'_, Frame> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PartialEq for Screen {
    fn eq(&self, other: &Screen) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// How the bytes of a pixel are ordered, as pixman names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    /// Blue first in memory: `x8r8g8b8` and `a8r8g8b8`.
    Bgrx,
    /// Red first in memory: `x8b8g8r8` and `a8b8g8r8`.
    Rgbx,
    /// `r5g6b5`, which consoles use before a driver is there.
    Rgb565,
}

impl Format {
    fn of(number: u32) -> Option<Format> {
        match number {
            0x2002_0888 | 0x2002_8888 => Some(Format::Bgrx),
            0x2003_0888 | 0x2003_8888 => Some(Format::Rgbx),
            0x1002_0565 => Some(Format::Rgb565),
            _ => None,
        }
    }

    fn bytes(self) -> usize {
        match self {
            Format::Bgrx | Format::Rgbx => 4,
            Format::Rgb565 => 2,
        }
    }

    fn convert(self, from: &[u8], to: &mut [u8]) {
        let to = to.as_chunks_mut::<4>().0.iter_mut();
        let pixels = from.chunks_exact(self.bytes()).zip(to);
        match self {
            Format::Bgrx => pixels.for_each(|(p, to)| *to = [p[2], p[1], p[0], 255]),
            Format::Rgbx => pixels.for_each(|(p, to)| *to = [p[0], p[1], p[2], 255]),
            Format::Rgb565 => pixels.for_each(|(p, to)| {
                let v = u16::from_le_bytes([p[0], p[1]]) as u32;
                let wide = |v: u32, bits: u32| (v * 255 / ((1 << bits) - 1)) as u8;
                let (r, g, b) = (v >> 11, (v >> 5) & 63, v & 31);
                *to = [wide(r, 5), wide(g, 6), wide(b, 5), 255];
            }),
        }
    }
}

/// What a person does in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Say {
    /// A Linux key code.
    Press(u32),
    Release(u32),
    /// Where the pointer is, in pixels of the picture.
    Pointer {
        x: u32,
        y: u32,
    },
    Button {
        button: Button,
        down: bool,
    },
    /// Notches, down and to the right.
    Wheel {
        dx: i32,
        dy: i32,
    },
    /// The owner has this on the clipboard.
    Copied(String),
    /// The window has a new size in physical pixels, and the desktop inside follows.
    Size {
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    Back,
    Forward,
}

impl Button {
    fn number(self) -> u32 {
        match self {
            Button::Left => 0,
            Button::Middle => 1,
            Button::Right => 2,
            Button::Back => 5,
            Button::Forward => 6,
        }
    }
}

/// What the window hears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Told {
    /// The picture changed. Said once until the window has taken it, however often it changes.
    Changed,
    /// The picture is on the graphics card, where this window can't read it.
    OnTheCard,
    /// Somebody inside has copied this.
    Copied(String),
    /// The conversation is over. The machine is gone, or never came.
    Over(String),
}

#[zbus::proxy(interface = "org.qemu.Display1.Console", assume_defaults = false)]
trait Console {
    fn register_listener(&self, listener: zbus::Fd<'_>) -> zbus::Result<()>;
    #[zbus(name = "SetUIInfo")]
    fn set_ui_info(
        &self,
        width_mm: u16,
        height_mm: u16,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.qemu.Display1.Keyboard", assume_defaults = false)]
trait Keyboard {
    fn press(&self, key: u32) -> zbus::Result<()>;
    fn release(&self, key: u32) -> zbus::Result<()>;
}

#[zbus::proxy(interface = "org.qemu.Display1.Mouse", assume_defaults = false)]
trait Mouse {
    fn press(&self, button: u32) -> zbus::Result<()>;
    fn release(&self, button: u32) -> zbus::Result<()>;
    fn set_abs_position(&self, x: u32, y: u32) -> zbus::Result<()>;
}

/// Without a bus in between, nobody looks at this name. The library wants one.
const MACHINE: &str = "org.qemu";
const CONSOLE: &str = "/org/qemu/Display1/Console_0";
const LISTENER: &str = "/org/qemu/Display1/Listener";
/// QEMU then leaves the picture in memory that both can read, and no pixel goes through the socket.
const SHARED: &str = "org.qemu.Display1.Listener.Unix.Map";

type Tell = Arc<dyn Fn(Told) + Send + Sync>;

struct Listener {
    screen: Screen,
    tell: Tell,
}

impl Listener {
    fn change(&self, change: impl FnOnce(&mut Frame) -> Option<Area>) {
        let mut frame = self.screen.frame();
        let news = change(&mut frame).is_some_and(|area| frame.note(area));
        drop(frame);
        if news {
            (self.tell)(Told::Changed);
        }
    }
}

/// A part as D-Bus brings it. The machine could say anything.
fn area(x: i32, y: i32, width: i32, height: i32) -> Option<Area> {
    let number = |n: i32| u32::try_from(n).ok();
    Some(Area {
        x: number(x)?,
        y: number(y)?,
        width: number(width).filter(|n| *n > 0)?,
        height: number(height).filter(|n| *n > 0)?,
    })
}

#[zbus::interface(name = "org.qemu.Display1.Listener")]
impl Listener {
    fn scanout(&self, width: u32, height: u32, stride: u32, format: u32, data: Vec<u8>) {
        self.change(|frame| {
            let format = Format::of(format)?;
            if !frame.resize(width, height) {
                return None;
            }
            let whole = frame.whole();
            frame
                .put(whole, format, stride as usize, &data)
                .then_some(whole)
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &self,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        stride: u32,
        format: u32,
        data: Vec<u8>,
    ) {
        self.change(|frame| {
            let area = area(x, y, width, height)?;
            frame
                .put(area, Format::of(format)?, stride as usize, &data)
                .then_some(area)
        });
    }

    #[allow(clippy::too_many_arguments)]
    #[zbus(name = "ScanoutDMABUF")]
    fn scanout_dmabuf(
        &self,
        _buffer: zbus::OwnedFd,
        _width: u32,
        _height: u32,
        _stride: u32,
        _fourcc: u32,
        _modifier: u64,
        _y0_top: bool,
    ) {
        (self.tell)(Told::OnTheCard);
    }

    #[zbus(name = "UpdateDMABUF")]
    fn update_dmabuf(&self, _x: i32, _y: i32, _width: i32, _height: i32) {}

    /// The display was turned off.
    fn disable(&self) {
        self.change(|frame| {
            frame.clear();
            Some(frame.whole())
        });
    }

    /// The pointer on screen is the owner's own, so the one inside isn't drawn.
    fn mouse_set(&self, _x: i32, _y: i32, _on: i32) {}
    fn cursor_define(&self, _width: i32, _height: i32, _hot_x: i32, _hot_y: i32, _data: Vec<u8>) {}

    #[zbus(property)]
    fn interfaces(&self) -> Vec<String> {
        vec![SHARED.into()]
    }
}

/// The picture in memory that both can read.
struct SharedPicture {
    file: OwnedFd,
    offset: u64,
    stride: u32,
    format: Option<Format>,
}

struct SharedListener {
    listener: Listener,
    picture: Option<SharedPicture>,
}

impl SharedListener {
    fn copy(&self, area: Area) {
        let Some(picture) = &self.picture else {
            return;
        };
        self.listener.change(|frame| {
            let format = picture.format?;
            let row = (area.width as usize).checked_mul(format.bytes())?;
            // Before any memory is taken for it.
            if area.width > frame.width || area.height > frame.height {
                return None;
            }
            let mut data = vec![0; row * area.height as usize];
            for (line, to) in data.chunks_exact_mut(row).enumerate() {
                let y = area.y as u64 + line as u64;
                let at = picture.offset + y * picture.stride as u64;
                let at = at + area.x as u64 * format.bytes() as u64;
                // Reading can't be cut short by a file that shrinks, as looking into mapped memory could.
                read_exactly(&picture.file, to, at)?;
            }
            frame.put(area, format, row, &data).then_some(area)
        });
    }
}

fn read_exactly(file: &OwnedFd, mut to: &mut [u8], mut at: u64) -> Option<()> {
    while !to.is_empty() {
        let n = match rustix::io::pread(file, &mut *to, at) {
            Ok(0) => return None,
            Ok(n) => n,
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return None,
        };
        at += n as u64;
        to = &mut to[n..];
    }
    Some(())
}

#[zbus::interface(name = "org.qemu.Display1.Listener.Unix.Map")]
impl SharedListener {
    fn scanout_map(
        &mut self,
        handle: zbus::OwnedFd,
        offset: u32,
        width: u32,
        height: u32,
        stride: u32,
        format: u32,
    ) {
        if !self.listener.screen.frame().resize(width, height) {
            self.picture = None;
            return;
        }
        self.picture = Some(SharedPicture {
            file: handle.into(),
            offset: offset as u64,
            stride,
            format: Format::of(format),
        });
        self.copy(Area {
            x: 0,
            y: 0,
            width,
            height,
        });
    }

    fn update_map(&self, x: i32, y: i32, width: i32, height: i32) {
        if let Some(area) = area(x, y, width, height) {
            self.copy(area);
        }
    }
}

const CLIPBOARD: &str = "/org/qemu/Display1/Clipboard";
/// What QEMU calls a text.
const TEXT: &str = "text/plain;charset=utf-8";

#[zbus::proxy(interface = "org.qemu.Display1.Clipboard", assume_defaults = false)]
trait Clipboard {
    fn register(&self) -> zbus::Result<()>;
    fn grab(&self, selection: u32, serial: u32, formats: &[&str]) -> zbus::Result<()>;
    fn request(&self, selection: u32, formats: &[&str]) -> zbus::Result<(String, Vec<u8>)>;
}

/// The owner's clipboard, as QEMU sees it. Only the text for `Ctrl+V`, and not what the middle button pastes.
#[derive(Clone)]
struct Board {
    now: Arc<Mutex<Copied>>,
    news: mpsc::UnboundedSender<Clip>,
}

#[derive(Default)]
struct Copied {
    /// What was copied outside, unless something was copied inside since.
    text: Option<String>,
    /// Of the last copy on either side. The next one has a higher number.
    number: u32,
}

/// Something about the clipboard that needs an answer, but not before the call from QEMU is over.
enum Clip {
    /// QEMU counts from the start again, and has forgotten what was copied outside.
    Again,
    /// Something was copied inside.
    Inside,
}

impl Board {
    fn now(&self) -> MutexGuard<'_, Copied> {
        self.now.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// Tells QEMU that something was copied outside. The text goes there once somebody pastes it.
    async fn announce(&self, machine: &ClipboardProxy<'_>) -> zbus::Result<()> {
        let number = {
            let mut now = self.now();
            if now.text.is_none() {
                return Ok(());
            }
            now.number += 1;
            now.number
        };
        machine.grab(0, number, &[TEXT]).await
    }
}

#[zbus::interface(name = "org.qemu.Display1.Clipboard")]
impl Board {
    fn register(&self) {
        self.now().number = 0;
        let _ = self.news.send(Clip::Again);
    }

    fn unregister(&self) {}

    fn grab(&self, selection: u32, serial: u32, formats: Vec<String>) {
        if selection != 0 {
            return;
        }
        let mut now = self.now();
        now.number = serial;
        now.text = None;
        if formats.iter().any(|format| format == TEXT) {
            let _ = self.news.send(Clip::Inside);
        }
    }

    fn release(&self, _selection: u32) {}

    fn request(
        &self,
        selection: u32,
        _formats: Vec<String>,
    ) -> zbus::fdo::Result<(String, Vec<u8>)> {
        let text = self.now().text.clone().filter(|_| selection == 0);
        text.map(|text| (TEXT.into(), text.into_bytes()))
            .ok_or_else(|| zbus::fdo::Error::Failed("Nothing was copied.".into()))
    }
}

/// Shows the display behind this socket until the machine is gone or nobody has anything to say any more.
pub async fn show(
    socket: PathBuf,
    screen: Screen,
    mut say: mpsc::UnboundedReceiver<Say>,
    tell: impl Fn(Told) + Send + Sync + 'static,
) {
    let tell: Tell = Arc::new(tell);
    let over = match talk(socket, screen, &mut say, tell.clone()).await {
        Ok(()) => String::new(),
        Err(e) => e.to_string(),
    };
    tell(Told::Over(over));
}

async fn talk(
    socket: PathBuf,
    screen: Screen,
    say: &mut mpsc::UnboundedReceiver<Say>,
    tell: Tell,
) -> zbus::Result<()> {
    let io = |e: std::io::Error| zbus::Error::InputOutput(Arc::new(e));
    let peer = |stream| zbus::connection::Builder::unix_stream(stream).p2p();
    let (news, mut clips) = mpsc::unbounded_channel();
    let board = Board {
        now: Arc::default(),
        news,
    };
    let machine = peer(UnixStream::connect(socket).map_err(io)?)
        .serve_at(CLIPBOARD, board.clone())
        .build()
        .await?;
    let console = ConsoleProxy::builder(&machine)
        .destination(MACHINE)
        .path(CONSOLE)
        .build()
        .await?;
    let keyboard = KeyboardProxy::builder(&machine)
        .destination(MACHINE)
        .path(CONSOLE)
        .build()
        .await?;
    let mouse = MouseProxy::builder(&machine)
        .destination(MACHINE)
        .path(CONSOLE)
        .build()
        .await?;

    let clipboard = ClipboardProxy::builder(&machine)
        .destination(MACHINE)
        .path(CLIPBOARD)
        .build()
        .await?;

    // QEMU calls us on a connection of its own.
    let (ours, theirs) = UnixStream::pair().map_err(io)?;
    let listener = || Listener {
        screen: screen.clone(),
        tell: tell.clone(),
    };
    let shared = SharedListener {
        listener: listener(),
        picture: None,
    };
    let answers = peer(ours)
        .serve_at(LISTENER, listener())
        .serve_at(LISTENER, shared)
        .build();
    let theirs = std::os::fd::OwnedFd::from(theirs);
    let registered = console.register_listener(zbus::Fd::from(theirs));
    let (answers, registered) = tokio::join!(answers, registered);
    registered?;
    let answers = answers?;

    // A preview without a shared clipboard is still a preview.
    if let Err(error) = clipboard.register().await {
        tracing::info!("The preview has a clipboard of its own: {error}");
    }

    let mut inside = std::pin::pin!(gone(&answers));
    loop {
        let what = tokio::select! {
            what = say.recv() => what,
            Some(clip) = clips.recv() => {
                // The system inside may be too busy to answer. It must not hold up the keys.
                let (clipboard, board, tell) = (clipboard.clone(), board.clone(), tell.clone());
                tokio::spawn(async move {
                    match clip {
                        Clip::Again => drop(board.announce(&clipboard).await),
                        Clip::Inside => {
                            if let Ok((_, text)) = clipboard.request(0, &[TEXT]).await
                                && let Ok(text) = String::from_utf8(text)
                                && !text.is_empty()
                            {
                                tell(Told::Copied(text));
                            }
                        }
                    }
                });
                continue;
            }
            () = &mut inside => return Ok(()),
        };
        let Some(what) = what else {
            return Ok(());
        };
        // One key that can't be pressed is no reason to end.
        let _ = match what {
            Say::Press(code) => match key_number(code) {
                Some(key) => keyboard.press(key).await,
                None => Ok(()),
            },
            Say::Release(code) => match key_number(code) {
                Some(key) => keyboard.release(key).await,
                None => Ok(()),
            },
            Say::Pointer { x, y } => mouse.set_abs_position(x, y).await,
            Say::Button { button, down: true } => mouse.press(button.number()).await,
            Say::Button {
                button,
                down: false,
            } => mouse.release(button.number()).await,
            Say::Wheel { dx, dy } => {
                for (steps, up, down) in [(dy, 3, 4), (dx, 7, 8)] {
                    let button = if steps < 0 { up } else { down };
                    for _ in 0..steps.unsigned_abs().min(20) {
                        mouse.press(button).await?;
                        mouse.release(button).await?;
                    }
                }
                Ok(())
            }
            Say::Copied(text) => {
                board.now().text = Some(text);
                board.announce(&clipboard).await
            }
            Say::Size { width, height } => console.set_ui_info(0, 0, 0, 0, width, height).await,
        };
    }
}

/// Waits until the other side has closed the connection.
async fn gone(connection: &zbus::Connection) {
    use futures_util::StreamExt;
    let mut messages = zbus::MessageStream::from(connection);
    while let Some(message) = messages.next().await {
        if message.is_err() {
            return;
        }
    }
}

/// The number QEMU gives a key: its place on an old PC keyboard, with 128 added for the keys that came later.
fn key_number(code: u32) -> Option<u32> {
    Some(match code {
        1..=83 | 86..=88 => code,
        89 => 0x73,
        90 => 0x78,
        91 => 0x77,
        92 => 0x79,
        93 => 0x70,
        94 => 0x7b,
        96 => 0x9c,
        97 => 0x9d,
        98 => 0xb5,
        99 => 0x54,
        100 => 0xb8,
        102 => 0xc7,
        103 => 0xc8,
        104 => 0xc9,
        105 => 0xcb,
        106 => 0xcd,
        107 => 0xcf,
        108 => 0xd0,
        109 => 0xd1,
        110 => 0xd2,
        111 => 0xd3,
        113 => 0xa0,
        114 => 0xae,
        115 => 0xb0,
        116 => 0xde,
        117 => 0x59,
        119 => 0xc6,
        121 => 0x7e,
        122 => 0x72,
        123 => 0x71,
        124 => 0x7d,
        125 => 0xdb,
        126 => 0xdc,
        127 => 0xdd,
        163 => 0x99,
        164 => 0xa2,
        165 => 0x90,
        166 => 0xa4,
        _ => return None,
    })
}

#[cfg(any(test, feature = "fake"))]
pub mod fake;
#[cfg(test)]
mod tests;
