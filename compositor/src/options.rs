//! What the compositor is started with. `main.rs` reads it from the command line, tests build it by hand.

use std::{os::fd::OwnedFd, path::PathBuf, time::Duration};

use doma_profile::CapsLock;
pub use doma_profile::NextLayout;
use doma_screens::protocol::Display;

/// Where windows are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Mode {
    /// In a window if there is a desktop to open it on, and on this computer's displays otherwise.
    #[default]
    Auto,
    /// Nowhere: displays that exist only in memory, drawn without a graphics card.
    Headless,
    /// In a window on another desktop.
    Nested,
    /// On this computer's displays.
    Drm,
}

impl Mode {
    /// What [`Mode::Auto`] stands for here.
    pub fn chosen(self) -> Mode {
        let is_inside = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
        match self {
            Mode::Auto if is_inside => Mode::Nested,
            Mode::Auto => Mode::Drm,
            mode => mode,
        }
    }
}

/// What draws in the nested mode and on real displays. The headless mode always uses the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Renderer {
    /// The graphics card if there is one, and the processor otherwise.
    #[default]
    Auto,
    /// OpenGL, also where the processor has to pretend to be a graphics card.
    Gles,
    /// The processor.
    Pixman,
}

/// A socket that programs connect to.
#[derive(Debug, Default)]
pub enum Listen {
    /// The session manager made it and keeps it when the compositor is replaced.
    Given(OwnedFd),
    /// A name in `$XDG_RUNTIME_DIR`, or an absolute path.
    At(PathBuf),
    /// The first free `wayland-doma-N` in `$XDG_RUNTIME_DIR`.
    #[default]
    Free,
    /// Not at all.
    Off,
}

/// The keys, as `xkeyboard-config` names them. An empty string means its default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyboard {
    pub rules: String,
    pub model: String,
    /// One layout or several, such as `us,de`.
    pub layout: String,
    /// One per layout, such as `,nodeadkeys`.
    pub variant: String,
    /// Such as `grp:alt_shift_toggle`.
    pub options: Option<String>,
    /// Milliseconds until a held key repeats. Apps repeat keys themselves, the compositor only tells them how.
    pub delay: i32,
    /// Repeats per second. 0 turns repeating off.
    pub rate: i32,
    /// On when a session begins, and whenever this changes.
    pub num_lock: bool,
    /// What goes on to the next of several layouts.
    pub next_layout: NextLayout,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            rules: String::new(),
            model: String::new(),
            layout: "us".into(),
            variant: String::new(),
            options: None,
            delay: 400,
            rate: 30,
            num_lock: false,
            next_layout: NextLayout::default(),
        }
    }
}

impl Keyboard {
    /// These layouts, with keys that behave as a profile wants it. Without that, as if it said nothing.
    pub fn of(layout: String, variant: String, keys: Option<doma_profile::Keyboard>) -> Keyboard {
        let keys = keys.unwrap_or_default();
        // With a single layout there is nothing to go on to, and the key stays what it is.
        let several = layout.contains(',');
        // The names are those of xkeyboard-config.
        let caps_lock = match (keys.next_layout, keys.caps_lock) {
            (NextLayout::CapsLock, _) if several => Some("grp:caps_toggle"),
            (_, CapsLock::Capitals) => None,
            (_, CapsLock::Ctrl) => Some("ctrl:nocaps"),
            (_, CapsLock::Esc) => Some("caps:escape"),
            (_, CapsLock::Nothing) => Some("caps:none"),
        };
        Keyboard {
            layout,
            variant,
            options: caps_lock.map(str::to_owned),
            delay: keys.repeat_after.try_into().unwrap_or(i32::MAX),
            rate: keys.repeats_per_second.try_into().unwrap_or(i32::MAX),
            num_lock: keys.num_lock,
            next_layout: keys.next_layout,
            ..Keyboard::default()
        }
    }

    /// The same with these layouts.
    pub(crate) fn with_layouts(&self, layouts: &[(&str, &str)]) -> Keyboard {
        let (codes, variants): (Vec<&str>, Vec<&str>) = layouts.iter().copied().unzip();
        Keyboard {
            layout: codes.join(","),
            variant: variants.join(","),
            ..self.clone()
        }
    }

    /// Each layout with its variant, in order.
    pub(crate) fn layouts(&self) -> Vec<(&str, &str)> {
        let mut variants = self.variant.split(',');
        let layouts = self.layout.split(',');
        layouts
            .map(|layout| (layout, variants.next().unwrap_or_default()))
            .collect()
    }
}

/// Where the pictures of the pointer come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorTheme {
    /// A theme in the usual icon folders. `None` uses the plain arrow that is built in, which looks the same everywhere.
    pub name: Option<String>,
    /// Logical pixels.
    pub size: u32,
}

impl Default for CursorTheme {
    fn default() -> Self {
        CursorTheme {
            name: None,
            size: 24,
        }
    }
}

#[derive(Debug)]
pub struct Options {
    pub mode: Mode,
    pub renderer: Renderer,
    /// The desktop that the nested mode opens its windows on, as a name or a path. `None` is the one in `WAYLAND_DISPLAY`.
    pub outer: Option<PathBuf>,
    /// The displays of the headless and the nested mode. Real ones are found, not listed.
    pub displays: Vec<Display>,
    /// For every app.
    pub wayland: Listen,
    /// For Doma's own parts. Here they also see the private protocols.
    pub shell: Listen,
    /// For [`crate::desktop`]: `desktop.sock`.
    pub desktop: Listen,
    /// For [`crate::screen`]: `screen.sock`.
    pub screen: Listen,
    /// The same for the owner of a virtual screen alone. What they take over, only they hand back.
    pub screen_owner: Listen,
    /// For watching a screen live, see [`crate::screen::watch`]. Only together with one of the two above.
    pub screen_watch: Listen,
    /// Answers `doma screen` also where somebody could be sitting in front of it: in a window and on real displays. For test
    /// images. A headless session always answers.
    pub allow_screen: bool,
    /// Where `doma screen` puts pictures and what programs write.
    pub screen_folders: doma_screens::Folders,
    pub keyboard: Keyboard,
    pub cursor: CursorTheme,
    /// Starts covered. Nothing of the session is visible until [`crate::desktop`] opens it.
    pub locked: bool,
    /// Shows the greeter: no apps can connect, and shortcuts do nothing.
    pub greeter: bool,
    /// Its thread goes before every ordinary program, see [`crate::on_time`].
    pub on_time: bool,
    /// What is behind everything while no wallpaper is there: red, green and blue from 0 to 1. The blue of the desktop.
    pub backdrop: [f32; 3],
    /// Where windows and their places are remembered.
    pub state: Option<PathBuf>,
    /// The program that shows X11 apps, as a name in `PATH` or a path. `None` leaves these apps out.
    pub satellite: Option<PathBuf>,
    /// This process is the app proxy, whatever its program is called. For tests, which run the proxy themselves.
    pub app_proxy: Option<i32>,
    /// How long a display may show the picture of whoever had it before, while the parts of the desktop start
    /// (`compositor/src/whole.rs`).
    pub whole_within: Duration,
}

/// The color of the desktop. It is there from the first moment, so that nothing flashes between the unlock screen, the sign-in and
/// the session.
pub(crate) fn desk() -> [f32; 3] {
    let desk = doma_look::Look::built_in().color(doma_look::Paint::Desk);
    [desk.r, desk.g, desk.b].map(|part| f32::from(part) / 255.0)
}

impl Default for Options {
    fn default() -> Self {
        Options {
            mode: Mode::Auto,
            renderer: Renderer::Auto,
            outer: None,
            displays: Vec::new(),
            wayland: Listen::Free,
            shell: Listen::Off,
            desktop: Listen::Off,
            screen: Listen::Off,
            screen_owner: Listen::Off,
            screen_watch: Listen::Off,
            allow_screen: false,
            screen_folders: doma_screens::Folders::default(),
            keyboard: Keyboard::default(),
            cursor: CursorTheme::default(),
            locked: false,
            greeter: false,
            backdrop: desk(),
            state: None,
            satellite: None,
            app_proxy: None,
            on_time: false,
            whole_within: Duration::ZERO,
        }
    }
}

/// The largest width or height a display can have. Bigger pictures don't fit into memory anyway.
pub const LARGEST: u32 = 16_384;

/// Reads `1440x900@60*1.5/90+100+0`: size, refresh rate in Hz, scale, rotation in degrees and position.
/// Everything after the size can be left out.
pub fn parse_display(text: &str) -> Result<Display, String> {
    let wrong = |what: &str| {
        format!(
            "\"{text}\" doesn't describe a display: {what}. Write it like 1440x900, or 1440x900@60*1.5/90+0+0."
        )
    };
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == 'x'))
        .unwrap_or(text.len());
    let (size, mut rest) = text.split_at(end);
    let (width, height) = size
        .split_once('x')
        .ok_or_else(|| wrong("the size is missing"))?;
    let mut display = Display {
        name: String::new(),
        width: width
            .parse()
            .map_err(|_| wrong("the width isn't a number"))?,
        height: height
            .parse()
            .map_err(|_| wrong("the height isn't a number"))?,
        ..Display::default()
    };
    let mut position = 0;
    while let Some(sign) = rest.chars().next() {
        rest = &rest[sign.len_utf8()..];
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let (value, next) = rest.split_at(end);
        let number: f64 = value
            .parse()
            .map_err(|_| wrong(&format!("\"{sign}\" isn't followed by a number")))?;
        match sign {
            '@' => display.refresh = (number * 1000.0).round() as u32,
            '*' => display.scale = number,
            '/' => display.rotation = number as u16,
            '+' | '-' => {
                let number = if sign == '-' { -number } else { number } as i32;
                match position {
                    0 => display.x = number,
                    1 => display.y = number,
                    _ => return Err(wrong("it has more than one position")),
                }
                position += 1;
            }
            _ => return Err(wrong(&format!("\"{sign}\" has no meaning here"))),
        }
        rest = next;
    }
    check_display(&display).map_err(|problem| wrong(&problem))?;
    Ok(display)
}

/// Whether a display can exist at all.
pub fn check_display(display: &Display) -> Result<(), String> {
    if display.width == 0 || display.height == 0 {
        return Err("the size is empty".into());
    }
    if display.width > LARGEST || display.height > LARGEST {
        return Err(format!("it is larger than {LARGEST} pixels"));
    }
    if !display.scale.is_finite() || !(0.5..=8.0).contains(&display.scale) {
        return Err("the scale has to be between 0.5 and 8".into());
    }
    if ![0, 90, 180, 270].contains(&display.rotation) {
        return Err("the rotation has to be 0, 90, 180 or 270 degrees".into());
    }
    if !(1_000..=1_000_000).contains(&display.refresh) {
        return Err("the refresh rate has to be between 1 and 1000 Hz".into());
    }
    if display.x.unsigned_abs() > 1_000_000 || display.y.unsigned_abs() > 1_000_000 {
        return Err("the position is too far away".into());
    }
    Ok(())
}

/// Gives every display a name, and a place to those that all came without one: side by side, from left to right.
pub fn arrange(displays: &mut [Display]) {
    let placed = displays
        .iter()
        .any(|display| display.x != 0 || display.y != 0);
    let mut x = 0;
    for (index, display) in displays.iter_mut().enumerate() {
        if display.name.is_empty() {
            display.name = format!("HEADLESS-{}", index + 1);
        }
        if !placed {
            display.x = x;
            let width = if display.rotation % 180 == 0 {
                display.width
            } else {
                display.height
            };
            x += (f64::from(width) / display.scale).ceil() as i32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_enough() {
        let display = parse_display("1440x900").unwrap();
        assert_eq!((display.width, display.height), (1440, 900));
        assert_eq!(
            (display.refresh, display.scale, display.rotation),
            (60_000, 1.0, 0)
        );
    }

    #[test]
    fn everything_can_be_said() {
        let display = parse_display("5120x2160@119.88*1.5/270-100+20").unwrap();
        assert_eq!(display.refresh, 119_880);
        assert_eq!(display.scale, 1.5);
        assert_eq!(display.rotation, 270);
        assert_eq!((display.x, display.y), (-100, 20));
    }

    #[test]
    fn nonsense_is_refused_with_a_reason() {
        for (text, reason) in [
            ("", "size is missing"),
            ("wide", "size is missing"),
            ("0x900", "size is empty"),
            ("x900", "width isn't a number"),
            ("99999x900", "larger than"),
            ("1440x900@", "isn't followed by a number"),
            ("1440x900@0", "refresh rate"),
            ("1440x900*0", "scale"),
            ("1440x900*1e9", "has no meaning"),
            ("1440x900/45", "rotation"),
            ("1440x900+1+2+3", "more than one position"),
            ("1440x900ä1", "has no meaning"),
        ] {
            let error = parse_display(text).expect_err(text);
            assert!(error.contains(reason), "{text}: {error}");
        }
    }

    #[test]
    fn displays_without_a_place_stand_side_by_side() {
        let mut displays = vec![
            parse_display("1000x500").unwrap(),
            parse_display("1000x500*2").unwrap(),
            parse_display("1000x500/90").unwrap(),
            parse_display("1000x500").unwrap(),
        ];
        arrange(&mut displays);
        assert_eq!(
            displays.iter().map(|d| d.x).collect::<Vec<_>>(),
            [0, 1000, 1500, 2000]
        );
        assert_eq!(displays[3].name, "HEADLESS-4");
    }

    #[test]
    fn places_that_were_given_stay() {
        let mut displays = vec![
            parse_display("1000x500+0+500").unwrap(),
            parse_display("1000x500").unwrap(),
        ];
        arrange(&mut displays);
        assert_eq!((displays[0].x, displays[0].y), (0, 500));
        assert_eq!((displays[1].x, displays[1].y), (0, 0));
    }
}
