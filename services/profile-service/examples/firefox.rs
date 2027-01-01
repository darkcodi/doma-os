//! Looks after the Firefox in a made-up home folder, as the service does after the owner's: `firefox [--yes] [--follow] SYSTEM FOLDER`.
//!
//! `SYSTEM` has the Firefox, in `sw/share/applications` as a running system. `FOLDER` is that of a computer in a profile, with `firefox.toml`. The home
//! folder is `HOME`. **It refuses the home folder of an account,** because this is for trying a new Firefox, and whoever tries wants to lose nothing.
//!
//! With `--yes`, somebody says yes to each question. With `--follow` it goes on until somebody ends it, and says what it does and how long that took.

use doma_firefox::look::Answer;
use doma_history::Root;
use doma_profile_service::firefox::{About, Fetched, Firefox, Looked, Why, follow};
use doma_profile_service::places::Places;
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

/// One look, and the answer to its question.
fn look(firefox: &Firefox, folder: &Root, why: Why, says_yes: bool) -> Result<Looked, String> {
    let fetched = Fetched::default();
    let about = About {
        why,
        folder,
        is_in_a_version: &|_| true,
        is_visit: false,
        sign_in: "1",
        fetched: &fetched,
        before_writing: &|| {},
    };
    let looked = firefox.look(&about).map_err(|failure| failure.text)?;
    match &looked.question {
        Some(question) if says_yes => {
            for line in question.lines(&looked.memory, &|_| None) {
                println!("  Yes: {line}");
            }
            let done = firefox.answer(&about, question, Answer::Yes);
            done.map_err(|failure| failure.text)
        }
        _ => Ok(looked),
    }
}

fn say(why: Why, since: Instant, looked: Result<Looked, String>) {
    let took = since.elapsed().as_millis();
    let looked = match looked {
        Ok(looked) => looked,
        Err(why) => return println!("It failed after {took} ms: {why}"),
    };
    println!(
        "{why:?}: {took} ms, settings {}, bookmarks {}, asks {}",
        looked.changed.settings,
        looked.changed.bookmarks,
        looked.question.is_some()
    );
    for sentence in &looked.says {
        println!("  {sentence}");
    }
    for id in &looked.get {
        println!("  It needs {id}");
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (words, options): (Vec<String>, Vec<String>) = std::env::args()
        .skip(1)
        .partition(|word| !word.starts_with("--"));
    let has = |option: &str| options.iter().any(|one| one == option);
    let [system, folder] = &words[..] else {
        return Err("firefox [--yes] [--follow] SYSTEM FOLDER".into());
    };
    let here = Places::here()?;
    let me = rustix::process::getuid().as_raw();
    if doma_who::Reader::default().home_of(me).as_ref() == Some(&here.home) {
        return Err("HOME is the home folder of an account".into());
    }
    let places = Places {
        system: PathBuf::from(system),
        firefox: Some(here.home.clone()),
        ..here
    };
    let firefox = Arc::new(Firefox::of(&places).ok_or("there is no Firefox")?);
    let folder = Arc::new(Root::open(folder.as_ref())?);
    let says_yes = has("--yes");
    if !has("--follow") {
        let since = Instant::now();
        let looked = look(&firefox, &folder, Why::Asked, says_yes);
        say(Why::Asked, since, looked);
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let own = Arc::clone(&firefox);
    let done = runtime.block_on(follow(firefox, move |why| {
        let (firefox, folder) = (Arc::clone(&own), Arc::clone(&folder));
        async move {
            let since = Instant::now();
            let looked =
                tokio::task::spawn_blocking(move || look(&firefox, &folder, why, says_yes));
            say(
                why,
                since,
                looked.await.map_err(|error| error.to_string()).flatten(),
            );
        }
    }));
    Ok(done?)
}
