use super::zones::tests::{names, tables};
use super::*;
use crate::pages::devices::system::System;
use crate::pages::devices::tests::system::Computer;
use crate::testing::{Bench, Fake, PROFILE};
use doma_platform::region::FakeRegion;

struct Test {
    bench: Bench,
    region: Arc<FakeRegion>,
}

impl Test {
    fn new() -> Test {
        Test::with(Fake::new())
    }

    fn with(fake: Fake) -> Test {
        let computer = Computer::default();
        let region = computer.region.clone();
        let system: Arc<dyn System> = Arc::new(computer);
        let page = DateAndTime::new(system);
        let mut bench = Bench::new(fake, vec![Box::new(page)]);
        bench.settle();
        let mut test = Test { bench, region };
        let now = "2026-12-24T13:05:00Z".parse().unwrap();
        // A few that don't depend on the tables of this computer.
        let zones = Zones::new(&names(), &tables(), now);
        test.on(|page, desk, cx| page.message(Msg::Zones(zones), desk, cx));
        test.choose("berlin");
        test
    }

    fn on(&mut self, run: impl FnOnce(&mut DateAndTime, &Desk, &mut Cx<Msg>)) {
        self.bench.on::<DateAndTime>(run);
        self.bench.settle();
    }

    fn see<T>(&self, look: impl FnOnce(&DateAndTime, &Desk) -> T) -> T {
        look(self.bench.page::<DateAndTime>(), self.bench.frame.desk())
    }

    fn choose(&mut self, typed: &str) {
        self.on(|page, desk, cx| {
            page.search(typed.into(), desk, cx);
            page.choose_first(desk, cx);
        });
    }

    /// Off, and the computer has followed.
    fn by_hand(&mut self) {
        self.on(|page, desk, cx| page.set_automatic(false, desk, cx));
        self.follow(false);
    }

    fn follow(&mut self, on: bool) {
        let region = self.region.clone();
        self.on(|_, _, cx| {
            cx.ask(async move {
                region.set_automatic(on).await.unwrap();
                Msg::Minute
            })
        });
    }

    fn shown(&self) -> (String, String) {
        self.see(|page, desk| (page.date_words(desk), page.clock_words(desk)))
    }

    fn date(&mut self, year: i16, month: i8, day: i8) {
        self.on(|page, desk, cx| page.set_date(jiff::civil::date(year, month, day), desk, cx));
    }

    fn clock(&mut self, text: &str) {
        self.on(|page, desk, cx| {
            page.type_clock(text.into());
            page.typing_ends(desk, cx);
        });
    }

    fn set(&self) -> Vec<String> {
        let calls = self.region.script().calls().into_iter();
        let set = calls.filter_map(|call| call.strip_prefix("set-time ").map(str::to_owned));
        set.collect()
    }
}

fn is(date: &str, clock: &str) -> (String, String) {
    (date.into(), clock.into())
}

#[test]
fn a_zone_counts_at_once_and_needs_no_build() {
    let mut test = Test::new();
    assert_eq!(test.shown(), is("24 December 2026", "14:05"));
    test.choose("tokyo");
    assert_eq!(test.shown(), is("24 December 2026", "22:05"));
    test.choose("PST");
    assert_eq!(test.shown(), is("24 December 2026", "05:05"));
    let words = test.see(|page, desk| page.zone_words(desk));
    assert_eq!(words, "Los Angeles, United States, UTC\u{2212}8");
    let file = test.bench.fake.file("doma.toml");
    assert!(
        file.contains("time-zone = \"America/Los_Angeles\""),
        "{file}"
    );
    assert!(test.bench.fake.sent("build").is_empty());
    // The page never changes the computer itself. That is for the session manager.
    let calls = test.region.script().calls();
    assert!(calls.iter().all(|call| call == "time-zones"), "{calls:?}");
    // Once more is nothing new.
    let before = test.bench.fake.sent("apply").len();
    test.choose("PST");
    assert_eq!(test.bench.fake.sent("apply").len(), before);
}

#[test]
fn a_date_and_a_time_by_hand() {
    let mut test = Test::new();
    test.clock("9:30");
    assert!(test.set().is_empty(), "the time comes from the internet");
    test.on(|page, desk, cx| page.set_automatic(false, desk, cx));
    let by_hand = |test: &Test| test.see(|page, desk| page.by_hand(desk));
    assert!(!by_hand(&test), "the computer hasn't followed yet");
    test.follow(false);
    assert!(by_hand(&test));
    test.clock("9:30");
    assert_eq!(test.set(), ["2026-12-24T08:30:00Z"]);
    assert_eq!(test.shown(), is("24 December 2026", "09:30"));
    test.date(2027, 4, 3);
    assert_eq!(test.set()[1..], ["2027-04-03T07:30:00Z"]);
    assert_eq!(test.shown(), is("3 April 2027", "09:30"));
    // The same again changes nothing.
    test.date(2027, 4, 3);
    test.clock("09:30");
    assert_eq!(test.set().len(), 2);
    test.on(|page, desk, cx| page.set_automatic(true, desk, cx));
    assert!(!by_hand(&test));
}

#[test]
fn what_is_typed_stays_until_it_counts() {
    let mut test = Test::new();
    test.by_hand();
    test.on(|page, _, _| page.type_clock("9:3".into()));
    test.on(|page, desk, cx| page.message(Msg::Minute, desk, cx));
    assert_eq!(test.shown().1, "9:3");
    test.on(|page, desk, cx| page.typing_ends(desk, cx));
    let problem = test.see(|page, desk| page.clock_problem(desk));
    assert_eq!(problem.as_deref(), Some("Write it like 14:05"));
    assert!(test.set().is_empty());
    test.on(|page, _, _| page.type_clock("9:30".into()));
    // Whoever goes to another page means it.
    test.on(|page, desk, cx| page.leave(desk, cx));
    assert_eq!(test.set(), ["2026-12-24T08:30:00Z"]);
    test.on(|page, _, _| page.type_clock("".into()));
    test.on(|page, _, _| page.forget_typed());
    assert_eq!(test.shown(), is("24 December 2026", "09:30"));
}

#[test]
fn a_refusal_says_why() {
    let mut test = Test::new();
    test.by_hand();
    let why = "The clock can't be set to a time that long ago.";
    let error = doma_platform::Error::Refused(why.into());
    test.region.script().fail(error);
    test.clock("9:30");
    let problem = test.see(|page, desk| page.problem(desk));
    assert_eq!(problem.as_deref(), Some(why));
    assert_eq!(test.shown().1, "9:30");
    test.clock("9:31");
    assert_eq!(test.see(|page, desk| page.problem(desk)), None);
}

#[test]
fn a_computer_that_doesnt_follow_is_noticed() {
    let mut test = Test::new();
    let problem = |test: &Test| test.see(|page, desk| page.problem(desk));
    test.bench.pass();
    assert_eq!(problem(&test), None);
    test.choose("tokyo");
    assert_eq!(problem(&test), None, "it needs a moment");
    test.bench.pass();
    let words = problem(&test).unwrap();
    assert!(
        words.contains("still uses the time zone of Berlin"),
        "{words}"
    );
    test.region.change("Asia/Tokyo", "en_US.UTF-8");
    test.bench.settle();
    assert_eq!(problem(&test), None);
    test.on(|page, desk, cx| page.set_automatic(false, desk, cx));
    test.bench.pass();
    let words = problem(&test).unwrap();
    assert_eq!(words, "The time still comes from the internet.");
}

#[test]
fn a_laptop_on_a_trip_has_a_zone_of_its_own() {
    let mut test = Test::new();
    test.on(|page, desk, cx| page.count_for(Reach::Here, desk, cx));
    test.choose("tokyo");
    let file = |test: &Test, name: &str| test.bench.fake.file(name);
    assert!(file(&test, "hosts/desktop/doma.toml").contains("Asia/Tokyo"));
    assert!(file(&test, "doma.toml").contains("Europe/Berlin"));
    // It says so also after Control Panel was closed.
    let reach = |test: &Test| test.see(|page, desk| page.scope.reach(desk));
    assert_eq!(reach(&test), Reach::Here);
    test.on(|page, desk, cx| page.same_as_others(desk, cx));
    assert_eq!(reach(&test), Reach::All);
    assert_eq!(test.shown().1, "14:05");
    test.on(|page, desk, cx| page.count_for(Reach::Here, desk, cx));
    test.choose("tokyo");
    test.on(|page, desk, cx| page.count_for(Reach::All, desk, cx));
    assert!(file(&test, "doma.toml").contains("Asia/Tokyo"));
    assert!(!file(&test, "hosts/desktop/doma.toml").contains("Tokyo"));
}

#[test]
fn the_calendar_turns_without_setting_the_clock() {
    let mut test = Test::new();
    test.by_hand();
    let day = jiff::civil::date;
    let at = |test: &Test| test.see(|page, desk| (page.month(desk), page.day(desk)));
    assert_eq!(at(&test), (Some(day(2026, 12, 1)), Some(day(2026, 12, 24))));
    test.on(|page, _, _| page.turn_to_month(2027, 4));
    assert_eq!(at(&test), (Some(day(2027, 4, 1)), Some(day(2027, 4, 1))));
    test.on(|page, _, cx| page.go_to_day(day(2027, 5, 1), cx));
    assert_eq!(at(&test), (Some(day(2027, 5, 1)), Some(day(2027, 5, 1))));
    let focused = test.bench.focused.as_deref();
    assert_eq!(focused, Some("settings.time.day.2027-05-01"));
    assert!(test.set().is_empty());
    test.on(|page, desk, cx| page.set_date(day(2027, 5, 1), desk, cx));
    assert_eq!(test.shown(), is("1 May 2027", "14:05"));
    use doma_toolkit::Key;
    let after = |key| day_after(key, day(2027, 1, 31)).map(|day| day.to_string());
    assert_eq!(after(Key::Right).as_deref(), Some("2027-02-01"));
    assert_eq!(after(Key::PageDown).as_deref(), Some("2027-02-28"));
    assert_eq!(after(Key::Return), None);
}

#[test]
fn letters_in_the_list_lead_to_a_city_and_choose_nothing() {
    let mut test = Test::new();
    test.on(|page, desk, cx| page.search(String::new(), desk, cx));
    let typed = Typed { text: "to".into() };
    test.on(|page, desk, cx| page.point_to(&typed, desk, cx));
    let selection = test.see(|page, desk| page.selection(desk));
    let city = |at: Option<usize>| {
        let at = at.unwrap();
        test.see(|page, _| page.row(at).unwrap().city.clone())
    };
    assert_eq!(city(selection.lead), "Tokyo");
    assert_eq!(city(selection.single()), "Berlin");
}

/// Right after signing in, the profile can be slower than the time zones.
#[test]
fn the_list_shows_the_zone_that_counts() {
    let profile = format!("{PROFILE}\n[system]\ntime-zone = \"Asia/Tokyo\"\n");
    let fake = Fake::with(&profile, &["desktop"]);
    fake.hold("setup");
    let page = DateAndTime::new(Arc::new(Computer::default()));
    let mut bench = Bench::new(fake, vec![Box::new(page)]);
    bench.settle();
    assert!(bench.page::<DateAndTime>().count().is_some());
    assert_eq!(bench.revealed, None);
    bench.fake.release("setup");
    bench.settle();
    let shown = bench.revealed.take().unwrap();
    let tokyo = bench.page::<DateAndTime>().row_named("Tokyo").unwrap();
    assert!(shown.abs_diff(tokyo) <= 1);
    // From then on, the list stays where the person has it.
    bench.on::<DateAndTime>(|page, desk, cx| page.choose(0, desk, cx));
    bench.settle();
    assert_eq!(bench.revealed, None);
}

#[test]
fn nothing_goes_on_behind_another_page() {
    let mut test = Test::new();
    let before = test.bench.running();
    test.on(|page, _, _| page.hide());
    assert_eq!(test.bench.running(), before - 1);
}

#[test]
fn it_works_with_one_computer_and_without_its_clock() {
    let mut test = Test::with(Fake::with(PROFILE, &["desktop"]));
    test.on(|page, desk, cx| {
        page.message(Msg::Ready(Err(Fault::new("Nobody is there."))), desk, cx)
    });
    test.choose("tokyo");
    assert!(test.bench.fake.file("doma.toml").contains("Asia/Tokyo"));
    let problem = test.see(|page, desk| page.problem(desk));
    assert_eq!(problem.as_deref(), Some("Nobody is there."));
}
