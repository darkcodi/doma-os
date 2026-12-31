//! The window against the real service: what it types is sealed on the disk, and what it shows comes from there.

mod common;
#[path = "../../../services/keys/tests/common/mod.rs"]
mod pc;
#[path = "../../../services/keys/tests/common/one_password.rs"]
mod sync;

use common::{Pretended, all_of};
use doma_keys::fake::asker;
use doma_keys::{Asker, Role, State, door};
use doma_keys_app::app::{APP, Keys};
use doma_keys_app::editor::WINDOW;
use doma_keys_app::part;
use doma_keys_app::view::{MAIN, SURE};
use doma_keys_service::service::Service;
use doma_toolkit::*;
use pc::{Pc, SECRET, ask, put_in, sign_in};
use std::os::unix::net::UnixListener;
use std::sync::Arc;

const PASSWORD: &str = "amber";

fn window(pc: &Pc, service: &Arc<Service>) -> Harness<Keys> {
    let socket = pc.folder.path().join("owner");
    let _ = std::fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket).unwrap();
    let core = service.clone();
    // The guard has found out who this is.
    let who = |peer: &door::Peer| {
        Some(Asker {
            process: Some(peer.process()),
            ..asker(Role::Window)
        })
    };
    std::thread::spawn(move || door::serve(listener, core, who));
    part::at(&socket);
    let guard = Pretended::default();
    let mut app = Harness::new(APP, move |start, cx| Keys::with(guard.clone(), start, cx));
    app.wait_until("it says something", |app| {
        app.has("keys.empty") || app.has("keys.title") || app.has("keys.closed")
    });
    app
}

fn write(app: &mut Harness<Keys>, id: &str, text: &str) {
    app.click(id);
    app.press("Ctrl+A");
    app.type_text(text);
}

fn is_open(app: &Harness<Keys>, window: &str) -> bool {
    app.windows().iter().any(|open| open.key == window)
}

#[test]
fn an_entry_goes_all_the_way_to_the_disk_and_back() {
    let pc = Pc::new();
    let service = pc.service();
    let mut app = window(&pc, &service);
    assert_eq!(
        app.node("keys.closed").name,
        "Doma Keys begins with your next sign-in"
    );
    assert_eq!(sign_in(&service, PASSWORD), State::Open);
    app.wait_until("it is open and empty", |app| app.has("keys.empty"));

    app.click("keys.new");
    app.click("keys.new.login");
    app.activate_window(WINDOW);
    app.type_text("Shop");
    write(&mut app, "keys.editor.website", "https://shop.example");
    write(&mut app, "keys.editor.user", "sam");
    write(&mut app, "keys.editor.password", SECRET);
    app.click("keys.editor.save");
    // It leads to the 24 words, because nothing would bring it back without them.
    app.wait_until("it is saved", |app| {
        !is_open(app, WINDOW) && is_open(app, "words")
    });
    for window in app
        .windows()
        .iter()
        .map(|open| open.key.clone())
        .collect::<Vec<_>>()
    {
        if window != MAIN {
            app.close(&window);
        }
    }
    app.wait_until("it is in the list", |app| app.has("keys.title"));
    assert_eq!(app.node("keys.title").name, "Shop");
    assert!(app.has("keys.no-words"));
    assert!(!all_of(&app, MAIN).contains(SECRET));
    app.click("keys.show.password");
    app.wait_until("it shows", |app| {
        app.node("keys.field.password").value.as_deref() == Some(SECRET)
    });
    app.click("keys.copy.password");
    app.wait_until("it is copied", |app| app.clipboard() == SECRET);

    // While somebody changes it, the screen locks.
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.user", "sam-at-home");
    app.wait();
    app.activate_window(MAIN);
    app.click("keys.lock");
    app.wait_until("it is closed", |app| app.has("keys.closed"));
    app.wait();
    assert_eq!(app.clipboard(), "");
    assert!(!all_of(&app, MAIN).contains("Shop"));
    pc.never_shows(SECRET);
    pc.is_never_on_the_disk("sam-at-home");

    app.click("keys.unlock");
    app.activate_window("unlock");
    app.type_text("ember");
    app.press("Return");
    app.wait_until("that is wrong", |app| {
        app.node("unlock.note").name == "That isn't your password."
    });
    app.click("unlock.field");
    app.type_text(PASSWORD);
    app.press("Return");
    app.wait_until("it is open, and what was typed is there", |app| {
        is_open(app, WINDOW)
    });
    app.activate_window(WINDOW);
    assert_eq!(
        app.node("keys.editor.user").value.as_deref(),
        Some("sam-at-home")
    );
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| !is_open(app, WINDOW));
    app.activate_window(MAIN);
    app.wait_until("it shows", |app| {
        app.has("keys.field.user")
            && app.node("keys.field.user").value.as_deref() == Some("sam-at-home")
    });
    app.click("keys.tabs.3");
    app.wait();
    assert!(
        app.node("keys.earlier.0")
            .name
            .starts_with("User name until")
    );
}

#[test]
fn what_is_deleted_comes_back_or_leaves_the_disk() {
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, PASSWORD);
    pc::put_in(&service, pc::login(SECRET));
    pc::put_in(&service, pc::token("ghcr", "docker:ghcr.io", "made-up"));
    let mut app = window(&pc, &service);
    app.wait();
    app.press("Ctrl+F");
    app.type_text("shop");
    app.wait();
    app.click("keys.items");
    app.press("Delete");
    app.wait_until("it is deleted", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("1")
    });
    app.click("keys.place.deleted");
    app.wait();
    app.click("keys.bring-back");
    app.wait_until("it is back", |app| {
        app.node("keys.place.all").value.as_deref() == Some("2")
    });
    app.click("keys.place.login");
    app.wait();
    app.press("Delete");
    app.wait_until("it is deleted", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("1")
    });
    app.click("keys.place.deleted");
    app.wait();
    app.click("keys.erase");
    app.activate_window(SURE);
    app.click("keys.sure.yes");
    app.wait_until("it is gone", |app| {
        app.node("keys.place.deleted").value.as_deref() == Some("")
    });
}

struct Profile;

impl doma_keys_app::profile::Profile for Profile {
    fn read(&self) -> Result<doma_keys_app::profile::Own, String> {
        Ok(doma_keys_app::profile::Own::default())
    }

    fn take(&self, _: &str) -> Result<doma_keys_app::profile::Took, String> {
        Ok(doma_keys_app::profile::Took::First)
    }
}

/// Words made in the window of one computer bring its entries to the next one, in the window there.
#[test]
fn the_words_of_one_window_open_everything_in_the_other() {
    use doma_keys::{Core, Files, NewEntry, Reply, Request, Role, Secret, Travel};
    doma_keys_app::profile::is(std::sync::Arc::new(Profile));
    let carries = |service: &_, there: &mut Files| {
        for _ in 0..3 {
            let exchange = Request::Exchange {
                there: there.clone(),
            };
            match ask(service, Role::Carrier, exchange) {
                Ok(Reply::Exchange {
                    files: Some(files), ..
                }) => {
                    ask(
                        service,
                        Role::Carrier,
                        Request::Sent {
                            files: files.clone(),
                        },
                    )
                    .unwrap();
                    *there = files;
                }
                Ok(Reply::Exchange { files: None, .. }) => return,
                other => panic!("{other:?}"),
            }
        }
    };
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, PASSWORD);
    put_in(
        &service,
        NewEntry::login("Shop", "shop.example", "sam", Secret::new(SECRET)),
    );
    let mut app = window(&pc, &service);
    app.wait_until("it is there", |app| app.has("keys.title"));
    app.click("keys.words");
    app.activate_window("words");
    app.wait_until("the words begin", |app| app.has("words.make"));
    app.click("words.make");
    app.wait_until("there is a sheet", |app| app.has("words.written"));
    let said = all_of(&app, "words");
    let lines: Vec<&str> = said.lines().filter(|line| !line.is_empty()).collect();
    let mut words: Vec<(usize, &str)> = lines
        .windows(2)
        .filter_map(|pair| Some((pair[0].trim().parse().ok()?, pair[1].trim())))
        .collect();
    words.sort();
    let words: Vec<&str> = words.into_iter().map(|(_, word)| word).collect();
    assert_eq!(words.len(), 24, "{said}");
    let words = words.join(" ");
    app.click("words.written");
    app.click("words.field");
    app.type_text(&words);
    app.click("words.next");
    app.wait_until("they count", |app| {
        all_of(app, "words").contains("open everything here now")
    });
    app.click("words.close");
    let mut there = Files::default();
    carries(&service, &mut there);
    let is_there = |travel| {
        matches!(
            travel,
            Travel::Together {
                last: Some(_),
                waits: false
            }
        )
    };
    assert!(is_there(Core::status(&*service).travel));

    let mut laptop = Pc::new();
    laptop.name = "laptop";
    let other = laptop.service();
    sign_in(&other, PASSWORD);
    carries(&other, &mut there);
    let mut app = window(&laptop, &other);
    app.wait_until("it has found them", |app| app.has("keys.found"));
    app.click("keys.computers");
    app.activate_window("computers");
    app.wait_until("it offers the words", |app| {
        app.has("computers.words") && !app.node("computers.words").disabled
    });
    app.click("computers.words");
    app.activate_window("words");
    app.wait_until("the words are asked for", |app| app.has("words.field"));
    app.click("words.field");
    app.type_text(&words);
    app.click("words.next");
    app.wait_until("it shows whose they are", |app| app.has("words.mine"));
    assert!(
        app.node("words.inside")
            .name
            .starts_with("1 entry, last changed on ")
    );
    app.click("words.mine");
    app.wait_until("they are here", |app| {
        all_of(app, "words").contains("same entries now")
    });
    app.click("words.close");
    app.close("computers");
    app.activate_window(MAIN);
    app.wait();
    assert!(
        all_of(&app, MAIN).contains("shop.example"),
        "{}",
        all_of(&app, MAIN)
    );
    carries(&other, &mut there);
    assert!(is_there(Core::status(&*other).travel));
    for computer in [&pc, &laptop] {
        computer.never_shows(SECRET);
        computer.never_shows(&words);
    }
}

/// A login as 1Password has them, with a field whose name ends with a space, and a passkey that a site has lost.
#[test]
fn a_change_leaves_everything_else_as_it_was() {
    use doma_keys::{NewEntry, Passkey, Secret, field};
    let pc = Pc::new();
    let service = pc.service();
    sign_in(&service, PASSWORD);
    let passkey = Passkey {
        site: "bank.example".into(),
        user: "c2Ft".into(),
        name: "sam".into(),
        key: Secret::new("made-up key"),
        made: "2026-11-12T10:00:00Z".parse().unwrap(),
    };
    let passkey = serde_json::to_string(&passkey).unwrap();
    let bank = NewEntry::login("Bank", "bank.example", "sam", Secret::new("made-up"))
        .with_secret("hidden/PIN ", Secret::new(SECRET))
        .with_secret("passkey/bWFkZS11cA", Secret::new(passkey.as_str()));
    let id = put_in(&service, bank);
    let shows = |field: &str| pc::show(&service, &id, field);
    let mut app = window(&pc, &service);
    app.wait_until("it is there", |app| app.has("keys.edit"));
    app.click("keys.edit");
    app.activate_window(WINDOW);
    write(&mut app, "keys.editor.user", "sam-2");
    app.click("keys.editor.passkey.0");
    app.click("keys.editor.save");
    app.wait_until("it is saved", |app| !is_open(app, WINDOW));
    app.wait();
    assert_eq!(shows(field::USER).unwrap(), "sam-2");
    assert_eq!(shows("hidden/PIN ").unwrap(), SECRET);
    assert!(shows("passkey/bWFkZS11cA").is_err());
    app.click("keys.tabs.3");
    app.wait();
    let is_passkey = |app: &Harness<Keys>, at: usize| {
        let row = app.node(&format!("keys.earlier.{at}"));
        row.name.starts_with("Passkey until")
    };
    let at = (0..2).find(|at| is_passkey(&app, *at)).unwrap();
    app.click(&format!("keys.earlier.{at}"));
    app.click("keys.earlier.use");
    app.wait_until("it is back", |_| shows("passkey/bWFkZS11cA").is_ok());
    assert_eq!(shows("passkey/bWFkZS11cA").unwrap(), passkey);
    pc.never_shows(SECRET);
}

mod one_password {
    use super::*;
    use doma_keys::link::{self, Link};
    use doma_keys::one_password::{Fate, Got, Item, Key, List, Said, SignIn, Trouble, Write};
    use doma_keys::{Core, Secret};
    use doma_one_password::app::{App, fake::MadeUp};
    use doma_one_password::{Account, There};
    use std::io;
    use std::os::unix::net::UnixStream;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use sync::{begins, serves, socket};

    const PAGE: &str = "one-password";

    /// An account with a password and a second factor, and nothing in it.
    struct Empty {
        is_in: bool,
        /// It answers to a sign-in once the test has seen that the window waits.
        answers: Arc<Mutex<Receiver<()>>>,
    }

    impl Empty {
        fn thinks(&self) {
            let answers = self.answers.lock().unwrap();
            answers.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }

    impl There for Empty {
        fn list(&mut self) -> Result<List, Trouble> {
            Ok(List {
                account: "sam".into(),
                own: vec!["personal".into()],
                ..List::default()
            })
        }

        fn get(&mut self, _: &[Key]) -> Result<Vec<Got>, Trouble> {
            Ok(Vec::new())
        }

        fn check(&mut self, _: &[Key]) -> Result<Vec<Fate>, Trouble> {
            Ok(Vec::new())
        }

        fn write(&mut self, _: &Write) -> Result<Item, Trouble> {
            Err(Trouble::NotAllowed)
        }
    }

    impl Account for Empty {
        fn is_signed_in(&self) -> bool {
            self.is_in
        }

        fn sign_in(&mut self, sign_in: SignIn, _: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
            self.thinks();
            match sign_in.password.reveal() == "beryl" {
                true => Ok(Said::WantsCode),
                false => Err(Trouble::WrongSignIn),
            }
        }

        fn code(&mut self, code: Secret) -> Result<Said, Trouble> {
            self.thinks();
            self.is_in = code.reveal() == "123456";
            match self.is_in {
                true => Ok(Said::SignedIn {
                    account: "sam".into(),
                    device: Secret::new("made-up"),
                }),
                false => Err(Trouble::WrongCode),
            }
        }

        fn wait_for_network(&mut self, _: &UnixStream) -> io::Result<Said> {
            Ok(Said::Network)
        }
    }

    fn opens(app: &mut Harness<Keys>) {
        app.activate_window(MAIN);
        app.call(&["--page=1password"]);
        app.wait_until("1Password opens", |app| is_open(app, PAGE));
        app.activate_window(PAGE);
    }

    fn says(app: &mut Harness<Keys>, words: &str) {
        app.wait_until(words, |app| {
            is_open(app, PAGE) && all_of(app, PAGE).contains(words)
        });
        app.wait();
        assert!(all_of(app, PAGE).contains(words), "{words} goes away again");
    }

    /// The service tries first and then goes back to where it was. The page has to say all the same what was wrong.
    #[test]
    fn what_was_wrong_with_a_sign_in_can_be_read() {
        let pc = Pc::new();
        let service = pc.service();
        let (go, answers) = channel();
        let answers = Arc::new(Mutex::new(answers));
        let (place, _) = socket(&pc, "1password", move |stream, runs| {
            let answers = answers.clone();
            let is_in = false;
            serves(stream, runs, Empty { is_in, answers })
        });
        begins(&service, &place);
        super::sign_in(&service, PASSWORD);
        let mut app = window(&pc, &service);
        opens(&mut app);
        let answers = |app: &mut Harness<Keys>| {
            // Its question is on the way, so this can't wait for the end of everything.
            app.wait_until("it tries", |app| {
                is_open(app, PAGE) && all_of(app, PAGE).contains("Nothing changes yet")
            });
            go.send(()).unwrap();
        };
        app.wait_until("the first page", |app| app.has("one-password.by-doma"));
        app.click("one-password.by-doma");
        app.wait();
        app.click("one-password.email");
        app.type_text("sam@example.org");
        for password in ["amber", "beryl"] {
            app.click("one-password.secret-key");
            app.type_text("A3-MADE-UP");
            app.click("one-password.password");
            app.type_text(password);
            app.click("one-password.next");
            answers(&mut app);
            if password == "amber" {
                says(&mut app, "doesn’t know this email address");
            }
        }
        says(&mut app, "This computer is new for 1Password");
        app.type_text("000000");
        app.press("Return");
        answers(&mut app);
        says(&mut app, "the code of this moment");
        app.type_text("123456");
        app.press("Return");
        // This code belongs to a new sign-in, because the one from before is over.
        answers(&mut app);
        go.send(()).unwrap();
        says(&mut app, "This happens when you click Start");
        app.click("one-password.next");
        says(&mut app, "Both are the same");
        says(&mut app, "sam@example.org at my.1password.com");
        pc.is_never_on_the_disk("beryl");
    }

    #[test]
    fn a_login_from_the_phone_comes_into_the_window_and_stays_without_1password() {
        let pc = Pc::new();
        let service = pc.service();
        service.one_password.takes_for_app(|_| Ok(()));
        let (place, _) = socket(&pc, "1password", |stream, runs| {
            serves(stream, runs, App::new(stream))
        });
        begins(&service, &place);
        super::sign_in(&service, PASSWORD);
        let phone = Arc::new(MadeUp::new("window"));
        let (own, other) = UnixStream::pair().unwrap();
        let places = phone.places();
        std::thread::spawn(move || link::serve(&other, || places.find()));
        let peer = door::Peer::of(&own).unwrap();
        Core::link(&*service, Link::new(own, Some(peer)));

        let mut app = window(&pc, &service);
        opens(&mut app);
        app.wait_until("the first page", |app| app.has("one-password.account"));
        app.click("one-password.account");
        let account = MadeUp::sign_in(Default::default()).app.unwrap().account;
        app.type_text(&account);
        app.click("one-password.next");
        // It isn't there. It is a moment later, and somebody doesn't want to wait.
        says(&mut app, "1Password isn’t installed on this computer");
        phone.opens();
        phone
            .world()
            .login("Bakery", "https://bakery.example", "sam", SECRET);
        app.click("one-password.look");
        says(&mut app, "This happens when you click Start");
        assert_eq!(app.node("one-password.first.0").name, "1");
        assert!(!all_of(&app, MAIN).contains("Bakery"));
        app.click("one-password.next");
        says(&mut app, "Both are the same");
        app.wait_until("it is in the list", |app| {
            all_of(app, MAIN).contains("Bakery")
        });
        app.wait_until("the status bar", |app| {
            all_of(app, MAIN).contains("Same as 1Password, ")
        });

        phone.closes();
        app.click("one-password.look");
        says(&mut app, "1Password isn’t installed on this computer");
        app.wait_until("the status bar, too", |app| {
            all_of(app, MAIN).contains("1Password isn't installed")
        });
        phone.opens();
        phone
            .world()
            .login("Library", "https://library.example", "sam", "made-up");
        app.click("one-password.look");
        says(&mut app, "Both are the same");
        app.wait_until("the new one", |app| all_of(app, MAIN).contains("Library"));

        app.click("one-password.turn-off");
        app.wait();
        app.click("one-password.next");
        says(&mut app, "Always the same as 1Password");
        // The entries still say that they are in 1Password, too, because they are.
        app.wait_until("the status bar has nothing of it", |app| {
            !all_of(app, MAIN).contains("keys.status.one-password")
        });
        for title in ["Bakery", "Library"] {
            assert!(all_of(&app, MAIN).contains(title), "{title} stays");
        }
    }
}
