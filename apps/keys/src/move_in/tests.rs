use super::*;
use crate::app::{APP, Keys, Own};
use crate::outside::{Guarded, Outside};
use crate::part::Msg as News;
use doma_keys::Role;
use doma_keys::fake::Fake;

/// Without a guard, a browser and other apps.
pub(crate) struct Nobody;

impl Outside for Nobody {
    fn follow_guard(&mut self, _: &mut Cx<News>) {}
    fn read_guard(&mut self, cx: &mut Cx<News>) {
        cx.sender()
            .send(News::Own(Own::Guard(Ok(Guarded::default()))));
    }
    fn take_back(&mut self, _: Vec<u64>, _: &mut Cx<News>) {}
    fn site(&mut self, _: String, _: &mut Cx<News>) {}
    fn start(&mut self, _: crate::part::OtherApp, _: &mut Cx<Msg>) {}
    fn app(&mut self, _: &'static str, _: &mut Cx<News>) {}
    fn read_profile(&mut self, _: &mut Cx<News>) {}
}

/// Three keys: a usual one, one with a passphrase, and one that sits in a security key.
struct Folder {
    waits: bool,
}

impl Mover for Folder {
    fn found(&self) -> Vec<Found> {
        let key = |file: &str, name: &str, servers: &[&str]| Found {
            file: format!("~/.ssh/{file}"),
            name: name.into(),
            kind: "Ed25519".into(),
            servers: servers.iter().map(|server| (*server).into()).collect(),
            ..Found::default()
        };
        vec![
            key("id_ed25519", "sam@pc", &["github.com"]),
            Found {
                needs_passphrase: true,
                ..key("work", "work", &["10.0.0.4"])
            },
            Found {
                why_not: Some("It is in a security key and works from there.".into()),
                ..key("id_ed25519_sk", "yubi", &[])
            },
        ]
    }

    fn move_in(
        &self,
        keys: &mut Client,
        at: usize,
        passphrase: Option<Secret>,
    ) -> Result<Moved, String> {
        assert!(keys.status().is_ok_and(|status| status.is_open()));
        if at == 1
            && passphrase
                .as_ref()
                .is_none_or(|text| text.reveal() != "amber")
        {
            return Err("This isn't the passphrase of the key.".into());
        }
        Ok(Moved {
            file_is_gone: !self.waits,
            waits_for_words: self.waits,
            is_untried: false,
            said: "github.com has let it in.".into(),
        })
    }

    fn take_away(&self, _: &mut Client, _: usize) -> Result<Moved, String> {
        Err("There is nothing to take away.".into())
    }
}

fn open(waits: bool) -> (tempfile::TempDir, Harness<Keys>) {
    START.set(waits);
    let folder = tempfile::tempdir().unwrap();
    let keys = Fake::with_content();
    keys.serve(&folder.path().join("owner"), Role::Window)
        .unwrap();
    part::at(&folder.path().join("owner"));
    let mut app = Harness::new(APP, |start, cx| {
        let mut app = Keys::with(Nobody, start, cx);
        app.has_part(with(Arc::new(Folder { waits: START.get() })), cx);
        app
    });
    app.wait();
    app.wait_until("they are found", |app| {
        app.activate_window(KEY);
        app.has("move-in.key.0")
    });
    (folder, app)
}

thread_local! {
    static START: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn picture(app: &mut Harness<Keys>, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let file = std::path::Path::new(&folder).join(format!("{name}.png"));
        doma_toolkit::write_png(&app.picture_of(KEY), file).unwrap();
    }
}

#[test]
fn a_key_after_the_other_moves_in() {
    let (_folder, mut app) = open(false);
    picture(&mut app, "move-in");
    assert!(
        app.node("move-in.about")
            .name
            .contains("tries it at github.com")
    );
    app.click("move-in.move");
    app.wait_until("the first is in", |app| app.has("move-in.passphrase"));
    picture(&mut app, "move-in-passphrase");
    assert_eq!(
        app.node("move-in.key.0").value.as_deref(),
        Some("It is in Doma Keys")
    );
    assert!(app.node("move-in.move").disabled);
    app.type_text("ember");
    app.press("Return");
    app.wait_until("it is wrong", |app| {
        app.node("move-in.about").name == "This isn't the passphrase of the key."
    });
    app.click("move-in.passphrase");
    app.type_text("amber");
    app.press("Return");
    app.wait_until("all are in", |app| {
        app.node("move-in.key.1").value.as_deref() == Some("It is in Doma Keys")
    });
    assert_eq!(
        app.node("move-in.key.2").value.as_deref(),
        Some("It can't move in")
    );
    assert_eq!(app.node("move-in.close").name, "Close");
    picture(&mut app, "move-in-done");
}

/// No server knows the key, so nobody has shown that it works out of Doma Keys.
struct NobodyKnowsIt;

impl Mover for NobodyKnowsIt {
    fn found(&self) -> Vec<Found> {
        vec![Found {
            file: "~/.ssh/id_rsa".into(),
            name: "id_rsa".into(),
            ..Found::default()
        }]
    }

    fn move_in(&self, _: &mut Client, _: usize, _: Option<Secret>) -> Result<Moved, String> {
        Ok(Moved {
            file_is_gone: false,
            waits_for_words: false,
            is_untried: true,
            said: "The key is in Doma Keys. No server knows this key: git.example. So nobody has tried it from there, and ~/.ssh/id_rsa stays, \
                   too."
                .into(),
        })
    }

    fn take_away(&self, _: &mut Client, _: usize) -> Result<Moved, String> {
        Ok(Moved {
            file_is_gone: true,
            waits_for_words: false,
            is_untried: false,
            said: "~/.ssh/id_rsa is gone, and ~/.ssh/id_rsa.pub stays for your settings.".into(),
        })
    }
}

#[test]
fn a_key_that_nobody_could_try_keeps_its_file_until_somebody_says_so() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Fake::with_content();
    keys.serve(&folder.path().join("owner"), Role::Window)
        .unwrap();
    part::at(&folder.path().join("owner"));
    let mut app = Harness::new(APP, |start, cx| {
        let mut app = Keys::with(Nobody, start, cx);
        app.has_part(with(Arc::new(NobodyKnowsIt)), cx);
        app
    });
    app.wait_until("it is found", |app| {
        app.activate_window(KEY);
        app.has("move-in.key.0")
    });
    assert!(!app.has("move-in.take-away"));
    app.click("move-in.move");
    app.wait_until("it is in", |app| app.has("move-in.take-away"));
    picture(&mut app, "move-in-untried");
    assert_eq!(
        app.node("move-in.key.0").value.as_deref(),
        Some("In Doma Keys, and still in its file")
    );
    app.click("move-in.take-away");
    app.wait_until("the file is gone", |app| !app.has("move-in.take-away"));
    assert_eq!(
        app.node("move-in.key.0").value.as_deref(),
        Some("It is in Doma Keys")
    );
}

#[test]
fn before_the_words_the_file_stays_and_the_button_leads_to_them() {
    let (_folder, mut app) = open(true);
    app.click("move-in.take.1");
    app.click("move-in.move");
    app.wait_until("it is in", |app| app.has("move-in.words"));
    picture(&mut app, "move-in-waits");
    assert!(app.node("move-in.about").name.contains("24 words"));
    app.click("move-in.words");
    app.wait_until("they are asked for", |app| app.active_window() == "words");
}

/// Two keys with a passphrase each, and somebody types the one of the second.
struct TwoClosed;

impl Mover for TwoClosed {
    fn found(&self) -> Vec<Found> {
        let key = |name: &str| Found {
            file: format!("~/.ssh/{name}"),
            name: name.into(),
            needs_passphrase: true,
            ..Found::default()
        };
        vec![key("amber"), key("ember")]
    }

    fn move_in(&self, _: &mut Client, at: usize, text: Option<Secret>) -> Result<Moved, String> {
        let is_it = text.is_some_and(|text| text.reveal() == ["amber", "ember"][at]);
        match is_it {
            true => Ok(Moved {
                file_is_gone: true,
                waits_for_words: false,
                is_untried: false,
                said: String::new(),
            }),
            false => Err("This isn't the passphrase of the key.".into()),
        }
    }

    fn take_away(&self, _: &mut Client, _: usize) -> Result<Moved, String> {
        Err("There is nothing to take away.".into())
    }
}

#[test]
fn a_passphrase_is_for_the_key_that_it_was_typed_for() {
    let folder = tempfile::tempdir().unwrap();
    let keys = Fake::with_content();
    keys.serve(&folder.path().join("owner"), Role::Window)
        .unwrap();
    part::at(&folder.path().join("owner"));
    let mut app = Harness::new(APP, |start, cx| {
        let mut app = Keys::with(Nobody, start, cx);
        app.has_part(with(Arc::new(TwoClosed)), cx);
        app
    });
    app.wait_until("they are found", |app| {
        app.activate_window(KEY);
        app.has("move-in.key.1")
    });
    let state = |app: &Harness<Keys>, at: usize| app.node(&format!("move-in.key.{at}")).value;
    for (at, text) in [(1, "ember"), (0, "amber")] {
        app.click(&format!("move-in.key.{at}"));
        app.click("move-in.passphrase");
        app.type_text(text);
        app.press("Return");
        app.wait();
        assert_eq!(state(&app, at).as_deref(), Some("It is in Doma Keys"));
    }
}
