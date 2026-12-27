//! What is needed to find a fault, as text that can be given to somebody: the right lines, without what is nobody's business.
//!
//! No list of patterns finds everything that is private. So the window shows all of the text before anything is copied, and says
//! what was left out.

use crate::journal::{End, Journal, Limit, Query};
use crate::line::{Kind, Line, harmless};
use jiff::tz::TimeZone;
use std::fmt::Write;
use std::io;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// What never goes along: the word that stands in its place, and how the window calls one and several of them.
const SORTS: &[(&str, &str, &str)] = &[
    ("network", "name of a network", "names of networks"),
    ("address", "address", "addresses"),
    ("device", "address of a device", "addresses of devices"),
    ("number", "serial number", "serial numbers"),
    ("secret", "password or key", "passwords and keys"),
    ("mail", "mail address", "mail addresses"),
    ("link", "link", "links"),
    ("file", "name of a file", "names of files"),
];

/// Words with a secret behind them.
const BEFORE_SECRETS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pwd",
    "psk",
    "secret",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "access_key",
    "authorization",
    "bearer",
    "basic",
    "cookie",
];
/// How a secret itself begins.
const SECRETS: &[&str] = &[
    "ghp_",
    "gho_",
    "github_pat_",
    "glpat-",
    "sk-",
    "tskey-",
    "xoxb-",
    "eyJ",
    "AKIA",
    "AGE-SECRET-KEY-",
];
/// Words with the name of a network in quotes behind them.
const BEFORE_NETWORKS: &[&str] = &["ssid", "connection", "network", "profile"];
/// The ends of names that a computer has at home or in a private network.
const AT_HOME: &[&str] = &[
    ".local",
    ".lan",
    ".home",
    ".internal",
    ".fritz.box",
    ".ts.net",
];
/// Links that say nothing about anybody.
const PUBLIC: &[&str] = &[
    "https://cache.nixos.org",
    doma_profile::OFFICIAL_REPOSITORY,
    "https://www.kernel.org",
];

/// Whose computer it is.
#[derive(Debug, Clone, Default)]
pub struct Person {
    /// The account, and the parts of the full name.
    pub names: Vec<String>,
    pub computer: String,
    /// The names of all networks that this computer knows. `None` if nobody says them.
    pub networks: Option<Vec<String>>,
}

impl Person {
    /// Whoever has started this program.
    pub fn here() -> Person {
        let uid = rustix::process::getuid().as_raw().to_string();
        let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let mut accounts = accounts
            .lines()
            .map(|line| line.split(':').collect::<Vec<_>>());
        let account = accounts
            .find(|fields| fields.get(2) == Some(&uid.as_str()))
            .unwrap_or_default();
        let name = account.first().copied().unwrap_or_default();
        let full = account
            .get(4)
            .copied()
            .unwrap_or_default()
            .split([' ', ',']);
        // Two letters are in too many words.
        let names = full
            .filter(|part| part.chars().count() > 2)
            .chain([name])
            .filter(|part| !part.is_empty());
        let computer = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        Person {
            names: names.map(str::to_owned).collect(),
            computer: computer.trim().into(),
            networks: networks(),
        }
    }

    fn pretended() -> Person {
        Person {
            names: vec!["Amber".into(), "amber".into()],
            computer: "thinkpad".into(),
            networks: Some(vec!["Lindenhof 7".into()]),
        }
    }
}

/// NetworkManager names a connection after its network. A colon in a name has a backslash in front.
fn networks() -> Option<Vec<String>> {
    let said = Command::new("nmcli")
        .args(["--terse", "--fields", "NAME", "connection", "show"])
        .output()
        .ok()?;
    let said = String::from_utf8(said.stdout)
        .ok()
        .filter(|_| said.status.success())?;
    let mut names: Vec<String> = said
        .lines()
        .map(|name| name.replace("\\:", ":").replace("\\\\", "\\"))
        .collect();
    // `lo` and others are in every computer, and in too many words.
    names.retain(|name| name.chars().count() > 2);
    // The longest first, in case one is the beginning of another.
    names.sort_by_key(|name| std::cmp::Reverse(name.len()));
    Some(names)
}

/// Replaces what is private. The same name gets the same number each time, so that one can still follow it.
#[derive(Debug, Default)]
pub struct Cleaner {
    person: Person,
    found: Vec<(&'static str, String)>,
    has_names: bool,
}

impl Cleaner {
    pub fn new(person: Person) -> Cleaner {
        Cleaner {
            person,
            ..Cleaner::default()
        }
    }

    pub fn clean(&mut self, text: &str) -> String {
        let mut text = text.to_owned();
        for name in self.person.networks.clone().unwrap_or_default() {
            if text.contains(&name) {
                let instead = self.instead("network", &name);
                text = text.replace(&name, &instead);
            }
        }
        let text = self.quoted_networks(&text);
        let text = self.links(&text);
        let is_end = |c: char| c.is_whitespace() || ",;\"'“”‘’()[]<>=|".contains(c);
        let mut clean = String::with_capacity(text.len());
        for part in text.split_inclusive(is_end) {
            let word = part.trim_end_matches(|c: char| is_end(c) || c == '.' || c == ':');
            let word = self.word(word, &clean);
            clean.push_str(&word.1);
            clean.push_str(&part[word.0..]);
        }
        clean
    }

    /// A network that this computer doesn't know any more: `SSID 'Name'`.
    fn quoted_networks(&mut self, text: &str) -> String {
        let mut clean = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(['\'', '"']) {
            let (before, from) = rest.split_at(at);
            let quote = &from[..1];
            clean.push_str(before);
            clean.push_str(quote);
            rest = &from[1..];
            let before = before.trim_end_matches([' ', '=', ':']).to_lowercase();
            let Some(end) = rest.find(quote) else { break };
            let name = &rest[..end];
            if BEFORE_NETWORKS.iter().any(|word| before.ends_with(word))
                && !name.is_empty()
                && !name.starts_with("[network")
            {
                clean.push_str(&self.instead("network", name));
                clean.push_str(quote);
                rest = &rest[end + 1..];
            }
        }
        clean + rest
    }

    /// Whole links, because everything behind the name of a site can be a secret.
    fn links(&mut self, text: &str) -> String {
        let is_end = |c: char| c.is_whitespace() || "'\"<>`()".contains(c);
        let mut clean = String::with_capacity(text.len());
        for part in text.split_inclusive(is_end) {
            let word = part.trim_end_matches(|c: char| is_end(c) || ".,;:]".contains(c));
            // Something can stand in front, as in `url=https://...`.
            let begin = word.find("://").map(|at| {
                let before = &word[..at];
                before
                    .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '+')
                    .map_or(0, |last| last + 1)
            });
            let Some(begin) = begin else {
                clean.push_str(part);
                continue;
            };
            let link = &word[begin..];
            let is_public = PUBLIC.iter().any(|known| {
                link.strip_prefix(known)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
            });
            clean.push_str(&word[..begin]);
            clean.push_str(&if is_public {
                link.into()
            } else {
                self.instead("link", link)
            });
            clean.push_str(&part[word.len()..]);
        }
        clean
    }

    /// What stands in the place of a word, and how many bytes of it that is about.
    fn word(&mut self, word: &str, before: &str) -> (usize, String) {
        let whole = word.len();
        if word.is_empty() || word.starts_with("[you]") {
            return (whole, word.into());
        }
        let last = before
            .trim_end_matches([' ', '=', ':', '"', '\''])
            .to_lowercase();
        // Only `password=x` and `password: x`. "password is" isn't one.
        let is_behind = before.ends_with(['=', ':'])
            || before.ends_with(": ")
            || before.ends_with("=\"")
            || before.ends_with("='");
        let is_named = |names: &[&str]| names.iter().any(|name| last.ends_with(name));
        let is_bearer =
            last.ends_with("bearer") || last.ends_with("basic") && last.contains("authorization");
        if is_behind
            && is_named(BEFORE_SECRETS)
            && word.to_lowercase() != "bearer"
            && word.to_lowercase() != "basic"
            || is_bearer
            || SECRETS
                .iter()
                .any(|begin| word.starts_with(begin) && whole > begin.len() + 8)
        {
            return (whole, self.instead("secret", word));
        }
        // `password:x` in one word.
        if let Some((name, value)) = word.split_once(':')
            && !value.is_empty()
            && BEFORE_SECRETS
                .iter()
                .any(|secret| name.to_lowercase().ends_with(secret))
        {
            return (whole, format!("{name}:{}", self.instead("secret", value)));
        }
        if let Some(number) = word.strip_prefix("S/N:") {
            return (whole, format!("S/N:{}", self.instead("number", number)));
        }
        if is_behind && is_named(&["serialnumber", "serial", "serial number"]) || is_id(word) {
            return (whole, self.instead("number", word));
        }
        if is_device(word) {
            return (whole, self.instead("device", word));
        }
        if let Some(length) = address(word) {
            return (length, self.instead("address", &word[..length]));
        }
        if let Some((name, host)) = word.split_once('@')
            && !name.is_empty()
            && host.contains('.')
            && ![".service", ".socket", ".mount", ".slice"]
                .iter()
                .any(|unit| host.ends_with(unit))
        {
            return (whole, self.instead("mail", word));
        }
        if AT_HOME.iter().any(|end| word.to_lowercase().ends_with(end)) && !word.contains('/') {
            return (whole, self.instead("address", word));
        }
        (whole, self.path(word))
    }

    /// The names of the person and of the computer, and in the home folder also those of files. A name with a dot in front is
    /// that of an app, and says where to look.
    fn path(&mut self, word: &str) -> String {
        let mut clean = String::new();
        let mut below = 0;
        for (nth, part) in word.split('/').enumerate() {
            if nth > 0 {
                clean.push('/');
            }
            let is_home = self.person.names.iter().any(|name| name == part)
                && clean.ends_with("home/")
                || part == "~" && nth == 0;
            if is_home {
                below = 1;
            } else if below == 1 && part.starts_with('.') {
                below = 0;
            } else if below > 0 && !part.is_empty() {
                clean.push_str(&self.instead("file", part));
                continue;
            }
            clean.push_str(&self.names(part));
        }
        clean
    }

    fn names(&mut self, word: &str) -> String {
        let mut clean = String::new();
        for part in word.split_inclusive(|c: char| !c.is_alphanumeric() && c != '-' && c != '_') {
            let name =
                part.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_');
            let is_same = |other: &String| other.to_lowercase() == name.to_lowercase();
            let instead = match name {
                "" => "",
                _ if self.person.names.iter().any(is_same) => "[you]",
                _ if !self.person.computer.is_empty() && is_same(&self.person.computer) => {
                    "[this computer]"
                }
                name => name,
            };
            self.has_names |= instead != name;
            clean.push_str(instead);
            clean.push_str(&part[name.len()..]);
        }
        clean
    }

    fn instead(&mut self, sort: &'static str, what: &str) -> String {
        let what = what.to_lowercase();
        let same = |found: &(&str, String)| found.0 == sort && found.1 == what;
        if !self.found.iter().any(same) {
            self.found.push((sort, what.clone()));
        }
        let before = self.found.iter().take_while(|found| !same(found));
        format!(
            "[{sort} {}]",
            before.filter(|found| found.0 == sort).count() + 1
        )
    }

    /// "2 names of networks, 1 address, your name"
    pub fn left_out(&self) -> String {
        let mut words: Vec<String> = Vec::new();
        for (sort, one, many) in SORTS {
            match self.found.iter().filter(|found| found.0 == *sort).count() {
                0 => {}
                1 => words.push(format!("1 {one}")),
                count => words.push(format!("{count} {many}")),
            }
        }
        if self.has_names {
            words.push("your name or that of this computer".into());
        }
        match words.is_empty() {
            true => "Nothing. There was nothing private that Doma knows.".into(),
            false => words.join(", "),
        }
    }
}

/// How many bytes at the beginning are an address of the internet. Behind it can be a port, a network or an adapter.
fn address(word: &str) -> Option<usize> {
    let ends = [word.len()]
        .into_iter()
        .chain(word.rmatch_indices(['/', '%', ':', '#']).map(|(at, _)| at));
    let is_one = |text: &str| {
        let text = text.trim_start_matches('[').trim_end_matches(']');
        let address = text.parse::<std::net::IpAddr>();
        address.is_ok_and(|address| !address.is_loopback() && !address.is_unspecified())
    };
    ends.into_iter().find(|end| is_one(&word[..*end]))
}

fn is_device(word: &str) -> bool {
    let two = |part: &str| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit());
    [':', '-', '_'].iter().any(|between| word.split(*between).count() == 6 && word.split(*between).all(two))
        // As in `dev_AA_BB_CC_DD_EE_FF`.
        || word.rsplit_once("dev_").is_some_and(|(_, rest)| rest.len() == 17 && rest.split('_').all(two))
}

/// The number of this computer or of one of its starts, which says who it is wherever it shows up again.
fn is_id(word: &str) -> bool {
    word.len() == 32 && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Which lines go into the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// This one, and what was written around it by anybody.
    Around(Box<Line>),
    LastHour,
    ThisStart,
    /// What the list shows.
    List(Query),
}

impl About {
    /// As in the list of choices.
    pub fn words(&self) -> &'static str {
        match self {
            About::Around(_) => "This event and the minute around it",
            About::LastHour => "The last hour",
            About::ThisStart => "Everything since the computer started",
            About::List(_) => "What the list shows",
        }
    }

    fn query(&self, now: i64) -> Query {
        const SECOND: i64 = 1_000_000;
        match self {
            About::Around(line) => Query {
                since: Some(line.at - 30 * SECOND),
                until: Some(line.at + 30 * SECOND),
                ..Query::default()
            },
            About::LastHour => Query {
                since: Some(now - 3600 * SECOND),
                ..Query::default()
            },
            About::ThisStart => Query {
                this_start: true,
                ..Query::default()
            },
            About::List(query) => Query {
                oldest_first: false,
                ..query.clone()
            },
        }
    }
}

/// More doesn't fit into a message, and nobody reads it.
const MOST: Limit = Limit {
    lines: 2000,
    time: Duration::from_secs(4),
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Help {
    pub text: String,
    pub left_out: String,
    /// The names of the networks couldn't be asked for, so one of them may be in the text.
    pub misses_networks: bool,
}

/// Takes up to a few seconds.
pub fn make(journal: Journal, about: &About, now: i64, zone: &TimeZone) -> io::Result<Help> {
    let mut lines = Vec::new();
    let stop = Arc::new(AtomicBool::new(false));
    let page = journal.read(&about.query(now), None, MOST, &stop, |line| {
        lines.push(line);
        Ok(())
    })?;
    let (person, build, computer) = match journal {
        Journal::Here => (Person::here(), build(), computer()),
        Journal::Pretended => {
            let computer =
                "NixOS 26.11, Linux 6.18.22\nLenovo ThinkPad T460s, BIOS N1CET91W (1.59 )";
            (Person::pretended(), "0.2.1".into(), computer.into())
        }
    };
    let misses_networks = person.networks.is_none();
    let mut cleaner = Cleaner::new(person);
    // The model can have the same name as the computer, and says nothing about anybody.
    let mut text = format!(
        "Doma {}, {computer}\n{}\n",
        cleaner.clean(&build),
        about.words()
    );
    if page.end != End::Whole {
        let _ = writeln!(
            text,
            "Older lines were left out, because there are too many."
        );
    }
    write(&mut text, &lines, about, zone, &mut cleaner);
    Ok(Help {
        text,
        left_out: cleaner.left_out(),
        misses_networks,
    })
}

/// The oldest first, as one reads.
fn write(text: &mut String, lines: &[Line], about: &About, zone: &TimeZone, cleaner: &mut Cleaner) {
    let (mut day, mut at) = (None, lines.len());
    while let Some(last) = at.checked_sub(1) {
        let line = &lines[last];
        let times = lines[..at]
            .iter()
            .rev()
            .take_while(|other| other.repeats(line))
            .count();
        at -= times;
        let when = line.when(zone);
        if day != Some(when.date()) {
            day = Some(when.date());
            let _ = writeln!(text, "\n{}", when.strftime("%A, %-d %B %Y, %:z"));
        }
        let level = match line.said.unwrap_or(line.kind) {
            Kind::Info => "",
            Kind::Warning => "Warning: ",
            Kind::Error => "Error: ",
        };
        let same = if times > 1 {
            format!(" ({times} times)")
        } else {
            String::new()
        };
        let mark = match about {
            About::Around(chosen) if **chosen == *line => ">",
            _ => " ",
        };
        let words = cleaner.clean(&line.text);
        let _ = writeln!(
            text,
            "{mark}{} {}: {level}{words}{same}",
            when.strftime("%H:%M:%S"),
            cleaner.clean(&line.source)
        );
    }
}

/// Which Doma this is. That of somebody's own is an address or a folder.
fn build() -> String {
    let about = std::fs::read("/etc/doma/system.json").unwrap_or_default();
    let about: serde_json::Value = serde_json::from_slice(&about).unwrap_or_default();
    harmless(about["build"].as_str().unwrap_or("of an unknown build"))
}

/// What the lines are from.
fn computer() -> String {
    let machine = doma_hardware::Machine::look();
    let read = |path: &str| harmless(&std::fs::read_to_string(path).unwrap_or_default());
    let kernel = read("/proc/sys/kernel/osrelease");
    let bios = read("/sys/class/dmi/id/bios_version");
    let (nixos, model) = (harmless(&machine.nixos), harmless(&machine.model));
    format!("NixOS {nixos}, Linux {kernel}\n{model}, BIOS {bios}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_private_stays_here() {
        let mut cleaner = Cleaner::new(Person::pretended());
        let mut is = |text: &str, clean: &str| assert_eq!(cleaner.clean(text), clean);
        is(
            "starting connection 'Lindenhof 7' (6f1c2a)",
            "starting connection '[network 1]' (6f1c2a)",
        );
        is(
            "Trying to associate with SSID 'Café Mole'",
            "Trying to associate with SSID '[network 2]'",
        );
        is(
            "ssid=\"Lindenhof 7\" freq=5180",
            "ssid=\"[network 1]\" freq=5180",
        );
        is("can't open 'config' file", "can't open 'config' file");
        is(
            "bssid=02:00:5e:11:9e:04 reason=4",
            "bssid=[device 1] reason=4",
        );
        is("/org/bluez/hci0/dev_02_00_5E_11_9E_05", "[device 2]");
        is("lease, address=192.0.2.34", "lease, address=[address 1]");
        is(
            "server 192.0.2.1:53. Then 192.0.2.34/24,",
            "server [address 2]:53. Then [address 1]/24,",
        );
        is(
            "from fe80::1c2:33ff:fe44:5566%wlp4s0",
            "from [address 3]%wlp4s0",
        );
        is("reached desk.tail1234.ts.net", "reached [address 4]");
        is(
            "listening on 127.0.0.1:631 and ::1",
            "listening on 127.0.0.1:631 and ::1",
        );
        is(
            "/home/amber/Letters/2026/To Ana.txt on thinkpad",
            "/home/[you]/[file 1]/[file 2]/[file 3] Ana.txt on [this computer]",
        );
        is(
            "reads ~/.config/doma/doma.toml",
            "reads ~/.config/doma/doma.toml",
        );
        is("/home/amber/.config/Letters", "/home/[you]/.config/Letters");
        is("user=amber Amber's phone", "user=[you] [you]'s phone");
        is(
            "password=hunter22 token: abc",
            "password=[secret 1] token: [secret 2]",
        );
        is(
            "Authorization: Bearer abc.def",
            "Authorization: Bearer [secret 3]",
        );
        is("--auth-key tskey-auth-k123456789", "--auth-key [secret 4]");
        is("the password is wrong", "the password is wrong");
        is("[SAT], S/N:S2ZKNXAH512893, 8", "[SAT], S/N:[number 1], 8");
        is(
            "usb 1-2: SerialNumber: 4C5300",
            "usb 1-2: SerialNumber: [number 2]",
        );
        is(
            "machine 0123456789abcdef0123456789abcdef",
            "machine [number 3]",
        );
        is("mail to ana@example.org.", "mail to [mail 1].");
        is("Started user@1000.service", "Started user@1000.service");
        is(
            "GET url=https://example.org/a?token=c&b=d failed",
            "GET url=[link 1] failed",
        );
        is(
            "https://cache.nixos.org/nar/1.nar.xz",
            "https://cache.nixos.org/nar/1.nar.xz",
        );
        is("https://cache.nixos.org.example.org/x", "[link 2]");
        is(
            "core::panicking::panic at displays.rs:212:5",
            "core::panicking::panic at displays.rs:212:5",
        );
        is(
            "/nix/store/00000000000000000000000000000000-doma/bin",
            "/nix/store/00000000000000000000000000000000-doma/bin",
        );
        assert_eq!(
            cleaner.left_out(),
            "2 names of networks, 4 addresses, 2 addresses of devices, 3 serial numbers, 4 passwords and keys, \
             1 mail address, 2 links, 3 names of files, your name or that of this computer"
        );
    }

    #[test]
    fn the_text_has_what_was_around_a_line_and_marks_it() {
        let stop = Arc::new(AtomicBool::new(false));
        let query = Query {
            words: "failed to suspend async".into(),
            ..Query::default()
        };
        let mut found = Vec::new();
        let take = |line| {
            found.push(line);
            Ok(())
        };
        Journal::Pretended
            .read(&query, None, MOST, &stop, take)
            .unwrap();
        let about = About::Around(Box::new(found.remove(0)));
        let help = make(Journal::Pretended, &about, 0, &TimeZone::UTC).unwrap();
        assert!(
            help.text
                .contains("\n>22:12:10 kernel: Error: usb 1-2: PM: failed"),
            "{}",
            help.text
        );
        assert!(
            help.text.contains(" 22:12:08 systemd-logind: Lid closed."),
            "{}",
            help.text
        );
        assert!(!help.text.contains("ACPI"), "{}", help.text);
        for private in ["Lindenhof", "192.0.2", "02:00:5e", "amber"] {
            assert!(
                !help.text.contains(private),
                "{private} is in {}",
                help.text
            );
        }
        assert!(
            help.left_out.starts_with("1 name of a network, 1 address"),
            "{}",
            help.left_out
        );
    }
}
