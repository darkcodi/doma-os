//! Which files from the home folder are in the repository (docs/PROFILES.md, "Files in your repository").

use crate::FileRule;
use crate::folders::{is_in, names, parts};
use std::collections::BTreeMap;

/// How much of a file is looked at. Keys and passwords stand at the top of the files that are made for them.
const HEAD: usize = 64 * 1024;

/// Doma's own folders are never in the repository, also when `~/.config` is. One of them holds the repository itself,
/// the other this computer's key.
const NEVER: &[&str] = &["~/.config/doma", "~/.local/state/doma"];

/// The closest entry wins. `None` if nothing above or at `path` has one, and for Doma's own folders.
///
/// Returns the entry as it is written in the profile, so that a caller can say where a rule comes from. A path that
/// leaves the home folder has no entry. If any entry can't be understood, nothing has one: it could be the one that
/// keeps a file out of the repository. A checked profile has no such entries.
pub fn file_rule(rules: &BTreeMap<String, FileRule>, path: &str) -> Option<(String, FileRule)> {
    let path = names(path)?;
    if NEVER.iter().any(|folder| is_in(&path, folder)) {
        return None;
    }
    let mut closest: Option<(usize, u8, &String, FileRule)> = None;
    for (entry, rule) in rules {
        let above = parts(entry).ok()?;
        if !path.starts_with(&above) {
            continue;
        }
        // `~/a` and `~/a/` are the same folder. If both are listed, the one that shows less counts.
        let (depth, privacy) = (above.len(), privacy(*rule));
        if closest.is_none_or(|(d, p, ..)| (depth, privacy) > (d, p)) {
            closest = Some((depth, privacy, entry, *rule));
        }
    }
    closest.map(|(_, _, entry, rule)| (entry.clone(), rule))
}

fn privacy(rule: FileRule) -> u8 {
    match (rule.include, rule.encrypted) {
        (true, false) => 0,
        (true, true) => 1,
        (false, _) => 2,
    }
}

/// Files that are commands, or start some: at sign-in, in every terminal, or in place of an app's own launcher.
const RUNS: &[&str] = &[
    "~/.profile",
    "~/.bash_profile",
    "~/.bash_login",
    "~/.bash_logout",
    "~/.bashrc",
    "~/.zshenv",
    "~/.zprofile",
    "~/.zshrc",
    "~/.zlogin",
    "~/.zlogout",
    "~/.config/fish",
    "~/.config/nushell",
    "~/.config/autostart",
    "~/.config/environment.d",
    "~/.config/systemd",
    "~/.local/share/systemd",
    "~/.local/share/dbus-1",
    "~/.local/share/applications",
];

/// Files that say who may sign in from another computer.
const LETS_IN: &[&str] = &["~/.ssh/authorized_keys", "~/.ssh/authorized_keys2"];

/// What some files do without anybody opening them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActsByItself {
    RunsCommands,
    LetsOthersIn,
}

impl ActsByItself {
    /// Follows the name of the file: "~/.bashrc can run commands".
    pub fn in_words(self) -> &'static str {
        match self {
            ActsByItself::RunsCommands => "can run commands",
            ActsByItself::LetsOthersIn => "can let others sign in",
        }
    }
}

/// Whether a file at this path does something without anybody opening it, such as `~/.bashrc`.
///
/// Such a file has the effect of a sensitive setting (docs/SECURITY.md), so a review has to show it like one. A folder
/// counts if one of these files can be in it. Only the name decides, whether or not there is such a file.
pub fn acts_by_itself(path: &str) -> Option<ActsByItself> {
    let path = names(path)?;
    let is_one = |places: &[&str]| {
        places.iter().any(|place| {
            is_in(&path, place) || parts(place).is_ok_and(|place| place.starts_with(&path))
        })
    };
    if is_one(RUNS) {
        Some(ActsByItself::RunsCommands)
    } else if is_one(LETS_IN) {
        Some(ActsByItself::LetsOthersIn)
    } else {
        None
    }
}

/// Whether a file looks like it holds keys or passwords, by name and first bytes, and why in plain words.
///
/// `head` may be empty when nobody has read the file yet, or when `path` is a folder. The answer is a full sentence. It
/// never repeats what was found, because it ends up in reviews and logs. It is a hint and not a guarantee.
pub fn looks_secret(path: &str, head: &[u8]) -> Option<String> {
    let head = &head[..head.len().min(HEAD)];
    if is_encrypted(head) {
        return None;
    }
    by_content(path, head)
        .or_else(|| by_name(path, head))
        .map(String::from)
}

/// Files that are already encrypted. They need no second layer, whatever they are called.
fn is_encrypted(head: &[u8]) -> bool {
    [
        &b"age-encryption.org/v1\n"[..],
        b"-----BEGIN AGE ENCRYPTED FILE-----",
        b"-----BEGIN PGP MESSAGE-----",
    ]
    .iter()
    .any(|start| head.starts_with(start))
}

const PRIVATE_KEY: &str = "It contains a private key.";
const PASSWORD: &str = "It seems to contain a password or a key.";
const TOKEN: &str = "It contains an access key for an online service.";
const SIGN_IN: &str = "It contains a sign-in.";

fn by_content(path: &str, head: &[u8]) -> Option<&'static str> {
    // KeePass databases and Java key stores, by their first bytes.
    if head.starts_with(&[0x03, 0xd9, 0xa2, 0x9a]) {
        return Some("It is a password database.");
    }
    if head.starts_with(&[0xfe, 0xed, 0xfe, 0xed]) {
        return Some("It is a store for private keys.");
    }
    let text = String::from_utf8_lossy(head);
    let private_key = text
        .split("-----BEGIN ")
        .skip(1)
        .filter_map(|rest| rest.split("-----").next())
        .any(|title| title.ends_with("PRIVATE KEY") || title.ends_with("PRIVATE KEY BLOCK"));
    if private_key || text.contains("PuTTY-User-Key-File-") {
        return Some(PRIVATE_KEY);
    }
    if text.contains("AGE-SECRET-KEY-") {
        return Some("It contains an age key.");
    }
    if TOKENS.iter().any(|token| token.is_in(&text)) {
        return Some(TOKEN);
    }
    if text.starts_with("# Netscape HTTP Cookie File") {
        return Some(SIGN_IN);
    }
    if head.contains(&0) || !is_config(path) {
        return None;
    }
    // In somebody's notes, "Second pass: done" and "Password reset" are no passwords.
    let prose = last_name(path).ends_with(".txt");
    let password = text.lines().any(|line| {
        !is_comment(line)
            && (signs_in_by_address(line)
                || (!prose && says_a_password(line))
                || line
                    .split([',', '{'])
                    .any(|part| sets_a_password(part, prose)))
    });
    password.then_some(PASSWORD)
}

/// How an access key begins, and how many letters, digits, `-` and `_` have to follow at least. The length keeps out
/// words such as `hf_hub`.
const TOKENS: &[Token] = &[
    // Amazon
    Token("AKIA", 16),
    Token("ASIA", 16),
    // GitHub and GitLab
    Token("ghp_", 30),
    Token("gho_", 30),
    Token("ghu_", 30),
    Token("ghs_", 30),
    Token("ghr_", 30),
    Token("github_pat_", 30),
    Token("glpat-", 20),
    // Google
    Token("AIza", 35),
    // Slack
    Token("xoxb-", 20),
    Token("xoxp-", 20),
    // Stripe
    Token("sk_live_", 16),
    Token("rk_live_", 16),
    // Anthropic, OpenAI, Hugging Face
    Token("sk-ant-", 20),
    Token("sk-proj-", 20),
    Token("hf_", 30),
    // npm
    Token("npm_", 30),
    // Tailscale
    Token("tskey-", 16),
];

struct Token(&'static str, usize);

impl Token {
    fn is_in(&self, text: &str) -> bool {
        let Token(start, more) = self;
        text.match_indices(start).any(|(at, _)| {
            let whole = !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
            let follow = text[at + start.len()..]
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
            whole && follow.take(*more).count() == *more
        })
    }
}

/// Files that settings are kept in. In source code, `password = ask()` is no password.
fn is_config(path: &str) -> bool {
    let name = last_name(path);
    let Some((_, extension)) = name.rsplit_once('.') else {
        return true;
    };
    name.starts_with('.')
        || [
            "toml",
            "yaml",
            "yml",
            "json",
            "ini",
            "conf",
            "cfg",
            "config",
            "properties",
            "env",
            "txt",
            "nmconnection",
            "ovpn",
        ]
        .contains(&extension)
}

fn is_comment(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with(['#', ';']) || line.starts_with("//")
}

/// `password = "hunter2"`, `"api_key": "…"`, `PrivateKey = …`, but not `password = ${PASSWORD}`.
fn sets_a_password(line: &str, prose: bool) -> bool {
    let Some((name, value)) = line.split_once(['=', ':']) else {
        return false;
    };
    let name = name.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let letters: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let names_one = [
        "password",
        "passwd",
        "passphrase",
        "psk",
        "secret",
        "secretkey",
        "apikey",
        "accesskey",
        "accesstoken",
        "authtoken",
        "refreshtoken",
        "privatekey",
        "presharedkey",
    ]
    .iter()
    .any(|end| letters.ends_with(end));
    if names_one {
        return is_filled_in(value);
    }
    // These are too short to look for in the middle of a word, such as `bypass`. They have other meanings, too, so the
    // value has to look the part.
    let value = without_quotes(value);
    let one_word = !value.contains(char::is_whitespace) && is_filled_in(value);
    match last_word(name).as_str() {
        "token" => one_word && value.len() >= 16 && !is_a_path(value),
        "pass" | "pwd" => {
            // `"pass": 97` counts tests.
            let counts = value.bytes().all(|c| c.is_ascii_digit());
            !prose && one_word && !counts && !is_a_path(value)
        }
        _ => false,
    }
}

/// `password hunter2`, as msmtp and others write it.
fn says_a_password(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let (Some(name), Some(value), None) = (words.next(), words.next(), words.next()) else {
        return false;
    };
    ["password", "passwd", "passphrase", "pass"].contains(&name.to_ascii_lowercase().as_str())
        && !value.starts_with(['=', ':', '-'])
        && is_filled_in(value)
}

/// `TOKEN` of `export GITHUB_TOKEN`, and `Pass` of `dbPass`, in small letters.
fn last_word(name: &str) -> String {
    let word = name
        .rsplit(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default();
    let lower_before = |at: usize| word[..at].ends_with(|c: char| c.is_ascii_lowercase());
    let start = word
        .char_indices()
        .rfind(|(at, c)| c.is_ascii_uppercase() && lower_before(*at));
    word[start.map_or(0, |(at, _)| at)..].to_ascii_lowercase()
}

fn is_a_path(value: &str) -> bool {
    value.starts_with(['/', '~']) || value.starts_with("./")
}

/// `postgres://amber:hunter2@example.org`
fn signs_in_by_address(line: &str) -> bool {
    line.split("://").skip(1).any(|rest| {
        let host = rest
            .split(|c: char| c == '/' || c == '"' || c == '\'' || c.is_whitespace())
            .next()
            .unwrap_or_default();
        host.rsplit_once('@')
            .and_then(|(who, _)| who.split_once(':'))
            .is_some_and(|(_, password)| is_filled_in(password))
    })
}

/// A value without its quotes, and without the comment or separator behind it.
fn without_quotes(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(rest) = value.trim_start().strip_prefix(quote)
            && let Some((inside, _)) = rest.split_once(quote)
        {
            return inside.trim();
        }
    }
    let end = [" #", " ;", " //"]
        .iter()
        .filter_map(|start| value.find(start));
    value[..end.min().unwrap_or(value.len())]
        .trim()
        .trim_end_matches([',', ';', '}'])
        .trim_matches(['"', '\'', ' '])
}

/// Whether there is a real value, and not a gap to fill or a place to look it up.
fn is_filled_in(value: &str) -> bool {
    let value = without_quotes(value);
    let small = value.to_ascii_lowercase();
    let stands_for_one = is_a_variable(value)
        || value.starts_with(['{', '['])
        || value.starts_with('<') && value.ends_with('>')
        || small.starts_with("your") && !value.contains(|c: char| c.is_ascii_digit())
        || value.chars().all(|c| matches!(c, '*' | 'x' | '.' | '-'))
        || [
            "null", "none", "nil", "true", "false", "yes", "no", "~", "changeme", "password",
            "secret", "ask", "prompt",
        ]
        .contains(&small.as_str());
    !stands_for_one
}

/// `$PASSWORD`, `${password}`, `$(pass show mail)`, `$1`, `%PASSWORD%`, `%(password)s` or `@password@`. A password can
/// start with the same characters: `$ecret99` is one.
fn is_a_variable(value: &str) -> bool {
    if let Some(rest) = value.strip_prefix('$') {
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        let (name, more) = rest.split_at(end.unwrap_or(rest.len()));
        let has = |is: fn(&u8) -> bool| name.as_bytes().iter().any(is);
        let mixed = has(u8::is_ascii_digit) && has(u8::is_ascii_lowercase);
        return match name {
            "" => more.is_empty() || more.starts_with(['{', '(']),
            _ => !mixed && (more.is_empty() || more.starts_with(['/', '.', '[', '-'])),
        };
    }
    let between = |sign: char| {
        value.len() > 2
            && value.starts_with(sign)
            && value.ends_with(sign)
            && !value.contains(char::is_whitespace)
    };
    // `@{password}` ends at the bracket, because lines are cut there.
    between('%') || between('@') || value.starts_with("%(") || ["%s", "@"].contains(&value)
}

/// What files and folders with well-known names hold. Names compare without regard to case.
fn by_name(path: &str, head: &[u8]) -> Option<&'static str> {
    const PASSWORDS: &str = "Files with this name usually hold passwords.";
    const KEY: &str = "Files with this name usually hold a key.";
    const SIGN_INS: &str = "Files with this name usually hold a sign-in.";
    const SSH: &str = "SSH keys are usually in this folder.";
    const GNUPG: &str = "This folder holds your GnuPG keys.";

    let path = path.to_lowercase();
    let mut folders: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
    let name = folders.pop()?;
    let inside = |folder: &str| folders.contains(&folder);
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));

    if name == ".gnupg" || inside(".gnupg") {
        return Some(GNUPG);
    }
    // Public halves, encrypted files, and what others are meant to copy and fill in.
    if ["pub", "age", "gpg", "example", "sample", "template", "dist"].contains(&extension) {
        return None;
    }
    if name == ".ssh" {
        return Some(SSH);
    }
    if inside(".ssh") {
        let public =
            ["config", "authorized_keys"].contains(&name) || name.starts_with("known_hosts");
        return (!public).then_some(SSH);
    }
    if ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
        .iter()
        .any(|start| name.starts_with(start))
    {
        return Some(KEY);
    }

    let known = match name {
        "keyrings" => "This folder usually holds your passwords.",
        ".env"
        | ".envrc"
        | ".netrc"
        | "_netrc"
        | ".git-credentials"
        | ".pgpass"
        | ".htpasswd"
        | ".npmrc"
        | ".pypirc"
        | ".vault-token"
        | ".authinfo"
        | ".s3cfg"
        | "rclone.conf"
        | "credentials"
        | "credentials.json"
        | "credentials.toml"
        | "credentials.db"
        | "application_default_credentials.json"
        | "client_secret.json"
        | "key4.db"
        | "logins.json"
        | "terraform.tfstate" => PASSWORDS,
        _ if name.starts_with(".env.") || extension == "env" => PASSWORDS,
        "config.json" if inside(".docker") => PASSWORDS,
        "config" if inside(".kube") => PASSWORDS,
        // Outside a hidden folder, "Cookies" may well be recipes.
        "login data" if folders.iter().any(|f| f.starts_with('.')) => PASSWORDS,
        "cookies" | "cookies.sqlite" if folders.iter().any(|f| f.starts_with('.')) => SIGN_INS,
        "hosts.yml" if inside("gh") => SIGN_INS,
        _ if inside(".aws") && (inside("sso") || inside("cli")) => SIGN_INS,
        "wallet.dat" => KEY,
        _ if ["secret", "secrets", "password", "passwords"].contains(&stem)
            && ["toml", "yaml", "yml", "json", "ini", "txt"].contains(&extension) =>
        {
            "Its name says that it holds secrets."
        }
        _ if ["kdbx", "kdb", "keyring", "keychain", "1pif", "ovpn"].contains(&extension) => {
            PASSWORDS
        }
        _ if ["p12", "pfx", "ppk", "jks", "keystore"].contains(&extension) => KEY,
        // A certificate can end the same way, and is public. Only the content tells.
        _ if extension == "pem" && head.is_empty() => KEY,
        // So can a presentation made with Keynote. That is a ZIP archive.
        _ if extension == "key"
            && !head.starts_with(b"PK\x03\x04")
            && !head.starts_with(b"-----BEGIN ") =>
        {
            KEY
        }
        _ => return None,
    };
    Some(known)
}

fn last_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase()
}
