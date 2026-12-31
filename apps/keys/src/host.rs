//! The Git host of the owner's repository: which page there has its keys, and, with the token of `gh` in Doma Keys, putting a key there or
//! taking one away. Package 7.
//!
//! **This window never has the token.** It speaks to the same socket as `gh` (`/run/doma-keys/gh`), and what is behind that asks the owner
//! for each of these requests, puts the token in, and goes to GitHub.

use doma_keys::door;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// The owner's answer is a part of it.
const PATIENCE: Duration = Duration::from_secs(150);
/// A hundred keys fit many times over.
const LARGEST: u64 = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    GitHub {
        owner: String,
        name: String,
    },
    GitLab {
        site: String,
        path: String,
    },
    /// Codeberg, and other servers with Forgejo or Gitea, as far as their name says so.
    Forgejo {
        site: String,
        path: String,
    },
    /// Its name, or nothing for a folder.
    Other(String),
}

impl Host {
    pub fn of(address: &str) -> Host {
        let (server, path) = match address.split_once("://") {
            Some(("file", _)) => ("", ""),
            Some((_, rest)) => rest.split_once('/').unwrap_or((rest, "")),
            None if address.starts_with('/') => ("", ""),
            None => address.split_once(':').unwrap_or((address, "")),
        };
        let server = server.rsplit('@').next().unwrap_or(server);
        // A port of SSH isn't one of the website.
        let site = server.split(':').next().unwrap_or(server).to_lowercase();
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path).to_owned();
        let is_plain = |part: &str| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && !part.bytes().all(|b| b == b'.')
        };
        let parts: Vec<&str> = path.split('/').collect();
        if !is_plain(&site) || !parts.iter().all(|part| is_plain(part)) {
            return Host::Other(if is_plain(&site) { site } else { String::new() });
        }
        match (site.as_str(), &parts[..]) {
            ("github.com" | "ssh.github.com", [owner, name]) => Host::GitHub {
                owner: (*owner).into(),
                name: (*name).into(),
            },
            (_, [_, _, ..]) if site.starts_with("gitlab.") => Host::GitLab { site, path },
            (_, [_, _]) if site == "codeberg.org" || site.starts_with("git") => {
                Host::Forgejo { site, path }
            }
            _ => Host::Other(site),
        }
    }

    /// `GitHub`, `git.example.org`, or `your Git host`.
    pub fn name(&self) -> String {
        match self {
            Host::GitHub { .. } => "GitHub".into(),
            Host::GitLab { site, .. } if site == "gitlab.com" => "GitLab".into(),
            Host::Forgejo { site, .. } if site == "codeberg.org" => "Codeberg".into(),
            Host::GitLab { site, .. } | Host::Forgejo { site, .. } => site.clone(),
            Host::Other(site) if !site.is_empty() => site.clone(),
            Host::Other(_) => "your Git host".into(),
        }
    }

    /// The page on which a key gets to see only this repository.
    pub fn page_for_one(&self) -> Option<String> {
        Some(match self {
            Host::GitHub { owner, name } => {
                format!("https://github.com/{owner}/{name}/settings/keys/new")
            }
            Host::GitLab { site, path } => format!("https://{site}/{path}/-/settings/repository"),
            Host::Forgejo { site, path } => format!("https://{site}/{path}/settings/keys"),
            Host::Other(_) => return None,
        })
    }

    /// The page with the keys of the owner's computers.
    pub fn page_for_all(&self) -> Option<String> {
        Some(match self {
            Host::GitHub { .. } => "https://github.com/settings/keys".into(),
            Host::GitLab { site, .. } => format!("https://{site}/-/user_settings/ssh_keys"),
            Host::Forgejo { site, .. } => format!("https://{site}/user/settings/keys"),
            Host::Other(_) => return None,
        })
    }
}

/// The part of a line that is the key, without its sort and its name.
fn blob(line: &str) -> &str {
    line.split_whitespace().nth(1).unwrap_or_default()
}

struct Answer {
    status: u16,
    body: Value,
}

fn socket() -> Option<PathBuf> {
    door::folder().map(|folder| folder.join("gh"))
}

/// Whether Doma can do it by itself. The token has to be in Doma Keys, too.
pub fn is_reachable() -> bool {
    socket().is_some_and(|socket| socket.exists())
}

fn ask(method: &str, path: &str, body: Option<&Value>) -> Result<Answer, String> {
    let gone = |error: std::io::Error| {
        tracing::warn!("the way to GitHub: {error}");
        "GitHub can't be reached.".to_owned()
    };
    let socket = socket().ok_or("GitHub can't be reached.")?;
    let mut stream = UnixStream::connect(socket).map_err(gone)?;
    stream.set_read_timeout(Some(PATIENCE)).map_err(gone)?;
    let body = body.map(Value::to_string).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: api.github.com\r\nUser-Agent: doma-keys\r\nAccept: application/vnd.github+json\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(gone)?;
    let mut answer = Vec::new();
    stream
        .take(LARGEST)
        .read_to_end(&mut answer)
        .map_err(gone)?;
    parse(&answer).ok_or_else(|| "GitHub gave an odd answer.".into())
}

fn parse(answer: &[u8]) -> Option<Answer> {
    let end = answer.windows(4).position(|part| part == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&answer[..end]).ok()?;
    let mut body = answer[end + 4..].to_vec();
    let status = head.split(' ').nth(1)?.parse().ok()?;
    let is_in_pieces = head.lines().any(|line| {
        let line = line.to_ascii_lowercase();
        line.starts_with("transfer-encoding:") && line.contains("chunked")
    });
    if is_in_pieces {
        body = together(&body)?;
    }
    // GitHub says nothing after it has deleted something.
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Some(Answer { status, body })
}

fn together(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut whole = Vec::new();
    loop {
        let end = rest.windows(2).position(|part| part == b"\r\n")?;
        let size = std::str::from_utf8(&rest[..end]).ok()?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[end + 2..];
        if size == 0 {
            return Some(whole);
        }
        whole.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

/// Why it didn't work. What Doma says itself on the way there comes as text, too.
fn refused(answer: &Answer) -> String {
    let said = answer.body["message"].as_str().unwrap_or_default();
    match answer.status {
        401 => "The token of gh isn't valid any more. Do it on the page.".into(),
        403 | 404 => {
            "The token of gh may not do that. Do it on the page of GitHub, and click here afterwards."
                .into()
        }
        _ if said.is_empty() => format!("GitHub said no ({}).", answer.status),
        _ => format!("GitHub said: {}", doma_guard::clean(said, 120)),
    }
}

/// Lets the words read this repository, and nothing else.
pub fn add(owner: &str, name: &str, line: &str) -> Result<(), String> {
    let key =
        json!({ "title": "Doma: the paper with the 24 words", "key": line, "read_only": true });
    let answer = ask("POST", &format!("/repos/{owner}/{name}/keys"), Some(&key))?;
    let is_there = answer.status == 422 && answer.body.to_string().contains("already in use");
    match answer.status {
        200..=299 => Ok(()),
        _ if is_there => Ok(()),
        _ => Err(refused(&answer)),
    }
}

/// Takes the key of a computer away, from the account and from this repository. `false` if GitHub doesn't know it.
pub fn take_away(owner: &str, name: &str, line: &str) -> Result<bool, String> {
    let mut found = false;
    let places = [
        "/user/keys".to_owned(),
        format!("/repos/{owner}/{name}/keys"),
    ];
    let mut trouble = None;
    for place in places {
        let keys = ask("GET", &format!("{place}?per_page=100"), None)?;
        if keys.status != 200 {
            trouble.get_or_insert(refused(&keys));
            continue;
        }
        let known = keys.body.as_array().map(Vec::as_slice).unwrap_or_default();
        for key in known {
            let is_it = blob(key["key"].as_str().unwrap_or_default()) == blob(line);
            if let Some(id) = key["id"].as_u64().filter(|_| is_it) {
                let gone = ask("DELETE", &format!("{place}/{id}"), None)?;
                if !(200..=299).contains(&gone.status) {
                    return Err(refused(&gone));
                }
                found = true;
            }
        }
    }
    match trouble {
        Some(why) if !found => Err(why),
        _ => Ok(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_to_the_right_pages() {
        let github = Host::GitHub {
            owner: "sam".into(),
            name: "doma".into(),
        };
        for address in [
            "git@github.com:sam/doma.git",
            "ssh://git@github.com/sam/doma.git",
            "ssh://git@ssh.github.com:443/sam/doma",
            "https://github.com/sam/doma/",
        ] {
            assert_eq!(Host::of(address), github, "{address}");
        }
        assert_eq!(
            github.page_for_one().unwrap(),
            "https://github.com/sam/doma/settings/keys/new"
        );
        let gitlab = Host::of("git@gitlab.example.org:team/sub/doma.git");
        assert_eq!(gitlab.name(), "gitlab.example.org");
        assert_eq!(
            gitlab.page_for_one().unwrap(),
            "https://gitlab.example.org/team/sub/doma/-/settings/repository"
        );
        assert_eq!(Host::of("git@codeberg.org:sam/doma.git").name(), "Codeberg");
        for (odd, name) in [
            ("nas:doma.git", "nas"),
            ("/media/usb/doma.git", "your Git host"),
            ("file:///media/usb/doma.git", "your Git host"),
            ("git@github.com:sam/../x", "github.com"),
            ("https://github.com/sam/a?b", "github.com"),
        ] {
            let host = Host::of(odd);
            assert_eq!(host.name(), name, "{odd}");
            assert_eq!(host.page_for_all(), None, "{odd}");
        }
    }

    #[test]
    fn an_answer_can_come_in_pieces_and_can_be_nonsense() {
        let whole = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]";
        assert_eq!(parse(whole).unwrap().body, json!([]));
        let pieces = b"HTTP/1.1 201 Created\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{\"a\r\n5;x\r\n\": 1}\r\n0\r\n\r\n";
        let answer = parse(pieces).unwrap();
        assert_eq!((answer.status, &answer.body["a"]), (201, &json!(1)));
        assert_eq!(
            parse(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap().body,
            Value::Null
        );
        for odd in [
            &b""[..],
            b"HTTP/1.1",
            b"HTTP/1.1 x\r\n\r\n",
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\nx",
        ] {
            assert!(parse(odd).is_none());
        }
    }
}
