//! How this service gets to a server.
//!
//! Every program of the owner can have a part in the environment of this service. So the certificates are those of the system, the proxy is
//! that of the running system, and nothing comes from a variable.

use crate::places::Places;
use crate::service::recorded;
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};
use ureq::{Agent, Proxy};

/// Root makes it, with the certificates that the owner has added.
const CERTIFICATES: &str = "/etc/ssl/certs/ca-certificates.crt";
/// So long nothing has to come before it counts as gone.
const QUIET: Duration = Duration::from_secs(20);

/// What a request may do.
pub(crate) struct Limits {
    /// Only tests have another address. It counts for every step of a redirect, too.
    pub https_only: bool,
    pub redirects: u32,
    /// For everything together.
    pub patience: Duration,
}

/// The error is the end of a sentence.
pub(crate) fn agent(places: &Places, limits: &Limits) -> Result<Agent, &'static str> {
    let proxy = recorded(places).and_then(|setup| setup.network.proxy.clone());
    // Never around it, or somebody would learn what the owner has chosen not to tell.
    let proxy = proxy.map(|proxy| Proxy::new(&proxy)).transpose();
    let proxy = proxy.map_err(|_| "the proxy of this computer isn't one")?;
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::Specific(Arc::new(certificates())))
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build();
    Ok(Agent::config_builder()
        .tls_config(tls)
        .https_only(limits.https_only)
        .proxy(proxy)
        .max_redirects(limits.redirects)
        .user_agent("doma")
        .timeout_global(Some(limits.patience))
        .timeout_resolve(Some(QUIET))
        .timeout_connect(Some(QUIET))
        .timeout_recv_response(Some(QUIET))
        .timeout_per_read(Some(QUIET))
        .build()
        .new_agent())
}

/// None at all if nobody can read them. Then no server is believed.
fn certificates() -> Vec<ureq::tls::Certificate<'static>> {
    let text = std::fs::read(CERTIFICATES).unwrap_or_else(|error| {
        tracing::warn!("{CERTIFICATES}: {error}");
        Vec::new()
    });
    let all = parse_pem(&text).filter_map(|item| match item {
        Ok(PemItem::Certificate(one)) => Some(one),
        _ => None,
    });
    all.collect()
}
