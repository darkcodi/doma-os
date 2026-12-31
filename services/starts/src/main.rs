//! `doma-starts`: see the library. The system starts it before the sign-in with `boot`, and the system bus starts it as
//! `os.doma.Starts`. In a terminal, `doma-starts list` shows what was put away, and `doma-starts allow NAME` brings it back.

use clap::{Parser, Subcommand};
use doma_bus::StartsProxy;
use doma_bus::types::{Start, Starts};
use doma_starts::hand;
use doma_starts::keeper::Keeper;
use doma_starts::kept::Store;
use doma_starts::service;
use doma_starts::system::Computer;
use std::collections::HashMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};

/// What starts by itself from your home folder.
#[derive(Parser)]
#[command(version)]
struct Options {
    #[command(subcommand)]
    act: Act,

    /// Where the list is
    #[arg(
        long,
        global = true,
        hide = true,
        default_value = "/persistent/doma/starts"
    )]
    store: PathBuf,

    /// Is there as long as there is something new to say
    #[arg(
        long,
        global = true,
        hide = true,
        default_value = "/run/doma-starts/news"
    )]
    note: PathBuf,
}

#[derive(Subcommand)]
enum Act {
    /// Show what was put away and what may start
    List,
    /// Bring something back, and let it start from now on
    Allow {
        /// As in the list
        name: String,
    },
    /// Put something away that was allowed
    PutAway {
        /// As in the list
        name: String,
    },
    /// Put away what isn't declared, before anybody can sign in
    #[command(hide = true)]
    Boot,
    /// Forget the list, because nobody looks any more
    #[command(hide = true)]
    Off,
    /// Answer on the system bus
    #[command(hide = true)]
    Serve,
    /// Have a balloon shown if there is something new
    #[command(hide = true)]
    Tell,
    /// Work in the home folder with the rights of the owner
    #[command(hide = true)]
    Hand,
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    let options = Options::parse();
    if !matches!(
        options.act,
        Act::List | Act::Allow { .. } | Act::PutAway { .. }
    ) {
        doma_log::start("info");
    }
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<()> {
    let keeper = || -> Result<(Keeper, u32)> {
        let computer = Computer::read(Path::new("/etc"))?;
        let store = Store::new(options.store.clone());
        Ok((Keeper::new(store, computer.hand), computer.user))
    };
    match options.act {
        Act::Hand => hand::serve()?,
        Act::Boot => {
            // Whoever ends this in the middle, because it takes too long, leaves this file. Then the owner should hear about it.
            let unfinished = service::unfinished(&options.note);
            std::fs::write(&unfinished, "")?;
            let (keeper, _) = keeper()?;
            let gone = keeper.boot();
            service::write_note(&options.note, keeper.state().ok().flatten().as_ref());
            std::fs::remove_file(&unfinished)?;
            gone?;
        }
        Act::Off => Store::new(options.store).forget()?,
        Act::Serve => {
            let (keeper, user) = keeper()?;
            runtime()?.block_on(async {
                let mut end = signal(SignalKind::terminate())?;
                let stop = async move {
                    end.recv().await;
                };
                let bus = zbus::connection::Builder::system();
                service::serve(keeper, user, service::judge(), options.note, bus, stop).await
            })?;
        }
        Act::Tell => runtime()?.block_on(tell())?,
        Act::List => runtime()?.block_on(async {
            let list = list(&StartsProxy::new(&zbus::Connection::system().await?).await?).await?;
            print!("{}", in_words(&list));
            Ok::<_, Box<dyn Error>>(())
        })?,
        Act::Allow { name } => runtime()?.block_on(async {
            let proxy = StartsProxy::new(&zbus::Connection::system().await?).await?;
            let ids = named(&list(&proxy).await?.away, &name)?;
            proxy.allow(ids).await.map_err(doma_bus::Error::from)?;
            println!("{name} may start from now on.");
            Ok::<_, Box<dyn Error>>(())
        })?,
        Act::PutAway { name } => runtime()?.block_on(async {
            let proxy = StartsProxy::new(&zbus::Connection::system().await?).await?;
            let ids = named(&list(&proxy).await?.allowed, &name)?;
            proxy.take_back(ids).await.map_err(doma_bus::Error::from)?;
            println!("{name} was put away.");
            Ok::<_, Box<dyn Error>>(())
        })?,
    }
    Ok(())
}

fn runtime() -> std::io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

async fn list(proxy: &StartsProxy<'_>) -> Result<Starts> {
    let list = proxy.list().await.map_err(doma_bus::Error::from)?;
    Ok(serde_json::from_str(&list)?)
}

fn in_words(list: &Starts) -> String {
    let line = |one: &Start| {
        let file = one.file.as_deref().unwrap_or(&one.path);
        format!("  {}\n    {file}\n", one.name)
    };
    let part = |title: &str, all: &[Start]| match all {
        [] => String::new(),
        all => format!("{title}\n{}\n", all.iter().map(line).collect::<String>()),
    };
    match (list.on, list.away.is_empty() && list.allowed.is_empty()) {
        (false, _) => {
            "Nothing is put away on this computer. Control Panel can turn that on.\n".into()
        }
        (true, true) => "Nothing starts by itself from your home folder.\n".into(),
        (true, false) => part("Put away:", &list.away) + &part("May start:", &list.allowed),
    }
}

fn named(all: &[Start], name: &str) -> Result<Vec<String>> {
    let is_it = |one: &&Start| one.name == name || one.path == name;
    let ids: Vec<String> = all
        .iter()
        .filter(is_it)
        .flat_map(|one| one.ids.clone())
        .collect();
    match ids.is_empty() {
        true => Err(format!("There is no {name}. doma-starts list has all names.").into()),
        false => Ok(ids),
    }
}

/// The program with the balloons finds out by itself what there is to say, because a balloon with **Allow** must have the words of
/// Doma and of nobody else.
async fn tell() -> Result<()> {
    const NAME: &str = "org.freedesktop.Notifications";
    let bus = zbus::Connection::session().await?;
    let hints = HashMap::from([("x-doma-starts", zbus::Variant::from(true))]);
    let nothing: &[&str] = &[];
    let body = (
        "Doma",
        0u32,
        "shield-warning",
        "",
        "",
        nothing,
        hints,
        -1i32,
    );
    let path = "/org/freedesktop/Notifications";
    bus.call_method(Some(NAME), path, Some(NAME), "Notify", &body)
        .await?;
    Ok(())
}
