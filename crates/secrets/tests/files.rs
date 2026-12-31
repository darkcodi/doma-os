//! docs/PROFILES.md, "Files in your repository", for files that are encrypted.

mod common;

use common::*;
use doma_secrets::{Error, For, Opened, Replace, is_leftover};
use std::os::unix::fs::{PermissionsExt, symlink};

fn encrypt(computer: &Computer, path: &str) -> bool {
    computer
        .secrets
        .encrypt_file(&computer.home(), path, &For::All)
        .unwrap()
}

fn open(computer: &Computer, path: &str, replace: Replace) -> Opened {
    computer
        .secrets
        .open_file(&computer.home(), path, replace)
        .unwrap()
}

/// Two computers that trust each other and have the same repository.
fn two() -> (Computer, Computer) {
    let mut host = Host::default();
    let (mut a, _) = Computer::first("a");
    a.push(&mut host);
    let mut b = Computer::new("b");
    a.let_in(&mut b, &mut host);
    (a, b)
}

fn send(from: &Computer, to: &Computer) {
    to.set_repository(&from.repository());
}

#[test]
fn any_content_and_any_name_arrives_as_it_was() {
    let (a, b) = two();
    let large: Vec<u8> = (0..3_000_000u32)
        .map(|i| (i.wrapping_mul(i) >> 7) as u8)
        .collect();
    let long = format!("~/{}", "n".repeat(251));
    let cases: [(&str, &[u8]); 9] = [
        ("~/empty", b""),
        ("~/no newline", b"x"),
        ("~/.hidden/deep/er/file", b"\0\xff binary \r\n"),
        ("~/Fotos/Käthe 📷.jpg", b"unicode"),
        ("~/quote\"$(id)`'\\.txt", b"shell"),
        ("~/key.age", b"already looks encrypted"),
        ("~/-rf", b"dash"),
        ("~/large", &large),
        (&long, b"as long as a name can be here"),
    ];
    for (path, content) in cases {
        a.write(path, content);
        assert!(encrypt(&a, path), "{path}");
    }
    send(&a, &b);
    let mut names: Vec<&str> = cases.iter().map(|(path, _)| *path).collect();
    names.sort();
    assert_eq!(b.secrets.files().unwrap(), names);
    for (path, content) in cases {
        assert_eq!(open(&b, path, Replace::Never), Opened::Written, "{path}");
        assert!(b.read(path) == content, "{path}");
        assert_eq!(b.mode(path), 0o600, "{path}");
        assert!(content.len() < 5 || !contains(&a.repository(), content));
    }
    assert!(!files(&b.home()).keys().any(|name| is_leftover(name)));
}

/// Whoever looks at a file before it goes into the home folder writes exactly what was looked at.
#[test]
fn a_file_can_be_looked_at_before_it_is_opened() {
    let (a, recovery) = Computer::first("a");
    a.write("~/.aws/credentials", "all");
    symlink("elsewhere", a.home().join("link")).unwrap();
    assert!(encrypt(&a, "~/.aws/credentials") && encrypt(&a, "~/link"));
    a.write("~/.aws/credentials", "mine");
    let only = For::Computer("a".into());
    let done = &a.secrets;
    done.encrypt_file(&a.home(), "~/.aws/credentials", &only)
        .unwrap();
    let all = done.stored("a", |_| true).unwrap();
    let names: Vec<(&str, bool)> = all.iter().map(|one| (&*one.name, one.is_link)).collect();
    assert_eq!(names, [("~/.aws/credentials", false), ("~/link", true)]);
    assert_eq!(*done.open_stored(&all[0], None).unwrap(), b"mine");
    assert_eq!(*done.open_stored(&all[1], None).unwrap(), b"elsewhere");
    let others = done.stored("b", |name| name != "~/link").unwrap();
    assert_eq!(others.len(), 1);

    // A new computer that hasn't been let in, with the words of the owner.
    let new = Computer::new("a");
    new.set_repository(&files(&a.repo()));
    let there = new.secrets.stored("a", |_| true).unwrap();
    assert!(new.secrets.open_stored(&there[0], None).is_err());
    let opened = new.secrets.open_stored(&there[0], Some(&recovery));
    assert_eq!(*opened.unwrap(), b"mine");
    assert!(!format!("{:?}", there[0]).contains("bytes"));

    assert!(done.is_stored(&a.home(), "~/.aws/credentials").unwrap());
    assert!(done.is_stored(&a.home(), "~/link").unwrap());
    std::fs::write(a.home().join(".aws/credentials"), "new").unwrap();
    assert!(!done.is_stored(&a.home(), "~/.aws/credentials").unwrap());
    assert!(!done.is_stored(&a.home(), "~/none").unwrap());
}

#[test]
fn the_same_content_is_no_change() {
    let (a, b) = two();
    a.write("~/note", "one");
    assert!(encrypt(&a, "~/note"));
    let before = a.repository();
    assert!(!encrypt(&a, "~/note"));
    // Saved again, with nothing new in it.
    a.write("~/note", "one");
    assert!(!encrypt(&a, "~/note"));
    assert_eq!(a.repository(), before);
    send(&a, &b);
    assert_eq!(open(&b, "~/note", Replace::Never), Opened::Written);
    assert!(!encrypt(&b, "~/note"));
    assert_eq!(open(&b, "~/note", Replace::Never), Opened::Unchanged);

    a.write("~/note", "two");
    assert!(encrypt(&a, "~/note"));
    assert!(a.secrets.encrypt_password("wifi", b"x", &For::All).unwrap());
    assert!(!a.secrets.encrypt_password("wifi", b"x", &For::All).unwrap());
}

#[test]
fn a_file_that_was_here_before_is_never_replaced_without_asking() {
    let (a, b) = two();
    a.write("~/.netrc", "from a");
    encrypt(&a, "~/.netrc");
    send(&a, &b);
    b.write("~/.netrc", "mine");
    for replace in [Replace::Never, Replace::IfItIs(b"what b had once")] {
        assert_eq!(open(&b, "~/.netrc", replace), Opened::Differs);
        assert_eq!(b.read("~/.netrc"), b"mine");
    }
    assert_eq!(open(&b, "~/.netrc", Replace::Always), Opened::Written);
    assert_eq!(b.read("~/.netrc"), b"from a");

    // A new version comes, and nobody has touched the file since the last one was opened.
    a.write("~/.netrc", "second");
    encrypt(&a, "~/.netrc");
    let before = b.repository()["secrets/home/.netrc.age"].clone();
    send(&a, &b);
    let last = b
        .secrets
        .decrypt("secrets/home/.netrc.age", &before)
        .unwrap();
    assert_eq!(
        open(&b, "~/.netrc", Replace::IfItIs(&last)),
        Opened::Written
    );
    assert_eq!(b.read("~/.netrc"), b"second");
    assert_eq!(b.mode("~/.netrc"), 0o600);
}

#[test]
fn only_the_owner_can_read_an_opened_file() {
    let (a, b) = two();
    a.write("~/key", "x");
    encrypt(&a, "~/key");
    send(&a, &b);
    // It was there already, with the right content, for everybody to read.
    b.write("~/key", "x");
    let file = b.home().join("key");
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap();
    assert_eq!(open(&b, "~/key", Replace::Never), Opened::Unchanged);
    assert_eq!(b.mode("~/key"), 0o600);
}

#[test]
fn a_program_can_still_be_run() {
    let (a, b) = two();
    a.write("~/bin/deploy", "#!/bin/sh\n");
    let file = a.home().join("bin/deploy");
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
    assert!(encrypt(&a, "~/bin/deploy"));
    // Git keeps this one bit of a file's mode, so it is on the encrypted file.
    let mode = |c: &Computer| {
        std::fs::metadata(c.repo().join("secrets/home/bin/deploy.age"))
            .unwrap()
            .permissions()
            .mode()
    };
    assert_eq!(mode(&a) & 0o111, 0o111);
    a.secrets.remove_computer("b").unwrap();
    assert_eq!(mode(&a) & 0o111, 0o111, "also after encrypting again");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(open(&a, "~/bin/deploy", Replace::Never), Opened::Written);
    assert_eq!(a.mode("~/bin/deploy"), 0o700);
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o600)).unwrap();
    assert!(encrypt(&a, "~/bin/deploy"), "taking it away is a change");
    assert_eq!(mode(&a) & 0o111, 0);
    drop(b);
}

#[test]
fn a_symbolic_link_is_only_a_link() {
    let (a, b) = two();
    a.write("~/private/real", "the file behind it");
    let link = |c: &Computer| c.home().join(".config/app");
    std::fs::create_dir(a.home().join(".config")).unwrap();
    symlink("../private/real", link(&a)).unwrap();
    assert!(encrypt(&a, "~/.config/app"));
    assert!(!encrypt(&a, "~/.config/app"));
    let names: Vec<_> = a.repository().into_keys().collect();
    assert_eq!(names, [KEYS, "secrets/links/.config/app.age"]);
    assert!(!contains(&a.repository(), b"private/real"));

    send(&a, &b);
    assert_eq!(open(&b, "~/.config/app", Replace::Never), Opened::Written);
    let target = std::fs::read_link(link(&b)).unwrap();
    assert_eq!(target.to_str().unwrap(), "../private/real");
    assert!(!b.home().join("private").exists());
    assert_eq!(open(&b, "~/.config/app", Replace::Never), Opened::Unchanged);

    // It becomes an ordinary file. The link doesn't stay behind, and the file behind it isn't touched.
    std::fs::remove_file(link(&a)).unwrap();
    a.write("~/.config/app", "a file now");
    assert!(encrypt(&a, "~/.config/app"));
    let names: Vec<_> = a.repository().into_keys().collect();
    assert_eq!(names, ["secrets/home/.config/app.age", KEYS]);
    b.write("~/private/real", "b's own");
    send(&a, &b);
    assert_eq!(open(&b, "~/.config/app", Replace::Never), Opened::Differs);
    assert_eq!(open(&b, "~/.config/app", Replace::Always), Opened::Written);
    assert_eq!(b.read("~/.config/app"), b"a file now");
    assert_eq!(b.read("~/private/real"), b"b's own");
}

#[test]
fn what_isnt_a_file_is_refused_in_plain_words() {
    let (a, b) = two();
    std::fs::create_dir(a.home().join("folder")).unwrap();
    let error = |path| {
        a.secrets
            .encrypt_file(&a.home(), path, &For::All)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(error("~/missing"), "There is no file ~/missing.");
    assert_eq!(
        error("~/folder"),
        "~/folder is a folder. Only the files in it can be encrypted."
    );
    let socket = std::os::unix::net::UnixListener::bind(a.home().join("socket")).unwrap();
    assert_eq!(
        error("~/socket"),
        "~/socket isn't an ordinary file, so it can't be encrypted."
    );
    drop(socket);
    assert!(matches!(
        a.secrets.open_file(&a.home(), "~/x", Replace::Never),
        Err(Error::NotFound(_))
    ));

    // A folder is in the way, or a file where a folder has to be.
    a.write("~/folder2/x", "x");
    encrypt(&a, "~/folder2/x");
    send(&a, &b);
    b.write("~/folder2", "a file");
    let error = b
        .secrets
        .open_file(&b.home(), "~/folder2/x", Replace::Always)
        .unwrap_err();
    assert!(error.to_string().contains("a file and not a folder"));
    std::fs::remove_file(b.home().join("folder2")).unwrap();
    std::fs::create_dir_all(b.home().join("folder2/x/y")).unwrap();
    assert!(
        b.secrets
            .open_file(&b.home(), "~/folder2/x", Replace::Always)
            .is_err()
    );
    assert!(b.home().join("folder2/x/y").exists());
}

#[test]
fn excluding_a_file_takes_it_out_of_the_repository_only() {
    let (a, _b) = two();
    a.write("~/.aws/credentials", "x");
    encrypt(&a, "~/.aws/credentials");
    let remove = || {
        a.secrets
            .remove_file("~/.aws/credentials", &For::All)
            .unwrap()
    };
    assert!(remove());
    assert!(!remove());
    assert_eq!(a.read("~/.aws/credentials"), b"x");
    assert_eq!(a.repository().into_keys().collect::<Vec<_>>(), [KEYS]);
    assert!(!a.repo().join("secrets/home").exists());
}

#[test]
fn names_for_wifi_passwords() {
    let (a, _b) = two();
    let name = a.secrets.password_name("Café Net").unwrap();
    assert_eq!(name, "caf-net");
    a.secrets.encrypt_password(&name, b"x", &only("b")).unwrap();
    assert_eq!(a.secrets.password_name("Café Net").unwrap(), "caf-net-2");
    assert!(a.secrets.remove_password(&name, &only("b")).unwrap());
    assert_eq!(a.secrets.password_name("Café Net").unwrap(), "caf-net");
}

#[test]
fn an_older_version_of_a_file_can_be_read() {
    let (a, _b) = two();
    a.write("~/note", "old");
    encrypt(&a, "~/note");
    let old = a.repository()["secrets/home/note.age"].clone();
    a.write("~/note", "new");
    encrypt(&a, "~/note");
    let content = a.secrets.decrypt("secrets/home/note.age", &old).unwrap();
    assert_eq!(*content, b"old");
    assert_eq!(*a.secrets.read_file("~/note").unwrap(), b"new");
}

#[test]
fn a_version_that_this_computer_cant_open_is_never_replaced_by_the_older_one() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);
    let path = "~/.aws/credentials";
    let store = |c: &Computer| c.secrets.encrypt_file(&c.home(), path, &For::All);
    laptop.write(path, "v1");
    store(&laptop).unwrap();
    laptop.secrets.remove_computer("desktop").unwrap();
    laptop.push(&mut host);

    // The recovery key can't vouch for the laptop now, because only the desktop has let it in.
    let mut new = Computer::new("new");
    new.get_changes(&host);
    new.secrets.recover("new", &recovery).unwrap();
    assert_eq!(new.request().computer, "laptop");
    new.write(path, "v2");
    assert!(store(&new).unwrap());
    new.push(&mut host);

    // The laptop still has the old one, and stores its files as before every commit.
    laptop.get_changes(&host);
    let error = store(&laptop).unwrap_err();
    assert!(matches!(&error, Error::Unseen(name) if name == path));
    assert!(error.to_string().contains("wasn't replaced"), "{error}");
    // Nor by a link in its place.
    std::fs::remove_file(laptop.home().join(".aws/credentials")).unwrap();
    std::os::unix::fs::symlink("/x", laptop.home().join(".aws/credentials")).unwrap();
    assert!(matches!(store(&laptop), Err(Error::Unseen(_))));
    assert_eq!(laptop.repository(), host.files);
    assert_eq!(*new.secrets.read_file(path).unwrap(), b"v2");

    // Once it is allowed, everything goes on.
    new.secrets.allow(&new.request()).unwrap();
    new.push(&mut host);
    laptop.get_changes(&host);
    std::fs::remove_file(laptop.home().join(".aws/credentials")).unwrap();
    laptop.write(path, "v3");
    assert!(store(&laptop).unwrap());
    assert_eq!(*new.secrets.read_file(path).unwrap(), b"v2");
}

#[test]
fn what_the_owner_means_to_replace_is_replaced() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);
    // A file for the laptop alone, which the desktop never gets to see.
    for content in ["one", "two"] {
        desktop.write("~/note", content);
        desktop
            .secrets
            .encrypt_file(&desktop.home(), "~/note", &only("laptop"))
            .unwrap();
        desktop.push(&mut host);
        laptop.get_changes(&host);
        let found = laptop.secrets.read_file("~/note").unwrap();
        assert_eq!(*found, content.as_bytes());
    }
    // A password that somebody typed just now, over one that only opens elsewhere.
    let other = Computer::first("other").0;
    let typed = |c: &Computer, text: &[u8]| c.secrets.encrypt_password("wifi", text, &For::All);
    typed(&other, b"old").unwrap();
    laptop.put("secrets/wifi.age", &other.repository()["secrets/wifi.age"]);
    assert!(typed(&laptop, b"new").unwrap());
    assert_eq!(laptop.password("wifi").unwrap(), b"new");
}
