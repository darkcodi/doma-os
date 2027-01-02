//! **Move in SSH keys…** from the first look to the empty place of the file: real keys, a real server, the real agent, and a made-up Doma Keys.
//!
//! It is one test, because the settings of `ssh` and the places of the sockets belong to the whole process.

#[path = "../../../crates/key-programs/tests/common/mod.rs"]
mod common;

use common::{Sshd, find, keygen};
use doma_guard::{Answer, Who};
use doma_key_programs::keys::Key;
use doma_key_programs::look::{Look, look};
use doma_key_programs::move_in::{Found, Moved, found, move_in, take_away};
use doma_keys::fake::Fake;
use doma_keys::{Asker, Client, Core, Role, Secret, State, Travel, field};
use doma_keys_service::ssh;
use doma_who::Reader;
use std::fs;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn write(path: &Path, text: &str, mode: u32) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Everything that it starts is below this test, which takes the place of the real window.
fn below_the_window(keys: &Fake) {
    keys.finds_with(|process| {
        let chain = Reader::default().of_pidfd(process.as_fd())?;
        let mut who = Who::of(&chain, String::new());
        who.launched(doma_guard::Launch::Outside);
        for program in &mut who.programs {
            let is_ssh = program.name == "ssh" && program.file.ends_with("/bin/ssh");
            program.of_system = is_ssh;
            if program.pid == std::process::id() as i32 {
                program.part = "doma-keys".into();
            }
        }
        Some(Asker::of(who, Some(process)))
    });
    keys.looks_with(|by| {
        let found = Mutex::new(Look::default());
        look(by.who.programs.first()?.pid, &found);
        serde_json::to_string(&found.into_inner().unwrap()).ok()
    });
}

fn named<'a>(all: &'a [Found], file: &str) -> &'a Found {
    let mut all = all.iter();
    all.find(|found| found.file.ends_with(file)).unwrap()
}

#[test]
fn a_key_leaves_its_file_only_when_nothing_is_lost_by_it() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("home");
    let own = home.join(".ssh");
    let sockets = folder.path().join("sockets");
    let tools = folder.path().join("tools");
    for folder in [&own, &sockets, &tools] {
        fs::create_dir_all(folder).unwrap();
    }
    // `ssh` finds the settings of whoever runs it without asking `HOME`.
    let real = find("ssh");
    let words = format!(
        "#!/bin/sh\ncase \"$*\" in *BatchMode=yes*) [ ! -e {0} ] || . {0} ;; esac\nexec {1} -F {2} \"$@\"\n",
        tools.join("meanwhile").display(),
        real.display(),
        own.join("config").display()
    );
    write(&tools.join("ssh"), &words, 0o755);
    let path = std::env::var("PATH").unwrap();
    for (name, value) in [
        ("PATH", format!("{}:{path}", tools.display())),
        ("HOME", home.display().to_string()),
        ("DOMA_KEYS", sockets.display().to_string()),
        // As in the session.
        ("SSH_AUTH_SOCK", sockets.join("ssh").display().to_string()),
        ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere".into()),
        ("XDG_RUNTIME_DIR", folder.path().display().to_string()),
    ] {
        // SAFETY: this is the only test here, and nothing else runs yet.
        unsafe { std::env::set_var(name, value) };
    }

    let keys = Fake::new();
    keys.serve(&sockets.join("owner"), Role::Window).unwrap();
    below_the_window(&keys);
    let listener = UnixListener::bind(sockets.join("ssh")).unwrap();
    let core: Arc<dyn Core> = Arc::new(keys.clone());
    std::thread::spawn(move || ssh::serve(listener, core));
    let mut window = Client::connect().unwrap();

    let server = Sshd::start(folder.path(), "a", "PerSourcePenalties no");
    let line = server.known_as(&format!("[127.0.0.1]:{}", server.port));
    write(&own.join("known"), &line, 0o644);
    let default = keygen(&own, "id_ed25519", "ed25519", "");
    let work = keygen(&own, "work.2048", "rsa", "a long word");
    let unknown = keygen(&own, "unknown", "ed25519", "");
    let domas = keygen(&own, "doma_ed25519", "ed25519", "");
    fs::copy(&domas, own.join("a-copy")).unwrap();
    write(&own.join("notes"), "not a key", 0o600);
    let open = keygen(&own, "open", "ed25519", "");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o644)).unwrap();
    let port = server.port;
    let known = own.join("known");
    let known = known.display();
    let server_named = |name: &str, more: &str| {
        format!("Host {name}\n  HostName 127.0.0.1\n  Port {port}\n  {more}\n")
    };
    fs::create_dir(own.join("config.d")).unwrap();
    let more = server_named("other", "IdentityFile ~/.ssh/unknown\n  IdentitiesOnly yes");
    write(&own.join("config.d/more.conf"), &more, 0o644);
    let settings = format!(
        "Include config.d/*.conf\n{}{}Host nowhere\n  HostName 127.0.0.1\n  Port 1\n  IdentityFile {}\n\
         Host *\n  UserKnownHostsFile {known}\n  GlobalKnownHostsFile /dev/null\n  IdentityFile {}\n",
        server_named("work", &format!("IdentityFile {}", work.display())),
        server_named("build", ""),
        open.display(),
        default.display(),
    );
    write(&own.join("config"), &settings, 0o600);
    let let_in = |file: &Path| {
        let line = fs::read_to_string(format!("{}.pub", file.display())).unwrap();
        let path = folder.path().join("authorized");
        let there = fs::read_to_string(&path).unwrap_or_default();
        fs::write(path, there + &line).unwrap();
    };
    let_in(&default);
    let_in(&work);

    let all = found(&home);
    let mut files: Vec<_> = all
        .iter()
        .map(|found| found.file.file_name().unwrap().to_str().unwrap())
        .collect();
    files.sort_unstable();
    // Without Doma's own key, whatever it is called.
    assert_eq!(files, ["id_ed25519", "open", "unknown", "work.2048"]);
    let first = named(&all, "id_ed25519");
    assert_eq!(
        (first.name.as_str(), first.kind.as_str()),
        ("id_ed25519", "Ed25519")
    );
    assert!(!first.needs_passphrase && first.why_not.is_none());
    assert!(first.servers.contains(&"build".to_owned()), "{first:?}");
    let work_key = named(&all, "work.2048");
    assert!(work_key.needs_passphrase);
    assert_eq!(work_key.kind, "RSA, 2048 bits");
    assert_eq!(work_key.servers, ["work"]);
    assert_eq!(named(&all, "unknown").servers, ["other"]);
    let open_key = named(&all, "open");
    assert!(
        open_key
            .why_not
            .as_ref()
            .unwrap()
            .contains("Others on this computer")
    );
    let mut moves = |found: &Found, passphrase: Option<&str>| {
        move_in(&mut window, &home, found, passphrase.map(Secret::new))
    };
    assert!(moves(open_key, None).is_err() && open.exists());

    // Before the 24 words.
    let before = fs::read_to_string(&default).unwrap();
    let waits = moves(first, None).unwrap();
    assert!(waits.waits_for_words && !waits.file_is_gone, "{waits:?}");
    assert!(waits.said.contains("24 words"), "{waits:?}");
    assert_eq!(fs::read_to_string(&default).unwrap(), before);
    keys.set_travel(Travel::Together {
        last: None,
        waits: false,
    });

    // The same again, and now it goes.
    let gone: Moved = moves(first, None).unwrap();
    assert_eq!((&gone.id, gone.file_is_gone), (&waits.id, true));
    assert!(
        gone.said.starts_with("build took it from Doma Keys.") || gone.said.contains("took it"),
        "{gone:?}"
    );
    assert!(!default.exists() && own.join("id_ed25519.pub").exists());
    let row = keys
        .rows()
        .into_iter()
        .find(|row| row.id == gone.id)
        .unwrap();
    assert_eq!(
        (row.title.as_str(), row.websites[0].as_str()),
        ("id_ed25519", "127.0.0.1")
    );
    let value = |name| keys.value(&gone.id, name).unwrap();
    assert_eq!(value(field::WAS_IN).reveal(), "~/.ssh/id_ed25519");
    let kept = Key::from_file(value(field::PRIVATE_KEY).reveal()).unwrap();
    assert_eq!(kept.public, Key::from_file(&before).unwrap().public);
    // Nobody was asked twice, and the log says what it was.
    assert!(keys.asked().is_empty());
    assert_eq!(keys.logged().pop().unwrap().answer, Answer::Click);

    // A passphrase that is wrong, and none at all.
    for (passphrase, why) in [
        (None, "has a passphrase"),
        (Some("wrong"), "isn't the passphrase"),
    ] {
        let error = moves(work_key, passphrase).unwrap_err();
        assert!(error.contains(why) && !error.contains("wrong"), "{error}");
    }
    let gone = moves(work_key, Some("a long word")).unwrap();
    assert!(
        gone.file_is_gone && gone.said.starts_with("work took it"),
        "{gone:?}"
    );
    let left = fs::read_dir(folder.path()).unwrap().flatten();
    let left: Vec<_> = left.map(|file| file.file_name()).collect();
    assert!(
        !left
            .iter()
            .any(|name| name.to_string_lossy().starts_with("doma-keys-")),
        "{left:?}"
    );

    // No server lets it in, also not out of its file. So nobody knows that it works from Doma Keys, and only the owner can say that it goes.
    let stays = moves(named(&all, "unknown"), None).unwrap();
    assert!(!stays.file_is_gone && unknown.exists(), "{stays:?}");
    assert!(
        stays.said.contains("No server knows this key: other"),
        "{stays:?}"
    );
    let left = stays.left.unwrap();
    let takes = || take_away(&mut Client::connect().unwrap(), &home, &left);
    // Not if it is another key by now, and not if Doma Keys doesn't have it.
    let key = fs::read(&unknown).unwrap();
    fs::write(&unknown, "another one").unwrap();
    assert!(takes().unwrap_err().contains("has changed meanwhile"));
    fs::write(&unknown, key).unwrap();
    let ids = vec![stays.id.clone()];
    keys.delete(&doma_keys::fake::asker(Role::Window), &ids)
        .unwrap();
    assert!(takes().unwrap_err().contains("isn't in Doma Keys any more"));
    assert!(unknown.exists());
    let mut client = Client::connect().unwrap();
    client.ask(&doma_keys::Request::BringBack { ids }).unwrap();
    let gone = takes().unwrap();
    assert!(gone.file_is_gone && !unknown.exists(), "{gone:?}");
    assert!(own.join("unknown.pub").exists());

    // A server that can't be reached: nobody knows, so the file stays.
    fs::set_permissions(&open, fs::Permissions::from_mode(0o600)).unwrap();
    let all = found(&home);
    let stays = moves(named(&all, "open"), None).unwrap();
    assert!(!stays.file_is_gone && open.exists());
    assert!(
        stays.said.contains("couldn't be tried at nowhere"),
        "{stays:?}"
    );

    // Somebody makes a new key in the same place while the server is asked about the one before.
    let late = keygen(&own, "late", "ed25519", "");
    let_in(&late);
    let other = keygen(folder.path(), "another", "ed25519", "");
    let another = fs::read_to_string(&other).unwrap();
    let more = server_named("late", "IdentityFile ~/.ssh/late\n  IdentitiesOnly yes");
    write(&own.join("config.d/late.conf"), &more, 0o644);
    let meanwhile = format!("mv {} {}\n", other.display(), late.display());
    write(&tools.join("meanwhile"), &meanwhile, 0o644);
    let all = found(&home);
    let stays = moves(named(&all, "late"), None).unwrap();
    fs::remove_file(tools.join("meanwhile")).unwrap();
    assert!(!stays.file_is_gone, "{stays:?}");
    assert!(stays.said.contains("has changed meanwhile"), "{stays:?}");
    assert_eq!(fs::read_to_string(&late).unwrap(), another);
    fs::remove_file(&late).unwrap();

    // The public half of another key is beside it. That one could be the only copy.
    let public = own.join("late.pub");
    let late = keygen(&own, "later", "ed25519", "");
    let beside = own.join("later.pub");
    fs::copy(&public, &beside).unwrap();
    let all = found(&home);
    let error = moves(named(&all, "later"), None).unwrap_err();
    assert!(
        error.contains("later.pub belongs to another key"),
        "{error}"
    );
    assert_eq!(
        fs::read_to_string(&beside).unwrap(),
        fs::read_to_string(&public).unwrap()
    );
    assert!(late.exists());

    // `ssh` asks somebody else for the keys, such as the agent of 1Password. Without its file, this one would be gone for it.
    let elsewhere = keygen(&own, "elsewhere", "ed25519", "");
    let_in(&elsewhere);
    let more = server_named(
        "elsewhere",
        "IdentityFile ~/.ssh/elsewhere\n  IdentityAgent ~/.1password/agent.sock",
    );
    write(&own.join("config.d/elsewhere.conf"), &more, 0o644);
    let all = found(&home);
    let stays = moves(named(&all, "elsewhere"), None).unwrap();
    assert!(!stays.file_is_gone && elsewhere.exists(), "{stays:?}");
    assert!(stays.said.contains("IdentityAgent"), "{stays:?}");
    // Before the first sign-in with Doma Keys, nobody knows the way.
    fs::remove_file(own.join("config.d/elsewhere.conf")).unwrap();
    // SAFETY: nothing else reads or changes it right now.
    unsafe { std::env::remove_var("SSH_AUTH_SOCK") };
    let all = found(&home);
    let stays = moves(named(&all, "elsewhere"), None).unwrap();
    assert!(!stays.file_is_gone && elsewhere.exists(), "{stays:?}");
    assert!(stays.said.contains("sign in again"), "{stays:?}");
    // SAFETY: as above.
    unsafe { std::env::set_var("SSH_AUTH_SOCK", sockets.join("ssh")) };
    // Its line in the settings is gone, so nobody can try it.
    let stays = moves(named(&all, "elsewhere"), None).unwrap();
    assert!(!stays.file_is_gone && elsewhere.exists(), "{stays:?}");
    assert!(
        stays.said.contains("knows no server") && stays.left.is_some(),
        "{stays:?}"
    );

    // While it is locked, and Doma's own.
    keys.set_state(State::Locked);
    assert!(
        moves(named(&all, "open"), None)
            .unwrap_err()
            .contains("locked")
    );
    keys.set_state(State::Open);
    let own_key = Found {
        file: domas.clone(),
        ..named(&all, "open").clone()
    };
    assert!(
        moves(&own_key, None)
            .unwrap_err()
            .contains("Doma's own key")
    );
    let copy = Found {
        file: own.join("a-copy"),
        ..own_key
    };
    assert!(moves(&copy, None).is_err() && domas.exists());
}
