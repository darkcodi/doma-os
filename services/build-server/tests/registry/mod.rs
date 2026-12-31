//! A made-up registry on this computer, as Cargo reads one over HTTP. Each version says when it was published.

use anyhow::Result;
use flate2::{Compression, write::GzEncoder};
use jiff::{Timestamp, ToSpan};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

type Files = BTreeMap<String, Vec<u8>>;

pub struct Registry {
    address: SocketAddr,
    over: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// A version of a package, how many days old it is, and what it needs: `("web_macros", "=1.1.0")`.
pub struct Version<'a>(
    pub &'a str,
    pub &'a str,
    pub i64,
    pub &'a [(&'a str, &'a str)],
);

/// Every package has a library, and a program with its own name.
fn package(name: &str, version: &str, needs: &[(&str, &str)], index: &str) -> Result<Vec<u8>> {
    let needs: String = needs
        .iter()
        .map(|(name, version)| {
            format!("{name} = {{ version = \"{version}\", registry-index = \"{index}\" }}\n")
        })
        .collect();
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, text) in [
        (
            "Cargo.toml",
            format!(
                "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n[dependencies]\n{needs}"
            ),
        ),
        (
            "src/lib.rs",
            format!("pub const VERSION: &str = \"{version}\";\n"),
        ),
        (
            "src/main.rs",
            format!("fn main() {{ println!(\"{name} {version}\"); }}\n"),
        ),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(text.len() as u64);
        header.set_mode(0o644);
        archive.append_data(
            &mut header,
            format!("{name}-{version}/{path}"),
            text.as_bytes(),
        )?;
    }
    Ok(archive.into_inner()?.finish()?)
}

fn answer(mut stream: TcpStream, files: &Files) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first)? == 0 {
            return Ok(());
        }
        let mut line = String::new();
        while reader.read_line(&mut line)? > 2 {
            line.clear();
        }
        let path = first.split(' ').nth(1).unwrap_or_default();
        let (status, body) = match files.get(path) {
            Some(body) => ("200 OK", body.as_slice()),
            None => ("404 Not Found", &[][..]),
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body)?;
    }
}

impl Registry {
    pub fn new(versions: &[Version]) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let index = format!("sparse+http://{address}/");
        let mut files = Files::from([(
            "/config.json".into(),
            format!("{{\"dl\":\"http://{address}/dl\"}}").into_bytes(),
        )]);
        for Version(name, version, days, needs) in versions {
            let archive = package(name, version, needs, &index)?;
            let entry = serde_json::json!({
                "name": name,
                "vers": version,
                "deps": needs.iter().map(|(name, version)| serde_json::json!({
                    "name": name, "req": version, "features": [], "optional": false,
                    "default_features": true, "target": null, "kind": "normal",
                })).collect::<Vec<_>>(),
                "cksum": hex::encode(Sha256::digest(&archive)),
                "features": {},
                "yanked": false,
                "pubtime": Timestamp::now().checked_sub((days * 24).hours())?.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
            });
            let path = match name.len() {
                1 | 2 => format!("/{}/{name}", name.len()),
                3 => format!("/3/{}/{name}", &name[..1]),
                _ => format!("/{}/{}/{name}", &name[..2], &name[2..4]),
            };
            let lines = files.entry(path).or_default();
            lines.extend(serde_json::to_vec(&entry)?);
            lines.push(b'\n');
            files.insert(format!("/dl/{name}/{version}/download"), archive);
        }
        let over = Arc::new(AtomicBool::new(false));
        let (ends, files) = (over.clone(), Arc::new(files));
        let thread = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if ends.load(Ordering::SeqCst) {
                    break;
                }
                let files = files.clone();
                // Cargo keeps connections open, and closes them when it ends.
                thread::spawn(move || answer(stream, &files));
            }
        });
        Ok(Self {
            address,
            over,
            thread: Some(thread),
        })
    }

    pub fn index(&self) -> String {
        format!("sparse+http://{}/", self.address)
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        // Wakes the thread, which waits for a connection.
        let _ = TcpStream::connect(self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
