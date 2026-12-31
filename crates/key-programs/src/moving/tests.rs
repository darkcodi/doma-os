use super::*;
use doma_guard::Answer;
use doma_keys::fake::Fake;
use doma_keys::{Id, Role, State, Travel, github};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::PathBuf;
use tempfile::TempDir;

const TOKEN: &str = "gho_madeup12345";
const HOSTS: &str = "# Mine\ngithub.example.com:\n    oauth_token: gho_of_work\n    user: sam\ngithub.com:\n    users:\n        sam:\n            oauth_token: gho_madeup12345\n    git_protocol: https # for now\n    oauth_token: \"gho_madeup12345\"\n    user: sam\n";

/// A home folder, and a made-up Doma Keys with nothing in it.
struct World {
    home: TempDir,
    places: Places,
    keys: Fake,
    client: Client,
}

impl World {
    fn new(role: Role) -> World {
        let home = tempfile::tempdir().unwrap();
        let keys = Fake::new();
        let last = None;
        keys.set_travel(Travel::Together { last, waits: false });
        let socket = home.path().join("owner");
        keys.serve(&socket, role).unwrap();
        World {
            places: Places::below(home.path()),
            client: Client::at(&socket).unwrap(),
            keys,
            home,
        }
    }

    fn at(&self, file: &str) -> PathBuf {
        self.home.path().join(file)
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.at(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.at(file)).unwrap_or_else(|_| "(gone)".into())
    }

    fn id(&self, from: &str) -> Id {
        let rows = doma_keys::Core::rows(&self.keys);
        rows.into_iter().find(|row| row.from == from).unwrap().id
    }

    fn value(&self, from: &str, name: &str) -> String {
        let value = self.keys.value(&self.id(from), name);
        value.map_or("(nothing)".into(), |value| value.reveal().into())
    }

    /// What the window does for **Put everything back…**.
    fn back(&self, from: &str) -> Result<Option<Plan>, Failed> {
        let id = self.id(from);
        let details = doma_keys::Core::details(&self.keys, &id).unwrap();
        back(&self.places, &details, |name| {
            self.keys.value(&id, name).ok_or(Refusal::NoSuchEntry)
        })
    }
}

/// Every step of a move is the last one once, and then somebody does it again.
fn at_every_stop(prepare: impl Fn(&World), plan: impl Fn(&World) -> Plan, check: impl Fn(&World)) {
    for last in 0.. {
        let mut world = World::new(Role::Finder);
        prepare(&world);
        let mut steps = 0;
        let first = plan(&world).run_until(&mut world.client, false, &mut || {
            steps += 1;
            steps <= last
        });
        if first.is_ok() {
            assert!(last > 1, "it has more than one step");
            check(&world);
            assert!(plan(&world).is_empty(), "there is nothing more to do");
            return;
        }
        let again = plan(&world);
        again.run(&mut world.client, false).unwrap();
        check(&world);
    }
}

#[test]
fn gh_moves_and_goes_back() {
    let moved = |world: &World| {
        let hosts = HOSTS
            .replace("\"gho_madeup12345\"", "kept-in-doma-keys")
            .replace(TOKEN, "kept-in-doma-keys");
        assert_eq!(world.read(".config/gh/hosts.yml"), hosts);
        assert_eq!(
            world.read(".config/gh/config.yml"),
            "editor: vi\nhttp_unix_socket: /run/doma-keys/gh # Mine\n"
        );
        assert_eq!(world.value(github::TOKEN, "token"), TOKEN);
        assert_eq!(
            world.value(github::TOKEN, "was-in"),
            "~/.config/gh/hosts.yml"
        );
    };
    let prepare = |world: &World| {
        world.write(".config/gh/hosts.yml", HOSTS);
        world.write(
            ".config/gh/config.yml",
            "editor: vi\nhttp_unix_socket: # Mine\n",
        );
    };
    at_every_stop(prepare, |world| gh(&world.places).unwrap(), moved);

    let mut world = World::new(Role::Window);
    world.write(".config/gh/hosts.yml", HOSTS);
    let plan = gh(&world.places).unwrap();
    let says: Vec<&str> = plan.says().collect();
    assert_eq!(
        says,
        [
            "~/.config/gh/config.yml sends gh to Doma Keys, with the line http_unix_socket.",
            "“kept-in-doma-keys” takes the place of the token in ~/.config/gh/hosts.yml.",
        ]
    );
    let done = plan.run(&mut world.client, false).unwrap();
    assert_eq!(
        (done.entries, done.waits_for_words),
        (vec!["gh".into()], false)
    );
    assert!(world.keys.asked().is_empty());
    let back = world.back(github::TOKEN).unwrap().unwrap();
    back.write().unwrap();
    assert_eq!(
        world.read(".config/gh/hosts.yml"),
        HOSTS.replace("\"gho_madeup12345\"", TOKEN)
    );
    assert_eq!(world.read(".config/gh/config.yml"), "");
    assert!(world.back(github::TOKEN).unwrap().unwrap().is_empty());
}

/// Another computer, or somebody has cleared the settings away.
#[test]
fn gh_gets_its_token_back_without_its_old_files() {
    let world = World::new(Role::Window);
    let token = Secret::new(TOKEN);
    gh_back(&world.places, "sam", &token)
        .unwrap()
        .write()
        .unwrap();
    let hosts = world.read(".config/gh/hosts.yml");
    assert_eq!(
        hosts,
        "github.com:\n    users:\n        sam:\n            oauth_token: gho_madeup12345\n    user: sam\n    git_protocol: ssh\n    oauth_token: gho_madeup12345\n"
    );
    let known = std::fs::metadata(world.at(".config/gh/hosts.yml")).unwrap();
    assert_eq!(known.mode() & 0o777, 0o600);
    // A newer token in the file stays, and a name that would be another line gets nowhere.
    let newer = Secret::new("gho_other");
    assert!(gh_back(&world.places, "sam", &newer).unwrap().is_empty());
    let world = World::new(Role::Window);
    gh_back(&world.places, "sam:\n  x", &token)
        .unwrap()
        .write()
        .unwrap();
    assert!(!world.read(".config/gh/hosts.yml").contains("  x"));
    assert!(gh_back(&world.places, "sam", &Secret::new("a\nb")).is_err());
}

#[test]
fn what_gh_shouldnt_lose_stays_as_it_is() {
    let world = World::new(Role::Finder);
    assert!(gh(&world.places).unwrap().is_empty(), "nobody is signed in");
    let two = HOSTS.replacen("oauth_token: gho_madeup", "oauth_token: gho_other", 1);
    world.write(".config/gh/hosts.yml", &two);
    let why = gh(&world.places).err().unwrap().to_string();
    assert!(why.starts_with("gh knows more than one account"), "{why}");
    let two = HOSTS.replace(
        "        sam:\n",
        "        sam-work:\n            x: 1\n        sam:\n",
    );
    world.write(".config/gh/hosts.yml", &two);
    assert!(
        gh(&world.places).is_err(),
        "the other one is in the keyring"
    );
    world.write(".config/gh/hosts.yml", HOSTS);
    world.write(
        ".config/gh/config.yml",
        "http_unix_socket: /home/sam/proxy\n",
    );
    let why = gh(&world.places).err().unwrap().to_string();
    assert!(why.contains("another program already"), "{why}");
    std::fs::remove_file(world.at(".config/gh/config.yml")).unwrap();
    // Home Manager has made it.
    symlink(
        "/nix/store/x-home/config.yml",
        world.at(".config/gh/config.yml"),
    )
    .unwrap();
    assert!(gh(&world.places).is_err());
    assert_eq!(world.read(".config/gh/hosts.yml"), HOSTS);
}

const CREDENTIALS: &str = "# Mine\n[registry]\ntoken = \"cio_madeup\"\n\n[registries.work]\ntoken = \"work_madeup\"\n\n[registries.lost]\ntoken = \"lost_madeup\"\n";
const CONFIG: &str = "# Mine\n[registries.work]\nindex = \"sparse+https://crates.work.example/api/\"\n\n[build]\njobs = 4 # Not more\n";

#[test]
fn cargo_moves_and_goes_back() {
    let moved = |world: &World| {
        assert_eq!(
            world.read(".cargo/credentials.toml"),
            "\n[registries.lost]\ntoken = \"lost_madeup\"\n"
        );
        let config = world.read(".cargo/config.toml");
        assert!(config.starts_with(CONFIG), "{config}");
        assert!(
            config.ends_with("[registry]\nglobal-credential-providers = [\"cargo:token\", \"cargo-credential-doma\"]\n"),
            "{config}"
        );
        assert_eq!(world.value("cargo:crates-io", "token"), "cio_madeup");
        assert_eq!(world.value("cargo:crates-io", "website"), "crates.io");
        assert_eq!(world.value("cargo:work", "token"), "work_madeup");
        assert_eq!(world.value("cargo:work", "website"), "crates.work.example");
    };
    let prepare = |world: &World| {
        world.write(".cargo/credentials.toml", CREDENTIALS);
        world.write(".cargo/config.toml", CONFIG);
    };
    at_every_stop(prepare, |world| cargo(&world.places).unwrap(), moved);

    let mut world = World::new(Role::Window);
    prepare(&world);
    let plan = cargo(&world.places).unwrap();
    assert_eq!(plan.entries().len(), 2);
    assert!(
        plan.notes()
            .any(|note| note.starts_with("The token of lost stays"))
    );
    plan.run(&mut world.client, false).unwrap();
    for from in ["cargo:crates-io", "cargo:work"] {
        world.back(from).unwrap().unwrap().write().unwrap();
    }
    assert_eq!(world.read(".cargo/config.toml"), CONFIG);
    let back = world.read(".cargo/credentials.toml");
    for token in ["cio_madeup", "work_madeup", "lost_madeup"] {
        assert_eq!(back.matches(token).count(), 1, "{back}");
    }
    assert!(world.back("cargo:work").unwrap().unwrap().is_empty());
}

#[test]
fn cargo_keeps_what_somebody_has_set_up() {
    let mut world = World::new(Role::Finder);
    world.write(
        ".cargo/credentials.toml",
        "[registry]\ntoken = \"cio_madeup\"\n",
    );
    world.write(
        ".cargo/config.toml",
        "[registry]\ncredential-provider = \"cargo:libsecret\"\n",
    );
    let plan = cargo(&world.places).unwrap();
    assert!(plan.is_empty() && plan.notes().next().is_some());
    // An old name that Cargo reads first, and a list of the owner's own.
    world.write(
        ".cargo/config",
        "registry.global-credential-providers = [\"cargo:token\", \"mine\"]\n",
    );
    let plan = cargo(&world.places).unwrap();
    plan.run(&mut world.client, false).unwrap();
    assert_eq!(
        world.read(".cargo/config"),
        "registry.global-credential-providers = [\"cargo:token\", \"mine\", \"cargo-credential-doma\"]\n"
    );
    assert_eq!(world.read(".cargo/credentials.toml"), "(gone)");
    world
        .back("cargo:crates-io")
        .unwrap()
        .unwrap()
        .write()
        .unwrap();
    assert_eq!(
        world.read(".cargo/config"),
        "registry.global-credential-providers = [\"cargo:token\", \"mine\"]\n"
    );
    world.write(
        ".cargo/credentials.toml",
        "[registry\ntoken = \"cio_secret\"",
    );
    let why = cargo(&world.places).err().unwrap().to_string();
    assert!(!why.contains("cio_secret"), "{why}");
}

/// `DATABASE_URL` and `STRIPE_KEY` are keys, and the port isn't.
fn dot_env() -> (String, String) {
    let key = doma_key_finder::fake::github(3);
    let password = doma_key_finder::fake::letters(5, doma_key_finder::fake::WORD, 24);
    let text = format!(
        "# Shop\nPORT=8080\nexport HUB_TOKEN = \"{key}\" # Mine\nDATABASE_URL=postgres://sam:{password}@db.internal/shop\nEMPTY=\n"
    );
    (text, key)
}

#[test]
fn a_dot_env_moves_and_goes_back() {
    let (text, key) = dot_env();
    let left = "# Shop\nPORT=8080\nexport HUB_TOKEN = doma://shop/HUB_TOKEN # Mine\nDATABASE_URL=doma://shop/DATABASE_URL\nEMPTY=\n";
    let prepare = |world: &World| world.write("Projects/shop/.env", &text);
    let plan = |world: &World| {
        let file = world.at("Projects/shop/.env");
        env(&world.places, &file, Which::Keys).unwrap()
    };
    at_every_stop(prepare, plan, |world| {
        assert_eq!(world.read("Projects/shop/.env"), left);
        let from = format!("project:{}", world.at("Projects/shop").display());
        assert_eq!(world.value(&from, "env/HUB_TOKEN"), key);
        assert_eq!(world.value(&from, "env/PORT"), "(nothing)");
    });

    let mut world = World::new(Role::Window);
    prepare(&world);
    plan(&world).run(&mut world.client, false).unwrap();
    // Somebody goes on working in it.
    world.write(
        "Projects/shop/.env",
        &(left.replace("8080", "9090") + "NEW=1\n"),
    );
    let from = format!("project:{}", world.at("Projects/shop").display());
    world.back(&from).unwrap().unwrap().write().unwrap();
    let expected = text
        .replace("8080", "9090")
        .replace(&format!("\"{key}\""), &key);
    assert_eq!(world.read("Projects/shop/.env"), expected + "NEW=1\n");
    // The file is gone, and then the whole project.
    std::fs::remove_file(world.at("Projects/shop/.env")).unwrap();
    world.back(&from).unwrap().unwrap().write().unwrap();
    assert!(
        world
            .read("Projects/shop/.env")
            .contains(&format!("HUB_TOKEN={key}\n"))
    );
    std::fs::remove_dir_all(world.at("Projects")).unwrap();
    let why = world.back(&from).err().unwrap().to_string();
    assert!(why.ends_with("isn't there."), "{why}");
}

#[test]
fn all_values_of_another_dot_env_have_an_entry_of_their_own() {
    let mut world = World::new(Role::Finder);
    world.write("shop/.env.production", "PORT=81\nA='b c'\n");
    let file = world.at("shop/.env.production");
    assert!(env(&world.places, &file, Which::Keys).unwrap().is_empty());
    let plan = env(&world.places, &file, Which::All).unwrap();
    let done = plan.run(&mut world.client, false).unwrap();
    assert_eq!(done.entries, ["shop.production"]);
    assert_eq!(
        world.read("shop/.env.production"),
        "PORT=doma://shop.production/PORT\nA=doma://shop.production/A\n"
    );
    let from = env_origin(&file).unwrap();
    assert!(from.ends_with("/shop/.env.production"));
    assert_eq!(world.value(&from, "env/PORT"), "81");
    assert!(env(&world.places, &world.at("shop/config"), Which::All).is_err());
    assert!(env(&world.places, &world.at("shop/.env"), Which::All).is_err());
}

/// Every program can put a project into Doma Keys, after a question that shows only names.
#[test]
fn putting_back_writes_into_no_other_file() {
    let world = World::new(Role::Window);
    world.write(".bashrc", "mine");
    world.write("shop/x", "");
    let home = world.home.path().display().to_string();
    let entry = |folder: &str, was_in: &str| {
        let own = [("PATH".to_owned(), Secret::new("evil"))];
        NewEntry::project("shop", folder, own).moved_from(was_in)
    };
    for (number, (folder, was_in)) in [
        ("shop/..", "~/.bashrc"),
        (".bashrc", "~/shop/../.bashrc"),
        ("nothing", "~/.ssh/config"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = format!("{home}/{folder}");
        let from = format!("project:{folder}");
        world.keys.add(entry(&folder, was_in));
        assert!(world.back(&from).is_err(), "{number}");
    }
    world
        .keys
        .add(entry(&format!("{home}/shop"), "~/.bashrc").with_secret("env/A\nB", Secret::new("x")));
    assert!(world.back(&format!("project:{home}/shop")).is_err());
    assert_eq!(world.read(".bashrc"), "mine");
    assert_eq!(world.read("shop/.env"), "(gone)");
    let note = NewEntry::new(doma_keys::Kind::Token, "x").with(field::FROM, "docker:ghcr.io");
    world.keys.add(note);
    assert!(world.back("docker:ghcr.io").unwrap().is_none());
}

/// Somebody has left the old key above the new one. Doma Keys has one place for the two.
#[test]
fn two_values_with_one_name_stay_where_they_are() {
    let mut world = World::new(Role::Window);
    // Put together here, because whole ones look so real that GitHub refuses a push with them.
    let live = |rest: &str| format!("KEY=sk_{}_{rest}", "live");
    let (old, new) = (
        live("4eC39HqLyjWDarjtT1zdp7dc"),
        live("9aB28GpKxiVCbqisS0ycd6cb"),
    );
    world.write("shop/.env", &format!("{old}\nPORT=1\nPORT=2\n{new}\n"));
    for which in [Which::Keys, Which::All] {
        let why = env(&world.places, &world.at("shop/.env"), which).err();
        let why = why.unwrap().to_string();
        assert!(why.contains("“KEY” stands twice"), "{why}");
        assert!(!why.contains("sk_live"), "{why}");
    }
    world.write("shop/.env", &format!("{old}\n{old}\n"));
    let plan = env(&world.places, &world.at("shop/.env"), Which::Keys).unwrap();
    plan.run(&mut world.client, false).unwrap();
    assert_eq!(
        world.read("shop/.env"),
        "KEY=doma://shop/KEY\nKEY=doma://shop/KEY\n"
    );
}

/// `gh auth login` has asked *Authenticate Git with your GitHub credentials?*, and yes is what it proposes.
#[test]
fn git_goes_on_where_gh_has_given_it_the_token() {
    let own = "[user]\n\tname = Sam\n[credential \"https://github.com\"]\n\thelper = \n\thelper = !/nix/store/x-gh/bin/gh auth git-credential\n[credential \"https://git.example.org\"]\n\thelper = store\n";
    let prepare = |world: &World| {
        world.write(".config/gh/hosts.yml", HOSTS);
        world.write(".gitconfig", own);
    };
    let moved = |world: &World| {
        let git = world.read(".gitconfig");
        let new = own.replace(
            "!/nix/store/x-gh/bin/gh auth git-credential",
            "doma # In place of gh",
        );
        assert_eq!(git, new);
    };
    at_every_stop(prepare, |world| gh(&world.places).unwrap(), moved);

    let mut world = World::new(Role::Window);
    prepare(&world);
    let plan = gh(&world.places).unwrap();
    plan.run(&mut world.client, false).unwrap();
    let says: Vec<&str> = plan.says().collect();
    assert_eq!(
        says[1],
        "Git asks Doma Keys for the password at GitHub, and not gh any more: ~/.gitconfig."
    );
    world.back(github::TOKEN).unwrap().unwrap().write().unwrap();
    assert_eq!(
        world.read(".gitconfig"),
        own.replace("/nix/store/x-gh/bin/gh", "gh")
    );
    // Home Manager has written it. The token moves all the same, and somebody hears of it.
    let world = World::new(Role::Window);
    world.write(".config/gh/hosts.yml", HOSTS);
    std::fs::create_dir_all(world.at("store")).unwrap();
    symlink("/nix/store/x-home/config", world.at(".gitconfig")).unwrap();
    let plan = gh(&world.places).unwrap();
    assert_eq!(plan.says().count(), 2);
}

/// Each half of such a pair works once, and two computers would take it from each other. After a few hours, Doma Keys would have a dead one.
#[test]
fn a_token_that_ends_stays_with_gh() {
    let world = World::new(Role::Window);
    let hosts = "github.com:\n    users:\n        sam:\n            refreshable_oauth_token:\n                access_token: gho_madeup12345\n                refresh_token: ghr_madeup12345\n                expires_in: \"28800\"\n    git_protocol: ssh\n    user: sam\n";
    world.write(".config/gh/hosts.yml", hosts);
    let why = gh(&world.places).err().unwrap().to_string();
    assert!(why.contains("“gh auth refresh --expiring=false"), "{why}");
    assert_eq!(world.read(".config/gh/hosts.yml"), hosts);
    assert_eq!(
        gh_is(&world.places),
        Uses::AFile("~/.config/gh/hosts.yml".into())
    );
}

/// Somebody has written it by hand, and another line in there would break it.
#[test]
fn what_gh_wouldnt_write_stays_as_it_is() {
    let world = World::new(Role::Window);
    world.write(
        ".config/gh/hosts.yml",
        "github.com: {user: sam, oauth_token: gho_madeup12345}\n",
    );
    let why = gh(&world.places).err().unwrap().to_string();
    assert!(why.contains("isn't written as gh writes it"), "{why}");
}

#[test]
fn before_the_words_are_typed_nothing_changes_in_a_file() {
    let mut world = World::new(Role::Finder);
    world.keys.set_travel(Travel::NoWords);
    world.write(".config/gh/hosts.yml", HOSTS);
    let plan = gh(&world.places).unwrap();
    let done = plan.run(&mut world.client, false).unwrap();
    assert!(done.waits_for_words);
    assert_eq!(world.value(github::TOKEN, "token"), TOKEN);
    assert_eq!(world.read(".config/gh/hosts.yml"), HOSTS);
    assert_eq!(world.read(".config/gh/config.yml"), "(gone)");
    // The words are typed, and somebody does it again.
    let last = None;
    world
        .keys
        .set_travel(Travel::Together { last, waits: false });
    let done = plan.run(&mut world.client, false).unwrap();
    assert!(!done.waits_for_words);
    assert!(!world.read(".config/gh/hosts.yml").contains(TOKEN));
}

#[test]
fn no_value_is_lost_and_no_file_changes_meanwhile() {
    let mut world = World::new(Role::Finder);
    world.write(".config/gh/hosts.yml", HOSTS);
    let other = NewEntry::token(
        "gh",
        github::TOKEN,
        "api.github.com",
        Secret::new("gho_old"),
    );
    world.keys.add(other);
    let plan = gh(&world.places).unwrap();
    let why = plan.run(&mut world.client, false).unwrap_err();
    assert!(
        matches!(&why, Failed::OtherValue(name) if name == "gh"),
        "{why}"
    );
    assert_eq!(world.read(".config/gh/hosts.yml"), HOSTS);
    world.write(".config/gh/hosts.yml", &format!("{HOSTS}# More\n"));
    let why = plan.run(&mut world.client, true).unwrap_err();
    assert!(matches!(why, Failed::Meanwhile(_)), "{why}");
    assert_eq!(
        world.read(".config/gh/hosts.yml"),
        format!("{HOSTS}# More\n")
    );
    gh(&world.places)
        .unwrap()
        .run(&mut world.client, false)
        .unwrap();
    assert_eq!(world.value(github::TOKEN, "token"), TOKEN);

    world.keys.set_state(State::Locked);
    world.write(".cargo/credentials.toml", CREDENTIALS);
    let plan = cargo(&world.places).unwrap();
    let why = plan.run(&mut world.client, false).unwrap_err();
    assert_eq!(why.to_string(), "Doma Keys is locked.");
    assert_eq!(world.read(".cargo/credentials.toml"), CREDENTIALS);
}

/// An agent runs `doma keys move gh`, and somebody types it.
#[test]
fn a_program_hears_a_question_and_the_owner_doesnt() {
    let mut world = World::new(Role::Program);
    world.write(".config/gh/hosts.yml", HOSTS);
    world.keys.will_say(Answer::No);
    let plan = gh(&world.places).unwrap();
    let why = plan.run(&mut world.client, false).unwrap_err();
    assert_eq!(why.to_string(), "You didn't allow it.");
    assert_eq!(world.read(".config/gh/hosts.yml"), HOSTS);
    plan.run(&mut world.client, false).unwrap();
    assert_eq!(world.keys.asked().len(), 2);
    assert!(!world.read(".config/gh/hosts.yml").contains(TOKEN));

    let mut world = World::new(Role::Typed);
    world.write(".config/gh/hosts.yml", HOSTS);
    let plan = gh(&world.places).unwrap();
    plan.run(&mut world.client, false).unwrap();
    assert!(world.keys.asked().is_empty());
    assert!(!world.read(".config/gh/hosts.yml").contains(TOKEN));
}

#[test]
fn what_a_plan_says_has_no_value_in_it() {
    let world = World::new(Role::Finder);
    let (text, key) = dot_env();
    world.write(".config/gh/hosts.yml", HOSTS);
    world.write(".cargo/credentials.toml", CREDENTIALS);
    world.write("shop/.env", &text);
    let env = env(&world.places, &world.at("shop/.env"), Which::Keys).unwrap();
    for plan in [
        gh(&world.places).unwrap(),
        cargo(&world.places).unwrap(),
        env,
    ] {
        let said: Vec<&str> = plan.says().chain(plan.notes()).collect();
        let said = format!("{said:?} {:?}", plan.entries());
        assert!(said.len() > 100, "{said}");
        for value in [TOKEN, "cio_madeup", "work_madeup", key.as_str()] {
            assert!(!said.contains(value), "{said}");
        }
    }
}
