//! Asks the real app of 1Password, the same way as Doma Keys does. **For the owner, by hand, and for nobody else:** 1Password asks them. It says how
//! many vaults and items there are and how long that took. It shows no name, no password and nothing else that is in there.
//!
//! ```sh
//! try_app "Name of the account, at the top left in 1Password"
//! try_app "Name of the account" change      # Gives logins called `Doma test` a new password, and nothing else
//! ```
//!
//! As in Doma, one process makes the connection and another one uses it. Start the finished program itself: `cargo run` could run it in a place
//! from which nobody reaches the app.

use doma_guard::{Program, Who};
use doma_keys::link::{self, Link};
use doma_keys::one_password::{
    AT_ONCE, At, AtApp, ByApp, Changes, Got, Item, Key, Put, SignIn, Sort, TRIAL, Trouble, Write,
};
use doma_keys::{Recipe, generate};
use doma_one_password::app::{App, Places, Times, is_1password};
use doma_one_password::{Account, There};
use std::error::Error;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::Instant;

const SPEAKS: &str = "--speaks";

fn main() -> Result<(), Box<dyn Error>> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let is_known = |rest: &[String]| rest.is_empty() || rest == ["change"];
    match &words[..] {
        [first, name, rest @ ..] if first == SPEAKS => speaks(name, !rest.is_empty()),
        [name, rest @ ..] if is_known(rest) => connects(name, rest),
        _ => Err("try_app \"Name of the account\" [change]".into()),
    }
}

/// What `doma-keys-link` does.
fn connects(name: &str, rest: &[String]) -> Result<(), Box<dyn Error>> {
    let (own, other) = UnixStream::pair()?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([SPEAKS, name])
        .args(rest)
        .stdin(Stdio::from(OwnedFd::from(other)))
        .spawn()?;
    let places = Places::of_this_computer();
    link::serve(&own, || places.find())?;
    match child.wait()?.success() {
        true => Ok(()),
        false => Err("That was all.".into()),
    }
}

/// What the service and `doma-keys-1password` do.
fn speaks(name: &str, changes: bool) -> Result<(), Box<dyn Error>> {
    let link = Link::new(rustix::io::dup(std::io::stdin())?.into(), None);
    let connects = move || {
        let connection = link.connect(|peer| {
            // In Doma, the guard does this. It may look at every program.
            match std::fs::read_link(format!("/proc/{}/exe", peer.pid())) {
                Ok(file) => is_1password(&Who {
                    programs: vec![Program {
                        file: file.to_string_lossy().into_owned(),
                        ..Program::default()
                    }],
                    ..Who::default()
                }),
                Err(why) => {
                    println!("Nobody but root may see which program listens: {why}");
                    Ok(())
                }
            }
        });
        connection.map(UnixStream::from)
    };
    let mut app = App::with(Box::new(connects), None, Times::default());
    let sign_in = SignIn {
        app: Some(ByApp {
            account: name.into(),
            changes: Changes::Trial,
        }),
        ..SignIn::default()
    };
    let begun = Instant::now();
    let mut asks = |_| println!("1Password asks now. What does it call Doma?");
    if let Err(why) = app.sign_in(sign_in, &mut asks) {
        println!("Not in after {:?}: {why}", begun.elapsed());
        if let Trouble::App(AtApp::SaidNo | AtApp::HungUp) = why {
            println!("If nobody has said no, it takes no connection that another process uses.");
        }
        return Err(why.into());
    }
    println!("In after {:?}.", begun.elapsed());

    let begun = Instant::now();
    let list = app.list()?;
    let archived = list.lines.iter().filter(|line| line.is_archived).count();
    let took = begun.elapsed();
    println!(
        "{} items, {archived} of them in the archive: {took:?}.",
        list.lines.len()
    );
    println!("{} vaults can't be listed.", list.unread.len());
    let begun = Instant::now();
    app.list()?;
    println!("Once more, with nothing new: {:?}.", begun.elapsed());
    let keys: Vec<Key> = list.lines.iter().map(|line| line.key.clone()).collect();
    let begun = Instant::now();
    let mut not = 0;
    for some in keys.chunks(AT_ONCE) {
        let got = app.get(some)?;
        not += got.iter().filter(|got| matches!(got, Got::Not(_))).count();
    }
    println!("All of them read, but for {not}: {:?}.", begun.elapsed());
    if !changes {
        return Ok(());
    }

    let trial = list.lines.iter();
    for line in trial.filter(|line| line.title.starts_with(TRIAL) && !line.is_archived) {
        let before = one(&mut app, &line.key)?;
        let put = Put {
            at: At::Piece("password".into()),
            sort: Sort::Password,
            value: Some(generate(&Recipe::default())?),
        };
        let write = Write::Change {
            key: line.key.clone(),
            fields: vec![put],
        };
        match app.write(&write) {
            Ok(after) => println!(
                "A login called {TRIAL} has a new password: version {} became {}. Is its passkey still there?",
                before.version, after.version
            ),
            Err(why) => println!("A login called {TRIAL} keeps its password: {why}"),
        }
    }
    Ok(())
}

fn one(app: &mut App<'_>, key: &Key) -> Result<Item, Trouble> {
    match app.get(std::slice::from_ref(key))?.pop() {
        Some(Got::Item(item)) => Ok(*item),
        _ => Err(Trouble::Other("It can't be read.".into())),
    }
}
