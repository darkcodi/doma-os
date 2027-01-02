//! See `lib.rs`.

use doma_room::run::{self, Wanted};
use doma_room::{inside, stage};
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(feature = "managed-proof")]
    doma_launch_proof::group::watch_group();
    let mut words = std::env::args_os().skip(1);
    let code = match words.next().as_deref().and_then(|word| word.to_str()) {
        #[cfg(feature = "managed-proof")]
        Some("--owner-client") => doma_room::managed::owner_client(),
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
        // The bus wants an app that has a name there, or a host desktop entry opens a download in its room.
        Some("open") => open(words),
        _ => {
            eprintln!(
                "doma-room run --app ID [--name NAME] [--icon ICON] [--source nixpkgs|flathub|download] [--file PATH]…\n              \
                 [--root FOLDER] [--app-dir FOLDER] -- PROGRAM ARGUMENTS…\n\
                 doma-room open ID [FILE|ADDRESS]…"
            );
            2
        }
    };
    // More than 255 can't be said.
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn open(mut words: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    doma_log::start(doma_log::APPS);
    let Some(app) = words
        .next()
        .and_then(|app| app.into_string().ok())
        .filter(|app| !app.is_empty())
    else {
        eprintln!("doma-room open ID [FILE|ADDRESS]…");
        return 2;
    };
    let mut files = Vec::new();
    for word in words {
        match word.into_string() {
            Ok(word) => files.push(word),
            Err(_) => {
                tracing::error!("{app} can't be opened with an argument that isn't UTF-8.");
                return 2;
            }
        }
    }
    let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let opened = runtime.map_err(zbus::Error::from).and_then(|runtime| {
        runtime.block_on(async {
            let bus = zbus::Connection::session().await?;
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            doma_bus::SessionProxy::new(&bus)
                .await?
                .open(&app, &files, &token)
                .await
        })
    });
    match opened {
        Ok(_) => 0,
        Err(why) => {
            tracing::error!("{app} can't be opened for the bus: {why}");
            1
        }
    }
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
