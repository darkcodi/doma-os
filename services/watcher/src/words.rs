//! The balloons, and what apps are called.

use std::path::Path;

use doma_bus::types::{Noticed, Sign, Trouble};

/// A title and a text. A click leads to Problems in Task Manager.
pub fn balloon(noticed: &Noticed) -> (String, String) {
    let name = &noticed.name;
    if noticed.what == Trouble::Memory {
        let held = noticed.signs.iter().find_map(|sign| match sign {
            // With what is compressed, it can be more than there is.
            Sign::Holds { bytes, of } if bytes > of => Some(gigabytes(*bytes)),
            Sign::Holds { bytes, of } => {
                Some(format!("{} of {}", gigabytes(*bytes), gigabytes(*of)))
            }
            _ => None,
        });
        let held = held.unwrap_or_default();
        return (
            "The memory is nearly full".into(),
            format!("{name} holds {held}. Closing something helps. Click here to see more."),
        );
    }
    let is_silent = noticed.signs.contains(&Sign::Silent);
    let title = match is_silent {
        true => format!("{name} isn't responding"),
        false => format!("{name} may be stuck"),
    };
    let what = match is_silent {
        true => "It keeps a processor busy without a pause.",
        false => "Something in it keeps a processor busy without a pause.",
    };
    let did = match (noticed.lowered, is_silent) {
        (true, true) => " Doma lets everything else go first until it answers again.",
        (true, false) => " Doma lets everything else go first until it stops or you use it.",
        (false, _) => "",
    };
    (title, format!("{what}{did} Click here to see why."))
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

/// The name in the desktop file of an app. `ids` are the names that it may have there.
pub fn name_of(ids: &[&str], places: impl Iterator<Item = impl AsRef<Path>>) -> Option<String> {
    let places: Vec<_> = places.collect();
    let mut files = ids.iter().flat_map(|id| {
        let file = format!("applications/{id}.desktop");
        places.iter().map(move |place| place.as_ref().join(&file))
    });
    files.find_map(|file| {
        let text = std::fs::read_to_string(file).ok()?;
        let mut lines = text.lines().map(str::trim);
        lines.find(|line| *line == "[Desktop Entry]")?;
        let mut lines = lines.take_while(|line| !line.starts_with('['));
        let name =
            lines.find_map(|line| line.strip_prefix("Name")?.trim_start().strip_prefix('='))?;
        Some(name.trim().to_owned()).filter(|name| !name.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balloon_says_what_happens_and_what_doma_does() {
        let mut firefox = Noticed {
            what: Trouble::Stuck,
            name: "Firefox".into(),
            signs: vec![Sign::Silent, Sign::NothingRead],
            lowered: true,
            ..Noticed::default()
        };
        let (title, text) = balloon(&firefox);
        assert_eq!(title, "Firefox isn't responding");
        assert_eq!(
            text,
            "It keeps a processor busy without a pause. Doma lets everything else go first until it answers again. \
             Click here to see why."
        );
        firefox.signs.remove(0);
        firefox.lowered = false;
        let (title, text) = balloon(&firefox);
        assert_eq!(title, "Firefox may be stuck");
        assert!(!text.contains("Doma"), "{text}");
        firefox.what = Trouble::Memory;
        firefox.signs = vec![Sign::Holds {
            bytes: 5_600_000_000,
            of: 8_200_000_000,
        }];
        assert_eq!(
            balloon(&firefox).1,
            "Firefox holds 5.2 GB of 7.6 GB. Closing something helps. Click here to see more."
        );
    }

    #[test]
    fn an_app_is_called_as_in_its_desktop_file() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("applications")).unwrap();
        let text = "# made by hand\n[Desktop Entry]\nName[de]=Feuerfuchs\nName = Firefox\n[Desktop Action new]\nName=New\n";
        std::fs::write(folder.path().join("applications/firefox.desktop"), text).unwrap();
        let places = || [Path::new("/nowhere"), folder.path()].into_iter();
        let name = name_of(&["org.mozilla.firefox", "firefox"], places());
        assert_eq!(name.as_deref(), Some("Firefox"));
        assert_eq!(name_of(&["gimp"], places()), None);
    }
}
