//! A made-up journal of a made-up ThinkPad, for tests and for virtual screens, in the form in which `journalctl` writes one.
//! Every name and address in it is invented.

use crate::journal::{Query, Unit};
use jiff::{ToSpan, ZonedDateTime};
use serde_json::{Value, json};

/// Who writes: the name, the facility of syslog, the account, and what else the journal knows.
fn writer(name: &str) -> Value {
    let (facility, uid, more) = match name {
        "kernel" => (0, None, json!({"_TRANSPORT": "kernel"})),
        "greetd" | "sudo" => (
            10,
            Some(0),
            json!({"_COMM": name, "_SYSTEMD_UNIT": "greetd.service"}),
        ),
        "systemd-logind" => (
            4,
            Some(0),
            json!({"_COMM": name, "_SYSTEMD_UNIT": "systemd-logind.service"}),
        ),
        "systemd-coredump" => (
            3,
            Some(0),
            json!({
                "_COMM": "systemd-coredum", "COREDUMP_UID": "1000", "COREDUMP_COMM": "firefox",
            }),
        ),
        "doma-activation-helper" => (
            3,
            Some(0),
            json!({"_SYSTEMD_UNIT": "doma-activation-helper.service"}),
        ),
        "bluetoothd" | "NetworkManager" | "wpa_supplicant" | "systemd" | "upowerd"
        | "systemd-sleep" => (3, Some(0), json!({"_COMM": name})),
        name if name.starts_with("doma-") => {
            let place = format!("/nix/store/00000000000000000000000000000000-{name}/bin/{name}");
            (3, Some(1000), json!({ "_EXE": place }))
        }
        name => (
            3,
            Some(1000),
            json!({"_COMM": name, "_SYSTEMD_UNIT": "session-2.scope"}),
        ),
    };
    let mut fields = more;
    fields["SYSLOG_IDENTIFIER"] = name.into();
    fields["SYSLOG_FACILITY"] = facility.to_string().into();
    if let Some(uid) = uid {
        fields["_UID"] = uid.to_string().into();
    }
    fields
}

/// Days before today, a time of the day, and what was written then: the priority, the program and the text.
type Then = (
    i64,
    &'static str,
    &'static [(u8, &'static str, &'static str)],
);

const START: &[(u8, &str, &str)] = &[
    (
        5,
        "kernel",
        "Linux version 6.18.22 (nixbld@localhost) (gcc 15.2.0, GNU ld 2.46) #1-NixOS SMP PREEMPT_DYNAMIC",
    ),
    (
        3,
        "kernel",
        "ACPI BIOS Error (bug): Could not resolve symbol [\\_SB.PCI0.LPCB.HEC.ECAV], AE_NOT_FOUND (20250807/psargs-332)",
    ),
    (
        4,
        "kernel",
        "MDS CPU bug present and SMT on, data leak possible. See https://www.kernel.org/doc/html/latest/",
    ),
    (
        4,
        "kernel",
        "psmouse serio1: synaptics: Your touchpad (PNP: LEN0048 PNP0f13) says it can support a different bus.",
    ),
    (6, "systemd", "Reached target Graphical Interface."),
    (
        6,
        "systemd",
        "Startup finished in 4.1s (firmware) + 6.2s (kernel) + 8.9s (userspace) = 19.2s.",
    ),
];

const CRASH: &[(u8, &str, &str)] = &[
    (
        6,
        "kernel",
        "MediaPD~oder #3[2391]: segfault at 10 ip 00007f3c1a2b4c10 sp 00007f3bf2dfe8a0 error 4 in iHD_drv_video.so",
    ),
    (6, "systemd", "Started Process Core Dump (PID 3120/UID 0)."),
    (
        2,
        "systemd-coredump",
        "Process 2214 (firefox) of user 1000 dumped core.",
    ),
    (6, "firefox", "Exiting due to channel error."),
];

const WIFI: &[(u8, &str, &str)] = &[
    (
        3,
        "kernel",
        "iwlwifi 0000:04:00.0: Microcode SW error detected. Restarting 0x2000000.",
    ),
    (
        6,
        "kernel",
        "ieee80211 phy0: Hardware restart was requested",
    ),
    (
        5,
        "wpa_supplicant",
        "wlp4s0: CTRL-EVENT-DISCONNECTED bssid=02:00:5e:11:9e:04 reason=4 locally_generated=1",
    ),
    (
        6,
        "NetworkManager",
        "<info>  device (wlp4s0): Activation: starting connection 'Lindenhof 7' (6f1c2a)",
    ),
    (
        6,
        "NetworkManager",
        "<info>  dhcp4 (wlp4s0): state changed new lease, address=192.0.2.34",
    ),
];

/// The last start of the day comes first.
const STORY: &[Then] = &[
    (
        0,
        "13:58:12",
        &[(
            4,
            "doma-explorer",
            "The thumbnail of “garden.raw” can't be made: unknown format",
        )],
    ),
    (0, "09:03:17", CRASH),
    (
        0,
        "08:05:04",
        &[(
            5,
            "greetd",
            "pam_unix(greetd:auth): authentication failure; logname= uid=0 euid=0 tty= ruser= rhost=  user=amber",
        )],
    ),
    (
        0,
        "08:05:10",
        &[
            (
                6,
                "greetd",
                "pam_unix(greetd:session): session opened for user amber(uid=1000) by (uid=0)",
            ),
            (6, "systemd-logind", "New session 2 of user amber."),
            (
                6,
                "doma-session-manager",
                "The desktop is there after 1.4 s",
            ),
        ],
    ),
    (0, "08:04:31", START),
    (
        0,
        "02:41:05",
        &[
            (4, "upowerd", "BAT0: 3%, discharging, warning level: action"),
            (6, "systemd-logind", "The system will power off now!"),
        ],
    ),
    (
        1,
        "23:12:08",
        &[
            (6, "systemd-logind", "Lid closed."),
            (6, "systemd-logind", "The system will suspend now!"),
            (
                6,
                "NetworkManager",
                "<info>  manager: sleep: sleep requested (sleeping: no  enabled: yes)",
            ),
            (
                6,
                "kernel",
                "wlp4s0: deauthenticating from 02:00:5e:11:9e:04 by local choice (Reason: 3=DEAUTH_LEAVING)",
            ),
            (
                6,
                "systemd-sleep",
                "Performing sleep operation 'suspend'...",
            ),
            (6, "kernel", "PM: suspend entry (deep)"),
            (
                3,
                "kernel",
                "usb 1-2: PM: dpm_run_callback(): usb_dev_suspend returns -16",
            ),
            (
                3,
                "kernel",
                "usb 1-2: PM: failed to suspend async: error -16",
            ),
            (
                3,
                "kernel",
                "PM: Some devices failed to suspend, or early wake event detected",
            ),
            (
                3,
                "systemd-sleep",
                "Failed to put system to sleep. System resumed again: Device or resource busy",
            ),
            (
                4,
                "systemd",
                "systemd-suspend.service: Main process exited, code=exited, status=1/FAILURE",
            ),
            (3, "systemd", "Failed to start System Suspend."),
            (
                6,
                "NetworkManager",
                "<info>  policy: auto-activating connection 'Lindenhof 7' (6f1c2a)",
            ),
            (
                6,
                "NetworkManager",
                "<info>  dhcp4 (wlp4s0): state changed new lease, address=192.0.2.34",
            ),
        ],
    ),
    (1, "21:36:02", START),
    (
        1,
        "21:34:20",
        &[
            (
                3,
                "doma-compositor",
                "panicked at compositor/src/displays.rs:212: no mode for eDP-1",
            ),
            (
                4,
                "doma-session-manager",
                "doma-compositor ended with code 101 after 2.1 s (1 of 3)",
            ),
            (
                3,
                "doma-session-manager",
                "doma-compositor ended with code 101 after 1.9 s (3 of 3), giving up",
            ),
            (
                4,
                "doma-activation-helper",
                "system 41 didn't start, going back to system 40",
            ),
        ],
    ),
    (
        1,
        "19:55:03",
        &[(
            6,
            "doma-activation-helper",
            "switched to system 40 in 3.8 s",
        )],
    ),
    (
        1,
        "18:02:11",
        &[
            (6, "kernel", "PM: suspend exit"),
            (6, "systemd-logind", "Lid opened."),
        ],
    ),
    (
        2,
        "16:20:33",
        &[
            (3, "kernel", "ata1.00: failed command: READ FPDMA QUEUED"),
            (
                3,
                "kernel",
                "I/O error, dev sda, sector 214748928 op 0x0:(READ) flags 0x80700 phys_seg 4 prio class 0",
            ),
            (
                3,
                "kernel",
                "BTRFS error (device dm-0): bdev /dev/mapper/doma errs: wr 0, rd 8, flush 0, corrupt 0, gen 0",
            ),
        ],
    ),
    (2, "14:02:51", CRASH),
    (2, "09:15:22", START),
    (3, "17:48:09", WIFI),
    (3, "09:02:47", START),
];

/// What a journal is full of. The number says how many times in a row.
const NOISE: &[(u8, &str, &str, u8)] = &[
    (
        6,
        "systemd",
        "Starting Cleanup of Temporary Directories...",
        1,
    ),
    (
        6,
        "NetworkManager",
        "<info>  dhcp4 (wlp4s0): state changed extended lease, address=192.0.2.34",
        1,
    ),
    (
        5,
        "wpa_supplicant",
        "wlp4s0: CTRL-EVENT-SIGNAL-CHANGE above=1 signal=-61 noise=9999 txrate=433300",
        1,
    ),
    (
        6,
        "firefox",
        "[Parent 2214, IPC I/O Parent] WARNING: process 2391 exited on signal 15",
        1,
    ),
    (
        3,
        "bluetoothd",
        "src/profile.c:ext_connect() Hands-Free Voice gateway failed connect: Connection refused",
        14,
    ),
    (
        6,
        "systemd",
        "systemd-tmpfiles-clean.service: Deactivated successfully.",
        1,
    ),
    (
        6,
        "doma-profile-service",
        "profile read again, nothing changed",
        1,
    ),
    (
        6,
        "sudo",
        "amber : TTY=pts/0 ; PWD=/home/amber/Letters ; USER=root ; COMMAND=/run/current-system/sw/bin/ls",
        1,
    ),
    (
        4,
        "wireplumber",
        "wp-device: SPA handle 'api.bluez5.enum.dbus' could not be loaded; is it installed?",
        1,
    ),
    (6, "thunderbird", "[GFX1-]: glxtest: libpci missing", 3),
];

/// What the made-up Docker of Services has written, today. The other lists don't have it, because nobody has Docker there.
const DOCKER: &[(&str, &str)] = &[
    ("09:12:04", "Loading containers: start."),
    ("09:12:06", "Loading containers: done."),
    ("09:12:06", "Docker daemon 28.5.2"),
    ("09:12:06", "API listen on /run/docker.sock"),
    ("13:41:50", "Container postgres started"),
];

/// When it was on: the day, from when, until when.
const AWAKE: &[(i64, &str, &str)] = &[
    (0, "08:06:00", "14:04:00"),
    (0, "00:00:00", "02:41:00"),
    (1, "21:37:00", "23:59:59"),
    (1, "09:16:00", "14:58:00"),
    (2, "09:16:00", "22:40:00"),
    (3, "09:04:00", "21:56:00"),
];

/// The time on a virtual screen, and a fixed one in a test.
fn now() -> ZonedDateTime {
    let clock = std::env::var("DOMA_CLOCK").ok();
    let clock = clock.as_deref().unwrap_or("2026-12-24T14:05:00+01:00");
    let at = clock
        .parse::<jiff::Timestamp>()
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::offset(1)))
}

/// Everything as time in microseconds, priority, program and text, the newest first.
fn all() -> Vec<(i64, u8, &'static str, &'static str)> {
    let now = now();
    let at = |ago: i64, time: &str| -> i64 {
        let day = now.date().checked_sub(ago.days()).unwrap_or(now.date());
        let time = time.parse().unwrap_or(jiff::civil::Time::midnight());
        let at = day
            .to_datetime(time)
            .to_zoned_datetime(now.time_zone().clone());
        at.map_or(0, |at| at.timestamp().as_microsecond())
    };
    let mut all = Vec::new();
    for (ago, time, lines) in STORY {
        let begin = at(*ago, time);
        let lines = lines.iter().enumerate();
        all.extend(lines.map(|(nth, (priority, program, text))| {
            (begin + nth as i64 * 400_000, *priority, *program, *text)
        }));
    }
    let mut turn = 0;
    for (ago, from, until) in AWAKE {
        let (mut second, until) = (at(*ago, from), at(*ago, until));
        while second < until {
            let (priority, program, text, times) = NOISE[(turn * 3 + turn / 10) % NOISE.len()];
            for time in 0..i64::from(times) {
                all.push((second + time * 1_500_000, priority, program, text));
            }
            turn += 1;
            second += (23 + turn as i64 * 7919 % 97) * 1_000_000;
        }
    }
    all.sort_by_key(|line| std::cmp::Reverse(line.0));
    all
}

fn docker() -> Vec<(i64, u8, &'static str, &'static str)> {
    let now = now();
    let lines = DOCKER.iter().rev().filter_map(|(time, text)| {
        let at = now.date().to_datetime(time.parse().ok()?);
        let at = at.to_zoned_datetime(now.time_zone().clone()).ok()?;
        Some((at.timestamp().as_microsecond(), 6, "dockerd", *text))
    });
    lines.collect()
}

/// Everything after a place in the journal, as `journalctl` would write it. What doesn't fit is in it, too.
pub(crate) fn journal(query: &Query, after: Option<&str>) -> String {
    let is_docker = query
        .unit
        .as_ref()
        .is_some_and(|unit| unit.name == "docker" && !unit.session);
    let mut all = if is_docker { docker() } else { all() };
    if query.oldest_first {
        all.reverse();
    }
    let from = after
        .and_then(|cursor| cursor.parse::<usize>().ok())
        .map_or(0, |place| place + 1);
    let lines = all.iter().enumerate().skip(from);
    lines
        // The rest is left out for one source by whoever reads this, but nobody else knows the service.
        .filter(|(_, line)| {
            query
                .unit
                .as_ref()
                .is_none_or(|unit| belongs(line.2, line.3, unit))
        })
        .map(|(place, (at, priority, program, text))| {
            let mut line = writer(program);
            line["__CURSOR"] = place.to_string().into();
            line["__REALTIME_TIMESTAMP"] = at.to_string().into();
            line["PRIORITY"] = priority.to_string().into();
            line["MESSAGE"] = (*text).into();
            if text.starts_with("New session") {
                line["SESSION_ID"] = "2".into();
            }
            format!("{line}\n")
        })
        .collect()
}

fn belongs(program: &str, text: &str, unit: &Unit) -> bool {
    let service = |name: &str| match name {
        "bluetoothd" => "bluetooth".to_owned(),
        "upowerd" => "upower".to_owned(),
        "dockerd" => "docker".to_owned(),
        name => name.to_owned(),
    };
    service(program) == unit.name
        || (program == "systemd" && text.starts_with(&format!("{}.service", unit.name)))
}

pub(crate) fn sources() -> Vec<String> {
    let mut sources: Vec<String> = all().iter().map(|line| line.2.to_owned()).collect();
    sources.sort_by_cached_key(|name| name.to_lowercase());
    sources.dedup();
    sources
}
