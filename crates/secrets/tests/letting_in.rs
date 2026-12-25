//! docs/TESTING.md, tests 20 and 30, as far as they are about secrets, and docs/SECURITY.md, "Secrets".

mod common;

use common::*;
use doma_secrets::{Access, Error, For, Opened, Reason, RecoveryKey, Replace};
use std::path::Path;

const CREDENTIALS: &[u8] = b"[default]\naws_secret_access_key = wJalrXUtnFEMI\n";

#[test]
fn test_30_files_that_follow_you() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut thinkpad = Computer::new("thinkpad");
    desktop.let_in(&mut thinkpad, &mut host);

    // An encrypted credentials file for both, and a file only for the desktop.
    desktop.write("~/.aws/credentials", CREDENTIALS);
    desktop.write("~/Projects/film/contract.pdf", "for the desktop");
    let secrets = &desktop.secrets;
    secrets
        .encrypt_file(&desktop.home(), "~/.aws/credentials", &For::All)
        .unwrap();
    secrets
        .encrypt_file(
            &desktop.home(),
            "~/Projects/film/contract.pdf",
            &only("desktop"),
        )
        .unwrap();
    assert!(secrets.unfinished().unwrap().is_empty());
    desktop.push(&mut host);

    // Nobody can read the credentials in the repository.
    assert!(host.files.contains_key("secrets/home/.aws/credentials.age"));
    assert!(!contains(&host.files, b"wJalrXUtnFEMI"));
    assert!(!contains(&host.files, b"aws_secret_access_key"));

    thinkpad.get_changes(&host);
    assert_eq!(thinkpad.secrets.files().unwrap(), ["~/.aws/credentials"]);
    let open = |c: &Computer| {
        c.secrets
            .open_file(&c.home(), "~/.aws/credentials", Replace::Never)
    };
    assert_eq!(open(&thinkpad).unwrap(), Opened::Written);
    assert_eq!(thinkpad.read("~/.aws/credentials"), CREDENTIALS);
    assert_eq!(thinkpad.mode("~/.aws/credentials"), 0o600);
    assert_eq!(thinkpad.mode("~/.aws"), 0o700);
    assert!(!thinkpad.home().join("Projects").exists());

    // A third computer can't read them until one of the others allows it.
    let mut nas = Computer::new("nas");
    nas.get_changes(&host);
    assert_eq!(nas.secrets.access().unwrap(), Access::NotAsked);
    let error = open(&nas).unwrap_err();
    assert_eq!(
        error.to_string(),
        "This computer can't open ~/.aws/credentials yet. Allow it from another of your computers, or use your \
         recovery key."
    );
    assert!(!nas.home().join(".aws").exists());
    let mine = nas.secrets.ask("nas").unwrap();
    assert_eq!(
        nas.secrets.access().unwrap(),
        Access::Asking {
            computer: "nas".into(),
            code: mine.code.clone()
        }
    );
    assert!(open(&nas).is_err(), "asking isn't enough");
    nas.push(&mut host);

    thinkpad.get_changes(&host);
    let request = thinkpad.request();
    assert_eq!(
        (request.computer.as_str(), request.reason),
        ("nas", Reason::New)
    );
    assert_eq!(request.code, mine.code);
    let renewed = thinkpad.secrets.allow(&request).unwrap();
    assert_eq!(renewed.renewed, ["secrets/home/.aws/credentials.age"]);
    // What is only for the desktop is none of the nas's business, and none of the thinkpad's.
    assert!(renewed.locked.is_empty() && renewed.damaged.is_empty());
    thinkpad.push(&mut host);

    nas.get_changes(&host);
    assert_eq!(open(&nas).unwrap(), Opened::Written);
    assert_eq!(nas.read("~/.aws/credentials"), CREDENTIALS);
    assert_eq!(
        nas.secrets.access().unwrap(),
        Access::Allowed {
            computer: "nas".into()
        }
    );
    assert!(nas.secrets.asking().unwrap().is_empty());
    assert_eq!(
        nas.secrets.computers().unwrap(),
        ["desktop", "nas", "thinkpad"]
    );

    // The desktop never clicked anything, and trusts the nas because it trusts the thinkpad.
    desktop.get_changes(&host);
    assert!(desktop.secrets.asking().unwrap().is_empty());
    desktop
        .secrets
        .encrypt_password("wifi-home", b"correct horse", &For::All)
        .unwrap();
    desktop.push(&mut host);
    nas.get_changes(&host);
    assert_eq!(nas.password("wifi-home").unwrap(), b"correct horse");
    assert!(nas.secrets.refresh().unwrap().renewed.is_empty());
}

#[test]
fn test_20_a_new_computer_with_the_recovery_key() {
    let mut host = Host::default();
    let (mut old, recovery) = Computer::first("thinkpad");
    old.secrets
        .encrypt_password("wifi-home", b"correct horse", &For::All)
        .unwrap();
    old.secrets
        .encrypt_password("vpn", b"only here", &only("thinkpad"))
        .unwrap();
    old.write("~/.aws/credentials", CREDENTIALS);
    old.secrets
        .encrypt_file(&old.home(), "~/.aws/credentials", &For::All)
        .unwrap();
    old.push(&mut host);
    let words = recovery.words();
    drop(recovery);

    let mut new = Computer::new("thinkpad");
    new.get_changes(&host);
    let typed = RecoveryKey::parse(&words).unwrap();
    let renewed = new.secrets.recover("thinkpad", &typed).unwrap();
    assert_eq!(renewed.renewed.len(), 3);
    assert_eq!(new.password("wifi-home").unwrap(), b"correct horse");
    assert_eq!(new.password("vpn").unwrap(), b"only here");
    assert_eq!(
        new.secrets
            .open_file(&new.home(), "~/.aws/credentials", Replace::Never)
            .unwrap(),
        Opened::Written
    );
    // The key is new. The lost computer took its own with it, and can't read what comes from now on.
    assert_ne!(
        std::fs::read(new.key()).unwrap(),
        std::fs::read(old.key()).unwrap()
    );
    new.secrets
        .encrypt_password("bank", b"new", &For::All)
        .unwrap();
    new.push(&mut host);
    old.get_changes(&host);
    assert_eq!(old.secrets.access().unwrap(), Access::Removed);
    assert_eq!(old.password("bank"), None);
    assert_eq!(old.password("wifi-home"), None);

    // Everything goes on without the recovery key.
    new.restart();
    assert_eq!(new.password("bank").unwrap(), b"new");
    assert!(new.secrets.unfinished().unwrap().is_empty());
    // And it still opens what was added later.
    let mut third = Computer::new("nas");
    third.get_changes(&host);
    third.secrets.recover("nas", &typed).unwrap();
    assert_eq!(third.password("bank").unwrap(), b"new");
}

#[test]
fn test_20_a_new_computer_without_the_key_still_works() {
    let mut host = Host::default();
    let (mut old, _) = Computer::first("desktop");
    old.secrets
        .encrypt_password("tailscale", b"x", &For::All)
        .unwrap();
    old.push(&mut host);

    let mut new = Computer::new("nas");
    new.get_changes(&host);
    let out = new.home().join("nix");
    let list = new
        .secrets
        .for_agenix(&out, Path::new("/persistent/key"))
        .unwrap();
    assert!(list.secrets.is_empty(), "nothing that agenix would fail on");
    assert_eq!(list.locked, ["tailscale"]);
    assert!(new.secrets.asking().unwrap().is_empty());
    assert!(matches!(
        new.secrets.encrypt_password("wifi", b"x", &For::All),
        Err(Error::NotAllowed(_))
    ));
    assert!(!new.secrets.list().unwrap()[0].opens_here);
}

#[test]
fn a_wrong_recovery_key_opens_nothing_and_changes_nothing() {
    let mut host = Host::default();
    let (mut old, _) = Computer::first("desktop");
    old.secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    old.push(&mut host);
    let mut new = Computer::new("nas");
    new.get_changes(&host);
    let error = new
        .secrets
        .recover("nas", &RecoveryKey::generate())
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "That isn't the recovery key of this profile."
    );
    assert_eq!(new.repository(), host.files);
}

#[test]
fn a_profile_without_secrets_says_so() {
    let mut computer = Computer::new("desktop");
    let secrets = &mut computer.secrets;
    assert_eq!(secrets.access().unwrap(), Access::NotSetUp);
    assert!(matches!(
        secrets.encrypt_password("wifi", b"x", &For::All),
        Err(Error::NotSetUp)
    ));
    assert!(matches!(secrets.ask("desktop"), Err(Error::NotSetUp)));
    assert!(matches!(
        secrets.recover("desktop", &RecoveryKey::generate()),
        Err(Error::NotSetUp)
    ));
    assert!(secrets.list().unwrap().is_empty());
    assert!(computer.repository().is_empty(), "looking writes nothing");

    let recovery = RecoveryKey::generate();
    computer.secrets.set_up("desktop", &recovery).unwrap();
    assert!(matches!(
        computer.secrets.set_up("desktop", &recovery),
        Err(Error::AlreadySetUp)
    ));
}

#[test]
fn every_installation_has_a_key_of_its_own_and_only_its_owner_can_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let (mut a, _) = Computer::first("a");
    let key = std::fs::read_to_string(a.key()).unwrap();
    assert!(key.contains("AGE-SECRET-KEY-PQ-1"));
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&a.key()), 0o600);
    assert_eq!(mode(a.key().parent().unwrap()), 0o700);
    assert!(!contains(
        &a.repository(),
        key.lines().last().unwrap().as_bytes()
    ));
    a.restart();
    assert_eq!(std::fs::read_to_string(a.key()).unwrap(), key);
    assert_ne!(
        std::fs::read_to_string(Computer::new("b").key()).unwrap(),
        key
    );

    // A key that others can read is refused, with the way out.
    std::fs::set_permissions(a.key(), PermissionsExt::from_mode(0o644)).unwrap();
    let error = doma_secrets::Secrets::open(&a.repo(), &a.key()).unwrap_err();
    assert!(error.to_string().contains("chmod 600"), "{error}");
}

#[test]
fn the_key_never_goes_into_the_repository() {
    let computer = Computer::new("desktop");
    for place in ["key", "secrets/key", "../repo/deep/new/key"] {
        let error = doma_secrets::Secrets::open(&computer.repo(), &computer.repo().join(place))
            .unwrap_err();
        assert!(error.to_string().contains("inside your repository"));
    }
    assert!(computer.repository().is_empty());
}

#[test]
fn a_secret_for_one_computer() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut thinkpad = Computer::new("thinkpad");
    desktop.let_in(&mut thinkpad, &mut host);

    let secrets = &desktop.secrets;
    secrets
        .encrypt_password("vpn", b"shared", &For::All)
        .unwrap();
    secrets
        .encrypt_password("vpn", b"for the thinkpad", &only("thinkpad"))
        .unwrap();
    let error = secrets
        .encrypt_password("vpn", b"x", &only("nas"))
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "nas can't read secrets yet. Allow it first, and then choose what it gets."
    );
    desktop.push(&mut host);
    thinkpad.get_changes(&host);

    // The computer's own one wins, as everywhere in a profile. And the desktop can't read back what it wrote.
    assert_eq!(desktop.password("vpn").unwrap(), b"shared");
    assert_eq!(thinkpad.password("vpn").unwrap(), b"for the thinkpad");
    let list = desktop.secrets.list().unwrap();
    let own = &list[1];
    assert_eq!(own.path, "hosts/thinkpad/secrets/vpn.age");
    assert_eq!(own.can_read, ["thinkpad"]);
    assert_eq!(own.computer.as_deref(), Some("thinkpad"));
    assert!(!own.opens_here);
    assert_eq!(list[0].can_read, ["desktop", "thinkpad"]);

    // Installed again and allowed by the desktop: shared secrets open, its own ones need the recovery key.
    let mut again = Computer::new("thinkpad");
    again.get_changes(&host);
    again.secrets.ask("thinkpad").unwrap();
    again.push(&mut host);
    desktop.get_changes(&host);
    let request = desktop.request();
    assert_eq!(request.reason, Reason::SameName);
    let renewed = desktop.secrets.allow(&request).unwrap();
    assert_eq!(renewed.renewed, ["secrets/vpn.age"]);
    assert_eq!(renewed.locked, ["hosts/thinkpad/secrets/vpn.age"]);
    desktop.push(&mut host);
    again.get_changes(&host);
    assert!(again.password("vpn").is_none());
    let renewed = again.secrets.recover("thinkpad", &recovery).unwrap();
    assert_eq!(renewed.renewed, ["hosts/thinkpad/secrets/vpn.age"]);
    assert_eq!(again.password("vpn").unwrap(), b"for the thinkpad");
}

#[test]
fn a_new_recovery_key_replaces_the_old_one() {
    let mut host = Host::default();
    let (mut desktop, old) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    desktop
        .secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    let new = RecoveryKey::generate();
    let renewed = desktop.secrets.change_recovery_key(&new).unwrap();
    assert_eq!(renewed.renewed, ["secrets/wifi.age"]);
    desktop.push(&mut host);

    let mut third = Computer::new("third");
    third.get_changes(&host);
    assert!(matches!(
        third.secrets.recover("third", &old),
        Err(Error::WrongRecoveryKey)
    ));
    third.secrets.recover("third", &new).unwrap();
    assert_eq!(third.password("wifi").unwrap(), b"x");
    // The new key has signed everybody who was there when it was made.
    assert!(third.secrets.asking().unwrap().is_empty());
    assert_eq!(
        third.secrets.computers().unwrap(),
        ["desktop", "nas", "third"]
    );
    third.push(&mut host);
    let error = desktop.secrets.change_recovery_key(&old).unwrap_err();
    assert!(error.to_string().contains("Make a new one"), "{error}");
    assert_eq!(desktop.password("wifi").unwrap(), b"x");

    // The nas takes both in without a question.
    nas.get_changes(&host);
    assert!(nas.secrets.notices().unwrap().is_empty());
    assert!(nas.secrets.asking().unwrap().is_empty());
    assert_eq!(
        nas.secrets.computers().unwrap(),
        ["desktop", "nas", "third"]
    );
}

#[test]
fn a_computer_gets_another_name() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut nas = Computer::new("nas");
    desktop.let_in(&mut nas, &mut host);
    nas.secrets
        .encrypt_password("raid", b"x", &only("nas"))
        .unwrap();
    nas.push(&mut host);

    nas.secrets.rename_computer("nas", "cellar").unwrap();
    // Between these two steps, nothing that belongs to it may get lost.
    assert!(nas.secrets.refresh().unwrap().renewed.is_empty());
    std::fs::rename(
        nas.repo().join("hosts/nas"),
        nas.repo().join("hosts/cellar"),
    )
    .unwrap();
    assert!(nas.secrets.refresh().unwrap().renewed.is_empty());
    assert_eq!(nas.password("raid").unwrap(), b"x");
    nas.push(&mut host);

    desktop.get_changes(&host);
    assert!(desktop.secrets.asking().unwrap().is_empty());
    assert_eq!(desktop.secrets.computers().unwrap(), ["cellar", "desktop"]);
    assert!(
        desktop
            .secrets
            .rename_computer("cellar", "desktop")
            .is_err()
    );
    // A computer let in afterwards can check it as well.
    let mut third = Computer::new("third");
    desktop.let_in(&mut third, &mut host);
    assert_eq!(
        third.secrets.computers().unwrap(),
        ["cellar", "desktop", "third"]
    );
}

#[test]
fn with_nothing_to_do_nothing_changes() {
    let mut host = Host::default();
    let (mut desktop, _) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    desktop.push(&mut host);
    let (mut thinkpad, mut nas) = (Computer::new("thinkpad"), Computer::new("nas"));
    desktop.let_in(&mut thinkpad, &mut host);
    thinkpad.let_in(&mut nas, &mut host);
    desktop.get_changes(&host);
    for computer in [&desktop, &thinkpad, &nas] {
        computer.secrets.refresh().unwrap();
        computer.secrets.asking().unwrap();
        computer.secrets.list().unwrap();
        assert!(computer.repository() == host.files, "{}", computer.name);
    }
}

#[test]
fn a_list_that_got_lost_isnt_a_fresh_start() {
    let (desktop, _) = Computer::first("desktop");
    desktop
        .secrets
        .encrypt_password("wifi", b"x", &For::All)
        .unwrap();
    std::fs::remove_file(desktop.repo().join(KEYS)).unwrap();
    let error = desktop.secrets.read_password("wifi").unwrap_err();
    assert_eq!(
        error.to_string(),
        "secrets/keys.toml is missing, although there are secrets. Bring back an earlier version of it."
    );
    assert_eq!(desktop.secrets.notices().unwrap(), [error.to_string()]);
    // The owner has the last word. What this computer can open is safe with a new list, too.
    let new = RecoveryKey::generate();
    let renewed = desktop.secrets.set_up("desktop", &new).unwrap();
    assert_eq!(renewed.renewed, ["secrets/wifi.age"]);
    assert_eq!(desktop.password("wifi").unwrap(), b"x");
}

#[test]
fn installed_again_with_the_recovery_key_it_still_knows_the_others() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);

    // Twice, because the first new installation has signed what the second one goes by.
    for round in ["once", "twice"] {
        let mut again = Computer::new("desktop");
        again.get_changes(&host);
        again.secrets.recover("desktop", &recovery).unwrap();
        assert!(again.secrets.asking().unwrap().is_empty());
        assert_eq!(again.secrets.computers().unwrap(), ["desktop", "laptop"]);
        again
            .secrets
            .encrypt_password(round, b"x", &For::All)
            .unwrap();
        again.push(&mut host);
        laptop.get_changes(&host);
        assert_eq!(laptop.password(round).unwrap(), b"x");
        assert!(laptop.secrets.notices().unwrap().is_empty());
        assert!(laptop.secrets.asking().unwrap().is_empty());
        assert_eq!(laptop.secrets.computers().unwrap(), ["desktop", "laptop"]);
    }
    desktop.get_changes(&host);
    assert_eq!(desktop.secrets.access().unwrap(), Access::Removed);
}

#[test]
fn the_recovery_key_still_vouches_after_a_rename() {
    let mut host = Host::default();
    let (mut desktop, recovery) = Computer::first("desktop");
    desktop.push(&mut host);
    let mut laptop = Computer::new("laptop");
    desktop.let_in(&mut laptop, &mut host);
    // Once by itself, and once by another computer.
    desktop
        .secrets
        .rename_computer("desktop", "studio")
        .unwrap();
    desktop.push(&mut host);
    laptop.get_changes(&host);
    laptop.secrets.rename_computer("studio", "cellar").unwrap();
    laptop.push(&mut host);

    let mut third = Computer::new("third");
    third.get_changes(&host);
    third.secrets.recover("third", &recovery).unwrap();
    assert!(third.secrets.asking().unwrap().is_empty());
    assert_eq!(
        third.secrets.computers().unwrap(),
        ["cellar", "laptop", "third"]
    );
}
