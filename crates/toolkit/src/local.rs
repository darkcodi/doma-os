//! The clock on the wall, in the time zone that is set right now.

use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use std::path::Path;

/// The time here. `ZonedDateTime::now` goes on using the last time zone for some minutes after somebody has changed it.
/// Whoever shows a time has it from [`Cx::now`](crate::Cx::now) or from here.
pub fn local_time() -> ZonedDateTime {
    Timestamp::now().to_zoned_datetime(local_zone())
}

/// The time zone of the computer, as it is right now.
pub fn local_zone() -> TimeZone {
    // One that is only for this program, such as in a test.
    if std::env::var_os("TZ").is_some() {
        return TimeZone::system();
    }
    zone_at(Path::new("/etc/localtime")).unwrap_or_else(TimeZone::system)
}

/// The time zone that this link leads to, by its name.
fn zone_at(link: &Path) -> Option<TimeZone> {
    let target = std::fs::read_link(link).ok()?;
    let (_, name) = target.to_str()?.rsplit_once("/zoneinfo/")?;
    TimeZone::get(name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn another_time_zone_counts_at_once() {
        let etc = tempfile::tempdir().unwrap();
        let link = etc.path().join("localtime");
        let name = || Some(zone_at(&link)?.iana_name()?.to_owned());
        assert_eq!(name(), None, "without the file, jiff says what it is");
        for zone in ["Europe/Berlin", "America/Argentina/Ushuaia", "UTC"] {
            let _ = std::fs::remove_file(&link);
            symlink(format!("/etc/zoneinfo/{zone}"), &link).unwrap();
            assert_eq!(name().as_deref(), Some(zone));
        }
        // Somebody has copied the file instead.
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "TZif2").unwrap();
        assert_eq!(name(), None);
    }
}
