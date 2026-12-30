//! Whether to look now. The timers of `nix/modules/lookout.nix` come a while after each sign-in and once a day, so on a computer that
//! is started often they come more often than a look is needed.

use crate::memory::{Memory, today};
use jiff::civil::Date;
use std::fs;
use std::path::Path;

/// On a battery, a look can wait so many days for a cable. Some laptops hardly ever see one while they run.
const PATIENCE: i32 = 3;

pub fn is_due(memory: &Memory) -> bool {
    let on_battery = on_battery(Path::new("/sys/class/power_supply"));
    decide(memory.last_look(), today(), on_battery)
}

fn decide(last: Option<Date>, today: Date, on_battery: bool) -> bool {
    let Some(last) = last else {
        return true;
    };
    match last.until(today).map(|span| span.get_days()) {
        Ok(0) => false,
        // The clock was wrong, then or now.
        Ok(..0) | Err(_) => true,
        Ok(days) => !on_battery || days >= PATIENCE,
    }
}

/// There is a cable for power, and it isn't plugged in.
fn on_battery(supplies: &Path) -> bool {
    let read = |path: &Path, name: &str| fs::read_to_string(path.join(name)).unwrap_or_default();
    let mut cables = Vec::new();
    for one in fs::read_dir(supplies).into_iter().flatten().flatten() {
        let place = one.path();
        if matches!(read(&place, "type").trim(), "Mains" | "USB") {
            cables.push(read(&place, "online").trim() != "0");
        }
    }
    !cables.is_empty() && !cables.contains(&true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_a_day_and_on_a_battery_every_third() {
        let day = |text: &str| text.parse::<Date>().unwrap();
        let today = day("2027-01-02");
        for (last, on_battery, due) in [
            (None, true, true),
            (Some("2027-01-02"), false, false),
            (Some("2027-01-01"), false, true),
            (Some("2027-01-01"), true, false),
            (Some("2026-12-31"), true, false),
            (Some("2026-12-30"), true, true),
            // More than a month is counted in days, too.
            (Some("2026-11-02"), true, true),
            // The clock was wrong.
            (Some("2031-01-01"), true, true),
        ] {
            assert_eq!(decide(last.map(day), today, on_battery), due, "{last:?}");
        }
    }

    #[test]
    fn a_pc_is_never_on_battery() {
        let folder = tempfile::tempdir().unwrap();
        let put = |name: &str, kind: &str, online: Option<&str>| {
            let place = folder.path().join(name);
            fs::create_dir_all(&place).unwrap();
            fs::write(place.join("type"), format!("{kind}\n")).unwrap();
            if let Some(online) = online {
                fs::write(place.join("online"), format!("{online}\n")).unwrap();
            }
        };
        assert!(!on_battery(folder.path()));
        assert!(!on_battery(Path::new("/nothing/here")));
        // That of a mouse.
        put("hidpp_battery_0", "Battery", Some("1"));
        assert!(!on_battery(folder.path()));
        put("AC", "Mains", Some("0"));
        assert!(on_battery(folder.path()));
        put("AC", "Mains", Some("1"));
        assert!(!on_battery(folder.path()));
    }
}
