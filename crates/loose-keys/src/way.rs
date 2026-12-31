//! What becomes of a key when it moves into Doma Keys, for each kind of file.
//!
//! | File | What stays in it | Who gives the program its key afterwards |
//! | --- | --- | --- |
//! | Cargo's `credentials.toml` | The names of the registries | Doma Keys, as Cargo's credential provider |
//! | `~/.aws/credentials` | Region and the like | `credential_process` in `~/.aws/config` starts `doma-aws-key` |
//! | `config.json` of Docker, `auth.json` of Podman | The names of the servers | `credHelpers` in there starts `docker-credential-doma` |
//! | `~/.git-credentials`, addresses in `.git/config` | Nothing, or the address without the key | Git's settings start `git-credential-doma` for this server |
//! | `hosts.yml` of `gh` | A word in place of the token | Doma Keys, between `gh` and GitHub |
//! | A private key in `~/.ssh` | The public half beside it | The SSH agent of Doma Keys |
//! | One somewhere else | A note beside it | Nobody needs it there. SSH can use it from Doma Keys |
//! | `.env` | A reference in place of each key | `doma keys run`, in the environment |
//! | `.npmrc`, `.pypirc`, Hetzner's `cli.toml` | Everything else | `doma keys run --entry`, in the environment |
//! | The history of a shell, a note | Stars, or a line that says where the key is | Nobody needs it there |
//! | A service key of Google | The file goes, and a note stays beside it | You take it out when you need it |
//! | `.netrc`, `~/.kube/config`, `gcloud` and others | All of it | Their programs only read this file. It can be protected |
//! | Any other file | All of it | Nobody knows which program needs it. It can be protected |

use crate::places;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Cargo,
    Aws,
    Docker,
    Git,
    /// An address with a key in it, in the settings of a project.
    GitAddress,
    GitHub,
    Npm,
    PyPi,
    Hetzner,
    Ssh,
    Env,
    History,
    Note,
    /// The file is the key.
    Whole,
    Stays(Why),
}

/// Why a key can't move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Its program looks for it only in this file.
    Needed,
    /// Nobody knows whose it is.
    Unknown,
}

/// Who moves a key. Each kind has exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mover {
    /// [`crate::moving`]
    Here,
    /// `doma_key_programs::moving`, which `doma keys move` uses, too, and which knows the way back.
    Programs,
    /// **Move in SSH keys…** in the window of Doma Keys. It tries the key at its server, before the file goes.
    Window,
}

/// Text that people write and no program reads.
const NOTES: &[&str] = &["txt", "md", "org", "rst", "adoc"];

/// The way for this kind of key in this file.
pub fn way_of(path: &str, what: &str) -> Way {
    if let Some(place) = places::known(path) {
        return place.way;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let end = name
        .rsplit_once('.')
        .map_or("", |(_, end)| end)
        .to_ascii_lowercase();
    match name {
        "config" if path.ends_with(".git/config") => Way::GitAddress,
        ".npmrc" => Way::Npm,
        // direnv runs that one as a script, and would take a reference for the value.
        ".envrc" => Way::Stays(Why::Unknown),
        name if places::is_env(&name.to_ascii_lowercase()) => Way::Env,
        _ if NOTES.contains(&&*end) => Way::Note,
        _ if what == "SSH key" => Way::Ssh,
        _ if what == "Google key" && end == "json" => Way::Whole,
        _ => Way::Stays(Why::Unknown),
    }
}

/// The programs that need this file, as far as anybody can know. Protected files proposes them.
pub fn programs(path: &str, what: &str) -> &'static [&'static str] {
    match (places::known(path), way_of(path, what)) {
        (Some(place), _) => place.programs,
        (_, Way::Ssh) => &["ssh", "ssh-add", "ssh-keygen"],
        (_, Way::GitAddress) => &["git"],
        (_, Way::Npm) => &["npm", "pnpm", "yarn"],
        _ => &[],
    }
}

impl Way {
    pub fn moves(self) -> bool {
        !matches!(self, Way::Stays(_))
    }

    /// Who moves a key out of the file `path`. None if it stays.
    pub fn mover(self, path: &str) -> Option<Mover> {
        match self {
            Way::Stays(_) => None,
            Way::Cargo | Way::GitHub | Way::Env => Some(Mover::Programs),
            Way::Ssh if path.starts_with(".ssh/") => Some(Mover::Window),
            _ => Some(Mover::Here),
        }
    }

    /// The line below the list: what changes with a move, or why there is none.
    pub fn says(self, path: &str) -> String {
        let asks = |program: &str| format!("After a move, {program} asks Doma Keys for it.");
        let starts = |entry: &str, line: &str| {
            format!("After a move, start it with “doma keys run --entry {entry} -- {line}”.")
        };
        match self {
            Way::Cargo => asks("Cargo"),
            Way::Aws => asks("the AWS command"),
            Way::Docker if path.contains("containers") => asks("Podman"),
            Way::Docker => asks("Docker"),
            Way::Git | Way::GitAddress => asks("Git"),
            Way::GitHub => asks("the GitHub command"),
            Way::Ssh if path.starts_with(".ssh/") => {
                "Doma Keys opens, tries the key at its server, and then takes the file away.".into()
            }
            Way::Ssh => {
                "After a move, the file is gone and SSH can use the key from Doma Keys.".into()
            }
            Way::Npm => starts("npm", "npm publish"),
            Way::PyPi => starts("PyPI", "twine upload"),
            Way::Hetzner => starts("Hetzner", "hcloud"),
            Way::Env => {
                "After a move, start your program with “doma keys run --” before its name.".into()
            }
            Way::History => "After a move, there are stars in its place. A shell that is open can write it back.".into(),
            Way::Note => "After a move, the file says that the key is in Doma Keys.".into(),
            Way::Whole => {
                "After a move, the file is gone, and Doma Keys has what was in it.".into()
            }
            Way::Stays(Why::Needed) => match places::known(path)
                .and_then(|place| place.programs.first())
            {
                Some(program) => format!(
                    "It can't move, because {program} needs it in this file. You can protect it."
                ),
                None => {
                    "It can't move, because its program needs it in this file. You can protect it."
                        .into()
                }
            },
            Way::Stays(Why::Unknown) => {
                "It can't move. Doma doesn't know which program needs it here. You can protect it."
                    .into()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_has_its_way() {
        for (path, what, way) in [
            (".aws/credentials", "AWS key", Way::Aws),
            ("Projects/shop/.env", "AWS key", Way::Env),
            (
                "Projects/shop/.env.example",
                "AWS key",
                Way::Stays(Why::Unknown),
            ),
            ("Projects/shop/.envrc", "AWS key", Way::Stays(Why::Unknown)),
            ("Projects/shop/.npmrc", "npm token", Way::Npm),
            ("Projects/shop/.git/config", "GitHub token", Way::GitAddress),
            (
                ".config/git/config",
                "GitHub token",
                Way::Stays(Why::Unknown),
            ),
            ("Downloads/shop-1f3c.json", "Google key", Way::Whole),
            ("Downloads/shop.json", "AWS key", Way::Stays(Why::Unknown)),
            (
                ".config/gcloud/application_default_credentials.json",
                "Google key",
                Way::Stays(Why::Needed),
            ),
            ("Backup/id_rsa", "SSH key", Way::Ssh),
            ("Backup/keys.txt", "SSH key", Way::Note),
            (".bash_history", "Stripe key", Way::History),
            (".netrc", "Password", Way::Stays(Why::Needed)),
            ("certs/dev.pem", "Private key", Way::Stays(Why::Unknown)),
        ] {
            assert_eq!(way_of(path, what), way, "{path}");
        }
    }

    #[test]
    fn a_line_says_what_comes_next() {
        assert_eq!(
            way_of(".netrc", "").says(".netrc"),
            "It can't move, because curl needs it in this file. You can protect it."
        );
        assert_eq!(
            Way::Hetzner.says(""),
            "After a move, start it with “doma keys run --entry Hetzner -- hcloud”."
        );
        assert_eq!(
            programs(".aws/credentials", "AWS key"),
            ["aws", "terraform"]
        );
        assert_eq!(programs("Projects/shop/.env", "AWS key"), [""; 0]);
    }
}
