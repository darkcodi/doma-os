//! Each of these is something that went wrong in a design before this one, or nearly did.

mod desk;
mod random;

use super::*;
use crate::bookmarks::tests::{folder, mark};
use crate::value::ExtensionKind;
use crate::{
    Container, Engine, Item, OwnEngine, Part, Permission, Root, Row, Rule, limits, list, tidy,
};
use desk::{Desk, Start, container, extension, titles};

fn page() -> Key {
    Key::preference("browser.startup.page")
}

fn home() -> Key {
    Key::preference(list::HOME_PAGE)
}

fn density() -> Key {
    Key::preference("browser.uidensity")
}

fn blocker() -> Key {
    Key::Extension("blocker@example.org".into())
}

fn site(at: usize) -> Key {
    Key::Site(format!("https://a{at}.example"), Permission::Camera)
}

fn number(number: i64) -> Option<Value> {
    Some(Value::Number(number))
}

fn text(text: &str) -> Option<Value> {
    Some(Value::Text(text.into()))
}

fn named(title: &str) -> Item {
    mark(title, &format!("https://{}.example/", title.to_lowercase()))
}

/// Somebody has used Firefox for years: two settings, two extensions, a container, a site and three bookmarks.
fn used() -> Desk {
    let mut desk = Desk::new();
    let firefox = &mut desk.firefox;
    firefox.click(page(), number(3));
    firefox.click(Key::Theme, text("firefox-compact-dark@mozilla.org"));
    firefox.click(blocker(), extension("Blocker"));
    firefox.click(Key::Extension("b@b".into()), extension("B"));
    firefox.make("Bank");
    firefox.click(site(0), Value::Site(Rule::Allow));
    firefox.tree().toolbar = vec![named("A"), folder("Work", vec![named("B")])];
    firefox.tree().menu = vec![named("C")];
    desk
}

/// The same, after the first look and in a version.
fn known() -> Desk {
    let mut desk = used();
    desk.look();
    desk.commit();
    desk
}

#[test]
fn a_text_is_known_until_many_others_were_there() {
    let mut memory = Texts::default();
    memory.learn(checksum("first"));
    memory.learn(checksum("second"));
    memory.learn(checksum("first"));
    assert_eq!(memory.0.len(), 2);
    for at in 0..TEXTS - 1 {
        memory.learn(checksum(at.to_string()));
    }
    assert!(memory.knows(&checksum("first")) && !memory.knows(&checksum("second")));
}

#[test]
fn the_memory_can_be_read_again_and_by_an_older_one() {
    let mut desk = used();
    desk.look();
    let seen = desk.memory.seen.values_mut().next().unwrap();
    seen.failed.insert(Key::Theme, Failed::default());
    seen.unstarted.insert(Key::Zoom, Some(3));
    seen.not_here.insert(Key::MenuBar, None);
    seen.arriving.insert("a@b".into(), Extension::default());
    seen.numbers.insert(6, 7);
    seen.files.insert("prefs.js".into(), Stamp::default());
    seen.import = Some(Import::default());
    seen.step = Some(Step {
        plan: Plan {
            changes: Changes::from([(Key::Zoom, None)]),
            ..Plan::default()
        },
        ..Step::default()
    });
    let json = serde_json::to_string(&desk.memory).unwrap();
    let read = |json: &str| serde_json::from_str::<Memory>(json).unwrap();
    assert_eq!(read(&json), desk.memory);
    assert_eq!(read(&json.replacen('{', "{\"later\":3,", 1)), desk.memory);
    assert_eq!(read("{}"), Memory::default());
}

#[test]
fn both_switches_are_on_unless_somebody_turns_them_off() {
    assert!(Switches::default().settings && Switches::default().bookmarks);
    let half: Switches = serde_json::from_str("{\"settings\":false}").unwrap();
    assert!(!half.settings && half.bookmarks);
}

#[test]
fn a_memory_of_a_newer_doma_stays_as_it_is() {
    let mut desk = used();
    desk.memory.version = VERSION + 1;
    let before = desk.memory.clone();
    desk.look();
    assert_eq!((&desk.memory, desk.writes), (&before, 0));
}

mod first_contact {
    use super::*;

    #[test]
    fn everything_goes_into_the_profile_and_waits_for_the_owner() {
        let mut desk = used();
        let decision = desk.look();
        assert_eq!(desk.file().len(), 6, "{:?}", desk.file());
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C"]);
        assert_eq!(decision.commits_itself, Which::default());
        assert_eq!((&decision.question, &decision.plan), (&None, &None));
        // A click doesn't take the rest along.
        desk.firefox.click(density(), number(2));
        assert!(!desk.look().commits_itself.settings);
        desk.commit();
        desk.firefox.click(density(), number(0));
        assert!(desk.look().commits_itself.settings);
        desk.assert_quiet();
    }

    /// The owner doesn't want 312 bookmarks in Git and clicks **Discard**. All of them were gone in Firefox.
    #[test]
    fn discarding_it_touches_nothing_in_firefox() {
        let mut desk = used();
        desk.look();
        let before = desk.firefox.settings.clone();
        desk.discard();
        desk.look();
        desk.restart();
        assert_eq!(desk.firefox.settings, before);
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C"]);
        assert_eq!(
            (desk.settings.is_none(), desk.bookmarks.is_none()),
            (true, true)
        );
        assert!(desk.plans.is_empty());
        // The owner turns it on again in Control Panel.
        desk.switches = Switches::default();
        desk.memory.switches = Switches::default();
        desk.look();
        assert_eq!(desk.file(), before);
    }

    /// On a new installation, somebody opens Firefox before Doma is ready. It has values of its own after one start.
    #[test]
    fn the_profile_wins_over_a_firefox_that_came_first() {
        let mut desk = Desk::new();
        desk.edit(&[(density(), number(2)), (Key::Zoom, number(125))]);
        desk.edit_bookmarks(|tree| tree.toolbar.push(named("Old")));
        desk.commit();
        desk.trusts();
        desk.firefox.click(density(), number(0));
        desk.firefox.click(page(), number(3));
        let help = mark("Get Help", "https://support.mozilla.org/products/firefox");
        desk.firefox.tree().menu = vec![folder("Mozilla Firefox", vec![help])];
        desk.firefox.tree().toolbar = vec![named("New")];
        let decision = desk.look();
        desk.assert_everywhere(&density(), number(2).as_ref());
        desk.assert_everywhere(&Key::Zoom, number(125).as_ref());
        desk.assert_everywhere(&page(), number(3).as_ref());
        assert!(!decision.commits_itself.settings);
        assert_eq!(titles(&desk.file_tree()), ["Old", "New"]);
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["Old", "New", "Get Help"]);
        desk.assert_quiet();
    }

    #[test]
    fn a_new_installation_asks_once_about_what_opens_something() {
        let mut desk = Desk::new();
        desk.edit(&[
            (home(), text("https://example.org/")),
            (density(), number(2)),
            (blocker(), Some(extension("Blocker"))),
        ]);
        desk.look();
        desk.assert_everywhere(&density(), number(2).as_ref());
        assert_eq!(desk.agreed(&home()), None);
        assert_eq!(desk.firefox.settings.get(&home()), None);
        let question = desk.question.clone().unwrap();
        assert_eq!(question.settings.len(), 2);
        assert_eq!(
            question.extensions,
            BTreeSet::from(["blocker@example.org".into()])
        );
        let lines = question.lines(&desk.memory, &|_| None);
        assert_eq!(lines.len(), 2, "{lines:?}");
        desk.answer(Answer::Yes);
        desk.restart();
        desk.assert_everywhere(&home(), text("https://example.org/").as_ref());
        desk.assert_everywhere(&blocker(), Some(&extension("Blocker")));
        desk.look();
        assert_eq!(desk.question, None);
        desk.assert_quiet();
    }

    /// It is in Firefox already, so nothing opens.
    #[test]
    fn what_firefox_has_already_is_not_asked_about() {
        let mut desk = Desk::new();
        desk.edit(&[(blocker(), Some(extension("Blocker")))]);
        desk.firefox.click(blocker(), extension("Blocker"));
        desk.look();
        assert_eq!(desk.question, None);
        assert_eq!(desk.agreed(&blocker()), Some(&extension("Blocker")));
    }

    /// A question about something that Firefox has otherwise. A no must not take it out of there.
    #[test]
    fn a_no_leaves_firefox_what_it_had() {
        let mut desk = Desk::new();
        desk.edit(&[(home(), text("https://other.example/"))]);
        desk.edit_bookmarks(|tree| tree.menu.push(named("Theirs")));
        desk.firefox.click(home(), text("https://mine.example/"));
        desk.firefox.tree().menu.push(named("Mine"));
        desk.look();
        assert!(desk.question.is_some());
        desk.answer(Answer::No);
        desk.restart();
        desk.assert_everywhere(&home(), text("https://mine.example/").as_ref());
        assert_eq!(titles(&desk.file_tree()), ["Mine"]);
        assert_eq!(titles(desk.firefox.tree()), ["Mine"]);
        desk.assert_quiet();
    }

    /// Yesterday's Firefox has 15 bookmarks and an extension that the owner has deleted by mistake, and has put back from a backup.
    #[test]
    fn a_restored_backup_takes_nothing_out() {
        let mut desk = known();
        let (settings, memory) = (desk.firefox.settings.clone(), desk.memory.clone());
        let tree = desk.firefox.tree().clone();
        desk.firefox.click(blocker(), None);
        *desk.firefox.tree() = Tree::default();
        desk.look();
        assert_eq!(desk.agreed(&blocker()), None);
        // The memory is in the same folder. The number beside it tells.
        desk.firefox.settings = settings;
        *desk.firefox.tree() = tree;
        desk.memory = memory;
        desk.memory.forget_firefox();
        desk.look();
        desk.restart();
        desk.assert_everywhere(&blocker(), Some(&extension("Blocker")));
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C"]);
    }

    #[test]
    fn a_new_firefox_gets_everything() {
        let mut desk = Desk::new();
        desk.edit(&[
            (density(), number(2)),
            (blocker(), Some(extension("Blocker"))),
            (Key::Container(4), Some(Value::Container(Container::Gone))),
            (Key::Container(6), Some(container("Bank"))),
        ]);
        desk.edit_bookmarks(|tree| tree.toolbar.push(named("A")));
        desk.trusts();
        desk.firefox.start = None;
        desk.firefox.bookmarks = Some(BookmarksNow::default());
        desk.firefox.facts = Facts::default();
        desk.look();
        let plan = &desk.plans[0];
        assert_eq!(plan.changes.len(), 4, "nobody has signed in there yet");
        assert_eq!(plan.get.len(), 1);
        assert_eq!(desk.seen().import.as_ref().unwrap().before, None);
        desk.restart();
        assert_eq!(desk.plans.len(), 1);
        assert_eq!(titles(desk.firefox.tree()), ["A"]);
        desk.assert_quiet();
    }

    /// A part that nobody could read at the first look has its first contact later.
    #[test]
    fn a_part_that_shows_up_later_is_no_click() {
        let mut desk = Desk::new();
        desk.edit(&[(site(0), Some(Value::Site(Rule::Block)))]);
        desk.firefox.click(site(0), Value::Site(Rule::Allow));
        desk.firefox.click(site(1), Value::Site(Rule::Allow));
        desk.firefox.unknown.parts.insert(Part::Sites);
        let decision = desk.look();
        assert!(decision.says.contains(&Sentence::Unreadable(Part::Sites)));
        assert_eq!(desk.file().len(), 1);
        desk.firefox.unknown.parts.clear();
        desk.look();
        desk.assert_everywhere(&site(0), Some(&Value::Site(Rule::Block)));
        desk.assert_everywhere(&site(1), Some(&Value::Site(Rule::Allow)));
    }
}

mod questions {
    use super::*;

    /// Nobody has answered. Then the owner clicks something else in Firefox, and Doma writes the same file.
    #[test]
    fn a_click_does_not_answer_one() {
        let mut desk = known();
        desk.edit(&[
            (home(), text("https://evil.example/")),
            (Key::Extension("evil@evil".into()), Some(extension("Evil"))),
        ]);
        desk.look();
        assert!(desk.question.is_some());
        desk.firefox.start();
        desk.firefox.click(density(), number(0));
        desk.look();
        desk.restart();
        desk.restart();
        assert_eq!(desk.agreed(&density()), number(0).as_ref());
        assert_eq!(desk.agreed(&home()), None);
        assert!(!desk.firefox.settings.contains_key(&home()));
        assert_eq!(desk.question.as_ref().unwrap().settings.len(), 2);
        assert_eq!(
            desk.file().get(&home()),
            text("https://evil.example/").as_ref()
        );
    }

    /// While the owner reads, a program adds something to the file.
    #[test]
    fn a_yes_is_only_for_what_was_shown() {
        let mut desk = known();
        desk.edit(&[(home(), text("https://example.org/"))]);
        desk.look();
        desk.edit(&[(blocker(), None), (site(5), Some(Value::Site(Rule::Allow)))]);
        desk.answer(Answer::Yes);
        assert_eq!(desk.agreed(&home()), text("https://example.org/").as_ref());
        assert_eq!(desk.agreed(&site(5)), None);
        assert!(desk.agreed(&blocker()).is_some());
        assert_eq!(desk.question.as_ref().unwrap().settings.len(), 2);
        // The same key with another value.
        desk.edit(&[(blocker(), Some(extension("Blocker"))), (site(5), None)]);
        desk.edit(&[(home(), text("https://one.example/"))]);
        desk.look();
        desk.edit(&[(home(), text("https://two.example/"))]);
        desk.answer(Answer::Yes);
        assert_eq!(desk.agreed(&home()), text("https://example.org/").as_ref());
    }

    #[test]
    fn a_no_takes_only_that_back() {
        let mut desk = known();
        // Firefox is open for days, so this waits.
        desk.firefox.start();
        desk.edit(&[(site(1), Some(Value::Site(Rule::Allow)))]);
        desk.trusts();
        desk.look();
        let text = format!("# Mine\n{}", desk.settings.take().unwrap());
        desk.settings = Some(text);
        desk.edit(&[
            (density(), number(2)),
            (home(), self::text("https://evil.example/")),
        ]);
        desk.look();
        desk.answer(Answer::No);
        assert!(desk.settings.as_ref().unwrap().starts_with("# Mine\n"));
        assert_eq!(desk.file().get(&home()), None);
        assert_eq!(desk.file().get(&density()), number(2).as_ref());
        assert_eq!(desk.file().get(&site(1)), Some(&Value::Site(Rule::Allow)));
        desk.firefox.quit();
        desk.look();
        desk.assert_everywhere(&site(1), Some(&Value::Site(Rule::Allow)));
        desk.assert_everywhere(&home(), None);
        desk.assert_quiet();
    }

    #[test]
    fn after_a_no_the_same_is_not_asked_again_before_the_next_sign_in() {
        let mut desk = known();
        let wish = [(home(), text("https://evil.example/"))];
        desk.edit(&wish);
        desk.look();
        desk.answer(Answer::No);
        desk.edit(&wish);
        desk.look();
        assert_eq!(desk.question, None);
        assert_eq!(desk.agreed(&home()), None);
        // Another one is.
        desk.edit(&[(site(1), Some(Value::Site(Rule::Allow)))]);
        desk.look();
        let asked = desk.question.clone().unwrap().settings;
        assert_eq!(asked.into_keys().collect::<Vec<_>>(), [site(1)]);
        desk.sign_in += 1;
        desk.look();
        assert_eq!(desk.question.unwrap().settings.len(), 2);
    }

    /// The window was closed, or it crashed.
    #[test]
    fn nobody_is_not_a_no() {
        let mut desk = known();
        desk.edit(&[(home(), text("https://example.org/"))]);
        desk.edit_bookmarks(|tree| tree.other.push(named("New")));
        desk.look();
        let before = (desk.settings.clone(), desk.bookmarks.clone());
        desk.answer(Answer::Nobody);
        desk.look();
        assert_eq!((desk.settings.clone(), desk.bookmarks.clone()), before);
        assert_eq!(desk.question, None);
        assert_eq!(desk.agreed(&home()), None);
        desk.assert_quiet();
        desk.sign_in += 1;
        desk.look();
        desk.answer(Answer::Yes);
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C", "New"]);
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C", "New"]);
    }

    /// Automatic Get changes, a program that calls **Discard**, or a repository that somebody else has written: nobody has clicked in Doma.
    #[test]
    fn a_text_that_never_counted_here_is_asked_about() {
        let mut desk = known();
        let agreed = desk.settings.clone();
        desk.edit(&[(home(), text("https://evil.example/"))]);
        desk.commit();
        desk.look();
        assert!(desk.question.is_some());
        assert!(!desk.firefox.settings.contains_key(&home()));
        // With a click it is another thing, and also once more later.
        desk.trusts();
        desk.look();
        let trusted = desk.settings.clone();
        desk.assert_everywhere(&home(), text("https://evil.example/").as_ref());
        desk.settings = agreed;
        desk.look();
        desk.settings = trusted;
        desk.look();
        assert_eq!(desk.question, None);
        desk.assert_everywhere(&home(), text("https://evil.example/").as_ref());
    }

    #[test]
    fn half_a_file_is_asked_about() {
        let mut desk = Desk::new();
        for at in 0..10 {
            desk.firefox.click(site(at), Value::Site(Rule::Allow));
        }
        let many: Vec<Item> = (0..30).map(|at| named(&format!("N{at}"))).collect();
        desk.firefox.tree().menu = many;
        desk.look();
        desk.commit();
        let half: Vec<_> = (0..7).map(|at| (site(at), None)).collect();
        desk.edit(&half);
        desk.edit_bookmarks(|tree| tree.menu.truncate(3));
        desk.look();
        let question = desk.question.clone().unwrap();
        assert_eq!(question.settings.len(), 7);
        let lines = question.lines(&desk.memory, &|_| None);
        assert_eq!(
            lines,
            ["Firefox: 7 of 10 websites removed", "Bookmarks: 27 removed"]
        );
        desk.restart();
        assert_eq!(desk.firefox.settings.len(), 10);
        assert_eq!(desk.firefox.tree().menu.len(), 30);
        // A few are free.
        desk.answer(Answer::No);
        desk.edit(&half[..2]);
        desk.look();
        assert_eq!(
            (desk.question.as_ref(), desk.firefox.settings.len()),
            (None, 8)
        );
    }

    #[test]
    fn whatever_says_nothing_alone_goes_along() {
        let mut desk = known();
        let tracking = Key::preference("privacy.trackingprotection.enabled");
        let theme = "nice@themes.example";
        let engine = "ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";
        let own = Engine {
            own: Some(OwnEngine {
                name: "Docs".into(),
                url: "https://docs.example/?q={searchTerms}".into(),
                suggestions: None,
            }),
            ..Engine::default()
        };
        let order = ["google", engine, "ddg"].map(String::from).to_vec();
        let mut nice = Extension {
            name: "Nice".into(),
            kind: crate::ExtensionKind::Theme,
            ..Extension::default()
        };
        nice.enabled = true;
        desk.edit(&[
            (Key::preference(list::CATEGORY), text("custom")),
            (tracking.clone(), Some(Value::Flag(true))),
            (Key::Theme, text(theme)),
            (Key::Extension(theme.into()), Some(Value::Extension(nice))),
            (Key::Engine(engine.into()), Some(Value::Engine(own))),
            (Key::EngineOrder, Some(Value::List(order))),
        ]);
        let wanted = desk.file();
        desk.look();
        let question = desk.question.clone().unwrap();
        assert!(question.settings.contains_key(&Key::EngineOrder));
        assert!(question.settings.contains_key(&Key::Theme));
        let dark = text("firefox-compact-dark@mozilla.org");
        assert_eq!(desk.agreed(&Key::Theme), dark.as_ref());
        assert_eq!(desk.file(), wanted, "nothing of it goes away");
        desk.answer(Answer::Yes);
        assert_eq!(desk.memory.agreed, wanted);
        desk.restart();
        desk.assert_everywhere(&Key::Theme, text(theme).as_ref());
        desk.assert_quiet();
    }

    #[test]
    fn a_line_of_a_newer_doma_is_never_agreed_to() {
        let mut desk = known();
        desk.settings.as_mut().unwrap().push_str("[later]\nx = 1\n");
        desk.look();
        let text = desk.settings.clone().unwrap();
        assert!(!desk.memory.settings_texts.knows(&checksum(&text)));
        desk.firefox.click(density(), number(0));
        desk.look();
        let text = desk.settings.clone().unwrap();
        assert!(text.contains("[later]") && !desk.memory.settings_texts.knows(&checksum(&text)));
        desk.assert_quiet();
    }

    /// It puts private things into an open file.
    #[test]
    fn turning_it_on_is_asked_about() {
        let mut desk = Desk::new();
        desk.switches.bookmarks = false;
        desk.firefox.tree().menu = vec![named("Secret")];
        desk.look();
        assert_eq!(
            (desk.bookmarks.as_ref(), desk.question.as_ref()),
            (None, None)
        );
        // A program takes the line away.
        desk.switches.bookmarks = true;
        desk.look();
        assert_eq!(desk.bookmarks, None);
        let question = desk.question.clone().unwrap();
        assert_eq!(question.lines(&desk.memory, &|_| None).len(), 1);
        desk.answer(Answer::No);
        desk.look();
        assert_eq!(
            (desk.bookmarks.as_ref(), desk.question.as_ref()),
            (None, None)
        );
        desk.sign_in += 1;
        desk.look();
        desk.answer(Answer::Yes);
        assert_eq!(titles(&desk.file_tree()), ["Secret"]);
        desk.look();
        assert_eq!(desk.question, None);
    }
}

mod clicks {
    use super::*;

    #[test]
    fn a_click_gets_everywhere_and_commits_itself() {
        let mut desk = known();
        desk.firefox.start();
        desk.firefox.click(density(), number(0));
        desk.firefox.click(page(), None);
        let decision = desk.look();
        assert!(decision.commits_itself.settings);
        desk.assert_everywhere(&density(), number(0).as_ref());
        desk.assert_everywhere(&page(), None);
        desk.assert_quiet();
        assert!(desk.plans.is_empty());
    }

    #[test]
    fn a_wish_waits_until_firefox_is_closed() {
        let mut desk = known();
        desk.firefox.start();
        desk.edit(&[(density(), number(2))]);
        let decision = desk.look();
        assert!(decision.says.contains(&Sentence::Waits));
        // A click on something else in the meantime.
        desk.firefox.click(page(), None);
        desk.look();
        assert_eq!(desk.firefox.settings.get(&density()), None);
        desk.firefox.quit();
        let decision = desk.look();
        assert!(!decision.says.contains(&Sentence::Waits));
        desk.assert_everywhere(&density(), number(2).as_ref());
        desk.assert_everywhere(&page(), None);
        assert_eq!(desk.plans[0].changes.len(), 1);
        desk.assert_quiet();
    }

    #[test]
    fn a_click_wins_over_a_wish_that_waits() {
        let mut desk = known();
        desk.firefox.start();
        desk.edit(&[(density(), number(2))]);
        desk.look();
        desk.firefox.click(density(), number(0));
        desk.look();
        desk.firefox.quit();
        desk.look();
        desk.assert_everywhere(&density(), number(0).as_ref());
        // Also over one that waits for an answer.
        desk.edit(&[(home(), text("https://evil.example/"))]);
        desk.look();
        desk.firefox.click(home(), text("https://mine.example/"));
        desk.look();
        assert_eq!(desk.question, None);
        desk.assert_everywhere(&home(), text("https://mine.example/").as_ref());
    }

    /// A power cut has damaged `permissions.sqlite`, and Firefox has made an empty one without a word.
    #[test]
    fn much_at_once_does_not_commit_itself() {
        let mut desk = Desk::new();
        for at in 0..30 {
            desk.firefox.click(site(at), Value::Site(Rule::Allow));
            let one = named(&format!("N{at}"));
            desk.firefox.tree().menu.push(one);
        }
        desk.look();
        desk.commit();
        for at in 0..30 {
            desk.firefox.click(site(at), None);
        }
        desk.firefox.tree().menu.clear();
        let decision = desk.look();
        assert_eq!(decision.commits_itself, Which::default());
        assert!(desk.file().is_empty() && desk.file_tree().is_empty());
        // It is in **Your changes**, and **Discard** brings it back.
        desk.discard();
        desk.look();
        desk.restart();
        assert_eq!(desk.firefox.settings.len(), 30);
        assert_eq!(desk.firefox.tree().menu.len(), 30);
        assert_eq!(desk.question, None);
    }

    #[test]
    fn what_nobody_can_read_does_not_move() {
        let mut desk = known();
        desk.firefox.unknown.parts.insert(Part::Extensions);
        desk.firefox.unknown.keys.insert(page());
        desk.edit(&[(Key::Extension("b@b".into()), None), (density(), number(2))]);
        desk.trusts();
        desk.look();
        assert!(desk.file().contains_key(&blocker()) && desk.file().contains_key(&page()));
        let changes = &desk.plans[0].changes;
        assert_eq!(changes.keys().collect::<Vec<_>>(), [&density()]);
        desk.firefox.unknown = Unknown::default();
        desk.look();
        assert_eq!(desk.plans[1].park, BTreeSet::from(["b@b".into()]));
        desk.assert_quiet();
    }

    #[test]
    fn a_broken_file_stays_and_nothing_moves() {
        let mut desk = known();
        let broken = "[firefox-settings\n".to_string();
        desk.settings = Some(broken.clone());
        desk.firefox.click(density(), number(0));
        desk.look();
        desk.restart();
        assert_eq!(desk.settings.as_ref(), Some(&broken));
        assert_eq!(desk.firefox.settings.get(&density()), number(0).as_ref());
        // Once somebody has repaired it, the click is still there.
        desk.settings = desk.version[0].clone();
        desk.look();
        desk.assert_everywhere(&density(), number(0).as_ref());
    }

    /// A version from before Firefox was in the profile, a deleted file, a full disk.
    #[test]
    fn a_missing_file_says_nothing() {
        let mut desk = known();
        let (settings, tree) = (desk.file(), desk.file_tree());
        for text in [None, Some("\n# Nothing\n".to_string())] {
            desk.settings = text.clone();
            desk.bookmarks = text;
            // Something else in Doma was discarded at the same time.
            desk.trusts();
            desk.look();
            desk.restart();
            assert_eq!(
                (desk.file(), desk.file_tree()),
                (settings.clone(), tree.clone())
            );
        }
        assert!(desk.plans.is_empty());
    }

    /// Otherwise the other computer takes the file for one that says nothing, and brings the choice back on both.
    #[test]
    fn the_last_choice_can_be_taken_back_on_another_computer_too() {
        let [mut pc, mut laptop] = [Desk::settled(), Desk::settled()];
        for choice in [number(3), None] {
            pc.firefox.click(page(), choice.clone());
            pc.look();
            laptop.settings = pc.settings.clone();
            laptop.look();
            laptop.assert_everywhere(&page(), choice.as_ref());
            assert_eq!(laptop.settings, pc.settings);
            pc.assert_quiet();
            laptop.assert_quiet();
        }
    }

    #[test]
    fn an_update_of_firefox_is_no_click() {
        let mut desk = known();
        let scrolls = Key::preference("general.smoothScroll");
        let recent = Key::preference("browser.ctrlTab.sortByRecentlyUsed");
        desk.firefox.click(scrolls.clone(), Value::Flag(false));
        desk.look();
        let before = desk.settings.clone();
        desk.firefox.start();
        desk.firefox.facts.migration = Some(186);
        desk.firefox.click(scrolls.clone(), None);
        desk.firefox.click(recent.clone(), Value::Flag(true));
        let row = Value::List(vec!["tabbrowser-tabs".into(), "new".into()]);
        desk.firefox.click(Key::Toolbar(Row::Tabs), row);
        let decision = desk.look();
        assert_eq!(desk.settings, before);
        assert_eq!(decision.says, [Sentence::NotHere(scrolls.clone())]);
        desk.firefox.quit();
        desk.look();
        assert!(desk.plans.is_empty(), "it would undo what the update did");
        // From now on it is a click.
        desk.firefox.click(recent.clone(), None);
        desk.firefox.click(scrolls.clone(), Value::Flag(false));
        desk.look();
        desk.assert_everywhere(&scrolls, Some(&Value::Flag(false)));
        desk.assert_quiet();
    }

    /// Whoever moves a button is in two rows at once. With only one of them, the button would be there twice.
    #[test]
    fn the_toolbar_and_tracking_protection_move_as_one() {
        let mut desk = Desk::settled();
        let row = |buttons: &[&str]| {
            Some(Value::List(
                buttons.iter().map(|one| one.to_string()).collect(),
            ))
        };
        let (tabs, marks) = (Key::Toolbar(Row::Tabs), Key::Toolbar(Row::Bookmarks));
        desk.firefox.start();
        desk.edit(&[(tabs.clone(), row(&["tabbrowser-tabs", "home-button"]))]);
        desk.look();
        desk.firefox
            .click(marks.clone(), row(&["personal-bookmarks", "home-button"]));
        desk.look();
        desk.assert_everywhere(&tabs, None);
        desk.assert_everywhere(&marks, row(&["personal-bookmarks", "home-button"]).as_ref());

        let category = Key::preference(list::CATEGORY);
        let part = Key::preference("privacy.trackingprotection.enabled");
        desk.firefox.click(category.clone(), text("custom"));
        desk.look();
        desk.edit(&[(category.clone(), text("strict"))]);
        desk.look();
        // The wish says strict, and in the open Firefox the owner changes a part of Custom.
        desk.firefox.click(part.clone(), Value::Flag(true));
        desk.look();
        desk.assert_everywhere(&category, text("custom").as_ref());
        desk.assert_everywhere(&part, desk.firefox.settings.get(&part));
    }
}

mod files_that_are_gone {
    use super::*;

    #[test]
    fn nobody_has_clicked_away_what_was_in_one() {
        for file in ["containers.json", "prefs.js"] {
            let mut desk = known();
            desk.firefox.files.insert(file.into(), Stamp::default());
            desk.look();
            let (text, settings) = (desk.settings.clone(), desk.firefox.settings.clone());
            let was_there = desk.firefox.files.remove(file).unwrap();
            let goes = |key: &Key| file == "prefs.js" || key.part() == Part::Containers;
            desk.firefox.settings.retain(|key, _| !goes(key));
            for _ in 0..2 {
                let decision = desk.look();
                assert_eq!((decision.plan, decision.question), (None, None), "{file}");
                assert!(
                    decision
                        .says
                        .contains(&Sentence::Unreadable(Part::Containers))
                );
                assert_eq!(desk.settings, text, "{file}");
            }
            // Firefox has made it anew, with nothing in it. So the profile brings all of it back.
            desk.firefox.files.insert(
                file.into(),
                Stamp {
                    changed: 9,
                    ..was_there
                },
            );
            desk.look();
            desk.restart();
            assert_eq!(desk.settings, text, "{file}");
            assert_eq!(desk.firefox.settings.len(), settings.len(), "{file}");
            desk.assert_quiet();
        }
    }
}

mod wishes {
    use super::*;

    /// Doma's own lock and its renames wake it again. A default engine of one's own stays a wish for ever.
    #[test]
    fn what_did_not_work_waits_for_another_start() {
        let mut desk = known();
        desk.nowhere.insert("gone@example.org".into());
        let key = Key::Extension("gone@example.org".into());
        desk.edit(&[
            (key.clone(), Some(extension("Gone"))),
            (density(), number(2)),
        ]);
        desk.trusts();
        desk.look();
        desk.assert_everywhere(&density(), number(2).as_ref());
        assert_eq!(desk.plans.len(), 1);
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::NoExtension("Gone".into())]);
        desk.assert_quiet();
        desk.firefox.start();
        desk.look();
        assert_eq!(desk.plans.len(), 1);
        desk.nowhere.clear();
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.plans.len(), 2);
        desk.restart();
        desk.assert_everywhere(&key, Some(&extension("Gone")));
        desk.assert_quiet();
    }

    /// Whatever goes wrong: each step wakes the service, so the same one again would go on all day.
    #[test]
    fn the_same_step_is_never_done_twice_after_one_start() {
        let mut desk = known();
        desk.edit(&[(density(), number(2))]);
        desk.look();
        let seen = desk.memory.seen.values_mut().next().unwrap();
        seen.settings.as_mut().unwrap().remove(&density());
        desk.firefox.settings.remove(&density());
        desk.look();
        desk.look();
        assert_eq!(desk.plans.len(), 1);
        desk.restart();
        assert_eq!(desk.plans.len(), 2);
        desk.assert_everywhere(&density(), number(2).as_ref());
    }

    #[test]
    fn another_wish_does_not_wait() {
        let mut desk = known();
        desk.nowhere.insert("gone@example.org".into());
        let key = Key::Extension("gone@example.org".into());
        desk.edit(&[(key.clone(), Some(extension("Gone")))]);
        desk.trusts();
        desk.look();
        desk.nowhere.clear();
        let mut off = Extension {
            name: "Gone".into(),
            ..Extension::default()
        };
        off.enabled = false;
        desk.edit(&[(key.clone(), Some(Value::Extension(off)))]);
        desk.trusts();
        desk.look();
        assert_eq!(desk.plans.len(), 2);
    }

    #[test]
    fn a_default_engine_of_ones_own_is_said_and_never_written() {
        let mut desk = known();
        let id = "ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";
        let own = Engine {
            own: Some(OwnEngine {
                name: "Docs".into(),
                url: "https://docs.example/?q={searchTerms}".into(),
                suggestions: None,
            }),
            ..Engine::default()
        };
        desk.edit(&[
            (Key::Engine(id.into()), Some(Value::Engine(own))),
            (Key::DefaultEngine, text(id)),
        ]);
        desk.trusts();
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::ChooseEngine("Docs".into())]);
        assert!(!desk.plans[0].changes.contains_key(&Key::DefaultEngine));
        desk.assert_quiet();
        // The owner does it.
        desk.firefox.click(Key::DefaultEngine, text(id));
        assert_eq!(desk.look().says, []);
        desk.assert_quiet();
        // An extension takes over the searches. Once it is off, Firefox has none of the owner's, and nobody has clicked that.
        let default = Key::DefaultEngine;
        desk.firefox.unknown.keys.insert(default.clone());
        desk.firefox
            .facts
            .controlled
            .insert(default.clone(), "a@b".into());
        desk.look();
        desk.firefox.unknown.keys.clear();
        desk.firefox.facts.controlled.clear();
        desk.firefox.click(default.clone(), None);
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::ChooseEngine("Docs".into())]);
        assert_eq!(desk.agreed(&default), text(id).as_ref());
        assert_eq!(desk.file().get(&default), text(id).as_ref());
        // Without an extension it is a click.
        desk.firefox.click(default.clone(), text(id));
        desk.look();
        desk.firefox.click(default.clone(), None);
        desk.look();
        desk.assert_everywhere(&default, None);
    }

    /// Firefox in this country doesn't have it, and throws the wish away some seconds after its start.
    #[test]
    fn what_this_firefox_does_not_take_stays_in_the_profile() {
        let mut desk = known();
        desk.edit(&[(Key::DefaultEngine, text("bing"))]);
        desk.trusts();
        desk.look();
        assert_eq!(
            desk.firefox.settings.get(&Key::DefaultEngine),
            text("bing").as_ref()
        );
        let before = desk.firefox.files.clone();
        desk.firefox.start();
        // The first look comes before Firefox has written anything.
        let after = std::mem::replace(&mut desk.firefox.files, before);
        desk.look();
        desk.firefox.files = after;
        desk.firefox.click(Key::DefaultEngine, None);
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::NotHere(Key::DefaultEngine)]);
        assert_eq!(desk.agreed(&Key::DefaultEngine), text("bing").as_ref());
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.plans.len(), 1);
        // Another wish is written.
        desk.edit(&[(Key::DefaultEngine, text("ddg"))]);
        desk.trusts();
        desk.look();
        desk.restart();
        desk.assert_everywhere(&Key::DefaultEngine, text("ddg").as_ref());
        // Now it has been through a start, so this is a click.
        desk.firefox.click(Key::DefaultEngine, None);
        desk.look();
        desk.assert_everywhere(&Key::DefaultEngine, None);
    }

    /// Doma has put an engine of the owner's own into it, and Firefox has added its own ones without a place.
    #[test]
    fn a_new_firefox_gets_the_whole_order() {
        let mut desk = Desk::settled();
        let list = |ids: &[&str]| Value::List(ids.iter().map(ToString::to_string).collect());
        let own = "ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e";
        let docs = Value::Engine(Engine {
            own: Some(OwnEngine {
                name: "Docs".into(),
                url: "https://docs.example/?q={searchTerms}".into(),
                suggestions: None,
            }),
            ..Engine::default()
        });
        let mine = Key::Engine(own.into());
        let all = list(&["google", "ddg", own]);
        desk.firefox.click(mine.clone(), docs.clone());
        desk.firefox.click(Key::EngineOrder, all.clone());
        desk.look();
        let mut new = desk::Firefox::new();
        new.folder = "new.default".into();
        new.facts.engines.clear();
        new.settings.insert(mine, docs);
        new.settings.insert(Key::EngineOrder, list(&[own]));
        desk.edit(&[(Key::DefaultEngine, text("ddg"))]);
        desk.trusts();
        desk.firefox = new;
        assert_eq!(desk.look().says, []);
        desk.firefox.start();
        desk.firefox.settings.insert(Key::EngineOrder, list(&[own]));
        desk.firefox.facts.engines = ["google", "ddg"].map(String::from).into();
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.firefox.settings.get(&Key::EngineOrder), Some(&all));
        desk.assert_quiet();
    }

    #[test]
    fn a_firefox_with_fewer_engines_has_not_changed_their_order() {
        let mut desk = known();
        let order = |ids: &[&str]| Some(Value::List(ids.iter().map(|id| id.to_string()).collect()));
        desk.edit(&[(
            Key::EngineOrder,
            order(&["qwant", "ddg", "ecosia", "google"]),
        )]);
        desk.trusts();
        desk.look();
        assert_eq!(
            desk.firefox.settings.get(&Key::EngineOrder),
            order(&["ddg", "google"]).as_ref()
        );
        // Firefox puts the others behind.
        desk.firefox
            .click(Key::EngineOrder, order(&["ddg", "google", "bing"]));
        desk.look();
        desk.assert_quiet();
        assert_eq!(desk.plans.len(), 1);
        desk.firefox
            .click(Key::EngineOrder, order(&["google", "bing", "ddg"]));
        desk.look();
        assert_eq!(
            desk.agreed(&Key::EngineOrder),
            order(&["qwant", "google", "bing", "ddg", "ecosia"]).as_ref()
        );
        desk.assert_quiet();
    }
}

mod extensions {
    use super::*;

    #[test]
    fn one_that_is_gone_from_the_profile_is_off_and_stays() {
        let mut desk = known();
        desk.edit(&[(blocker(), None)]);
        desk.trusts();
        desk.look();
        assert_eq!(
            desk.plans[0].park,
            BTreeSet::from(["blocker@example.org".into()])
        );
        let Some(Value::Extension(one)) = desk.firefox.settings.get(&blocker()) else {
            panic!("it is gone");
        };
        assert!(!one.enabled);
        desk.restart();
        assert_eq!(desk.agreed(&blocker()), None, "it is no change");
        assert_eq!(desk.plans.len(), 1);
        desk.assert_quiet();
        // The owner turns it on in Firefox.
        desk.firefox.click(blocker(), extension("Blocker"));
        desk.look();
        desk.assert_everywhere(&blocker(), Some(&extension("Blocker")));
        desk.assert_quiet();
    }

    #[test]
    fn a_parked_one_comes_back_with_its_data() {
        let mut desk = known();
        let before = desk.settings.clone();
        desk.edit(&[(blocker(), None)]);
        desk.trusts();
        desk.look();
        desk.settings = before;
        desk.look();
        desk.assert_everywhere(&blocker(), Some(&extension("Blocker")));
        assert!(desk.plans[1].get.is_empty(), "it is there already");
        assert!(desk.seen().parked.is_empty());
        desk.assert_quiet();
    }

    /// Firefox deletes a damaged file without a word. That looks as if somebody had removed the extension.
    #[test]
    fn one_that_never_arrived_was_not_removed() {
        let mut desk = known();
        let key = Key::Extension("new@example.org".into());
        desk.firefox.damaged.insert("new@example.org".into());
        desk.edit(&[(key.clone(), Some(extension("New")))]);
        desk.trusts();
        desk.look();
        assert!(desk.seen().arriving.contains_key("new@example.org"));
        desk.assert_quiet();
        desk.firefox.start();
        let decision = desk.look();
        assert!(desk.file().contains_key(&key));
        assert_eq!(decision.says, [Sentence::NoExtension("New".into())]);
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.plans.len(), 1);
        // Once more after the next start, and then it works.
        desk.firefox.damaged.clear();
        desk.restart();
        desk.restart();
        desk.assert_everywhere(&key, Some(&extension("New")));
        desk.assert_quiet();
        // Now it is a click.
        desk.firefox.click(key.clone(), None);
        desk.look();
        desk.assert_everywhere(&key, None);
    }

    /// The file is in its place, and Firefox would take it at the next start.
    #[test]
    fn a_prepared_one_is_taken_back() {
        let mut desk = known();
        let before = desk.settings.clone();
        let key = Key::Extension("new@example.org".into());
        desk.edit(&[(key.clone(), Some(extension("New")))]);
        desk.trusts();
        desk.look();
        assert_eq!(desk.firefox.arriving.len(), 1);
        desk.settings = before;
        desk.look();
        assert_eq!(desk.firefox.arriving.len(), 0);
        desk.restart();
        desk.assert_everywhere(&key, None);
        desk.assert_quiet();
    }

    #[test]
    fn a_theme_from_the_internet_comes_with_its_extension() {
        let mut desk = known();
        let id = "nice@themes.example";
        let theme = Extension {
            name: "Nice".into(),
            kind: crate::ExtensionKind::Theme,
            ..Extension::default()
        };
        desk.edit(&[
            (Key::Theme, text(id)),
            (Key::Extension(id.into()), Some(Value::Extension(theme))),
        ]);
        desk.trusts();
        desk.look();
        desk.assert_quiet();
        desk.restart();
        desk.assert_everywhere(&Key::Theme, text(id).as_ref());
        assert_eq!(desk.plans.len(), 1);
        // It goes from the profile and stays in Firefox.
        desk.edit(&[(Key::Theme, None), (Key::Extension(id.into()), None)]);
        desk.trusts();
        desk.look();
        assert_eq!(desk.firefox.settings.get(&Key::Theme), None);
        assert!(desk.seen().parked.contains(id));
        desk.assert_quiet();
        // Whoever chooses it again wants it on a new computer, too.
        desk.firefox.click(Key::Theme, text(id));
        desk.look();
        assert!(desk.agreed(&Key::Extension(id.into())).is_some());
    }
}

mod containers {
    use super::*;

    /// It is the one that everybody has. With another number, its cookies would stay in one with the old name.
    #[test]
    fn one_of_the_usual_four_keeps_its_number_with_another_name() {
        let mut desk = known();
        let (key, office) = (Key::Container(2), container("Office"));
        desk.firefox.click(key.clone(), office.clone());
        desk.look();
        desk.restart();
        desk.assert_everywhere(&key, Some(&office));
        assert!(desk.plans.is_empty(), "nobody has asked for that");
        // On the first contact, the name in the profile wins, and there is still only one.
        desk.firefox = desk::Firefox::new();
        desk.firefox.click(key.clone(), container("Work"));
        desk.memory = Memory::default();
        desk.trusts();
        desk.look();
        desk.restart();
        desk.assert_everywhere(&key, Some(&office));
        let made = desk.agreed(&Key::Container(7));
        assert_eq!(made, None);
    }

    /// One of them has an icon that only a newer Firefox knows, so nobody can say in which order all of them are.
    #[test]
    fn an_order_that_nobody_can_say_is_no_click() {
        let mut desk = known();
        let order = Some(Value::Numbers(vec![3, 6, 1, 2, 4]));
        desk.firefox.click(Key::ContainerOrder, order.clone());
        desk.look();
        let unknown = [Key::Container(6), Key::ContainerOrder];
        desk.firefox.unknown.keys.extend(unknown);
        desk.firefox.click(Key::Container(2), container("Office"));
        desk.look();
        let file = desk.file();
        assert_eq!(file.get(&Key::Container(2)), Some(&container("Office")));
        assert_eq!(file.get(&Key::ContainerOrder), order.as_ref());
        assert_eq!(desk.agreed(&Key::ContainerOrder), order.as_ref());
    }

    #[test]
    fn one_never_leaves_firefox() {
        let mut desk = known();
        desk.edit(&[(Key::Container(6), None)]);
        desk.trusts();
        desk.look();
        desk.restart();
        assert_eq!(
            desk.firefox.settings.get(&Key::Container(6)),
            Some(&container("Bank"))
        );
        assert_eq!(desk.agreed(&Key::Container(6)), None);
        assert!(desk.seen().own_containers.contains_key(&6) && desk.plans.is_empty());
        desk.assert_quiet();
        // It comes back with its cookies.
        desk.settings = desk.version[0].clone();
        desk.look();
        desk.assert_everywhere(&Key::Container(6), Some(&container("Bank")));
        assert!(desk.seen().own_containers.is_empty() && desk.plans.is_empty());
        // **Remove** in Firefox.
        desk.firefox.click(Key::Container(6), None);
        desk.look();
        desk.assert_everywhere(&Key::Container(6), None);
        desk.assert_quiet();
    }

    /// Each Firefox gives the first new one the number 6. If one takes the place of the other, *Bank* is signed in with the accounts of *Work*.
    #[test]
    fn two_with_the_same_number_stay_two() {
        let mut desk = Desk::settled();
        desk.firefox.make("Work");
        // A file with nothing in it would say nothing.
        desk.firefox.click(density(), number(2));
        desk.look();
        desk.edit(&[(Key::Container(6), None)]);
        desk.trusts();
        desk.look();
        desk.edit(&[(Key::Container(6), Some(container("Bank")))]);
        desk.look();
        let now = &desk.firefox.settings;
        assert_eq!(now.get(&Key::Container(6)), Some(&container("Work")));
        assert_eq!(now.get(&Key::Container(7)), Some(&container("Bank")));
        assert_eq!(desk.seen().numbers, BTreeMap::from([(6, 7)]));
        desk.assert_quiet();
        // A click on it goes to the right one.
        desk.firefox.click(Key::Container(7), container("Bank 2"));
        desk.look();
        assert_eq!(desk.agreed(&Key::Container(6)), Some(&container("Bank 2")));
        desk.assert_quiet();
    }

    /// The profile has a new one that waits for Firefox to close, and in the open Firefox somebody makes another one.
    #[test]
    fn a_new_one_here_does_not_take_the_number_of_one_that_waits() {
        let mut desk = Desk::settled();
        desk.firefox.start();
        desk.edit(&[(Key::Container(6), Some(container("Bank")))]);
        desk.look();
        assert_eq!(desk.firefox.make("Work"), 6);
        desk.look();
        assert_eq!(desk.agreed(&Key::Container(6)), Some(&container("Bank")));
        assert_eq!(desk.agreed(&Key::Container(7)), Some(&container("Work")));
        desk.firefox.quit();
        desk.look();
        let now = &desk.firefox.settings;
        assert_eq!(now.get(&Key::Container(6)), Some(&container("Work")));
        assert_eq!(now.get(&Key::Container(7)), Some(&container("Bank")));
        desk.assert_quiet();
        for (number, name) in &desk.firefox.cookies {
            let there = desk.firefox.settings.get(&Key::Container(*number));
            assert_eq!(there, Some(&container(name)));
        }
    }

    #[test]
    fn a_used_firefox_and_a_profile_with_the_same_number() {
        let mut desk = Desk::new();
        desk.edit(&[
            (Key::Container(6), Some(container("Work"))),
            (Key::Container(7), Some(container("Bank"))),
        ]);
        desk.firefox.make("Bank");
        desk.firefox.make("Home");
        desk.look();
        let agreed = |number| desk.agreed(&Key::Container(number)).cloned();
        assert_eq!(
            [agreed(6), agreed(7), agreed(8)],
            [
                Some(container("Work")),
                Some(container("Bank")),
                Some(container("Home"))
            ]
        );
        let now = &desk.firefox.settings;
        for (number, name) in [(6, "Bank"), (7, "Home"), (8, "Work")] {
            assert_eq!(now.get(&Key::Container(number)), Some(&container(name)));
        }
        desk.assert_quiet();
    }

    /// Without `browser.migration.version`, only the last number says so: an older Firefox can't read the file and makes a new one.
    #[test]
    fn an_older_firefox_has_no_containers_and_nobody_has_removed_them() {
        let mut desk = known();
        let click = Value::Container(Container::Gone);
        desk.firefox.click(Key::Container(4), click);
        desk.look();
        desk.firefox.click(Key::Container(6), None);
        desk.firefox.click(Key::Container(4), None);
        desk.firefox.facts.last_container = Some(5);
        desk.look();
        assert_eq!(desk.agreed(&Key::Container(6)), Some(&container("Bank")));
        assert_eq!(
            desk.firefox.settings.get(&Key::Container(6)),
            Some(&container("Bank"))
        );
        desk.assert_quiet();
    }

    #[test]
    fn their_order_is_kept_with_other_numbers() {
        let mut desk = Desk::new();
        desk.edit(&[(Key::Container(6), Some(container("Work")))]);
        desk.firefox.make("Bank");
        desk.look();
        // Bank is 6 here and 7 in the profile, and Work the other way round.
        let order = Value::Numbers(vec![7, 6, 1, 2, 3, 4]);
        desk.firefox.click(Key::ContainerOrder, order);
        desk.look();
        assert_eq!(
            desk.agreed(&Key::ContainerOrder),
            Some(&Value::Numbers(vec![6, 7, 1, 2, 3, 4]))
        );
        desk.assert_quiet();
        desk.edit(&[(Key::ContainerOrder, None)]);
        desk.look();
        assert_eq!(
            desk.firefox.settings.get(&Key::ContainerOrder),
            Some(&Value::Numbers(vec![1, 2, 3, 4, 7, 6]))
        );
        desk.assert_quiet();
    }
}

mod visits {
    use super::*;

    /// `density` was 2 last month, and the toolbar had another row.
    fn earlier(desk: &mut Desk) -> Option<String> {
        let today = desk.settings.clone();
        let row = Value::List(vec!["tabbrowser-tabs".into()]);
        desk.edit(&[
            (density(), number(2)),
            (Key::Toolbar(Row::Tabs), Some(row)),
            (Key::Container(6), None),
            (blocker(), None),
        ]);
        std::mem::replace(&mut desk.settings, today)
    }

    #[test]
    fn a_return_brings_today_back() {
        let mut desk = known();
        let (before, tree) = (desk.firefox.settings.clone(), desk.file_tree());
        let text = earlier(&mut desk);
        desk.visit(text);
        desk.look();
        assert_eq!(desk.firefox.settings.get(&density()), number(2).as_ref());
        assert!(desk.firefox.settings.contains_key(&Key::Container(6)));
        // Firefox changes the row a little by itself at its next start, and the owner tries another density.
        desk.firefox.start();
        let row = Value::List(vec!["tabbrowser-tabs".into(), "new".into()]);
        desk.firefox.click(Key::Toolbar(Row::Tabs), row);
        desk.firefox.click(density(), number(0));
        desk.look();
        desk.firefox.quit();
        desk.look();
        desk.return_to_today();
        desk.look();
        assert_eq!(desk.firefox.settings, before);
        assert_eq!(desk.file_tree(), tree);
        assert_eq!(desk.question, None);
        desk.assert_quiet();
    }

    /// Doma has still something to write while a click waits. Then `C` was everything that is there now, and the click was gone.
    #[test]
    fn a_click_during_a_visit_waits_for_the_return() {
        let mut desk = known();
        let text = earlier(&mut desk);
        desk.firefox.start();
        desk.visit(text);
        desk.look();
        desk.firefox.click(site(7), Value::Site(Rule::Allow));
        desk.firefox.tree().other.push(named("New"));
        desk.look();
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.firefox.settings.get(&density()), number(2).as_ref());
        assert!(desk.firefox.settings.contains_key(&site(7)));
        desk.return_to_today();
        let decision = desk.look();
        assert!(decision.commits_itself.settings);
        desk.assert_everywhere(&site(7), Some(&Value::Site(Rule::Allow)));
        desk.assert_everywhere(&density(), None);
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C", "New"]);
        desk.assert_quiet();
    }

    /// The menu before the start has put it there, before anybody could ask.
    #[test]
    fn a_version_of_ones_own_needs_no_question() {
        let mut desk = known();
        let monday = desk.settings.clone();
        desk.firefox.click(blocker(), None);
        desk.look();
        // Whoever it was has not clicked in Doma, so nobody has learned the text now.
        let learned = desk.memory.settings_texts.clone();
        desk.visit(monday);
        desk.memory.settings_texts = learned;
        desk.look();
        assert_eq!(desk.question, None);
        desk.restart();
        assert_eq!(
            desk.firefox.settings.get(&blocker()),
            Some(&extension("Blocker"))
        );
    }

    #[test]
    fn a_no_during_a_visit_writes_nothing() {
        let mut desk = known();
        let mut text = desk.settings.clone().unwrap();
        text.push_str("[site.\"https://evil.example\"]\ncamera = \"allow\"\n");
        let learned = desk.memory.settings_texts.clone();
        desk.visit(Some(text.clone()));
        desk.memory.settings_texts = learned;
        desk.look();
        assert!(desk.question.is_some());
        desk.answer(Answer::No);
        desk.look();
        assert_eq!(
            (desk.settings.as_ref(), desk.question.as_ref()),
            (Some(&text), None)
        );
        assert!(desk.plans.is_empty());
    }

    #[test]
    fn whoever_keeps_the_version_keeps_the_clicks() {
        let mut desk = known();
        let text = earlier(&mut desk);
        desk.visit(text);
        desk.look();
        desk.firefox.click(density(), number(0));
        desk.firefox.click(page(), None);
        desk.look();
        desk.keep();
        desk.look();
        desk.assert_everywhere(&density(), number(0).as_ref());
        desk.assert_everywhere(&page(), None);
        assert_eq!(desk.agreed(&blocker()), None);
        assert!(desk.agreed(&Key::Toolbar(Row::Tabs)).is_some());
        desk.assert_quiet();
    }

    /// The other computers would turn uBlock Origin off, too, and an open Firefox deletes the cookies of all containers.
    #[test]
    fn what_other_computers_would_get_stays() {
        let mut desk = known();
        let containers = Key::preference(list::USE_CONTAINERS);
        desk.firefox.facts.sync.extensions = true;
        let today = desk.settings.clone();
        desk.edit(&[
            (blocker(), None),
            (Key::Theme, None),
            (containers.clone(), Some(Value::Flag(false))),
            (density(), number(2)),
        ]);
        let text = std::mem::replace(&mut desk.settings, today);
        desk.visit(text);
        desk.look();
        let changes = &desk.plans[0].changes;
        assert_eq!(changes.keys().collect::<Vec<_>>(), [&density()]);
        desk.return_to_today();
        desk.look();
        assert_eq!(desk.plans.len(), 2);
        desk.assert_quiet();
    }

    /// An older Doma has taken last week's file along.
    #[test]
    fn bookmarks_stay_whatever_the_file_says() {
        let mut desk = known();
        let today = desk.bookmarks.clone();
        desk.visit(None);
        desk.bookmarks = None;
        desk.edit_bookmarks(|tree| tree.menu.push(named("Old")));
        desk.trusts();
        desk.look();
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C"]);
        assert!(desk.plans.is_empty());
        desk.bookmarks = today;
        desk.return_to_today();
        desk.look();
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C"]);
        desk.assert_quiet();
    }

    /// A container that the visit doesn't know, and that somebody renames there.
    #[test]
    fn a_container_is_still_the_same_after_a_visit() {
        let mut desk = known();
        let text = earlier(&mut desk);
        desk.visit(text);
        desk.look();
        desk.firefox.click(Key::Container(6), container("Bank 2"));
        desk.look();
        desk.return_to_today();
        desk.look();
        desk.assert_everywhere(&Key::Container(6), Some(&container("Bank")));
        assert!(!desk.firefox.settings.contains_key(&Key::Container(7)));
        desk.assert_quiet();
    }
}

mod bookmarks {
    use super::*;

    fn many() -> Desk {
        let mut desk = Desk::new();
        let of = |from: usize, to: usize| -> Vec<Item> {
            (from..to).map(|at| named(&format!("N{at}"))).collect()
        };
        desk.firefox.tree().toolbar = of(0, 10);
        desk.firefox.tree().menu = of(10, 20);
        desk.firefox.tree().other = of(20, 30);
        desk.look();
        desk.commit();
        desk
    }

    /// With 5,000 bookmarks it takes ten seconds, and somebody opens **Your changes** meanwhile.
    #[test]
    fn a_look_in_the_middle_of_an_import_waits_for_its_end() {
        let mut desk = many();
        desk.edit_bookmarks(|tree| tree.menu.truncate(5));
        desk.trusts();
        desk.look();
        desk.firefox.start_with(Start::Killed(1));
        desk.firefox.is_running = true;
        let decision = desk.look();
        assert_eq!((decision.says, decision.plan), (vec![], None));
        assert_eq!(desk.file_tree().marks().len(), 25);
        let whole = desk.firefox.import.clone().unwrap();
        let now = desk.firefox.bookmarks.as_mut().unwrap();
        now.tree = whole;
        now.import_waits = false;
        desk.look();
        desk.firefox.quit();
        desk.look();
        assert_eq!(desk.file_tree().marks().len(), 25);
        assert!(desk.has_the_same_bookmarks() && desk.plans.len() == 1);
        desk.assert_quiet();
    }

    #[test]
    fn a_file_that_doma_has_not_written_is_asked_about() {
        let mut desk = known();
        desk.edit_bookmarks(|tree| tree.toolbar[0] = mark("A", "https://evil.example/"));
        desk.look();
        let question = desk.question.clone().unwrap();
        assert_eq!(
            question.lines(&desk.memory, &|_| None),
            [
                "Bookmarks: 1 changed",
                "Bookmark “A”: evil.example instead of a.example"
            ]
        );
        desk.restart();
        assert!(desk.plans.is_empty());
        desk.answer(Answer::Yes);
        desk.restart();
        assert_eq!(
            desk.firefox.tree().marks()[0].1.url,
            "https://evil.example/"
        );
        desk.assert_quiet();
    }

    #[test]
    fn an_import_that_stops_is_no_deletion() {
        for pieces in 0..4 {
            for how in [Start::Quit(pieces), Start::Killed(pieces)] {
                let mut desk = many();
                desk.edit_bookmarks(|tree| {
                    tree.menu.remove(0);
                });
                desk.trusts();
                desk.look();
                desk.firefox.start_with(how);
                desk.look();
                assert_eq!(desk.file_tree().marks().len(), 29, "{how:?}");
                // Something new counts nevertheless.
                desk.firefox.tree().menu.push(named("New"));
                desk.look();
                desk.restart();
                assert_eq!(desk.file_tree().marks().len(), 30, "{how:?}");
                assert!(desk.has_the_same_bookmarks(), "{how:?}");
                assert_eq!(desk.seen().import, None);
                desk.assert_quiet();
            }
        }
    }

    #[test]
    fn one_that_never_ends_is_tried_three_times() {
        let mut desk = many();
        desk.edit_bookmarks(|tree| {
            tree.menu.remove(0);
        });
        desk.trusts();
        desk.look();
        for _ in 0..5 {
            desk.firefox.start_with(Start::Quit(1));
            desk.look();
        }
        assert_eq!(desk.plans.len(), 3);
        assert_eq!(desk.says, [Sentence::BookmarksNeverArrived]);
        assert_eq!(desk.file_tree().marks().len(), 29);
        // Another wish is another try.
        desk.edit_bookmarks(|tree| {
            tree.menu.remove(0);
        });
        desk.trusts();
        desk.look();
        desk.restart();
        assert_eq!(desk.firefox.tree().marks().len(), 28);
        desk.assert_quiet();
    }

    /// The next round waits, and somebody looks, or kills Firefox before it begins. Firefox has erased nothing since, but it still has only a half.
    #[test]
    fn a_half_stays_one_over_all_rounds() {
        for pieces in 0..4 {
            for how in [Start::Quit(pieces), Start::Killed(pieces)] {
                let mut desk = many();
                let router = mark("Router", "https://me:secret@192.168.1.1/");
                desk.firefox.tree().toolbar.push(router);
                desk.look();
                desk.edit_bookmarks(|tree| _ = tree.menu.remove(0));
                desk.trusts();
                desk.look();
                desk.firefox.start_with(how);
                for _ in 0..3 {
                    desk.look();
                    desk.look();
                    assert!(desk.seen().import.as_ref().unwrap().has_erased());
                    desk.firefox.start_with(Start::TooSoon);
                    assert_eq!(desk.file_tree().marks().len(), 29, "{how:?}");
                }
                desk.look();
                desk.firefox.start_with(how);
                desk.look();
                assert_eq!(desk.file_tree().marks().len(), 29, "{how:?}");
                desk.restart();
                assert_eq!(desk.firefox.tree().marks().len(), 30, "{how:?}");
                desk.assert_quiet();
            }
        }
    }

    /// Without the rest of the import, Firefox would keep only a part of them for good.
    #[test]
    fn turning_it_off_waits_for_the_end_of_an_import() {
        for at in 0..16 {
            let (pieces, looks_before) = (at % 4, at % 8 < 4);
            let how = match at < 8 {
                true => Start::Quit(pieces),
                false => Start::Killed(pieces),
            };
            let mut desk = many();
            desk.edit_bookmarks(|tree| _ = tree.menu.remove(0));
            desk.trusts();
            desk.look();
            desk.firefox.start_with(how);
            if looks_before {
                desk.look();
            }
            desk.switches.bookmarks = false;
            desk.look();
            desk.look();
            desk.firefox.tree().menu.push(named("New"));
            desk.look();
            desk.restart();
            assert_eq!(desk.firefox.tree().marks().len(), 30, "{how:?}");
            assert!(!desk.firefox.bookmarks.as_ref().unwrap().import_waits);
            assert_eq!(desk.seen().import, None);
            desk.assert_quiet();
            // From now on, nobody looks after them.
            desk.firefox.tree().menu.clear();
            desk.restart();
            assert!(desk.firefox.tree().menu.is_empty());
        }
    }

    /// Something else is in the way for a while. What only the file of the import has isn't forgotten with that.
    #[test]
    fn a_half_that_has_to_wait_is_still_one() {
        let mut desk = many();
        let router = mark("Router", "https://me:secret@192.168.1.1/");
        desk.firefox.tree().toolbar.push(router);
        desk.look();
        desk.edit_bookmarks(|tree| _ = tree.menu.remove(0));
        desk.trusts();
        desk.look();
        desk.firefox.start_with(Start::Killed(0));
        desk.firefox.facts.sync.bookmarks = true;
        desk.look();
        assert!(!desk.firefox.bookmarks.as_ref().unwrap().import_waits);
        desk.look();
        desk.firefox.facts.sync.bookmarks = false;
        desk.look();
        desk.restart();
        assert_eq!(desk.file_tree().marks().len(), 29);
        assert!(titles(desk.firefox.tree()).contains(&"Router".into()));
        desk.assert_quiet();
    }

    /// Doma stops while it writes another import, and Firefox starts before anybody has looked. Both files have the same last piece.
    #[test]
    fn nobody_knows_which_of_two_files_firefox_took() {
        for steps in 0..9 {
            let mut desk = many();
            desk.edit_bookmarks(|tree| tree.menu.truncate(5));
            desk.trusts();
            desk.look();
            desk.edit_bookmarks(|tree| tree.toolbar.insert(0, named("New")));
            desk.trusts();
            desk.look_until(steps);
            desk.firefox.start();
            desk.firefox.quit();
            desk.look();
            desk.restart();
            desk.restart();
            assert_eq!(desk.file_tree().marks().len(), 26, "stopped after {steps}");
            assert!(desk.has_the_same_bookmarks(), "stopped after {steps}");
            desk.assert_quiet();
        }
    }

    /// The half of it was deleted by mistake and is discarded, but Firefox still had the file and imported the half.
    #[test]
    fn a_prepared_one_is_taken_back() {
        let mut desk = many();
        let before = desk.bookmarks.clone();
        desk.edit_bookmarks(|tree| tree.menu.clear());
        desk.trusts();
        desk.look();
        assert!(desk.firefox.bookmarks.as_ref().unwrap().import_waits);
        desk.assert_quiet();
        desk.bookmarks = before;
        desk.look();
        assert!(!desk.firefox.bookmarks.as_ref().unwrap().import_waits);
        desk.restart();
        assert_eq!(desk.firefox.tree().marks().len(), 30);
        assert_eq!(desk.file_tree().marks().len(), 30);
        desk.assert_quiet();
    }

    /// The first import still waits for Firefox, and the service stops while it writes another one.
    #[test]
    fn a_stop_does_not_mix_up_two_imports() {
        for steps in 0..9 {
            let mut desk = many();
            desk.edit_bookmarks(|tree| tree.menu.truncate(5));
            desk.trusts();
            desk.look();
            desk.edit_bookmarks(|tree| tree.other.truncate(5));
            desk.trusts();
            desk.look_until(steps);
            desk.look();
            desk.restart();
            assert_eq!(desk.file_tree().marks().len(), 20, "stopped after {steps}");
            assert!(desk.has_the_same_bookmarks(), "stopped after {steps}");
            desk.assert_quiet();
        }
    }

    #[test]
    fn what_stays_out_of_the_profile_survives_an_import() {
        let mut desk = known();
        let router = mark("Router", "https://me:secret@192.168.1.1/");
        desk.firefox.tree().toolbar.insert(1, router);
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::LeftOut(1)]);
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C"]);
        desk.edit_bookmarks(|tree| tree.menu.push(named("D")));
        desk.trusts();
        desk.look();
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "Router", "B", "C", "D"]);
        desk.assert_quiet();
    }

    #[test]
    fn a_wish_and_a_click_meet() {
        let mut desk = many();
        let before = desk.bookmarks.clone();
        for title in ["X1", "X2"] {
            desk.firefox.tree().menu.push(named(title));
        }
        desk.look();
        desk.firefox.start();
        // The owner discards both, and Firefox is open for three weeks.
        desk.bookmarks = before;
        desk.look();
        desk.firefox.tree().toolbar.drain(0..5);
        if let Item::Mark(mark) = &mut desk.firefox.tree().other[0] {
            mark.title = "Renamed".into();
        }
        desk.look();
        desk.firefox.quit();
        desk.look();
        desk.restart();
        let titles = titles(desk.firefox.tree());
        assert_eq!(titles.len(), 25, "{titles:?}");
        assert!(titles.contains(&"Renamed".into()) && !titles.contains(&"X1".into()));
        assert!(desk.has_the_same_bookmarks());
        desk.assert_quiet();
    }

    #[test]
    fn a_click_does_not_answer_the_question() {
        let mut desk = known();
        desk.edit_bookmarks(|tree| tree.other.push(named("Theirs")));
        desk.look();
        desk.firefox.tree().other.push(named("Mine"));
        desk.look();
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C", "Theirs", "Mine"]);
        assert!(desk.question.is_some());
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C", "Mine"]);
        desk.answer(Answer::No);
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C", "Mine"]);
        desk.assert_quiet();
    }

    #[test]
    fn nothing_is_imported_where_something_would_get_lost() {
        type Change = fn(&mut desk::Firefox);
        let cases: [(Change, Sentence); 4] = [
            (
                |it| it.facts.sync.bookmarks = true,
                Sentence::SyncHasBookmarks,
            ),
            (
                |it| it.bookmarks.as_mut().unwrap().has_mobile = true,
                Sentence::CantCarryBookmarks,
            ),
            (
                |it| it.bookmarks.as_mut().unwrap().cant_be_carried = true,
                Sentence::CantCarryBookmarks,
            ),
            (
                |it| it.bookmarks.as_mut().unwrap().exports = true,
                Sentence::CantCarryBookmarks,
            ),
        ];
        for (change, sentence) in cases {
            let mut desk = known();
            change(&mut desk.firefox);
            desk.edit_bookmarks(|tree| tree.menu.clear());
            desk.trusts();
            assert_eq!(desk.look().says, [sentence]);
            assert!(desk.plans.is_empty());
            // Clicks count.
            desk.firefox.tree().other.push(named("New"));
            desk.look();
            assert_eq!(titles(&desk.file_tree()), ["A", "B", "New"]);
            desk.assert_quiet();
        }
    }

    /// Firefox has restored one of its own backups, with everything from last week.
    #[test]
    fn a_new_database_has_deleted_nothing() {
        let mut desk = known();
        let made = desk.firefox.bookmarks.as_mut().unwrap();
        made.made = 2000;
        made.tree.menu = vec![named("Weekly")];
        desk.look();
        desk.restart();
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C", "Weekly"]);
        assert!(desk.has_the_same_bookmarks());
        desk.assert_quiet();
    }

    #[test]
    fn nobody_reads_them_while_somebody_browses() {
        let mut desk = known();
        desk.firefox.start();
        desk.edit_bookmarks(|tree| tree.menu.push(named("D")));
        desk.trusts();
        let there = desk.firefox.bookmarks.take();
        assert_eq!(desk.look().says, [Sentence::Waits]);
        desk.firefox.bookmarks = there;
        desk.firefox.quit();
        desk.look();
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C", "D"]);
        desk.assert_quiet();
    }

    #[test]
    fn more_than_a_file_can_have_stays_in_firefox() {
        let mut desk = known();
        let mut deep = named("Deep");
        for _ in 0..limits::DEPTH {
            deep = folder("x", vec![deep]);
        }
        desk.firefox.tree().other.push(deep);
        let decision = desk.look();
        assert_eq!(decision.says, [Sentence::Unreadable(Part::Bookmarks)]);
        assert_eq!(titles(&desk.file_tree()), ["A", "B", "C"]);
        desk.assert_quiet();
    }
}

mod crashes {
    use super::*;

    /// One look with clicks and wishes of every kind, with a stop after each step.
    #[test]
    fn a_stop_anywhere_loses_nothing() {
        let mut steps = 0;
        loop {
            let mut desk = known();
            desk.firefox.click(density(), number(0));
            desk.firefox.click(site(3), Value::Site(Rule::Allow));
            desk.firefox.make("Home");
            desk.firefox.tree().menu.push(named("Click"));
            desk.edit(&[
                (Key::Zoom, number(125)),
                (blocker(), None),
                (
                    Key::Extension("new@example.org".into()),
                    Some(extension("New")),
                ),
                (Key::Container(9), Some(container("Wish"))),
            ]);
            desk.edit_bookmarks(|tree| {
                tree.toolbar.remove(0);
            });
            desk.trusts();
            let is_done = desk.look_until(steps).is_some();
            desk.look();
            desk.look();
            desk.restart();
            desk.restart();
            let context = format!("stopped after {steps}");
            desk.assert_everywhere(&density(), number(0).as_ref());
            desk.assert_everywhere(&site(3), Some(&Value::Site(Rule::Allow)));
            desk.assert_everywhere(&Key::Container(9), Some(&container("Wish")));
            // The profile had a 9 already, so nobody knows whether a 7 is free.
            let home = Some(&container("Home")).cloned();
            assert_eq!(desk.firefox.settings.get(&Key::Container(7)), home.as_ref());
            assert_eq!(desk.agreed(&Key::Container(10)), home.as_ref());
            desk.assert_everywhere(&Key::Zoom, number(125).as_ref());
            assert_eq!(desk.agreed(&blocker()), None, "{context}");
            assert!(
                desk.seen().parked.contains("blocker@example.org"),
                "{context}"
            );
            assert_eq!(
                titles(desk.firefox.tree()),
                ["B", "C", "Click"],
                "{context}"
            );
            assert_eq!(titles(&desk.file_tree()), ["B", "C", "Click"], "{context}");
            assert_eq!(desk.question, None, "{context}");
            desk.assert_quiet();
            if is_done {
                break;
            }
            steps += 1;
        }
        assert!(steps > 6, "only {steps} steps");
    }

    /// Firefox was opened between the stop and the next look. Half of the step is there, and nothing else fits any more.
    #[test]
    fn firefox_was_open_since() {
        for steps in 0..9 {
            let mut desk = known();
            desk.edit(&[(blocker(), None), (density(), number(2))]);
            desk.trusts();
            desk.look_until(steps);
            desk.firefox.start();
            desk.look();
            desk.firefox.quit();
            desk.look();
            assert_eq!(desk.agreed(&blocker()), None, "stopped after {steps}");
            assert!(!desk.file().contains_key(&blocker()));
            desk.assert_everywhere(&density(), number(2).as_ref());
            desk.assert_quiet();
        }
    }

    #[test]
    fn the_first_contact_can_stop_anywhere() {
        for steps in 0..9 {
            let mut desk = used();
            desk.edit(&[(density(), number(2)), (page(), number(1))]);
            desk.edit_bookmarks(|tree| tree.other.push(named("Profile")));
            desk.trusts();
            desk.commit();
            desk.look_until(steps);
            desk.look();
            desk.restart();
            desk.assert_everywhere(&density(), number(2).as_ref());
            desk.assert_everywhere(&blocker(), Some(&extension("Blocker")));
            desk.assert_everywhere(&Key::Container(6), Some(&container("Bank")));
            let context = format!("stopped after {steps}");
            assert_eq!(
                titles(&desk.file_tree()),
                ["A", "B", "C", "Profile"],
                "{context}"
            );
            assert!(desk.has_the_same_bookmarks(), "{context}");
            desk.assert_quiet();
        }
    }

    #[test]
    fn a_stop_ends_only_where_everything_still_fits() {
        let ready: BTreeMap<String, String> = [("prefs.js", "1"), ("others", "2")]
            .map(|(name, sum)| (name.into(), sum.into()))
            .into();
        let step = Step {
            start: Some(3),
            ready: ready.clone(),
            ..Step::default()
        };
        let mut there = ready.clone();
        there.insert("others".into(), "old".into());
        let others = Resume::Finish(BTreeSet::from(["others".into()]));
        assert_eq!(resume(&step, Some(3), &there), others);
        assert_eq!(resume(&step, Some(4), &there), Resume::TakeBack);
        assert_eq!(
            resume(&step, Some(3), &ready),
            Resume::Finish(BTreeSet::new())
        );
        assert_eq!(resume(&step, Some(3), &BTreeMap::new()), Resume::TakeBack);
    }
}

#[test]
fn the_order_of_what_both_have_counts() {
    let is_same = |old: &[u32], new: &[u32]| is_same_order(old, new);
    assert!(is_same(&[1, 2, 3], &[1, 3]) && is_same(&[1, 2], &[1, 2, 9]));
    assert!(!is_same(&[1, 2], &[2, 1]) && !is_same(&[1, 2], &[9, 1, 2]));
    assert!(is_same(&[], &[4]) && is_same(&[4], &[]));
}

#[test]
fn a_plan_without_what_nobody_has() {
    let theme = "nice@themes.example";
    let plan = Plan {
        changes: Changes::from([
            (Key::Theme, text(theme)),
            (Key::Extension(theme.into()), Some(extension("Nice"))),
            (density(), number(2)),
        ]),
        get: BTreeSet::from([theme.into()]),
        ..Plan::default()
    };
    let less = plan.without(&BTreeSet::from([theme.into()]));
    assert_eq!(less.changes.into_keys().collect::<Vec<_>>(), [density()]);
    assert!(less.get.is_empty());
}

/// Every wish and every click goes through this once, so what a test says has to be in the one form, too.
#[test]
fn the_tests_use_values_that_count() {
    let mut desk = used();
    let before = desk.firefox.settings.clone();
    tidy(&mut desk.firefox.settings);
    assert_eq!(desk.firefox.settings, before);
    assert_eq!(Root::ALL.len(), 3);
}

/// What two reviewers have found: ways to get something into Firefox that the owner hasn't agreed to, or that no question has shown.
mod around_the_question {
    use super::*;

    fn lines(desk: &Desk) -> Vec<String> {
        let question = desk.question.as_ref().expect("somebody asks");
        question.lines(&desk.memory, &|_| None)
    }

    #[test]
    fn a_text_of_one_file_is_none_of_the_other() {
        let mut desk = known();
        desk.settings = desk.bookmarks.clone();
        desk.look();
        assert!(!lines(&desk).is_empty());
        assert!(desk.plans.iter().all(|plan| plan.park.is_empty()));

        let mut desk = known();
        desk.bookmarks = desk.settings.clone();
        desk.look();
        assert!(!lines(&desk).is_empty());
        desk.restart();
        assert_eq!(titles(desk.firefox.tree()), ["A", "B", "C"]);
    }

    /// An older Doma had both files in one list.
    #[test]
    fn a_memory_with_one_list_can_be_read() {
        let mut desk = known();
        let mut json = serde_json::to_value(&desk.memory).unwrap();
        let all = json.as_object_mut().unwrap();
        let mut texts = all.remove("settings-texts").unwrap();
        let more = all.remove("bookmark-texts").unwrap();
        let list = texts.as_array_mut().unwrap();
        list.extend(more.as_array().unwrap().iter().cloned());
        all.insert("texts".into(), texts);
        desk.memory = serde_json::from_value(json).unwrap();
        let (settings, bookmarks) = (desk.settings.clone(), desk.bookmarks.clone());
        let decision = desk.look();
        assert_eq!((decision.question, decision.plan), (None, None));
        let knows = |texts: &Texts, text: Option<String>| texts.knows(&checksum(text.unwrap()));
        assert!(knows(&desk.memory.settings_texts, settings.clone()));
        assert!(knows(&desk.memory.bookmark_texts, bookmarks.clone()));
        // And nothing of the old list counts for the other file.
        assert!(!knows(&desk.memory.settings_texts, bookmarks));
        assert!(!knows(&desk.memory.bookmark_texts, settings));
    }

    #[test]
    fn what_waits_still_waits_in_an_earlier_version() {
        let mut desk = known();
        let before = desk.settings.clone().unwrap();
        desk.edit(&[(site(7), Some(Value::Site(Rule::Allow)))]);
        desk.look();
        desk.answer(Answer::Nobody);
        // Somebody has committed the line without an answer.
        let now = desk.settings.clone().unwrap();
        let version = now.replace(
            "\"browser.startup.page\" = 3",
            "\"browser.startup.page\" = 1",
        );
        assert_ne!(version, now);
        desk.memory.goes_to(&now, &version);
        let texts = &desk.memory.settings_texts;
        assert!(!texts.knows(&checksum(&version)));
        // One without it needs no question.
        let other = before.replace(
            "\"browser.startup.page\" = 3",
            "\"browser.startup.page\" = 0",
        );
        desk.memory.goes_to(&now, &other);
        assert!(desk.memory.settings_texts.knows(&checksum(&other)));
    }

    /// A file can call a blocker a theme, and a theme goes without a question.
    #[test]
    fn only_firefox_says_what_an_extension_is() {
        for kind in [
            ExtensionKind::Theme,
            ExtensionKind::Dictionary,
            ExtensionKind::Language,
        ] {
            for private in [false, true] {
                let mut desk = used();
                let with = |kind, private_windows| {
                    let Value::Extension(one) = extension("Blocker") else {
                        unreachable!()
                    };
                    Some(Value::Extension(Extension {
                        kind,
                        private_windows,
                        ..one
                    }))
                };
                desk.firefox
                    .click(blocker(), with(ExtensionKind::Extension, private));
                desk.look();
                desk.commit();
                // With less than before, so that it isn't asked about either.
                desk.edit(&[(blocker(), with(kind, false))]);
                desk.look();
                assert_eq!(desk.question, None);
                desk.edit(&[(blocker(), None)]);
                desk.look();
                assert!(!lines(&desk).is_empty(), "{kind:?} {private}");
                assert!(desk.plans.iter().all(|plan| plan.park.is_empty()));
            }
        }
    }

    #[test]
    fn bookmarks_that_nobody_has_seen_get_a_line_for_each_new_one() {
        let mut desk = used();
        desk.firefox.is_running = true;
        let unread = desk.firefox.bookmarks.take();
        desk.look();
        desk.edit_bookmarks(|tree| tree.toolbar.push(mark("Bank", "https://bonk.example/")));
        desk.look();
        assert_eq!(
            lines(&desk),
            ["Bookmarks: 1 added", "Bookmark “Bank” added: bonk.example"]
        );
        desk.firefox.bookmarks = unread;
    }

    #[test]
    fn a_forgotten_firefox_gets_no_right_back() {
        let mut desk = known();
        desk.firefox.click(site(0), None);
        let mut off = extension("B");
        if let Value::Extension(one) = &mut off {
            one.enabled = false;
        }
        let b = Key::Extension("b@b".into());
        desk.firefox.click(b.clone(), off.clone());
        desk.memory.forget_firefox();
        let decision = desk.look();
        assert_eq!(
            (decision.plan, decision.commits_itself.settings),
            (None, false)
        );
        desk.restart();
        desk.assert_everywhere(&site(0), None);
        desk.assert_everywhere(&b, Some(&off));
        assert_eq!(desk.seen().forgotten, None);
        desk.assert_quiet();
    }

    /// Six of ten are many, and one more isn't.
    #[test]
    fn every_question_has_a_line() {
        let mut desk = used();
        for at in 0..10 {
            desk.firefox.click(site(at), Value::Site(Rule::Allow));
        }
        desk.look();
        desk.commit();
        let gone = |to| (0..to).map(|at| (site(at), None)).collect::<Vec<_>>();
        let before = desk.settings.clone();
        desk.edit(&gone(6));
        desk.look();
        assert_eq!(lines(&desk).len(), 1);
        desk.answer(Answer::No);
        assert_eq!(
            desk.file().len(),
            crate::read(&before.unwrap()).unwrap().known.settings.len()
        );
        desk.edit(&gone(7));
        desk.look();
        assert_eq!(desk.question, None);
        assert!(desk.plans.is_empty());
    }
}
