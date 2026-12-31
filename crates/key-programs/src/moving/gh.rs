//! `gh`: its token stands in `hosts.yml`, or in the keyring. Its settings are in `config.yml`, and name the socket of Doma Keys.
//!
//! ```yaml
//! github.com:
//!     users:
//!         sam:
//!             oauth_token: gho_…
//!     git_protocol: ssh
//!     oauth_token: gho_…
//!     user: sam
//! ```
//!
//! Since the end of 2026, `gh auth login` gets a token that ends after a few hours, and a second one that gets the next pair. Each of those works
//! once. So only one program on one computer can have such a pair, and it stays with `gh`.
//!
//! These files are changed line by line, so that everything else in them stays as somebody has written it.

use super::{Failed, Open, Places, Plan, Uses, odd};

use crate::github::PLACEHOLDER;
use doma_keys::{NewEntry, Secret, field, github};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zeroize::Zeroizing;

const HOST: &str = "github.com";
const SETTING: &str = "http_unix_socket";
/// Where `gh` writes a pair that ends.
const RENEWED: &str = "refreshable_oauth_token";

/// `name: value` with its place. A comment is none.
struct Line<'a> {
    /// Where the line begins.
    at: usize,
    indent: usize,
    name: &'a str,
    /// Where the value stands, with its quotation marks.
    value: Range<usize>,
    /// Without them.
    text: &'a str,
    /// Right behind the colon.
    colon: usize,
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    for whole in text.split_inclusive('\n') {
        let line = whole.trim_end();
        let own = line.trim_start();
        let indent = line.len() - own.len();
        if let Some((name, value)) = own.split_once(':').filter(|_| !own.starts_with('#')) {
            let colon = at + indent + name.len() + 1;
            let from = colon + value.len() - value.trim_start().len();
            let value = value.trim();
            let value = value.split(" #").next().unwrap_or(value).trim_end();
            let value = if value.starts_with('#') { "" } else { value };
            let mark = |c: char| c == '"' || c == '\'';
            found.push(Line {
                at,
                indent,
                name: name.trim().trim_matches(mark),
                value: from..from + value.len(),
                text: value.trim_matches(mark),
                colon,
            });
        }
        at += whole.len();
    }
    found
}

/// What `hosts.yml` says about GitHub.
struct Account<'a> {
    /// Its lines, after the one with the name of the server.
    lines: Vec<Line<'a>>,
    /// Where they begin.
    from: usize,
    user: &'a str,
    /// How far they stand in.
    indent: usize,
    /// It stands behind the name of the server, as `gh` never writes it. Another line below would break that.
    is_odd: bool,
}

impl<'a> Account<'a> {
    fn of(text: &'a str) -> Option<Account<'a>> {
        let mut all = lines(text).into_iter();
        let head = all.find(|line| line.indent == 0 && line.name == HOST)?;
        let from = text[head.at..]
            .find('\n')
            .map_or(text.len(), |end| head.at + end + 1);
        let lines: Vec<Line<'_>> = all.take_while(|line| line.indent > 0).collect();
        let indent = lines.first().map_or(4, |line| line.indent);
        let own = |name: &str| {
            let mut own = lines
                .iter()
                .filter(|line| line.indent == indent && line.name == name);
            own.next()
        };
        let user = own("user").map_or("", |line| line.text);
        Some(Account {
            user,
            from,
            indent,
            lines,
            is_odd: !head.text.is_empty(),
        })
    }

    fn tokens(&self) -> impl Iterator<Item = &Line<'a>> {
        let tokens = self.lines.iter();
        tokens.filter(|line| line.name == "oauth_token" && !line.text.is_empty())
    }

    /// `gh` renews it itself.
    fn has_one_that_ends(&self) -> bool {
        self.lines.iter().any(|line| line.name == RENEWED)
    }

    /// Where a line with the token goes: for the server, and for the account, which `gh auth logout` looks at.
    fn places_for_a_token(&self, text: &str) -> Vec<(usize, usize)> {
        let mut places = vec![(self.from, self.indent)];
        let users = self.lines.iter().position(|line| line.name == "users");
        let own = users.and_then(|users| {
            let mut below = self.lines[users + 1..].iter();
            below.find(|line| line.name == self.user && line.indent > self.lines[users].indent)
        });
        if let Some(own) = own.filter(|own| own.text.is_empty()) {
            let end = text[own.at..].find('\n').map(|end| own.at + end + 1);
            let deeper = (own.indent - self.indent).max(1);
            places.extend(end.map(|end| (end, own.indent + deeper)));
        }
        places
    }

    /// The accounts at this server.
    fn users(&self) -> usize {
        let inside = |line: &&Line<'_>| !(line.indent == self.indent && line.name == "users");
        let mut below = self.lines.iter().skip_while(inside).skip(1);
        let below: Vec<_> = below
            .by_ref()
            .take_while(|line| line.indent > self.indent)
            .collect();
        let first = below.first().map(|line| line.indent);
        below
            .iter()
            .filter(|line| Some(line.indent) == first)
            .count()
    }
}

/// `text` with other words at these places, which stand in their order.
fn with(text: &str, places: impl Iterator<Item = Range<usize>>, words: &str) -> Zeroizing<String> {
    let mut new = Zeroizing::new(String::with_capacity(text.len() * 2 + words.len()));
    let mut at = 0;
    for place in places {
        new.push_str(&text[at..place.start]);
        new.push_str(words);
        at = place.end;
    }
    new.push_str(&text[at..]);
    new
}

/// The program, wherever the owner has it.
fn program() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let mut files = std::env::split_paths(&path).map(|folder| folder.join("gh"));
    files.find(|file| file.is_file())
}

fn run(program: &Path, words: &[&str]) -> Command {
    let mut gh = Command::new(program);
    // Otherwise it would say the token from there.
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        gh.env_remove(name);
    }
    gh.args(words)
        .args(["--hostname", HOST])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    gh
}

/// Has `gh` take its token out of the keyring. If that doesn't work, a copy stays there, and `gh` goes through Doma Keys all the same.
///
/// It would take the account out of its settings, too. So it gets a copy of them, and a stop in the middle never leaves somebody signed out.
/// **It would also end the token at GitHub,** which Doma Keys has now, and take what Git's helpers have for GitHub.
pub(super) fn sign_out(program: &Path, account: &str, changes: &[super::Change]) -> bool {
    let done = || -> std::io::Result<bool> {
        let copy = tempfile::tempdir()?;
        // The last change is `hosts.yml`, and beside it is `config.yml`.
        let hosts = changes.last().and_then(|change| change.path.parent());
        for name in ["hosts.yml", "config.yml"] {
            let file = hosts.unwrap_or(Path::new("")).join(name);
            std::fs::copy(file, copy.path().join(name))?;
        }
        let sign_out = |more: &[&str]| {
            let mut gh = run(
                program,
                &[&["auth", "logout", "--user", account], more].concat(),
            );
            gh.env("GH_CONFIG_DIR", copy.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .stderr(Stdio::piped())
                .output()
        };
        let mut done = sign_out(&["--no-revoke"])?;
        // An older one never ends a token, and doesn't know the word.
        if !done.status.success()
            && String::from_utf8_lossy(&done.stderr).contains("unknown flag: --no-revoke")
        {
            done = sign_out(&[])?;
        }
        Ok(done.status.success())
    };
    let done = done().unwrap_or(false);
    if !done {
        tracing::warn!("gh couldn't take its token out of the keyring");
    }
    done
}

/// Below these lines of Git's settings, `gh auth setup-git` has Git ask `gh` for the password. `gh auth login` proposes that.
const AT_GITHUB: [&str; 2] = [
    "[credential \"https://github.com\"]",
    "[credential \"https://gist.github.com\"]",
];
/// `!/usr/bin/gh auth git-credential`
const ITS_ANSWER: &str = "auth git-credential";
/// The remark tells it from one that somebody has written there.
const OUR_ANSWER: &str = "doma # In place of gh";

/// Has Git ask somebody else for the password at GitHub, where `is_old` says so. `gh` only has a word that stands in for the token, and with
/// that, GitHub lets nobody in.
fn git_asks(places: &Places, is_old: fn(&str) -> bool, new: &str, says: &str) -> Plan {
    let mut plan = Plan::default();
    for file in [
        places.home.join(".gitconfig"),
        places.config.join("git/config"),
    ] {
        let name = places.short(&file);
        let Ok(open) = Open::at(places, &file) else {
            // A link into the Nix store, for example.
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if !helpers(&text, is_old).is_empty() {
                plan.notes.push(format!(
                    "{name} has Git ask gh for the password at GitHub, and gh doesn't have it any more. Doma can't change that file, so take the line out where it comes from."
                ));
            }
            continue;
        };
        let text = with(open.text(), helpers(open.text(), is_old).into_iter(), new);
        plan.changes
            .extend(open.change(text, format!("{says}: {name}.")));
    }
    plan
}

/// Where the names of these helpers stand.
fn helpers(text: &str, is_one: fn(&str) -> bool) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let (mut at, mut is_github) = (0, false);
    for whole in text.split_inclusive('\n') {
        let line = whole.trim();
        if line.starts_with('[') {
            is_github = AT_GITHUB.contains(&line);
        } else if let Some((name, value)) = whole.split_once('=')
            && is_github
            && name.trim().eq_ignore_ascii_case("helper")
            && is_one(value.trim())
        {
            let from = at + whole.len() - value.trim_start().len();
            found.push(from..from + value.trim().len());
        }
        at += whole.len();
    }
    found
}

/// Whether the token in the keyring is one that ends. An older `gh` has none, and doesn't know these words.
fn ends(program: &Path) -> bool {
    let words = ["auth", "status", "--no-refresh", "--json", "hosts"];
    let said = run(program, &words).output();
    let said = said.map(|said| said.stdout).unwrap_or_default();
    let said: serde_json::Value = serde_json::from_slice(&said).unwrap_or_default();
    let mut accounts = said["hosts"][HOST].as_array().into_iter().flatten();
    accounts.any(|one| one["refreshable"] == true)
}

fn needs_one_that_stays<T>() -> Result<T, Failed> {
    odd(
        "gh has a token that ends after a few hours, and renews it itself. Doma Keys needs one that stays. \
         “gh auth refresh --expiring=false --hostname github.com” gets it in your browser. Then do this again.",
    )
}

/// Moves the token of `gh`. **Nothing to do** if it has none, or if it asks Doma Keys already.
pub fn gh(places: &Places) -> Result<Plan, Failed> {
    let hosts = Open::at(places, &places.gh.join("hosts.yml"))?;
    let Some(account) = Account::of(hosts.text()) else {
        return Ok(Plan::default());
    };
    let name = places.short(&places.gh.join("hosts.yml"));
    if account.is_odd {
        return odd(format!(
            "{name} isn't written as gh writes it. It stays as it is."
        ));
    }
    let real: Vec<&Line<'_>> = account
        .tokens()
        .filter(|line| line.text != PLACEHOLDER)
        .collect();
    let is_ours = account.tokens().any(|line| line.text == PLACEHOLDER);
    let differ = real.iter().any(|line| line.text != real[0].text);
    if differ || account.users() > 1 && !real.is_empty() {
        // `gh auth switch` would go on with the token of the other one.
        return odd(format!(
            "gh knows more than one account at GitHub, and Doma Keys keeps one token for it. {name} stays as it is."
        ));
    }
    if account.has_one_that_ends() {
        return needs_one_that_stays();
    }
    let mut plan = Plan::default();
    let (token, text) = match (real.first(), is_ours) {
        (Some(line), _) => {
            let places = real.iter().map(|line| line.value.clone());
            let text = with(hosts.text(), places, PLACEHOLDER);
            (Secret::new(line.text), text)
        }
        (None, true) => return gh_asks_doma(places),
        (None, false) => {
            let Some(program) = program() else {
                return Ok(plan);
            };
            if ends(&program) {
                return needs_one_that_stays();
            }
            let said = run(&program, &["auth", "token"]).output();
            let said = said.ok().filter(|said| said.status.success());
            let said = Zeroizing::new(said.map(|said| said.stdout).unwrap_or_default());
            let token = std::str::from_utf8(&said).unwrap_or_default().trim();
            if token.is_empty() || token == PLACEHOLDER || account.users() > 1 {
                return Ok(plan);
            }
            // What stands here counts before the keyring.
            let mut text = hosts.text().to_owned();
            for (at, indent) in account.places_for_a_token(hosts.text()).iter().rev() {
                text.insert_str(*at, &format!("{:indent$}oauth_token: {PLACEHOLDER}\n", ""));
            }
            let text = Zeroizing::new(text);
            plan.signs_out = Some((program, account.user.into()));
            (Secret::new(token), text)
        }
    };
    let user = account.user.to_owned();
    let uses_https = account
        .lines
        .iter()
        .any(|line| line.name == "git_protocol" && line.text == "https");
    let entry = NewEntry::token("gh", github::TOKEN, "api.github.com", token)
        .with(field::USER, &user)
        .moved_from(&name);
    plan.entries.push(entry);
    let settings = gh_asks_doma(places)?;
    plan.changes.extend(settings.changes);
    plan.notes.extend(settings.notes);
    let says = format!("“{PLACEHOLDER}” takes the place of the token in {name}.");
    plan.changes.extend(hosts.change(text, says));
    if uses_https {
        plan.notes.push(
            "gh uses https for Git. What it does with a private repository that way, such as cloning it, needs SSH from now on: \
             gh config set git_protocol ssh --host github.com"
                .into(),
        );
    }
    plan.notes.push(
        "Scripts that take the token from “gh auth token” don't get it any more. “doma keys get gh” asks you and prints it."
            .into(),
    );
    Ok(plan)
}

/// For **Status**.
pub fn gh_is(places: &Places) -> Uses {
    let file = places.gh.join("hosts.yml");
    let Ok(open) = Open::at(places, &file) else {
        return Uses::Nothing;
    };
    let account = Account::of(open.text());
    let mut tokens = account.iter().flat_map(Account::tokens).peekable();
    if account.as_ref().is_some_and(Account::has_one_that_ends) {
        return Uses::AFile(places.short(&file));
    }
    let has_a_name = account
        .as_ref()
        .is_some_and(|account| !account.user.is_empty());
    match (
        tokens.peek().is_some(),
        tokens.any(|line| line.text != PLACEHOLDER),
    ) {
        (false, _) if has_a_name => Uses::TheKeyring,
        (false, _) => Uses::Nothing,
        (true, false) => Uses::DomaKeys,
        (true, true) => Uses::AFile(places.short(&file)),
    }
}

/// Only the settings: `gh` goes to Doma Keys, and so does Git where it has asked `gh`.
pub fn gh_asks_doma(places: &Places) -> Result<Plan, Failed> {
    let config = Open::at(places, &places.gh.join("config.yml"))?;
    let name = places.short(&places.gh.join("config.yml"));
    let socket = places.socket.display().to_string();
    let text = config.text();
    let own = lines(text)
        .into_iter()
        .find(|line| line.indent == 0 && line.name == SETTING);
    let new = match own {
        Some(line) if line.text == socket => Zeroizing::new(text.to_owned()),
        Some(line) if !line.text.is_empty() && !is_ours(line.text) => {
            return odd(format!(
                "gh goes through another program already, which {name} names as {SETTING}. It stays as it is."
            ));
        }
        // In front of a comment, if there is one.
        Some(line) if line.text.is_empty() => with(
            text,
            std::iter::once(line.colon..line.colon),
            &format!(" {socket}"),
        ),
        Some(line) => with(text, std::iter::once(line.value.clone()), &socket),
        None => {
            let gap = if text.is_empty() || text.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            Zeroizing::new(format!("{text}{gap}{SETTING}: {socket}\n"))
        }
    };
    let says = format!("{name} sends gh to Doma Keys, with the line {SETTING}.");
    let is_gh = |helper: &str| helper.contains(ITS_ANSWER);
    let asks = "Git asks Doma Keys for the password at GitHub, and not gh any more";
    let mut plan = git_asks(places, is_gh, OUR_ANSWER, asks);
    plan.changes.splice(0..0, config.change(new, says));
    Ok(plan)
}

/// Also the one of a virtual screen that is gone.
fn is_ours(socket: &str) -> bool {
    socket.ends_with("doma-keys/gh")
}

/// Puts the token back into `hosts.yml`, and has `gh` go to GitHub itself again.
pub fn gh_back(places: &Places, user: &str, token: &Secret) -> Result<Plan, Failed> {
    let hosts = Open::at(places, &places.gh.join("hosts.yml"))?;
    let name = places.short(&places.gh.join("hosts.yml"));
    let text = hosts.text();
    let is_plain = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    };
    if !is_plain(token.reveal()) {
        return odd("The token in Doma Keys isn't one that gh could have.");
    }
    let new = match Account::of(text) {
        Some(account) if account.is_odd => {
            return odd(format!(
                "{name} isn't written as gh writes it. It stays as it is."
            ));
        }
        Some(account) if account.tokens().next().is_some() => {
            let ours = account.tokens().filter(|line| line.text == PLACEHOLDER);
            with(text, ours.map(|line| line.value.clone()), token.reveal())
        }
        Some(account) => {
            let line = Zeroizing::new(format!(
                "{:2$}oauth_token: {}\n",
                "",
                token.reveal(),
                account.indent
            ));
            with(text, std::iter::once(account.from..account.from), &line)
        }
        None => {
            let gap = if text.is_empty() || text.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            let mut new = Zeroizing::new(String::with_capacity(text.len() + 1024));
            new.push_str(&format!("{text}{gap}{HOST}:\n"));
            if is_plain(user) {
                new.push_str(&format!(
                    "    users:\n        {user}:\n            oauth_token: "
                ));
                new.push_str(token.reveal());
                new.push_str(&format!("\n    user: {user}\n"));
            }
            new.push_str("    git_protocol: ssh\n    oauth_token: ");
            new.push_str(token.reveal());
            new.push('\n');
            new
        }
    };
    let config = Open::at(places, &places.gh.join("config.yml"))?;
    let own = lines(config.text())
        .into_iter()
        .find(|line| line.indent == 0 && line.name == SETTING && is_ours(line.text));
    let settings = own.map(|line| {
        let end = config.text()[line.at..]
            .find('\n')
            .map_or(config.text().len(), |end| line.at + end + 1);
        with(config.text(), std::iter::once(line.at..end), "")
    });
    let mut plan = Plan::default();
    plan.changes
        .extend(hosts.change(new, format!("The token is in {name} again.")));
    if let Some(settings) = settings {
        let says = format!(
            "{} doesn't send gh to Doma Keys any more.",
            places.short(&places.gh.join("config.yml"))
        );
        plan.changes.extend(config.change(settings, says));
    }
    let asks = "Git asks gh for the password at GitHub again";
    let its = format!("!gh {ITS_ANSWER}");
    let git = git_asks(places, |helper| helper == OUR_ANSWER, &its, asks);
    plan.changes.extend(git.changes);
    Ok(plan)
}
