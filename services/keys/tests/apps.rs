//! Apps ask for their passwords over a real message bus. Behind it is a made-up Doma Keys, which says who somebody is and what the owner answers.

use doma_guard::{Answer, Who};
use doma_keys::fake::{Fake, asker, chain};
use doma_keys::{Asker, Core, Kind, NewEntry, Role, Secret, field};
use doma_keys_service::apps::{NAME, serve_with};
use doma_keys_service::saved::to_text;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;
use zbus::Connection;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};

#[path = "../../../crates/fakes/tests/common/ends.rs"]
mod ends;

const ROOT: &str = "/org/freedesktop/secrets";
const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:dir=FOLDER</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#;
/// Everything here is over within milliseconds, also on a slow computer that builds something else.
const DEADLINE: Duration = Duration::from_secs(30);

type Wrapped = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);
type Paths = Vec<OwnedObjectPath>;

/// A bus with the Secret Service on it.
struct World {
    keys: Fake,
    bus: ends::Bus,
    _folder: ends::Temporary,
}

impl World {
    fn new() -> World {
        World::with(Fake::new(), Duration::from_millis(300))
    }

    fn with(keys: Fake, patience: Duration) -> World {
        let folder = ends::Temporary::new();
        let config = folder.path().join("bus.conf");
        let text = CONFIG.replace("FOLDER", &folder.path().to_string_lossy());
        std::fs::write(&config, text).unwrap();
        let bus = ends::Bus::start(&config, |_| {});
        let world = World {
            keys,
            bus,
            _folder: folder,
        };
        let core = Arc::new(world.keys.clone());
        world.keys.desk(vec![world.desk()]);
        std::thread::spawn(move || serve_with(core, patience));
        world
    }

    /// What the desk hands over.
    fn desk(&self) -> OwnedFd {
        let place = self.bus.address.split([',', ';']).next().unwrap();
        let place = place.strip_prefix("unix:path=").unwrap();
        UnixStream::connect(place).unwrap().into()
    }

    async fn app(&self, who: Asker) -> App {
        let bus = zbus::connection::Builder::address(self.bus.address.as_str());
        let bus = bus.build().await.unwrap();
        let driver = zbus::fdo::DBusProxy::new(&bus).await.unwrap();
        let mut owners = driver.receive_name_owner_changed().await.unwrap();
        if !driver
            .name_has_owner(NAME.try_into().unwrap())
            .await
            .unwrap()
        {
            use futures_util::StreamExt;
            tokio::time::timeout(DEADLINE, async {
                loop {
                    let change = owners.next().await.unwrap();
                    if change.args().unwrap().name() == NAME {
                        break;
                    }
                }
            })
            .await
            .unwrap();
        }
        self.keys.everybody_is(who);
        let app = App {
            bus,
            session: OwnedObjectPath::try_from(ROOT).unwrap(),
        };
        let plain = ("plain", Variant::from(""));
        let (_, session): (OwnedVariant, OwnedObjectPath) =
            app.service("OpenSession", &plain).await.unwrap();
        App { session, ..app }
    }

    fn asked(&self) -> Vec<String> {
        let asked = self.keys.asked().into_iter();
        asked.map(|question| question.wants).collect()
    }

    /// What the log says that somebody did.
    fn log(&self) -> Vec<String> {
        let log = self.keys.logged().into_iter();
        log.map(|line| line.program).collect()
    }
}

struct App {
    bus: Connection,
    session: OwnedObjectPath,
}

/// The name of an error, or what came.
type Said<T> = Result<T, String>;

impl App {
    async fn call<T>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::wire::DynamicType),
    ) -> Said<T>
    where
        T: serde::de::DeserializeOwned + zbus::wire::Type,
    {
        let interface = format!("org.freedesktop.Secret.{interface}");
        let call = self
            .bus
            .call_method(Some(NAME), path, Some(interface.as_str()), method, body);
        let answer = tokio::time::timeout(DEADLINE, call).await.unwrap();
        match answer {
            Ok(answer) => Ok(answer.body().deserialize().unwrap()),
            Err(error) => {
                let error = error.to_string();
                let name = error.split(':').next().unwrap();
                assert!(name.starts_with("org.freedesktop."), "{error}");
                Err(name.rsplit('.').next().unwrap().to_owned())
            }
        }
    }

    async fn service<T>(
        &self,
        method: &str,
        body: &(impl serde::Serialize + zbus::wire::DynamicType),
    ) -> Said<T>
    where
        T: serde::de::DeserializeOwned + zbus::wire::Type,
    {
        self.call(ROOT, "Service", method, body).await
    }

    async fn save(&self, label: &str, own: &[(&str, &str)], password: &[u8]) -> Said<String> {
        self.save_as(label, own, password, true).await
    }

    async fn save_as(
        &self,
        label: &str,
        own: &[(&str, &str)],
        password: &[u8],
        replace: bool,
    ) -> Said<String> {
        let own: HashMap<&str, &str> = own.iter().copied().collect();
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from(label)),
            ("org.freedesktop.Secret.Item.Attributes", Variant::from(own)),
        ]);
        let secret = (&self.session, Vec::<u8>::new(), password, "text/plain");
        let body = (properties, secret, replace);
        let made = self.call::<(OwnedObjectPath, OwnedObjectPath)>(
            LOGIN,
            "Collection",
            "CreateItem",
            &body,
        );
        let (item, prompt) = made.await?;
        assert_eq!(prompt.as_str(), "/");
        Ok(item.to_string())
    }

    /// Unlocked ones, and locked ones.
    async fn search(&self, own: &[(&str, &str)]) -> Said<(Paths, Paths)> {
        let own: HashMap<&str, &str> = own.iter().copied().collect();
        self.service("SearchItems", &(own,)).await
    }

    async fn read(&self, item: &str) -> Said<Vec<u8>> {
        let (secret,): (Wrapped,) = self
            .call(item, "Item", "GetSecret", &(&self.session,))
            .await?;
        Ok(secret.2)
    }

    async fn rename(&self, item: &str, label: &str) -> zbus::fdo::Result<()> {
        let all = self.properties(item).await;
        let interface = "org.freedesktop.Secret.Item".try_into().unwrap();
        all.set(interface, "Label", &Variant::from(label)).await
    }

    async fn is_locked(&self, item: &str) -> bool {
        let all = self.properties(item).await;
        let item = zbus::names::InterfaceName::try_from("org.freedesktop.Secret.Item").unwrap();
        // As libsecret does it.
        let all = all.get_all(item).await.unwrap();
        bool::try_from(all["Locked"].try_clone().unwrap()).unwrap()
    }

    async fn properties(&self, item: &str) -> zbus::fdo::PropertiesProxy<'static> {
        zbus::fdo::PropertiesProxy::builder(&self.bus)
            .destination(NAME)
            .path(item.to_owned())
            .build()
            .await
            .unwrap()
    }

    /// Wants these unlocked, and says whether it was dismissed and what came.
    async fn unlock(&self, items: &[&str]) -> (bool, Paths) {
        use futures_util::StreamExt;
        let items: Vec<_> = items
            .iter()
            .map(|item| zbus::wire::ObjectPath::try_from(*item).unwrap())
            .collect();
        let (unlocked, prompt): (Paths, OwnedObjectPath) =
            self.service("Unlock", &(items,)).await.unwrap();
        if prompt.as_str() == "/" {
            return (false, unlocked);
        }
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(prompt.as_ref())
            .member("Completed")
            .build()
            .unwrap();
        let mut done = zbus::MessageStream::for_match_rule(rule, &self.bus, None)
            .await
            .unwrap();
        self.call::<()>(prompt.as_str(), "Prompt", "Prompt", &("",))
            .await
            .unwrap();
        let done = tokio::time::timeout(DEADLINE, done.next()).await.unwrap();
        let done = done.unwrap().unwrap();
        let (dismissed, result): (bool, OwnedVariant) = done.body().deserialize().unwrap();
        (dismissed, Paths::try_from(result).unwrap())
    }
}

fn program(name: &str) -> Asker {
    Asker::of(chain(&[(name, false)]).who, None)
}

/// A real part of Doma.
fn mail() -> Asker {
    let who = Who {
        part: "doma-mail".into(),
        from_session: true,
        ..program("doma-mail").who
    };
    Asker::of(who, None)
}

const COOKIES: [(&str, &str); 1] = [("application", "chromium")];

#[tokio::test]
async fn an_app_finds_what_it_has_saved_and_nobody_is_asked() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app
        .save("Chromium Safe Storage", &COOKIES, b"sesame\0\xff")
        .await;
    let item = item.unwrap();
    // After an update it is another process, and it still has the same name.
    let again = world.app(program("chromium")).await;
    let (unlocked, locked) = again.search(&COOKIES).await.unwrap();
    assert_eq!((unlocked[0].as_str(), locked.len()), (item.as_str(), 0));
    assert_eq!(again.read(&item).await.unwrap(), b"sesame\0\xff");
    assert!(!again.is_locked(&item).await);
    // Another value for the same thing takes its place.
    let same = again.save("Chromium Safe Storage", &COOKIES, b"open").await;
    assert_eq!(same.unwrap(), item);
    assert_eq!(app.read(&item).await.unwrap(), b"open");
    assert!(world.keys.asked().is_empty());
    // Mail reads its password every few minutes, and others save a new one as often. That isn't in the log.
    assert!(world.log().is_empty());

    // Another name, as libsecret sets it, and only for its own.
    let stranger = world.app(program("curl")).await;
    assert!(stranger.rename(&item, "Mine").await.is_err());
    world.keys.everybody_is(program("chromium"));
    app.rename(&item, "Cookies").await.unwrap();
    assert_eq!(world.keys.apps().unwrap()[0].row.title, "Cookies");

    let deleted: OwnedObjectPath = app.call(&item, "Item", "Delete", &()).await.unwrap();
    assert_eq!(deleted.as_str(), "/");
    assert!(app.search(&COOKIES).await.unwrap().0.is_empty());
}

#[tokio::test]
async fn the_library_of_mail_and_libsecret_speak_with_encryption() {
    let world = World::new();
    world.app(mail()).await;
    let bus = zbus::connection::Builder::address(world.bus.address.as_str());
    let bus = bus.build().await.unwrap();
    let service = oo7::dbus::Service::new_with_connection(&bus).await.unwrap();
    let ring = service.default_collection().await.unwrap();
    let own = [("application", "doma-mail"), ("account", "sam@example.org")];
    let secret = oo7::Secret::text("sesame");
    ring.create_item("Mail for sam@example.org", &own, secret, true, None)
        .await
        .unwrap();
    let found = ring.search_items(&own).await.unwrap();
    assert_eq!(found[0].secret().await.unwrap().as_bytes(), b"sesame");
    let entry = &world.keys.apps().unwrap()[0];
    assert_eq!(entry.row.about, "doma-mail");
    assert!(world.asked().is_empty());
}

#[tokio::test]
async fn another_program_sees_that_it_is_there_and_gets_it_only_after_a_yes() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app.save("Chromium Safe Storage", &COOKIES, b"sesame").await;
    let item = item.unwrap();
    let stranger = world.app(program("curl")).await;
    for _ in 0..2 {
        // Twice, because Chromium makes a new key as soon as it hears that there is nothing.
        world.keys.will_say(Answer::No);
        let (unlocked, locked) = stranger.search(&COOKIES).await.unwrap();
        assert_eq!((unlocked.len(), locked[0].as_str()), (0, item.as_str()));
        assert!(stranger.is_locked(&item).await);
        assert_eq!(stranger.unlock(&[&item]).await, (true, Vec::new()));
        assert_eq!(stranger.read(&item).await, Err("IsLocked".into()));
        assert!(stranger.is_locked(&item).await);
    }
    assert_eq!(
        world.asked(),
        [
            "have the passwords of Chromium",
            "have the passwords of Chromium"
        ]
    );
    let facts = &world.keys.asked()[0].facts;
    assert_eq!(
        facts[0].1,
        "“Chromium Safe Storage”, which curl gets to see"
    );

    world.keys.will_say(Answer::Once);
    let (dismissed, unlocked) = stranger.unlock(&[&item]).await;
    assert_eq!((dismissed, unlocked[0].as_str()), (false, item.as_str()));
    assert!(!stranger.is_locked(&item).await);
    assert_eq!(stranger.read(&item).await.unwrap(), b"sesame");
    // It may read it, and nothing else.
    let secret = (&stranger.session, Vec::<u8>::new(), b"bad".to_vec(), "x");
    let changed: Said<()> = stranger.call(&item, "Item", "SetSecret", &(secret,)).await;
    assert_eq!(changed, Err("IsLocked".into()));
    let deleted: Said<OwnedObjectPath> = stranger.call(&item, "Item", "Delete", &()).await;
    assert_eq!(deleted, Err("IsLocked".into()));
    // What it saves under the same name is an entry of its own.
    let own = stranger.save("Mine", &COOKIES, b"bad").await.unwrap();
    assert_ne!(own, item);
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");

    // The next start asks again.
    world.keys.will_say(Answer::No);
    let again = world.app(program("curl")).await;
    assert_eq!(again.read(&item).await, Err("IsLocked".into()));
    assert!(again.unlock(&[&item]).await.0);
    assert_eq!(world.asked().len(), 4);
}

#[tokio::test]
async fn several_passwords_of_one_app_are_one_question() {
    let world = World::new();
    let app = world.app(program("gh")).await;
    let one = app.save("a", &[("service", "gh:a")], b"1").await.unwrap();
    let two = app.save("b", &[("service", "gh:b")], b"2").await.unwrap();
    let other = world.app(program("git")).await;
    let three = other.save("c", &[("service", "git")], b"3").await.unwrap();
    let stranger = world.app(program("curl")).await;
    world.keys.will_say(Answer::Until);
    world.keys.will_say(Answer::No);
    let again_and_again = [&*one, &two, &three].repeat(3);
    let (dismissed, unlocked) = stranger.unlock(&again_and_again).await;
    assert_eq!((dismissed, unlocked.len()), (false, 2));
    assert_eq!(
        world.asked(),
        ["have the passwords of gh", "have the passwords of git"]
    );
    // For four hours, there is no other window.
    let again = world.app(program("curl")).await;
    assert!(!again.unlock(&[&one]).await.0);
    assert_eq!(again.read(&one).await.unwrap(), b"1");
    assert_eq!(world.asked().len(), 2);
}

fn from_oo7(keys: &Fake, app: &str, password: &str) {
    keys.add(
        NewEntry::new(Kind::App, &format!("{app} Safe Storage"))
            .with(field::FROM, "oo7")
            .with(field::ATTRIBUTES, &format!("{{\"application\":\"{app}\"}}"))
            .with_secret(field::SAVED, to_text(password.as_bytes())),
    );
}

#[tokio::test]
async fn what_oo7_had_goes_to_the_app_whose_name_fits_and_everybody_else_asks() {
    let world = World::new();
    from_oo7(&world.keys, "chromium", "sesame");
    from_oo7(&world.keys, "doma-mail", "open");
    let stranger = world.app(program("curl")).await;
    let (unlocked, locked) = stranger.search(&COOKIES).await.unwrap();
    assert_eq!((unlocked.len(), locked.len()), (0, 1));
    let cookies = locked[0].to_string();
    assert_eq!(stranger.read(&cookies).await, Err("IsLocked".into()));

    let app = world.app(program("chromium")).await;
    assert_eq!(app.search(&COOKIES).await.unwrap().0[0].as_str(), cookies);
    assert_eq!(app.read(&cookies).await.unwrap(), b"sesame");
    assert!(world.asked().is_empty());
    assert_eq!(world.log(), ["Read a password of chromium"], "once");
    assert_eq!(app.read(&cookies).await.unwrap(), b"sesame");
    assert_eq!(world.log().len(), 1);
    let entries = world.keys.apps().unwrap();
    assert_eq!(
        entries[0].row.about, "chromium",
        "it is its own from now on"
    );

    // A program that only calls itself like Mail.
    let search = [("application", "doma-mail")];
    let false_mail = world.app(program("doma-mail")).await;
    let (unlocked, locked) = false_mail.search(&search).await.unwrap();
    assert_eq!((unlocked.len(), locked.len()), (0, 1));
    let real = world.app(mail()).await;
    let own = real.search(&search).await.unwrap().0;
    assert_eq!(real.read(own[0].as_str()).await.unwrap(), b"open");
    assert!(world.asked().is_empty());
}

#[tokio::test]
async fn after_a_yes_something_that_nobody_knew_belongs_to_the_one_who_asked() {
    let world = World::new();
    from_oo7(&world.keys, "backup", "sesame");
    let own = [("application", "backup")];
    let script = world.app(program("nightly.sh")).await;
    let item = script.search(&own).await.unwrap().1[0].to_string();
    assert!(!script.unlock(&[&item]).await.0);
    let question = &world.keys.asked()[0];
    let afterwards = &question.facts[1];
    assert_eq!(afterwards.1, "It gets this one without a question");
    // At night, nobody is there to click.
    let night = world.app(program("nightly.sh")).await;
    assert_eq!(night.read(&item).await.unwrap(), b"sesame");
    assert_eq!(world.asked().len(), 1);
}

#[tokio::test]
async fn while_it_is_closed_nobody_hears_that_there_is_nothing() {
    let world = World::with(Fake::new(), Duration::from_millis(200));
    let app = world.app(program("chromium")).await;
    let item = app.save("x", &COOKIES, b"sesame").await.unwrap();
    // A locked screen leaves them open.
    world.keys.set_state(doma_keys::State::Locked);
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");
    world.keys.set_apps_open(false);
    let closed = Err("IsLocked".to_owned());
    assert_eq!(app.search(&COOKIES).await.map(drop), closed);
    assert_eq!(app.search(&[("other", "x")]).await.map(drop), closed);
    assert_eq!(app.read(&item).await.map(drop), closed);
    assert_eq!(app.save("x", &COOKIES, b"new").await.map(drop), closed);
    assert!(app.is_locked(&item).await);
    let items = (vec![zbus::wire::ObjectPath::try_from(LOGIN).unwrap()],);
    let wrong = app.service::<(Paths, OwnedObjectPath)>("Unlock", &items);
    assert_eq!(wrong.await.map(drop), closed);

    // Something of oo7 opens only with another password, so it could be in there.
    world.keys.set_apps_open(true);
    world.keys.set_old_waits(true);
    assert_eq!(app.search(&[("other", "x")]).await.map(drop), closed);
    assert_eq!(app.search(&COOKIES).await.unwrap().0.len(), 1);
}

#[tokio::test]
async fn whoever_asks_while_somebody_signs_in_waits_for_that() {
    let world = World::with(Fake::new(), DEADLINE);
    let app = world.app(program("chromium")).await;
    app.save("x", &COOKIES, b"sesame").await.unwrap();
    world.keys.set_apps_open(false);
    let keys = world.keys.clone();
    let opens = async move {
        // The question has to be there before that.
        tokio::task::yield_now().await;
        keys.set_apps_open(true);
    };
    let (found, ()) = tokio::join!(app.search(&COOKIES), opens);
    assert_eq!(found.unwrap().0.len(), 1);
}

#[tokio::test]
async fn nobody_uses_what_belongs_to_another_connection() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app.save("x", &COOKIES, b"sesame").await.unwrap();
    let stranger = world.app(program("curl")).await;
    let own = App {
        bus: stranger.bus.clone(),
        session: app.session.clone(),
    };
    // The session of another one, and one that never was.
    assert_eq!(own.save("y", &COOKIES, b"x").await, Err("NoSession".into()));
    let close: Said<()> = own
        .call(app.session.as_str(), "Session", "Close", &())
        .await;
    assert_eq!(close, Err("NoSession".into()));
    // Its question.
    let items = vec![zbus::wire::ObjectPath::try_from(item.as_str()).unwrap()];
    let (_, prompt): (Paths, OwnedObjectPath) =
        stranger.service("Unlock", &(items,)).await.unwrap();
    let other: Said<()> = app.call(prompt.as_str(), "Prompt", "Prompt", &("",)).await;
    assert_eq!(other, Err("NoSuchObject".into()));
    assert!(world.asked().is_empty());

    // Nonsense.
    for odd in [LOGIN, ROOT, "/", "/x/zz"] {
        assert!(!stranger.unlock(&[odd]).await.0);
    }
    let algorithm = ("rot13\n\u{202e}", Variant::from(""));
    let odd: Said<(OwnedVariant, OwnedObjectPath)> =
        stranger.service("OpenSession", &algorithm).await;
    assert_eq!(odd.map(drop), Err("NotSupported".into()));
    let large = vec![b'x'; (1 << 20) + 1];
    assert_eq!(
        stranger.save("x", &COOKIES, &large).await,
        Err("LimitsExceeded".into())
    );
    let long = "x".repeat(1 << 17);
    let wrong = stranger.save("x", &[("a", &long)], b"x").await;
    assert_eq!(wrong, Err("LimitsExceeded".into()));

    // One program can't take all places, and another one still has its own.
    let mut refused = 0;
    for _ in 0..80 {
        let plain = ("plain", Variant::from(""));
        let session: Said<(OwnedVariant, OwnedObjectPath)> =
            stranger.service("OpenSession", &plain).await;
        refused += usize::from(session.is_err());
    }
    assert!(refused > 0);
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");
}

#[tokio::test]
async fn a_program_that_is_gone_leaves_nothing_behind() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app.save("x", &COOKIES, b"sesame").await.unwrap();
    let stranger = world.app(program("curl")).await;
    let session = stranger.session.to_string();
    assert!(!stranger.unlock(&[&item]).await.0);
    drop(stranger);
    // Until the bus has said so.
    let ended = async {
        loop {
            let close: Said<()> = app.call(&session, "Session", "Close", &()).await;
            match close.unwrap_err().as_str() {
                // It is still there, and isn't this one's.
                "NoSession" => tokio::task::yield_now().await,
                "UnknownObject" | "UnknownMethod" => break,
                other => panic!("{other}"),
            }
        }
    };
    tokio::time::timeout(DEADLINE, ended).await.unwrap();
}

#[tokio::test]
async fn a_new_desk_goes_on_where_the_old_one_was() {
    let keys = Fake::new();
    // The one that is behind this one comes at the same moment.
    let folder = ends::Temporary::new();
    let config = folder.path().join("bus.conf");
    let text = CONFIG.replace("FOLDER", &folder.path().to_string_lossy());
    std::fs::write(&config, text).unwrap();
    let bus = ends::Bus::start(&config, |_| {});
    let world = World {
        keys: keys.clone(),
        bus,
        _folder: folder,
    };
    let old = tempfile::Builder::new().suffix(".keyring").tempfile();
    let old = old.unwrap();
    std::fs::write(old.path(), "made-up").unwrap();
    let name = old.path().file_name().unwrap().to_str().unwrap();
    let name = name.to_owned();
    let large = tempfile::Builder::new().suffix(".keyring").tempfile();
    let large = large.unwrap().into_file();
    large.set_len(doma_keys::old::LONGEST + 1).unwrap();
    let old_file = old.reopen().unwrap();
    // oo7 writes a new one, and this one is gone.
    old.close().unwrap();
    keys.desk(vec![world.desk()]);
    keys.desk(vec![world.desk(), large.into(), old_file.into()]);
    let core = Arc::new(keys.clone());
    std::thread::spawn(move || serve_with(core, DEADLINE));
    let comes = async {
        while keys.old().is_empty() {
            tokio::task::yield_now().await;
        }
    };
    // By then, the first one has given up the name.
    tokio::time::timeout(DEADLINE, comes).await.unwrap();
    let app = world.app(program("chromium")).await;
    app.save("x", &COOKIES, b"sesame").await.unwrap();
    let old_files = keys.old();
    assert_eq!(old_files.len(), 1, "the other one is too large");
    assert_eq!(old_files[0].bytes, b"made-up");
    assert_eq!(old_files[0].name, name);
}

#[tokio::test]
async fn oo7_keeps_its_name_until_it_ends() {
    use zbus::fdo::{DBusProxy, RequestNameFlags};
    let folder = ends::Temporary::new();
    let config = folder.path().join("bus.conf");
    let text = CONFIG.replace("FOLDER", &folder.path().to_string_lossy());
    std::fs::write(&config, text).unwrap();
    let bus = ends::Bus::start(&config, |_| {});
    let world = World {
        keys: Fake::new(),
        bus,
        _folder: folder,
    };
    let connect = || zbus::connection::Builder::address(world.bus.address.as_str()).build();
    let oo7 = connect().await.unwrap();
    // It would even let somebody take it.
    let flags = RequestNameFlags::ALLOW_REPLACEMENT;
    oo7.request_name_with_flags(NAME, flags).await.unwrap();
    world.keys.desk(vec![world.desk()]);
    let core = Arc::new(world.keys.clone());
    std::thread::spawn(move || serve_with(core, DEADLINE));
    let other = connect().await.unwrap();
    let driver = DBusProxy::new(&other).await.unwrap();
    let in_line = async {
        while driver
            .list_queued_owners(NAME.try_into().unwrap())
            .await
            .unwrap()
            .len()
            < 2
        {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(DEADLINE, in_line).await.unwrap();
    let owner = driver
        .get_name_owner(NAME.try_into().unwrap())
        .await
        .unwrap();
    assert_eq!(owner.as_str(), oo7.unique_name().unwrap().as_str());
    // The session ends, or oo7 does.
    drop(oo7);
    let app = world.app(program("chromium")).await;
    app.save("x", &COOKIES, b"sesame").await.unwrap();
}

#[tokio::test]
async fn no_password_is_in_the_log_or_in_a_question() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app.save("x", &COOKIES, b"sesame").await.unwrap();
    let stranger = world.app(asker(Role::Program)).await;
    assert!(!stranger.unlock(&[&item]).await.0);
    let shown = format!("{:?}{:?}", world.keys.logged(), world.keys.asked());
    let coded = to_text(b"sesame");
    for word in ["sesame", coded.reveal()] {
        assert!(!shown.contains(word));
    }
    assert_eq!(format!("{:?}", Secret::new("sesame")), "(secret)");
    // Every program sees these lines only through the guard, which keeps them for Doma.
    assert!(world.keys.logged().iter().all(|line| line.private));
}

/// A crash is the end of all keys, not only of those of apps: SSH, Firefox and the window are the same service.
#[tokio::test]
async fn a_program_that_seals_nonsense_hears_an_error_and_everybody_else_goes_on() {
    let world = World::new();
    let app = world.app(program("chromium")).await;
    let item = app.save("x", &COOKIES, b"sesame").await.unwrap();
    let stranger = world.app(program("curl")).await;
    let seals = "dh-ietf1024-sha256-aes128-cbc-pkcs7";
    // A number of megabytes would be worked with for minutes, and everybody else would wait.
    for odd in [vec![0xff; 129], vec![0xff; 4 << 20], Vec::new()] {
        let begins = (seals, Variant::from(odd));
        let session: Said<(OwnedVariant, OwnedObjectPath)> =
            stranger.service("OpenSession", &begins).await;
        assert_eq!(session.map(drop), Err("NoSession".into()));
    }
    // As libsecret writes it if the first bit is set. The same goes for GNOME, Git and `secret-tool`.
    let mut large = vec![0xf7_u8; 129];
    large[0] = 0;
    let begins = (seals, Variant::from(large));
    let session: Said<(OwnedVariant, OwnedObjectPath)> =
        stranger.service("OpenSession", &begins).await;
    assert!(session.is_ok());
    let begins = (seals, Variant::from(vec![7_u8; 128]));
    let (_, session): (OwnedVariant, OwnedObjectPath) =
        stranger.service("OpenSession", &begins).await.unwrap();
    for (start, value) in [(3, 16), (0, 16), (17, 16), (16, 0), (16, 15), (16, 16)] {
        let secret = (&session, vec![7_u8; start], vec![7_u8; value], "text/plain");
        let none = HashMap::<&str, Variant<'_>>::new();
        let made: Said<(OwnedObjectPath, OwnedObjectPath)> = stranger
            .call(LOGIN, "Collection", "CreateItem", &(none, secret, true))
            .await;
        assert_eq!(made.map(drop), Err("NoSession".into()), "{start} {value}");
    }
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");
}

#[tokio::test]
async fn an_app_gets_its_password_also_if_nobody_can_write_down_whose_it_is() {
    let world = World::new();
    from_oo7(&world.keys, "chromium", "sesame");
    world.keys.has_a_full_disk(true);
    let app = world.app(program("chromium")).await;
    let item = app.search(&COOKIES).await.unwrap().0[0].to_string();
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");
    assert_eq!(world.keys.apps().unwrap()[0].row.about, "");
    world.keys.has_a_full_disk(false);
    assert_eq!(app.read(&item).await.unwrap(), b"sesame");
    assert_eq!(world.keys.apps().unwrap()[0].row.about, "chromium");
}

#[tokio::test]
async fn after_a_no_there_is_no_window_about_the_next_app() {
    let world = World::new();
    let mut items = Vec::new();
    for name in ["gh", "git", "mutt"] {
        let app = world.app(program(name)).await;
        items.push(app.save(name, &[("service", name)], b"1").await.unwrap());
    }
    let stranger = world.app(program("curl")).await;
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    for answer in [Answer::Once, Answer::No, Answer::Once] {
        world.keys.will_say(answer);
    }
    let (dismissed, unlocked) = stranger.unlock(&items).await;
    assert_eq!((dismissed, unlocked.len()), (false, 1));
    assert_eq!(world.asked().len(), 2);
}
