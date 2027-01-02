//! Finds the apps that open a file.
//!
//! Going by the [MIME applications specification](https://specifications.freedesktop.org/mime-apps-spec/latest/): what the
//! owner has chosen comes first, then what the system suggests, then the usual app, and then any app that says it can.

use crate::disk::read;
use crate::kinds;
use crate::model::{AppIcon, Known as WithAnswers, Opener, Openers};
use doma_bus::handler::{LISTS, List, is_text, usual};
use doma_taskbar::installed::{Opener as Installed, Places};
use doma_taskbar::model::apps::Catalog;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

/// Kinds of files, and the ID of the app that opens them.
type Choices = BTreeMap<String, String>;

/// Where to look for apps.
#[derive(Debug, Clone, Default)]
pub struct Apps {
    /// `~/.config`, and the folders of the system for the same.
    pub settings: Vec<PathBuf>,
    /// Folders with `applications/` in them.
    pub data: Vec<PathBuf>,
    /// What the profile says. `None` as long as nobody knows: then the list that Doma has written for other programs counts.
    profile: Arc<Mutex<Option<Choices>>>,
    known: Arc<Mutex<Option<Known>>>,
}

/// The apps that are installed, for as long as nothing changes in the folders they are in.
#[derive(Debug)]
struct Known {
    folders: Vec<(PathBuf, Option<SystemTime>)>,
    apps: Arc<Vec<Installed>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Apps {
    pub fn new(settings: Vec<PathBuf>, data: Vec<PathBuf>) -> Self {
        Apps {
            settings,
            data,
            ..Apps::default()
        }
    }

    pub fn from_environment(home: &Path) -> Self {
        let list = |name: &str| -> Vec<PathBuf> {
            let value = std::env::var_os(name).unwrap_or_default();
            std::env::split_paths(&value)
                .filter(|path| path.is_absolute())
                .collect()
        };
        let or = |list: Vec<PathBuf>, other: &[PathBuf]| {
            if list.is_empty() {
                other.to_vec()
            } else {
                list
            }
        };
        let mut settings = or(list("XDG_CONFIG_HOME"), &[home.join(".config")]);
        settings.extend(or(list("XDG_CONFIG_DIRS"), &["/etc/xdg".into()]));
        let mut data = or(list("XDG_DATA_HOME"), &[home.join(".local/share")]);
        data.extend(or(
            list("XDG_DATA_DIRS"),
            &["/usr/local/share".into(), "/usr/share".into()],
        ));
        Apps::new(settings, data)
    }

    /// The profile says which apps open what. That counts at once, and not only once it is in the list for other programs.
    pub fn follow(&self, choices: &Choices) {
        *lock(&self.profile) = Some(choices.clone());
    }

    /// The same order as a double-click, without opening each file in a folder.
    pub(super) fn icon_for_kind(&self, kind: &str) -> Option<crate::model::AppIcon> {
        let apps = self.installed();
        let at = *for_kind(kind, &apps, &self.lists()).first()?;
        Some(apps[at].app.icon.clone())
    }

    /// The ID of the app for this file, if there is one.
    pub fn for_file(&self, path: &Path) -> Option<String> {
        self.openers(&[path.to_owned()]).usual
    }

    /// Puts a file that was opened on the list that the main menu shows, and other apps in their dialogs.
    pub fn remember(&self, path: &Path) {
        let Some(data) = self.data.first() else {
            return;
        };
        let now = jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        if let Err(e) = doma_platform::recent::add(data, path, kind_of(path), "Explorer", &now) {
            let name = crate::home::name_of(path);
            tracing::info!("{name} isn't on the list of recent files: {e}");
        }
    }

    /// The apps for all of these files: those that say they can, the usual one first, and all others.
    pub fn openers(&self, files: &[PathBuf]) -> Openers {
        let installed = self.installed();
        let lists = self.lists();
        let mut kinds: Vec<&str> = files.iter().map(|file| kind_of(file)).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let mut each = kinds
            .iter()
            .map(|kind| for_kind(kind, &installed, &lists))
            .collect::<Vec<_>>()
            .into_iter();
        let mut can = each.next().unwrap_or_default();
        let mut usual = can.first().copied();
        for others in each {
            usual = usual.filter(|usual| others.first() == Some(usual));
            can.retain(|app| others.contains(app));
        }
        let opener = |app: &Installed| Opener {
            id: app.app.id.clone(),
            name: app.app.name.clone(),
            icon: app.app.icon.clone(),
        };
        let mut others: Vec<Opener> = (0..installed.len())
            .filter(|at| !can.contains(at))
            .map(|at| &installed[at])
            .filter(|app| app.takes_files && !app.app.hidden)
            .map(opener)
            .collect();
        others.sort_by_cached_key(|app| app.name.to_lowercase());
        Openers {
            kind: match kinds.as_slice() {
                // Nobody knows what that is, so it isn't one kind either.
                ["application/octet-stream"] => None,
                [one] => Some((*one).to_owned()),
                _ => None,
            },
            usual: usual.map(|at| installed[at].app.id.clone()),
            can: can.into_iter().map(|at| opener(&installed[at])).collect(),
            others,
        }
    }

    /// These apps with their icons, and all others that are installed.
    pub fn with_answers(&self, apps: Vec<doma_permissions::App>) -> Vec<WithAnswers> {
        let installed = self.installed();
        let icon = |app: &doma_permissions::App| {
            let last = |id: &str| id.rsplit('.').next().unwrap_or(id).to_lowercase();
            let (own, named) = (last(&app.app), last(&app.icon));
            let known = installed.iter().find(|one| one.app.id == app.app);
            let of_the_look = doma_look::icon_names().find(|icon| *icon == own || *icon == named);
            let theirs = || self.places().icon(&app.icon, None).map(AppIcon::File);
            known
                .map(|known| known.app.icon.clone())
                .or_else(|| of_the_look.map(AppIcon::look))
                .or_else(theirs)
                .unwrap_or_else(|| AppIcon::look("app"))
        };
        let others = installed.iter().filter(|one| {
            let is_known = apps.iter().any(|app| app.app == one.app.id);
            !one.app.hidden && !is_known && Catalog::own(&one.app.id).is_none()
        });
        let others = others.map(|one| WithAnswers {
            app: doma_permissions::App {
                app: one.app.id.clone(),
                name: one.app.name.clone(),
                ..doma_permissions::App::default()
            },
            icon: one.app.icon.clone(),
        });
        let mut all: Vec<WithAnswers> = others.collect();
        all.extend(apps.into_iter().map(|app| {
            let known = installed.iter().find(|one| one.app.id == app.app);
            let name = known.filter(|_| app.name.trim().is_empty());
            let name = name.map(|known| known.app.name.clone());
            WithAnswers {
                icon: icon(&app),
                app: doma_permissions::App {
                    name: name.unwrap_or_else(|| app.name.clone()),
                    ..app
                },
            }
        }));
        all
    }

    /// What people and programs have chosen, the most important first. The list that Doma writes comes right after the profile: it
    /// has the app that Doma remembers for every other kind, and what somebody has said no to. It can be a moment older.
    fn lists(&self) -> Vec<List> {
        let mut lists = Vec::new();
        let profile = lock(&self.profile).clone();
        lists.extend(profile.map(|choices| {
            let choices = choices.into_iter();
            List {
                chosen: choices.map(|(kind, app)| (kind, vec![app])).collect(),
                ..List::default()
            }
        }));
        let folders = self.settings.iter().cloned();
        let folders = folders.chain(self.data.iter().map(|data| data.join("applications")));
        let files = folders.flat_map(|folder| LISTS.map(|list| folder.join(list)));
        let texts = files.filter_map(|file| fs::read_to_string(file).ok());
        lists.extend(texts.map(|text| List::read(&text)));
        lists
    }

    fn installed(&self) -> Arc<Vec<Installed>> {
        let mut folders = Vec::new();
        for data in &self.data {
            look_at(&data.join("applications"), 0, &mut folders);
        }
        let mut known = lock(&self.known);
        if let Some(known) = known.as_ref().filter(|known| known.folders == folders) {
            return known.apps.clone();
        }
        let apps = Arc::new(self.places().openers());
        *known = Some(Known {
            folders,
            apps: apps.clone(),
        });
        apps
    }

    fn places(&self) -> Places {
        Places::from_environment(|name| match name {
            "XDG_DATA_HOME" => self.data.first().map(|own| own.clone().into()),
            // With the first one once more: an empty list would mean the usual folders of the system.
            "XDG_DATA_DIRS" => std::env::join_paths(&self.data).ok(),
            name => std::env::var_os(name),
        })
    }
}

/// Which folder it really is, and when something in it changed. With every version of a system, that is another one.
fn look_at(folder: &Path, depth: usize, all: &mut Vec<(PathBuf, Option<SystemTime>)>) {
    let Ok(real) = fs::canonicalize(folder) else {
        return;
    };
    let changed = fs::metadata(&real).and_then(|stat| stat.modified()).ok();
    for entry in fs::read_dir(&real).into_iter().flatten().flatten() {
        let path = entry.path();
        if depth < 4 && path.extension().is_none_or(|end| end != "desktop") && path.is_dir() {
            look_at(&path, depth + 1, all);
        }
    }
    all.push((real, changed));
}

fn kind_of(path: &Path) -> &'static str {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    kinds::mime_of(&name, &read::head(path, 512))
}

/// The apps for this kind, the best first, by their places in `installed`.
fn for_kind(kind: &str, installed: &[Installed], lists: &[List]) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    // An editor for plain text also opens a `.toml`.
    let plain = (is_text(kind) && kind != "text/plain").then_some("text/plain");
    for kind in [Some(kind), plain].into_iter().flatten() {
        let at = |id: &str| installed.iter().position(|app| app.app.id == id);
        let says_so = |at: usize| installed[at].kinds.iter().any(|own| own == kind);
        // A no counts for every list after the one that it is in.
        let (mut fits, mut removed) = (Vec::new(), BTreeSet::new());
        for list in lists {
            let chosen = list.chosen.get(kind).into_iter().flatten();
            let chosen = chosen.filter(|id| !removed.contains(*id));
            fits.extend(chosen.filter_map(|id| at(id)));
            removed.extend(list.removed.get(kind).into_iter().flatten());
        }
        let usual = usual(kind, |id| at(id).is_some_and(says_so));
        fits.extend(
            usual
                .filter(|id| !removed.contains(&(*id).to_owned()))
                .and_then(at),
        );
        let is_removed = |at: usize| removed.contains(&installed[at].app.id);
        let mut can: Vec<usize> = (0..installed.len())
            .filter(|at| says_so(*at) && !is_removed(*at))
            .collect();
        // An app that is hidden from menus is a helper. It is better than nothing.
        can.sort_by_key(|at| (installed[*at].app.hidden, installed[*at].in_terminal));
        if can.iter().any(|at| !installed[*at].app.hidden) {
            can.retain(|at| !installed[*at].app.hidden);
        }
        for app in fits.into_iter().chain(can) {
            if !found.contains(&app) {
                found.push(app);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps() -> (tempfile::TempDir, Apps) {
        let dir = tempfile::tempdir().unwrap();
        let at = |path: &str| dir.path().join(path);
        fs::create_dir_all(at("own/applications/kde")).unwrap();
        fs::create_dir_all(at("system/applications")).unwrap();
        fs::create_dir_all(at("config")).unwrap();
        let write = |path: &str, text: &str| {
            let text = format!("[Desktop Entry]\nType=Application\n{text}");
            fs::write(at(path), text).unwrap();
        };
        write(
            "system/applications/blender.desktop",
            "Name=Blender\nExec=blender %f\nMimeType=application/x-blender;\n[Desktop Action x]\nName=No\n",
        );
        write(
            "system/applications/a-helper.desktop",
            "Name=Helper\nNoDisplay=true\nMimeType=text/plain;application/x-tar\n",
        );
        write(
            "system/applications/less.desktop",
            "Name=Less\nTerminal=true\nMimeType=text/plain;\n",
        );
        write(
            "system/applications/pad.desktop",
            "Name=Pad\nExec=pad %U\nMimeType=text/plain;image/svg+xml;\n",
        );
        write(
            "system/applications/clock.desktop",
            "Name=Clock\nExec=clock\n",
        );
        write(
            "system/applications/gone.desktop",
            "Name=Gone\nMimeType=image/png;\n",
        );
        write("own/applications/gone.desktop", "Name=Gone\nHidden=true\n");
        write(
            "own/applications/kde/org.telegram.desktop.desktop",
            "Name=Telegram\nExec=telegram -- %u\n",
        );
        let apps = Apps::new(vec![at("config")], vec![at("own"), at("system")]);
        (dir, apps)
    }

    /// The usual one, all that can, and all others for new files with these names.
    fn openers(dir: &tempfile::TempDir, apps: &Apps, names: &[&str]) -> [Vec<String>; 3] {
        let files = names.iter().map(|name| dir.path().join(name));
        let files: Vec<PathBuf> = files.collect();
        let found = apps.openers(&files);
        let ids = |apps: Vec<Opener>| apps.into_iter().map(|app| app.id).collect();
        [
            found.usual.into_iter().collect(),
            ids(found.can),
            ids(found.others),
        ]
    }

    #[test]
    fn finds_the_apps_for_a_file() {
        let (dir, apps) = apps();
        let of = |name: &str| openers(&dir, &apps, &[name]);
        let telegram = "kde-org.telegram.desktop";
        assert_eq!(
            of("notes.txt"),
            [vec!["pad"], vec!["pad", "less"], vec!["blender", telegram]]
        );
        assert_eq!(of("shots.toml")[0], ["pad"]);
        // One that somebody has taken out, and nobody else.
        assert_eq!(of("a.png")[..2], [Vec::<String>::new(), Vec::new()]);
        // A helper is better than nothing.
        assert_eq!(of("a.tar")[0], ["a-helper"]);
        let scene = dir.path().join("robot");
        fs::write(&scene, "BLENDER-v500").unwrap();
        assert_eq!(apps.for_file(&scene).as_deref(), Some("blender"));
    }

    #[test]
    fn several_files_have_the_apps_that_open_all_of_them() {
        let (dir, apps) = apps();
        let kind = |names: &[&str]| {
            let files: Vec<PathBuf> = names.iter().map(|name| dir.path().join(name)).collect();
            apps.openers(&files).kind
        };
        assert_eq!(
            openers(&dir, &apps, &["a.txt", "b.toml"])[..2],
            [vec!["pad"], vec!["pad", "less"]]
        );
        assert_eq!(openers(&dir, &apps, &["a.txt", "b.svg"])[1], ["pad"]);
        assert_eq!(
            openers(&dir, &apps, &["a.txt", "b.blend"])[1],
            Vec::<String>::new()
        );
        assert_eq!(kind(&["a.txt", "b.txt"]).as_deref(), Some("text/plain"));
        assert_eq!(kind(&["a.txt", "b.svg"]), None);
        fs::write(dir.path().join("odd"), b"\x00\x01").unwrap();
        assert_eq!(kind(&["odd"]), None);
    }

    #[test]
    fn what_the_owner_has_chosen_comes_first() {
        let (dir, apps) = apps();
        let list = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
        list(
            "config/mimeapps.list",
            "[Default Applications]\ntext/plain=missing.desktop;blender.desktop\n[Removed Associations]\ntext/plain=less.desktop\n",
        );
        let of = |name: &str| openers(&dir, &apps, &[name]);
        assert_eq!(of("a.txt")[..2], [vec!["blender"], vec!["blender", "pad"]]);
        // The profile comes before that, also while the list for other programs says something older.
        list(
            "config/doma-mimeapps.list",
            "[Default Applications]\ntext/plain=less.desktop\n",
        );
        assert_eq!(of("a.txt")[0], ["less"]);
        let choose = |kind: &str, app: &str| {
            apps.follow(&BTreeMap::from([(kind.to_owned(), app.to_owned())]));
        };
        choose("text/plain", "kde-org.telegram.desktop");
        assert_eq!(of("a.txt")[0], ["kde-org.telegram.desktop"]);
        // An app that isn't on this computer is no error. The one that Doma remembers is next.
        choose("text/plain", "not-here");
        assert_eq!(of("a.txt")[0], ["less"]);
        // One kind of text can have an app of its own.
        choose("application/toml", "pad");
        assert_eq!(of("a.toml")[0], ["pad"]);
        assert_eq!(of("a.txt")[0], ["less"]);
    }

    /// `services/session-manager/src/takeover.rs` writes the first list, and asks before anything in it changes.
    #[test]
    fn what_doma_remembers_counts_and_a_no_does_too() {
        let (dir, apps) = apps();
        let list = |name: &str, text: &str| {
            fs::write(dir.path().join("config").join(name), text).unwrap();
        };
        let of = |name: &str| openers(&dir, &apps, &[name]);
        list(
            "doma-mimeapps.list",
            "[Default Applications]\ntext/plain=pad.desktop\n[Removed Associations]\napplication/x-blender=blender.desktop\n",
        );
        // Some of them have written themselves in there, in each of the two ways.
        list(
            "mimeapps.list",
            "[Default Applications]\ntext/plain=less.desktop\napplication/x-blender=blender.desktop\n\
             [Added Associations]\napplication/x-blender=blender.desktop\napplication/x-tar=clock.desktop\n",
        );
        // With a profile that says nothing about them, and before anybody knows what it says.
        for knows_profile in [false, true] {
            if knows_profile {
                apps.follow(&Choices::new());
            }
            assert_eq!(of("a.txt")[0], ["pad"], "{knows_profile}");
            let [usual, can, others] = of("scene.blend");
            assert_eq!([usual, can], [Vec::<String>::new(), Vec::new()]);
            assert!(others.contains(&"blender".to_owned()), "by hand it works");
            assert_eq!(of("a.tar")[0], ["a-helper"], "added isn't chosen");
        }
        // Somebody has just said yes, and the list still has the no.
        let choice = ("application/x-blender".to_owned(), "blender".to_owned());
        apps.follow(&Choices::from([choice]));
        assert_eq!(of("scene.blend")[0], ["blender"]);
    }

    #[test]
    fn domas_own_app_is_the_usual_one_as_soon_as_it_is_there() {
        let (dir, apps) = apps();
        let own = usual("text/plain", |_| false).unwrap();
        assert_eq!(openers(&dir, &apps, &["a.md"])[0], ["pad"]);
        let place = dir
            .path()
            .join(format!("system/applications/{own}.desktop"));
        let text = "[Desktop Entry]\nType=Application\nName=Own\nExec=own %F\n";
        fs::write(place, text).unwrap();
        assert_eq!(openers(&dir, &apps, &["a.md"])[0], [own]);
        assert_eq!(openers(&dir, &apps, &["a.toml"])[0], [own]);
    }
}
