//! Files with a name and a value in each line: those of AWS, npm, PyPI and `gh`.

use super::{At, Left, Needs, Odd, Taken, went};
use crate::outside::{Entry, Sort};
use crate::{Secret, Way};

/// `[section]`.
fn section(line: &str) -> Option<&str> {
    let line = line.trim();
    line.strip_prefix('[')?
        .split_once(']')
        .map(|(name, _)| name.trim())
}

/// `name = value`. Comments are none.
fn setting(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.starts_with(['#', ';', '[']) {
        return None;
    }
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim())).filter(|(_, value)| !value.is_empty())
}

/// A value that stands somewhere else, as in `${NPM_TOKEN}`.
fn is_elsewhere(value: &str) -> bool {
    value.starts_with('$')
}

fn token(at: &At, name: String, purpose: String, values: Vec<(String, Secret)>) -> Entry {
    Entry {
        sort: Sort::Token,
        name,
        purpose,
        user: None,
        values,
        public: None,
        note: at.note(),
    }
}

pub(super) fn aws(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    let mut profile = String::from("default");
    for line in text.split_inclusive('\n') {
        if let Some(name) = section(line) {
            profile = name.into();
        }
        match setting(line) {
            Some((name, value))
                if matches!(
                    name,
                    "aws_access_key_id" | "aws_secret_access_key" | "aws_session_token"
                ) =>
            {
                let purpose = format!("aws:{profile}");
                let value = (name.to_ascii_uppercase(), Secret::new(value));
                match entries.iter_mut().find(|entry| entry.purpose == purpose) {
                    Some(entry) => entry.values.push(value),
                    None => {
                        left += &went("#", "The key");
                        left.push('\n');
                        entries.push(token(at, format!("AWS {profile}"), purpose, vec![value]));
                    }
                }
            }
            _ => left += line,
        }
    }
    let profiles: Vec<String> = entries
        .iter()
        .map(|entry| entry.purpose["aws:".len()..].into())
        .collect();
    // It stands in a command later.
    let is_odd = |name: &String| {
        name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-@/+:".contains(c))
    };
    if profiles.iter().any(is_odd) {
        return super::odd(
            "The name of a profile in it has letters that can't stand in a command.",
        );
    }
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Aws(profiles),
    })
}

/// The settings of AWS, in which this profile gets its key from Doma Keys. Nothing if it gets one from another program already.
pub(crate) fn aws_settings(text: &str, profile: &str) -> Option<String> {
    let head = match profile {
        "default" => "default".into(),
        name => format!("profile {name}"),
    };
    let command = match profile.contains(' ') {
        true => format!("doma-aws-key \"{profile}\""),
        false => format!("doma-aws-key {profile}"),
    };
    let is_ours = |line: &str| {
        section(line).is_some_and(|name| name.split_whitespace().eq(head.split_whitespace()))
    };
    let mut out = String::new();
    let (mut inside, mut done) = (false, false);
    for line in text.lines() {
        if section(line).is_some() {
            inside = is_ours(line);
        } else if inside && let Some(("credential_process", value)) = setting(line) {
            if value != command {
                return None;
            }
            // It stands there already, from a move that was stopped.
            return Some(text.into());
        }
        out += line;
        out.push('\n');
        if inside && !done && section(line).is_some() {
            out += &format!("credential_process = {command}\n");
            done = true;
        }
    }
    if !done {
        let gap = if out.is_empty() { "" } else { "\n" };
        out += &format!("{gap}[{head}]\ncredential_process = {command}\n");
    }
    Some(out)
}

/// `//registry.npmjs.org/:_authToken=...`
pub(super) fn npm(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    for line in text.split_inclusive('\n') {
        let found = setting(line).filter(|(name, value)| {
            let word = name.rsplit(':').next().unwrap_or(name);
            matches!(word, "_authToken" | "_auth" | "_password") && !is_elsewhere(value)
        });
        let Some((name, value)) = found else {
            left += line;
            continue;
        };
        let server = name
            .trim_start_matches('/')
            .split("/:")
            .next()
            .filter(|_| name.starts_with("//"))
            .unwrap_or("registry.npmjs.org");
        let value = value.trim_matches('"');
        entries.push(token(
            at,
            format!("npm {server}"),
            format!("npm:{server}"),
            vec![(format!("npm_config_{name}"), Secret::new(value))],
        ));
        left += &went("#", "The token");
        left.push('\n');
    }
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Nothing,
    })
}

/// `[pypi]` with `username = __token__` and `password = pypi-...`.
pub(super) fn pypi(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    let (mut server, mut user) = (String::from("pypi"), None);
    for line in text.split_inclusive('\n') {
        if let Some(name) = section(line) {
            (server, user) = (name.into(), None);
        }
        match setting(line) {
            Some(("password", value)) => {
                let mut values = vec![("TWINE_PASSWORD".to_owned(), Secret::new(value))];
                values.extend(
                    user.take()
                        .map(|user: String| ("TWINE_USERNAME".into(), Secret::new(user))),
                );
                entries.push(token(
                    at,
                    format!("PyPI {server}"),
                    format!("pypi:{server}"),
                    values,
                ));
                left += &went("#", "The password");
                left.push('\n');
            }
            other => {
                if let Some(("username", value)) = other {
                    user = Some(value.into());
                }
                left += line;
            }
        }
    }
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Nothing,
    })
}

/// `gh` wants a word there, or it says that nobody is signed in. Doma Keys puts the token into each request.
const IN_DOMA_KEYS: &str = "kept-in-doma-keys";

/// ```yaml
/// github.com:
///     users:
///         sam:
///             oauth_token: gho_...
///     oauth_token: gho_...
/// ```
pub(super) fn github(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    let mut host = String::from("github.com");
    for line in text.split_inclusive('\n') {
        let is_head = !line.starts_with([' ', '\t', '#', '\n']);
        if let Some(name) = line.trim_end().strip_suffix(':').filter(|_| is_head) {
            host = name.trim_matches('"').into();
        }
        let token_of = line
            .trim()
            .strip_prefix("oauth_token:")
            .map(|value| value.trim().trim_matches('"'))
            .filter(|value| !value.is_empty() && *value != IN_DOMA_KEYS);
        let Some(value) = token_of else {
            left += line;
            continue;
        };
        let new = token(
            at,
            host.clone(),
            format!("gh:{host}"),
            vec![("GH_TOKEN".into(), Secret::new(value))],
        );
        left += &line.replace(value, IN_DOMA_KEYS);
        // The active user's stands there twice.
        if !entries.iter().any(|entry| entry.values == new.values) {
            entries.push(new);
        }
    }
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Vault(Way::GitHub),
    })
}
