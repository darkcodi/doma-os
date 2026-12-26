//! Appearance: the wallpaper.

use super::scope::Scope;
use crate::chooser::{Chooser, Listed, Wanted, is_picture};
use crate::desk::{Desk, Reach};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page};
use crate::view;
use doma_profile::{Change, Computers, Fit, Wallpaper};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const KEY: &str = "appearance.wallpaper";

/// The list of pictures.
pub const LIST: &str = "settings.wallpapers";

/// What the owner sees without choosing anything.
const DEFAULT: &str = "default";

/// Draws the wallpapers that come with Doma.
pub trait Gallery: Send + Sync + 'static {
    /// Their names, in the order to show them: `default`, `harbor`.
    fn names(&self) -> &'static [&'static str];

    /// Writes one as a JPEG that is large enough for any display. Takes a while.
    fn draw(&self, name: &str, to: &Path) -> Result<(), String>;

    /// One in this size, for the page.
    fn small(&self, name: &str, width: u32, height: u32) -> Option<Thumbnail>;

    /// A picture file that fills this size.
    fn read(&self, file: &Path, width: u32, height: u32) -> Option<Thumbnail>;
}

/// A small picture, ready to be drawn.
pub type Thumbnail = Arc<doma_toolkit::Picture>;

/// The size of the small pictures, in pixels. Twice as large as they show, for displays with small pixels.
const SMALL: (u32, u32) = (436, 272);

/// One picture to choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The last part of the control's ID: `harbor` in `settings.wallpaper.harbor`.
    pub id: String,
    /// `harbor.jpg`
    pub name: String,
    pub source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// One of Doma's own, by its name in the [`Gallery`]. The profile doesn't have it yet.
    Doma(&'static str),
    /// In the profile.
    File {
        path: PathBuf,
        /// What the profile calls it: `assets/harbor.jpg`.
        file: String,
    },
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
    /// A small picture, or none if it can't be read.
    Small(Source, Option<Thumbnail>),
    /// All of them have been sent.
    AllSmall,
    /// One of Doma's pictures is a file now.
    Drawn(&'static str, Result<PathBuf, String>),
    /// Whether a picture that was picked in the chooser can be read.
    Tried(PathBuf, bool),
    Listed(Listed),
}

/// The small copy of a picture.
#[derive(Debug, Clone)]
enum Small {
    Reading,
    Is(Thumbnail),
    /// The file isn't a picture, or nothing that Doma can read.
    Broken,
}

pub struct Appearance {
    pub scope: Scope,
    folders: Folders,
    gallery: Arc<dyn Gallery>,
    /// `None` while the folders are being read for the first time.
    pictures: Option<Vec<Picture>>,
    latest: Latest,
    small: Vec<(Source, Small)>,
    /// The wallpaper that the pictures were read for.
    read_for: Option<Wallpaper>,
    /// A picture of Doma's that was clicked and is being drawn, and how it should fit.
    drawing: Option<(&'static str, Fit)>,
    /// A picture that was picked in the chooser and is being read, before the profile gets it.
    trying: Option<PathBuf>,
    /// Why the last one couldn't be drawn.
    problem: Option<String>,
    chooser: Option<Chooser>,
}

impl Appearance {
    pub fn new(folders: Folders, gallery: Arc<dyn Gallery>) -> Appearance {
        Appearance {
            scope: Scope::of_one(KEY),
            folders,
            gallery,
            pictures: None,
            latest: Latest::default(),
            small: Vec::new(),
            read_for: None,
            drawing: None,
            trying: None,
            problem: None,
            chooser: None,
        }
    }

    fn look(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.read_for = wallpaper(desk).cloned();
        let (asked, folders) = (self.latest.next(), self.folders.clone());
        let chosen = self.read_for.as_ref().map(|w| w.file.clone());
        let names = self.gallery.names();
        cx.block(move || Msg::Found(asked, find(&folders, names, chosen.as_deref())));
    }

    /// Reads the small pictures that aren't there yet, one after the other.
    fn read_small(&mut self, cx: &mut Cx<Msg>) {
        let known = |source: &Source| self.small.iter().any(|(s, _)| s == source);
        let sources = self.pictures.iter().flatten().map(|p| &p.source);
        let missing: Vec<Source> = sources.filter(|s| !known(s)).cloned().collect();
        if missing.is_empty() {
            return;
        }
        // Whatever is asked for isn't asked for again.
        self.small
            .extend(missing.iter().map(|s| (s.clone(), Small::Reading)));
        let (gallery, sender) = (self.gallery.clone(), cx.sender());
        cx.block(move || {
            for source in missing {
                let (width, height) = SMALL;
                let small = match &source {
                    Source::Doma(name) => gallery.small(name, width, height),
                    Source::File { path, .. } => gallery.read(path, width, height),
                };
                sender.send(Msg::Small(source, small));
            }
            Msg::AllSmall
        });
    }

    pub fn thumbnail(&self, picture: &Picture) -> Option<&Thumbnail> {
        match self.small_of(picture) {
            Some(Small::Is(small)) => Some(small),
            _ => None,
        }
    }

    fn small_of(&self, picture: &Picture) -> Option<&Small> {
        let found = self.small.iter().find(|(s, _)| *s == picture.source);
        found.map(|(_, small)| small)
    }

    pub fn pictures(&self) -> Option<&[Picture]> {
        self.pictures.as_deref()
    }

    /// Whether this is the wallpaper now, or was clicked and will be in a moment.
    pub fn is_chosen(&self, picture: &Picture, desk: &Desk) -> bool {
        if let Some((drawing, _)) = self.drawing {
            return picture.source == Source::Doma(drawing);
        }
        match (desk.setup(), wallpaper(desk)) {
            (None, _) => false,
            (Some(_), None) => picture.id == DEFAULT,
            // A picture that was just clicked still has its path outside the profile here.
            (Some(_), Some(now)) => name(&now.file) == picture.name,
        }
    }

    /// Why the last picture couldn't be taken, or why the wallpaper doesn't show.
    pub fn problem(&self, desk: &Desk) -> Option<String> {
        if self.problem.is_some() {
            return self.problem.clone();
        }
        let mut all = self.pictures.iter().flatten();
        let chosen = all.find(|p| self.is_chosen(p, desk))?;
        matches!(self.small_of(chosen), Some(Small::Broken)).then(|| {
            format!(
                "“{}” can't be read, so the desktop shows Doma's own picture. Choose another one.",
                chosen.name
            )
        })
    }

    pub fn choose(&mut self, id: &str, desk: &Desk, cx: &mut Cx<Msg>) {
        let found = self.pictures.iter().flatten().find(|p| p.id == id);
        let Some(picture) = found.filter(|p| !self.is_chosen(p, desk)) else {
            return;
        };
        if desk.setup().is_none() {
            return;
        }
        let (source, fit) = (picture.source.clone(), self.fit(desk));
        self.problem = None;
        self.drawing = None;
        self.trying = None;
        match source {
            Source::File { file, .. } => self.set(file, fit, desk, cx),
            Source::Doma(name) => self.draw(name, fit, cx),
        }
    }

    /// Makes a file of one of Doma's pictures. The profile gets it when it is done.
    fn draw(&mut self, name: &'static str, fit: Fit, cx: &mut Cx<Msg>) {
        self.drawing = Some((name, fit));
        let (gallery, folder) = (self.gallery.clone(), self.folders.cache.clone());
        cx.block(move || Msg::Drawn(name, draw(&*gallery, name, &folder)));
    }

    pub fn fit(&self, desk: &Desk) -> Fit {
        match self.drawing {
            Some((_, fit)) => fit,
            None => wallpaper(desk).map(|w| w.fit).unwrap_or_default(),
        }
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
        if let Some((_, waiting)) = &mut self.drawing {
            *waiting = fit;
            return;
        }
        match wallpaper(desk) {
            Some(now) => self.set(now.file.clone(), fit, desk, cx),
            // The profile names no picture yet, so it gets the one that is on the screen.
            None => {
                let start = self.gallery.names().iter().find(|name| **name == DEFAULT);
                if let Some(name) = start {
                    self.draw(name, fit, cx);
                }
            }
        }
    }

    fn set(&self, file: String, fit: Fit, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![set(file, fit, self.scope.computers(desk))]);
    }

    /// **Changes here count**. A wallpaper is one value, so it belongs to this computer from the moment that is chosen.
    pub fn count(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        let now = wallpaper(desk).cloned();
        match reach {
            Reach::Here => {
                self.scope.only_here();
                if let Some(now) = now {
                    self.set(now.file, now.fit, desk, cx);
                }
            }
            Reach::All => self.scope.for_all(desk, cx, |_| {
                let now = now.clone()?;
                Some(set(now.file, now.fit, desk.reach(Reach::All)))
            }),
        }
    }

    /// **Choose a picture…**
    pub fn open_chooser(&mut self, cx: &mut Cx<Msg>) {
        let pictures = self.folders.home.join("Pictures");
        self.chooser = Some(Chooser::new(Wanted::Picture, pictures, cx, Msg::Listed));
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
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
        self.chooser = None;
        if desk.setup().is_none() {
            return;
        }
        self.problem = None;
        self.trying = Some(file.clone());
        // The profile service would take any file, and the desktop would lose its wallpaper.
        let gallery = self.gallery.clone();
        cx.block(move || {
            let (width, height) = SMALL;
            let reads = gallery.read(&file, width, height).is_some();
            Msg::Tried(file, reads)
        });
    }

    fn tried(&mut self, file: &Path, reads: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        // Another picture was clicked in the meantime.
        if self.trying.take_if(|trying| trying == file).is_none() {
            return;
        }
        match file.to_str().filter(|_| reads) {
            Some(file) => {
                let fit = self.fit(desk);
                self.drawing = None;
                // The profile service copies it into the profile.
                self.set(file.to_owned(), fit, desk, cx);
            }
            None => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                self.problem = Some(format!(
                    "“{name}” isn't a picture that Doma can show. Choose a JPEG or PNG file."
                ));
            }
        }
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

/// Makes a file of one of Doma's pictures, unless there is one already.
fn draw(gallery: &dyn Gallery, name: &str, folder: &Path) -> Result<PathBuf, String> {
    let to = folder.join(format!("{name}.jpg"));
    if to.is_file() {
        return Ok(to);
    }
    let failed = |error: std::io::Error| format!("The picture can't be saved: {error}");
    std::fs::create_dir_all(folder).map_err(failed)?;
    // Nobody ever sees half a picture.
    let unfinished = folder.join(format!(".{name}-{}.jpg", std::process::id()));
    let drawn = gallery.draw(name, &unfinished);
    let done = drawn.and_then(|()| std::fs::rename(&unfinished, &to).map_err(failed));
    if done.is_err() {
        let _ = std::fs::remove_file(&unfinished);
    }
    done.map(|()| to)
}

/// Doma's pictures, those in the profile, and the one that is in use, wherever it is.
fn find(folders: &Folders, names: &'static [&'static str], chosen: Option<&str>) -> Vec<Picture> {
    let picture = |name: String, source: Source| {
        let id = name.rsplit_once('.').map_or(&*name, |(stem, _)| stem);
        let id = id.to_lowercase().replace(char::is_whitespace, "-");
        Picture { id, name, source }
    };
    let mut others: BTreeMap<String, Picture> = BTreeMap::new();
    let mut add = |file: String| {
        let path = folders.profile.join(&file);
        if path.is_file() {
            let name = name(&file).to_owned();
            others.insert(name.clone(), picture(name, Source::File { path, file }));
        }
    };
    for name in pictures_in(&folders.profile.join("assets")) {
        add(format!("assets/{name}"));
    }
    if let Some(chosen) = chosen {
        add(chosen.to_owned());
    }
    let domas: Vec<Picture> = names
        .iter()
        .map(|&name| {
            // The profile may have it already.
            let file = format!("{name}.jpg");
            others
                .remove(&file)
                .unwrap_or_else(|| picture(file, Source::Doma(name)))
        })
        .collect();
    // A picture that was just chosen shows at the top, without scrolling to it.
    let mut pictures: Vec<Picture> = others.into_values().collect();
    pictures.extend(domas);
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

    fn hide(&mut self) {
        self.problem = None;
        self.chooser = None;
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = wallpaper(desk);
        if now == self.read_for.as_ref() {
            return;
        }
        // A picture that was just copied into the profile, or one that came from another computer.
        let known = now.is_none_or(|now| {
            let mut all = self.pictures.iter().flatten();
            all.any(|p| matches!(&p.source, Source::File { file, .. } if *file == now.file))
        });
        if !known {
            self.look(desk, cx);
        }
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Found(asked, pictures) if self.latest.is(asked) => {
                self.pictures = Some(pictures);
                self.read_small(cx);
            }
            Msg::Found(..) | Msg::AllSmall => {}
            Msg::Small(source, small) => {
                if let Some(known) = self.small.iter_mut().find(|(s, _)| *s == source) {
                    known.1 = small.map_or(Small::Broken, Small::Is);
                }
            }
            Msg::Drawn(name, drawn) => {
                // Another picture was clicked in the meantime.
                let Some((_, fit)) = self.drawing.take_if(|(waiting, _)| *waiting == name) else {
                    return;
                };
                match drawn {
                    Ok(path) => self.set(path.display().to_string(), fit, desk, cx),
                    Err(problem) => self.problem = Some(problem),
                }
            }
            Msg::Tried(file, reads) => self.tried(&file, reads, desk, cx),
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        (place == "wallpaper").then(|| LIST.to_owned())
    }

    fn save(&self) -> Value {
        json!({ "only-here": self.scope.save() })
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["only-here"] == true);
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::appearance::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::appearance::event(self, event, desk, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        let mut all = self.pictures.iter().flatten();
        all.position(|p| p.name == name).filter(|_| list == LIST)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::appearance::windows(self)
    }

    fn window_view(&self, _: &str, _: &Desk, cx: &ViewCx) -> View {
        view::appearance::window_view(self, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Bench, Fake, PROFILE};
    use std::fs;
    use tempfile::TempDir;

    /// Writes the name of the picture instead of drawing it.
    struct Names;

    impl Gallery for Names {
        fn names(&self) -> &'static [&'static str] {
            &["default", "harbor", "meadow", "dunes"]
        }

        fn draw(&self, name: &str, to: &Path) -> Result<(), String> {
            if name == "dunes" {
                return Err("The picture can't be drawn.".into());
            }
            fs::write(to, name).map_err(|e| e.to_string())
        }

        fn small(&self, _: &str, _: u32, _: u32) -> Option<Thumbnail> {
            Some(point())
        }

        /// A file is a picture, unless it says that it isn't.
        fn read(&self, path: &Path, _: u32, _: u32) -> Option<Thumbnail> {
            let text = fs::read_to_string(path).ok()?;
            (text != "no picture").then(point)
        }
    }

    /// A small picture that nobody looks at.
    fn point() -> Thumbnail {
        Arc::new(doma_toolkit::Picture {
            width: 1,
            height: 1,
            pixels: vec![[0, 0, 0, 255]].into(),
        })
    }

    struct Room {
        bench: Bench,
        _home: TempDir,
        folders: Folders,
    }

    fn room_with(fake: Fake) -> Room {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir(home.path().join("Pictures")).unwrap();
        fs::write(home.path().join("Pictures/Our boat.jpg"), "boat").unwrap();
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
            cache: home.path().join(".cache/doma/wallpapers"),
        };
        let page = Appearance::new(folders.clone(), Arc::new(Names));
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

        fn problem(&self) -> Option<String> {
            let page = self.bench.page::<Appearance>();
            page.problem(self.bench.frame.desk())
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
        assert_eq!(room.names().first(), Some(&"Our boat.jpg"));
        let page = room.bench.page::<Appearance>();
        assert_eq!(page.pictures().unwrap()[0].id, "our-boat");
        assert!(
            room.bench
                .fake
                .file("doma.toml")
                .contains("assets/Our boat.jpg")
        );
    }

    #[test]
    fn a_file_that_is_no_picture_is_refused_with_a_reason() {
        let mut room = room();
        let boat = room.folders.home.join("Pictures/Our boat.jpg");
        fs::write(&boat, "no picture").unwrap();
        room.act(|page, _, cx| page.open_chooser(cx));
        room.bench.settle();
        room.act(|page, desk, cx| page.pick(&boat, desk, cx));
        room.bench.settle();
        assert_eq!(room.chosen(), ["default.jpg"]);
        assert!(room.bench.fake.sent("apply").is_empty());
        assert_eq!(
            room.problem().unwrap(),
            "“Our boat.jpg” isn't a picture that Doma can show. Choose a JPEG or PNG file."
        );
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        room.bench.settle();
        assert_eq!(room.problem(), None);
    }

    #[test]
    fn a_wallpaper_that_cant_be_read_says_so() {
        let fake = Fake::new();
        let root = fake.world().profile.root().to_owned();
        fs::write(root.join("assets/default.jpg"), "no picture").unwrap();
        let mut room = room_with(fake);
        room.bench.settle();
        let problem = room.problem().unwrap();
        assert!(
            problem.starts_with("“default.jpg” can't be read"),
            "{problem}"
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
            cache: "/nonexistent/wallpapers".into(),
        };
        let page = Appearance::new(folders, Arc::new(Names));
        let mut bench = Bench::new(fake, vec![Box::new(page)]);
        assert!(bench.page::<Appearance>().pictures().is_none());
        bench.settle();
        assert_eq!(bench.page::<Appearance>().pictures().unwrap().len(), 4);
        bench.on::<Appearance>(|page, desk, cx| page.choose("harbor", desk, cx));
        bench.settle();
        assert!(
            bench
                .page::<Appearance>()
                .problem(bench.frame.desk())
                .unwrap()
                .starts_with("The picture can't be saved")
        );
        assert!(bench.fake.sent("apply").is_empty());
    }

    #[test]
    fn a_picture_of_domas_is_drawn_once() {
        let mut room = room();
        for name in ["harbor", "dunes"] {
            fs::remove_file(room.folders.profile.join(format!("assets/{name}.jpg"))).unwrap();
        }
        room.act(|page, desk, cx| page.show(desk, cx));
        room.bench.settle();
        // Two clicks, and the second one counts, whatever is drawn first.
        room.act(|page, desk, cx| page.choose("harbor", desk, cx));
        assert_eq!(room.chosen(), ["harbor.jpg"]);
        room.act(|page, desk, cx| page.choose("meadow", desk, cx));
        assert_eq!(room.chosen(), ["meadow.jpg"]);
        room.bench.settle();
        assert_eq!(room.chosen(), ["meadow.jpg"]);
        assert_eq!(room.bench.fake.sent("apply").len(), 1);
        assert!(room.folders.cache.join("harbor.jpg").is_file());
        // One that can't be drawn leaves the old one, and says why.
        room.act(|page, desk, cx| page.choose("dunes", desk, cx));
        assert_eq!(room.chosen(), ["dunes.jpg"]);
        room.bench.settle();
        assert_eq!(room.chosen(), ["meadow.jpg"]);
        assert_eq!(room.problem(), Some("The picture can't be drawn.".into()));
        assert_eq!(
            fs::read_dir(&room.folders.cache).unwrap().count(),
            1,
            "nothing is left over"
        );
    }
}
