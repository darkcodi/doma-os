//! The systemd scope of an app, `app-doma-<id>-<pid>.scope`. Its name is how the portal, the watcher and others know which app a
//! process belongs to, because an app can't leave its scope.

/// So much room is there for the ID, beside the rest of the name and a number of 10 digits.
const LONGEST: usize = 255 - "app-doma--.scope".len() - 10;

/// The scope for this app and its first process. What systemd doesn't take in a name is written as `\x2d`, as it does that itself.
pub fn unit(app: &str, pid: u32) -> String {
    let mut name = String::new();
    for byte in app.bytes() {
        let letter = match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' => char::from(byte).to_string(),
            _ => format!("\\x{byte:02x}"),
        };
        // The whole name of a scope can have 255 characters. An ID that is cut off would have the answers of another app.
        if name.len() + letter.len() > LONGEST {
            break;
        }
        name.push_str(&letter);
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

/// The app that this process belongs to, if that runs in a room: the first process of its scope is `doma-room`. No app can change that. `proc`
/// is `/proc`.
pub fn room_of(proc: &std::path::Path, pid: u32) -> Option<String> {
    let group = std::fs::read_to_string(proc.join(format!("{pid}/cgroup"))).ok()?;
    let path = group.lines().find_map(|line| line.strip_prefix("0::"))?;
    let (app, unit) = path
        .split('/')
        .find_map(|unit| Some((app_of(unit)?, unit)))?;
    let first = unit.strip_suffix(".scope")?.rsplit_once('-')?.1;
    let program = std::fs::read_link(proc.join(format!("{first}/exe"))).ok()?;
    // Nix makes `.doma-room-wrapped` of a program that it wraps, and the kernel adds " (deleted)" once a file is gone.
    let name = program.file_name()?.to_string_lossy();
    name.contains("doma-room").then_some(app)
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
            "flathub.io.github.a_long_name_of_a_maker.A_Long_Name-of-an-App",
        ] {
            let unit = unit(app, 4123);
            assert_eq!(app_of(&unit).as_deref(), Some(app), "{unit}");
        }
        let longest = "a-".repeat(100);
        assert!(unit(&longest, u32::MAX).len() <= 255);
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

        // This process is in no room, whatever its scope is called.
        assert_eq!(
            room_of(std::path::Path::new("/proc"), std::process::id()),
            None
        );
    }
}
