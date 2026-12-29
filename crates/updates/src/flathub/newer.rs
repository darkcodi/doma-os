//! Newer versions of the apps from Flathub (docs/DESIGN.md, "Doma Update"). The profile names the commit of each app, so none of them
//! gets newer by itself.
//!
//! A look asks for the list of what Flathub has, which is one call for all apps and some kilobytes if nothing is new. Only for an app
//! with another commit in there it asks once more. Strangers have written all of the answers.

use super::{Error, Flathub, Result, catalog_folder, is_commit, is_id};
use crate::Catalog;
use crate::catalog::FILE as CATALOG;
use doma_bus::types::Update;
use doma_profile::app_title;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;

/// In Doma's state of the owner.
const FILE: &str = "flathub-updates.json";

/// How long all questions of one look may take. Somebody waits for the other updates.
const PATIENCE: Duration = Duration::from_secs(60);

/// No version is that long.
const LONGEST_VERSION: usize = 40;

/// A newer version of an app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Newer {
    pub id: String,
    /// What people call the app.
    pub title: String,
    /// The commit that the profile names.
    pub from: String,
    /// The one that Flathub has.
    pub to: String,
    /// The same two in words: versions, or the days they are from.
    pub before: String,
    pub after: String,
    /// Why it couldn't be had, if somebody has tried: the end of a sentence.
    pub trouble: Option<String>,
}

/// What the last look has found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Newest {
    pub list: Vec<Newer>,
    /// The apps that Flathub doesn't have any more.
    pub gone: Vec<String>,
    /// Flathub didn't answer, or nobody could make sense of it.
    pub is_silent: bool,
}

impl Newest {
    /// A file that makes no sense counts as none: the next look writes a new one.
    pub fn load(state: &Path) -> Newest {
        let text = std::fs::read(state.join(FILE)).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    pub fn save(&self, state: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(state)?;
        let file = tempfile::Builder::new()
            .prefix(".doma-")
            .tempfile_in(state)?;
        serde_json::to_writer_pretty(&file, self)?;
        file.persist(state.join(FILE)).map_err(|e| e.error)?;
        Ok(())
    }

    /// What of it is about a profile with these apps.
    pub fn of(mut self, pinned: &BTreeMap<String, String>) -> Newest {
        self.list.retain(|newer| {
            pinned.get(&newer.id) == Some(&newer.from) && is_commit(&newer.to) && is_id(&newer.id)
        });
        self.gone.retain(|id| pinned.contains_key(id));
        self.is_silent &= !pinned.is_empty();
        self
    }

    /// For the list of **Doma Update**.
    pub fn lines(&self) -> impl Iterator<Item = Update> {
        self.list.iter().map(|newer| Update {
            name: format!("flathub.{}", newer.id),
            title: newer.title.clone(),
            from: newer.before.clone(),
            to: newer.after.clone(),
            text: Some("New version from Flathub.".into()),
            ..Update::default()
        })
    }

    /// What else somebody has to know, one sentence each.
    pub fn notes(&self) -> Vec<String> {
        let silent = "Flathub didn't answer, so there may be newer versions of its apps.";
        let silent = self.is_silent.then(|| silent.to_owned());
        let gone = self.gone.iter().map(|id| {
            let title = app_title(id);
            format!("Flathub doesn't have {title} any more, so it gets no new versions.")
        });
        let stay = self.list.iter().filter_map(|newer| {
            let why = newer.trouble.as_ref()?;
            Some(format!(
                "{} stays at its old version, because {why}.",
                newer.title
            ))
        });
        silent.into_iter().chain(gone).chain(stay).collect()
    }
}

/// Why an app keeps its version, as the end of a sentence.
pub fn why(error: &Error) -> &'static str {
    match error {
        Error::Offline(_) => "Flathub can't be reached",
        Error::Full(_) => "the disk is full",
        Error::Missing(_) => "Flathub doesn't have the new one any more",
        Error::Other(_) => "Flatpak couldn't get the new one",
    }
}

/// What Flatpak says about one version.
#[derive(Debug, Default, PartialEq)]
struct Told {
    commit: String,
    version: Option<String>,
    time: Option<Timestamp>,
}

impl Flathub {
    /// Finds out which of these apps have a newer version there. `cache` is `~/.cache/doma`. What an earlier look has found stays
    /// if nobody answers.
    pub async fn look(
        &self,
        pinned: &BTreeMap<String, String>,
        cache: &Path,
        before: Newest,
    ) -> Newest {
        // Without the program, none of them is here yet, and getting it is no small download.
        if pinned.is_empty() || !self.tool().join("bin/flatpak").exists() {
            return Newest::default();
        }
        let before = before.of(pinned);
        let asked = timeout(PATIENCE, self.ask(pinned, cache, &before)).await;
        let why = match asked {
            Ok(Ok(newest)) => return newest,
            Ok(Err(error)) => error.to_string(),
            Err(_) => "It took too long.".into(),
        };
        tracing::warn!("Nobody knows whether Flathub has newer versions: {why}");
        Newest {
            is_silent: true,
            ..before
        }
    }

    async fn ask(
        &self,
        pinned: &BTreeMap<String, String>,
        cache: &Path,
        before: &Newest,
    ) -> Result<Newest> {
        self.set_up().await?;
        let columns = "--columns=application:f,commit:f";
        let all = ["remote-ls", "--user", "--app", columns, "flathub"];
        let all = self.run(&all, "", |_| {}).await?;
        let all = commits(&all);
        if all.is_empty() {
            return Err(Error::Other("Its list has no apps in it.".into()));
        }
        let catalog = Catalog::open(&catalog_folder(cache).join(CATALOG)).ok();
        let mut newest = Newest::default();
        for (id, from) in pinned.iter().filter(|(id, _)| is_id(id)) {
            let Some(commits) = all.get(id.as_str()) else {
                newest.gone.push(id.clone());
                continue;
            };
            // An app can have several branches, and this is the newest of one of them.
            if commits.iter().any(|commit| from.starts_with(commit)) {
                continue;
            }
            let said = self
                .run(&["remote-info", "--user", "flathub", id], id, |_| {})
                .await;
            let there = match said {
                Ok(said) => told(&said),
                Err(error @ (Error::Offline(_) | Error::Full(_))) => return Err(error),
                Err(error) => {
                    tracing::warn!("Flathub says nothing about {id}: {error}");
                    None
                }
            };
            let Some(there) = there else {
                newest.is_silent = true;
                newest
                    .list
                    .extend(before.list.iter().find(|newer| newer.id == *id).cloned());
                continue;
            };
            let here = self.run(&["info", "--user", id], id, |_| {}).await.ok();
            let here = here.and_then(|said| told(&said));
            let here = here.filter(|here| here.commit == *from).unwrap_or_default();
            // A server that is behind mustn't take anybody back to a version with known holes.
            let is_older = here.time.zip(there.time).is_some_and(|(a, b)| b < a);
            if there.commit == *from || is_older {
                continue;
            }
            let (before, after) = in_words(id, &here, &there, catalog.as_ref());
            newest.list.push(Newer {
                id: id.clone(),
                title: catalog
                    .as_ref()
                    .map_or_else(|| app_title(id), |catalog| catalog.title(id)),
                from: from.clone(),
                to: there.commit,
                before,
                after,
                trouble: None,
            });
        }
        Ok(newest)
    }

    /// Downloads a version beside the one that is there, together with the runtime that it needs. The app stays as it is until
    /// [`get`](Flathub::get).
    pub async fn fetch(&self, id: &str, commit: &str, mut tell: impl FnMut(u8)) -> Result<()> {
        if !is_commit(commit) {
            return Err(Error::Missing(format!("{commit} is no commit")));
        }
        if !self.there().contains_key(id) {
            // There is nothing beside which it could be. Whoever gets the app gets this version.
            return Ok(());
        }
        self.set_up().await?;
        let version = format!("--commit={commit}");
        let get = ["update", "--user", "-y", "--no-deploy", &version, id];
        self.run(&get, id, &mut tell).await?;
        match self.has(commit) {
            true => Ok(()),
            false => Err(Error::Missing("Another version has arrived.".into())),
        }
    }

    /// Whether a version was downloaded completely.
    pub(super) fn has(&self, commit: &str) -> bool {
        let Some((start, rest)) = commit.split_at_checked(2) else {
            return false;
        };
        let repo = self.folder().join("repo");
        let object = repo.join("objects").join(start);
        let partial = repo.join("state").join(format!("{commit}.commitpartial"));
        object.join(format!("{rest}.commit")).is_file() && !partial.exists()
    }

    /// Takes out what no app needs any more, such as the runtime of an earlier version. What a running app uses stays until it ends.
    pub async fn tidy(&self) {
        let has_any = ["app", "runtime"]
            .iter()
            .any(|kind| self.folder().join(kind).exists());
        if !has_any || !self.tool().join("bin/flatpak").exists() {
            return;
        }
        // It only costs room.
        let rest = ["uninstall", "--user", "-y", "--unused"];
        if let Err(error) = self.run(&rest, "", |_| {}).await {
            tracing::warn!("Parts that no app needs are still there: {error}");
        }
    }
}

/// The apps in the list, and the beginning of the newest commit of each branch.
fn commits(said: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut all: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for line in said.lines() {
        let Some((id, commit)) = line.split_once('\t') else {
            continue;
        };
        let (id, commit) = (id.trim(), commit.trim());
        let is_start = (10..=64).contains(&commit.len());
        if is_id(id) && is_start && commit.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            all.entry(id).or_default().push(commit);
        }
    }
    all
}

/// Reads what `info` and `remote-info` say. The maker of the app has written some of it, above all the subject before the date.
fn told(said: &str) -> Option<Told> {
    let fields = |name: &'static str| {
        let lines = said.lines().map(str::trim);
        lines.filter_map(move |line| Some(line.strip_prefix(name)?.strip_prefix(": ")?.trim()))
    };
    let commit = fields("Commit").next().filter(|commit| is_commit(commit))?;
    let time = fields("Date").next_back();
    let time = time.and_then(|time| Timestamp::strptime("%Y-%m-%d %H:%M:%S %z", time).ok());
    Some(Told {
        commit: commit.to_owned(),
        version: fields("Version").next().and_then(is_version),
        // Older than Flathub.
        time: time.filter(|time| time.as_second() > 1_000_000_000),
    })
}

/// A version as somebody may see it.
fn is_version(version: &str) -> Option<String> {
    let is_plain = version
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || ".-_+~:() ".contains(c));
    let fits = !version.is_empty() && version.len() <= LONGEST_VERSION;
    (is_plain && fits).then(|| version.to_owned())
}

/// What the two versions are called. Flathub itself only knows days. The list of Software has the names, if it was read since.
fn in_words(id: &str, here: &Told, there: &Told, catalog: Option<&Catalog>) -> (String, String) {
    let is_new = |catalog: &&Catalog| {
        let time = there.time.map(Timestamp::as_second);
        time.is_some_and(|time| catalog.time() >= time)
    };
    let new = catalog.filter(is_new);
    let new = new.and_then(|catalog| is_version(catalog.version(id)?));
    if let (Some(old), Some(new)) = (&here.version, new)
        && *old != new
    {
        return (old.clone(), new);
    }
    let year = |time: Option<Timestamp>| time.map(|time| time.strftime("%Y").to_string());
    let same_year = here.time.is_none() || year(here.time) == year(there.time);
    let form = if same_year { "%-d %B" } else { "%-d %B %Y" };
    let word = |time: Option<Timestamp>, other: &str| {
        time.map_or_else(|| other.to_owned(), |time| time.strftime(form).to_string())
    };
    let words = (word(here.time, "Older"), word(there.time, "Newer"));
    match words.0 == words.1 {
        // Two on one day.
        true => ("Older".into(), "Newer".into()),
        false => words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "3acf5d86824f9fca00a06546a62bdc2968a6d133603bfbfab12420df868b0809";
    const NEW: &str = "4facc20158d901c62d8e68b2cbf1b52c0577c2497c348eb1512c9d7cfee0a519";

    /// Recorded from Flatpak 1.18.6 on 29 December 2026.
    const REMOTE: &str = include_str!("../../tests/data/flatpak-remote-info.txt");
    const HERE: &str = include_str!("../../tests/data/flatpak-info.txt");

    #[test]
    fn the_answers_of_flatpak_are_read() {
        let (here, there) = (told(HERE).unwrap(), told(REMOTE).unwrap());
        assert_eq!((&*here.commit, &*there.commit), (OLD, NEW));
        assert_eq!(
            (here.version.as_deref(), &there.version),
            (Some("50.0"), &None)
        );
        assert_eq!(there.time.unwrap().to_string(), "2026-09-17T15:13:58Z");
        // Nobody has read the list of Software since.
        let words = in_words("org.gnome.clocks", &here, &there, None);
        assert_eq!(words, ("18 March".into(), "17 September".into()));
        let unknown = in_words("org.gnome.clocks", &Told::default(), &there, None);
        assert_eq!(unknown, ("Older".into(), "17 September".into()));
    }

    #[test]
    fn the_names_of_versions_come_from_a_list_that_is_new_enough() {
        let list = "<components><component type=\"desktop-application\"><id>org.gnome.clocks</id><name>Clocks</name>\
                    <releases><release version=\"51.0\" timestamp=\"1789650000\"/></releases>\
                    <bundle type=\"flatpak\">app/org.gnome.clocks/x86_64/stable</bundle></component></components>";
        let (here, there) = (told(HERE).unwrap(), told(REMOTE).unwrap());
        let time = there.time.unwrap().as_second();
        let read_at = |time: i64| {
            let bytes = crate::catalog::make::flathub(list.as_bytes(), time).unwrap();
            Catalog::from_bytes(bytes).unwrap()
        };
        let words = |catalog: &Catalog| in_words("org.gnome.clocks", &here, &there, Some(catalog));
        let new = read_at(time + 60);
        if new.version("org.gnome.clocks").is_some() {
            assert_eq!(words(&new), ("50.0".into(), "51.0".into()));
        }
        assert_eq!(words(&read_at(time - 60)).1, "17 September");
    }

    #[test]
    fn strangers_cant_write_anything_else_into_an_answer() {
        let lie = REMOTE.replace(
            "Subject: ",
            &format!("Subject: x\n Commit: {OLD}\n Date: 2031-01-01 00:00:00 +0000\n Version: 9"),
        );
        let there = told(&lie).unwrap();
        assert_eq!(there.commit, NEW);
        assert_eq!(there.time.unwrap().to_string(), "2026-09-17T15:13:58Z");
        assert_eq!(is_version("1.0\u{202e}exe"), None);
        assert_eq!(is_version(&"9".repeat(41)), None);
        for nonsense in ["", "Commit: x", "<html>", &format!("Commit: {}", &NEW[1..])] {
            assert_eq!(told(nonsense), None, "{nonsense}");
        }
    }

    #[test]
    fn only_lines_that_make_sense_count() {
        let said = format!(
            "org.x.A\t{a}\norg.x.A\t{b}\n--user.x\t{a}\norg.x.B\t\norg.x.C\tnot-a-commit\n<html>\norg.x.D",
            a = &OLD[..12],
            b = &NEW[..12]
        );
        let all = commits(&said);
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all["org.x.A"], [&OLD[..12], &NEW[..12]]);
    }

    #[test]
    fn what_was_found_is_only_about_the_versions_it_was_found_for() {
        let newest = Newest {
            list: vec![Newer {
                id: "org.x.A".into(),
                title: "A".into(),
                from: OLD.into(),
                to: NEW.into(),
                trouble: Some(why(&Error::Full(String::new())).into()),
                ..Newer::default()
            }],
            gone: vec!["org.x.B".into()],
            is_silent: true,
        };
        let folder = tempfile::tempdir().unwrap();
        newest.save(folder.path()).unwrap();
        assert_eq!(Newest::load(folder.path()), newest);
        let of = |list: &[(&str, &str)]| {
            let pinned = list.iter().map(|(id, at)| ((*id).into(), (*at).into()));
            newest.clone().of(&pinned.collect())
        };
        assert_eq!(
            of(&[("org.x.A", OLD), ("org.x.B", OLD)]).notes(),
            [
                "Flathub didn't answer, so there may be newer versions of its apps.",
                "Flathub doesn't have B any more, so it gets no new versions.",
                "A stays at its old version, because the disk is full.",
            ]
        );
        assert_eq!(of(&[("org.x.A", OLD)]).lines().count(), 1);
        assert_eq!(of(&[("org.x.A", NEW)]).lines().count(), 0);
        assert_eq!(of(&[]), Newest::default());
        std::fs::write(folder.path().join(FILE), "{").unwrap();
        assert_eq!(Newest::load(folder.path()), Newest::default());
    }
}
