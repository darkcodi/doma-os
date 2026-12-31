//! Shows the whole way once, with real clicks on a virtual screen: page, add-on, messenger, service, the list on the desktop, and back.
//!
//! It is the Firefox that everybody gets, and `loader/loader.js` brings the add-on, as in Doma. Everything else is real, too, but for the keys
//! themselves: they are the made-up ones of `doma_keys::fake`.
//!
//! ```sh
//! services/keys-firefox/examples/try.sh TARGET STAGE           # On a virtual screen
//! services/keys-firefox/examples/room/room.sh TARGET STAGE     # The same in a real room. A third word is another app, which gets nothing
//! ```
//!
//! - `try inside FIREFOX CONTROL [driven]`: the website and Firefox, where `/etc/firefox` has the policy and the add-on.
//! - `try check CONTROL [OUT]`: the made-up service, and the hands of whoever uses it. Pictures go into the folder OUT.

mod one_password;
mod page;
mod passkeys;
mod site;
mod starts;

use anyhow::{Context, Result, bail, ensure};
use doma_keys::door::{self, Peer};
use doma_keys::fake::{Fake, content};
use doma_keys::{Asker, Core, field};
use page::Page;
use serde_json::{Value, json};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::{env, fs};

/// The folder of this package. A build server compiles it at another place, so `HERE` can name it.
fn here() -> PathBuf {
    let named = env::var_os("HERE").map(PathBuf::from);
    named.unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into())
}

fn main() -> ExitCode {
    // `Op` starts this program under that name.
    if env::args().next().is_some_and(|own| own.ends_with("/op")) {
        return doma_one_password::fake::main();
    }
    match begins() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why:#}");
            ExitCode::FAILURE
        }
    }
}

fn begins() -> Result<()> {
    doma_log::start("warn");
    let words: Vec<String> = env::args().skip(1).collect();
    match &words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["inside", firefox, control, rest @ ..] => {
            inside(firefox, Path::new(control), rest == ["driven"])
        }
        ["check", control, rest @ ..] => check(Path::new(control), rest.first().copied()),
        _ => bail!("try inside FIREFOX CONTROL, or try check CONTROL [OUT]"),
    }
}

/// Nothing goes to the internet from here, and no page comes in between.
const PREFERENCES: &str = r#"
user_pref("network.proxy.type", 1);
user_pref("network.proxy.http", "127.0.0.1");
user_pref("network.proxy.http_port", 9);
user_pref("network.proxy.ssl", "127.0.0.1");
user_pref("network.proxy.ssl_port", 9);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.sessionstore.resume_from_crash", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.policy.firstRunURL", "");
user_pref("termsofuse.bypassNotification", true);
user_pref("marionette.port", 0);
"#;

const PRETENDS: &str = r#"
user_pref("security.webauth.webauthn_enable_softtoken", true);
user_pref("security.webauth.webauthn_enable_usbtoken", false);
"#;

/// For more than one start: the tabs come back, also after a crash, and nobody asks before the end.
/// For its small pictures of pages, Firefox loads them once more where nobody sees them, and this trial would take that one for the real one.
const STARTS: &str = r#"
user_pref("browser.startup.page", 3);
user_pref("browser.sessionstore.resume_from_crash", true);
user_pref("browser.warnOnQuitShortcut", false);
user_pref("browser.pagethumbnails.capturing_disabled", true);
"#;

/// The name is that of this computer, and the usual port is one that everybody may open.
const SHOP: &str = r#"
user_pref("network.dns.localDomains", "shop.example");
user_pref("network.proxy.no_proxies_on", "shop.example");
user_pref("network.socket.forcePort", "443=8443");
"#;

fn inside(firefox: &str, control: &Path, is_driven: bool) -> Result<()> {
    let own = control.parent().context("no folder")?.to_owned();
    fs::create_dir_all(own.join("profile"))?;
    let port = site::start()?;
    let mut address = format!("http://localhost:{port}");
    let mut preferences = PREFERENCES.to_owned();
    let mut tunnel = None;
    // `stunnel` and a file with a key and a certificate.
    if let Ok(shop) = env::var("SHOP") {
        let (program, key) = shop.split_once(' ').context("SHOP has two words")?;
        let how = own.join("stunnel.conf");
        let text = format!(
            "foreground = yes\npid =\n[shop]\naccept = 127.0.0.1:8443\nconnect = 127.0.0.1:{port}\ncert = {key}\n"
        );
        fs::write(&how, text)?;
        let log = fs::File::create(own.join("stunnel.log"))?;
        tunnel = Some(
            Command::new(program)
                .arg(&how)
                .stderr(log.try_clone()?)
                .stdout(log)
                .spawn()?,
        );
        preferences += SHOP;
        address = "https://shop.example".into();
    }
    // Then it can pretend to have a security key, see `passkeys::without`.
    if is_driven {
        preferences += PRETENDS;
    }
    let starts = env::var_os("ONLY").is_some_and(|only| only == "starts");
    if starts {
        preferences += STARTS;
    }
    fs::write(own.join("profile/user.js"), preferences)?;
    // As `doma-firefox-look` does it.
    fs::create_dir_all(own.join("profile/chrome"))?;
    for sheet in ["userChrome.css", "userContent.css"] {
        let to = own.join("profile/chrome").join(sheet);
        let _ = std::os::unix::fs::symlink(Path::new("/etc/firefox/doma").join(sheet), to);
    }
    let control = control.to_owned();
    std::thread::spawn(move || site::control(&control));
    let first = if starts { "early" } else { "login" };
    let mut address = Some(format!("{address}/{first}"));
    loop {
        let mut command = Command::new(firefox);
        if is_driven {
            command.arg("--marionette");
        }
        command.args(["--new-instance", "--profile"]);
        command.arg(own.join("profile")).args(address.take());
        let log = fs::File::create(own.join("firefox.log"))?;
        let mut runs = command
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?;
        fs::write(own.join("firefox.pid"), runs.id().to_string())?;
        println!("Firefox ended with {}.", runs.wait()?);
        if !starts {
            break;
        }
        // `starts.rs` says when, and `try.sh` ends all of it.
        let again = own.join("again");
        while !again.exists() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        address = Some(fs::read_to_string(&again)?).filter(|address| !address.is_empty());
        fs::remove_file(again)?;
    }
    if let Some(mut tunnel) = tunnel {
        tunnel.kill()?;
        tunnel.wait()?;
    }
    Ok(())
}

/// Whoever is at the socket, as the guard finds out. In a real system, root compares the files.
fn who(process: Arc<std::os::fd::OwnedFd>) -> Option<Asker> {
    let reader = doma_who::Reader::default();
    let chain = reader.of_pidfd(process.as_fd())?;
    let unit = reader.unit(chain.first().pid);
    let mut who = doma_guard::Who::of(&chain, unit);
    // Nobody but root can look into the messenger, or into a room. Then only the first letters of a name are there.
    let long = ["doma-keys-firefox"];
    for program in &mut who.programs {
        let name = long
            .iter()
            .find(|long| program.name.len() == 15 && long.starts_with(&program.name));
        if let Some(name) = name.filter(|_| program.file.is_empty()) {
            program.name = (*name).into();
        }
    }
    println!("      asked by {}", who.by.line);
    Some(Asker::of(who, Some(process)))
}

/// With what the approved picture has, and more for the other pages.
fn keys(site: &str) -> Result<Fake> {
    use doma_keys::NewEntry;
    let keys = Fake::new();
    for mut entry in content::for_firefox() {
        // The made-up site is on this computer.
        entry = entry.with(field::WEBSITE, site);
        keys.add(entry);
    }
    keys.add(NewEntry::login(
        "Bank",
        "https://bank.example",
        "sam",
        "tell-nobody-1".into(),
    ));
    keys.finds_with(who);
    let folder = door::folder().context("no folder for the sockets")?;
    fs::create_dir_all(folder.join("firefox"))?;
    let firefox = std::os::unix::net::UnixListener::bind(folder.join("firefox/socket"))?;
    let core = Arc::new(keys.clone());
    std::thread::spawn(move || doma_keys_service::firefox::serve(firefox, core));
    // The desktop hears of it by this socket, so it is the last one.
    keys.serve_by_name(&folder.join("owner"))?;
    if env::var_os("WITHOUT").is_some() {
        fs::remove_file(folder.join("firefox/socket"))?;
    }
    Ok(keys)
}

struct Trial {
    page: Page,
    keys: Fake,
    failed: usize,
    out: Option<PathBuf>,
}

impl Trial {
    fn tries(&mut self, name: &str, does: impl FnOnce(&mut Page, &Fake) -> Result<Value>) {
        match does(&mut self.page, &self.keys) {
            Ok(value) => println!("ok    {name}: {value}"),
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
            if let Err(why) = self.page.picture(&to.to_string_lossy()) {
                println!("There is no picture {name}: {why}");
            }
        }
    }
}

fn password(keys: &Fake, title: &str) -> Option<String> {
    let row = keys.rows().into_iter().find(|row| row.title == title)?;
    let value = keys.value(&row.id, field::PASSWORD)?;
    Some(value.reveal().to_owned())
}

fn check(control: &Path, out: Option<&str>) -> Result<()> {
    if let Some(out) = out {
        fs::create_dir_all(out)?;
    }
    if let Ok(way @ ("app" | "op")) = env::var("ONLY").as_deref() {
        return one_password::plays(control, out, way);
    }
    let page = Page::connect(control, out)?;
    let keys = keys(page.site())?;
    let mut trial = Trial {
        page,
        keys,
        failed: 0,
        out: out.map(Into::into),
    };
    if env::var_os("DRIVEN").is_some() {
        trial.tries("a Firefox under control gets nothing", |page, keys| {
            page.click("user")?;
            page.has_no_list()?;
            ensure!(keys.offered().is_empty(), "it asked for a list");
            Ok(json!("no list"))
        });
        let own = control.parent().context("no folder")?;
        passkeys::without(&mut trial, &own.join("profile"));
        return done(trial.failed);
    }
    if env::var_os("OTHER").is_some() {
        trial.tries(
            "a room of another app has no way to the keys",
            |page, keys| {
                page.eventually("the desktop has found Doma Keys", |_| Ok(keys.has_desk()))?;
                page.click("user")?;
                page.has_no_list()?;
                ensure!(keys.offered().is_empty(), "it asked for a list");
                Ok(json!("no list"))
            },
        );
        return done(trial.failed);
    }
    if env::var_os("ONLY").is_some_and(|only| only == "passkeys") {
        passkeys::tries(&mut trial);
        return done(trial.failed);
    }
    if env::var_os("ONLY").is_some_and(|only| only == "starts") {
        starts::plays(&mut trial, control.parent().context("no folder")?);
        return done(trial.failed);
    }
    trial.tries("a click in the field", |page, keys| {
        page.eventually("the desktop has found Doma Keys", |_| Ok(keys.has_desk()))?;
        // A script of the page is nobody.
        page.script("user.click(); user.focus()")?;
        page.has_no_list()?;
        page.click("user")?;
        let rows = page.list()?;
        ensure!(rows[..2] == ["sam@example.org", "sam-bot"], "{rows:?}");
        ensure!(
            keys.revealed().is_empty(),
            "something left before the click"
        );
        Ok(json!(rows))
    });
    trial.picture("list");
    if let Some(out) = &trial.out {
        let to = out.join("firefox-fill.png");
        trial.page.picture_of_firefox(&to.to_string_lossy())?;
    }
    first(&trial)?;
    trial.tries("a click in the list", |page, _| {
        page.choose(0)?;
        page.until(
            "password.value === 'made-up sam@example.org' && user.value === 'sam@example.org'",
        )?;
        let trap = page.script("return document.querySelector('[name=trap]').value")?;
        ensure!(trap == json!(""), "the hidden field has {trap}");
        Ok(json!("both fields, and not the hidden one"))
    });
    trial.tries("a field that somebody has to scroll to", |page, _| {
        page.go("login")?;
        page.script("far.hidden = false; password.closest('p').before(far)")?;
        page.click("user")?;
        page.choose_name("sam-bot")?;
        page.until("password.value === 'made-up sam-bot'")?;
        page.script("return scrollY > 1000")
    });
    trial.tries("arrows and Enter", |page, _| {
        page.go("login")?;
        page.click("user")?;
        let rows = page.list()?;
        page.press("Down")?;
        page.press("Return")?;
        page.until(&format!("password.value === 'made-up {}'", rows[1]))?;
        page.script("return location.pathname")
    });
    trial.tries(
        "Arrow Down opens it, and typing goes on in the field",
        |page, _| {
            page.go("login")?;
            page.script("user.focus()")?;
            page.press("Down")?;
            page.list()?;
            page.write("sa")?;
            page.until("user.value === 'sa'")?;
            page.has_no_list()?;
            // Enter belongs to the page again.
            page.press("Return")?;
            page.waits_for_another()?;
            page.script("return location.pathname + location.search")
        },
    );
    trial.tries(
        "Escape keeps it away until the page is loaded again",
        |page, _| {
            page.go("login")?;
            page.click("user")?;
            page.list()?;
            page.press("Escape")?;
            page.has_no_list()?;
            page.click("user")?;
            page.has_no_list()?;
            page.go("login")?;
            page.click("user")?;
            page.list()?;
            // A click beside it.
            page.click("document.querySelector('h1')")?;
            page.has_no_list()?;
            Ok(json!("gone, and back"))
        },
    );
    trial.tries("a search field stays alone", |page, _| {
        page.go("login")?;
        page.click("look")?;
        page.has_no_list()?;
        Ok(json!("no list"))
    });
    trial.tries("two steps, as with React", |page, _| {
        page.go("steps")?;
        page.click("user")?;
        page.choose_name("sam@example.org")?;
        page.until("window.state.user === 'sam@example.org'")?;
        page.click("next")?;
        page.until("window.password")?;
        page.click("password")?;
        page.choose_name("sam@example.org")?;
        page.until("window.state.password === 'made-up sam@example.org'")?;
        page.script("return window.state.user")
    });
    trial.tries("closed shadow roots", |page, _| {
        page.go("shadow")?;
        page.click("window.fields[0]")?;
        page.choose_name("sam@example.org")?;
        page.until("window.fields[1].value === 'made-up sam@example.org'")?;
        page.script("return window.fields[0].value")
    });
    trial.tries("in a frame", |page, _| {
        page.go("frame")?;
        page.until("frames[0]?.document.readyState === 'complete' && frames[0].user")?;
        page.click("frames[0].user")?;
        page.choose_name("sam-bot")?;
        page.until("frames[0].password.value === 'made-up sam-bot'")?;
        page.script("return frames[0].user.value")
    });
    trial.tries("the shortcut", |page, _| {
        page.go("login")?;
        page.script("user.focus()")?;
        page.press("Ctrl+Shift+L")?;
        page.choose_name("sam-bot")?;
        page.until("password.value === 'made-up sam-bot'")?;
        page.script("return user.value")
    });
    trial.tries("a page that goes takes its list along", |page, _| {
        page.go("login")?;
        page.click("user")?;
        page.list()?;
        page.go("done")?;
        page.has_no_list()?;
        Ok(json!("gone"))
    });
    trial.tries(
        "the shortcut on a page of the site without a field",
        |page, _| {
            page.go("done")?;
            page.click("document.querySelector('p')")?;
            page.press("Ctrl+Shift+L")?;
            let rows = page.list()?;
            ensure!(rows.iter().any(|row| row == "sam-bot"), "{rows:?}");
            page.press("Escape")?;
            page.has_no_list()?;
            Ok(json!(rows))
        },
    );
    let types = |page: &mut Page, user: &str, password: &str| -> Result<()> {
        page.click("user")?;
        page.write(user)?;
        page.press("Tab")?;
        page.write(password)
    };
    let out = trial.out.clone();
    trial.tries(
        "what is new is offered, and saved after a click",
        |page, keys| {
            page.go("login")?;
            types(page, "sam-new", "right-horse-1")?;
            page.press("Return")?;
            page.waits_for_another()?;
            // It fades after a few seconds, so the click comes at once.
            let mut save = None;
            page.eventually("a balloon", |page| {
                save = page.finds_name("Save");
                Ok(save.is_some())
            })?;
            if let Some(out) = &out {
                page.picture(&out.join("balloon.png").to_string_lossy())?;
            }
            page.click_on(&save.context("no button")?.id)?;
            let has = |keys: &Fake| keys.rows().iter().any(|row| row.user == "sam-new");
            page.eventually("it is saved", |_| Ok(has(keys)))?;
            let offer = keys.offered().pop().context("no offer")?;
            ensure!(offer.user == "sam-new", "{offer:?}");
            Ok(json!(offer.site))
        },
    );
    if env::var_os("SHOP").is_some() {
        return done(trial.failed);
    }
    trial.tries("a wrong password isn't offered", |page, keys| {
        let before = keys.offered().len();
        page.go("wrong")?;
        types(page, "sam-wrong", "not-it")?;
        page.press("Return")?;
        page.waits_for_another()?;
        std::thread::sleep(std::time::Duration::from_secs(6));
        let new: Vec<_> = keys.offered().split_off(before);
        let is_balloon = |offer: &doma_keys::firefox::Offer| offer.place.is_balloon();
        ensure!(!new.iter().any(is_balloon), "it was offered");
        Ok(json!("no balloon"))
    });
    trial.tries(
        "a mistyped password that somebody looks at, and then the right one",
        |page, keys| {
            let before = keys.offered().len();
            let balloons = |keys: &Fake| {
                let new = keys.offered().split_off(before);
                new.iter().filter(|offer| offer.place.is_balloon()).count()
            };
            page.go("show")?;
            types(page, "sam-show", "right-hose-2")?;
            page.click("window.show")?;
            page.click("go")?;
            let sent = std::time::Instant::now();
            page.until("said.textContent")?;
            std::thread::sleep(std::time::Duration::from_secs(3));
            ensure!(balloons(keys) == 0, "the wrong one was offered");
            page.click("password")?;
            page.press("Ctrl+A")?;
            page.write("right-horse-2")?;
            page.click("go")?;
            page.until("!window.password")?;
            page.eventually("a balloon", |_| Ok(balloons(keys) == 1))?;
            // The add-on still looks what became of the first one, after 16 seconds for the last time but one.
            let rest = std::time::Duration::from_secs(18).saturating_sub(sent.elapsed());
            std::thread::sleep(rest);
            ensure!(balloons(keys) == 1, "{} balloons", balloons(keys));
            let offer = keys.offered().pop().context("no offer")?;
            ensure!(offer.user == "sam-show", "{offer:?}");
            Ok(json!(offer.site))
        },
    );
    trial.tries(
        "a new password is kept before the page gets it",
        |page, keys| {
            page.go("new")?;
            page.click("password")?;
            let rows = page.list()?;
            let at = rows
                .iter()
                .position(|row| row == "New password...")
                .context("no such row")?;
            page.choose(at)?;
            page.until("password.value && again.value === password.value")?;
            let got = page.script("return password.value")?;
            let mut kept = keys
                .rows()
                .into_iter()
                .filter_map(|row| keys.value(&row.id, field::NEW_PASSWORD));
            ensure!(
                kept.next_back()
                    .is_some_and(|kept| json!(kept.reveal()) == got),
                "it isn't kept"
            );
            Ok(json!(got.as_str().map(str::len)))
        },
    );
    passkeys::tries(&mut trial);
    trial.tries("a code goes into a box for each digit", |page, keys| {
        let new = doma_keys::NewEntry::login("Codes", page.site(), "sam-code", "x".into());
        keys.add(new.with_secret(field::CODE, "JBSWY3DPEHPK3PXP".into()));
        page.go("code")?;
        page.click("window.all[0]")?;
        page.choose_name("Code: sam-code")?;
        page.until("/^[0-9]{6}$/.test(heard) && all.every((box) => box.value.length === 1)")?;
        page.script("return heard === all.map((box) => box.value).join('')")
    });
    trial.tries("a false messenger gets nothing", |_, keys| {
        let before = keys.offered().len();
        // Doma's own program, but nobody's Firefox has started it.
        let messenger = env::var("MESSENGER").context("no MESSENGER")?;
        let message = json!({ "ask": "field", "number": 1, "by-key": true, "page": { "origin": "https://bank.example" },
            "fields": [{ "type": "password", "seen": true }] }).to_string();
        let mut child = Command::new(messenger)
            .args(["keys.json", "keys@doma.os"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        use std::io::{Read, Write};
        let mut to = child.stdin.take().context("no input")?;
        let _ = to.write_all(&[&(message.len() as u32).to_ne_bytes()[..], message.as_bytes()].concat());
        let mut said = Vec::new();
        child.stdout.take().context("no output")?.read_to_end(&mut said)?;
        drop(to);
        child.wait()?;
        // And a program that isn't Doma's at all.
        let socket = door::folder().context("no folder")?.join("firefox/socket");
        let stream = std::os::unix::net::UnixStream::connect(socket)?;
        let _ = Peer::of(&stream);
        let greeted = door::greet_back(&stream, false).is_ok()
            && door::send(&stream, &json!({ "ask": "ready", "number": 1 }), &[]).is_ok()
            && matches!(door::receive::<Value>(&stream, 1 << 20), Ok(Some(_)));
        ensure!(said.is_empty() && !greeted, "it heard {} bytes", said.len());
        ensure!(keys.offered().len() == before, "it got a list");
        Ok(json!("nothing"))
    });
    trial.tries("nobody has seen what belongs to another site", |_, keys| {
        let bank = keys
            .revealed()
            .into_iter()
            .find(|one| one.starts_with("Bank"));
        ensure!(
            bank.is_none() && password(keys, "Bank").is_some(),
            "{bank:?}"
        );
        let secret = format!("{:?}{:?}", keys.logged(), keys.offered()).contains("tell-nobody");
        ensure!(!secret, "a secret is in the log");
        Ok(json!(keys.logged().len()))
    });
    done(trial.failed)
}

/// Everything else is pointless without the first list, and takes minutes.
fn first(trial: &Trial) -> Result<()> {
    ensure!(trial.failed == 0, "not even the first one");
    Ok(())
}

fn done(failed: usize) -> Result<()> {
    ensure!(failed == 0, "{failed} failed");
    println!("Everything went as it should.");
    Ok(())
}
