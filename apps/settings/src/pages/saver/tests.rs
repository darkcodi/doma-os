//! What the tab writes into the profile, without a window.

use super::*;
use crate::pages::appearance::Thumbnail;
use crate::pages::devices::tests::system::Computer;
use crate::testing::{Bench, Fake, PROFILE};
use doma_platform::power::{FakePower, PowerState};
use std::fs;
use tempfile::TempDir;

/// Photos without anything on them. One that says so can't be read.
struct Names;

impl Gallery for Names {
    fn names(&self) -> &'static [&'static str] {
        &["lake"]
    }

    fn small(&self, _: &str, _: u32, _: u32) -> Option<Thumbnail> {
        None
    }

    fn read(&self, path: &Path, _: u32, _: u32) -> Option<Thumbnail> {
        let text = fs::read_to_string(path).ok()?;
        (text != "broken").then(|| {
            Arc::new(doma_toolkit::Picture {
                width: 1,
                height: 1,
                pixels: vec![[0, 0, 0, 255]].into(),
            })
        })
    }
}

struct Room {
    bench: Bench,
    power: Arc<FakePower>,
    home: TempDir,
}

/// One computer with this profile, and maybe a battery.
fn room(more: &str, power: FakePower) -> Room {
    room_with(
        Fake::with(&format!("{PROFILE}\n{more}"), &["desktop"]),
        power,
    )
}

fn room_with(fake: Fake, power: FakePower) -> Room {
    let home = tempfile::tempdir().unwrap();
    let folders = Folders {
        home: home.path().into(),
        profile: fake.world().profile.root().into(),
    };
    let power = Arc::new(power);
    let computer = Computer {
        power: power.clone(),
        ..Computer::default()
    };
    let page = Saver::new(folders, Arc::new(Names), Arc::new(computer));
    let mut bench = Bench::new(fake, vec![Box::new(page)]);
    bench.settle();
    Room { bench, power, home }
}

impl Room {
    fn act(&mut self, run: impl FnOnce(&mut Saver, &Desk, &mut Cx<Msg>)) {
        self.bench.on::<Saver>(run);
        self.bench.settle();
    }

    fn ask<T>(&self, run: impl FnOnce(&Saver, &Desk) -> T) -> T {
        run(self.bench.page::<Saver>(), self.bench.frame.desk())
    }

    fn type_and_leave(&mut self, field: Field, minutes: &[u32]) {
        for minutes in minutes {
            self.act(|page, _, cx| page.type_number(field, *minutes, cx));
        }
        self.act(|page, desk, cx| page.finish(desk, cx));
    }

    /// The minutes in the profile: picture and password plugged in, and the same on battery.
    fn minutes(&self) -> [Option<u32>; 4] {
        self.ask(|_, desk| {
            let setup = desk.setup().unwrap();
            let (plugged_in, on_battery) = (&setup.away, &setup.away_on_battery);
            [
                times::number(plugged_in.picture),
                times::number(plugged_in.password),
                times::number(on_battery.picture),
                times::number(on_battery.password),
            ]
        })
    }

    fn photo(&self, path: &str, content: &str) {
        let path = self.home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn applied(&self) -> usize {
        self.bench.fake.sent("apply").len()
    }
}

const SOME: fn(u32) -> Option<u32> = Some;

#[test]
fn a_time_counts_for_plugged_in_and_on_battery() {
    let mut room = room("", FakePower::laptop());
    room.type_and_leave(Field::Wait, &[7]);
    assert_eq!(room.minutes(), [7, 10, 7, 10].map(SOME));
    room.type_and_leave(Field::Password, &[12]);
    assert_eq!(room.minutes(), [7, 12, 7, 12].map(SOME));
    assert_eq!(room.applied(), 2, "each is one change with two settings");
    // The same number again changes nothing.
    room.type_and_leave(Field::Wait, &[7]);
    assert_eq!(room.applied(), 2);
}

/// The PC says it for all, and the laptop is one of them.
#[test]
fn for_all_computers_it_counts_on_battery_too() {
    let mut room = room_with(Fake::new(), FakePower::new());
    room.act(|page, desk, cx| page.need_password(false, desk, cx));
    room.type_and_leave(Field::Wait, &[3]);
    assert_eq!(room.minutes(), [Some(3), None, Some(3), None]);
    // Only here, there is nothing to say about a battery. For all of them again, there is.
    let mut room = room_with(Fake::new(), FakePower::new());
    room.act(|page, desk, cx| page.choose_reach(Reach::Here, desk, cx));
    room.type_and_leave(Field::Password, &[30]);
    assert_eq!(room.minutes(), [5, 30, 5, 10].map(SOME));
    room.act(|page, desk, cx| page.choose_reach(Reach::All, desk, cx));
    assert_eq!(room.minutes(), [5, 30, 5, 30].map(SOME));
    let own = room.bench.fake.file("hosts/desktop/doma.toml");
    assert!(!own.contains("password"), "{own}");
}

#[test]
fn a_computer_without_a_battery_only_has_the_first() {
    let mut room = room("", FakePower::new());
    room.type_and_leave(Field::Wait, &[7]);
    assert_eq!(room.minutes(), [7, 10, 5, 10].map(SOME));
    assert_eq!(room.ask(|page, desk| page.times(desk).len()), 1);
    room.act(|page, desk, cx| page.need_password(false, desk, cx));
    assert_eq!(room.minutes(), [Some(7), None, Some(5), Some(10)]);
    assert_eq!(room.ask(|page, desk| page.password(desk)), None);
}

#[test]
fn a_battery_can_come_later() {
    let mut room = room("", FakePower::new());
    let laptop = FakePower::laptop();
    let now: PowerState = doma_platform::power::Power::state(&laptop).borrow().clone();
    room.power.set(now);
    room.bench.settle();
    assert_eq!(room.ask(|page, desk| page.times(desk).len()), 2);
}

#[test]
fn a_longer_wait_moves_the_password_along() {
    let mut room = room("", FakePower::laptop());
    room.type_and_leave(Field::Wait, &[20]);
    assert_eq!(room.minutes(), [20, 20, 20, 20].map(SOME));
    // A shorter one leaves it.
    room.type_and_leave(Field::Wait, &[3]);
    assert_eq!(room.minutes(), [3, 20, 3, 20].map(SOME));
}

#[test]
fn an_earlier_password_moves_the_wait_along() {
    let mut room = room("", FakePower::laptop());
    room.type_and_leave(Field::Password, &[3]);
    assert_eq!(room.minutes(), [3, 3, 3, 3].map(SOME));
    room.type_and_leave(Field::Password, &[12]);
    assert_eq!(room.minutes(), [3, 12, 3, 12].map(SOME));
    // Whoever types 15 slowly doesn't mean 1.
    room.type_and_leave(Field::Wait, &[5]);
    room.act(|page, _, cx| page.type_number(Field::Password, 1, cx));
    room.act(|page, desk, cx| page.commit(desk, cx));
    assert_eq!(room.minutes(), [1, 1, 1, 1].map(SOME));
    room.type_and_leave(Field::Password, &[15]);
    assert_eq!(room.minutes(), [5, 15, 5, 15].map(SOME));
}

#[test]
fn only_the_number_that_was_meant_counts() {
    let mut room = room("", FakePower::laptop());
    // 50, and then the 0 is taken back.
    for minutes in [50, 5] {
        room.act(|page, _, cx| page.type_number(Field::Wait, minutes, cx));
    }
    assert_eq!(room.applied(), 0);
    let shown = room.ask(|page, desk| page.times(desk)[0].picture);
    assert_eq!(shown, Some(5), "it shows on the line at once");
    room.act(|page, desk, cx| page.finish(desk, cx));
    assert_eq!(room.minutes(), [5, 10, 5, 10].map(SOME));
    // Esc takes it back.
    room.act(|page, _, cx| page.type_number(Field::Wait, 9, cx));
    room.act(|page, _, _| page.undo(Field::Wait));
    room.act(|page, desk, cx| page.finish(desk, cx));
    assert_eq!(room.applied(), 0);
}

#[test]
fn the_password_is_off_for_both_and_comes_back() {
    let mut room = room("", FakePower::laptop());
    room.type_and_leave(Field::Password, &[30]);
    room.act(|page, desk, cx| page.need_password(false, desk, cx));
    assert_eq!(room.minutes(), [Some(5), None, Some(5), None]);
    assert_eq!(room.ask(|page, desk| page.password_again(desk)), 30);
    room.act(|page, desk, cx| page.need_password(true, desk, cx));
    assert_eq!(room.minutes(), [5, 30, 5, 30].map(SOME));
}

/// Then sleep still locks, so the tick stays.
#[test]
fn a_password_that_is_off_for_one_of_both_is_still_on() {
    let mut room = room("[away]\npassword = \"never\"", FakePower::laptop());
    assert_eq!(room.ask(|page, desk| page.password(desk)), Some(10));
    room.act(|page, desk, cx| page.need_password(false, desk, cx));
    assert_eq!(room.minutes(), [Some(5), None, Some(5), None]);
}

#[test]
fn nothing_shows_and_then_something_again() {
    let mut room = room("", FakePower::laptop());
    room.act(|page, desk, cx| page.choose(Scene::None, desk, cx));
    assert_eq!(room.ask(|page, desk| page.times(desk)[0].picture), None);
    assert_eq!(
        room.minutes(),
        [5, 10, 5, 10].map(SOME),
        "for the next time"
    );
    // Without a picture, the password can come earlier. With one again, it is never later than it was.
    room.type_and_leave(Field::Password, &[2]);
    room.act(|page, desk, cx| page.choose(Scene::Village, desk, cx));
    assert_eq!(room.minutes(), [2, 2, 2, 2].map(SOME));
    assert_eq!(room.ask(|page, desk| page.shows(desk)), Scene::Village);
}

#[test]
fn a_picture_that_never_comes_is_none() {
    let never = "[away]\npicture = \"never\"\n[away-on-battery]\npicture = \"never\"";
    let mut room = room(never, FakePower::laptop());
    assert_eq!(room.ask(|page, desk| page.shows(desk)), Scene::None);
    room.act(|page, desk, cx| page.choose(Scene::DomaStreet, desk, cx));
    assert_eq!(room.ask(|page, desk| page.shows(desk)), Scene::DomaStreet);
    assert_eq!(room.minutes(), [5, 10, 5, 10].map(SOME));
}

#[test]
fn the_photos_are_those_in_the_usual_folder_until_another_one_is_chosen() {
    let mut room = room("", FakePower::new());
    let blue = |glass: Glass| matches!(glass, Glass::Scene(Scene::Blue));
    room.act(|page, desk, cx| page.choose(Scene::Photos, desk, cx));
    let trouble = |room: &Room| room.ask(|page, desk| page.missing(desk));
    assert_eq!(
        room.ask(|page, desk| page.photos(desk).map(String::from))
            .unwrap(),
        "~/Pictures"
    );
    let gone = "“Pictures” isn't there, so plain blue shows.";
    assert_eq!(trouble(&room).unwrap(), gone);
    assert!(room.ask(|page, desk| blue(page.glass(desk))));

    room.photo("Pictures/Norway/1.jpg", "fjord");
    room.photo("Pictures/Broken/1.jpg", "broken");
    room.photo("Pictures/Empty/notes.txt", "");
    for (typed, expected) in [
        ("Pictures/Norway", None),
        (
            "Pictures/Broken",
            Some("“Broken” can't be read, so plain blue shows."),
        ),
        (
            "Pictures/Empty",
            Some("“Empty” has no photos, so plain blue shows."),
        ),
        ("Pictures/Norway/1.jpg", None),
        ("", Some("No photos are chosen, so plain blue shows.")),
    ] {
        room.act(|page, desk, cx| {
            page.type_path(typed);
            assert!(page.commit_path(desk, cx));
        });
        assert_eq!(trouble(&room).as_deref(), expected, "{typed}");
        let shows = room.ask(|page, desk| matches!(page.glass(desk), Glass::Photo(_)));
        assert_eq!(shows, expected.is_none(), "{typed}");
        let one = room.ask(|page, desk| page.is_one_photo(desk));
        assert_eq!(one, typed.ends_with(".jpg"), "{typed}");
    }
    // Whatever is wrong with the path itself never gets into the profile.
    let before = room.applied();
    room.act(|page, desk, cx| {
        page.open_photos(desk, cx);
        page.type_path("/etc");
        page.close_photos(desk, cx);
    });
    assert!(room.ask(|page, _| page.in_photos()), "it stays open");
    let said = room.ask(|page, desk| page.trouble_with_photos(desk));
    assert_eq!(
        said.unwrap(),
        "Choose a folder or a picture in your home folder."
    );
    assert_eq!(room.applied(), before);
}

#[test]
fn a_folder_can_be_taken_in_the_chooser() {
    let mut room = room("", FakePower::new());
    room.photo("Pictures/Norway/1.jpg", "fjord");
    let norway = room.home.path().join("Pictures/Norway");
    room.act(|page, desk, cx| page.choose(Scene::Photos, desk, cx));
    room.act(|page, desk, cx| page.browse(desk, cx));
    room.act(|page, desk, cx| page.pick(&norway, desk, cx));
    assert!(
        room.ask(|page, _| page.chooser().is_some()),
        "it is open now"
    );
    room.act(|page, desk, cx| page.pick_folder(desk, cx));
    let photos = room.ask(|_, desk| desk.setup().unwrap().screen_saver.photos.clone());
    assert_eq!(photos.as_deref(), Some("~/Pictures/Norway"));
    assert!(room.ask(|page, desk| matches!(page.glass(desk), Glass::Photo(_))));
}

#[test]
fn with_several_computers_it_can_be_different_here() {
    let mut room = room_with(Fake::new(), FakePower::laptop());
    let own = "hosts/desktop/doma.toml";
    room.act(|page, desk, cx| page.choose_reach(Reach::Here, desk, cx));
    room.type_and_leave(Field::Wait, &[8]);
    assert!(room.bench.fake.file(own).contains("picture = 8"));
    assert!(!room.bench.fake.file("doma.toml").contains("picture"));
    // For all of them after all.
    room.act(|page, desk, cx| page.choose_reach(Reach::All, desk, cx));
    assert!(!room.bench.fake.file(own).contains("picture"));
    assert!(room.bench.fake.file("doma.toml").contains("picture = 8"));
    assert_eq!(room.minutes(), [8, 10, 8, 10].map(SOME));
}

#[test]
fn a_button_that_doesnt_work_says_so() {
    let mut room = room("", FakePower::new());
    room.act(|page, desk, cx| page.lock(desk, cx));
    assert_eq!(room.bench.fake.sent("lock").len(), 1);
    room.bench
        .fake
        .refuse("preview_screen_saver", "The preview isn't supported here.");
    room.act(|page, desk, cx| page.preview(desk, cx));
    let trouble = room.bench.frame.desk().trouble().unwrap();
    assert_eq!(trouble.text, "The preview isn't supported here.");
}

#[test]
fn out_of_sight_it_watches_nothing() {
    let mut room = room("", FakePower::laptop());
    let before = room.bench.running();
    room.act(|page, _, _| page.hide());
    assert_eq!(room.bench.running(), before - 1);
}
