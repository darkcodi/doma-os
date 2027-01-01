//! What the approved pictures show: 17 items of somebody called Sam, who lets Claude Code and Codex work. No value in here opens anything.

use super::Item;
use crate::entry::field::*;
use crate::{Kind, NewEntry, Passkey, Row, Secret, Server, Use, Used};
use doma_guard::{Answer, By, Entry, Grant, Kind as Of};
use jiff::Timestamp;

/// The 24 words of the made-up one, those of the well-known example. They only open what [`super::Fake::finds`].
pub fn words() -> String {
    "abandon ".repeat(23) + "art"
}

/// Today in the pictures, 30 December 2026, 14:05:12 in UTC. The one-time code of GitHub is 492 031 then, for 18 seconds more.
pub fn now() -> Timestamp {
    in_the_picture(30, 14, 5) + jiff::SignedDuration::from_secs(12)
}

fn in_the_picture(day: u8, hour: u8, minute: u8) -> Timestamp {
    let text = format!("2026-12-{day:02}T{hour:02}:{minute:02}:00Z");
    text.parse().expect("it is a time")
}

/// What was at this time in the pictures, as if `now` was the moment that they show. So a virtual screen says **Today**, too.
fn since(now: &Timestamp) -> impl Fn(u8, u8, u8) -> Timestamp {
    let later = now.duration_since(self::now());
    move |day, hour, minute| in_the_picture(day, hour, minute) + later
}

fn day(text: &str) -> Timestamp {
    format!("{text}T09:00:00Z").parse().expect("it is a day")
}

fn number(place: usize) -> String {
    format!("{:032x}", 0xd0_3a00 + place)
}

/// The line of a public key, which belongs to no private one.
fn public(place: u8) -> String {
    use base64::Engine;
    let mut bytes = vec![0, 0, 0, 11];
    bytes.extend(b"ssh-ed25519");
    bytes.extend([0, 0, 0, 32]);
    bytes.extend([place; 32]);
    let text = base64::prelude::BASE64_STANDARD.encode(bytes);
    format!("ssh-ed25519 {text}")
}

fn made_up(what: &str) -> Secret {
    Secret::new(format!("made-up {what}"))
}

fn login(title: &str, site: &str, password: &str) -> NewEntry {
    let site = format!("https://{site}");
    NewEntry::login(title, &site, "sam", Secret::new(password))
}

fn ssh(title: &str, server: &str, place: u8) -> NewEntry {
    NewEntry::ssh_key(title, made_up("private key"))
        .with(WEBSITE, server)
        .with(PUBLIC_KEY, &public(place))
}

fn project(title: &str, names: &[&str]) -> NewEntry {
    let values = names
        .iter()
        .map(|name| ((*name).to_owned(), made_up(&format!("{title} {name}"))));
    NewEntry::project(title, &format!("/home/sam/Projects/{title}"), values)
        .with(FROM, &format!("project:/home/sam/Projects/{title}/.env"))
}

fn passkey(site: &str) -> (String, String) {
    let passkey = Passkey {
        site: site.into(),
        user: "c2Ft".into(),
        name: "sam".into(),
        key: made_up("passkey"),
        made: day("2026-11-12"),
    };
    let text = serde_json::to_string(&passkey).expect("it has only text");
    (format!("{PASSKEY}bWFkZS11cA"), text)
}

/// A password that an app has saved.
fn app(app: &str, title: &str, attributes: &str) -> NewEntry {
    NewEntry::new(Kind::App, title)
        .with(APP, app)
        .with(ATTRIBUTES, attributes)
        .with_secret(SAVED, made_up(&format!("password of {app}")))
}

/// The logins and the passkey of `docs/images/security-options/firefox-fill.png`, for the list at a field. They aren't among the 17.
pub fn for_firefox() -> Vec<NewEntry> {
    let (name, key) = passkey("shop.example");
    let login =
        |user: &str| NewEntry::login("shop.example", "https://shop.example", user, made_up(user));
    vec![
        login("sam@example.org").with_secret(&name, Secret::new(key)),
        login("sam-bot"),
    ]
}

/// The entries, with their last use, in the order of the picture, and then the passwords of three apps.
pub(super) fn items(now: &Timestamp) -> Vec<Item> {
    let at = since(now);
    let (name, key) = passkey("github.com");
    let github = login("GitHub", "github.com", "made-up horse 12")
        .with_secret(
            CODE,
            Secret::new("otpauth://totp/GitHub:sam?secret=JBSWY3DPEHP3PNGA&issuer=GitHub"),
        )
        .with_secret(&name, Secret::new(key));
    let token = |title: &str, from: &str, server: &str| {
        NewEntry::token(title, from, server, made_up(&format!("{title} token")))
    };
    let shop = [
        "DATABASE_URL",
        "STRIPE_KEY",
        "SESSION_SECRET",
        "SMTP_PASSWORD",
        "S3_KEY",
        "S3_SECRET",
    ];
    let list = [
        (
            ssh("PC", "github.com", 1).with(SIGNS, "yes"),
            Some((at(30, 14, 2), "Claude Code in shop")),
        ),
        (
            token("gh", "gh:github.com", "api.github.com"),
            Some((at(30, 13, 40), "Codex in weather-bot")),
        ),
        (
            project("shop", &shop),
            Some((at(30, 11, 31), "cargo in shop")),
        ),
        (
            login("npm", "npmjs.com", "made-up battery"),
            Some((at(30, 10, 52), "Firefox")),
        ),
        (
            ssh("Server", "10.0.0.4", 2).with(USER, "sam"),
            Some((at(30, 9, 48), "Terminal")),
        ),
        (github, Some((at(30, 8, 55), "Firefox"))),
        (
            NewEntry::note("Wi-Fi at home", made_up("name and password")),
            Some((at(29, 17, 30), "You")),
        ),
        (
            token("Claude API", "env:ANTHROPIC_API_KEY", "api.anthropic.com"),
            Some((at(29, 16, 5), "weather-bot")),
        ),
        (
            login("Hetzner", "hetzner.com", "made-up staple"),
            Some((at(27, 19, 12), "Firefox")),
        ),
        (
            project("weather-bot", &["WEATHER_KEY", "BOT_TOKEN", "CHAT_ID"]),
            Some((at(27, 15, 3), "Codex in weather-bot")),
        ),
        (
            login("Mozilla add-ons", "addons.mozilla.org", "made-up correct"),
            Some((at(22, 11, 0), "Firefox")),
        ),
        (
            token("crates.io", "cargo:crates-io", "crates.io").with(ENDS, "2027-01-11"),
            Some((at(20, 18, 44), "cargo in parser")),
        ),
        // The same password as npm has.
        (
            login("Library", "library.example", "made-up battery"),
            Some((at(18, 20, 10), "Firefox")),
        ),
        (
            login("Bank", "bank.example", "made-up vault door"),
            Some((at(15, 8, 2), "Firefox")),
        ),
        (ssh("Laptop", "github.com", 3), None),
        (
            token("npm", "npm:registry.npmjs.org", "registry.npmjs.org"),
            None,
        ),
        (
            NewEntry::note("GitHub recovery codes", made_up("codes")),
            None,
        ),
        // Deleted, so nobody counts it.
        (login("Old forum", "forum.example", "sam123"), None),
        (
            app(
                "chromium",
                "Chromium Safe Storage",
                "{\"application\":\"chromium\"}",
            ),
            Some((at(30, 9, 1), "chromium")),
        ),
        (
            app(
                "org.signal.signal",
                "Signal Safe Storage",
                "{\"application\":\"Signal\"}",
            ),
            Some((at(30, 9, 0), "Signal")),
        ),
        (
            app(
                "doma-mail",
                "sam@example.org",
                "{\"application\":\"doma-mail\",\"account\":\"sam@example.org\"}",
            ),
            Some((at(30, 13, 58), "Mail")),
        ),
    ];
    let mut items: Vec<Item> = list
        .into_iter()
        .enumerate()
        .map(|(place, (entry, used))| {
            let mut item = Item::new(&number(place), entry, day("2024-05-03"), "pc");
            item.used = used.map(|(at, by)| Used { at, by: by.into() });
            item
        })
        .collect();
    let github = &mut items[5];
    github.set(
        PASSWORD,
        Some(made_up("password, 16")),
        day("2026-11-12"),
        "laptop",
    );
    if let Some(passkey) = github.fields.get_mut(&name) {
        passkey[0].0 = day("2026-11-12");
    }
    items[17].deleted = Some(at(24, 10, 0));
    items
}

/// The same as a list, as [`crate::Request::Rows`] has it.
pub fn rows(now: &Timestamp) -> Vec<Row> {
    let items = items(now);
    let items = items.iter().filter(|item| item.kind != Kind::App);
    items.map(Item::row).collect()
}

fn by(name: &str, place: &str, line: &str) -> By {
    By {
        name: name.into(),
        place: place.into(),
        line: line.into(),
        is_owner: false,
    }
}

/// The log of the picture, the newest first, for [`doma_guard::fake::Fake::has_logged`].
pub fn log(now: &Timestamp) -> Vec<Entry> {
    let at = since(now);
    let rows = rows(now);
    let row = |title: &str, kind: Kind| {
        rows.iter()
            .find(|row| row.title == title && row.kind == kind)
    };
    let server = |name: &str| Server::proven(name, &format!("SHA256:made-up-{name}"));
    let claude = |rest: &str| by("Claude Code", "shop", &format!("claude › bash › {rest}"));
    let codex = by("Codex", "weather-bot", "codex › bash › gh");
    let firefox = by("Firefox", "", "firefox");
    let script = by("A build script", "parser", "cargo › build script of parser");
    let push = Use::Push {
        server: server("github.com"),
        user: "git".into(),
        repository: "sam/shop".into(),
        to: vec!["main".into()],
        commits: Some(3),
        is_forced: false,
    };
    let list = Use::GitHub {
        command: "gh pr list".into(),
        does: crate::github::Does::Reads,
    };
    let start = Use::Start {
        command: "cargo run".into(),
        values: rows
            .iter()
            .find(|row| row.title == "shop")
            .map(|row| row.values.clone())
            .unwrap_or_default(),
    };
    let sign_in = Use::SignIn {
        server: server("10.0.0.4"),
        user: "sam".into(),
        command: String::new(),
    };
    let sign = Use::Sign {
        what: "commit".into(),
        title: "Fix the tray".into(),
        author: "Sam".into(),
        server: Some(("git".into(), server("github.com"))),
    };
    let fill = Use::Fill {
        site: "npmjs.com".into(),
    };
    let passkey = Use::Passkey {
        site: "github.com".into(),
    };
    let read = Use::Read {
        server: "crates.io".into(),
    };
    let line = |what: &Use, title: &str, kind: Kind, by: By, when: Timestamp, answer: Answer| {
        let mut line = what.line(row(title, kind), &by, answer);
        line.at = when;
        line.folder = match by.place.as_str() {
            "" => String::new(),
            place => format!("~/Projects/{place}"),
        };
        if answer == Answer::Until {
            let hours = jiff::SignedDuration::from_mins(i64::from(crate::MINUTES));
            line.until = Some(when + hours);
        }
        line
    };
    vec![
        line(
            &push,
            "PC",
            Kind::SshKey,
            claude("git › ssh"),
            at(30, 14, 2),
            Answer::Once,
        ),
        line(
            &list,
            "gh",
            Kind::Token,
            codex,
            at(30, 13, 40),
            Answer::Until,
        ),
        line(
            &start,
            "shop",
            Kind::Project,
            by("cargo", "shop", "bash › doma"),
            at(30, 11, 31),
            Answer::Until,
        ),
        line(
            &fill,
            "npm",
            Kind::Login,
            firefox.clone(),
            at(30, 10, 52),
            Answer::Click,
        ),
        line(
            &read,
            "crates.io",
            Kind::Token,
            script,
            at(30, 10, 15),
            Answer::NotAllowed,
        ),
        line(
            &sign_in,
            "Server",
            Kind::SshKey,
            by("Terminal", "", "bash › ssh"),
            at(30, 9, 48),
            Answer::Until,
        ),
        line(
            &sign,
            "PC",
            Kind::SshKey,
            claude("git › ssh-keygen"),
            at(30, 9, 20),
            Answer::Once,
        ),
        line(
            &passkey,
            "GitHub",
            Kind::Login,
            firefox,
            at(30, 8, 55),
            Answer::Click,
        ),
    ]
}

/// What was in the log before [`log`], the newest first. Both together are the 214 uses of the picture, 3 of them not allowed.
pub fn log_before(now: &Timestamp) -> Vec<Entry> {
    let today = log(now);
    let day = |ago: i64| {
        let earlier = jiff::SignedDuration::from_hours(24 * ago);
        let lines = today
            .iter()
            .filter(move |line| line.answer.is_yes() || [3, 11].contains(&ago));
        lines.map(move |line| Entry {
            at: line.at - earlier,
            until: line.until.map(|until| until - earlier),
            ..line.clone()
        })
    };
    (1..).flat_map(day).take(206).collect()
}

/// **Allowed now**, for [`doma_guard::fake::Fake::has_allowed`].
pub fn allowed(now: &Timestamp) -> Vec<Grant> {
    let lines = log(now).into_iter();
    let running = lines.filter(|line| line.until.is_some_and(|until| until > *now));
    let running = running.filter(|line| line.by.name != "Terminal");
    running
        .enumerate()
        .map(|(place, line)| Grant {
            id: place as u64 + 1,
            kind: Of::Key,
            item: line.item,
            wants: match line.used.as_str() {
                "gh" => "use GitHub".into(),
                used => format!("start with the values of {used}"),
            },
            by: line.by,
            pid: 4000 + place as i32,
            since: line.at,
            until: line.until.unwrap_or_default(),
            private: line.private,
            ..Grant::default()
        })
        .collect()
}
