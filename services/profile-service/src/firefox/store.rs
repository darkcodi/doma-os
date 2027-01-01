//! Extensions from addons.mozilla.org, by their ID. What the store says and what it sends goes through `doma-firefox-reader`. **The checksum, the
//! size and the ID have to fit before the file goes anywhere,** and Firefox itself checks Mozilla's signature.
//!
//! Every program of the owner can have a part in the environment of this service. So the certificates are those of the system, the proxy is that of the
//! running system, and nothing comes from a variable.
//!
//! What didn't come is tried again only after another start of Firefox.

use super::state::look;
use super::who;
use crate::error::{Failure, Result};
use crate::places::Places;
use crate::service::{Service, recorded};
use doma_firefox::extension_id;
use doma_firefox_files::extensions::Offer;
use doma_firefox_files::{File as Kind, profiles_ini, reader};
use rustix::fs::MemfdFlags;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};
use ureq::{Agent, Proxy};

/// Mozilla's store. An offer with a file anywhere else is none.
pub(super) const STORE: &str = "https://addons.mozilla.org";
/// Root makes it, with the certificates that the owner has added.
const CERTIFICATES: &str = "/etc/ssl/certs/ca-certificates.crt";

/// So long nothing has to come before it counts as gone.
const QUIET: Duration = Duration::from_secs(20);
/// For a whole file.
const PATIENCE: Duration = Duration::from_secs(300);

/// The number that NetworkManager has for a connection that reaches the internet.
const ONLINE: u32 = 70;

fn failed(what: impl std::fmt::Display) -> Failure {
    Failure::failed(format!("addons.mozilla.org: {what}"))
}

/// The store, as this computer gets there.
pub(super) struct Store {
    agent: Agent,
    address: String,
}

impl Store {
    pub fn of(places: &Places) -> Result<Store> {
        let address = places.firefox.as_ref().map(|theirs| theirs.store.clone());
        let address = address.unwrap_or_else(|| STORE.into());
        let proxy = recorded(places).and_then(|setup| setup.network.proxy.clone());
        // Never around it, or somebody would learn what the owner has chosen not to tell.
        let proxy = proxy.map(|proxy| Proxy::new(&proxy)).transpose();
        let proxy = proxy.map_err(|_| failed("the proxy of this computer isn't one"))?;
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::Specific(Arc::new(certificates())))
            .unversioned_rustls_crypto_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            // Only tests have another address.
            .https_only(address.starts_with("https:"))
            .proxy(proxy)
            .max_redirects(3)
            .user_agent("doma")
            .timeout_global(Some(PATIENCE))
            .timeout_resolve(Some(QUIET))
            .timeout_connect(Some(QUIET))
            .timeout_recv_response(Some(QUIET))
            .timeout_per_read(Some(QUIET))
            .build()
            .new_agent();
        Ok(Store { agent, address })
    }

    /// Everything at this path, if it isn't longer than `most`.
    fn read(&self, path: &str, most: usize) -> Result<Vec<u8>> {
        let answer = self.agent.get(format!("{}{path}", self.address)).call();
        let mut answer = answer.map_err(failed)?;
        let mut bytes = Vec::new();
        let mut body = answer.body_mut().as_reader().take(most as u64 + 1);
        body.read_to_end(&mut bytes).map_err(failed)?;
        match bytes.len() > most {
            true => Err(failed("more came than it has said")),
            false => Ok(bytes),
        }
    }

    /// What the store says about an extension, and that it is about this one.
    pub fn offer(&self, id: &str) -> Result<Offer> {
        // It comes from a file that every program can write, and goes into an address.
        extension_id(id).map_err(|_| failed("no extension has such an ID"))?;
        let path = format!("/api/v5/addons/addon/{}/", in_an_address(id));
        let answer = in_memory(&self.read(&path, Kind::Offer.most())?)?;
        let offer = reader::offer(&answer).map_err(failed)?;
        match offer.id == id {
            true => Ok(offer),
            false => Err(failed("it has answered about another extension")),
        }
    }

    /// The file of an extension for this version of Firefox, and whether it wants to be the default search engine.
    pub fn get(&self, id: &str, firefox: &str) -> Result<(Vec<u8>, bool)> {
        let offer = self.offer(id)?;
        if profiles_ini::is_newer(&offer.from, firefox) {
            return Err(failed(format!(
                "it needs Firefox {} or a newer one",
                offer.from
            )));
        }
        let elsewhere = || failed("the file is somewhere else");
        let path = offer.address.strip_prefix(STORE).ok_or_else(elsewhere)?;
        let size = usize::try_from(offer.size).map_err(failed)?;
        let bytes = self.read(path, size.min(Kind::Download.most()))?;
        if bytes.len() != size || hex::encode(Sha256::digest(&bytes)) != offer.sha256 {
            return Err(failed("another file came than it has said"));
        }
        let manifest = reader::manifest(&in_memory(&bytes)?).map_err(failed)?;
        // Mozilla gives one to those that have none. It is in the signature then, and Firefox compares it.
        match manifest.id.is_none_or(|own| own == id) {
            true => Ok((bytes, manifest.wants_searches)),
            false => Err(failed("the file is that of another extension")),
        }
    }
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

fn in_an_address(text: &str) -> String {
    let is_plain = |c: u8| c.is_ascii_alphanumeric() || b"-._~".contains(&c);
    let letters = text.bytes().map(|c| match is_plain(c) {
        true => char::from(c).to_string(),
        false => format!("%{c:02X}"),
    });
    letters.collect()
}

/// For the reader, which takes only files. Nobody else gets at this one.
fn in_memory(bytes: &[u8]) -> Result<File> {
    let file = rustix::fs::memfd_create("doma-firefox", MemfdFlags::CLOEXEC);
    let mut file = File::from(file.map_err(failed)?);
    file.write_all(bytes).map_err(failed)?;
    Ok(file)
}

/// Whether there is a way to the store now that costs nothing. Whoever can't say that gets a yes.
async fn has_a_network(service: &Service) -> bool {
    if service.is_metered().await {
        return false;
    }
    let Some(bus) = service.system_bus().await else {
        return true;
    };
    let state = async {
        const NETWORK: &str = "org.freedesktop.NetworkManager";
        let path = "/org/freedesktop/NetworkManager";
        let network = zbus::Proxy::new(bus, NETWORK, path, NETWORK).await?;
        network.get_property::<u32>("State").await
    };
    state.await.is_ok_and(|state| state == ONLINE) || !has_manager(bus).await
}

/// Without NetworkManager, nobody knows.
async fn has_manager(bus: &zbus::Connection) -> bool {
    let has = async {
        let names = zbus::fdo::DBusProxy::new(bus).await?;
        let name = zbus::names::BusName::try_from("org.freedesktop.NetworkManager")?;
        zbus::Result::Ok(names.name_has_owner(name).await?)
    };
    has.await.unwrap_or(false)
}

/// Gets what is missing, for as long as the service runs. Nobody waits for it: Firefox takes an extension at its next start.
pub(super) async fn follow(service: Arc<Service>) {
    loop {
        let wanted = service.firefox.wanted().await;
        // As at a sign-in before the Wi-Fi is there. That is no try yet.
        if wanted.is_empty() || !has_a_network(&service).await {
            continue;
        }
        let done = service.apart(move |service| {
            get(service, &wanted);
            look(&service.write()?);
            Ok(())
        });
        if let Err(failure) = done.await {
            tracing::info!("Extensions for Firefox wait for the next look: {failure}");
        }
    }
}

fn get(service: &Service, wanted: &BTreeSet<String>) {
    let places = &service.places;
    let store = Store::of(places);
    let firefox = who::installed(places).map(|firefox| firefox.version);
    for id in wanted {
        let come = || -> Result<bool> {
            let store = store.as_ref().map_err(Failure::clone)?;
            let (file, searches) = store.get(id, firefox.as_deref().unwrap_or_default())?;
            service.firefox.keep(id, &file)?;
            Ok(searches)
        };
        let came = come();
        if let Err(failure) = &came {
            tracing::info!("{id} isn't here: {failure}");
        }
        service.firefox.came(id, came.ok());
    }
}

/// What the store calls these extensions. Those that it doesn't name aren't in there.
pub(super) fn names(service: &Service, of: &BTreeSet<String>) -> Vec<(String, String)> {
    let store = match Store::of(&service.places) {
        Ok(store) if !of.is_empty() => store,
        _ => return Vec::new(),
    };
    let name = |id: &String| {
        let offer = store.offer(id);
        let offer = offer.inspect_err(|failure| tracing::info!("{id} has no name: {failure}"));
        Some((id.clone(), offer.ok()?.name))
    };
    of.iter().filter_map(name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_one_part_of_an_address() {
        assert_eq!(in_an_address("a@b.example"), "a%40b.example");
        assert_eq!(in_an_address("{4853-e1d}"), "%7B4853-e1d%7D");
        assert_eq!(in_an_address("../x?y#z"), "..%2Fx%3Fy%23z");
    }
}
