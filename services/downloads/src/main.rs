//! `doma-downloads`: unpacks an app that came as a file, and says what there is.

mod open;

use doma_downloads::{Downloads, HELPER, help};
use std::path::Path;
use std::process::ExitCode;

const HELP: &str = "Usage:
  doma-downloads open FILE    Asks whether to open an AppImage, a .deb or a .rpm in a VM, and opens it
  doma-downloads add FILE     Unpacks an AppImage, a .deb or a .rpm
  doma-downloads list         Shows the apps that came as files
  doma-downloads remove ID    Takes one away, with all that it kept";

fn main() -> ExitCode {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next().unwrap_or_default();
    if first == HELPER {
        return help(arguments);
    }
    doma_log::start("doma_downloads=info");
    let Some(home) = std::env::home_dir() else {
        return fail("There is no home folder.");
    };
    let downloads = Downloads::new(&home);
    let second = arguments.next().unwrap_or_default();
    match first.to_str() {
        Some("open") => {
            if let Err(why) = open::open(Path::new(&second)) {
                return fail(&why);
            }
        }
        Some("add") => {
            let program = std::env::current_exe().unwrap_or_default();
            match downloads.add(Path::new(&second), &program, &mut |_| {}, &|| false) {
                Ok(download) => println!("{}", download.id),
                Err(e) => {
                    return fail(&format!(
                        "{} can't be opened, because {e}.",
                        second.display()
                    ));
                }
            }
        }
        Some("list") => {
            for one in downloads.list() {
                println!("{}\t{}\t{}\t{}", one.id, one.title, one.version, one.file);
            }
        }
        Some("remove") => match downloads.remove(&second.to_string_lossy()) {
            Ok(()) => {}
            Err(e) => {
                return fail(&format!(
                    "{} can't be removed, because {e}.",
                    second.display()
                ));
            }
        },
        _ => return fail(HELP),
    }
    ExitCode::SUCCESS
}

fn fail(text: &str) -> ExitCode {
    eprintln!("{text}");
    ExitCode::FAILURE
}
