//! Passkeys: a page makes one and signs in with it, and everything that a page can do wrong.

use crate::Trial;
use crate::page::Page;
use anyhow::{Context, Result, bail, ensure};
use doma_keys::fake::{Fake, asker};
use doma_keys::{Core, Role, Use, field};
use doma_screens::protocol::{Action, Button, Node, Target, Until};
use serde_json::{Value, json};
use std::io::{BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

const YES: &str = "passkey.yes";
const KEY: &str = "passkey.key";

/// The window about a passkey belongs to the part on the desktop.
const WINDOW: &str = "keys-desk";

fn target(id: &str) -> Target {
    Target {
        window: Some(WINDOW.into()),
        id: Some(id.into()),
        ..Target::default()
    }
}

/// Its first line, if it is there.
fn line(page: &mut Page) -> Option<String> {
    fn find(node: &Node) -> Option<String> {
        let own = (node.id == "ask.text").then(|| node.name.clone());
        own.or_else(|| node.children.iter().find_map(find))
    }
    let window = Some(WINDOW.into());
    find(&page.step(Action::Tree { window }).ok()?.tree?)
}

fn click(page: &mut Page, id: &str) -> Result<()> {
    page.step(Action::Click {
        target: target(id),
        button: Default::default(),
        count: None,
        held: Vec::new(),
    })
    .map(drop)
}

/// The first line of the window, once a click counts there.
fn window(page: &mut Page) -> Result<String> {
    page.wait(target(YES), Until::default())?;
    std::thread::sleep(Duration::from_millis(750));
    line(page).context("no first line")
}

fn has_no_window(page: &mut Page) -> Result<()> {
    std::thread::sleep(Duration::from_millis(900));
    match line(page) {
        Some(line) => bail!("there is a window: {line}"),
        None => Ok(()),
    }
}

fn leaves_for(page: &mut Page, address: &str) -> Result<()> {
    page.script(&format!(
        "setTimeout(() => location.href = '{address}', 20)"
    ))?;
    page.waits_for_another()
}

/// What the page has got in the end.
fn got(page: &mut Page) -> Result<Value> {
    page.until("window.got")?;
    page.script("return window.got")
}

fn passkeys(keys: &Fake) -> usize {
    keys.rows().iter().map(|row| row.passkeys.len()).sum()
}

/// The page does this right after a click in it, as with a button of its own. A page that does it by itself gets a window only a few times.
fn after_a_click(page: &mut Page, js: &str) -> Result<()> {
    page.click("document.querySelector('h1')")?;
    page.until("navigator.userActivation.isActive")?;
    page.script(js).map(drop)
}

/// Nobody has clicked in the page for a while.
fn waits_alone(page: &mut Page) -> Result<()> {
    page.until("!navigator.userActivation.isActive")
}

/// The page does this, and somebody clicks that button.
fn clicks(page: &mut Page, does: &str, button: &str) -> Result<(String, Value)> {
    after_a_click(page, &format!("does({does})"))?;
    let line = window(page)?;
    click(page, button)?;
    Ok((line, got(page)?))
}

/// The options that name the one passkey.
fn own(keys: &Fake) -> Result<String> {
    let rows = keys.rows();
    let mut all = rows.iter().flat_map(|row| &row.passkeys);
    let one = all.next().context("no passkey")?;
    let id = format!(
        "Uint8Array.fromBase64('{}', {{ alphabet: 'base64url' }})",
        one.number
    );
    Ok(format!("[{{ type: 'public-key', id: {id} }}]"))
}

pub fn tries(trial: &mut Trial) {
    // The one of the approved picture has no real key.
    for row in trial.keys.rows() {
        for one in &row.passkeys {
            let goes = vec![(format!("{}{}", field::PASSKEY, one.number), None)];
            let what = Use::Change { fields: Vec::new() };
            let _ = trial
                .keys
                .change(&asker(Role::Window), &row.id, goes, &what);
        }
    }
    trial.tries("make a passkey", |page, keys| {
        let secret = "extensions: { prf: { eval: { first: Uint8Array.of(1) } } }";
        // The part on the desktop finds this Doma Keys within a few seconds.
        page.eventually("a window", |page| {
            page.go("passkey")?;
            after_a_click(page, &format!("does(make({{}}, 'sam', {{ {secret} }}))"))?;
            std::thread::sleep(Duration::from_millis(700));
            Ok(line(page).is_some())
        })?;
        let line = window(page)?;
        ensure!(line.starts_with("Make a passkey for "), "{line}");
        ensure!(passkeys(keys) == 0, "it is there before the click");
        Ok(json!(line))
    });
    trial.picture("passkey-make");
    trial.tries("the click for it", |page, keys| {
        click(page, YES)?;
        let made = got(page)?;
        ensure!(
            made["ok"] == json!(true) && made["right"] == json!(true),
            "{made}"
        );
        ensure!(
            made["secrets"]["are"] == json!(true) && passkeys(keys) == 1,
            "{made}"
        );
        Ok(made)
    });
    trial.tries("sign in with it", |page, _| {
        let two =
            "extensions: { prf: { eval: { first: Uint8Array.of(1), second: Uint8Array.of(2) } } }";
        let before = page.script("return window.got.secrets.first")?;
        after_a_click(page, &format!("does(signIn({{ {two} }}))"))?;
        let line = window(page)?;
        ensure!(line.starts_with("Sign in at "), "{line}");
        page.press("Return")?;
        let got = got(page)?;
        ensure!(
            got["ok"] == json!(true) && got["user"] == json!([1, 2, 3]),
            "{got}"
        );
        ensure!(
            got["secrets"]["first"] == before && got["secrets"]["second"] == json!(32),
            "{got}"
        );
        Ok(got)
    });
    trial.tries("by its number, and with options from JSON", |page, keys| {
        let own = own(keys)?;
        let (_, one) = clicks(page, &format!("signIn({{ allowCredentials: {own} }})"), YES)?;
        let (_, two) = clicks(page, "signInFromJson()", YES)?;
        ensure!(
            one["ok"] == json!(true) && two["ok"] == json!(true),
            "{one} {two}"
        );
        Ok(json!("both"))
    });
    trial.tries(
        "options in the objects of a framework, and half a letter",
        |page, keys| {
            page.script("window.wraps = (value) => new Proxy(value, {})")?;
            let own = own(keys)?;
            let odd = format!("signIn({{ onDone() {{}}, allowCredentials: wraps({own}) }})");
            let (_, one) = clicks(page, &odd, YES)?;
            page.script("window.wraps = (value) => value")?;
            // A site that cuts long names in the middle of a picture.
            let (_, two) = clicks(page, r"make({}, 'sam \ud83d')", "passkey.cancel")?;
            ensure!(
                one["ok"] == json!(true) && two == json!(["NotAllowedError", true]),
                "{one} {two}"
            );
            Ok(json!("both"))
        },
    );
    trial.tries("a second copy is refused", |page, keys| {
        let again = format!(
            "make({{}}, 'sam', {{ excludeCredentials: {} }})",
            own(keys)?
        );
        let (line, got) = clicks(page, &again, YES)?;
        ensure!(
            got == json!(["InvalidStateError", true]) && passkeys(keys) == 1,
            "{got}"
        );
        Ok(json!(line))
    });
    trial.tries("the site of somebody else", |page, _| {
        page.script("does((async () => [await fails(make({ id: 'bank.example' })), await fails(signIn({ rpId: 'bank.example' }))])())")?;
        let got = got(page)?;
        let no = json!(["SecurityError", true]);
        ensure!(got == json!([no, no]), "{got}");
        has_no_window(page)?;
        Ok(got)
    });
    trial.tries("a script that asks until somebody gives in", |page, _| {
        let (_, no) = clicks(page, "signIn()", "passkey.cancel")?;
        waits_alone(page)?;
        page.script("does(signIn())")?;
        ensure!(
            got(page)? == no && no == json!(["NotAllowedError", true]),
            "{no}"
        );
        has_no_window(page)?;
        // A click in the page is a question of the one who clicks.
        page.click("again")?;
        window(page)?;
        page.press("Escape")?;
        ensure!(got(page)? == no, "another answer");
        Ok(no)
    });
    trial.tries(
        "a page that asks again before the click is over",
        |page, _| {
            let no = json!(["NotAllowedError", true]);
            after_a_click(page, "does(fails(signIn()).then(() => signIn()))")?;
            window(page)?;
            page.press("Escape")?;
            ensure!(got(page)? == no, "another answer");
            has_no_window(page)?;
            Ok(no)
        },
    );
    trial.tries("a page that begins later with a click from before", |page, _| {
        page.go("passkey")?;
        // The question is there, and its `Promise` has begun with nothing yet.
        let keeps = "const Own = Promise; window.Promise = function (begins) { window.begins = begins; return new Own(() => {}); }; \
                     navigator.credentials.get({ publicKey: { challenge } }); window.Promise = Own";
        after_a_click(page, keeps)?;
        waits_alone(page)?;
        let later = "does(new Promise((done, failed) => begins(done, failed)))";
        page.script(later)?;
        window(page)?;
        page.press("Escape")?;
        let no = json!(["NotAllowedError", true]);
        ensure!(got(page)? == no, "another answer");
        // Nobody has clicked since then.
        page.script(later)?;
        has_no_window(page)?;
        ensure!(got(page)? == no, "another answer");
        Ok(no)
    });
    trial.tries("a page that wanted one without a word", |page, _| {
        page.go("passkey")?;
        page.script("does(quietly())")?;
        let quietly = got(page)?;
        ensure!(quietly == json!(["NotAllowedError", true]), "{quietly}");
        has_no_window(page)?;
        // Nobody has said no, so it can ask.
        page.script("does(signIn())")?;
        let line = window(page)?;
        page.press("Escape")?;
        got(page)?;
        Ok(json!(line))
    });
    trial.tries(
        "a question that is far too long ends no other one",
        |page, _| {
            after_a_click(page, "waits()")?;
            window(page)?;
            page.script("fails(signIn({ challenge: new Uint8Array(2_000_000) }))")?;
            std::thread::sleep(Duration::from_secs(1));
            let line = line(page).context("the window has gone")?;
            page.press("Escape")?;
            let got = got(page)?;
            ensure!(got == json!(["NotAllowedError", true]), "{got}");
            // More brackets than anybody reads.
            page.go("passkey")?;
            page.script("window.deep = 1; for (let at = 0; at < 400; at++) deep = { deep }")?;
            let (_, got) = clicks(page, "signIn({ extensions: { deep } })", YES)?;
            ensure!(got["ok"] == json!(true), "{got}");
            Ok(json!(line))
        },
    );
    trial.tries("a page that stops waiting", |page, _| {
        page.go("passkey")?;
        after_a_click(page, "waits()")?;
        window(page)?;
        page.script("window.stop.abort()")?;
        let one = got(page)?;
        has_no_window(page)?;
        page.script("does(stoppedBefore())")?;
        let two = got(page)?;
        let stopped = json!(["AbortError", true]);
        ensure!(one == stopped && two == stopped, "{one} {two}");
        // Somebody leaves the page.
        after_a_click(page, "waits()")?;
        window(page)?;
        page.go("login")?;
        has_no_window(page)?;
        Ok(one)
    });
    trial.tries("a page that waits for the list at a field", |page, keys| {
        page.go("passkey")?;
        page.script("waits({ mediation: 'conditional' })")?;
        let can = page.script("return PublicKeyCredential.isConditionalMediationAvailable()")?;
        has_no_window(page)?;
        page.click("user")?;
        let rows = page.list()?;
        let at = rows
            .iter()
            .position(|row| row == "Passkey: sam")
            .with_context(|| format!("{rows:?}"))?;
        // Nothing was chosen, and the page goes on waiting.
        page.click("document.querySelector('h1')")?;
        page.has_no_list()?;
        ensure!(
            page.script("return window.got")?.is_null(),
            "it stopped waiting"
        );
        page.click("user")?;
        page.list()?;
        ensure!(can == json!(true) && keys.offered().len() > 1, "{can}");
        Ok(json!([rows, at]))
    });
    trial.picture("passkey-list");
    trial.tries("the click in that list", |page, _| {
        let rows = page.list()?;
        let at = rows
            .iter()
            .position(|row| row == "Passkey: sam")
            .context("no passkey")?;
        page.choose(at)?;
        let got = got(page)?;
        ensure!(got["ok"] == json!(true), "{got}");
        // Nobody waits any more, so the list has no passkey.
        page.script("user.blur()")?;
        page.click("user")?;
        let rows = page.list()?;
        ensure!(
            !rows.iter().any(|row| row.starts_with("Passkey")),
            "{rows:?}"
        );
        page.press("Escape")?;
        Ok(got)
    });
    trial.tries("a frame of another site", |page, keys| {
        let port = page.port();
        let before = keys.offered().len();
        let own = page.script("return `${location.origin}/passkey`")?;
        let own = own.as_str().context("no address")?.to_owned();
        // The same computer by another name is another site.
        leaves_for(page, &format!("http://127.0.0.1:{port}/around?{own}"))?;
        page.until("heard.length")?;
        ensure!(
            page.script("return heard[0]")? == json!(false),
            "the frame was promised a passkey"
        );
        has_no_window(page)?;
        ensure!(keys.offered().len() == before, "it was offered");
        let heard = page.script("return heard")?;
        leaves_for(page, &own)?;
        Ok(heard)
    });
    trial.tries("a security key instead", |page, _| {
        after_a_click(page, "waits()")?;
        window(page)?;
        click(page, KEY)?;
        // Firefox asks for it, and nobody has one here.
        std::thread::sleep(Duration::from_secs(1));
        let got = page.script("return window.got")?;
        ensure!(got.is_null(), "Firefox didn't ask: {got}");
        Ok(json!("Firefox asks"))
    });
    trial.picture("passkey-security-key");
    trial.tries("what a page can ask before", |page, _| {
        page.script("window.stop.abort()")?;
        let all = page.script("const can = await PublicKeyCredential.getClientCapabilities(); return [String(navigator.credentials.get), await PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable(), can.passkeyPlatformAuthenticator, can.conditionalGet]")?;
        let native = all[0].as_str().is_some_and(|text| text.contains("[native code]"));
        ensure!(native && all.as_array().is_some_and(|all| all[1..].iter().all(|one| *one == json!(true))), "{all}");
        Ok(all)
    });
    trial.tries("a page that was opened behind this one", |page, _| {
        page.go("passkey")?;
        let at = page.place("another")?;
        page.step(Action::Click {
            target: Target {
                at: Some(at),
                ..Target::default()
            },
            button: Button::Middle,
            count: None,
            held: Vec::new(),
        })?;
        page.eventually("another tab", |page| {
            let state = page.script("return document.readyState + document.visibilityState")?;
            Ok(state == json!("completehidden"))
        })?;
        page.script("waits({ mediation: 'conditional' })")?;
        std::thread::sleep(Duration::from_millis(500));
        page.press("Ctrl+Tab")?;
        page.until("document.visibilityState === 'visible'")?;
        page.is_drawn()?;
        page.click("user")?;
        let rows = page.list()?;
        ensure!(rows.iter().any(|row| row == "Passkey: sam"), "{rows:?}");
        page.press("Escape")?;
        Ok(json!(rows))
    });
    trial.tries("a page that loads itself again and again", |page, _| {
        let mut opened = 0;
        for _ in 0..5 {
            page.go("passkey")?;
            page.script("does(signIn())")?;
            std::thread::sleep(Duration::from_millis(900));
            opened += usize::from(line(page).is_some());
            page.press("Escape")?;
            got(page)?;
        }
        ensure!((1..=3).contains(&opened), "{opened} windows");
        // Whoever clicks there gets it.
        page.click("again")?;
        window(page)?;
        page.press("Escape")?;
        Ok(json!(opened))
    });
    trial.tries("while it is locked", |page, keys| {
        keys.set_state(doma_keys::State::Locked);
        page.go("passkey")?;
        after_a_click(page, "does(signIn())")?;
        let line = window(page)?;
        click(page, "passkey.cancel")?;
        let got = got(page)?;
        keys.set_state(doma_keys::State::Open);
        ensure!(got == json!(["NotAllowedError", true]), "{got}");
        Ok(json!(line))
    });
}

/// Where Doma Keys gives nothing, or isn't there at all, a security key works as in every Firefox. This one is made up by Firefox itself, which
/// it only does for a program that controls it.
pub fn without(trial: &mut Trial, profile: &Path) {
    let plugged = plug_in(profile);
    trial.tries("a security key without Doma Keys", |page, keys| {
        let _marionette = plugged?;
        let before = passkeys(keys);
        page.go("passkey")?;
        let can = page.script("const can = await PublicKeyCredential.getClientCapabilities(); return [await PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable(), can.passkeyPlatformAuthenticator]")?;
        page.script("does(make({}, 'other'))")?;
        let made = got(page)?;
        page.script("does(signIn({ allowCredentials: [{ type: 'public-key', id: window.id }] }))")?;
        let signed = got(page)?;
        ensure!(made["ok"] == json!(true) && made["ways"] == json!(["usb"]), "{made}");
        ensure!(signed["ok"] == json!(true) && can == json!([false, false]), "{can} {signed}");
        let offered = keys.offered();
        ensure!(offered.is_empty() && passkeys(keys) == before, "Doma Keys was asked: {offered:?}");
        Ok(json!([can, made["ways"], signed["user"]]))
    });
}

/// A key at USB that somebody touches at once. It is there as long as the connection.
fn plug_in(profile: &Path) -> Result<BufReader<TcpStream>> {
    let port = std::fs::read_to_string(profile.join("MarionetteActivePort"))?;
    let port: u16 = port.trim().parse()?;
    let mut stream = BufReader::new(TcpStream::connect(("127.0.0.1", port))?);
    stream
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(20)))?;
    // `LENGTH:JSON`, and it speaks first.
    fn hears(stream: &mut BufReader<TcpStream>) -> Result<Value> {
        let mut length = String::new();
        let mut one = [0];
        while one[0] != b':' {
            stream.read_exact(&mut one)?;
            length.push(one[0] as char);
        }
        let mut text = vec![0; length.trim_end_matches(':').parse()?];
        stream.read_exact(&mut text)?;
        serde_json::from_slice(&text).map_err(Into::into)
    }
    hears(&mut stream)?;
    let key = json!({ "protocol": "ctap2", "transport": "usb", "hasResidentKey": true, "hasUserVerification": true, "isUserConsenting": true,
        "isUserVerified": true });
    for (number, name, with) in [
        (1, "WebDriver:NewSession", json!({})),
        (2, "WebAuthn:AddVirtualAuthenticator", key),
    ] {
        let text = json!([0, number, name, with]).to_string();
        write!(stream.get_mut(), "{}:{text}", text.len())?;
        let answer = hears(&mut stream)?;
        ensure!(answer[2].is_null(), "{name}: {}", answer[2]["message"]);
    }
    Ok(stream)
}
