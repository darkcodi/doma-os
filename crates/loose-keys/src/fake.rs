//! A home folder with every kind of key, and a Doma Keys in memory. No key in here opens anything, and none stands in the source.

use crate::helpers::{Given, Gives};
use crate::outside::{Entry, Guard, Kept, Sort, Trouble, Vault};
use crate::{Secret, Way};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use doma_key_finder::fake;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// An SSH key as `ssh-keygen` writes it, without a passphrase. Nobody can sign with it.
pub fn ssh(seed: u64) -> String {
    let part = |bytes: &[u8]| [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat();
    let half = |seed| fake::letters(seed, fake::WORD, 32).into_bytes();
    let public = [part(b"ssh-ed25519"), part(&half(seed))].concat();
    let private = part(fake::letters(seed + 1, fake::WORD, 136).as_bytes());
    let start = [
        &b"openssh-key-v1\0"[..],
        &part(b"none"),
        &part(b"none"),
        &part(b""),
        &[0, 0, 0, 1],
        &part(&public),
        &private,
    ]
    .concat();
    let body = STANDARD.encode(start);
    let lines: Vec<&str> = body
        .as_bytes()
        .chunks(70)
        .map(|line| std::str::from_utf8(line).expect("letters"))
        .collect();
    let dashes = "-".repeat(5);
    format!(
        "{dashes}BEGIN OPENSSH PRIVATE KEY{dashes}\n{}\n{dashes}END OPENSSH PRIVATE KEY{dashes}\n",
        lines.join("\n")
    )
}

/// A service key as Google's page gives it out.
pub fn google_service(seed: u64) -> String {
    let key = fake::private_key(seed).replace('\n', "\\n");
    format!(
        "{{\n  \"type\": \"service_account\",\n  \"project_id\": \"shop\",\n  \"private_key_id\": \"{}\",\n  \"private_key\": \"{key}\",\n  \
         \"client_email\": \"shop@shop.iam.gserviceaccount.com\"\n}}\n",
        fake::letters(seed, fake::HEX, 40)
    )
}

/// The files of a home folder with a key of every kind, by their paths.
pub fn files() -> Vec<(&'static str, String)> {
    let github = fake::github(1);
    let docker = STANDARD.encode(format!("sam:{}", fake::letters(2, fake::WORD, 30)));
    vec![
        (
            ".cargo/credentials.toml",
            format!("[registry]\ntoken = \"{}\"\n", fake::cargo(3)),
        ),
        (
            ".aws/credentials",
            format!(
                "[default]\naws_access_key_id = {}\naws_secret_access_key = {}\nregion = eu-central-1\n",
                fake::aws_id(4),
                fake::aws_secret(4)
            ),
        ),
        (
            ".docker/config.json",
            format!(
                "{{\n\t\"auths\": {{\n\t\t\"ghcr.io\": {{\n\t\t\t\"auth\": \"{docker}\"\n\t\t}}\n\t}}\n}}"
            ),
        ),
        (
            ".git-credentials",
            format!("https://sam:{github}@github.com\n"),
        ),
        (
            ".config/gh/hosts.yml",
            format!(
                "github.com:\n    users:\n        sam:\n            oauth_token: {github}\n    user: sam\n    oauth_token: {github}\n"
            ),
        ),
        (
            ".npmrc",
            format!(
                "fund=false\n//registry.npmjs.org/:_authToken={}\n",
                fake::with_sum("npm_", 5)
            ),
        ),
        (
            ".pypirc",
            format!(
                "[pypi]\nusername = __token__\npassword = pypi-AgEIcHlwaS5vcmc{}\n",
                fake::letters(6, fake::URL, 90)
            ),
        ),
        (
            ".config/hcloud/cli.toml",
            format!(
                "active_context = \"shop\"\n\n[[contexts]]\nname = \"shop\"\ntoken = \"{}\"\n",
                fake::letters(7, fake::WORD, 64)
            ),
        ),
        (
            ".netrc",
            format!(
                "machine ftp.example.org login sam password {}\n",
                fake::letters(8, fake::WORD, 20)
            ),
        ),
        (".ssh/id_ed25519", ssh(9)),
        ("Backup/id_rsa", ssh(10)),
        (
            "Projects/shop/.env",
            format!(
                "# The shop\nPORT=8080\nAWS_ACCESS_KEY_ID={}\nexport AWS_SECRET_ACCESS_KEY=\"{}\"\nLOG=debug\n",
                fake::aws_id(11),
                fake::aws_secret(11)
            ),
        ),
        (
            "Projects/shop/.git/config",
            format!(
                "[remote \"origin\"]\n\turl = https://{}@github.example.org/sam/shop.git\n",
                fake::github(12)
            ),
        ),
        ("Downloads/shop-1f3c.json", google_service(13)),
        (
            ".bash_history",
            format!(
                "ls\ncurl -H 'Authorization: token {}' https://api.github.com\nls\n",
                fake::github(14)
            ),
        ),
        (
            "Documents/notes.txt",
            format!("Milk\nGitHub: {}\nBread\n", fake::github(15)),
        ),
        (
            "Projects/shop/settings.json",
            format!("{{ \"maps\": \"{}\" }}\n", fake::google(16)),
        ),
    ]
}

/// Writes all of [`files`] into this folder.
pub fn home(folder: &Path) -> io::Result<()> {
    for (path, text) in files() {
        put(folder, path, &text)?;
    }
    Ok(())
}

pub fn put(home: &Path, path: &str, text: &str) -> io::Result<()> {
    let file = home.join(path);
    std::fs::create_dir_all(file.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    std::fs::write(file, text)
}

#[derive(Debug, Default)]
pub struct Inside {
    pub entries: Vec<Entry>,
    pub is_locked: bool,
    /// It keeps something else than it was given.
    pub is_broken: bool,
    pub set_up: Vec<Way>,
    pub guarded: Vec<PathBuf>,
    pub protected: Vec<(PathBuf, Vec<String>)>,
}

/// Doma Keys and Protected files in memory. Copies share what is in there.
#[derive(Debug, Clone, Default)]
pub struct Fake(pub Arc<Mutex<Inside>>);

impl Fake {
    pub fn entries(&self) -> Vec<Entry> {
        self.0.lock().unwrap().entries.clone()
    }
}

impl Vault for Fake {
    fn is_open(&mut self) -> Result<(), Trouble> {
        if self.0.lock().unwrap().is_locked {
            Err(Trouble::Locked)
        } else {
            Ok(())
        }
    }

    fn serves(&mut self, way: Way) -> bool {
        way.moves()
    }

    fn has_other(&mut self, entry: &Entry) -> Result<bool, Trouble> {
        self.is_open()?;
        let inside = self.0.lock().unwrap();
        let own = inside
            .entries
            .iter()
            .filter(|own| own.purpose == entry.purpose)
            .flat_map(|own| &own.values);
        Ok(own.into_iter().any(|(name, value)| {
            entry
                .values
                .iter()
                .any(|(other, new)| other == name && new != value)
        }))
    }

    fn keep(&mut self, entry: &Entry) -> Result<Kept, Trouble> {
        self.is_open()?;
        let mut inside = self.0.lock().unwrap();
        let mut entry = entry.clone();
        if inside.is_broken {
            entry
                .values
                .iter_mut()
                .for_each(|value| value.1 = Secret::new("something else"));
        }
        let id = entry.purpose.clone();
        let public = entry.public.clone();
        match inside
            .entries
            .iter_mut()
            .find(|old| old.purpose == entry.purpose)
        {
            Some(old) if entry.sort == Sort::Project => {
                old.values
                    .retain(|(name, _)| entry.values.iter().all(|(new, _)| new != name));
                old.values.extend(entry.values);
            }
            Some(old) => *old = entry,
            None => inside.entries.push(entry),
        }
        Ok(Kept { id, public })
    }

    fn holds(&mut self, id: &str, entry: &Entry) -> Result<bool, Trouble> {
        let inside = self.0.lock().unwrap();
        let own = inside.entries.iter().find(|own| own.purpose == id);
        Ok(own.is_some_and(|own| entry.values.iter().all(|value| own.values.contains(value))))
    }

    fn reference(&self, _: &str, entry: &Entry, name: &str) -> String {
        format!("doma://{}/{name}", entry.name)
    }

    fn set_up(&mut self, way: Way) -> Result<(), Trouble> {
        self.0.lock().unwrap().set_up.push(way);
        Ok(())
    }
}

impl Gives for Fake {
    fn give(&mut self, purpose: &str) -> Result<Option<Given>, Trouble> {
        self.is_open()?;
        let inside = self.0.lock().unwrap();
        let own = inside.entries.iter().find(|own| own.purpose == purpose);
        Ok(own.map(|own| Given {
            user: own.user.clone(),
            values: own.values.clone(),
        }))
    }

    fn keep(&mut self, entry: &Entry) -> Result<Kept, Trouble> {
        Vault::keep(self, entry)
    }
}

impl Guard for Fake {
    fn guarded(&mut self) -> Option<Vec<PathBuf>> {
        Some(self.0.lock().unwrap().guarded.clone())
    }

    fn protect(&mut self, file: PathBuf, programs: &[&str]) -> Result<(), String> {
        let programs = programs
            .iter()
            .map(|program| (*program).to_owned())
            .collect();
        self.0.lock().unwrap().protected.push((file, programs));
        Ok(())
    }
}
