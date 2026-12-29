//! The systemd scope of an app, `app-doma-<id>-<pid>.scope`. Its name is how the portal, the watcher and others know which app a
//! process belongs to, because an app can't leave its scope.

/// The scope for this app and its first process. What systemd doesn't take in a name is written as `\x2d`, as it does that itself.
pub fn unit(app: &str, pid: u32) -> String {
    let mut name = String::new();
    // With all of it, 255 characters are the limit.
    for byte in app.bytes().take(50) {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' => name.push(byte.into()),
            _ => name.push_str(&format!("\\x{byte:02x}")),
        }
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
}
