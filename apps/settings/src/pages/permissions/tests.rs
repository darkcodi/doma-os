use super::*;
use crate::testing::Bench;
use doma_permission_windows::fake::{Fake, address, app, pictures};
use doma_taskbar::installed::Places;
use tempfile::TempDir;

struct Shown {
    bench: Bench,
    fake: Fake,
    home: TempDir,
}

fn open(fake: Fake) -> Shown {
    let home = tempfile::tempdir().unwrap();
    for folder in ["Pictures/Summer/Diary", ".config/Diary", "Secret"] {
        std::fs::create_dir_all(home.path().join(folder)).unwrap();
    }
    let folders = Folders {
        home: home.path().into(),
        profile: home.path().join(".config/doma"),
    };
    let faces = Faces::new(Places::default());
    let page = Permissions::new(Arc::new(fake.clone()), faces, folders);
    Shown {
        bench: Bench::of(page),
        fake,
        home,
    }
}

impl Shown {
    fn on(&mut self, run: impl FnOnce(&mut Permissions, &mut Cx<Msg>)) {
        self.bench.on::<Permissions>(|page, _, cx| run(page, cx));
        self.bench.settle();
    }

    fn page(&self) -> &Permissions {
        self.bench.page()
    }

    fn lines(&self) -> Vec<String> {
        let one = |line: &Line| format!("{} | {} | {}", line.what, line.name, line.answer());
        self.page().lines().iter().map(one).collect()
    }

    fn select(&mut self, what: &str, name: &str) {
        let is_it = |line: &Line| line.what == what && line.name == name;
        let at = self.page().lines().iter().position(is_it).expect(what);
        self.on(|page, _| page.select(&Selection::one(at)));
    }
}

#[test]
fn an_answer_changes_and_goes() {
    let mut shown = open(Fake::with(pictures(0)));
    shown.on(|page, _| page.choose_kind(Kind::Folders));
    shown.select("Secret", "KeePassXC");
    shown.on(|page, cx| page.change(cx));
    assert_eq!(shown.page().dialog.as_ref().unwrap().answer, 0);
    shown.on(|page, cx| {
        page.dialog.as_mut().unwrap().answer = 3;
        page.finish(cx);
    });
    assert!(shown.lines().contains(&"Secret | KeePassXC | No".into()));
    // When it was used last is still known.
    let rule = shown.fake.world().apps["keepassxc"].files[0].clone();
    assert!(rule.last_used.is_some());

    shown.on(|page, cx| page.remove(cx));
    assert!(
        !shown
            .lines()
            .iter()
            .any(|line| line.contains("Secret | KeePassXC"))
    );
    // The next line is selected.
    assert!(shown.page().selected().is_some());
}

#[test]
fn an_address_is_added_by_hand() {
    let mut shown = open(Fake::with([app("gimp", "GIMP", "gimp")]));
    let add = |shown: &mut Shown, typed: &str| {
        shown.on(|page, cx| {
            page.add();
            let dialog = page.dialog.as_mut().unwrap();
            dialog.app = Some(0);
            dialog.typed = typed.into();
            page.finish(cx);
        });
    };
    add(&mut shown, "no address");
    let dialog = shown.page().dialog.as_ref().unwrap();
    assert!(dialog.problem.as_ref().unwrap().contains("no address"));
    add(&mut shown, "https://Docs.GIMP.org/en");
    assert!(shown.page().dialog.is_none());
    assert_eq!(
        shown.lines(),
        [
            "docs.gimp.org | GIMP | Yes",
            "Every other address | GIMP | Ask me"
        ]
    );
}

#[test]
fn a_running_app_is_restarted_only_if_somebody_wants_that() {
    let fake = Fake::with(pictures(0));
    fake.world().running.insert("blender".into());
    let mut shown = open(fake);
    shown.select("github.com", "Blender");
    shown.on(|page, cx| page.remove(cx));
    // Taking a yes away needs one.
    assert_eq!(shown.page().restart(), Some("Blender"));
    shown.on(|page, cx| page.answer_restart(false, cx));
    assert_eq!(shown.page().restart(), None);
    assert!(shown.fake.world().restarted.is_empty());
    shown.select("*.blender.org", "Blender");
    shown.on(|page, cx| page.remove(cx));
    shown.on(|page, cx| page.answer_restart(true, cx));
    assert_eq!(shown.fake.world().restarted, ["blender"]);
}

#[test]
fn the_camera_is_off_for_everybody_and_closed_folders_open_again() {
    let fake = Fake::with(pictures(0));
    fake.world().everywhere.closed_folders = vec!["~/Secret".into()];
    let mut shown = open(fake);
    shown.on(|page, _| page.choose_kind(Kind::Camera));
    shown.on(|page, cx| page.turn_off(true, cx));
    assert!(shown.fake.world().everywhere.camera_off);
    shown.on(|page, _| page.choose_kind(Kind::Folders));
    shown.select("Secret", "No app");
    assert!(!shown.page().can_change());
    shown.on(|page, cx| page.remove(cx));
    assert!(shown.fake.world().everywhere.closed_folders.is_empty());
    assert!(shown.fake.world().everywhere.camera_off);
}

#[test]
fn a_folder_that_no_answer_names_is_found_on_the_disk() {
    let mut shown = open(Fake::with(pictures(0)));
    shown.on(|page, _| page.choose_kind(Kind::Folders));
    shown.on(|page, cx| page.search("diary".into(), cx));
    assert_eq!(
        shown.lines(),
        [
            "Pictures | GIMP | Read and change",
            "Everything | Steam | Not isolated"
        ]
    );
    shown.on(|page, cx| page.search("gimp".into(), cx));
    shown.on(|page, _| page.choose_kind(Kind::Programs));
    assert_eq!(shown.lines(), ["Every other program | GIMP | Ask me"]);
    assert!(shown.home.path().join(".config/Diary").exists());
}

#[test]
fn what_others_answer_shows_at_once_and_a_service_that_is_gone_is_a_sentence() {
    let mut shown = open(Fake::with(pictures(0)));
    shown.select("github.com", "Blender");
    let blender = |world: &mut doma_permission_windows::fake::World| {
        let own = world.apps.get_mut("blender").unwrap();
        own.addresses.insert(0, address("a.org", true, None));
    };
    blender(&mut shown.fake.world());
    shown.fake.tell();
    shown.bench.settle();
    assert_eq!(shown.lines()[0], "a.org | Blender | Yes");
    assert_eq!(shown.page().line().unwrap().what, "github.com");

    shown.fake.world().gone = true;
    shown.fake.tell();
    shown.bench.settle();
    assert_eq!(shown.page().gone.as_deref(), Some(words::GONE));
    assert!(shown.lines().is_empty());
    shown.fake.world().gone = false;
    shown.fake.tell();
    shown.bench.settle();
    assert!(shown.page().is_there());
}

#[test]
fn thousands_of_lines_are_no_trouble() {
    let many = (0..5_000).map(|at| address(&format!("a{at}.org"), at % 2 == 0, None));
    let many = App {
        addresses: many.collect(),
        ..app("browser", "Browser", "")
    };
    let mut shown = open(Fake::with([many]));
    assert_eq!(shown.lines().len(), 5_001);
    shown.on(|page, cx| page.search("a4999".into(), cx));
    assert_eq!(shown.lines(), ["a4999.org | Browser | No"]);
}
