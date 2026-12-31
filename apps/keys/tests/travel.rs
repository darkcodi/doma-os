//! The 24 words, the other computers and **Put everything back…** as a person sees them, with a made-up Doma Keys and a made-up profile.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-keys-app --test travel` writes pictures.

use doma_desktop::Node;
use doma_guard::Answer;
use doma_keys::fake::{Fake, content};
use doma_keys::{Inside, NewEntry, Role, Secret, Travel, Why, field, github};
use doma_keys_app::part::{self, Msg, Part, Stays};
use doma_keys_app::profile::{self, Own, Profile, Took};
use doma_keys_app::{back, computers, words};
use doma_secrets::RecoveryKey;
use doma_toolkit::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The harness begins on 24 December, and what the made-up one says is of the 30th.
const TO_THE_PICTURE: Duration = Duration::from_secs(6 * 24 * 3600 + 12);

/// One part, in the hands of something that does what the main window does.
struct Alone {
    part: Option<Box<dyn Part>>,
    did: Arc<Mutex<Vec<String>>>,
}

impl App for Alone {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let main = WindowSpec::new("keys", "Doma Keys", 300.0, 100.0);
        let part = self.part.as_ref().map(|part| part.window());
        [main].into_iter().chain(part).collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match &self.part {
            Some(part) if part.key() == window => part.view(cx),
            _ => text("The main window"),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(part) = &mut self.part else { return };
        if event.window == part.key() && part.event(event, cx) == Stays::Closes {
            self.part = None;
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match &message {
            Msg::Site(address) => return self.did.lock().unwrap().push(address.clone()),
            Msg::App(app) => return self.did.lock().unwrap().push(format!("{app:?}")),
            Msg::GoTo(place) => {
                return self.did.lock().unwrap().push(format!("{:?}", place.page));
            }
            _ => {}
        }
        let Some(part) = &mut self.part else { return };
        if part.message(message, cx) == Stays::Closes {
            self.part = None;
        }
    }
}

/// The owner's profile.
struct Pretended(Mutex<(Own, Vec<String>)>);

impl Profile for Pretended {
    fn read(&self) -> Result<Own, String> {
        Ok(self.0.lock().unwrap().0.clone())
    }

    fn take(&self, words: &str) -> Result<Took, String> {
        let mut own = self.0.lock().unwrap();
        own.1.push(words.into());
        Ok(match own.0.mark.replace("7C429B16D830".into()) {
            None => Took::First,
            Some(mark) if mark == "7C429B16D830" => Took::Same,
            Some(_) => Took::Another,
        })
    }
}

struct Stage {
    keys: Fake,
    _folder: tempfile::TempDir,
    app: Harness<Alone>,
    profile: Arc<Pretended>,
    did: Arc<Mutex<Vec<String>>>,
    sender: Sender<Msg>,
}

fn stage(keys: Fake, mark: Option<&str>, make: fn() -> Option<Box<dyn Part>>) -> Stage {
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    keys.serve(&socket, Role::Window).unwrap();
    part::at(&socket);
    let own = Own {
        mark: mark.map(Into::into),
        is_closed: false,
        address: Some("git@github.com:sam/doma.git".into()),
    };
    let profile = Arc::new(Pretended(Mutex::new((own, Vec::new()))));
    profile::is(profile.clone());
    const APP: AppInfo = AppInfo {
        id: "keys",
        name: "Doma Keys",
    };
    let did: Arc<Mutex<Vec<String>>> = Arc::default();
    let sender: Arc<Mutex<Option<Sender<Msg>>>> = Arc::default();
    let (its_did, its_sender) = (did.clone(), sender.clone());
    let mut app = Harness::new(APP, move |_: Start, cx: &mut Cx<Msg>| {
        *its_sender.lock().unwrap() = Some(cx.sender());
        let mut part = make().unwrap();
        part.opened(cx);
        Alone {
            part: Some(part),
            did: its_did.clone(),
        }
    });
    app.pass(TO_THE_PICTURE);
    app.wait();
    let sender = sender.lock().unwrap().take().unwrap();
    Stage {
        keys,
        _folder: folder,
        app,
        profile,
        did,
        sender,
    }
}

impl Stage {
    fn says(&self, id: &str) -> String {
        self.app.node(id).name.clone()
    }

    fn click(&mut self, id: &str) {
        self.app.click(id);
        self.app.wait();
    }

    fn types(&mut self, words: &str) {
        self.app.click("words.field");
        self.app.press("Ctrl+A");
        self.app.type_text(words);
        self.click("words.next");
    }

    /// The service says that something is different. The main window would hand that on.
    fn hears(&mut self) {
        let status = doma_keys::Core::status(&self.keys);
        self.sender
            .send(Msg::Happened(doma_keys::Event::Status(status)));
        self.app.wait();
    }

    fn all_words(&self, window: &str) -> String {
        fn collect(node: &Node, words: &mut String) {
            words.push_str(&node.name);
            words.push('\n');
            for child in &node.children {
                collect(child, words);
            }
        }
        let mut words = String::new();
        collect(&self.app.tree_of(window), &mut words);
        words
    }

    fn picture(&mut self, window: &str, name: &str) {
        let Some(folder) = std::env::var_os("DOMA_PICTURES") else {
            return;
        };
        for scale in [1.0, 1.5] {
            self.app.set_scale(scale);
            self.app.settle();
            let name = format!("{name}@{scale}.png");
            let path = std::path::Path::new(&folder).join(name);
            write_png(&self.app.picture_of(window), path).unwrap();
        }
        self.app.set_scale(1.0);
        self.app.settle();
    }

    /// The words on the sheet, in their order.
    fn sheet(&self) -> String {
        let said = self.all_words("words");
        let mut numbered: Vec<(usize, String)> = Vec::new();
        let lines: Vec<&str> = said.lines().filter(|line| !line.is_empty()).collect();
        for pair in lines.windows(2) {
            if let Ok(number) = pair[0].trim().parse::<usize>() {
                numbered.push((number, pair[1].trim().to_owned()));
            }
        }
        numbered.sort();
        let words: Vec<String> = numbered.into_iter().map(|(_, word)| word).collect();
        assert_eq!(words.len(), 24, "{said}");
        assert!(
            words.iter().all(|word| word.is_ascii()),
            "one of them is cut: {said}"
        );
        words.join(" ")
    }
}

fn no_words() -> Fake {
    let keys = Fake::with_content();
    keys.set_travel(Travel::NoWords);
    keys
}

#[test]
fn somebody_without_a_paper_gets_words_and_types_them_back() {
    let mut stage = stage(no_words(), None, words::open);
    stage.picture("words", "f-7-words-start");
    assert!(
        stage
            .all_words("words")
            .contains("24 words on paper bring everything back")
    );
    stage.click("words.make");
    let sheet = stage.sheet();
    stage.picture("words", "f-7-words-sheet");
    stage.click("words.written");
    assert!(!stage.all_words("words").contains(&sheet));

    // One word is another one, and then two have changed places.
    let mut wrong: Vec<&str> = sheet.split(' ').collect();
    wrong[3] = "xylophonist";
    stage.types(&wrong.join(" "));
    assert!(
        stage.says("words.says").contains("Word 4"),
        "{}",
        stage.says("words.says")
    );
    stage.picture("words", "f-7-words-wrong");
    stage.types(&("abandon ".repeat(23) + "art"));
    assert_eq!(
        stage.says("words.says"),
        "These are other words than those on the sheet."
    );
    assert!(stage.keys.asked().is_empty());

    // The guard asks, because whoever chooses the words can open everything.
    stage.keys.will_say(Answer::No);
    stage.types(&sheet);
    assert_eq!(stage.keys.asked().len(), 1);
    assert!(stage.app.has("words.next"), "it is still here");
    stage.click("words.next");
    // GitHub should let the paper read.
    assert_eq!(stage.says("words.address"), "git@github.com:sam/doma.git");
    stage.picture("words", "f-7-words-paper");
    stage.click("words.page");
    assert_eq!(
        stage.did.lock().unwrap().last().unwrap(),
        "https://github.com/sam/doma/settings/keys/new"
    );
    stage.click("words.added");
    let paper = stage.keys.at_host().0.paper.unwrap();
    assert_eq!(paper.is_at_host, Some(true));
    let said = stage.all_words("words");
    assert!(said.contains("They are your recovery key, too."), "{said}");
    stage.picture("words", "f-7-words-done");
    // One paper for everything.
    assert_eq!(stage.profile.0.lock().unwrap().1, [sheet]);
    stage.click("words.close");
    assert!(!stage.app.has("words.close"));
}

#[test]
fn the_paper_of_the_recovery_key_opens_doma_keys_too() {
    let mut stage = stage(no_words(), Some("7C429B16D830"), words::open);
    assert!(stage.all_words("words").contains("7C42 9B16 D830"));
    stage.picture("words", "f-7-words-type");
    stage.types("amber banana");
    assert_eq!(
        stage.says("words.says"),
        "A recovery key has 24 words. These are 2."
    );
    stage.types(&content::words());
    stage.click("words.not-now");
    assert_eq!(
        stage.keys.at_host().0.paper.unwrap().is_at_host,
        Some(false)
    );
    let said = stage.all_words("words");
    assert!(
        !said.contains("recovery key"),
        "nothing else has changed: {said}"
    );
}

/// Control Panel has made another recovery key, so there are two papers. Whichever the owner keeps opens both afterwards.
#[test]
fn of_two_papers_one_opens_everything_again() {
    let (of_the_profile, of_the_keys) = (RecoveryKey::generate(), RecoveryKey::generate());
    let mark = |key: &RecoveryKey| words::mark(&key.id());
    for keeps_the_new_one in [true, false] {
        let keys = Fake::with_content();
        keys.has_paper(&of_the_keys.id());
        let mut stage = stage(keys, Some(&of_the_profile.id()), words::open);
        let said = stage.all_words("words");
        for key in [&of_the_profile, &of_the_keys] {
            assert!(said.contains(&mark(key)), "{said}");
        }
        stage.picture("words", "f-two-papers");
        let other = RecoveryKey::generate();
        stage.types(&other.words());
        assert!(stage.says("words.says").contains(&mark(&other)));
        assert!(stage.keys.asked().is_empty(), "nothing has changed");
        let kept = match keeps_the_new_one {
            true => &of_the_profile,
            false => &of_the_keys,
        };
        stage.types(&kept.words());
        // Other words for Doma Keys need a click in the window of the guard. The profile gets the right ones in any case.
        let asked = usize::from(keeps_the_new_one);
        assert_eq!(stage.keys.asked().len(), asked);
        let handed = stage.profile.0.lock().unwrap().1.clone();
        assert_eq!(handed, [kept.words().to_string()]);
    }
}

/// Nothing leaves this computer then, so a paper alone would promise too much.
#[test]
fn without_a_repository_the_last_page_says_what_the_words_cant_do() {
    let mut stage = stage(no_words(), None, words::open);
    stage.click("words.make");
    let sheet = stage.sheet();
    // What is on the paper tells it from another one.
    let made = words::mark(&RecoveryKey::parse(&sheet).unwrap().id());
    assert!(stage.says("words.mark").contains(&made));
    stage.click("words.written");
    stage.types(&sheet);
    stage.click("words.not-now");
    assert!(!stage.app.has("words.git"));
    stage.keys.set_travel(Travel::OnlyHere {
        why: Why::NoRepository,
    });
    stage.hears();
    let said = stage.all_words("words");
    assert!(said.contains("can’t bring anything back"), "{said}");
    stage.picture("words", "f-words-without-a-repository");
    stage.click("words.git");
    assert_eq!(stage.did.lock().unwrap().last().unwrap(), "Git");
    assert!(!stage.app.has("words.close"));
}

fn from_maple(is_vouched: bool, takes_a_place: bool) -> Inside {
    Inside {
        by: "maple".into(),
        at: Some(content::now() - jiff::SignedDuration::from_hours(20)),
        computers: vec!["maple".into(), "laptop".into()],
        entries: 431,
        is_vouched,
        takes_a_place,
    }
}

#[test]
fn a_new_computer_sees_whose_set_it_is_before_it_takes_it() {
    let keys = Fake::with_content();
    keys.finds(from_maple(true, false));
    let mut stage = stage(keys, None, words::open);
    let said = stage.all_words("words");
    assert!(
        said.contains("Type the 24 words that you wrote down for maple and laptop"),
        "{said}"
    );
    stage.picture("words", "f-7-words-enter");
    stage.types(&("abandon ".repeat(23) + "about"));
    assert!(stage.says("words.says").contains("another paper"));
    stage.types(&content::words());
    assert_eq!(
        stage.says("words.inside"),
        "431 entries, last changed on 29 December by maple."
    );
    assert!(!stage.app.has("words.lost") && !stage.app.has("words.stranger"));
    stage.picture("words", "f-7-words-look");
    assert!(matches!(
        doma_keys::Core::status(&stage.keys).travel,
        Travel::Found { .. }
    ));
    stage.click("words.mine");
    // Nobody is asked twice: these words open what is there already.
    assert!(stage.keys.asked().is_empty());
    stage.click("words.not-now");
    assert!(stage.all_words("words").contains("same entries now"));
}

#[test]
fn a_set_of_a_stranger_and_a_stolen_computer_stand_out() {
    let keys = Fake::with_content();
    keys.finds(from_maple(false, true));
    let mut stage = stage(keys, None, words::open);
    stage.types(&content::words());
    assert!(stage.app.has("words.stranger"));
    stage.picture("words", "f-7-words-stranger");
    stage.click("words.lost");
    stage.click("words.mine");
    stage.click("words.not-now");
    let hints = doma_keys::door::answer(
        &stage.keys,
        &doma_keys::fake::asker(Role::Window),
        doma_keys::Request::ToLookAt,
    );
    let Ok(doma_keys::Reply::Hints(hints)) = hints else {
        panic!("there is something to look at");
    };
    assert!(
        hints
            .iter()
            .any(|hint| hint.about == doma_keys::About::KnownTo("pc".into()))
    );
}

#[test]
fn computers_come_and_go() {
    let keys = Fake::with_content();
    keys.wants_in("nas", "4821 0937 5512");
    let mut stage = stage(keys, Some("7C429B16D830"), computers::open);
    assert!(
        stage
            .says("computers.state")
            .contains("where laptop can get it")
    );
    assert_eq!(stage.says("computers.code.0"), "4821 0937 5512");
    assert!(!stage.says("computers.asks.0").contains("already"));
    stage.picture("computers", "f-7-computers");

    stage.keys.will_say(Answer::No);
    stage.click("computers.let-in.0");
    assert!(stage.app.has("computers.let-in.0"));
    stage.click("computers.let-in.0");
    assert_eq!(stage.keys.asked().len(), 2);
    assert!(!stage.app.has("computers.let-in.0"));

    // This one can't go, and the other one goes after a click.
    stage.click("computers.line.0");
    assert!(stage.app.node("computers.remove").disabled);
    stage.click("computers.line.1");
    stage.click("computers.remove");
    stage.picture("computers", "f-7-computers-remove");
    stage.click("computers.keep-it");
    assert!(stage.app.has("computers.line.1"));
    stage.click("computers.remove");
    stage.click("computers.remove-it");
    assert!(!stage.app.has("computers.line.1"));
    assert_eq!(stage.keys.asked().len(), 2, "nobody is asked twice");

    // Its key is still at GitHub.
    stage.click("computers.take-away.0");
    assert_eq!(
        stage.did.lock().unwrap().last().unwrap(),
        "https://github.com/settings/keys"
    );
    stage.picture("computers", "f-7-computers-gone");
    stage.click("computers.is-gone.0");
    assert!(!stage.app.has("computers.is-gone.0"));
    assert!(stage.keys.at_host().0.removed.is_empty());
}

#[test]
fn a_new_computer_can_ask_instead_of_typing() {
    let keys = Fake::with_content();
    keys.finds(from_maple(true, false));
    let mut stage = stage(keys, None, computers::open);
    stage.picture("computers", "f-7-computers-found");
    stage.click("computers.ask");
    assert_eq!(stage.says("computers.own-code"), "4821 0937 5512");
    stage.picture("computers", "f-7-computers-code");
    // The owner has to say on both that the number is the same.
    stage.click("computers.same");
    assert!(
        stage
            .says("computers.says")
            .contains("click Let it in on the other computer first")
    );
    stage.keys.wish("together").unwrap();
    stage.hears();
    assert!(!stage.app.has("computers.own-code"));
    assert!(stage.app.has("computers.list"));
    assert_eq!(stage.says("computers.says"), "");

    // The words open in the place of this window, and it comes back afterwards.
    stage.click("computers.words");
    assert!(stage.app.has("words.close") && !stage.app.has("computers.close"));
    stage.click("words.close");
    assert!(stage.app.has("computers.close"));
}

#[test]
fn it_says_why_nothing_leaves() {
    let keys = Fake::with_content();
    keys.set_travel(Travel::OnlyHere {
        why: Why::NobodyKnows,
    });
    let mut stage = stage(keys, None, computers::open);
    assert!(
        stage
            .says("computers.state")
            .contains("can’t ask this server")
    );
    stage.picture("computers", "f-7-computers-only-i");
    stage.click("computers.only-i");
    for (why, says) in [
        (Why::NotPrivate, "Everybody can read"),
        (Why::NoRepository, "has no repository"),
        (Why::MayNotSend, "Add its key"),
        (Why::Removed, "taken this one off the list"),
    ] {
        stage.keys.set_travel(Travel::OnlyHere { why });
        stage.hears();
        assert!(stage.says("computers.state").contains(says), "{why:?}");
        assert!(!stage.app.has("computers.only-i"));
    }
    stage.keys.set_state(doma_keys::State::Locked);
    stage.hears();
    assert_eq!(stage.says("computers.state"), "Doma Keys is locked.");
}

/// Everything that has moved in goes back, also what a move has changed in the settings of `gh` and Cargo, and nothing is written over.
#[test]
fn everything_goes_back_to_where_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let path = |name: &str| home.path().join(name);
    let keys = Fake::new();
    let secret = |text: &str| Secret::new(text);
    let project = home.path().join("Projects/shop");
    std::fs::create_dir_all(&project).unwrap();
    let env = project.join(".env");
    std::fs::write(&env, "DATABASE_URL=doma://shop/DATABASE_URL\n# mine\n").unwrap();
    keys.add(
        NewEntry::ssh_key("PC", secret("made-up private key\n"))
            .with(field::PUBLIC_KEY, "ssh-ed25519 AAAA sam@pc")
            .moved_from("~/.ssh/id_ed25519"),
    );
    keys.add(NewEntry::ssh_key("Server", secret("another one\n")).moved_from("~/.ssh/server"));
    keys.add(
        NewEntry::token("gh", github::TOKEN, "github.com", secret("gho_madeup"))
            .with(field::USER, "sam")
            .moved_from("~/.config/gh/hosts.yml"),
    );
    keys.add(
        NewEntry::project(
            "shop",
            &project.display().to_string(),
            [("DATABASE_URL".to_owned(), secret("postgres://made-up"))],
        )
        .moved_from("~/Projects/shop/.env"),
    );
    // Made here, so it was in no file. And a path that leads out of everything is nobody's.
    keys.add(NewEntry::ssh_key("New", secret("made here")));
    keys.add(NewEntry::ssh_key("Odd", secret("x")).moved_from("~/../../etc/passwd"));
    // Somebody has made another key with this name meanwhile.
    std::fs::create_dir(path(".ssh")).unwrap();
    std::fs::write(path(".ssh/server"), "of today").unwrap();

    back::at_home(home.path());
    let mut stage = stage(keys, None, back::open);
    let said = stage.all_words("back");
    for name in ["PC", "Server", "gh", "shop"] {
        assert!(said.contains(name), "{name}: {said}");
    }
    assert!(!said.contains("New\n") && !said.contains("Odd"), "{said}");
    stage.picture("back", "f-7-back");
    stage.click("back.begin");
    let said = stage.all_words("back");
    assert!(said.contains("Not everything could go back"), "{said}");
    assert!(
        said.contains("Server: Another file has this name now"),
        "{said}"
    );
    stage.picture("back", "f-7-back-done");

    let read = |name: &str| std::fs::read_to_string(path(name)).unwrap();
    assert_eq!(read(".ssh/id_ed25519"), "made-up private key\n");
    assert_eq!(read(".ssh/id_ed25519.pub"), "ssh-ed25519 AAAA sam@pc\n");
    let mode = path(".ssh/id_ed25519").metadata().unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    assert_eq!(read(".ssh/server"), "of today");
    assert!(read(".config/gh/hosts.yml").contains("gho_madeup"));
    let env = std::fs::read_to_string(env).unwrap();
    assert!(
        env.contains("postgres://made-up") && env.contains("# mine"),
        "{env}"
    );
    // No value is in the window.
    for value in ["made-up private key", "gho_madeup", "postgres://made-up"] {
        assert!(!said.contains(value), "{said}");
    }
    // Everything is still in Doma Keys, and the second time there is nothing left to do.
    let mut again = self::stage(stage.keys.clone(), None, back::open);
    again.click("back.begin");
    let said = again.all_words("back");
    assert_eq!(said.matches("Already there").count(), 3, "{said}");
    again.picture("back", "f-7-back-again");
}

/// Nearly every computer has a key named `id_ed25519`, and one key can have another name on each of them. The public halves have stayed, and
/// they say what belongs where on this one.
#[test]
fn each_computer_gets_its_own_key_back_under_its_own_name() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    let keys = Fake::new();
    let half = |number: &str| {
        let number = number.repeat(43);
        format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI{number}")
    };
    let key = |title: &str, number: &str| {
        NewEntry::ssh_key(title, Secret::new(format!("private {number}\n")))
            .with(field::PUBLIC_KEY, &half(number))
    };
    // By their titles, the one of the other computer comes first.
    keys.add(key("a laptop", "1").moved_from("~/.ssh/id_ed25519"));
    keys.add(key("this computer", "2").moved_from("~/.ssh/id_ed25519"));
    keys.add(key("shared", "3").moved_from("~/.ssh/name-over-there"));
    for (name, number) in [("id_ed25519", "2"), ("work", "3")] {
        let line = format!("{} sam\n", half(number));
        std::fs::write(ssh.join(format!("{name}.pub")), line).unwrap();
    }
    keys.add(NewEntry::ssh_key("New", Secret::new("made here")));

    back::at_home(home.path());
    let mut stage = stage(keys, None, back::open);
    let said = stage.all_words("back");
    let without = "One SSH key was never in a file";
    assert!(said.contains(without), "{said}");
    stage.click("back.begin");
    let said = stage.all_words("back");
    assert!(said.contains("Everything is back"), "{said}");
    assert!(said.contains(without), "{said}");
    let mut found: Vec<(String, String)> = std::fs::read_dir(&ssh)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_none())
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(path).unwrap())
        })
        .collect();
    found.sort();
    let found: Vec<(&str, &str)> = found.iter().map(|(a, b)| (&**a, &**b)).collect();
    assert_eq!(
        found,
        [
            ("id_ed25519", "private 2\n"),
            ("id_ed25519-a-laptop", "private 1\n"),
            ("work", "private 3\n"),
        ]
    );
}

/// The owner has clicked **Not now** when they typed the words, and has added the line only later.
#[test]
fn the_paper_can_get_to_the_repository_later_as_well() {
    let mut stage = stage(no_words(), Some("7C429B16D830"), words::open);
    stage.types(&content::words());
    stage.click("words.not-now");
    let mut stage = self::stage(stage.keys.clone(), Some("7C429B16D830"), computers::open);
    assert!(
        stage
            .says("computers.reads")
            .contains("can’t read your repository")
    );
    stage.click("computers.paper-reads");
    assert_eq!(stage.says("words.address"), "git@github.com:sam/doma.git");
    stage.click("words.added");
    // Back to the computers, where it says so.
    assert!(!stage.app.has("words.close"));
    assert!(
        stage
            .says("computers.reads")
            .contains("a new computer can read your repository")
    );
}

/// Two laptops with the name that both had from the start. Whoever lets in the second one has to know that the first one goes.
#[test]
fn a_computer_with_a_name_that_is_taken_says_what_happens_to_the_other_one() {
    let keys = Fake::with_content();
    keys.wants_in("laptop", "4821 0937 5512");
    let stage = stage(keys, None, computers::open);
    let said = stage.says("computers.asks.0");
    assert!(said.starts_with("You have a laptop already."), "{said}");
}
