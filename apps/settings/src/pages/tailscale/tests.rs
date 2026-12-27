//! The page without a window, against the network in memory.

use super::*;
use crate::pages::devices::tests::system::Computer;
use crate::service::News;
use crate::testing::{Bench, Fake, PROFILE};
use doma_bus::types::Pending;
use doma_platform::tailscale::{FakeTailscale, Tailscale as _};
use doma_profile::{Activation, Difference};

/// With the switch in the profile on, unless `on` says otherwise.
fn bench(tailscale: FakeTailscale, on: bool) -> (Bench, Computer) {
    let computer = Computer {
        tailscale: Arc::new(tailscale),
        ..Computer::default()
    };
    let profile = PROFILE.replace("[services]\n", &format!("[services]\ntailscale = {on}\n"));
    let fake = Fake::with(&profile, &["desktop", "thinkpad"]);
    let page = Tailscale::new(Arc::new(computer.clone()));
    let mut bench = Bench::new(fake, vec![Box::new(page)]);
    bench.settle();
    (bench, computer)
}

fn page(bench: &Bench) -> &Tailscale {
    bench.page::<Tailscale>()
}

fn scene(bench: &Bench) -> Scene {
    page(bench).scene(bench.frame.desk())
}

fn act(bench: &mut Bench, run: impl FnOnce(&mut Tailscale, &Desk, &mut Cx<Msg>)) {
    bench.on::<Tailscale>(run);
    bench.settle();
}

fn choose(bench: &mut Bench, name: &str) {
    let page = bench.frame.page_named("tailscale").expect("the page");
    let at = page.row_of(DEVICES, name, bench.frame.desk());
    act(bench, |page, desk, _| page.choose(at.expect(name), desk));
}

fn problems(bench: &Bench) -> String {
    page(bench).problems(bench.frame.desk()).join("\n")
}

fn stands(bench: &mut Bench, state: PendingState) {
    bench.fake.world().status.pending = vec![Pending {
        difference: Difference {
            key: KEY.into(),
            text: "Tailscale on".into(),
            activation: Activation::Rebuild,
            sensitive: false,
            computers: vec![],
        },
        state,
        snapshot: None,
        error: None,
        log: None,
    }];
    bench.fake.tell(News::Status);
    bench.settle();
}

#[tokio::test]
async fn from_the_switch_to_the_list_of_devices() {
    let (mut bench, computer) = bench(FakeTailscale::absent(), false);
    assert_eq!(scene(&bench), Scene::TurnedOff);
    act(&mut bench, |page, desk, cx| page.turn_on(desk, cx));
    assert!(bench.fake.file("doma.toml").contains("tailscale = true"));
    assert_eq!(bench.fake.sent("build").len(), 1);
    stands(&mut bench, PendingState::Building);
    assert_eq!(scene(&bench), Scene::NotActive(PendingState::Building));
    stands(&mut bench, PendingState::Built);
    // However long that takes, nobody is to blame.
    bench.pass();
    assert_eq!(scene(&bench), Scene::NotActive(PendingState::Built));

    bench.fake.world().status.pending.clear();
    bench.fake.tell(News::Status);
    let tailscale = computer.tailscale.clone();
    tailscale.change(|state| *state = FakeTailscale::signed_out().state().borrow().clone());
    bench.settle();
    assert_eq!(scene(&bench), Scene::SignedOut);

    act(&mut bench, |page, _, cx| page.sign_in(cx));
    let Scene::SigningIn(address) = scene(&bench) else {
        panic!("{:?}", scene(&bench));
    };
    assert_eq!(computer.kept().pages, [address]);
    tailscale.wants_approval(true);
    tailscale.signed_in();
    bench.settle();
    assert_eq!(scene(&bench), Scene::Approval);
    tailscale.approve();
    bench.settle();
    assert_eq!(scene(&bench), Scene::Connected);
    let rows = page(&bench).rows(bench.frame.desk());
    let rows: Vec<_> = rows
        .iter()
        .map(|row| (&*row.name, &*row.seen, &*row.owner))
        .collect();
    assert_eq!(
        rows,
        [
            ("thinkpad", "This computer", "You"),
            ("desktop", "Online", "You"),
            ("harbor", "Online", "The network"),
            ("macbook", "Online", "You"),
            ("pixel", "Online", "You"),
            ("attic", "20 December", "Mira Lind"),
        ]
    );
}

#[tokio::test]
async fn a_service_that_is_missing_gets_its_time_and_a_second_chance() {
    let (mut bench, computer) = bench(FakeTailscale::absent(), true);
    assert_eq!(scene(&bench), Scene::Loading);
    bench.pass();
    assert_eq!(scene(&bench), Scene::Silent);
    act(&mut bench, |page, _, cx| page.again(cx));
    assert_eq!(scene(&bench), Scene::Loading);
    computer
        .tailscale
        .change(|state| *state = FakeTailscale::new().state().borrow().clone());
    bench.settle();
    assert_eq!(scene(&bench), Scene::Connected);
    computer.tailscale.stop();
    bench.settle();
    assert_ne!(scene(&bench), Scene::Connected);
}

#[tokio::test]
async fn connects_disconnects_and_signs_out_after_a_question() {
    let (mut bench, computer) = bench(FakeTailscale::new(), true);
    act(&mut bench, |page, _, cx| page.connect(false, cx));
    assert_eq!(scene(&bench), Scene::Disconnected);
    let gate = computer.tailscale.script().hold();
    act(&mut bench, |page, _, cx| page.connect(true, cx));
    assert!(page(&bench).is_busy());
    gate.open();
    tokio::task::yield_now().await;
    bench.settle();
    assert_eq!(scene(&bench), Scene::Connected);
    assert!(!page(&bench).is_busy());

    act(&mut bench, |page, _, _| page.ask_to_sign_out());
    assert_eq!(bench.frame.windows().len(), 1);
    act(&mut bench, |page, _, _| page.stay());
    assert_eq!(scene(&bench), Scene::Connected);
    act(&mut bench, |page, _, cx| page.sign_out(cx));
    assert_eq!(scene(&bench), Scene::SignedOut);
    assert!(bench.frame.windows().is_empty());
}

#[tokio::test]
async fn a_sign_in_that_has_run_out_and_a_server_that_is_gone() {
    let (mut bench, computer) = bench(FakeTailscale::new(), true);
    computer.tailscale.expire();
    computer.tailscale.reachable(false);
    bench.settle();
    assert_eq!(scene(&bench), Scene::Expired);
    act(&mut bench, |page, _, cx| page.sign_in(cx));
    assert!(problems(&bench).contains("can't be reached"));
    computer.tailscale.reachable(true);
    act(&mut bench, |page, _, cx| page.sign_in(cx));
    assert!(matches!(scene(&bench), Scene::SigningIn(_)));
    assert_eq!(problems(&bench), "");
    // Without a browser, the page says what else to do.
    computer.kept().refuse = Some("No browser is installed here.");
    act(&mut bench, |page, _, cx| {
        page.open_page("https://example.org".into(), cx)
    });
    assert_eq!(problems(&bench), "No browser is installed here.");
}

#[tokio::test]
async fn names_and_addresses_are_copied_and_ssh_gets_a_terminal() {
    let (mut bench, _) = bench(FakeTailscale::new(), true);
    let copy = |bench: &mut Bench| {
        act(bench, |page, desk, cx| {
            page.copy_name(desk, cx);
            page.copy_address(desk, cx);
        })
    };
    // This computer is chosen until somebody clicks another one.
    copy(&mut bench);
    choose(&mut bench, "desktop");
    copy(&mut bench);
    assert_eq!(
        bench.copied,
        [
            "thinkpad.olive-heron.ts.net",
            "100.92.14.1",
            "desktop.olive-heron.ts.net",
            "100.92.14.2"
        ]
    );
    act(&mut bench, |page, desk, cx| page.ssh(desk, cx));
    let opened = bench.fake.sent("open");
    assert_eq!(opened.len(), 1);
    assert!(
        opened[0].starts_with("xdg-terminal-exec sh -c ssh "),
        "{opened:?}"
    );
    assert!(opened[0].ends_with(" desktop.olive-heron.ts.net"));
    // There is nothing to sign in to on a phone, on one that is off, and on this one.
    for name in ["pixel", "attic", "thinkpad"] {
        choose(&mut bench, name);
        act(&mut bench, |page, desk, cx| page.ssh(desk, cx));
    }
    assert_eq!(bench.fake.sent("open").len(), 1);
}

#[tokio::test]
async fn an_exit_node_is_used_and_says_when_it_is_gone() {
    let (mut bench, computer) = bench(FakeTailscale::new(), true);
    choose(&mut bench, "harbor");
    act(&mut bench, |page, desk, cx| page.toggle_exit(desk, cx));
    assert_eq!(page(&bench).exit(), Some("n-harbor"));
    act(&mut bench, |page, _, cx| page.set_local_network(true, cx));
    assert!(page(&bench).local_network());
    computer.tailscale.online("n-harbor", false);
    bench.settle();
    assert_eq!(page(&bench).lost_exit(), None);
    assert_eq!(
        problems(&bench),
        "harbor is offline, so nothing reaches the internet. Choose another one, or none."
    );
    computer
        .tailscale
        .change(|state| state.devices.retain(|device| device.id != "n-harbor"));
    bench.settle();
    assert_eq!(page(&bench).lost_exit(), Some("harbor"));
    assert!(problems(&bench).starts_with("harbor isn't in the network any more"));
    act(&mut bench, |page, _, cx| page.set_exit(None, cx));
    assert_eq!((page(&bench).exit(), problems(&bench).as_str()), (None, ""));
    assert_eq!(page(&bench).lost_exit(), None);

    act(&mut bench, |page, _, cx| page.set_offer(true, cx));
    assert!(page(&bench).offers());
    assert!(page(&bench).has_admin_page());
    assert_eq!(
        page(&bench).offer_note(),
        Some("An admin has to allow it first")
    );
    // Nobody gets through a computer that lets nobody in, whatever an admin says.
    computer.tailscale.change(|state| {
        state.offer = Offer::Yes;
        state.incoming = false;
    });
    bench.settle();
    assert_eq!(
        page(&bench).offer_note(),
        Some("Only works if devices may connect here")
    );
    assert!(!page(&bench).has_admin_page());
}

#[tokio::test]
async fn whether_others_may_connect_is_in_the_profile() {
    let (mut bench, _) = bench(FakeTailscale::new(), true);
    let on = |bench: &Bench| page(bench).incoming(bench.frame.desk());
    assert_eq!(on(&bench), Some(true));
    act(&mut bench, |page, desk, cx| {
        page.count_for(Reach::Here, desk, cx)
    });
    act(&mut bench, |page, desk, cx| {
        page.set_incoming(false, desk, cx)
    });
    assert_eq!(on(&bench), Some(false));
    let here = "hosts/desktop/doma.toml";
    assert!(bench.fake.file(here).contains("tailscale-incoming = false"));
    assert!(!bench.fake.file("doma.toml").contains("tailscale-incoming"));
    act(&mut bench, |page, desk, cx| {
        page.count_for(Reach::All, desk, cx)
    });
    assert!(
        bench
            .fake
            .file("doma.toml")
            .contains("tailscale-incoming = false")
    );
    assert_eq!(on(&bench), Some(false));
}

#[tokio::test]
async fn a_server_of_ones_own() {
    let (mut bench, computer) = bench(FakeTailscale::signed_out(), true);
    act(&mut bench, |page, _, cx| {
        page.toggle_server(cx);
        page.type_server(" headscale.example.org ".into());
        page.sign_in(cx);
    });
    let calls = computer.tailscale.script().calls();
    assert!(
        calls
            .iter()
            .any(|call| call.contains("https://headscale.example.org")),
        "{calls:?}"
    );
    // It was the wrong one, and the page that waits for the browser leads to another one, or back.
    assert!(matches!(scene(&bench), Scene::SigningIn(_)));
    act(&mut bench, |page, _, cx| page.toggle_server(cx));
    assert_eq!(scene(&bench), Scene::SignedOut);
    let typed = page(&bench).server();
    assert_eq!(typed, Some("https://headscale.example.org"));
    act(&mut bench, |page, _, cx| {
        page.toggle_server(cx);
        page.sign_in(cx);
    });
    assert_eq!(page(&bench).state().server, None);
    let Scene::SigningIn(address) = scene(&bench) else {
        panic!("{:?}", scene(&bench));
    };
    assert!(address.starts_with("https://login.tailscale.com/"));
}
