//! Downloads. HTTPS only, counted while they arrive, and never sent on to a place that wasn't checked.

use crate::address::{HEAD, Kind, kind_of, this_computer, web_url};
use crate::limits::Budget;
use crate::{Error, Limits};
use std::io::{Cursor, Read, Write};
use std::sync::Arc;
use std::time::Duration;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;

const MOST_REDIRECTS: usize = 10;

pub(crate) struct Web {
    agent: Agent,
}

/// An answer that hasn't been read yet, except for its first bytes.
pub(crate) struct Download {
    /// Where it came from in the end. What is next to it is looked up from here.
    pub url: Url,
    pub kind: Kind,
    /// The server calls it a web page.
    page: bool,
    head: Vec<u8>,
    body: ureq::BodyReader<'static>,
}

pub(crate) enum Answer {
    Found(Box<Download>),
    /// The server is there and has nothing at this address.
    Missing,
    /// It doesn't show it to everyone.
    Private,
}

fn refused(message: impl Into<String>) -> Error {
    Error::Source(message.into())
}

impl Web {
    pub fn new(limits: &Limits) -> Web {
        let tls = TlsConfig::builder()
            // The certificates of this computer, with those the owner has added.
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            // Followed here, one checked step at a time.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("doma")
            .timeout_global(Some(limits.time))
            .timeout_resolve(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build()
            .new_agent();
        Web { agent }
    }

    pub fn get(&self, address: &Url) -> Result<Answer, Error> {
        let mut url = web_url(address.as_str())?;
        url.set_fragment(None);
        for _ in 0..=MOST_REDIRECTS {
            let mut request = self.agent.get(url.as_str()).config();
            if this_computer(&url) {
                request = request.proxy(None);
            }
            let response = request
                .build()
                .call()
                .map_err(|error| explain(&url, &error))?;
            let status = response.status().as_u16();
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
            };
            match status {
                301 | 302 | 303 | 307 | 308 => {
                    let next = header("location")
                        .and_then(|to| url.join(to).ok())
                        .ok_or_else(|| {
                            refused(format!("{url} leads somewhere that isn't an address."))
                        })?;
                    let mut next = web_url(next.as_str()).map_err(|error| {
                        refused(format!("{url} leads to a place Doma doesn't open. {error}"))
                    })?;
                    // Someone else's link must not knock on the doors of this computer.
                    if this_computer(&next) && !this_computer(&url) {
                        return Err(refused(format!(
                            "{url} leads back to this computer, so Doma didn't follow it."
                        )));
                    }
                    next.set_fragment(None);
                    url = next;
                }
                200..=299 => {
                    let page = header("content-type")
                        .is_some_and(|kind| kind.trim_start().starts_with("text/html"));
                    let mut body = response.into_body().into_reader();
                    let mut head = Vec::new();
                    (&mut body)
                        .take(HEAD)
                        .read_to_end(&mut head)
                        .map_err(|error| broken_off(&url, &error))?;
                    return Ok(Answer::Found(Box::new(Download {
                        url,
                        kind: kind_of(&head),
                        page,
                        head,
                        body,
                    })));
                }
                404 | 410 => return Ok(Answer::Missing),
                401 | 403 => return Ok(Answer::Private),
                _ => {
                    return Err(refused(format!(
                        "{} answered with error {status}. Try again later.",
                        url.host_str().unwrap_or_default()
                    )));
                }
            }
        }
        Err(refused(format!("{address} leads in circles.")))
    }
}

impl Download {
    /// Whether this is a page for people. Many servers send one instead of saying that a file is missing.
    pub fn is_page(&self) -> bool {
        self.page || self.kind == Kind::Page
    }

    /// Writes all of it. Returns its hash and size.
    pub fn save(self, to: &mut dyn Write, budget: &mut Budget) -> Result<(String, u64), Error> {
        budget.file()?;
        let Download {
            url, head, body, ..
        } = self;
        budget
            .copy(&mut Cursor::new(head).chain(body), to)?
            .map_err(|error| broken_off(&url, &error))
    }
}

fn broken_off(url: &Url, error: &std::io::Error) -> Error {
    if error.kind() == std::io::ErrorKind::StorageFull {
        return refused("The disk is full.");
    }
    refused(format!(
        "The download from {} broke off: {error}. Try again.",
        url.host_str().unwrap_or_default()
    ))
}

fn explain(url: &Url, error: &ureq::Error) -> Error {
    let host = url.host_str().unwrap_or_default();
    refused(match error {
        ureq::Error::HostNotFound => {
            format!("Doma can't find {host}. Check the address and your network connection.")
        }
        ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed => {
            format!("{host} doesn't answer. Check your network connection, or try again later.")
        }
        ureq::Error::Io(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkUnreachable
            ) =>
        {
            format!("{host} doesn't answer. Check your network connection, or try again later.")
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => {
            format!("{host} can't prove who it is: {error}. Doma didn't open anything.")
        }
        // A certificate that isn't valid arrives as an error of the connection.
        ureq::Error::Io(inner) if inner.get_ref().is_some_and(|e| e.is::<rustls::Error>()) => {
            format!("{host} can't prove who it is: {inner}. Doma didn't open anything.")
        }
        error => format!("Doma couldn't read {url}: {error}."),
    })
}
