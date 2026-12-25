use std::sync::Arc;

use super::system::Computer;
use crate::pages::devices::wifi::Wifi;
use crate::pages::devices::wifi_page::WifiPage;
use crate::pages::devices::{Body, Password};
use crate::testing::{Bench, Fake};

async fn bench(computer: &Computer) -> Bench {
    Bench::new(
        Fake::new(),
        vec![Box::new(WifiPage::new(Arc::new(computer.clone())))],
    )
}

fn act(bench: &mut Bench, run: impl FnOnce(&mut Wifi) -> Vec<crate::pages::devices::wifi::Ask>) {
    bench.on::<WifiPage>(|page, _, cx| page.act(cx, run));
}

fn pick(bench: &mut Bench, name: &str) {
    act(bench, |wifi| {
        wifi.select(wifi.row_of(name).expect("a row"));
        Vec::new()
    });
}

fn model(bench: &Bench) -> &Wifi {
    &bench.page::<WifiPage>().model
}

fn status(bench: &Bench, name: &str) -> &'static str {
    match model(bench).body() {
        Body::Rows(rows) => rows.iter().find(|r| r.name == name).expect("a row").status,
        Body::Words { text, .. } => panic!("{text}"),
    }
}

fn words(bench: &Bench) -> String {
    match model(bench).body() {
        Body::Words { text, .. } => text,
        Body::Rows(rows) => panic!("{rows:?}"),
    }
}

#[tokio::test]
async fn shows_the_networks_and_looks_for_more() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    assert_eq!(words(&bench), "Looking for networks…");
    bench.settle();
    assert_eq!(status(&bench, "Atelier"), "Connected");
    assert_eq!(status(&bench, "Lindqvist"), "Needs a password");
    assert_eq!(computer.network.script().calls().last().unwrap(), "scan");
    computer.network.router_gone("open:Harbor Cafe");
    bench.settle();
    assert!(model(&bench).row_of("Harbor Cafe").is_none());
}

#[tokio::test]
async fn says_the_address_and_the_speed() {
    use crate::pages::devices::wifi_page::seen;
    use doma_platform::network::{Details, Network as _};
    let computer = Computer::new().await;
    let mut state = computer.network.state().borrow().clone();
    let networks = &mut state.wifi.as_mut().expect("Wi-Fi").networks;
    networks[0].details = Some(Details {
        address: Some([192, 168, 1, 24].into()),
        mbits: Some(866),
    });
    let mut wifi = Wifi::new(Default::default());
    wifi.seen(seen(state).expect("a service"));
    let facts = wifi.details().expect("details").facts;
    assert_eq!(facts[0], ("Address", "192.168.1.24".into()));
    assert_eq!(facts[1], ("Speed", "866 Mbit/s".into()));
}

#[tokio::test]
async fn connects_late_and_with_the_wrong_password_first() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    pick(&mut bench, "Lindqvist");
    let gate = computer.network.script().hold();
    act(&mut bench, |wifi| {
        wifi.type_password(Password::new("just a guess"));
        wifi.connect()
    });
    bench.settle();
    assert_eq!(status(&bench, "Lindqvist"), "Connecting…");
    gate.open();
    // The gate wakes the work from another task.
    tokio::task::yield_now().await;
    bench.settle();
    let details = model(&bench).details().expect("details");
    assert_eq!(
        details.trouble.as_deref(),
        Some("The password for Lindqvist is wrong.")
    );
    assert!(details.password);
    act(&mut bench, |wifi| {
        wifi.type_password(Password::new("the neighbour's own"));
        wifi.connect()
    });
    bench.settle();
    assert_eq!(status(&bench, "Lindqvist"), "Connected");
}

#[tokio::test]
async fn puts_the_password_into_the_repository_before_the_profile_names_it() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    act(&mut bench, |wifi| wifi.include(true));
    bench.settle();
    assert_eq!(computer.kept().passwords["wifi-atelier"], "in the drawer");
    let toml = bench.fake.file("doma.toml");
    assert!(
        toml.ends_with("\n[[wifi]]\nname = \"Atelier\"\npassword = \"wifi-atelier\"\n"),
        "{toml}"
    );
    act(&mut bench, |wifi| wifi.include(false));
    bench.settle();
    assert!(!bench.fake.file("doma.toml").contains("Atelier"));
    assert!(!model(&bench).details().unwrap().include.unwrap().on);
}

#[tokio::test]
async fn a_password_that_cant_be_encrypted_isnt_named_either() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    computer.kept().refuse = Some("This computer has no key yet.");
    act(&mut bench, |wifi| wifi.include(true));
    bench.settle();
    let details = model(&bench).details().unwrap();
    assert_eq!(
        details.trouble.as_deref(),
        Some("This computer has no key yet.")
    );
    assert!(!details.include.unwrap().on);
    assert!(bench.fake.sent("apply").is_empty());
}

#[tokio::test]
async fn leads_to_the_recovery_key_if_there_is_none() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    computer.kept().needs_recovery_key = true;
    act(&mut bench, |wifi| wifi.include(true));
    bench.settle();
    let details = model(&bench).details().unwrap();
    assert!(!details.include.unwrap().on);
    assert!(details.trouble.unwrap().contains("recovery key"));
    assert_eq!(details.mend.unwrap().text, "Recovery key…");
    assert!(computer.kept().passwords.is_empty());
    act(&mut bench, Wifi::make_recovery_key);
    bench.settle();
    assert_eq!(
        bench.fake.sent("open"),
        ["settings doma:settings/computers/recovery-key"]
    );
}

#[tokio::test]
async fn the_network_service_can_stop_and_start() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    computer.network.stop();
    bench.settle();
    assert_eq!(
        words(&bench),
        "Wi-Fi isn't available, because the network service isn't running."
    );
    computer.network.start();
    bench.settle();
    assert_eq!(status(&bench, "Atelier"), "Connected");
}

#[tokio::test]
async fn trying_again_too_early_says_so_again() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    computer.network.stop();
    bench.settle();
    let gone = words(&bench);
    bench.on::<WifiPage>(|page, _, cx| page.again(cx));
    assert_eq!(words(&bench), "Looking for networks…");
    bench.settle();
    assert_eq!(words(&bench), gone);
    computer.network.start();
    bench.settle();
    assert_eq!(status(&bench, "Atelier"), "Connected");
}

#[tokio::test]
async fn nothing_goes_on_out_of_sight() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    let running = bench.running();
    bench.act(|frame, _| frame.close());
    bench.settle();
    assert!(bench.running() < running);
    assert_eq!(bench.running(), 0);
}
