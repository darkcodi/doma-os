//! `nix` on a virtual screen, as far as the profile service needs it to get apps: it works sets out and puts them together. The
//! `sw/bin/nix` of every made-up system leads here.
//!
//! Everything else is refused, because nobody can build a system or a preview on a screen. `fake.toml` says which app can't be
//! had, and how long one takes (see [`crate::wishes`]). An app that was there before is on the disk, and takes no time.

use crate::app::is_plain;
use crate::calls::Calls;
use crate::screen::Screen;
use crate::store::{Plan, Store, put_link};
use crate::wishes::{FailApp, Wishes};
use doma_bus::Error;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often a download says how far it is.
const STEPS: u32 = 5;

/// Answers as Nix does: the result on standard output, and everything else as messages. Returns whether it worked.
pub fn run(screen: &Screen, arguments: &[String]) -> Result<bool, String> {
    let store = Store::of(screen).map_err(|e| format!("There is no store: {e}."))?;
    let wishes = Wishes::read(&screen.state);
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let calls = Calls::new("nix", &screen.state);
    let answer = match words[..] {
        ["config", "show", ..] => Ok("https://cache.nixos.org/".into()),
        // What nobody uses any more stays. It takes no room.
        ["store", "gc", ..] => calls.note("gc", json!([]), Ok(String::new())),
        ["eval", ..] if value(&words, "--file").is_some() => {
            let apps = apps(&words);
            let done = wishes.map_err(Error::Failed).and_then(|wishes| {
                let maker = value(&words, "--file").unwrap_or_default();
                work_out(&store, &wishes, Path::new(maker), &apps)
            });
            calls.note("eval", json!(apps), done)
        }
        ["build", .., last] if last.ends_with("-doma-apps.drv^out") => {
            let plan = PathBuf::from(last.trim_end_matches("^out"));
            let known = store.read(&plan).map_err(|e| in_the_store(&plan, &e));
            let apps = known.as_ref().map(|plan| json!(plan.apps));
            let apps = apps.unwrap_or_default();
            let done = known.and_then(|known| {
                let wishes = wishes.map_err(Error::Failed)?;
                let set = build(&store, &screen.state, &wishes, &known)?;
                if let Some(link) = value(&words, "--out-link") {
                    let link = Path::new(link);
                    put_link(&set, link).map_err(|e| in_the_store(link, &e))?;
                }
                Ok(json!([{"drvPath": plan, "outputs": {"out": set}}]).to_string())
            });
            calls.note("build", apps, done)
        }
        _ => Err(Error::Failed(format!(
            "a virtual screen can only get apps, and nothing for this: nix {}",
            words.join(" ")
        ))),
    };
    match answer {
        Ok(answer) => {
            print!("{answer}");
            Ok(true)
        }
        Err(Error::BuildFailed(text) | Error::Failed(text)) => {
            // `nix build` is asked for messages of this kind, and `nix eval` for plain ones.
            match words[0] {
                "build" => {
                    say(&json!({"action": "msg", "level": 0, "msg": format!("error: {text}")}))
                }
                _ => eprintln!("error: {text}"),
            }
            Ok(false)
        }
        Err(other) => Err(other.to_string()),
    }
}

/// The word after this one.
fn value<'a>(words: &[&'a str], name: &str) -> Option<&'a str> {
    let at = words.iter().position(|word| *word == name)?;
    words.get(at + 1).copied()
}

/// All apps of the profile, from `--argstr apps '["blender"]'`.
fn apps(words: &[&str]) -> Vec<String> {
    let text = words
        .windows(3)
        .find(|words| words[..2] == ["--argstr", "apps"]);
    text.and_then(|words| serde_json::from_str(words[2]).ok())
        .unwrap_or_default()
}

fn in_the_store(path: &Path, error: &std::io::Error) -> Error {
    Error::Failed(format!("path '{}': {error}", path.display()))
}

fn work_out(
    store: &Store,
    wishes: &Wishes,
    maker: &Path,
    apps: &[String],
) -> Result<String, Error> {
    // Without it, a real Nix has nothing to work out either.
    maker.metadata().map_err(|e| in_the_store(maker, &e))?;
    let unknown = apps
        .iter()
        .find(|app| wishes.fail_app(app) == Some(FailApp::Unknown) || !is_plain(app));
    if let Some(app) = unknown {
        // The sentence of nix/app-set/apps.nix.
        return Err(Error::BuildFailed(format!(
            "software.apps: nixpkgs has no package named \"{app}\"."
        )));
    }
    let plan = store.plan(maker, apps);
    let plan = plan.map_err(|e| in_the_store(maker, &e))?;
    Ok(json!(plan).to_string())
}

/// Gets the apps that aren't on the disk yet, and puts the set together. Those that arrived stay, also if another one fails.
fn build(store: &Store, state: &Path, wishes: &Wishes, plan: &Plan) -> Result<PathBuf, Error> {
    let missing = plan
        .apps
        .iter()
        .filter(|app| !store.app(plan, app).exists());
    let missing: Vec<&String> = missing.collect();
    let slowest = missing.iter().map(|app| wishes.app_takes(app)).max();
    download(store, plan, &missing, slowest.unwrap_or_default(), || {
        Wishes::wait_for(state, &missing).map_err(Error::Failed)
    })?;
    // It may say something else by now.
    let wishes = Wishes::read(state).map_err(Error::Failed)?;
    let mut failed = None;
    for app in missing {
        match wishes.fail_app(app) {
            None => drop(
                store
                    .get(plan, app)
                    .map_err(|e| in_the_store(&store.app(plan, app), &e))?,
            ),
            Some(why) => failed = failed.or(Some((app, why))),
        }
    }
    match failed {
        None => store
            .build(plan)
            .map_err(|e| Error::Failed(format!("the set can't be put together: {e}"))),
        Some((app, FailApp::Download)) => Err(Error::BuildFailed(format!(
            "unable to download 'https://cache.nixos.org/{app}.narinfo': Could not resolve host: cache.nixos.org"
        ))),
        Some((app, FailApp::Build | FailApp::Unknown)) => {
            Err(Error::BuildFailed(format!("{app} was asked to fail")))
        }
    }
}

/// Takes its time, and says how far it is in the words of Nix's `logging.hh`.
fn download(
    store: &Store,
    plan: &Plan,
    apps: &[&String],
    takes: Duration,
    wait: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let (copy, all_downloads, counter) = (100, 103, 105);
    if apps.is_empty() {
        return Ok(());
    }
    let far = |step: u32| {
        say(&json!({"action": "result", "id": 1, "type": counter, "fields": [step, STEPS, 0, 0]}));
    };
    say(&json!({"action": "start", "id": 1, "level": 0, "type": all_downloads}));
    far(0);
    for (id, app) in (2..).zip(apps) {
        say(&json!({
            "action": "start", "id": id, "level": 3, "type": copy,
            "fields": [store.app(plan, app), "https://cache.nixos.org", "local"],
        }));
    }
    for step in 1..STEPS {
        std::thread::sleep(takes / STEPS);
        far(step);
    }
    wait()?;
    std::thread::sleep(takes / STEPS);
    far(STEPS);
    Ok(())
}

fn say(message: &Value) {
    // Whoever has stopped reading has stopped this program as well.
    let _ = writeln!(std::io::stderr(), "@nix {message}");
}
