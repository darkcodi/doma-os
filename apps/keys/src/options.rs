//! **Options…**: what the profile says about Doma Keys. It counts for each of the owner's computers, after the next activation.

use crate::part::{self, Msg, Part, Stays};
use crate::view::MAIN;
use doma_bus::{ProfileProxy, SessionProxy};
use doma_keys::{AddOn, Reply, Request};
use doma_profile::{Change, Computers, Setup};
use doma_toolkit::Part as Ground;
use doma_toolkit::*;
use std::sync::Arc;
use std::time::Duration;
use zbus::Connection;

const KEY: &str = "options";
/// Somebody may have to be asked, if the profile service doesn't know this window.
const PATIENCE: Duration = Duration::from_secs(120);

/// The three switches, in the order of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    /// `security.doma-keys`
    pub programs: bool,
    /// `keys.firefox`
    pub firefox: bool,
    /// `keys.close-with-screen`
    pub closes: bool,
}

const KEYS: [&str; 3] = [
    "security.doma-keys",
    "keys.firefox",
    "keys.close-with-screen",
];

impl Switches {
    fn all(self) -> [bool; 3] {
        [self.programs, self.firefox, self.closes]
    }

    /// Only what somebody has changed, so that nothing else gets into the profile.
    pub fn changes(self, before: Switches) -> Vec<Change> {
        let all = KEYS.iter().zip(self.all()).zip(before.all());
        all.filter(|((_, now), before)| now != before)
            .map(|((key, now), _)| Change::Set {
                key: (*key).into(),
                value: now.into(),
                computers: Computers::All,
            })
            .collect()
    }
}

/// The profile, or another one in a test.
pub trait Profile: Send + Sync {
    fn read(&self) -> Result<Switches, String>;
    fn apply(&self, changes: Vec<Change>) -> Result<(), String>;
    /// Shows **Your changes**, where the owner activates them.
    fn show_changes(&self);
}

struct Here;

fn why(error: zbus::Error) -> String {
    match error {
        zbus::Error::MethodError(_, Some(why), _) => why,
        error => {
            tracing::warn!("{error}");
            "Doma's profile service doesn't answer.".into()
        }
    }
}

fn wait<T>(work: impl Future<Output = zbus::Result<T>> + Send) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let runtime = runtime.map_err(|error| error.to_string())?;
    runtime.block_on(async {
        match tokio::time::timeout(PATIENCE, work).await {
            Ok(done) => done.map_err(why),
            Err(_) => Err("Doma's profile service doesn't answer.".into()),
        }
    })
}

impl Profile for Here {
    fn read(&self) -> Result<Switches, String> {
        let setup = wait(async {
            let bus = Connection::session().await?;
            ProfileProxy::new(&bus).await?.setup().await
        })?;
        let setup: Setup = serde_json::from_str(&setup).map_err(|error| error.to_string())?;
        Ok(Switches {
            programs: setup.security.doma_keys,
            firefox: setup.keys.firefox,
            closes: setup.keys.close_with_screen,
        })
    }

    fn apply(&self, changes: Vec<Change>) -> Result<(), String> {
        let changes = serde_json::to_string(&changes).map_err(|error| error.to_string())?;
        wait(async {
            let bus = Connection::session().await?;
            // This window can't be looked into, so only the guard can say to the profile service that it is Doma's own.
            doma_guard::prove(&bus, doma_guard::proof::Bus::Session).await;
            ProfileProxy::new(&bus)
                .await?
                .apply(&changes)
                .await
                .map(drop)
        })
    }

    fn show_changes(&self) {
        let shown = wait(async {
            let bus = Connection::session().await?;
            SessionProxy::new(&bus)
                .await?
                .open("changes", &[], "")
                .await
                .map(drop)
        });
        if let Err(why) = shown {
            tracing::warn!("Your changes didn't open: {why}");
        }
    }
}

pub struct Options {
    profile: Arc<dyn Profile>,
    /// What the profile says. `None` until it is read.
    before: Option<Switches>,
    now: Switches,
    saving: bool,
    /// It is in the profile, and counts after an activation.
    saved: bool,
    problem: String,
    add_on: AddOn,
}

pub fn open() -> Option<Box<dyn Part>> {
    Some(with(Arc::new(Here)))
}

pub fn with(profile: Arc<dyn Profile>) -> Box<dyn Part> {
    Box::new(Options {
        profile,
        before: None,
        now: Switches {
            programs: true,
            firefox: true,
            closes: true,
        },
        saving: false,
        saved: false,
        problem: String::new(),
        add_on: AddOn::Unknown,
    })
}

impl Part for Options {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        WindowSpec::dialog(KEY, "Options", MAIN, Look::built_in().size.keys.options)
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        let profile = self.profile.clone();
        cx.work(move || Msg::Done {
            to: KEY,
            what: 0,
            done: Box::new(profile.read()),
        });
        part::ask(cx, KEY, 0, Request::Status);
    }

    fn view(&self, _: &ViewCx) -> View {
        let waits = self.before.is_none() || self.saving;
        let choice = |id: &str, words: &str, more: &str, on: bool| {
            // The words below it are still for reading.
            let is_grey = waits || id == "firefox" && self.add_on == AddOn::NotYet;
            column([
                check_box(format!("options.{id}"), words, on).disabled(is_grey),
                paragraph(more).soft().margins(0.0, 0.0, 0.0, 19.0),
            ])
            .gap(1.0)
            .align(Align::Stretch)
        };
        let firefox = self.now.programs && self.now.firefox;
        // Nothing would come of it, and Firefox goes on saving passwords by itself.
        let is_missing = self.add_on == AddOn::NotYet;
        let choices = column([
            choice(
                "closes",
                "Close when the screen locks",
                "It opens again with the screen. Without this, it stays open until you sign out.",
                self.now.closes,
            ),
            choice(
                "programs",
                "Let ssh, Git, gh and Firefox use it",
                "Without this, they only find what is in their own files. Tools, Put everything back writes your keys there again.",
                self.now.programs,
            ),
            choice(
                "firefox",
                "Fill in sign-ins in Firefox",
                match is_missing {
                    true => {
                        "Doma Keys isn't in Firefox yet. Mozilla has to sign its add-on first, and an update of Doma brings it then."
                    }
                    false => "Without this, Firefox saves passwords by itself again.",
                },
                firefox,
            )
            .disabled(!self.now.programs),
        ])
        .gap(10.0)
        .align(Align::Stretch);
        let note = match (&*self.problem, self.saved) {
            ("", true) => row([
                paragraph("This is in your profile, and counts once you activate it.")
                    .id("options.note")
                    .grow(),
                link("options.changes", "Your changes").rigid(),
            ])
            .gap(6.0)
            .surface(Ground::Tip)
            .paddings(4.0, 6.0, 4.0, 6.0),
            ("", false) => paragraph("This counts for all of your computers.")
                .id("options.note")
                .soft(),
            (problem, _) => paragraph(problem).id("options.note").ink(Paint::Warn),
        };
        let foot = match self.saved {
            true => vec![button("options.close", "Close").on_return().on_escape()],
            false => vec![
                button("options.ok", "OK").on_return().disabled(waits),
                button("options.close", "Cancel").on_escape(),
            ],
        };
        column([
            choices,
            note.margins(12.0, 0.0, 0.0, 0.0),
            buttons(foot).margins(12.0, 0.0, 0.0, 0.0),
        ])
        .align(Align::Stretch)
        .padding(12.0)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        let changed = |what: &What| match what {
            What::Change(Value::Bool(on)) => Some(*on),
            _ => None,
        };
        match (event.id.as_str(), changed(&event.what)) {
            ("options.closes", Some(on)) => self.now.closes = on,
            ("options.programs", Some(on)) => self.now.programs = on,
            ("options.firefox", Some(on)) => self.now.firefox = on,
            ("options.ok", _) if event.what == What::Activate => {
                let Some(before) = self.before else {
                    return Stays::Open;
                };
                let changes = self.now.changes(before);
                if changes.is_empty() {
                    return Stays::Closes;
                }
                self.saving = true;
                self.problem.clear();
                let profile = self.profile.clone();
                cx.work(move || Msg::Done {
                    to: KEY,
                    what: 1,
                    done: Box::new(profile.apply(changes)),
                });
            }
            ("options.changes", _) if event.what == What::Activate => {
                let profile = self.profile.clone();
                cx.work(move || {
                    profile.show_changes();
                    Msg::Done {
                        to: KEY,
                        what: 2,
                        done: Box::new(()),
                    }
                });
            }
            ("options.close", _) if event.what == What::Activate => return Stays::Closes,
            ("", _) if matches!(event.what, What::Close | What::Cancel) => return Stays::Closes,
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Answer {
                answer: Ok(Reply::Status(status)),
                ..
            } => self.add_on = status.add_on,
            Msg::Done { what: 0, done, .. } => {
                match done
                    .downcast::<Result<Switches, String>>()
                    .map(|read| *read)
                {
                    Ok(Ok(read)) => {
                        self.before = Some(read);
                        self.now = read;
                    }
                    Ok(Err(why)) => self.problem = why,
                    Err(_) => {}
                }
            }
            Msg::Done { what: 1, done, .. } => {
                self.saving = false;
                match done.downcast::<Result<(), String>>().map(|done| *done) {
                    Ok(Ok(())) => {
                        self.before = Some(self.now);
                        self.saved = true;
                    }
                    Ok(Err(why)) => self.problem = why,
                    Err(_) => {}
                }
            }
            _ => {}
        }
        Stays::Open
    }

    /// Nothing in here is secret.
    fn locked(&mut self) -> Stays {
        Stays::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{APP, Keys};
    use crate::move_in::tests::Nobody;
    use crate::part;
    use doma_keys::Role;
    use doma_keys::fake::Fake;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Pretended {
        wrote: Mutex<Vec<String>>,
        refuses: bool,
    }

    impl Profile for Pretended {
        fn read(&self) -> Result<Switches, String> {
            Ok(Switches {
                programs: true,
                firefox: true,
                closes: false,
            })
        }

        fn apply(&self, changes: Vec<Change>) -> Result<(), String> {
            if self.refuses {
                return Err("Your profile has a mistake in line 3.".into());
            }
            let text = serde_json::to_string(&changes).unwrap();
            self.wrote.lock().unwrap().push(text);
            Ok(())
        }

        fn show_changes(&self) {
            self.wrote.lock().unwrap().push("shown".into());
        }
    }

    fn open(profile: &Arc<Pretended>) -> (tempfile::TempDir, Harness<Keys>) {
        open_with(profile, AddOn::There)
    }

    fn open_with(profile: &Arc<Pretended>, add_on: AddOn) -> (tempfile::TempDir, Harness<Keys>) {
        let folder = tempfile::tempdir().unwrap();
        let keys = Fake::with_content();
        keys.set_add_on(add_on);
        keys.serve(&folder.path().join("owner"), Role::Window)
            .unwrap();
        part::at(&folder.path().join("owner"));
        let profile = profile.clone();
        let mut app = Harness::new(APP, move |start, cx| {
            let mut app = Keys::with(Nobody, start, cx);
            app.has_part(with(profile.clone()), cx);
            app
        });
        app.wait();
        app.activate_window(KEY);
        (folder, app)
    }

    fn picture(app: &mut Harness<Keys>, name: &str) {
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let file = std::path::Path::new(&folder).join(format!("{name}.png"));
            doma_toolkit::write_png(&app.picture_of(KEY), file).unwrap();
        }
    }

    #[test]
    fn a_switch_is_in_the_profile_and_the_window_says_what_is_left_to_do() {
        let profile = Arc::new(Pretended::default());
        let (_folder, mut app) = open(&profile);
        picture(&mut app, "options");
        assert_eq!(app.node("options.closes").checked, Some(false));
        app.click("options.programs");
        // Without the first one, the add-on has nothing to ask.
        assert_eq!(app.node("options.firefox").checked, Some(false));
        app.click("options.ok");
        app.wait_until("it is saved", |app| app.has("options.changes"));
        picture(&mut app, "options-saved");
        app.click("options.changes");
        app.wait();
        let wrote = profile.wrote.lock().unwrap().clone();
        assert_eq!(wrote.len(), 2);
        assert!(
            wrote[0].contains("security.doma-keys") && !wrote[0].contains("firefox"),
            "{wrote:?}"
        );
        app.click("options.close");
        assert_eq!(app.windows().len(), 1);
    }

    #[test]
    fn a_box_that_changes_nothing_yet_is_grey_and_says_why() {
        for add_on in [AddOn::NotYet, AddOn::There, AddOn::Off] {
            let (_folder, mut app) = open_with(&Arc::default(), add_on);
            let is_missing = add_on == AddOn::NotYet;
            assert_eq!(app.node("options.firefox").disabled, is_missing);
            let said = serde_json::to_string(&app.tree_of(KEY)).unwrap();
            assert_eq!(said.contains("isn't in Firefox yet"), is_missing);
            picture(&mut app, &format!("options-{add_on:?}"));
        }
    }

    #[test]
    fn what_the_profile_refuses_is_said() {
        let profile = Arc::new(Pretended {
            refuses: true,
            ..Pretended::default()
        });
        let (_folder, mut app) = open(&profile);
        app.click("options.closes");
        app.click("options.ok");
        app.wait_until("it says why", |app| {
            app.node("options.note").name.contains("line 3")
        });
        assert!(!app.node("options.ok").disabled);
    }

    #[test]
    fn only_what_is_different_gets_into_the_profile() {
        let on = Switches {
            programs: true,
            firefox: true,
            closes: true,
        };
        assert!(on.changes(on).is_empty());
        let off = Switches {
            closes: false,
            ..on
        };
        let changes = serde_json::to_value(off.changes(on)).unwrap();
        assert_eq!(changes.as_array().unwrap().len(), 1);
        assert!(changes.to_string().contains("keys.close-with-screen"));
    }
}
