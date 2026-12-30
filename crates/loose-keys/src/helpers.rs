//! What programs expect of a helper that gives them a key: AWS of `credential_process`, Docker of `docker-credential-doma`, and Git of
//! `git-credential-doma`. The programs are in `services/key-helpers`. Doma Keys asks the owner, not they.

use crate::Secret;
use crate::kinds;
use crate::outside::{Entry, Kept, Sort, Trouble};
use std::io::{self, Read, Write};
use zeroize::Zeroizing;

/// Nothing that these programs say is longer.
const MOST: u64 = 64 * 1024;

/// The part of Doma Keys that hands out a key.
pub trait Gives {
    /// The entry with this purpose, such as `docker:ghcr.io`, or nothing if there is none. The owner can say no, and that is a
    /// [`Trouble`].
    fn give(&mut self, purpose: &str) -> Result<Option<Given>, Trouble>;
    fn keep(&mut self, entry: &Entry) -> Result<Kept, Trouble>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub user: Option<String>,
    pub values: Vec<(String, Secret)>,
}

impl Given {
    fn value(&self, name: &str) -> Option<&Secret> {
        self.values
            .iter()
            .find(|(own, _)| own == name)
            .map(|(_, value)| value)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("{0}")]
    Vault(#[from] Trouble),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Other(String),
}

fn other<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused::Other(why.into()))
}

fn listen(input: &mut dyn Read) -> Result<Zeroizing<String>, Refused> {
    let mut text = Zeroizing::new(String::with_capacity(MOST as usize));
    input.take(MOST).read_to_string(&mut text)?;
    Ok(text)
}

/// `doma-aws-key PROFILE`
pub fn aws(words: &[String], out: &mut dyn Write, vault: &mut dyn Gives) -> Result<(), Refused> {
    let [profile] = words else {
        return other("Say which profile: doma-aws-key default");
    };
    let Some(given) = vault.give(&format!("aws:{profile}"))? else {
        return other("Doma Keys has no key for this profile of AWS.");
    };
    let (Some(id), Some(secret)) = (
        given.value("AWS_ACCESS_KEY_ID"),
        given.value("AWS_SECRET_ACCESS_KEY"),
    ) else {
        return other("The entry in Doma Keys needs AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY.");
    };
    let mut answer = serde_json::json!({ "Version": 1, "AccessKeyId": id.reveal(), "SecretAccessKey": secret.reveal() });
    if let Some(token) = given.value("AWS_SESSION_TOKEN") {
        answer["SessionToken"] = token.reveal().into();
    }
    Ok(writeln!(out, "{}", *Zeroizing::new(answer.to_string()))?)
}

/// `docker-credential-doma get`, `store`, `erase` or `list`.
pub fn docker(
    words: &[String],
    input: &mut dyn Read,
    out: &mut dyn Write,
    vault: &mut dyn Gives,
) -> Result<(), Refused> {
    match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["get"] => {
            let server = listen(input)?;
            let server = server.trim();
            let given = vault.give(&format!("docker:{server}"))?;
            let given = given.as_ref().and_then(|given| {
                Some((
                    given.user.as_deref().unwrap_or_default(),
                    given.value("password")?,
                ))
            });
            let Some((user, secret)) = given else {
                // Docker knows these words, and goes on without a password.
                writeln!(out, "credentials not found in native keychain")?;
                return other("credentials not found in native keychain");
            };
            Ok(writeln!(
                out,
                "{}",
                *kinds::docker_answer(server, user, secret)
            )?)
        }
        ["store"] => {
            let text = listen(input)?;
            let told: serde_json::Value =
                serde_json::from_str(&text).or_else(|_| other("That isn't what Docker says."))?;
            let of = |name: &str| told[name].as_str().filter(|value| !value.is_empty());
            let (Some(server), Some(user), Some(secret)) =
                (of("ServerURL"), of("Username"), of("Secret"))
            else {
                return other("That isn't what Docker says.");
            };
            let entry = Entry {
                sort: Sort::Token,
                name: format!("Docker {}", crate::words::clean(server)),
                purpose: format!("docker:{server}"),
                user: Some(user.into()),
                values: vec![("password".into(), Secret::new(secret))],
                public: None,
                note: "From docker login.".into(),
            };
            vault.keep(&entry)?;
            Ok(())
        }
        // Only the owner takes something out of Doma Keys.
        ["erase"] => listen(input).map(drop),
        ["list"] => Ok(writeln!(out, "{{}}")?),
        _ => other("Docker starts this program by itself."),
    }
}

/// `git-credential-doma get`. Git also says `store` and `erase` after each use, and there is nothing to do then.
pub fn git(
    words: &[String],
    input: &mut dyn Read,
    out: &mut dyn Write,
    vault: &mut dyn Gives,
) -> Result<(), Refused> {
    if words != ["get"] {
        return listen(input).map(drop);
    }
    let text = listen(input)?;
    let of = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
    };
    let (Some(protocol), Some(host)) = (of("protocol"), of("host")) else {
        return Ok(());
    };
    let Some(given) = vault.give(&format!("git:{protocol}://{host}"))? else {
        return Ok(());
    };
    // Somebody signs in there with another name.
    let is_other =
        of("username").is_some_and(|user| given.user.as_deref().is_some_and(|own| own != user));
    let Some(secret) = given.value("password").filter(|_| !is_other) else {
        return Ok(());
    };
    let user = given.user.as_deref().unwrap_or("x-access-token");
    if [user, secret.reveal()]
        .iter()
        .any(|text| text.contains(['\n', '\0']))
    {
        return other("The entry in Doma Keys has a line break in it.");
    }
    let answer = Zeroizing::new(format!("username={user}\npassword={}\n", secret.reveal()));
    Ok(out.write_all(answer.as_bytes())?)
}
