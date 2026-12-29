//! See `lib.rs`.

use doma_room::run::{self, Wanted};
use doma_room::{inside, stage};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut words = std::env::args_os().skip(1);
    let code = match words.next().as_deref().and_then(|word| word.to_str()) {
        // These two have to be the only thread of their process.
        Some("stage") => stage::main(),
        Some("inside") => inside::main(),
        Some("run") => match Wanted::read(words) {
            Ok(wanted) => outside(wanted),
            Err(why) => {
                eprintln!("{why:#}");
                2
            }
        },
        _ => {
            eprintln!(
                "doma-room run --app ID [--name NAME] [--icon ICON] [--source nixpkgs|flathub|download] [--file PATH]…\n              \
                 [--root FOLDER] [--app-dir FOLDER] -- PROGRAM ARGUMENTS…"
            );
            2
        }
    };
    // More than 255 can't be said.
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn outside(wanted: Wanted) -> i32 {
    doma_log::start(doma_log::APPS);
    // The main thread starts everything, because the kernel ends it all when that thread is gone.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(why) => {
            tracing::error!("{why}");
            return 1;
        }
    };
    let name = wanted.name.clone();
    let code = runtime.block_on(async {
        match run::run(wanted).await {
            Ok(code) => code,
            Err(why) => {
                let why = format!("{why:#}");
                tracing::error!("{name} doesn't start: {why}");
                run::tell_owner(&name, &why).await;
                1
            }
        }
    });
    // Nobody waits for a thread that still reads something.
    runtime.shutdown_background();
    code
}
