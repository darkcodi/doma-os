//! A display name can suggest a local initial. It never supplies the lookup
//! name. Skip private suffixes, where the next label can identify a tenant.
use super::SIDE;
use doma_mail_core::Header;
use doma_toolkit::*;
use kurbo::{Circle, Shape};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Site(String);

impl Site {
    pub(crate) fn url(&self) -> String {
        format!("https://icon.horse/icon/{}/{SIDE}", self.0)
    }

    pub(super) fn domain(&self) -> &str {
        &self.0
    }
}

pub(super) enum Mark {
    Company(Site),
    Initial(char, Paint),
    Envelope,
}

pub(super) fn sender(header: &Header) -> Mark {
    let Some(host) = header.sender_domain() else {
        return Mark::Envelope;
    };
    let Some(domain) = doma_permissions::site(&host) else {
        return Mark::Envelope;
    };
    if crate::fetch::host(&format!("https://{host}/")).as_deref() != Some(&host)
        || psl::suffix(host.as_bytes()).and_then(|s| s.typ()) != Some(psl::Type::Icann)
        || domain.ends_with(".arpa")
        || matches!(
            domain.as_str(),
            "example.com" | "example.org" | "example.net"
        )
    {
        return Mark::Envelope;
    }
    let local = header.from.split_once('@').unwrap().0;
    let name = header.sender.trim();
    // An address that spells out the person's name is useful for work and
    // school accounts too. Two words alone don't distinguish a bank from a person.
    let owner = local.split('+').next().unwrap_or_default();
    let personal = name.split_whitespace().count() >= 2
        && name
            .split_whitespace()
            .flat_map(str::chars)
            .map(|c| c.to_ascii_lowercase())
            .eq(owner
                .chars()
                .filter(|c| !matches!(c, '.' | '-' | '_'))
                .map(|c| c.to_ascii_lowercase()));
    if personal
        || matches!(
            domain.as_str(),
            "gmail.com"
                | "googlemail.com"
                | "icloud.com"
                | "me.com"
                | "mac.com"
                | "outlook.com"
                | "hotmail.com"
                | "live.com"
                | "msn.com"
                | "yahoo.com"
                | "yahoo.co.uk"
                | "yahoo.co.jp"
                | "ymail.com"
                | "aol.com"
                | "proton.me"
                | "protonmail.com"
                | "pm.me"
                | "fastmail.com"
                | "gmx.com"
                | "gmx.de"
                | "web.de"
                | "mail.com"
                | "mail.ru"
                | "yandex.ru"
                | "yandex.com"
                | "qq.com"
                | "163.com"
                | "tuta.com"
                | "tutanota.com"
        )
    {
        let Some(initial) = name
            .chars()
            .chain(local.chars())
            .find(|c| c.is_alphanumeric())
        else {
            return Mark::Envelope;
        };
        const COLORS: [Paint; 6] = [
            Paint::CardFrameBlack,
            Paint::OnLightBrightMagenta,
            Paint::Table,
            Paint::Private,
            Paint::StorageApps,
            Paint::OnLightBrightCyan,
        ];
        let shade = header.from.bytes().fold(0usize, |v, c| {
            v.wrapping_mul(31)
                .wrapping_add(c.to_ascii_lowercase() as usize)
        });
        return Mark::Initial(
            initial.to_uppercase().next().unwrap_or(initial),
            COLORS[shade % COLORS.len()],
        );
    }
    Mark::Company(Site(domain))
}

#[derive(Debug, PartialEq)]
struct Disc(Paint);

impl Control for Disc {
    fn draw(&self, cx: &mut DrawCx) {
        let r = cx.rect();
        let radius = f64::from(r.width.min(r.height)) / 2.;
        let center = (f64::from(r.x) + radius, f64::from(r.y) + radius);
        cx.shape(Circle::new(center, radius).to_path(0.1), cx.color(self.0));
    }
}

impl super::Logos {
    pub fn mark(&self, header: &Header, cx: &ViewCx) -> View {
        let side = cx.look().size.icon;
        match sender(header) {
            Mark::Initial(letter, color) => {
                let disc = View::of("", Role::None, Disc(color)).size(side, side);
                let initial = row([text(letter.to_string()).strong().ink(Paint::Light)])
                    .justify(Justify::Center)
                    .size(side, side);
                return stack([disc, initial]).size(side, side).rigid();
            }
            Mark::Company(site) => {
                if let Some(picture) = self.pictures.get(&site) {
                    return image(picture.clone(), Fit::Whole).size(side, side).rigid();
                }
            }
            Mark::Envelope => {}
        }
        icon(if header.unread { "mail" } else { "mail-read" }, side)
    }
}
