//! What the list has: the services that systemd knows, and those that a switch of the profile would bring.

use doma_profile::Setup;
use doma_units::systemd::{Service, Starts, State};
use doma_units::table::{self, Known, Needs, Usually};

/// Which service: that of the system or that of whoever is signed in, and its name without `.service`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub session: bool,
    pub unit: String,
}

impl Key {
    pub fn system(unit: &str) -> Key {
        Key {
            session: false,
            unit: unit.into(),
        }
    }

    /// As it is in addresses and in the names of controls: `docker`, `session/pipewire`.
    pub fn text(&self) -> String {
        match self.session {
            true => format!("session/{}", self.unit),
            false => self.unit.clone(),
        }
    }

    pub fn read(text: &str) -> Key {
        let unit = text.strip_prefix("session/");
        Key {
            session: unit.is_some(),
            unit: unit.unwrap_or(text).into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub key: Key,
    pub name: String,
    pub about: String,
    pub icon: &'static str,
    /// `None` if it came neither with NixOS nor with Doma, so the owner has added it.
    pub needs: Option<Needs>,
    pub known: Option<&'static Known>,
    /// What systemd says. `None` if it has no such service, because its switch is off.
    pub service: Option<Service>,
    pub starts: Starts,
}

impl Row {
    /// The system needs it, so it is pale and has the lock.
    pub fn is_systems(&self) -> bool {
        self.needs.is_some_and(|needs| needs != Needs::Nobody)
    }

    /// The session ends with it.
    pub fn ends(&self) -> bool {
        table::ends_session(&self.key.unit, self.key.session)
    }

    pub fn state(&self) -> State {
        self.service
            .as_ref()
            .map_or(State::Off, |service| service.state)
    }

    /// It runs, or is about to.
    pub fn is_on(&self) -> bool {
        matches!(
            self.state(),
            State::Running | State::Starting | State::Restarting | State::Done | State::Stopping
        )
    }

    pub fn state_word(&self) -> &'static str {
        match self.state() {
            State::Off => "",
            State::Starting => "Starting",
            State::Running => "Running",
            State::Restarting => "Restarting",
            State::Stopping => "Stopping",
            State::Done => "Done",
            State::Failed => "Failed",
        }
    }

    /// The switch of the profile that brings it.
    pub fn switch(&self) -> Option<&'static str> {
        self.known?.switch.as_deref()
    }

    /// It can be started and stopped here. The files for Search belong to a part of the session that is always there.
    pub fn can_act(&self) -> bool {
        self.service.is_some()
    }
}

pub fn starts_word(starts: Starts) -> &'static str {
    match starts {
        Starts::ByItself => "By itself",
        Starts::WhenNeeded => "When needed",
        Starts::Never => "Never",
    }
}

/// How a service starts while its switch is on.
pub fn usually(known: &Known) -> Starts {
    match known.starts {
        Usually::ByItself => Starts::ByItself,
        Usually::WhenNeeded => Starts::WhenNeeded,
    }
}

/// `services.printing` in a setup.
pub fn is_switched_on(setup: &Setup, switch: &str) -> bool {
    let name = switch.strip_prefix("services.").unwrap_or(switch);
    let schema = || {
        let entry = doma_profile::Schema::current()
            .profile
            .iter()
            .find(|entry| entry.key == switch);
        entry
            .and_then(|entry| entry.default.as_ref()?.as_bool())
            .unwrap_or(false)
    };
    setup.services.get(name).copied().unwrap_or_else(schema)
}

/// Sorted by name. Without `all`, only what somebody may want or not.
pub fn rows(system: &[Service], session: &[Service], setup: Option<&Setup>, all: bool) -> Vec<Row> {
    let there = |session: bool, list: &[Service]| -> Vec<Row> {
        list.iter()
            .filter_map(|service| row(session, service, all))
            .collect()
    };
    let mut rows = there(false, system);
    rows.extend(there(true, session));
    for known in table::all().iter().filter(|known| known.switch.is_some()) {
        let key = Key::system(&known.unit);
        if rows.iter().any(|row| row.key == key) {
            continue;
        }
        let on = setup
            .zip(known.switch.as_deref())
            .is_some_and(|(setup, switch)| is_switched_on(setup, switch));
        // The system doesn't have it yet, or it is no unit at all.
        let starts = if on && known.made_by_session {
            usually(known)
        } else {
            Starts::Never
        };
        rows.push(named(key, known, None, starts));
    }
    rows.sort_by_cached_key(|row| (row.name.to_lowercase(), row.key.clone()));
    rows
}

fn named(key: Key, known: &'static Known, service: Option<Service>, starts: Starts) -> Row {
    let icon = match known.needs {
        Needs::Nobody => known.icon.as_deref().unwrap_or("puzzle"),
        _ => "lock",
    };
    Row {
        key,
        name: known.name.clone(),
        about: known.about.clone(),
        icon,
        needs: Some(known.needs),
        known: Some(known),
        service,
        starts,
    }
}

fn row(session: bool, service: &Service, all: bool) -> Option<Row> {
    let key = Key {
        session,
        unit: service.unit.clone(),
    };
    let needs = table::needs(&service.unit, session);
    let is_systems = needs.is_some_and(|needs| needs != Needs::Nobody);
    if is_systems && !all {
        return None;
    }
    let starts = service.starts;
    if let Some(known) = table::find(&service.unit, session) {
        return Some(named(key, known, Some(service.clone()), starts));
    }
    // What did its part of the start and has ended says nothing to anybody, and neither does what is only a file.
    let says_nothing = !service.is_loaded
        || (service.is_once && matches!(service.state, State::Off | State::Done));
    if is_systems && says_nothing {
        return None;
    }
    let (name, about) = match needs {
        None => (
            words(&service.unit),
            "Added by you, in your profile".to_owned(),
        ),
        Some(_) => (service.unit.clone(), service.about.clone()),
    };
    let icon = if is_systems { "lock" } else { "puzzle" };
    Some(Row {
        key,
        name,
        about,
        icon,
        needs,
        known: None,
        service: Some(service.clone()),
        starts,
    })
}

/// `Paperless web` for `paperless-web`.
fn words(unit: &str) -> String {
    let words = unit.replace(['-', '_'], " ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => unit.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(unit: &str, state: State, is_once: bool) -> Service {
        Service {
            unit: unit.into(),
            about: format!("The maker's words about {unit}"),
            state,
            since: None,
            starts: Starts::ByItself,
            has_trigger: false,
            is_once,
            is_loaded: true,
            group: None,
        }
    }

    #[test]
    fn the_list_has_what_somebody_may_want_and_the_tick_shows_the_rest() {
        let system = [
            service("docker", State::Running, false),
            service("NetworkManager", State::Running, false),
            service("paperless-web", State::Running, false),
            service("systemd-tmpfiles-setup", State::Done, true),
            service("systemd-something-new", State::Running, false),
            service("logrotate-checkconf", State::Failed, true),
        ];
        let setup = serde_json::json!({"schema": 1, "name": "Studio", "build": "0.2.2", "services": {"search-index": true, "bluetooth": false}});
        let setup: Setup = serde_json::from_value(setup).unwrap();
        let names = |all: bool| -> Vec<String> {
            let rows = rows(&system, &[], Some(&setup), all);
            rows.iter()
                .map(|row| format!("{}, {}", row.name, starts_word(row.starts)))
                .collect()
        };
        assert_eq!(
            names(false),
            [
                "Bluetooth, Never",
                "Docker, By itself",
                "Index files for Search, By itself",
                "Paperless web, By itself",
                "Printing, Never",
                "Tailscale, Never",
            ]
        );
        assert_eq!(
            names(true),
            [
                "Bluetooth, Never",
                "Docker, By itself",
                "Index files for Search, By itself",
                "logrotate-checkconf, By itself",
                "Network, By itself",
                "Paperless web, By itself",
                "Printing, Never",
                "systemd-something-new, By itself",
                "Tailscale, Never",
            ]
        );
        let all = rows(&system, &[], Some(&setup), true);
        let find = |name: &str| all.iter().find(|row| row.name == name).unwrap();
        assert_eq!(find("Paperless web").about, "Added by you, in your profile");
        assert_eq!(
            (find("Paperless web").icon, find("Network").icon),
            ("puzzle", "lock")
        );
        assert_eq!(
            find("systemd-something-new").about,
            "The maker's words about systemd-something-new"
        );
    }

    #[test]
    fn a_key_survives_the_way_through_an_address() {
        for key in [
            Key::system("getty@tty1"),
            Key {
                session: true,
                unit: "pipewire".into(),
            },
        ] {
            assert_eq!(Key::read(&key.text()), key);
        }
    }
}
