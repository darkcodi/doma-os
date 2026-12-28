//! `doma screen`: opens a virtual screen, reads it and acts on it (docs/TESTING.md, "Virtual screens").

use crate::builds;
use crate::error::{Error, Result};
use crate::output::Said;
use crate::profile::read_text;
use clap::{Subcommand, ValueEnum};
use doma_screens::protocol::{
    Action, Button, Display, Failure, Outcome, Rect, Reply, Target, Until,
};
use doma_screens::{
    Client, Create, Fixture, LiveScreen, Picture, ScreenInfo, Screens, Tolerance, check_action,
    compare_pictures, difference_picture, parse_size, read_action,
};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

/// Finds one control. Everything given has to match.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct At {
    /// An app, which means its active window, or the number of a window, such as #3
    #[arg(long, value_name = "WINDOW")]
    window: Option<String>,
    /// The control's ID, such as explorer.persistence
    #[arg(long, value_name = "ID")]
    id: Option<String>,
    /// What it is, such as button or folder
    #[arg(long, value_name = "ROLE")]
    role: Option<String>,
    /// What it is called on the screen
    #[arg(long, value_name = "NAME")]
    name: Option<String>,
    /// A place on the screen, for apps that don't describe their controls
    #[arg(long, value_name = "X,Y", value_parser = point, allow_hyphen_values = true)]
    at: Option<Point>,
    /// The frame this was read from. Refused if the window has drawn since
    #[arg(long, value_name = "FRAME")]
    seen: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point(f64, f64);

/// Where something is dragged to.
#[derive(Debug, Clone, Default, clap::Args)]
struct To {
    #[arg(long, value_name = "WINDOW")]
    to_window: Option<String>,
    #[arg(long, value_name = "ID")]
    to_id: Option<String>,
    #[arg(long, value_name = "ROLE")]
    to_role: Option<String>,
    #[arg(long, value_name = "NAME")]
    to_name: Option<String>,
    #[arg(long, value_name = "X,Y", value_parser = point, allow_hyphen_values = true)]
    to_at: Option<Point>,
}

/// What a control has to be like. Nothing given: it is there and can be seen.
#[derive(Debug, Clone, Default, clap::Args)]
struct Is {
    #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
    value: Option<String>,
    /// It is called this now
    #[arg(long, value_name = "NAME")]
    name_is: Option<String>,
    #[arg(long)]
    focused: bool,
    #[arg(long, conflicts_with = "enabled")]
    disabled: bool,
    #[arg(long)]
    enabled: bool,
    #[arg(long, conflicts_with = "unchecked")]
    checked: bool,
    #[arg(long)]
    unchecked: bool,
    /// It isn't there any more
    #[arg(long)]
    gone: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum MouseButton {
    Left,
    Right,
    Middle,
    /// At the side of a mouse, as Forward
    Back,
    Forward,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Make a screen with a home folder of its own
    Create {
        /// Small letters, digits and hyphens
        name: String,
        /// What is in the home folder: a name from tests/fixtures. Nothing, unless given
        #[arg(long, value_name = "FIXTURE")]
        fixture: Option<String>,
        /// Such as 1440x900
        #[arg(long, value_name = "SIZE")]
        size: Option<String>,
        #[arg(long, value_name = "SCALE")]
        scale: Option<f64>,
        #[command(flatten)]
        options: builds::Options,
    },
    /// All screens. One in the shell of a task is called TASK:SCREEN out here, and can be watched, paused and taken over
    List,
    /// The variables that a program needs to be on this screen
    Env { screen: String },
    /// Start a program on the screen
    Run {
        screen: String,
        /// Wait until its window has drawn something
        #[arg(long)]
        wait_ready: bool,
        /// One of Doma's apps, such as explorer, or any program
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// All controls of a window
    Tree {
        screen: String,
        #[arg(long, value_name = "WINDOW")]
        window: Option<String>,
    },
    /// All windows, the oldest first: their app, title and place, and whether one is active, minimized or maximized
    Windows { screen: String },
    /// Click on a control or a place
    Click {
        screen: String,
        #[command(flatten)]
        target: At,
        #[arg(long, default_value = "left")]
        button: MouseButton,
        /// 2 for a double-click
        #[arg(long, value_name = "TIMES")]
        count: Option<u32>,
        /// Keys to hold, such as Ctrl
        #[arg(long, value_name = "KEY", value_delimiter = ',')]
        held: Vec<String>,
    },
    /// Double-click
    Open {
        screen: String,
        #[command(flatten)]
        target: At,
    },
    /// Move the pointer there
    Hover {
        screen: String,
        #[command(flatten)]
        target: At,
    },
    /// Drag one thing onto another
    Drag {
        screen: String,
        #[command(flatten)]
        from: At,
        #[command(flatten)]
        to: To,
        #[arg(long, value_name = "KEY", value_delimiter = ',')]
        held: Vec<String>,
    },
    /// Scroll, with the pointer there
    Scroll {
        screen: String,
        #[command(flatten)]
        target: At,
        /// To the right
        #[arg(
            long,
            value_name = "PIXELS",
            default_value_t = 0.0,
            allow_hyphen_values = true
        )]
        dx: f64,
        /// Down
        #[arg(
            long,
            value_name = "PIXELS",
            default_value_t = 0.0,
            allow_hyphen_values = true
        )]
        dy: f64,
    },
    /// Type text, into a control if one is given
    Type {
        screen: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
        #[command(flatten)]
        target: At,
    },
    /// Press keys, such as Super+B
    Press { screen: String, keys: String },
    /// Use a control's own action, without the pointer
    Invoke {
        screen: String,
        #[command(flatten)]
        target: At,
        /// Such as click, expand or set-value
        #[arg(long)]
        action: String,
        #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
        value: Option<String>,
    },
    /// Wait until a control is as described
    Wait {
        screen: String,
        #[command(flatten)]
        target: At,
        #[command(flatten)]
        is: Is,
        /// Such as 10s or 500ms
        #[arg(long, value_name = "TIME", default_value = "10s", value_parser = time)]
        timeout: Duration,
    },
    /// Fail at once if a control isn't as described
    Check {
        screen: String,
        #[command(flatten)]
        target: At,
        #[command(flatten)]
        is: Is,
    },
    /// Wait until nothing has drawn for a while
    Settle {
        screen: String,
        #[arg(long, value_name = "TIME", default_value = "200ms", value_parser = time)]
        quiet: Duration,
        #[arg(long, value_name = "TIME", default_value = "10s", value_parser = time)]
        timeout: Duration,
    },
    /// Let minutes pass in which nobody touches the computer. They pass at once
    LeaveAlone { screen: String, minutes: u32 },
    /// Take a picture of the screen, or of one window
    Capture {
        screen: String,
        #[arg(long, value_name = "WINDOW")]
        window: Option<String>,
        #[arg(long, value_name = "X,Y,WIDTH,HEIGHT", value_parser = region, allow_hyphen_values = true)]
        region: Option<Rect>,
        /// A PNG file
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
    },
    /// What is different from the fixture's profile, or from a picture
    Diff {
        screen: String,
        #[arg(long, required_unless_present = "against", conflicts_with = "against")]
        profile: bool,
        #[arg(long, value_name = "PICTURE")]
        against: Option<PathBuf>,
        #[arg(long, value_name = "WINDOW", requires = "against")]
        window: Option<String>,
        /// Where a picture with the differences marked goes
        #[arg(long, value_name = "FILE", requires = "against")]
        out: Option<PathBuf>,
    },
    /// Count frames, wakeups, processor time and memory for a while
    Stats {
        screen: String,
        #[arg(long = "for", value_name = "TIME", default_value = "10s", value_parser = time)]
        time: Duration,
    },
    /// Do several steps in one request. Stops at the first that fails
    Do {
        screen: String,
        /// A JSON list of steps. A hyphen reads it from the input
        file: PathBuf,
    },
    /// Watch a screen live. Every new picture replaces the last one in a file, for a viewer that reloads it
    ///
    /// Prints one line for each picture, and one when somebody pauses the screen or takes it over. Ends with the screen,
    /// or with Ctrl+C.
    Watch {
        screen: String,
        /// Where the pictures go, one file for each display. The screen's own folder, unless given
        #[arg(long, value_name = "FOLDER")]
        out: Option<PathBuf>,
    },
    /// Read colors, fonts and spacing again
    ReloadLook { screen: String },
    /// Take over: agents can't act on the screen until it is handed back
    TakeOver { screen: String },
    /// Let agents act on the screen again
    HandBack { screen: String },
    /// Nobody can act on the screen until it goes on
    Pause { screen: String },
    /// Go on after a pause
    Resume { screen: String },
    /// End everything on the screen and remove its files
    Destroy { screen: String },
    /// Offer all of this to an agent, over the Model Context Protocol
    Mcp {
        #[command(flatten)]
        options: builds::Options,
    },
}

impl From<doma_screens::Error> for Error {
    fn from(error: doma_screens::Error) -> Error {
        match error {
            doma_screens::Error::Step(failure) => (*failure).into(),
            doma_screens::Error::Io { .. } | doma_screens::Error::DidntStart(_) => {
                Error::failed(error.to_string())
            }
            doma_screens::Error::Refused(message) => Error::refused(message),
        }
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        let error = Error::new(failure.code.clone(), failure.message.clone());
        error.with("failure", &failure)
    }
}

pub fn point(text: &str) -> Result<Point, String> {
    let wrong = || format!("\"{text}\" isn't a place such as 120,80");
    let (x, y) = text.split_once(',').ok_or_else(wrong)?;
    let number = |text: &str| text.trim().parse::<f64>().map_err(|_| wrong());
    Ok(Point(number(x)?, number(y)?))
}

fn region(text: &str) -> Result<Rect, String> {
    let wrong = || format!("\"{text}\" isn't a region such as 0,0,400,300");
    let numbers: Vec<f64> = text
        .split(',')
        .map(|part| part.trim().parse().map_err(|_| wrong()))
        .collect::<Result<_, _>>()?;
    match numbers.as_slice() {
        [x, y, width, height] => Ok(Rect {
            x: *x,
            y: *y,
            width: *width,
            height: *height,
        }),
        _ => Err(wrong()),
    }
}

/// `10s`, `500ms`, `2m`.
pub fn time(text: &str) -> Result<Duration, String> {
    let wrong = || format!("\"{text}\" isn't a time such as 10s or 500ms");
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let number: f64 = digits.parse().map_err(|_| wrong())?;
    let seconds = match &text[digits.len()..] {
        "ms" => number / 1000.0,
        "s" => number,
        "m" => number * 60.0,
        "h" => number * 3600.0,
        _ => return Err(wrong()),
    };
    Duration::try_from_secs_f64(seconds).map_err(|_| wrong())
}

pub fn milliseconds(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

impl From<At> for Target {
    fn from(at: At) -> Target {
        Target {
            window: at.window,
            id: at.id,
            role: at.role,
            name: at.name,
            at: at.at.map(|Point(x, y)| (x, y)),
            seen: at.seen,
        }
    }
}

impl From<To> for Target {
    fn from(to: To) -> Target {
        Target {
            window: to.to_window,
            id: to.to_id,
            role: to.to_role,
            name: to.to_name,
            at: to.to_at.map(|Point(x, y)| (x, y)),
            seen: None,
        }
    }
}

impl From<Is> for Until {
    fn from(is: Is) -> Until {
        let either = |yes: bool, no: bool| match (yes, no) {
            (false, false) => None,
            _ => Some(yes),
        };
        Until {
            value: is.value,
            name: is.name_is,
            focused: is.focused.then_some(true),
            disabled: either(is.disabled, is.enabled),
            checked: either(is.checked, is.unchecked),
            gone: is.gone,
        }
    }
}

/// A screen by its name, with words that say what to do if there is none.
pub fn open(name: &str) -> Result<LiveScreen> {
    let screens = Screens::of_this_user()?;
    screens.open(name).map_err(|error| {
        let known = screens.list().unwrap_or_default();
        match known.iter().any(|screen| screen.name == name) {
            true => error.into(),
            false => Error::not_found(error.to_string() + &in_tasks(name)),
        }
    })
}

/// Where else a screen of this name is.
fn in_tasks(name: &str) -> String {
    let all = crate::tasks::screens();
    let names = all.iter().filter_map(|screen| screen["name"].as_str());
    let same: Vec<&str> = names
        .filter(|known| crate::tasks::split(known).is_some_and(|(_, screen)| screen == name))
        .collect();
    match same.is_empty() {
        true => String::new(),
        false => format!(" In a task, there is {}.", same.join(" and ")),
    }
}

/// Whoever answers for this screen. With a slash in it, the name is a socket: the one of a test VM, for example.
pub fn client(name: &str) -> Result<Client> {
    if name.contains('/') {
        return Ok(Client::connect(Path::new(name))?);
    }
    if let Some((task, screen)) = crate::tasks::split(name) {
        let socket = crate::tasks::agent(task, screen)?;
        return Ok(Client::connect(&socket.path())?);
    }
    Ok(running(name)?.client()?)
}

pub fn running(name: &str) -> Result<LiveScreen> {
    let screen = open(name)?;
    if !screen.is_running() {
        return Err(Error::new(
            "unavailable",
            format!(
                "The screen {name} has ended. Its logs are in {}.",
                screen.info.logs.display()
            ),
        ));
    }
    Ok(screen)
}

/// One step, checked before anybody sees it.
fn step(name: &str, action: Action) -> Result<Outcome> {
    check_action(&action).map_err(|e| Error::new("unsupported", e))?;
    let outcome = client(name)?.step(action.clone())?;
    remember(name, &[action]);
    Ok(outcome)
}

/// What was done on a screen, one step per line, for `doma dev record`.
const STEPS: &str = "steps.jsonl";

/// Writes down steps that worked. A screen without a folder, or with a full disk, simply has no memory.
fn remember(name: &str, steps: &[Action]) {
    let steps = steps
        .iter()
        .filter(|step| step.acts() || matches!(step, Action::Wait { .. } | Action::Check { .. }));
    let lines: String = steps
        .filter_map(|step| serde_json::to_string(step).ok())
        .map(|step| step + "\n")
        .collect();
    if lines.is_empty() || name.contains(['/', ':']) {
        return;
    }
    if let Ok(screen) = open(name) {
        let file = File::options()
            .create(true)
            .append(true)
            .open(screen.info.logs.join(STEPS));
        let _ = file.and_then(|mut file| file.write_all(lines.as_bytes()));
    }
}

pub fn steps_so_far(screen: &LiveScreen) -> Result<Vec<Value>> {
    let path = screen.info.logs.join(STEPS);
    let text = match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        text => text.map_err(Error::reading(&path))?,
    };
    let steps = text.lines().map(serde_json::from_str);
    steps
        .collect::<Result<_, _>>()
        .map_err(|e| Error::failed(format!("{} can't be read: {e}.", path.display())))
}

fn json(value: &impl serde::Serialize) -> Said {
    Said::new(value, "")
}

fn fine() -> Said {
    json(&json!({"ok": true}))
}

pub fn run(args: Args) -> Result<Said> {
    let act = |screen: &str, action: Action| Ok(json(&step(screen, action)?));
    let owner = |screen: &str, action: Action| -> Result<Said> {
        if let Some((task, screen)) = crate::tasks::split(screen) {
            let socket = crate::tasks::owner(task, screen)?;
            Client::connect(&socket.path())?.step(action)?;
            return Ok(fine());
        }
        open(screen)?.owner()?.step(action)?;
        Ok(fine())
    };
    match args.command {
        Command::Create {
            name,
            fixture,
            size,
            scale,
            options,
        } => {
            let size = size.as_deref();
            Ok(json(&create(
                &name,
                fixture.as_deref(),
                size,
                scale,
                &options,
            )?))
        }
        Command::Mcp { options } => crate::mcp::serve(&options),
        Command::List => {
            let screens = Screens::of_this_user()?.list()?;
            let mut all: Vec<Value> = screens.iter().map(|screen| json!(screen)).collect();
            all.extend(crate::tasks::screens());
            Ok(json(&all))
        }
        Command::Env { screen } => Ok(json(&json!({"env": open(&screen)?.info.environment}))),
        Command::Run {
            screen,
            wait_ready,
            command,
        } => act(
            &screen,
            Action::Run {
                command,
                wait_ready,
            },
        ),
        Command::Tree { screen, window } => Ok(json(&step(&screen, Action::Tree { window })?.tree)),
        Command::Windows { screen } => {
            let windows = step(&screen, Action::Windows)?.windows;
            Ok(json(&windows.unwrap_or_default()))
        }
        Command::Click {
            screen,
            target,
            button,
            count,
            held,
        } => act(
            &screen,
            Action::Click {
                target: target.into(),
                button: match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Right => Button::Right,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Back => Button::Back,
                    MouseButton::Forward => Button::Forward,
                },
                count,
                held,
            },
        ),
        Command::Open { screen, target } => act(
            &screen,
            Action::Open {
                target: target.into(),
            },
        ),
        Command::Hover { screen, target } => act(
            &screen,
            Action::Hover {
                target: target.into(),
            },
        ),
        Command::Drag {
            screen,
            from,
            to,
            held,
        } => act(
            &screen,
            Action::Drag {
                from: from.into(),
                to: to.into(),
                held,
            },
        ),
        Command::Scroll {
            screen,
            target,
            dx,
            dy,
        } => act(
            &screen,
            Action::Scroll {
                target: target.into(),
                dx,
                dy,
            },
        ),
        Command::Type {
            screen,
            text,
            target,
        } => {
            let target = Some(Target::from(target)).filter(|t| *t != Target::default());
            act(&screen, Action::Type { text, target })
        }
        Command::Press { screen, keys } => act(&screen, Action::Press { keys }),
        Command::Invoke {
            screen,
            target,
            action,
            value,
        } => act(
            &screen,
            Action::Invoke {
                target: target.into(),
                action,
                value,
            },
        ),
        Command::Wait {
            screen,
            target,
            is,
            timeout,
        } => act(
            &screen,
            Action::Wait {
                target: target.into(),
                until: is.into(),
                timeout_ms: milliseconds(timeout),
            },
        ),
        Command::Check { screen, target, is } => act(
            &screen,
            Action::Check {
                target: target.into(),
                until: is.into(),
            },
        ),
        Command::Settle {
            screen,
            quiet,
            timeout,
        } => act(
            &screen,
            Action::Settle {
                quiet_ms: milliseconds(quiet),
                timeout_ms: milliseconds(timeout),
            },
        ),
        Command::LeaveAlone { screen, minutes } => act(&screen, Action::LeaveAlone { minutes }),
        Command::Capture {
            screen,
            window,
            region,
            out,
        } => act(
            &screen,
            Action::Capture {
                window,
                region,
                out: Some(crate::paths::absolute(&out)?.to_string_lossy().into_owned()),
            },
        ),
        Command::Diff {
            screen,
            against: Some(picture),
            window,
            out,
            ..
        } => against(&screen, &picture, window, out),
        Command::Diff { screen, .. } => Ok(json(&open(&screen)?.profile_changes()?)),
        Command::Stats { screen, time } => {
            let for_ms = milliseconds(time);
            Ok(json(&step(&screen, Action::Stats { for_ms })?.stats))
        }
        Command::Do { screen, file } => several(&screen, &file),
        Command::Watch { screen, out } => crate::watch::watch(&screen, out.as_deref()),
        Command::ReloadLook { screen } => act(&screen, Action::ReloadLook),
        Command::TakeOver { screen } => owner(&screen, Action::TakeOver),
        Command::HandBack { screen } => owner(&screen, Action::HandBack),
        Command::Pause { screen } => owner(&screen, Action::Pause),
        Command::Resume { screen } => owner(&screen, Action::Resume),
        Command::Destroy { screen } => {
            destroy(&screen)?;
            Ok(fine())
        }
    }
}

pub fn destroy(name: &str) -> Result<()> {
    let screens = Screens::of_this_user()?;
    let there = screens.list()?.iter().any(|screen| screen.name == name);
    screens.destroy(name).map_err(|error| match there {
        true => error.into(),
        false => Error::not_found(error.to_string()),
    })
}

/// An empty home folder, for whoever names no fixture.
fn nothing_prepared() -> Result<Fixture> {
    let settings = toml::from_str("schema = 1\ntitle = \"An empty home folder\"\n");
    Ok(Fixture {
        name: "empty".into(),
        folder: PathBuf::from("/nonexistent"),
        settings: settings.map_err(|e| Error::failed(e.to_string()))?,
    })
}

pub fn create(
    name: &str,
    fixture: Option<&str>,
    size: Option<&str>,
    scale: Option<f64>,
    options: &builds::Options,
) -> Result<ScreenInfo> {
    let fixture = match fixture {
        Some(fixture) => {
            let fixtures = options.tests()?.join("fixtures");
            let there = fixtures.join(fixture).join("fixture.toml").is_file();
            Fixture::named(&fixtures, fixture).map_err(|error| match there {
                true => Error::from(error),
                false => Error::not_found(error.to_string()),
            })?
        }
        None => nothing_prepared()?,
    };
    let build = options.build()?;
    let mut display = fixture
        .display()
        .map_err(|e| Error::new("unsupported", e))?;
    if let Some(size) = size {
        let (width, height) = parse_size(size).map_err(|e| Error::new("unsupported", e))?;
        display = Display {
            width,
            height,
            ..display
        };
    }
    display.scale = scale.unwrap_or(display.scale);
    let mut wanted = Create::new(name, fixture, build.compositor);
    wanted.displays = vec![display];
    wanted.programs = vec![build.programs];
    wanted.build = Some(build.id);
    wanted.sandbox = options.sandbox();
    wanted.network = options.network;
    Ok(Screens::of_this_user()?.create(&wanted)?.info)
}

fn against(
    name: &str,
    picture: &Path,
    window: Option<String>,
    out: Option<PathBuf>,
) -> Result<Said> {
    let before = Picture::load(picture)?;
    let capture = Action::Capture {
        window,
        region: None,
        out: None,
    };
    let taken = step(name, capture)?.picture;
    let taken = taken.ok_or_else(|| Error::failed("The screen took no picture."))?;
    let taken = PathBuf::from(taken);
    let after = Picture::load(&taken)?;
    let exact = Tolerance::default();
    let Some(difference) = compare_pictures(&before, &after, &exact) else {
        let same = json!({"equal": true, "pixels": 0, "bounds": null, "picture": null});
        return Ok(json(&same));
    };
    let bounds = difference.areas.iter().copied().reduce(|a, b| a.union(&b));
    let marked = match difference.sizes {
        // There is nothing to mark in two pictures of different sizes. The new one says more.
        Some(_) => taken,
        None => {
            let marked = out.unwrap_or_else(|| taken.with_extension("difference.png"));
            difference_picture(&before, &after, &exact).save(&marked)?;
            marked
        }
    };
    let whole = json!({
        "equal": false,
        "pixels": difference.pixels,
        "bounds": bounds,
        "sizes": difference.sizes,
        "picture": marked,
        "message": difference.describe(),
    });
    Ok(json(&whole).exit(1))
}

fn several(name: &str, file: &Path) -> Result<Said> {
    let text = read_text(file)?;
    let steps: Vec<Value> = serde_json::from_str(&text).map_err(|e| {
        Error::refused(format!(
            "{} isn't a list of steps in JSON: {e}.",
            file.display()
        ))
    })?;
    let reply = steps_on(name, &steps)?;
    let exit = reply
        .failure
        .clone()
        .map_or(0, |failure| Error::from(failure).exit_code());
    Ok(json(&reply).exit(exit))
}

/// Reads and checks all steps before the first one is sent.
pub fn steps_on(name: &str, steps: &[Value]) -> Result<Reply> {
    let actions = steps.iter().enumerate().map(|(i, step)| {
        read_action(step).map_err(|e| Error::new("unsupported", format!("Step {i}: {e}")))
    });
    let actions = actions.collect::<Result<Vec<Action>>>()?;
    let reply = client(name)?.run(actions.clone())?;
    remember(name, &actions[..reply.results.len().min(actions.len())]);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_places_and_regions() {
        assert_eq!(time("10s"), Ok(Duration::from_secs(10)));
        assert_eq!(time("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(time("1.5m"), Ok(Duration::from_secs(90)));
        for wrong in ["", "s", "10", "10x", "-1s", "1e999s", "NaNs"] {
            assert!(time(wrong).is_err(), "{wrong}");
        }
        assert_eq!(point("120,-80.5"), Ok(Point(120.0, -80.5)));
        assert!(point("120").is_err());
        assert!(region("0,0,400,300").is_ok_and(|r| r.width == 400.0));
        assert!(region("0,0,400").is_err());
    }
}
