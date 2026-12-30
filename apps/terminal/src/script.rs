//! Loads a script from the internet to read it. Nothing here runs it.
//!
//! What comes is only a text for Notepad, in a file that nobody can start. The server hears the address and that somebody asks as
//! `curl` or `wget` does, because some send a script only to those. It gets no name, no password, no cookie and none of the
//! headers that the paste would have sent.

use std::{
    fmt::Write as _,
    fs,
    io::{self, Read, Write as _},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    hidden,
    risk::{Source, Tool},
};

/// Scripts are smaller. What is larger is a program that calls itself one.
const LARGEST: u64 = 2 * 1024 * 1024;
/// For all of it. Somebody waits in front of the window.
const SOON: Duration = Duration::from_secs(12);
/// Together with those before.
const MOST_FILES: usize = 40;

/// Loads all of them into files, or says why not, in a whole sentence.
pub fn load(folder: &Path, from: &[Source]) -> Result<Vec<PathBuf>, String> {
    from.iter()
        .filter_map(|source| Some((source, source.whole()?)))
        .map(|(source, address)| {
            let bytes = fetch(address, source.tool, SOON)?;
            keep(folder, source.host(), &readable(&bytes)?)
        })
        .collect()
}

/// Puts a text that is known already into a file.
pub fn show(folder: &Path, text: &str) -> Result<Vec<PathBuf>, String> {
    Ok(vec![keep(
        folder,
        "the paste",
        &readable(text.as_bytes())?,
    )?])
}

fn fetch(address: &str, tool: Tool, soon: Duration) -> Result<Vec<u8>, String> {
    let address = without_login(address);
    let host = shown_host(&address);
    let name = match tool {
        Tool::Curl => "curl/8.17.0",
        Tool::Wget => "Wget/1.25.0",
        Tool::Other => "Mozilla/5.0",
    };
    let answer = doma_download::agent()
        .get(&address)
        .config()
        .timeout_global(Some(soon))
        .build()
        .header("User-Agent", name)
        .header("Accept", "*/*")
        .call();
    let mut answer = answer.map_err(|error| {
        tracing::info!("the script doesn't load: {error}");
        format!("{host} can’t be reached.")
    })?;
    let status = answer.status();
    if !status.is_success() {
        return Err(format!(
            "{host} has no such file. It answers with the error {}.",
            status.as_u16()
        ));
    }
    let mut bytes = Vec::new();
    let body = answer.body_mut().as_reader();
    let read = body.take(LARGEST + 1).read_to_end(&mut bytes);
    read.map_err(|error| {
        tracing::info!("the script breaks off: {error}");
        format!("{host} doesn’t send all of it.")
    })?;
    if bytes.len() as u64 > LARGEST {
        return Err("It is larger than 2 MB, so it is more than a script.".into());
    }
    Ok(bytes)
}

/// `curl` takes an address without its beginning for `http`. A name and a password in it stay here.
fn without_login(address: &str) -> String {
    let (way, rest) = address.split_once("://").unwrap_or(("http", address));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{way}://{host}{path}")
}

fn shown_host(address: &str) -> String {
    let host = Source {
        address: address.into(),
        tool: Tool::Other,
    };
    match host.host() {
        "" => "The server".into(),
        host => crate::words::plain(&crate::links::looked_up(host), 80),
    }
}

/// As a text in which everything can be seen: what a terminal or a reader wouldn't show stands there with its number.
fn readable(bytes: &[u8]) -> Result<String, String> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err("There is nothing in it.".into());
    }
    if bytes.contains(&0) {
        return Err("It isn’t a text but a finished program, so nobody can read it.".into());
    }
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let (left, count) = hidden::without(&text);
    if count == 0 {
        return Ok(text);
    }
    // Those that stay in the same order are in both.
    let mut left = left.chars().peekable();
    let mut shown = String::with_capacity(text.len() + 8 * count);
    for sign in text.chars() {
        if left.next_if_eq(&sign).is_some() {
            shown.push(sign);
        } else {
            let _ = write!(shown, "<U+{:04X}>", u32::from(sign));
        }
    }
    Ok(shown)
}

/// Into the folder where Terminal has its pictures, too. It is empty again after the last session.
fn keep(runtime: &Path, name: &str, text: &str) -> Result<PathBuf, String> {
    let kept = || -> io::Result<PathBuf> {
        let folder = runtime.join("doma-terminal");
        match fs::DirBuilder::new().mode(0o700).create(&folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        crate::picture::private(&folder)?;
        let is_plain = |sign: &char| sign.is_ascii_alphanumeric() || ".- ".contains(*sign);
        let name: String = name.chars().filter(is_plain).take(60).collect();
        let name = name.trim_start_matches('.');
        for number in 1..=MOST_FILES {
            let more = if number == 1 {
                String::new()
            } else {
                format!(" ({number})")
            };
            // Notepad opens it, and so does everything else that might be asked to.
            let path = folder.join(format!("Script from {name}{more}.txt"));
            let file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path);
            match file {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    // The same one again is no other file.
                    if fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
                        return Ok(path);
                    }
                }
                file => return file?.write_all(text.as_bytes()).map(|()| path),
            }
        }
        Err(io::ErrorKind::StorageFull.into())
    };
    kept().map_err(|error| {
        tracing::warn!("the script can't be kept: {error}");
        "There is no room to keep it.".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        os::unix::fs::PermissionsExt,
        thread::JoinHandle,
    };

    /// Answers once, and says what it was asked.
    fn server(answer: Vec<u8>) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let asked = std::thread::spawn(move || {
            let (mut way, _) = listener.accept().unwrap();
            let lines = BufReader::new(way.try_clone().unwrap()).lines();
            let asked = lines
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty());
            let asked: Vec<String> = asked.collect();
            // It may hang up before all of it is there.
            let _ = way.write_all(&answer);
            asked.join("\n")
        });
        (address, asked)
    }

    fn answer(body: &[u8]) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        [head.as_bytes(), body].concat()
    }

    fn source(address: String) -> Source {
        Source {
            address,
            tool: Tool::Curl,
        }
    }

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn a_script_becomes_a_text_that_nobody_can_start() {
        let folder = folder();
        let (address, asked) = server(answer(b"#!/bin/sh\r\necho \x1b[2Jhi \xe2\x80\xae\n"));
        let from = source(format!("http://ana:secret@{address}/install.sh?v=1"));
        let files = load(folder.path(), &[from]).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().unwrap(), "Script from 127.0.0.1.txt");
        let text = fs::read_to_string(&files[0]).unwrap();
        assert_eq!(text, "#!/bin/sh\necho <U+001B>[2Jhi <U+202E>\n");
        assert_eq!(
            files[0].metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        // It is asked as `curl` asks, and hears nothing else.
        let asked = asked.join().unwrap().to_lowercase();
        assert!(asked.starts_with("get /install.sh?v=1 http/1.1"), "{asked}");
        assert!(asked.contains("user-agent: curl/"), "{asked}");
        for never in ["authorization", "secret", "cookie", "doma"] {
            assert!(!asked.contains(never), "{asked}");
        }
        // Another one doesn't take its place, and the same one is no second file.
        let other = keep(folder.path(), "127.0.0.1", "other").unwrap();
        assert_eq!(other.file_name().unwrap(), "Script from 127.0.0.1 (2).txt");
        assert_eq!(keep(folder.path(), "127.0.0.1", "other").unwrap(), other);
        let odd = keep(folder.path(), "../../.x/\u{202e}é", "x").unwrap();
        assert_eq!(odd.parent(), other.parent());
    }

    #[test]
    fn what_is_no_script_says_so() {
        let folder = folder();
        let said = |bytes: Vec<u8>| {
            let (address, asked) = server(bytes);
            let said = load(folder.path(), &[source(address)]).unwrap_err();
            asked.join().unwrap();
            said
        };
        assert!(said(answer(b"\x7fELF\0\0")).contains("finished program"));
        assert!(said(answer(b" \n")).contains("nothing in it"));
        assert!(said(answer(&vec![b'x'; LARGEST as usize + 1])).contains("larger than 2 MB"));
        assert!(
            said(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec())
                .contains("the error 404")
        );
        assert!(
            said(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf".to_vec())
                .contains("doesn’t send all")
        );
        assert!(!folder.path().join("doma-terminal").exists());
    }

    #[test]
    fn a_server_that_says_nothing_is_not_waited_for() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let said = fetch(&address, Tool::Wget, Duration::from_millis(200)).unwrap_err();
        assert_eq!(said, "127.0.0.1 can’t be reached.");
    }

    #[test]
    fn a_login_in_the_address_stays_here() {
        for (address, is) in [
            ("https://a:b@c.example/x@y?z", "https://c.example/x@y?z"),
            ("c.example", "http://c.example"),
            ("https://a@b@c.example", "https://c.example"),
        ] {
            assert_eq!(without_login(address), is);
        }
    }
}
