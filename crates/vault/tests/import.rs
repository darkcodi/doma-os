//! Bringing many entries in: twice, from two programs, after changes here, and with a full disk.

use doma_key_import::table;
use doma_keys::{Kind, NewEntry, Secret, field};
use doma_vault::{Entry, Imported, InMemory, Vault};
use jiff::Timestamp;
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOW: u64 = 1_798_000_000_000;

struct Place {
    folder: tempfile::TempDir,
    own: Arc<InMemory>,
    vault: Vault,
}

fn place() -> Place {
    let folder = tempfile::tempdir().unwrap();
    let own = Arc::new(InMemory::default());
    let vault = Vault::new(&folder.path().join("set"), own.clone(), "pc").unwrap();
    Place { folder, own, vault }
}

impl Place {
    /// What is on the disk.
    fn again(&self) -> Vault {
        Vault::open(&self.folder.path().join("set"), self.own.clone(), "pc").unwrap()
    }
}

fn counts(done: &Imported) -> [usize; 4] {
    [done.new, done.changed, done.same, done.deleted]
}

fn at(seconds: i64) -> Option<Timestamp> {
    Some(Timestamp::from_second(seconds).unwrap())
}

/// A login as an export of 1Password has it.
fn of_1password(number: usize, user: &str, password: &str, changed: i64) -> NewEntry {
    let site = format!("https://site-{number}.example/login");
    let mut login = NewEntry::login(
        &format!("Site {number}"),
        &site,
        user,
        Secret::new(password),
    )
    .with(field::FROM, &format!("1password:u{number}"));
    (login.made, login.changed) = (at(1_600_000_000), at(changed));
    login
}

fn only<'a>(vault: &'a Vault, title: &str) -> &'a Entry {
    let mut found = vault
        .entries()
        .filter(|(_, entry)| entry.get(field::TITLE) == Some(title));
    let entry = found.next().unwrap_or_else(|| panic!("{title}")).1;
    assert!(found.next().is_none(), "{title} is there twice");
    entry
}

fn earlier(entry: &Entry) -> Vec<&str> {
    let values = entry.earlier(field::PASSWORD).iter();
    values.filter_map(|value| value.text.as_deref()).collect()
}

#[test]
fn eight_hundred_come_in_within_seconds_and_only_once() {
    let mut there = place();
    let file: Vec<NewEntry> = (0..800)
        .map(|number| {
            let login = of_1password(number, "sam", &format!("pw {number}"), 1_700_000_000);
            login.with(field::NOTE, &"a note ".repeat(20))
        })
        .collect();
    let start = Instant::now();
    assert_eq!(
        counts(&there.vault.import(&file, NOW).unwrap()),
        [800, 0, 0, 0]
    );
    assert_eq!(
        counts(&there.vault.import(&file, NOW + 1).unwrap()),
        [0, 0, 800, 0]
    );
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(there.vault.entries().count(), 800);

    // And it is all on the disk.
    let again = there.again();
    assert_eq!(again.entries().count(), 800);
}

/// Firefox had the same logins, and one more.
#[test]
fn the_same_login_from_another_program_is_the_same_entry() {
    let mut there = place();
    let one = of_1password(1, "sam", "pw", 1_700_000_000);
    there.vault.import(&[one], NOW).unwrap();
    let firefox = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\n\
        \"https://site-1.example\",\"sam\",\"pw\",,,\"{1}\",\"1700000000000\",\"1700000000000\",\"1750000000000\"\n\
        \"https://site-1.example\",\"bot\",\"pw\",,,\"{2}\",\"1700000000000\",\"1700000000000\",\"1750000000000\"\n";
    let read = table(firefox).unwrap();
    assert_eq!(
        counts(&there.vault.import(&read.entries, NOW).unwrap()),
        [1, 0, 1, 0]
    );
    // It keeps its name and its number.
    let own = only(&there.vault, "Site 1");
    assert_eq!(own.get(field::FROM), Some("1password:u1"));

    // The same key from two places.
    let key = |from: &str| {
        NewEntry::ssh_key("PC", Secret::new("made-up"))
            .with(field::FROM, from)
            .with(field::PUBLIC_KEY, "ssh-ed25519 AAAAmadeup")
    };
    let two = [
        key("1password:k"),
        key("ssh:SHA256:x").with(field::PUBLIC_KEY, "ssh-ed25519 AAAAmadeup sam@pc"),
    ];
    assert_eq!(
        counts(&there.vault.import(&two, NOW).unwrap()),
        [1, 0, 1, 0]
    );
}

/// 1Password itself says that these are two, and both numbers have to stay. Another table can't say that.
#[test]
fn two_entries_with_the_same_password_stay_two_if_their_program_says_so() {
    let mut there = place();
    let first = of_1password(1, "sam", "pw", 1_700_000_000);
    let mut second = first.clone();
    second = second.with(field::FROM, "1password:other");
    let both = [first, second];
    assert_eq!(
        counts(&there.vault.import(&both, NOW).unwrap()),
        [2, 0, 0, 0]
    );
    assert_eq!(
        counts(&there.vault.import(&both, NOW).unwrap()),
        [0, 0, 2, 0]
    );
}

#[test]
fn a_newer_file_changes_and_an_older_one_doesnt() {
    let mut there = place();
    let old = of_1password(1, "sam", "one", 1_700_000_000);
    there.vault.import(std::slice::from_ref(&old), NOW).unwrap();
    let mut newer = of_1password(1, "sam", "three", 1_720_000_000);
    newer.earlier = vec![
        (
            field::PASSWORD.into(),
            Secret::new("one"),
            at(1_710_000_000).unwrap(),
        ),
        (
            field::PASSWORD.into(),
            Secret::new("two"),
            at(1_720_000_000).unwrap(),
        ),
    ];
    let done = there
        .vault
        .import(std::slice::from_ref(&newer), NOW)
        .unwrap();
    assert_eq!((counts(&done), done.touched.len()), ([0, 1, 0, 0], 1));
    let own = only(&there.vault, "Site 1");
    assert_eq!(own.get(field::PASSWORD), Some("three"));
    let mut before = earlier(own);
    before.sort_unstable();
    assert_eq!(before, ["one", "two"]);

    // The old file once more: everything in it is known.
    assert_eq!(
        counts(&there.vault.import(&[old], NOW).unwrap()),
        [0, 0, 1, 0]
    );

    // The owner changes it here, and then brings a file that was made before that and has something else.
    let name = there.vault.entries().next().unwrap().0.to_owned();
    there
        .vault
        .change(&name, NOW, |entry, at| {
            entry.set(field::PASSWORD, Some("mine"), at)
        })
        .unwrap();
    let between = of_1password(1, "sam", "between", 1_790_000_000);
    there.vault.import(&[between], NOW + 5).unwrap();
    let own = only(&there.vault, "Site 1");
    assert_eq!(own.get(field::PASSWORD), Some("mine"));
    assert!(earlier(own).contains(&"between"));
}

#[test]
fn what_the_owner_has_changed_taken_away_or_deleted_stays_like_that() {
    let mut there = place();
    let file = [
        of_1password(1, "sam", "one", 1_700_000_000).with(field::NOTE, "remember"),
        of_1password(2, "sam", "two", 1_700_000_000),
    ];
    there.vault.import(&file, NOW).unwrap();
    let names: Vec<String> = ["Site 1", "Site 2"]
        .iter()
        .map(|title| {
            let mut entries = there.vault.entries();
            let found = entries.find(|(_, entry)| entry.get(field::TITLE) == Some(title));
            found.unwrap().0.to_owned()
        })
        .collect();
    there
        .vault
        .change(&names[0], NOW + 1, |entry, at| {
            entry.set(field::TITLE, Some("My site"), at.clone());
            entry.set(field::NOTE, None, at);
        })
        .unwrap();
    there
        .vault
        .change(&names[1], NOW + 1, |entry, at| entry.delete(at))
        .unwrap();
    assert_eq!(
        counts(&there.vault.import(&file, NOW + 2).unwrap()),
        [0, 0, 1, 1]
    );
    let own = only(&there.vault, "My site");
    assert_eq!(own.get(field::NOTE), None);
    assert!(there.vault.get(&names[1]).unwrap().deleted().is_some());

    // The same site from another program isn't what was deleted. Otherwise a second try would bring nothing.
    let other = "name,url,username,password\nSite two,https://site-2.example,sam,two\n";
    let read = table(other).unwrap();
    assert_eq!(
        counts(&there.vault.import(&read.entries, NOW + 3).unwrap()),
        [1, 0, 0, 0]
    );
}

/// Everything goes out as a table, comes in at an empty computer, and goes out again.
#[test]
fn a_table_comes_back_unchanged() {
    let mut there = place();
    let odd = [
        "a \"b\", c",
        "two\nlines\r\n",
        " spaces ",
        "=1+1",
        "ü 🔑",
        ",\"",
        "'",
        "\\n",
    ];
    let mut file: Vec<NewEntry> = odd
        .iter()
        .enumerate()
        .map(|(number, password)| {
            of_1password(number, "sam, \"jr\"", password, 1_700_000_000)
                .with(field::CODE, "otpauth://totp/x?secret=JBSWY3DP")
                .with(field::NOTE, "first\n\"second\"")
        })
        .collect();
    file.push(NewEntry::note("Wi-Fi", Secret::new("x")));
    there.vault.import(&file, NOW).unwrap();
    let (first, left_out) = there.vault.as_table();
    assert_eq!(left_out, 1);

    // Here it doubles nothing.
    let read = table(&first).unwrap();
    assert!(read.left_out.is_empty() && read.remarks.is_empty());
    let own = there.vault.import(&read.entries, NOW).unwrap();
    assert_eq!(counts(&own), [0, 0, odd.len(), 0]);

    let mut other = place();
    let new = other.vault.import(&read.entries, NOW).unwrap();
    assert_eq!(counts(&new), [odd.len(), 0, 0, 0]);
    let (second, _) = other.vault.as_table();
    let sorted = |text: &str| {
        let (head, rows) = text.split_once("\r\n").unwrap();
        assert_eq!(head, "title,url,username,password,otpauth,notes");
        let mut rows: Vec<String> = rows.split("\"\r\n").map(str::to_owned).collect();
        rows.sort();
        rows
    };
    assert_eq!(sorted(&first), sorted(&second));
}

#[test]
fn all_of_it_comes_in_or_nothing() {
    let mut there = place();
    there
        .vault
        .import(&[of_1password(1, "sam", "one", 1_700_000_000)], NOW)
        .unwrap();
    // Nobody can write into one of the 16 folders. That is what a full disk looks like halfway.
    let set = there.folder.path().join("set/entries");
    let blocked = "0123456789abcdef"
        .chars()
        .rfind(|digit| !set.join(digit.to_string()).exists());
    std::fs::write(set.join(blocked.unwrap().to_string()), "in the way").unwrap();
    let mut file: Vec<NewEntry> = (1..200)
        .map(|number| of_1password(number, "sam", "new", 1_710_000_000))
        .collect();
    assert!(there.vault.import(&file, NOW).is_err());
    let left = || -> Vec<_> {
        let folders = std::fs::read_dir(&set).unwrap().flatten();
        let files =
            folders.flat_map(|folder| std::fs::read_dir(folder.path()).into_iter().flatten());
        let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.starts_with('.')).collect()
    };
    assert_eq!(
        left(),
        Vec::<String>::new(),
        "they would fill the disk for good"
    );
    assert_eq!(there.vault.entries().count(), 1);
    assert_eq!(
        only(&there.vault, "Site 1").get(field::PASSWORD),
        Some("one")
    );
    std::fs::remove_file(set.join(blocked.unwrap().to_string())).unwrap();
    let again = there.again();
    assert_eq!(again.entries().count(), 1);
    assert_eq!(only(&again, "Site 1").get(field::PASSWORD), Some("one"));

    // More or larger than what can travel to the other computer.
    let large = NewEntry::note("book", Secret::new("x".repeat(600 << 10)));
    assert!(there.vault.import(&[large], NOW).is_err());
    let many = vec![NewEntry::note("n", Secret::new("x")); 15_001];
    assert!(there.vault.import(&many, NOW).is_err());

    // One that has no place here stops all of it, too.
    file.push(NewEntry::new(
        Kind::Other("removed-computer".into()),
        "laptop",
    ));
    assert!(there.vault.import(&file, NOW).is_err());
    assert_eq!(there.vault.entries().count(), 1);
}

/// It came from Firefox, and has been kept the same as an item of 1Password since then.
#[test]
fn a_file_of_1password_finds_what_is_the_same_as_an_item() {
    let mut there = place();
    let mut login = of_1password(1, "sam", "one", 1_700_000_000);
    login = login.with(field::FROM, "firefox:{1}");
    there.vault.import(&[login], NOW).unwrap();
    let name = there.vault.entries().next().unwrap().0.to_owned();
    there
        .vault
        .change(&name, NOW, |entry, _| {
            entry.note_elsewhere(doma_vault::ITEM, 1, "account/vault/item");
        })
        .unwrap();
    let from = |item: &str, password: &str| {
        let login = of_1password(1, "sam", password, 1_720_000_000);
        login.with(field::FROM, &format!("1password:vault/{item}"))
    };
    let done = there.vault.import(&[from("item", "two")], NOW).unwrap();
    assert_eq!(counts(&done), [0, 1, 0, 0]);
    assert_eq!(
        only(&there.vault, "Site 1").get(field::PASSWORD),
        Some("two")
    );
    // Another item with the same site, name and password is another one there.
    let other = there.vault.import(&[from("other", "two")], NOW).unwrap();
    assert_eq!(counts(&other), [1, 0, 0, 0]);
}

/// The item has moved to another vault at 1Password, and then somebody brings the file from before that.
#[test]
fn an_older_file_finds_an_entry_by_where_it_was_from_before() {
    let mut there = place();
    let old = of_1password(1, "sam", "one", 1_700_000_000);
    there.vault.import(std::slice::from_ref(&old), NOW).unwrap();
    let name = there.vault.entries().next().unwrap().0.to_owned();
    there
        .vault
        .change(&name, NOW, |entry, at| {
            entry.set(field::FROM, Some("1password:other/number"), at.clone());
            entry.set(field::PASSWORD, Some("two"), at);
        })
        .unwrap();
    let done = there.vault.import(&[old], NOW + 1).unwrap();
    assert_eq!(counts(&done), [0, 0, 1, 0]);
    let own = only(&there.vault, "Site 1");
    assert_eq!(own.get(field::FROM), Some("1password:other/number"));
    assert_eq!(own.get(field::PASSWORD), Some("two"));
}

/// Somebody has taken the password away at 1Password, for a passkey. The file still has the one from before.
#[test]
fn a_password_that_is_gone_there_doesnt_count_here() {
    let mut there = place();
    let mut login = NewEntry::new(Kind::Login, "Shop")
        .with(field::WEBSITE, "https://shop.example")
        .with(field::USER, "sam")
        .with(field::FROM, "1password:v/shop");
    (login.made, login.changed) = (at(1_600_000_000), at(1_720_000_000));
    let old = (
        field::PASSWORD.into(),
        Secret::new("before"),
        at(1_710_000_000).unwrap(),
    );
    let older = (
        field::PASSWORD.into(),
        Secret::new("first"),
        at(1_700_000_000).unwrap(),
    );
    login.earlier = vec![older, old];
    let mut second = login.clone().with(field::FROM, "1password:v/other");
    second.earlier.clear();
    there.vault.import(&[login, second.clone()], NOW).unwrap();
    // The next file has one more.
    second.earlier = vec![(
        field::PASSWORD.into(),
        Secret::new("other"),
        at(1_710_000_000).unwrap(),
    )];
    there.vault.import(&[second], NOW + 1).unwrap();
    for (from, before) in [
        ("1password:v/shop", vec!["before", "first"]),
        ("1password:v/other", vec!["other"]),
    ] {
        let mut entries = there.vault.entries();
        let own = entries.find(|(_, entry)| entry.get(field::FROM) == Some(from));
        let own = own.unwrap().1;
        assert_eq!(own.get(field::PASSWORD), None, "{from}");
        assert_eq!(earlier(own), before);
    }
}

/// A file with a key has a name and a comment, and neither says more than what the owner calls the key.
#[test]
fn the_file_of_a_key_doesnt_rename_it() {
    let mut there = place();
    let key = |title: &str, note: &str| {
        NewEntry::ssh_key(title, Secret::new("made-up"))
            .with(field::FROM, "ssh:SHA256:x")
            .with(field::PUBLIC_KEY, "ssh-ed25519 AAAAmadeup")
            .with(field::NOTE, note)
    };
    let mut first = key("Server", "for the backups");
    first.changed = at(1_700_000_000);
    there.vault.import(&[first], NOW).unwrap();
    let file = key("id_ed25519", "sam@pc").moved_from("~/.ssh/id_ed25519");
    there.vault.import(&[file], NOW + 1).unwrap();
    let own = only(&there.vault, "Server");
    assert_eq!(own.get(field::NOTE), Some("for the backups"));
    assert_eq!(own.get(field::WAS_IN), Some("~/.ssh/id_ed25519"));
}

/// What is there already takes no more room, so it doesn't count.
#[test]
fn a_large_file_comes_in_twice_as_well() {
    let mut there = place();
    let file: Vec<NewEntry> = (0..8_000)
        .map(|number| of_1password(number, "sam", "pw", 1_700_000_000))
        .collect();
    let first = there.vault.import(&file, NOW).unwrap();
    assert_eq!(counts(&first), [8_000, 0, 0, 0]);
    let second = there.vault.import(&file, NOW).unwrap();
    assert_eq!(counts(&second), [0, 0, 8_000, 0]);
}

/// 1Password has several addresses in one item, as somebody has typed them. A browser has a login for each.
#[test]
fn a_login_of_a_browser_is_found_by_every_address_of_the_item() {
    let mut there = place();
    let item = of_1password(1, "sam", "pw", 1_700_000_000)
        .with("website 2", "https://Video.example/watch");
    there.vault.import(&[item], NOW).unwrap();
    let chrome = "name,url,username,password,note\n\
        site-1.example,https://site-1.example/,sam,pw,\n\
        video.example,https://video.example/,sam,pw,\n\
        video.example,https://video.example/,bot,pw,\n";
    let read = table(chrome).unwrap();
    let done = there.vault.import(&read.entries, NOW).unwrap();
    assert_eq!(counts(&done), [1, 0, 2, 0]);
    let own = only(&there.vault, "Site 1");
    assert_eq!(own.get("website 2"), Some("https://Video.example/watch"));
}
