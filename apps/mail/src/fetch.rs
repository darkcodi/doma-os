//! External pictures. Only the Mail worker calls `get`, after permission.
//! The renderer never gets a socket. Only the locked-down picture reader
//! sees the downloaded file, and the file never gets a name on disk.

use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use doma_toolkit::Picture;
use rustix::fs::{MemfdFlags, SealFlags};
use ureq::{
    Agent, Body,
    http::Response,
    tls::{RootCerts, TlsConfig},
    unversioned::transport::DefaultConnector,
};
use url::Url;

mod address;

#[cfg(test)]
mod tests;

const MAX_FILE: usize = 4 << 20;
const MAX_SIDE: u32 = 1024;
const ACCEPT: &str = "image/jpeg, image/png, image/webp, image/gif, image/avif";

/// The permission dialog uses exactly the same parser as the worker.
/// Looking at a message or the list of hosts does not even resolve a name.
pub(crate) fn host(source: &str) -> Option<String> {
    address::parse(source)?.domain().map(str::to_owned)
}

/// One handle per batch. Shutdown also interrupts a stalled socket read,
/// including the TLS handshake. Connect and DNS have their own deadlines.
#[derive(Default)]
pub(crate) struct Cancel {
    stopped: AtomicBool,
    client: OnceLock<Agent>,
}

impl Cancel {
    pub(crate) fn cancel(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(client) = self.client.get() {
            client.clone().shutdown();
        }
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn check(&self) -> io::Result<()> {
        if self.cancelled() {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(())
        }
    }
}

/// A client dedicated to this one message. It cannot use a system proxy
/// (which could resolve a different address), a browser session or Gmail.
fn client() -> Agent {
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .proxy(None)
        .https_only(true)
        .max_redirects(0)
        .max_response_header_size(32 << 10)
        .timeout_global(Some(Duration::from_secs(15)))
        .timeout_resolve(Some(Duration::from_secs(4)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .build();
    Agent::with_parts(config, DefaultConnector::new(), address::Public)
}

/// Blocking. Errors deliberately don't include URLs, which can contain a
/// recipient identifier even if the filename just looks like a picture.
pub(crate) fn get(source: &str, cancel: &Cancel) -> io::Result<Picture> {
    let url = address::parse(source).ok_or(io::ErrorKind::InvalidInput)?;
    cancel.check()?;
    let agent = cancel.client.get_or_init(client);
    cancel.check()?;
    let response = request(agent, &url)?;
    decode(response, cancel)
}

fn request(agent: &Agent, url: &Url) -> io::Result<Response<Body>> {
    agent
        .get(url.as_str())
        .header("Accept", ACCEPT)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| io::Error::other("Couldn't download this picture."))
}

pub(super) fn decode(mut response: Response<Body>, cancel: &Cancel) -> io::Result<Picture> {
    cancel.check()?;
    let mime = response
        .body()
        .mime_type()
        .ok_or(io::ErrorKind::InvalidData)?;
    if response.status() != 200
        || !ACCEPT
            .split(", ")
            .any(|kind| kind.eq_ignore_ascii_case(mime))
        || response
            .headers()
            .get("Content-Encoding")
            .is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        || response.headers().get("Content-Length").is_some_and(|v| {
            v.to_str()
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .is_none_or(|len| len > MAX_FILE)
        })
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let mut file = File::from(rustix::fs::memfd_create("mail-picture", flags)?);
    let mut input = response.body_mut().as_reader().take(MAX_FILE as u64 + 1);
    let mut buf = [0; 16 * 1024];
    let mut size = 0;
    loop {
        cancel.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n;
        if size > MAX_FILE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        file.write_all(&buf[..n])?;
    }
    cancel.check()?;
    let seals = SealFlags::WRITE | SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL;
    rustix::fs::fcntl_add_seals(&file, seals)?;
    let path = format!("/proc/self/fd/{}", file.as_raw_fd());
    let image =
        doma_pictures::small(Path::new(&path), MAX_SIDE).map_err(|_| io::ErrorKind::InvalidData)?;
    cancel.check()?;
    Ok(Picture {
        width: image.width,
        height: image.height,
        pixels: image.pixels.into(),
    })
}
