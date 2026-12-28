//! Printers that this computer itself offers to its network: those on USB that need no driver, over `ipp-usb`. CUPS finds the
//! printers of all other computers, and leaves out what its own one announces. So this asks Avahi.

use crate::ipp::clean;
use futures_util::StreamExt;
use std::collections::BTreeSet;
use std::num::NonZero;
use std::time::Duration;
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath};

/// What `ipp-usb` offers. Over TLS there would be the same once more.
const KIND: &str = "_ipp._tcp";
const BROWSER: &str = "org.freedesktop.Avahi.ServiceBrowser";
/// Avahi knows by itself what this computer announces, so it answers at once.
const PATIENCE: Duration = Duration::from_secs(3);
/// Nobody has as many.
const MOST: usize = 50;

/// Interface, protocol, name, kind, domain, host, protocol, address, port, notes and flags.
type Service = (
    i32,
    i32,
    String,
    String,
    String,
    String,
    i32,
    String,
    u16,
    Vec<Vec<u8>>,
    u32,
);

#[zbus::proxy(
    interface = "org.freedesktop.Avahi.Server",
    default_service = "org.freedesktop.Avahi",
    default_path = "/"
)]
trait Avahi {
    fn service_browser_new(
        &self,
        interface: i32,
        protocol: i32,
        kind: &str,
        domain: &str,
        flags: u32,
    ) -> zbus::Result<OwnedObjectPath>;

    #[allow(clippy::too_many_arguments, reason = "Avahi wants to know them")]
    fn resolve_service(
        &self,
        interface: i32,
        protocol: i32,
        name: &str,
        kind: &str,
        domain: &str,
        address: i32,
        flags: u32,
    ) -> zbus::Result<Service>;
}

/// A printer that this computer announces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Here {
    /// `Xerox B230 (USB)`
    pub name: String,
    pub domain: String,
    pub model: String,
    pub place: String,
}

pub(crate) async fn printers() -> Vec<Here> {
    let asked = async { announced(&Connection::system().await?).await };
    match tokio::time::timeout(PATIENCE, asked).await {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            tracing::warn!("Avahi doesn't say what this computer announces: {error}");
            Vec::new()
        }
        Err(_) => {
            tracing::warn!("Avahi doesn't answer");
            Vec::new()
        }
    }
}

async fn announced(bus: &Connection) -> zbus::Result<Vec<Here>> {
    // Of any interface, of any protocol, or in its own domain.
    const ANY: i32 = -1;
    /// The computer that is asked announces it.
    const IS_LOCAL: u32 = 8;
    let avahi = AvahiProxy::new(bus).await?;
    // Listening comes first: the names can be faster than the answer.
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(BROWSER)
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, bus, NonZero::new(256)).await?;
    let browser = avahi.service_browser_new(ANY, ANY, KIND, "", 0).await?;
    // A name comes once for each interface.
    let mut names = BTreeSet::new();
    while let Some(signal) = signals.next().await {
        let signal = signal?;
        let header = signal.header();
        if header.path().map(|path| path.as_str()) != Some(browser.as_str()) {
            continue;
        }
        match header.member().map(|member| member.as_str()) {
            Some("ItemNew") => {
                type Item = (i32, i32, String, String, String, u32);
                let (_, _, name, _, domain, flags) = signal.body().deserialize::<Item>()?;
                if flags & IS_LOCAL != 0 && names.len() < MOST {
                    names.insert((name, domain));
                }
            }
            // Everything that it knew already was said. Printers of others are for CUPS.
            Some("CacheExhausted" | "AllForNow" | "Failure") => break,
            _ => {}
        }
    }
    let mut found = Vec::new();
    for (name, domain) in names {
        let service = avahi.resolve_service(ANY, ANY, &name, KIND, &domain, ANY, 0);
        match service.await {
            Ok(service) => found.extend(here(&service)),
            // It was just unplugged.
            Err(error) => tracing::debug!("a printer is gone again: {error}"),
        }
    }
    Ok(found)
}

fn here((_, _, name, _, domain, _, _, _, _, notes, _): &Service) -> Option<Here> {
    let note = |key: &str| {
        let mut notes = notes.iter().map(|note| String::from_utf8_lossy(note));
        let value = notes.find_map(|note| {
            let (name, value) = note.split_once('=')?;
            name.eq_ignore_ascii_case(key).then(|| clean(value))
        });
        value.filter(|value| !value.is_empty())
    };
    // A printer that CUPS itself shares.
    if note("printer-type").is_some() {
        return None;
    }
    // The same words that CUPS has for the printer on its USB port.
    let model = match (note("usb_MFG"), note("usb_MDL")) {
        (Some(maker), Some(model)) if !model.starts_with(&maker) => {
            Some(format!("{maker} {model}"))
        }
        (_, Some(model)) => Some(model),
        _ => note("ty"),
    };
    Some(Here {
        name: name.clone(),
        domain: domain.clone(),
        model: model.unwrap_or_default(),
        place: note("note").unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;

    const PATH: &str = "/Client1/ServiceBrowser1";

    /// Avahi, with a printer on USB, one that CUPS shares, and one of another computer.
    struct Made;

    #[zbus::interface(name = "org.freedesktop.Avahi.Server")]
    impl Made {
        async fn service_browser_new(
            &self,
            #[zbus(connection)] bus: &Connection,
            _interface: i32,
            _protocol: i32,
            kind: &str,
            _domain: &str,
            _flags: u32,
        ) -> OwnedObjectPath {
            // Before the answer, as it can be.
            for (at, name, flags) in [
                (1, "Xerox B230 (USB)", 8_u32 | 16),
                (2, "Xerox B230 (USB)", 8 | 16),
                (2, "Laser @ harbor", 8 | 16),
                (2, "Epson ET-2850", 1),
            ] {
                let item = (at, 0, name, kind, "local", flags);
                let sent = bus.emit_signal(None::<&str>, PATH, BROWSER, "ItemNew", &item);
                sent.await.unwrap();
            }
            let sent = bus.emit_signal(None::<&str>, PATH, BROWSER, "CacheExhausted", &());
            sent.await.unwrap();
            OwnedObjectPath::try_from(PATH).unwrap()
        }

        #[allow(clippy::too_many_arguments, reason = "Avahi wants to know them")]
        fn resolve_service(
            &self,
            _interface: i32,
            _protocol: i32,
            name: &str,
            kind: &str,
            domain: &str,
            _address: i32,
            _flags: u32,
        ) -> Service {
            let notes: &[&str] = match name.starts_with("Xerox") {
                true => &[
                    "ty=Xerox B230\u{7}",
                    "usb_MFG=Xerox",
                    "usb_MDL=B230",
                    "note=",
                ],
                false => &["ty=Laser", "printer-type=0x801046"],
            };
            let notes = notes.iter().map(|note| note.as_bytes().to_vec()).collect();
            let (name, kind, domain) = (name.into(), kind.into(), domain.into());
            let (host, address) = ("harbor.local".into(), "127.0.0.1".into());
            (1, 0, name, kind, domain, host, 0, address, 60000, notes, 8)
        }
    }

    #[tokio::test]
    async fn a_printer_on_usb_is_announced_by_this_computer_and_found() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let avahi = zbus::connection::Builder::unix_stream(theirs)
            .server(zbus::Guid::generate())
            .p2p()
            .serve_at("/", Made)
            .build();
        let bus = zbus::connection::Builder::unix_stream(ours).p2p().build();
        let (_avahi, bus) = tokio::try_join!(avahi, bus).unwrap();
        let found = tokio::time::timeout(PATIENCE, announced(&bus)).await;
        assert_eq!(
            found.unwrap().unwrap(),
            [Here {
                name: "Xerox B230 (USB)".into(),
                domain: "local".into(),
                model: "Xerox B230".into(),
                place: String::new(),
            }]
        );
    }
}
