//! The private network of Tailscale, with the real tailscaled, and Headscale as the server: two computers sign in and reach each
//! other, as far as each lets the others in. One of them is the way to the internet for the other, and for nobody else.
//!
//! What Doma knows and shows of all that is in `crates/platform/tests/contract/tailscale.rs`.

use doma_machines::*;

/// Does something as Doma does it for the owner, and gives what is known then.
fn tailscale(words: &str) -> Value {
    json(&amber(format!("use-tailscale {words}")))
}

fn until(place: &str, value: impl Into<Value>) -> Value {
    let value = value.into().to_string();
    tailscale(&format!("until {place} {}", quote(&value)))
}

/// Signs in, with what the person does on the web page. Its address has everything that the server has to know.
fn sign_in_to(server: &str) {
    let page = amber(format!("use-tailscale sign-in {server}"));
    let ticket = page.trim().strip_prefix(&format!("{server}/register/"));
    let ticket = ticket.unwrap_or_else(|| panic!("this is no page of the server: {page}"));
    machine_named("harbor").succeed(format!(
        "headscale auth register --auth-id {} --user ada",
        quote(ticket)
    ));
}

/// Which address the internet sees.
fn who() -> String {
    let command = format!("nc -w 5 {} 80 </dev/null", fact("internet"));
    let seen = machine().wait_until_succeeds_within(format!("{command} | grep ."), SOON);
    seen.trim().into()
}

/// Where the other computer is in the private network, once it is there.
fn address_of(name: &str) -> String {
    let seen = until(&format!("/devices/{name}/online"), true);
    text(&seen["devices"][name]["address"]).into()
}

pub fn test() {
    let (desktop, thinkpad, harbor) = (
        machine_named("desktop"),
        machine_named("thinkpad"),
        machine_named("harbor"),
    );
    start_all();
    harbor.wait_for_unit("dnsmasq.service");
    harbor.wait_until_succeeds("headscale users create ada --display-name 'Ada Example'");
    let server = format!("http://{}:8080", fact("router"));

    subtest("The owner signs in without a password, and nobody else may");
    for computer in [&desktop, &thinkpad] {
        at(computer);
        folders_shown();
        computer.wait_for_unit("tailscaled-set.service");
        computer.wait_until_succeeds(format!("nc -z {} 8080", fact("router")));
        if *computer == desktop {
            let command = quote(&format!("use-tailscale sign-in {server} 2>&1"));
            let said = computer.fail(format!("runuser -u bruno -- bash -c {command}"));
            assert!(said.contains("isn't allowed"), "{said}");
        }
        sign_in_to(&server);
        let now = until("/status", "On");
        assert_eq!(now["person"], "Ada Example", "{now}");
        assert_eq!(now["incoming"], *computer == desktop, "{now}");
    }

    subtest("Each reaches the other one only if that lets others in");
    at(&thinkpad);
    let of_desktop = address_of("desktop");
    let name = "getent ahostsv4 desktop.olive.example";
    let found = thinkpad.wait_until_succeeds_within(name, SOON);
    assert!(found.starts_with(&of_desktop), "{found}");
    thinkpad.wait_until_succeeds_within(format!("nc -z -w 5 {of_desktop} 22"), SOON);
    at(&desktop);
    let of_thinkpad = address_of("thinkpad");
    desktop.fail(format!("nc -z -w 2 {of_thinkpad} 22"));
    // It is there, but only in the network that has nothing to do with this.
    desktop.succeed("nc -z -w 5 192.168.1.13 22");

    subtest("Everything goes to the internet through the other computer");
    assert_eq!(tailscale("offer yes")["offer"], "Waiting");
    let nodes = json(&harbor.succeed("headscale nodes list --output json"));
    let node = list(&nodes)
        .into_iter()
        .find(|node| node["given_name"] == "desktop")
        .unwrap_or_else(|| panic!("no desktop: {nodes}"));
    harbor.succeed(format!(
        "headscale nodes approve-routes --identifier {} --routes 0.0.0.0/0,::/0",
        node["id"]
    ));
    until("/offer", "Yes");
    at(&thinkpad);
    assert_eq!(who(), "192.168.1.13");
    until("/devices/desktop/exit", true);
    let now = tailscale("exit desktop");
    assert_eq!(now["exit"], json!({"name": "desktop", "works": true}));
    assert_eq!(who(), "192.168.1.11");

    subtest("Whoever is in the same Wi-Fi as that computer doesn't get through it");
    thinkpad.succeed("tailscale set --shields-up=false");
    let enters = format!("nc -z -w 2 {of_thinkpad} 22");
    desktop.wait_until_succeeds_within(&enters, SOON);
    harbor.succeed(format!("ip route add {of_thinkpad}/32 via 192.168.1.11"));
    harbor.fail(format!("ping -c 1 -W 1 {of_thinkpad}"));
    harbor.fail(enters);
}
