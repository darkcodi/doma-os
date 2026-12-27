//! The private network of Tailscale, from signing in to a file from one computer to the other. Doma does it with the real
//! tailscaled, and the server is Headscale.

use doma_machines::*;

/// Does something as Doma does it for the owner, and gives what is known then.
fn tailscale(words: &str) -> Value {
    json(&amber(format!("use-tailscale {words}")))
}

fn until(place: &str, value: impl Into<Value>) -> Value {
    let value = value.into().to_string();
    tailscale(&format!("until {place} {}", quote(&value)))
}

/// What Doma says instead of doing it.
fn refused_to(user: &str, words: &str) -> String {
    let command = quote(&format!("use-tailscale {words} 2>&1"));
    machine().fail(format!("runuser -u {user} -- bash -c {command}"))
}

/// What the person does on the web page. Its address has everything that the server has to know.
fn sign_in_at_the_server(page: &str) {
    let ticket = page.trim().rsplit('/').next().expect("no address");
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

fn resolves(name: &str, address: &Value) {
    let found = machine().wait_until_succeeds_within(format!("getent ahostsv4 {name}"), SOON);
    assert!(found.starts_with(text(address)), "{name}: {found}");
}

/// Waits for a file that nobody but the taskbar can have put there.
fn arrived(path: &str, content: &str) {
    machine().wait_for_file(path, SOON);
    assert_eq!(machine().succeed(format!("cat {}", quote(path))), content);
    let owner = machine().succeed(format!("stat -c %U {}", quote(path)));
    assert_eq!(owner.trim(), "amber");
}

const SSH: &str = "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=8";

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

    subtest(
        "The owner may use Tailscale from the first start on, and nobody else gets more than a look",
    );
    for computer in [&desktop, &thinkpad] {
        at(computer);
        folders_shown();
        computer.wait_for_unit("tailscaled-set.service");
        computer.wait_until_succeeds(format!("nc -z {} 8080", fact("router")));
        let now = tailscale("state");
        assert_eq!(now["status"], "SignedOut", "{now}");
        assert_eq!(now["incoming"], *computer == desktop, "{now}");
        let said = refused_to("bruno", &format!("sign-in {server}"));
        assert!(said.contains("isn't allowed"), "{said}");
    }

    subtest(
        "Signing in gives an address, and the rest follows by itself once the person is done there",
    );
    for computer in [&desktop, &thinkpad] {
        at(computer);
        let page = amber(format!("use-tailscale sign-in {server}"));
        assert!(page.starts_with(&format!("{server}/register/")), "{page}");
        // The second time, there is another one or the same. Both are good.
        let page = amber(format!("use-tailscale sign-in {server}"));
        sign_in_at_the_server(&page);
        let now = until("/status", "On");
        assert_eq!(now["person"], "Ada Example", "{now}");
        assert_eq!(now["server"], *server, "{now}");
        let name = format!("{}.olive.example", computer.name());
        assert_eq!(now["computer"], *name, "{now}");
    }

    subtest("They see each other, by name as well, whoever answers questions about names");
    at(&desktop);
    let seen = until("/devices/thinkpad/online", true);
    let of_thinkpad = &seen["devices"]["thinkpad"];
    assert_eq!(of_thinkpad["mine"], true, "{seen}");
    assert_eq!(of_thinkpad["reach"], "thinkpad.olive.example");
    resolves("thinkpad.olive.example", &of_thinkpad["address"]);
    resolves("thinkpad", &of_thinkpad["address"]);
    at(&thinkpad);
    let seen = until("/devices/desktop/online", true);
    let of_desktop = &seen["devices"]["desktop"];
    resolves("desktop.olive.example", &of_desktop["address"]);
    resolves("desktop", &of_desktop["address"]);
    for computer in [&desktop, &thinkpad] {
        at(computer);
        // From the server of the network, which is `network.dns` on the thinkpad.
        resolves("printer.example", &json!("192.168.1.77"));
    }

    subtest("SSH leads to the computer that allows it, and not to the other one");
    for computer in [&desktop, &thinkpad] {
        at(computer);
        amber("mkdir -m 700 -p .ssh && ssh-keygen -q -t ed25519 -N '' -f .ssh/id_ed25519");
    }
    let keys = [&desktop, &thinkpad].map(|computer| {
        at(computer);
        amber("cat .ssh/id_ed25519.pub")
    });
    for (computer, key) in [(&desktop, &keys[1]), (&thinkpad, &keys[0])] {
        at(computer);
        amber(format!("echo {} > .ssh/authorized_keys", quote(key.trim())));
        computer.wait_for_unit("sshd.service");
    }
    at(&thinkpad);
    let name = amber(format!("{SSH} desktop.olive.example hostname"));
    assert_eq!(name.trim(), "desktop");
    at(&desktop);
    let command = format!("{SSH} thinkpad.olive.example hostname");
    machine().fail(format!("runuser -u amber -- {command}"));
    // It is there, but only in the network that has nothing to do with this.
    let name = amber(format!("{SSH} 192.168.1.13 hostname"));
    assert_eq!(name.trim(), "thinkpad");

    subtest("A file from each to the other one lands in Downloads, and replaces nothing");
    for computer in [&desktop, &thinkpad] {
        at(computer);
        start_fresh();
    }
    for (from, to) in [(&desktop, &thinkpad), (&thinkpad, &desktop)] {
        at(to);
        // Tailscale sends no names with a colon in them.
        amber("mkdir -p Downloads && echo mine > 'Downloads/a caf\u{e9}_ 1.txt'");
        at(from);
        until(&format!("/devices/{}/files", to.name()), true);
        amber(format!(
            "echo from {} > 'a caf\u{e9}: 1.txt' && use-tailscale send {} 'a caf\u{e9}: 1.txt'",
            from.name(),
            to.name()
        ));
        at(to);
        arrived(
            "/home/amber/Downloads/a caf\u{e9}_ 1 2.txt",
            &format!("from {}\n", from.name()),
        );
        photo(&format!("01-received-{}", to.name()));
        assert_eq!(amber("cat 'Downloads/a caf\u{e9}_ 1.txt'"), "mine\n");
        // tailscaled has nothing left of it.
        machine().wait_until_succeeds_within(
            "test -z \"$(find /var/lib/tailscale/files -type f)\"",
            SOON,
        );
    }

    subtest("Settings and the tray show what Tailscale says");
    at(&desktop);
    open_app("settings");
    click("settings", id("settings.page.tailscale"));
    let device = id("settings.tailscale.device.thinkpad");
    shows("settings", device.is("value", "Online"));
    shows("taskbar", id("tray.tailscale").is("value", "Connected"));
    photo("02-settings");

    subtest("Everything goes to the internet through the other computer, and back through none");
    at(&thinkpad);
    assert_eq!(who(), "192.168.1.13");
    at(&desktop);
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
    until("/devices/desktop/exit", true);
    let now = tailscale("exit desktop");
    assert_eq!(now["exit"], json!({"name": "desktop", "works": true}));
    assert_eq!(who(), "192.168.1.11");
    // Whoever is in the same Wi-Fi as an exit node doesn't get through it to those who use it.
    let mine = tailscale("state")["address"].clone();
    let mine = text(&mine);
    thinkpad.succeed("tailscale set --shields-up=false");
    desktop.wait_until_succeeds(format!("nc -z -w 3 {mine} 22"));
    harbor.succeed(format!("ip route add {mine}/32 via 192.168.1.11"));
    harbor.fail(format!("ping -c 2 -W 2 {mine}"));
    harbor.fail(format!("nc -z -w 3 {mine} 22"));
    thinkpad.succeed("systemctl restart tailscaled-set.service");
    assert_eq!(until("/incoming", false)["incoming"], false);
    assert_eq!(tailscale("exit none")["exit"], Value::Null);
    assert_eq!(who(), "192.168.1.13");

    subtest("The desktop passes on nothing for somebody who only shares its network");
    let stranger = "ip route add 203.0.113.7/32 via 192.168.1.11";
    thinkpad.succeed(stranger);
    harbor.succeed("ip address add 203.0.113.7/32 dev lo");
    thinkpad.fail("ping -c 2 -W 2 203.0.113.7");
    thinkpad
        .succeed("ip route replace 203.0.113.7/32 via 192.168.1.2 && ping -c 2 -W 2 203.0.113.7");

    subtest("Disconnecting keeps the sign-in, and connecting needs nothing but a click");
    let now = tailscale("disconnect");
    assert_eq!(
        (&now["status"], &now["person"]),
        (&json!("Off"), &json!("Ada Example"))
    );
    at(&desktop);
    until("/devices/thinkpad/online", false);
    at(&thinkpad);
    assert_eq!(tailscale("connect")["status"], "On");
    at(&desktop);
    until("/devices/thinkpad/online", true);

    subtest("After a restart, both are still signed in, and the profile still counts");
    thinkpad.shutdown();
    thinkpad.start();
    at(&thinkpad);
    folders_shown();
    thinkpad.wait_for_unit("tailscaled-set.service");
    until("/status", "On");
    let now = until("/devices/desktop/online", true);
    // The key of this computer is nobody else's.
    thinkpad.fail("runuser -u amber -- ls /var/lib/tailscale");
    assert_eq!(
        (&now["incoming"], &now["person"]),
        (&json!(false), &json!("Ada Example"))
    );

    subtest("Another version of the system counts at once, and keeps the sign-in");
    let activate = |version: &str| {
        let command = "bin/switch-to-configuration test >&2";
        thinkpad.succeed(format!("/run/booted-system{version}/{command}"));
    };
    activate("/specialisation/open");
    until("/incoming", true);
    activate("/specialisation/off");
    until("/available", false);
    thinkpad.fail("ip link show tailscale0");
    resolves("printer.example", &json!("192.168.1.77"));
    activate("");
    until("/status", "On");
    until("/incoming", false);

    subtest("A sign-out that the server doesn't hear of only disconnects");
    harbor.succeed("systemctl stop headscale.service");
    let said = refused_to("amber", "sign-out");
    assert!(said.contains("only disconnected"), "{said}");
    assert_eq!(tailscale("state")["status"], "Off");
    harbor.succeed("systemctl start headscale.service");
    harbor.wait_until_succeeds("nc -z 127.0.0.1 8080");
    assert_eq!(tailscale("connect")["status"], "On");
    harbor.succeed("systemctl stop headscale.service");
    refused_to("amber", "sign-out");
    harbor.succeed("systemctl start headscale.service");
    harbor.wait_until_succeeds("nc -z 127.0.0.1 8080");

    subtest(
        "A sign-out forgets who the owner is, and Doma says it again before anybody can sign in",
    );
    let now = tailscale("sign-out");
    assert_eq!(
        (&now["status"], &now["incoming"]),
        (&json!("SignedOut"), &json!(false))
    );
    let page = amber(format!("use-tailscale sign-in {server}"));
    sign_in_at_the_server(&page);
    until("/status", "On");
}
