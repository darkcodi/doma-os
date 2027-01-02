//! Open one HTTPS address in a verified Firefox. The launcher delivers it to
//! that launch only. There is no browser command line or control connection.
use super::{Identity, denied, verified};
use crate::keys::BROWSERS;
use crate::outside::{kinds::Apps, links::Links};
use doma_permissions::{Request, Verdict};
use doma_room_net::shared::Network;
use std::io;
use std::net::TcpListener;
use std::os::fd::BorrowedFd;
use std::time::Duration;
use url::Url;

fn url(text: &str) -> io::Result<Url> {
    if text.len() > 2000
        || text.contains(['\\', '\u{0}'])
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(denied());
    }
    let parsed = Url::parse(text).map_err(|_| denied())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(denied());
    }
    Ok(parsed)
}

/// Only an exact registered app link or an exact numeric loopback listener.
/// Missing and duplicate redirect parameters are both ambiguous.
fn check(
    apps: &dyn Apps,
    app: &str,
    address: &str,
    listener: Option<&TcpListener>,
) -> io::Result<()> {
    let start = url(address)?;
    if start.scheme() != "https" || !address.starts_with("https://") {
        return Err(denied());
    }
    let mut redirects = start
        .query_pairs()
        .filter(|(name, _)| name == "redirect_uri");
    let (_, target) = redirects.next().ok_or_else(denied)?;
    let redirect = url(&target)?;
    if redirects.next().is_some() || redirect.fragment().is_some() {
        return Err(denied());
    }
    match listener {
        None => {
            let scheme = redirect.scheme();
            if matches!(
                scheme,
                "file" | "http" | "https" | "data" | "javascript" | "about"
            ) || apps.find(&format!("x-scheme-handler/{scheme}")).as_deref() != Some(app)
            {
                return Err(denied());
            }
        }
        Some(listener) => {
            let socket = listener.local_addr()?;
            let expected = format!("http://{socket}/");
            if !socket.ip().is_loopback() || !target.starts_with(&expected) {
                return Err(denied());
            }
        }
    }
    Ok(())
}

/// On the network broker's LocalSet. The trusted launcher supplies both pidfds,
/// the app's gate, Firefox's live network and a delivery function bound to the
/// verified browser. The app can supply only the address and listener.
pub async fn open(
    peer: BorrowedFd<'_>,
    firefox: BorrowedFd<'_>,
    links: &Links,
    network: &Network,
    address: &str,
    listener: Option<&TcpListener>,
    deliver: impl AsyncFnOnce(&Identity, &str) -> io::Result<()>,
) -> io::Result<()> {
    let caller = verified(peer)?;
    let browser = verified(firefox)?;
    if links.everything
        || caller.app != links.app
        || caller.group == browser.group
        || !BROWSERS.contains(&browser.app.as_str())
        || network.group() != browser.group
    {
        return Err(denied());
    }
    check(links.apps.as_ref(), &caller.app, address, listener)?;
    let request = Request::Open {
        with: browser.app.clone(),
        name: "Firefox".into(),
        target: address.into(),
    };
    if links.gate.may(request).await != Verdict::Yes
        || verified(peer)? != caller
        || verified(firefox)? != browser
    {
        return Err(denied());
    }
    check(links.apps.as_ref(), &caller.app, address, listener)?;
    let pending = listener
        .map(|socket| network.pending_callback(caller.group, socket, Duration::from_secs(120)))
        .transpose()?;
    tokio::time::timeout(Duration::from_secs(5), deliver(&browser, address))
        .await
        .map_err(|_| io::ErrorKind::TimedOut)??;
    if verified(peer)? != caller || verified(firefox)? != browser {
        return Err(denied());
    }
    if let Some(pending) = pending {
        pending.opened();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::kinds::About;

    struct Installed;
    impl Apps for Installed {
        fn find(&self, kind: &str) -> Option<String> {
            (kind == "x-scheme-handler/claude").then(|| "download.claude".into())
        }
        fn about(&self, _: &str) -> Option<About> {
            unreachable!()
        }
        fn kind(&self, _: &str) -> Option<String> {
            unreachable!()
        }
    }

    #[test]
    fn sign_in_returns_only_to_the_registered_app_or_its_exact_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let valid = |link: &str, socket| check(&Installed, "download.claude", link, socket).is_ok();
        let begin = "https://account.example/start?redirect_uri=";
        let custom = format!("{begin}claude%3A%2F%2Fauth");
        assert!(valid(&custom, None));
        assert!(!valid(&custom, Some(&listener)));
        assert!(check(&Installed, "other", &custom, None).is_err());
        let address = listener.local_addr().unwrap();
        let callback = format!("{begin}http://{address}/callback");
        assert!(valid(&callback, Some(&listener)));
        assert!(!valid(&callback, None));
        assert!(!valid(&callback, Some(&other)));
        for wrong in [
            format!("{begin}http://{address}@evil.example/callback"),
            format!("{begin}http://{address}.evil.example/callback"),
            format!("{callback}&redirect_uri=claude://auth"),
            format!("{begin}http://localhost:{}/callback", address.port()),
            format!("http://account.example/?redirect_uri=http://{address}/callback"),
            format!("--remote {callback}"),
        ] {
            assert!(!valid(&wrong, Some(&listener)));
        }
    }
}

#[cfg(test)]
mod firefox;
