//! Files with a password for each server: those of Docker and Git.

use super::{At, Beside, Left, Needs, Odd, Taken, UNREADABLE, odd};
use crate::Secret;
use crate::outside::{Entry, Sort};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

/// `{"auths": {"ghcr.io": {"auth": "..."}}}`, where `auth` is `name:password` in Base64.
pub(super) fn docker(at: &At, text: &str) -> Result<Taken, Odd> {
    let Ok(Value::Object(mut file)) = serde_json::from_str(text) else {
        return odd(UNREADABLE);
    };
    let mut entries = Vec::new();
    if let Some(Value::Object(servers)) = file.get_mut("auths") {
        for (server, value) in servers.iter_mut() {
            let Some(own) = value.as_object_mut() else {
                continue;
            };
            if let Some((user, secret)) = sign_in(own) {
                // Podman asks a helper only for a whole server.
                if at.path.contains("containers") && server.contains('/') {
                    return odd(
                        "One of the passwords in it is only for a part of a server, and Podman reads those only in this file.",
                    );
                }
                entries.push(Entry {
                    sort: Sort::Token,
                    name: format!("Docker {}", host(server)),
                    purpose: format!("docker:{server}"),
                    user: Some(user),
                    values: vec![("password".into(), secret)],
                    note: at.note(),
                    was_in: at.short(),
                });
                ["auth", "username", "password", "identitytoken"]
                    .iter()
                    .for_each(|name| drop(own.remove(*name)));
            }
        }
    }
    let helpers = file
        .entry("credHelpers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(helpers) = helpers.as_object_mut() else {
        return odd(UNREADABLE);
    };
    for entry in &entries {
        helpers.insert(entry.purpose["docker:".len()..].into(), "doma".into());
    }
    let left = pretty(&Value::Object(file), text);
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs: Needs::Nothing,
    })
}

fn sign_in(own: &Map<String, Value>) -> Option<(String, Secret)> {
    let of = |name: &str| {
        own.get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    // Docker expects this name for a token that isn't a password.
    if let Some(token) = of("identitytoken") {
        return Some(("<token>".into(), Secret::new(token)));
    }
    if let (Some(user), Some(password)) = (of("username"), of("password")) {
        return Some((user.into(), Secret::new(password)));
    }
    let auth = Zeroizing::new(STANDARD.decode(of("auth")?.trim()).ok()?);
    let (user, password) = std::str::from_utf8(&auth).ok()?.split_once(':')?;
    // Docker puts zeros at the end sometimes.
    Some((user.into(), Secret::new(password.trim_end_matches('\0'))))
        .filter(|(_, password)| !password.reveal().is_empty())
}

/// `https://index.docker.io/v1/` is Docker's own server.
fn host(server: &str) -> &str {
    let host = server.split_once("://").map_or(server, |(_, rest)| rest);
    host.split('/').next().unwrap_or(host)
}

/// JSON with the indentation that the file had.
fn pretty(value: &Value, before: &str) -> String {
    let second = before.lines().nth(1).unwrap_or("\t");
    let indent = &second[..second.len() - second.trim_start().len()];
    let mut out = Vec::new();
    let how = serde_json::ser::PrettyFormatter::with_indent(if indent.is_empty() {
        b"\t"
    } else {
        indent.as_bytes()
    });
    value
        .serialize(&mut serde_json::Serializer::with_formatter(&mut out, how))
        .expect("JSON can be written into memory");
    out.push(b'\n');
    String::from_utf8(out).expect("JSON is text")
}

/// `https://sam:ghp_...@github.com/path`: the address without the key, the user, and the key.
struct Address {
    /// `https://github.com`
    server: String,
    path: String,
    user: String,
    secret: Secret,
}

fn address(text: &str) -> Option<Address> {
    let (protocol, rest) = text.split_once("://")?;
    if !matches!(protocol, "http" | "https") {
        return None;
    }
    let (host, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let (sign_in, host) = host.rsplit_once('@')?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]_".contains(&b))
    {
        return None;
    }
    let (user, secret) = match sign_in.split_once(':') {
        Some((user, secret)) if !secret.is_empty() && secret != "x-oauth-basic" => (user, secret),
        // A token alone. GitHub takes any name with it.
        Some((token, _)) => ("x-access-token", token),
        None => ("x-access-token", sign_in),
    };
    Some(Address {
        server: format!("{protocol}://{host}"),
        path: path.into(),
        user: plain(user)?.reveal().into(),
        secret: plain(secret)?,
    })
}

/// `%40` is an `@` there.
fn plain(text: &str) -> Option<Secret> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let digit = |byte: Option<u8>| char::from(byte?).to_digit(16);
                (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8
            }
            byte => byte,
        });
    }
    let text = std::str::from_utf8(&out).ok()?;
    // They would be another line to Git.
    (!text.contains(['\n', '\0', '\r'])).then(|| Secret::new(text))
}

fn for_git(at: &At, address: Address) -> Entry {
    Entry {
        sort: Sort::Token,
        name: host(&address.server).into(),
        purpose: format!("git:{}", address.server),
        user: Some(address.user),
        values: vec![("password".into(), address.secret)],
        note: at.note(),
        was_in: at.short(),
    }
}

/// One address in each line.
pub(super) fn git(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    for line in text.split_inclusive('\n') {
        match address(line.trim()) {
            Some(address) => entries.push(for_git(at, address)),
            None => left += line,
        }
    }
    let left = match left.trim().is_empty() {
        true => Left::Gone(Beside::Nothing),
        false => Left::Text(left),
    };
    let needs = Needs::Git(servers(&entries));
    Ok(Taken {
        entries,
        left,
        needs,
    })
}

fn servers(entries: &[Entry]) -> Vec<String> {
    let mut servers: Vec<String> = entries
        .iter()
        .map(|entry| entry.purpose["git:".len()..].into())
        .collect();
    servers.sort();
    servers.dedup();
    servers
}

/// `url = https://ghp_...@github.com/sam/shop` in the settings of a project.
pub(super) fn git_address(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = String::new();
    for line in text.split_inclusive('\n') {
        let found = line.split_once('=').and_then(|(name, value)| {
            let is_address = matches!(name.trim(), "url" | "pushurl");
            address(value.trim())
                .filter(|_| is_address)
                .map(|address| (name, address))
        });
        // A name alone, as in `https://sam@example.org`, is no key.
        let is_key = |address: &Address| {
            address.user != "x-access-token" || address.secret.reveal().len() >= 20
        };
        match found.filter(|(_, address)| is_key(address)) {
            Some((name, address)) => {
                left += &format!("{name}= {}{}\n", address.server, address.path);
                let entry = for_git(at, address);
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
            None => left += line,
        }
    }
    let needs = Needs::Git(servers(&entries));
    Ok(Taken {
        entries,
        left: Left::Text(left),
        needs,
    })
}

/// Git's settings, in which Doma Keys has the password for this server. The empty line has Git forget all others for it, or it would
/// hand the password over to them, and `store` writes it into a file again.
pub(crate) fn git_settings(text: &str, server: &str) -> String {
    let own = format!("[credential \"{server}\"]\n\thelper =\n\thelper = doma\n");
    if text.contains(&own) {
        return text.into();
    }
    let gap = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{text}{gap}{own}")
}

/// What Docker expects to read.
pub(crate) fn docker_answer(server: &str, user: &str, secret: &Secret) -> Zeroizing<String> {
    Zeroizing::new(
        json!({ "ServerURL": server, "Username": user, "Secret": secret.reveal() }).to_string(),
    )
}
