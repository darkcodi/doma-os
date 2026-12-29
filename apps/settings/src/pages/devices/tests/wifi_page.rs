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
        ["settings doma:settings/users/recovery-key"]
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
    bench.act(|frame, _| frame.end());
    bench.settle();
    assert!(bench.running() < running);
    assert_eq!(bench.running(), 0);
}

#[tokio::test]
async fn a_wifi_sign_in_has_one_private_file_of_its_own() {
    use doma_platform::network::{Network as _, Security};
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    act(&mut bench, |wifi| wifi.include(true));
    bench.settle();
    computer
        .network
        .router("Atelier!", Security::Login, Some("my secret"), 2);
    computer
        .network
        .join_account("login:Atelier!", "ada@example.org", "my secret")
        .await
        .unwrap();
    computer.network.router_gone("login:Atelier!");
    bench.settle();
    pick(&mut bench, "Atelier!");
    act(&mut bench, |wifi| wifi.include(true));
    bench.settle();
    assert_eq!(
        computer.kept().passwords["wifi-atelier-2"],
        "peap-mschapv2\nada@example.org\nmy secret"
    );
    assert_eq!(computer.kept().passwords["wifi-atelier"], "in the drawer");
    let toml = bench.fake.file("doma.toml");
    assert!(toml.contains("account = true") && toml.contains("wifi-atelier-2"));
    assert!(!toml.contains("ada@example.org") && !toml.contains("my secret"));
    act(&mut bench, |wifi| wifi.include(false));
    bench.settle();
    let toml = bench.fake.file("doma.toml");
    assert!(!toml.contains("Atelier!") && toml.contains("wifi-atelier"));
    assert!(
        computer
            .network
            .state()
            .borrow()
            .network("login:Atelier!")
            .unwrap()
            .saved
    );
}

#[tokio::test]
async fn wifi_refresh_waits_for_both_the_scan_and_three_seconds() {
    use std::time::Duration;

    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    let press = |bench: &mut Bench| bench.on::<WifiPage>(|page, _, cx| page.refresh(cx));
    let script = computer.network.script();
    let scans = || script.calls().iter().filter(|call| *call == "scan").count();
    assert_eq!(scans(), 1);
    assert!(bench.pass().is_empty());

    press(&mut bench);
    press(&mut bench);
    bench.settle();
    assert!(!model(&bench).scanning());
    assert!(!model(&bench).can_refresh());
    press(&mut bench);
    assert_eq!(bench.pass(), [Duration::from_secs(3)]);
    assert_eq!(scans(), 2);
    assert!(model(&bench).can_refresh());

    let gate = script.hold();
    press(&mut bench);
    assert_eq!(bench.pass(), [Duration::from_secs(3)]);
    assert!(model(&bench).scanning());
    press(&mut bench);
    gate.open();
    tokio::task::yield_now().await;
    bench.settle();
    assert_eq!(scans(), 3);
    assert!(model(&bench).can_refresh());
    assert!(bench.pass().is_empty());
}

#[tokio::test]
async fn wifi_refresh_after_turning_on_while_the_window_is_closed() {
    let computer = Computer::new().await;
    let mut bench = bench(&computer).await;
    bench.settle();
    act(&mut bench, |wifi| wifi.switch(false));
    bench.settle();
    let script = computer.network.script();
    let gate = script.hold();
    act(&mut bench, |wifi| wifi.switch(true));
    bench.settle();
    bench.act(|frame, cx| frame.close_wanted("wifi", cx));
    assert!(bench.frame.shown().next().is_none());
    gate.open();
    tokio::task::yield_now().await;
    bench.settle();
    assert!(!model(&bench).scanning());
    assert_eq!(script.calls().last().unwrap(), "set-wifi true");
    bench.act(|frame, cx| assert!(frame.show("wifi", cx)));
    bench.settle();
    assert_eq!(script.calls().last().unwrap(), "scan");
    assert!(model(&bench).can_refresh());
}
