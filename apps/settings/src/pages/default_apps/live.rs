//! The apps of this computer.

use super::{Installed, Opens, Source, Tell};
use doma_bus::handler::{self, LISTS};
use doma_taskbar::follow::{Follow, Followed};
use doma_taskbar::installed::Places;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;

/// Larger than any list of kinds.
const MOST: u64 = 8 << 20;

pub struct Live {
    places: Places,
    /// `~/.config`
    settings: PathBuf,
}

impl Live {
    pub fn from_env() -> Live {
        let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let home = || PathBuf::from(set("HOME").unwrap_or_default()).join(".config");
        Live {
            places: Places::from_environment(|name| std::env::var_os(name)),
            settings: set("XDG_CONFIG_HOME").map_or_else(home, PathBuf::from),
        }
    }
}

impl Source for Live {
    fn installed(&self) -> Installed {
        let mut endings = BTreeMap::new();
        let mut aliases = BTreeSet::new();
        for data in self.places.data() {
            if let Some(list) = read(&data.join("mime/globs2")) {
                read_endings(&list, &mut endings);
            }
            if let Some(list) = read(&data.join("mime/aliases")) {
                let lines = list.lines().filter_map(|line| line.split_once(' '));
                aliases.extend(lines.map(|(other, _)| other.to_owned()));
            }
        }
        for (kind, endings) in &mut endings {
            best_first(kind, endings);
        }
        Installed {
            apps: self.places.openers(),
            endings,
            aliases,
        }
    }

    fn opens(&self, kinds: &[String]) -> Opens {
        let app = |kind: &String| {
            let id = match kind.starts_with("x-scheme-handler/") {
                true => handler::find(kind),
                false => handler::find_for_file(kind),
            };
            Some((kind.clone(), id?))
        };
        kinds.iter().filter_map(app).collect()
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let folders = self.places.data().iter();
        let followed = Followed {
            folders: folders.map(|data| data.join("applications")).collect(),
            files: LISTS.iter().map(|list| self.settings.join(list)).collect(),
        };
        Box::pin(async move {
            let own = tell.clone();
            let follow = Follow::start(followed, move || own());
            if let Err(error) = &follow {
                tracing::warn!("changes to apps don't show by themselves: {error}");
                tell();
            }
            std::future::pending::<()>().await;
            drop(follow);
        })
    }
}

fn read(path: &Path) -> Option<String> {
    let file = fs::metadata(path).ok()?;
    let bytes = (file.len() <= MOST).then(|| fs::read(path).ok())??;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Reads lines such as `50:image/png:*.png`, from the
/// [database of kinds](https://specifications.freedesktop.org/shared-mime-info-spec/latest/). Whole names such as `makefile` count, too.
fn read_endings(list: &str, endings: &mut BTreeMap<String, Vec<String>>) {
    for line in list.lines().filter(|line| !line.starts_with('#')) {
        let mut parts = line.splitn(4, ':').skip(1);
        let (Some(kind), Some(pattern)) = (parts.next(), parts.next()) else {
            continue;
        };
        let ending = pattern.strip_prefix('*').unwrap_or(pattern);
        let is_ending = ending.starts_with('.') || ending.len() == pattern.len();
        if !is_ending || ending.contains(['*', '?', '[']) || ending.len() > 40 {
            continue;
        }
        let own = endings.entry(kind.to_owned()).or_default();
        let ending = doma_permissions::plain(ending);
        if !own.contains(&ending) {
            own.push(ending);
        }
    }
}

/// `.html` before `.htm`, and `.jpg` before `.jfif`.
fn best_first(kind: &str, endings: &mut [String]) {
    let name = kind.split_once('/').map_or(kind, |(_, name)| name);
    endings.sort_by_key(|ending| {
        let ending = ending.trim_start_matches('.');
        (ending != "jpg", ending != name)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_come_from_the_list_of_the_system() {
        let list = "# a comment\n80:text/html:*.htm\n80:text/html:*.html\n50:image/jpeg:*.jfif\n\
                    50:image/jpeg:*.jpeg\n50:image/jpeg:*.jpg\n50:text/plain:*,v\n50:text/plain:*.txt\n\
                    50:text/plain:*.txt:cs\n50:text/x-makefile:makefile\n50:a/b:*.[1-9]\nbroken\n";
        let mut endings = BTreeMap::new();
        read_endings(list, &mut endings);
        for (kind, endings) in &mut endings {
            best_first(kind, endings);
        }
        let of = |kind: &str| endings.get(kind).map(|all| all.join(", "));
        assert_eq!(of("text/html").as_deref(), Some(".html, .htm"));
        assert_eq!(of("image/jpeg").as_deref(), Some(".jpg, .jpeg, .jfif"));
        assert_eq!(of("text/plain").as_deref(), Some(".txt"));
        assert_eq!(of("text/x-makefile").as_deref(), Some("makefile"));
        assert_eq!(of("a/b"), None);
    }

    /// How long a look takes on this computer: `-- --ignored --nocapture a_look_at_this_computer`.
    #[test]
    #[ignore = "looks at the apps of this computer"]
    fn a_look_at_this_computer() {
        let live = Live::from_env();
        let start = std::time::Instant::now();
        let installed = live.installed();
        let kinds: Vec<String> = super::super::rows::kinds(&installed)
            .map(str::to_owned)
            .collect();
        let read = start.elapsed();
        let opens = live.opens(&kinds);
        let (apps, all) = (installed.apps.len(), kinds.len());
        println!(
            "{apps} apps in {read:?}, {} of {all} kinds in {:?}",
            opens.len(),
            start.elapsed()
        );
    }
}
