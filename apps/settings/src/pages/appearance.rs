//! Appearance: the wallpaper.

use super::scope::Scope;
use crate::chooser::{Chooser, Listed, Wanted, is_picture};
use crate::desk::{Desk, Reach};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page};
use doma_profile::{Change, Computers, Fit, Wallpaper};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const KEY: &str = "appearance.wallpaper";

/// The pictures that come with Doma, in the order of the mock. Others follow by name.
const FIRST: &[&str] = &["default", "harbor", "meadow", "dunes"];

/// What the owner gets without choosing anything.
const DEFAULT: &str = "default";

/// One picture to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The last part of the control's ID: `harbor` in `settings.wallpaper.harbor`.
    pub id: String,
    /// `harbor.jpg`
    pub name: String,
    /// Where to read it.
    pub path: PathBuf,
    /// What the profile is told. A path inside the profile if it is there already.
    pub file: String,
}

/// The words for each way to fit a picture. The last two only show up for those who wrote them into the profile.
pub const FITS: &[(Fit, &str)] = &[
    (Fit::Fill, "Fill the screen"),
    (Fit::Fit, "Show all of it"),
    (Fit::Tile, "Repeat"),
    (Fit::Center, "Center it"),
    (Fit::Stretch, "Stretch it"),
];
const EVERYDAY_FITS: usize = 3;

#[derive(Debug)]
pub enum Msg {
    Found(u64, Vec<Picture>),
    Listed(Listed),
}

pub struct Appearance {
    pub scope: Scope,
    folders: Folders,
    /// `None` while the folders are being read for the first time.
    pictures: Option<Vec<Picture>>,
    latest: Latest,
    chooser: Option<Chooser>,
    /// The wallpaper the pictures were read for.
    read_for: Option<Wallpaper>,
}

impl Appearance {
    pub fn new(folders: Folders) -> Appearance {
        Appearance {
            scope: Scope::new(KEY),
            folders,
            pictures: None,
            latest: Latest::default(),
            chooser: None,
            read_for: None,
        }
    }

    fn look(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.read_for = wallpaper(desk).cloned();
        let (asked, folders) = (self.latest.next(), self.folders.clone());
        let chosen = self.read_for.as_ref().map(|w| w.file.clone());
        cx.block(move || Msg::Found(asked, find(&folders, chosen.as_deref())));
    }

    pub fn pictures(&self) -> Option<&[Picture]> {
        self.pictures.as_deref()
    }

    /// Whether this is the wallpaper now.
    pub fn is_chosen(&self, picture: &Picture, desk: &Desk) -> bool {
        match (desk.setup(), wallpaper(desk)) {
            (None, _) => false,
            (Some(_), None) => picture.id == DEFAULT,
            (Some(_), Some(now)) => now.file == picture.file || name(&now.file) == picture.name,
        }
    }

    pub fn choose(&mut self, id: &str, desk: &Desk, cx: &mut Cx<Msg>) {
        let found = self.pictures.iter().flatten().find(|p| p.id == id);
        let Some(picture) = found.filter(|p| !self.is_chosen(p, desk)) else {
            return;
        };
        let file = picture.file.clone();
        self.set(file, self.fit(desk), self.scope.computers(desk), desk, cx);
    }

    pub fn fit(&self, desk: &Desk) -> Fit {
        wallpaper(desk).map(|w| w.fit).unwrap_or_default()
    }

    /// What the menu offers.
    pub fn fits(&self, desk: &Desk) -> Vec<(Fit, &'static str)> {
        let now = self.fit(desk);
        let everyday = FITS.iter().take(EVERYDAY_FITS);
        let rare = FITS
            .iter()
            .skip(EVERYDAY_FITS)
            .filter(|(fit, _)| *fit == now);
        everyday.chain(rare).copied().collect()
    }

    pub fn set_fit(&mut self, fit: Fit, desk: &Desk, cx: &mut Cx<Msg>) {
        if desk.setup().is_none() || fit == self.fit(desk) {
            return;
        }
        if let Some(file) = self.file(desk) {
            self.set(file, fit, self.scope.computers(desk), desk, cx);
        }
    }

    /// The picture that the profile names, or the one that everybody starts with.
    fn file(&self, desk: &Desk) -> Option<String> {
        let start = || self.pictures.iter().flatten().find(|p| p.id == DEFAULT);
        wallpaper(desk)
            .map(|w| w.file.clone())
            .or_else(|| Some(start()?.file.clone()))
    }

    fn set(&self, file: String, fit: Fit, computers: Computers, desk: &Desk, cx: &mut Cx<Msg>) {
        if desk.setup().is_some() {
            cx.apply(vec![set(file, fit, computers)]);
        }
    }

    /// **Changes here count**. A wallpaper is one value, so it belongs to this computer from the moment that is chosen.
    pub fn count(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        let Some(file) = self.file(desk) else { return };
        let fit = self.fit(desk);
        match reach {
            Reach::Here => {
                self.scope.only_here();
                self.set(file, fit, desk.reach(Reach::Here), desk, cx);
            }
            Reach::All => self.scope.for_all(desk, cx, |_| {
                Some(set(file.clone(), fit, desk.reach(Reach::All)))
            }),
        }
    }

    /// **Choose a picture…**
    pub fn open_chooser(&mut self, cx: &mut Cx<Msg>) {
        let pictures = self.folders.home.join("Pictures");
        self.chooser = Some(Chooser::new(Wanted::Picture, pictures, cx, Msg::Listed));
    }

    pub fn chooser(&self) -> Option<&Chooser> {
        self.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut Chooser> {
        self.chooser.as_mut()
    }

    pub fn close_chooser(&mut self) {
        self.chooser = None;
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    /// Opens a folder of the chooser, or takes a picture.
    pub fn pick(&mut self, path: &Path, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        let Some(file) = chooser.choose(path, cx, Msg::Listed) else {
            return;
        };
        if let Some(file) = file.to_str() {
            // The profile service copies it into the profile.
            let (fit, computers) = (self.fit(desk), self.scope.computers(desk));
            self.set(file.to_owned(), fit, computers, desk, cx);
        }
        self.chooser = None;
    }
}

fn set(file: String, fit: Fit, computers: Computers) -> Change {
    Change::Set {
        key: KEY.into(),
        value: json!({ "file": file, "fit": fit }),
        computers,
    }
}

fn wallpaper(desk: &Desk) -> Option<&Wallpaper> {
    desk.setup()?.appearance.wallpaper.as_ref()
}

fn name(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

/// Doma's pictures, those in the profile, and the one that is in use, wherever it is.
fn find(folders: &Folders, chosen: Option<&str>) -> Vec<Picture> {
    let assets = folders.profile.join("assets");
    let mut by_name: BTreeMap<String, Picture> = BTreeMap::new();
    let mut add = |name: String, path: PathBuf, file: String| {
        let id = name.rsplit_once('.').map_or(&*name, |(stem, _)| stem);
        let id = id.to_lowercase().replace(char::is_whitespace, "-");
        by_name.insert(
            name.clone(),
            Picture {
                id,
                name,
                path,
                file,
            },
        );
    };
    for name in pictures_in(&folders.wallpapers) {
        let path = folders.wallpapers.join(&name);
        if let Some(file) = path.to_str().map(str::to_owned) {
            add(name, path, file);
        }
    }
    // A picture that the profile has already isn't copied once more.
    for name in pictures_in(&assets) {
        let (path, file) = (assets.join(&name), format!("assets/{name}"));
        add(name, path, file);
    }
    if let Some(chosen) = chosen {
        let path = folders.profile.join(chosen);
        if path.is_file() {
            add(name(chosen).to_owned(), path, chosen.to_owned());
        }
    }
    let mut pictures: Vec<Picture> = by_name.into_values().collect();
    pictures.sort_by_key(|p| {
        let first = FIRST.iter().position(|id| *id == p.id);
        first.unwrap_or(FIRST.len())
    });
    // Two files can lead to the same ID, such as `sea.jpg` and `sea.png`.
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for picture in &mut pictures {
        let count = seen.entry(picture.id.clone()).or_default();
        *count += 1;
        if *count > 1 {
            picture.id = format!("{}-{count}", picture.id);
        }
    }
    pictures
}

fn pictures_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_picture(name) && !name.starts_with('.'))
        .collect()
}

impl Page for Appearance {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "appearance"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.look(desk, cx);
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        // A picture that was just copied into the profile, or one that came from another computer.
        let now = wallpaper(desk);
        let known = self
            .pictures
            .iter()
            .flatten()
            .any(|p| now.is_none_or(|now| now.file == p.file));
        if now != self.read_for.as_ref() && !known {
            self.look(desk, cx);
        }
    }

    fn message(&mut self, message: Msg, _: &Desk, _: &mut Cx<Msg>) {
        match message {
            Msg::Found(asked, pictures) if self.latest.is(asked) => self.pictures = Some(pictures),
            Msg::Found(..) => {}
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        if place != "wallpaper" {
            return None;
        }
        let chosen = self
            .pictures
            .iter()
            .flatten()
            .find(|p| self.is_chosen(p, desk));
        let id = chosen.map_or(DEFAULT, |p| &*p.id);
        Some(format!("settings.wallpaper.{id}"))
    }

    fn save(&self) -> Value {
        json!({ "only-here": self.scope.save() })
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["only-here"] == true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Bench, Fake, PROFILE};
    use std::fs;
    use tempfile::TempDir;

    struct Room {
        bench: Bench,
        /// Home, and Doma's own pictures.
        _home: TempDir,
        folders: Folders,
    }

    fn room_with(fake: Fake) -> Room {
        let home = tempfile::tempdir().unwrap();
        let wallpapers = home.path().join("share/wallpapers");
        fs::create_dir_all(&wallpapers).unwrap();
        for name in ["default", "dunes", "harbor", "meadow"] {
            fs::write(wallpapers.join(format!("{name}.jpg")), name).unwrap();
        }
        fs::create_dir(home.path().join("Pictures")).unwrap();
        fs::write(home.path().join("Pictures/Our boat.jpg"), "boat").unwrap();
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
            wallpapers,
        };
        let page = Appearance::new(folders.clone());
        let mut bench = Bench::new(fake, vec![Box::new(page)]);
        bench.settle();
        Room {
            bench,
            _home: home,
            folders,
        }
    }

    fn room() -> Room {
        room_with(Fake::new())
    }

    impl Room {
        fn chosen(&self) -> Vec<String> {
            let page = self.bench.page::<Appearance>();
            let desk = self.bench.frame.desk();
            let all = page.pictures().unwrap().iter();
            all.filter(|p| page.is_chosen(p, desk))
                .map(|p| p.name.clone())
                .collect()
        }

        fn names(&self) -> Vec<&str> {
            let all = self.bench.page::<Appearance>().pictures().unwrap();
            all.iter().map(|p| p.name.as_str()).collect()
        }

        fn act(&mut self, run: impl FnOnce(&mut Appearance, &Desk, &mut Cx<Msg>)) {
            self.bench.on::<Appearance>(run);
        }

        fn reach(&self) -> Reach {
            let page = self.bench.page::<Appearance>();
            page.scope.reach(self.bench.frame.desk())
        }
    }

    #[test]
    fn shows_domas_pictures_and_the_chosen_one() {
        let room = room();
        assert_eq!(
            room.names(),
            ["default.jpg", "harbor.jpg", "meadow.jpg", "dunes.jpg"]
        );
        assert_eq!(room.chosen(), ["default.jpg"]);
    }

    #[test]
    fn a_click_changes_the_wallpaper_at_once_and_without_a_build() {
        let mut room = room();
        room.bench.fake.hold("apply");
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        assert_eq!(room.chosen(), ["harbor.jpg"]);
        room.bench.fake.release("apply");
        room.bench.settle();
        assert_eq!(room.chosen(), ["harbor.jpg"]);
        let file = room.bench.fake.file("doma.toml");
        assert!(
            file.contains(r#"wallpaper = { file = "assets/harbor.jpg", fit = "fill" }"#),
            "{file}"
        );
        assert!(room.bench.fake.sent("build").is_empty());
        // The same again is no change.
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        assert_eq!(room.bench.fake.sent("apply").len(), 1);
    }

    #[test]
    fn a_picture_that_the_profile_doesnt_have_yet_is_copied() {
        let mut room = room();
        fs::remove_file(room.folders.profile.join("assets/meadow.jpg")).unwrap();
        room.act(|page, desk, cx| page.show(desk, cx));
        room.bench.settle();
        room.act(|page, desk, cx| page.choose("meadow", desk, cx));
        assert_eq!(room.chosen(), ["meadow.jpg"]);
        room.bench.settle();
        assert!(room.folders.profile.join("assets/meadow.jpg").is_file());
        assert_eq!(room.chosen(), ["meadow.jpg"]);
        assert_eq!(room.names().len(), 4);
    }

    #[test]
    fn a_profile_without_a_wallpaper_has_domas() {
        let profile = PROFILE.replace(
            "wallpaper = { file = \"assets/default.jpg\", fit = \"fill\" }\n",
            "",
        );
        let mut room = room_with(Fake::with(&profile, &["desktop"]));
        assert_eq!(room.chosen(), ["default.jpg"]);
        room.act(|page, desk, cx| page.set_fit(Fit::Tile, desk, cx));
        room.bench.settle();
        assert_eq!(room.chosen(), ["default.jpg"]);
        assert!(room.bench.fake.file("doma.toml").contains("fit = \"tile\""));
    }

    #[test]
    fn a_picture_of_ones_own() {
        let mut room = room();
        room.act(|page, _, cx| page.open_chooser(cx));
        room.bench.settle();
        let boat = room.folders.home.join("Pictures/Our boat.jpg");
        let chooser = room.bench.page::<Appearance>().chooser().unwrap();
        assert_eq!(chooser.entries()[0].path, boat);
        room.act(|page, desk, cx| page.pick(&boat, desk, cx));
        room.bench.settle();
        assert!(room.bench.page::<Appearance>().chooser().is_none());
        assert_eq!(room.chosen(), ["Our boat.jpg"]);
        assert_eq!(room.names().last(), Some(&"Our boat.jpg"));
        let page = room.bench.page::<Appearance>();
        assert_eq!(page.pictures().unwrap().last().unwrap().id, "our-boat");
        assert!(
            room.bench
                .fake
                .file("doma.toml")
                .contains("assets/Our boat.jpg")
        );
    }

    #[test]
    fn a_picture_that_cant_be_copied_leaves_the_old_one() {
        let mut room = room();
        room.bench
            .fake
            .refuse("apply", "\"Our boat.jpg\" isn't a picture.");
        let boat = room.folders.home.join("Pictures/Our boat.jpg");
        room.act(|page, _, cx| page.open_chooser(cx));
        room.bench.settle();
        room.act(|page, desk, cx| page.pick(&boat, desk, cx));
        room.bench.settle();
        assert_eq!(room.chosen(), ["default.jpg"]);
        assert!(room.bench.frame.desk().trouble().is_some());
    }

    #[test]
    fn only_on_this_computer_says_so_and_goes_back() {
        let mut room = room();
        assert_eq!(room.reach(), Reach::All);
        room.act(|page, desk, cx| page.count(Reach::Here, desk, cx));
        room.bench.settle();
        assert_eq!(room.reach(), Reach::Here);
        assert!(
            room.bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("default.jpg")
        );
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        room.bench.settle();
        assert_eq!(room.chosen(), ["harbor.jpg"]);
        assert!(room.bench.fake.file("doma.toml").contains("default.jpg"));
        room.act(|page, desk, cx| page.scope.same_as_others(desk, cx));
        room.bench.settle();
        assert_eq!(room.reach(), Reach::All);
        assert_eq!(room.chosen(), ["default.jpg"]);
        assert!(
            !room
                .bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("wallpaper")
        );
    }

    #[test]
    fn what_was_only_here_can_be_for_all() {
        let mut room = room();
        room.act(|page, desk, cx| page.count(Reach::Here, desk, cx));
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        room.bench.settle();
        room.act(|page, desk, cx| page.count(Reach::All, desk, cx));
        assert_eq!(
            (room.reach(), room.chosen()),
            (Reach::All, vec!["harbor.jpg".into()])
        );
        room.bench.settle();
        assert_eq!(
            (room.reach(), room.chosen()),
            (Reach::All, vec!["harbor.jpg".into()])
        );
        assert!(room.bench.fake.file("doma.toml").contains("harbor.jpg"));
    }

    #[test]
    fn rare_ways_to_fit_only_show_when_they_are_in_use() {
        let mut room = room();
        let words = |room: &Room| -> Vec<&str> {
            let page = room.bench.page::<Appearance>();
            let fits = page.fits(room.bench.frame.desk());
            fits.into_iter().map(|(_, words)| words).collect()
        };
        assert_eq!(
            words(&room),
            ["Fill the screen", "Show all of it", "Repeat"]
        );
        room.act(|page, desk, cx| page.set_fit(Fit::Center, desk, cx));
        room.bench.settle();
        assert_eq!(words(&room).last(), Some(&"Center it"));
    }

    #[test]
    fn missing_folders_leave_an_empty_page_and_no_error() {
        let fake = Fake::new();
        let folders = Folders {
            home: "/nonexistent".into(),
            profile: "/nonexistent/doma".into(),
            wallpapers: "/nonexistent/wallpapers".into(),
        };
        let mut bench = Bench::new(fake, vec![Box::new(Appearance::new(folders))]);
        assert!(bench.page::<Appearance>().pictures().is_none());
        bench.settle();
        assert_eq!(bench.page::<Appearance>().pictures().unwrap(), []);
    }
}
