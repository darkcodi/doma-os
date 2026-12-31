//! `git-credential-doma`: what Git asks when a server wants a password over https.
//! <https://git-scm.com/docs/git-credential#IOFMT>
//!
//! Git itself sends it, so it sees it. A server that everybody may read asks for none, and then nobody asks here.

use doma_keys::{Client, Find, Name, Refusal, Secret, Values, Wants, field, github};
use std::io::{Read, Write};
use zeroize::Zeroizing;

/// Its name in Git's settings: `helper = doma`.
pub const NAME: &str = "doma";
const LONGEST: u64 = 64 * 1024;
/// GitHub takes any name together with a token.
const ANY_NAME: &str = "x-access-token";

/// The origin of the entry for a server, such as `https://git.example.org`. See [`field::FROM`].
pub fn origin(server: &str) -> String {
    format!("git:{server}")
}

/// Answers one question. `Err` is a sentence for whoever reads what Git prints.
///
/// Git also says `store` and `erase` after each use. There is nothing to do then: only the owner puts something in or takes it out.
pub fn answer(
    words: &[String],
    from: impl Read,
    mut to: impl Write,
    connect: impl Fn() -> Result<Client, Refusal>,
) -> Result<(), String> {
    let mut said = Zeroizing::new(String::with_capacity(LONGEST as usize));
    let read = from.take(LONGEST).read_to_string(&mut said);
    read.map_err(|error| format!("Git can't be understood: {error}."))?;
    if words != ["get"] {
        return Ok(());
    }
    let of = |name: &str| {
        let mut lines = said.lines();
        lines.find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
    };
    let (Some(protocol), Some(host)) = (of("protocol"), of("host")) else {
        return Ok(());
    };
    let found = connect().and_then(|mut keys| {
        let names = keys.names()?;
        Ok((keys, names))
    });
    let found = match found {
        // Another helper can have the password, or somebody types it. What worked before Doma Keys goes on working.
        Err(why @ Refusal::Locked) => {
            let host = doma_guard::clean(host, 100);
            return Err(format!("{why} So Git gets no password for {host} from it."));
        }
        found => found.and_then(|(keys, names)| give(protocol, host, keys, &names)),
    };
    let values = match found {
        Ok(values) => values,
        // Git asks the next helper then, or the owner.
        Err(Refusal::NotThere | Refusal::NoSuchEntry | Refusal::OtherServer) => return Ok(()),
        Err(why) => {
            // Otherwise Git would ask for a name and a password, and an agent would sit there.
            let _ = to.write_all(b"quit=1\n");
            return Err(why.to_string());
        }
    };
    let value = |name: &str| {
        let mut values = values.iter();
        values
            .find(|(own, _)| own == name)
            .map(|(_, value)| value.reveal())
    };
    let user = value(field::USER).unwrap_or(ANY_NAME);
    let Some(token) = value(field::TOKEN) else {
        return Ok(());
    };
    // Somebody signs in there with another name.
    if of("username").is_some_and(|other| other != user && user != ANY_NAME) {
        return Ok(());
    }
    let user = of("username").unwrap_or(user);
    // They would be another line to Git.
    if [user, token]
        .iter()
        .any(|text| text.contains(['\n', '\r', '\0']))
    {
        return Err("The entry in Doma Keys has a line break in it.".into());
    }
    // Without a name and a password in it, no other helper writes this one into a file.
    let can_hide = said.lines().any(|line| line == "capability[]=authtype");
    let text = Zeroizing::new(match can_hide {
        true => format!(
            "capability[]=authtype\nauthtype=Basic\ncredential={}\nephemeral=1\n",
            *basic(user, token)
        ),
        false => format!("username={user}\npassword={token}\n"),
    });
    to.write_all(text.as_bytes())
        .map_err(|error| format!("Git doesn't listen: {error}."))
}

fn basic(user: &str, token: &str) -> Zeroizing<String> {
    use base64::Engine;
    let both = Zeroizing::new(format!("{user}:{token}"));
    let mut text = Zeroizing::new(String::with_capacity(both.len() * 2));
    base64::prelude::BASE64_STANDARD.encode_string(both.as_bytes(), &mut text);
    text
}

fn give(protocol: &str, host: &str, mut keys: Client, names: &[Name]) -> Result<Values, Refusal> {
    let own = origin(&format!("{protocol}://{host}"));
    let is_here = |from: &str| names.iter().any(|name| name.from == from);
    let (from, server) = match (is_here(&own), protocol, host) {
        (true, ..) => (own, host),
        // The token of `gh` works for Git, too. Whoever used it like that before goes on doing so, and `gh auth setup-git` is for both of these.
        (_, "https", "github.com" | "gist.github.com") => (github::TOKEN.into(), "github.com"),
        _ => return Err(Refusal::NoSuchEntry),
    };
    let find = || Find::From(from.clone());
    let wants = || Wants::Server {
        name: server.into(),
    };
    // With the name, if the entry has one. Whether it has is seen before anybody is asked.
    match keys.give(find(), &[field::USER, field::TOKEN], wants()) {
        Err(Refusal::NoSuchEntry) if is_here(&from) => keys.give(find(), &[field::TOKEN], wants()),
        answer => answer,
    }
}

/// For a name and a password that belong together.
pub fn entry(server: &str, user: &str, token: Secret) -> doma_keys::NewEntry {
    let title = doma_keys::host(server);
    doma_keys::NewEntry::token(title, &origin(server), server, token).with(field::USER, user)
}
