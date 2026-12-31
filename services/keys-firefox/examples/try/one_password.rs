//! A day of somebody who has 1Password on the phone and Doma on the PC: `ONLY=app` or `ONLY=op` before `try.sh`. **Only 1Password itself is made up.**
//! The service, its files, `doma-keys-link` of the session, the window, the list and Firefox are the real ones. Each line says how long somebody waits.

use super::page::{Page, target};
use anyhow::{Context, Result, bail, ensure};
use doma_guard::fake::Fake as Guard;
use doma_keys::one_password::{Changes, Now, OnePassword, Wish};
use doma_keys::{
    Asker, Core, Files, Id, NewEntry, Refusal, Reply, Request, Role, Row, Secret, Use, door, field,
};
use doma_keys_1password::{Op, Program};
use doma_keys_service::guard::Asks;
use doma_keys_service::service::{Service, Setup, Times};
use doma_keys_service::shelf::Shelf;
use doma_keys_service::{firefox, one_password};
use doma_one_password::app::fake::{Click, MadeUp, OWN, SHARED, What, World};
use doma_one_password::app::{App, Ways};
use doma_one_password::fake::{Account, FOLDER, Fail, Wish as Goes};
use doma_one_password::serve;
use doma_screens::protocol::Until;
use serde_json::json;
use std::fs;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Where `doma-keys-link` of a virtual screen looks for the app.
const APP: &str = "doma-screen-without-1password";
/// As somebody can type it here.
const NAME: &str = "Sam at home";
const PASSWORD: &str = "ember-in-the-dark";
const LOGINS: usize = 300;
const OTHERS: usize = 100;

/// 1Password on the phone, and how Doma gets to it.
enum Phone {
    App(MadeUp),
    Op(Account),
}

/// An item, with its password.
#[derive(Debug, Clone, PartialEq)]
struct There {
    id: String,
    title: String,
    password: String,
    is_archived: bool,
}

impl Phone {
    fn login(&self, title: &str, site: &str, user: &str, password: &str) -> Result<()> {
        match self {
            Phone::App(app) => drop(app.world().login(title, site, user, password)),
            Phone::Op(account) => drop(account.add_login(title, site, user, password)?),
        }
        Ok(())
    }

    /// Everything that somebody has over the years.
    fn fills(&self, site: &str) -> Result<()> {
        for at in 0..LOGINS {
            let address = format!("https://site-{at}.example");
            self.login(&format!("Site {at}"), &address, "sam", &format!("old {at}"))?;
        }
        self.login("Known", site, "sam-known", "first")?;
        for at in 0..OTHERS {
            let title = format!("Note {at}");
            match self {
                Phone::App(app) => {
                    let note = vec![World::field("door", "Concealed", &at.to_string())];
                    let vault = if at % 10 == 0 { SHARED } else { OWN };
                    app.world().add(vault, "SecureNote", &title, note);
                }
                Phone::Op(account) => {
                    let details = json!({ "notesPlain": format!("text {at}"), "sections": [] });
                    account.add("003", json!({ "title": title }), details)?;
                }
            }
        }
        Ok(())
    }

    fn all(&self) -> Result<Vec<There>> {
        Ok(match self {
            Phone::App(app) => {
                let world = app.world();
                let there = world.things.iter().filter(|(_, thing)| !thing.is_deleted);
                let there = there.map(|(key, thing)| There {
                    id: key.item().into(),
                    title: thing.json["title"].as_str().unwrap_or_default().into(),
                    password: world.value(key, "password").into(),
                    is_archived: thing.is_archived,
                });
                there.collect()
            }
            Phone::Op(account) => {
                let there = account.world()?.items.into_iter();
                let there = there.filter(|item| item.trashed != "D").map(|item| {
                    let fields = item.details["fields"].as_array();
                    let mut fields = fields.into_iter().flatten();
                    let password = fields.find(|field| field["designation"] == "password");
                    let password = password.and_then(|field| field["value"].as_str());
                    There {
                        id: item.uuid.clone(),
                        title: item.overview["title"].as_str().unwrap_or_default().into(),
                        password: password.unwrap_or_default().into(),
                        is_archived: item.trashed == "Y",
                    }
                });
                there.collect()
            }
        })
    }

    fn one(&self, title: &str) -> Result<There> {
        let mut all = self.all()?;
        all.retain(|one| one.title == title && !one.is_archived);
        ensure!(all.len() == 1, "{title} is there {} times", all.len());
        Ok(all.remove(0))
    }

    fn sets_password(&self, title: &str, password: &str) -> Result<()> {
        let id = self.one(title)?.id;
        match self {
            Phone::App(app) => {
                let mut world = app.world();
                let key = world.things.keys().find(|key| key.item() == id).cloned();
                world.set(&key.context("no key")?, "password", password);
            }
            Phone::Op(account) => account.set_password(&id, password)?,
        }
        Ok(())
    }

    fn deletes(&self, title: &str) -> Result<()> {
        let id = self.one(title)?.id;
        match self {
            Phone::App(app) => {
                let mut world = app.world();
                let key = world.things.keys().find(|key| key.item() == id).cloned();
                world.change(&key.context("no key")?, |thing| thing.is_deleted = true);
            }
            Phone::Op(account) => account.delete(&id)?,
        }
        Ok(())
    }

    /// The app is closed, or there is no network.
    fn is_gone(&self, yes: bool) -> Result<()> {
        match (self, yes) {
            (Phone::App(app), true) => app.closes(),
            (Phone::App(app), false) => drop(app.opens()),
            (Phone::Op(account), _) => account.wish(&Goes {
                fail: yes.then_some(Fail::Offline),
                ..Goes::default()
            })?,
        }
        Ok(())
    }

    /// Whoever has the answer to a question of the app, and how often it has asked.
    fn asked(&self) -> usize {
        match self {
            Phone::App(app) => app.world().asked,
            Phone::Op(_) => 0,
        }
    }
}

struct Computer {
    service: Arc<Service>,
}

fn by(role: Role) -> Asker {
    let own = doma_who::hold(std::process::id() as i32).expect("this process runs");
    Asker {
        process: Some(Arc::new(own)),
        ..doma_keys::fake::asker(role)
    }
}

impl Computer {
    /// The service as `main.rs` starts it, but for its sockets.
    fn starts(
        name: &str,
        folder: &Path,
        place: &Path,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Computer> {
        fs::create_dir_all(folder)?;
        let setup = Setup {
            owner: "sam".into(),
            owner_id: rustix::process::getuid().as_raw(),
            computer: name.into(),
            boot: "1".into(),
            folder: folder.into(),
            closes_with_screen: true,
            add_on: doma_keys::AddOn::There,
            add_on_mark: String::new(),
            times: Times {
                others: Duration::from_millis(300),
                ..Times::default()
            },
        };
        let shelf = Shelf::at(folder.join("nobody"));
        let made = Service::new(setup, Asks::new(runtime.clone()), shelf, Vec::new());
        let (service, _) = made.map_err(|why| anyhow::anyhow!("{why}"))?;
        service.one_password.takes_for_app(|_| Ok(()));
        let (own, place) = (service.clone(), place.to_owned());
        std::thread::spawn(move || one_password::serve(&own, &place));
        Ok(Computer { service })
    }

    fn signs_in(&self) {
        let trying = self.service.begins();
        self.service.signed_in(trying, b"amber");
    }

    fn asks(&self, role: Role, request: Request) -> Result<Reply, Refusal> {
        door::answer(&*self.service, &by(role), request)
    }

    fn state(&self) -> Result<OnePassword> {
        self.wish(Wish::State)
    }

    fn wish(&self, wish: Wish) -> Result<OnePassword> {
        match self.asks(Role::Window, Request::OnePassword(wish)) {
            Ok(Reply::OnePassword(state)) => Ok(*state),
            other => bail!("{other:?}"),
        }
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Core::rows(&*self.service);
        rows.retain(|row| row.deleted.is_none());
        rows
    }

    fn id(&self, title: &str) -> Result<Id> {
        let mut rows = self.rows();
        rows.retain(|row| row.title == title);
        ensure!(rows.len() == 1, "{title} is here {} times", rows.len());
        Ok(rows.remove(0).id)
    }

    fn password(&self, title: &str) -> Result<String> {
        let copy = Use::Copy {
            field: field::PASSWORD.into(),
        };
        let values = Core::click(
            &*self.service,
            &by(Role::Desk),
            &self.id(title)?,
            &copy,
            &[field::PASSWORD],
        );
        let values = values.map_err(|why| anyhow::anyhow!("{why}"))?;
        Ok(values.first().context("no password")?.1.reveal().to_owned())
    }

    fn types(&self, title: &str, password: &str) -> Result<()> {
        let fields = vec![(field::PASSWORD.into(), Some(Secret::new(password)))];
        let id = self.id(title)?;
        self.asks(Role::Window, Request::Change { id, fields })
            .map(drop)
            .map_err(|why| anyhow::anyhow!("{why}"))
    }

    fn deletes(&self, title: &str) -> Result<()> {
        let id = self.id(title)?;
        let done = self.asks(Role::Window, Request::Delete { ids: vec![id] });
        done.map(drop).map_err(|why| anyhow::anyhow!("{why}"))
    }

    fn keeps(&self, entry: NewEntry) -> Result<()> {
        let keep = Request::Keep {
            entry,
            replaces: false,
        };
        let done = self.asks(Role::Window, keep);
        done.map(drop).map_err(|why| anyhow::anyhow!("{why}"))
    }

    /// Until this is so. The seconds from now on.
    fn until(&self, what: &str, is_so: impl Fn() -> Result<bool>) -> Result<f64> {
        let begun = Instant::now();
        while !is_so()? {
            if begun.elapsed() > Duration::from_secs(150) {
                bail!("{what} never comes: {:?}", self.state()?.now);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok((begun.elapsed().as_secs_f64() * 100.0).round() / 100.0)
    }

    fn is_same(&self) -> Result<f64> {
        self.until("the same", || Ok(self.state()?.now == Now::Same))
    }

    fn looks(&self) -> Result<f64> {
        self.wish(Wish::Look)?;
        self.is_same()
    }

    fn carries(&self, there: &mut Files) -> Result<()> {
        for _ in 0..3 {
            let exchange = Request::Exchange {
                there: there.clone(),
            };
            match self.asks(Role::Carrier, exchange) {
                Ok(Reply::Exchange {
                    files: Some(files), ..
                }) => {
                    let sent = Request::Sent {
                        files: files.clone(),
                    };
                    self.asks(Role::Carrier, sent)
                        .map_err(|why| anyhow::anyhow!("{why}"))?;
                    *there = files;
                }
                Ok(Reply::Exchange { files: None, .. }) => return Ok(()),
                other => bail!("{other:?}"),
            }
        }
        Ok(())
    }
}

/// What systemd does for `doma-keys-1password`: another one for each connection.
fn program(place: PathBuf, account: Option<PathBuf>) -> Result<()> {
    let _ = fs::remove_file(&place);
    let listener = UnixListener::bind(&place)?;
    let own = place.with_extension("run");
    let op = own.join("op");
    fs::create_dir_all(&own)?;
    let _ = fs::remove_file(&op);
    std::os::unix::fs::symlink(std::env::current_exe()?, &op)?;
    let number = AtomicUsize::new(0);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let folder = own.join(number.fetch_add(1, Ordering::Relaxed).to_string());
            let (op, account) = (op.clone(), account.clone());
            std::thread::spawn(move || {
                fs::create_dir_all(&folder).expect("a folder in /run");
                let op = Op::new(Program::Here(op), folder, Some(&stream));
                let op = op.with(FOLDER, account.unwrap_or_default(), Duration::from_secs(30));
                let _ = serve(&stream, &mut Ways::new(App::new(&stream), op));
            });
        }
    });
    Ok(())
}

/// The guard, and everything that waits for the bus.
fn guards() -> Result<tokio::runtime::Handle> {
    let guard = Guard::default();
    guard.knows(&["doma-keys-firefox", "firefox-devedition"]);
    let bus = std::env::var("DBUS_SYSTEM_BUS_ADDRESS")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    std::thread::spawn(move || {
        runtime.block_on(async {
            let _serving = guard.serve(&bus).await.expect("the bus of this screen");
            std::future::pending::<()>().await
        })
    });
    Ok(handle)
}

struct Day {
    page: Page,
    phone: Phone,
    pc: Computer,
    out: Option<PathBuf>,
    failed: usize,
}

impl Day {
    fn tries(
        &mut self,
        name: &str,
        does: impl FnOnce(&mut Page, &Phone, &Computer) -> Result<String>,
    ) {
        match does(&mut self.page, &self.phone, &self.pc) {
            Ok(said) => println!("ok    {name}: {said}"),
            Err(why) => {
                self.failed += 1;
                println!("FAILS {name}: {why:#}");
                self.picture(&format!("fails-{}", self.failed));
            }
        }
    }

    fn picture(&mut self, name: &str) {
        if let Some(out) = &self.out {
            let to = out.join(format!("{name}.png"));
            let _ = self.page.picture(&to.to_string_lossy());
        }
    }
}

fn in_window(page: &mut Page, id: &str) -> Result<()> {
    page.wait(target("keys", id), Until::default())?;
    page.click_in("keys", id)
}

/// The row in the list of Firefox with this user name.
fn row_of(page: &mut Page, name: &str) -> Option<String> {
    // *Looking in 1Password...* has the first number.
    let mut rows = (0..5).map(|row| format!("keys-desk.row.{row}"));
    rows.find(|row| page.finds(row).is_some_and(|row| row.name.contains(name)))
}

fn writes(page: &mut Page, id: &str, text: &str) -> Result<()> {
    in_window(page, id)?;
    page.write(text)
}

pub fn plays(control: &Path, out: Option<&str>, way: &str) -> Result<()> {
    let is_app = way == "app";
    let page = Page::connect(control, out)?;
    let site = page.site().to_owned();
    let folder = door::folder().context("no folder for the sockets")?;
    fs::create_dir_all(folder.join("firefox"))?;
    let guards = guards()?;
    let account = control.with_file_name("account");
    let phone = match is_app {
        true => {
            let app = MadeUp::at(APP.into());
            app.world().account = NAME.into();
            Phone::App(app)
        }
        false => {
            let own = Account::make(&account)?;
            own.change(|world| world.password = PASSWORD.into())?;
            Phone::Op(own)
        }
    };
    phone.fills(&site)?;
    let place = folder.join("1password");
    program(place.clone(), (!is_app).then_some(account))?;
    let own = control.with_file_name("pc");
    let pc = Computer::starts("pc", &own, &place, &guards)?;
    pc.signs_in();
    let core: Arc<dyn Core> = pc.service.clone();
    let listener = UnixListener::bind(folder.join("firefox/socket"))?;
    std::thread::spawn(move || firefox::serve(listener, core));
    let core = pc.service.clone();
    let listener = UnixListener::bind(folder.join("owner"))?;
    let who = |peer: &door::Peer| {
        let role = doma_keys::fake::role_of(peer.pid());
        Some(Asker {
            process: Some(peer.process()),
            ..doma_keys::fake::asker(role)
        })
    };
    std::thread::spawn(move || door::serve(listener, core, who));

    // What is here before 1Password: one that it has, too, one that it doesn't, and two that never leave.
    pc.keeps(NewEntry::login(
        "Site 7",
        "https://site-7.example",
        "sam",
        "old 7".into(),
    ))?;
    // Newer than the one of the phone.
    pc.keeps(NewEntry::login(
        "Site 8",
        "https://site-8.example",
        "sam",
        "typed here first".into(),
    ))?;
    pc.keeps(NewEntry::login(
        "Only here",
        "https://only-here.example",
        "sam",
        "mine".into(),
    ))?;
    pc.keeps(NewEntry::token(
        "ghcr",
        "docker:ghcr.io",
        "ghcr.io",
        "made-up".into(),
    ))?;

    let mut day = Day {
        page,
        phone,
        pc,
        out: out.map(Into::into),
        failed: 0,
    };
    let all = LOGINS + 1 + OTHERS;
    let mut window = Command::new("doma-keys").arg("--page=1password").spawn()?;

    day.tries("connect", |page, phone, pc| {
        if is_app {
            in_window(page, "one-password.account")?;
            page.write(NAME)?;
            in_window(page, "one-password.next")?;
            page.eventually("the window says that it isn't open", |_| {
                Ok(matches!(pc.state()?.now, Now::Trouble(_)))
            })?;
            phone.is_gone(false)?;
            in_window(page, "one-password.look")?;
        } else {
            in_window(page, "one-password.by-doma")?;
            writes(page, "one-password.email", "sam@example.invalid")?;
            writes(
                page,
                "one-password.secret-key",
                "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA",
            )?;
            writes(page, "one-password.password", PASSWORD)?;
            in_window(page, "one-password.next")?;
        }
        let time = pc.until("first", || Ok(matches!(pc.state()?.now, Now::First(_))))?;
        let Now::First(first) = pc.state()?.now else {
            bail!("no numbers")
        };
        page.wait(target("keys", "one-password.first.0"), Until::default())?;
        Ok(format!("{time} s until the numbers: {first:?}"))
    });
    day.picture("first");
    day.tries("the first time", |page, phone, pc| {
        let begun = Instant::now();
        in_window(page, "one-password.next")?;
        pc.until("same", || Ok(pc.state()?.last.is_some()))?;
        let time = begun.elapsed();
        ensure!(
            pc.rows().len() == all + 2,
            "{} entries here",
            pc.rows().len()
        );
        ensure!(
            phone.all()?.len() == all + 1,
            "{} items there",
            phone.all()?.len()
        );
        phone.one("Only here")?;
        Ok(format!(
            "{} entries, {time:.1?} from Start to the end",
            all + 2
        ))
    });
    day.picture("same");
    if day.failed > 0 {
        return super::done(day.failed);
    }
    window.kill()?;
    window.wait()?;
    day.page
        .eventually("Firefox is awake", |page| Ok(page.go("new").is_ok()))?;
    day.tries(
        "a new account with a password that Doma makes, and a look at the phone",
        |page, phone, pc| {
            page.click("user")?;
            page.press("Escape")?;
            page.write("sam+new@example.org")?;
            let before = phone.all()?.len();
            page.click("password")?;
            let rows = page.list()?;
            ensure!(
                rows.first().is_some_and(|row| row == "New password..."),
                "{rows:?}"
            );
            // A list takes no key in its first half second.
            std::thread::sleep(Duration::from_millis(600));
            page.press("Return")?;
            page.until("password.value && again.value === password.value")?;
            let got = page.script("return password.value")?;
            std::thread::sleep(Duration::from_secs(6));
            pc.looks()?;
            ensure!(phone.all()?.len() == before, "something half made is there");
            page.click("document.querySelector('button')")?;
            page.waits_for_another()?;
            let mut save = None;
            page.eventually("the balloon", |page| {
                save = page.finds_name("Save");
                Ok(save.is_some())
            })?;
            page.click_on(&save.context("it is gone")?.id)?;
            let time = pc.until("it", || Ok(phone.all()?.len() == before + 1))?;
            let all = phone.all()?;
            let new = all.iter().find(|there| json!(there.password) == got);
            let new = new.context("it has another password there")?;
            // The next step needs a site where nothing fits.
            pc.deletes(&new.title)?;
            pc.looks()?;
            Ok(format!("{} is there {time} s after Save", new.title))
        },
    );
    day.tries(
        "changed here, before the owner has said that Doma may",
        |_, phone, pc| {
            pc.types("Site 2", "typed here")?;
            pc.looks()?;
            ensure!(
                phone.one("Site 2")?.password == "old 2" || !is_app,
                "it went there"
            );
            let stays = pc.state()?.stays;
            ensure!(
                stays.iter().any(|stay| stay.title == "Site 2") || !is_app,
                "{stays:?}"
            );
            if is_app {
                pc.wish(Wish::Changes {
                    changes: Changes::All,
                })?;
            }
            let time = pc.until("it", || Ok(phone.one("Site 2")?.password == "typed here"))?;
            Ok(format!(
                "it stays and says so, and goes {time} s after the yes"
            ))
        },
    );

    let title = "Fresh";
    let at = site.clone();
    // Its page has slept behind the window.
    day.page
        .eventually("Firefox is awake", |page| Ok(page.go("login").is_ok()))?;
    day.tries(
        "made on the phone, then a click in Firefox where nothing else fits",
        |page, phone, pc| {
            // Nobody has looked for a while.
            phone.deletes("Known")?;
            pc.looks()?;
            std::thread::sleep(Duration::from_secs(4));
            page.go("login")?;
            page.script("return 1")?;
            phone.login(title, &at, "sam-fresh", "from the phone")?;
            let begun = Instant::now();
            page.click("user")?;
            page.wait(target("keys-list", "keys-desk.looks"), Until::default())?;
            let opened = begun.elapsed();
            page.eventually("the row", |page| Ok(row_of(page, "sam-fresh").is_some()))?;
            let there = begun.elapsed();
            let row = row_of(page, "sam-fresh").context("it is gone")?;
            // A list takes no click in its first half second.
            std::thread::sleep(Duration::from_millis(550));
            page.click_on(&row)?;
            page.until("password.value === 'from the phone'")?;
            Ok(format!(
                "the list after {opened:.2?}, the login after {there:.2?}, and it signs in"
            ))
        },
    );
    day.tries(
        "changed on the phone a moment ago, then a click in Firefox",
        |page, phone, pc| {
            pc.looks()?;
            std::thread::sleep(Duration::from_secs(4));
            page.go("login")?;
            page.script("return 1")?;
            phone.sets_password(title, "changed there")?;
            let begun = Instant::now();
            page.click("user")?;
            page.eventually("the list", |page| Ok(row_of(page, "sam-fresh").is_some()))?;
            let opened = begun.elapsed();
            // Whoever reads the list first gets the new one.
            pc.until("the new one", || Ok(pc.password(title)? == "changed there"))?;
            let there = begun.elapsed();
            page.choose_name("sam-fresh")?;
            page.until("password.value !== ''")?;
            let got = page.script("return password.value")?;
            ensure!(got == json!("changed there"), "the page has {got}");
            Ok(format!(
                "the list after {opened:.2?}, the new password behind it after {there:.2?}"
            ))
        },
    );
    day.tries(
        "one more for the same site, made a moment ago",
        |page, phone, pc| {
            pc.looks()?;
            std::thread::sleep(Duration::from_secs(4));
            page.go("login")?;
            page.script("return 1")?;
            phone.login("Second", &at, "sam-second", "second")?;
            let begun = Instant::now();
            page.click("user")?;
            page.eventually("the second row", |page| {
                Ok(row_of(page, "sam-second").is_some())
            })?;
            let time = begun.elapsed();
            page.press("Escape")?;
            Ok(format!("after {time:.2?}"))
        },
    );
    day.tries("changed here", |_, phone, pc| {
        pc.types("Site 3", "typed here")?;
        let time = pc.until("it", || Ok(phone.one("Site 3")?.password == "typed here"))?;
        Ok(format!("at 1Password after {time} s"))
    });
    day.tries("new here", |_, phone, pc| {
        pc.keeps(NewEntry::login(
            "New here",
            "https://new-here.example",
            "sam",
            "new".into(),
        ))?;
        let time = pc.until("it", || Ok(phone.one("New here").is_ok()))?;
        Ok(format!("at 1Password after {time} s"))
    });
    day.tries("both change the same", |_, phone, pc| {
        pc.is_same()?;
        pc.types("Site 5", "here")?;
        phone.sets_password("Site 5", "there")?;
        pc.looks()?;
        pc.looks()?;
        let (here, there) = (pc.password("Site 5")?, phone.one("Site 5")?.password);
        ensure!(here == there, "{here} here and {there} there");
        let details = Core::details(&*pc.service, &pc.id("Site 5")?)
            .map_err(|why| anyhow::anyhow!("{why}"))?;
        let own = details
            .fields
            .iter()
            .find(|own| own.name == field::PASSWORD);
        let earlier = own.context("no password")?.earlier.len();
        ensure!(earlier >= 2, "{earlier} earlier values");
        Ok(format!(
            "\"{here}\" counts, and {earlier} earlier ones are kept"
        ))
    });
    day.tries("deleted on each side", |_, phone, pc| {
        phone.deletes("Site 10")?;
        pc.deletes("Site 11")?;
        let time = pc.until("it", || Ok(phone.one("Site 11").is_err()))?;
        pc.until("the other", || Ok(pc.id("Site 10").is_err()))?;
        ensure!(
            phone
                .all()?
                .iter()
                .any(|one| one.title == "Site 11" && one.is_archived),
            "not in the archive"
        );
        Ok(format!(
            "after {time} s, in the archive there and in Deleted here"
        ))
    });
    day.tries("a day without it", |_, phone, pc| {
        phone.is_gone(true)?;
        phone.login("On the way", "https://way.example", "sam", "on the way")?;
        pc.keeps(NewEntry::login(
            "Alone",
            "https://alone.example",
            "sam",
            "alone".into(),
        ))?;
        pc.types("Site 20", "typed alone")?;
        pc.deletes("Site 21")?;
        pc.wish(Wish::Look)?;
        pc.until("trouble", || Ok(matches!(pc.state()?.now, Now::Trouble(_))))?;
        let state = pc.state()?;
        ensure!(state.waits == 3, "{} wait", state.waits);
        phone.is_gone(false)?;
        pc.looks()?;
        ensure!(phone.one("Site 20")?.password == "typed alone", "not there");
        phone.one("Alone")?;
        pc.id("On the way")?;
        ensure!(phone.one("Site 21").is_err(), "still there");
        Ok(format!(
            "{:?} with 3 changes, and all of it arrives",
            state.now
        ))
    });
    day.tries(
        "the screen locks in the middle of a look",
        |_, phone, pc| {
            for at in 30..34 {
                phone.sets_password(&format!("Site {at}"), "after the lock")?;
            }
            pc.wish(Wish::Look)?;
            std::thread::sleep(Duration::from_millis(30));
            pc.service.lock();
            pc.signs_in();
            let asked = phone.asked();
            pc.until("all", || {
                Ok(pc.state()?.now == Now::Same && pc.password("Site 33")? == "after the lock")
            })?;
            Ok(format!(
                "goes on after it, with {} questions of the app",
                phone.asked() - asked
            ))
        },
    );
    day.tries(
        "the app of 1Password locks in the middle of a look",
        |_, phone, pc| {
            let Phone::App(app) = phone else {
                return Ok("there is no app this way".into());
            };
            pc.is_same()?;
            let asked = phone.asked();
            for at in 70..73 {
                phone.sets_password(&format!("Site {at}"), "after the app")?;
            }
            app.world().click = Click::No;
            app.world().happens.push(("ItemsGetAll", What::Locks));
            pc.wish(Wish::Look)?;
            pc.until("it says so", || {
                Ok(matches!(pc.state()?.now, Now::Trouble(_)))
            })?;
            let now = pc.state()?.now;
            // Nobody is asked again until they want something.
            std::thread::sleep(Duration::from_secs(6));
            ensure!(
                phone.asked() == asked + 1,
                "it has asked {} times",
                phone.asked() - asked
            );
            app.world().click = Click::Yes;
            pc.looks()?;
            ensure!(pc.password("Site 72")? == "after the app", "it isn't here");
            ensure!(
                phone.asked() == asked + 2,
                "{} questions",
                phone.asked() - asked
            );
            Ok(format!(
                "{now:?}, nobody is asked again, and a click brings the rest"
            ))
        },
    );
    let second = control.with_file_name("laptop");
    day.tries("the second computer", |_, phone, pc| {
        let mut there = Files::default();
        let words = || Secret::new(format!("{}art", "abandon ".repeat(23)));
        let typed = |computer: &Computer| {
            let done = computer.asks(Role::Window, Request::Words { words: words() });
            done.map(drop).map_err(|why| anyhow::anyhow!("{why}"))
        };
        typed(pc)?;
        pc.carries(&mut there)?;
        let laptop = Computer::starts("laptop", &second, &place, &guards)?;
        laptop.signs_in();
        laptop.carries(&mut there)?;
        typed(&laptop)?;
        laptop.carries(&mut there)?;
        ensure!(
            laptop.rows().len() == pc.rows().len(),
            "{} there",
            laptop.rows().len()
        );
        laptop.types("Site 50", "from the laptop")?;
        laptop.carries(&mut there)?;
        pc.carries(&mut there)?;
        // The laptop would do it itself in the first ten minutes, if it had 1Password.
        let items = phone.all()?.len();
        pc.looks()?;
        ensure!(phone.all()?.len() == items, "something is there twice");
        ensure!(pc.password("Site 50")? == "from the laptop", "not here");
        let arrived = phone.one("Site 50")?.password == "from the laptop";
        Ok(format!(
            "{} entries on both, at 1Password at once: {arrived}",
            pc.rows().len()
        ))
    });
    day.tries("off, and on again", |_, phone, pc| {
        let (here, there) = (pc.rows().len(), phone.all()?.len());
        let sign_in = pc.state()?;
        pc.wish(Wish::SignOut)?;
        pc.until("off", || Ok(pc.state()?.now == Now::Off))?;
        pc.types("Site 60", "while it was off")?;
        phone.sets_password("Site 61", "while it was off")?;
        let way = match sign_in.app {
            Some(app) => doma_keys::one_password::SignIn {
                app: Some(app),
                ..Default::default()
            },
            None => doma_keys::one_password::SignIn {
                address: sign_in.address,
                email: sign_in.email,
                secret_key: "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA".into(),
                password: PASSWORD.into(),
                ..Default::default()
            },
        };
        pc.wish(Wish::SignIn {
            sign_in: way,
            keeps: true,
        })?;
        pc.until("first", || Ok(matches!(pc.state()?.now, Now::First(_))))?;
        let Now::First(first) = pc.state()?.now else {
            bail!("no numbers")
        };
        pc.wish(Wish::Begin)?;
        pc.is_same()?;
        ensure!(
            pc.rows().len() == here,
            "{} entries, {here} before",
            pc.rows().len()
        );
        ensure!(
            phone.all()?.len() == there,
            "{} items, {there} before",
            phone.all()?.len()
        );
        let own = (phone.one("Site 60")?.password, pc.password("Site 61")?);
        Ok(format!("nothing twice. {first:?}. {own:?}"))
    });
    if let Phone::App(app) = &day.phone {
        println!("      1Password has asked {} times.", app.world().asked);
    }
    super::done(day.failed)
}
