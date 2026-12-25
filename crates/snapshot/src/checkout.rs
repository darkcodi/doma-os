//! Getting a source onto the disk: pinned, counted, and with nothing in it that could run or lead out.

use crate::address::{self, HEAD, Kind, Remote, entry_in, kind_of, web_url};
use crate::beneath::inside;
use crate::git::{Git, Pin, Tree};
use crate::limits::{Budget, sha256};
use crate::store::{Staging, Store};
use crate::web::{Answer, Download, Web};
use crate::{Error, Options, Source, bundle, lock, settings};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use url::Url;

const ENTRY: &str = "doma.toml";
/// As many parts as a profile behind a link may have. Each is a request of its own.
const MOST_PARTS: usize = 1000;

/// A source on the disk.
pub(crate) struct Checkout {
    pub root: PathBuf,
    /// The TOML file to start with, relative to the root.
    pub entry: String,
    /// The commit or content hash it was pinned to.
    pub revision: Option<String>,
    /// Submodules, which stay empty.
    pub submodules: Vec<String>,
    /// Where a download is until it isn't needed any more. `None` if the root belongs to the owner.
    pub fetched: Option<Staging>,
}

fn refused(message: impl Into<String>) -> Error {
    Error::Source(message.into())
}

pub(crate) fn check_out(
    source: &Source,
    store: &Store,
    options: &Options,
) -> Result<Checkout, Error> {
    match source {
        Source::File { path } => file(path),
        Source::Folder { path, entry } => {
            let root = std::path::absolute(path).map_err(Error::io(path))?;
            if !std::fs::metadata(&root).map_err(Error::io(&root))?.is_dir() {
                return Err(refused(format!("{} isn't a folder.", root.display())));
            }
            Ok(Checkout {
                root,
                entry: entry_name(entry.as_deref())?,
                revision: None,
                submodules: Vec::new(),
                fetched: None,
            })
        }
        Source::Bundle { path } => {
            let file = File::open(path).map_err(Error::io(path))?;
            unpack(file, &path.display().to_string(), store.staging()?)
        }
        Source::Repository {
            url,
            revision,
            entry,
        } => repository(url, revision.as_deref(), entry.as_deref(), store, options),
        Source::Link { url } => link(url, store, options),
    }
}

/// The file itself is what the owner named. What it names is looked up next to it.
fn file(path: &Path) -> Result<Checkout, Error> {
    let path = std::path::absolute(path).map_err(Error::io(path))?;
    if !std::fs::metadata(&path)
        .map_err(Error::io(&path))?
        .is_file()
    {
        return Err(refused(format!("{} isn't a file.", path.display())));
    }
    let (Some(root), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(refused(format!("{} isn't a file.", path.display())));
    };
    Ok(Checkout {
        root: root.to_owned(),
        entry: address::path_as_text(name.as_ref())?.to_owned(),
        revision: None,
        submodules: Vec::new(),
        fetched: None,
    })
}

fn entry_name(entry: Option<&str>) -> Result<String, Error> {
    let Some(entry) = entry else {
        return Ok(ENTRY.to_owned());
    };
    inside(entry.as_ref())
        .filter(|path| !path.as_os_str().is_empty())
        .and_then(|path| Some(path.to_str()?.to_owned()))
        .ok_or_else(|| {
            refused(format!(
                "The entry file \"{entry}\" isn't in the source. Name it relative to the source, such as {ENTRY}."
            ))
        })
}

/// Hashes what passes through.
struct Hashing<R> {
    inner: R,
    hash: Sha256,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.hash.update(&buffer[..count]);
        Ok(count)
    }
}

/// Unpacks a bundle. A bundle on this computer may have any size, because its owner put it there.
fn unpack(file: File, name: &str, staging: Staging) -> Result<Checkout, Error> {
    let into = staging.path().join("source");
    let mut reader = Hashing {
        inner: BufReader::with_capacity(128 * 1024, file),
        hash: Sha256::new(),
    };
    let failed = |error: bundle::Error| refused(format!("{name} can't be opened. {error}"));
    bundle::unpack(&mut reader, &into, &mut |_| true).map_err(failed)?;
    // What comes after the end of the archive counts for the hash as well.
    std::io::copy(&mut reader, &mut std::io::sink()).map_err(Error::io(name))?;
    Ok(Checkout {
        root: into,
        entry: ENTRY.to_owned(),
        revision: Some(format!("sha256-{}", hex::encode(reader.hash.finalize()))),
        submodules: Vec::new(),
        fetched: Some(staging),
    })
}

fn repository(
    url: &str,
    revision: Option<&str>,
    entry: Option<&str>,
    store: &Store,
    options: &Options,
) -> Result<Checkout, Error> {
    let remote = Remote::parse(url)?;
    let named = entry.map(|entry| entry_name(Some(entry))).transpose()?;
    let staging = store.staging()?;
    let root = staging.folder("source")?;
    let fetched = fetch_repository(
        &remote,
        revision,
        named.is_none(),
        &staging,
        &root,
        options,
        |_| true,
    )?;
    let Some((tree, path)) = fetched else {
        return Err(refused(format!("Doma couldn't read {remote}.")));
    };
    let entry = match (named, path) {
        (Some(entry), _) => entry,
        // What the address said after the branch.
        (None, Some(path)) => entry_name(Some(&entry_in(&path)))?,
        (None, None) => ENTRY.to_owned(),
    };
    Ok(Checkout {
        root,
        entry,
        revision: Some(tree.commit),
        submodules: tree.submodules,
        fetched: Some(staging),
    })
}

/// Pins a revision and downloads it, unless `wanted` says that this commit isn't needed. Also returns what the
/// revision said after the name of a branch, if `may_have_path`.
pub(crate) fn fetch_repository(
    remote: &Remote,
    revision: Option<&str>,
    may_have_path: bool,
    staging: &Staging,
    into: &Path,
    options: &Options,
    wanted: impl FnOnce(&Pin) -> bool,
) -> Result<Option<(Tree, Option<String>)>, Error> {
    let key = options.ssh_key.map(Path::to_owned).or_else(|| {
        let key = Path::new(&std::env::var_os("HOME")?).join(".ssh/doma_ed25519");
        key.exists().then_some(key)
    });
    let home = staging.folder("git")?;
    let git = Git::new(remote, &options.limits, key, &home);
    let pin = git.pin(revision, may_have_path)?;
    if !wanted(&pin) {
        return Ok(None);
    }
    let tree = git.fetch(&pin, into)?;
    let path = match pin {
        Pin::Commit { path, .. } => path,
        Pin::Short(_) => None,
    };
    Ok(Some((tree, path)))
}

/// A link to a bundle, a repository or an entry file. What it is shows when it is opened.
fn link(address: &str, store: &Store, options: &Options) -> Result<Checkout, Error> {
    let url = web_url(address)?;
    let web = Web::new(&options.limits);
    let answer = web.get(&url)?;
    if let Answer::Found(download) = answer {
        // The name counts first: a broken profile should be reported as such.
        let toml = download.url.path().ends_with(".toml") || url.path().ends_with(".toml");
        match download.kind {
            Kind::Bundle => {
                let staging = store.staging()?;
                let file = save_bundle(*download, address, &staging, options)?;
                return unpack(file, address, staging);
            }
            Kind::Text if toml || !download.is_page() => {
                return entry_file(&web, *download, &url, store, options);
            }
            _ => {}
        }
    } else if url.path().ends_with(".toml") {
        return Err(refused(match answer {
            Answer::Private => format!("{address} can't be opened without signing in."),
            _ => format!("There is nothing at {address}."),
        }));
    }
    // A web page, or an address that means nothing to a browser: what repositories look like.
    let (revision, entry) = address::asked_for(&url);
    let plain = address::plain(&url);
    repository(
        &plain,
        revision.as_deref(),
        entry.as_deref(),
        store,
        options,
    )
    .map_err(|error| {
        refused(format!(
            "{address} leads to neither a profile, a bundle nor a repository. ({error})"
        ))
    })
}

fn save_bundle(
    download: Download,
    address: &str,
    staging: &Staging,
    options: &Options,
) -> Result<File, Error> {
    let path = staging.path().join("download");
    let mut file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(Error::io(&path))?;
    download.save(&mut file, &mut Budget::new(address, &options.limits))?;
    file.rewind().map_err(Error::io(&path))?;
    // It is needed for as long as it is open, and not next to what comes out of it.
    std::fs::remove_file(&path).map_err(Error::io(&path))?;
    Ok(file)
}

/// Downloads an entry file and, one after the other, what it names: imports, assets and the lock file. They are looked
/// up next to the file that names them, as in a folder.
fn entry_file(
    web: &Web,
    download: Download,
    asked: &Url,
    store: &Store,
    options: &Options,
) -> Result<Checkout, Error> {
    let staging = store.staging()?;
    let root = staging.folder("source")?;
    // After a redirect, the parts are where the entry file really is. Its name is the one that was asked for,
    // unless that isn't one.
    let base = download.url.clone();
    let name = [asked, &base]
        .into_iter()
        .filter_map(|url| url.path_segments()?.next_back().map(str::to_owned))
        .map(|name| {
            percent_encoding::percent_decode_str(&name)
                .decode_utf8_lossy()
                .into_owned()
        })
        .find(|name| name.ends_with(".toml") && !name.contains('/'))
        .unwrap_or_else(|| ENTRY.to_owned());

    let mut budget = Budget::new(asked.as_str(), &options.limits);
    let mut hashes = BTreeMap::new();
    let mut wanted = vec![
        (name.clone(), Some(download)),
        (lock::FILE.to_owned(), None),
    ];
    let mut seen: Vec<String> = wanted.iter().map(|(path, _)| path.clone()).collect();
    while let Some((path, download)) = wanted.pop() {
        let download = match download {
            Some(download) => download,
            None => match web.get(&next_to(&base, &path)?)? {
                Answer::Found(download) if !download.is_page() || path.ends_with(".html") => {
                    *download
                }
                // Not an error here. The profile names the place that misses it, and a lock file is optional.
                _ => continue,
            },
        };
        let to = root.join(&path);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder).map_err(Error::io(folder))?;
        }
        let mut file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&to)
            .map_err(Error::io(&to))?;
        let (hash, size) = download.save(&mut file, &mut budget)?;
        hashes.insert(path.clone(), hash);
        // Only TOML names other files. What an import is called doesn't matter, so its content decides.
        if size <= options.limits.text {
            let mut text = String::new();
            file.rewind().map_err(Error::io(&to))?;
            if file.read_to_string(&mut text).is_ok() && kind_of(head(&text)) == Kind::Text {
                for part in named_in(&path, &text) {
                    if !seen.contains(&part) {
                        if seen.len() > MOST_PARTS {
                            return Err(refused(format!(
                                "{asked} names more than {MOST_PARTS} other files. Ask for a bundle instead."
                            )));
                        }
                        seen.push(part.clone());
                        wanted.push((part, None));
                    }
                }
            }
        }
    }

    // One file is pinned to its own hash, which anyone can check. Several are pinned together.
    let revision = match hashes.len() {
        1 => hashes.into_values().next().unwrap_or_default(),
        _ => {
            let list: String = hashes
                .iter()
                .map(|(path, hash)| format!("{hash}  {path}\n"))
                .collect();
            sha256(list.as_bytes())
        }
    };
    Ok(Checkout {
        root,
        entry: name,
        revision: Some(format!("sha256-{revision}")),
        submodules: Vec::new(),
        fetched: Some(staging),
    })
}

fn head(text: &str) -> &[u8] {
    &text.as_bytes()[..text.len().min(HEAD as usize)]
}

/// The address of a file next to the entry file.
fn next_to(base: &Url, path: &str) -> Result<Url, Error> {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.path_segments_mut()
        .map_err(|()| refused(format!("{base} isn't an address on the web.")))?
        .pop()
        .extend(path.split('/'));
    Ok(url)
}

/// The files a TOML file names, relative to the root: imports and assets. Leaves out what would be outside: the profile
/// is refused for that once it is read as a whole.
fn named_in(path: &str, text: &str) -> Vec<String> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut files: Vec<String> = match table.get("imports") {
        Some(toml::Value::Array(imports)) => imports
            .iter()
            .filter_map(|import| import.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    if let Ok(mut settings) = serde_json::to_value(&table) {
        settings::assets(&mut settings, &mut |file| files.push(file.clone()));
    }
    let folder = Path::new(path).parent().unwrap_or(Path::new(""));
    files
        .iter()
        .filter_map(|file| inside(&folder.join(file)))
        .filter_map(|file| file.to_str().map(str::to_owned))
        .filter(|file| !file.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_file_stays_in_its_source() {
        assert_eq!(entry_name(None).unwrap(), "doma.toml");
        assert_eq!(entry_name(Some("./a/doma.toml")).unwrap(), "a/doma.toml");
        for entry in ["", ".", "..", "../doma.toml", "/etc/passwd"] {
            assert!(entry_name(Some(entry)).is_err(), "{entry}");
        }
    }

    #[test]
    fn what_a_file_names_is_next_to_it() {
        let text = r#"
            imports = ["shortcuts.toml", "../more.toml", "../../outside.toml", "/etc/passwd"]
            [appearance]
            wallpaper = { file = "assets/harbor.jpg" }
            [network]
            certificates = ["ca.pem"]
        "#;
        assert_eq!(
            named_in("parts/a.toml", text),
            [
                "parts/shortcuts.toml",
                "more.toml",
                "parts/assets/harbor.jpg",
                "parts/ca.pem"
            ]
        );
        assert!(named_in("a.toml", "not toml").is_empty());
    }

    #[test]
    fn a_part_is_looked_up_next_to_the_entry_file() {
        let base = Url::parse("https://example.org/a/doma.toml?token=1").unwrap();
        assert_eq!(
            next_to(&base, "assets/my harbor?.jpg").unwrap().as_str(),
            "https://example.org/a/assets/my%20harbor%3F.jpg"
        );
    }
}
