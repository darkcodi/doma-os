//! Google's installed-app authorization code flow. Only the registered
//! desktop client's ID and secret come from disk. The endpoints, scope and
//! loopback redirect cannot be supplied by that file.
//!
//! https://developers.google.com/identity/protocols/oauth2/native-app
//! https://developers.google.com/workspace/gmail/imap/xoauth2-protocol

use crate::{
    Error, Result, message,
    storage::{self, Credential},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rustix::event::{PollFd, PollFlags, poll};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;
use zeroize::Zeroizing;

const TOKENS: &str = "https://oauth2.googleapis.com/token";
const AUTHORIZE: &str = "https://accounts.google.com/o/oauth2/v2/auth";

#[derive(Deserialize)]
struct Client {
    client_id: String,
    client_secret: String,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: u64,
}

#[derive(Clone)]
pub(crate) struct Access {
    pub(crate) value: Zeroizing<String>,
    pub(crate) oauth: bool,
    pub(crate) until: Instant,
}

impl Access {
    fn bearer(token: Token) -> Self {
        let lifetime = token.expires_in.min(3600).saturating_sub(60);
        Self {
            value: Zeroizing::new(token.access_token),
            oauth: true,
            until: Instant::now() + Duration::from_secs(lifetime),
        }
    }
}

impl Credential {
    pub(crate) fn access(&self) -> Result<Access> {
        match self {
            Self::Password(value) => Ok(Access {
                value: Zeroizing::new(value.clone()),
                oauth: false,
                until: Instant::now() + Duration::from_secs(3600),
            }),
            Self::Refresh { client, token } => {
                let settings = Client::load()?;
                if client != &settings.client_id {
                    return Err(Error::SignIn);
                }
                let response = settings.exchange(
                    TOKENS,
                    &[("refresh_token", token), ("grant_type", "refresh_token")],
                )?;
                Ok(Access::bearer(response))
            }
        }
    }
}

impl Client {
    fn load() -> Result<Self> {
        #[derive(Deserialize)]
        struct Download {
            installed: Client,
        }
        let path = storage::home()?.join("google.json");
        let file = storage::read::<Download>(&path)
            .map_err(|_| Error::GoogleClient)?
            .ok_or(Error::GoogleClient)?;
        if file.installed.client_id.is_empty() || file.installed.client_secret.is_empty() {
            return Err(Error::GoogleClient);
        }
        Ok(file.installed)
    }

    fn exchange(&self, endpoint: &str, parameters: &[(&str, &str)]) -> Result<Token> {
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .new_agent();
        let mut response = agent
            .post(endpoint)
            .send_form(
                [
                    ("client_id", self.client_id.as_str()),
                    ("client_secret", self.client_secret.as_str()),
                ]
                .into_iter()
                .chain(parameters.iter().copied()),
            )
            .map_err(|_| Error::Offline)?;
        if !response.status().is_success() {
            return Err(if response.status().is_server_error() {
                Error::Offline
            } else {
                Error::SignIn
            });
        }
        let content = Zeroizing::new(
            response
                .body_mut()
                .with_config()
                .limit(64 * 1024)
                .read_to_vec()
                .map_err(|_| Error::Offline)?,
        );
        let granted: Token = serde_json::from_slice(&content).map_err(|_| Error::SignIn)?;
        if granted.access_token.is_empty() || granted.expires_in == 0 {
            return Err(Error::SignIn);
        }
        Ok(granted)
    }
}

fn nonce() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Secure)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Keep a clone on the UI thread to interrupt a pending browser sign-in.
#[derive(Clone)]
pub struct Cancel(Arc<UnixStream>);

impl Cancel {
    pub fn cancel(&self) {
        let _ = self.0.shutdown(Shutdown::Write);
    }
}

/// Open the URL in the default browser and pass this handle to Mail::authorize.
pub struct Google {
    client: Client,
    address: String,
    state: String,
    verifier: Zeroizing<String>,
    redirect: String,
    url: String,
    listener: TcpListener,
    cancel: Cancel,
    cancelled: UnixStream,
}

impl Google {
    /// A Google Cloud Desktop client file in Mail's private state folder,
    /// normally ~/.local/state/doma/mail/google.json.
    /// An app password works without that registration.
    pub fn configured() -> bool {
        Client::load().is_ok()
    }

    pub fn start(address: &str) -> Result<Self> {
        Self::begin(message::account(address)?, Client::load()?)
    }

    fn begin(address: String, client: Client) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Error::Offline)?;
        let redirect = format!(
            "http://{}/",
            listener.local_addr().map_err(|_| Error::Offline)?
        );
        let (signal, cancelled) = UnixStream::pair().map_err(|_| Error::Offline)?;
        let state = nonce()?;
        let verifier = Zeroizing::new(nonce()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let url = Url::parse_with_params(
            AUTHORIZE,
            [
                ("client_id", client.client_id.as_str()),
                ("response_type", "code"),
                ("redirect_uri", &redirect),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("scope", "https://mail.google.com/"),
                ("prompt", "consent"),
                ("access_type", "offline"),
                ("login_hint", &address),
            ],
        )
        .map_err(|_| Error::GoogleClient)?
        .to_string();
        Ok(Self {
            client,
            address,
            state,
            verifier,
            redirect,
            url,
            listener,
            cancel: Cancel(Arc::new(signal)),
            cancelled,
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn cancel_handle(&self) -> Cancel {
        self.cancel.clone()
    }

    pub(crate) fn finish(self) -> Result<(String, Credential, Access)> {
        self.finish_at(TOKENS)
    }

    fn finish_at(self, endpoint: &str) -> Result<(String, Credential, Access)> {
        let code = Zeroizing::new(self.wait()?);
        let mut granted = self.client.exchange(
            endpoint,
            &[
                ("code", &code),
                ("redirect_uri", &self.redirect),
                ("code_verifier", &self.verifier),
                ("grant_type", "authorization_code"),
            ],
        )?;
        let token = granted
            .refresh_token
            .take()
            .filter(|v| !v.is_empty())
            .ok_or(Error::SignIn)?;
        let save = Credential::Refresh {
            client: self.client.client_id,
            token,
        };
        Ok((self.address, save, Access::bearer(granted)))
    }

    fn wait(&self) -> Result<String> {
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut watch = [
                PollFd::new(&self.listener, PollFlags::IN),
                PollFd::new(&self.cancelled, PollFlags::IN),
            ];
            let limit = left.try_into().map_err(|_| Error::Cancelled)?;
            if poll(&mut watch, Some(&limit)).map_err(|_| Error::Cancelled)? == 0
                || !watch[1].revents().is_empty()
            {
                return Err(Error::Cancelled);
            }
            let (mut browser, _) = self.listener.accept().map_err(|_| Error::Cancelled)?;
            let Some(result) = self.callback(&mut browser) else {
                let _ = browser.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n");
                continue;
            };
            let _ = browser.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Mail. You can close this tab.");
            return result;
        }
    }

    fn callback(&self, browser: &mut TcpStream) -> Option<Result<String>> {
        let timeout = Some(Duration::from_secs(3));
        browser.set_read_timeout(timeout).ok()?;
        browser.set_write_timeout(timeout).ok()?;
        let mut reader = BufReader::new(browser.take(16 * 1024));
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let target = line
            .strip_prefix("GET /?")?
            .split_once(" HTTP/")?
            .0
            .to_string();
        let mut host = None;
        loop {
            line.clear();
            if reader.read_line(&mut line).ok()? == 0 {
                return None;
            }
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("Host")
            {
                host = Some(value.trim().to_owned());
            }
        }
        if format!("http://{}/", host?) != self.redirect {
            return None;
        }
        let mut state = None;
        let mut code = None;
        let mut denied = false;
        for (key, value) in url::form_urlencoded::parse(target.as_bytes()) {
            match key.as_ref() {
                "state" if state.is_none() => state = Some(value),
                "code" if code.is_none() => code = Some(value),
                "state" | "code" => return None,
                "error" => denied = true,
                _ => {}
            }
        }
        if state.as_deref()? != self.state {
            return None;
        }
        if denied {
            return Some(Err(Error::Cancelled));
        }
        Some(Ok(code.filter(|s| !s.is_empty())?.into_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_client_only_comes_from_private_state() {
        // Isolate HOME and XDG paths without changing other tests' environment.
        if let Ok(expected) = std::env::var("DOMA_TEST_MAIL_CONFIGURED") {
            assert_eq!(Google::configured(), expected == "yes");
            return;
        }
        let file = "doma/mail/google.json";
        let client = serde_json::json!({
            "installed": {"client_id": "desktop", "client_secret": "private"}
        });
        for state in [".local/state", "custom"] {
            let home = tempfile::tempdir().unwrap();
            let mut test = std::process::Command::new(std::env::current_exe().unwrap());
            test.args([
                "--exact",
                "google::tests::google_client_only_comes_from_private_state",
            ])
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME");
            if state == "custom" {
                test.env("XDG_STATE_HOME", home.path().join(state));
            }
            storage::write(&home.path().join(".config").join(file), &client).unwrap();
            assert!(
                test.env("DOMA_TEST_MAIL_CONFIGURED", "no")
                    .status()
                    .unwrap()
                    .success()
            );
            storage::write(&home.path().join(state).join(file), &client).unwrap();
            assert!(
                test.env("DOMA_TEST_MAIL_CONFIGURED", "yes")
                    .status()
                    .unwrap()
                    .success()
            );
        }
    }

    fn sample() -> Google {
        Google::begin(
            "user@gmail.com".into(),
            Client {
                client_id: "desktop".into(),
                client_secret: "unpublished".into(),
            },
        )
        .unwrap()
    }

    fn visit(host: std::net::SocketAddr, query: &str) -> String {
        let mut socket = TcpStream::connect_timeout(&host, Duration::from_secs(3)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(socket, "GET /?{query} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut reply = String::new();
        socket.read_to_string(&mut reply).unwrap();
        reply
    }

    #[test]
    fn cancellation_wakes_the_browser_wait_without_a_timer() {
        let google = sample();
        google.cancel_handle().cancel();
        assert_eq!(google.wait(), Err(Error::Cancelled));
    }

    #[test]
    fn browser_callback_needs_matching_state_and_only_the_token_endpoint_sees_the_verifier() {
        let flow = sample();
        let params = Url::parse(flow.url())
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect::<std::collections::HashMap<_, _>>();
        assert_eq!(
            params["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(flow.verifier.as_bytes()))
        );
        assert!(!flow.url().contains(flow.verifier.as_str()));
        assert!(!flow.url().contains("unpublished"));
        assert_eq!(params["scope"], "https://mail.google.com/");
        let host = flow.listener.local_addr().unwrap();
        let tokens = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let endpoint = format!("http://{}/token", tokens.local_addr().unwrap());
        let verifier = flow.verifier.clone();
        std::thread::scope(|scope| {
            let result = scope.spawn(move || flow.finish_at(&endpoint));
            assert!(visit(host, "state=unknown&code=fake").contains("400 Bad Request"));
            let page = visit(host, &format!("state={}&code=right", params["state"]));
            assert!(page.contains("Return to Mail"));
            assert!(!page.contains("right"));
            let limit = Duration::from_secs(4).try_into().unwrap();
            assert_eq!(
                poll(&mut [PollFd::new(&tokens, PollFlags::IN)], Some(&limit)).unwrap(),
                1
            );
            let (mut socket, _) = tokens.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(4)))
                .unwrap();
            let mut input = BufReader::new(&socket);
            let mut size = 0;
            for line in input.by_ref().lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(length) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
                    size = length.parse().unwrap();
                }
            }
            let mut data = vec![0; size];
            input.read_exact(&mut data).unwrap();
            let fields =
                url::form_urlencoded::parse(&data).collect::<std::collections::HashMap<_, _>>();
            assert_eq!(fields["code_verifier"], *verifier);
            assert_eq!(fields["code"], "right");
            assert_eq!(fields["grant_type"], "authorization_code");
            assert_eq!(fields["client_secret"], "unpublished");
            let data = r#"{"access_token":"brief","refresh_token":"later","expires_in":3600}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{data}",
                data.len()
            )
            .unwrap();
            let (address, saved, access) = result.join().unwrap().unwrap();
            assert_eq!(address, "user@gmail.com");
            assert_eq!(*access.value, "brief");
            assert!(matches!(&saved, Credential::Refresh { token, .. } if token == "later"));
        });
    }
}
