//! What a program could do to have more open to it than before, or to do it in silence. Three people have read this code for that, and what they
//! found is in here. What the kernel does is in `crates/protected`, so its answers are made up.

use super::*;
use doma_guard::files::Wanted;
use std::os::unix::fs::symlink;
use store::tests::elf;

impl Tried {
    /// What the kernel knows about a folder above something: whose it is, and whether only root may rename it.
    fn above(&self, name: &str) -> Option<(String, bool)> {
        let about = fs::metadata(self.home(name)).ok()?;
        let (number, only_root) = {
            let seen = self.seen();
            let entry = *seen.above.get(&(about.dev(), about.ino()))?;
            // Whoever is on the list may still not do that.
            assert!(!seen.allowed.iter().any(|(_, thing)| *thing == entry.0));
            assert!(!seen.processes.keys().any(|(_, thing)| *thing == entry.0));
            entry
        };
        let side = locked(&self.files.side);
        let (thing, is_above) = side.told.thing_of(number)?;
        assert!(is_above);
        Some((thing.into(), only_root))
    }

    fn trouble(&self, thing: &str) -> String {
        let rows = self.files.state().rows;
        rows.into_iter()
            .find(|row| row.id == thing)
            .unwrap()
            .trouble
    }

    async fn does(&self, steps: &[Step]) {
        assert!(self.files.apply(steps).await, "{steps:?}");
    }

    async fn trashes(&self, thing: &str, item: &str) {
        assert!(self.files.is_trashed(thing.into(), self.home(item)).await);
    }

    async fn picks(&self, file: &str, app: &Runs) {
        let files = vec![self.home(file)];
        self.files.are_picked(files, app.key(), Reach::Family).await;
    }

    fn who(&self, name: &str) -> BTreeSet<Key> {
        self.processes(name)
            .into_iter()
            .map(|(who, _)| who)
            .collect()
    }

    /// What the balloon says now.
    fn loud(&self) -> Vec<String> {
        let refused = self.files.refused();
        let loud = refused.iter().filter(|one| one.balloon.is_some());
        loud.map(|one| one.file.clone()).collect()
    }
}

fn link(tried: &Tried, name: &str, to: &str) {
    let _ = fs::remove_file(tried.home(name));
    symlink(to, tried.home(name)).unwrap();
}

const KEYS: Option<&str> = Some("ssh-keys");

#[tokio::test]
async fn a_link_that_somebody_changes_lets_go_of_nothing() {
    let tried = Tried::new(&["dotfiles/ssh", "evil", "Documents"]).await;
    link(&tried, ".ssh", "dotfiles/ssh");
    until("the link", || {
        tried.thing("dotfiles/ssh").as_deref() == KEYS
    })
    .await;
    assert_eq!(tried.trouble("ssh-keys"), "");
    assert_eq!(tried.above("dotfiles"), Some(("ssh-keys".into(), true)));
    // Nothing stops that, because the link itself is no protected file. It is noticed without anybody asking.
    link(&tried, ".ssh", "evil");
    until("the other one", || tried.thing("evil").as_deref() == KEYS).await;
    assert_eq!(tried.thing("dotfiles/ssh").as_deref(), KEYS);
    let tried = tried.again().await;
    assert_eq!(
        tried.thing("dotfiles/ssh").as_deref(),
        KEYS,
        "after a restart"
    );
    let trouble = tried.trouble("ssh-keys");
    assert!(
        trouble.contains("led to ~/dotfiles/ssh before"),
        "{trouble}"
    );
    // A real folder in its place, or nothing at all.
    for makes_folder in [true, false] {
        let _ = fs::remove_file(tried.home(".ssh"));
        let _ = fs::remove_dir(tried.home(".ssh"));
        if makes_folder {
            fs::create_dir(tried.home(".ssh")).unwrap();
        }
        tried.files.refresh().await;
        assert_eq!(tried.thing("dotfiles/ssh").as_deref(), KEYS);
        assert!(tried.trouble("ssh-keys").contains("~/dotfiles/ssh"));
    }
    // The owner has another folder now, and says so in the window.
    link(&tried, ".ssh", "evil");
    let thing = || "ssh-keys".to_owned();
    tried.does(&[Step::Open { thing: thing() }]).await;
    assert_eq!(tried.thing("dotfiles/ssh"), None);
    tried.does(&[Step::Close { thing: thing() }]).await;
    assert_eq!(tried.thing("evil").as_deref(), KEYS);
    assert_eq!(tried.thing("dotfiles/ssh"), None);
    assert_eq!(tried.trouble("ssh-keys"), "");
}

/// Programs write a new file and put it in the place of the old one, and that is another file for the kernel.
#[tokio::test]
async fn a_single_file_stays_protected_when_it_is_written_anew() {
    const CONFIG: &str = "~/.kube/config";
    let tried = Tried::new(&[".kube", "dotfiles"]).await;
    let write = |name: &str| fs::write(tried.home(name), "key").unwrap();
    let replace = |name: &str| {
        write("new");
        fs::rename(tried.home("new"), tried.home(name)).unwrap();
    };
    let of = |name: &str| tried.thing(name);
    write(".kube/config");
    write(".kube/other");
    tried
        .does(&[step("add", CONFIG), allow(CONFIG, "restic:bin/restic")])
        .await;
    assert_eq!(tried.programs(".kube/config"), ["restic"]);
    assert_eq!(of(".kube/other"), None);
    assert_eq!(tried.above(".kube"), Some((CONFIG.into(), false)));
    let row = tried.files.state().rows.pop().unwrap();
    assert!(row.is_file && row.is_there, "{row:?}");
    assert_eq!((row.icon.as_str(), row.trouble.as_str()), ("file", ""));
    // Some hooks of the kernel know only its name.
    let number = tried.number(".kube/config").unwrap();
    tried
        .files
        .heard(vec![note(number, 1, "config".as_ref())])
        .await;
    assert_eq!(tried.files.refused()[0].file, CONFIG);

    for _ in 0..3 {
        replace(".kube/config");
        until("the new file", || {
            of(".kube/config").as_deref() == Some(CONFIG)
        })
        .await;
    }
    fs::remove_file(tried.home(".kube/config")).unwrap();
    tried.files.refresh().await;
    assert!(!tried.files.state().rows.pop().unwrap().is_there);
    write(".kube/config");
    until("a file after nothing", || of(".kube/config").is_some()).await;

    // Behind a link, too.
    write("dotfiles/netrc");
    link(&tried, ".netrc", "dotfiles/netrc");
    tried.does(&[step("add", "~/.netrc")]).await;
    let is_mine = || of("dotfiles/netrc").as_deref() == Some("~/.netrc");
    assert!(is_mine());
    replace("dotfiles/netrc");
    until("the new one behind the link", is_mine).await;

    // Nothing that every shell reads, and nothing that somebody could wait for.
    write(".bashrc");
    assert!(!tried.files.apply(&[step("add", "~/.bashrc")]).await);
    let pipe = rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR;
    let fifo = rustix::fs::FileType::Fifo;
    rustix::fs::mknodat(rustix::fs::CWD, tried.home("pipe"), fifo, pipe, 0).unwrap();
    tried.does(&[step("add", "~/pipe")]).await;
    assert_eq!(of("pipe"), None);
    assert_eq!(
        tried.trouble("~/pipe"),
        "This is neither a folder nor a file."
    );
}

#[tokio::test]
async fn many_links_push_the_real_one_out_of_nothing() {
    let tried = Tried::new(&["dotfiles/config/gh"]).await;
    link(&tried, ".config", "dotfiles/config");
    tried.files.refresh().await;
    let real = "dotfiles/config/gh";
    assert_eq!(tried.thing(real).as_deref(), Some("github-token"));
    for number in 0..MOST_LINKS + 5 {
        let other = format!("evil/{number}");
        fs::create_dir_all(tried.home(&other).join("gh")).unwrap();
        link(&tried, ".config", &other);
        tried.files.refresh().await;
    }
    let all = tried.files.world().kept.led_to["~/.config/gh"].clone();
    assert_eq!(all.len(), MOST_LINKS);
    let next = tried.again().await;
    assert_eq!(next.thing(real).as_deref(), Some("github-token"));
    // One that isn't there any more makes room.
    let last = tried_last(&next);
    fs::remove_dir_all(next.home("evil/3")).unwrap();
    next.files.refresh().await;
    next.files.refresh().await;
    let world = next.files.world();
    assert!(world.kept.led_to["~/.config/gh"].contains(&last));
}

fn tried_last(tried: &Tried) -> PathBuf {
    let place = fs::canonicalize(tried.home(".config/gh")).unwrap();
    assert!(!tried.files.world().kept.led_to["~/.config/gh"].contains(&place));
    place
}

/// `gh gist create` would upload it, and `config*` is open to everybody in the folder of keys.
#[tokio::test]
async fn a_link_brings_nothing_onto_another_list() {
    let tried = Tried::new(&["Documents/Taxes", ".config", "dotfiles/ssh"]).await;
    tried
        .does(&[
            step("add", "~/Documents"),
            allow("~/Documents", "restic:bin/restic"),
        ])
        .await;
    for name in [".config/gh", ".ssh"] {
        link(
            &tried,
            name,
            &tried.home("Documents/Taxes").to_string_lossy(),
        );
        tried.files.refresh().await;
        assert_eq!(
            tried.thing("Documents/Taxes").as_deref(),
            Some("~/Documents"),
            "{name}"
        );
        assert_eq!(tried.programs("Documents/Taxes"), ["restic"]);
    }
    assert!(tried.trouble("ssh-keys").contains("leads into ~/Documents"));
    // Also when it is in the Trash.
    fs::create_dir_all(tried.home(".local/share/Trash/files/Old/2025")).unwrap();
    tried
        .trashes("~/Documents", ".local/share/Trash/files/Old")
        .await;
    let old = tried.home(".local/share/Trash/files/Old/2025");
    link(&tried, ".ssh", &old.to_string_lossy());
    tried.files.refresh().await;
    let old = ".local/share/Trash/files/Old/2025";
    assert_eq!(tried.programs(old), ["restic"]);
    // The owner had it so before the folder around it was protected.
    link(&tried, ".ssh", "dotfiles/ssh");
    tried.files.refresh().await;
    tried.does(&[step("add", "~/dotfiles")]).await;
    assert_eq!(tried.thing("dotfiles/ssh").as_deref(), KEYS);
    assert_eq!(tried.thing("dotfiles").as_deref(), Some("~/dotfiles"));
    // Without the guard, somebody puts another link where the first one led.
    fs::remove_dir(tried.home("dotfiles/ssh")).unwrap();
    link(
        &tried,
        "dotfiles/ssh",
        &tried.home("Documents/Taxes").to_string_lossy(),
    );
    let tried = tried.again().await;
    assert_eq!(tried.programs("Documents/Taxes"), ["restic"]);
}

/// `mv ~/.local/share ~/x` opens the passwords of all apps after the next start.
#[tokio::test]
async fn the_folders_above_keep_their_names() {
    let share = ".local/share";
    let trash = ".local/share/Trash/files";
    let tried = Tried::new(&[".ssh", ".local/share/keyrings", trash]).await;
    let passwords = Some(("passwords".to_owned(), true));
    assert_eq!(tried.above(share), passwords);
    fs::write(tried.home(trash).join("id"), "").unwrap();
    tried.trashes("ssh-keys", &format!("{trash}/id")).await;
    assert_eq!(tried.above(share), passwords);
    assert_eq!(tried.above(trash), Some(("ssh-keys".into(), false)));
    // The Trash is emptied.
    fs::remove_file(tried.home(trash).join("id")).unwrap();
    until("nothing is in the Trash", || tried.above(trash).is_none()).await;
    assert_eq!(tried.above(share), passwords);
    assert_eq!(tried.above(".local"), passwords);

    // Another browser is added and taken off again, as the docs suggest.
    let tried = Tried::new(&[
        ".config/gh",
        ".config/chrome",
        "Work/a/Plans",
        "Work/b/Plans",
    ])
    .await;
    let token = Some(("github-token".to_owned(), true));
    tried.does(&[step("add", "~/.config/chrome")]).await;
    assert_eq!(tried.above(".config"), token);
    tried.does(&[step("open", "~/.config/chrome")]).await;
    assert_eq!(tried.above(".config"), token);
    // The other one goes, and the folder of the owner still counts.
    tried.does(&[step("add", "~/.config/chrome")]).await;
    let thing = "github-token".to_owned();
    tried.does(&[Step::Open { thing }]).await;
    assert_eq!(
        tried.above(".config"),
        Some(("~/.config/chrome".into(), false))
    );
    tried.does(&[step("open", "~/.config/chrome")]).await;
    assert_eq!(tried.above(".config"), None);
    // Who may open the one may not rename the folder that the other one is in, too.
    let restic = allow("~/Work/a/Plans", "restic:bin/restic");
    tried
        .does(&[
            step("add", "~/Work/a/Plans"),
            restic,
            step("add", "~/Work/b/Plans"),
        ])
        .await;
    assert!(tried.above("Work").is_some());
    tried.does(&[step("open", "~/Work/a/Plans")]).await;
    assert_eq!(tried.above("Work"), Some(("~/Work/b/Plans".into(), false)));
}

#[tokio::test]
async fn a_folder_in_the_trash_with_a_protected_one_in_it() {
    let trash = ".local/share/Trash/files";
    let tried = Tried::new(&["Work/Plans", trash]).await;
    let restic = allow("~/Work/Plans", "restic:bin/restic");
    tried.does(&[step("add", "~/Work/Plans"), restic]).await;
    fs::rename(tried.home("Work"), tried.home(trash).join("Work")).unwrap();
    let plans = format!("{trash}/Work/Plans");
    // `apps/explorer/tests/protect.rs` says that Explorer sends this.
    tried.trashes("~/Work/Plans", &plans).await;
    let tried = tried.again().await;
    assert_eq!(tried.programs(&plans), ["restic"]);
    // Nobody finds it any more if that one has another name.
    assert!(tried.above(&format!("{trash}/Work")).is_some());
    // Not everything that Explorer could be made to say.
    for not in [
        "Documents".to_owned(),
        trash.into(),
        format!("{trash}/../../../../.ssh"),
    ] {
        let item = tried.files.home.path.join(&not);
        assert!(
            !tried.files.is_trashed("ssh-keys".into(), item).await,
            "{not}"
        );
    }
    symlink(tried.home("."), tried.home(trash).join("out")).unwrap();
    let out = tried.home(trash).join("out/.config");
    assert!(!tried.files.is_trashed("ssh-keys".into(), out).await);
    // Explorer renames the folder that it is from, and it still belongs to that.
    fs::create_dir_all(tried.home("New/Plans")).unwrap();
    let moved = Step::Move {
        from: "~/Work/Plans".into(),
        to: "~/New/Plans".into(),
    };
    tried.does(&[moved]).await;
    assert_eq!(tried.programs(&plans), ["restic"]);
}

/// A Trash that isn't there right now has lost nothing: a drive is out, or the folder that is kept comes a moment later.
#[tokio::test]
async fn what_is_in_a_trash_that_comes_later() {
    let trash = ".local/share/Trash";
    let tried = Tried::new(&[".ssh", "big/Trash/files", ".local/share"]).await;
    // Also behind a link, which any program can change.
    symlink("../../big/Trash", tried.home(trash)).unwrap();
    let id = format!("{trash}/files/id");
    fs::write(tried.home(&id), "").unwrap();
    tried.trashes("ssh-keys", &id).await;
    let real = "big/Trash/files/id";
    assert_eq!(tried.programs(real).len(), 3);
    link(&tried, trash, "/tmp");
    let tried = tried.again().await;
    assert_eq!(tried.programs(real).len(), 3);

    fs::rename(tried.home("big"), tried.home("away")).unwrap();
    let tried = tried.again().await;
    assert_eq!(tried.thing("away/Trash/files/id"), None);
    fs::rename(tried.home("away"), tried.home("big")).unwrap();
    tried.files.refresh().await;
    assert_eq!(tried.programs(real).len(), 3);
    // It is emptied.
    fs::remove_file(tried.home(real)).unwrap();
    tried.files.refresh().await;
    assert!(tried.files.world().kept.in_trash.is_empty());
}

#[tokio::test]
async fn two_apps_pick_the_same_file() {
    let tried = Tried::new(&["Documents", "other"]).await;
    let file = "Documents/a.pdf";
    for name in [file, "Documents/b.pdf"] {
        fs::write(tried.home(name), "").unwrap();
    }
    fs::hard_link(tried.home(file), tried.home("other/name")).unwrap();
    tried.does(&[step("add", "~/Documents")]).await;
    until("the other name", || tried.thing("other/name").is_some()).await;
    let (one, two) = (Runs::new(), Runs::new());
    tried.picks(file, &one).await;
    tried.picks("Documents/b.pdf", &one).await;
    tried.picks(file, &two).await;
    let both = BTreeSet::from([one.key(), two.key()]);
    assert_eq!(tried.who(file), both);
    assert_eq!(tried.who("Documents/b.pdf"), BTreeSet::from([one.key()]));
    // The next service knows both of them.
    let tried = tried.again().await;
    assert_eq!(tried.who(file), both);
    let first = one.key();
    drop(two);
    until("the end of the second one", || {
        tried.who(file) == BTreeSet::from([first])
    })
    .await;
    // Picked over and over, it is still one file.
    for _ in 0..3 {
        tried.picks(file, &one).await;
    }
    {
        let world = tried.files.world();
        let files = world.running.picked.iter().map(|one| one.files.len());
        assert_eq!(files.sum::<usize>(), 2);
    }
    drop(one);
    until("nobody has it", || tried.who(file).is_empty()).await;
    // It has its second name again, which had to be looked for once more.
    until("the other name again", || {
        tried.thing("other/name").as_deref() == Some("~/Documents")
    })
    .await;
}

#[tokio::test]
async fn an_inner_folder_keeps_its_own_list() {
    let telegram = ".local/share/TelegramDesktop";
    let tdata = format!("{telegram}/tdata");
    let tried = Tried::new(&["Documents/My taxes", &tdata, "other"]).await;
    for (name, other) in [("Documents/My taxes/a", "a"), (&format!("{tdata}/b"), "b")] {
        fs::write(tried.home(name), "").unwrap();
        fs::hard_link(tried.home(name), tried.home("other").join(other)).unwrap();
    }
    let restic = allow("~/Documents/My taxes", "restic:bin/restic");
    tried
        .does(&[step("add", "~/Documents/My taxes"), restic])
        .await;
    until("the other names", || {
        tried.programs("other/a") == ["restic"]
    })
    .await;
    tried
        .does(&[
            step("add", "~/Documents"),
            step("add", &format!("~/{telegram}")),
        ])
        .await;
    let outer = Search {
        list: "~/Documents".into(),
        path: tried.home("Documents"),
        sockets: false,
    };
    tried.files.protect_other_names(&outer);
    assert_eq!(tried.programs("other/a"), ["restic"]);
    let outer = Search {
        list: format!("~/{telegram}"),
        path: tried.home(telegram),
        sockets: false,
    };
    tried.files.protect_other_names(&outer);
    let inner = Search {
        list: "telegram".into(),
        path: tried.home(&tdata),
        sockets: true,
    };
    tried.files.protect_other_names(&inner);
    tried.files.protect_other_names(&outer);
    assert_eq!(tried.thing("other/b").as_deref(), Some("telegram"));
}

/// Something that shows another folder in the place of the keys would open the real ones, if only the next service were asked.
#[tokio::test]
async fn the_old_protection_stays_while_something_is_hidden() {
    let tried = Tried::new(&[".ssh"]).await;
    until("nobody searches", || {
        locked(&tried.files.side).searching == 0
    })
    .await;
    locked(&tried.files.side).before = Some(Before::made_up());
    let looks = |found: Option<Place>, place: &str| {
        let asked = Asked {
            list: place.into(),
            place: "~/.ssh".into(),
            sockets: false,
            at: At::Listed { is_usual: true },
        };
        let mut round = Round::default();
        tried.files.has_looked(&mut round, asked, found);
        tried.files.tell(round);
        locked(&tried.files.side).before.is_some()
    };
    let hidden = || Some(Place::Hidden("Another program shows it.".into()));
    assert!(looks(hidden(), "ssh-keys"));
    assert!(!tried.trouble("ssh-keys").is_empty());
    assert!(looks(None, "ssh-keys"));
    // Many people have a drive that a program shows, and the list for `ssh` has to be the new one.
    assert!(!looks(hidden(), "~/Drive"));
}

/// The next service lets go of the last one's protection only once it has told everything itself.
#[tokio::test]
async fn the_old_protection_stays_until_the_new_one_is_whole() {
    let tried = Tried::new(&[".ssh", "Documents"]).await;
    let is_there = || locked(&tried.files.side).before.is_some();
    tried.rests().await;
    // The kernel doesn't take the keys the first time.
    let changed = doma_protected::Changed {
        some: true,
        drive: true,
    };
    {
        let mut side = locked(&tried.files.side);
        side.before = Some(Before::made_up());
        side.told.say_again(changed);
    }
    tried.seen().fails = true;
    tried.files.refresh().await;
    assert!(is_there());
    // Now it does, and then somebody has looked for second names, too.
    tried.files.refresh().await;
    until("the old one goes", || !is_there()).await;
}

/// Claude Code's `cat`, and two runs of one build script.
async fn with_programs(folders: &[&str]) -> Tried {
    let Tried { computer, .. } = Tried::new(folders).await;
    let made = |pid, file| Made {
        pid,
        parent: fake::CLAUDE + 1,
        file,
        words: &["cat"],
        ..Made::default()
    };
    let script = "/home/amber/shop/target/debug/build/ring-0123456789abcdef/build-script-build";
    let mut all = fake::claude(4000);
    all.extend([
        made(5001, "/nix/store/c-coreutils/bin/cat"),
        made(5002, script),
        made(5003, script),
    ]);
    let reader = Reader::new(fake::proc(computer.folder.path(), &all), vec![]);
    Tried::start(computer, reader).await
}

fn makes(number: u32, pid: i32, name: &str) -> Refusal {
    Refusal {
        what: Hook::Create,
        ..note(number, pid, Path::new(name))
    }
}

#[tokio::test]
async fn nobody_hides_behind_something_harmless() {
    let tried = with_programs(&[".ssh", ".config/gh", "Documents"]).await;
    let keys = tried.number(".ssh").unwrap();
    let id = tried.home(".ssh/id_ed25519");
    // A new file beside the keys brings no balloon, and what comes after it does.
    tried.files.heard(vec![makes(keys, 5002, "x")]).await;
    assert!(tried.loud().is_empty());
    for pid in [5002, 5003, 5002] {
        tried.files.heard(vec![note(keys, pid, &id)]).await;
    }
    assert_eq!(tried.loud(), ["~/.ssh/id_ed25519"]);
    let refused = tried.files.refused();
    let lines: Vec<(Wanted, u32, &str)> = refused
        .iter()
        .map(|one| (one.wanted, one.times, &*one.file))
        .collect();
    assert_eq!(
        lines,
        [
            (Wanted::Open, 3, "~/.ssh/id_ed25519"),
            (Wanted::Make, 1, "x in ~/.ssh")
        ]
    );
    let log = tried.files.guard.log.read(Some(Kind::File)).unwrap();
    assert!(log.iter().any(|line| line.what == "~/.ssh/id_ed25519"));

    // The name of a folder above it. Nobody can be allowed that, so nobody is asked.
    let above = {
        let about = fs::metadata(tried.home(".config")).unwrap();
        tried.seen().above[&(about.dev(), about.ino())].0
    };
    let renames = Refusal {
        what: Hook::Rename,
        ..note(above, 5001, Path::new(".config"))
    };
    tried.files.heard(vec![renames]).await;
    let refused = tried.files.refused().remove(0);
    assert_eq!(
        refused.sentence(),
        "cat wanted to change ~/.config. Claude Code had started it."
    );
    assert!(refused.balloon.is_some() && !refused.can_allow);
    let token = tried.number(".config/gh").unwrap();
    let hosts = tried.home(".config/gh/hosts.yml");
    tried.files.heard(vec![note(token, 5001, &hosts)]).await;
    let refused = tried.files.refused().remove(0);
    assert_eq!(
        (&*refused.file, refused.can_allow),
        ("~/.config/gh/hosts.yml", true)
    );
}

#[tokio::test]
async fn whoever_saves_into_a_folder_of_the_owner_gets_a_balloon() {
    let tried = with_programs(&["Documents"]).await;
    tried.does(&[step("add", "~/Documents")]).await;
    let documents = tried.number("Documents").unwrap();
    let saves = makes(documents, 5001, "letter.odt.new");
    tried.files.heard(vec![saves]).await;
    assert_eq!(tried.loud(), ["letter.odt.new in ~/Documents"]);
    assert!(tried.files.refused()[0].can_allow);
}

/// The list says which ones are for a balloon, however many come with one signal.
#[tokio::test]
async fn two_programs_in_the_same_moment() {
    let tried = with_programs(&[".ssh"]).await;
    let keys = tried.number(".ssh").unwrap();
    let (id, other) = (tried.home(".ssh/id"), tried.home(".ssh/other"));
    let both = vec![note(keys, 5002, &id), note(keys, 5001, &other)];
    tried.files.heard(both).await;
    assert_eq!(tried.loud().len(), 2);
}

/// Thousands of programs that are refused take a thread of their own, and nobody else waits for that.
#[tokio::test]
async fn a_flood_of_refusals_holds_up_nobody() {
    let tried = with_programs(&[".ssh"]).await;
    let keys = tried.number(".ssh").unwrap();
    let id = tried.home(".ssh/id");
    let flood = (0..500).map(|at| note(keys, 5001 + at % 3, &id)).collect();
    let mut heard = std::pin::pin!(tried.files.heard(flood));
    let mut nobody = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(heard.as_mut().poll(&mut nobody).is_pending());
    heard.await;
    let times = tried
        .files
        .refused()
        .iter()
        .map(|one| one.times)
        .sum::<u32>();
    assert_eq!(times, 500);
}

/// An app starts whenever its files are open to everybody, and is never the only one who can't open them.
#[tokio::test]
async fn an_app_in_its_room_while_nix_is_silent() {
    let home = ".local/share/doma/rooms/firefox/home";
    let Tried { computer, .. } = Tried::new(&[home]).await;
    let firefox = |version: &str| {
        let package = Path::new("/nix/store").join(Computer::name(version));
        InRoom {
            app: "firefox".into(),
            name: "Firefox".into(),
            program: package.join("bin/firefox"),
            package: Some(package),
            ..InRoom::default()
        }
    };
    let silent = |computer: &Computer, is_silent| {
        computer.nix.0.lock().unwrap().is_silent = is_silent;
    };
    // Nothing is known, so nothing is protected, and the app isn't either.
    fs::remove_file(computer.folder.path().join("proven.json")).unwrap();
    silent(&computer, true);
    let tried = Tried::start(computer, Reader::default()).await;
    assert_eq!(tried.thing(home), None);
    let (first, second) = (Runs::new(), Runs::new());
    let proof = |tried: &Tried, room: &InRoom| run::is_real(&tried.files.store, room);
    let room = firefox("firefox-162.0");
    assert_eq!(proof(&tried, &room), Proof::Unsure);
    let entered = tried.files.enters(first.key(), room, Proof::Unsure);
    assert_eq!(entered, Ok(false));
    // Nix answers. The app that runs already keeps its files.
    silent(&tried.computer, false);
    until("it is protected", || tried.thing(home).is_some()).await;
    assert_eq!(tried.who(home), BTreeSet::from([first.key()]));

    // Now its files are protected, and a new version comes while Nix is silent.
    tried
        .computer
        .has("firefox-163.0", From::Cache, &["lib/firefox/firefox"], &[]);
    silent(&tried.computer, true);
    let new = firefox("firefox-163.0");
    assert_eq!(proof(&tried, &new), Proof::Unsure);
    let no = says(tried.files.enters(second.key(), new.clone(), Proof::Unsure));
    assert!(
        no.contains("Try again") && no.contains("Control Panel"),
        "{no}"
    );
    silent(&tried.computer, false);
    assert_eq!(proof(&tried, &new), Proof::Real);
    assert_eq!(tried.files.enters(second.key(), new, Proof::Real), Ok(true));

    // The last service still protects them, and this one knows nobody yet: `doma-room` asks again.
    tried.files.world().is_ready = false;
    locked(&tried.files.side).before = Some(Before::made_up());
    let entered = tried
        .files
        .enters(second.key(), firefox("other"), Proof::Unsure);
    assert_eq!(entered, Err(No::Later));
}

#[tokio::test]
async fn a_program_on_the_list_is_the_one_that_runs() {
    let tried = Tried::new(&[]).await;
    let computer = &tried.computer;
    let at = |short: &str, file: &str| format!("/nix/store/{}/{file}", Computer::name(short));
    let writes = |short: &str, file: &str, text: &[u8]| {
        let path = computer.folder.path().join("store");
        let path = path.join(Computer::name(short)).join(file);
        fs::remove_file(&path).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o555)).unwrap();
    };
    let has = |short: &str, files: &[&str]| {
        computer.has(short, From::Cache, files, &[]);
    };
    let wraps = |to: &str| {
        format!("#!/nix/store/x/bin/bash -e\nexport A='b'\nexec -a \"$0\" \"{to}\"  \"$@\" \n")
    };
    has(
        "chromium-150.0",
        &["bin/chromium", "bin/__chromium-suid-sandbox"],
    );
    has("chromium-unwrapped-150.0", &["libexec/chromium/chromium"]);
    let inner = at("chromium-unwrapped-150.0", "libexec/chromium/chromium");
    writes("chromium-150.0", "bin/chromium", wraps(&inner).as_bytes());
    // The small program that Nix makes in place of a script.
    has("tool-2.0", &["bin/tool"]);
    has("tool-unwrapped-2.0", &["bin/tool"]);
    let mut small = elf(true);
    let note = format!(
        "\0# makeCWrapper '{}' \\\n",
        at("tool-unwrapped-2.0", "bin/tool")
    );
    small.extend(note.as_bytes());
    writes("tool-2.0", "bin/tool", &small);
    // A script in Perl, with a wrapper of its own.
    has("exiftool-13.40", &["bin/exiftool", "bin/.exiftool-wrapped"]);
    let script = at("exiftool-13.40", "bin/.exiftool-wrapped");
    writes("exiftool-13.40", "bin/exiftool", wraps(&script).as_bytes());
    let perl = format!("#!{}\nuse strict;\n", at("perl-5.42.0", "bin/perl5.42"));
    writes("exiftool-13.40", "bin/.exiftool-wrapped", perl.as_bytes());
    has("xdg-utils-1.2", &["bin/xdg-open"]);
    writes(
        "xdg-utils-1.2",
        "bin/xdg-open",
        b"#!/nix/store/x/bin/bash\n/nix/store/y/bin/z \"$@\"\nexit 0\n",
    );
    // Its own script says nothing, and its package has the program.
    has(
        "libreoffice-25.8",
        &["bin/soffice", "lib/program/soffice.bin"],
    );
    writes(
        "libreoffice-25.8",
        "bin/soffice",
        b"#!/nix/store/x/bin/bash\n/nix/store/y/bin/z \"$@\"\nexit 0\n",
    );
    for (short, file, line) in [
        ("restic-0.18", "bin/restic", "restic:bin/restic"),
        ("chromium-150.0", "bin/chromium", "chromium-unwrapped:*"),
        ("tool-2.0", "bin/tool", "tool-unwrapped:*"),
        ("libreoffice-25.8", "bin/soffice", "libreoffice:*"),
    ] {
        let seen = tried.files.seen(&at(short, file));
        let program = seen
            .program
            .unwrap_or_else(|| panic!("{short}: {}", seen.why_not));
        assert_eq!(program.to_string(), line);
        // It counts, and doesn't only stand there.
        assert!(!tried.files.store.means(&program).is_empty(), "{line}");
    }
    for (short, file, why) in [
        ("exiftool-13.40", "bin/exiftool", "runs in perl,"),
        ("xdg-utils-1.2", "bin/xdg-open", "runs in bash,"),
    ] {
        let seen = tried.files.seen(&at(short, file));
        assert!(
            seen.program.is_none() && seen.why_not.contains(why),
            "{seen:?}"
        );
    }
}

/// **Keep after restart** shows a copy of a folder in its place. Every program can ask for that and wait for the copy, so it has to be protected
/// before anybody sees it.
#[tokio::test]
async fn a_folder_that_is_kept_is_protected_before_it_is_shown() {
    let tried = Tried::new(&[
        ".ssh",
        ".config/gh",
        "dotfiles/tdata",
        ".local/share/Trash/files/id",
    ])
    .await;
    // What a link leads to and what is in the Trash can be in a folder that is kept, too.
    fs::create_dir(tried.home(".local/share/TelegramDesktop")).unwrap();
    link(
        &tried,
        ".local/share/TelegramDesktop/tdata",
        "../../../dotfiles/tdata",
    );
    until("what the link leads to", || {
        tried.thing("dotfiles/tdata").is_some()
    })
    .await;
    tried
        .trashes("ssh-keys", ".local/share/Trash/files/id")
        .await;
    let kept = tried.files.home.kept.clone();
    let comes = |name: &str| {
        let copy = kept.with_file_name("copy");
        fs::create_dir_all(&copy).unwrap();
        fs::create_dir_all(kept.join(name).parent().unwrap()).unwrap();
        fs::rename(&copy, kept.join(name)).unwrap();
    };
    let in_trash = in_trash(&tried.home(".local/share/Trash/files/id"));
    for (name, thing) in [
        (".ssh", "ssh-keys"),
        (".config/gh", "github-token"),
        ("dotfiles/tdata", "telegram"),
        (".local/share/Trash/files/id", in_trash.as_str()),
    ] {
        comes(name);
        // A whole path stays as it is.
        let place = kept.join(name);
        until(name, || {
            tried.thing(place.to_str().unwrap()).as_deref() == Some(thing)
        })
        .await;
        assert_eq!(tried.thing(name).as_deref(), Some(thing));
    }
    // It isn't there for the owner before it is shown.
    fs::remove_dir(tried.home(".ssh")).unwrap();
    tried.files.refresh().await;
    assert!(!tried.files.state().rows[0].is_there);
}

/// The kernel hears of thousands of folders with code after a start, which can take seconds. Whoever moves a folder of the owner would have to
/// wait for the guard to let go of it, and gets no sign when it does.
#[tokio::test]
async fn nobodys_folder_is_held_while_the_kernel_hears_of_code() {
    let tried = Tried::new(&[".ssh"]).await;
    let is_held = || {
        let held = fs::read_dir("/proc/self/fd").unwrap().flatten();
        let mut places = held.filter_map(|file| fs::read_link(file.path()).ok());
        places.any(|place| place == tried.home(".ssh"))
    };
    tried.rests().await;
    let new = PathBuf::from("/nix/store/new-driver");
    tried.files.world().found.code.insert(new.clone());
    // Telling the kernel takes as long as somebody has this.
    let (is_over, waits) = std::sync::mpsc::channel::<()>();
    let (is_busy, begins) = std::sync::mpsc::channel();
    let kernel = tried.kernel.clone();
    std::thread::spawn(move || {
        let _seen = kernel.seen();
        is_busy.send(()).unwrap();
        let _ = waits.recv();
    });
    begins.recv().unwrap();
    let files = tried.files.clone();
    let look = tokio::spawn(async move { files.refresh().await });
    until("the kernel is told", || {
        tried.files.side.try_lock().is_err()
    })
    .await;
    assert!(!is_held());
    drop(is_over);
    look.await.unwrap();
    assert!(tried.seen().code.contains(&new));
}
