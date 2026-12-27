//! The private network of Tailscale: signing in, its devices, the way to the internet through one of them, and files from
//! one to another.
//!
//! [`FakeTailscale`] is the one for tests and virtual screens. [`Tailscaled`] talks to tailscaled, which the switch
//! `services.tailscale` of the profile starts. What a person chooses here stays with tailscaled, also after a restart, and
//! never gets into the profile.

mod daemon;
mod fake;
mod local;
mod read;

pub use daemon::Tailscaled;
pub use fake::FakeTailscale;

use crate::{Error, Result};
use jiff::Timestamp;
use rustix::fs::{CWD, RenameFlags};
use rustix::io::Errno;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use tokio::sync::watch;

/// The server that everybody uses who doesn't run one.
pub const OWN_SERVER: &str = "https://controlplane.tailscale.com";

/// Everything about the private network that Doma shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TailscaleState {
    /// False while tailscaled isn't running, because it is off or hasn't started yet. Everything else is empty then.
    pub available: bool,
    pub status: Status,
    /// Its server can't be reached. Nobody can sign in or out then. Devices that are connected already go on for a while,
    /// but what is known about them may be old. While connected, this only shows after some minutes.
    pub unreachable: bool,
    /// The address of its server, if that isn't Tailscale's own: `https://headscale.example.org`.
    pub server: Option<String>,
    /// What the network calls itself, such as `example.org`. Often it is the login of the person.
    pub network: Option<String>,
    /// Who has signed in on this computer.
    pub person: Option<Person>,
    /// This computer in the network. `None` until it has been in one.
    pub computer: Option<Computer>,
    /// Whether the names of the devices work as addresses. If not, only the numbers do.
    pub names: bool,
    /// The other devices, by [`Device::id`] once each: those that are online first, each part in the order of their names.
    /// Empty unless this computer is connected.
    pub devices: Vec<Device>,
    /// The device through which everything goes to the internet. It stays chosen while this computer isn't connected.
    pub exit: Option<Exit>,
    /// Whether printers and others in the local network can be reached while everything else goes through [`exit`].
    ///
    /// [`exit`]: TailscaleState::exit
    pub local_network: bool,
    /// Whether other devices can go to the internet through this computer.
    pub offer: Offer,
    /// Whether other devices may connect to this computer. Only `services.tailscale-incoming` in the profile changes it.
    pub incoming: bool,
    /// What else Tailscale complains about, in its own words. What the rest of the state says already isn't here.
    pub problems: Vec<String>,
}

impl TailscaleState {
    /// Another device, by its ID.
    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == id)
    }

    /// Whether there are devices of other people, so that it matters whose each of them is.
    pub fn shared(&self) -> bool {
        self.devices.iter().any(|d| !d.mine && d.owner.is_some())
    }

    /// The devices that take a file right now, for **Send to**.
    pub fn targets(&self) -> impl Iterator<Item = &Device> {
        self.devices.iter().filter(|device| device.files)
    }

    /// What reaches a device from here, such as in `ssh desktop.olive-heron.ts.net`: its whole name, or its address if names
    /// don't work.
    pub fn reach(&self, device: &Device) -> String {
        match (self.names, device.full_name.is_empty(), device.address) {
            (true, false, _) | (_, false, None) => device.full_name.clone(),
            (_, _, Some(address)) => address.to_string(),
            (_, true, None) => device.name.clone(),
        }
    }
}

/// How a terminal opens with SSH on a device, for `open` of the session: the app and its arguments. `target` comes from
/// [`TailscaleState::reach`].
///
/// The terminal closes with the connection. If there was none, what SSH says about it stays until somebody presses `Return`.
pub fn ssh(target: &str) -> (&'static str, Vec<String>) {
    let line = r#"ssh -- "$0"; [ $? -ne 255 ] || read -r _"#;
    let words = ["sh", "-c", line, target].map(str::to_owned);
    ("xdg-terminal-exec", words.into())
}

/// How far this computer is on its way into the network.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Status {
    /// Nobody has signed in here, or somebody has signed out.
    #[default]
    SignedOut,
    /// The person signs in on this web page. The state goes on by itself once that is done. Another program than the one that
    /// asked for the page may only see it later, or not at all.
    SigningIn {
        page: String,
    },
    /// Signed in, but an admin of the network has to let this computer in first.
    Approval,
    /// The sign-in has run out, or somebody has removed this computer from the network. [`Tailscale::sign_in`] helps with both.
    Expired,
    /// Signed in, and disconnected by the owner.
    Off,
    Connecting,
    On,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Person {
    /// Such as `Ana Costa`. The login, if there is nothing else.
    pub name: String,
    /// Such as `ana@example.org`.
    pub login: String,
}

/// This computer, as the others see it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Computer {
    /// Short, such as `thinkpad`.
    pub name: String,
    /// Such as `thinkpad.olive-heron.ts.net`. Empty if the network has no such names.
    pub full_name: String,
    /// The one with IPv4, if there is one.
    pub address: Option<IpAddr>,
    /// When the sign-in runs out. `None` if it never does.
    pub until: Option<Timestamp>,
}

/// Another device in the network.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Device {
    /// Stays the same for as long as the device is in the network, whatever it is called.
    pub id: String,
    /// Short, such as `desktop`. No other device of the same network has it.
    pub name: String,
    /// Such as `desktop.olive-heron.ts.net`. Empty if the network has no such names.
    pub full_name: String,
    /// The one with IPv4, if there is one.
    pub address: Option<IpAddr>,
    pub sort: Sort,
    /// The operating system as people write it, such as `Linux`, `macOS` or `Android`. Empty if nobody knows.
    pub system: String,
    pub online: bool,
    /// When it was last online. `None` while it is, or if nobody knows.
    pub seen: Option<Timestamp>,
    /// It belongs to the person who has signed in here.
    pub mine: bool,
    /// The name of the person it belongs to. `None` for one that belongs to the network itself, as servers often do.
    pub owner: Option<String>,
    /// It offers itself as an exit node, and an admin has allowed that.
    pub exit: bool,
    /// It takes files from this computer right now.
    pub files: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    Computer,
    /// Or a tablet. Not every device says which of both it is.
    Phone,
    #[default]
    Other,
}

/// The device through which everything goes to the internet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Exit {
    pub id: String,
    /// Its ID, if the device isn't in the network any more.
    pub name: String,
    /// False if the device is offline, gone, or no longer offers it. **Nothing** reaches the internet then while this computer
    /// is connected, so that nothing goes there another way unnoticed.
    pub works: bool,
}

/// Whether this computer is an exit node for others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Offer {
    #[default]
    No,
    /// It offers itself, and an admin of the network hasn't allowed it yet.
    Waiting,
    Yes,
}

/// What Doma does with the private network.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
/// None of them blocks the others or the state. The owner of the computer may do all of it without a password.
#[async_trait::async_trait]
pub trait Tailscale: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<TailscaleState>;

    /// Asks for the web page on which the person signs in, for the first time or again, and returns its address for the browser.
    /// The state is at [`Status::SigningIn`] then, and goes on by itself. Asking again gives the same page or a new one.
    /// `None` if the network has let this computer in without a page.
    ///
    /// `server` is the address of a server that somebody runs themselves, such as Headscale. `None` is the one from before, and
    /// Tailscale's own if there was none. [`OWN_SERVER`] leads back to Tailscale's own from another one.
    async fn sign_in(&self, server: Option<&str>) -> Result<Option<String>>;

    /// Leaves the network. Coming back needs a new sign-in, and what was chosen here is gone, such as the exit node. Without its
    /// server this fails, and the computer is only disconnected.
    async fn sign_out(&self) -> Result<()>;

    /// Connects or disconnects, and the sign-in stays. It is still like this after a restart. Returns once this computer is
    /// connected, or an admin has to let it in first.
    async fn set_connected(&self, on: bool) -> Result<()>;

    /// Sends everything to the internet through this device from now on, or through none. One that is offline can be chosen,
    /// too, see [`Exit::works`].
    async fn set_exit(&self, id: Option<&str>) -> Result<()>;

    /// Whether the local network can be reached while everything else goes through another device. Counts for the next one, too.
    async fn set_local_network(&self, on: bool) -> Result<()>;

    /// Offers this computer as an exit node, or stops that. Refused while it uses one itself.
    async fn set_offer(&self, on: bool) -> Result<()>;

    /// Sends a file to a device, and returns once all of it is there. `sent` says how many bytes are on their way so far.
    /// Takes as long as it takes, and dropping it stops it. Folders are refused.
    async fn send(&self, id: &str, file: &Path, sent: &watch::Sender<u64>) -> Result<()>;

    /// Waits for the next file from another device, puts it into this folder and returns its path. It never replaces anything
    /// there: the second `notes.txt` is called `notes 2.txt`. Files that came while nobody was waiting are first.
    ///
    /// There is no deadline, and nothing wakes up meanwhile, also while tailscaled isn't running. Dropping it loses no file.
    /// If a file can't be put there, that is the error. The file is safe, and it is tried again when the next one comes and
    /// after the next start, but not before. So this can be called again at once.
    ///
    /// Only one program may do this, or each would get some of the files. In Doma it is the taskbar.
    async fn receive(&self, folder: &Path) -> Result<PathBuf>;
}

/// In the order that [`TailscaleState::devices`] promises.
fn sort(devices: &mut [Device]) {
    devices.sort_by_cached_key(|d| (!d.online, d.name.to_lowercase(), d.id.clone()));
}

fn not_running() -> Error {
    Error::Unavailable("Tailscale isn't running.".into())
}

fn nobody_signed_in() -> Error {
    Error::Refused("Nobody has signed in to Tailscale on this computer.".into())
}

fn ran_out() -> Error {
    Error::Refused("Your sign-in to Tailscale has run out. Sign in again.".into())
}

fn not_connected() -> Error {
    Error::Refused("This computer isn't connected to Tailscale.".into())
}

fn server_unreachable() -> Error {
    Error::Unavailable(
        "The server of Tailscale can't be reached. Check your connection to the internet.".into(),
    )
}

fn only_disconnected() -> Error {
    Error::Unavailable(
        "The server of Tailscale can't be reached, so this computer is only disconnected. Sign out again later.".into(),
    )
}

fn no_such_device() -> Error {
    Error::NotFound("That device isn't in the network any more.".into())
}

fn no_exit_node(name: &str) -> Error {
    Error::Refused(format!("{name} doesn't offer itself as an exit node."))
}

fn uses_an_exit_node() -> Error {
    Error::Refused("This computer uses an exit node itself. Choose none first.".into())
}

fn is_an_exit_node() -> Error {
    Error::Refused("This computer offers itself as an exit node. Turn that off first.".into())
}

fn takes_no_files(device: &Device) -> Error {
    let name = &device.name;
    Error::Refused(match device.online {
        true => format!("{name} takes no files from this computer."),
        false => format!("{name} is offline."),
    })
}

/// The size of a file that is about to be sent.
fn sendable(file: &Path) -> Result<u64> {
    let name = file.file_name().unwrap_or(file.as_os_str()).display();
    match std::fs::metadata(file) {
        Ok(about) if about.is_file() => Ok(about.len()),
        Ok(about) if about.is_dir() => Err(Error::Refused(format!(
            "{name} is a folder. Only files can be sent."
        ))),
        Ok(_) => Err(Error::Refused(format!("{name} can't be sent."))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(Error::NotFound(format!("{name} isn't there any more.")))
        }
        Err(e) => Err(Error::Failed(format!("{name} can't be read: {e}"))),
    }
}

/// The name under which a file is sent. Tailscale refuses what Windows doesn't allow in names, such as the colon in
/// `Screenshot 21:04.png`, and what can't be seen. The other device also needs some room behind it until everything is there.
fn sent_as(name: &str) -> String {
    let refused = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\\' | ':' | '*' | '"' | '<' | '>' | '|' | '\u{ad}' | '\u{feff}'
            )
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    };
    let name = name.replace(refused, "_");
    let (stem, ending) = parts(name.trim());
    fitting(stem, ending, 200)
}

/// `notes` and `.txt`. What is very long is no ending.
fn parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 && name.len() - dot < 50 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Both together, with as much of the first one as so many bytes have room for.
fn fitting(stem: &str, after: &str, most: usize) -> String {
    let room = stem.floor_char_boundary(most - after.len());
    format!("{}{after}", &stem[..room])
}

/// Explorer never shows what begins like this (`UNFINISHED` in `apps/explorer/src/disk`).
const UNFINISHED: &str = ".doma-unfinished-";
/// The most bytes that the name of a file can have.
const LONGEST: usize = 255;

/// Where a file is until all of it has come.
fn unfinished(folder: &Path) -> PathBuf {
    use std::hash::{BuildHasher, Hasher};
    let new = std::hash::RandomState::new().build_hasher().finish();
    folder.join(format!("{UNFINISHED}{new:016x}"))
}

/// Gives a file that has come completely its name, or the next one that is free. Both are in the same folder.
fn settle(whole: &Path, folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    // tailscaled refuses most of them, too. But they come from strangers.
    let path = name.is_empty() || name == "." || name == ".." || name.contains(['/', '\0']);
    let plain = !path && !name.starts_with(UNFINISHED);
    let name = if plain { name } else { "Received file" };
    let (stem, ending) = parts(name);
    let mut number = 1;
    loop {
        let to = folder.join(match number {
            1 => name.to_owned(),
            _ => fitting(stem, &format!(" {number}{ending}"), LONGEST),
        });
        let moved = match rustix::fs::renameat_with(CWD, whole, CWD, &to, RenameFlags::NOREPLACE) {
            // Some drives can't promise it. Looking first is the best that is left.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => match to.symlink_metadata() {
                Ok(_) => Err(Errno::EXIST),
                Err(_) => rustix::fs::rename(whole, &to),
            },
            moved => moved,
        };
        match moved {
            Ok(()) => return Ok(to),
            Err(Errno::EXIST) => number += 1,
            Err(e) => return Err(e.into()),
        }
    }
}

/// Why a file that has come can't be put where it belongs.
fn has_no_place(name: &str, folder: &Path, error: &std::io::Error) -> Error {
    let folder = folder.file_name().unwrap_or(folder.as_os_str()).display();
    Error::Failed(match error.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
            format!("{name} has arrived, but there is no space for it in {folder}.")
        }
        _ => format!("{name} has arrived, but it can't be put into {folder}: {error}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_or_an_address_reaches_a_device() {
        let device = |full_name: &str, address: Option<&str>| Device {
            name: "desktop".into(),
            full_name: full_name.into(),
            address: address.map(|address| address.parse().unwrap()),
            ..Device::default()
        };
        let full = "desktop.olive-heron.ts.net";
        for (names, device, expected) in [
            (true, device(full, Some("100.92.14.3")), full),
            (false, device(full, Some("100.92.14.3")), "100.92.14.3"),
            (true, device("", Some("100.92.14.3")), "100.92.14.3"),
            (false, device(full, None), full),
            (true, device("", None), "desktop"),
        ] {
            let state = TailscaleState {
                names,
                ..TailscaleState::default()
            };
            assert_eq!(state.reach(&device), expected);
        }
    }

    #[test]
    fn a_file_is_sent_under_a_name_that_tailscale_takes() {
        for (name, expected) in [
            ("a caf\u{e9}.tar.gz", "a caf\u{e9}.tar.gz"),
            ("Screenshot 21:04.png", "Screenshot 21_04.png"),
            (" what\n*\u{202e}.txt ", "what___.txt"),
            (".profile", ".profile"),
        ] {
            assert_eq!(sent_as(name), expected);
        }
        let long = sent_as(&("\u{fc}".repeat(125) + ".text"));
        assert_eq!(long, "\u{fc}".repeat(97) + ".text");
    }

    #[test]
    fn a_received_file_replaces_nothing_and_stays_in_the_folder() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        std::fs::write(folder.join("notes.txt"), "mine").unwrap();
        std::os::unix::fs::symlink("nowhere", folder.join("notes 2.txt")).unwrap();
        for (name, expected) in [
            ("notes.txt", "notes 3.txt"),
            (".profile", ".profile"),
            (".profile", ".profile 2"),
            ("../escaped", "Received file"),
            ("..", "Received file 2"),
            (".doma-unfinished-1", "Received file 3"),
        ] {
            let whole = unfinished(folder);
            std::fs::write(&whole, "theirs").unwrap();
            assert_eq!(settle(&whole, folder, name).unwrap(), folder.join(expected));
            assert!(!whole.exists());
        }
        assert_eq!(std::fs::read(folder.join("notes.txt")).unwrap(), b"mine");
    }

    #[test]
    fn a_received_file_with_the_longest_name_finds_a_free_one() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for name in [
            "\u{fc}".repeat(125) + ".text",
            format!("x.{}", "y".repeat(253)),
        ] {
            for _ in 0..2 {
                let whole = unfinished(folder);
                std::fs::write(&whole, "theirs").unwrap();
                settle(&whole, folder, &name).unwrap();
            }
        }
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 4);
    }
}
