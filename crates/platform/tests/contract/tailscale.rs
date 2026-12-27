use crate::tailscaled::{Daemon, ME, Next};
use crate::{PATIENCE, contract, until, when};
use doma_platform::Error;
use doma_platform::tailscale::{
    Device, FakeTailscale, OWN_SERVER, Offer, Sort, Status, Tailscale, TailscaleState, Tailscaled,
};
use std::any::Any;
use std::path::Path;
use tokio::sync::watch;

/// Everything around the adapter that a test can change. It starts connected, in the network that [`FakeTailscale`]
/// describes, and other computers may connect to this one.
#[async_trait::async_trait]
trait World: Sync {
    fn tailscale(&self) -> &dyn Tailscale;
    /// The person signs in on the web page.
    async fn signs_in(&self);
    /// Whether an admin has to let new computers in.
    async fn wants_approval(&self, on: bool);
    /// An admin lets this computer in, and allows it as an exit node.
    async fn approve(&self);
    async fn expire(&self);
    async fn server(&self, reachable: bool);
    /// Another device is switched on or off.
    async fn online(&self, id: &str, on: bool);
    /// Another device sends a file to this computer.
    async fn arrives(&self, name: &str, content: &[u8]);
    /// The files that others got from here: the ID of the device and the name.
    fn sent(&self) -> Vec<(String, String)>;
    fn deny(&self);
    fn never(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    /// How many requests have come so far.
    fn calls(&self) -> usize;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    shows_the_network,
    signs_out_and_in_again,
    signs_in_at_a_server_of_ones_own,
    waits_for_an_admin,
    says_when_the_sign_in_has_run_out,
    says_when_the_server_cannot_be_reached,
    disconnects_and_connects,
    follows_the_other_devices,
    goes_to_the_internet_through_another_device,
    offers_itself_as_an_exit_node,
    does_not_offer_and_use_an_exit_node_at_once,
    sends_a_file,
    sends_nothing_that_cannot_arrive,
    receives_files_and_replaces_none,
    keeps_a_file_that_has_no_place,
    loses_no_file_when_nobody_waits_any_more,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    gives_up_on_an_answer_that_never_comes,
    survives_the_end_of_the_service,
);

fn now(world: &dyn World) -> TailscaleState {
    world.tailscale().state().borrow().clone()
}

/// Asks for the page, and gives its address.
async fn page(world: &dyn World, server: Option<&str>) -> String {
    let page = world.tailscale().sign_in(server).await.unwrap().unwrap();
    assert_eq!(now(world).status, Status::SigningIn { page: page.clone() });
    page
}

async fn shows_the_network(world: &dyn World) {
    let now = now(world);
    assert_eq!(
        (now.available, &now.status, now.unreachable),
        (true, &Status::On, false)
    );
    assert_eq!((now.server.as_ref(), now.names), (None, true));
    assert_eq!(now.network.as_deref(), Some("example.org"));
    let person = now.person.as_ref().unwrap();
    assert_eq!(
        (person.name.as_str(), person.login.as_str()),
        ("Ana Costa", "ana@example.org")
    );
    let computer = now.computer.as_ref().unwrap();
    assert_eq!(computer.name, "thinkpad");
    assert_eq!(computer.full_name, "thinkpad.olive-heron.ts.net");
    assert_eq!(computer.address, Some([100, 92, 14, 1].into()));
    assert!(computer.until.is_some());
    assert_eq!((now.exit.as_ref(), now.offer), (None, Offer::No));
    assert!(now.incoming && !now.local_network && now.problems.is_empty());

    let list: Vec<_> = now
        .devices
        .iter()
        .map(|d| {
            (
                d.name.as_str(),
                d.sort,
                d.system.as_str(),
                d.owner.as_deref(),
            )
        })
        .collect();
    let ana = Some("Ana Costa");
    assert_eq!(
        list,
        [
            ("desktop", Sort::Computer, "Linux", ana),
            ("harbor", Sort::Computer, "Linux", None),
            ("macbook", Sort::Computer, "macOS", ana),
            ("pixel", Sort::Phone, "Android", ana),
            ("attic", Sort::Computer, "Windows", Some("Mira Lind")),
        ]
    );
    let names = |what: fn(&Device) -> bool| {
        let all = now.devices.iter().filter(|device| what(device));
        all.map(|device| device.name.as_str()).collect::<Vec<_>>()
    };
    assert_eq!(names(|d| d.mine), ["desktop", "macbook", "pixel"]);
    assert_eq!(names(|d| d.files), ["desktop", "macbook", "pixel"]);
    assert_eq!(names(|d| d.exit), ["harbor"]);
    assert_eq!(names(|d| !d.online), ["attic"]);
    assert_eq!(names(|d| d.seen.is_some()), ["attic"]);
    assert!(now.shared());
    let desktop = now.device("n-desktop").unwrap();
    assert_eq!(now.reach(desktop), "desktop.olive-heron.ts.net");
}

async fn signs_out_and_in_again(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.set_exit(Some("n-harbor")).await.unwrap();
    tailscale.sign_out().await.unwrap();
    let nobody = TailscaleState {
        available: true,
        // This comes from the profile, and a sign-out changes nothing about it.
        incoming: true,
        ..TailscaleState::default()
    };
    assert_eq!(*state.borrow(), nobody);
    // Twice is fine.
    tailscale.sign_out().await.unwrap();

    let first = page(world, None).await;
    assert!(first.starts_with("https://"), "{first}");
    // Somebody has closed the page, and asks for it again.
    page(world, None).await;
    world.signs_in().await;
    let now = until(&mut state, |s| {
        s.status == Status::On && s.devices.len() == 5
    })
    .await;
    assert_eq!(now.exit, None);
    // Already in.
    assert_eq!(tailscale.sign_in(None).await, Ok(None));
}

async fn signs_in_at_a_server_of_ones_own(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    let server = "https://headscale.example.org";
    tailscale.sign_out().await.unwrap();
    // Whoever has typed the wrong one gets back.
    page(world, Some("https://headscale.example.com")).await;
    let own = page(world, Some(OWN_SERVER)).await;
    assert!(!own.contains("headscale"), "{own}");
    assert_eq!(now(world).server, None);
    let page = page(world, Some(server)).await;
    assert!(page.starts_with(server), "{page}");
    world.signs_in().await;
    let now = until(&mut state, |s| s.status == Status::On).await;
    assert_eq!(now.server.as_deref(), Some(server));
    // After signing out, it is Tailscale's own again.
    tailscale.sign_out().await.unwrap();
    assert_eq!(state.borrow().server, None);
}

async fn waits_for_an_admin(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.sign_out().await.unwrap();
    world.wants_approval(true).await;
    page(world, None).await;
    world.signs_in().await;
    let now = until(&mut state, |s| s.status == Status::Approval).await;
    assert!(now.devices.is_empty());
    world.approve().await;
    until(&mut state, |s| {
        s.status == Status::On && s.devices.len() == 5
    })
    .await;
}

async fn says_when_the_sign_in_has_run_out(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    world.expire().await;
    let now = until(&mut state, |s| s.status == Status::Expired).await;
    assert!(now.devices.is_empty());
    assert_eq!(now.computer.unwrap().name, "thinkpad");
    let answer = tailscale.set_connected(true).await;
    let again = "Your sign-in to Tailscale has run out. Sign in again.";
    assert_eq!(answer, Err(Error::Refused(again.into())));
    page(world, None).await;
    world.signs_in().await;
    until(&mut state, |s| {
        s.status == Status::On && s.devices.len() == 5
    })
    .await;
}

async fn says_when_the_server_cannot_be_reached(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    world.server(false).await;
    // It is still signed in, but no longer connected.
    let answer = tailscale.sign_out().await;
    assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    assert_eq!(state.borrow().status, Status::Off);
    world.server(true).await;
    until(&mut state, |s| !s.unreachable).await;
    tailscale.sign_out().await.unwrap();
    assert_eq!(state.borrow().status, Status::SignedOut);

    world.server(false).await;
    let answer = tailscale.sign_in(None).await;
    let sentence =
        "The server of Tailscale can't be reached. Check your connection to the internet.";
    assert_eq!(answer, Err(Error::Unavailable(sentence.into())));
    until(&mut state, |s| s.unreachable).await;
    world.server(true).await;
    page(world, None).await;
    assert!(!state.borrow().unreachable);
}

async fn disconnects_and_connects(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.set_connected(false).await.unwrap();
    let now = state.borrow().clone();
    assert_eq!(now.status, Status::Off);
    assert!(now.devices.is_empty());
    assert_eq!(now.computer.unwrap().name, "thinkpad");
    assert_eq!(now.person.unwrap().login, "ana@example.org");
    tailscale.set_connected(false).await.unwrap();
    tailscale.set_connected(true).await.unwrap();
    assert_eq!(state.borrow().status, Status::On);
    until(&mut state, |s| s.devices.len() == 5).await;

    tailscale.sign_out().await.unwrap();
    let answer = tailscale.set_connected(true).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
}

async fn follows_the_other_devices(world: &dyn World) {
    let mut state = world.tailscale().state();
    world.online("n-desktop", false).await;
    let gone = |s: &TailscaleState| s.device("n-desktop").is_some_and(|d| !d.online);
    let now = until(&mut state, gone).await;
    let desktop = now.device("n-desktop").unwrap();
    assert!(desktop.seen.is_some() && !desktop.files);
    // Those that are online come first.
    let order: Vec<&str> = now.devices.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(order, ["harbor", "macbook", "pixel", "attic", "desktop"]);
    assert_eq!(now.targets().count(), 2);
    world.online("n-desktop", true).await;
    let now = until(&mut state, |s| !gone(s)).await;
    let desktop = now.device("n-desktop").unwrap();
    assert!(desktop.seen.is_none() && desktop.files);
}

async fn goes_to_the_internet_through_another_device(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.set_exit(Some("n-harbor")).await.unwrap();
    let exit = state.borrow().exit.clone().unwrap();
    assert_eq!((exit.name.as_str(), exit.works), ("harbor", true));
    tailscale.set_local_network(true).await.unwrap();
    assert!(state.borrow().local_network);

    // Nothing reaches the internet until it is back or another one is chosen.
    world.online("n-harbor", false).await;
    until(&mut state, |s| s.exit.as_ref().is_some_and(|e| !e.works)).await;
    world.online("n-harbor", true).await;
    until(&mut state, |s| s.exit.as_ref().is_some_and(|e| e.works)).await;
    // It stays chosen without a connection.
    tailscale.set_connected(false).await.unwrap();
    assert_eq!(state.borrow().exit.as_ref().unwrap().id, "n-harbor");
    tailscale.set_connected(true).await.unwrap();

    let answer = tailscale.set_exit(Some("n-nobody")).await;
    assert!(matches!(answer, Err(Error::NotFound(_))), "{answer:?}");
    let answer = tailscale.set_exit(Some("n-desktop")).await;
    let sentence = "desktop doesn't offer itself as an exit node.";
    assert_eq!(answer, Err(Error::Refused(sentence.into())));
    tailscale.set_exit(None).await.unwrap();
    assert_eq!(state.borrow().exit, None);
    // It counts for the next one, too.
    assert!(state.borrow().local_network);
}

async fn offers_itself_as_an_exit_node(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.set_offer(true).await.unwrap();
    assert_eq!(state.borrow().offer, Offer::Waiting);
    world.approve().await;
    until(&mut state, |s| s.offer == Offer::Yes).await;
    tailscale.set_offer(false).await.unwrap();
    assert_eq!(state.borrow().offer, Offer::No);
}

async fn does_not_offer_and_use_an_exit_node_at_once(world: &dyn World) {
    let tailscale = world.tailscale();
    tailscale.set_offer(true).await.unwrap();
    let answer = tailscale.set_exit(Some("n-harbor")).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(now(world).exit, None);
    tailscale.set_offer(false).await.unwrap();
    tailscale.set_exit(Some("n-harbor")).await.unwrap();
    let answer = tailscale.set_offer(true).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(now(world).offer, Offer::No);
}

async fn sends_a_file(world: &dyn World) {
    let folder = tempfile::tempdir().unwrap();
    // Everything in here has to be written differently in an address.
    let name = "Caf\u{e9} 100% #1?.txt";
    std::fs::write(folder.path().join(name), "two coffees").unwrap();
    let (sent, progress) = watch::channel(0);
    let file = folder.path().join(name);
    let work = world.tailscale().send("n-desktop", &file, &sent);
    work.await.unwrap();
    assert_eq!(*progress.borrow(), 11);
    assert_eq!(world.sent(), [("n-desktop".into(), name.into())]);
}

async fn sends_nothing_that_cannot_arrive(world: &dyn World) {
    let tailscale = world.tailscale();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("notes.txt");
    std::fs::write(&file, "x").unwrap();
    let (sent, _) = watch::channel(0);
    let fails = async |id: &str, file: &Path| tailscale.send(id, file, &sent).await.unwrap_err();
    assert_eq!(
        fails("n-attic", &file).await,
        Error::Refused("attic is offline.".into())
    );
    let answer = fails("n-harbor", &file).await;
    assert!(matches!(answer, Error::Refused(_)), "{answer:?}");
    let answer = fails("n-nobody", &file).await;
    assert!(matches!(answer, Error::NotFound(_)), "{answer:?}");
    let answer = fails("n-desktop", folder.path()).await;
    assert!(matches!(answer, Error::Refused(_)), "{answer:?}");
    let answer = fails("n-desktop", &folder.path().join("gone.txt")).await;
    let sentence = "gone.txt isn't there any more.";
    assert_eq!(answer, Error::NotFound(sentence.into()));
    tailscale.set_connected(false).await.unwrap();
    let answer = fails("n-desktop", &file).await;
    assert!(matches!(answer, Error::Refused(_)), "{answer:?}");
    assert!(world.sent().is_empty());
}

fn names(folder: &Path) -> Vec<String> {
    let all = std::fs::read_dir(folder).unwrap();
    let mut names: Vec<String> = all
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

async fn receives_files_and_replaces_none(world: &dyn World) {
    let tailscale = world.tailscale();
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    std::fs::write(folder.join("notes.txt"), "mine").unwrap();
    // One came while nobody was waiting.
    world.arrives("notes.txt", b"theirs").await;
    let first = tailscale.receive(folder).await.unwrap();
    assert_eq!(first, folder.join("notes 2.txt"));
    assert_eq!(std::fs::read(&first).unwrap(), b"theirs");

    let (second, ()) = tokio::join!(tailscale.receive(folder), async {
        tokio::task::yield_now().await;
        world.arrives("Caf\u{e9} 100%.txt", b"").await;
    });
    assert_eq!(second.unwrap(), folder.join("Caf\u{e9} 100%.txt"));
    assert_eq!(std::fs::read(folder.join("notes.txt")).unwrap(), b"mine");
    // Nothing is left of the way there.
    assert_eq!(
        names(folder),
        ["Caf\u{e9} 100%.txt", "notes 2.txt", "notes.txt"]
    );
}

async fn keeps_a_file_that_has_no_place(world: &dyn World) {
    let tailscale = world.tailscale();
    let folder = tempfile::tempdir().unwrap();
    let absent = folder.path().join("Downloads");
    world.arrives("one.txt", b"1").await;
    let answer = tailscale.receive(&absent).await;
    assert!(matches!(answer, Err(Error::Failed(_))), "{answer:?}");
    std::fs::create_dir(&absent).unwrap();
    // It comes along with the next one, in any order.
    world.arrives("two.txt", b"2").await;
    tailscale.receive(&absent).await.unwrap();
    tailscale.receive(&absent).await.unwrap();
    assert_eq!(names(&absent), ["one.txt", "two.txt"]);
}

async fn loses_no_file_when_nobody_waits_any_more(world: &dyn World) {
    let tailscale = world.tailscale();
    let folder = tempfile::tempdir().unwrap();
    let mut waiting = tailscale.receive(folder.path());
    assert!(futures_util::poll!(&mut waiting).is_pending());
    drop(waiting);
    world.arrives("notes.txt", b"theirs").await;
    let file = tailscale.receive(folder.path()).await.unwrap();
    assert_eq!(std::fs::read(file).unwrap(), b"theirs");
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    let before = now(world);
    world.deny();
    let answer = world.tailscale().set_exit(Some("n-harbor")).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(now(world), before);
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    let before = world.calls();
    let gate = world.hold();
    let (late, ()) = tokio::join!(tailscale.set_local_network(true), async {
        when(|| world.calls() > before).await;
        world.online("n-pixel", false).await;
        until(&mut state, |s| s.targets().count() == 2).await;
        tailscale.set_exit(Some("n-harbor")).await.unwrap();
        assert!(!state.borrow().local_network);
        drop(gate);
    });
    late.unwrap();
    assert!(state.borrow().local_network);
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.tailscale().set_connected(false).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let tailscale = world.tailscale();
    let mut state = tailscale.state();
    tailscale.set_exit(Some("n-harbor")).await.unwrap();
    world.stop().await;
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, TailscaleState::default());
    let answer = tailscale.set_connected(true).await;
    let sentence = "Tailscale isn't running.";
    assert_eq!(answer, Err(Error::Unavailable(sentence.into())));
    world.start().await;
    let now = until(&mut state, |s| {
        s.status == Status::On && s.devices.len() == 5
    })
    .await;
    assert_eq!(now.exit.unwrap().name, "harbor");
}

struct Fake(FakeTailscale);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeTailscale::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn tailscale(&self) -> &dyn Tailscale {
        &self.0
    }
    async fn signs_in(&self) {
        self.0.signed_in();
    }
    async fn wants_approval(&self, on: bool) {
        self.0.wants_approval(on);
    }
    async fn approve(&self) {
        self.0.approve();
    }
    async fn expire(&self) {
        self.0.expire();
    }
    async fn server(&self, reachable: bool) {
        self.0.reachable(reachable);
    }
    async fn online(&self, id: &str, on: bool) {
        self.0.online(id, on);
    }
    async fn arrives(&self, name: &str, content: &[u8]) {
        self.0.arrives(name, content);
    }
    fn sent(&self) -> Vec<(String, String)> {
        self.0.sent()
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.0.script().hold())
    }
    fn calls(&self) -> usize {
        self.0.script().calls().len()
    }
    async fn stop(&self) {
        self.0.stop();
    }
    async fn start(&self) {
        self.0.start();
    }
}

struct Real {
    daemon: Daemon,
    tailscale: Tailscaled,
}

impl Real {
    async fn new() -> Real {
        let daemon = Daemon::start().await;
        let tailscale = Tailscaled::with(&daemon.connection, &daemon.socket(), ME, PATIENCE).await;
        Real { daemon, tailscale }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn tailscale(&self) -> &dyn Tailscale {
        &self.tailscale
    }
    async fn signs_in(&self) {
        self.daemon.room().signs_in();
    }
    async fn wants_approval(&self, on: bool) {
        self.daemon.room().approval = on;
    }
    async fn approve(&self) {
        self.daemon.room().approve();
    }
    async fn expire(&self) {
        self.daemon.room().expire();
    }
    async fn server(&self, reachable: bool) {
        self.daemon.room().server(reachable);
    }
    async fn online(&self, id: &str, on: bool) {
        self.daemon.room().online(id, on);
    }
    async fn arrives(&self, name: &str, content: &[u8]) {
        self.daemon.room().arrives(name, content);
    }
    fn sent(&self) -> Vec<(String, String)> {
        self.daemon.room().sent.clone()
    }
    fn deny(&self) {
        self.daemon.room().next.push_back(Next::Deny);
    }
    fn never(&self) {
        self.daemon.room().next.push_back(Next::Never);
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        let (gate, waiting) = watch::channel(());
        self.daemon.room().next.push_back(Next::Wait(waiting));
        Box::new(gate)
    }
    fn calls(&self) -> usize {
        self.daemon.room().calls
    }
    async fn stop(&self) {
        self.daemon.runs(false);
    }
    async fn start(&self) {
        self.daemon.runs(true);
    }
}

/// A sign-out forgets who may change something, and that others may not connect.
#[tokio::test]
async fn a_sign_out_leaves_the_profile_in_force() {
    crate::soon(async {
        let real = Real::new().await;
        real.daemon.room().shields = true;
        real.tailscale.sign_out().await.unwrap();
        assert!(!real.tailscale.state().borrow().incoming);
        page(&real, None).await;
        assert_eq!(real.daemon.systemd.calls(), ["Manager.RestartUnit"]);
    })
    .await;
}

/// tailscaled doesn't manage that by itself.
#[tokio::test]
async fn connects_again_after_a_sign_out_that_did_not_reach_the_server() {
    crate::soon(async {
        let real = Real::new().await;
        real.daemon.room().shields = true;
        real.daemon.room().server(false);
        real.tailscale.sign_out().await.unwrap_err();
        real.daemon.room().server(true);
        real.tailscale.set_connected(true).await.unwrap();
        assert_eq!(real.tailscale.state().borrow().status, Status::On);
        let room = real.daemon.room();
        assert_eq!(
            (&room.prefs["LoggedOut"], &room.prefs["OperatorUser"]),
            (&false.into(), &ME.into())
        );
    })
    .await;
}

/// As after a sign-out in a terminal, or on a computer that had Tailscale before Doma knew about it.
#[tokio::test]
async fn whoever_is_not_the_operator_becomes_it() {
    crate::soon(async {
        let real = Real::new().await;
        let tailscale = &real.tailscale;
        real.daemon.room().prefs["OperatorUser"] = "".into();
        real.stop().await;
        until(&mut tailscale.state(), |s| !s.available).await;
        real.start().await;
        until(&mut tailscale.state(), |s| s.available).await;
        tailscale.set_exit(Some("n-harbor")).await.unwrap();
        assert_eq!(real.daemon.systemd.calls(), ["Manager.RestartUnit"]);

        // Whoever waits for files does it, too, and doesn't ask again and again if that is of no use.
        real.daemon.room().prefs["OperatorUser"] = "bob".into();
        real.daemon.systemd.fail(
            "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
            "Interactive authentication required.",
        );
        let folder = tempfile::tempdir().unwrap();
        real.stop().await;
        until(&mut tailscale.state(), |s| !s.available).await;
        real.start().await;
        let mut waiting = tailscale.receive(folder.path());
        tokio::select! {
            file = &mut waiting => panic!("{file:?}"),
            () = when(|| real.daemon.systemd.calls().len() == 2) => {}
        }
        real.arrives("notes.txt", b"theirs").await;
        assert!(waiting.await.unwrap().ends_with("notes.txt"));
    })
    .await;
}

/// A server can send the same thing again and again, as one does after it has removed this computer.
#[tokio::test]
async fn asks_nothing_about_what_it_knows() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.tailscale.state();
        real.online("n-pixel", false).await;
        until(&mut state, |s| s.targets().count() == 2).await;
        let asked = real.daemon.room().asked;
        for port in 0..100 {
            let same = serde_json::json!({"ID": 4, "StableID": "n-pixel", "Online": false,
                "Endpoints": [format!("192.0.2.1:{port}")]});
            let mut room = real.daemon.room();
            room.say(serde_json::json!({ "PeersChanged": [same], "UserProfiles": {} }));
            room.say(serde_json::json!({ "Engine": {"NumLive": 1, "LiveDERPs": 1} }));
        }
        real.daemon
            .room()
            .say(serde_json::json!({"Health": {"Warnings": {
            "no-derp-home": {"Severity": "medium", "Text": "No relay."}}}}));
        until(&mut state, |s| s.problems == ["No relay."]).await;
        assert_eq!(real.daemon.room().asked, asked);
    })
    .await;
}
