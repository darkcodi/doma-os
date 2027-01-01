//! Looks after the Firefox in a made-up home folder, as the service does after the owner's: `firefox [OPTIONS] SYSTEM FOLDER`.
//!
//! `SYSTEM` has the Firefox, in `sw/share/applications` as a running system. `FOLDER` is that of a computer in a profile, with `firefox.toml`. The home
//! folder is `HOME`. **It refuses the home folder of an account,** because this is for trying a new Firefox, and whoever tries wants to lose nothing.
//!
//! - `--yes`: somebody says yes to each question.
//! - `--have=FOLDER`: extensions, as `ID.xpi`. Nothing in here gets any from the internet.
//! - `--follow`: goes on until somebody ends it, and says what it does and how long that took.

use doma_firefox::look::Answer;
use doma_firefox_files::extensions::manifest;
use doma_history::Root;
use doma_profile_service::firefox::{About, Fetched, Firefox, Looked, Theirs, Why, follow};
use doma_profile_service::places::Places;
use std::error::Error;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

struct Trial {
    firefox: Arc<Firefox>,
    folder: Root,
    says_yes: bool,
    have: Option<PathBuf>,
}

impl Trial {
    fn about<T>(&self, why: Why, fetched: &Fetched, work: impl FnOnce(&About<'_>) -> T) -> T {
        work(&About {
            why,
            folder: &self.folder,
            is_in_a_version: &|_| true,
            is_visit: false,
            sign_in: "1",
            fetched,
            before_writing: &|| {},
        })
    }

    /// One look, the answer to its question, and the extensions that it needs.
    fn look(&self, why: Why) -> Result<Looked, Box<dyn Error + Send + Sync>> {
        let nothing = Fetched::default();
        let mut looked = self.about(why, &nothing, |about| self.firefox.look(about))?;
        if let Some(question) = looked.question.clone().filter(|_| self.says_yes) {
            for line in question.lines(&looked.memory, &|_| None) {
                println!("  Yes: {line}");
            }
            looked = self.about(why, &nothing, |about| {
                self.firefox.answer(about, &question, Answer::Yes)
            })?;
        }
        let mut fetched = Fetched::default();
        for id in &looked.get {
            println!("  It needs {id}");
            let file = self.have.as_ref().map(|have| have.join(id));
            let file = file.map(|file| file.with_added_extension("xpi"));
            if let Some(file) = file.and_then(|file| std::fs::read(file).ok()) {
                self.firefox.keep_extension(id, &file)?;
                let wants_searches = manifest(&file)?.wants_searches;
                fetched.here.insert(id.clone(), wants_searches);
            }
        }
        if !fetched.here.is_empty() {
            looked = self.about(why, &fetched, |about| self.firefox.look(about))?;
        }
        Ok(looked)
    }

    fn look_and_say(&self, why: Why) {
        let since = Instant::now();
        let looked = self.look(why);
        let took = since.elapsed().as_millis();
        let looked = match looked {
            Ok(looked) => looked,
            Err(error) => return println!("It failed after {took} ms: {error}"),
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
        if let Some(other) = &looked.opens {
            println!("  Firefox opens {} by now", other.folder);
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let (words, options): (Vec<String>, Vec<String>) = std::env::args()
        .skip(1)
        .partition(|word| !word.starts_with("--"));
    let has = |option: &str| options.iter().any(|one| one == option);
    let mut have = options.iter().filter_map(|one| one.strip_prefix("--have="));
    let [system, folder] = &words[..] else {
        return Err("firefox [--yes] [--have=FOLDER] [--follow] SYSTEM FOLDER".into());
    };
    let here = Places::here()?;
    let me = rustix::process::getuid().as_raw();
    if doma_who::Reader::default().home_of(me).as_ref() == Some(&here.home) {
        return Err("HOME is the home folder of an account".into());
    }
    let places = Places {
        system: PathBuf::from(system),
        firefox: Some(Theirs::at(here.home.clone())),
        ..here
    };
    let trial = Arc::new(Trial {
        firefox: Arc::new(Firefox::of(&places).ok_or("there is no Firefox")?),
        folder: Root::open(folder.as_ref())?,
        says_yes: has("--yes"),
        have: have.next().map(PathBuf::from),
    });
    if !has("--follow") {
        trial.look_and_say(Why::Asked);
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let firefox = Arc::clone(&trial.firefox);
    let done = runtime.block_on(follow(firefox, |why| {
        let trial = Arc::clone(&trial);
        async move {
            let look = tokio::task::spawn_blocking(move || trial.look_and_say(why));
            if let Err(error) = look.await {
                println!("It broke: {error}");
            }
        }
    }));
    Ok(done?)
}
