//! systemd, for Services. On a screen it is made up: the services of a ThinkPad that nobody has, on the bus of the screen, and how
//! much memory they have.

use crate::screen;
use doma_units::fake::{FakeSystemd, Unit, runs, waits};

/// The name, what it is, and its megabytes.
fn studio() -> Vec<(&'static str, Unit, u64)> {
    let once = |about: &str| Unit {
        kind: "oneshot".into(),
        ..runs(about)
    };
    vec![
        ("NetworkManager", runs("Network Manager"), 19),
        ("avahi-daemon", runs("Avahi mDNS/DNS-SD Stack"), 4),
        ("bluetooth", runs("Bluetooth service"), 6),
        ("dbus-broker", runs("D-Bus System Message Bus"), 5),
        (
            "docker",
            Unit {
                triggered: true,
                ..runs("Docker Application Container Engine")
            },
            112,
        ),
        (
            "doma-activation-helper",
            waits("Switches to a system the owner approved"),
            0,
        ),
        (
            "doma-folder-helper",
            waits("Keeps folders after a restart"),
            0,
        ),
        (
            "doma-radio-keeper",
            runs("Remembers which radios are off"),
            2,
        ),
        ("firewall", once("Firewall"), 0),
        ("fwupd", waits("Firmware update daemon"), 0),
        ("greetd", runs("Greeter daemon"), 4),
        (
            "ipp-usb",
            waits("Daemon for IPP over USB printer support"),
            0,
        ),
        (
            "kmod-static-nodes",
            once("Create List of Static Device Nodes"),
            0,
        ),
        (
            "logrotate",
            Unit {
                kind: "oneshot".into(),
                ..waits("Logrotate Service")
            },
            0,
        ),
        (
            "nix-daemon",
            Unit {
                triggered: true,
                wanted: false,
                ..runs("Nix Daemon")
            },
            38,
        ),
        ("nscd", runs("Name Service Cache Daemon (nsncd)"), 3),
        ("paperless-web", runs("Paperless web server"), 214),
        ("polkit", runs("Authorization Manager"), 12),
        ("power-profiles-daemon", runs("Power Profiles daemon"), 6),
        (
            "rtkit-daemon",
            runs("RealtimeKit Scheduling Policy Service"),
            2,
        ),
        ("syncthing", runs("Syncthing service"), 86),
        ("systemd-journald", runs("Journal Service"), 31),
        ("systemd-logind", runs("User Login Management"), 8),
        (
            "systemd-oomd",
            runs("Userspace Out-Of-Memory (OOM) Killer"),
            6,
        ),
        ("systemd-resolved", runs("Network Name Resolution"), 13),
        ("systemd-timesyncd", runs("Network Time Synchronization"), 7),
        (
            "systemd-tmpfiles-setup",
            once("Create System Files and Directories"),
            0,
        ),
        (
            "systemd-udevd",
            runs("Rule-based Manager for Device Events and Files"),
            11,
        ),
        ("tailscaled", runs("Tailscale node agent"), 48),
        ("udisks2", runs("Disk Manager"), 9),
        ("upower", runs("Daemon for power management"), 7),
        ("wpa_supplicant", runs("WPA supplicant"), 9),
    ]
}

/// Serves until the bus of the screen goes away.
pub async fn serve() -> Result<(), String> {
    let odd = |e: zbus::Error| format!("The made-up systemd can't use the bus: {e}.");
    let address = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let bus = zbus::connection::Builder::address(address.as_str())
        .build()
        .await
        .map_err(odd)?;
    let groups = doma_units::memory::groups();
    let all = studio();
    for (name, _, megabytes) in all.iter().filter(|(_, _, megabytes)| *megabytes > 0) {
        let group = groups.join(format!("system.slice/{name}.service"));
        std::fs::create_dir_all(&group)
            .and_then(|()| {
                std::fs::write(group.join("memory.current"), (megabytes << 20).to_string())
            })
            .map_err(|e| format!("{} can't be made: {e}.", group.display()))?;
    }
    let units = all.into_iter().map(|(name, unit, _)| (name, unit));
    let _fake = FakeSystemd::serve(&bus, units).await.map_err(odd)?;
    bus.closed().await;
    Ok(())
}
