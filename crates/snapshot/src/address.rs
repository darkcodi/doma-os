//! What an address means, and which ones are refused before anything is contacted.
//!
//! Git can be talked into running programs by its address alone (`ext::sh -c …`, `-oProxyCommand=…`). So an
//! address is taken apart here, and Git only ever sees the four kinds in [`Remote`].

use crate::{Error, Source, bundle};
use percent_encoding::percent_decode_str;
use std::io::Read;
use std::path::{Path, PathBuf};
use url::Url;

/// Guesses what kind of source an argument is: a path, a repository or a link. Contacts nobody.
///
/// Understood are paths, `https://` links, the addresses of repositories (`https://….git`, `ssh://…`,
/// `git@host:owner/repo.git`, `github:owner/repo`) and what the address bar shows on the usual Git hosts, such
/// as `https://github.com/owner/repo/tree/main`. `#` names a branch, tag or commit: `….git#main`.
pub fn parse_source(argument: &str) -> Result<Source, Error> {
    let argument = argument.trim();
    if argument.is_empty() {
        return Err(refused("Name a file, a folder, a repository or a link."));
    }
    no_control_characters(argument)?;
    // What is on the disk wins. A file may well be called `notes:2026`.
    if let Some(path) = on_disk(argument)? {
        return local(&path);
    }
    if let Some(source) = remote_source(argument)? {
        return Ok(source);
    }
    let mut message = format!("There is no file or folder at {argument}.");
    let host = argument.split('/').next().unwrap_or_default();
    if argument.contains('/') && host.contains('.') && !host.starts_with('.') {
        message += &format!(" For a link, write https://{argument}");
    }
    Err(refused(message))
}

fn refused(message: impl Into<String>) -> Error {
    Error::Source(message.into())
}

fn no_control_characters(address: &str) -> Result<(), Error> {
    if address.chars().any(char::is_control) {
        return Err(refused(
            "The address contains characters that can't be shown. Copy it again.",
        ));
    }
    Ok(())
}

/// The absolute path, if there is something. A shell expands `~`, a text field doesn't.
fn on_disk(argument: &str) -> Result<Option<PathBuf>, Error> {
    let path = match (argument.strip_prefix('~'), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            Path::new(&home).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(argument),
    };
    // Recorded with the snapshot, where a relative path would mean nothing.
    let path = std::path::absolute(&path).map_err(Error::io(&path))?;
    match std::fs::metadata(&path) {
        Ok(_) => Ok(Some(path)),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(Error::io(&path)(error))
        }
        Err(_) => Ok(None),
    }
}

fn local(path: &Path) -> Result<Source, Error> {
    let metadata = std::fs::metadata(path).map_err(Error::io(path))?;
    let path = path.to_path_buf();
    if metadata.is_dir() {
        if is_bare_repository(&path) {
            return Ok(Source::Repository {
                url: path_as_text(&path)?.into(),
                revision: None,
                entry: None,
            });
        }
        return Ok(Source::Folder { path, entry: None });
    }
    if !metadata.is_file() {
        return Err(refused(format!(
            "{} is neither a file nor a folder.",
            path.display()
        )));
    }
    if path.extension().is_some_and(|e| e == "toml") {
        return Ok(Source::File { path });
    }
    let mut head = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(HEAD).read_to_end(&mut head))
        .map_err(Error::io(&path))?;
    match kind_of(&head) {
        Kind::Bundle => Ok(Source::Bundle { path }),
        Kind::Text => Ok(Source::File { path }),
        Kind::Page | Kind::Other => Err(refused(format!(
            "{} is neither a profile nor a bundle.",
            path.display()
        ))),
    }
}

/// How much of a file [`kind_of`] wants to see.
pub(crate) const HEAD: u64 = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Bundle,
    /// Could be TOML.
    Text,
    /// A web page, which is what most servers send when they don't have a file.
    Page,
    Other,
}

/// What a file is, by its first bytes. Names and content types are often wrong.
pub(crate) fn kind_of(head: &[u8]) -> Kind {
    if bundle::is_bundle(head) {
        return Kind::Bundle;
    }
    let text = match std::str::from_utf8(head) {
        Ok(text) => text,
        // The end may have been cut off in the middle of a character.
        Err(error) if error.error_len().is_none() => {
            std::str::from_utf8(&head[..error.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Kind::Other,
    };
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        Kind::Other
    } else if text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
    {
        Kind::Page
    } else {
        Kind::Text
    }
}

fn is_bare_repository(path: &Path) -> bool {
    path.join("HEAD").is_file() && path.join("objects").is_dir() && path.join("refs").is_dir()
}

pub(crate) fn path_as_text(path: &Path) -> Result<&str, Error> {
    path.to_str().ok_or_else(|| {
        refused(format!(
            "{} has a name that isn't valid text. Rename it first.",
            path.display()
        ))
    })
}

/// A repository or link, or `None` if the text looks like neither.
pub(crate) fn remote_source(address: &str) -> Result<Option<Source>, Error> {
    no_control_characters(address)?;
    if let Some((helper, _)) = address.split_once("::")
        && !helper.is_empty()
        && helper
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return Err(refused(format!(
            "Doma doesn't open {helper}:: addresses, because Git would run a program for them."
        )));
    }
    if let Some(source) = short_form(address)? {
        return Ok(Some(source));
    }
    let (address, repository) = match address.strip_prefix("git+") {
        Some(rest) => (rest, true),
        None => (address, false),
    };
    if let Some((scheme, _)) = address.split_once("://") {
        return match scheme.to_ascii_lowercase().as_str() {
            "https" | "http" => web_source(address, repository).map(Some),
            "ssh" => ssh_source(address).map(Some),
            "file" => Err(refused(format!(
                "Give the path itself, without file://: {}",
                percent_decode_str(&address["file://".len()..]).decode_utf8_lossy()
            ))),
            _ => Err(refused(format!(
                "Doma doesn't open {scheme}:// addresses. Use one that starts with https:// or ssh://."
            ))),
        };
    }
    // `git@host:owner/repo.git`. As in Git, a slash before the colon makes it a path.
    if let Some((host, _)) = address.split_once(':')
        && !host.contains('/')
        && !host.is_empty()
    {
        return ssh_source(address).map(Some);
    }
    Ok(None)
}

/// `github:owner/repo` and `github:owner/repo/branch`, as in a flake.
fn short_form(address: &str) -> Result<Option<Source>, Error> {
    let Some((name, rest)) = address.split_once(':') else {
        return Ok(None);
    };
    let host = match name {
        "github" => "github.com",
        "gitlab" => "gitlab.com",
        "codeberg" => "codeberg.org",
        "sourcehut" => "git.sr.ht",
        _ => return Ok(None),
    };
    let (rest, named) = split_revision(rest);
    let mut parts = rest.splitn(3, '/');
    let (Some(owner), Some(repository)) = (
        parts.next().filter(|p| !p.is_empty()),
        parts.next().filter(|p| !p.is_empty()),
    ) else {
        return Err(refused(format!(
            "{address} is incomplete. Write {name}:owner/repository."
        )));
    };
    let revision = named.or_else(|| parts.next().filter(|p| !p.is_empty()).map(str::to_owned));
    let url = format!("https://{host}/{owner}/{repository}");
    web_url(&url)?;
    Ok(Some(Source::Repository {
        url,
        revision,
        entry: None,
    }))
}

/// Takes `#revision` off the end.
fn split_revision(address: &str) -> (&str, Option<String>) {
    match address.split_once('#') {
        Some((rest, revision)) => (
            rest,
            Some(
                percent_decode_str(revision)
                    .decode_utf8_lossy()
                    .into_owned(),
            )
            .filter(|r| !r.is_empty()),
        ),
        None => (address, None),
    }
}

/// Checks an address on the web. HTTPS only, except for this computer itself, where nobody can listen in.
pub(crate) fn web_url(address: &str) -> Result<Url, Error> {
    no_control_characters(address)?;
    let url = Url::parse(address)
        .map_err(|error| refused(format!("{address} isn't a valid address: {error}.")))?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none_or(str::is_empty) {
        return Err(refused(format!(
            "{address} isn't an address on the web. Use one that starts with https://."
        )));
    }
    if url.scheme() == "http" && !this_computer(&url) {
        return Err(refused(format!(
            "Anyone on the way could change what http:// delivers. Use https{}",
            &url.as_str()["http".len()..]
        )));
    }
    // `https://github.com@example.org/` leads to example.org. And a password would end up in the snapshot.
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refused(format!(
            "The address holds a user name or password for {}. Leave out the part before the @.",
            url.host_str().unwrap_or_default()
        )));
    }
    Ok(url)
}

pub(crate) fn this_computer(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// A link, or a repository if the address says so.
fn web_source(address: &str, repository: bool) -> Result<Source, Error> {
    let url = web_url(address)?;
    if let Some(source) = forge(&url) {
        return Ok(source);
    }
    if repository {
        let (revision, entry) = asked_for(&url);
        return Ok(Source::Repository {
            url: plain(&url),
            revision,
            entry,
        });
    }
    // Something else may still turn out to be a repository when it is opened.
    Ok(Source::Link { url: url.into() })
}

/// The address without `?…` and `#…`.
pub(crate) fn plain(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.as_str().trim_end_matches('/').to_owned()
}

/// The revision and entry file named by `#main` or, as in a flake, `?ref=main&rev=…&dir=…`.
pub(crate) fn asked_for(url: &Url) -> (Option<String>, Option<String>) {
    let query = |name: &str| {
        url.query_pairs()
            .find(|(key, value)| key == name && !value.is_empty())
            .map(|(_, value)| value.into_owned())
    };
    let fragment = url
        .fragment()
        .filter(|f| !f.is_empty())
        .map(|f| percent_decode_str(f).decode_utf8_lossy().into_owned());
    let revision = query("rev").or(fragment).or_else(|| query("ref"));
    let entry = query("dir").map(|folder| format!("{}/doma.toml", folder.trim_matches('/')));
    (revision, entry)
}

/// Repositories by their address alone: `.git` at the end, or what the address bar shows on a Git host.
fn forge(url: &Url) -> Option<Source> {
    let parts: Vec<String> = url
        .path_segments()?
        .filter(|part| !part.is_empty())
        .map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned())
        .collect();
    let host = url.host_str()?;
    let word = |index: usize| parts.get(index).map(String::as_str);
    let after = |index: usize| (parts.len() > index).then(|| parts[index..].join("/"));

    // How many parts name the repository, and what comes after them: `main/profiles/amber`, for example. Where
    // the branch ends is only known once the repository has been asked.
    let (length, revision) = if let Some(dash) = parts.iter().position(|p| p == "-")
        && dash >= 2
    {
        // GitLab, on any host.
        match word(dash + 1)? {
            "tree" | "blob" | "commit" | "tags" => (dash, after(dash + 2)),
            _ => return None,
        }
    } else if let Some(end) = parts
        .iter()
        .position(|p| p.ends_with(".git") && p.len() > 4)
    {
        match (word(end + 1), word(end + 2)) {
            (None, _) => (end + 1, None),
            _ => return None,
        }
    } else {
        match host {
            "github.com" | "www.github.com" => match (word(2), word(3)) {
                (None, _) => (2, None),
                (Some("tree" | "blob" | "commit"), Some(_)) => (2, after(3)),
                (Some("releases"), Some("tag")) => (2, after(4)),
                _ => return None,
            },
            "gitlab.com" => (parts.len(), None),
            "git.sr.ht" => match (word(2), word(3)) {
                (None, _) => (2, None),
                (Some("commit"), Some(_)) => (2, after(3)),
                (Some("tree"), Some(revision)) => match (word(4), after(5)) {
                    (Some("item"), Some(path)) => (2, Some(format!("{revision}/{path}"))),
                    _ => (2, Some(revision.to_owned())),
                },
                _ => return None,
            },
            "bitbucket.org" => match (word(2), word(3)) {
                (None, _) => (2, None),
                (Some("src" | "commits"), Some(_)) => (2, after(3)),
                _ => return None,
            },
            // Forgejo and Gitea, on any host.
            _ => match (word(2), word(3), word(4)) {
                (None, ..) if matches!(host, "codeberg.org" | "gitea.com") => (2, None),
                (Some("src"), Some("branch" | "commit" | "tag"), Some(_)) => (2, after(4)),
                (Some("commit"), Some(revision), None) if commit(revision).is_some() => {
                    (2, after(3))
                }
                _ => return None,
            },
        }
    };
    if length < 2 && !parts.first().is_some_and(|p| p.ends_with(".git")) || parts.len() < length {
        return None;
    }

    let mut address = url.clone();
    address
        .path_segments_mut()
        .ok()?
        .clear()
        .extend(&parts[..length]);
    let (named, entry) = asked_for(url);
    let revision = named.or(revision);
    // After a commit, everything else is a path.
    if let (None, Some((id, path))) = (&entry, revision.as_deref().and_then(|r| r.split_once('/')))
        && let Some(id) = commit(id)
    {
        return Some(Source::Repository {
            url: plain(&address),
            revision: Some(id),
            entry: Some(entry_in(path)),
        });
    }
    Some(Source::Repository {
        url: plain(&address),
        revision,
        entry,
    })
}

/// `profiles/amber` names a folder, `profiles/amber/doma.toml` the entry file itself.
pub(crate) fn entry_in(path: &str) -> String {
    let path = path.trim_matches('/');
    if path.ends_with(".toml") {
        path.to_owned()
    } else {
        format!("{path}/doma.toml")
    }
}

/// The full ID of a commit, in small letters.
pub(crate) fn commit(text: &str) -> Option<String> {
    (matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| text.to_ascii_lowercase())
}

fn ssh_source(address: &str) -> Result<Source, Error> {
    let (plain, mut revision) = split_revision(address);
    let (plain, query) = match plain.split_once('?') {
        Some((plain, query)) => (plain, Some(query)),
        None => (plain, None),
    };
    let mut entry = None;
    if let Some(query) = query
        && let Ok(url) = Url::parse(&format!("https://host/?{query}"))
    {
        let (named, folder) = asked_for(&url);
        revision = revision.or(named);
        entry = folder;
    }
    Remote::parse(plain)?;
    Ok(Source::Repository {
        url: plain.to_owned(),
        revision,
        entry,
    })
}

/// A repository that Git may be given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Remote {
    /// HTTPS, or HTTP on this computer.
    Web(Url),
    Ssh {
        address: String,
        host: String,
    },
    /// A repository on this computer.
    Folder(PathBuf),
}

impl Remote {
    /// Checks an address, wherever it comes from. A [`Source`] can also arrive over the bus.
    pub fn parse(address: &str) -> Result<Remote, Error> {
        no_control_characters(address)?;
        if address.starts_with('/') {
            return Ok(Remote::Folder(address.into()));
        }
        let lower = address.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return web_url(address).map(Remote::Web);
        }
        let unusual = || {
            refused(format!(
                "Doma doesn't open {address} as a repository. Use an address that starts with https:// or ssh://."
            ))
        };
        // `ssh://user@host:port/path`, or `user@host:path`.
        let (login, path) = if lower.starts_with("ssh://") {
            let rest = &address["ssh://".len()..];
            rest.split_once('/').ok_or_else(unusual)?
        } else if address.contains("://") || address.contains("::") {
            return Err(unusual());
        } else {
            address
                .split_once(':')
                .filter(|(login, _)| !login.contains('/'))
                .ok_or_else(unusual)?
        };
        let (user, host) = match login.rsplit_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, login),
        };
        let (host, port) = match host.split_once(':') {
            Some((host, port)) if lower.starts_with("ssh://") => (host, Some(port)),
            Some(_) => return Err(unusual()),
            None => (host, None),
        };
        // A host called `-oProxyCommand=…` would be an option to ssh, and run a program.
        let name = |text: &str| {
            !text.is_empty()
                && !text.starts_with('-')
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !name(host)
            || user.is_some_and(|user| !name(user))
            || port.is_some_and(|port| port.parse::<u16>().is_err())
            || path.is_empty()
            || path.starts_with('-')
        {
            return Err(unusual());
        }
        Ok(Remote::Ssh {
            address: address.to_owned(),
            host: host.to_owned(),
        })
    }

    /// The host and path, to tell whether two addresses name the same repository.
    pub fn same_as(&self, other: &Remote) -> bool {
        match (self.key(), other.key()) {
            (Some(a), Some(b)) => a == b,
            _ => self == other,
        }
    }

    /// `github.com/ada/doma`: the same for every way to write an address. `None` for a folder.
    pub fn key(&self) -> Option<String> {
        let (host, path) = match self {
            Remote::Web(url) => (url.host_str()?.to_owned(), url.path().to_owned()),
            Remote::Ssh { address, host } => {
                let rest = match address.to_ascii_lowercase().starts_with("ssh://") {
                    true => address["ssh://".len()..].split_once('/')?.1,
                    false => address.split_once(':')?.1,
                };
                (host.clone(), rest.to_owned())
            }
            Remote::Folder(_) => return None,
        };
        let path = path.trim_matches('/');
        let path = path.strip_suffix(".git").unwrap_or(path);
        Some(format!("{host}/{path}").to_ascii_lowercase())
    }

    pub fn host(&self) -> &str {
        match self {
            Remote::Web(url) => url.host_str().unwrap_or_default(),
            Remote::Ssh { host, .. } => host,
            Remote::Folder(_) => "this computer",
        }
    }
}

impl std::fmt::Display for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Remote::Web(url) => f.write_str(url.as_str()),
            Remote::Ssh { address, .. } => f.write_str(address),
            Remote::Folder(path) => path.display().fmt(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository(url: &str, revision: Option<&str>, entry: Option<&str>) -> Source {
        Source::Repository {
            url: url.into(),
            revision: revision.map(Into::into),
            entry: entry.map(Into::into),
        }
    }

    fn link(url: &str) -> Source {
        Source::Link { url: url.into() }
    }

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn addresses_are_told_apart() {
        let commit = format!("https://github.com/ada/amber/commit/{COMMIT}");
        let blob = format!("https://github.com/ada/amber/blob/{COMMIT}/profiles/amber/doma.toml");
        let gitlab = format!("https://git.example.org/a/b/c/-/tree/{COMMIT}/amber");
        let raw = format!("https://raw.githubusercontent.com/ada/amber/{COMMIT}/doma.toml");
        let cases = [
            (
                "https://github.com/ada/amber",
                repository("https://github.com/ada/amber", None, None),
            ),
            (
                "https://github.com/ada/amber/",
                repository("https://github.com/ada/amber", None, None),
            ),
            (
                "https://github.com/ada/amber.git",
                repository("https://github.com/ada/amber.git", None, None),
            ),
            (
                "https://github.com/ada/amber#next",
                repository("https://github.com/ada/amber", Some("next"), None),
            ),
            // Where the branch ends is found out later.
            (
                "https://github.com/ada/amber/tree/feature/x",
                repository("https://github.com/ada/amber", Some("feature/x"), None),
            ),
            (
                &commit,
                repository("https://github.com/ada/amber", Some(COMMIT), None),
            ),
            (
                &blob,
                repository(
                    "https://github.com/ada/amber",
                    Some(COMMIT),
                    Some("profiles/amber/doma.toml"),
                ),
            ),
            (
                "https://github.com/ada/amber/releases/tag/v1",
                repository("https://github.com/ada/amber", Some("v1"), None),
            ),
            (
                "https://github.com/ada/amber/releases/download/v1/amber.doma",
                link("https://github.com/ada/amber/releases/download/v1/amber.doma"),
            ),
            (
                &gitlab,
                repository(
                    "https://git.example.org/a/b/c",
                    Some(COMMIT),
                    Some("amber/doma.toml"),
                ),
            ),
            (
                "https://gitlab.com/group/sub/repo",
                repository("https://gitlab.com/group/sub/repo", None, None),
            ),
            (
                "https://codeberg.org/ada/amber/src/branch/main",
                repository("https://codeberg.org/ada/amber", Some("main"), None),
            ),
            (
                "https://git.sr.ht/~ada/amber/tree/main/item/amber",
                repository("https://git.sr.ht/~ada/amber", Some("main/amber"), None),
            ),
            (
                "github:ada/amber",
                repository("https://github.com/ada/amber", None, None),
            ),
            (
                "github:ada/amber/next",
                repository("https://github.com/ada/amber", Some("next"), None),
            ),
            (
                "git+https://example.org/amber?ref=next&dir=desk",
                repository(
                    "https://example.org/amber",
                    Some("next"),
                    Some("desk/doma.toml"),
                ),
            ),
            (
                "git@github.com:ada/amber.git",
                repository("git@github.com:ada/amber.git", None, None),
            ),
            (
                "ssh://git@example.org:2222/ada/amber.git#v1",
                repository("ssh://git@example.org:2222/ada/amber.git", Some("v1"), None),
            ),
            (
                "https://example.org/amber.doma",
                link("https://example.org/amber.doma"),
            ),
            (
                "https://example.org/amber/doma.toml",
                link("https://example.org/amber/doma.toml"),
            ),
            (&raw, link(&raw)),
            (
                "https://example.org/ada/amber",
                link("https://example.org/ada/amber"),
            ),
            (
                "http://127.0.0.1:8000/doma.toml",
                link("http://127.0.0.1:8000/doma.toml"),
            ),
        ];
        for (argument, expected) in cases {
            assert_eq!(parse_source(argument).unwrap(), expected, "{argument}");
        }
    }

    #[test]
    fn addresses_that_could_run_something_are_refused() {
        for argument in [
            "ext::sh -c evil",
            "fd::3",
            "file:///etc/passwd",
            "file::/etc/passwd",
            "FILE:///etc/passwd",
            "git+file:///home/me/repo",
            "git://example.org/amber.git",
            "ftp://example.org/amber",
            "http://example.org/doma.toml",
            "ssh://-oProxyCommand=evil/x",
            "ssh://git@-oProxyCommand=evil/x",
            "-oProxyCommand=evil:x",
            "git@-oProxyCommand=evil:x",
            "git@example.org:--upload-pack=evil",
            "ssh://example.org:99999/x",
            "ssh://example.org",
            "https://github.com@example.org/ada/amber",
            "https://ada:secret@example.org/amber.git",
            "https://example.org/a\nb",
            "--upload-pack=evil",
            "",
            "   ",
        ] {
            assert!(parse_source(argument).is_err(), "{argument}");
            assert!(Remote::parse(argument).is_err(), "{argument}");
        }
    }

    #[test]
    fn errors_say_what_to_do() {
        let error = |argument: &str| parse_source(argument).unwrap_err().to_string();
        assert_eq!(
            error("example.org/amber/doma.toml"),
            "There is no file or folder at example.org/amber/doma.toml. For a link, write https://example.org/amber/doma.toml"
        );
        assert_eq!(
            error("./nothing-here"),
            "There is no file or folder at ./nothing-here."
        );
        assert_eq!(
            error("http://example.org/doma.toml"),
            "Anyone on the way could change what http:// delivers. Use https://example.org/doma.toml"
        );
        assert_eq!(
            error("file:///home/ada/My%20profile"),
            "Give the path itself, without file://: /home/ada/My profile"
        );
    }

    #[test]
    fn what_is_on_the_disk_wins() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        let parse = |name: &str| parse_source(path(name).to_str().unwrap());

        std::fs::create_dir(path("amber")).unwrap();
        std::fs::write(path("amber/doma.toml"), "schema = 1").unwrap();
        std::fs::write(path("a:b"), "schema = 1").unwrap();
        std::fs::write(path("picture.jpg"), [0xff, 0xd8, 0xff, 0]).unwrap();
        for name in ["bare.git/objects", "bare.git/refs"] {
            std::fs::create_dir_all(path(name)).unwrap();
        }
        std::fs::write(path("bare.git/HEAD"), "ref: refs/heads/main\n").unwrap();

        assert_eq!(
            parse("amber").unwrap(),
            Source::Folder {
                path: path("amber"),
                entry: None
            }
        );
        assert_eq!(
            parse("amber/doma.toml").unwrap(),
            Source::File {
                path: path("amber/doma.toml")
            }
        );
        assert_eq!(parse("a:b").unwrap(), Source::File { path: path("a:b") });
        assert_eq!(
            parse("bare.git").unwrap(),
            repository(path("bare.git").to_str().unwrap(), None, None)
        );
        assert!(
            parse("picture.jpg")
                .unwrap_err()
                .to_string()
                .ends_with("is neither a profile nor a bundle.")
        );
    }

    #[test]
    fn the_first_bytes_say_what_a_file_is() {
        assert_eq!(kind_of(b"schema = 1\n"), Kind::Text);
        assert_eq!(kind_of(b"  <!doctype html>"), Kind::Page);
        assert_eq!(kind_of(&[0xff, 0xd8]), Kind::Other);
        assert_eq!(kind_of(b"a\0b"), Kind::Other);
        // Cut off in the middle of a character.
        assert_eq!(kind_of(&"name = \"ä".as_bytes()[..9]), Kind::Text);
    }

    #[test]
    fn the_same_repository_by_another_address() {
        let remote = |address: &str| Remote::parse(address).unwrap();
        let https = remote("https://github.com/Ada/doma");
        assert!(https.same_as(&remote("git@github.com:ada/doma.git")));
        assert!(https.same_as(&remote("ssh://git@github.com/ada/doma")));
        assert!(!https.same_as(&remote("https://github.com/eve/doma")));
        assert!(!https.same_as(&remote("/ada/doma")));
    }
}
