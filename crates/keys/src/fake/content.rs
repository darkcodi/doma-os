//! What the approved pictures show: 17 items of somebody called Sam, who lets Claude Code and Codex work. No value in here opens anything.

use super::Item;
use crate::entry::field::*;
use crate::{Kind, NewEntry, Passkey, Row, Secret, Server, Use, Used};
use doma_guard::{Answer, By, Entry, Grant, Kind as Of};
use jiff::Timestamp;

/// Today in the pictures, 30 December 2026, 14:05 in UTC.
pub fn now() -> Timestamp {
    at(30, 14, 5)
}

fn at(day: u8, hour: u8, minute: u8) -> Timestamp {
    let text = format!("2026-12-{day:02}T{hour:02}:{minute:02}:00Z");
    text.parse().expect("it is a time")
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

/// The entries, with their last use, in the order of the picture.
pub(super) fn items() -> Vec<Item> {
    let (name, key) = passkey("github.com");
    let github = login("GitHub", "github.com", "made-up horse 12")
        .with_secret(
            CODE,
            Secret::new("otpauth://totp/GitHub:sam?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"),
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
    if let Some(old) = items.last_mut() {
        old.deleted = Some(at(24, 10, 0));
    }
    items
}

/// The same as a list, as [`crate::Request::Rows`] has it.
pub fn rows(_now: &Timestamp) -> Vec<Row> {
    items().iter().map(Item::row).collect()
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
pub fn log() -> Vec<Entry> {
    let rows = rows(&now());
    let row = |title: &str, kind: Kind| {
        rows.iter()
            .find(|row| row.title == title && row.kind == kind)
    };
    let server = |name: &str| Server {
        name: name.into(),
        is_proven: true,
    };
    let claude = |rest: &str| by("Claude Code", "shop", &format!("claude › bash › {rest}"));
    let codex = by("Codex", "weather-bot", "codex › bash › gh");
    let firefox = by("Firefox", "", "firefox");
    let script = by("A build script", "parser", "cargo › build script of parser");
    let push = Use::Push {
        server: server("github.com"),
        repository: "sam/shop".into(),
        to: vec!["main".into()],
        commits: Some(3),
        is_forced: false,
    };
    let list = Use::GitHub {
        command: "gh pr list".into(),
        only_reads: true,
        deletes: None,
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
        server: "github.com".into(),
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

/// **Allowed now** at [`now`], for [`doma_guard::fake::Fake::has_allowed`].
pub fn allowed() -> Vec<Grant> {
    let lines = log().into_iter();
    let running = lines.filter(|line| line.until.is_some_and(|until| until > now()));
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
        })
        .collect()
}
