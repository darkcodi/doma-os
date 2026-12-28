//! Power schemes: named sets of the times and speeds that a computer has while it is plugged in and while it isn't.
//!
//! What counts is in `away`, `away-on-battery`, `power` and `power-on-battery`, whoever wrote it. A scheme only lends its
//! values: [`choose`] writes them there. Which one is in force isn't written down anywhere, because it can be seen: it is the one
//! with the same values ([`scheme_in_force`]). So the two can't contradict each other.

use crate::{Change, Computers, Minutes, PowerScheme, SchemeValues, Setup, Speed};
use serde_json::Value;

const KEY: &str = "power-schemes";

/// The schemes that every Doma has. The first one has the values that count if nobody has chosen anything.
pub const SCHEMES: [(&str, PowerScheme); 4] = [
    (
        "Laptop",
        PowerScheme {
            plugged_in: values(15, 0, Speed::AsNeeded),
            on_battery: values(10, 20, Speed::SavePower),
        },
    ),
    (
        "Desk",
        PowerScheme {
            plugged_in: values(30, 0, Speed::AsNeeded),
            on_battery: values(15, 30, Speed::AsNeeded),
        },
    ),
    (
        "Presentation",
        PowerScheme {
            plugged_in: values(0, 0, Speed::AsNeeded),
            on_battery: values(0, 0, Speed::AsNeeded),
        },
    ),
    (
        "Battery saver",
        PowerScheme {
            plugged_in: values(5, 15, Speed::SavePower),
            on_battery: values(3, 5, Speed::SavePower),
        },
    ),
];

/// With 0 for never.
const fn values(displays_off: u32, sleep: u32, speed: Speed) -> SchemeValues {
    const fn after(minutes: u32) -> Minutes {
        match minutes {
            0 => Minutes::Never,
            minutes => Minutes::After(minutes),
        }
    }
    SchemeValues {
        displays_off: after(displays_off),
        sleep: after(sleep),
        speed,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedScheme {
    pub name: String,
    pub scheme: PowerScheme,
    /// Every Doma has one with this name, so it can't be deleted.
    pub comes_with_doma: bool,
    /// It is in the profile. Deleting one that comes with Doma brings its first values back.
    pub is_own: bool,
}

/// All schemes to choose from: those that come with Doma, and then the owner's by name.
pub fn schemes(setup: &Setup) -> Vec<NamedScheme> {
    let own = &setup.power_schemes;
    let first = SCHEMES.iter().map(|(name, scheme)| NamedScheme {
        name: (*name).into(),
        scheme: *own.get(*name).unwrap_or(scheme),
        comes_with_doma: true,
        is_own: own.contains_key(*name),
    });
    let is_new = |name: &String| SCHEMES.iter().all(|(known, _)| known != name);
    let others = own.iter().filter(|(name, _)| is_new(name));
    let others = others.map(|(name, scheme)| NamedScheme {
        name: name.clone(),
        scheme: *scheme,
        comes_with_doma: false,
        is_own: true,
    });
    first.chain(others).collect()
}

/// What counts now, as a scheme.
pub fn values_in_force(setup: &Setup) -> PowerScheme {
    PowerScheme {
        plugged_in: SchemeValues {
            displays_off: setup.away.displays_off,
            sleep: setup.away.sleep,
            speed: setup.power.speed,
        },
        on_battery: SchemeValues {
            displays_off: setup.away_on_battery.displays_off,
            sleep: setup.away_on_battery.sleep,
            speed: setup.power_on_battery.speed,
        },
    }
}

/// The scheme with exactly the values that count now, or `None` if somebody has set others.
///
/// If several have the same, it is `chosen`, the one that was chosen last, as far as the caller remembers. After that, one of the
/// owner's comes first: whoever has just saved a copy of *Laptop* wants to see its name.
pub fn scheme_in_force(setup: &Setup, chosen: Option<&str>) -> Option<NamedScheme> {
    let now = values_in_force(setup);
    let same = schemes(setup)
        .into_iter()
        .filter(|named| named.scheme == now);
    same.min_by_key(|named| (Some(named.name.as_str()) != chosen, named.comes_with_doma))
}

/// Puts the values of a scheme in force on this computer. All of them go into one call of `Apply`.
pub fn choose(scheme: &PowerScheme, here: &Computers) -> Vec<Change> {
    let PowerScheme {
        plugged_in,
        on_battery,
    } = scheme;
    let speed = |speed: Speed| serde_json::to_value(speed).unwrap_or_default();
    [
        ("away.displays-off", Value::from(plugged_in.displays_off)),
        ("away.sleep", plugged_in.sleep.into()),
        ("power.speed", speed(plugged_in.speed)),
        (
            "away-on-battery.displays-off",
            on_battery.displays_off.into(),
        ),
        ("away-on-battery.sleep", on_battery.sleep.into()),
        ("power-on-battery.speed", speed(on_battery.speed)),
    ]
    .map(|(key, value)| Change::Set {
        key: key.into(),
        value,
        computers: here.clone(),
    })
    .into()
}

/// Keeps a scheme under this name, in place of one with the same name.
///
/// For all computers if somebody gives it a name. What is changed below it afterwards is only for the computer where that happens,
/// as the times are: the others go on having the ones that they had, and the same name for them.
pub fn save_scheme(name: &str, scheme: &PowerScheme, computers: Computers) -> Change {
    Change::Set {
        key: format!("{KEY}.{name}"),
        value: serde_json::to_value(scheme).unwrap_or_default(),
        computers,
    }
}

/// Deletes one of the owner's, or gives one that comes with Doma its first values again. What counts stays as it is.
pub fn delete_scheme(name: &str, computers: Computers) -> Change {
    Change::Unset {
        key: format!("{KEY}.{name}"),
        computers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        serde_json::from_str(r#"{"schema": 1, "name": "Studio", "build": "1.0"}"#).unwrap()
    }

    fn name(setup: &Setup, chosen: Option<&str>) -> Option<String> {
        scheme_in_force(setup, chosen).map(|named| named.name)
    }

    #[test]
    fn the_first_scheme_is_what_counts_without_a_choice() {
        assert_eq!(values_in_force(&setup()), SCHEMES[0].1);
        assert_eq!(name(&setup(), None).as_deref(), Some("Laptop"));
    }

    #[test]
    fn what_is_in_force_follows_the_values() {
        let mut setup = setup();
        setup.away.sleep = Minutes::After(7);
        assert_eq!(name(&setup, Some("Laptop")), None);
        // What is changed below belongs to the scheme, also if it comes with Doma.
        let mine = values_in_force(&setup);
        setup.power_schemes.insert("Laptop".into(), mine);
        assert_eq!(name(&setup, None).as_deref(), Some("Laptop"));
        setup.power_schemes.insert("Train".into(), mine);
        assert_eq!(name(&setup, Some("Train")).as_deref(), Some("Train"));
        assert_eq!(name(&setup, None).as_deref(), Some("Train"));
        assert_eq!(name(&setup, Some("Laptop")).as_deref(), Some("Laptop"));
        let all = schemes(&setup);
        let names: Vec<&str> = all.iter().map(|named| named.name.as_str()).collect();
        assert_eq!(
            names,
            ["Laptop", "Desk", "Presentation", "Battery saver", "Train"]
        );
        assert!(all[0].comes_with_doma && all[0].is_own && all[0].scheme == mine);
        assert!(!all[1].is_own && !all[4].comes_with_doma);
    }
}
