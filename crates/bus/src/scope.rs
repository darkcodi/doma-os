//! The systemd scope of an app, `app-doma-<id>-<pid>.scope`. Its name is how the portal, the watcher and others know which app a
//! process belongs to, because an app can't leave its scope.

/// The scope for this app and its first process. What systemd doesn't take in a name is written as `\x2d`, as it does that itself.
pub fn unit(app: &str, pid: u32) -> String {
    // With all of it, 255 characters are the limit. The rest is 26 at most, with the longest number.
    const LONGEST: usize = 225;
    // An app with a name that is too long gets one that no app can have, because there is a `/` in it. Cut off, it could be another's.
    const CUT: &str = "\\x2f";
    let mut name = String::new();
    for byte in app.bytes() {
        let next = match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' => char::from(byte).to_string(),
            _ => format!("\\x{byte:02x}"),
        };
        if name.len() + next.len() > LONGEST - CUT.len() {
            name.push_str(CUT);
            break;
        }
        name.push_str(&next);
    }
    format!("app-doma-{name}-{pid}.scope")
}

/// The app that a scope is for, exactly as [`unit`] got it. `None` if it isn't one of these.
pub fn app_of(unit: &str) -> Option<String> {
    let name = unit.strip_prefix("app-doma-")?.strip_suffix(".scope")?;
    let (name, pid) = name.rsplit_once('-')?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut parts = name.split("\\x");
    let mut app = parts.next()?.as_bytes().to_vec();
    for part in parts {
        app.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        app.extend(part[2..].bytes());
    }
    String::from_utf8(app).ok()
}

/// The app that a process belongs to, by its `/proc/<pid>/cgroup`.
pub fn app_of_group(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|line| line.strip_prefix("0::"))?;
    path.rsplit('/').find_map(app_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_an_app_comes_back_as_it_was() {
        for app in [
            "firefox",
            "org.gnome.Calculator-dev",
            "download.free-converter.0123456789ab",
            "a_b",
            "ä x\\x2d",
        ] {
            let unit = unit(app, 4123);
            assert_eq!(app_of(&unit).as_deref(), Some(app), "{unit}");
        }
        assert_eq!(
            unit("a-b", 7),
            "app-doma-a\\x2db-7.scope",
            "as systemd-escape writes it"
        );
        for other in [
            "app-doma-firefox.scope",
            "app-gnome-x-1.scope",
            "app-doma-a\\xzz-1.scope",
            "session-2.scope",
        ] {
            assert_eq!(app_of(other), None, "{other}");
        }
        let group = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-doma-firefox-41.scope/inner\n";
        assert_eq!(app_of_group(group).as_deref(), Some("firefox"));
    }

    /// The portal goes by this name, so two apps must never have the same.
    #[test]
    fn a_long_name_never_becomes_that_of_another_app() {
        let short = "download.free-converter-for-films.0123456789abcdef";
        assert_eq!(short.len(), 50);
        let long = format!("{short}-2.fedcba987654");
        assert_eq!(app_of(&unit(&long, 7)).as_deref(), Some(long.as_str()));
        // Each of these takes four characters. What doesn't fit gets a name that no app can have.
        let strange = "ä".repeat(100);
        let unit = unit(&strange, u32::MAX);
        assert!(unit.len() <= 255, "{}", unit.len());
        assert!(app_of(&unit).is_none_or(|app| app.contains('/')), "{unit}");
    }
}
