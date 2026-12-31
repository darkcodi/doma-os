//! What Doma protects without being asked, and who may open it. What the owner changes is in [`Rules`](super::Rules).
//!
//! Which programs open these files, and when, was tried one by one on 30 December 2026. A name of a program that is missing here means that
//! the program is refused, so whoever adds a thing looks for all of its programs first.

use super::Program;
use super::program::fits;

/// Something that is protected. All paths are in the owner's home folder.
#[derive(Debug)]
pub struct Thing {
    /// In the profile and in the log. It never changes.
    pub id: &'static str,
    /// In lists: `SSH keys`.
    pub name: &'static str,
    /// In a sentence: `your SSH keys`.
    pub words: &'static str,
    /// The name of an icon of Doma.
    pub icon: &'static str,
    /// The folder that people know, for the window.
    pub place: &'static str,
    /// Folders with everything in them, also what comes later. One that isn't there yet is protected as soon as it is.
    ///
    /// Never a single file, because programs replace those.
    pub folders: &'static [&'static str],
    /// Apps by their IDs, whose home in their room belongs to it as a whole.
    pub rooms: &'static [&'static str],
    /// Names right in one of `folders` that stay open to everybody, with everything in them. A `*` can be at the beginning or at the end.
    pub open: &'static [&'static str],
    /// Who may open it. Several programs can have one name, because people know them as one thing.
    pub programs: &'static [(&'static str, &'static [&'static str])],
    /// Parts of Doma that have to get in there, and that nobody has to know about.
    pub helpers: &'static [&'static str],
    /// In the window, in place of the names of the programs.
    pub only: &'static str,
}

/// In the order of the window.
pub const USUAL: [Thing; 6] = [
    Thing {
        id: "ssh-keys",
        name: "SSH keys",
        words: "your SSH keys",
        icon: "key-file",
        place: "~/.ssh",
        folders: &[".ssh"],
        rooms: &[],
        // A key can have any name. What an editor makes beside `config` has to work, too, or nobody could change it.
        // Sockets of an agent have many names. `agent*` isn't one of these, because a key can be called `agent-work`.
        open: &[
            "config*",
            ".config.sw*",
            ".4913*",
            "conf.d",
            "known_hosts*",
            "authorized_keys*",
            "*.pub",
            "allowed_signers",
            "rc",
            "environment*",
            "agent",
            "agent.env",
            "*sock",
        ],
        // `scp`, `sftp`, `rsync` and `git` start `ssh`. On this list, `scp` would simply copy a key.
        programs: &[(
            "ssh",
            &[
                "openssh*:bin/ssh",
                "openssh*:bin/ssh-add",
                "openssh*:bin/ssh-keygen",
            ],
        )],
        // **Move in SSH keys…** takes the private file away, and **Put everything back…** writes it there again. A key only gets out of that window
        // through the service, which asks.
        helpers: &["doma-keys:bin/doma-keys"],
        only: "",
    },
    Thing {
        id: "github-token",
        name: "GitHub token",
        words: "your GitHub token",
        icon: "key",
        place: "~/.config/gh",
        folders: &[".config/gh"],
        rooms: &[],
        open: &["config.yml*"],
        programs: &[("gh", &["gh:bin/gh"])],
        // `doma keys move gh`, and **Put everything back…**.
        helpers: &["doma-key-move:bin/doma-key-move", "doma-keys:bin/doma-keys"],
        only: "",
    },
    Thing {
        id: "firefox",
        name: "Firefox",
        words: "your Firefox",
        icon: "firefox",
        place: "~/.config/mozilla",
        folders: &[".config/mozilla/firefox", ".mozilla/firefox"],
        rooms: &[
            "firefox",
            "firefox-esr",
            "firefox-beta",
            "firefox-devedition",
            "flathub.org.mozilla.firefox",
        ],
        // They say where the profiles are.
        open: &["profiles.ini*", "installs.ini*"],
        programs: &[(
            "Firefox",
            &[
                "firefox*:lib/firefox*/firefox*",
                "firefox*:lib/firefox*/crash*",
                "app:flathub.org.mozilla.firefox",
            ],
        )],
        helpers: &[
            "doma-firefox-look:bin/doma-firefox-look",
            "doma-portal:bin/doma-portal",
        ],
        only: "",
    },
    Thing {
        id: "1password",
        name: "1Password",
        words: "your 1Password",
        icon: "lock",
        place: "~/.config/1Password",
        folders: &[".config/1Password", ".config/op"],
        rooms: &["flathub.com.onepassword.OnePassword"],
        // `ssh` has only settings, which people write by hand. Every new shell reads `plugins.sh`.
        open: &["logs", "crashes", "ssh", "plugins.sh"],
        programs: &[(
            "1Password",
            &[
                "1password*:share/1password/1password",
                "1password-cli:bin/op",
                "app:flathub.com.onepassword.OnePassword",
            ],
        )],
        helpers: &["doma-portal:bin/doma-portal"],
        only: "",
    },
    Thing {
        id: "telegram",
        name: "Telegram",
        words: "your Telegram",
        icon: "telegram",
        place: "~/.local/share/TelegramDesktop",
        folders: &[".local/share/TelegramDesktop/tdata"],
        rooms: &["org.telegram.desktop", "flathub.org.telegram.desktop"],
        open: &["emoji"],
        programs: &[(
            "Telegram",
            &[
                "telegram-desktop:bin/Telegram",
                "app:flathub.org.telegram.desktop",
            ],
        )],
        helpers: &["doma-portal:bin/doma-portal"],
        only: "",
    },
    Thing {
        id: "passwords",
        name: "Passwords of apps",
        words: "the passwords of your apps",
        icon: "person",
        place: "~/.local/share/keyrings",
        folders: &[".local/share/keyrings"],
        rooms: &[],
        open: &[],
        // It has nothing in there any more once Doma Keys has taken its files over, and its unit stays for a visit to an older Doma.
        programs: &[("the password store", &["oo7-server:libexec/oo7-daemon*"])],
        // The desk hands the files to Doma Keys, and takes them away after 30 days. The window writes them there again.
        helpers: &[
            "doma-keys-desk:bin/doma-keys-desk",
            "doma-keys:bin/doma-keys",
        ],
        only: "the app that saved it",
    },
];

/// Parts of Doma that open only what somebody has picked in their window, or save there: name, icon and program. The window has them ready when a
/// folder is added, beside those that `Files::using` finds. Explorer needs no entry, and Mail opens no files of the owner.
pub const FOR_FOLDERS: [(&str, &str, &str); 6] = [
    ("Doma Keys", "keys", "doma-keys:bin/doma-keys"),
    ("Notepad", "note", "doma-notepad:bin/doma-notepad"),
    ("Paint", "paint", "doma-paint:bin/doma-paint"),
    ("Picture Viewer", "viewer", "doma-viewer:bin/doma-viewer"),
    ("Snipping Tool", "cut", "doma-snipping:bin/doma-snipping"),
    ("Print", "print", "doma-print:bin/doma-print"),
];

impl Thing {
    pub fn of(id: &str) -> Option<&'static Thing> {
        USUAL.iter().find(|thing| thing.id == id)
    }

    /// The thing that the home of an app in a room belongs to.
    pub fn of_room(app: &str) -> Option<&'static Thing> {
        USUAL.iter().find(|thing| thing.rooms.contains(&app))
    }

    /// Below the owner's home folder: its folders, and the homes of its apps in rooms.
    pub fn places(&self) -> impl Iterator<Item = String> {
        let rooms = self.rooms.iter().map(|app| room_home(app));
        let folders = self.folders.iter().map(|folder| String::from(*folder));
        folders.chain(rooms)
    }

    /// Whether a name right in one of its folders stays open to everybody.
    pub fn leaves_open(&self, name: &str) -> bool {
        self.open.iter().any(|open| fits(open, name))
    }

    pub fn usual_programs(&self) -> impl Iterator<Item = Program> {
        let names = self.programs.iter().flat_map(|(_, programs)| *programs);
        names.map(|program| Program::from(*program))
    }
}

/// `.local/share/doma/rooms/firefox/home`, which `services/room` makes.
pub fn room_home(app: &str) -> String {
    format!(".local/share/doma/rooms/{app}/home")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::InStore;
    use std::path::Path;

    #[test]
    fn everything_in_the_list_can_be_used() {
        for (at, thing) in USUAL.iter().enumerate() {
            assert!(USUAL[..at].iter().all(|other| other.id != thing.id));
            assert!(
                thing
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-'),
                "{}",
                thing.id
            );
            for program in thing
                .programs
                .iter()
                .flat_map(|(_, all)| *all)
                .chain(thing.helpers)
            {
                let program: Program = program.parse().unwrap();
                assert!(!program.does_what_others_say(), "{program}");
            }
            for open in thing.open {
                // The kernel looks at the beginning of a name, or at its last four letters.
                let is_known = match open.strip_prefix('*') {
                    Some(end) => end.len() == 4 && !end.contains('*'),
                    None => !open.trim_end_matches('*').contains('*') && open.len() <= 32,
                };
                assert!(is_known, "{open}");
            }
            for place in thing.places() {
                assert!(
                    !place.starts_with(['/', '~']) && !place.contains(".."),
                    "{place}"
                );
            }
            // An app in a room that isn't from the Nix store has only its ID.
            for app in thing.rooms.iter().filter(|app| app.starts_with("flathub.")) {
                assert!(
                    thing
                        .usual_programs()
                        .any(|program| program == Program::App(app.to_string())),
                    "{app}"
                );
            }
        }
    }

    #[test]
    fn a_key_is_never_open_and_the_settings_beside_it_are() {
        let ssh = Thing::of("ssh-keys").unwrap();
        for key in [
            "id_ed25519",
            "id_rsa",
            "doma_ed25519",
            "work",
            "work.pem",
            "pub",
            "id.pub.old",
            "agent-work",
            "my-config",
            "cm-git@github.com",
        ] {
            assert!(!ssh.leaves_open(key), "{key}");
        }
        for open in [
            "config",
            "config.d",
            "config~",
            "known_hosts",
            "known_hosts.old",
            "work.pub",
            "authorized_keys2",
            "agent.sock",
            "ssh_auth_sock",
            ".4913.swp",
            ".config.swp",
        ] {
            assert!(ssh.leaves_open(open), "{open}");
        }
        assert_eq!(
            Thing::of_room("firefox").map(|thing| thing.id),
            Some("firefox")
        );
        assert!(Thing::of_room("org.gimp.GIMP").is_none() && Thing::of("~/Documents").is_none());
    }

    /// As these programs are called on a computer with Doma 0.2.6.
    #[test]
    fn real_programs_are_known() {
        for (id, path) in [
            ("ssh-keys", "openssh-10.6p2/bin/ssh"),
            ("ssh-keys", "openssh-10.6p2/bin/ssh-keygen"),
            ("github-token", "gh-2.108.0/bin/.gh-wrapped"),
            ("firefox", "firefox-162.0.2/lib/firefox/firefox"),
            ("1password", "1password-8.12.46/share/1password/1password"),
            ("telegram", "telegram-desktop-7.4.4/bin/.Telegram-wrapped"),
            ("passwords", "oo7-server-0.7.1/libexec/oo7-daemon"),
        ] {
            let path = format!("/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-{path}");
            let found = InStore::of(Path::new(&path)).unwrap();
            let fits: Vec<&str> = USUAL
                .iter()
                .filter(|thing| thing.usual_programs().any(|program| program.fits(&found)))
                .map(|thing| thing.id)
                .collect();
            assert_eq!(fits, [id], "{path}");
        }
        // Doma's own, as the finished programs come and as Nix compiles them.
        for (id, helper) in [
            ("ssh-keys", "doma-keys"),
            ("github-token", "doma-key-move"),
            ("github-token", "doma-keys"),
            ("firefox", "doma-portal"),
            ("passwords", "doma-keys-desk"),
        ] {
            for package in [format!("doma-assemble-{helper}"), format!("{helper}-0.3.0")] {
                let path =
                    format!("/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-{package}/bin/{helper}");
                let found = InStore::of(Path::new(&path)).unwrap();
                let helpers = Thing::of(id).unwrap().helpers.iter();
                let mut helpers = helpers.map(|helper| Program::from(*helper));
                assert!(helpers.any(|program| program.fits(&found)), "{path}");
            }
        }
        // It shows any file that somebody names.
        let doma = |thing: &Thing| thing.helpers.contains(&"doma:bin/doma");
        assert!(!USUAL.iter().any(doma));
        let scp = InStore::of(Path::new(
            "/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-openssh-10.6p2/bin/scp",
        ))
        .unwrap();
        assert!(
            USUAL
                .iter()
                .all(|thing| !thing.usual_programs().any(|program| program.fits(&scp)))
        );
    }
}
