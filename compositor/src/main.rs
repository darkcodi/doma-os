//! Windows, input and displays. See the library for how it works.

use std::{
    fs::File,
    io::Write,
    os::fd::{OwnedFd, RawFd},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use clap::Parser;
use doma_compositor::{
    frame::Frames,
    options::{CursorTheme, Keyboard, Listen, Mode, Options, Renderer, parse_display},
    run::{Compositor, StartError},
    sockets::{SocketError, take, take_writer},
    state::State,
    thirdparty,
};
use doma_look::LookPlace;
use doma_screens::{Folders, protocol::Display};

/// Doma's compositor. The session manager starts it, and nobody else has to.
#[derive(Debug, Parser)]
#[command(name = "doma-compositor", version)]
struct Arguments {
    /// Where to show windows: in memory only, in a window of another desktop, or on the displays of this computer
    #[arg(long, value_enum, default_value_t)]
    backend: Mode,
    /// What draws, on a display and in a window of another desktop
    #[arg(long, value_enum, default_value_t)]
    renderer: Renderer,
    /// A display of the headless or nested mode, such as 1440x900 or 1440x900@60*1.5/90+0+0. Can be repeated
    #[arg(long = "display", value_name = "SIZE", value_parser = parse_display)]
    displays: Vec<Display>,
    /// The socket for apps, as a name or a path. Without it, the first free wayland-doma-N
    #[arg(long, value_name = "NAME", conflicts_with = "wayland_fd")]
    wayland: Option<PathBuf>,
    /// A listening socket for apps, from the session manager
    #[arg(long, value_name = "FD")]
    wayland_fd: Option<RawFd>,
    /// A listening socket for the parts of the desktop
    #[arg(long, value_name = "FD")]
    shell_fd: Option<RawFd>,
    /// A listening socket for desktop.sock
    #[arg(long, value_name = "FD")]
    desktop_fd: Option<RawFd>,
    /// A listening socket for screen.sock
    #[arg(long, value_name = "FD")]
    screen_fd: Option<RawFd>,
    /// A listening socket for doma screen, for the owner of a virtual screen alone
    #[arg(long, value_name = "FD")]
    screen_owner_fd: Option<RawFd>,
    /// Answer doma screen although this isn't a virtual screen. For test images: whoever connects sees and does everything
    #[arg(long)]
    allow_screen: bool,
    /// Takes one line when programs can connect, or when they never will
    #[arg(long, value_name = "FD")]
    ready_fd: Option<RawFd>,
    /// The folder where windows and their places are remembered
    #[arg(long, value_name = "FOLDER")]
    state: Option<PathBuf>,
    /// The program that shows X11 apps, or off
    #[arg(long, value_name = "PROGRAM", default_value = thirdparty::x11::PROGRAM)]
    satellite: PathBuf,
    /// Show nothing of the session until it is unlocked
    #[arg(long)]
    locked: bool,
    /// Show the greeter: no app can connect, and there are no shortcuts
    #[arg(long, conflicts_with_all = ["wayland", "wayland_fd"])]
    greeter: bool,
    /// Keyboard layouts, such as us or us,de
    #[arg(long, value_name = "LAYOUTS", default_value = "us")]
    keyboard: String,
    /// Variants of the layouts, such as ,nodeadkeys
    #[arg(long, value_name = "VARIANTS", default_value = "")]
    keyboard_variant: String,
    /// The theme of the pointer. Without it, a plain arrow
    #[arg(long, value_name = "THEME")]
    cursor_theme: Option<String>,
    /// The size of the pointer
    #[arg(long, value_name = "PIXELS", default_value_t = 24, value_parser = clap::value_parser!(u32).range(1..=256))]
    cursor_size: u32,
}

impl Arguments {
    /// Has to run before anything else opens a file.
    fn into_options(self) -> Result<Options, SocketError> {
        let given = |number: Option<RawFd>| -> Result<Option<OwnedFd>, SocketError> {
            number.map(take).transpose()
        };
        let or_off = |socket: Option<OwnedFd>| socket.map_or(Listen::Off, Listen::Given);
        // A virtual screen has a runtime folder of its own. Without a session manager, nobody else makes these two there, and
        // Doma's apps need them.
        let alone = self.backend == Mode::Headless && self.screen_fd.is_some();
        let or_own = |socket: Option<OwnedFd>| match socket {
            None if alone => Listen::Free,
            socket => or_off(socket),
        };
        let wayland = match (given(self.wayland_fd)?, self.wayland) {
            (Some(socket), _) => Listen::Given(socket),
            (None, Some(name)) => Listen::At(name),
            (None, None) if self.greeter => Listen::Off,
            (None, None) => Listen::Free,
        };
        let mut displays = self.displays;
        if displays.is_empty() {
            displays.push(Display::default());
        }
        Ok(Options {
            mode: self.backend,
            renderer: self.renderer,
            displays,
            wayland,
            shell: or_own(given(self.shell_fd)?),
            desktop: or_own(given(self.desktop_fd)?),
            screen: or_off(given(self.screen_fd)?),
            screen_owner: or_off(given(self.screen_owner_fd)?),
            // Beside the others, at doma/watch.sock. Without them it isn't opened.
            screen_watch: Listen::Free,
            allow_screen: self.allow_screen,
            screen_folders: Folders {
                pictures: std::env::var_os("DOMA_PICTURES").map(PathBuf::from),
                logs: std::env::var_os("DOMA_LOGS").map(PathBuf::from),
            },
            keyboard: Keyboard {
                layout: self.keyboard,
                variant: self.keyboard_variant,
                ..Keyboard::default()
            },
            cursor: CursorTheme {
                name: self.cursor_theme,
                size: self.cursor_size,
            },
            locked: self.locked,
            greeter: self.greeter,
            // In a window or without any display, nobody is late.
            on_time: self.backend.chosen() == Mode::Drm && !self.greeter,
            state: self.state,
            satellite: Some(self.satellite).filter(|program| program.as_os_str() != "off"),
            app_proxy: None,
            whole_within: Duration::from_secs(5),
            ..Options::default()
        })
    }
}

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    doma_log::start("info,smithay=warn");
    let ready = match arguments.ready_fd.map(take_writer).transpose() {
        Ok(ready) => ready.map(File::from),
        Err(error) => return fail(&error, None),
    };
    let options = match arguments.into_options() {
        Ok(options) => options,
        Err(error) => return fail(&error, ready),
    };

    let mut compositor = match start(options) {
        Ok(compositor) => compositor,
        Err(error) => return fail(&error, ready),
    };
    if let Some(ready) = ready {
        let mut line = serde_json::json!({ "pid": std::process::id() });
        if let Some(display) = thirdparty::x11_display(compositor.state()) {
            line["x11"] = display.into();
        }
        say(ready, &line);
    }
    match compositor.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&error, None),
    }
}

fn start(options: Options) -> Result<Compositor, StartError> {
    // The greeter has no windows that could be moved.
    let framed = !options.greeter;
    let mut compositor = Compositor::new(options)?;
    compositor.stop_on_signals()?;
    if framed {
        match Frames::new(&LookPlace::find()) {
            Ok(frames) => {
                let remote = compositor.remote()?;
                let news = move || drop(remote.send(State::redraw_all));
                let frames = frames.with_news(Arc::new(news));
                compositor.state().set_decor(Box::new(frames));
            }
            // `Super` and a button still move and resize windows, so the owner can work and repair it.
            Err(error) => tracing::error!("{error}"),
        }
    }
    Ok(compositor)
}

fn fail(error: &dyn std::error::Error, ready: Option<File>) -> ExitCode {
    tracing::error!("{error}");
    if let Some(ready) = ready {
        say(ready, &serde_json::json!({ "failed": error.to_string() }));
    }
    ExitCode::FAILURE
}

/// The one line that the session manager waits for.
fn say(mut ready: File, line: &serde_json::Value) {
    if let Err(error) = writeln!(ready, "{line}") {
        tracing::error!("The session manager didn't get the news: {error}");
    }
}
