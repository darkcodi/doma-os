//! Stands in for programs that aren't in the room of an app: `ffmpeg`, `git`, `xdg-open`, and every other one that the owner has. A link
//! to this program has the name of each.
//!
//! It asks `doma-room` outside. After a yes, the program and what it needs are in the room, and this process becomes it. So folder,
//! terminal, pipes, signals and exit status are as if it had been there all the time.

// Only one half of what is said is of use here.
#[allow(dead_code)]
#[path = "../outside/words.rs"]
mod words;

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use words::{Reply, Wish};

/// As a shell says it.
const REFUSED: u8 = 126;
const MISSING: u8 = 127;

/// Apps bring these for their own programs and libraries. Others would load the wrong ones.
const OF_THE_APP: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "LD_AUDIT",
    "PYTHONHOME",
    "PYTHONPATH",
    "PERL5LIB",
    "PERLLIB",
    "RUBYLIB",
    "GEM_PATH",
    "NODE_PATH",
    "NODE_OPTIONS",
    "LUA_PATH",
    "LUA_CPATH",
    "GI_TYPELIB_PATH",
    "GIO_EXTRA_MODULES",
    "GIO_MODULE_DIR",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GTK_PATH",
    "GTK_EXE_PREFIX",
    "GTK_DATA_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GST_PLUGIN_PATH",
    "GST_PLUGIN_PATH_1_0",
    "GST_PLUGIN_SYSTEM_PATH",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
    "GST_PLUGIN_SCANNER",
    "QT_PLUGIN_PATH",
    "QT_QPA_PLATFORM_PLUGIN_PATH",
    "QML_IMPORT_PATH",
    "QML2_IMPORT_PATH",
    "NIXPKGS_QT5_QML_IMPORT_PATH",
    "NIXPKGS_QT6_QML_IMPORT_PATH",
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
];

fn main() -> ExitCode {
    let mut arguments = std::env::args_os();
    let called = arguments.next().unwrap_or_default();
    let name = Path::new(&called).file_name().unwrap_or_default();
    let name = name.to_string_lossy().into_owned();
    let arguments: Vec<OsString> = arguments.collect();
    match name.as_str() {
        "xdg-open" => open_all(&name, String::new(), &arguments, 1),
        "gio" if arguments.first().is_some_and(|first| first == "open") => {
            open_all(&name, String::new(), &arguments[1..], 1)
        }
        "gtk-launch" => match arguments.split_first() {
            Some((app, rest)) if !app.as_bytes().starts_with(b"-") => {
                open_all(&name, app.to_string_lossy().into_owned(), rest, 0)
            }
            _ => say(&name, "The name of an app is missing.", REFUSED),
        },
        "doma-outside" | "" => say("doma-outside", "It needs the name of a program.", REFUSED),
        _ => start(&name, &arguments),
    }
}

fn say(name: &str, what: &str, code: u8) -> ExitCode {
    eprintln!("{name}: {what}");
    code.into()
}

fn ask(wish: &Wish) -> std::io::Result<Reply> {
    // For tests, which have no room.
    let socket = std::env::var_os("DOMA_ROOM_SOCKET").unwrap_or_else(|| words::SOCKET.into());
    let mut line = UnixStream::connect(socket)?;
    wish.write(&mut line)?;
    Reply::read(&mut line)
}

/// The program of this name that the app has brought along itself. Many packages put their own folders behind everything else in `PATH`,
/// also behind the one with these links. The app may start it anyway, so nobody has to be asked.
fn brought(name: &str) -> Option<PathBuf> {
    let ours = std::fs::metadata("/proc/self/exe").ok()?;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|program| {
            std::fs::metadata(program).is_ok_and(|one| {
                // This one has many names, and lies over some programs of the app.
                let is_ours = (one.dev(), one.ino()) == (ours.dev(), ours.ino());
                one.is_file() && one.mode() & 0o111 != 0 && !is_ours
            })
        })
}

fn start(name: &str, arguments: &[OsString]) -> ExitCode {
    if let Some(program) = brought(name) {
        let error = Command::new(&program).arg0(name).args(arguments).exec();
        return say(name, &format!("It can't be started: {error}."), REFUSED);
    }
    let texts = arguments.iter().map(|text| text.to_string_lossy().into());
    let wish = Wish::Start {
        name: name.into(),
        arguments: texts.collect(),
    };
    let program = match ask(&wish) {
        Ok(Reply::Go(program)) => program,
        Ok(Reply::No(why)) => return say(name, &why, REFUSED),
        Ok(Reply::Missing(why)) => return say(name, &why, MISSING),
        Ok(Reply::Done) => return say(name, "It can't be started here.", REFUSED),
        Err(e) => return say(name, &format!("It can't be started here: {e}."), REFUSED),
    };
    let mut command = Command::new(&program);
    command.arg0(name).args(arguments);
    for variable in OF_THE_APP {
        command.env_remove(variable);
    }
    let error = command.exec();
    say(name, &format!("It can't be started: {error}."), REFUSED)
}

fn open_all(name: &str, with: String, targets: &[OsString], least: usize) -> ExitCode {
    // `xdg-open` has these numbers in its manual.
    const WRONG: u8 = 1;
    const FAILED: u8 = 4;
    if targets.len() < least {
        return say(name, "An address or a file is missing.", WRONG);
    }
    let folder = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let none = [OsString::new()];
    let targets = if targets.is_empty() { &none } else { targets };
    for target in targets {
        let Some(target) = target.to_str() else {
            return say(name, "This name isn't written in UTF-8.", WRONG);
        };
        let wish = Wish::Open {
            with: with.clone(),
            folder: folder.to_string_lossy().into_owned(),
            target: target.into(),
            token: token.clone(),
        };
        match ask(&wish) {
            Ok(Reply::Done | Reply::Go(_)) => {}
            Ok(Reply::No(why) | Reply::Missing(why)) => return say(name, &why, FAILED),
            Err(e) => return say(name, &format!("It can't be opened: {e}."), FAILED),
        }
    }
    ExitCode::SUCCESS
}
