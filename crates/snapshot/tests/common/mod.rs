//! What the tests of this crate share: a small profile, repositories and a server, all of them temporary and local.
#![allow(dead_code)]

use doma_snapshot::{Error, Options, Snapshot, Source, resolve_with};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

pub const PROFILE: &str = r#"# A comment
schema = 1
name = "Animation studio"
build = "1.0"
imports = ["shortcuts.toml"]

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
  "blender",
]

[services]
printing = true

[files]
"~/notes" = { include = true }
"~/notes/private.txt" = { include = false }
"~/keys.txt" = { include = true, encrypted = true }
"#;

pub const SHORTCUTS: &str = r#"
[[shortcut]]
keys = "Super+B"
open = "blender"
"#;

pub const LOCK: &str = r#"{
  "nodes": {
    "nixpkgs": {
      "locked": {
        "lastModified": 1,
        "narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        "owner": "NixOS",
        "repo": "nixpkgs",
        "rev": "0123456789abcdef0123456789abcdef01234567",
        "type": "github"
      },
      "original": { "owner": "NixOS", "ref": "nixos-26.11", "repo": "nixpkgs", "type": "github" }
    },
    "root": { "inputs": { "nixpkgs": "nixpkgs" } }
  },
  "root": "root",
  "version": 7
}
"#;

/// A temporary place with a store in it.
pub struct Place {
    folder: tempfile::TempDir,
}

impl Drop for Place {
    fn drop(&mut self) {
        // Nobody can write to a snapshot, so it couldn't be removed with the folder.
        let mut chmod = std::process::Command::new("chmod");
        let _ = chmod.args(["-R", "u+rwX"]).arg(self.folder.path()).output();
    }
}

impl Place {
    pub fn new() -> Place {
        Place {
            folder: tempfile::tempdir().unwrap(),
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub fn store(&self) -> PathBuf {
        self.path("state/snapshots")
    }

    pub fn write(&self, name: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    /// The example profile in a folder.
    pub fn profile(&self, name: &str) -> PathBuf {
        self.write(&format!("{name}/doma.toml"), PROFILE);
        self.write(&format!("{name}/shortcuts.toml"), SHORTCUTS);
        self.write(&format!("{name}/assets/harbor.jpg"), "a harbor");
        self.write(&format!("{name}/flake.lock"), LOCK);
        self.write(&format!("{name}/home/notes/film.txt"), "a film");
        self.path(name)
    }

    /// Turns a folder into a repository with one commit of everything in it.
    pub fn repository(&self, name: &str) -> PathBuf {
        let folder = self.path(name);
        git(&folder, &["init", "--quiet", "--initial-branch=main"]);
        commit(&folder, "First");
        folder
    }

    pub fn repository_if_missing(&self, name: &str) {
        if !self.path(name).join(".git").exists() {
            self.repository(name);
        }
    }

    pub fn resolve(&self, source: &Source) -> Result<Snapshot, Error> {
        resolve_with(source, &self.store(), &Options::default())
    }

    /// What is in the store besides finished snapshots and what belongs to them.
    pub fn leftovers(&self) -> Vec<String> {
        std::fs::read_dir(self.store())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(".new") || name.starts_with(".old"))
            .collect()
    }

    pub fn snapshots(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.store())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("sha256-"))
            .collect();
        names.sort();
        names
    }
}

/// Writes a folder without its history into a bundle.
pub fn pack(folder: &Path, to: &Path) {
    use doma_snapshot::bundle::{self, Item, What};
    use sha2::{Digest, Sha256};
    let mut items = Vec::new();
    let files = walkdir::WalkDir::new(folder).into_iter();
    for entry in files.filter_entry(|entry| entry.file_name() != ".git") {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let path = entry.path().strip_prefix(folder).unwrap();
            let bytes = std::fs::read(entry.path()).unwrap();
            items.push(Item {
                path: path.as_os_str().as_encoded_bytes().to_vec(),
                what: What::File {
                    size: bytes.len() as u64,
                    sha256: Sha256::digest(&bytes).into(),
                },
                mode: 0o644,
                modified: None,
            });
        }
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let folder = folder.to_owned();
    bundle::write(
        std::fs::File::create(to).unwrap(),
        &items,
        &mut |item: &Item| {
            let name = std::str::from_utf8(&item.path).unwrap();
            Ok(Box::new(std::fs::File::open(folder.join(name)).unwrap()))
        },
        None,
        &mut |_| true,
    )
    .unwrap();
}

pub fn folder(path: impl Into<PathBuf>) -> Source {
    Source::Folder {
        path: path.into(),
        entry: None,
    }
}

pub fn repository(url: impl AsRef<Path>, revision: Option<&str>) -> Source {
    Source::Repository {
        url: url.as_ref().to_str().unwrap().into(),
        revision: revision.map(Into::into),
        entry: None,
    }
}

pub fn link(url: impl Into<String>) -> Source {
    Source::Link { url: url.into() }
}

/// Git as someone else uses it, apart from the settings of whoever runs the tests.
pub fn git_command(folder: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.org")
        .env("GIT_COMMITTER_NAME", "Ada")
        .env("GIT_COMMITTER_EMAIL", "ada@example.org");
    command
}

pub fn git(folder: &Path, arguments: &[&str]) -> String {
    git_with(folder, arguments, b"")
}

pub fn git_with(folder: &Path, arguments: &[&str], input: &[u8]) -> String {
    let mut child = git_command(folder)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub fn commit(folder: &Path, message: &str) -> String {
    git(folder, &["add", "--all"]);
    git(folder, &["commit", "--quiet", "--message", message]);
    git(folder, &["rev-parse", "HEAD"])
}

/// What a server says at one address.
#[derive(Clone)]
pub enum Page {
    File(Vec<u8>),
    Html(&'static str),
    Redirect(String),
    Status(u16),
    /// Never ends.
    Endless,
    /// Promises more than it sends.
    CutOff(&'static str),
    /// Takes the question and never answers.
    Silent,
}

type Pages = Arc<Mutex<HashMap<String, Page>>>;

/// A server on this computer. Serves pages, whole folders and repositories.
pub struct Server {
    address: String,
    pages: Pages,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    pub fn new() -> Server {
        Server::with_repositories(None)
    }

    /// `repositories`: a folder whose repositories are served under `/git/`, the way Git hosts do it.
    pub fn with_repositories(repositories: Option<PathBuf>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let pages = Pages::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (there, noted) = (pages.clone(), seen.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (there, noted, repositories) =
                    (there.clone(), noted.clone(), repositories.clone());
                std::thread::spawn(move || {
                    // A client that hangs up early is part of some tests.
                    let _ = answer(stream, &there, &noted, repositories.as_deref());
                });
            }
        });
        Server {
            address,
            pages,
            seen,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    pub fn put(&self, path: &str, page: Page) {
        self.pages.lock().unwrap().insert(path.into(), page);
    }

    /// Serves every file of a folder.
    pub fn put_folder(&self, path: &str, folder: &Path) {
        for entry in walkdir::WalkDir::new(folder) {
            let entry = entry.unwrap();
            if entry.file_type().is_file() {
                let name = entry.path().strip_prefix(folder).unwrap();
                let bytes = std::fs::read(entry.path()).unwrap();
                self.put(
                    &format!("{path}/{}", name.to_str().unwrap()),
                    Page::File(bytes),
                );
            }
        }
    }

    /// The addresses that were asked for.
    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

fn answer(
    mut stream: TcpStream,
    pages: &Pages,
    seen: &Mutex<Vec<String>>,
    repositories: Option<&Path>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split(' ');
    let method = words.next().unwrap_or_default().to_owned();
    let target = words.next().unwrap_or_default().to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        match line.trim_end().split_once(": ") {
            Some((name, value)) => headers.insert(name.to_ascii_lowercase(), value.to_owned()),
            None => break,
        };
    }
    seen.lock().unwrap().push(target.clone());
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    if let (Some(root), Some(path)) = (repositories, path.strip_prefix("/git")) {
        return git_backend(&mut stream, reader, root, &method, path, query, &headers);
    }
    let path = path.replace("%20", " ");
    let page = pages.lock().unwrap().get(&path).cloned();
    let head =
        |status: &str, more: &str| format!("HTTP/1.1 {status}\r\nConnection: close\r\n{more}\r\n");
    match page.unwrap_or(Page::Status(404)) {
        Page::File(bytes) => {
            stream.write_all(
                head("200 OK", &format!("Content-Length: {}\r\n", bytes.len())).as_bytes(),
            )?;
            stream.write_all(&bytes)
        }
        Page::Html(text) => {
            stream.write_all(head("200 OK", "Content-Type: text/html\r\n").as_bytes())?;
            stream.write_all(text.as_bytes())
        }
        Page::Redirect(to) => {
            stream.write_all(head("302 Found", &format!("Location: {to}\r\n")).as_bytes())
        }
        Page::Status(status) => {
            stream.write_all(head(&format!("{status} No"), "Content-Length: 0\r\n").as_bytes())
        }
        Page::CutOff(text) => {
            let length = format!("Content-Length: {}\r\n", text.len() + 10);
            stream.write_all(head("200 OK", &length).as_bytes())?;
            stream.write_all(text.as_bytes())
        }
        // Until the client hangs up.
        Page::Silent => reader.read_to_end(&mut Vec::new()).map(drop),
        Page::Endless => {
            stream.write_all(head("200 OK", "").as_bytes())?;
            loop {
                stream.write_all(&[b'#'; 65536])?;
            }
        }
    }
}

/// Runs Git's own server program for one request.
fn git_backend(
    stream: &mut TcpStream,
    mut reader: BufReader<TcpStream>,
    root: &Path,
    method: &str,
    path: &str,
    query: &str,
    headers: &HashMap<String, String>,
) -> std::io::Result<()> {
    let length: usize = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let mut child = git_command(root)
        .arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("PATH_INFO", path)
        .env("QUERY_STRING", query)
        .env("REQUEST_METHOD", method)
        .env("CONTENT_LENGTH", length.to_string())
        .env(
            "CONTENT_TYPE",
            headers.get("content-type").cloned().unwrap_or_default(),
        )
        .env(
            "HTTP_CONTENT_ENCODING",
            headers.get("content-encoding").cloned().unwrap_or_default(),
        )
        .env(
            "GIT_PROTOCOL",
            headers.get("git-protocol").cloned().unwrap_or_default(),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&body));
    let mut output = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut output)?;
    child.wait()?;
    let _ = writer.join();
    let split = output
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(output.len());
    let head = String::from_utf8_lossy(&output[..split]).into_owned();
    let status = head
        .lines()
        .find_map(|line| line.strip_prefix("Status: "))
        .unwrap_or("200 OK");
    stream.write_all(
        format!("HTTP/1.1 {status}\r\nConnection: close\r\n{head}\r\n\r\n").as_bytes(),
    )?;
    stream.write_all(output.get(split + 4..).unwrap_or_default())
}
